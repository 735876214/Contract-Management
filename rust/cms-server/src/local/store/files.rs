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
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn get_file(&self, key: &str) -> DomainResult<Option<FileRecord>> {
        let row = sqlx::query(
            "SELECT storage_key, project_id, file_name, size, content_type, local_path, s3_etag, sync_state FROM files WHERE storage_key = ?",
        )
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_file).transpose()
    }

    pub async fn list_files(&self) -> DomainResult<Vec<FileRecord>> {
        let rows = sqlx::query(
            "SELECT storage_key, project_id, file_name, size, content_type, local_path, s3_etag, sync_state FROM files ORDER BY updated_at DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(row_to_file).collect()
    }

    pub async fn mark_file_synced(&self, key: &str, etag: &str) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query(
            "UPDATE files SET s3_etag = ?, sync_state = 'SYNCED', updated_at = ? WHERE storage_key = ?",
        )
        .bind(etag)
        .bind(now)
        .bind(key)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn list_unsynced_files(&self) -> DomainResult<Vec<FileRecord>> {
        let rows = sqlx::query(
            "SELECT storage_key, project_id, file_name, size, content_type, local_path, s3_etag, sync_state FROM files WHERE sync_state <> 'SYNCED' OR s3_etag IS NULL",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(row_to_file).collect()
    }
}

impl FileRepo for LocalStore {
    async fn get(&self, storage_key: &str) -> DomainResult<Option<FileAsset>> {
        Ok(self.get_file(storage_key).await?.as_ref().map(FileAsset::from))
    }
}
