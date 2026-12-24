use super::*;

// ---------- 事实采集与计算 ----------

#[derive(Debug, Clone, Default)]
pub struct TotalsAccum {
    pub project_count: usize,
    pub contract_count: usize,
    pub signed_yuan: f64,
    pub settled_yuan: f64,
    pub paid_yuan: f64,
    pub invoiced_yuan: f64,
    pub unpaid_yuan: f64,
    pub uninvoiced_yuan: f64,
    pub overdue_yuan: f64,
    pub cost_savings_yuan: f64,
    pub asset_in_yuan: f64,
    pub finance_cost_yuan: f64,
    pub daily_reports: usize,
    pub procurement_tasks: usize,
}

impl TotalsAccum {
    pub fn to_json(&self) -> Value {
        json!({
            "projectCount": self.project_count,
            "contractCount": self.contract_count,
            "signedYuan": self.signed_yuan,
            "settledYuan": self.settled_yuan,
            "paidYuan": self.paid_yuan,
            "invoicedYuan": self.invoiced_yuan,
            "unpaidYuan": self.unpaid_yuan,
            "uninvoicedYuan": self.uninvoiced_yuan,
            "overdueYuan": self.overdue_yuan,
            "costSavingsYuan": self.cost_savings_yuan,
            "assetInYuan": self.asset_in_yuan,
            "financeCostYuan": self.finance_cost_yuan,
            "dailyReports": self.daily_reports,
            "procurementTasks": self.procurement_tasks,
        })
    }
}

