//! 本地端 ↔ S3 兼容桶双向同步引擎。
//!
//! 同步范围（全部经 S3 桶，多端直接经 S3 协同）：
//! - 业务对象：`{prefix}/objects/{entityType}/{entityId}.json`（项目 / 供应商 / 合同，含软删除与版本号）
//! - 变更日志：`{prefix}/changes/{deviceId}/{ts}-{entityType}-{entityId}.json`（本设备推送事件）
//! - 冲突记录：`{prefix}/conflicts/{ts}-{entityType}-{entityId}.json`（版本冲突待人工裁决）
//! - 附件文件：`{prefix}/files/{storageKey}`（二进制双向传输）
//! - 快照清单：`{prefix}/manifest.json`（对象计数、设备、同步时间）

use cms_domain::{DomainError, DomainResult};
use crate::local::s3::{S3Client, S3Config, S3Object};
use crate::local::store::{content_type_for_key, now_ms, row_to_contract, row_to_project, row_to_supplier, safe_join, FileRecord, LocalStore};
use cms_sync_core::{
    decide_merge, file_key, file_name_from_storage_key, manifest_key, object_key,
    project_id_from_storage_key, strip_etag, RemoteEntity, SyncReport, SCHEMA_VERSION,
};
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::HashSet;

struct LocalEntityRow {
    entity_type: String,
    id: String,
    version: i64,
    updated_at: i64,
    synced: bool,
    deleted: bool,
    payload: Value,
}

fn table_of(entity_type: &str) -> Option<&'static str> {
    match entity_type {
        "project" => Some("projects"),
        "supplier" => Some("suppliers"),
        "contract" => Some("contracts"),
        _ => None,
    }
}

fn payload_str(payload: &Value, key: &str, default: &str) -> String {
    payload
        .get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| default.to_string())
}

fn payload_opt_str(payload: &Value, key: &str) -> Option<String> {
    payload.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}

fn payload_opt_f64(payload: &Value, key: &str) -> Option<f64> {
    payload.get(key).and_then(|v| v.as_f64())
}

async fn collect_local_entities(store: &LocalStore) -> DomainResult<Vec<LocalEntityRow>> {
    let mut out = Vec::new();
    // projects
    let rows = sqlx::query(
        "SELECT id, code, name, name_abbr, status, description, self_contract_amount, version, synced, deleted, created_at, updated_at FROM projects",
    )
    .fetch_all(&store.pool)
    .await
    .map_err(|e| e.to_string())?;
    for r in rows {
        out.push(LocalEntityRow {
            entity_type: "project".into(),
            id: r.try_get::<String, _>("id").map_err(|e| e.to_string())?,
            version: r.try_get("version").unwrap_or(0),
            updated_at: r.try_get("updated_at").unwrap_or(0),
            synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
            deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
            payload: serde_json::to_value(row_to_project(&r)?)
                .map_err(|e| DomainError::Internal(e.to_string()))?,
        });
    }
    // suppliers
    let rows = sqlx::query(
        "SELECT id, name, legal_person, contact_name, contact_phone, status, version, synced, deleted, created_at, updated_at FROM suppliers",
    )
    .fetch_all(&store.pool)
    .await
    .map_err(|e| e.to_string())?;
    for r in rows {
        out.push(LocalEntityRow {
            entity_type: "supplier".into(),
            id: r.try_get::<String, _>("id").map_err(|e| e.to_string())?,
            version: r.try_get("version").unwrap_or(0),
            updated_at: r.try_get("updated_at").unwrap_or(0),
            synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
            deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
            payload: serde_json::to_value(row_to_supplier(&r)?)
                .map_err(|e| DomainError::Internal(e.to_string()))?,
        });
    }
    // contracts
    let rows = sqlx::query(
        "SELECT id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, remark, version, synced, deleted, created_at, updated_at FROM contracts",
    )
    .fetch_all(&store.pool)
    .await
    .map_err(|e| e.to_string())?;
    for r in rows {
        out.push(LocalEntityRow {
            entity_type: "contract".into(),
            id: r.try_get::<String, _>("id").map_err(|e| e.to_string())?,
            version: r.try_get("version").unwrap_or(0),
            updated_at: r.try_get("updated_at").unwrap_or(0),
            synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
            deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
            payload: serde_json::to_value(row_to_contract(&r)?)
                .map_err(|e| DomainError::Internal(e.to_string()))?,
        });
    }
    Ok(out)
}

