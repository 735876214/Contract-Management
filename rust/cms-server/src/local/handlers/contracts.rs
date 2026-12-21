//! 本地独立模式合同 CRUD 接口。

use super::authenticate_local;
use crate::auth::{request_id_from_headers, ApiError};
use crate::LocalState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::Json;
use cms_domain::entities::Contract;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

pub async fn list_contracts(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let header_pid = headers.get("x-project-id").and_then(|v| v.to_str().ok());
    let project_id = query.get("projectId").map(|s| s.as_str()).or(header_pid);
    let (list, total) = state
        .store
        .list_contracts(
            project_id,
            query.get("keyword").map(|s| s.as_str()),
            page.page,
            page.page_size,
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn get_contract(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Contract>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    let c = state
        .store
        .get_contract(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("合同不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(c, rid)))
}

pub async fn create_contract(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Contract>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    let header_pid = headers.get("x-project-id").and_then(|v| v.to_str().ok());
    let created = state
        .store
        .create_contract(&body, header_pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_contract(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Contract>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    let updated = state
        .store
        .update_contract(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_contract(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    let ok = state
        .store
        .delete_contract(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    if !ok {
        return Err(ApiError::not_found("合同不存在", rid));
    }
    Ok(Json(ApiResponse::ok_with_request_id(true, rid)))
}
