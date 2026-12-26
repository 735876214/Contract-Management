//! 本地还款协议表存取与业务逻辑。

use super::migrations_batch3::*;
use super::*;
use crate::local::ooxml;
use cms_domain::entities::{RepaymentAgreement, RepaymentDetail};
use cms_domain::ports::RepaymentRepo;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn normalize_repayment_detail(d: &Value, idx: usize) -> DomainResult<(i64, Option<f64>, Option<String>, Option<String>)> {
    let p_num = lenient_num(d.get("period"));
    let period = match p_num {
        Some(v) if v.is_finite() && v.fract() == 0.0 => v as i64,
        _ => (idx + 1) as i64,
    };
    let amount = lenient_num(d.get("amount"));
    let due_val = d.get("dueDate").or_else(|| d.get("date"));
    let due_date = normalize_date_str(due_val)?;
    let remark = opt_str(d, "remark").filter(|s| !s.is_empty());
    Ok((period, amount, due_date, remark))
}

impl LocalStore {
    pub(crate) async fn list_repayment_details(&self, agreement_id: &str) -> DomainResult<Vec<RepaymentDetail>> {
        let rows = sqlx::query(
            "SELECT * FROM repayment_details WHERE agreement_id = ? ORDER BY period ASC, created_at ASC",
        )
        .bind(agreement_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(row_to_repayment_detail).collect()
    }

    async fn enrich_repayments(
        &self,
        mut list: Vec<RepaymentAgreement>,
    ) -> DomainResult<Vec<RepaymentAgreement>> {
        if list.is_empty() {
            return Ok(list);
        }
        let ids: Vec<String> = list.iter().map(|a| a.id.clone()).collect();
        let supplier_ids: Vec<String> = list
            .iter()
            .filter_map(|a| a.supplier_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let contract_ids: Vec<String> = list
            .iter()
            .filter_map(|a| a.contract_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        let mut dmap: HashMap<String, Vec<RepaymentDetail>> = HashMap::new();
        for chunk in ids.chunks(500) {
            let mut q: QueryBuilder<'_, Sqlite> =
                QueryBuilder::new("SELECT * FROM repayment_details WHERE agreement_id IN (");
            let mut sep = q.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
            sep.push_unseparated(") ORDER BY period ASC, created_at ASC");
            let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
            for r in rows {
                let d = row_to_repayment_detail(&r)?;
                dmap.entry(d.agreement_id.clone()).or_default().push(d);
            }
        }

        let mut smap: HashMap<String, Value> = HashMap::new();
        for chunk in supplier_ids.chunks(500) {
            let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                "SELECT id, name, contact_name, contact_phone FROM suppliers WHERE id IN (",
            );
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
                    json!({
                        "id": id,
                        "name": r.try_get::<String, _>("name").unwrap_or_default(),
                        "contactName": r.try_get::<Option<String>, _>("contact_name").unwrap_or(None),
                        "contactPhone": r.try_get::<Option<String>, _>("contact_phone").unwrap_or(None),
                    }),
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

        for a in &mut list {
            a.details = dmap.remove(&a.id).unwrap_or_default();
            a.supplier = a.supplier_id.as_ref().and_then(|id| smap.get(id).cloned());
            a.contract = a.contract_id.as_ref().and_then(|id| cmap.get(id).cloned());
        }
        Ok(list)
    }

    pub async fn list_repayments_page(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<RepaymentAgreement>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT COUNT(*) FROM repayment_agreements WHERE deleted = 0 AND project_id = ",
        );
        cq.push_bind(project_id);
        push_repayment_filters(&mut cq, query);
        let total: i64 = cq.build_query_scalar().fetch_one(&self.pool).await.map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT * FROM repayment_agreements WHERE deleted = 0 AND project_id = ");
        q.push_bind(project_id);
        push_repayment_filters(&mut q, query);
        q.push(" ORDER BY created_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);

        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let list: Vec<RepaymentAgreement> = rows
            .iter()
            .map(row_to_repayment_agreement)
            .collect::<DomainResult<Vec<_>>>()?;
        let enriched = self.enrich_repayments(list).await?;
        Ok((enriched, total))
    }

    pub async fn get_repayment_detail(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Option<RepaymentAgreement>> {
        let row = sqlx::query(
            "SELECT * FROM repayment_agreements WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(a) = row.as_ref().map(row_to_repayment_agreement).transpose()? else {
            return Ok(None);
        };
        let mut enriched = self.enrich_repayments(vec![a]).await?;
        Ok(enriched.pop())
    }

    pub async fn suggest_repayment_code(&self, project_id: &str) -> DomainResult<String> {
        let prefix = self.get_sys_param("repayment.code.prefix", "HK").await?;
        let ym = local_today_yyyymm();
        let head = format!("{}-{}-", prefix, ym);
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT code FROM repayment_agreements WHERE project_id = ? AND code LIKE ? AND deleted = 0",
        )
        .bind(project_id)
        .bind(format!("{}%", head))
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut max_seq = 0i64;
        for c in rows {
            if let Some(tail) = c.strip_prefix(&head) {
                if let Ok(n) = tail.parse::<i64>() {
                    if n > max_seq {
                        max_seq = n;
                    }
                }
            }
        }
        for i in 0..50 {
            let cand = format!("{}{:04}", head, max_seq + 1 + i);
            if !self.check_repayment_code(project_id, &cand, None).await? {
                return Ok(cand);
            }
        }
        Err(DomainError::BadRequest(
            "还款协议编号生成失败，请手动填写编号".into(),
        ))
    }

    pub async fn check_repayment_code(
        &self,
        project_id: &str,
        code: &str,
        exclude_id: Option<&str>,
    ) -> DomainResult<bool> {
        let c = code.trim();
        if c.is_empty() {
            return Ok(false);
        }
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id FROM repayment_agreements WHERE deleted = 0 AND project_id = ",
        );
        q.push_bind(project_id);
        q.push(" AND code = ");
        q.push_bind(c);
        if let Some(ex) = exclude_id.map(str::trim).filter(|s| !s.is_empty()) {
            q.push(" AND id <> ");
            q.push_bind(ex);
        }
        q.push(" LIMIT 1");
        let exist: Option<String> = q.build_query_scalar().fetch_optional(&self.pool).await.map_err(db_err)?;
        Ok(exist.is_some())
    }

    pub async fn create_repayment(
        &self,
        project_id: &str,
        data: &Value,
    ) -> DomainResult<RepaymentAgreement> {
        let code = opt_str(data, "code")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DomainError::BadRequest("签订协议编号不能为空".into()))?;
        if self.check_repayment_code(project_id, &code, None).await? {
            return Err(DomainError::BadRequest("协议编号在当前项目中已存在".into()));
        }
        let contract_id = opt_str(data, "contractId").filter(|s| !s.is_empty());
        self.assert_contract_in_project_opt(contract_id.as_deref(), project_id, "关联合同")
            .await?;
        let details = data
            .get("details")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if details.is_empty() {
            return Err(DomainError::BadRequest(
                "至少需录入一条约定还款明细".into(),
            ));
        }

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;

        sqlx::query(
            "INSERT INTO repayment_agreements (
                id, project_id, code, supplier_id, contract_id, material, sign_date,
                settle_amount, agreed_debt_amount, paid_before_sign, paid_after_sign, overdue_unpaid,
                remark, version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(project_id)
        .bind(&code)
        .bind(opt_str(data, "supplierId").filter(|s| !s.is_empty()))
        .bind(&contract_id)
        .bind(opt_str(data, "material").filter(|s| !s.is_empty()))
        .bind(normalize_date_str(data.get("signDate"))?)
        .bind(lenient_num(data.get("settleAmount")))
        .bind(lenient_num(data.get("agreedDebtAmount")))
        .bind(lenient_num(data.get("paidBeforeSign")))
        .bind(lenient_num(data.get("paidAfterSign")))
        .bind(lenient_num(data.get("overdueUnpaid")))
        .bind(opt_str(data, "remark").filter(|s| !s.is_empty()))
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        for (i, d) in details.iter().enumerate() {
            let (period, amount, due_date, remark) = normalize_repayment_detail(d, i)?;
            let did = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO repayment_details (id, agreement_id, period, amount, due_date, remark, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&did)
            .bind(&id)
            .bind(period)
            .bind(amount)
            .bind(due_date)
            .bind(remark)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }

        tx.commit().await.map_err(db_err)?;

        self.get_repayment_detail(project_id, &id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建还款协议后读取失败".into()))
    }

    pub async fn update_repayment(
        &self,
        project_id: &str,
        id: &str,
        data: &Value,
    ) -> DomainResult<RepaymentAgreement> {
        let Some(before) = self.get_repayment_detail(project_id, id).await? else {
            return Err(DomainError::NotFound("还款协议不存在".into()));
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

        let next_contract_id = if data.get("contractId").is_some() {
            opt_str(data, "contractId").filter(|s| !s.is_empty())
        } else {
            before.contract_id.clone()
        };
        if data.get("contractId").is_some() {
            self.assert_contract_in_project_opt(next_contract_id.as_deref(), project_id, "关联合同")
                .await?;
        }

        let next_code = if let Some(c) = opt_str(data, "code").filter(|s| !s.is_empty()) {
            if c != before.code && self.check_repayment_code(project_id, &c, Some(id)).await? {
                return Err(DomainError::BadRequest("协议编号在当前项目中已存在".into()));
            }
            c
        } else {
            before.code.clone()
        };

        let details_opt = data.get("details").and_then(Value::as_array).cloned();
        if let Some(ref details) = details_opt {
            if details.is_empty() {
                return Err(DomainError::BadRequest(
                    "至少需保留一条约定还款明细".into(),
                ));
            }
        }

        let pick_opt_text = |key: &str, old: &Option<String>| -> Option<String> {
            if data.get(key).is_some() {
                opt_str(data, key).filter(|s| !s.is_empty())
            } else {
                old.clone()
            }
        };
        let pick_opt_num = |key: &str, old: Option<f64>| -> Option<f64> {
            if data.get(key).is_some() {
                lenient_num(data.get(key))
            } else {
                old
            }
        };
        let next_sign_date = if data.get("signDate").is_some() {
            normalize_date_str(data.get("signDate"))?
        } else {
            before.sign_date.clone()
        };

        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let res = sqlx::query(
            "UPDATE repayment_agreements SET
                code = ?, supplier_id = ?, contract_id = ?, material = ?, sign_date = ?,
                settle_amount = ?, agreed_debt_amount = ?, paid_before_sign = ?,
                paid_after_sign = ?, overdue_unpaid = ?, remark = ?,
                version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND project_id = ? AND version = ? AND deleted = 0",
        )
        .bind(&next_code)
        .bind(pick_opt_text("supplierId", &before.supplier_id))
        .bind(&next_contract_id)
        .bind(pick_opt_text("material", &before.material))
        .bind(&next_sign_date)
        .bind(pick_opt_num("settleAmount", before.settle_amount))
        .bind(pick_opt_num("agreedDebtAmount", before.agreed_debt_amount))
        .bind(pick_opt_num("paidBeforeSign", before.paid_before_sign))
        .bind(pick_opt_num("paidAfterSign", before.paid_after_sign))
        .bind(pick_opt_num("overdueUnpaid", before.overdue_unpaid))
        .bind(pick_opt_text("remark", &before.remark))
        .bind(now)
        .bind(id)
        .bind(project_id)
        .bind(before.version)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict(
                "数据已被他人修改，请刷新后重试".into(),
            ));
        }

        if let Some(details) = details_opt {
            sqlx::query("DELETE FROM repayment_details WHERE agreement_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            for (i, d) in details.iter().enumerate() {
                let (period, amount, due_date, remark) = normalize_repayment_detail(d, i)?;
                let did = Uuid::new_v4().simple().to_string();
                sqlx::query(
                    "INSERT INTO repayment_details (id, agreement_id, period, amount, due_date, remark, created_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(&did)
                .bind(id)
                .bind(period)
                .bind(amount)
                .bind(due_date)
                .bind(remark)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
        }

        tx.commit().await.map_err(db_err)?;

        self.get_repayment_detail(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新还款协议后读取失败".into()))
    }

    pub async fn delete_repayment(&self, project_id: &str, id: &str) -> DomainResult<bool> {
        let Some(_) = self.get_repayment_detail(project_id, id).await? else {
            return Err(DomainError::NotFound("还款协议不存在".into()));
        };
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE repayment_agreements SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn export_repayments_xlsx(&self, project_id: &str) -> DomainResult<Vec<u8>> {
        let (list, _) = self
            .list_repayments_page(project_id, &HashMap::new(), 1, 10_000)
            .await?;
        let headers = [
            "签订协议编号",
            "供应商名称",
            "供应材料",
            "还款协议签订日期",
            "结算金额",
            "协议约定欠款金额",
            "截至协议签订已付款金额",
            "签订协议后付款金额",
            "到期未付款金额",
            "备注",
        ];
        let mut rows = Vec::new();
        for a in &list {
            let sup_name = a
                .supplier
                .as_ref()
                .and_then(|s| s.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            rows.push(vec![
                a.code.clone(),
                sup_name,
                a.material.clone().unwrap_or_default(),
                day_key_opt(a.sign_date.as_deref()),
                a.settle_amount.map(|v| format!("{:.2}", v)).unwrap_or_default(),
                a.agreed_debt_amount.map(|v| format!("{:.2}", v)).unwrap_or_default(),
                a.paid_before_sign.map(|v| format!("{:.2}", v)).unwrap_or_default(),
                a.paid_after_sign.map(|v| format!("{:.2}", v)).unwrap_or_default(),
                a.overdue_unpaid.map(|v| format!("{:.2}", v)).unwrap_or_default(),
                a.remark.clone().unwrap_or_default(),
            ]);
            for d in &a.details {
                rows.push(vec![
                    format!("{}（第{}期）", a.code, d.period.unwrap_or(1)),
                    format!("约定还款日期：{}", day_key_opt(d.due_date.as_deref())),
                    String::new(),
                    String::new(),
                    String::new(),
                    d.amount.map(|v| format!("{:.2}", v)).unwrap_or_default(),
                    String::new(),
                    String::new(),
                    String::new(),
                    d.remark.clone().unwrap_or_default(),
                ]);
            }
        }
        ooxml::write_xlsx("还款协议", &headers, &rows)
            .map_err(|e| DomainError::Internal(format!("生成还款协议导出失败: {}", e)))
    }
}

fn push_repayment_filters(q: &mut QueryBuilder<'_, Sqlite>, query: &HashMap<String, String>) {
    if let Some(c) = query.get("code").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND code LIKE ");
        q.push_bind(format!("%{}%", c));
    }
    if let Some(sid) = query.get("supplierId").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND supplier_id = ");
        q.push_bind(sid.to_string());
    }
    if let Some(cid) = query.get("contractId").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND contract_id = ");
        q.push_bind(cid.to_string());
    }
    if let Some(sd) = query.get("startDate").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(d) = parse_date_naive(sd) {
            q.push(" AND sign_date >= ");
            q.push_bind(format!("{}T00:00:00.000Z", d.format("%Y-%m-%d")));
        }
    }
    if let Some(ed) = query.get("endDate").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(d) = parse_date_naive(ed) {
            q.push(" AND sign_date <= ");
            q.push_bind(format!("{}T23:59:59.999Z", d.format("%Y-%m-%d")));
        }
    }
    if let Some(kw) = query.get("keyword").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        let pat = format!("%{}%", kw);
        q.push(" AND (code LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR material LIKE ");
        q.push_bind(pat);
        q.push(")");
    }
}

impl RepaymentRepo for LocalStore {
    async fn list_repayments(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<RepaymentAgreement>, i64)> {
        self.list_repayments_page(project_id, query, page, page_size).await
    }

    async fn get_repayment(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Option<RepaymentAgreement>> {
        self.get_repayment_detail(project_id, id).await
    }
}
