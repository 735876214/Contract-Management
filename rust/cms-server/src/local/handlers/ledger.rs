//! 合同台账 HTTP 路由处理器。

use super::{authenticate_local, require_permission, require_project_id, xlsx_response};
use crate::auth::{request_id_from_headers, ApiError};
use crate::LocalState;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::Json;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

pub async fn list_ledger_contracts(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ledger:view", "contract:view"], rid.clone())?;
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
        .list_ledger_contracts_page(&project_id, &query, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let columns = state
        .store
        .get_ledger_columns()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "list": list,
            "total": total,
            "page": page.page,
            "pageSize": page.page_size,
            "columns": columns,
        }),
        rid,
    )))
}

pub async fn get_ledger_columns(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Vec<Value>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ledger:view", "contract:view"], rid.clone())?;
    let cols = state
        .store
        .get_ledger_columns()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(cols, rid)))
}

pub async fn save_ledger_columns(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Vec<Value>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["ledger:view", "contract:view"], rid.clone())?;
    let cols = state
        .store
        .save_ledger_columns(&body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(cols, rid)))
}

pub async fn get_ledger_summary(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ledger:view", "contract:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let summary = state
        .store
        .get_ledger_summary(&project_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(summary, rid)))
}

pub async fn export_ledger(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ledger:view", "contract:view"], rid.clone())?;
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
        .export_ledger_xlsx(&project_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid))?;
    Ok(xlsx_response("contract-ledger.xlsx", bytes))
}
