use super::*;

impl LocalStore {

    // ==================== 保理费用台账 ====================

    pub async fn list_factoring_costs_full(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        query: &HashMap<String, String>,
    ) -> DomainResult<(Option<Value>, Vec<FactoringCost>, i64, Value)> {
        let cid_opt = contract_id
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let contract_head = if let Some(cid) = cid_opt {
            let p = self.contract_scope_params(cid, Some(project_id)).await?;
            Some(json!({
                "id": p.contract_id,
                "code": p.contract_code,
                "name": p.contract_name,
                "supplierName": p.supplier_name,
            }))
        } else {
            None
        };

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT f.*, COALESCE(c.code, c.contract_code) AS c_code, c.name AS c_name, s.name AS s_name
             FROM factoring_costs f
             INNER JOIN contracts c ON c.id = f.contract_id AND c.deleted = 0
             LEFT JOIN suppliers s ON s.id = c.supplier_id
             WHERE f.deleted = 0 AND ",
        );
        if let Some(cid) = cid_opt {
            q.push("f.contract_id = ");
            q.push_bind(cid.to_string());
        } else {
            q.push("c.project_id = ");
            q.push_bind(project_id.to_string());
        }
        q.push(" ORDER BY f.contract_id ASC, f.seq_no ASC, f.created_at ASC, f.id ASC");

        let db_rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let month_filter = query
            .get("settlementMonth")
            .and_then(|s| canonical_month_key(Some(s)));
        let kw_filter = query
            .get("keyword")
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        let mut rows: Vec<FactoringCost> = Vec::new();
        for r in &db_rows {
            let mut fc = row_to_factoring_cost(r)?;
            if let Some(ref mf) = month_filter {
                if canonical_month_key(fc.settlement_month.as_deref()).as_deref()
                    != Some(mf.as_str())
                {
                    continue;
                }
            }
            if let Some(ref kw) = kw_filter {
                let rem = fc.remark.as_deref().unwrap_or("").to_ascii_lowercase();
                if !rem.contains(kw) {
                    continue;
                }
            }
            let c_code: Option<String> = r.try_get("c_code").unwrap_or(None);
            let c_name: String = r.try_get("c_name").unwrap_or_default();
            let s_name: Option<String> = r.try_get("s_name").unwrap_or(None);
            fc.supplier_name = Some(s_name.clone().unwrap_or_default());
            fc.contract_code = Some(c_code.clone().unwrap_or_default());
            fc.contract_name = Some(c_name.clone());
            fc.contract = Some(json!({
                "id": fc.contract_id,
                "code": c_code.unwrap_or_default(),
                "name": c_name,
                "supplier": s_name.map(|n| json!({ "name": n })),
            }));
            rows.push(fc);
        }

