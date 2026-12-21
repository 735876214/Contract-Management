//! 本地数据备份：使用 SQLite `VACUUM INTO` 做一致性数据库快照，并复制本地附件目录。

use cms_domain::{DomainError, DomainResult};
use crate::local::store::{now_ms, LocalStore};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn copy_dir_recursive(src: &Path, dst: &Path) -> DomainResult<(i64, u64)> {
    std::fs::create_dir_all(dst).map_err(|e| DomainError::Storage(format!("创建备份目录失败: {}", e)))?;
    if !src.exists() {
        return Ok((0, 0));
    }
    let mut files = 0i64;
    let mut bytes = 0u64;
    let entries = std::fs::read_dir(src).map_err(|e| DomainError::Storage(format!("读取附件目录失败: {}", e)))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            let (f, b) = copy_dir_recursive(&path, &target)?;
            files += f;
            bytes += b;
        } else if path.is_file() {
            std::fs::copy(&path, &target).map_err(|e| DomainError::Storage(format!("复制附件 {:?} 失败: {}", path, e)))?;
            files += 1;
            bytes += std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        }
    }
    Ok((files, bytes))
}

/// 创建一份本地备份到 `<app_data>/backups/backup-<ts>/`，返回备份信息 JSON。
pub async fn create_backup(store: &LocalStore) -> DomainResult<Value> {
    let data_root: PathBuf = store
        .files_dir
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| store.files_dir.clone());
    let backups_root = data_root.join("backups");
    tokio::fs::create_dir_all(&backups_root)
        .await
        .map_err(|e| DomainError::Storage(format!("创建备份根目录失败: {}", e)))?;
    let stamp = now_ms();
    let dir = backups_root.join(format!("backup-{}", stamp));
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| DomainError::Storage(format!("创建备份目录失败: {}", e)))?;

    // 数据库一致性快照（SQLite VACUUM INTO）；Windows 下 SQLite 路径使用正斜杠更稳妥
    let db_dest = dir.join("cms-local.db");
    let escaped = db_dest.to_string_lossy().replace('\\', "/").replace('\'', "''");
    sqlx::raw_sql(&format!("VACUUM INTO '{}'", escaped))
        .execute(&store.pool)
        .await
        .map_err(|e| DomainError::Storage(format!("备份 SQLite 数据库失败: {}", e)))?;
    if !db_dest.is_file() {
        return Err(DomainError::Storage(format!("SQLite 快照未生成: {}", db_dest.display())));
    }

    // 复制本地附件
    let files_src = store.files_dir.clone();
    let files_dest = dir.join("files");
    let (files_copied, bytes_copied) = tokio::task::spawn_blocking(move || {
        copy_dir_recursive(&files_src, &files_dest)
    })
    .await
    .map_err(|e| DomainError::Storage(format!("附件备份任务失败: {}", e)))??;

    let manifest = json!({
        "schemaVersion": 1,
        "createdAt": stamp,
        "deviceId": store.device_id,
        "dbFile": "cms-local.db",
        "filesDir": "files",
        "filesCopied": files_copied,
        "bytesCopied": bytes_copied,
    });
    tokio::fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap_or_default(),
    )
    .await
    .map_err(|e| DomainError::Storage(format!("写入备份清单失败: {}", e)))?;

    Ok(json!({
        "backupPath": dir.to_string_lossy(),
        "dbPath": db_dest.to_string_lossy(),
        "filesCopied": files_copied,
        "bytesCopied": bytes_copied,
        "createdAt": stamp,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use uuid::Uuid;

    #[tokio::test]
    async fn backup_creates_db_snapshot_and_copies_files() {
        let root = env::temp_dir().join(format!("cms-local-backup-{}", Uuid::new_v4().simple()));
        let files_dir = root.join("files");
        let db_path = root.join("cms-local.db");
        let store = LocalStore::open(&db_path, &files_dir, Some("backup-test-device".into()))
            .await
            .unwrap();
        store
            .create_project(&json!({"code": "BK1", "name": "备份项目"}))
            .await
            .unwrap();
        let attach = files_dir.join("p/p1/2026-12/a.txt");
        std::fs::create_dir_all(attach.parent().unwrap()).unwrap();
        std::fs::write(&attach, b"backup-me").unwrap();

        let info = create_backup(&store).await.unwrap();
        let backup_dir = PathBuf::from(info["backupPath"].as_str().unwrap());
        assert!(backup_dir.join("cms-local.db").is_file());
        assert_eq!(info["filesCopied"], 1);
        assert_eq!(info["bytesCopied"], 9);
        assert!(backup_dir.join("files/p/p1/2026-12/a.txt").is_file());
        assert!(backup_dir.join("manifest.json").is_file());

        let verify_pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect(&format!("sqlite://{}", backup_dir.join("cms-local.db").to_string_lossy()))
            .await
            .unwrap();
        let codes: Vec<String> = sqlx::query_scalar("SELECT code FROM projects ORDER BY code")
            .fetch_all(&verify_pool)
            .await
            .unwrap();
        assert!(codes.contains(&"BK1".to_string()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
