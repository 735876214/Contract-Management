//! 云端文件模块：流式 multipart 上传（`POST /api/files/upload`）与带归属权限校验的流式下载（`GET /api/files/*key`）。
//! 对齐 NestJS `file.controller.ts` / `file-serve.controller.ts` / `upload-rules.ts` / `storage-keys.ts`。

use axum::body::Body;
use axum::extract::{Multipart, Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use cms_domain::ApiResponse;
use cms_storage::attachment::{spool_stream_to_staging, AttachmentStorage};
use sqlx::Row;
use std::path::Path as FsPath;
use std::sync::Arc;

use crate::auth::{authenticate, request_id_from_headers, ApiError, AuthUser};
use crate::AppState;

const MAX_FILE_SIZE: u64 = 50 * 1024 * 1024; // 50MB 单文件
const MAX_FILES: usize = 10; // 最多 10 个文件
const MAX_TOTAL_BYTES: u64 = 50 * 1024 * 1024; // 单请求合计 50MB（对齐 nginx client_max_body_size 50m）

const DANGEROUS_EXTS: &[&str] = &[
    "html", "htm", "xhtml", "xht", "shtml", "svg", "svgz", "js", "mjs", "cjs", "exe", "bat", "cmd",
    "com", "scr", "msi", "dll", "sh", "ps1", "vbs", "vbe", "wsf", "wsh", "hta", "php", "jsp", "asp",
    "aspx", "cgi", "pl", "py", "jar", "war", "mht", "mhtml",
];

pub fn is_dangerous_upload_name(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    match lower.rfind('.') {
        Some(idx) => DANGEROUS_EXTS.contains(&&lower[idx + 1..]),
        None => false,
    }
}

fn ext_of(name: &str) -> String {
    FsPath::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default()
}

fn rand8() -> String {
    let u = uuid::Uuid::new_v4().simple().to_string();
    u[..8].to_string()
}

pub fn project_id_of_storage_key(key: &str) -> Option<String> {
    let segs: Vec<&str> = key.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    if segs.len() < 3 || segs[0] != "p" {
        return None;
    }
    let pid = segs[1];
    if (1..=64).contains(&pid.len()) && pid.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        Some(pid.to_string())
    } else {
        None
    }
}

fn normalize_storage_key(key: &str) -> String {
    key.replace('\\', "/")
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect::<Vec<_>>()
        .join("/")
}

fn bad_req(code: i32, msg: impl Into<String>, rid: Option<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, code, msg, rid)
}

fn forbidden(code: i32, msg: impl Into<String>, rid: Option<String>) -> ApiError {
    ApiError::new(StatusCode::FORBIDDEN, code, msg, rid)
}

fn content_type_of(key: &str) -> &'static str {
    match ext_of(key).as_str() {
        ".pdf" => "application/pdf",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".png" => "image/png",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".bmp" => "image/bmp",
        ".xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ".docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ".csv" => "text/csv; charset=utf-8",
        ".txt" => "text/plain; charset=utf-8",
        ".zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

async fn assert_project_access(
    pool: &sqlx::postgres::PgPool,
    user: &AuthUser,
    project_id: &str,
    rid: Option<String>,
) -> Result<(), ApiError> {
    if user.is_super_admin {
        return Ok(());
    }
    let exists: Option<(String,)> = sqlx::query_as(r#"SELECT id FROM "Project" WHERE id = $1 LIMIT 1"#)
        .bind(project_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| ApiError::internal(format!("查询项目失败: {}", e), rid.clone()))?;
    let Some(_) = exists else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, 1410, "项目不存在", rid));
    };
    let member: Option<(String,)> = sqlx::query_as(
        r#"SELECT id FROM "ProjectMember" WHERE "projectId" = $1 AND "userId" = $2 LIMIT 1"#,
    )
    .bind(project_id)
    .bind(&user.user_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal(format!("查询项目成员失败: {}", e), rid.clone()))?;
    if member.is_none() {
        return Err(forbidden(1411, "无权访问该项目", rid));
    }
    Ok(())
}

enum LegacyOwner {
    Project(String),
    Global,
    UserOnly(String),
}

