//! 本地付款手续表存取与业务逻辑。

use super::migrations_batch3::*;
use super::*;
use cms_domain::entities::PaymentProcedure;
use cms_domain::ports::PaymentProcedureRepo;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

impl LocalStore {
    async fn enrich_payment_procedures(
        &self,
        mut list: Vec<PaymentProcedure>,
    ) -> DomainResult<Vec<PaymentProcedure>> {
        if list.is_empty() {
            return Ok(list);
        }
        let supplier_ids: Vec<String> = list
            .iter()
            .filter_map(|p| p.supplier_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let contract_ids: Vec<String> = list
            .iter()
            .filter_map(|p| p.contract_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        let mut smap: HashMap<String, Value> = HashMap::new();
        for chunk in supplier_ids.chunks(500) {
            let mut q: QueryBuilder<'_, Sqlite> =
                QueryBuilder::new("SELECT id, name FROM suppliers WHERE id IN (");
            let mut sep = q.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
            sep.push_unseparated(")");
            let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
            for r in rows {
                let id: String = r.try_get("id").map_err(db_err)?;
                smap.insert(
                    id.clone(),
                    json!({ "id": id, "name": r.try_get::<String, _>("name").unwrap_or_default() }),
                );
            }
        }

        let mut cmap: HashMap<String, Value> = HashMap::new();
        for chunk in contract_ids.chunks(500) {
            let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                "SELECT id, COALESCE(code, contract_code) AS code, name FROM contracts WHERE id IN (",
            );
            let mut sep = q.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
            sep.push_unseparated(")");
            let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
            for r in rows {
                let id: String = r.try_get("id").map_err(db_err)?;
                cmap.insert(
                    id.clone(),
                    json!({
                        "id": id,
                        "code": r.try_get::<Option<String>, _>("code").unwrap_or(None),
                        "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    }),
                );
            }
        }

        for p in &mut list {
            p.supplier = p.supplier_id.as_ref().and_then(|id| smap.get(id).cloned());
            p.contract = p.contract_id.as_ref().and_then(|id| cmap.get(id).cloned());
        }
        Ok(list)
    }

    pub async fn list_payment_procedures_page(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<PaymentProcedure>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT COUNT(*) FROM payment_procedures p
             LEFT JOIN contracts c ON c.id = p.contract_id
             LEFT JOIN suppliers s ON s.id = p.supplier_id
             WHERE p.deleted = 0 AND p.project_id = ",
        );
        cq.push_bind(project_id);
        push_procedure_filters(&mut cq, query)?;
        let total: i64 = cq.build_query_scalar().fetch_one(&self.pool).await.map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT p.* FROM payment_procedures p
             LEFT JOIN contracts c ON c.id = p.contract_id
             LEFT JOIN suppliers s ON s.id = p.supplier_id
             WHERE p.deleted = 0 AND p.project_id = ",
        );
        q.push_bind(project_id);
        push_procedure_filters(&mut q, query)?;
        q.push(" ORDER BY p.pay_date DESC, p.created_at DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);

        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let list: Vec<PaymentProcedure> = rows
            .iter()
            .map(row_to_payment_procedure)
            .collect::<DomainResult<Vec<_>>>()?;
        let enriched = self.enrich_payment_procedures(list).await?;
        Ok((enriched, total))
    }

    pub async fn get_payment_procedure_detail(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Option<PaymentProcedure>> {
        let row = sqlx::query(
            "SELECT * FROM payment_procedures WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(p) = row.as_ref().map(row_to_payment_procedure).transpose()? else {
            return Ok(None);
        };
        let mut enriched = self.enrich_payment_procedures(vec![p]).await?;
        Ok(enriched.pop())
    }

    async fn resolve_contract_procedure_amounts(
        &self,
        project_id: &str,
        contract_id: &str,
    ) -> DomainResult<(Option<String>, f64, f64, f64)> {
        let row = sqlx::query(
            "SELECT id, supplier_id FROM contracts WHERE id = ? AND project_id = ? AND deleted = 0 LIMIT 1",
        )
        .bind(contract_id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::BadRequest("合同不存在或不属于当前项目".into()))?;
        let supplier_id: Option<String> = row.try_get("supplier_id").unwrap_or(None);
        let settled = round2(self.chain_settled_total(contract_id, None).await?);
        let paid = round2(self.chain_paid_total(contract_id, None).await?);
        let unpaid = round2(settled - paid);
        Ok((supplier_id, settled, paid, unpaid))
    }

    async fn next_procedure_code(
        &self,
        project_id: &str,
        contract_id: &str,
        pay_date: Option<&str>,
    ) -> DomainResult<String> {
        let contract_code: Option<String> = sqlx::query_scalar(
            "SELECT COALESCE(code, contract_code) FROM contracts WHERE id = ? AND project_id = ? AND deleted = 0 LIMIT 1",
        )
        .bind(contract_id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .flatten();
        let day = parse_local_day(pay_date);
        let base = format!(
            "FK-{}-{}",
            contract_code.as_deref().filter(|s| !s.is_empty()).unwrap_or("HT"),
            day
        );
        for i in 0..20 {
            let cand = if i == 0 {
                base.clone()
            } else {
                format!("{}-{}", base, i + 1)
            };
            let dup: Option<String> = sqlx::query_scalar(
                "SELECT id FROM payment_procedures WHERE project_id = ? AND code = ? AND deleted = 0 LIMIT 1",
            )
            .bind(project_id)
            .bind(&cand)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if dup.is_none() {
                return Ok(cand);
            }
        }
        Err(DomainError::BadRequest(
            "付款手续编号生成失败，请手动填写编号".into(),
        ))
    }

    pub async fn create_payment_procedure(
        &self,
        project_id: &str,
        user_id: Option<&str>,
        data: &Value,
    ) -> DomainResult<PaymentProcedure> {
        let contract_id = opt_str(data, "contractId")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                DomainError::BadRequest("请选择合同（开累结算/付款是按合同链口径取的）".into())
            })?;
        let status_code = opt_str(data, "statusCode").filter(|s| !s.is_empty());
        self.validate_dict_code("payment_status", status_code.as_deref())
            .await?;

        let (supplier_id, settle_cum, paid_cum, unpaid) = self
            .resolve_contract_procedure_amounts(project_id, &contract_id)
            .await?;
        let pay_date = normalize_date_str(data.get("payDate"))?;
        let code = match opt_str(data, "code").filter(|s| !s.is_empty()) {
            Some(c) => {
                let dup: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM payment_procedures WHERE project_id = ? AND code = ? AND deleted = 0 LIMIT 1",
                )
                .bind(project_id)
                .bind(&c)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                if dup.is_some() {
                    return Err(DomainError::BadRequest(
                        "编号已被占用（可能并发生成），请重试".into(),
                    ));
                }
                c
            }
            None => {
                self.next_procedure_code(project_id, &contract_id, pay_date.as_deref())
                    .await?
            }
        };

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO payment_procedures (
                id, project_id, supplier_id, contract_id, code, settle_cum_amount,
                paid_cum_amount, unpaid_amount, pay_date, status_code, remark, created_by,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(project_id)
        .bind(&supplier_id)
        .bind(&contract_id)
        .bind(&code)
        .bind(settle_cum)
        .bind(paid_cum)
        .bind(unpaid)
        .bind(&pay_date)
        .bind(&status_code)
        .bind(opt_str(data, "remark").filter(|s| !s.is_empty()))
        .bind(user_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            let s = e.to_string();
            if s.contains("UNIQUE") {
                DomainError::BadRequest("编号已被占用（可能并发生成），请重试".into())
            } else {
                DomainError::Storage(s)
            }
        })?;

        self.get_payment_procedure_detail(project_id, &id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建付款手续后读取失败".into()))
    }

    pub async fn update_payment_procedure(
        &self,
        project_id: &str,
        id: &str,
        data: &Value,
    ) -> DomainResult<PaymentProcedure> {
        let Some(before) = self.get_payment_procedure_detail(project_id, id).await? else {
            return Err(DomainError::NotFound("付款手续不存在".into()));
        };
        let req_ver = data.get("version").and_then(|v| v.as_i64());
        match req_ver {
            Some(v) if v == before.version => {}
            _ => {
                return Err(DomainError::Conflict(
                    "数据已被他人修改，请刷新后重试".into(),
                ));
            }
        }
        let status_code = if data.get("statusCode").is_some() {
            opt_str(data, "statusCode").filter(|s| !s.is_empty())
        } else {
            before.status_code.clone()
        };
        self.validate_dict_code("payment_status", status_code.as_deref())
            .await?;

        let next_contract_id = if data.get("contractId").is_some() {
            opt_str(data, "contractId").filter(|s| !s.is_empty())
        } else {
            before.contract_id.clone()
        };
        let (next_supplier_id, next_settle, next_paid, next_unpaid) =
            if next_contract_id.is_some() && next_contract_id != before.contract_id {
                self.resolve_contract_procedure_amounts(
                    project_id,
                    next_contract_id.as_deref().unwrap(),
                )
                .await?
            } else {
                (
                    before.supplier_id.clone(),
                    before.settle_cum_amount.unwrap_or(0.0),
                    before.paid_cum_amount.unwrap_or(0.0),
                    before.unpaid_amount.unwrap_or(0.0),
                )
            };

        let next_code = if let Some(c) = opt_str(data, "code").filter(|s| !s.is_empty()) {
            if before.code.as_deref() != Some(c.as_str()) {
                let dup: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM payment_procedures WHERE project_id = ? AND code = ? AND id <> ? AND deleted = 0 LIMIT 1",
                )
                .bind(project_id)
                .bind(&c)
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                if dup.is_some() {
                    return Err(DomainError::BadRequest("付款手续编号已存在".into()));
                }
            }
            Some(c)
        } else {
            before.code.clone()
        };

        let next_pay_date = if data.get("payDate").is_some() {
            normalize_date_str(data.get("payDate"))?
        } else {
            before.pay_date.clone()
        };
        let next_remark = if data.get("remark").is_some() {
            opt_str(data, "remark").filter(|s| !s.is_empty())
        } else {
            before.remark.clone()
        };

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE payment_procedures SET
                supplier_id = ?, contract_id = ?, code = ?, settle_cum_amount = ?,
                paid_cum_amount = ?, unpaid_amount = ?, pay_date = ?, status_code = ?, remark = ?,
                version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND project_id = ? AND version = ? AND deleted = 0",
        )
        .bind(&next_supplier_id)
        .bind(&next_contract_id)
        .bind(&next_code)
        .bind(next_settle)
        .bind(next_paid)
        .bind(next_unpaid)
        .bind(&next_pay_date)
        .bind(&status_code)
        .bind(&next_remark)
        .bind(now)
        .bind(id)
        .bind(project_id)
        .bind(before.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict(
                "数据已被他人修改，请刷新后重试".into(),
            ));
        }

