//! 本地独立模式 S3 配置、同步与备份接口。

use super::{authenticate_local, require_permission};
use crate::auth::{request_id_from_headers, ApiError};
use crate::local::s3::S3Config;
use crate::local::store::LocalStore;
use crate::local::sync::{run_sync, test_s3_connection};
use crate::LocalState;
use axum::extract::State;
use axum::http::{HeaderMap, Method};
use axum::Json;
use cms_domain::{ApiResponse, DomainResult};
use serde_json::{json, Value};

fn masked_s3(cfg: Option<S3Config>) -> Value {
    match cfg {
        Some(c) => json!({
            "configured": true,
            "endpoint": c.endpoint,
            "region": c.region,
            "bucket": c.bucket,
            "accessKey": c.access_key,
            "prefix": c.prefix,
            "forcePathStyle": c.force_path_style,
            "hasSecretKey": !c.secret_key.is_empty(),
            "secretKey": "",
        }),
        None => json!({
            "configured": false,
            "endpoint": "",
            "region": "us-east-1",
            "bucket": "",
            "accessKey": "",
            "prefix": "cms/v1",
            "forcePathStyle": true,
            "hasSecretKey": false,
            "secretKey": "",
        }),
    }
}

async fn merge_s3_config(store: &LocalStore, body: &Value) -> DomainResult<S3Config> {
    let existing = store.get_s3_config().await?;
    let get_str = |key: &str| -> Option<String> {
        body.get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let endpoint = get_str("endpoint")
        .or_else(|| existing.as_ref().map(|c| c.endpoint.clone()))
        .ok_or_else(|| "S3 endpoint 不能为空".to_string())?;
    let bucket = get_str("bucket")
        .or_else(|| existing.as_ref().map(|c| c.bucket.clone()))
        .ok_or_else(|| "S3 bucket 不能为空".to_string())?;
    let access_key = get_str("accessKey")
        .or_else(|| existing.as_ref().map(|c| c.access_key.clone()))
        .ok_or_else(|| "S3 accessKey 不能为空".to_string())?;
    let input_secret = body
        .get("secretKey")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string());
    let secret_key = match input_secret {
        Some(s) if !s.is_empty() && s != "***" => s,
        _ => existing
            .as_ref()
            .map(|c| c.secret_key.clone())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "S3 secretKey 不能为空".to_string())?,
    };
    let cfg = S3Config {
        endpoint,
        region: get_str("region")
            .or_else(|| existing.as_ref().map(|c| c.region.clone()))
            .unwrap_or_else(|| "us-east-1".into()),
        bucket,
        access_key,
        secret_key,
        prefix: get_str("prefix")
            .or_else(|| existing.as_ref().map(|c| c.prefix.clone()))
            .unwrap_or_else(|| "cms/v1".into()),
        force_path_style: body
            .get("forcePathStyle")
            .and_then(|v| v.as_bool())
            .or_else(|| existing.as_ref().map(|c| c.force_path_style))
            .unwrap_or(true),
    }
    .normalized();
    cfg.validate()?;
    Ok(cfg)
}

pub async fn get_s3_config(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(store, &headers, &Method::GET).await?;
    require_permission(&auth, &["system:config", "offline:view"], rid.clone())?;
    let cfg = store
        .get_s3_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(masked_s3(cfg), rid)))
}

pub async fn put_s3_config(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;
    let cfg = merge_s3_config(store, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    store
        .save_s3_config(&cfg)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        masked_s3(Some(cfg)),
        rid,
    )))
}

pub async fn test_s3_config(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(store, &headers, &Method::POST).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;
    let cfg = merge_s3_config(store, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let count = test_s3_connection(cfg.clone())
        .await
        .map_err(|e| ApiError::upstream(format!("S3 连接失败: {}", e), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "ok": true,
            "endpoint": cfg.endpoint,
            "bucket": cfg.bucket,
            "prefix": cfg.prefix,
            "objects": count,
        }),
        rid,
    )))
}

pub async fn run_sync_handler(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(store, &headers, &Method::POST).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;
    let report = run_sync(store).await.map_err(|e| match e {
        cms_domain::DomainError::BadRequest(_)
        | cms_domain::DomainError::Forbidden(_)
        | cms_domain::DomainError::NotFound(_) => ApiError::from_domain(e, rid.clone()),
        other => ApiError::upstream(format!("同步失败: {}", other), rid.clone()),
    })?;
    Ok(Json(ApiResponse::ok_with_request_id(
        serde_json::to_value(report).unwrap_or(Value::Null),
        rid,
    )))
}

pub async fn sync_status(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(store, &headers, &Method::GET).await?;
    require_permission(&auth, &["system:config", "offline:view"], rid.clone())?;
    let cfg = store
        .get_s3_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let last_sync_at = store
        .get_meta("last_sync_at")
        .await
        .ok()
        .flatten()
        .and_then(|s| s.parse::<i64>().ok());
    let last_report: Value = store
        .get_meta("last_sync_report")
        .await
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "deviceId": store.device_id,
            "configured": cfg.is_some(),
            "lastSyncAt": last_sync_at,
            "lastReport": last_report,
            "s3": masked_s3(cfg),
        }),
        rid,
    )))
}

pub async fn local_backup(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;
    let info = crate::local::backup::create_backup(&state.store)
        .await
        .map_err(|e| ApiError::internal(format!("本地备份失败: {}", e), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(info, rid)))
}
