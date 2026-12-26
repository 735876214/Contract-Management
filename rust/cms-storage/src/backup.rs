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
    // 若本机存在 pg_dump，在同一个 REPEATABLE READ 事务仍打开时通过 pg_export_snapshot() 导出一致性物理备份
    let mut extra_note = String::from("-- PostgreSQL logical snapshot: db-snapshot.json (由 cms-admin restore --restore-db 单事务恢复)\n");
    match (which_pg_dump(), std::env::var("DATABASE_URL")) {
        (Some(pg_dump), Ok(db_url)) => {
            let snap_id: String = sqlx::query_scalar("SELECT pg_export_snapshot()")
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| format!("导出 PostgreSQL 事务快照失败: {}", e))?;
            let (safe_url, pg_pw) = split_pg_url_password(&db_url);
            let mut cmd = tokio::process::Command::new(&pg_dump);
            cmd.arg("--format=custom")
                .arg("--no-owner")
                .arg("--no-privileges")
                .arg(format!("--snapshot={}", snap_id))
                .arg("-f")
                .arg(out_dir.join("db.pgdump"))
                .arg(&safe_url);
            if let Some(pw) = pg_pw {
                cmd.env("PGPASSWORD", pw);
            }
            let out = cmd
                .output()
                .await
                .map_err(|e| format!("调用 pg_dump 失败: {}", e))?;
            if !out.status.success() {
                return Err(format!("pg_dump 执行失败: {}", String::from_utf8_lossy(&out.stderr)));
            }
            extra_note.push_str("-- 同时已生成同快照点物理备份 db.pgdump\n");
        }
        (None, _) => {
            extra_note.push_str("-- WARN: 当前环境未安装 pg_dump，仅生成 db-snapshot.json 逻辑快照（可通过纯 Rust 事务恢复）\n");
        }
        _ => {}
    }
    tx.commit().await.map_err(|e| format!("提交只读快照失败: {}", e))?;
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
        let dst = crate::attachment::safe_join(&files_dir, &key)?;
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

    // 校验备份附件清单整体 SHA-256（防清单被篡改或混用不同备份目录）
    let list_bytes = serde_json::to_vec(&manifest.attachments)
        .map_err(|e| format!("序列化附件清单失败: {}", e))?;
    let actual_list_sha = hex::encode(Sha256::digest(&list_bytes));
    if actual_list_sha != manifest.attachments_manifest_sha256 {
        return Err("备份附件清单 SHA-256 与 backup-manifest.json 记录不符，备份包可能已被篡改，拒绝恢复".into());
    }

    let attachments_root = backup_dir.join("attachments");
    let mut restored_items: Vec<(String, String)> = Vec::new();
    for entry in &manifest.attachments {
        let src = match crate::attachment::safe_join(&attachments_root, &entry.storage_key) {
            Ok(p) => p,
            Err(e) => {
                rollback_restored_attachments(storage, meta, &restored_items).await;
                return Err(e);
            }
        };
        if !tokio::fs::try_exists(&src).await.unwrap_or(false) {
            rollback_restored_attachments(storage, meta, &restored_items).await;
            return Err(format!("备份包缺失附件文件: {}", entry.storage_key));
        }
        let (size, sha) = match hash_local_file(&src).await {
            Ok(v) => v,
            Err(e) => {
                rollback_restored_attachments(storage, meta, &restored_items).await;
                return Err(e);
            }
        };
        if size != entry.size_bytes || (!entry.sha256.is_empty() && sha != entry.sha256) {
            rollback_restored_attachments(storage, meta, &restored_items).await;
            return Err(format!("备份包内附件 checksum 不匹配: {}", entry.storage_key));
        }
        match meta.has_committed_storage_key(&entry.storage_key).await {
            Ok(true) => {
                rollback_restored_attachments(storage, meta, &restored_items).await;
                return Err(format!("目标存储中已存在同 key 的已提交附件，拒绝覆盖: {}", entry.storage_key));
            }
            Ok(false) => {}
            Err(e) => {
                rollback_restored_attachments(storage, meta, &restored_items).await;
                return Err(e);
            }
        }
        let staging = format!(".staging/restore-{}", uuid::Uuid::new_v4().simple());
        let final_sha = if entry.sha256.is_empty() { sha.as_str() } else { entry.sha256.as_str() };
        if let Err(e) = storage.stage_from_file(&staging, &src).await {
            rollback_restored_attachments(storage, meta, &restored_items).await;
            return Err(e);
        }
        let row_id = uuid::Uuid::new_v4().to_string();
        if let Err(e) = meta
            .insert_pending(
                &row_id,
                &entry.storage_key,
                &staging,
                storage.driver_name(),
                entry.size_bytes,
                final_sha,
                None,
                None,
                None,
                Some(&entry.storage_key),
                None,
            )
            .await
        {
            let _ = storage.delete(&staging).await;
            rollback_restored_attachments(storage, meta, &restored_items).await;
            return Err(e);
        }
        if let Err(e) = storage.promote(&staging, &entry.storage_key).await {
            let _ = meta.mark_orphan_or_delete_row(&row_id).await;
            let _ = storage.delete(&staging).await;
            rollback_restored_attachments(storage, meta, &restored_items).await;
            return Err(e);
        }
        if let Err(e) = meta
            .mark_restored_committed(&entry.storage_key, entry.size_bytes, final_sha)
            .await
        {
            let _ = storage.delete(&entry.storage_key).await;
            let _ = meta.mark_orphan_or_delete_row(&row_id).await;
            rollback_restored_attachments(storage, meta, &restored_items).await;
            return Err(e);
        }
        restored_items.push((row_id, entry.storage_key.clone()));
    }

    meta.verify(storage, true).await
}

