use super::*;

impl LocalStore {

    pub async fn get_contract_ext(
        &self,
        contract_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Option<ContractExt>> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        let row = sqlx::query("SELECT * FROM contract_exts WHERE contract_id = ?")
            .bind(contract_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        row.as_ref().map(row_to_ext).transpose()
    }

    pub async fn save_contract_ext(
        &self,
        contract_id: &str,
        data: &Value,
        project_id: Option<&str>,
    ) -> DomainResult<ContractExt> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "修改合同扩展信息")
            .await?;
        let saved = self.save_contract_ext_internal(contract_id, data, true).await?;
        self.sync_pay_ratio(contract_id).await?;
        self.get_contract_ext(contract_id, None)
            .await?
            .ok_or(DomainError::Internal("保存扩展信息失败".into()))
            .or(Ok(saved))
    }

    pub(super) async fn save_contract_ext_internal(
        &self,
        contract_id: &str,
        data: &Value,
        _from_api: bool,
    ) -> DomainResult<ContractExt> {
        let now = now_ms();
        let exist = sqlx::query("SELECT id FROM contract_exts WHERE contract_id = ?")
            .bind(contract_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let finance_code = opt_str(data, "financeCode");
        let procurement_src = opt_str(data, "procurementSrc");
        let is_direct = opt_str(data, "isDirectPurchase");
        let bid_name = opt_str(data, "bidName");
        let cur_ratio = json_num(data.get("currentPayRatio"));
        let settle_ratio = json_num(data.get("settlementPayRatio"));
        let sup_cat = opt_str(data, "supplierCategory");
        let bid_start = normalize_date_str(data.get("bidStartDate"));
        let bid_win = normalize_date_str(data.get("bidWinDate"));
        let disclosure = normalize_date_str(data.get("disclosureDate"));
        let complaint = opt_str(data, "complaint");

        if let Some(row) = exist {
            let eid: String = row.try_get("id").map_err(db_err)?;
            sqlx::query(
                "UPDATE contract_exts SET finance_code = ?, procurement_src = ?, is_direct_purchase = ?, bid_name = ?, current_pay_ratio = ?, settlement_pay_ratio = ?, supplier_category = ?, bid_start_date = ?, bid_win_date = ?, disclosure_date = ?, complaint = ?, updated_at = ? WHERE id = ?",
            )
            .bind(&finance_code)
            .bind(&procurement_src)
            .bind(&is_direct)
            .bind(&bid_name)
            .bind(cur_ratio)
            .bind(settle_ratio)
            .bind(&sup_cat)
            .bind(&bid_start)
            .bind(&bid_win)
            .bind(&disclosure)
            .bind(&complaint)
            .bind(now)
            .bind(&eid)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        } else {
            let eid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO contract_exts (id, contract_id, finance_code, procurement_src, is_direct_purchase, bid_name, current_pay_ratio, settlement_pay_ratio, supplier_category, bid_start_date, bid_win_date, disclosure_date, complaint, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&eid)
            .bind(contract_id)
            .bind(&finance_code)
            .bind(&procurement_src)
            .bind(&is_direct)
            .bind(&bid_name)
            .bind(cur_ratio)
            .bind(settle_ratio)
            .bind(&sup_cat)
            .bind(&bid_start)
            .bind(&bid_win)
            .bind(&disclosure)
            .bind(&complaint)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        let r = sqlx::query("SELECT * FROM contract_exts WHERE contract_id = ?")
            .bind(contract_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        row_to_ext(&r)
    }

    pub(crate) async fn sync_pay_ratio(&self, contract_id: &str) -> DomainResult<Option<f64>> {
        let row = sqlx::query(
            "SELECT exec_status, payment_mode FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let exec_status: Option<String> = r.try_get("exec_status").ok().flatten();
        let payment_mode: Option<String> = r.try_get("payment_mode").ok().flatten();
        let ext_row = sqlx::query(
            "SELECT current_pay_ratio, settlement_pay_ratio FROM contract_exts WHERE contract_id = ?",
        )
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(er) = ext_row else {
            return Ok(None);
        };
        let cur_ratio: Option<f64> = er.try_get("current_pay_ratio").ok().flatten();
        let settle_ratio: Option<f64> = er.try_get("settlement_pay_ratio").ok().flatten();
        let Some(next) = resolve_effective_pay_ratio(
            exec_status.as_deref(),
            payment_mode.as_deref(),
            settle_ratio,
        ) else {
            return Ok(None);
        };
        if cur_ratio == Some(next) {
            return Ok(Some(next));
        }
        sqlx::query(
            "UPDATE contract_exts SET current_pay_ratio = ?, updated_at = ? WHERE contract_id = ?",
        )
        .bind(next)
        .bind(now_ms())
        .bind(contract_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(Some(next))
    }

    // ==================== Archive Check & Archive ====================

    pub async fn archive_check(&self, id: &str, project_id: &str) -> DomainResult<(Value, Vec<String>)> {
        let Some(c) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        let chain_ids = self.b2_contract_chain_ids(id).await?;
        let gated = self.require_confirmed_daily().await;
        let start_day = self.b2_project_start_day(project_id).await;

        let settlements = self.query_chain_settlements(project_id, &chain_ids).await?;
        let receipts_total = self
            .count_by_contract_ids("receipt_orders", "material_contract_id", &chain_ids)
            .await?;
        let mut unsettled_q = QueryBuilder::<Sqlite>::new(
            "SELECT COUNT(*) FROM receipt_orders WHERE deleted = 0 AND project_id = ",
        );
        unsettled_q.push_bind(project_id.to_string());
        unsettled_q.push(" AND settlement_id IS NULL AND material_contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                unsettled_q.push(", ");
            }
            unsettled_q.push_bind(cid.clone());
        }
        unsettled_q.push(")");
        let unsettled_receipts: i64 = unsettled_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let finals = self.query_chain_finals(project_id, &chain_ids).await?;
        let invoice_count = self
            .count_by_contract_ids("invoices", "contract_id", &chain_ids)
            .await?;
        let mut pend_inv_q = QueryBuilder::<Sqlite>::new(
            "SELECT COUNT(*) FROM invoices WHERE deleted = 0 AND project_id = ",
        );
        pend_inv_q.push_bind(project_id.to_string());
        pend_inv_q.push(" AND status_code = 'WAIT_VERIFY' AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                pend_inv_q.push(", ");
            }
            pend_inv_q.push_bind(cid.clone());
        }
        pend_inv_q.push(")");
        let pending_invoices: i64 = pend_inv_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let payment_count = self
            .count_by_contract_ids("payment_records", "contract_id", &chain_ids)
            .await?;
        let mut paid_q = QueryBuilder::<Sqlite>::new(
            "SELECT COALESCE(SUM(amount), 0.0) FROM payment_records WHERE deleted = 0 AND project_id = ",
        );
        paid_q.push_bind(project_id.to_string());
        paid_q.push(" AND (status_code IS NULL OR status_code NOT IN ('FAILED', 'REFUNDED')) AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                paid_q.push(", ");
            }
            paid_q.push_bind(cid.clone());
        }
        paid_q.push(")");
        let paid_sum: f64 = paid_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut daily_q = QueryBuilder::<Sqlite>::new(
            "SELECT DISTINCT entry_date FROM daily_reports WHERE deleted = 0 AND project_id = ",
        );
        daily_q.push_bind(project_id.to_string());
        daily_q.push(" AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                daily_q.push(", ");
            }
            daily_q.push_bind(cid.clone());
        }
        daily_q.push(")");
        if gated {
            daily_q.push(" AND confirm_status_code = 'CONFIRMED'");
        }
        let entry_dates: Vec<Option<String>> = daily_q
            .build_query_scalar()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let settled_periods: HashSet<String> = settlements
            .iter()
            .filter_map(|(_, _, _, sd)| period_key_of(start_day, sd.as_deref()))
            .collect();
        let daily_without_settlement = entry_dates
            .iter()
            .filter(|ed| match period_key_of(start_day, ed.as_deref()) {
                Some(k) => !settled_periods.contains(&k),
                None => true,
            })
            .count();

        let settled_amount = self.b2_chain_settled_total(id, None).await?;
        let unpaid_amount = cms_calc::calc_round2(Some(settled_amount - paid_sum));

        let has_any_downstream = receipts_total
            + settlements.len() as i64
            + finals.len() as i64
            + invoice_count
            + payment_count
            + entry_dates.len() as i64
            > 0;

        let mut blockers: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();

        if c.status.as_deref() != Some("SIGNED") {
            blockers.push("合同尚未签章".into());
        }
        let draft_codes: Vec<String> = settlements
            .iter()
            .filter(|(_, _, st, _)| st.as_deref() == Some("DRAFT"))
            .take(5)
            .map(|(sid, scode, _, _)| scode.clone().unwrap_or_else(|| sid.clone()))
            .collect();
        if !draft_codes.is_empty() {
            blockers.push(format!("存在草稿结算单：{}", draft_codes.join("、")));
        }
        let pending_final_codes: Vec<String> = finals
            .iter()
            .filter(|(_, _, st)| st.as_deref() != Some("SETTLED"))
            .take(5)
            .map(|(fid, fcode, _)| fcode.clone().unwrap_or_else(|| fid.clone()))
            .collect();
        if !pending_final_codes.is_empty() {
            blockers.push(format!("存在未完成的总结算单：{}", pending_final_codes.join("、")));
        }
        if unsettled_receipts > 0 {
            blockers.push(format!("存在 {} 张未挂结算单的收领单", unsettled_receipts));
        }
        if daily_without_settlement > 0 {
            blockers.push(format!(
                "存在未纳入结算的总日报行（涉及 {} 个进场日期）",
                daily_without_settlement
            ));
        }
        if has_any_downstream && c.exec_status.as_deref() != Some("DONE_SETTLED") {
            blockers.push("合同尚未「已完已结」（存在下游单据，需先完成总结算）".into());
        }

        if pending_invoices > 0 {
            warnings.push(format!("有 {} 张发票待查验（归档后仍可补录/查验）", pending_invoices));
        }
        if unpaid_amount > 0.0 {
            warnings.push(format!(
                "尚有未付款金额 {:.2} 元（归档后仍可补录付款）",
                unpaid_amount
            ));
        }

        let check = json!({
            "canArchive": blockers.is_empty(),
            "blockers": blockers,
            "warnings": warnings,
            "archivedAt": c.archived_at,
            "archivedBy": c.archived_by,
            "execStatus": c.exec_status,
        });
        Ok((check, chain_ids))
    }

    pub(super) async fn query_chain_settlements(
        &self,
        project_id: &str,
        chain_ids: &[String],
    ) -> DomainResult<Vec<(String, Option<String>, Option<String>, Option<String>)>> {
        if chain_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT id, code, status_code, settle_date FROM settlements WHERE deleted = 0 AND project_id = ",
        );
        q.push_bind(project_id.to_string());
        q.push(" AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                q.push(", ");
            }
            q.push_bind(cid.clone());
        }
        q.push(")");
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                (
                    r.try_get("id").unwrap_or_default(),
                    r.try_get("code").ok().flatten(),
                    r.try_get("status_code").ok().flatten(),
                    r.try_get("settle_date").ok().flatten(),
                )
            })
            .collect())
    }

    pub(super) async fn query_chain_finals(
        &self,
        project_id: &str,
        chain_ids: &[String],
    ) -> DomainResult<Vec<(String, Option<String>, Option<String>)>> {
        if chain_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT id, code, status_code FROM final_settlements WHERE deleted = 0 AND project_id = ",
        );
        q.push_bind(project_id.to_string());
        q.push(" AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                q.push(", ");
            }
            q.push_bind(cid.clone());
        }
        q.push(")");
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                (
                    r.try_get("id").unwrap_or_default(),
                    r.try_get("code").ok().flatten(),
                    r.try_get("status_code").ok().flatten(),
                )
            })
            .collect())
    }

    pub async fn archive_contract(
        &self,
        id: &str,
        project_id: &str,
        operator_id: Option<&str>,
        operator_name: &str,
    ) -> DomainResult<Contract> {
        let Some(c) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        if c.archived_at.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
            return Err(DomainError::BadRequest(
                "合同已归档（单向归档，不提供解除归档）".into(),
            ));
        }
        let (check, chain_ids) = self.archive_check(id, project_id).await?;
        if check.get("canArchive").and_then(|v| v.as_bool()) != Some(true) {
            let blockers = check
                .get("blockers")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join("；")
                })
                .unwrap_or_default();
            return Err(DomainError::BadRequest(format!(
                "合同归档前需先完成以下事项：{}",
                blockers
            )));
        }
        let now = now_ms();
        let archived_at = fmt_ms(now);
        for cid in &chain_ids {
            sqlx::query(
                "UPDATE contracts SET archived_at = ?, archived_by = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
            )
            .bind(&archived_at)
            .bind(operator_name)
            .bind(now)
            .bind(cid)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            self.insert_contract_change_log(
                cid,
                "archivedAt",
                "归档",
                None,
                Some(operator_name),
                operator_id,
                Some(operator_name),
            )
            .await?;
        }
        self.get_contract_detail(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("归档后读取合同失败".into()))
    }

    // ==================== Fulfillment & Milestones ====================

}
