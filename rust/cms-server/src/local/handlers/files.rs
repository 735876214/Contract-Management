//! 本地独立模式附件上传与下载接口（10文件/50MB总量限制、Range 206/416、安全响应头、项目归属校验）。

use super::authenticate_local;
use crate::auth::{request_id_from_headers, ApiError};
use crate::local::store::{
    content_type_for_key, is_blocked_upload_ext, now_ms, safe_join, FileRecord,
};
use crate::LocalState;
use axum::body::Body;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::Response;
use axum::Json;
use chrono::Utc;
use cms_domain::ApiResponse;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

const MAX_UPLOAD_FILES: usize = 10;
const MAX_UPLOAD_TOTAL_BYTES: usize = 50 * 1024 * 1024;

pub async fn upload_files(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    mut multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(store, &headers, &Method::POST).await?;
    let project_id = headers
        .get("x-project-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            query
                .get("projectId")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    if let Some(ref pid) = project_id {
        if !auth.is_super_admin
            && !store
                .is_project_member(pid, &auth.user_id)
                .await
                .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        {
            return Err(ApiError::project_not_member(rid));
        }
    }

    let mut pending: Vec<(String, Option<String>, Vec<u8>)> = Vec::new();
    let mut total_bytes: usize = 0;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("解析上传表单失败: {}", e), rid.clone()))?
    {
        let Some(orig_name) = field.file_name().map(|s| s.to_string()) else {
            continue;
        };
        if pending.len() >= MAX_UPLOAD_FILES {
            return Err(ApiError::bad_request(
                format!("单次最多上传 {} 个文件", MAX_UPLOAD_FILES),
                rid,
            ));
        }
        let content_type = field.content_type().map(|s| s.to_string());
        let bytes = field
            .bytes()
            .await
            .map_err(|e| ApiError::bad_request(format!("读取上传文件失败: {}", e), rid.clone()))?;
        if bytes.is_empty() {
            return Err(ApiError::bad_request(
                format!("不允许上传空文件: {}", orig_name),
                rid,
            ));
        }
        total_bytes = total_bytes.saturating_add(bytes.len());
        if total_bytes > MAX_UPLOAD_TOTAL_BYTES {
            return Err(ApiError::bad_request("单次上传总大小不能超过 50MB", rid));
        }
        let ext = orig_name
            .rsplit('.')
            .next()
            .filter(|_| orig_name.contains('.'))
            .unwrap_or("")
            .to_ascii_lowercase();
        if !ext.is_empty() && is_blocked_upload_ext(&ext) {
            return Err(ApiError::bad_request(
                format!("不允许上传该类型文件: {}", orig_name),
                rid,
            ));
        }
        pending.push((orig_name, content_type, bytes.to_vec()));
    }

    if pending.is_empty() {
        return Err(ApiError::bad_request("未选择文件", rid));
    }

    let month = Utc::now().format("%Y-%m").to_string();
    let mut uploaded = Vec::with_capacity(pending.len());
    for (orig_name, content_type, bytes) in pending {
        let ext = orig_name
            .rsplit('.')
            .next()
            .filter(|_| orig_name.contains('.'))
            .unwrap_or("")
            .to_ascii_lowercase();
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
            None => format!("{}/{}", month, safe_name),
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

    Ok(Json(ApiResponse::ok_with_request_id(
        Value::Array(uploaded),
        rid,
    )))
}

fn parse_byte_range(raw: &str, total: usize) -> Result<Option<(usize, usize)>, ()> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let Some(spec) = s.strip_prefix("bytes=") else {
        return Err(());
    };
    if spec.contains(',') || total == 0 {
        return Err(());
    }
    let Some((a, b)) = spec.split_once('-') else {
        return Err(());
    };
    if a.is_empty() {
        let suffix: usize = b.trim().parse().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        let start = total.saturating_sub(suffix);
        Ok(Some((start, total - 1)))
    } else {
        let start: usize = a.trim().parse().map_err(|_| ())?;
        if start >= total {
            return Err(());
        }
        let end = if b.trim().is_empty() {
            total - 1
        } else {
            let e: usize = b.trim().parse().map_err(|_| ())?;
            if e < start {
                return Err(());
            }
            e.min(total - 1)
        };
        Ok(Some((start, end)))
    }
}

