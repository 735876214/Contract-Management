use super::*;

impl LocalStore {

    pub(crate) async fn b2_find_settlement_id_for(
        &self,
        contract_id: Option<&str>,
        date_str: Option<&str>,
    ) -> DomainResult<Option<String>> {
        let (Some(cid), Some(ds)) = (
            contract_id.map(|s| s.trim()).filter(|s| !s.is_empty()),
            date_str.map(|s| s.trim()).filter(|s| !s.is_empty()),
        ) else {
            return Ok(None);
        };
        let Some(pid) = sqlx::query_scalar::<_, String>(
            "SELECT project_id FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(cid)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        else {
            return Ok(None);
        };
        let start_day = self.b2_project_start_day(&pid).await;
        let Some(want) = period_key_of(start_day, Some(ds)) else {
            return Ok(None);
        };
        let rows = sqlx::query(
            "SELECT id, settle_date FROM settlements WHERE contract_id = ? AND deleted = 0 ORDER BY settle_date DESC, id DESC",
        )
        .bind(cid)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for r in rows {
            let sd: Option<String> = r.try_get("settle_date").ok().flatten();
            if period_key_of(start_day, sd.as_deref()).as_deref() == Some(want.as_str()) {
                return Ok(Some(r.try_get("id").unwrap_or_default()));
            }
        }
        Ok(None)
    }

    pub(crate) async fn b2_assert_settlement_linkable(
        &self,
        settlement_id: &str,
        project_id: &str,
        contract_id: Option<&str>,
        date_str: Option<&str>,
        label: &str,
    ) -> DomainResult<()> {
        let Some(s) = self.get_settlement(settlement_id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算单不存在".into()));
        };
        let mine_contract = contract_id.map(|x| x.trim()).filter(|x| !x.is_empty());
        let s_contract = s.contract_id.as_deref().filter(|x| !x.is_empty());
        if mine_contract != s_contract {
            return Err(DomainError::BadRequest(format!(
                "该结算单不属于本{}的合同，无法关联。",
                label
            )));
        }
        let start_day = self.b2_project_start_day(project_id).await;
        let own = period_key_of(start_day, s.settle_date.as_deref());
        let mine = period_key_of(start_day, date_str);
        if let (Some(o), Some(m)) = (own, mine) {
            if o != m {
                return Err(DomainError::BadRequest(format!(
                    "该结算单的结算期是 {}，与本{}的日期不在同一个结算期",
                    o, label
                )));
            }
        }
        Ok(())
    }

