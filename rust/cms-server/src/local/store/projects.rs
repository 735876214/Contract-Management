//! 本地项目表存取。

use super::*;

impl LocalStore {
    pub async fn list_projects(
        &self,
        keyword: Option<&str>,
        status: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Project>, i64)> {
        let mut count_q: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM projects WHERE deleted = 0");
        push_project_filters(&mut count_q, keyword, status);
        let total: i64 = count_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, code, name, name_abbr, status, description, self_contract_amount, version, created_at, updated_at FROM projects WHERE deleted = 0",
        );
        push_project_filters(&mut q, keyword, status);
        q.push(" ORDER BY updated_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let list: Vec<Project> = rows
            .iter()
            .map(row_to_project)
            .collect::<DomainResult<Vec<_>>>()?;
        Ok((list, total))
    }

    pub async fn get_project(&self, id: &str) -> DomainResult<Option<Project>> {
        let row = sqlx::query(
            "SELECT id, code, name, name_abbr, status, description, self_contract_amount, version, created_at, updated_at FROM projects WHERE id = ? AND deleted = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_project).transpose()
    }

    pub async fn create_project(&self, input: &Value) -> DomainResult<Project> {
        let code = str_field(input, "code")
            .ok_or_else(|| DomainError::BadRequest("项目编码不能为空".into()))?;
        let name = str_field(input, "name")
            .ok_or_else(|| DomainError::BadRequest("项目名称不能为空".into()))?;
        let exists: Option<String> =
            sqlx::query_scalar("SELECT id FROM projects WHERE code = ? LIMIT 1")
                .bind(&code)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
        if exists.is_some() {
            return Err(DomainError::Conflict("项目编码已存在".into()));
        }
        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let status = str_field(input, "status").unwrap_or_else(|| "IN_PROGRESS".into());
        let amount = input.get("selfContractAmount").and_then(|v| v.as_f64());
        sqlx::query(
            "INSERT INTO projects (id, code, name, name_abbr, status, description, self_contract_amount, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&code)
        .bind(&name)
        .bind(opt_str(input, "nameAbbr"))
        .bind(&status)
        .bind(opt_str(input, "description"))
        .bind(amount)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_project(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建项目后读取失败".into()))
    }

    pub async fn update_project(&self, id: &str, input: &Value) -> DomainResult<Project> {
        let Some(existing) = self.get_project(id).await? else {
            return Err(DomainError::NotFound("项目不存在".into()));
        };
        let code = str_field(input, "code").unwrap_or(existing.code);
        let name = str_field(input, "name").unwrap_or(existing.name);
        let dup: Option<String> =
            sqlx::query_scalar("SELECT id FROM projects WHERE code = ? AND id <> ? LIMIT 1")
                .bind(&code)
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
        if dup.is_some() {
            return Err(DomainError::Conflict("项目编码已存在".into()));
        }
        let name_abbr = if input.get("nameAbbr").is_some() {
            opt_str(input, "nameAbbr")
        } else {
            existing.name_abbr
        };
        let status = if input.get("status").is_some() {
            opt_str(input, "status")
        } else {
            existing.status
        };
        let description = if input.get("description").is_some() {
            opt_str(input, "description")
        } else {
            existing.description
        };
        let amount = if input.get("selfContractAmount").is_some() {
            input.get("selfContractAmount").and_then(|v| v.as_f64())
        } else {
            existing.self_contract_amount
        };
        let now = now_ms();
        sqlx::query(
            "UPDATE projects SET code = ?, name = ?, name_abbr = ?, status = ?, description = ?, self_contract_amount = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(code)
        .bind(name)
        .bind(name_abbr)
        .bind(status)
        .bind(description)
        .bind(amount)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_project(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新项目后读取失败".into()))
    }

    pub async fn delete_project(&self, id: &str) -> DomainResult<bool> {
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE projects SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() > 0)
    }
}

impl ProjectRepo for LocalStore {
    async fn list(
        &self,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Project>, i64)> {
        self.list_projects(keyword, None, page, page_size).await
    }

    async fn get(&self, id: &str) -> DomainResult<Option<Project>> {
        self.get_project(id).await
    }
}

fn push_project_filters(
    q: &mut QueryBuilder<'_, Sqlite>,
    keyword: Option<&str>,
    status: Option<&str>,
) {
    if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR code LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
    if let Some(st) = status.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND status = ");
        q.push_bind(st.to_string());
    }
}
