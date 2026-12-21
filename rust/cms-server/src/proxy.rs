//! 未迁路由的 Strangler-Fig 反向代理：透传 method / path / query / 关键头 / body 到原 NestJS。
//!
//! 关键保留头：`Authorization`、`Cookie`、`x-project-id`、`x-request-id`、`Content-Type`、`Accept`、
//! `x-raw-response` 等（跳过 hop-by-hop 头）。

use crate::auth::{request_id_from_headers, ApiError};
use crate::AppState;
use axum::body::Body;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};

fn is_hop_by_hop(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "host"
            | "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "content-length"
    )
}

pub async fn proxy_to_upstream(
    State(state): State<AppState>,
    OriginalUri(original_uri): OriginalUri,
    req: Request<Body>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(req.headers());
    let Some(upstream) = state.upstream_url.as_deref().filter(|u| !u.is_empty()) else {
        return Err(ApiError::not_found("upstream disabled", rid));
    };

    let (parts, body) = req.into_parts();
    // 嵌套路由（nest("/api", ...)）会剥离前缀，因此用 OriginalUri 还原完整 `/api/...?query`
    let path_and_query = original_uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .or_else(|| parts.uri.path_and_query().map(|pq| pq.as_str()))
        .unwrap_or("/");
    let target_url = format!("{}{}", upstream.trim_end_matches('/'), path_and_query);

    let body_bytes = axum::body::to_bytes(body, 32 * 1024 * 1024)
        .await
        .map_err(|e| ApiError::bad_request(format!("读取请求体失败: {}", e), rid.clone()))?;

    let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes())
        .map_err(|e| ApiError::bad_request(format!("非法请求方法: {}", e), rid.clone()))?;

    let mut out_headers = reqwest::header::HeaderMap::new();
    for (name, value) in parts.headers.iter() {
        if is_hop_by_hop(name.as_str()) {
            continue;
        }
        if let (Ok(n), Ok(v)) = (
            reqwest::header::HeaderName::from_bytes(name.as_str().as_bytes()),
            reqwest::header::HeaderValue::from_bytes(value.as_bytes()),
        ) {
            out_headers.append(n, v);
        }
    }

    let mut builder = state
        .http
        .request(method, &target_url)
        .headers(out_headers);
    if !body_bytes.is_empty() || !matches!(parts.method, Method::GET | Method::HEAD) {
        builder = builder.body(body_bytes.to_vec());
    }

    let resp = builder.send().await.map_err(|e| {
        tracing::warn!("反代上游失败 {} {}: {}", parts.method, target_url, e);
        ApiError::upstream(format!("上游服务不可用: {}", e), rid.clone())
    })?;

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut resp_headers = HeaderMap::new();
    for (name, value) in resp.headers().iter() {
        if is_hop_by_hop(name.as_str()) {
            continue;
        }
        if let (Ok(n), Ok(v)) = (
            HeaderName::from_bytes(name.as_str().as_bytes()),
            HeaderValue::from_bytes(value.as_bytes()),
        ) {
            resp_headers.append(n, v);
        }
    }

    let stream = resp.bytes_stream();
    let body = Body::from_stream(stream);
    let mut response = Response::new(body);
    *response.status_mut() = status;
    *response.headers_mut() = resp_headers;
    // 确保 x-request-id 回传
    if let Some(ref id) = rid {
        if let Ok(hv) = HeaderValue::from_str(id) {
            response.headers_mut().insert("x-request-id", hv);
        }
    }
    Ok(response.into_response())
}
