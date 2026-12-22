//! 本地独立模式总结算单路由（8 端点，对齐 `final-settlement.controller.ts`）。

use super::{
    authenticate_local, raw_download_response, require_permission, require_project_id,
};
use crate::auth::{request_id_from_headers, ApiError};
use crate::LocalState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use cms_domain::entities::FinalSettlement;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn final_settlement_routes() -> Router<LocalState> {
    Router::new()
        .route("/final-settlements", get(list_final_settlements))
        .route("/final-settlements/generate", post(generate_final_settlement))
        .route(
            "/final-settlements/:id",
            get(get_final_settlement)
                .put(update_final_settlement)
                .delete(delete_final_settlement),
        )
        .route("/final-settlements/:id/export", get(export_final_settlement))
        .route("/final-settlements/:id/items", put(update_final_items))
        .route("/final-settlements/:id/attach", post(attach_final_settlement))
}

async fn list_final_settlements(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["settlement:view"], rid.clone())?;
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
    let (list, total) = state
        .store
        .list_final_settlements(&pid, &query, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

async fn generate_final_settlement(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<FinalSettlement>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["settlement:edit"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let contract_id = body
        .get("contractId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let created = state
        .store
        .generate_final_settlement(contract_id, &pid, Some(&auth.user_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

async fn export_final_settlement(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["settlement:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let (bytes, filename) = state
        .store
        .export_final_settlement_xlsx(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_download_response(
        bytes,
        &filename,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ))
}

async fn get_final_settlement(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<FinalSettlement>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["settlement:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let row = state
        .store
        .get_final_settlement(&id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("总结算单不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(row, rid)))
}

async fn update_final_settlement(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<FinalSettlement>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["settlement:edit"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let updated = state
        .store
        .update_final_settlement(&id, &body, &pid, true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

async fn update_final_items(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<FinalSettlement>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["settlement:edit"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let updated = state
        .store
        .update_final_settlement_items(&id, &body, &pid, true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

async fn attach_final_settlement(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<FinalSettlement>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["settlement:edit"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let url = body.get("url").and_then(|v| v.as_str()).unwrap_or("");
    let file_name = body
        .get("fileName")
        .and_then(|v| v.as_str())
        .unwrap_or("attachment");
    let updated = state
        .store
        .attach_final_settlement(&id, url, file_name, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

async fn delete_final_settlement(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["settlement:edit"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let ok = state
        .store
        .delete_final_settlement(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}
