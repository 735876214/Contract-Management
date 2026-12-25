//! 云端原生 PG 路由共享安全守卫：项目成员身份、请求项目上下文、行级归属与外键归属校验、写操作审计日志。

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use cms_domain::ApiResponse;
use serde_json::Value;
use sqlx::PgPool;

use crate::auth::{ApiError, AuthUser};
use crate::AppState;

pub fn api_err(status: StatusCode, code: i32, msg: impl Into<String>, rid: Option<String>) -> ApiError {
    ApiError::new(status, code, msg, rid)
}

pub fn ok_resp(status: StatusCode, data: Value, rid: Option<String>) -> Response {
    (status, Json(ApiResponse::ok_with_request_id(data, rid))).into_response()
}

pub fn require_pool<'a>(state: &'a AppState, rid: Option<String>) -> Result<&'a PgPool, ApiError> {
    state
        .pool
        .as_ref()
        .ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置（DATABASE_URL）", rid))
}

/// 校验用户是否为指定项目成员（超管放行）。
pub async fn assert_project_member(
    pool: &PgPool,
    user: &AuthUser,
    project_id: &str,
    rid: Option<String>,
) -> Result<(), ApiError> {
    if user.is_super_admin {
        return Ok(());
    }
    let pid = project_id.trim();
    if pid.is_empty() {
        return Err(api_err(StatusCode::BAD_REQUEST, 1412, "缺少项目上下文 projectId", rid));
    }
    let member: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(SELECT 1 FROM "ProjectMember" WHERE "projectId" = $1 AND "userId" = $2)"#,
    )
    .bind(pid)
    .bind(&user.user_id)
    .fetch_one(pool)
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("校验项目成员失败: {}", e), rid.clone()))?;
    if !member {
        return Err(api_err(StatusCode::FORBIDDEN, 1411, "无权访问该项目", rid));
    }
    Ok(())
}

/// 解析请求的项目上下文（header `x-project-id` 优先于 query/body）并强制校验成员身份。
/// 若 header 与 body 同时给出不同的 projectId，直接拒绝（防跨项目伪造写入）。
pub async fn require_scoped_project(
    pool: &PgPool,
    user: &AuthUser,
    headers: &HeaderMap,
    query_pid: Option<&str>,
    body: Option<&Value>,
    rid: Option<String>,
) -> Result<String, ApiError> {
    let from_header = headers
        .get("x-project-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .map(str::to_owned)
        .filter(|s| !s.is_empty());
    let from_query = query_pid.map(str::trim).map(str::to_owned).filter(|s| !s.is_empty());
    let from_body = body
        .and_then(|b| b.get("projectId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .map(str::to_owned)
        .filter(|s| !s.is_empty());

    if let Some(h) = &from_header {
        if let Some(q) = &from_query {
            if h != q {
                return Err(api_err(
                    StatusCode::FORBIDDEN,
                    1414,
                    "请求头 x-project-id 与参数 projectId 不一致",
                    rid,
                ));
            }
        }
        if let Some(b) = &from_body {
            if h != b {
                return Err(api_err(
                    StatusCode::FORBIDDEN,
                    1414,
                    "请求头 x-project-id 与请求体 projectId 不一致",
                    rid,
                ));
            }
        }
    }

    let pid = from_header.or(from_query).or(from_body).ok_or_else(|| {
        api_err(StatusCode::BAD_REQUEST, 1412, "缺少项目上下文 projectId（请提供 x-project-id）", rid.clone())
    })?;
    assert_project_member(pool, user, &pid, rid).await?;
    Ok(pid)
}

/// 校验目标行存在且当前用户有权访问其归属项目（行级 IDOR 防护）。
/// 返回目标行的 projectId（无 projectId 列的模型返回 None）。
pub async fn assert_row_scope(
    pool: &PgPool,
    user: &AuthUser,
    table: &str,
    id: &str,
    has_project_id: bool,
    rid: Option<String>,
) -> Result<Option<String>, ApiError> {
    if has_project_id {
        let row: Option<Option<String>> = sqlx::query_scalar(&format!(
            "SELECT \"projectId\" FROM \"{}\" WHERE id = $1 LIMIT 1",
            table.replace('"', "\"\"")
        ))
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("读取记录失败: {}", e), rid.clone()))?;
        let Some(p) = row else {
            return Err(api_err(StatusCode::NOT_FOUND, 1404, "记录不存在", rid));
        };
        if let Some(pid) = p.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            assert_project_member(pool, user, pid, rid).await?;
        }
        Ok(p)
    } else {
        Ok(None)
    }
}

/// 校验关联外键（如 contractId / settlementId）归属项目一致，防跨项目串联数据。
pub async fn assert_fk_in_project(
    pool: &PgPool,
    table: &str,
    fk_value: Option<&Value>,
    expected_project_id: &str,
    label: &str,
    rid: Option<String>,
) -> Result<(), ApiError> {
    let Some(raw) = fk_value else { return Ok(()) };
    if raw.is_null() {
        return Ok(());
    }
    let Some(id) = raw.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, format!("{} 格式无效", label), rid));
    };
    let proj: Option<Option<String>> = sqlx::query_scalar(&format!(
        "SELECT \"projectId\" FROM \"{}\" WHERE id = $1 LIMIT 1",
        table.replace('"', "\"\"")
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("校验{}归属失败: {}", label, e), rid.clone()))?;
    match proj {
        None => Err(api_err(StatusCode::BAD_REQUEST, 1001, format!("{}不存在", label), rid)),
        Some(Some(p)) if p == expected_project_id => Ok(()),
        Some(Some(_)) => Err(api_err(StatusCode::BAD_REQUEST, 1001, format!("{}不属于当前项目", label), rid)),
        Some(None) => Ok(()),
    }
}

/// 校验用户是否拥有任一权限码。
pub fn has_any_perm(user: &AuthUser, codes: &[&str]) -> bool {
    codes.iter().any(|c| user.has_permission(c))
}

/// 写入操作日志（失败仅记录 tracing，不阻断主业务）。
pub async fn write_operation_log(
    pool: &PgPool,
    user: Option<&AuthUser>,
    module: &str,
    action: &str,
    method: &str,
    url: &str,
    after_data: Option<Value>,
    project_id: Option<&str>,
    rid: Option<String>,
    success: bool,
    message: Option<&str>,
) {
    let id = uuid::Uuid::new_v4().to_string();
    let params = after_data.as_ref().map(|v| v.to_string());
    let after_str = after_data.map(|v| v.to_string());
    if let Err(e) = sqlx::query(
        r#"INSERT INTO "OperationLog" (id, "userId", username, module, action, method, url, params, "afterData", result, message, "projectId", "requestId", "createdAt")
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, CURRENT_TIMESTAMP)"#,
    )
    .bind(&id)
    .bind(user.map(|u| u.user_id.as_str()))
    .bind(user.map(|u| u.username.as_str()))
    .bind(module)
    .bind(action)
    .bind(method)
    .bind(url)
    .bind(params.as_deref())
    .bind(after_str.as_deref())
    .bind(if success { "SUCCESS" } else { "FAIL" })
    .bind(message)
    .bind(project_id)
    .bind(rid.as_deref())
    .execute(pool)
    .await
    {
        tracing::warn!("写入 OperationLog 失败: {}", e);
    }
}