async fn rollback_restored_attachments(
    storage: &dyn AttachmentStorage,
    meta: &MetaDb,
    items: &[(String, String)],
) {
    for (row_id, key) in items.iter().rev() {
        let _ = storage.delete(key).await;
        let _ = meta.delete_restored_row_by_id(row_id).await;
    }
}

/// 使用备份包内的 `db-snapshot.json`（经 `db_sha256` 强校验）在单事务内原子恢复业务数据库。
/// 通过 `SET LOCAL session_replication_role = replica` 临时挂起外键触发器，先 TRUNCATE 再逐表批量 INSERT，
/// 若任意行类型不匹配或约束冲突，整个事务回滚，绝不留下半恢复状态。
pub async fn restore_db_from_snapshot(pool: &PgPool, backup_dir: &Path) -> Result<usize, String> {
    let manifest_bytes = tokio::fs::read(backup_dir.join("backup-manifest.json"))
        .await
        .map_err(|e| format!("读取备份清单失败: {}", e))?;
    let manifest: BackupManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| format!("解析备份清单失败: {}", e))?;
    let snap_bytes = tokio::fs::read(backup_dir.join(&manifest.db_file))
        .await
        .map_err(|e| format!("读取 DB 快照 {} 失败: {}", manifest.db_file, e))?;
    let actual_sha = hex::encode(Sha256::digest(&snap_bytes));
    if actual_sha != manifest.db_sha256 {
        return Err(format!("DB 快照 SHA-256 不匹配（期望 {}，实际 {}），拒绝恢复", manifest.db_sha256, actual_sha));
    }
    let rows: Vec<(String, Vec<serde_json::Value>)> = serde_json::from_slice(&snap_bytes)
        .map_err(|e| format!("解析 db-snapshot.json 失败: {}", e))?;

    // 过滤出当前库真实存在的表
    let valid_tables: Vec<String> = sqlx::query_scalar(
        r#"SELECT tablename FROM pg_tables WHERE schemaname='public' AND tablename <> '_prisma_migrations'"#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| format!("枚举当前库表失败: {}", e))?;
    let target_tables: Vec<String> = rows.iter()
        .map(|(t, _)| t.clone())
        .filter(|t| valid_tables.contains(t))
        .collect();
    if target_tables.is_empty() {
        return Err("备份快照中没有可恢复的目标业务表".into());
    }

    let mut conn = pool.acquire().await.map_err(|e| format!("获取恢复连接失败: {}", e))?;
    sqlx::query("BEGIN").execute(&mut *conn).await.map_err(|e| format!("开启恢复事务失败: {}", e))?;
    let restore_res: Result<usize, String> = async {
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *conn).await.map_err(|e| format!("设置会话触发器模式失败（需超级用户）: {}", e))?;

        // 单条 TRUNCATE 原子清空所有目标表（CASCADE 处理 FK 引用）
        let list_sql = target_tables.iter()
            .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(", ");
        sqlx::query(&format!("TRUNCATE TABLE {} RESTART IDENTITY CASCADE", list_sql))
            .execute(&mut *conn).await.map_err(|e| format!("TRUNCATE 目标表失败: {}", e))?;
        if valid_tables.iter().any(|t| t == "cms_attachment_blobs") {
            sqlx::query("DELETE FROM cms_attachment_blobs")
                .execute(&mut *conn)
                .await
                .map_err(|e| format!("清空附件元数据表失败: {}", e))?;
        }

        let mut total_inserted = 0usize;
        for (tname, table_rows) in &rows {
            if !target_tables.contains(tname) || table_rows.is_empty() {
                continue;
            }
            // 获取表列顺序，逐行按列参数化写入（使用 format_type 兼容 enum / array 等自定义类型）
            let cols: Vec<(String, String)> = sqlx::query_as(
                r#"SELECT a.attname::text AS column_name, pg_catalog.format_type(a.atttypid, a.atttypmod) AS data_type
                   FROM pg_catalog.pg_attribute a
                   JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
                   JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                   WHERE n.nspname = 'public' AND c.relname = $1 AND a.attnum > 0 AND NOT a.attisdropped
                   ORDER BY a.attnum"#,
            )
            .bind(tname)
            .fetch_all(&mut *conn)
            .await
            .map_err(|e| format!("读取表 {} 列定义失败: {}", tname, e))?;

            for row_val in table_rows {
                let Some(obj) = row_val.as_object() else { continue };
                let col_sql: Vec<String> = cols.iter().map(|(c, _)| format!("\"{}\"", c.replace('"', "\"\""))).collect();
                let placeholders: Vec<String> = (1..=cols.len()).map(|i| format!("${}", i)).collect();
                let mut qb: sqlx::QueryBuilder<sqlx::Postgres> = sqlx::QueryBuilder::new(format!(
                    "INSERT INTO \"{}\" ({}) VALUES (",
                    tname.replace('"', "\"\""),
                    col_sql.join(", ")
                ));
                for (idx, (cname, dtype)) in cols.iter().enumerate() {
                    if idx > 0 { qb.push(", "); }
                    let v = obj.get(cname).unwrap_or(&serde_json::Value::Null);
                    push_pg_json_value(&mut qb, v, dtype);
                }
                qb.push(")");
                qb.build().execute(&mut *conn).await
                    .map_err(|e| format!("恢复表 {} 数据行失败: {}", tname, e))?;
                let _ = placeholders;
            }
            total_inserted += table_rows.len();
        }
        Ok(total_inserted)
    }
    .await;

    match restore_res {
        Ok(n) => {
            sqlx::query("COMMIT").execute(&mut *conn).await.map_err(|e| format!("提交恢复事务失败: {}", e))?;
            Ok(n)
        }
        Err(e) => {
            let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
            Err(e)
        }
    }
}

