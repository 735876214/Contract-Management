use super::*;

impl LocalStore {

    // ==================== 逾期利息台账 ====================

    pub(super) async fn load_overdue_tables(
        &self,
        contract_id: &str,
    ) -> DomainResult<(Vec<OverduePayable>, Vec<OverduePayment>)> {
        let p_rows = sqlx::query(
            "SELECT * FROM overdue_payables WHERE contract_id = ? AND deleted = 0
             ORDER BY settlement_month ASC, period_seq ASC, created_at ASC, id ASC",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let payables: Vec<OverduePayable> = p_rows
            .iter()
            .map(row_to_overdue_payable)
            .collect::<DomainResult<Vec<_>>>()?;

        let pay_rows = sqlx::query(
            "SELECT * FROM overdue_payments WHERE contract_id = ? AND deleted = 0
             ORDER BY payment_date ASC, created_at ASC, id ASC",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let payments: Vec<OverduePayment> = pay_rows
            .iter()
            .map(row_to_overdue_payment)
            .collect::<DomainResult<Vec<_>>>()?;

        Ok((payables, payments))
    }

    pub(super) fn to_calc_inputs(
        payables: &[OverduePayable],
        payments: &[OverduePayment],
    ) -> (Vec<PayableCalcInput>, Vec<PaymentCalcInput>) {
        let p_in = payables
            .iter()
            .map(|r| PayableCalcInput {
                id: Some(r.id.clone()),
                settlement_month: r.settlement_month.clone(),
                period_seq: r.period_seq,
                material_amount: r.material_amount,
                payment_ratio: r.payment_ratio,
                payable_date: r.payable_date.clone(),
                waived: r.waived,
                prev_cumulative: r.prev_cumulative,
                remark: r.remark.clone(),
                is_settlement_period: r.is_settlement_period,
            })
            .collect();
        let pay_in = payments
            .iter()
            .map(|r| PaymentCalcInput {
                id: Some(r.id.clone()),
                payment_date: r.payment_date.clone(),
                payment_amount: r.payment_amount,
            })
            .collect();
        (p_in, pay_in)
    }

    pub(super) fn apply_derived_to_payable(
        row: &mut OverduePayable,
        d: Option<&PayableDerived>,
        monthly_rate: f64,
        params: &ContractFinanceParams,
    ) {
        let d = d.cloned().unwrap_or_default();
        row.monthly_rate = Some(monthly_rate);
        row.payable_amount = d.payable_amount;
        row.overdue_start_date = d.overdue_start_date;
        row.interest_amount = d.interest_amount;
        row.overdue_days = d.overdue_days;
        row.overdue_interest = d.overdue_interest;
        row.paid_amount = Some(d.paid_amount);
        row.remaining = Some(d.remaining);
        row.chunks = Some(Value::Array(
            d.chunks
                .iter()
                .map(|c| {
                    json!({
                        "paymentId": c.payment_id,
                        "paymentDate": c.payment_date,
                        "amount": c.amount,
                        "overdueDays": c.overdue_days,
                        "interest": c.interest,
                    })
                })
                .collect(),
        ));
        row.supplier_name = Some(params.supplier_name.clone());
        row.contract_code = Some(params.contract_code.clone());
        row.contract_name = Some(params.contract_name.clone());
    }

    pub(crate) async fn recalc_overdue(&self, contract_id: &str) -> DomainResult<ContractFinanceParams> {
        let params = self.contract_scope_params(contract_id, None).await?;
        let (payables, payments) = self.load_overdue_tables(contract_id).await?;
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
        let now = now_ms();
        for (i, p) in payables.iter().enumerate() {
            let d = derived.get(&i);
            sqlx::query(
                "UPDATE overdue_payables SET
                    monthly_rate = ?, payable_amount = ?, overdue_start_date = ?,
                    interest_amount = ?, overdue_days = ?, overdue_interest = ?,
                    version = version + 1, synced = 0, updated_at = ?
                 WHERE id = ?",
            )
            .bind(params.monthly_rate)
            .bind(d.and_then(|x| x.payable_amount))
            .bind(d.and_then(|x| x.overdue_start_date.clone()))
            .bind(d.and_then(|x| x.interest_amount))
            .bind(d.and_then(|x| x.overdue_days))
            .bind(d.and_then(|x| x.overdue_interest))
            .bind(now)
            .bind(&p.id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(params)
    }

    pub async fn list_overdue_payables_full(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        query: &HashMap<String, String>,
    ) -> DomainResult<(Option<Value>, Vec<OverduePayable>, i64, Value)> {
        let as_of = Local::now().date_naive();
        let month_filter = query
            .get("settlementMonth")
            .and_then(|s| canonical_month_key(Some(s)));
        let cid_opt = contract_id
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if let Some(cid) = cid_opt {
            let params = self
                .contract_scope_params(cid, Some(project_id))
                .await?;
            let (mut payables, payments) = self.load_overdue_tables(cid).await?;
            let (p_in, pay_in) = Self::to_calc_inputs(&payables, &payments);
            let (derived, _) = recalculate_payables(
                &p_in,
                &pay_in,
                params.monthly_rate,
                params.grace_days,
                as_of,
                params.interest_cap_ratio,
            );
            for (i, p) in payables.iter_mut().enumerate() {
                Self::apply_derived_to_payable(p, derived.get(&i), params.monthly_rate, &params);
            }
            let mut scoped: Vec<OverduePayable> = if let Some(ref mf) = month_filter {
                payables
                    .into_iter()
                    .filter(|r| {
                        canonical_month_key(Some(&r.settlement_month)).as_deref()
                            == Some(mf.as_str())
                    })
                    .collect()
            } else {
                payables
            };
            scoped.sort_by(|a, b| {
                let ma = canonical_month_key(Some(&a.settlement_month)).unwrap_or_default();
                let mb = canonical_month_key(Some(&b.settlement_month)).unwrap_or_default();
                compare_month_asc_empty_first(&ma, &mb)
                    .then_with(|| a.period_seq.cmp(&b.period_seq))
                    .then_with(|| {
                        a.payable_date
                            .as_deref()
                            .unwrap_or("")
                            .cmp(b.payable_date.as_deref().unwrap_or(""))
                    })
            });

            let paid_sum: f64 = round2(scoped.iter().filter_map(|r| r.paid_amount).sum());
            let sum_rows: Vec<(String, Option<f64>, bool, Option<f64>, f64)> = scoped
                .iter()
                .map(|r| {
                    (
                        r.settlement_month.clone(),
                        r.material_amount,
                        r.waived,
                        r.prev_cumulative,
                        r.overdue_interest.unwrap_or(0.0),
                    )
                })
                .collect();
            let stats =
                summarize_overdue_rows(&sum_rows, paid_sum, params.interest_cap_ratio).to_json();
            let total = scoped.len() as i64;
            let paged = slice_by_query(&scoped, query);
            return Ok((Some(params.to_json()), paged, total, stats));
        }

        // 跨合同（全项目）
        let c_rows = sqlx::query(
            "SELECT id FROM contracts WHERE project_id = ? AND deleted = 0",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut merged: Vec<OverduePayable> = Vec::new();
        let mut cap_amount_sum = 0.0;
        for cr in c_rows {
            let cid: String = cr.try_get("id").map_err(db_err)?;
            let params = self.contract_scope_params(&cid, Some(project_id)).await?;
            let (mut payables, payments) = self.load_overdue_tables(&cid).await?;
            if payables.is_empty() {
                continue;
            }
            let (p_in, pay_in) = Self::to_calc_inputs(&payables, &payments);
            let (derived, _) = recalculate_payables(
                &p_in,
                &pay_in,
                params.monthly_rate,
                params.grace_days,
                as_of,
                params.interest_cap_ratio,
            );
            for (i, p) in payables.iter_mut().enumerate() {
                Self::apply_derived_to_payable(p, derived.get(&i), params.monthly_rate, &params);
            }
            let scoped: Vec<OverduePayable> = if let Some(ref mf) = month_filter {
                payables
                    .into_iter()
                    .filter(|r| {
                        canonical_month_key(Some(&r.settlement_month)).as_deref()
                            == Some(mf.as_str())
                    })
                    .collect()
            } else {
                payables
            };
            cap_amount_sum += scoped
                .iter()
                .map(|r| r.material_amount.unwrap_or(0.0) * params.interest_cap_ratio)
                .sum::<f64>();
            merged.extend(scoped);
        }
        merged.sort_by(|a, b| {
            let ma = canonical_month_key(Some(&a.settlement_month)).unwrap_or_default();
            let mb = canonical_month_key(Some(&b.settlement_month)).unwrap_or_default();
            compare_month_asc_empty_first(&ma, &mb)
                .then_with(|| a.period_seq.cmp(&b.period_seq))
                .then_with(|| {
                    a.payable_date
                        .as_deref()
                        .unwrap_or("")
                        .cmp(b.payable_date.as_deref().unwrap_or(""))
                })
                .then_with(|| a.contract_id.cmp(&b.contract_id))
        });

        let paid_sum: f64 = round2(merged.iter().filter_map(|r| r.paid_amount).sum());
        let sum_rows: Vec<(String, Option<f64>, bool, Option<f64>, f64)> = merged
            .iter()
            .map(|r| {
                (
                    r.settlement_month.clone(),
                    r.material_amount,
                    r.waived,
                    r.prev_cumulative,
                    r.overdue_interest.unwrap_or(0.0),
                )
            })
            .collect();
        let total_mat: f64 = merged.iter().filter_map(|r| r.material_amount).sum();
        let weighted_ratio = if total_mat != 0.0 {
            cap_amount_sum / total_mat
        } else {
            0.0
        };
        let stats = summarize_overdue_rows(&sum_rows, paid_sum, weighted_ratio).to_json();
        let total = merged.len() as i64;
        let paged = slice_by_query(&merged, query);
        Ok((None, paged, total, stats))
    }

    pub async fn export_overdue_xlsx(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        query: &HashMap<String, String>,
    ) -> DomainResult<(Vec<u8>, String)> {
        let cid = contract_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DomainError::BadRequest("导出逾期利息计算表需要先选择合同".into()))?;
        let (contract_opt, list, _, stats) = self
            .list_overdue_payables_full(project_id, Some(cid), query)
            .await?;
        let contract = contract_opt.ok_or_else(|| DomainError::NotFound("合同不存在".into()))?;
        let contract_code = contract
            .get("contractCode")
            .and_then(Value::as_str)
            .unwrap_or("");
        let fmt_m = |v: Option<f64>| v.map(|n| format!("{:.2}", n)).unwrap_or_default();

        let headers = [
            "结算月份",
            "期次",
            "材料款金额",
            "付款比例",
            "应付款金额",
            "应付款日期",
            "逾期起始日期",
            "已付金额",
            "未付余额",
            "计息金额",
            "逾期天数",
            "延期月利率",
            "逾期利息（含税）",
            "备注",
        ];
        let mut rows: Vec<Vec<String>> = list
            .iter()
            .map(|r| {
                vec![
                    r.settlement_month.clone(),
                    r.period_seq.to_string(),
                    fmt_m(r.material_amount),
                    r.payment_ratio
                        .map(|p| format!("{}%", round2(p * 100.0)))
                        .unwrap_or_default(),
                    fmt_m(r.payable_amount),
                    day_key_opt(r.payable_date.as_deref()),
                    day_key_opt(r.overdue_start_date.as_deref()),
                    fmt_m(r.paid_amount),
                    fmt_m(r.remaining),
                    fmt_m(r.interest_amount),
                    if r.waived {
                        "减免".into()
                    } else {
                        r.overdue_days.map(|d| d.to_string()).unwrap_or_default()
                    },
                    r.monthly_rate.map(|v| v.to_string()).unwrap_or_default(),
                    if r.waived {
                        "0.00".into()
                    } else {
                        fmt_m(r.overdue_interest)
                    },
                    r.remark.clone().unwrap_or_default(),
                ]
            })
            .collect();
        rows.push(vec![
            "合计".into(),
            String::new(),
            fmt_m(stats.get("totalMaterial").and_then(Value::as_f64)),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            fmt_m(stats.get("totalPayment").and_then(Value::as_f64)),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            fmt_m(stats.get("currentCumulative").and_then(Value::as_f64)),
            String::new(),
        ]);

        let bytes = ooxml::write_xlsx("逾期利息计算表", &headers, &rows)
            .map_err(|e| DomainError::Internal(format!("生成逾期利息导出失败: {}", e)))?;
        Ok((bytes, format!("逾期利息计算表-{}.xlsx", contract_code)))
    }

    pub async fn preview_overdue(&self, project_id: &str, data: &Value) -> DomainResult<Value> {
        let contract_id = opt_str(data, "contractId")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DomainError::BadRequest("缺少合同ID".into()))?;
        let params = self
            .contract_scope_params(&contract_id, Some(project_id))
            .await?;
        let drafts = data
            .get("drafts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if drafts.is_empty() {
            return Ok(json!({ "contract": params.to_json(), "rows": [] }));
        }

        let (saved, payments) = self.load_overdue_tables(&contract_id).await?;
        let (saved_in, pay_in) = Self::to_calc_inputs(&saved, &payments);
        let draft_ids: HashSet<String> = drafts
            .iter()
            .filter_map(|d| opt_str(d, "id").filter(|s| !s.is_empty()))
            .collect();

        let mut merged: Vec<PayableCalcInput> = saved_in
            .into_iter()
            .filter(|p| {
                p.id.as_deref()
                    .map(|id| !draft_ids.contains(id))
                    .unwrap_or(true)
            })
            .collect();
        let offset = merged.len();
        let mut draft_mats: Vec<Option<f64>> = Vec::with_capacity(drafts.len());
        let mut draft_ratios: Vec<f64> = Vec::with_capacity(drafts.len());
        let mut draft_seqs: Vec<i64> = Vec::with_capacity(drafts.len());

        for (i, d) in drafts.iter().enumerate() {
            let mat = strict_finite_num(d.get("materialAmount"), "材料款金额")?;
            let ratio = lenient_num(d.get("paymentRatio")).unwrap_or(1.0);
            let seq = lenient_num(d.get("periodSeq"))
                .map(|v| v as i64)
                .filter(|&v| v > 0)
                .unwrap_or((i + 1) as i64);
            let p_date = normalize_date_str(d.get("payableDate"))?;
            let waived = d.get("waived").and_then(Value::as_bool).unwrap_or(false);
            draft_mats.push(mat);
            draft_ratios.push(ratio);
            draft_seqs.push(seq);
            merged.push(PayableCalcInput {
                id: opt_str(d, "id").filter(|s| !s.is_empty()),
                settlement_month: opt_str(d, "settlementMonth").unwrap_or_default(),
                period_seq: seq,
                material_amount: mat,
                payment_ratio: Some(ratio),
                payable_date: p_date,
                waived,
                prev_cumulative: lenient_num(d.get("prevCumulative")),
                remark: opt_str(d, "remark"),
                is_settlement_period: true,
            });
        }

        let as_of = Local::now().date_naive();
        let (derived, _) = recalculate_payables(
            &merged,
            &pay_in,
            params.monthly_rate,
            params.grace_days,
            as_of,
            params.interest_cap_ratio,
        );

        let rows_json: Vec<Value> = (0..drafts.len())
            .map(|i| {
                let r = derived.get(&(offset + i)).cloned().unwrap_or_default();
                json!({
                    "periodSeq": draft_seqs[i],
                    "materialAmount": draft_mats[i],
                    "paymentRatio": draft_ratios[i],
                    "payableAmount": r.payable_amount,
                    "overdueStartDate": r.overdue_start_date,
                    "interestAmount": r.interest_amount,
                    "overdueDays": r.overdue_days,
                    "overdueInterest": r.overdue_interest,
                    "paidAmount": r.paid_amount,
                    "remaining": r.remaining,
                })
            })
            .collect();

        let total_paid_vals: Vec<f64> = derived.values().map(|d| d.paid_amount).collect();
        let total_paid = cms_calc::calc_sum_rounded(&total_paid_vals, 2);
        let summary_rows: Vec<(String, Option<f64>, bool, Option<f64>, f64)> = merged
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let intr = if m.waived {
                    0.0
                } else {
                    derived
                        .get(&i)
                        .and_then(|d| d.overdue_interest)
                        .unwrap_or(0.0)
                };
                (
                    m.settlement_month.clone(),
                    m.material_amount,
                    m.waived,
                    m.prev_cumulative,
                    intr,
                )
            })
            .collect();
        let stats =
            summarize_overdue_rows(&summary_rows, total_paid, params.interest_cap_ratio).to_json();

        Ok(json!({
            "contract": params.to_json(),
            "rows": rows_json,
            "stats": stats,
        }))
    }

    pub async fn generate_overdue_rows(
        &self,
        project_id: &str,
        data: &Value,
    ) -> DomainResult<Vec<OverduePayable>> {
        let contract_id = opt_str(data, "contractId")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DomainError::BadRequest("缺少合同ID".into()))?;
        let settlement_month = opt_str(data, "settlementMonth").unwrap_or_default();
        let params = self
            .contract_scope_params(&contract_id, Some(project_id))
            .await?;
        let tranches = mode_tranches(Some(&params.payment_mode)).ok_or_else(|| {
            DomainError::BadRequest("自定义付款模式请手动录入应付款项".into())
        })?;
        let tranche_json: Vec<Value> = tranches
            .into_iter()
            .map(|t| {
                let pd = payable_date_of(&settlement_month, t.plus_months, t.day)
                    .map(fmt_naive_rfc3339);
                json!({ "ratio": t.ratio, "payableDate": pd })
            })
            .collect();
        let payload = json!({
            "contractId": contract_id,
            "settlementMonth": settlement_month,
            "materialAmount": data.get("materialAmount"),
            "tranches": tranche_json,
        });
        self.create_overdue(project_id, &payload).await
    }

