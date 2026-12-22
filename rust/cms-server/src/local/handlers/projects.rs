//! 本地独立模式项目 CRUD + 成员管理 + 批量导入接口（11 endpoints）。

use super::{
    authenticate_local, encode_rfc5987_disposition, raw_file_response, read_single_multipart_file,
    require_permission,
};
use crate::auth::{request_id_from_headers, ApiError};
use crate::local::store::LocalStore;
use crate::LocalState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::Json;
use cms_domain::entities::Project;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

async fn assert_project_access(
    store: &LocalStore,
    user_id: &str,
    is_super_admin: bool,
    project_id: &str,
    rid: Option<String>,
) -> Result<(), ApiError> {
    if is_super_admin {
        return Ok(());
    }
    let p = store
        .get_project(project_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    if p.is_none() {
        return Err(ApiError::not_found("项目不存在", rid));
    }
    if !store
        .is_project_member(project_id, user_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
    {
        return Err(ApiError::forbidden("无权访问该项目", rid));
    }
    Ok(())
}

pub async fn list_projects(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["project:view"], rid.clone())?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let keyword = query.get("keyword").map(|s| s.as_str());
    let status = query.get("status").map(|s| s.as_str());
    let (list, total) = state
        .store
        .list_projects_scoped(
            keyword,
            status,
            page.page,
            page.page_size,
            Some(&auth.user_id),
            auth.is_super_admin,
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn project_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["project:view"], rid.clone())?;
    let bytes = state
        .store
        .project_import_template_xlsx()
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_file_response(
        bytes,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        &encode_rfc5987_disposition("项目导入模板.xlsx"),
    ))
}

pub async fn get_project(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Project>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["project:view"], rid.clone())?;
    assert_project_access(&state.store, &auth.user_id, auth.is_super_admin, &id, rid.clone())
        .await?;
    let p = state
        .store
        .get_project(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("项目不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(p, rid)))
}

pub async fn create_project(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Project>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["project:edit"], rid.clone())?;
    let created = state
        .store
        .create_project_by_user(&body, Some(&auth.user_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn import_projects(
    State(state): State<LocalState>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["project:edit"], rid.clone())?;
    let (file_name, bytes) = read_single_multipart_file(multipart, &rid).await?;
    let res = state
        .store
        .validate_or_import_projects(&bytes, &file_name, false, Some(&auth.user_id), Some(&auth.username))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn validate_import_projects(
    State(state): State<LocalState>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["project:edit"], rid.clone())?;
    let (file_name, bytes) = read_single_multipart_file(multipart, &rid).await?;
    let res = state
        .store
        .validate_or_import_projects(&bytes, &file_name, true, Some(&auth.user_id), Some(&auth.username))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn update_project(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Project>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["project:edit"], rid.clone())?;
    assert_project_access(&state.store, &auth.user_id, auth.is_super_admin, &id, rid.clone())
        .await?;
    let updated = state
        .store
        .update_project(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_project(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Project>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["project:edit"], rid.clone())?;
    assert_project_access(&state.store, &auth.user_id, auth.is_super_admin, &id, rid.clone())
        .await?;
    let deleted = state
        .store
        .delete_project_returning(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(deleted, rid)))
}

pub async fn list_project_members(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["project:view"], rid.clone())?;
    assert_project_access(&state.store, &auth.user_id, auth.is_super_admin, &id, rid.clone())
        .await?;
    let members = state
        .store
        .list_project_members_raw(&id, false)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!(members),
        rid,
    )))
}

pub async fn add_project_member(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["project:edit"], rid.clone())?;
    assert_project_access(&state.store, &auth.user_id, auth.is_super_admin, &id, rid.clone())
        .await?;
    let target_uid = body
        .get("userId")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("缺少 userId", rid.clone()))?;
    let role_code = body
        .get("roleCode")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("MEMBER");
    let member = state
        .store
        .add_project_member(&id, target_uid, role_code)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!(member),
        rid,
    )))
}

pub async fn remove_project_member(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path((id, user_id)): Path<(String, String)>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["project:edit"], rid.clone())?;
    assert_project_access(&state.store, &auth.user_id, auth.is_super_admin, &id, rid.clone())
        .await?;
    let ok = state
        .store
        .remove_project_member(&id, &user_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}
