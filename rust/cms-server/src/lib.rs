//! CMS Rust 后端前门（Axum + SQLx）。
//!
//! 两种运行模式：
//! 1. 云端前门模式（PostgreSQL + 反代原 NestJS）：已迁移路由由 Rust 处理，其余透明反代；
//! 2. 本地独立模式（SQLite + 本地文件 + S3 同步 + 可选嵌入 web/dist）：桌面端独立运行，无需云端服务器。

pub mod auth;
pub mod cloud;
pub mod config;
pub mod handlers;
pub mod local;
pub mod proxy;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{HeaderValue, Method};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use sqlx::PgPool;
use std::time::Duration;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tower_http::trace::TraceLayer;
use uuid::Uuid;

#[derive(Clone)]
pub struct AppState {
    pub pool: Option<PgPool>,
    pub upstream_url: Option<String>,
    pub jwt_secret: Option<String>,
    pub http: reqwest::Client,
    pub storage: Option<std::sync::Arc<dyn cms_storage::AttachmentStorage>>,
    pub upload_semaphore: Option<std::sync::Arc<tokio::sync::Semaphore>>,
}

impl AppState {
    pub fn new(
        pool: Option<PgPool>,
        upstream_url: Option<String>,
        jwt_secret: Option<String>,
    ) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(60))
            .build()
            .expect("init reqwest client");
        let storage: Option<std::sync::Arc<dyn cms_storage::AttachmentStorage>> =
            match std::env::var("STORAGE_DRIVER").unwrap_or_else(|_| "local".into()).to_lowercase().as_str() {
                "minio" => build_minio_storage(),
                _ => Some(std::sync::Arc::new(cms_storage::LocalFsStorage::new(
                    std::env::var("UPLOAD_DIR").unwrap_or_else(|_| "./uploads".into()),
                ))),
            };
        Self {
            pool,
            upstream_url,
            jwt_secret,
            http,
            storage,
            upload_semaphore: Some(std::sync::Arc::new(tokio::sync::Semaphore::new(
                std::env::var("CMS_UPLOAD_CONCURRENCY").ok().and_then(|s| s.parse::<usize>().ok()).unwrap_or(32),
            ))),
        }
    }
}

fn build_minio_storage() -> Option<std::sync::Arc<dyn cms_storage::AttachmentStorage>> {
    let cfg = cms_s3::S3Config {
        endpoint: std::env::var("MINIO_ENDPOINT").unwrap_or_default(),
        region: std::env::var("MINIO_REGION").unwrap_or_else(|_| "us-east-1".into()),
        bucket: std::env::var("MINIO_BUCKET").unwrap_or_default(),
        access_key: std::env::var("MINIO_ACCESS_KEY").unwrap_or_default(),
        secret_key: std::env::var("MINIO_SECRET_KEY").unwrap_or_default(),
        prefix: std::env::var("MINIO_PREFIX").unwrap_or_else(|_| "cms".into()),
        force_path_style: true,
    };
    cms_storage::S3Storage::from_config(cfg)
        .ok()
        .map(|s| std::sync::Arc::new(s) as std::sync::Arc<dyn cms_storage::AttachmentStorage>)
}

#[derive(Clone)]
pub struct LocalState {
    pub store: local::store::LocalStore,
}

/// 链路 id 中间件：沿用上游 `x-request-id`（≤64 字符），否则生成 8 位 uuid 前缀；
/// 注入请求头（供 handler 写入响应信封 `requestId`）与响应头。
async fn request_id_middleware(mut req: Request<Body>, next: Next) -> Response {
    let incoming = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.len() <= 64);
    let request_id = incoming.unwrap_or_else(|| Uuid::new_v4().simple().to_string()[..8].to_string());
    if let Ok(hv) = HeaderValue::from_str(&request_id) {
        req.headers_mut().insert("x-request-id", hv.clone());
        let mut res = next.run(req).await;
        res.headers_mut().insert("x-request-id", hv);
        res
    } else {
        next.run(req).await
    }
}

