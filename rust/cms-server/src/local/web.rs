//! 桌面独立模式下把 `web/dist` 嵌入二进制并静态托管（feature = "embed-web"）。

#[cfg(feature = "embed-web")]
use crate::local::store::content_type_for_key;
#[cfg(feature = "embed-web")]
use axum::body::Body;
#[cfg(feature = "embed-web")]
use axum::extract::Request;
#[cfg(feature = "embed-web")]
use axum::http::{header, HeaderValue, Method, StatusCode};
#[cfg(feature = "embed-web")]
use axum::response::Response;
#[cfg(feature = "embed-web")]
use rust_embed::RustEmbed;

#[cfg(feature = "embed-web")]
#[derive(RustEmbed)]
#[folder = "../../web/dist"]
struct WebAssets;

#[cfg(feature = "embed-web")]
fn asset_response(name: &str) -> Option<Response> {
    let asset = WebAssets::get(name)?;
    let ct = content_type_for_key(name);
    let mut res = Response::new(Body::from(asset.data.into_owned()));
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(ct).unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    if name.ends_with(".html") {
        res.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    Some(res)
}

#[cfg(feature = "embed-web")]
pub async fn serve_web(req: Request) -> Response {
    if req.method() != Method::GET && req.method() != Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = req.uri().path().trim_start_matches('/');
    let candidate = if path.is_empty() { "index.html" } else { path };
    if let Some(res) = asset_response(candidate) {
        return res;
    }
    // SPA 路由回退：无扩展名的前端路径返回 index.html
    if !candidate.contains('.') {
        if let Some(res) = asset_response("index.html") {
            return res;
        }
    }
    StatusCode::NOT_FOUND.into_response()
}

#[cfg(feature = "embed-web")]
use axum::response::IntoResponse;
