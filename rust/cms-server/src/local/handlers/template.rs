//! 合同模板 + 条款库 + 向导生成接口（15 endpoints）。

use super::{
    authenticate_local, optional_project_id_header, read_single_multipart_file, require_permission,
    require_project_id,
};
use crate::auth::{request_id_from_headers, ApiError, AuthUser};
use crate::local::store::{now_ms, safe_join, FileRecord};
use crate::LocalState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::Json;
use chrono::Utc;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

async fn resolve_tpl_scope_pid(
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

async fn ensure_tpl_accessible(
    store: &LocalStore,
    auth: &AuthUser,
    tpl_project_id: Option<&str>,
    scope_pid: Option<&str>,
    not_found_msg: &'static str,
    rid: Option<String>,
) -> Result<(), ApiError> {
    if let Some(tp) = tpl_project_id.filter(|s| !s.is_empty()) {
        if let Some(sp) = scope_pid {
            if tp != sp {
                return Err(ApiError::not_found(not_found_msg, rid));
            }
        }
        if !auth.is_super_admin
            && !store
                .is_project_member(tp, &auth.user_id)
                .await
                .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        {
            return Err(ApiError::not_found(not_found_msg, rid));
        }
    }
    Ok(())
}

use crate::local::store::LocalStore;

pub async fn list_templates(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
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
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let q = json!({
        "page": page.page,
        "pageSize": page.page_size,
        "categoryCode": query.get("categoryCode"),
        "keyword": query.get("keyword"),
        "status": query.get("status").and_then(|s| s.parse::<i64>().ok()),
        "includeHistory": query.get("includeHistory"),
    });
    let (list, total) = state
        .store
        .list_contract_templates(Some(&pid), &q)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn get_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["template:view"], rid.clone())?;
    let scope_pid = resolve_tpl_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let tpl = state
        .store
        .get_contract_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("合同模板不存在", rid.clone()))?;
    ensure_tpl_accessible(
        &state.store,
        &auth,
        tpl.project_id.as_deref(),
        scope_pid.as_deref(),
        "合同模板不存在",
        rid.clone(),
    )
    .await?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(tpl), rid)))
}

pub async fn create_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let pid = resolve_tpl_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let created = state
        .store
        .create_contract_template(pid.as_deref(), Some(&auth.user_id), &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(created), rid)))
}

pub async fn update_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let scope_pid = resolve_tpl_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let existing = state
        .store
        .get_contract_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("合同模板不存在", rid.clone()))?;
    ensure_tpl_accessible(
        &state.store,
        &auth,
        existing.project_id.as_deref(),
        scope_pid.as_deref(),
        "合同模板不存在",
        rid.clone(),
    )
    .await?;
    let updated = state
        .store
        .update_contract_template(&id, Some(&auth.user_id), &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(updated), rid)))
}

pub async fn delete_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let scope_pid = resolve_tpl_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let existing = state
        .store
        .get_contract_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("合同模板不存在", rid.clone()))?;
    ensure_tpl_accessible(
        &state.store,
        &auth,
        existing.project_id.as_deref(),
        scope_pid.as_deref(),
        "合同模板不存在",
        rid.clone(),
    )
    .await?;
    let deleted = state
        .store
        .delete_contract_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(deleted), rid)))
}

pub async fn toggle_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let scope_pid = resolve_tpl_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let existing = state
        .store
        .get_contract_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("合同模板不存在", rid.clone()))?;
    ensure_tpl_accessible(
        &state.store,
        &auth,
        existing.project_id.as_deref(),
        scope_pid.as_deref(),
        "合同模板不存在",
        rid.clone(),
    )
    .await?;
    let updated = state
        .store
        .toggle_contract_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(updated), rid)))
}

pub async fn list_versions(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["template:view"], rid.clone())?;
    let scope_pid = resolve_tpl_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let existing = state
        .store
        .get_contract_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("合同模板不存在", rid.clone()))?;
    ensure_tpl_accessible(
        &state.store,
        &auth,
        existing.project_id.as_deref(),
        scope_pid.as_deref(),
        "合同模板不存在",
        rid.clone(),
    )
    .await?;
    let versions = state
        .store
        .list_contract_template_versions(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(versions), rid)))
}