/// 与 Express 默认行为一致：对非流式响应生成弱 ETag 并移除 `x-powered-by`（ADR-014 兼容契约）。
async fn etag_middleware(req: Request<Body>, next: Next) -> Response {
    let mut res = next.run(req).await;
    res.headers_mut().remove("x-powered-by");
    let has_etag = res.headers().contains_key("etag");
    let has_content_range = res.headers().contains_key("content-range");
    let content_type_is_pdf = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.starts_with("application/pdf"))
        .unwrap_or(false);
    if has_etag || has_content_range || content_type_is_pdf {
        return res;
    }
    let (parts, body) = res.into_parts();
    let bytes = match http_body_util::BodyExt::collect(body).await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => return Response::from_parts(parts, Body::empty()),
    };
    use sha2::Digest;
    let digest = sha2::Sha256::digest(&bytes);
    let tag = format!("W/\"{:x}-{}\"", bytes.len(), hex::encode(&digest[..6]));
    let mut out = Response::from_parts(parts, Body::from(bytes));
    if let Ok(hv) = HeaderValue::from_str(&tag) {
        out.headers_mut().insert("etag", hv);
    }
    out
}

fn apply_common_layers(mut router: Router, cors_origins: &[String]) -> Router {
    router = router
        .layer(DefaultBodyLimit::max(52 * 1024 * 1024))
        .layer(middleware::from_fn(etag_middleware))
        .layer(middleware::from_fn(request_id_middleware))
        .layer(TraceLayer::new_for_http());

    #[cfg(feature = "embed-web")]
    {
        router = router.fallback(local::web::serve_web);
    }

    if !cors_origins.is_empty() {
        let cors = if cors_origins.iter().any(|o| o == "*") {
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any)
        } else {
            let origins: Vec<HeaderValue> = cors_origins
                .iter()
                .filter_map(|o| HeaderValue::from_str(o).ok())
                .collect();
            CorsLayer::new()
                .allow_origin(AllowOrigin::list(origins))
                .allow_methods([
                    Method::GET,
                    Method::POST,
                    Method::PUT,
                    Method::PATCH,
                    Method::DELETE,
                    Method::OPTIONS,
                ])
                .allow_headers(Any)
        };
        router = router.layer(cors);
    }

    router
}

/// 云端前门模式 Router（PostgreSQL + 反代未迁路由至 NestJS）。
pub fn build_router(state: AppState, cors_origins: &[String]) -> Router {
    let api = Router::new()
        .route("/health", get(cloud::core::cloud_health))
        .route("/meta/rust", get(handlers::health::rust_info))
        .route("/time", get(local::handlers::server_time))
        .route("/auth/login", post(cloud::core::login))
        .route("/auth/profile", get(cloud::core::profile))
        .route("/auth/file-session", get(cloud::core::file_session))
        .route("/auth/logout", post(cloud::core::logout))
        .route("/menu", get(cloud::core::menu))
        .route(
            "/suppliers",
            get(cloud::business::list_suppliers).post(cloud::business::create_supplier),
        )
        .route("/suppliers/:id", get(cloud::business::get_supplier))
        .route("/import-tasks", get(cloud::business::list_import_tasks))
        .route("/import-tasks/:id", get(cloud::business::get_import_task))
        .route("/payments/records", cloud::generic_crud::make_list_handler("PaymentRecord", "payment:view"))
        .route("/invoices", cloud::generic_crud::make_list_handler("Invoice", "invoice:view"))
        .route("/invoices/:id", cloud::generic_crud::make_detail_handler("Invoice"))
        .route("/settlements", cloud::generic_crud::make_list_handler("Settlement", "settlement:view"))
        .route("/contracts", get(cloud::business::list_contracts_cloud))
        .route("/settlements/:id", cloud::generic_crud::make_detail_handler("Settlement"))
        .route("/receipt-orders", cloud::generic_crud::make_list_handler("ReceiptOrder", "receipt:view"))
        .route("/receipt-orders/:id", cloud::generic_crud::make_detail_handler("ReceiptOrder"))
        .route("/daily-reports", cloud::generic_crud::make_list_handler("DailyReport", "daily:view"))
        .route("/daily-reports/:id", cloud::generic_crud::make_detail_handler("DailyReport"))
        .route("/assets", cloud::generic_crud::make_list_handler("AssetLedger", "asset:view"))
        .route("/assets/:id", cloud::generic_crud::make_detail_handler("AssetLedger"))
        .route("/notifications", cloud::generic_crud::make_list_handler("Notification", ""))
        .route("/contracts/:id", get(cloud::business::get_contract_cloud))
        .route("/dict/types", get(cloud::business::list_dict_types))
        .route("/dict/items", get(cloud::business::list_dict_items))
        .route("/subcontractors", cloud::generic_crud::make_list_handler("Subcontractor", "subcontractor:view"))
        .route("/subcontractors/:id", cloud::generic_crud::make_detail_handler("Subcontractor"))
        .route("/other-projects", cloud::generic_crud::make_list_handler("OtherProject", "other-project:view"))
        .route("/other-projects/:id", cloud::generic_crud::make_detail_handler("OtherProject"))
        .route("/repayments", cloud::generic_crud::make_list_handler("RepaymentAgreement", "repayment:view"))
        .route("/repayments/:id", cloud::generic_crud::make_detail_handler("RepaymentAgreement"))
        .route("/final-settlements", cloud::generic_crud::make_list_handler("FinalSettlement", "settlement:view"))
        .route("/final-settlements/:id", cloud::generic_crud::make_detail_handler("FinalSettlement"))
        .route("/procurement-tasks", cloud::generic_crud::make_list_handler("ProcurementTask", "procurement:view"))
        .route("/procurement-tasks/:id", cloud::generic_crud::make_detail_handler("ProcurementTask"))
        .route("/procurement-templates", cloud::generic_crud::make_list_handler("ProcurementTemplate", "procurement-template:view"))
        .route("/templates", cloud::generic_crud::make_list_handler("ContractTemplate", "template:view"))
        .route("/templates/:id", cloud::generic_crud::make_detail_handler("ContractTemplate"))
        .route("/doc-templates", cloud::generic_crud::make_list_handler("DocTemplate", "template:view"))
        .route("/payment-procedures", cloud::generic_crud::make_list_handler("PaymentProcedure", "payment:view"))
        .route(
            "/files/upload",
            post(cloud::files::upload_files).layer(axum::extract::DefaultBodyLimit::max(520 * 1024 * 1024)),
        )
        .route("/files/*key", get(cloud::files::serve_file))
        .route(
            "/projects",
            get(cloud::core::list_projects_cloud)
                .post(cloud::core::create_project_cloud)
                .put(proxy::proxy_to_upstream)
                .delete(proxy::proxy_to_upstream)
                .patch(proxy::proxy_to_upstream),
        )
        .route(
            "/projects/:id",
            get(cloud::core::get_project_cloud)
                .put(proxy::proxy_to_upstream)
                .delete(proxy::proxy_to_upstream)
                .patch(proxy::proxy_to_upstream),
        )
        .fallback(cloud::static_web::api_not_found);

    let router = Router::new()
        .nest("/api", api)
        .fallback(cloud::static_web::fallback_handler)
        .with_state(state);
    apply_common_layers(router, cors_origins).layer(middleware::from_fn(cloud_error_code_normalizer))
}

