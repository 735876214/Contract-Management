//! 前端静态文件托管（`rust-embed` 或磁盘 `web/dist` 优先）：
//! - 仅处理非 `/api` 路径的 GET/HEAD；`/api` 未命中业务路由返回标准 JSON 404 信封；
//! - `CMS_WEB_DIST_DIR` 环境变量或 `./web/dist` 磁盘目录优先（支持前端独立发版不重新编译二进制）；
//! - 安全头与缓存策略对齐原 `deploy/single/nginx.conf`。

use axum::body::Body;
use axum::extract::Request;
use axum::http::{header, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use cms_domain::ApiResponse;
use cms_storage::attachment::is_safe_key;

#[cfg(feature = "embed-web")]
#[derive(rust_embed::RustEmbed)]
#[folder = "../../web/dist"]
struct EmbeddedWeb;

fn content_type_of(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn resolve_dist_dir() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("CMS_WEB_DIST_DIR") {
        let path = std::path::PathBuf::from(p.trim());
        if path.join("index.html").is_file() {
            return Some(path);
        }
    }
    let local = std::path::PathBuf::from("./web/dist");
    if local.join("index.html").is_file() {
        return Some(local);
    }
    // 尝试上级目录的 web/dist（适配从 rust/ 目录启动的场景）
    let parent_local = std::path::PathBuf::from("../web/dist");
    if parent_local.join("index.html").is_file() {
        return Some(parent_local);
    }
    None
}

fn read_asset(rel: &str) -> Option<Vec<u8>> {
    if let Some(dir) = resolve_dist_dir() {
        if !is_safe_key(rel) {
            return None;
        }
        let p = dir.join(rel);
        if p.is_file() {
            return std::fs::read(p).ok();
        }
        return None;
    }
    #[cfg(feature = "embed-web")]
    {
        EmbeddedWeb::get(rel).map(|f| f.data.into_owned())
    }
    #[cfg(not(feature = "embed-web"))]
    {
        let _ = rel;
        None
    }
}

fn add_common_security_headers(res: &mut Response) {
    let headers: &[(&str, &str)] = &[
        ("Strict-Transport-Security", "max-age=31536000; includeSubDomains"),
        ("X-Content-Type-Options", "nosniff"),
        ("X-Frame-Options", "DENY"),
        ("Referrer-Policy", "strict-origin-when-cross-origin"),
        ("Permissions-Policy", "camera=(), microphone=(), geolocation=(), payment=()"),
    ];
    for (k, v) in headers {
        if let Ok(name) = HeaderName::from_bytes(k.as_bytes()) {
            res.headers_mut().insert(name, HeaderValue::from_static(v));
        }
    }
}

fn build_asset_response(name: &str, is_index: bool) -> Option<Response> {
    let bytes = read_asset(name)?;
    let mut res = Response::new(Body::from(bytes));
    if let Ok(v) = HeaderValue::from_str(content_type_of(name)) {
        res.headers_mut().insert(header::CONTENT_TYPE, v);
    }
    if name.starts_with("assets/") {
        res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable"));
    } else if is_index || name.ends_with(".html") || name == "sw.js" || name == "manifest.webmanifest" {
        res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, must-revalidate"));
    }
    if is_index || name.ends_with(".html") {
        res.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none';"),
        );
    }
    add_common_security_headers(&mut res);
    Some(res)
}

pub async fn api_not_found(method: axum::http::Method, uri: axum::http::Uri, headers: axum::http::HeaderMap) -> Response {
    let rid = headers.get("x-request-id").and_then(|v| v.to_str().ok()).map(|s| s.to_string());
    let raw_path = uri.path();
    let full_path = if raw_path.starts_with("/api") { raw_path.to_owned() } else { format!("/api{}", raw_path) };
    (StatusCode::NOT_FOUND, Json(serde_json::json!({
        "code": 404,
        "data": null,
        "message": format!("Cannot {} {}", method.as_str(), full_path),
        "timestamp": chrono::Utc::now().timestamp_millis(),
        "requestId": rid,
    })))
        .into_response()
}

pub async fn fallback_handler(req: Request) -> Response {
    let path = req.uri().path().to_string();
    if path.starts_with("/api/") || path == "/api" {
        let rid = req.headers().get("x-request-id").and_then(|v| v.to_str().ok()).map(|s| s.to_string());
        return (StatusCode::NOT_FOUND, Json(ApiResponse::<()>::err_with_request_id(1404, "Cannot GET this route", rid))).into_response();
    }
    if req.method() != Method::GET && req.method() != Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let trimmed = path.trim_start_matches('/');
    let candidate = if trimmed.is_empty() { "index.html" } else { trimmed };
    if !candidate.contains("..") && is_safe_key(candidate) {
        if let Some(res) = build_asset_response(candidate, candidate.ends_with(".html")) {
            return res;
        }
    }
    // SPA 路由回退：非资源路径回 index.html
    if !candidate.contains('.') {
        if let Some(res) = build_asset_response("index.html", true) {
            return res;
        }
    }
    let mut res = (StatusCode::NOT_FOUND, "Not Found").into_response();
    add_common_security_headers(&mut res);
    res
}