    pub async fn create_overdue(
        &self,
        project_id: &str,
        data: &Value,
    ) -> DomainResult<Vec<OverduePayable>> {
        let contract_id = opt_str(data, "contractId")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DomainError::BadRequest("缺少合同ID".into()))?;
        self.contract_scope_params(&contract_id, Some(project_id))
            .await?;
        let sm_raw = opt_str(data, "settlementMonth")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DomainError::BadRequest("结算月份不能为空".into()))?;
        let settlement_month = assert_year_month(&sm_raw, "结算月份")?;
        let material = strict_finite_num(data.get("materialAmount"), "材料款金额")?;
        let material = match material {
            Some(v) if v > 0.0 => v,
            _ => return Err(DomainError::BadRequest("材料款金额必须为正数".into())),
        };
        let waived = data.get("waived").and_then(Value::as_bool).unwrap_or(false);
        let prev_cumulative = strict_finite_num(data.get("prevCumulative"), "期初开累")?;
        let remark = opt_str(data, "remark").filter(|s| !s.is_empty());

        let raw_tranches: Vec<Value> = match data.get("tranches").and_then(Value::as_array) {
            Some(arr) if !arr.is_empty() => arr.clone(),
            _ => vec![json!({ "ratio": data.get("paymentRatio") })],
        };
        let mut tranches: Vec<(f64, Option<String>)> = Vec::with_capacity(raw_tranches.len());
        for (i, t) in raw_tranches.iter().enumerate() {
            let ratio = match strict_finite_num(t.get("ratio"), &format!("第 {} 期付款比例", i + 1))? {
                Some(r) if r > 0.0 && r <= 1.0 => r,
                Some(r) if r > 1.0 => {
                    return Err(DomainError::BadRequest(format!(
                        "第 {} 期付款比例不能超过 100%",
                        i + 1
                    )))
                }
                None => 1.0,
                _ => {
                    return Err(DomainError::BadRequest(format!(
                        "第 {} 期付款比例必须是大于 0 的数字",
                        i + 1
                    )))
                }
            };
            let pdate = normalize_date_strict(
                t.get("payableDate"),
                &format!("第 {} 期应付款日期", i + 1),
            )?;
            tranches.push((ratio, pdate));
        }

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let max_seq: Option<i64> = sqlx::query_scalar(
            "SELECT MAX(period_seq) FROM overdue_payables WHERE contract_id = ? AND settlement_month = ? AND deleted = 0",
        )
        .bind(&contract_id)
        .bind(&settlement_month)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .flatten();
        let mut seq = max_seq.unwrap_or(0);
        let now = now_ms();
        let mut created_ids: Vec<String> = Vec::with_capacity(tranches.len());

        for (ratio, pdate) in tranches {
            seq += 1;
            let id = Uuid::new_v4().simple().to_string();
            let split_mat = round2(material * ratio);
            sqlx::query(
                "INSERT INTO overdue_payables (
                    id, contract_id, settlement_month, period_seq, material_amount, payment_ratio,
                    payable_date, waived, prev_cumulative, remark, is_settlement_period,
                    version, synced, deleted, created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, 0, 0, 0, ?, ?)",
            )
            .bind(&id)
            .bind(&contract_id)
            .bind(&settlement_month)
            .bind(seq)
            .bind(split_mat)
            .bind(ratio)
            .bind(&pdate)
            .bind(if waived { 1i64 } else { 0i64 })
            .bind(prev_cumulative)
            .bind(&remark)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            created_ids.push(id);
        }
        tx.commit().await.map_err(db_err)?;

        self.recalc_overdue(&contract_id).await?;
        self.sync_ledger_by_contract(&contract_id).await?;

        let mut out = Vec::with_capacity(created_ids.len());
        for id in created_ids {
            let r = sqlx::query("SELECT * FROM overdue_payables WHERE id = ?")
                .bind(&id)
                .fetch_one(&self.pool)
                .await
                .map_err(db_err)?;
            out.push(row_to_overdue_payable(&r)?);
        }
        Ok(out)
    }

    pub async fn update_overdue(
        &self,
        project_id: &str,
        id: &str,
        data: &Value,
    ) -> DomainResult<OverduePayable> {
        let row = sqlx::query("SELECT * FROM overdue_payables WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("应付款项不存在".into()))?;
        let old = row_to_overdue_payable(&row)?;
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

        let settlement_month = if data.get("settlementMonth").is_some() {
            let m = opt_str(data, "settlementMonth").unwrap_or_default();
            assert_year_month(&m, "结算月份")?
        } else {
            old.settlement_month.clone()
        };
        let material_amount = if data.get("materialAmount").is_some() {
            strict_finite_num(data.get("materialAmount"), "materialAmount")?
        } else {
            old.material_amount
        };
        let payment_ratio = if data.get("paymentRatio").is_some() {
            let r = strict_finite_num(data.get("paymentRatio"), "paymentRatio")?;
            if let Some(rv) = r {
                if rv <= 0.0 || rv > 1.0 {
                    return Err(DomainError::BadRequest(
                        "付款比例必须在 0-100% 之间".into(),
                    ));
                }
            }
            r
        } else {
            old.payment_ratio
        };
        let prev_cumulative = if data.get("prevCumulative").is_some() {
            strict_finite_num(data.get("prevCumulative"), "prevCumulative")?
        } else {
            old.prev_cumulative
        };
        let payable_date = if data.get("payableDate").is_some() {
            normalize_date_strict(data.get("payableDate"), "应付款日期")?
        } else {
            old.payable_date.clone()
        };
        let waived = data
            .get("waived")
            .and_then(Value::as_bool)
            .unwrap_or(old.waived);
        let is_sp = data
            .get("isSettlementPeriod")
            .and_then(Value::as_bool)
            .unwrap_or(old.is_settlement_period);
        let period_seq = data
            .get("periodSeq")
            .and_then(Value::as_i64)
            .unwrap_or(old.period_seq);
        let remark = if data.get("remark").is_some() {
            opt_str(data, "remark").filter(|s| !s.is_empty())
        } else {
            old.remark.clone()
        };

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE overdue_payables SET
                settlement_month = ?, period_seq = ?, material_amount = ?, payment_ratio = ?,
                payable_date = ?, waived = ?, prev_cumulative = ?, remark = ?, is_settlement_period = ?,
                version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND version = ? AND deleted = 0",
        )
        .bind(&settlement_month)
        .bind(period_seq)
        .bind(material_amount)
        .bind(payment_ratio)
        .bind(&payable_date)
        .bind(if waived { 1i64 } else { 0i64 })
        .bind(prev_cumulative)
        .bind(&remark)
        .bind(if is_sp { 1i64 } else { 0i64 })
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

        let updated = sqlx::query("SELECT * FROM overdue_payables WHERE id = ?")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        row_to_overdue_payable(&updated)
    }

    pub async fn delete_overdue(&self, project_id: &str, id: &str) -> DomainResult<bool> {
        let row = sqlx::query("SELECT * FROM overdue_payables WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("应付款项不存在".into()))?;
        let old = row_to_overdue_payable(&row)?;
        self.contract_scope_params(&old.contract_id, Some(project_id))
            .await?;

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE overdue_payables SET deleted = 1, version = version + 1, synced = 0, updated_at = ?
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