async fn cloud_error_code_normalizer(req: Request<Body>, next: Next) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let mut res = next.run(req).await;
    if res.status().is_success() || res.status().is_redirection() {
        return res;
    }
    let ct_is_json = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.contains("json"))
        .unwrap_or(false);
    if !ct_is_json {
        return res;
    }
    let (mut parts, body) = res.into_parts();
    let Ok(collected) = http_body_util::BodyExt::collect(body).await else {
        return Response::from_parts(parts, Body::empty());
    };
    let bytes = collected.to_bytes();
    if let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(&bytes) {
        if let Some(code) = v.get("code").and_then(|c| c.as_i64()) {
            let mapped = match code {
                40000 => Some(1001),
                40100 => {
                    v["message"] = serde_json::Value::String("登录已失效，请重新登录".into());
                    Some(1401)
                }
                40300 => Some(1403),
                40400 => Some(404),
                40900 => Some(1001),
                50000 | 50200 => Some(1500),
                _ => None,
            };
            if code == 40400 {
                let full_path = if path.starts_with("/api") { path.clone() } else { format!("/api{}", path) };
                v["message"] = serde_json::json!(format!("Cannot {} {}", method, full_path));
            }
            if let Some(m) = mapped {
                v["code"] = serde_json::json!(m);
            }
            if let Ok(new_bytes) = serde_json::to_vec(&v) {
                parts.headers.remove("content-length");
                return Response::from_parts(parts, Body::from(new_bytes));
            }
        }
    }
    Response::from_parts(parts, Body::from(bytes))
}

