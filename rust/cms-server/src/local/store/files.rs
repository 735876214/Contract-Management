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

    /// Resolve owning projectId for legacy file keys not under `p/<projectId>/...` across DB tables.
    /// Returns `Ok(Some(Some(project_id)))` for project-scoped match,
    /// `Ok(Some(None))` for global resource match, or `Ok(None)` if unreferenced.
    pub async fn resolve_legacy_key_owner(&self, key: &str) -> DomainResult<Option<Option<String>>> {
        let url_val = format!("/api/files/{}", key);

        // 1. project-scoped columns
        let project_tables: &[(&str, &str)] = &[
            ("contracts", "signed_file_path"),
            ("receipt_orders", "scan_url"),
            ("invoices", "image_url"),
            ("payment_records", "receipt_url"),
            ("final_settlements", "attachment_url"),
            ("procurement_bidders", "bid_file_url"),
        ];
        for (table, col) in project_tables {
            let sql = format!(
                "SELECT project_id FROM {} WHERE {} IN (?, ?) LIMIT 1",
                table, col
            );
            if let Ok(Some(pid)) = sqlx::query_scalar::<_, Option<String>>(&sql)
                .bind(key)
                .bind(&url_val)
                .fetch_optional(&self.pool)
                .await
            {
                if pid.is_some() {
                    return Ok(Some(pid));
                }
            }
        }

        // 2. contract_attachments -> contracts.project_id
        if let Ok(Some(pid)) = sqlx::query_scalar::<_, Option<String>>(
            "SELECT c.project_id FROM contract_attachments ca INNER JOIN contracts c ON c.id = ca.contract_id WHERE ca.url IN (?, ?) LIMIT 1",
        )
        .bind(key)
        .bind(&url_val)
        .fetch_optional(&self.pool)
        .await
        {
            if pid.is_some() {
                return Ok(Some(pid));
            }
        }

        // 3. labor_auth_ledgers (4 image/file columns)
        if let Ok(Some(pid)) = sqlx::query_scalar::<_, Option<String>>(
            "SELECT project_id FROM labor_auth_ledgers WHERE id_card_front IN (?, ?) OR id_card_back IN (?, ?) OR signature_screenshot IN (?, ?) OR signed_auth_file IN (?, ?) LIMIT 1",
        )
        .bind(key)
        .bind(&url_val)
        .bind(key)
        .bind(&url_val)
        .bind(key)
        .bind(&url_val)
        .bind(key)
        .bind(&url_val)
        .fetch_optional(&self.pool)
        .await
        {
            if pid.is_some() {
                return Ok(Some(pid));
            }
        }

        // 4. contract_templates (global or project-scoped)
        if let Ok(Some(pid_opt)) = sqlx::query_scalar::<_, Option<String>>(
            "SELECT project_id FROM contract_templates WHERE file_url IN (?, ?) AND deleted = 0 LIMIT 1",
        )
        .bind(key)
        .bind(&url_val)
        .fetch_optional(&self.pool)
        .await
        {
            return Ok(Some(pid_opt));
        }

        // 5. import_tasks.error_file_url
        if let Ok(Some(pid_opt)) = sqlx::query_scalar::<_, Option<String>>(
            "SELECT project_id FROM import_tasks WHERE error_file_url IN (?, ?) LIMIT 1",
        )
        .bind(key)
        .bind(&url_val)
        .fetch_optional(&self.pool)
        .await
        {
            return Ok(Some(pid_opt));
        }

        // 6. files metadata fallback (only if project_id is known)
        if let Some(rec) = self.get_file(key).await? {
            if let Some(pid) = rec.project_id {
                return Ok(Some(Some(pid)));
            }
        }

        Ok(None)
    }
}

impl FileRepo for LocalStore {
    async fn get(&self, storage_key: &str) -> DomainResult<Option<FileAsset>> {
        Ok(self.get_file(storage_key).await?.as_ref().map(FileAsset::from))
    }
}
