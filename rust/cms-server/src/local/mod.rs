//! 本地独立模式：SQLite 存储 + 本地认证/业务 API + S3 同步 + 静态前端托管。

pub mod ai_client;
pub mod backup;
pub mod handlers;
pub mod ooxml;
pub mod s3;
pub mod secret;
pub mod store;
pub mod sync;
#[cfg(feature = "embed-web")]
pub mod web;

use std::sync::{Arc, Mutex};
use store::LocalStore;

#[derive(Debug, Clone)]
pub struct LocalServerHandle {
    pub port: u16,
    pub base_url: String,
    shutdown_tx: Arc<Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
    join_handle: Arc<Mutex<Option<std::thread::JoinHandle<()>>>>,
    pool: sqlx::SqlitePool,
}

impl LocalServerHandle {
    /// 优雅关闭内嵌 Axum 服务并执行 SQLite WAL checkpoint。
    pub fn shutdown(&self) {
        if let Some(tx) = self.shutdown_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(true);
        }
        if let Some(jh) = self.join_handle.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = jh.join();
        }
        if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
            let _ = rt.block_on(async {
                let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
                    .execute(&self.pool)
                    .await;
                self.pool.close().await;
            });
        }
    }
}

/// 在独立线程内启动内嵌本地 Axum 服务（绑定 127.0.0.1 随机端口），供 Tauri 桌面壳加载。
pub fn spawn_local_server(store: LocalStore) -> Result<LocalServerHandle, String> {
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| format!("绑定本地端口失败: {}", e))?;
    std_listener
        .set_nonblocking(true)
        .map_err(|e| format!("设置本地端口非阻塞失败: {}", e))?;
    let port = std_listener
        .local_addr()
        .map_err(|e| format!("读取本地端口失败: {}", e))?
        .port();
    let pool = store.pool.clone();
    let router = crate::build_local_router(store);
    let (tx, mut rx) = tokio::sync::watch::channel(false);
    let jh = std::thread::Builder::new()
        .name("cms-local-server".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    tracing::error!("创建本地服务运行时失败: {}", e);
                    return;
                }
            };
            rt.block_on(async move {
                let listener = match tokio::net::TcpListener::from_std(std_listener) {
                    Ok(l) => l,
                    Err(e) => {
                        tracing::error!("接管本地监听失败: {}", e);
                        return;
                    }
                };
                if let Err(e) = axum::serve(listener, router)
                    .with_graceful_shutdown(async move {
                        while !*rx.borrow() {
                            if rx.changed().await.is_err() {
                                break;
                            }
                        }
                    })
                    .await
                {
                    tracing::error!("本地内嵌服务异常退出: {}", e);
                }
            });
        })
        .map_err(|e| format!("启动本地服务线程失败: {}", e))?;
    Ok(LocalServerHandle {
        port,
        base_url: format!("http://127.0.0.1:{}", port),
        shutdown_tx: Arc::new(Mutex::new(Some(tx))),
        join_handle: Arc::new(Mutex::new(Some(jh))),
        pool,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_local_router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use serde_json::Value;
    use std::env;
    use tower::ServiceExt;
    use uuid::Uuid;

    async fn body_json(res: axum::response::Response) -> Value {
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn local_auth_login_profile_and_projects_crud() {
        let dir = env::temp_dir().join(format!("cms-local-router-{}", Uuid::new_v4().simple()));
        let store = LocalStore::open_in_memory(&dir).await.unwrap();
        let app = build_local_router(store);

        // 登录
        let login_req = Request::builder()
            .method("POST")
            .uri("/api/auth/login")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"username":"admin","password":"admin123"}"#))
            .unwrap();
        let res = app.clone().oneshot(login_req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["code"], 0);
        let token = body["data"]["token"].as_str().unwrap().to_string();
        assert_eq!(body["data"]["user"]["isSuperAdmin"], true);
        assert!(body["data"]["projects"].as_array().unwrap().len() >= 1);

        // profile
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/auth/profile")
                    .header("authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let profile = body_json(res).await;
        assert_eq!(profile["data"]["username"], "admin");

        // 创建项目（本地独立写入，无需云端）
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/projects")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"code":"LOCAL-P1","name":"本地独立项目"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let created = body_json(res).await;
        let pid = created["data"]["id"].as_str().unwrap().to_string();
        assert_eq!(created["data"]["code"], "LOCAL-P1");

        // 列表可读到新建项目
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/projects?keyword=独立")
                    .header("authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let list = body_json(res).await;
        assert_eq!(list["data"]["total"], 1);
        assert_eq!(list["data"]["list"][0]["id"], pid);

        // 保存 S3 配置（不回传明文 secretKey）
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/local/s3/config")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"endpoint":"http://127.0.0.1:9000","region":"us-east-1","bucket":"cms","accessKey":"ak","secretKey":"sk"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let saved = body_json(res).await;
        assert_eq!(saved["data"]["configured"], true);
        assert_eq!(saved["data"]["hasSecretKey"], true);
        assert_eq!(saved["data"]["secretKey"], "");

        // 无需鉴权的时间接口
        let res = app
            .clone()
            .oneshot(Request::builder().uri("/api/time").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let t = body_json(res).await;
        assert_eq!(t["code"], 0);
        assert!(t["data"]["serverNow"].as_i64().unwrap() > 0);

        // 只读审计：错误密码登录失败
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"username":"admin","password":"wrong"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
