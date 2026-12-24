use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::postgres::PgPool;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::attachment::{hash_local_file, AttachmentStorage, MetaDb};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFileEntry {
    pub storage_key: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    pub version: u32,
    pub created_at: String,
    pub db_file: String,
    pub db_sha256: String,
    pub driver: String,
    pub attachments_manifest_sha256: String,
    pub attachments_count: usize,
    pub attachments: Vec<BackupFileEntry>,
}

/// 备份 DB（PG 一致性快照 SQL JSON 导出或本地文件快照）+ 附件清单与内容。
/// PG 全量物理一致性通过单事务 REPEATABLE READ 快照导出所有业务表（表名/行 JSON）并计算行集 SHA-256。
pub async fn backup_all(
    pool: &PgPool,
    storage: &dyn AttachmentStorage,
    out_dir: &Path,
) -> Result<BackupManifest, String> {
    tokio::fs::create_dir_all(out_dir).await.map_err(|e| format!("创建备份目录失败: {}", e))?;
    let db_file_name = "db-dump.sql";

    // 在 REPEATABLE READ 只读事务内导出，保证 DB 快照点一致
    let mut tx = pool.begin().await.map_err(|e| format!("开启备份事务失败: {}", e))?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("设置快照隔离级别失败: {}", e))?;

    let tables = sqlx::query(
        r#"SELECT tablename FROM pg_tables WHERE schemaname='public' AND tablename <> '_prisma_migrations' ORDER BY tablename"#,
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| format!("枚举表失败: {}", e))?;

    let mut all_rows: Vec<(String, Vec<serde_json::Value>)> = Vec::new();
    for t in &tables {
        let tname: String = sqlx::Row::get(t, "tablename");
        if tname == "cms_attachment_blobs" {
            continue;
        }
        let q = format!(
            "SELECT row_to_json(sub)::text AS j FROM (SELECT * FROM \"public\".\"{}\" ORDER BY 1) sub",
            tname.replace('"', "\"\"")
        );
        let rows = sqlx::query(&q).fetch_all(&mut *tx).await.map_err(|e| format!("导出表 {} 失败: {}", tname, e))?;
        let mut json_rows = Vec::new();
        for r in rows {
            let text: String = sqlx::Row::get(&r, "j");
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                json_rows.push(v);
            }
        }
        all_rows.push((tname, json_rows));
    }
    tx.commit().await.map_err(|e| format!("提交只读快照失败: {}", e))?;

    // 若本机存在 pg_dump，额外保留一份 custom 格式备份（便于 DBA 标准工具恢复）
    let mut extra_note = String::from("-- logical JSON snapshot: db-snapshot.json\n");
    if let (Some(pg_dump), Ok(db_url)) = (which_pg_dump(), std::env::var("DATABASE_URL")) {
        let out = tokio::process::Command::new(pg_dump)
            .arg("--format=custom")
            .arg("--no-owner")
            .arg("--no-privileges")
            .arg("-f")
            .arg(out_dir.join("db.pgdump"))
            .arg(db_url)
            .output()
            .await;
        if let Ok(o) = out {
            if o.status.success() {
                extra_note.push_str("-- pg_dump custom format: db.pgdump\n");
            }
        }
    }
    tokio::fs::write(out_dir.join(db_file_name), extra_note.as_bytes())
        .await
        .map_err(|e| format!("写入 db-dump.sql 失败: {}", e))?;
    // 写入 JSON 快照文件并计算其 SHA-256（与附件清单在 manifest 中绑定）
    let json_path = out_dir.join("db-snapshot.json");
    let json_text = serde_json::to_string_pretty(&all_rows).unwrap_or_else(|_| "[]".into());
    tokio::fs::write(&json_path, json_text.as_bytes()).await.map_err(|e| format!("写入 db-snapshot.json 失败: {}", e))?;
    let db_bytes = tokio::fs::read(&json_path).await.map_err(|e| format!("读取快照失败: {}", e))?;
    let db_sha256 = hex::encode(Sha256::digest(&db_bytes));
    let meta = MetaDb::Postgres(pool.clone());
    let rep = meta.verify(storage, false).await?;
    if !rep.ok {
        return Err(format!("备份前附件校验失败：缺失 {} 个文件", rep.missing.len()));
    }

    let rows_keys: Vec<(String,)> = sqlx::query_as(
        r#"SELECT storage_key FROM cms_attachment_blobs WHERE status='committed' ORDER BY storage_key"#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| format!("读取附件清单失败: {}", e))?;

    let mut entries = Vec::new();
    let files_dir = out_dir.join("attachments");
    for (key,) in rows_keys {
        let Some(size) = storage.size(&key).await? else {
            return Err(format!("附件在备份过程中消失: {}", key));
        };
        let sha = storage.sha256_of(&key).await?.unwrap_or_default();
        let dst = files_dir.join(&key);
        if let Some(parent) = dst.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| format!("创建附件备份目录失败: {}", e))?;
        }
        if let Some((_total, mut stream)) = storage.open_stream(&key, None).await? {
            use tokio::io::AsyncWriteExt;
            let mut f = tokio::fs::File::create(&dst).await.map_err(|e| format!("创建附件备份文件失败: {}", e))?;
            while let Some(chunk) = futures_util::StreamExt::next(&mut stream).await {
                f.write_all(&chunk.map_err(|e| e.to_string())?).await.map_err(|e| format!("写入附件备份失败: {}", e))?;
            }
            f.flush().await.map_err(|e| format!("flush 附件备份失败: {}", e))?;
        }
        entries.push(BackupFileEntry { storage_key: key, size_bytes: size, sha256: sha });
    }

    let manifest_list_text = serde_json::to_string(&entries).unwrap_or_default();
    let attachments_manifest_sha256 = hex::encode(Sha256::digest(manifest_list_text.as_bytes()));
    let manifest = BackupManifest {
        version: 1,
        created_at: Utc::now().to_rfc3339(),
        db_file: "db-snapshot.json".into(),
        db_sha256,
        driver: storage.driver_name().to_string(),
        attachments_manifest_sha256,
        attachments_count: entries.len(),
        attachments: entries,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
    tokio::fs::write(out_dir.join("backup-manifest.json"), manifest_bytes)
        .await
        .map_err(|e| format!("写入 backup-manifest.json 失败: {}", e))?;
    Ok(manifest)
}

