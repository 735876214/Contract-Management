//! 本地合同表存取。

use super::*;

impl LocalStore {
    pub async fn list_contracts(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Contract>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM contracts WHERE deleted = 0");
        push_contract_filters(&mut cq, project_id, keyword);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, remark, version, created_at, updated_at FROM contracts WHERE deleted = 0",
        );
        push_contract_filters(&mut q, project_id, keyword);
        q.push(" ORDER BY updated_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let list: Vec<Contract> = rows
            .iter()
            .map(row_to_contract)
            .collect::<DomainResult<Vec<_>>>()?;
        Ok((list, total))
    }

    pub async fn get_contract(&self, id: &str) -> DomainResult<Option<Contract>> {
        let row = sqlx::query(
            "SELECT id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, remark, version, created_at, updated_at FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_contract).transpose()
    }

    pub async fn create_contract(
        &self,
        input: &Value,
        header_project_id: Option<&str>,
    ) -> DomainResult<Contract> {
        let name = str_field(input, "name")
            .ok_or_else(|| DomainError::BadRequest("合同名称不能为空".into()))?;
        let project_id = str_field(input, "projectId")
            .or_else(|| {
                header_project_id
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .ok_or_else(|| {
                DomainError::ProjectRequired("缺少项目上下文（projectId / x-project-id）".into())
            })?;
        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let status = str_field(input, "status").unwrap_or_else(|| "DRAFT".into());
        let amount = input.get("contractAmount").and_then(|v| v.as_f64());
        sqlx::query(
            "INSERT INTO contracts (id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, remark, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&project_id)
        .bind(opt_str(input, "contractCode"))
        .bind(&name)
        .bind(opt_str(input, "supplierId"))
        .bind(amount)
        .bind(&status)
        .bind(opt_str(input, "signDate"))
        .bind(opt_str(input, "remark"))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_contract(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建合同后读取失败".into()))
    }

    pub async fn update_contract(&self, id: &str, input: &Value) -> DomainResult<Contract> {
        let Some(existing) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        let name = str_field(input, "name").unwrap_or(existing.name);
        let code = if input.get("contractCode").is_some() {
            opt_str(input, "contractCode")
        } else {
            existing.contract_code
        };
        let supplier = if input.get("supplierId").is_some() {
            opt_str(input, "supplierId")
        } else {
            existing.supplier_id
        };
        let amount = if input.get("contractAmount").is_some() {
            input.get("contractAmount").and_then(|v| v.as_f64())
        } else {
            existing.contract_amount
        };
        let status = if input.get("status").is_some() {
            opt_str(input, "status")
        } else {
            existing.status
        };
        let sign = if input.get("signDate").is_some() {
            opt_str(input, "signDate")
        } else {
            existing.sign_date
        };
        let remark = if input.get("remark").is_some() {
            opt_str(input, "remark")
        } else {
            existing.remark
        };
        let now = now_ms();
        sqlx::query(
            "UPDATE contracts SET contract_code = ?, name = ?, supplier_id = ?, contract_amount = ?, status = ?, sign_date = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(code)
        .bind(name)
        .bind(supplier)
        .bind(amount)
        .bind(status)
        .bind(sign)
        .bind(remark)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_contract(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新合同后读取失败".into()))
    }

    pub async fn delete_contract(&self, id: &str) -> DomainResult<bool> {
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE contracts SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() > 0)
    }
}

impl ContractRepo for LocalStore {
    async fn list(
        &self,
        project_id: &str,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Contract>, i64)> {
        self.list_contracts(Some(project_id), keyword, page, page_size)
            .await
    }

    async fn get(&self, project_id: &str, id: &str) -> DomainResult<Option<Contract>> {
        let Some(c) = self.get_contract(id).await? else {
            return Ok(None);
        };
        if c.project_id == project_id {
            Ok(Some(c))
        } else {
            Ok(None)
        }
    }
}

fn push_contract_filters(
    q: &mut QueryBuilder<'_, Sqlite>,
    project_id: Option<&str>,
    keyword: Option<&str>,
) {
    if let Some(pid) = project_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND project_id = ");
        q.push_bind(pid.to_string());
    }
    if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR contract_code LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
}
