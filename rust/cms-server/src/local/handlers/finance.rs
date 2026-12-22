//! 资金费用台账（合同资金参数、保理费用、逾期利息主子表）HTTP 路由处理器。

use super::{authenticate_local, require_permission, require_project_id, xlsx_response};
use crate::auth::{request_id_from_headers, ApiError};
use crate::local::store::all_payment_modes_json;
use crate::LocalState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::Json;
use cms_domain::entities::{FactoringCost, OverduePayable, OverduePayment};
use cms_domain::ApiResponse;
use serde_json::{json, Value};
use std::collections::HashMap;

pub async fn get_contract_params(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(contract_id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["finance:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let res = state
        .store
        .get_contract_params(&project_id, &contract_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn update_contract_params(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(contract_id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["finance:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let res = state
        .store
        .update_contract_params(&project_id, &contract_id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn list_factoring_costs(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["finance:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let contract_id = query.get("contractId").map(String::as_str);
    let (contract, list, total, totals) = state
        .store
        .list_factoring_costs_full(&project_id, contract_id, &query)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "contract": contract,
            "list": list,
            "total": total,
            "totals": totals,
        }),
        rid,
    )))
}

pub async fn export_factoring_costs(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["finance:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let contract_id = query.get("contractId").map(String::as_str);
    let (bytes, filename) = state
        .store
        .export_factoring_xlsx(&project_id, contract_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid))?;
    Ok(xlsx_response(&filename, bytes))
}

pub async fn create_factoring_cost(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<FactoringCost>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["finance:edit"], rid.clone())?;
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
        .create_factoring_cost(&project_id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_factoring_cost(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<FactoringCost>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["finance:edit"], rid.clone())?;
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
        .update_factoring_cost(&project_id, &id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_factoring_cost(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["finance:edit"], rid.clone())?;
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
        .delete_factoring_cost(&project_id, &id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

pub async fn payment_modes(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["finance:view"], rid.clone())?;
    Ok(Json(ApiResponse::ok_with_request_id(
        all_payment_modes_json(),
        rid,
    )))
}

pub async fn list_overdue_interests(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["finance:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let contract_id = query.get("contractId").map(String::as_str);
    let (contract, list, total, stats) = state
        .store
        .list_overdue_payables_full(&project_id, contract_id, &query)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "contract": contract,
            "list": list,
            "total": total,
            "stats": stats,
        }),
        rid,
    )))
}

pub async fn export_overdue_interests(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["finance:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let contract_id = query.get("contractId").map(String::as_str);
    let (bytes, filename) = state
        .store
        .export_overdue_xlsx(&project_id, contract_id, &query)
        .await
        .map_err(|e| ApiError::from_domain(e, rid))?;
    Ok(xlsx_response(&filename, bytes))
}

pub async fn preview_overdue_interests(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["finance:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let res = state
        .store
        .preview_overdue(&project_id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn generate_overdue_interests(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Vec<OverduePayable>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["finance:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let res = state
        .store
        .generate_overdue_rows(&project_id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn create_overdue_interest(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Vec<OverduePayable>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["finance:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let res = state
        .store
        .create_overdue(&project_id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn update_overdue_interest(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<OverduePayable>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["finance:edit"], rid.clone())?;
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
        .update_overdue(&project_id, &id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_overdue_interest(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["finance:edit"], rid.clone())?;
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
        .delete_overdue(&project_id, &id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

pub async fn list_overdue_payments(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["finance:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let contract_id = query.get("contractId").map(String::as_str).unwrap_or("");
    let (contract, list) = state
        .store
        .list_overdue_payments_full(&project_id, contract_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "contract": contract,
            "list": list,
        }),
        rid,
    )))
}

pub async fn create_overdue_payment(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<OverduePayment>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["finance:edit"], rid.clone())?;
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
        .create_overdue_payment(&project_id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_overdue_payment(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<OverduePayment>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["finance:edit"], rid.clone())?;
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
        .update_overdue_payment(&project_id, &id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_overdue_payment(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["finance:edit"], rid.clone())?;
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
        .delete_overdue_payment(&project_id, &id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}
