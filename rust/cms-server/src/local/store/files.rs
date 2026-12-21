//! 本地文件元数据表存取。

use super::*;

impl LocalStore {
    pub async fn insert_file(&self, rec: &FileRecord) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query(
            "INSERT INTO files (storage_key, project_id, file_name, size, content_type, local_path, s3_etag, sync_state, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(storage_key) DO UPDATE SET size = excluded.size, content_type = excluded.content_type, local_path = excluded.local_path, updated_at = excluded.updated_at",
        )
        .bind(&rec.storage_key)
        .bind(&rec.project_id)
        .bind(&rec.file_name)
        .bind(rec.size)
        .bind(&rec.content_type)
        .bind(&rec.local_path)
        .bind(&rec.s3_etag)
        .bind(&rec.sync_state)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(())
    }

    pub async fn get_file(&self, key: &str) -> DomainResult<Option<FileRecord>> {
        let row = sqlx::query(
            "SELECT storage_key, project_id, file_name, size, content_type, local_path, s3_etag, sync_state FROM files WHERE storage_key = ?",
        )
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(row.map(|r| FileRecord {
            storage_key: r.try_get("storage_key").unwrap_or_default(),
            project_id: r.try_get("project_id").unwrap_or(None),
            file_name: r.try_get("file_name").unwrap_or_default(),
            size: r.try_get("size").unwrap_or(0),
            content_type: r.try_get("content_type").unwrap_or(None),
            local_path: r.try_get("local_path").unwrap_or_default(),
            s3_etag: r.try_get("s3_etag").unwrap_or(None),
            sync_state: r.try_get("sync_state").unwrap_or_default(),
        }))
    }

    pub async fn list_files(&self) -> DomainResult<Vec<FileRecord>> {
        let rows = sqlx::query(
            "SELECT storage_key, project_id, file_name, size, content_type, local_path, s3_etag, sync_state FROM files ORDER BY updated_at DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| FileRecord {
                storage_key: r.try_get("storage_key").unwrap_or_default(),
                project_id: r.try_get("project_id").unwrap_or(None),
                file_name: r.try_get("file_name").unwrap_or_default(),
                size: r.try_get("size").unwrap_or(0),
                content_type: r.try_get("content_type").unwrap_or(None),
                local_path: r.try_get("local_path").unwrap_or_default(),
                s3_etag: r.try_get("s3_etag").unwrap_or(None),
                sync_state: r.try_get("sync_state").unwrap_or_default(),
            })
            .collect())
    }

    pub async fn mark_file_synced(&self, key: &str, etag: &str) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query("UPDATE files SET s3_etag = ?, sync_state = 'SYNCED', updated_at = ? WHERE storage_key = ?")
            .bind(etag)
            .bind(now)
            .bind(key)
            .execute(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(())
    }

    pub async fn list_unsynced_files(&self) -> DomainResult<Vec<FileRecord>> {
        let rows = sqlx::query(
            "SELECT storage_key, project_id, file_name, size, content_type, local_path, s3_etag, sync_state FROM files WHERE sync_state <> 'SYNCED' OR s3_etag IS NULL",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| FileRecord {
                storage_key: r.try_get("storage_key").unwrap_or_default(),
                project_id: r.try_get("project_id").unwrap_or(None),
                file_name: r.try_get("file_name").unwrap_or_default(),
                size: r.try_get("size").unwrap_or(0),
                content_type: r.try_get("content_type").unwrap_or(None),
                local_path: r.try_get("local_path").unwrap_or_default(),
                s3_etag: r.try_get("s3_etag").unwrap_or(None),
                sync_state: r.try_get("sync_state").unwrap_or_default(),
            })
            .collect())
    }
}
