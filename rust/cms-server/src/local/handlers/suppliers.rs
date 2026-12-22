//! 本地独立模式供应商 CRUD + 下拉选项 + 启停 + 导入导出接口（11 endpoints）。

use super::{
    authenticate_local, encode_rfc5987_disposition, optional_project_id_header, raw_file_response,
    read_single_multipart_file, require_permission, require_project_id,
};
use crate::auth::{request_id_from_headers, ApiError, AuthUser};
use crate::local::store::LocalStore;
use crate::LocalState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::Json;
use cms_domain::entities::Supplier;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

async fn resolve_supplier_scope_pid(
    store: &LocalStore,
    auth: &AuthUser,
    headers: &HeaderMap,
    query_pid: Option<&str>,
    rid: Option<String>,
) -> Result<Option<String>, ApiError> {
    if store.supplier_share_scope().await == "PROJECT" {
        let pid = require_project_id(store, auth, headers, query_pid, rid).await?;
        Ok(Some(pid))
    } else if let Some(pid) = optional_project_id_header(headers, query_pid) {
        if !auth.is_super_admin
            && !store
                .is_project_member(&pid, &auth.user_id)
                .await
                .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        {
            return Err(ApiError::project_not_member(rid));
        }
        Ok(Some(pid))
    } else {
        Ok(None)
    }
}

pub async fn list_suppliers(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["supplier:view"], rid.clone())?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let pid = resolve_supplier_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let keyword = query.get("keyword").map(|s| s.as_str());
    let status = query.get("status").and_then(|s| s.trim().parse::<i64>().ok());
    let (list, total) = state
        .store
        .list_suppliers_full(keyword, status, pid.as_deref(), page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn supplier_options(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(
        &auth,
        &[
            "supplier:view",
            "contract:edit",
            "daily:edit",
            "repayment:edit",
        ],
        rid.clone(),
    )?;
    let pid = resolve_supplier_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let keyword = query.get("keyword").map(|s| s.as_str());
    let list = state
        .store
        .list_supplier_options(pid.as_deref(), keyword)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(list), rid)))
}

pub async fn export_suppliers(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["supplier:view"], rid.clone())?;
    let pid = resolve_supplier_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let bytes = state
        .store
        .export_suppliers_xlsx(pid.as_deref())
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_file_response(
        bytes,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        &encode_rfc5987_disposition("供应商台账.xlsx"),
    ))
}

pub async fn supplier_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["supplier:view"], rid.clone())?;
    let bytes = state
        .store
        .supplier_import_template_xlsx()
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_file_response(
        bytes,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        &encode_rfc5987_disposition("供应商导入模板.xlsx"),
    ))
}

pub async fn get_supplier(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Supplier>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["supplier:view"], rid.clone())?;
    let pid = resolve_supplier_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let s = state
        .store
        .get_supplier_scoped(&id, pid.as_deref())
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("供应商不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(s, rid)))
}

pub async fn create_supplier(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Supplier>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["supplier:edit"], rid.clone())?;
    let pid = resolve_supplier_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let created = state
        .store
        .create_supplier_in_project(&body, pid.as_deref())
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_supplier(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Supplier>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["supplier:edit"], rid.clone())?;
    let pid = resolve_supplier_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    state
        .store
        .get_supplier_scoped(&id, pid.as_deref())
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("供应商不存在", rid.clone()))?;
    let updated = state
        .store
        .update_supplier(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_supplier(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Supplier>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["supplier:edit"], rid.clone())?;
    let pid = resolve_supplier_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    state
        .store
        .get_supplier_scoped(&id, pid.as_deref())
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("供应商不存在", rid.clone()))?;
    let deleted = state
        .store
        .delete_supplier_returning(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(deleted, rid)))
}

pub async fn toggle_supplier(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Supplier>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["supplier:edit"], rid.clone())?;
    let pid = resolve_supplier_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    state
        .store
        .get_supplier_scoped(&id, pid.as_deref())
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("供应商不存在", rid.clone()))?;
    let updated = state
        .store
        .toggle_supplier(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn import_suppliers(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["supplier:edit"], rid.clone())?;
    let pid = resolve_supplier_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let (file_name, bytes) = read_single_multipart_file(multipart, &rid).await?;
    let res = state
        .store
        .validate_or_import_suppliers(&bytes, &file_name, false, pid.as_deref(), Some(&auth.user_id), Some(&auth.username))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn validate_import_suppliers(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["supplier:edit"], rid.clone())?;
    let pid = resolve_supplier_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let (file_name, bytes) = read_single_multipart_file(multipart, &rid).await?;
    let res = state
        .store
        .validate_or_import_suppliers(&bytes, &file_name, true, pid.as_deref(), Some(&auth.user_id), Some(&auth.username))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}
