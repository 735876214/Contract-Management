//! CMS Rust 后端前门（Axum + SQLx）。
//!
//! 两种运行模式：
//! 1. 云端前门模式（PostgreSQL + 反代原 NestJS）：已迁移路由由 Rust 处理，其余透明反代；
//! 2. 本地独立模式（SQLite + 本地文件 + S3 同步 + 可选嵌入 web/dist）：桌面端独立运行，无需云端服务器。

pub mod auth;
pub mod config;
pub mod handlers;
pub mod local;
pub mod proxy;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{HeaderValue, Method};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use sqlx::PgPool;
use std::time::Duration;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tower_http::trace::TraceLayer;
use uuid::Uuid;

#[derive(Clone)]
pub struct AppState {
    pub pool: Option<PgPool>,
    pub upstream_url: Option<String>,
    pub jwt_secret: Option<String>,
    pub http: reqwest::Client,
}

impl AppState {
    pub fn new(
        pool: Option<PgPool>,
        upstream_url: Option<String>,
        jwt_secret: Option<String>,
    ) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(60))
            .build()
            .expect("init reqwest client");
        Self {
            pool,
            upstream_url,
            jwt_secret,
            http,
        }
    }
}

#[derive(Clone)]
pub struct LocalState {
    pub store: local::store::LocalStore,
}

/// 链路 id 中间件：沿用上游 `x-request-id`（≤64 字符），否则生成 8 位 uuid 前缀；
/// 注入请求头（供 handler 写入响应信封 `requestId`）与响应头。
async fn request_id_middleware(mut req: Request<Body>, next: Next) -> Response {
    let incoming = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.len() <= 64);
    let request_id = incoming.unwrap_or_else(|| Uuid::new_v4().simple().to_string()[..8].to_string());
    if let Ok(hv) = HeaderValue::from_str(&request_id) {
        req.headers_mut().insert("x-request-id", hv.clone());
        let mut res = next.run(req).await;
        res.headers_mut().insert("x-request-id", hv);
        res
    } else {
        next.run(req).await
    }
}

fn apply_common_layers(mut router: Router, cors_origins: &[String]) -> Router {
    router = router
        .layer(DefaultBodyLimit::max(52 * 1024 * 1024))
        .layer(middleware::from_fn(request_id_middleware))
        .layer(TraceLayer::new_for_http());

    #[cfg(feature = "embed-web")]
    {
        router = router.fallback(local::web::serve_web);
    }

    if !cors_origins.is_empty() {
        let cors = if cors_origins.iter().any(|o| o == "*") {
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any)
        } else {
            let origins: Vec<HeaderValue> = cors_origins
                .iter()
                .filter_map(|o| HeaderValue::from_str(o).ok())
                .collect();
            CorsLayer::new()
                .allow_origin(AllowOrigin::list(origins))
                .allow_methods([
                    Method::GET,
                    Method::POST,
                    Method::PUT,
                    Method::PATCH,
                    Method::DELETE,
                    Method::OPTIONS,
                ])
                .allow_headers(Any)
        };
        router = router.layer(cors);
    }

    router
}

/// 云端前门模式 Router（PostgreSQL + 反代未迁路由至 NestJS）。
pub fn build_router(state: AppState, cors_origins: &[String]) -> Router {
    let api = Router::new()
        .route("/health", get(handlers::health::health))
        .route("/meta/rust", get(handlers::health::rust_info))
        .route("/time", get(local::handlers::server_time))
        .route(
            "/projects",
            get(handlers::projects::list_projects)
                .post(proxy::proxy_to_upstream)
                .put(proxy::proxy_to_upstream)
                .delete(proxy::proxy_to_upstream)
                .patch(proxy::proxy_to_upstream),
        )
        .route(
            "/projects/:id",
            get(handlers::projects::get_project)
                .put(proxy::proxy_to_upstream)
                .delete(proxy::proxy_to_upstream)
                .patch(proxy::proxy_to_upstream),
        )
        .fallback(proxy::proxy_to_upstream);

    let router = Router::new().nest("/api", api).with_state(state);
    apply_common_layers(router, cors_origins)
}