pub async fn rollback_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let scope_pid = resolve_tpl_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let existing = state
        .store
        .get_contract_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("合同模板不存在", rid.clone()))?;
    ensure_tpl_accessible(
        &state.store,
        &auth,
        existing.project_id.as_deref(),
        scope_pid.as_deref(),
        "合同模板不存在",
        rid.clone(),
    )
    .await?;
    let target_id = body
        .get("targetId")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("缺少 targetId", rid.clone()))?;
    let target = state
        .store
        .get_contract_template(target_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("目标版本模板不存在", rid.clone()))?;
    ensure_tpl_accessible(
        &state.store,
        &auth,
        target.project_id.as_deref(),
        scope_pid.as_deref(),
        "目标版本模板不存在",
        rid.clone(),
    )
    .await?;
    let updated = state
        .store
        .rollback_contract_template(&id, target_id, Some(&auth.user_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(updated), rid)))
}

pub async fn upload_word_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let scope_pid = resolve_tpl_scope_pid(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let tpl = state
        .store
        .get_contract_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("合同模板不存在", rid.clone()))?;
    ensure_tpl_accessible(
        &state.store,
        &auth,
        tpl.project_id.as_deref(),
        scope_pid.as_deref(),
        "合同模板不存在",
        rid.clone(),
    )
    .await?;
    let (file_name, bytes) = read_single_multipart_file(multipart, &rid).await?;
    if !file_name.to_ascii_lowercase().ends_with(".docx") {
        return Err(ApiError::bad_request("仅支持上传 .docx Word 模板文件", rid));
    }
    let month = Utc::now().format("%Y-%m").to_string();
    let safe_name = format!(
        "{}-{}.docx",
        now_ms(),
        &Uuid::new_v4().simple().to_string()[..8]
    );
    let key = match &tpl.project_id {
        Some(pid) if !pid.is_empty() => format!("p/{}/{}/{}", pid, month, safe_name),
        _ => format!("{}/{}", month, safe_name),
    };
    let Some(abs) = safe_join(&state.store.files_dir, &key) else {
        return Err(ApiError::bad_request("非法存储键", rid));
    };
    if let Some(parent) = abs.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| ApiError::internal(format!("创建目录失败: {}", e), rid.clone()))?;
    }
    tokio::fs::write(&abs, &bytes)
        .await
        .map_err(|e| ApiError::internal(format!("写入模板文件失败: {}", e), rid.clone()))?;
    let rec = FileRecord {
        storage_key: key.clone(),
        project_id: tpl.project_id.clone(),
        file_name: file_name.clone(),
        size: bytes.len() as i64,
        content_type: Some(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document".to_string(),
        ),
        local_path: key.clone(),
        s3_etag: None,
        sync_state: "LOCAL_ONLY".into(),
    };
    state
        .store
        .insert_file(&rec)
        .await
        .map_err(|e| ApiError::internal(format!("记录文件元数据失败: {}", e), rid.clone()))?;
    let updated = state
        .store
        .attach_word_template(&id, Some(&auth.user_id), &key, &file_name)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(updated), rid)))
}

pub async fn list_clauses(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["template:view"], rid.clone())?;
    let q = json!({
        "categoryCode": query.get("categoryCode"),
        "type": query.get("type"),
        "keyword": query.get("keyword"),
    });
    let list = state
        .store
        .list_clauses(&q)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(list), rid)))
}

pub async fn create_clause(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let created = state
        .store
        .create_clause(Some(&auth.user_id), &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(created), rid)))
}

pub async fn update_clause(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let updated = state
        .store
        .update_clause(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(updated), rid)))
}

pub async fn delete_clause(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let deleted = state
        .store
        .delete_clause(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(deleted), rid)))
}

pub async fn guide_categories(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["template:view"], rid.clone())?;
    let q = json!({
        "isFramework": query.get("isFramework"),
        "isSupplement": query.get("isSupplement"),
        "contractType": query.get("contractType"),
    });
    let cats = state
        .store
        .guide_categories(&q)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(cats), rid)))
}

pub async fn guide_generate(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["template:edit"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let out = state
        .store
        .guide_generate(&pid, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(out, rid)))
}
