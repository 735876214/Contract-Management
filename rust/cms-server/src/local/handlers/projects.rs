//! 本地独立模式项目 CRUD 接口。

use super::authenticate_local;
use crate::auth::{request_id_from_headers, ApiError};
use crate::LocalState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::Json;
use cms_domain::entities::Project;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

pub async fn list_projects(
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
    let keyword = query.get("keyword").map(|s| s.as_str());
    let status = query.get("status").map(|s| s.as_str());
    let (list, total) = state
        .store
        .list_projects(keyword, status, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn get_project(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Project>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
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
    let _auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    let created = state
        .store
        .create_project(&body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_project(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Project>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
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
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    let ok = state
        .store
        .delete_project(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    if !ok {
        return Err(ApiError::not_found("项目不存在", rid));
    }
    Ok(Json(ApiResponse::ok_with_request_id(true, rid)))
}