/// 历史键（无 `p/<projectId>/` 前缀）反查业务表归属。
async fn resolve_legacy_owner(
    pool: &sqlx::postgres::PgPool,
    key: &str,
) -> Result<Option<LegacyOwner>, ApiError> {
    let vals = [key.to_string(), format!("/api/files/{}", key)];
    let queries: &[(&str, &str)] = &[
        (r#"SELECT "projectId" AS pid, NULL::text AS uid FROM "Contract" WHERE "signedFilePath" = ANY($1) LIMIT 1"#, "p"),
        (
            r#"SELECT c."projectId" AS pid, NULL::text AS uid FROM "ContractAttachment" a JOIN "Contract" c ON c.id = a."contractId" WHERE a.url = ANY($1) LIMIT 1"#,
            "p",
        ),
        (r#"SELECT "projectId" AS pid, NULL::text AS uid FROM "ReceiptOrder" WHERE "scanUrl" = ANY($1) LIMIT 1"#, "p"),
        (r#"SELECT "projectId" AS pid, NULL::text AS uid FROM "Invoice" WHERE "imageUrl" = ANY($1) LIMIT 1"#, "p"),
        (r#"SELECT "projectId" AS pid, NULL::text AS uid FROM "PaymentRecord" WHERE "receiptUrl" = ANY($1) LIMIT 1"#, "p"),
        (r#"SELECT "projectId" AS pid, NULL::text AS uid FROM "FinalSettlement" WHERE "attachmentUrl" = ANY($1) LIMIT 1"#, "p"),
        (r#"SELECT "projectId" AS pid, NULL::text AS uid FROM "ProcurementBidder" WHERE "bidFileUrl" = ANY($1) LIMIT 1"#, "p"),
        (
            r#"SELECT "projectId" AS pid, NULL::text AS uid FROM "LaborAuthLedger" WHERE "idCardFront" = ANY($1) OR "idCardBack" = ANY($1) OR "signatureScreenshot" = ANY($1) OR "signedAuthFile" = ANY($1) LIMIT 1"#,
            "p",
        ),
        (r#"SELECT NULL::text AS pid, NULL::text AS uid FROM "ContractTemplate" WHERE "fileUrl" = ANY($1) LIMIT 1"#, "global"),
        (r#"SELECT "projectId" AS pid, "userId" AS uid FROM "ImportTask" WHERE "errorFileUrl" = ANY($1) LIMIT 1"#, "import"),
    ];
    for (sql, kind) in queries {
        let row = sqlx::query(sql)
            .bind(&vals[..])
            .fetch_optional(pool)
            .await;
        if let Ok(Some(r)) = row {
            let pid: Option<String> = r.try_get("pid").unwrap_or(None);
            let uid: Option<String> = r.try_get("uid").unwrap_or(None);
            if *kind == "global" {
                return Ok(Some(LegacyOwner::Global));
            }
            if *kind == "import" && pid.is_none() {
                if let Some(u) = uid.filter(|s| !s.trim().is_empty()) {
                    return Ok(Some(LegacyOwner::UserOnly(u)));
                }
                continue;
            }
            if let Some(p) = pid.filter(|s| !s.trim().is_empty()) {
                return Ok(Some(LegacyOwner::Project(p)));
            }
        }
    }
    Ok(None)
}

async fn assert_file_ownership(
    pool: &sqlx::postgres::PgPool,
    user: &AuthUser,
    key: &str,
    rid: Option<String>,
) -> Result<(), ApiError> {
    if user.is_super_admin {
        return Ok(());
    }
    if let Some(pid) = project_id_of_storage_key(key) {
        return assert_project_access(pool, user, &pid, rid).await;
    }
    if let Some(owner) = resolve_legacy_owner(pool, key).await? {
        return match owner {
            LegacyOwner::Global => Ok(()),
            LegacyOwner::Project(pid) => assert_project_access(pool, user, &pid, rid).await,
            LegacyOwner::UserOnly(uid) => {
                if uid == user.user_id {
                    Ok(())
                } else {
                    Err(forbidden(1403, "无权访问他人导入错误文件", rid))
                }
            }
        };
    }
    if let Ok(Some(blob)) = sqlx::query(
        r#"SELECT project_id, uploader_id FROM cms_attachment_blobs WHERE storage_key = $1 AND status <> 'DELETED' LIMIT 1"#,
    )
    .bind(key)
    .fetch_optional(pool)
    .await
    {
        let pid: Option<String> = blob.try_get("project_id").ok().flatten();
        if let Some(p) = pid.filter(|s| !s.trim().is_empty()) {
            return assert_project_access(pool, user, &p, rid).await;
        }
        let uploader: Option<String> = blob.try_get("uploader_id").ok().flatten();
        if uploader.as_deref() == Some(user.user_id.as_str()) {
            return Ok(());
        }
    }
    Err(forbidden(
        1403,
        "该文件为历史文件（键内无项目归属），无法确认访问权限；请联系管理员执行迁移后再访问",
        rid,
    ))
}

fn get_storage(state: &AppState) -> Option<Arc<dyn AttachmentStorage>> {
    state.storage.clone()
}

fn storage_not_configured(rid: Option<String>) -> ApiError {
    ApiError::internal("附件存储未初始化", rid)
}

struct PendingItem {
    original_name: String,
    staging_key: String,
    storage_stage_key: Option<String>,
    size: u64,
    sha256: String,
    mime: Option<String>,
}

/// POST /api/files/upload —— 流式 multipart，边收边写暂存文件，两阶段提交后返回 `{fileName,url,key,size}` 数组。
pub async fn upload_files(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(qmap): axum::extract::Query<std::collections::HashMap<String, String>>,
    mut multipart: Multipart,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::POST).await?;
    let storage = get_storage(&state).ok_or_else(|| storage_not_configured(rid.clone()))?;
    let pool = state.pool.as_ref();

    // 项目上下文只从 header / query 取（与 NestJS 一致）
    let project_id = headers
        .get("x-project-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| qmap.get("projectId").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
        .unwrap_or_default();

    if !project_id.is_empty() {
        if let Some(pool) = pool {
            assert_project_access(pool, &user, &project_id, rid.clone()).await?;
        }
    }

    let root = std::env::var("UPLOAD_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| std::path::PathBuf::from("./uploads"));
    tokio::fs::create_dir_all(root.join(".staging")).await.map_err(|e| {
        ApiError::internal(format!("初始化暂存目录失败: {}", e), rid.clone())
    })?;

    let mut pending: Vec<PendingItem> = Vec::new();
    let mut total_bytes = 0u64;

    // 用并发上传信号量控制同时在途的上传请求数量（必须 acquire 持有 permit 才真正限流）
    let _permit_guard = match &state.upload_semaphore {
        Some(sem) => {
            match tokio::time::timeout(
                std::time::Duration::from_secs(60),
                sem.clone().acquire_owned(),
            ).await {
                Ok(Ok(p)) => Some(p),
                _ => return Err(bad_req(1001, "当前上传并发已满，请稍后重试", rid)),
            }
        }
        None => None,
    };

    loop {
        let field_res = tokio::time::timeout(std::time::Duration::from_secs(300), multipart.next_field()).await;
        let field = match field_res {
            Ok(Ok(Some(f))) => f,
            Ok(Ok(None)) => break,
            Ok(Err(e)) => {
                cleanup_pending(&*storage, &pending).await;
                return Err(bad_req(1001, format!("multipart 解析失败：{}", e), rid));
            }
            Err(_) => {
                cleanup_pending(&*storage, &pending).await;
                return Err(bad_req(1001, "上传超时", rid));
            }
        };

        if pending.len() >= MAX_FILES {
            cleanup_pending(&*storage, &pending).await;
            return Err(bad_req(1001, "一次最多上传 10 个文件，请分批上传", rid));
        }

        let raw_name = field.file_name().unwrap_or("file").to_string();
        let safe_display = sanitize_display_name(&raw_name);
        if is_dangerous_upload_name(&safe_display) {
            cleanup_pending(&*storage, &pending).await;
            return Err(bad_req(1001, format!("不允许上传该类型文件：{}", safe_display), rid));
        }
        let mime = field.content_type().map(|s| s.to_string());
        let field_stream = futures_util::stream::unfold(field, |mut f| async move {
            match f.chunk().await {
                Ok(Some(b)) => Some((Ok::<bytes::Bytes, String>(b), f)),
                Ok(None) => None,
                Err(e) => Some((Err::<bytes::Bytes, String>(e.to_string()), f)),
            }
        });
        let fut = spool_stream_to_staging(&root, &safe_display, Box::pin(field_stream), MAX_FILE_SIZE);
        let (staging_key, size, sha256, head) = match fut.await {
            Ok(v) => v,
            Err(e) => {
                cleanup_pending(&*storage, &pending).await;
                if e.starts_with("__LIMIT_EXCEEDED__:") {
                    return Err(bad_req(1001, format!("文件 {} 超过单文件 50MB 上限", safe_display), rid));
                }
                return Err(bad_req(1001, format!("读取上传文件失败：{}", e), rid));
            }
        };

        if size == 0 {
            let _ = tokio::fs::remove_file(root.join(&staging_key)).await;
            cleanup_pending(&*storage, &pending).await;
            return Err(bad_req(1001, "上传的文件不能为空", rid));
        }
        total_bytes += size;
        if total_bytes > MAX_TOTAL_BYTES {
            let _ = tokio::fs::remove_file(root.join(&staging_key)).await;
            cleanup_pending(&*storage, &pending).await;
            return Err(bad_req(1001, "单次上传的文件合计不能超过 50MB，请分批上传", rid));
        }
        if let Some(reason) = sniff_dangerous(&head) {
            let _ = tokio::fs::remove_file(root.join(&staging_key)).await;
            cleanup_pending(&*storage, &pending).await;
            return Err(bad_req(1001, format!("文件 {} {}", safe_display, reason), rid));
        }

        pending.push(PendingItem {
            original_name: safe_display,
            staging_key,
            storage_stage_key: None,
            size,
            sha256,
            mime,
        });
    }

    if pending.is_empty() {
        return Ok((StatusCode::CREATED, Json(ApiResponse::ok_with_request_id(serde_json::json!([]), rid))).into_response());
    }

    let month = chrono::Utc::now().format("%Y-%m").to_string();
    let mut out = Vec::new();
    let mut committed_keys: Vec<String> = Vec::new();
    for item in &pending {
        let sub = if project_id.is_empty() {
            month.clone()
        } else {
            format!("p/{}/{}", project_id, month)
        };
        let final_key = format!("{}/{}{}{}", sub, chrono::Utc::now().timestamp_millis(), format!("-{}", rand8()), ext_of(&item.original_name));
        // 把已写好的本地暂存文件交给存储适配器（S3 会上传到暂存前缀，local 本地复制）
        let local_staged_path = root.join(&item.staging_key);
        let storage_stage_key = format!(".staging/blob-{}", uuid::Uuid::new_v4().simple());
        if let Err(e) = storage.stage_from_file(&storage_stage_key, &local_staged_path).await {
            cleanup_committed_and_pending(&*storage, state.pool.as_ref(), &pending, &committed_keys).await;
            return Err(ApiError::internal(format!("写入对象存储暂存失败: {}", e), rid));
        }
        let _ = tokio::fs::remove_file(&local_staged_path).await;

        let meta = cms_storage::MetaDb::Postgres(state.pool.clone().ok_or_else(|| ApiError::internal("数据库未配置", rid.clone()))?);
        let committed = meta
            .commit_staged_file(
                &*storage,
                &storage_stage_key,
                &final_key,
                item.size,
                &item.sha256,
                if project_id.is_empty() { None } else { Some(project_id.as_str()) },
                Some(&user.user_id),
                None,
                Some(&item.original_name),
                item.mime.as_deref(),
            )
            .await;
        match committed {
            Ok(c) => {
                committed_keys.push(c.key.clone());
                out.push(serde_json::json!({
                    "fileName": item.original_name,
                    "url": format!("/api/files/{}", c.key),
                    "key": c.key,
                    "size": c.size,
                }));
            }
            Err(e) => {
                let _ = storage.delete(&storage_stage_key).await;
                cleanup_committed_and_pending(&*storage, state.pool.as_ref(), &pending, &committed_keys).await;
                return Err(ApiError::internal(format!("保存附件失败: {}", e), rid));
            }
        }
    }

    Ok((StatusCode::CREATED, Json(ApiResponse::ok_with_request_id(serde_json::json!(out), rid))).into_response())
}

async fn cleanup_pending(storage: &dyn AttachmentStorage, items: &[PendingItem]) {
    for it in items {
        let local_tmp = std::env::var("UPLOAD_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| std::path::PathBuf::from("./uploads"))
            .join(&it.staging_key);
        let _ = tokio::fs::remove_file(local_tmp).await;
        if let Some(ik) = &it.storage_stage_key {
            let _ = storage.delete(ik).await;
        }
    }
}

/// 多文件上传中途失败时，清理已写入对象存储与元数据表的已提交附件，避免产生无业务引用的孤儿数据。
async fn cleanup_committed_and_pending(
    storage: &dyn AttachmentStorage,
    pool: Option<&sqlx::postgres::PgPool>,
    pending: &[PendingItem],
    committed_keys: &[String],
) {
    for k in committed_keys {
        let _ = storage.delete(k).await;
        if let Some(p) = pool {
            let _ = sqlx::query("DELETE FROM cms_attachment_blobs WHERE storage_key=$1").bind(k).execute(p).await;
        }
    }
    cleanup_pending(storage, pending).await;
}

fn sanitize_display_name(name: &str) -> String {
    let cleaned: String = name
        .replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or("file")
        .chars()
        .filter(|c| !c.is_control())
        .take(180)
        .collect();
    if cleaned.is_empty() { "file".into() } else { cleaned }
}

fn sniff_dangerous(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(b"MZ") {
        return Some("包含可执行程序特征（PE 文件头）");
    }
    if head.starts_with(b"\x7fELF") {
        return Some("包含可执行程序特征（ELF 文件头）");
    }
    None
}

/// GET /api/files/{*key} —— JWT/Cookie 鉴权 + 项目归属复核 + 流式 Range 响应。
pub async fn serve_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(key_param): Path<String>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    let storage = get_storage(&state).ok_or_else(|| storage_not_configured(rid.clone()))?;
    let key = normalize_storage_key(&key_param);

    // 严格防路径穿越：包含 `..` 或原始反斜杠一律 400
    if key_param.contains("..") || key_param.contains('\\') {
        return Err(bad_req(1001, "非法的文件路径", rid));
    }

    if let Some(pool) = state.pool.as_ref() {
        assert_file_ownership(pool, &user, &key, rid.clone()).await?;
    }

    let Some(total) = storage.size(&key).await.map_err(|e| ApiError::internal(format!("读取附件元数据失败: {}", e), rid.clone()))? else {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, 1001, "文件不存在或已被清理", rid));
    };

    let range_hdr = headers.get("range").and_then(|v| v.to_str().ok());
    let parsed = cms_storage::parse_range(range_hdr, total);

    let (status, body, extra_headers): (StatusCode, Body, Vec<(&str, String)>) = match parsed {
        cms_storage::ParsedRange::Invalid => {
            let mut resp = Response::new(Body::empty());
            *resp.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            let mut h = build_base_headers(&key, total, None);
            h.push(("Content-Range", format!("bytes */{}", total)));
            for (k, v) in h {
                if let (Ok(name), Ok(val)) = (
                    axum::http::header::HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(&v),
                ) {
                    resp.headers_mut().insert(name, val);
                }
            }
            return Ok(resp);
        }
        cms_storage::ParsedRange::Range(start, end) => {
            let (_t, s) = storage
                .open_stream(&key, Some((start, end)))
                .await
                .map_err(|e| ApiError::internal(format!("读取附件流失败: {}", e), rid.clone()))?
                .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, 1001, "文件不存在或已被清理", rid.clone()))?;
            let b = Body::from_stream(s);
            let headers_extra = vec![
                ("Content-Range", format!("bytes {}-{}/{}", start, end, total)),
                ("Content-Length", (end - start + 1).to_string()),
            ];
            (StatusCode::PARTIAL_CONTENT, b, headers_extra)
        }
        cms_storage::ParsedRange::Full => {
            let (_t, s) = storage
                .open_stream(&key, None)
                .await
                .map_err(|e| ApiError::internal(format!("读取附件流失败: {}", e), rid.clone()))?
                .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, 1001, "文件不存在或已被清理", rid.clone()))?;
            let b = Body::from_stream(s);
            let headers_extra = vec![("Content-Length", total.to_string())];
            (StatusCode::OK, b, headers_extra)
        }
    };

    let mut res = Response::new(body);
    *res.status_mut() = status;
    let base = build_base_headers(&key, total, None);
    for (k, v) in base.into_iter().chain(extra_headers.into_iter()) {
        if let (Ok(name), Ok(val)) = (
            axum::http::header::HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(&v),
        ) {
            res.headers_mut().insert(name, val);
        }
    }
    Ok(res)
}

fn build_base_headers(key: &str, _total: u64, _range: Option<(u64, u64)>) -> Vec<(&'static str, String)> {
    vec![
        ("Content-Type", content_type_of(key).to_string()),
        ("Accept-Ranges", "bytes".to_string()),
        ("Cache-Control", "private, max-age=0".to_string()),
        ("X-Content-Type-Options", "nosniff".to_string()),
        ("Content-Security-Policy", "default-src 'none'; sandbox".to_string()),
    ]
}
