//! 本地独立模式结算单与结算台账路由（21 端点，对齐 `settlement.controller.ts`）。

use super::{
    authenticate_local, raw_download_response, require_permission, require_project_id,
};
use crate::auth::{request_id_from_headers, ApiError};
use crate::LocalState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use cms_domain::entities::{Settlement, SettlementLedger};
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn settlement_routes() -> Router<LocalState> {
    Router::new()
        .route("/settlements", get(list_settlements).post(create_settlement))
        .route("/settlements/ledger", get(list_ledger).post(create_ledger))
        .route("/settlements/ledger/export", get(export_ledger))
        .route("/settlements/ledger/template", get(template_ledger))
        .route("/settlements/ledger/import", post(import_ledger))
        .route(
            "/settlements/ledger/import/validate",
            post(import_ledger_validate),
        )
        .route("/settlements/ledger/refresh", post(refresh_ledger))
        .route(
            "/settlements/ledger/:id",
            get(get_ledger).put(update_ledger).delete(delete_ledger),
        )
        .route("/settlements/generate/preview", get(preview_generate))
        .route("/settlements/generate", post(generate_settlements))
        .route("/settlements/compliance-sheet", get(compliance_sheet))
        .route(
            "/settlements/:id",
            get(get_settlement)
                .put(update_settlement)
                .delete(delete_settlement),
        )
        .route(
            "/settlements/:id/items/from-receipts",
            get(preview_items_from_receipts).post(rebuild_items_from_receipts),
        )
        .route("/settlements/:id/reject", post(reject_settlement))
}

async fn list_settlements(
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
        .list_settlements(&pid, &query, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

async fn list_ledger(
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
        .list_settlement_ledgers(&pid, &query, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

async fn export_ledger(
    State(state): State<LocalState>,
    headers: HeaderMap,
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
    let bytes = state
        .store
        .export_settlement_ledger_xlsx(&pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_download_response(
        bytes,
        "settlement-ledger.xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ))
}

async fn template_ledger(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["settlement:view"], rid.clone())?;
    let _pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let (bytes, filename) = state
        .store
        .ledger_template_xlsx()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_download_response(
        bytes,
        &filename,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ))
}

async fn extract_multipart_file(
    multipart: &mut Multipart,
    rid: Option<String>,
) -> Result<Option<(Vec<u8>, String)>, ApiError> {
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("解析导入表单失败: {}", e), rid.clone()))?
    {
        if let Some(name) = field.file_name().map(|s| s.to_string()) {
            let bytes = field
                .bytes()
                .await
                .map_err(|e| ApiError::bad_request(format!("读取导入文件失败: {}", e), rid.clone()))?;
            if bytes.len() > 50 * 1024 * 1024 {
                return Err(ApiError::bad_request("导入文件不能超过 50MB", rid));
            }
            return Ok(Some((bytes.to_vec(), name)));
        }
    }
    Ok(None)
}

async fn import_ledger(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    mut multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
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
    let Some((bytes, file_name)) = extract_multipart_file(&mut multipart, rid.clone()).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({ "created": 0, "errors": ["未上传文件"] }),
            rid,
        )));
    };
    let res = state
        .store
        .import_ledger(
            &bytes,
            &file_name,
            &pid,
            false,
            query.get("mode").map(|s| s.as_str()),
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn import_ledger_validate(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    mut multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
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
    let Some((bytes, file_name)) = extract_multipart_file(&mut multipart, rid.clone()).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({ "total": 0, "created": 0, "updated": 0, "errors": [{ "row": 0, "message": "未上传文件" }], "valid": false }),
            rid,
        )));
    };
    let res = state
        .store
        .import_ledger(
            &bytes,
            &file_name,
            &pid,
            true,
            query.get("mode").map(|s| s.as_str()),
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn refresh_ledger(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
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
    let res = state
        .store
        .refresh_ledger(&pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn preview_generate(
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
    let res = state
        .store
        .preview_previous_period(&pid, query.get("refDate").map(|s| s.as_str()))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn generate_settlements(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    body: Option<Json<Value>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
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
    let body_val = body.map(|b| b.0).unwrap_or(Value::Null);
    let ref_date = body_val.get("refDate").and_then(|v| v.as_str());
    let contract_id = body_val.get("contractId").and_then(|v| v.as_str());
    let res = state
        .store
        .generate_for_period(&pid, ref_date, contract_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn compliance_sheet(
    State(state): State<LocalState>,
    headers: HeaderMap,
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
    let cid = query.get("contractId").map(|s| s.as_str()).unwrap_or("");
    let year = query.get("year").and_then(|s| s.parse::<i64>().ok());
    let month = query.get("month").and_then(|s| s.parse::<i64>().ok());
    let bytes = state
        .store
        .export_compliance_sheet_xlsx(cid, &pid, year, month)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_download_response(
        bytes,
        "月度结算单合规性检查表.xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ))
}

async fn get_ledger(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<SettlementLedger>>, ApiError> {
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
        .get_settlement_ledger(&id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("结算台账记录不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(row, rid)))
}

async fn create_ledger(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<SettlementLedger>>, ApiError> {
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
    let created = state
        .store
        .create_settlement_ledger(&body, &pid, false)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

async fn update_ledger(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<SettlementLedger>>, ApiError> {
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
        .update_settlement_ledger(&id, &body, &pid, true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

async fn delete_ledger(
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
        .remove_settlement_ledger(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

async fn get_settlement(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Settlement>>, ApiError> {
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
        .get_settlement(&id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("结算单不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(row, rid)))
}

async fn create_settlement(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Settlement>>, ApiError> {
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
    let created = state
        .store
        .create_settlement(&body, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

async fn update_settlement(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Settlement>>, ApiError> {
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
        .update_settlement(&id, &body, &pid, true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

async fn preview_items_from_receipts(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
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
    let res = state
        .store
        .preview_items_from_receipts(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn rebuild_items_from_receipts(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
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
    let res = state
        .store
        .rebuild_items_from_receipts(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn reject_settlement(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    body: Option<Json<Value>>,
) -> Result<Json<ApiResponse<Settlement>>, ApiError> {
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
    let version = body.and_then(|b| b.0.get("version").and_then(|v| v.as_i64()));
    let res = state
        .store
        .reject_settlement(&id, &pid, version)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn delete_settlement(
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
        .delete_settlement(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}
