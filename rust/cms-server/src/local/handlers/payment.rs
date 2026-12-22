//! 付款记录 HTTP 路由处理器。

use super::{
    authenticate_local, no_file_import_result, no_file_import_result_legacy_no_update,
    read_single_upload, require_permission, require_project_id, xlsx_response,
};
use crate::auth::{request_id_from_headers, ApiError};
use crate::LocalState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::Json;
use cms_domain::entities::PaymentRecord;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

pub async fn list_payment_records(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["payment:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let page = paginate(
        query.get("page").map(String::as_str),
        query.get("pageSize").map(String::as_str),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let (list, total) = state
        .store
        .list_payment_records_page(&project_id, &query, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn export_payment_records(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["payment:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let bytes = state
        .store
        .export_payment_records_xlsx(&project_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid))?;
    Ok(xlsx_response("payment-records.xlsx", bytes))
}

pub async fn template_payment_records(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["payment:view"], rid.clone())?;
    let _project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let bytes = state
        .store
        .template_payment_records_xlsx()
        .await
        .map_err(|e| ApiError::from_domain(e, rid))?;
    Ok(xlsx_response("payment-records-template.xlsx", bytes))
}

pub async fn import_payment_records(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["payment:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let Some((file_name, bytes)) = read_single_upload(multipart, rid.clone()).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            no_file_import_result_legacy_no_update(),
            rid,
        )));
    };
    let res = state
        .store
        .import_payment_records(&project_id, &bytes, &file_name, false)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn validate_import_payment_records(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["payment:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let Some((file_name, bytes)) = read_single_upload(multipart, rid.clone()).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            no_file_import_result(),
            rid,
        )));
    };
    let res = state
        .store
        .import_payment_records(&project_id, &bytes, &file_name, true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn create_payment_record(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<PaymentRecord>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["payment:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let created = state
        .store
        .create_payment_record(&project_id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_payment_record(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<PaymentRecord>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["payment:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let updated = state
        .store
        .update_payment_record(&project_id, &id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_payment_record(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["payment:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let ok = state
        .store
        .delete_payment_record(&project_id, &id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}
