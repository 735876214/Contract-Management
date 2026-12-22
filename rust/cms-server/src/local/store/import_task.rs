use cms_domain::entities::ImportTask;
use cms_domain::{DomainError, DomainResult};
use serde_json::Value;
use sqlx::Row;
use uuid::Uuid;

use super::{db_err, fmt_ms, fmt_opt_ms, now_ms, LocalStore};

fn row_to_import_task(r: &sqlx::sqlite::SqliteRow) -> ImportTask {
    ImportTask {
        id: r.try_get("id").unwrap_or_default(),
        module: r.try_get("module").unwrap_or_default(),
        module_name: r.try_get("module_name").ok().flatten(),
        file_name: r.try_get("file_name").ok().flatten(),
        total_rows: r.try_get("total_rows").unwrap_or(0),
        processed_rows: r.try_get("processed_rows").unwrap_or(0),
        success_count: r.try_get("success_count").unwrap_or(0),
        fail_count: r.try_get("fail_count").unwrap_or(0),
        status: r.try_get("status").unwrap_or_else(|_| "PENDING".into()),
        error_file_url: r.try_get("error_file_url").ok().flatten(),
        message: r.try_get("message").ok().flatten(),
        project_id: r.try_get("project_id").ok().flatten(),
        user_id: r.try_get("user_id").ok().flatten(),
        username: r.try_get("username").ok().flatten(),
        started_at: fmt_opt_ms(r.try_get("started_at").ok().flatten()),
        finished_at: fmt_opt_ms(r.try_get("finished_at").ok().flatten()),
        locked_at: fmt_opt_ms(r.try_get("locked_at").ok().flatten()),
        dedupe_key: r.try_get("dedupe_key").ok().flatten(),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

impl LocalStore {
    #[allow(clippy::too_many_arguments)]
    pub async fn record_import_task(
        &self,
        project_id: Option<&str>,
        user_id: &str,
        username: Option<&str>,
        module: &str,
        module_name: Option<&str>,
        file_name: &str,
        total_rows: i64,
        success_count: i64,
        fail_count: i64,
        status: &str,
        errors: &[Value],
    ) -> DomainResult<ImportTask> {
        let id = Uuid::new_v4().to_string();
        let now = now_ms();
        let message = if errors.is_empty() {
            None
        } else {
            serde_json::to_string(errors).ok()
        };
        sqlx::query(
            r#"INSERT INTO import_tasks (
                id, module, module_name, file_name, total_rows, processed_rows,
                success_count, fail_count, status, error_file_url, message,
                project_id, user_id, username, started_at, finished_at, locked_at, dedupe_key,
                created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?, ?, ?, ?, ?, ?, NULL, NULL, ?, ?)"#,
        )
        .bind(&id)
        .bind(module)
        .bind(module_name)
        .bind(file_name)
        .bind(total_rows)
        .bind(total_rows)
        .bind(success_count)
        .bind(fail_count)
        .bind(status)
        .bind(&message)
        .bind(project_id)
        .bind(user_id)
        .bind(username)
        .bind(now)
        .bind(now)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_import_task(&id, user_id, true)
            .await?
            .ok_or_else(|| DomainError::Storage("创建导入任务后读取失败".into()))
    }

    pub async fn list_import_tasks(
        &self,
        user_id: &str,
        is_super_admin: bool,
        module: Option<&str>,
        status: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<ImportTask>, i64)> {
        let page = page.max(1) as i64;
        let page_size = page_size.clamp(1, 500) as i64;
        let offset = (page - 1) * page_size;
        let mut conds = vec!["1=1".to_string()];
        if !is_super_admin {
            conds.push("user_id = ?".to_string());
        }
        if module.is_some() {
            conds.push("module = ?".to_string());
        }
        if status.is_some() {
            conds.push("status = ?".to_string());
        }
        let where_sql = conds.join(" AND ");

        let count_sql = format!("SELECT COUNT(*) FROM import_tasks WHERE {}", where_sql);
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql);
        if !is_super_admin {
            cq = cq.bind(user_id);
        }
        if let Some(m) = module {
            cq = cq.bind(m);
        }
        if let Some(st) = status {
            cq = cq.bind(st);
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT * FROM import_tasks WHERE {} ORDER BY created_at DESC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql);
        if !is_super_admin {
            lq = lq.bind(user_id);
        }
        if let Some(m) = module {
            lq = lq.bind(m);
        }
        if let Some(st) = status {
            lq = lq.bind(st);
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok((rows.iter().map(row_to_import_task).collect(), total))
    }

    pub async fn get_import_task(
        &self,
        id: &str,
        user_id: &str,
        is_super_admin: bool,
    ) -> DomainResult<Option<ImportTask>> {
        let row = sqlx::query("SELECT * FROM import_tasks WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let task = row_to_import_task(&r);
        if !is_super_admin && task.user_id.as_deref() != Some(user_id) {
            return Ok(None);
        }
        Ok(Some(task))
    }
}
