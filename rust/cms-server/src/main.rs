//! `cms-server` 可执行入口：加载 `.env` → 连接 PostgreSQL（可选）→ 启动 Axum 前门。

use cms_server::config::Config;
use cms_server::{build_router, AppState};
use sqlx::postgres::PgPoolOptions;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

fn load_dotenv_best_effort() {
    // 从当前目录向上查找 `.env`（支持在 rust/cms-server 或仓库根目录启动）
    let mut dir = std::env::current_dir().ok();
    for _ in 0..4 {
        let Some(d) = dir else { break };
        let candidate = d.join(".env");
        if candidate.is_file() {
            if let Ok(content) = std::fs::read_to_string(&candidate) {
                for line in content.lines() {
                    let line = line.trim();
                    if line.is_empty() || line.starts_with('#') {
                        continue;
                    }
                    if let Some((k, v)) = line.split_once('=') {
                        let key = k.trim();
                        if std::env::var(key).is_err() {
                            let val = v.trim().trim_matches('"').trim_matches('\'');
                            std::env::set_var(key, val);
                        }
                    }
                }
            }
            break;
        }
        dir = d.parent().map(|p| p.to_path_buf());
    }
}

#[tokio::main]
async fn main() {
    load_dotenv_best_effort();
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let cfg = Config::from_env();

    let pool = match cfg.database_url.as_deref() {
        Some(url) => match PgPoolOptions::new()
            .max_connections(10)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await
        {
            Ok(p) => {
                tracing::info!("已连接 PostgreSQL 16 数据库池");
                Some(p)
            }
            Err(e) => {
                tracing::warn!("连接 PostgreSQL 失败（降级为仅代理/健康检查模式）: {}", e);
                None
            }
        },
        None => {
            tracing::warn!("未配置 DATABASE_URL：数据库相关已迁路由将不可用，未迁路由仍可反代");
            None
        }
    };

    let state = AppState::new(pool, cfg.upstream_url.clone(), cfg.jwt_secret.clone());
    let app = build_router(state, &cfg.cors_origins);

    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], cfg.port));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|e| panic!("绑定 {} 失败: {}", addr, e));
    tracing::info!(
        "CMS Rust 前门启动: http://0.0.0.0:{}/api (upstream={})",
        cfg.port,
        cfg.upstream_url.as_deref().unwrap_or("disabled")
    );
    axum::serve(listener, app).await.expect("Axum serve failed");
}
