//! 采购管理路由（25 个 /api/procurement-tasks/* + 7 个 /api/procurement-templates/* 接口）。

use super::{
    authenticate_local, encode_rfc5987_disposition, raw_file_response, read_single_multipart_file,
    require_permission, require_project_id,
};
use crate::auth::{request_id_from_headers, ApiError, AuthUser};
use crate::local::store::LocalStore;
use crate::LocalState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::Json;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

async fn ensure_task_in_project(
    store: &LocalStore,
    auth: &AuthUser,
    headers: &HeaderMap,
    query_pid: Option<&str>,
    task_id: &str,
    rid: Option<String>,
) -> Result<String, ApiError> {
    let pid = require_project_id(store, auth, headers, query_pid, rid.clone()).await?;
    let task = store
        .get_procurement_task(task_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("采购任务不存在", rid.clone()))?;
    if task.project_id != pid {
        return Err(ApiError::not_found("采购任务不存在", rid));
    }
    Ok(pid)
}

// ---------------- Procurement Tasks ----------------

pub async fn list_tasks(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement:view"], rid.clone())?;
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
        "type": query.get("type"),
        "status": query.get("status"),
        "keyword": query.get("keyword"),
        "preMeetingRequired": query.get("preMeetingRequired"),
        "module": query.get("module"),
        "moduleStatus": query.get("moduleStatus"),
        "publishedFrom": query.get("publishedFrom"),
        "publishedTo": query.get("publishedTo"),
        "taskNo": query.get("taskNo"),
        "content": query.get("content"),
        "search": query.get("search"),
        "meetingFrom": query.get("meetingFrom"),
        "meetingTo": query.get("meetingTo"),
        "host": query.get("host"),
        "procTimeFrom": query.get("procTimeFrom"),
        "procTimeTo": query.get("procTimeTo"),
        "contact": query.get("contact"),
        "openFrom": query.get("openFrom"),
        "openTo": query.get("openTo"),
        "pricingMethod": query.get("pricingMethod"),
    });
    let (list, total) = state
        .store
        .list_procurement_tasks(&pid, &q)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn get_task(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement:view"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let detail = state
        .store
        .get_procurement_task_detail(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(detail, rid)))
}

pub async fn create_task(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let created = state
        .store
        .create_procurement_task(&pid, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_task(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let updated = state
        .store
        .update_procurement_task(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_task(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let ok = state
        .store
        .delete_procurement_task(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

pub async fn get_total_list(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement:view"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .get_procurement_total_list(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn save_total_list(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let items = body
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let data = state
        .store
        .save_procurement_total_list(&id, &items)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn get_framework_explanation(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement:view"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .get_framework_explanation(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn save_framework_explanation(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .save_framework_explanation(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn import_price_compare_to_framework(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .import_price_compare_to_framework(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn reject_result_report(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .reject_result_report(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn get_pre_meeting_minutes(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement:view"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .get_pre_meeting_minutes(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn save_pre_meeting_minutes(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .save_pre_meeting_minutes(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn get_notice(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement:view"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .get_notice(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn save_notice(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .save_notice(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn get_document(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement:view"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .get_document(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn save_document(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .save_document(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn get_task_contract_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement:view"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .get_task_contract_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn get_result_report(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement:view"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .get_result_report(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn save_result_report(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .save_result_report(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn import_result_report(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let (file_name, bytes) = read_single_multipart_file(multipart, &rid).await?;
    let data = state
        .store
        .import_result_report(&id, &bytes, &file_name)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn result_report_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement:view"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let bytes = state
        .store
        .result_report_template_xlsx()
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_file_response(
        bytes,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        &encode_rfc5987_disposition("成交报告报价明细导入模板.xlsx"),
    ))
}

pub async fn get_bidders(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement:view"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .get_bidders(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn save_bidders(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let bidders = body
        .get("bidders")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let data = state
        .store
        .save_bidders(&id, &bidders)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn save_evaluations(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let evals = body
        .get("evaluations")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let data = state
        .store
        .save_evaluations(&id, &evals)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn get_price_compare(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement:view"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .get_price_compare(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn save_price_compare(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .save_price_compare(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn publish_task(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .publish_procurement_task(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn sync_contract_status(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .sync_contract_status(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn delete_module(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path((id, module_key)): Path<(String, String)>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["procurement:edit"], rid.clone())?;
    ensure_task_in_project(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        &id,
        rid.clone(),
    )
    .await?;
    let data = state
        .store
        .delete_procurement_module(&id, &module_key)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

// ---------------- Procurement Templates ----------------

pub async fn list_templates(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement-template:view"], rid.clone())?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let q = json!({
        "page": page.page,
        "pageSize": page.page_size,
        "moduleType": query.get("moduleType"),
        "keyword": query.get("keyword"),
        "status": query.get("status").and_then(|s| s.parse::<i64>().ok()),
    });
    let (list, total) = state
        .store
        .list_procurement_templates(&q)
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
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement-template:view"], rid.clone())?;
    let item = state
        .store
        .get_procurement_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("采购模板不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(item), rid)))
}

pub async fn create_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["procurement-template:edit"], rid.clone())?;
    let created = state
        .store
        .create_procurement_template(Some(&auth.user_id), &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["procurement-template:edit"], rid.clone())?;
    let updated = state
        .store
        .update_procurement_template(&id, Some(&auth.user_id), &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(updated), rid)))
}

pub async fn list_template_versions(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["procurement-template:view"], rid.clone())?;
    let versions = state
        .store
        .list_procurement_template_versions(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(versions), rid)))
}

pub async fn rollback_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["procurement-template:edit"], rid.clone())?;
    let version_id = body
        .get("versionId")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("缺少 versionId", rid.clone()))?;
    let updated = state
        .store
        .rollback_procurement_template(&id, version_id, Some(&auth.user_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(updated), rid)))
}

pub async fn delete_template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["procurement-template:edit"], rid.clone())?;
    let ok = state
        .store
        .delete_procurement_template(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}
