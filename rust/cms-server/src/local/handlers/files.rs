//! 本地独立模式附件上传与下载接口。

use super::authenticate_local;
use crate::auth::{request_id_from_headers, ApiError};
use crate::local::store::{content_type_for_key, is_blocked_upload_ext, now_ms, safe_join, FileRecord};
use crate::LocalState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method};
use axum::response::Response;
use axum::Json;
use chrono::Utc;
use cms_domain::ApiResponse;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

pub async fn upload_files(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    mut multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(store, &headers, &Method::POST).await?;
    let project_id = headers
        .get("x-project-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| query.get("projectId").cloned().filter(|s| !s.is_empty()));
    let month = Utc::now().format("%Y-%m").to_string();
    let mut uploaded = Vec::new();

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("解析上传表单失败: {}", e), rid.clone()))?
    {
        let Some(orig_name) = field.file_name().map(|s| s.to_string()) else {
            continue;
        };
        let content_type = field.content_type().map(|s| s.to_string());
        let bytes = field
            .bytes()
            .await
            .map_err(|e| ApiError::bad_request(format!("读取上传文件失败: {}", e), rid.clone()))?;
        if bytes.len() > 50 * 1024 * 1024 {
            return Err(ApiError::bad_request("单文件大小不能超过 50MB", rid));
        }
        let ext = orig_name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if is_blocked_upload_ext(&ext) {
            return Err(ApiError::bad_request(
                format!("不允许上传该类型文件: {}", orig_name),
                rid,
            ));
        }
        let safe_name = format!(
            "{}-{}{}",
            now_ms(),
            &Uuid::new_v4().simple().to_string()[..8],
            if ext.is_empty() {
                String::new()
            } else {
                format!(".{}", ext)
            }
        );
        let key = match &project_id {
            Some(pid) => format!("p/{}/{}/{}", pid, month, safe_name),
            None => format!("global/{}/{}", month, safe_name),
        };
        let Some(abs) = safe_join(&store.files_dir, &key) else {
            return Err(ApiError::bad_request("非法存储键", rid));
        };
        if let Some(parent) = abs.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| ApiError::internal(format!("创建附件目录失败: {}", e), rid.clone()))?;
        }
        tokio::fs::write(&abs, &bytes)
            .await
            .map_err(|e| ApiError::internal(format!("写入附件失败: {}", e), rid.clone()))?;
        let rec = FileRecord {
            storage_key: key.clone(),
            project_id: project_id.clone(),
            file_name: orig_name.clone(),
            size: bytes.len() as i64,
            content_type: content_type.or_else(|| Some(content_type_for_key(&key).to_string())),
            local_path: key.clone(),
            s3_etag: None,
            sync_state: "LOCAL_ONLY".into(),
        };
        store
            .insert_file(&rec)
            .await
            .map_err(|e| ApiError::internal(format!("记录附件元数据失败: {}", e), rid.clone()))?;
        uploaded.push(json!({
            "fileName": orig_name,
            "url": format!("/api/files/{}", key),
            "key": key,
            "size": bytes.len(),
        }));
    }
    if uploaded.is_empty() {
        return Err(ApiError::bad_request("未选择文件", rid));
    }
    Ok(Json(ApiResponse::ok_with_request_id(
        Value::Array(uploaded),
        rid,
    )))
}

pub async fn serve_file(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(key): Path<String>,
) -> Result<Response, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(store, &headers, &Method::GET).await?;
    let key = key.trim_start_matches('/').to_string();
    let Some(abs) = safe_join(&store.files_dir, &key) else {
        return Err(ApiError::bad_request("非法文件键", rid));
    };
    let bytes = match tokio::fs::read(&abs).await {
        Ok(b) => b,
        Err(_) => return Err(ApiError::not_found("文件不存在或已被清理", rid)),
    };
    let rec = store
        .get_file(&key)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let ct = rec
        .as_ref()
        .and_then(|r| r.content_type.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| content_type_for_key(&key).to_string());
    let file_name = rec
        .as_ref()
        .map(|r| r.file_name.clone())
        .unwrap_or_else(|| key.rsplit('/').next().unwrap_or("file").to_string());
    let mut res = Response::new(axum::body::Body::from(bytes));
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&ct)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    if let Ok(cd) = HeaderValue::from_str(&format!(
        "inline; filename=\"{}\"",
        file_name.replace('"', "")
    )) {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
    }
    Ok(res)
}
