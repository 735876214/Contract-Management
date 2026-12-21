//! 前端启动时使用的轻量桩接口。

use crate::auth::request_id_from_headers;
use axum::extract::{Path, Query};
use axum::http::HeaderMap;
use axum::Json;
use cms_domain::ApiResponse;
use serde_json::{json, Value};
use std::collections::HashMap;

pub async fn unread_count(headers: HeaderMap) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    Json(ApiResponse::ok_with_request_id(json!({ "count": 0 }), rid))
}

pub async fn dict_options(
    Path(_type_code): Path<String>,
    headers: HeaderMap,
) -> Json<ApiResponse<Vec<Value>>> {
    let rid = request_id_from_headers(&headers);
    Json(ApiResponse::ok_with_request_id(Vec::new(), rid))
}

pub async fn dict_options_batch(
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    let mut out = serde_json::Map::new();
    if let Some(types) = query.get("types") {
        for t in types.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
            out.insert(t.to_string(), json!([]));
        }
    }
    Json(ApiResponse::ok_with_request_id(Value::Object(out), rid))
}

pub async fn dict_items(headers: HeaderMap) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    Json(ApiResponse::ok_with_request_id(
        json!({ "list": [], "total": 0, "page": 1, "pageSize": 20 }),
        rid,
    ))
}
