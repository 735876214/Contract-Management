//! 健康检查与 Rust 前门元信息（已迁至 Rust 的模块清单）。

use crate::auth::request_id_from_headers;
use crate::AppState;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use cms_domain::ApiResponse;
use serde_json::json;

pub async fn health(State(state): State<AppState>, headers: HeaderMap) -> Json<ApiResponse<serde_json::Value>> {
    let rid = request_id_from_headers(&headers);
    let (db_ok, db_mode) = if let Some(local) = &state.local {
        let ok = sqlx::query("SELECT 1").execute(&local.pool).await.is_ok();
        (ok, "sqlite")
    } else if let Some(pool) = &state.pool {
        let ok = sqlx::query("SELECT 1").execute(pool).await.is_ok();
        (ok, "postgres")
    } else {
        (false, "none")
    };
    Json(ApiResponse::ok_with_request_id(
        json!({
            "status": "ok",
            "service": "cms-server",
            "runtime": "rust",
            "dbConnected": db_ok,
            "dbMode": db_mode,
            "localMode": state.local.is_some(),
            "upstreamProxy": state.upstream_url.is_some(),
        }),
        rid,
    ))
}

pub async fn rust_info(State(state): State<AppState>, headers: HeaderMap) -> Json<ApiResponse<serde_json::Value>> {
    let rid = request_id_from_headers(&headers);
    Json(ApiResponse::ok_with_request_id(
        json!({
            "ffiAbiVersion": cms_ffi::cms_ffi_abi_version(),
            "migratedRoutes": [
                "GET /api/health",
                "GET /api/meta/rust",
                "GET /api/projects",
                "GET /api/projects/:id"
            ],
            "fallback": state.upstream_url.as_deref().map(|u| format!("proxy -> {}", u)).unwrap_or_else(|| "disabled".into()),
        }),
        rid,
    ))
}