/// 本地独立模式 Router（SQLite + 本地文件 + S3 同步）。
pub fn build_local_router(local_store: local::store::LocalStore) -> Router {
    let state = LocalState { store: local_store };
    let api = Router::new()
        .route("/health", get(local::handlers::local_health))
        .route("/meta/rust", get(local::handlers::local_rust_info))
        .route("/time", get(local::handlers::server_time))
        .route("/auth/login", post(local::handlers::login))
        .route("/auth/profile", get(local::handlers::profile))
        .route("/auth/file-session", get(local::handlers::file_session))
        .route("/auth/logout", post(local::handlers::logout))
        .route("/auth/password", post(local::handlers::change_password))
        .route(
            "/projects",
            get(local::handlers::list_projects).post(local::handlers::create_project),
        )
        .route(
            "/projects/:id",
            get(local::handlers::get_project)
                .put(local::handlers::update_project)
                .delete(local::handlers::delete_project),
        )
        .route(
            "/suppliers",
            get(local::handlers::list_suppliers).post(local::handlers::create_supplier),
        )
        .route(
            "/suppliers/:id",
            get(local::handlers::get_supplier)
                .put(local::handlers::update_supplier)
                .delete(local::handlers::delete_supplier),
        )
        .route(
            "/contracts",
            get(local::handlers::list_contracts).post(local::handlers::create_contract),
        )
        .route(
            "/contracts/:id",
            get(local::handlers::get_contract)
                .put(local::handlers::update_contract)
                .delete(local::handlers::delete_contract),
        )
        .route("/files/upload", post(local::handlers::upload_files))
        .route("/files/*key", get(local::handlers::serve_file))
        .route(
            "/local/s3/config",
            get(local::handlers::get_s3_config).put(local::handlers::put_s3_config),
        )
        .route("/local/s3/test", post(local::handlers::test_s3_config))
        .route("/local/sync/run", post(local::handlers::run_sync_handler))
        .route("/local/sync/status", get(local::handlers::sync_status))
        .route("/local/backup", post(local::handlers::local_backup))
        .route(
            "/notifications/unread-count",
            get(local::handlers::unread_count),
        )
        .merge(local::handlers::batch1_routes())
        .merge(local::handlers::batch3_routes())
        .merge(local::handlers::batch5_routes())
        .fallback(local::handlers::local_not_found)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            local::handlers::operation_log_middleware,
        ));

    let router = Router::new()
        .nest("/api", api)
        .with_state(state);
    apply_common_layers(router, &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, Request, StatusCode};
    use axum::routing::get as axum_get;
    use axum::{Json, Router as TestRouter};
    use http_body_util::BodyExt;
    use serde_json::Value;
    use tower::ServiceExt;

    fn test_app(upstream_url: Option<String>) -> Router {
        let state = AppState::new(None, upstream_url, Some("test-secret".into()));
        build_router(state, &[])
    }

    async fn body_json(res: Response) -> Value {
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn health_endpoint_uses_unified_envelope_and_request_id() {
        let app = test_app(None);
        let req = Request::builder()
            .uri("/api/health")
            .header("x-request-id", "req12345")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers().get("x-request-id").and_then(|v| v.to_str().ok()),
            Some("req12345")
        );
        let body = body_json(res).await;
        assert_eq!(body["code"], 0);
        assert_eq!(body["message"], "ok");
        assert_eq!(body["requestId"], "req12345");
        assert_eq!(body["data"]["status"], "ok");
        assert_eq!(body["data"]["service"], "cms-server");
        assert_eq!(body["data"]["dbConnected"], false);
    }

    #[tokio::test]
    async fn health_generates_request_id_when_missing() {
        let app = test_app(None);
        let res = app
            .oneshot(Request::builder().uri("/api/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let header_rid = res
            .headers()
            .get("x-request-id")
            .and_then(|v| v.to_str().ok())
            .unwrap()
            .to_string();
        assert_eq!(header_rid.len(), 8);
        let body = body_json(res).await;
        assert_eq!(body["requestId"], header_rid);
    }

    #[tokio::test]
    async fn protected_route_without_token_returns_401_envelope() {
        let app = test_app(None);
        let res = app
            .oneshot(Request::builder().uri("/api/projects").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let body = body_json(res).await;
        assert_eq!(body["code"], 40100);
        assert!(body["data"].is_null());
    }

    #[tokio::test]
    async fn fallback_proxies_to_upstream_preserving_headers_and_query() {
        // 起一个模拟 NestJS 上游
        let upstream = TestRouter::new().route(
            "/api/unmigrated/ping",
            axum_get(|headers: HeaderMap, axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>| async move {
                Json(serde_json::json!({
                    "proxied": true,
                    "projectId": headers.get("x-project-id").and_then(|v| v.to_str().ok()),
                    "requestId": headers.get("x-request-id").and_then(|v| v.to_str().ok()),
                    "foo": q.get("foo"),
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let upstream_handle = tokio::spawn(async move {
            axum::serve(listener, upstream).await.unwrap();
        });

        let app = test_app(Some(format!("http://{}", addr)));
        let req = Request::builder()
            .uri("/api/unmigrated/ping?foo=bar")
            .header("x-request-id", "proxy-rid-1")
            .header("x-project-id", "proj-99")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers().get("x-request-id").and_then(|v| v.to_str().ok()),
            Some("proxy-rid-1")
        );
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["proxied"], true);
        assert_eq!(body["projectId"], "proj-99");
        assert_eq!(body["requestId"], "proxy-rid-1");
        assert_eq!(body["foo"], "bar");

        upstream_handle.abort();
    }

    #[tokio::test]
    async fn fallback_when_upstream_unavailable_returns_502_envelope() {
        // 绑定一个临时端口后立即释放，确保连接被拒绝
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);

        let app = test_app(Some(format!("http://{}", addr)));
        let res = app
            .oneshot(Request::builder().uri("/api/unmigrated/x").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
        let body = body_json(res).await;
        assert_eq!(body["code"], 50200);
        assert!(body["data"].is_null());
    }
}