pub async fn collect_analytics_facts(
    store: &LocalStore,
    plan: &Value,
    projects: &[ScopedProjectRow],
    range: &DayRange,
    cmp_range: Option<&DayRange>,
    rid: Option<String>,
) -> Result<(Value, String, String), ApiError> {
    let project_ids: Vec<String> = projects.iter().map(|p| p.id.clone()).collect();
    let contracts = store
        .load_contracts_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let settlements = store
        .load_settlements_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let payments = store
        .load_payments_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let invoices = store
        .load_invoices_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let daily_rows = store
        .load_daily_reports_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let task_rows = store
        .load_procurement_tasks_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let profit_losses = store
        .load_profit_losses_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let asset_ledgers = store
        .load_asset_ledgers_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    let contract_ids: Vec<String> = contracts.iter().map(|c| c.id.clone()).collect();
    let factoring_costs = store
        .load_factoring_costs_for_contracts(&contract_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let overdue_payables = store
        .load_overdue_payables_for_contracts(&contract_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    let sups = store
        .load_suppliers_full(None)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let sup_names: HashMap<String, String> = sups.into_iter().map(|s| (s.id, s.name)).collect();

    let is_signed = |status: Option<&str>| -> bool {
        matches!(status, Some("SIGNED") | Some("COMPLETED"))
    };

    // Contract chain root resolution & chain current amount:
    // main_contract.amount + SUM(supplements.change_amount)
    let parent_of: HashMap<&str, &str> = contracts
        .iter()
        .filter_map(|c| c.parent_contract_id.as_deref().map(|pid| (c.id.as_str(), pid)))
        .collect();
    let resolve_root_id = |cid: &str| -> String {
        let mut cur = cid;
        let mut steps = 0usize;
        while let Some(&p) = parent_of.get(cur) {
            cur = p;
            steps += 1;
            if steps > 32 {
                break;
            }
        }
        cur.to_string()
    };
    let mut supp_delta_by_root: HashMap<String, f64> = HashMap::new();
    for c in &contracts {
        if c.parent_contract_id.is_some() {
            let root = resolve_root_id(&c.id);
            let e = supp_delta_by_root.entry(root).or_insert(0.0);
            *e = round2(*e + c.change_amount.unwrap_or(0.0));
        }
    }
    let mut root_chain_amount: HashMap<String, Option<f64>> = HashMap::new();
    for c in &contracts {
        if c.parent_contract_id.is_none() {
            let delta = supp_delta_by_root.get(&c.id).copied().unwrap_or(0.0);
            let val = c.amount.map(|a| round2(a + delta));
            root_chain_amount.insert(c.id.clone(), val);
        }
    }
    let chain_amount_of = |cid: &str| -> Option<f64> {
        let root = resolve_root_id(cid);
        root_chain_amount.get(&root).copied().flatten()
    };
    let mut chain_sum_by_proj: HashMap<String, (f64, bool)> = HashMap::new();
    for c in &contracts {
        if c.parent_contract_id.is_some() || !is_signed(c.status.as_deref()) {
            continue;
        }
        let entry = chain_sum_by_proj
            .entry(c.project_id.clone())
            .or_insert((0.0, false));
        match root_chain_amount.get(&c.id).copied().flatten() {
            Some(v) => entry.0 = round2(entry.0 + v),
            None => entry.1 = true,
        }
    }
    let project_of_contract: HashMap<&str, &str> = contracts
        .iter()
        .map(|c| (c.id.as_str(), c.project_id.as_str()))
        .collect();

    let compute_window = |r: &DayRange| -> (TotalsAccum, Vec<Value>) {
        let mut tot = TotalsAccum {
            project_count: projects.len(),
            ..Default::default()
        };
        let mut by_proj = Vec::with_capacity(projects.len());
        for p in projects {
            let p_contracts: Vec<_> = contracts
                .iter()
                .filter(|c| {
                    c.project_id == p.id
                        && is_signed(c.status.as_deref())
                        && date_in_range(c.sign_date.as_deref().or(c.signed_date.as_deref()), r)
                })
                .collect();
            let p_contract_chains = p_contracts
                .iter()
                .filter(|c| c.parent_contract_id.is_none())
                .count();
            let signed_vals: Vec<f64> = p_contracts
                .iter()
                .map(|c| {
                    if c.parent_contract_id.is_some() {
                        c.change_amount.unwrap_or(0.0)
                    } else {
                        c.amount.unwrap_or(0.0)
                    }
                })
                .collect();
            let p_signed = round2(cms_calc::calc_sum_rounded(&signed_vals, 2));

            let p_settle_vals: Vec<f64> = settlements
                .iter()
                .filter(|s| {
                    s.project_id == p.id
                        && s.status_code.as_deref() != Some("DRAFT")
                        && date_in_range(s.settle_date.as_deref(), r)
                })
                .filter_map(|s| s.actual_amount.or(s.amount))
                .collect();
            let p_settled = round2(cms_calc::calc_sum_rounded(&p_settle_vals, 2));

            let p_paid_vals: Vec<f64> = payments
                .iter()
                .filter(|pay| {
                    pay.project_id == p.id
                        && !matches!(pay.status_code.as_deref(), Some("FAILED") | Some("REFUNDED"))
                        && date_in_range(pay.pay_date.as_deref(), r)
                })
                .filter_map(|pay| pay.amount)
                .collect();
            let p_paid = round2(cms_calc::calc_sum_rounded(&p_paid_vals, 2));

            let p_inv_vals: Vec<f64> = invoices
                .iter()
                .filter(|inv| {
                    inv.project_id == p.id
                        && !matches!(inv.status_code.as_deref(), Some("CANCELLED") | Some("RED"))
                        && date_in_range(inv.invoice_date.as_deref(), r)
                })
                .filter_map(|inv| inv.amount_with_tax)
                .collect();
            let p_inv = round2(cms_calc::calc_sum_rounded(&p_inv_vals, 2));

            let p_daily = daily_rows
                .iter()
                .filter(|d| {
                    d.project_id == p.id
                        && d.confirm_status_code
                            .as_deref()
                            .map(|s| s == "CONFIRMED")
                            .unwrap_or(true)
                        && date_in_range(d.entry_date.as_deref(), r)
                })
                .count();
            let p_tasks = task_rows
                .iter()
                .filter(|t| t.project_id == p.id && date_in_range(t.created_at.as_deref(), r))
                .count();
            let p_cost_savings = round2(
                profit_losses
                    .iter()
                    .filter(|pl| pl.project_id == p.id && month_in_range(Some(&pl.period), r))
                    .filter_map(|pl| pl.six_savings_amount)
                    .sum::<f64>(),
            );
            let p_finance_cost = round2(
                factoring_costs
                    .iter()
                    .filter(|f| {
                        project_of_contract.get(f.contract_id.as_str()).copied() == Some(p.id.as_str())
                            && (if f.financing_date.is_some() {
                                date_in_range(f.financing_date.as_deref(), r)
                            } else {
                                month_in_range(f.settlement_month.as_deref(), r)
                            })
                    })
                    .filter_map(|f| f.total_cost)
                    .sum::<f64>(),
            );
            let p_overdue = round2(
                overdue_payables
                    .iter()
                    .filter(|o| {
                        project_of_contract.get(o.contract_id.as_str()).copied() == Some(p.id.as_str())
                            && month_in_range(Some(&o.settlement_month), r)
                    })
                    .filter_map(|o| o.overdue_interest)
                    .sum::<f64>(),
            );
            let p_asset_in = round2(
                asset_ledgers
                    .iter()
                    .filter(|a| {
                        a.project_id == p.id
                            && matches!(a.source_code.as_deref(), Some("PURCHASE") | Some("TRANSFER_IN") | Some("IN"))
                            && date_in_range(a.date.as_deref(), r)
                    })
                    .filter_map(|a| a.total_amount)
                    .sum::<f64>(),
            );

            let p_unpaid = round2(p_settled - p_paid);
            let p_uninvoiced = round2(p_settled - p_inv);

            tot.contract_count += p_contract_chains;
            tot.signed_yuan = round2(tot.signed_yuan + p_signed);
            tot.settled_yuan = round2(tot.settled_yuan + p_settled);
            tot.paid_yuan = round2(tot.paid_yuan + p_paid);
            tot.invoiced_yuan = round2(tot.invoiced_yuan + p_inv);
            tot.unpaid_yuan = round2(tot.unpaid_yuan + p_unpaid);
            tot.uninvoiced_yuan = round2(tot.uninvoiced_yuan + p_uninvoiced);
            tot.overdue_yuan = round2(tot.overdue_yuan + p_overdue);
            tot.cost_savings_yuan = round2(tot.cost_savings_yuan + p_cost_savings);
            tot.asset_in_yuan = round2(tot.asset_in_yuan + p_asset_in);
            tot.finance_cost_yuan = round2(tot.finance_cost_yuan + p_finance_cost);
            tot.daily_reports += p_daily;
            tot.procurement_tasks += p_tasks;

            by_proj.push(json!({
                "projectId": p.id,
                "code": p.code,
                "name": p.name,
                "contractCount": p_contract_chains,
                "signedYuan": p_signed,
                "settledYuan": p_settled,
                "paidYuan": p_paid,
                "invoicedYuan": p_inv,
                "unpaidYuan": p_unpaid,
                "uninvoicedYuan": p_uninvoiced,
                "overdueYuan": p_overdue,
                "costSavingsYuan": p_cost_savings,
                "assetInYuan": p_asset_in,
                "financeCostYuan": p_finance_cost,
                "dailyReports": p_daily,
                "procurementTasks": p_tasks,
            }));
        }
        (tot, by_proj)
    };

    let (totals, by_project) = compute_window(range);
    let cmp_mode = plan["intent"]["compare"].as_str().unwrap_or("none");
    let compare_res = cmp_range.and_then(|cr| {
        if cmp_mode == "none" {
            return None;
        }
        let (ct, _) = compute_window(cr);
        if ct.contract_count > 0 || ct.settled_yuan != 0.0 || ct.paid_yuan != 0.0 || ct.invoiced_yuan != 0.0 {
            Some((cr, ct))
        } else {
            None
        }
    });

    let selected_ds: Vec<String> = plan["intent"]["datasets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let proj_map: HashMap<&str, &ScopedProjectRow> =
        projects.iter().map(|p| (p.id.as_str(), p)).collect();
    let con_code_map: HashMap<&str, String> = contracts
        .iter()
        .map(|c| (c.id.as_str(), c.code.clone().unwrap_or_else(|| c.name.clone())))
        .collect();

    let mut datasets_json = Vec::new();
    let mut warnings: Vec<String> = plan["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let mut data_gaps = Vec::new();

    for key in &selected_ds {
        let Some(def) = dataset_by_key(key) else { continue };
        let mut rows: Vec<Value> = Vec::new();
        match key.as_str() {
            "project.base" => {
                for p in projects {
                    rows.push(json!({
                        "项目": format!("{} {}", p.code, p.name),
                        "简称": p.name_abbr.clone().unwrap_or_default(),
                        "项目经理": p.project_manager.clone().unwrap_or_default(),
                        "开始日期": p.start_date.clone().unwrap_or_default(),
                        "结束日期": p.end_date.clone().unwrap_or_default(),
                    }));
                }
            }
            "contract.summary" => {
                for bp in &by_project {
                    let pid = bp["projectId"].as_str().unwrap_or("");
                    let pname = format!("{} {}", bp["code"].as_str().unwrap_or(""), bp["name"].as_str().unwrap_or(""));
                    let period_rows: Vec<_> = contracts
                        .iter()
                        .filter(|c| {
                            c.project_id == pid
                                && is_signed(c.status.as_deref())
                                && date_in_range(c.sign_date.as_deref().or(c.signed_date.as_deref()), range)
                        })
                        .collect();
                    let chain_total = match chain_sum_by_proj.get(pid) {
                        Some((sum, false)) => json!(sum),
                        _ => Value::Null,
                    };
                    let executing_count = contracts
                        .iter()
                        .filter(|c| c.project_id == pid && c.exec_status.as_deref() == Some("EXECUTING"))
                        .count();
                    rows.push(json!({
                        "项目": pname,
                        "本期新签合同": period_rows.len(),
                        "本期新签金额": bp["signedYuan"],
                        "链金额合计": chain_total,
                        "执行中合同": executing_count,
                    }));
                }
            }
            "contract.detail" => {
                for c in &contracts {
                    if !is_signed(c.status.as_deref())
                        || !date_in_range(c.sign_date.as_deref().or(c.signed_date.as_deref()), range)
                    {
                        continue;
                    }
                    let pname = proj_map
                        .get(c.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let sname = c
                        .supplier_id
                        .as_deref()
                        .and_then(|sid| sup_names.get(sid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": c.code.clone().unwrap_or_default(),
                        "合同名称": c.name,
                        "供应商": sname,
                        "签约日期": c.sign_date.clone().or_else(|| c.signed_date.clone()).unwrap_or_default(),
                        "链当前金额": chain_amount_of(&c.id).map(|v| json!(v)).unwrap_or(Value::Null),
                        "执行状态": c.exec_status.clone().unwrap_or_default(),
                    }));
                }
            }
            "settlement.summary" => {
                for bp in &by_project {
                    let pid = bp["projectId"].as_str().unwrap_or("");
                    let cnt = settlements
                        .iter()
                        .filter(|s| {
                            s.project_id == pid
                                && s.status_code.as_deref() != Some("DRAFT")
                                && date_in_range(s.settle_date.as_deref(), range)
                        })
                        .count();
                    rows.push(json!({
                        "项目": format!("{} {}", bp["code"].as_str().unwrap_or(""), bp["name"].as_str().unwrap_or("")),
                        "结算单数": cnt,
                        "结算金额": bp["settledYuan"],
                    }));
                }
            }
            "settlement.detail" => {
                for s in &settlements {
                    if s.status_code.as_deref() == Some("DRAFT")
                        || !date_in_range(s.settle_date.as_deref(), range)
                    {
                        continue;
                    }
                    let pname = proj_map
                        .get(s.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = s
                        .contract_id
                        .as_deref()
                        .and_then(|cid| con_code_map.get(cid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "单据编号": s.code.clone().unwrap_or_else(|| s.id.clone()),
                        "结算日期": s.settle_date.clone().unwrap_or_default(),
                        "结算金额": s.actual_amount.or(s.amount).unwrap_or(0.0),
                        "状态": s.status_code.clone().unwrap_or_default(),
                    }));
                }
            }
            "payment.records" => {
                for pay in &payments {
                    if matches!(pay.status_code.as_deref(), Some("FAILED") | Some("REFUNDED"))
                        || !date_in_range(pay.pay_date.as_deref(), range)
                    {
                        continue;
                    }
                    let pname = proj_map
                        .get(pay.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = pay
                        .contract_id
                        .as_deref()
                        .and_then(|cid| con_code_map.get(cid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "付款日": pay.pay_date.clone().unwrap_or_default(),
                        "付款月份": pay.pay_month.clone().unwrap_or_default(),
                        "金额": pay.amount.unwrap_or(0.0),
                        "状态": pay.status_code.clone().unwrap_or_default(),
                    }));
                }
            }
            "invoice.records" => {
                for inv in &invoices {
                    if matches!(inv.status_code.as_deref(), Some("CANCELLED") | Some("RED"))
                        || !date_in_range(inv.invoice_date.as_deref(), range)
                    {
                        continue;
                    }
                    let pname = proj_map
                        .get(inv.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = inv
                        .contract_id
                        .as_deref()
                        .and_then(|cid| con_code_map.get(cid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "开票日期": inv.invoice_date.clone().unwrap_or_default(),
                        "含税金额": inv.amount_with_tax.unwrap_or(0.0),
                        "状态": inv.status_code.clone().unwrap_or_default(),
                    }));
                }
            }
            "supplier.concentration" => {
                let mut by_sup: HashMap<String, (usize, f64)> = HashMap::new();
                let mut total_signed = 0.0;
                for c in &contracts {
                    if c.parent_contract_id.is_some() || !is_signed(c.status.as_deref()) {
                        continue;
                    }
                    if let Some(amt) = chain_amount_of(&c.id) {
                        let sname = c
                            .supplier_id
                            .as_deref()
                            .and_then(|sid| sup_names.get(sid))
                            .cloned()
                            .unwrap_or_else(|| "（未填供应商）".into());
                        let entry = by_sup.entry(sname).or_insert((0, 0.0));
                        entry.0 += 1;
                        entry.1 = round2(entry.1 + amt);
                        total_signed = round2(total_signed + amt);
                    }
                }
                let mut list: Vec<(String, usize, f64)> = by_sup
                    .into_iter()
                    .map(|(sname, (cnt, amt))| (sname, cnt, amt))
                    .collect();
                list.sort_by(|a, b| {
                    b.2.partial_cmp(&a.2)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.0.cmp(&b.0))
                });
                for (sname, cnt, amt) in list {
                    let pct = if total_signed > 0.0 {
                        json!(round2((amt / total_signed) * 100.0))
                    } else {
                        Value::Null
                    };
                    rows.push(json!({
                        "供应商": sname,
                        "合同链数": cnt,
                        "签约额": amt,
                        "占比(%)": pct,
                    }));
                }
            }
            "settlement.ledger" => {
                let ledgers = store
                    .load_settlement_ledgers_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for l in ledgers {
                    if !month_in_range(l.settle_month.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(l.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = l
                        .contract_id
                        .as_deref()
                        .and_then(|cid| con_code_map.get(cid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "结算月份": l.settle_month.unwrap_or_default(),
                        "本月结算额": l.month_settle_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "本月开票额": l.month_invoice_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "保理贴息": l.factoring_discount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "逾期利息": l.overdue_interest.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                    }));
                }
            }
            "contract.fulfillment" => {
                let cm_rows = store
                    .load_contract_materials_for_contracts(&contract_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                let mut ordered_by_proj: HashMap<String, (f64, bool)> = HashMap::new();
                for cm in cm_rows {
                    let Some(&pid) = project_of_contract.get(cm.contract_id.as_str()) else { continue };
                    let e = ordered_by_proj.entry(pid.to_string()).or_insert((0.0, false));
                    match cm.qty {
                        Some(q) => e.0 += q,
                        None => e.1 = true,
                    }
                }
                for p in projects {
                    let current_amount = match chain_sum_by_proj.get(&p.id) {
                        Some((sum, false)) => Some(*sum),
                        _ => None,
                    };
                    let recv_qty = cms_calc::calc_round4(Some(
                        daily_rows
                            .iter()
                            .filter(|d| {
                                d.project_id == p.id
                                    && d.confirm_status_code
                                        .as_deref()
                                        .map(|s| s == "CONFIRMED")
                                        .unwrap_or(true)
                            })
                            .filter_map(|d| d.settle_qty)
                            .sum::<f64>(),
                    ));
                    let settled_all = round2(
                        settlements
                            .iter()
                            .filter(|s| s.project_id == p.id && s.status_code.as_deref() != Some("DRAFT"))
                            .filter_map(|s| s.actual_amount.or(s.amount))
                            .sum::<f64>(),
                    );
                    let paid_all = round2(
                        payments
                            .iter()
                            .filter(|pay| {
                                pay.project_id == p.id
                                    && !matches!(pay.status_code.as_deref(), Some("FAILED") | Some("REFUNDED"))
                            })
                            .filter_map(|pay| pay.amount)
                            .sum::<f64>(),
                    );
                    let inv_all = round2(
                        invoices
                            .iter()
                            .filter(|inv| {
                                inv.project_id == p.id
                                    && !matches!(inv.status_code.as_deref(), Some("CANCELLED") | Some("RED"))
                            })
                            .filter_map(|inv| inv.amount_with_tax)
                            .sum::<f64>(),
                    );
                    let recv_pct = match ordered_by_proj.get(&p.id) {
                        Some((oq, false)) if *oq > 0.0 => json!(round2((recv_qty / *oq) * 100.0)),
                        _ => Value::Null,
                    };
                    let settle_pct = match current_amount {
                        Some(ca) if ca > 0.0 => json!(round2((settled_all / ca) * 100.0)),
                        _ => Value::Null,
                    };
                    let paid_pct = if settled_all > 0.0 {
                        json!(round2((paid_all / settled_all) * 100.0))
                    } else {
                        Value::Null
                    };
                    let inv_pct = if settled_all > 0.0 {
                        json!(round2((inv_all / settled_all) * 100.0))
                    } else {
                        Value::Null
                    };
                    rows.push(json!({
                        "项目": format!("{} {}", p.code, p.name),
                        "合同当前金额": current_amount.map(|v| json!(v)).unwrap_or(Value::Null),
                        "已收数量": recv_qty,
                        "已结算": settled_all,
                        "已付款": paid_all,
                        "已开票": inv_all,
                        "已收比例(%)": recv_pct,
                        "已结比例(%)": settle_pct,
                        "已付占比(%)": paid_pct,
                        "开票比例(%)": inv_pct,
                    }));
                }
            }
            "cost.profit_loss" => {
                for pl in &profit_losses {
                    if !month_in_range(Some(&pl.period), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(pl.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "结算期": pl.period,
                        "六项降本创效": pl.six_savings_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "劳务计价累计扣款": pl.total_deduct_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "明细行数": pl.detail_count,
                    }));
                }
            }
            "cost.labor_receiving" => {
                let summaries = store
                    .load_labor_receiving_summaries_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for s in summaries {
                    if !month_in_range(Some(&s.period), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(s.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "分包商": s.subcontractor_name,
                        "结算期": s.period,
                        "物资名称": s.material_name,
                        "规格型号": s.spec,
                        "单位": s.unit.unwrap_or_default(),
                        "平均单价": s.unit_price.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "退库数量": s.return_qty.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "本期盘点": s.stock_take_qty.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "设计量开累": s.design_qty_cum.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "损耗率(%)": s.loss_rate.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                    }));
                }
            }
            "procurement.task" => {
                for t in &task_rows {
                    if !date_in_range(t.created_at.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(t.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "采购编号": t.task_no,
                        "类型": t.task_type,
                        "状态": t.status,
                    }));
                }
            }
            "procurement.result" => {
                let bidders = store
                    .load_procurement_bidders_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                let tno_map: HashMap<&str, &str> = task_rows
                    .iter()
                    .map(|t| (t.id.as_str(), t.task_no.as_str()))
                    .collect();
                for b in bidders {
                    if !date_in_range(b.created_at.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(b.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let tno = tno_map.get(b.task_id.as_str()).copied().unwrap_or("");
                    rows.push(json!({
                        "项目": pname,
                        "采购编号": tno,
                        "投标单位": b.bidder_name,
                        "状态": b.status,
                        "最终确认价": b.final_pre_tax_total.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                    }));
                }
            }
            "daily.report" => {
                for p in projects {
                    let matching: Vec<_> = daily_rows
                        .iter()
                        .filter(|d| {
                            d.project_id == p.id
                                && d.confirm_status_code
                                    .as_deref()
                                    .map(|s| s == "CONFIRMED")
                                    .unwrap_or(true)
                                && date_in_range(d.entry_date.as_deref(), range)
                        })
                        .collect();
                    if matching.is_empty() {
                        continue;
                    }
                    let qty_sum = cms_calc::calc_round4(Some(
                        matching.iter().filter_map(|d| d.settle_qty).sum::<f64>(),
                    ));
                    let amt_sum = round2(
                        matching.iter().filter_map(|d| d.amount_after_tax).sum::<f64>(),
                    );
                    rows.push(json!({
                        "项目": format!("{} {}", p.code, p.name),
                        "日报条数": matching.len(),
                        "结算量合计": qty_sum,
                        "含税金额合计": amt_sum,
                    }));
                }
            }
            "receipt.order" => {
                let receipts = store
                    .load_receipt_orders_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for r in receipts {
                    if !date_in_range(r.order_date.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(r.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "收领单号": r.order_no,
                        "日期": r.order_date.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                        "供应单位": r.supplier_name.unwrap_or_default(),
                        "状态": r.status,
                        "明细数": r.detail_count,
                    }));
                }
            }
            "finance.cost" => {
                for f in &factoring_costs {
                    let in_win = if f.financing_date.is_some() {
                        date_in_range(f.financing_date.as_deref(), range)
                    } else {
                        month_in_range(f.settlement_month.as_deref(), range)
                    };
                    if !in_win {
                        continue;
                    }
                    let pname = project_of_contract
                        .get(f.contract_id.as_str())
                        .and_then(|pid| proj_map.get(pid))
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = con_code_map
                        .get(f.contract_id.as_str())
                        .cloned()
                        .unwrap_or_default();
                    let period_s = f
                        .financing_date
                        .as_deref()
                        .map(|s| s.chars().take(10).collect::<String>())
                        .or_else(|| f.settlement_month.clone())
                        .unwrap_or_default();
                    rows.push(json!({
                        "类型": "保理费用",
                        "项目": pname,
                        "合同编号": ccode,
                        "期间": period_s,
                        "金额": f.total_cost.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                    }));
                }
                for o in &overdue_payables {
                    if !month_in_range(Some(&o.settlement_month), range) {
                        continue;
                    }
                    let pname = project_of_contract
                        .get(o.contract_id.as_str())
                        .and_then(|pid| proj_map.get(pid))
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = con_code_map
                        .get(o.contract_id.as_str())
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "类型": "逾期利息",
                        "项目": pname,
                        "合同编号": ccode,
                        "期间": o.settlement_month,
                        "金额": o.overdue_interest.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                    }));
                }
            }
            "asset.flow" => {
                for p in projects {
                    let mut in_qty = 0.0;
                    let mut in_amt = 0.0;
                    let mut out_qty = 0.0;
                    let mut out_amt = 0.0;
                    let mut fee_amt = 0.0;
                    let mut unknown_qty = 0.0;
                    for a in asset_ledgers
                        .iter()
                        .filter(|a| a.project_id == p.id && date_in_range(a.date.as_deref(), range))
                    {
                        let q = a.qty.unwrap_or(0.0);
                        let amt = a.total_amount.unwrap_or(0.0);
                        match a.source_code.as_deref() {
                            Some("PURCHASE") | Some("TRANSFER_IN") | Some("IN") => {
                                in_qty += q;
                                in_amt += amt;
                            }
                            Some("OUT") | Some("TRANSFER_OUT") | Some("DISPOSE_SELL") | Some("DISPOSE_RENT") => {
                                out_qty += q;
                                out_amt += amt;
                            }
                            Some("FEE") | Some("TRANSFER_FEE") | Some("MAINTENANCE_FEE") => {
                                fee_amt += amt;
                            }
                            _ => {
                                unknown_qty += q;
                            }
                        }
                    }
                    rows.push(json!({
                        "项目": format!("{} {}", p.code, p.name),
                        "进场数量": cms_calc::calc_round4(Some(in_qty)),
                        "进场金额": round2(in_amt),
                        "出场数量": cms_calc::calc_round4(Some(out_qty)),
                        "出场金额": round2(out_amt),
                        "费用金额": round2(fee_amt),
                        "未知来源": cms_calc::calc_round4(Some(unknown_qty)),
                    }));
                }
            }
            "repayment.agreement" => {
                let reps = store
                    .load_repayment_agreements_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for r in reps {
                    if !date_in_range(r.sign_date.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(r.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let sname = r
                        .supplier_id
                        .as_deref()
                        .and_then(|sid| sup_names.get(sid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "协议编号": r.code,
                        "供应单位": sname,
                        "供应材料": r.material.unwrap_or_default(),
                        "签订日期": r.sign_date.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                        "结算金额": r.settle_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "约定欠款": r.agreed_debt_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "签约前已付": r.paid_before_sign.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "签约后已付": r.paid_after_sign.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "逾期未付": r.overdue_unpaid.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                    }));
                }
            }
            "final_settlement.summary" => {
                let fss = store
                    .load_final_settlements_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for fs in fss {
                    let pname = proj_map
                        .get(fs.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = fs
                        .contract_id
                        .as_deref()
                        .and_then(|cid| con_code_map.get(cid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "单据编号": fs.code.unwrap_or_default(),
                        "状态": fs.status_code.unwrap_or_default(),
                        "结算金额": fs.total_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "结算时间": fs.settled_at.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                    }));
                }
            }
            "payment_procedure.records" => {
                let pps = store
                    .load_payment_procedures_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for pp in pps {
                    if !date_in_range(pp.created_at.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(pp.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = pp
                        .contract_id
                        .as_deref()
                        .and_then(|cid| con_code_map.get(cid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "单据编号": pp.code.unwrap_or_default(),
                        "合同编号": ccode,
                        "开累结算": pp.settle_cum_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "开累付款": pp.paid_cum_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "未付款": pp.unpaid_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "付款时间": pp.pay_date.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                        "状态": pp.status_code.unwrap_or_default(),
                    }));
                }
            }
            "contract.change_log" => {
                let logs = store
                    .load_contract_change_logs_for_contracts(&contract_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for l in logs {
                    if !date_in_range(l.created_at.as_deref(), range) {
                        continue;
                    }
                    let pname = project_of_contract
                        .get(l.contract_id.as_str())
                        .and_then(|pid| proj_map.get(pid))
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = con_code_map
                        .get(l.contract_id.as_str())
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "变更字段": l.field_label.unwrap_or(l.field),
                        "变更前": l.before_value.unwrap_or_default(),
                        "变更后": l.after_value.unwrap_or_default(),
                        "操作人": l.operator.unwrap_or_default(),
                        "时间": l.created_at.as_deref().map(|s| s.chars().take(10).collect::<String>()).unwrap_or_default(),
                    }));
                }
            }
            "material.base" => {
                let mbs = store
                    .load_material_bases_all()
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for m in mbs {
                    rows.push(json!({
                        "物资名称": m.name,
                        "规格型号": m.spec,
                        "一级分类": m.category_level1.unwrap_or_default(),
                        "二级分类": m.category_level2.unwrap_or_default(),
                        "单位": m.unit.unwrap_or_default(),
                        "是否资产": if m.is_asset { "是" } else { "否" },
                        "状态": if m.status == 1 { "启用" } else { "停用" },
                    }));
                }
            }
            "material.contract" => {
                let cms = store
                    .load_contract_materials_for_contracts(&contract_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for cm in cms {
                    let pname = project_of_contract
                        .get(cm.contract_id.as_str())
                        .and_then(|pid| proj_map.get(pid))
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = con_code_map
                        .get(cm.contract_id.as_str())
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "物资名称": cm.material_name,
                        "规格型号": cm.spec,
                        "数量": cm.qty.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "税前单价": cm.price_before_tax.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "含税单价": cm.price_with_tax.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "含税合价": cm.total_with_tax.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "收入单价": cm.income_price.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "标准成本价": cm.std_price.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                    }));
                }
            }
            "labor.auth" => {
                let auths = store
                    .load_labor_auths_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for a in auths {
                    let pname = proj_map
                        .get(a.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "分包商": a.subcontractor_name,
                        "法人代表": a.legal_person.unwrap_or_default(),
                        "授权材料员": a.authorized_person.unwrap_or_default(),
                        "授权起": a.auth_start_date.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                        "授权止": a.auth_end_date.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                        "状态": a.status.unwrap_or_default(),
                    }));
                }
            }
            "labor.receiving_doc" => {
                let docs = store
                    .load_labor_receiving_docs_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for d in docs {
                    if !month_in_range(Some(&d.period), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(d.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "单据编号": d.doc_no,
                        "分包商": d.subcontractor_name,
                        "结算期": d.period,
                        "状态": d.status.unwrap_or_default(),
                        "明细数": d.detail_count,
                    }));
                }
            }
            "procurement.documents" => {
                let docs = store
                    .load_procurement_documents_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for d in docs {
                    if !date_in_range(d.date.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(d.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "采购编号": d.task_no,
                        "文件类型": d.doc_type,
                        "日期": d.date.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                        "说明": d.note,
                    }));
                }
            }
            _ => {}
        }

        let empty = rows.is_empty();
        if empty {
            let msg = format!("数据集「{}」在所选范围没有数据", def.label);
            warnings.push(msg.clone());
            data_gaps.push(msg);
        }
        let summary = format!("{}：共 {} 条记录", def.label, rows.len());
        datasets_json.push(json!({
            "key": def.key,
            "label": def.label,
            "section": def.report_section,
            "columns": def.columns,
            "rows": rows,
            "totalRows": rows.len(),
            "truncated": false,
            "summary": summary,
            "empty": empty,
        }));
    }

    let mut risks = Vec::new();
    if totals.settled_yuan > 0.0 && totals.paid_yuan > totals.settled_yuan {
        risks.push(json!({
            "code": "OVERPAID",
            "level": "RED",
            "text": format!("付款超过结算 {:.2} 元（付款 {:.2} > 结算 {:.2}）", totals.paid_yuan - totals.settled_yuan, totals.paid_yuan, totals.settled_yuan),
        }));
    }
    if totals.daily_reports == 0 {
        risks.push(json!({
            "code": "NO_DAILY",
            "level": "INFO",
            "text": "所选期间没有总日报记录，履约进度缺少数据支撑",
        }));
    }

    let scope_mode = plan["intent"]["scope"]["mode"].as_str().unwrap_or("current");
    let scope_label = match scope_mode {
        "all" => format!("全部项目（{} 个）", projects.len()),
        "selected" => format!("已选 {} 个项目", projects.len()),
        _ => projects
            .first()
            .map(|p| format!("{} {}", p.code, p.name))
            .unwrap_or_else(|| "当前项目".into()),
    };
    let period_label = range_label(range);

    let cmp_period_json = compare_res.as_ref().map(|(cr, _)| {
        json!({
            "from": cr.from.map(|d| d.format("%Y-%m-%d").to_string()),
            "to": cr.to.format("%Y-%m-%d").to_string(),
            "label": range_label(cr),
            "mode": cmp_mode,
        })
    });
    let cmp_totals_json = compare_res.as_ref().map(|(_, ct)| ct.to_json());

    let facts = json!({
        "version": 1,
        "generatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "asOf": Local::now().date_naive().format("%Y-%m-%d").to_string(),
        "scope": {
            "mode": scope_mode,
            "label": scope_label,
            "projects": plan["projects"],
            "projectCount": projects.len(),
        },
        "period": {
            "from": range.from.map(|d| d.format("%Y-%m-%d").to_string()),
            "to": range.to.format("%Y-%m-%d").to_string(),
            "label": period_label,
            "preset": plan["intent"]["period"]["preset"],
        },
        "compareMode": if compare_res.is_some() { cmp_mode } else { "none" },
        "comparePeriod": cmp_period_json,
        "totals": totals.to_json(),
        "compareTotals": cmp_totals_json,
        "byProject": by_project,
        "datasets": datasets_json,
        "dataGaps": data_gaps,
        "risks": risks,
        "warnings": warnings,
    });

    Ok((facts, scope_label, period_label))
}

