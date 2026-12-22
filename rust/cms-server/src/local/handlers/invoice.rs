//! 发票台账 HTTP 路由处理器。

use super::{
    authenticate_local, no_file_import_result, no_file_import_result_legacy_no_update,
    read_single_upload, require_permission, require_project_id, xlsx_response,
};
use crate::auth::{request_id_from_headers, ApiError};
use crate::local::store::recognize_invoice_bytes;
use crate::LocalState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::Json;
use cms_domain::entities::Invoice;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

pub async fn list_invoices(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["invoice:view"], rid.clone())?;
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
        .list_invoices_page(&project_id, &query, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn check_invoice_no(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["invoice:view", "invoice:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let no = query.get("no").map(String::as_str).unwrap_or("");
    let exclude_id = query.get("excludeId").map(String::as_str);
    let exists = state
        .store
        .check_invoice_no(&project_id, no, exclude_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "exists": exists }),
        rid,
    )))
}

pub async fn export_invoices(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["invoice:view"], rid.clone())?;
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
        .export_invoices_xlsx(&project_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid))?;
    Ok(xlsx_response("invoices.xlsx", bytes))
}

pub async fn template_invoices(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["invoice:view"], rid.clone())?;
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
        .template_invoices_xlsx()
        .await
        .map_err(|e| ApiError::from_domain(e, rid))?;
    Ok(xlsx_response("invoice-template.xlsx", bytes))
}

pub async fn get_invoice(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Invoice>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["invoice:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let inv = state
        .store
        .get_invoice_detail(&project_id, &id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("发票不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(inv, rid)))
}

pub async fn create_invoice(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Invoice>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["invoice:edit"], rid.clone())?;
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
        .create_invoice(&project_id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_invoice(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Invoice>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["invoice:edit"], rid.clone())?;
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
        .update_invoice(&project_id, &id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_invoice(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["invoice:edit"], rid.clone())?;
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
        .delete_invoice(&project_id, &id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

pub async fn verify_invoice(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Invoice>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["invoice:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let inv = state
        .store
        .verify_invoice(&project_id, &id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(inv, rid)))
}

pub async fn cancel_invoice(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Invoice>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["invoice:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let inv = state
        .store
        .mark_invoice_terminal(&project_id, &id, "CANCELLED")
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(inv, rid)))
}

pub async fn red_invoice(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Invoice>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["invoice:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let inv = state
        .store
        .mark_invoice_terminal(&project_id, &id, "RED")
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(inv, rid)))
}

pub async fn recognize_invoices(
    State(state): State<LocalState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["invoice:edit"], rid.clone())?;

    let mut results = Vec::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("解析上传表单失败: {}", e), rid.clone()))?
    {
        let Some(orig_name) = field.file_name().map(|s| s.to_string()) else {
            continue;
        };
        if results.len() >= 20 {
            return Err(ApiError::bad_request("单次最多识别 20 张发票", rid));
        }
        let bytes = field
            .bytes()
            .await
            .map_err(|e| ApiError::bad_request(format!("读取上传文件失败: {}", e), rid.clone()))?;
        results.push(recognize_invoice_bytes(&orig_name, &bytes));
    }

    Ok(Json(ApiResponse::ok_with_request_id(
        Value::Array(results),
        rid,
    )))
}

pub async fn batch_create_invoices(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["invoice:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(String::as_str),
        rid.clone(),
    )
    .await?;
    let items = body
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let res = state
        .store
        .batch_create_invoices(&project_id, &items)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn import_invoices(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["invoice:edit"], rid.clone())?;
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
        .import_invoices(&project_id, &bytes, &file_name, false)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn validate_import_invoices(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["invoice:edit"], rid.clone())?;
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
        .import_invoices(&project_id, &bytes, &file_name, true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}
