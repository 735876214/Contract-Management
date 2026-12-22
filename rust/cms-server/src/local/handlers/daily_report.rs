//! 本地独立模式总日报表路由（12 端点，对齐 `daily-report.controller.ts`）。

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
use cms_domain::entities::DailyReport;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn daily_report_routes() -> Router<LocalState> {
    Router::new()
        .route("/daily-reports", get(list_daily_reports).post(create_daily_report))
        .route("/daily-reports/material-types", get(material_types))
        .route("/daily-reports/export", get(export_daily_reports))
        .route("/daily-reports/contract-settled-qty", get(contract_settled_qty))
        .route("/daily-reports/unconfirmed-summary", get(unconfirmed_summary))
        .route("/daily-reports/confirm", post(confirm_daily_reports))
        .route("/daily-reports/import", post(import_daily_reports))
        .route("/daily-reports/import/validate", post(import_daily_reports_validate))
        .route(
            "/daily-reports/:id",
            get(get_daily_report)
                .put(update_daily_report)
                .delete(delete_daily_report),
        )
}

async fn list_daily_reports(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["daily:view"], rid.clone())?;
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
        .list_daily_reports(&pid, &query, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

async fn material_types(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Vec<Value>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["daily:view"], rid.clone())?;
    let list = state
        .store
        .daily_material_types(query.get("category").map(|s| s.as_str()))
        .await;
    Ok(Json(ApiResponse::ok_with_request_id(list, rid)))
}

async fn export_daily_reports(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["daily:view"], rid.clone())?;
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
        .export_daily_reports_xlsx(&pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_download_response(
        bytes,
        "daily-reports.xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ))
}

async fn contract_settled_qty(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Vec<Value>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["daily:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let cid = query.get("contractId").map(|s| s.as_str()).unwrap_or("");
    let list = state
        .store
        .contract_settled_qty(cid, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(list, rid)))
}

async fn unconfirmed_summary(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["daily:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let cid = query.get("contractId").map(|s| s.as_str()).unwrap_or("");
    let summary = state
        .store
        .unconfirmed_summary(cid, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(summary, rid)))
}

async fn get_daily_report(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<DailyReport>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["daily:view"], rid.clone())?;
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
        .get_daily_report(&id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("日报不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(row, rid)))
}

async fn create_daily_report(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<DailyReport>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["daily:edit"], rid.clone())?;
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
        .create_daily_report(&body, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

async fn update_daily_report(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<DailyReport>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["daily:edit"], rid.clone())?;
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
        .update_daily_report(&id, &body, &pid, true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

async fn confirm_daily_reports(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["daily:edit"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let single_id = body.get("id").and_then(|v| v.as_str());
    let ids: Vec<String> = body
        .get("ids")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let action = body.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let remark = body.get("remark").and_then(|v| v.as_str());
    let res = state
        .store
        .confirm_daily_reports(
            single_id,
            &ids,
            action,
            &pid,
            Some(&auth.username),
            remark,
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn delete_daily_report(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["daily:edit"], rid.clone())?;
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
        .delete_daily_report(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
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

async fn import_daily_reports(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    mut multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["daily:edit"], rid.clone())?;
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
        .import_daily_reports(&bytes, &file_name, &pid, false)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn import_daily_reports_validate(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    mut multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["daily:edit"], rid.clone())?;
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
        .import_daily_reports(&bytes, &file_name, &pid, true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}