    pub(crate) async fn b2_link_orphans_for_contract(&self, contract_id: &str) -> DomainResult<()> {
        if contract_id.trim().is_empty() {
            return Ok(());
        }
        let Some(pid) = sqlx::query_scalar::<_, String>(
            "SELECT project_id FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        else {
            return Ok(());
        };
        let start_day = self.b2_project_start_day(&pid).await;
        let settlements = sqlx::query(
            "SELECT id, settle_date FROM settlements WHERE contract_id = ? AND deleted = 0 ORDER BY settle_date DESC, id DESC",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut period_of: HashMap<String, String> = HashMap::new();
        for s in &settlements {
            let sid: String = s.try_get("id").unwrap_or_default();
            let sd: Option<String> = s.try_get("settle_date").ok().flatten();
            if let Some(k) = period_key_of(start_day, sd.as_deref()) {
                period_of.entry(k).or_insert(sid);
            }
        }
        let now = now_ms();
        // Unlink stale invoices whose period no longer matches their linked settlement
        let linked_invs = sqlx::query(
            "SELECT id, settlement_id, settle_period, invoice_date FROM invoices WHERE contract_id = ? AND settlement_id IS NOT NULL AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for inv in linked_invs {
            let iid: String = inv.try_get("id").unwrap_or_default();
            let cur_sid: String = inv.try_get("settlement_id").unwrap_or_default();
            let sp: Option<String> = inv.try_get("settle_period").ok().flatten();
            let idate: Option<String> = inv.try_get("invoice_date").ok().flatten();
            let expected_sid = period_month_key(sp.as_deref())
                .or_else(|| period_key_of(start_day, idate.as_deref()))
                .and_then(|k| period_of.get(&k).cloned());
            if expected_sid.as_deref() != Some(cur_sid.as_str()) {
                sqlx::query("UPDATE invoices SET settlement_id = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
                    .bind(expected_sid)
                    .bind(now)
                    .bind(&iid)
                    .execute(&self.pool)
                    .await
                    .map_err(db_err)?;
            }
        }
        // Unlink stale receipt orders whose period no longer matches their linked settlement
        let linked_ros = sqlx::query(
            "SELECT id, settlement_id, order_date FROM receipt_orders WHERE material_contract_id = ? AND settlement_id IS NOT NULL AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for ro in linked_ros {
            let rid: String = ro.try_get("id").unwrap_or_default();
            let cur_sid: String = ro.try_get("settlement_id").unwrap_or_default();
            let od: Option<String> = ro.try_get("order_date").ok().flatten();
            let expected_sid = period_key_of(start_day, od.as_deref())
                .and_then(|k| period_of.get(&k).cloned());
            if expected_sid.as_deref() != Some(cur_sid.as_str()) {
                sqlx::query("UPDATE receipt_orders SET settlement_id = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
                    .bind(expected_sid)
                    .bind(now)
                    .bind(&rid)
                    .execute(&self.pool)
                    .await
                    .map_err(db_err)?;
            }
        }
        if period_of.is_empty() {
            return Ok(());
        }
        // Link orphan invoices
        let invs = sqlx::query(
            "SELECT id, settle_period, invoice_date FROM invoices WHERE contract_id = ? AND settlement_id IS NULL AND deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED'))",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for inv in invs {
            let iid: String = inv.try_get("id").unwrap_or_default();
            let sp: Option<String> = inv.try_get("settle_period").ok().flatten();
            let idate: Option<String> = inv.try_get("invoice_date").ok().flatten();
            let key = period_month_key(sp.as_deref()).or_else(|| period_key_of(start_day, idate.as_deref()));
            if let Some(k) = key {
                if let Some(sid) = period_of.get(&k) {
                    sqlx::query("UPDATE invoices SET settlement_id = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
                        .bind(sid)
                        .bind(now)
                        .bind(&iid)
                        .execute(&self.pool)
                        .await
                        .map_err(db_err)?;
                }
            }
        }
        // Link orphan receipt orders
        let ros = sqlx::query(
            "SELECT id, order_date FROM receipt_orders WHERE material_contract_id = ? AND settlement_id IS NULL AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for ro in ros {
            let rid: String = ro.try_get("id").unwrap_or_default();
            let od: Option<String> = ro.try_get("order_date").ok().flatten();
            if let Some(k) = period_key_of(start_day, od.as_deref()) {
                if let Some(sid) = period_of.get(&k) {
                    sqlx::query("UPDATE receipt_orders SET settlement_id = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
                        .bind(sid)
                        .bind(now)
                        .bind(&rid)
                        .execute(&self.pool)
                        .await
                        .map_err(db_err)?;
                }
            }
        }
        Ok(())
    }

    // ==================== SettlementLedger ====================

    pub(super) async fn compute_ledger_auto_fields(&self, contract_id: &str, settle_month: &str) -> DomainResult<Value> {
        let period = canonical_month_key(Some(settle_month)).unwrap_or_else(|| settle_month.to_string());
        let pid: Option<String> = sqlx::query_scalar(
            "SELECT project_id FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let start_day = match pid {
            Some(ref p) => self.b2_project_start_day(p).await,
            None => 1,
        };

        let all_settlements = sqlx::query(
            "SELECT id, settle_date, amount, actual_amount FROM settlements WHERE contract_id = ? AND deleted = 0 ORDER BY settle_date DESC, id DESC",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut settlement_id: Option<String> = None;
        let mut month_settle_vals: Vec<f64> = Vec::new();
        let mut settle_periods: BTreeSet<String> = BTreeSet::new();
        let mut settle_by_period: HashMap<String, f64> = HashMap::new();

        for r in &all_settlements {
            let sid: String = r.try_get("id").unwrap_or_default();
            let sd: Option<String> = r.try_get("settle_date").ok().flatten();
            let amt = r
                .try_get::<Option<f64>, _>("actual_amount")
                .ok()
                .flatten()
                .or_else(|| r.try_get::<Option<f64>, _>("amount").ok().flatten())
                .unwrap_or(0.0);
            if let Some(pk) = period_key_of(start_day, sd.as_deref()) {
                settle_periods.insert(pk.clone());
                let entry = settle_by_period.entry(pk.clone()).or_insert(0.0);
                *entry = cms_calc::calc_round2(Some(*entry + amt));
                if pk == period {
                    if settlement_id.is_none() {
                        settlement_id = Some(sid);
                    }
                    month_settle_vals.push(amt);
                }
            }
        }
        let month_settle_amount = sum_amounts_2(&month_settle_vals);
        let settle_count = if !month_settle_vals.is_empty() {
            settle_periods
                .iter()
                .position(|p| p == &period)
                .map(|idx| (idx + 1) as i64)
                .unwrap_or(0)
        } else {
            0
        };
        let target_year = period.get(..4).unwrap_or("");
        let year_settle_amount = cms_calc::calc_round2(Some(
            settle_by_period
                .iter()
                .filter(|(k, _)| k.get(..4) == Some(target_year))
                .map(|(_, v)| *v)
                .sum(),
        ));

        let inv_rows = if let Some(ref sid) = settlement_id {
            sqlx::query(
                "SELECT settlement_id, settle_period, invoice_date, amount_with_tax FROM invoices WHERE deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED')) AND ((settlement_id = ? AND (contract_id = ? OR contract_id IS NULL)) OR (contract_id = ? AND settlement_id IS NULL))",
            )
            .bind(sid)
            .bind(contract_id)
            .bind(contract_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
        } else {
            sqlx::query(
                "SELECT settlement_id, settle_period, invoice_date, amount_with_tax FROM invoices WHERE deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED')) AND contract_id = ? AND settlement_id IS NULL",
            )
            .bind(contract_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
        };
        let mut month_inv_sum = 0.0f64;
        for ir in inv_rows {
            let isid: Option<String> = ir.try_get("settlement_id").ok().flatten();
            let sp: Option<String> = ir.try_get("settle_period").ok().flatten();
            let idate: Option<String> = ir.try_get("invoice_date").ok().flatten();
            let matched = (settlement_id.is_some() && isid == settlement_id)
                || period_month_key(sp.as_deref())
                    .or_else(|| period_key_of(start_day, idate.as_deref()))
                    .as_deref()
                    == Some(period.as_str());
            if matched {
                month_inv_sum += ir.try_get::<Option<f64>, _>("amount_with_tax").ok().flatten().unwrap_or(0.0);
            }
        }
        let month_invoice_amount = cms_calc::calc_round2(Some(month_inv_sum));

        let fac_rows = sqlx::query(
            "SELECT settlement_month, total_cost, financing_interest, handling_fee FROM factoring_costs WHERE contract_id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut fac_by_period: HashMap<String, f64> = HashMap::new();
        for fr in fac_rows {
            let sm: Option<String> = fr.try_get("settlement_month").ok().flatten();
            if let Some(pk) = canonical_month_key(sm.as_deref()) {
                let cost = fr
                    .try_get::<Option<f64>, _>("total_cost")
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| {
                        fr.try_get::<Option<f64>, _>("financing_interest").ok().flatten().unwrap_or(0.0)
                            + fr.try_get::<Option<f64>, _>("handling_fee").ok().flatten().unwrap_or(0.0)
                    });
                let e = fac_by_period.entry(pk).or_insert(0.0);
                *e = cms_calc::calc_round2(Some(*e + cost));
            }
        }

        let ov_rows = sqlx::query(
            "SELECT settlement_month, overdue_interest, waived FROM overdue_payables WHERE contract_id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut ov_by_period: HashMap<String, f64> = HashMap::new();
        for or in ov_rows {
            let waived: i64 = or.try_get("waived").unwrap_or(0);
            if waived != 0 {
                continue;
            }
            let sm: Option<String> = or.try_get("settlement_month").ok().flatten();
            if let Some(pk) = canonical_month_key(sm.as_deref()) {
                let oi = or.try_get::<Option<f64>, _>("overdue_interest").ok().flatten().unwrap_or(0.0);
                let e = ov_by_period.entry(pk).or_insert(0.0);
                *e = cms_calc::calc_round2(Some(*e + oi));
            }
        }

        let factoring_discount = cms_calc::calc_round2(Some(fac_by_period.get(&period).copied().unwrap_or(0.0)));
        let overdue_interest = cms_calc::calc_round2(Some(ov_by_period.get(&period).copied().unwrap_or(0.0)));

        let mut all_periods: BTreeSet<String> = BTreeSet::new();
        all_periods.extend(settle_by_period.keys().cloned());
        all_periods.extend(fac_by_period.keys().cloned());
        all_periods.extend(ov_by_period.keys().cloned());

        let mut start_settle_amount = 0.0f64;
        let mut cum_purchase_amount = 0.0f64;
        for pk in &all_periods {
            let a = settle_by_period.get(pk).copied().unwrap_or(0.0);
            start_settle_amount += a;
            if pk.as_str() <= period.as_str() {
                let c = fac_by_period.get(pk).copied().unwrap_or(0.0);
                let d = ov_by_period.get(pk).copied().unwrap_or(0.0);
                cum_purchase_amount += a - c - d;
            }
        }
        start_settle_amount = cms_calc::calc_round2(Some(start_settle_amount));
        cum_purchase_amount = cms_calc::calc_round2(Some(cum_purchase_amount));
        let month_actual_purchase =
            cms_calc::calc_round2(Some(month_settle_amount - factoring_discount - overdue_interest));

        Ok(json!({
            "monthSettleAmount": month_settle_amount,
            "monthInvoiceAmount": month_invoice_amount,
            "settleCount": settle_count,
            "yearSettleAmount": year_settle_amount,
            "cumPurchaseAmount": cum_purchase_amount,
            "startSettleAmount": start_settle_amount,
            "monthActualPurchase": month_actual_purchase,
            "factoringDiscount": factoring_discount,
            "overdueInterest": overdue_interest,
            "settlementId": settlement_id,
        }))
    }

    pub(super) async fn upsert_ledger_row(
        &self,
        contract_id: &str,
        project_id: &str,
        settle_month: &str,
    ) -> DomainResult<bool> {
        let auto = self.compute_ledger_auto_fields(contract_id, settle_month).await?;
        let now = now_ms();
        let exist: Option<String> = sqlx::query_scalar(
            "SELECT id FROM settlement_ledgers WHERE project_id = ? AND contract_id = ? AND settle_month = ? AND deleted = 0 LIMIT 1",
        )
        .bind(project_id)
        .bind(contract_id)
        .bind(settle_month)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;

        let sid = auto.get("settlementId").and_then(|v| v.as_str()).map(|s| s.to_string());
        if let Some(eid) = exist {
            sqlx::query(
                "UPDATE settlement_ledgers SET
                    settlement_id = ?, month_settle_amount = ?, month_invoice_amount = ?,
                    settle_count = ?, year_settle_amount = ?, cum_purchase_amount = ?,
                    start_settle_amount = ?, month_actual_purchase = ?, factoring_discount = ?,
                    overdue_interest = ?, version = version + 1, synced = 0, updated_at = ?
                 WHERE id = ?",
            )
            .bind(&sid)
            .bind(json_num(auto.get("monthSettleAmount")))
            .bind(json_num(auto.get("monthInvoiceAmount")))
            .bind(json_i64(auto.get("settleCount")))
            .bind(json_num(auto.get("yearSettleAmount")))
            .bind(json_num(auto.get("cumPurchaseAmount")))
            .bind(json_num(auto.get("startSettleAmount")))
            .bind(json_num(auto.get("monthActualPurchase")))
            .bind(json_num(auto.get("factoringDiscount")))
            .bind(json_num(auto.get("overdueInterest")))
            .bind(now)
            .bind(&eid)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            Ok(false)
        } else {
            let lid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO settlement_ledgers (
                    id, project_id, contract_id, settlement_id, settle_month,
                    month_settle_amount, month_invoice_amount, settle_count, year_settle_amount,
                    cum_purchase_amount, start_settle_amount, month_actual_purchase,
                    factoring_discount, overdue_interest, version, synced, deleted, created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
            )
            .bind(&lid)
            .bind(project_id)
            .bind(contract_id)
            .bind(&sid)
            .bind(settle_month)
            .bind(json_num(auto.get("monthSettleAmount")))
            .bind(json_num(auto.get("monthInvoiceAmount")))
            .bind(json_i64(auto.get("settleCount")))
            .bind(json_num(auto.get("yearSettleAmount")))
            .bind(json_num(auto.get("cumPurchaseAmount")))
            .bind(json_num(auto.get("startSettleAmount")))
            .bind(json_num(auto.get("monthActualPurchase")))
            .bind(json_num(auto.get("factoringDiscount")))
            .bind(json_num(auto.get("overdueInterest")))
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            Ok(true)
        }
    }

    pub async fn b2_sync_ledger_by_contract(&self, contract_id: &str) -> DomainResult<usize> {
        if contract_id.trim().is_empty() {
            return Ok(0);
        }
        let Some(project_id) = sqlx::query_scalar::<_, String>(
            "SELECT project_id FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        else {
            return Ok(0);
        };
        let start_day = self.b2_project_start_day(&project_id).await;
        let mut months: BTreeSet<String> = BTreeSet::new();

        let s_dates: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT settle_date FROM settlements WHERE contract_id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for sd in s_dates {
            if let Some(m) = period_key_of(start_day, sd.as_deref()) {
                months.insert(m);
            }
        }
        let l_months: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT settle_month FROM settlement_ledgers WHERE contract_id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for lm in l_months {
            if let Some(m) = lm.filter(|s| !s.is_empty()) {
                months.insert(m);
            }
        }

        // Clear settlement_id first to avoid unique index collision when settleDate changes month
        sqlx::query(
            "UPDATE settlement_ledgers SET settlement_id = NULL WHERE contract_id = ? AND settlement_id IS NOT NULL AND deleted = 0",
        )
        .bind(contract_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        for m in &months {
            self.upsert_ledger_row(contract_id, &project_id, m).await?;
        }

        // Prune purely-auto empty rows
        sqlx::query(
            "UPDATE settlement_ledgers SET deleted = 1, version = version + 1, synced = 0, updated_at = ?
             WHERE contract_id = ? AND deleted = 0 AND settlement_id IS NULL
               AND COALESCE(month_settle_amount, 0) = 0
               AND COALESCE(month_invoice_amount, 0) = 0
               AND COALESCE(factoring_discount, 0) = 0
               AND COALESCE(overdue_interest, 0) = 0
               AND COALESCE(settle_count, 0) = 0
               AND COALESCE(month_actual_purchase, 0) = 0
               AND is_on_account IS NULL AND remark IS NULL
               AND year_settle_income IS NULL AND cum_settle_income IS NULL",
        )
        .bind(now_ms())
        .bind(contract_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        Ok(months.len())
    }

    pub async fn refresh_ledger(&self, project_id: &str) -> DomainResult<Value> {
        let contract_ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM contracts WHERE project_id = ? AND deleted = 0",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let cset: HashSet<String> = contract_ids.iter().cloned().collect();
        let start_day = self.b2_project_start_day(project_id).await;
        let mut combos: BTreeSet<(String, String)> = BTreeSet::new();

        let srows = sqlx::query(
            "SELECT contract_id, settle_date FROM settlements WHERE project_id = ? AND deleted = 0 AND contract_id IS NOT NULL",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for r in srows {
            if let (Ok(Some(cid)), Ok(sd)) = (
                r.try_get::<Option<String>, _>("contract_id"),
                r.try_get::<Option<String>, _>("settle_date"),
            ) {
                if let Some(m) = period_key_of(start_day, sd.as_deref()) {
                    combos.insert((cid, m));
                }
            }
        }

        let irows = sqlx::query(
            "SELECT contract_id, settle_period, invoice_date FROM invoices WHERE project_id = ? AND deleted = 0 AND contract_id IS NOT NULL AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED'))",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for r in irows {
            if let Ok(Some(cid)) = r.try_get::<Option<String>, _>("contract_id") {
                let sp: Option<String> = r.try_get("settle_period").ok().flatten();
                let idate: Option<String> = r.try_get("invoice_date").ok().flatten();
                if let Some(m) = period_month_key(sp.as_deref()).or_else(|| period_key_of(start_day, idate.as_deref())) {
                    combos.insert((cid, m));
                }
            }
        }

        if !cset.is_empty() {
            let frows = sqlx::query(
                "SELECT contract_id, settlement_month FROM factoring_costs WHERE deleted = 0",
            )
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
            for r in frows {
                let cid: String = r.try_get("contract_id").unwrap_or_default();
                let sm: Option<String> = r.try_get("settlement_month").ok().flatten();
                if cset.contains(&cid) {
                    if let Some(m) = canonical_month_key(sm.as_deref()) {
                        combos.insert((cid, m));
                    }
                }
            }
            let orows = sqlx::query(
                "SELECT contract_id, settlement_month FROM overdue_payables WHERE deleted = 0",
            )
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
            for r in orows {
                let cid: String = r.try_get("contract_id").unwrap_or_default();
                let sm: Option<String> = r.try_get("settlement_month").ok().flatten();
                if cset.contains(&cid) {
                    if let Some(m) = canonical_month_key(sm.as_deref()) {
                        combos.insert((cid, m));
                    }
                }
            }
        }

        let mut created = 0usize;
        let mut updated = 0usize;
        for (cid, m) in combos {
            if self.upsert_ledger_row(&cid, project_id, &m).await? {
                created += 1;
            } else {
                updated += 1;
            }
        }
        Ok(json!({ "created": created, "updated": updated }))
    }

    pub async fn list_settlement_ledgers(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<SettlementLedger>, i64)> {
        let mut cq = QueryBuilder::<Sqlite>::new(
            "SELECT COUNT(*) FROM settlement_ledgers l LEFT JOIN contracts c ON c.id = l.contract_id WHERE l.deleted = 0 AND l.project_id = ",
        );
        cq.push_bind(project_id.to_string());
        push_ledger_filters(&mut cq, query);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT l.* FROM settlement_ledgers l LEFT JOIN contracts c ON c.id = l.contract_id WHERE l.deleted = 0 AND l.project_id = ",
        );
        q.push_bind(project_id.to_string());
        push_ledger_filters(&mut q, query);
        q.push(" ORDER BY l.settle_month DESC, l.created_at DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut list = rows
            .iter()
            .map(row_to_settlement_ledger)
            .collect::<DomainResult<Vec<_>>>()?;
        for l in &mut list {
            if let Some(cid) = &l.contract_id {
                if let Some(r) = sqlx::query(
                    "SELECT c.id, COALESCE(c.code, c.contract_code) AS code, c.name, sup.id AS sup_id, sup.name AS sup_name
                     FROM contracts c LEFT JOIN suppliers sup ON sup.id = c.supplier_id AND sup.deleted = 0
                     WHERE c.id = ? AND c.deleted = 0",
                )
                .bind(cid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
                {
                    let sup = r
                        .try_get::<Option<String>, _>("sup_id")
                        .ok()
                        .flatten()
                        .map(|sid| {
                            json!({
                                "id": sid,
                                "name": r.try_get::<Option<String>, _>("sup_name").ok().flatten().unwrap_or_default(),
                            })
                        });
                    l.contract = Some(json!({
                        "id": r.try_get::<String, _>("id").unwrap_or_default(),
                        "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                        "name": r.try_get::<String, _>("name").unwrap_or_default(),
                        "supplier": sup,
                    }));
                }
            }
        }
        Ok((list, total))
    }
}