fn push_pg_json_value<'a>(
    qb: &mut sqlx::QueryBuilder<'a, sqlx::Postgres>,
    v: &'a serde_json::Value,
    dtype: &str,
) {
    if v.is_null() {
        qb.push("NULL");
        return;
    }
    let text = if dtype == "json" || dtype == "jsonb" {
        serde_json::to_string(v).unwrap_or_else(|_| "null".into())
    } else if dtype.ends_with("[]") {
        if let Some(arr) = v.as_array() {
            let mut lit = String::from("{");
            for (i, item) in arr.iter().enumerate() {
                if i > 0 {
                    lit.push(',');
                }
                if item.is_null() {
                    lit.push_str("NULL");
                } else {
                    let s = match item {
                        serde_json::Value::String(st) => st.clone(),
                        other => other.to_string(),
                    };
                    lit.push('"');
                    for ch in s.chars() {
                        if ch == '\\' || ch == '"' {
                            lit.push('\\');
                        }
                        lit.push(ch);
                    }
                    lit.push('"');
                }
            }
            lit.push('}');
            lit
        } else {
            match v {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            }
        }
    } else {
        match v {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    };
    qb.push("CAST(");
    qb.push_bind(text);
    qb.push(format!(" AS {})", dtype));
}

pub fn split_pg_url_password(db_url: &str) -> (String, Option<String>) {
    let Some(scheme_end) = db_url.find("://") else {
        return (db_url.to_string(), None);
    };
    let rest = &db_url[scheme_end + 3..];
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth_and_host = &rest[..auth_end];
    let Some(at_pos) = auth_and_host.rfind('@') else {
        return (db_url.to_string(), None);
    };
    let userinfo = &auth_and_host[..at_pos];
    let Some(colon_pos) = userinfo.find(':') else {
        return (db_url.to_string(), None);
    };
    let pw = &userinfo[colon_pos + 1..];
    if pw.is_empty() {
        return (db_url.to_string(), None);
    }
    let clean = format!(
        "{}{}{}",
        &db_url[..scheme_end + 3],
        &userinfo[..colon_pos],
        &rest[at_pos..]
    );
    (clean, Some(pw.to_string()))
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
