//! 本地物资基础库与合同物资清单 HTTP 接口。

use super::{
    authenticate_local, extract_multipart_file, no_file_import_result,
    no_file_import_result_legacy, raw_download_response, require_permission, require_project_id,
};
use crate::auth::{request_id_from_headers, ApiError};
use crate::LocalState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::Json;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

const XLSX_MIME: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

// ==================== 物资基础库 ====================

pub async fn list_bases(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["material:view"], rid.clone())?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let status = query
        .get("status")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<i64>().ok());
    let (list, total) = state
        .store
        .list_material_bases(
            query.get("keyword").map(|s| s.as_str()),
            query.get("categoryLevel1").map(|s| s.as_str()),
            query.get("categoryLevel2").map(|s| s.as_str()),
            status,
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

pub async fn base_options(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["material:view"], rid.clone())?;
    let list = state
        .store
        .material_base_options(query.get("keyword").map(|s| s.as_str()))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(list).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn export_bases(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["material:view"], rid.clone())?;
    let bytes = state
        .store
        .export_material_bases()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_download_response(bytes, "material-base.xlsx", XLSX_MIME))
}

pub async fn template_bases(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["material:view"], rid.clone())?;
    let bytes = state
        .store
        .template_material_bases()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_download_response(bytes, "material-base-template.xlsx", XLSX_MIME))
}

pub async fn import_bases(
    State(state): State<LocalState>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let Some((file_name, bytes)) = extract_multipart_file(multipart, &rid).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            no_file_import_result_legacy(),
            rid,
        )));
    };
    let outcome = state
        .store
        .import_material_bases(&bytes, &file_name, false)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(outcome, rid)))
}

pub async fn import_bases_validate(
    State(state): State<LocalState>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let Some((file_name, bytes)) = extract_multipart_file(multipart, &rid).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            no_file_import_result(),
            rid,
        )));
    };
    let outcome = state
        .store
        .import_material_bases(&bytes, &file_name, true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(outcome, rid)))
}

pub async fn create_base(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let created = state
        .store
        .create_material_base(&body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(created).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn update_base(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let updated = state
        .store
        .update_material_base(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(updated).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn toggle_base(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let updated = state
        .store
        .toggle_material_base(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(updated).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn remove_base(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let ok = state
        .store
        .remove_material_base(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

// ==================== 合同物资清单 ====================

pub async fn list_rows(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["material:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let contract_id = query.get("contractId").map(|s| s.as_str()).unwrap_or("");
    let data = state
        .store
        .find_contract_material_rows_with_header(contract_id, Some(&project_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn list_all_rows(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["material:view"], rid.clone())?;
    let project_id = require_project_id(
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
        .list_all_contract_materials(
            &project_id,
            query.get("contractId").map(|s| s.as_str()),
            query.get("supplierId").map(|s| s.as_str()),
            query.get("supplierName").map(|s| s.as_str()),
            query.get("materialName").map(|s| s.as_str()),
            query.get("contractCode").map(|s| s.as_str()),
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

pub async fn template_rows(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["material:view"], rid.clone())?;
    let bytes = state
        .store
        .template_contract_materials()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_download_response(bytes, "contract-materials-template.xlsx", XLSX_MIME))
}

pub async fn derive_rows(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let project_id = require_project_id(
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
    let material_ids: Vec<String> = body
        .get("materialIds")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let res = state
        .store
        .derive_contract_materials(contract_id, &material_ids, Some(&project_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn export_rows(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["material:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let contract_id = query.get("contractId").map(|s| s.as_str()).unwrap_or("");
    let format = query.get("format").map(|s| s.as_str()).unwrap_or("xlsx");
    let (bytes, filename, mime) = state
        .store
        .export_contract_materials(contract_id, format, Some(&project_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_download_response(bytes, &filename, mime))
}

pub async fn import_rows(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let Some((file_name, bytes)) = extract_multipart_file(multipart, &rid).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            no_file_import_result_legacy(),
            rid,
        )));
    };
    let contract_id = query.get("contractId").map(|s| s.as_str()).unwrap_or("");
    let outcome = state
        .store
        .import_contract_materials(contract_id, &bytes, &file_name, false, Some(&project_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(outcome, rid)))
}

pub async fn import_rows_validate(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let Some((file_name, bytes)) = extract_multipart_file(multipart, &rid).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            no_file_import_result(),
            rid,
        )));
    };
    let contract_id = query.get("contractId").map(|s| s.as_str()).unwrap_or("");
    let outcome = state
        .store
        .import_contract_materials(contract_id, &bytes, &file_name, true, Some(&project_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(outcome, rid)))
}

pub async fn create_row(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let created = state
        .store
        .create_contract_material(&body, Some(&project_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(created).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn sort_rows(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let items = body
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let ok = state
        .store
        .sort_contract_materials(&items, Some(&project_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

pub async fn update_row(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let updated = state
        .store
        .update_contract_material(&id, &body, Some(&project_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(updated).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn remove_row(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["material:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let ok = state
        .store
        .remove_contract_material(&id, Some(&project_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}
