//! 前端启动时使用的轻量桩接口。

use crate::auth::request_id_from_headers;
use axum::http::HeaderMap;
use axum::Json;
use cms_domain::ApiResponse;
use serde_json::{json, Value};

pub async fn unread_count(headers: HeaderMap) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    Json(ApiResponse::ok_with_request_id(json!({ "count": 0 }), rid))
}