async fn local_state_of(store: &LocalStore, entity_type: &str, id: &str) -> DomainResult<Option<(i64, i64, bool)>> {
    let Some(table) = table_of(entity_type) else { return Ok(None) };
    let sql = format!("SELECT version, updated_at, synced FROM {} WHERE id = ?", table);
    let row = sqlx::query(&sql)
        .bind(id)
        .fetch_optional(&store.pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(row.map(|r| {
        (
            r.try_get("version").unwrap_or(0),
            r.try_get("updated_at").unwrap_or(0),
            r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
        )
    }))
}

async fn apply_remote_to_local(store: &LocalStore, remote: &RemoteEntity) -> DomainResult<()> {
    let p = &remote.payload;
    let deleted: i64 = if remote.deleted { 1 } else { 0 };
    match remote.entity_type.as_str() {
        "project" => {
            sqlx::query(
                r#"INSERT INTO projects (id, code, name, name_abbr, status, description, self_contract_amount, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     code = excluded.code,
                     name = excluded.name,
                     name_abbr = excluded.name_abbr,
                     status = excluded.status,
                     description = excluded.description,
                     self_contract_amount = excluded.self_contract_amount,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "code", &remote.entity_id))
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "nameAbbr"))
            .bind(payload_opt_str(p, "status"))
            .bind(payload_opt_str(p, "description"))
            .bind(payload_opt_f64(p, "selfContractAmount"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
        }
        "supplier" => {
            sqlx::query(
                r#"INSERT INTO suppliers (id, name, legal_person, contact_name, contact_phone, status, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     name = excluded.name,
                     legal_person = excluded.legal_person,
                     contact_name = excluded.contact_name,
                     contact_phone = excluded.contact_phone,
                     status = excluded.status,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "legalPerson"))
            .bind(payload_opt_str(p, "contactName"))
            .bind(payload_opt_str(p, "contactPhone"))
            .bind(payload_opt_str(p, "status"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
        }
        "contract" => {
            sqlx::query(
                r#"INSERT INTO contracts (id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, remark, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id,
                     contract_code = excluded.contract_code,
                     name = excluded.name,
                     supplier_id = excluded.supplier_id,
                     contract_amount = excluded.contract_amount,
                     status = excluded.status,
                     sign_date = excluded.sign_date,
                     remark = excluded.remark,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_opt_str(p, "contractCode"))
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "supplierId"))
            .bind(payload_opt_f64(p, "contractAmount"))
            .bind(payload_opt_str(p, "status"))
            .bind(payload_opt_str(p, "signDate"))
            .bind(payload_opt_str(p, "remark"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
        }
        other => return Err(DomainError::BadRequest(format!("未知同步实体类型: {}", other))),
    }
    Ok(())
}

async fn mark_local_synced(store: &LocalStore, entity_type: &str, id: &str, new_version: i64) -> DomainResult<()> {
    let Some(table) = table_of(entity_type) else { return Ok(()) };
    let sql = format!("UPDATE {} SET version = ?, synced = 1 WHERE id = ?", table);
    sqlx::query(&sql)
        .bind(new_version)
        .bind(id)
        .execute(&store.pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

async fn pull_files(
    store: &LocalStore,
    client: &S3Client,
    prefix: &str,
    report: &mut SyncReport,
) -> DomainResult<()> {
    let files_prefix = format!("{}/files/", prefix.trim_matches('/'));
    let remote_objs: Vec<S3Object> = client.list_objects(&files_prefix).await?;
    for obj in remote_objs {
        let Some(storage_key) = obj.key.strip_prefix(&files_prefix) else { continue };
        if storage_key.is_empty() || !crate::local::store::is_safe_storage_key(storage_key) {
            continue;
        }
        let etag = strip_etag(&obj.etag);
        let local_rec = store.get_file(storage_key).await?;
        let local_path = safe_join(&store.files_dir, storage_key);
        let Some(local_abs) = local_path else { continue };
        let local_exists = tokio::fs::metadata(&local_abs)
            .await
            .map(|m| m.len() == obj.size as u64)
            .unwrap_or(false);
        let already_synced = local_rec
            .as_ref()
            .map(|r| r.sync_state == "SYNCED" && r.s3_etag.as_deref() == Some(etag.as_str()))
            .unwrap_or(false);
        if local_exists && already_synced {
            continue;
        }
        let Some(bytes) = client.get_object(&obj.key).await? else { continue };
        if let Some(parent) = local_abs.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("创建本地附件目录失败: {}", e))?;
        }
        tokio::fs::write(&local_abs, &bytes)
            .await
            .map_err(|e| format!("写入本地附件 {} 失败: {}", storage_key, e))?;
        let rec = FileRecord {
            storage_key: storage_key.to_string(),
            project_id: project_id_from_storage_key(storage_key),
            file_name: file_name_from_storage_key(storage_key),
            size: bytes.len() as i64,
            content_type: Some(content_type_for_key(storage_key).to_string()),
            local_path: storage_key.to_string(),
            s3_etag: Some(etag),
            sync_state: "SYNCED".into(),
        };
        store.insert_file(&rec).await?;
        store.mark_file_synced(storage_key, &rec.s3_etag.clone().unwrap_or_default()).await?;
        report.files_downloaded += 1;
    }
    Ok(())
}

async fn push_files(
    store: &LocalStore,
    client: &S3Client,
    prefix: &str,
    report: &mut SyncReport,
) -> DomainResult<()> {
    let unsynced = store.list_unsynced_files().await?;
    for rec in unsynced {
        let Some(path) = safe_join(&store.files_dir, &rec.storage_key) else { continue };
        let bytes = match tokio::fs::read(&path).await {
            Ok(b) => b,
            Err(e) => {
                report.errors.push(format!("读取本地附件 {} 失败: {}", rec.storage_key, e));
                continue;
            }
        };
        let target = file_key(prefix, &rec.storage_key);
        let ct = content_type_for_key(&rec.storage_key);
        match client.put_object(&target, bytes, Some(ct)).await {
            Ok(etag) => {
                store.mark_file_synced(&rec.storage_key, &etag).await?;
                report.files_uploaded += 1;
            }
            Err(e) => report.errors.push(format!("上传附件 {} 失败: {}", rec.storage_key, e)),
        }
    }
    Ok(())
}

pub async fn run_sync(store: &LocalStore) -> DomainResult<SyncReport> {
    let Some(cfg) = store.get_s3_config().await? else {
        return Err(DomainError::BadRequest("尚未配置 S3（请先填写 endpoint/region/bucket/accessKey/secretKey）".into()));
    };
    let cfg = cfg.normalized();
    let client = S3Client::new(cfg.clone())?;
    let prefix = cfg.prefix.clone();
    let started = now_ms();
    let mut report = SyncReport {
        last_sync_at: started,
        manifest_key: manifest_key(&prefix),
        endpoint: cfg.endpoint.clone(),
        bucket: cfg.bucket.clone(),
        ..Default::default()
    };

    // 1. 拉取远端业务对象并合并
    let objects_prefix = format!("{}/objects/", prefix.trim_matches('/'));
    let remote_list = client.list_objects(&objects_prefix).await?;
    let mut conflicts: HashSet<(String, String)> = HashSet::new();
    for obj in remote_list.iter().filter(|o| o.key.ends_with(".json")) {
        let Some(bytes) = client.get_object(&obj.key).await? else { continue };
        let remote: RemoteEntity = match serde_json::from_slice(&bytes) {
            Ok(r) => r,
            Err(e) => {
                report.errors.push(format!("解析远端对象 {} 失败: {}", obj.key, e));
                continue;
            }
        };
        if table_of(&remote.entity_type).is_none() {
            continue;
        }
        match local_state_of(store, &remote.entity_type, &remote.entity_id).await? {
            None => {
                apply_remote_to_local(store, &remote).await?;
                report.pulled += 1;
            }
            Some((lv, lu, lsynced)) => {
                let (remote_wins, conflict) = decide_merge(lv, lu, lsynced, remote.version, remote.updated_at);
                if conflict {
                    report.conflicts += 1;
                    conflicts.insert((remote.entity_type.clone(), remote.entity_id.clone()));
                    let ck = format!(
                        "{}/conflicts/{}-{}-{}.json",
                        prefix.trim_matches('/'),
                        now_ms(),
                        remote.entity_type,
                        remote.entity_id
                    );
                    let cbody = serde_json::to_vec(&json!({
                        "detectedAt": now_ms(),
                        "deviceId": store.device_id,
                        "remote": remote,
                    }))
                    .unwrap_or_default();
                    let _ = client.put_object(&ck, cbody, Some("application/json")).await;
                } else if remote_wins {
                    apply_remote_to_local(store, &remote).await?;
                    report.pulled += 1;
                }
            }
        }
    }

    // 2. 推送本地有改动的业务对象（version+1）
    let locals = collect_local_entities(store).await?;
    for local in locals.into_iter().filter(|e| !e.synced) {
        if conflicts.contains(&(local.entity_type.clone(), local.id.clone())) {
            continue;
        }
        let new_version = local.version + 1;
        let remote = RemoteEntity {
            schema_version: SCHEMA_VERSION,
            entity_type: local.entity_type.clone(),
            entity_id: local.id.clone(),
            version: new_version,
            updated_at: local.updated_at,
            device_id: store.device_id.clone(),
            deleted: local.deleted,
            payload: local.payload.clone(),
        };
        let key = object_key(&prefix, &local.entity_type, &local.id);
        let body = serde_json::to_vec(&remote).map_err(|e| e.to_string())?;
        match client.put_object(&key, body, Some("application/json")).await {
            Ok(_) => {
                mark_local_synced(store, &local.entity_type, &local.id, new_version).await?;
                report.pushed += 1;
                // 变更日志
                let ck = format!(
                    "{}/changes/{}/{}-{}-{}.json",
                    prefix.trim_matches('/'),
                    store.device_id,
                    now_ms(),
                    local.entity_type,
                    local.id
                );
                let clog = serde_json::to_vec(&json!({
                    "action": "push",
                    "at": now_ms(),
                    "entityType": remote.entity_type,
                    "entityId": remote.entity_id,
                    "version": remote.version,
                    "updatedAt": remote.updated_at,
                    "deviceId": remote.device_id,
                    "deleted": remote.deleted,
                }))
                .unwrap_or_default();
                let _ = client.put_object(&ck, clog, Some("application/json")).await;
            }
            Err(e) => report.errors.push(format!("推送 {} 失败: {}", key, e)),
        }
    }

    // 3. 附件双向同步（先拉远端，再推本地未同步）
    pull_files(store, &client, &prefix, &mut report).await?;
    push_files(store, &client, &prefix, &mut report).await?;

    // 4. 写入快照清单 manifest.json
    let now = now_ms();
    report.last_sync_at = now;
    let counts = (
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM projects WHERE deleted = 0").fetch_one(&store.pool).await.unwrap_or(0),
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM suppliers WHERE deleted = 0").fetch_one(&store.pool).await.unwrap_or(0),
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM contracts WHERE deleted = 0").fetch_one(&store.pool).await.unwrap_or(0),
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM files").fetch_one(&store.pool).await.unwrap_or(0),
    );
    let manifest = json!({
        "schemaVersion": SCHEMA_VERSION,
        "updatedAt": now,
        "deviceId": store.device_id,
        "prefix": prefix,
        "counts": {
            "projects": counts.0,
            "suppliers": counts.1,
            "contracts": counts.2,
            "files": counts.3,
        },
        "lastReport": {
            "pushed": report.pushed,
            "pulled": report.pulled,
            "filesUploaded": report.files_uploaded,
            "filesDownloaded": report.files_downloaded,
            "conflicts": report.conflicts,
        }
    });
    let mkey = manifest_key(&prefix);
    let mbody = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    if let Err(e) = client.put_object(&mkey, mbody, Some("application/json")).await {
        report.errors.push(format!("写入 manifest 失败: {}", e));
    }

    // 5. 记录本地同步状态
    let report_json = serde_json::to_string(&report).map_err(|e| e.to_string())?;
    store.set_meta("last_sync_at", &now.to_string()).await?;
    store.set_meta("last_sync_report", &report_json).await?;
    let errors_joined: Option<String> = if report.errors.is_empty() {
        None
    } else {
        Some(report.errors.join("; "))
    };
    store
        .record_sync_log(
            started,
            now,
            report.pushed,
            report.pulled,
            report.files_uploaded,
            report.files_downloaded,
            report.conflicts,
            errors_joined.as_deref(),
        )
        .await?;
    Ok(report)
}

pub async fn test_s3_connection(cfg: S3Config) -> DomainResult<usize> {
    let client = S3Client::new(cfg).map_err(DomainError::External)?;
    client.test_connection().await.map_err(DomainError::External)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use axum::extract::{Path as AxPath, Query as AxQuery, State as AxState};
    use axum::http::{header, Response as HttpResponse, StatusCode};
    use axum::routing::{get, put};
    use axum::Router;
    use sha2::{Digest, Sha256};
    use sqlx::sqlite::SqlitePoolOptions;
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct MockS3 {
        objects: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    }

    fn etag_of(bytes: &[u8]) -> String {
        format!("\"{}\"", hex::encode(Sha256::digest(bytes)))
    }

    async fn mock_put(
        AxState(s3): AxState<MockS3>,
        AxPath((bucket, key)): AxPath<(String, String)>,
        body: Bytes,
    ) -> HttpResponse<axum::body::Body> {
        let etag = etag_of(&body);
        s3.objects.lock().unwrap().insert(format!("{}/{}", bucket, key), body.to_vec());
        axum::response::Response::builder()
            .status(StatusCode::OK)
            .header("etag", etag)
            .body(axum::body::Body::empty())
            .unwrap()
    }

    async fn mock_get(
        AxState(s3): AxState<MockS3>,
        AxPath((bucket, key)): AxPath<(String, String)>,
    ) -> HttpResponse<axum::body::Body> {
        match s3.objects.lock().unwrap().get(&format!("{}/{}", bucket, key)).cloned() {
            Some(bytes) => axum::response::Response::builder()
                .status(StatusCode::OK)
                .body(axum::body::Body::from(bytes))
                .unwrap(),
            None => axum::response::Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(axum::body::Body::empty())
                .unwrap(),
        }
    }

    async fn mock_list(
        AxState(s3): AxState<MockS3>,
        AxPath(bucket): AxPath<String>,
        AxQuery(q): AxQuery<HashMap<String, String>>,
    ) -> HttpResponse<String> {
        let prefix = q.get("prefix").cloned().unwrap_or_default();
        let full_prefix = format!("{}/{}", bucket, prefix);
        let mut contents = String::new();
        for (full_key, bytes) in s3.objects.lock().unwrap().iter() {
            if full_key.starts_with(&full_prefix) {
                let key = &full_key[bucket.len() + 1..];
                contents.push_str(&format!(
                    "<Contents><Key>{}</Key><Size>{}</Size><ETag>{}</ETag></Contents>",
                    key,
                    bytes.len(),
                    etag_of(bytes)
                ));
            }
        }
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult><IsTruncated>false</IsTruncated>{}</ListBucketResult>",
            contents
        );
        axum::response::Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/xml")
            .body(xml)
            .unwrap()
    }

    #[tokio::test]
    async fn two_devices_sync_objects_and_files_via_mock_s3() {
        let s3_state = MockS3::default();
        let mock = Router::new()
            .route("/:bucket", get(mock_list))
            .route("/:bucket/*key", put(mock_put).get(mock_get))
            .with_state(s3_state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });

        let dir_a = std::env::temp_dir().join(format!("cms-sync-a-{}", uuid::Uuid::new_v4().simple()));
        let dir_b = std::env::temp_dir().join(format!("cms-sync-b-{}", uuid::Uuid::new_v4().simple()));
        let a = LocalStore::open(Path::new(":memory:"), &dir_a, Some("dev-a".into())).await.unwrap();
        let b = LocalStore::open(Path::new(":memory:"), &dir_b, Some("dev-b".into())).await.unwrap();
        let cfg = S3Config {
            endpoint: format!("http://{}", addr),
            region: "us-east-1".into(),
            bucket: "cms-test".into(),
            access_key: "ak".into(),
            secret_key: "sk".into(),
            prefix: "cms/v1".into(),
            force_path_style: true,
        };
        a.save_s3_config(&cfg).await.unwrap();
        b.save_s3_config(&cfg).await.unwrap();

        // 设备 A 独立创建项目 / 供应商 / 合同与附件
        let proj = a.create_project(&serde_json::json!({"code": "P-S3", "name": "S3协同项目", "synced": 0})).await.unwrap();
        let pid = proj.id.clone();
        let sup = a.create_supplier(&serde_json::json!({"name": "S3供应商"})).await.unwrap();
        let sup_id = sup.id.clone();
        a.create_contract(&serde_json::json!({"name": "S3合同", "supplierId": sup_id, "contractAmount": 88.8}), Some(&pid))
            .await
            .unwrap();
        let file_key = format!("p/{}/2026-12/doc.txt", pid);
        let file_abs = a.files_dir.join("p").join(&pid).join("2026-12").join("doc.txt");
        tokio::fs::create_dir_all(file_abs.parent().unwrap()).await.unwrap();
        tokio::fs::write(&file_abs, b"hello s3 sync").await.unwrap();
        a.insert_file(&FileRecord {
            storage_key: file_key.clone(),
            project_id: Some(pid.clone()),
            file_name: "doc.txt".into(),
            size: 13,
            content_type: Some("text/plain".into()),
            local_path: file_key.clone(),
            s3_etag: None,
            sync_state: "LOCAL_ONLY".into(),
        })
        .await
        .unwrap();

        let ra = run_sync(&a).await.unwrap();
        assert!(ra.pushed >= 4, "pushed={} errors={:?}", ra.pushed, ra.errors);
        assert_eq!(ra.files_uploaded, 1, "errors={:?}", ra.errors);
        assert!(ra.errors.is_empty(), "errors: {:?}", ra.errors);

        // 设备 B 从 S3 拉取全部对象与附件
        let rb = run_sync(&b).await.unwrap();
        assert!(rb.pulled >= 4, "pulled={} errors={:?}", rb.pulled, rb.errors);
        assert_eq!(rb.files_downloaded, 1, "errors={:?}", rb.errors);
        let pb = b.get_project(&pid).await.unwrap().unwrap();
        assert_eq!(pb.name, "S3协同项目");
        assert!(b.get_supplier(&sup_id).await.unwrap().is_some());
        let file_bytes = tokio::fs::read(b.files_dir.join(&file_key)).await.unwrap();
        assert_eq!(file_bytes, b"hello s3 sync");

        // 设备 B 本地修改项目 → 同步到 S3 → 设备 A 拉取到新名称
        b.update_project(&pid, &serde_json::json!({"name": "S3协同项目-改"})).await.unwrap();
        let rb2 = run_sync(&b).await.unwrap();
        assert!(rb2.pushed >= 1, "errors={:?}", rb2.errors);
        let ra2 = run_sync(&a).await.unwrap();
        assert!(ra2.pulled >= 1, "errors={:?}", ra2.errors);
        let pa = a.get_project(&pid).await.unwrap().unwrap();
        assert_eq!(pa.name, "S3协同项目-改");
        assert!(pa.version > 0);

        server_task.abort();
        let _ = tokio::fs::remove_dir_all(&dir_a).await;
        let _ = tokio::fs::remove_dir_all(&dir_b).await;
        let _ = SqlitePoolOptions::new(); // keep import used
    }
}
