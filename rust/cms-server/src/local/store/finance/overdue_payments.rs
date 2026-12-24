use super::*;

impl LocalStore {

    // ==================== 逾期付款流水（子表） ====================

    pub async fn list_overdue_payments_full(
        &self,
        project_id: &str,
        contract_id: &str,
    ) -> DomainResult<(Value, Vec<OverduePayment>)> {
        let cid = contract_id.trim();
        if cid.is_empty() {
            return Err(DomainError::BadRequest("缺少合同ID".into()));
        }
        let params = self
            .contract_scope_params(cid, Some(project_id))
            .await?;
        let (payables, mut payments) = self.load_overdue_tables(cid).await?;
        let (p_in, pay_in) = Self::to_calc_inputs(&payables, &payments);
        let as_of = Local::now().date_naive();
        let (derived, _) = recalculate_payables(
            &p_in,
            &pay_in,
            params.monthly_rate,
            params.grace_days,
            as_of,
            params.interest_cap_ratio,
        );

        let mut alloc_entries: Vec<(String, String, i64, usize, String, Value)> = Vec::new();
        for (idx, d) in derived {
            let p_ref = payables.get(idx);
            let sort_start = d.overdue_start_date.unwrap_or_default();
            let sort_month = p_ref.map(|p| p.settlement_month.clone()).unwrap_or_default();
            let sort_seq = p_ref.map(|p| p.period_seq).unwrap_or(0);
            for c in d.chunks {
                let Some(pid) = c.payment_id else { continue };
                alloc_entries.push((
                    sort_start.clone(),
                    sort_month.clone(),
                    sort_seq,
                    idx,
                    pid,
                    json!({
                        "payableId": p_ref.map(|p| p.id.clone()),
                        "settlementMonth": p_ref.map(|p| p.settlement_month.clone()),
                        "periodSeq": p_ref.map(|p| p.period_seq),
                        "amount": c.amount,
                        "overdueDays": c.overdue_days,
                        "interest": c.interest,
                    }),
                ));
            }
        }
        alloc_entries.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.3.cmp(&b.3))
        });
        let mut alloc_by_payment: HashMap<String, Vec<Value>> = HashMap::new();
        for (_, _, _, _, pid, val) in alloc_entries {
            alloc_by_payment.entry(pid).or_default().push(val);
        }
        for p in &mut payments {
            let allocs = alloc_by_payment.remove(&p.id).unwrap_or_default();
            p.allocations = Some(Value::Array(allocs));
        }

        Ok((params.to_json(), payments))
    }

    pub async fn create_overdue_payment(
        &self,
        project_id: &str,
        data: &Value,
    ) -> DomainResult<OverduePayment> {
        let contract_id = opt_str(data, "contractId")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DomainError::BadRequest("缺少合同ID".into()))?;
        self.contract_scope_params(&contract_id, Some(project_id))
            .await?;
        let amount = match strict_finite_num(data.get("paymentAmount"), "付款金额")? {
            Some(v) if v > 0.0 => v,
            _ => return Err(DomainError::BadRequest("付款金额必须为正数".into())),
        };
        let payment_date = normalize_date_strict(data.get("paymentDate"), "付款日期")?
            .ok_or_else(|| DomainError::BadRequest("付款日期不是有效日期".into()))?;
        let remark = opt_str(data, "remark").filter(|s| !s.is_empty());

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO overdue_payments (
                id, contract_id, payment_date, payment_amount, remark,
                version, synced, deleted, created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&contract_id)
        .bind(&payment_date)
        .bind(amount)
        .bind(&remark)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.recalc_overdue(&contract_id).await?;
        self.sync_ledger_by_contract(&contract_id).await?;

        let r = sqlx::query("SELECT * FROM overdue_payments WHERE id = ?")
            .bind(&id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        row_to_overdue_payment(&r)
    }

    pub async fn update_overdue_payment(
        &self,
        project_id: &str,
        id: &str,
        data: &Value,
    ) -> DomainResult<OverduePayment> {
        let row = sqlx::query("SELECT * FROM overdue_payments WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("付款记录不存在".into()))?;
        let old = row_to_overdue_payment(&row)?;
        self.contract_scope_params(&old.contract_id, Some(project_id))
            .await?;

        let req_ver = data.get("version").and_then(|v| v.as_i64());
        match req_ver {
            Some(v) if v == old.version => {}
            _ => {
                return Err(DomainError::Conflict(
                    "数据已被他人修改，请刷新后重试".into(),
                ))
            }
        }

        let payment_amount = if data.get("paymentAmount").is_some() {
            match strict_finite_num(data.get("paymentAmount"), "付款金额")? {
                Some(v) if v > 0.0 => v,
                _ => return Err(DomainError::BadRequest("付款金额必须为正数".into())),
            }
        } else {
            old.payment_amount
        };
        let payment_date = if data.get("paymentDate").is_some() {
            normalize_date_strict(data.get("paymentDate"), "付款日期")?
                .ok_or_else(|| DomainError::BadRequest("付款日期不是有效日期".into()))?
        } else {
            old.payment_date.clone()
        };
        let remark = if data.get("remark").is_some() {
            opt_str(data, "remark").filter(|s| !s.is_empty())
        } else {
            old.remark.clone()
        };

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE overdue_payments SET
                payment_date = ?, payment_amount = ?, remark = ?,
                version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND version = ? AND deleted = 0",
        )
        .bind(&payment_date)
        .bind(payment_amount)
        .bind(&remark)
        .bind(now)
        .bind(id)
        .bind(old.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict(
                "数据已被他人修改，请刷新后重试".into(),
            ));
        }
        self.recalc_overdue(&old.contract_id).await?;
        self.sync_ledger_by_contract(&old.contract_id).await?;

        let updated = sqlx::query("SELECT * FROM overdue_payments WHERE id = ?")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        row_to_overdue_payment(&updated)
    }

    pub async fn delete_overdue_payment(&self, project_id: &str, id: &str) -> DomainResult<bool> {
        let row = sqlx::query("SELECT * FROM overdue_payments WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("付款记录不存在".into()))?;
        let old = row_to_overdue_payment(&row)?;
        self.contract_scope_params(&old.contract_id, Some(project_id))
            .await?;

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE overdue_payments SET deleted = 1, version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.recalc_overdue(&old.contract_id).await?;
        self.sync_ledger_by_contract(&old.contract_id).await?;
        Ok(res.rows_affected() > 0)
    }
}