        let totals = json!({
            "financingAmount": round2(rows.iter().filter_map(|r| r.financing_amount).sum()),
            "actualReceipt": round2(rows.iter().filter_map(|r| r.actual_receipt).sum()),
            "financingInterest": round2(rows.iter().filter_map(|r| r.financing_interest).sum()),
            "handlingFee": round2(rows.iter().filter_map(|r| r.handling_fee).sum()),
            "totalCost": round2(rows.iter().filter_map(|r| r.total_cost).sum()),
        });
        let total = rows.len() as i64;
        let paged = slice_by_query(&rows, query);
        Ok((contract_head, paged, total, totals))
    }

    pub async fn create_factoring_cost(
        &self,
        project_id: &str,
        data: &Value,
    ) -> DomainResult<FactoringCost> {
        let contract_id = opt_str(data, "contractId")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DomainError::BadRequest("缺少合同ID".into()))?;
        self.contract_scope_params(&contract_id, Some(project_id))
            .await?;

        let financing_amount = strict_finite_num(data.get("financingAmount"), "融资金额")?;
        let actual_receipt = strict_finite_num(data.get("actualReceipt"), "实际到账金额")?;
        let financing_interest = strict_finite_num(data.get("financingInterest"), "融资利息")?;
        let handling_fee = strict_finite_num(data.get("handlingFee"), "手续费")?;
        let total_cost = Some(round2(
            financing_interest.unwrap_or(0.0) + handling_fee.unwrap_or(0.0),
        ));

        let settlement_month = match opt_str(data, "settlementMonth").filter(|s| !s.is_empty()) {
            Some(m) => Some(assert_year_month(&m, "结算月份")?),
            None => None,
        };
        let financing_date = normalize_date_str(data.get("financingDate"))?;
        let seq_no = match strict_finite_num(data.get("seqNo"), "序号")? {
            Some(n) => n as i64,
            None => {
                let max_seq: Option<i64> = sqlx::query_scalar(
                    "SELECT MAX(seq_no) FROM factoring_costs WHERE contract_id = ? AND deleted = 0",
                )
                .bind(&contract_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
                .flatten();
                max_seq.unwrap_or(0) + 1
            }
        };

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO factoring_costs (
                id, contract_id, seq_no, financing_date, financing_amount, actual_receipt,
                financing_interest, handling_fee, total_cost, settlement_month, remark,
                version, synced, deleted, created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&contract_id)
        .bind(seq_no)
        .bind(&financing_date)
        .bind(financing_amount)
        .bind(actual_receipt)
        .bind(financing_interest)
        .bind(handling_fee)
        .bind(total_cost)
        .bind(&settlement_month)
        .bind(opt_str(data, "remark").filter(|s| !s.is_empty()))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.sync_ledger_by_contract(&contract_id).await?;

        let row = sqlx::query("SELECT * FROM factoring_costs WHERE id = ?")
            .bind(&id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        row_to_factoring_cost(&row)
    }

    pub async fn update_factoring_cost(
        &self,
        project_id: &str,
        id: &str,
        data: &Value,
    ) -> DomainResult<FactoringCost> {
        let row = sqlx::query("SELECT * FROM factoring_costs WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("保理费用记录不存在".into()))?;
        let old = row_to_factoring_cost(&row)?;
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

        let financing_amount = if data.get("financingAmount").is_some() {
            strict_finite_num(data.get("financingAmount"), "融资金额")?
        } else {
            old.financing_amount
        };
        let actual_receipt = if data.get("actualReceipt").is_some() {
            strict_finite_num(data.get("actualReceipt"), "实际到账金额")?
        } else {
            old.actual_receipt
        };
        let financing_interest = if data.get("financingInterest").is_some() {
            strict_finite_num(data.get("financingInterest"), "融资利息")?
        } else {
            old.financing_interest
        };
        let handling_fee = if data.get("handlingFee").is_some() {
            strict_finite_num(data.get("handlingFee"), "手续费")?
        } else {
            old.handling_fee
        };
        let total_cost = Some(round2(
            financing_interest.unwrap_or(0.0) + handling_fee.unwrap_or(0.0),
        ));

        let settlement_month = if data.get("settlementMonth").is_some() {
            match opt_str(data, "settlementMonth").filter(|s| !s.is_empty()) {
                Some(m) => Some(assert_year_month(&m, "结算月份")?),
                None => None,
            }
        } else {
            old.settlement_month.clone()
        };
        let financing_date = if data.get("financingDate").is_some() {
            normalize_date_str(data.get("financingDate"))?
        } else {
            old.financing_date.clone()
        };
        let seq_no = if data.get("seqNo").is_some() {
            strict_finite_num(data.get("seqNo"), "序号")?.map(|n| n as i64).unwrap_or(old.seq_no)
        } else {
            old.seq_no
        };
        let remark = if data.get("remark").is_some() {
            opt_str(data, "remark").filter(|s| !s.is_empty())
        } else {
            old.remark.clone()
        };

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE factoring_costs SET
                seq_no = ?, financing_date = ?, financing_amount = ?, actual_receipt = ?,
                financing_interest = ?, handling_fee = ?, total_cost = ?, settlement_month = ?, remark = ?,
                version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND version = ? AND deleted = 0",
        )
        .bind(seq_no)
        .bind(&financing_date)
        .bind(financing_amount)
        .bind(actual_receipt)
        .bind(financing_interest)
        .bind(handling_fee)
        .bind(total_cost)
        .bind(&settlement_month)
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
        self.sync_ledger_by_contract(&old.contract_id).await?;

        let updated = sqlx::query("SELECT * FROM factoring_costs WHERE id = ?")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        row_to_factoring_cost(&updated)
    }

    pub async fn delete_factoring_cost(&self, project_id: &str, id: &str) -> DomainResult<bool> {
        let row = sqlx::query("SELECT * FROM factoring_costs WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("保理费用记录不存在".into()))?;
        let old = row_to_factoring_cost(&row)?;
        self.contract_scope_params(&old.contract_id, Some(project_id))
            .await?;

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE factoring_costs SET deleted = 1, version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.sync_ledger_by_contract(&old.contract_id).await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn export_factoring_xlsx(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
    ) -> DomainResult<(Vec<u8>, String)> {
        let (contract_head, list, _, totals) = self
            .list_factoring_costs_full(project_id, contract_id, &HashMap::new())
            .await?;
        let fmt_m = |v: Option<f64>| v.map(|n| format!("{:.2}", n)).unwrap_or_default();

        if let Some(ch) = contract_head {
            let code = ch.get("code").and_then(Value::as_str).unwrap_or("");
            let headers = [
                "序号",
                "融资到账时间",
                "融资金额",
                "实际到账金额",
                "融资利息",
                "手续费",
                "费用合计（含税）",
                "结算月份",
                "备注",
            ];
            let mut rows: Vec<Vec<String>> = list
                .iter()
                .map(|r| {
                    vec![
                        r.seq_no.to_string(),
                        day_key_opt(r.financing_date.as_deref()),
                        fmt_m(r.financing_amount),
                        fmt_m(r.actual_receipt),
                        fmt_m(r.financing_interest),
                        fmt_m(r.handling_fee),
                        fmt_m(r.total_cost),
                        r.settlement_month.clone().unwrap_or_default(),
                        r.remark.clone().unwrap_or_default(),
                    ]
                })
                .collect();
            rows.push(vec![
                "合计".into(),
                String::new(),
                fmt_m(totals.get("financingAmount").and_then(Value::as_f64)),
                fmt_m(totals.get("actualReceipt").and_then(Value::as_f64)),
                fmt_m(totals.get("financingInterest").and_then(Value::as_f64)),
                fmt_m(totals.get("handlingFee").and_then(Value::as_f64)),
                fmt_m(totals.get("totalCost").and_then(Value::as_f64)),
                String::new(),
                String::new(),
            ]);
            let bytes = ooxml::write_xlsx("保理费用台账", &headers, &rows)
                .map_err(|e| DomainError::Internal(format!("生成保理费用导出失败: {}", e)))?;
            Ok((bytes, format!("保理费用台账-{}.xlsx", code)))
        } else {
            let project_name: String = sqlx::query_scalar("SELECT name FROM projects WHERE id = ? LIMIT 1")
                .bind(project_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
                .unwrap_or_else(|| "全部合同".to_string());
            let headers = [
                "供应商名称",
                "合同名称",
                "合同编号",
                "序号",
                "融资到账时间",
                "融资金额",
                "实际到账金额",
                "融资利息",
                "手续费",
                "费用合计（含税）",
                "结算月份",
                "备注",
            ];
            let mut rows: Vec<Vec<String>> = list
                .iter()
                .map(|r| {
                    vec![
                        r.supplier_name.clone().unwrap_or_default(),
                        r.contract_name.clone().unwrap_or_default(),
                        r.contract_code.clone().unwrap_or_default(),
                        r.seq_no.to_string(),
                        day_key_opt(r.financing_date.as_deref()),
                        fmt_m(r.financing_amount),
                        fmt_m(r.actual_receipt),
                        fmt_m(r.financing_interest),
                        fmt_m(r.handling_fee),
                        fmt_m(r.total_cost),
                        r.settlement_month.clone().unwrap_or_default(),
                        r.remark.clone().unwrap_or_default(),
                    ]
                })
                .collect();
            rows.push(vec![
                "合计".into(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                fmt_m(totals.get("financingAmount").and_then(Value::as_f64)),
                fmt_m(totals.get("actualReceipt").and_then(Value::as_f64)),
                fmt_m(totals.get("financingInterest").and_then(Value::as_f64)),
                fmt_m(totals.get("handlingFee").and_then(Value::as_f64)),
                fmt_m(totals.get("totalCost").and_then(Value::as_f64)),
                String::new(),
                String::new(),
            ]);
            let bytes = ooxml::write_xlsx("保理费用台账", &headers, &rows)
                .map_err(|e| DomainError::Internal(format!("生成保理费用导出失败: {}", e)))?;
            Ok((bytes, format!("保理费用台账-{}.xlsx", project_name)))
        }
    }

}
