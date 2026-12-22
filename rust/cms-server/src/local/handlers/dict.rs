//! 本地数据字典 HTTP 接口。

use super::{authenticate_local, extract_multipart_file, no_file_import_result, raw_download_response, require_permission};
use crate::auth::{request_id_from_headers, ApiError};
use crate::LocalState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::Json;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

pub async fn list_types(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["dict:view", "system:config"], rid.clone())?;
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
        .list_dict_types(
            query.get("keyword").map(|s| s.as_str()),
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

pub async fn create_type(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["dict:edit", "system:config"], rid.clone())?;
    let created = state
        .store
        .create_dict_type(&body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(created).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn update_type(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["dict:edit", "system:config"], rid.clone())?;
    let updated = state
        .store
        .update_dict_type(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(updated).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn remove_type(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["dict:edit", "system:config"], rid.clone())?;
    let ok = state
        .store
        .remove_dict_type(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

pub async fn list_items(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["dict:view", "system:config"], rid.clone())?;
    let status = query
        .get("status")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<i64>().ok());
    let list = state
        .store
        .list_dict_items(
            query.get("typeCode").map(|s| s.as_str()),
            query.get("keyword").map(|s| s.as_str()),
            status,
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(list).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn options(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(type_code): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["dict:view", "system:config"], rid.clone())?;
    let list = state
        .store
        .dict_options(&type_code, query.get("extValue").map(|s| s.as_str()))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(list).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn options_batch(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["dict:view", "system:config"], rid.clone())?;
    let mut out = serde_json::Map::new();
    if let Some(types) = query.get("types") {
        for code in types.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let list = state
                .store
                .dict_options(code, None)
                .await
                .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
            let v = serde_json::to_value(list).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
            out.insert(code.to_string(), v);
        }
    }
    Ok(Json(ApiResponse::ok_with_request_id(Value::Object(out), rid)))
}

pub async fn create_item(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["dict:edit", "system:config"], rid.clone())?;
    let created = state
        .store
        .create_dict_item(&body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(created).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn update_item(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["dict:edit", "system:config"], rid.clone())?;
    let updated = state
        .store
        .update_dict_item(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(updated).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn remove_item(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["dict:edit", "system:config"], rid.clone())?;
    let ok = state
        .store
        .remove_dict_item(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

pub async fn toggle_item(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["dict:edit", "system:config"], rid.clone())?;
    let updated = state
        .store
        .toggle_dict_item(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(updated).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn sort_items(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["dict:edit", "system:config"], rid.clone())?;
    let type_code = body
        .get("typeCode")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let ids: Vec<String> = body
        .get("ids")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let ok = state
        .store
        .sort_dict_items(&type_code, &ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

pub async fn item_usage(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["dict:edit", "system:config"], rid.clone())?;
    let Some(item) = state
        .store
        .get_dict_item_by_id(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
    else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({ "count": 0, "tables": [] }),
            rid,
        )));
    };
    let (count, tables) = state
        .store
        .check_dict_item_usage(&item.type_code, &item.item_code, Some(&item.item_name))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "count": count, "tables": tables }),
        rid,
    )))
}

pub async fn export_items(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["dict:view", "system:config"], rid.clone())?;
    let type_code = query.get("typeCode").map(|s| s.as_str()).unwrap_or("");
    let bytes = state
        .store
        .export_dict_items(type_code)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let fname = format!("dict-{}.xlsx", if type_code.is_empty() { "dict" } else { type_code });
    Ok(raw_download_response(
        bytes,
        &fname,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ))
}

pub async fn import_items(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["dict:edit", "system:config"], rid.clone())?;
    let Some((file_name, bytes)) = extract_multipart_file(multipart, &rid).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({ "created": 0, "updated": 0 }),
            rid,
        )));
    };
    let type_code = query.get("typeCode").map(|s| s.as_str()).unwrap_or("");
    let outcome = state
        .store
        .import_dict_items(type_code, &bytes, &file_name, false)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(outcome, rid)))
}

pub async fn import_validate(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["dict:edit", "system:config"], rid.clone())?;
    let Some((file_name, bytes)) = extract_multipart_file(multipart, &rid).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            no_file_import_result(),
            rid,
        )));
    };
    let type_code = query.get("typeCode").map(|s| s.as_str()).unwrap_or("");
    let outcome = state
        .store
        .import_dict_items(type_code, &bytes, &file_name, true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(outcome, rid)))
}

pub async fn refresh_cache(
    State(state): State<LocalState>,
    headers: HeaderMap,
    _body: Option<Json<Value>>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["dict:edit", "system:config"], rid.clone())?;
    Ok(Json(ApiResponse::ok_with_request_id(true, rid)))
}
