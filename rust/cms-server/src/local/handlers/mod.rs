//! 本地独立模式 HTTP 路由处理：按领域拆分到 auth/projects/suppliers/contracts/files/sync/stubs。

mod auth;
mod contracts;
mod files;
mod projects;
mod stubs;
mod suppliers;
mod sync;

pub use auth::{change_password, file_session, login, logout, profile};
pub use contracts::{create_contract, delete_contract, get_contract, list_contracts, update_contract};
pub use files::{serve_file, upload_files};
pub use projects::{create_project, delete_project, get_project, list_projects, update_project};
pub use stubs::{dict_items, dict_options, dict_options_batch, unread_count};
pub use suppliers::{create_supplier, delete_supplier, get_supplier, list_suppliers, update_supplier};
pub use sync::{get_s3_config, local_backup, put_s3_config, run_sync_handler, sync_status, test_s3_config};

use crate::auth::{extract_token, request_id_from_headers, verify_jwt_hs256, ApiError, AuthUser};
use crate::local::store::{now_ms, LocalStore};
use crate::LocalState;
use axum::extract::State;
use axum::http::{HeaderMap, Method};
use axum::Json;
use chrono::Utc;
use cms_domain::ApiResponse;
use serde_json::{json, Value};

pub async fn authenticate_local(
    store: &LocalStore,
    headers: &HeaderMap,
    method: &Method,
) -> Result<AuthUser, ApiError> {
    let rid = request_id_from_headers(headers);
    let Some(token) = extract_token(headers, method) else {
        return Err(ApiError::unauthorized("未登录或令牌缺失", rid));
    };
    let claims = verify_jwt_hs256(&token, &store.jwt_secret, Utc::now().timestamp())
        .map_err(|e| ApiError::unauthorized(format!("令牌无效：{}", e), rid.clone()))?;
    let user = store
        .find_user_by_id(&claims.sub)
        .await
        .map_err(|e| ApiError::internal(format!("查询本地用户失败: {}", e), rid.clone()))?
        .ok_or_else(|| ApiError::unauthorized("用户不存在", rid.clone()))?;
    if user.status != 1 {
        return Err(ApiError::unauthorized("账号已停用", rid));
    }
    if claims.tv.unwrap_or(0) != user.token_version {
        return Err(ApiError::unauthorized("令牌已失效，请重新登录", rid));
    }
    Ok(AuthUser {
        user_id: user.id,
        username: user.username,
        is_super_admin: user.is_super_admin,
        permissions: if user.is_super_admin {
            vec!["*".to_string()]
        } else {
            vec![]
        },
    })
}

pub async fn local_health(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    let db_ok = sqlx::query("SELECT 1").execute(&state.store.pool).await.is_ok();
    Json(ApiResponse::ok_with_request_id(
        json!({
            "status": "ok",
            "service": "cms-server",
            "runtime": "rust",
            "dbConnected": db_ok,
            "dbMode": "sqlite",
            "localMode": true,
            "upstreamProxy": false,
        }),
        rid,
    ))
}

pub async fn local_rust_info(headers: HeaderMap) -> Json<ApiResponse<Value>> {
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
            "fallback": "local-only",
        }),
        rid,
    ))
}

pub async fn local_not_found(headers: HeaderMap) -> ApiError {
    let rid = request_id_from_headers(&headers);
    ApiError::not_found("本地模式暂未实现该接口", rid)
}

pub async fn server_time(headers: HeaderMap) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    Json(ApiResponse::ok_with_request_id(json!({ "serverNow": now_ms() }), rid))
}
