//! 本地独立模式收领单路由（13 端点，对齐 `receipt-order.controller.ts`）。

use super::{authenticate_local, require_permission, require_project_id};
use crate::auth::{request_id_from_headers, ApiError};
use crate::LocalState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::routing::{get, post};
use axum::{Json, Router};
use cms_domain::entities::ReceiptOrder;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn receipt_order_routes() -> Router<LocalState> {
    Router::new()
        .route(
            "/receipt-orders",
            get(list_receipt_orders).post(create_receipt_order),
        )
        .route("/receipt-orders/next-no", get(next_no))
        .route("/receipt-orders/contract-materials", get(contract_materials))
        .route("/receipt-orders/party-options", get(party_options))
        .route(
            "/receipt-orders/receiving-unit-options",
            get(receiving_unit_options),
        )
        .route(
            "/receipt-orders/subcontractor-contracts",
            get(subcontractor_contracts),
        )
        .route("/receipt-orders/supplier-contracts", get(supplier_contracts))
        .route(
            "/receipt-orders/subcontractor-materials",
            get(subcontractor_materials),
        )
        .route(
            "/receipt-orders/:id",
            get(get_receipt_order)
                .put(update_receipt_order)
                .delete(delete_receipt_order),
        )
        .route("/receipt-orders/:id/push", post(push_receipt_order))
}

async fn list_receipt_orders(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["receipt:view"], rid.clone())?;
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
        .list_receipt_orders(&pid, &query, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

async fn next_no(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["receipt:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let res = state
        .store
        .next_receipt_order_no(&pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn contract_materials(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["receipt:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let cid = query.get("contractId").map(|s| s.as_str()).unwrap_or("");
    let res = state
        .store
        .load_receipt_contract_materials(cid, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn party_options(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["receipt:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let res = state
        .store
        .receipt_party_options(&pid, query.get("keyword").map(|s| s.as_str()))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn receiving_unit_options(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["receipt:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let res = state
        .store
        .receipt_receiving_unit_options(&pid, query.get("keyword").map(|s| s.as_str()))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn subcontractor_contracts(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Vec<Value>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["receipt:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let sub_id = query.get("subcontractorId").map(|s| s.as_str()).unwrap_or("");
    let res = state
        .store
        .subcontractor_contracts(sub_id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn supplier_contracts(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Vec<Value>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["receipt:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let sup_id = query.get("supplierId").map(|s| s.as_str()).unwrap_or("");
    let res = state
        .store
        .supplier_contracts(sup_id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn subcontractor_materials(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["receipt:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let sub_id = query.get("subcontractorId").map(|s| s.as_str()).unwrap_or("");
    let res = state
        .store
        .subcontractor_materials(sub_id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn get_receipt_order(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<ReceiptOrder>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["receipt:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let order = state
        .store
        .get_receipt_order(&id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("收领单不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(order, rid)))
}

async fn create_receipt_order(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<ReceiptOrder>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["receipt:edit"], rid.clone())?;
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
        .create_receipt_order(&body, &pid, Some(&auth.user_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

async fn update_receipt_order(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<ReceiptOrder>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["receipt:edit"], rid.clone())?;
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
        .update_receipt_order(&id, &body, &pid, true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

async fn push_receipt_order(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["receipt:edit"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let res = state
        .store
        .repush_receipt_order(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn delete_receipt_order(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["receipt:edit"], rid.clone())?;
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
        .delete_receipt_order(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}
