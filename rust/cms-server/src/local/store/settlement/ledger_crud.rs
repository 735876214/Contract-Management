use super::*;

impl LocalStore {

    pub async fn get_settlement_ledger(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Option<SettlementLedger>> {
        let row = sqlx::query("SELECT * FROM settlement_ledgers WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let l = row_to_settlement_ledger(&r)?;
        if let Some(pid) = project_id {
            if l.project_id != pid {
                return Ok(None);
            }
        }
        Ok(Some(l))
    }

    pub(super) fn assert_ledger_writable(data: &Value) -> DomainResult<()> {
        let bad: Vec<&str> = READONLY_LEDGER_FIELDS
            .iter()
            .copied()
            .filter(|f| data.get(*f).is_some())
            .collect();
        if !bad.is_empty() {
            return Err(DomainError::BadRequest(format!(
                "结算台账的「{}」是只读派生列，不可手工写入",
                bad.join("、")
            )));
        }
        Ok(())
    }

    pub async fn create_settlement_ledger(
        &self,
        data: &Value,
        project_id: &str,
        from_import: bool,
    ) -> DomainResult<SettlementLedger> {
        let contract_id = opt_str(data, "contractId").filter(|s| !s.is_empty());
        self.assert_contract_writable(contract_id.as_deref(), "新增结算台账")
            .await?;
        if !from_import {
            Self::assert_ledger_writable(data)?;
        }
        let settle_month = opt_str(data, "settleMonth").filter(|s| !s.is_empty());
        assert_year_month(settle_month.as_deref(), "结算月份")?;
        if let Some(ref cid) = contract_id {
            let exists: Option<String> = sqlx::query_scalar(
                "SELECT id FROM contracts WHERE id = ? AND project_id = ? AND deleted = 0",
            )
            .bind(cid)
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if exists.is_none() {
                return Err(DomainError::BadRequest("合同不存在或不属于当前项目".into()));
            }
        }

        if let (Some(ref cid), Some(ref sm)) = (&contract_id, &settle_month) {
            let dup: Option<String> = sqlx::query_scalar(
                "SELECT id FROM settlement_ledgers WHERE project_id = ? AND contract_id = ? AND settle_month = ? AND deleted = 0 LIMIT 1",
            )
            .bind(project_id)
            .bind(cid)
            .bind(sm)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if dup.is_some() {
                return Err(DomainError::BadRequest(format!(
                    "该合同 {} 的结算台账已存在，请勿重复新增",
                    sm
                )));
            }
        }

        let auto = match (&contract_id, &settle_month) {
            (Some(cid), Some(sm)) => Some(self.compute_ledger_auto_fields(cid, sm).await?),
            _ => None,
        };
        let pick_auto_num = |key: &str, force_auto: bool| -> Option<f64> {
            let manual = json_num(data.get(key));
            let a = auto.as_ref().and_then(|v| json_num(v.get(key)));
            if force_auto { a.or(manual) } else { manual.or(a) }
        };

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO settlement_ledgers (
                id, project_id, contract_id, settlement_id, settle_month,
                month_settle_amount, month_invoice_amount, settle_count, year_settle_amount,
                cum_purchase_amount, start_settle_amount, month_actual_purchase,
                factoring_discount, overdue_interest, year_settle_income, cum_settle_income,
                is_on_account, remark, version, synced, deleted, created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(project_id)
        .bind(&contract_id)
        .bind(auto.as_ref().and_then(|v| v.get("settlementId").and_then(|x| x.as_str())).map(|s| s.to_string()))
        .bind(&settle_month)
        .bind(pick_auto_num("monthSettleAmount", true))
        .bind(pick_auto_num("monthInvoiceAmount", false))
        .bind(auto.as_ref().and_then(|v| json_i64(v.get("settleCount"))).or_else(|| json_i64(data.get("settleCount"))))
        .bind(pick_auto_num("yearSettleAmount", true))
        .bind(pick_auto_num("cumPurchaseAmount", true))
        .bind(pick_auto_num("startSettleAmount", true))
        .bind(pick_auto_num("monthActualPurchase", true))
        .bind(pick_auto_num("factoringDiscount", false))
        .bind(pick_auto_num("overdueInterest", false))
        .bind(json_num(data.get("yearSettleIncome")))
        .bind(json_num(data.get("cumSettleIncome")))
        .bind(opt_str(data, "isOnAccount"))
        .bind(opt_str(data, "remark"))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_settlement_ledger(&id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("创建结算台账后读取失败".into()))
    }

    pub async fn update_settlement_ledger(
        &self,
        id: &str,
        data: &Value,
        project_id: &str,
        strict_version: bool,
    ) -> DomainResult<SettlementLedger> {
        let Some(old) = self.get_settlement_ledger(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算台账记录不存在".into()));
        };
        if let Some(v) = data.get("version") {
            let provided = v.as_i64().ok_or_else(|| {
                DomainError::Conflict("缺少或非法的 version 字段（乐观锁），请刷新后重试".into())
            })?;
            if provided != old.version {
                return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
            }
        } else if strict_version {
            return Err(DomainError::Conflict("缺少 version 字段（乐观锁），请刷新后重试".into()));
        }

        self.assert_contract_writable(old.contract_id.as_deref(), "修改结算台账")
            .await?;
        if old.settlement_id.is_some()
            && (data.get("contractId").is_some() || data.get("settleMonth").is_some())
        {
            let ch_c = data.get("contractId").is_some()
                && opt_str(data, "contractId") != old.contract_id;
            let ch_m = data.get("settleMonth").is_some()
                && opt_str(data, "settleMonth") != old.settle_month;
            if ch_c || ch_m {
                return Err(DomainError::BadRequest(
                    "该台账行由结算单自动维护（台账行与结算单 1:1），不能改合同或结算月份".into(),
                ));
            }
        }
        Self::assert_ledger_writable(data)?;

        let new_month = if data.get("settleMonth").is_some() {
            let sm = opt_str(data, "settleMonth").filter(|s| !s.is_empty());
            assert_year_month(sm.as_deref(), "结算月份")?;
            sm
        } else {
            old.settle_month.clone()
        };
        let new_contract = if data.get("contractId").is_some() {
            let nc = opt_str(data, "contractId").filter(|s| !s.is_empty());
            if let Some(ref cid) = nc {
                let exists: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM contracts WHERE id = ? AND project_id = ? AND deleted = 0",
                )
                .bind(cid)
                .bind(project_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                if exists.is_none() {
                    return Err(DomainError::BadRequest("关联合同不存在或不属于当前项目".into()));
                }
                self.assert_contract_writable(Some(cid.as_str()), "修改结算台账")
                    .await?;
            }
            nc
        } else {
            old.contract_id.clone()
        };
        if new_contract != old.contract_id || new_month != old.settle_month {
            if let (Some(ref cid), Some(ref sm)) = (&new_contract, &new_month) {
                let dup: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM settlement_ledgers WHERE project_id = ? AND contract_id = ? AND settle_month = ? AND id <> ? AND deleted = 0 LIMIT 1",
                )
                .bind(project_id)
                .bind(cid)
                .bind(sm)
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                if dup.is_some() {
                    return Err(DomainError::Conflict(format!("该合同在 {} 已存在结算台账记录", sm)));
                }
            }
        }

        let res = sqlx::query(
            "UPDATE settlement_ledgers SET contract_id = ?, settle_month = ?, year_settle_income = ?, cum_settle_income = ?, is_on_account = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ?",
        )
        .bind(&new_contract)
        .bind(&new_month)
        .bind(if data.get("yearSettleIncome").is_some() { json_num(data.get("yearSettleIncome")) } else { old.year_settle_income })
        .bind(if data.get("cumSettleIncome").is_some() { json_num(data.get("cumSettleIncome")) } else { old.cum_settle_income })
        .bind(if data.get("isOnAccount").is_some() { opt_str(data, "isOnAccount") } else { old.is_on_account })
        .bind(if data.get("remark").is_some() { opt_str(data, "remark") } else { old.remark })
        .bind(now_ms())
        .bind(id)
        .bind(old.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }
        if old.settlement_id.is_none() && (new_contract != old.contract_id || new_month != old.settle_month) {
            if let Some(ref cid) = new_contract {
                let _ = self.b2_sync_ledger_by_contract(cid).await;
            }
            if old.contract_id.is_some() && old.contract_id != new_contract {
                if let Some(ref ocid) = old.contract_id {
                    let _ = self.b2_sync_ledger_by_contract(ocid).await;
                }
            }
        }
        self.get_settlement_ledger(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("更新结算台账后读取失败".into()))
    }

    pub async fn remove_settlement_ledger(&self, id: &str, project_id: &str) -> DomainResult<bool> {
        let Some(row) = self.get_settlement_ledger(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算台账记录不存在".into()));
        };
        self.assert_contract_writable(row.contract_id.as_deref(), "删除结算台账")
            .await?;
        if row.settlement_id.is_some() {
            return Err(DomainError::BadRequest(
                "该台账行对应的结算单仍在（台账行与结算单 1:1），不能直接删除".into(),
            ));
        }
        let res = sqlx::query(
            "UPDATE settlement_ledgers SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now_ms())
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn export_settlement_ledger_xlsx(&self, project_id: &str) -> DomainResult<Vec<u8>> {
        let (list, _) = self
            .list_settlement_ledgers(project_id, &HashMap::new(), 1, 5000)
            .await?;
        let headers = [
            "合同编号",
            "合同名称",
            "结算月份",
            "本月结算额",
            "本月开票额",
            "结算次数",
            "本年结算额",
            "截止当月开累采购额",
            "开工结算额",
            "当月实际采购额",
            "保理贴息",
            "逾期利息",
            "本年结算对应收入（含税）",
            "开累结算对应收入（含税）",
            "是否挂账",
            "备注",
        ];
        let opt_f = |v: Option<f64>| v.map(|n| format!("{:.2}", n)).unwrap_or_default();
        let rows: Vec<Vec<String>> = list
            .iter()
            .map(|r| {
                let c_code = r
                    .contract
                    .as_ref()
                    .and_then(|c| c.get("code"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let c_name = r
                    .contract
                    .as_ref()
                    .and_then(|c| c.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                vec![
                    c_code,
                    c_name,
                    r.settle_month.clone().unwrap_or_default(),
                    opt_f(r.month_settle_amount),
                    opt_f(r.month_invoice_amount),
                    r.settle_count.map(|v| v.to_string()).unwrap_or_default(),
                    opt_f(r.year_settle_amount),
                    opt_f(r.cum_purchase_amount),
                    opt_f(r.start_settle_amount),
                    opt_f(r.month_actual_purchase),
                    opt_f(r.factoring_discount),
                    opt_f(r.overdue_interest),
                    opt_f(r.year_settle_income),
                    opt_f(r.cum_settle_income),
                    r.is_on_account.clone().unwrap_or_default(),
                    r.remark.clone().unwrap_or_default(),
                ]
            })
            .collect();
        ooxml::write_xlsx("结算台账", &headers, &rows).map_err(DomainError::Internal)
    }

    pub async fn ledger_template_xlsx(&self) -> DomainResult<(Vec<u8>, String)> {
        let bytes = ooxml::write_xlsx(
            "数据",
            &[
                "合同编号",
                "结算月份",
                "本月开票额",
                "本年结算收入",
                "开累结算收入",
                "是否挂账",
                "备注",
            ],
            &[vec![
                "HT-2026-0001".into(),
                "2026-08".into(),
                "100000".into(),
                "800000".into(),
                "900000".into(),
                "否".into(),
                "示例行：导入时自动忽略".into(),
            ]],
        )
        .map_err(DomainError::Internal)?;
        Ok((bytes, "结算台账导入模板.xlsx".into()))
    }

    pub async fn import_ledger(
        &self,
        bytes: &[u8],
        file_name: &str,
        project_id: &str,
        validate_only: bool,
        mode: Option<&str>,
    ) -> DomainResult<Value> {
        let rows = ooxml::read_xlsx_or_csv(bytes, file_name).map_err(DomainError::BadRequest)?;
        if rows.len() <= 1 {
            return Ok(json!({ "total": 0, "created": 0, "updated": 0, "errors": [], "valid": true }));
        }
        let upsert = mode.map(|s| s.eq_ignore_ascii_case("upsert")).unwrap_or(false);
        let headers = &rows[0];
        let col_idx = |names: &[&str]| {
            names
                .iter()
                .find_map(|n| headers.iter().position(|h| h.trim() == *n))
        };
        let idx_code = col_idx(&["合同编号"]);
        let idx_month = col_idx(&["结算月份"]);
        let idx_inv = col_idx(&["本月开票额"]);
        let idx_yi = col_idx(&["本年结算收入", "本年结算对应收入（含税）"]);
        let idx_ci = col_idx(&["开累结算收入", "开累结算对应收入（含税）"]);
        let idx_acc = col_idx(&["是否挂账"]);
        let idx_remark = col_idx(&["备注"]);

        let mut seen = HashSet::new();
        let mut errors = Vec::new();
        let mut plans = Vec::new();
        let mut total = 0usize;

        for (ri, r) in rows.iter().enumerate().skip(1) {
            if ri == 1
                && idx_remark
                    .and_then(|i| r.get(i))
                    .map(|s| s.contains("示例行"))
                    .unwrap_or(false)
            {
                continue;
            }
            if r.first().map(|s| s.trim()) == Some("汇总") {
                continue;
            }
            total += 1;
            let row_no = ri + 1;
            let cell = |idx: Option<usize>| -> String {
                idx.and_then(|i| r.get(i))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default()
            };
            let code = cell(idx_code);
            if code.is_empty() {
                errors.push(json!({ "row": row_no, "field": "合同编号", "message": "合同编号为必填项" }));
                continue;
            }
            let cid: Option<String> = sqlx::query_scalar(
                "SELECT id FROM contracts WHERE project_id = ? AND COALESCE(code, contract_code) = ? AND deleted = 0 LIMIT 1",
            )
            .bind(project_id)
            .bind(&code)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            let Some(cid) = cid else {
                errors.push(json!({ "row": row_no, "field": "合同编号", "message": format!("合同台账中不存在合同编号「{}」", code) }));
                continue;
            };
            if let Err(e) = self.assert_contract_writable(Some(&cid), "导入结算台账").await {
                errors.push(json!({ "row": row_no, "field": "合同编号", "message": e.to_string() }));
                continue;
            }
            let month = cell(idx_month);
            if assert_year_month(Some(&month), "结算月份").is_err() || month.is_empty() {
                errors.push(json!({ "row": row_no, "field": "结算月份", "message": "结算月份格式应为 YYYY-MM" }));
                continue;
            }
            let key = format!("{}|{}", cid, month);
            if !seen.insert(key) {
                errors.push(json!({ "row": row_no, "field": "结算月份", "message": format!("批内重复：{} {}", code, month) }));
                continue;
            }
            let dup: Option<String> = sqlx::query_scalar(
                "SELECT id FROM settlement_ledgers WHERE project_id = ? AND contract_id = ? AND settle_month = ? AND deleted = 0 LIMIT 1",
            )
            .bind(project_id)
            .bind(&cid)
            .bind(&month)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if dup.is_some() && !upsert {
                errors.push(json!({ "row": row_no, "field": "结算月份", "message": format!("该合同 {} 的结算台账已存在", month) }));
                continue;
            }
            let acc_s = cell(idx_acc);
            let remark_s = cell(idx_remark);
            let opt_val = |s: String| if s.is_empty() { Value::Null } else { Value::String(s) };
            plans.push((
                dup,
                json!({
                    "contractId": cid,
                    "settleMonth": month,
                    "monthInvoiceAmount": cms_calc::calc_num(&cell(idx_inv)),
                    "yearSettleIncome": cms_calc::calc_num(&cell(idx_yi)),
                    "cumSettleIncome": cms_calc::calc_num(&cell(idx_ci)),
                    "isOnAccount": opt_val(acc_s),
                    "remark": opt_val(remark_s),
                }),
            ));
        }

        if validate_only {
            let new_cnt = plans.iter().filter(|(d, _)| d.is_none()).count();
            let upd_cnt = plans.iter().filter(|(d, _)| d.is_some()).count();
            return Ok(json!({
                "total": total,
                "created": if errors.is_empty() { new_cnt } else { 0 },
                "updated": if errors.is_empty() { upd_cnt } else { 0 },
                "errors": errors,
                "valid": errors.is_empty(),
            }));
        }
        if !errors.is_empty() {
            return Err(DomainError::BadRequest(
                errors
                    .iter()
                    .filter_map(|e| e.get("message").and_then(|v| v.as_str()))
                    .collect::<Vec<_>>()
                    .join("；"),
            ));
        }
        let mut created = 0usize;
        let mut updated = 0usize;
        for (existing_id, payload) in &plans {
            if let Some(eid) = existing_id {
                self.assert_contract_writable(opt_str(payload, "contractId").as_deref(), "导入结算台账")
                    .await?;
                sqlx::query(
                    "UPDATE settlement_ledgers SET month_invoice_amount = COALESCE(?, month_invoice_amount), year_settle_income = ?, cum_settle_income = ?, is_on_account = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(json_num(payload.get("monthInvoiceAmount")))
                .bind(json_num(payload.get("yearSettleIncome")))
                .bind(json_num(payload.get("cumSettleIncome")))
                .bind(opt_str(payload, "isOnAccount"))
                .bind(opt_str(payload, "remark"))
                .bind(now_ms())
                .bind(eid)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
                updated += 1;
            } else {
                self.create_settlement_ledger(payload, project_id, true).await?;
                created += 1;
            }
        }
        Ok(json!({
            "created": created,
            "updated": updated,
            "errors": [],
        }))
    }

    pub async fn export_compliance_sheet_xlsx(
        &self,
        contract_id: &str,
        project_id: &str,
        year: Option<i64>,
        month: Option<i64>,
    ) -> DomainResult<Vec<u8>> {
        let Some(c) = self.get_contract_detail(contract_id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        let proj_name = c
            .project
            .as_ref()
            .and_then(|p| p.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let sup_name = c
            .supplier
            .as_ref()
            .and_then(|s| s.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let chain_amount = self.contract_chain_amount(contract_id).await?;
        let chain_settled = self.b2_chain_settled_total(contract_id, None).await?;
        let ratio_pct = chain_amount
            .filter(|a| *a > 0.0)
            .map(|a| cms_calc::calc_round2(Some((chain_settled / a) * 100.0)));
        let ratio_text = match ratio_pct {
            None => "结算额占合同额比例（未超100% □ 100%-110% □ 110%-130% □ 130%以上 □）实际比例：合同金额未填".to_string(),
            Some(p) => {
                let mark = |cond: bool| if cond { "☑" } else { "□" };
                format!(
                    "结算额占合同额比例（未超100% {} 100%-110% {} 110%-130% {} 130%以上 {}）实际比例：{:.2}%（已结算 ¥{:.2} ÷ 合同当前金额 ¥{:.2}）",
                    mark(p <= 100.0),
                    mark(p > 100.0 && p <= 110.0),
                    mark(p > 110.0 && p <= 130.0),
                    mark(p > 130.0),
                    p,
                    chain_settled,
                    chain_amount.unwrap_or(0.0),
                )
            }
        };

        let ym = format!(
            "{} 年 {} 月",
            year.map(|y| y.to_string()).unwrap_or_else(|| "____".into()),
            month.map(|m| m.to_string()).unwrap_or_else(|| "__".into()),
        );
        let rows = vec![
            vec!["项目名称".into(), proj_name, "".into(), "".into()],
            vec!["分供方名称".into(), sup_name, "".into(), "".into()],
            vec!["合同名称".into(), c.name.clone(), "".into(), "".into()],
            vec!["年度 / 月份".into(), ym, "".into(), "".into()],
            vec!["检查分组".into(), "检查项".into(), "检查结果".into(), "备注说明".into()],
            vec!["进场依据".into(), "开始招标时间 / 首次进场时间 / 定标时间 / 合同签订时间".into(), "".into(), "".into()],
            vec!["结算增项情况".into(), "结算清单未超合同清单（是 □ 否 □）".into(), "".into(), "".into()],
            vec!["结算增量情况".into(), ratio_text, "".into(), "".into()],
            vec!["签字盖章合规性".into(), "供应商签字与公章合规（是 □ 否 □）".into(), "".into(), "".into()],
            vec!["对账周期".into(), "按对账周期结算（是 □ 否 □）".into(), "".into(), "".into()],
            vec!["结算支撑材料".into(), "结算依据充足准确（是 □ 否 □）".into(), "".into(), "".into()],
        ];
        ooxml::write_xlsx(
            "合规性检查表",
            &["〖中国建筑〗月度结算单合规性检查表", "", "", ""],
            &rows,
        )
        .map_err(DomainError::Internal)
    }
}
