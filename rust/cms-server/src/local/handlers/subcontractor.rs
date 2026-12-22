//! 本地分包商库 HTTP 接口。

use super::{
    authenticate_local, extract_multipart_file, no_file_import_result,
    no_file_import_result_legacy, optional_project_id, raw_download_response, require_permission,
    require_project_id,
};
use crate::auth::{request_id_from_headers, ApiError};
use crate::LocalState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::Json;
use cms_domain::{paginate, ApiResponse, DomainError};
use serde_json::{json, Value};
use std::collections::HashMap;

const XLSX_MIME: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

fn map_domain_err(e: DomainError, rid: Option<String>) -> ApiError {
    match e {
        DomainError::ProjectRequired(_) => ApiError::project_context_missing(rid),
        other => ApiError::from_domain(other, rid),
    }
}

pub async fn list(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["subcontractor:view"], rid.clone())?;
    let project_id = require_project_id(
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
    let status = query
        .get("status")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<i64>().ok());
    let (list, total) = state
        .store
        .list_subcontractors(
            Some(&project_id),
            query.get("keyword").map(|s| s.as_str()),
            status,
            page.page,
            page.page_size,
        )
        .await
        .map_err(|e| map_domain_err(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn options(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(
        &auth,
        &["subcontractor:view", "receipt:edit", "contract:edit", "labor:edit"],
        rid.clone(),
    )?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let list = state
        .store
        .subcontractor_options(
            Some(&project_id),
            query.get("keyword").map(|s| s.as_str()),
        )
        .await
        .map_err(|e| map_domain_err(e, rid.clone()))?;
    let v = serde_json::to_value(list).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn export(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["subcontractor:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let bytes = state
        .store
        .export_subcontractors(Some(&project_id))
        .await
        .map_err(|e| map_domain_err(e, rid.clone()))?;
    Ok(raw_download_response(bytes, "subcontractors.xlsx", XLSX_MIME))
}

pub async fn template(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["subcontractor:view"], rid.clone())?;
    let bytes = state
        .store
        .template_subcontractors()
        .await
        .map_err(|e| map_domain_err(e, rid.clone()))?;
    Ok(raw_download_response(bytes, "subcontractors-template.xlsx", XLSX_MIME))
}

pub async fn get(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["subcontractor:view"], rid.clone())?;
    let project_id = optional_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let found = state
        .store
        .get_subcontractor(&id, project_id.as_deref())
        .await
        .map_err(|e| map_domain_err(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("分包商不存在", rid.clone()))?;
    let v = serde_json::to_value(found).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn create(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["subcontractor:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let created = state
        .store
        .create_subcontractor(&body, Some(&project_id))
        .await
        .map_err(|e| map_domain_err(e, rid.clone()))?;
    let v = serde_json::to_value(created).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn update(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["subcontractor:edit"], rid.clone())?;
    let project_id = optional_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let updated = state
        .store
        .update_subcontractor(&id, &body, project_id.as_deref())
        .await
        .map_err(|e| map_domain_err(e, rid.clone()))?;
    let v = serde_json::to_value(updated).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn remove(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["subcontractor:edit"], rid.clone())?;
    let project_id = optional_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let ok = state
        .store
        .remove_subcontractor(&id, project_id.as_deref())
        .await
        .map_err(|e| map_domain_err(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

pub async fn toggle(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["subcontractor:edit"], rid.clone())?;
    let project_id = optional_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let updated = state
        .store
        .toggle_subcontractor(&id, project_id.as_deref())
        .await
        .map_err(|e| map_domain_err(e, rid.clone()))?;
    let v = serde_json::to_value(updated).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn import(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["subcontractor:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let Some((file_name, bytes)) = extract_multipart_file(multipart, &rid).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            no_file_import_result_legacy(),
            rid,
        )));
    };
    let outcome = state
        .store
        .import_subcontractors(&bytes, &file_name, Some(&project_id), false)
        .await
        .map_err(|e| map_domain_err(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(outcome, rid)))
}

pub async fn import_validate(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["subcontractor:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let Some((file_name, bytes)) = extract_multipart_file(multipart, &rid).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            no_file_import_result(),
            rid,
        )));
    };
    let outcome = state
        .store
        .import_subcontractors(&bytes, &file_name, Some(&project_id), true)
        .await
        .map_err(|e| map_domain_err(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(outcome, rid)))
}
