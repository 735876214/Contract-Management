//! 单据/公文模板管理 + 付款手续单套打输出（6 endpoints）。

use super::{
    authenticate_local, encode_rfc5987_disposition, optional_project_id, optional_project_id_header,
    raw_file_response, require_permission, require_project_id,
};
use crate::auth::{request_id_from_headers, ApiError, AuthUser};
use crate::local::store::LocalStore;
use crate::LocalState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::Json;
use cms_domain::ApiResponse;
use serde_json::{json, Value};
use std::collections::HashMap;

async fn resolve_doc_scope_pid(
    store: &LocalStore,
    auth: &AuthUser,
    headers: &HeaderMap,
    query_pid: Option<&str>,
    rid: Option<String>,
) -> Result<Option<String>, ApiError> {
    if let Some(pid) = optional_project_id_header(headers, query_pid) {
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

async fn ensure_doc_accessible(
    store: &LocalStore,
    auth: &AuthUser,
    tpl_project_id: Option<&str>,
    scope_pid: Option<&str>,
    rid: Option<String>,
) -> Result<(), ApiError> {
    if let Some(tp) = tpl_project_id.filter(|s| !s.is_empty()) {
        if let Some(sp) = scope_pid {
            if tp != sp {
                return Err(ApiError::not_found("单据模板不存在", rid));
            }
        }
        if !auth.is_super_admin
            && !store
                .is_project_member(tp, &auth.user_id)
                .await
                .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        {
            return Err(ApiError::not_found("单据模板不存在", rid));
        }
    }
    Ok(())
}

pub async fn list_doc_templates(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["template:view"], rid.clone())?;
    let pid = optional_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let q = json!({
        "categoryCode": query.get("categoryCode"),
        "category": query.get("category"),
        "keyword": query.get("keyword"),
        "status": query.get("status"),
    });
    let list = state
        .store
        .list_doc_templates(pid.as_deref(), &q)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(list), rid)))
}

pub async fn get_doc_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["template:view"], rid.clone())?;
    let scope_pid = resolve_doc_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let item = state
        .store
        .get_doc_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("单据模板不存在", rid.clone()))?;
    ensure_doc_accessible(
        &state.store,
        &auth,
        item.project_id.as_deref(),
        scope_pid.as_deref(),
        rid.clone(),
    )
    .await?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(item), rid)))
}

pub async fn create_doc_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(mut body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let pid = optional_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    if let Some(obj) = body.as_object_mut() {
        obj.entry("projectId".to_string())
            .or_insert_with(|| pid.map(Value::String).unwrap_or(Value::Null));
    }
    let created = state
        .store
        .create_doc_template(Some(&auth.user_id), &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(created), rid)))
}

pub async fn update_doc_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let scope_pid = resolve_doc_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let existing = state
        .store
        .get_doc_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("单据模板不存在", rid.clone()))?;
    ensure_doc_accessible(
        &state.store,
        &auth,
        existing.project_id.as_deref(),
        scope_pid.as_deref(),
        rid.clone(),
    )
    .await?;
    let updated = state
        .store
        .update_doc_template(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(updated), rid)))
}

pub async fn delete_doc_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let scope_pid = resolve_doc_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let existing = state
        .store
        .get_doc_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("单据模板不存在", rid.clone()))?;
    ensure_doc_accessible(
        &state.store,
        &auth,
        existing.project_id.as_deref(),
        scope_pid.as_deref(),
        rid.clone(),
    )
    .await?;
    let deleted = state
        .store
        .delete_doc_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(deleted), rid)))
}

pub async fn render_payment_procedure(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(procedure_id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["template:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let tpl_id = query.get("templateId").map(|s| s.as_str());
    let (bytes, filename) = state
        .store
        .render_payment_procedure_doc(&pid, &procedure_id, tpl_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_file_response(
        bytes,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        &encode_rfc5987_disposition(&filename),
    ))
}