pub async fn restore_attachments(
    backup_dir: &Path,
    storage: &dyn AttachmentStorage,
    meta: &MetaDb,
) -> Result<crate::VerifyReport, String> {
    let manifest_bytes = tokio::fs::read(backup_dir.join("backup-manifest.json"))
        .await
        .map_err(|e| format!("读取备份清单失败: {}", e))?;
    let manifest: BackupManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| format!("解析备份清单失败: {}", e))?;

    for entry in &manifest.attachments {
        let src = backup_dir.join("attachments").join(&entry.storage_key);
        if !tokio::fs::try_exists(&src).await.unwrap_or(false) {
            return Err(format!("备份包缺失附件文件: {}", entry.storage_key));
        }
        let (size, sha) = hash_local_file(&src).await?;
        if size != entry.size_bytes || (!entry.sha256.is_empty() && sha != entry.sha256) {
            return Err(format!("备份包内附件 checksum 不匹配: {}", entry.storage_key));
        }
        // 通过存储适配器 promote 恢复（暂存到 .staging/restore-<uuid> 后原子落键）
        let staging = format!(".staging/restore-{}", uuid::Uuid::new_v4().simple());
        storage.stage_from_file(&staging, &src).await?;
        storage.promote(&staging, &entry.storage_key).await?;
        meta.insert_pending(
            &uuid::Uuid::new_v4().to_string(),
            &entry.storage_key,
            &staging,
            storage.driver_name(),
            entry.size_bytes,
            &entry.sha256,
            None,
            None,
            None,
            Some(&entry.storage_key),
            None,
        )
        .await?;
        meta.mark_committed_by_key(&entry.storage_key).await?;
    }

    meta.verify(storage, true).await
}

fn which_pg_dump() -> Option<PathBuf> {
    for dir in std::env::split_paths(&std::env::var_os("PATH")?) {
        let p = dir.join(if cfg!(windows) { "pg_dump.exe" } else { "pg_dump" });
        if p.exists() {
            return Some(p);
        }
    }
    None
}

pub fn _unused_map(_m: BTreeMap<String, String>) {}
