//! 本地供应商表存取。

use super::*;

impl LocalStore {
    pub async fn list_suppliers(&self, keyword: Option<&str>, page: u32, page_size: u32) -> DomainResult<(Vec<Value>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> = QueryBuilder::new("SELECT COUNT(*) FROM suppliers WHERE deleted = 0");
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            cq.push(" AND (name LIKE ");
            cq.push_bind(format!("%{}%", kw));
            cq.push(" OR legal_person LIKE ");
            cq.push_bind(format!("%{}%", kw));
            cq.push(")");
        }
        let total: i64 = cq.build_query_scalar().fetch_one(&self.pool).await.map_err(|e| DomainError::Storage(e.to_string()))?;
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, name, legal_person, contact_name, contact_phone, status, version, created_at, updated_at FROM suppliers WHERE deleted = 0",
        );
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push(" AND (name LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(" OR legal_person LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(")");
        }
        q.push(" ORDER BY updated_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok((rows.iter().map(row_to_supplier).collect(), total))
    }

    pub async fn get_supplier(&self, id: &str) -> DomainResult<Option<Value>> {
        let row = sqlx::query(
            "SELECT id, name, legal_person, contact_name, contact_phone, status, version, created_at, updated_at FROM suppliers WHERE id = ? AND deleted = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(row.as_ref().map(row_to_supplier))
    }

    pub async fn create_supplier(&self, input: &Value) -> DomainResult<Value> {
        let name = str_field(input, "name").ok_or_else(|| "供应商名称不能为空".to_string())?;
        let exists: Option<String> = sqlx::query_scalar("SELECT id FROM suppliers WHERE name = ? LIMIT 1")
            .bind(&name)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        if exists.is_some() {
            return Err(DomainError::Conflict("供应商名称已存在".into()));
        }
        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let status = str_field(input, "status").unwrap_or_else(|| "ACTIVE".into());
        sqlx::query(
            "INSERT INTO suppliers (id, name, legal_person, contact_name, contact_phone, status, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&name)
        .bind(opt_str(input, "legalPerson"))
        .bind(opt_str(input, "contactName"))
        .bind(opt_str(input, "contactPhone"))
        .bind(&status)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        self.get_supplier(&id).await?.ok_or_else(|| "创建供应商后读取失败".into())
    }

    pub async fn update_supplier(&self, id: &str, input: &Value) -> DomainResult<Value> {
        let Some(existing) = self.get_supplier(id).await? else {
            return Err(DomainError::NotFound("供应商不存在".into()));
        };
        let name = str_field(input, "name").unwrap_or_else(|| existing["name"].as_str().unwrap_or_default().to_string());
        let dup: Option<String> = sqlx::query_scalar("SELECT id FROM suppliers WHERE name = ? AND id <> ? LIMIT 1")
            .bind(&name)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        if dup.is_some() {
            return Err(DomainError::Conflict("供应商名称已存在".into()));
        }
        let legal = if input.get("legalPerson").is_some() { opt_str(input, "legalPerson") } else { existing["legalPerson"].as_str().map(|s| s.to_string()) };
        let contact = if input.get("contactName").is_some() { opt_str(input, "contactName") } else { existing["contactName"].as_str().map(|s| s.to_string()) };
        let phone = if input.get("contactPhone").is_some() { opt_str(input, "contactPhone") } else { existing["contactPhone"].as_str().map(|s| s.to_string()) };
        let status = if input.get("status").is_some() { opt_str(input, "status") } else { existing["status"].as_str().map(|s| s.to_string()) };
        let now = now_ms();
        sqlx::query(
            "UPDATE suppliers SET name = ?, legal_person = ?, contact_name = ?, contact_phone = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(name)
        .bind(legal)
        .bind(contact)
        .bind(phone)
        .bind(status)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        self.get_supplier(id).await?.ok_or_else(|| "更新供应商后读取失败".into())
    }

    pub async fn delete_supplier(&self, id: &str) -> DomainResult<bool> {
        let now = now_ms();
        let res = sqlx::query("UPDATE suppliers SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0")
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }
}