        self.get_payment_procedure_detail(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新付款手续后读取失败".into()))
    }

    pub async fn delete_payment_procedure(&self, project_id: &str, id: &str) -> DomainResult<bool> {
        let Some(_) = self.get_payment_procedure_detail(project_id, id).await? else {
            return Err(DomainError::NotFound("付款手续不存在".into()));
        };
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE payment_procedures SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() > 0)
    }
}

fn push_procedure_filters(
    q: &mut QueryBuilder<'_, Sqlite>,
    query: &HashMap<String, String>,
) -> DomainResult<()> {
    if let Some(cid) = query.get("contractId").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND p.contract_id = ");
        q.push_bind(cid.to_string());
    }
    if let Some(sid) = query.get("supplierId").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND p.supplier_id = ");
        q.push_bind(sid.to_string());
    }
    if let Some(sc) = query.get("statusCode").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND p.status_code = ");
        q.push_bind(sc.to_string());
    }
    if let Some(kw) = query.get("keyword").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        let pat = format!("%{}%", kw);
        q.push(" AND (p.code LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR c.name LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR s.name LIKE ");
        q.push_bind(pat);
        q.push(")");
    }
    if let Some(sd) = query.get("startDate").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(d) = parse_date_naive(sd) {
            q.push(" AND p.pay_date >= ");
            q.push_bind(format!("{}T00:00:00.000Z", d.format("%Y-%m-%d")));
        }
    }
    if let Some(ed) = query.get("endDate").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(d) = parse_date_naive(ed) {
            q.push(" AND p.pay_date <= ");
            q.push_bind(format!("{}T23:59:59.999Z", d.format("%Y-%m-%d")));
        }
    }
    Ok(())
}

impl PaymentProcedureRepo for LocalStore {
    async fn list_payment_procedures(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<PaymentProcedure>, i64)> {
        self.list_payment_procedures_page(project_id, query, page, page_size)
            .await
    }

    async fn get_payment_procedure(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Option<PaymentProcedure>> {
        self.get_payment_procedure_detail(project_id, id).await
    }
}
