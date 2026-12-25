use cms_domain::entities::Notification;
use cms_domain::ports::NotificationRepo;
use cms_domain::{DomainError, DomainResult};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use super::{db_err, fmt_ms, now_ms, LocalStore};

pub(crate) fn row_to_notification(r: &sqlx::sqlite::SqliteRow) -> Notification {
    Notification {
        id: r.try_get("id").unwrap_or_default(),
        user_id: r.try_get("user_id").ok().flatten(),
        title: r.try_get("title").unwrap_or_default(),
        content: r.try_get("content").ok().flatten(),
        notification_type: r.try_get("type").unwrap_or_else(|_| "SYSTEM".into()),
        biz_type: r.try_get("biz_type").ok().flatten(),
        biz_id: r.try_get("biz_id").ok().flatten(),
        project_id: r.try_get("project_id").ok().flatten(),
        is_read: r.try_get::<i64, _>("is_read").unwrap_or(0) != 0,
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
    }
}

impl LocalStore {
    #[allow(clippy::too_many_arguments)]
    pub async fn send_notification(
        &self,
        user_id: &str,
        project_id: Option<&str>,
        notif_type: &str,
        title: &str,
        content: Option<&str>,
        biz_type: Option<&str>,
        biz_id: Option<&str>,
    ) -> DomainResult<Notification> {
        let id = Uuid::new_v4().to_string();
        let now = now_ms();
        sqlx::query(
            r#"INSERT INTO notifications (
                id, user_id, title, content, type, biz_type, biz_id, project_id, is_read,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(user_id)
        .bind(title)
        .bind(content)
        .bind(notif_type)
        .bind(biz_type)
        .bind(biz_id)
        .bind(project_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM notifications WHERE id = ?")
            .bind(&id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(row_to_notification(&row))
    }

    pub async fn list_notifications_for_user(
        &self,
        user_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<Notification>, i64)> {
        let page = query.get("page").and_then(|v| v.as_i64()).unwrap_or(1).max(1);
        let page_size = query
            .get("pageSize")
            .and_then(|v| v.as_i64())
            .unwrap_or(20)
            .clamp(1, 500);
        let offset = (page - 1) * page_size;
        let notif_type = query
            .get("type")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        let is_read = query.get("isRead").and_then(|v| {
            v.as_bool().or_else(|| {
                v.as_str()
                    .and_then(|s| match s.trim().to_ascii_lowercase().as_str() {
                        "true" | "1" | "read" => Some(true),
                        "false" | "0" | "unread" => Some(false),
                        _ => None,
                    })
            })
        });
        let project_id = query
            .get("projectId")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());

        let mut conds = vec!["user_id = ?".to_string(), "deleted = 0".to_string()];
        if notif_type.is_some() {
            conds.push("type = ?".to_string());
        }
        if is_read.is_some() {
            conds.push("is_read = ?".to_string());
        }
        if project_id.is_some() {
            conds.push("project_id = ?".to_string());
        }
        let where_sql = conds.join(" AND ");

        let count_sql = format!("SELECT COUNT(*) FROM notifications WHERE {}", where_sql);
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql).bind(user_id);
        if let Some(t) = notif_type {
            cq = cq.bind(t);
        }
        if let Some(r) = is_read {
            cq = cq.bind(if r { 1_i64 } else { 0_i64 });
        }
        if let Some(pid) = project_id {
            cq = cq.bind(pid);
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT * FROM notifications WHERE {} ORDER BY is_read ASC, created_at DESC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql).bind(user_id);
        if let Some(t) = notif_type {
            lq = lq.bind(t);
        }
        if let Some(r) = is_read {
            lq = lq.bind(if r { 1_i64 } else { 0_i64 });
        }
        if let Some(pid) = project_id {
            lq = lq.bind(pid);
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        Ok((rows.iter().map(row_to_notification).collect(), total))
    }

    pub async fn unread_notification_count(&self, user_id: &str) -> DomainResult<i64> {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM notifications WHERE user_id = ? AND is_read = 0 AND deleted = 0",
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn mark_notification_read(
        &self,
        user_id: &str,
        id: &str,
    ) -> DomainResult<Notification> {
        let row = sqlx::query(
            "SELECT * FROM notifications WHERE id = ? AND user_id = ? AND deleted = 0",
        )
        .bind(id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("通知不存在".into()))?;
        let existing = row_to_notification(&row);
        if existing.is_read {
            return Ok(existing);
        }
        let now = now_ms();
        sqlx::query(
            "UPDATE notifications SET is_read = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND user_id = ?",
        )
        .bind(now)
        .bind(id)
        .bind(user_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        let updated = sqlx::query("SELECT * FROM notifications WHERE id = ?")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(row_to_notification(&updated))
    }

    pub async fn read_all_notifications(&self, user_id: &str) -> DomainResult<Value> {
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE notifications SET is_read = 1, version = version + 1, synced = 0, updated_at = ? WHERE user_id = ? AND is_read = 0 AND deleted = 0",
        )
        .bind(now)
        .bind(user_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(json!({ "updated": res.rows_affected() }))
    }
}

impl NotificationRepo for LocalStore {
    async fn list_notifications(
        &self,
        user_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<Notification>, i64)> {
        self.list_notifications_for_user(user_id, query).await
    }

    async fn unread_count(&self, user_id: &str) -> DomainResult<i64> {
        self.unread_notification_count(user_id).await
    }
}