pub async fn serve_file(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(key): Path<String>,
) -> Result<Response, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(store, &headers, &Method::GET).await?;
    let key = key.trim_start_matches('/').to_string();
    let Some(abs) = safe_join(&store.files_dir, &key) else {
        return Err(ApiError::bad_request("非法文件键", rid));
    };

    let rec = store
        .get_file(&key)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    // 项目归属权限校验（IDOR 防护）
    if !auth.is_super_admin {
        let mut owned_project: Option<String> = None;
        let mut resolved = false;
        if let Some(rest) = key.strip_prefix("p/") {
            if let Some((pid, _)) = rest.split_once('/') {
                if !pid.is_empty() {
                    owned_project = Some(pid.to_string());
                    resolved = true;
                }
            }
        }
        if !resolved {
            if let Some(pid) = rec.as_ref().and_then(|r| r.project_id.clone()) {
                owned_project = Some(pid);
                resolved = true;
            }
        }
        if !resolved {
            match store
                .resolve_legacy_key_owner(&key)
                .await
                .map_err(|e| ApiError::from_domain(e, rid.clone()))?
            {
                Some(Some(pid)) => {
                    owned_project = Some(pid);
                }
                Some(None) => {
                    // 全局模板 / 个人导入错误文件（无项目归属）
                }
                None => {
                    return Err(ApiError::forbidden("无权访问该文件", rid));
                }
            }
        }
        if let Some(pid) = owned_project {
            if !store
                .is_project_member(&pid, &auth.user_id)
                .await
                .map_err(|e| ApiError::from_domain(e, rid.clone()))?
            {
                return Err(ApiError::forbidden("无权访问该项目文件", rid));
            }
        }
    }

    let meta = match tokio::fs::metadata(&abs).await {
        Ok(m) if m.is_file() => m,
        _ => return Err(ApiError::not_found("文件不存在或已被清理", rid)),
    };
    let total = usize::try_from(meta.len()).unwrap_or(usize::MAX);
    let ct = rec
        .as_ref()
        .and_then(|r| r.content_type.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| content_type_for_key(&key).to_string());
    let file_name = rec
        .as_ref()
        .map(|r| r.file_name.clone())
        .unwrap_or_else(|| key.rsplit('/').next().unwrap_or("file").to_string());

    let range_header = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let (status, start, len, content_range) = if let Some(rh) = range_header {
        match parse_byte_range(rh, total) {
            Ok(Some((start, end))) => (
                StatusCode::PARTIAL_CONTENT,
                start,
                end - start + 1,
                Some(format!("bytes {}-{}/{}", start, end, total)),
            ),
            Ok(None) => (StatusCode::OK, 0, total, None),
            Err(()) => {
                let mut r416 = Response::new(Body::empty());
                *r416.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
                if let Ok(v) = HeaderValue::from_str(&format!("bytes */{}", total)) {
                    r416.headers_mut().insert(header::CONTENT_RANGE, v);
                }
                r416.headers_mut().insert(
                    header::HeaderName::from_static("x-content-type-options"),
                    HeaderValue::from_static("nosniff"),
                );
                r416.headers_mut().insert(
                    header::CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static("default-src 'none'; sandbox"),
                );
                return Ok(r416);
            }
        }
    } else {
        (StatusCode::OK, 0, total, None)
    };

    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut file = tokio::fs::File::open(&abs)
        .await
        .map_err(|_| ApiError::not_found("文件不存在或已被清理", rid.clone()))?;
    if start > 0 {
        file.seek(std::io::SeekFrom::Start(start as u64))
            .await
            .map_err(|e| ApiError::internal(format!("定位文件偏移失败: {}", e), rid.clone()))?;
    }
    let limited = file.take(len as u64);
    let stream = futures_util::stream::unfold(limited, |mut reader| async move {
        let mut buf = vec![0u8; 64 * 1024];
        match reader.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<bytes::Bytes, std::io::Error>(bytes::Bytes::from(buf)), reader))
            }
            Err(e) => Some((Err(e), reader)),
        }
    });

    let mut res = Response::new(Body::from_stream(stream));
    *res.status_mut() = status;
    if let Ok(cl) = HeaderValue::from_str(&len.to_string()) {
        res.headers_mut().insert(header::CONTENT_LENGTH, cl);
    }
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&ct)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    res.headers_mut().insert(
        header::ACCEPT_RANGES,
        HeaderValue::from_static("bytes"),
    );
    if let Some(cr) = content_range {
        if let Ok(v) = HeaderValue::from_str(&cr) {
            res.headers_mut().insert(header::CONTENT_RANGE, v);
        }
    }
    let safe_ascii: String = file_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded: String = file_name
        .as_bytes()
        .iter()
        .map(|b| match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (*b as char).to_string()
            }
            _ => format!("%{:02X}", b),
        })
        .collect();
    if let Ok(cd) = HeaderValue::from_str(&format!(
        "inline; filename=\"{}\"; filename*=UTF-8''{}",
        safe_ascii, encoded
    )) {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
    }
    res.headers_mut().insert(
        header::HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    res.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=0"),
    );
    Ok(res)
}