/// 本地独立模式 Router（SQLite + 本地文件 + S3 同步）。
pub fn build_local_router(local_store: local::store::LocalStore) -> Router {
    let state = LocalState { store: local_store };
    let api = Router::new()
        .route("/health", get(local::handlers::local_health))
        .route("/meta/rust", get(local::handlers::local_rust_info))
        .route(
            "/local/s3/config",
            get(local::handlers::get_s3_config).put(local::handlers::put_s3_config),
        )
        .route("/local/s3/test", post(local::handlers::test_s3_config))
        .route("/local/sync/run", post(local::handlers::run_sync_handler))
        .route("/local/sync/status", get(local::handlers::sync_status))
        .route("/local/backup", post(local::handlers::local_backup))
        .merge(local::handlers::batch1_routes())
        .merge(local::handlers::batch2_routes())
        .merge(local::handlers::batch3_routes())
        .merge(local::handlers::batch4_routes())
        .merge(local::handlers::batch5_routes())
        .fallback(local::handlers::local_not_found)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            local::handlers::operation_log_middleware,
        ));

    let router = Router::new()
        .nest("/api", api)
        .with_state(state);
    apply_common_layers(router, &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, Request, StatusCode};
    use axum::routing::get as axum_get;
    use axum::{Json, Router as TestRouter};
    use http_body_util::BodyExt;
    use serde_json::Value;
    use tower::ServiceExt;

    fn test_app(upstream_url: Option<String>) -> Router {
        let state = AppState::new(None, upstream_url, Some("test-secret".into()));
        build_router(state, &[])
    }

    async fn body_json(res: Response) -> Value {
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn health_endpoint_checks_database_readiness_and_envelope() {
        let app = test_app(None);
        let req = Request::builder()
            .uri("/api/health")
            .header("x-request-id", "req12345")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            res.headers().get("x-request-id").and_then(|v| v.to_str().ok()),
            Some("req12345")
        );
        let body = body_json(res).await;
        assert_eq!(body["code"], 0);
        assert_eq!(body["message"], "ok");
        assert_eq!(body["requestId"], "req12345");
        assert_eq!(body["data"]["status"], "down");
        assert_eq!(body["data"]["db"], "down");
    }

    #[tokio::test]
    async fn health_generates_request_id_when_missing() {
        let app = test_app(None);
        let res = app
            .oneshot(Request::builder().uri("/api/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let header_rid = res
            .headers()
            .get("x-request-id")
            .and_then(|v| v.to_str().ok())
            .unwrap()
            .to_string();
        assert_eq!(header_rid.len(), 8);
        let body = body_json(res).await;
        assert_eq!(body["requestId"], header_rid);
    }

    #[tokio::test]
    async fn protected_route_without_token_returns_401_envelope() {
        let app = test_app(None);
        let res = app
            .oneshot(Request::builder().uri("/api/projects").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let body = body_json(res).await;
        assert_eq!(body["code"], 1401);
        assert!(body["data"].is_null());
    }

    #[tokio::test]
    async fn router_unknown_api_route_returns_native_404_not_proxy() {
        let app = test_app(None);
        let req = Request::builder()
            .uri("/api/unmigrated/ping?foo=bar")
            .header("x-request-id", "native-404")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            res.headers().get("x-request-id").and_then(|v| v.to_str().ok()),
            Some("native-404")
        );
        let body = body_json(res).await;
        assert_eq!(body["code"], 404);
    }
    #[tokio::test]
    async fn legacy_proxy_handler_still_behaves_when_explicitly_mounted() {
        let upstream = TestRouter::new().route(
            "/api/unmigrated/ping",
            axum_get(|headers: HeaderMap, axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>| async move {
                Json(serde_json::json!({
                    "proxied": true,
                    "projectId": headers.get("x-project-id").and_then(|v| v.to_str().ok()),
                    "foo": q.get("foo"),
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let upstream_handle = tokio::spawn(async move {
            axum::serve(listener, upstream).await.unwrap();
        });

        let state = AppState::new(None, Some(format!("http://{}", addr)), Some("test".into()));
        let explicit_router: Router = Router::new()
            .fallback(proxy::proxy_to_upstream)
            .with_state(state);
        let res = explicit_router
            .oneshot(
                Request::builder()
                    .uri("/api/unmigrated/ping?foo=bar")
                    .header("x-project-id", "proj-99")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["proxied"], true);
        assert_eq!(body["projectId"], "proj-99");
        assert_eq!(body["foo"], "bar");
        upstream_handle.abort();

        let bad_state = AppState::new(None, Some("http://127.0.0.1:1".into()), Some("test".into()));
        let bad_router: Router = Router::new()
            .fallback(proxy::proxy_to_upstream)
            .with_state(bad_state);
        let bad_res = bad_router
            .oneshot(Request::builder().uri("/api/unmigrated/x").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(bad_res.status(), StatusCode::BAD_GATEWAY);
        let body = body_json(bad_res).await;
        assert_eq!(body["code"], 50200);
    }
}
