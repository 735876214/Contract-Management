use chrono::{Datelike, Local, TimeZone, Utc};
use cms_calc::{calc_round2, calc_round4};
use cms_domain::ports::DashboardRepo;
use cms_domain::DomainResult;
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::{HashMap, HashSet};

use super::{db_err, fmt_ms, now_ms, LocalStore};

fn month_key(ms: i64) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(ms).map(|dt| format!("{:04}-{:02}", dt.year(), dt.month()))
}

struct ContractChainRow {
    id: String,
    code: String,
    name: String,
    type_code: String,
    parent_contract_id: Option<String>,
    amount: Option<f64>,
    change_amount: Option<f64>,
    exec_status: Option<String>,
    _status: Option<String>,
    _signed_file_path: Option<String>,
    is_archived: bool,
    _created_at: i64,
}

fn resolve_root_id<'a>(
    id: &'a str,
    by_id: &'a HashMap<String, ContractChainRow>,
) -> &'a str {
    let mut cur = id;
    for _ in 0..16 {
        let Some(row) = by_id.get(cur) else {
            break;
        };
        let Some(ref p) = row.parent_contract_id else {
            break;
        };
        if p == cur || !by_id.contains_key(p) {
            break;
        }
        cur = p.as_str();
    }
    cur
}

impl LocalStore {
    async fn load_contract_chain_rows(&self, project_id: &str) -> DomainResult<Vec<ContractChainRow>> {
        let rows = sqlx::query(
            r#"SELECT id, COALESCE(code, contract_code, '') AS code, name,
                      COALESCE(type_code, '') AS type_code, parent_contract_id,
                      COALESCE(amount, contract_amount) AS amount, change_amount,
                      exec_status, status, signed_file_path,
                      (archived_at IS NOT NULL AND TRIM(CAST(archived_at AS TEXT)) <> '') AS is_archived,
                      created_at
               FROM contracts
               WHERE project_id = ? AND deleted = 0
               ORDER BY created_at DESC"#,
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        Ok(rows
            .into_iter()
            .map(|r| ContractChainRow {
                id: r.try_get("id").unwrap_or_default(),
                code: r.try_get("code").unwrap_or_default(),
                name: r.try_get("name").unwrap_or_default(),
                type_code: r.try_get("type_code").unwrap_or_default(),
                parent_contract_id: r.try_get("parent_contract_id").ok().flatten(),
                amount: r.try_get("amount").ok().flatten(),
                change_amount: r.try_get("change_amount").ok().flatten(),
                exec_status: r.try_get("exec_status").ok().flatten(),
                _status: r.try_get("status").ok().flatten(),
                _signed_file_path: r.try_get("signed_file_path").ok().flatten(),
                is_archived: r.try_get::<i64, _>("is_archived").unwrap_or(0) != 0,
                _created_at: r.try_get("created_at").unwrap_or(0),
            })
            .collect())
    }

    pub async fn dashboard_overview(&self, project_id: &str) -> DomainResult<Value> {
        let rows = self.load_contract_chain_rows(project_id).await?;
        let by_id: HashMap<String, ContractChainRow> = rows
            .into_iter()
            .map(|r| (r.id.clone(), r))
            .collect();

        let mut chain_amounts: HashMap<String, f64> = HashMap::new();
        for r in by_id.values() {
            let root = resolve_root_id(&r.id, &by_id).to_string();
            let entry = chain_amounts.entry(root.clone()).or_insert(0.0);
            if r.id == root && r.parent_contract_id.is_none() {
                *entry += r.amount.unwrap_or(0.0);
            } else if r.id == root {
                *entry += r.amount.or(r.change_amount).unwrap_or(0.0);
            } else {
                *entry += r.change_amount.unwrap_or(0.0);
            }
        }
        let contract_count = by_id.len() as i64;
        let contract_chain_count = chain_amounts.len() as i64;
        let supplement_count = by_id
            .values()
            .filter(|r| r.parent_contract_id.is_some())
            .count() as i64;
        let contract_amount = calc_round4(Some(chain_amounts.values().sum::<f64>()));
        let executing_count = by_id
            .values()
            .filter(|r| r.exec_status.as_deref() == Some("EXECUTING"))
            .count() as i64;

        let settlement_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM settlements WHERE project_id = ? AND deleted = 0",
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        let settle_amt_raw: f64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(COALESCE(month_settle_amount, 0)), 0) FROM settlement_ledgers WHERE project_id = ? AND deleted = 0",
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await
        .unwrap_or(0.0);
        let settle_amount = calc_round4(Some(settle_amt_raw));

        let paid_amount: f64 = sqlx::query_scalar(
            r#"SELECT COALESCE(SUM(COALESCE(amount, 0)), 0)
               FROM payment_records
               WHERE project_id = ? AND deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('FAILED', 'REFUNDED'))"#,
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await
        .unwrap_or(0.0);

        let invoice_amount: f64 = sqlx::query_scalar(
            r#"SELECT COALESCE(SUM(COALESCE(amount_with_tax, 0)), 0)
               FROM invoices
               WHERE project_id = ? AND deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED'))"#,
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await
        .unwrap_or(0.0);

        Ok(json!({
            "contractCount": contract_count,
            "contractChainCount": contract_chain_count,
            "supplementCount": supplement_count,
            "contractAmount": contract_amount,
            "settleAmount": settle_amount,
            "paidAmount": calc_round4(Some(paid_amount)),
            "invoiceAmount": calc_round4(Some(invoice_amount)),
            "settlementCount": settlement_count,
            "executingCount": executing_count,
        }))
    }

    pub async fn dashboard_trend(&self, project_id: &str) -> DomainResult<Vec<Value>> {
        let now = Utc::now();
        let mut months = Vec::with_capacity(12);
        let mut y = now.year();
        let mut m = now.month() as i32;
        for _ in 0..12 {
            months.push(format!("{:04}-{:02}", y, m));
            m -= 1;
            if m <= 0 {
                m = 12;
                y -= 1;
            }
        }
        months.reverse();

        let norm_mk = |raw: &str| -> Option<String> {
            let s = raw.trim().replace('/', "-").replace('年', "-").replace('月', "");
            let parts: Vec<&str> = s.split('-').filter(|p| !p.is_empty()).collect();
            if parts.len() >= 2 {
                if let (Ok(yr), Ok(mo)) = (parts[0].parse::<i32>(), parts[1].parse::<u32>()) {
                    if (1..=12).contains(&mo) {
                        return Some(format!("{:04}-{:02}", yr, mo));
                    }
                }
            }
            None
        };

        let mut settle_map = HashMap::<String, f64>::new();
        if let Ok(rows) = sqlx::query(
            "SELECT settle_month, COALESCE(month_settle_amount, 0) AS amt FROM settlement_ledgers WHERE project_id = ? AND deleted = 0",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        {
            for r in rows {
                if let Some(mk) = r
                    .try_get::<Option<String>, _>("settle_month")
                    .ok()
                    .flatten()
                    .and_then(|s| norm_mk(&s).or(Some(s)))
                {
                    *settle_map.entry(mk).or_default() += r.try_get::<f64, _>("amt").unwrap_or(0.0);
                }
            }
        }
        if settle_map.is_empty() {
            if let Ok(rows) = sqlx::query(
                "SELECT COALESCE(actual_amount, amount, 0) AS amt, COALESCE(settle_date, created_at) AS ts FROM settlements WHERE project_id = ? AND deleted = 0 AND (status_code IS NULL OR status_code <> 'DRAFT')",
            )
            .bind(project_id)
            .fetch_all(&self.pool)
            .await
            {
                for r in rows {
                    if let Some(mk) = month_key(r.try_get::<i64, _>("ts").unwrap_or(0)) {
                        *settle_map.entry(mk).or_default() += r.try_get::<f64, _>("amt").unwrap_or(0.0);
                    }
                }
            }
        }

        let mut pay_map = HashMap::<String, f64>::new();
        if let Ok(rows) = sqlx::query(
            "SELECT pay_month, COALESCE(amount, 0) AS amt, COALESCE(pay_date, created_at) AS ts FROM payment_records WHERE project_id = ? AND deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('FAILED','REFUNDED'))",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        {
            for r in rows {
                let mk = r
                    .try_get::<Option<String>, _>("pay_month")
                    .ok()
                    .flatten()
                    .filter(|s| !s.is_empty())
                    .or_else(|| month_key(r.try_get::<i64, _>("ts").unwrap_or(0)));
                if let Some(k) = mk {
                    *pay_map.entry(k).or_default() += r.try_get::<f64, _>("amt").unwrap_or(0.0);
                }
            }
        }

        Ok(months
            .into_iter()
            .map(|mk| {
                json!({
                    "month": mk,
                    "settleAmount": calc_round2(Some(*settle_map.get(&mk).unwrap_or(&0.0))),
                    "paidAmount": calc_round2(Some(*pay_map.get(&mk).unwrap_or(&0.0))),
                })
            })
            .collect())
    }

    pub async fn dashboard_contract_type(&self, project_id: &str) -> DomainResult<Vec<Value>> {
        let rows = self.load_contract_chain_rows(project_id).await?;
        let by_id: HashMap<String, ContractChainRow> = rows
            .into_iter()
            .map(|r| (r.id.clone(), r))
            .collect();

        let mut chain_amounts: HashMap<String, f64> = HashMap::new();
        for r in by_id.values() {
            let root = resolve_root_id(&r.id, &by_id).to_string();
            let entry = chain_amounts.entry(root.clone()).or_insert(0.0);
            if r.id == root && r.parent_contract_id.is_none() {
                *entry += r.amount.unwrap_or(0.0);
            } else if r.id == root {
                *entry += r.amount.or(r.change_amount).unwrap_or(0.0);
            } else {
                *entry += r.change_amount.unwrap_or(0.0);
            }
        }

        let mut acc: HashMap<String, (i64, i64, f64)> = HashMap::new();
        for r in by_id.values() {
            acc.entry(r.type_code.clone()).or_default().0 += 1;
        }
        for (root_id, amt) in chain_amounts {
            let tc = by_id
                .get(&root_id)
                .map(|r| r.type_code.clone())
                .unwrap_or_default();
            let e = acc.entry(tc).or_default();
            e.1 += 1;
            e.2 += amt;
        }

        let mut out: Vec<Value> = acc
            .into_iter()
            .map(|(type_code, (count, chain_count, amount))| {
                json!({
                    "typeCode": type_code,
                    "count": count,
                    "chainCount": chain_count,
                    "amount": calc_round4(Some(amount)),
                })
            })
            .collect();
        out.sort_by(|a, b| {
            let aa = a["amount"].as_f64().unwrap_or(0.0);
            let bb = b["amount"].as_f64().unwrap_or(0.0);
            bb.partial_cmp(&aa)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    let ta = a["typeCode"].as_str().unwrap_or("");
                    let tb = b["typeCode"].as_str().unwrap_or("");
                    ta.cmp(tb)
                })
        });
        Ok(out)
    }

    pub async fn dashboard_invoice_stats(&self, project_id: &str) -> DomainResult<Value> {
        let type_rows = sqlx::query(
            r#"SELECT COALESCE(type_code, '') AS type_code, COUNT(*) AS cnt, COALESCE(SUM(COALESCE(amount_with_tax, 0)), 0) AS amt
               FROM invoices
               WHERE project_id = ? AND deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('CANCELLED','RED'))
               GROUP BY type_code"#,
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        let status_rows = sqlx::query(
            "SELECT COALESCE(status_code, '') AS status_code, COUNT(*) AS cnt FROM invoices WHERE project_id = ? AND deleted = 0 GROUP BY status_code",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        let by_type: Vec<Value> = type_rows
            .into_iter()
            .map(|r| {
                json!({
                    "typeCode": r.try_get::<String, _>("type_code").unwrap_or_default(),
                    "count": r.try_get::<i64, _>("cnt").unwrap_or(0),
                    "amount": calc_round4(Some(r.try_get::<f64, _>("amt").unwrap_or(0.0))),
                })
            })
            .collect();

        let by_status: Vec<Value> = status_rows
            .into_iter()
            .map(|r| {
                json!({
                    "statusCode": r.try_get::<String, _>("status_code").unwrap_or_default(),
                    "count": r.try_get::<i64, _>("cnt").unwrap_or(0),
                })
            })
            .collect();

        Ok(json!({
            "byType": by_type,
            "byStatus": by_status,
        }))
    }

    pub async fn dashboard_reminders(&self, project_id: &str) -> DomainResult<Value> {
        let pending_rows = sqlx::query(
            "SELECT id, invoice_no, issuer, amount_with_tax FROM invoices WHERE project_id = ? AND deleted = 0 AND status_code = 'WAIT_VERIFY' ORDER BY created_at ASC LIMIT 10",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let pending_invoices: Vec<Value> = pending_rows
            .into_iter()
            .map(|r| {
                json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "invoiceNo": r.try_get::<Option<String>, _>("invoice_no").ok().flatten(),
                    "issuer": r.try_get::<Option<String>, _>("issuer").ok().flatten(),
                    "amountWithTax": r.try_get::<Option<f64>, _>("amount_with_tax").ok().flatten(),
                })
            })
            .collect();

        let contracts = self.load_contract_chain_rows(project_id).await?;
        let by_id: HashMap<String, ContractChainRow> = contracts
            .into_iter()
            .map(|r| (r.id.clone(), r))
            .collect();

        let stl_rows = sqlx::query(
            "SELECT contract_id, COALESCE(SUM(COALESCE(actual_amount, amount, 0)), 0) AS amt FROM settlements WHERE project_id = ? AND deleted = 0 AND (status_code IS NULL OR status_code <> 'DRAFT') GROUP BY contract_id",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let mut settled_by_c: HashMap<String, f64> = HashMap::new();
        for r in stl_rows {
            if let Some(cid) = r.try_get::<Option<String>, _>("contract_id").ok().flatten() {
                settled_by_c.insert(cid, r.try_get::<f64, _>("amt").unwrap_or(0.0));
            }
        }

        let pay_rows = sqlx::query(
            "SELECT contract_id, COALESCE(SUM(COALESCE(amount, 0)), 0) AS amt FROM payment_records WHERE project_id = ? AND deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('FAILED','REFUNDED')) GROUP BY contract_id",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let mut paid_by_c: HashMap<String, f64> = HashMap::new();
        for r in pay_rows {
            if let Some(cid) = r.try_get::<Option<String>, _>("contract_id").ok().flatten() {
                paid_by_c.insert(cid, r.try_get::<f64, _>("amt").unwrap_or(0.0));
            }
        }

        let ext_rows = sqlx::query(
            "SELECT ce.contract_id, ce.current_pay_ratio FROM contract_exts ce INNER JOIN contracts c ON c.id = ce.contract_id WHERE c.project_id = ? AND c.deleted = 0",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let mut ratio_by_c: HashMap<String, f64> = HashMap::new();
        for r in ext_rows {
            if let (Ok(cid), Ok(Some(pr))) = (
                r.try_get::<String, _>("contract_id"),
                r.try_get::<Option<f64>, _>("current_pay_ratio"),
            ) {
                ratio_by_c.insert(cid, pr);
            }
        }

        let mut chain_members: HashMap<String, Vec<&ContractChainRow>> = HashMap::new();
        for r in by_id.values() {
            let root = resolve_root_id(&r.id, &by_id).to_string();
            chain_members.entry(root).or_default().push(r);
        }

        let mut amount_alerts = Vec::new();
        let mut payment_ratio_alerts = Vec::new();

        for (root_id, members) in &chain_members {
            let Some(root) = by_id.get(root_id) else {
                continue;
            };
            let main_amt = root.amount;
            let supplement_total: f64 = members
                .iter()
                .filter(|x| x.parent_contract_id.is_some() && !x.is_archived)
                .filter_map(|x| x.change_amount)
                .sum();
            let current_amt = main_amt.map(|m| calc_round4(Some(m + supplement_total)));
            let settled_total: f64 = members
                .iter()
                .filter_map(|x| settled_by_c.get(&x.id))
                .sum();
            let paid_total: f64 = members
                .iter()
                .filter_map(|x| paid_by_c.get(&x.id))
                .sum();

            if !root.is_archived {
                let settled_ratio_pct = current_amt
                    .filter(|&ca| ca != 0.0)
                    .map(|ca| calc_round2(Some(settled_total / ca * 100.0)));
                let supplement_ratio_pct = main_amt
                    .filter(|&ma| ma != 0.0)
                    .map(|ma| calc_round2(Some(supplement_total / ma * 100.0)));

                let mut red_reasons = Vec::new();
                if let Some(ca) = current_amt {
                    if ca > 0.0 && settled_total > ca * 1.1 {
                        red_reasons.push(format!(
                            "当前结算额已达合同当前金额的 {}%（阈值 110%）",
                            settled_ratio_pct.unwrap_or(0.0)
                        ));
                    }
                }
                if let Some(ma) = main_amt {
                    if ma > 0.0 && supplement_total > ma * 1.3 {
                        red_reasons.push(format!(
                            "补充协议累计已达主合同金额的 {}%（阈值 130%）",
                            supplement_ratio_pct.unwrap_or(0.0)
                        ));
                    }
                }
                let (level, reasons) = if !red_reasons.is_empty() {
                    (Some("RED"), red_reasons)
                } else {
                    let mut yellow_reasons = Vec::new();
                    if let Some(ca) = current_amt {
                        if ca > 0.0 && settled_total > ca * 0.8 {
                            yellow_reasons.push(format!(
                                "当前结算额已达合同当前金额的 {}%（阈值 80%）",
                                settled_ratio_pct.unwrap_or(0.0)
                            ));
                        }
                    }
                    if let Some(ma) = main_amt {
                        if ma > 0.0 && supplement_total > ma * 1.1 {
                            yellow_reasons.push(format!(
                                "补充协议累计已达主合同金额的 {}%（阈值 110%）",
                                supplement_ratio_pct.unwrap_or(0.0)
                            ));
                        }
                    }
                    if !yellow_reasons.is_empty() {
                        (Some("YELLOW"), yellow_reasons)
                    } else {
                        (None, Vec::new())
                    }
                };

                if let Some(lvl) = level {
                    amount_alerts.push(json!({
                        "contractId": root.id,
                        "code": root.code,
                        "name": root.name,
                        "level": lvl,
                        "reasons": reasons,
                        "settledRatioPct": settled_ratio_pct,
                        "supplementRatioPct": supplement_ratio_pct,
                        "currentAmount": current_amt,
                        "settledTotal": calc_round4(Some(settled_total)),
                    }));
                }
            }

            if let Some(&pay_ratio) = ratio_by_c.get(root_id) {
                if !pay_ratio.is_finite() || pay_ratio <= 0.0 || settled_total <= 0.0 {
                    continue;
                }
                let limit = calc_round4(Some(settled_total * pay_ratio));
                if paid_total > limit {
                    payment_ratio_alerts.push(json!({
                        "contractId": root.id,
                        "code": root.code,
                        "name": root.name,
                        "payRatio": pay_ratio,
                        "settledTotal": calc_round4(Some(settled_total)),
                        "paidTotal": calc_round4(Some(paid_total)),
                        "limit": limit,
                        "paidRatioPct": calc_round2(Some(paid_total / settled_total * 100.0)),
                        "reason": format!("开累付款 {} 超出上限 {}", calc_round2(Some(paid_total)), calc_round2(Some(limit))),
                    }));
                }
            }
        }

        amount_alerts.sort_by(|a, b| {
            let ra = if a["level"] == "RED" { 0 } else { 1 };
            let rb = if b["level"] == "RED" { 0 } else { 1 };
            ra.cmp(&rb).then_with(|| {
                let sa = a["settledRatioPct"].as_f64().unwrap_or(-1.0);
                let sb = b["settledRatioPct"].as_f64().unwrap_or(-1.0);
                sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
            })
        });
        payment_ratio_alerts.sort_by(|a, b| {
            let da = a["paidTotal"].as_f64().unwrap_or(0.0) - a["limit"].as_f64().unwrap_or(0.0);
            let db = b["paidTotal"].as_f64().unwrap_or(0.0) - b["limit"].as_f64().unwrap_or(0.0);
            db.partial_cmp(&da).unwrap_or(std::cmp::Ordering::Equal)
        });

        let amount_alert_total = amount_alerts.len();
        let payment_ratio_alert_total = payment_ratio_alerts.len();
        amount_alerts.truncate(20);
        payment_ratio_alerts.truncate(20);

        Ok(json!({
            "pendingInvoices": pending_invoices,
            "amountAlerts": amount_alerts,
            "amountAlertTotal": amount_alert_total,
            "paymentRatioAlerts": payment_ratio_alerts,
            "paymentRatioAlertTotal": payment_ratio_alert_total,
        }))
    }

    pub async fn dashboard_todos(
        &self,
        project_id: &str,
        _user_id: &str,
        permissions: &[String],
        is_super_admin: bool,
    ) -> DomainResult<Value> {
        let perm_set: HashSet<&str> = permissions.iter().map(|s| s.as_str()).collect();
        let allowed = |p: &str| is_super_admin || perm_set.contains("*") || perm_set.contains(p);

        let categories: &[(&str, &str, &str)] = &[
            ("CONTRACT_DRAFT", "合同起草", "contract:view"),
            ("CONTRACT_SIGN", "合同待签章", "contract:view"),
            ("SETTLEMENT_DRAFT", "结算单待提交", "settlement:view"),
            ("FINAL_SETTLEMENT", "总结算单待办理", "settlement:view"),
            ("PAYMENT_PROCEDURE", "付款手续待编制", "payment:view"),
            ("INVOICE_VERIFY", "待查验发票", "invoice:view"),
            ("OVERDUE_INTEREST", "逾期利息待对账", "finance:view"),
            ("PROCUREMENT_TODO", "采购待编制", "procurement:view"),
            ("OVERDUE_MILESTONE", "履约节点逾期", "contract:view"),
        ];

        let mut groups = Vec::new();
        let now = now_ms();
        let two_hours_ago = now - 2 * 3600 * 1000;
        let today_midnight = Local::now()
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .and_then(|ndt| ndt.and_local_timezone(Local).single())
            .map(|dt| dt.timestamp_millis())
            .unwrap_or_else(|| {
                Utc::now()
                    .date_naive()
                    .and_hms_opt(0, 0, 0)
                    .map(|ndt| Utc.from_utc_datetime(&ndt).timestamp_millis())
                    .unwrap_or(now)
            });

        for (key, label, perm) in categories {
            if !allowed(perm) {
                continue;
            }
            let (count, items) = match *key {
                "CONTRACT_DRAFT" => {
                    let cnt: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM contracts WHERE project_id = ? AND deleted = 0 AND status = 'DRAFT' AND created_at <= ?",
                    )
                    .bind(project_id)
                    .bind(two_hours_ago)
                    .fetch_one(&self.pool)
                    .await
                    .unwrap_or(0);
                    let rows = sqlx::query(
                        "SELECT id, COALESCE(code, contract_code, '') AS code, name, created_at FROM contracts WHERE project_id = ? AND deleted = 0 AND status = 'DRAFT' AND created_at <= ? ORDER BY created_at ASC LIMIT 8",
                    )
                    .bind(project_id)
                    .bind(two_hours_ago)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    let list = rows
                        .into_iter()
                        .map(|r| {
                            let id: String = r.try_get("id").unwrap_or_default();
                            let cat_ms: i64 = r.try_get("created_at").unwrap_or(now);
                            let name_val: String = r.try_get("name").unwrap_or_default();
                            let title = if name_val.trim().is_empty() {
                                "未命名合同".to_string()
                            } else {
                                name_val
                            };
                            json!({
                                "key": format!("contract:{}:overdue", id),
                                "title": title,
                                "code": r.try_get::<String, _>("code").unwrap_or_default(),
                                "level": "RED",
                                "hint": format!("创建于 {}，已超时", fmt_ms(cat_ms)),
                                "target": { "path": "/contract/draft", "editor": id },
                            })
                        })
                        .collect();
                    (cnt, list)
                }
                "CONTRACT_SIGN" => {
                    let cnt: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM contracts WHERE project_id = ? AND deleted = 0 AND archived_at IS NULL AND status = 'APPROVING'",
                    )
                    .bind(project_id)
                    .fetch_one(&self.pool)
                    .await
                    .unwrap_or(0);
                    let rows = sqlx::query(
                        "SELECT id, COALESCE(code, contract_code, '') AS code, name FROM contracts WHERE project_id = ? AND deleted = 0 AND archived_at IS NULL AND status = 'APPROVING' ORDER BY created_at ASC LIMIT 8",
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    let list = rows
                        .into_iter()
                        .map(|r| {
                            let id: String = r.try_get("id").unwrap_or_default();
                            let name_val: String = r.try_get("name").unwrap_or_default();
                            let title = if name_val.trim().is_empty() {
                                "未命名合同".to_string()
                            } else {
                                name_val
                            };
                            json!({
                                "key": format!("contract:{}:sign", id),
                                "title": title,
                                "code": r.try_get::<String, _>("code").unwrap_or_default(),
                                "level": "AMBER",
                                "target": { "path": "/contract/query", "editor": id },
                            })
                        })
                        .collect();
                    (cnt, list)
                }
                "SETTLEMENT_DRAFT" => {
                    let cnt: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM settlements WHERE project_id = ? AND deleted = 0 AND status_code = 'DRAFT'",
                    )
                    .bind(project_id)
                    .fetch_one(&self.pool)
                    .await
                    .unwrap_or(0);
                    let rows = sqlx::query(
                        "SELECT s.id, COALESCE(s.code, '') AS code, c.name AS contract_name FROM settlements s LEFT JOIN contracts c ON c.id = s.contract_id WHERE s.project_id = ? AND s.deleted = 0 AND s.status_code = 'DRAFT' ORDER BY s.created_at ASC LIMIT 8",
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    let list = rows
                        .into_iter()
                        .map(|r| {
                            let id: String = r.try_get("id").unwrap_or_default();
                            let cname: Option<String> = r.try_get("contract_name").ok().flatten();
                            json!({
                                "key": format!("settlement:{}:draft", id),
                                "title": cname.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "结算单".to_string()),
                                "code": r.try_get::<String, _>("code").unwrap_or_default(),
                                "level": "AMBER",
                                "target": { "path": "/settlement/order", "editor": id },
                            })
                        })
                        .collect();
                    (cnt, list)
                }
                "FINAL_SETTLEMENT" => {
                    let cnt: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM final_settlements WHERE project_id = ? AND deleted = 0 AND COALESCE(status_code, '') <> 'SETTLED'",
                    )
                    .bind(project_id)
                    .fetch_one(&self.pool)
                    .await
                    .unwrap_or(0);
                    let rows = sqlx::query(
                        "SELECT f.id, COALESCE(f.code, '') AS code, c.name AS contract_name FROM final_settlements f LEFT JOIN contracts c ON c.id = f.contract_id WHERE f.project_id = ? AND f.deleted = 0 AND COALESCE(f.status_code, '') <> 'SETTLED' ORDER BY f.created_at ASC LIMIT 8",
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    let list = rows
                        .into_iter()
                        .map(|r| {
                            let id: String = r.try_get("id").unwrap_or_default();
                            let cname: Option<String> = r.try_get("contract_name").ok().flatten();
                            json!({
                                "key": format!("final-settlement:{}", id),
                                "title": cname.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "总结算单".to_string()),
                                "code": r.try_get::<String, _>("code").unwrap_or_default(),
                                "level": "AMBER",
                                "target": { "path": "/settlement/final-settlement", "editor": id },
                            })
                        })
                        .collect();
                    (cnt, list)
                }
                "PAYMENT_PROCEDURE" => {
                    let cnt: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM payment_procedures WHERE project_id = ? AND deleted = 0 AND pay_date IS NULL",
                    )
                    .bind(project_id)
                    .fetch_one(&self.pool)
                    .await
                    .unwrap_or(0);
                    let rows = sqlx::query(
                        "SELECT p.id, COALESCE(p.code, '') AS code, c.name AS contract_name FROM payment_procedures p LEFT JOIN contracts c ON c.id = p.contract_id WHERE p.project_id = ? AND p.deleted = 0 AND p.pay_date IS NULL ORDER BY p.created_at ASC LIMIT 8",
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    let list = rows
                        .into_iter()
                        .map(|r| {
                            let id: String = r.try_get("id").unwrap_or_default();
                            let cname: Option<String> = r.try_get("contract_name").ok().flatten();
                            json!({
                                "key": format!("payment-procedure:{}", id),
                                "title": cname.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "付款手续".to_string()),
                                "code": r.try_get::<String, _>("code").unwrap_or_default(),
                                "level": "INFO",
                                "target": { "path": "/settlement/payment-procedure", "editor": id },
                            })
                        })
                        .collect();
                    (cnt, list)
                }
                "INVOICE_VERIFY" => {
                    let cnt: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM invoices WHERE project_id = ? AND deleted = 0 AND status_code = 'WAIT_VERIFY'",
                    )
                    .bind(project_id)
                    .fetch_one(&self.pool)
                    .await
                    .unwrap_or(0);
                    let rows = sqlx::query(
                        "SELECT id, COALESCE(invoice_no, '') AS invoice_no, issuer FROM invoices WHERE project_id = ? AND deleted = 0 AND status_code = 'WAIT_VERIFY' ORDER BY created_at ASC LIMIT 8",
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    let list = rows
                        .into_iter()
                        .map(|r| {
                            let id: String = r.try_get("id").unwrap_or_default();
                            let issuer: Option<String> = r.try_get("issuer").ok().flatten();
                            json!({
                                "key": format!("invoice:{}:verify", id),
                                "title": issuer.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "发票".to_string()),
                                "code": r.try_get::<String, _>("invoice_no").unwrap_or_default(),
                                "level": "AMBER",
                                "target": { "path": "/invoice", "editor": id },
                            })
                        })
                        .collect();
                    (cnt, list)
                }
                "OVERDUE_INTEREST" => {
                    let cnt: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM overdue_payables op INNER JOIN contracts c ON c.id = op.contract_id WHERE c.project_id = ? AND c.deleted = 0 AND c.archived_at IS NULL AND op.deleted = 0 AND op.waived = 0 AND op.overdue_interest > 0",
                    )
                    .bind(project_id)
                    .fetch_one(&self.pool)
                    .await
                    .unwrap_or(0);
                    let rows = sqlx::query(
                        "SELECT op.id, COALESCE(op.settlement_month, '') AS settlement_month, COALESCE(op.period_seq, 1) AS period_seq, COALESCE(op.payable_amount, 0) AS payable_amount, COALESCE(op.overdue_interest, 0) AS overdue_interest FROM overdue_payables op INNER JOIN contracts c ON c.id = op.contract_id WHERE c.project_id = ? AND c.deleted = 0 AND c.archived_at IS NULL AND op.deleted = 0 AND op.waived = 0 AND op.overdue_interest > 0 ORDER BY op.settlement_month ASC, op.period_seq ASC LIMIT 8",
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    let list = rows
                        .into_iter()
                        .map(|r| {
                            let id: String = r.try_get("id").unwrap_or_default();
                            let sm: String = r.try_get("settlement_month").unwrap_or_default();
                            let seq: i64 = r.try_get("period_seq").unwrap_or(1);
                            let pay_amt: f64 = r.try_get("payable_amount").unwrap_or(0.0);
                            let ov_int: f64 = r.try_get("overdue_interest").unwrap_or(0.0);
                            json!({
                                "key": format!("overdue:{}", id),
                                "title": format!("{} 第 {} 期逾期利息待对账", sm, seq).trim().to_string(),
                                "code": "",
                                "level": "AMBER",
                                "hint": format!("应付款 {} · 逾期利息 {}", pay_amt, ov_int),
                                "target": { "path": "/settlement/overdue" },
                            })
                        })
                        .collect();
                    (cnt, list)
                }
                "PROCUREMENT_TODO" => {
                    let cnt: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM procurement_tasks WHERE project_id = ? AND deleted = 0 AND status IN ('NOT_STARTED', 'LIST_EDITING')",
                    )
                    .bind(project_id)
                    .fetch_one(&self.pool)
                    .await
                    .unwrap_or(0);
                    let rows = sqlx::query(
                        "SELECT id, task_no, content FROM procurement_tasks WHERE project_id = ? AND deleted = 0 AND status IN ('NOT_STARTED', 'LIST_EDITING') ORDER BY created_at ASC LIMIT 8",
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    let list = rows
                        .into_iter()
                        .map(|r| {
                            let id: String = r.try_get("id").unwrap_or_default();
                            let content: String = r.try_get("content").unwrap_or_default();
                            let title = if content.trim().is_empty() {
                                "采购任务".to_string()
                            } else {
                                content
                            };
                            json!({
                                "key": format!("procurement:{}", id),
                                "title": title,
                                "code": r.try_get::<String, _>("task_no").unwrap_or_default(),
                                "level": "INFO",
                                "target": { "path": "/procurement/initiate", "editor": id },
                            })
                        })
                        .collect();
                    (cnt, list)
                }
                "OVERDUE_MILESTONE" => {
                    let cnt: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM contract_fulfillments cf INNER JOIN contracts c ON c.id = cf.contract_id WHERE cf.project_id = ? AND cf.deleted = 0 AND c.deleted = 0 AND c.archived_at IS NULL AND COALESCE(cf.status_code, '') NOT IN ('DONE', 'SKIPPED') AND cf.plan_date IS NOT NULL AND cf.plan_date < ?",
                    )
                    .bind(project_id)
                    .bind(today_midnight)
                    .fetch_one(&self.pool)
                    .await
                    .unwrap_or(0);
                    let rows = sqlx::query(
                        "SELECT cf.id, cf.name, cf.plan_date, c.id AS contract_id, COALESCE(c.code, c.contract_code, '') AS contract_code, COALESCE(c.name, '') AS contract_name FROM contract_fulfillments cf INNER JOIN contracts c ON c.id = cf.contract_id WHERE cf.project_id = ? AND cf.deleted = 0 AND c.deleted = 0 AND c.archived_at IS NULL AND COALESCE(cf.status_code, '') NOT IN ('DONE', 'SKIPPED') AND cf.plan_date IS NOT NULL AND cf.plan_date < ? ORDER BY cf.plan_date ASC LIMIT 8",
                    )
                    .bind(project_id)
                    .bind(today_midnight)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    let list = rows
                        .into_iter()
                        .map(|r| {
                            let id: String = r.try_get("id").unwrap_or_default();
                            let mname: String = r.try_get("name").unwrap_or_default();
                            let cid: String = r.try_get("contract_id").unwrap_or_default();
                            let ccode: String = r.try_get("contract_code").unwrap_or_default();
                            let cname: String = r.try_get("contract_name").unwrap_or_default();
                            let pd: Option<i64> = r.try_get("plan_date").ok().flatten();
                            let pd_str = pd
                                .and_then(chrono::DateTime::from_timestamp_millis)
                                .map(|dt| dt.format("%Y-%m-%d").to_string())
                                .unwrap_or_else(|| "未定".to_string());
                            let prefix = if !cname.trim().is_empty() { &cname } else { &ccode };
                            json!({
                                "key": format!("milestone:{}:overdue", id),
                                "title": format!("{} · {}", prefix, mname),
                                "code": ccode,
                                "level": "RED",
                                "hint": format!("计划日期 {}，已逾期", pd_str),
                                "target": { "path": "/contract/query", "editor": cid },
                            })
                        })
                        .collect();
                    (cnt, list)
                }
                _ => (0, Vec::new()),
            };

            groups.push(json!({
                "key": key,
                "label": label,
                "count": count,
                "items": items,
            }));
        }

        let total: i64 = groups
            .iter()
            .filter_map(|g| g.get("count").and_then(|v| v.as_i64()))
            .sum();

        Ok(json!({
            "generatedAt": fmt_ms(now),
            "total": total,
            "groups": groups,
        }))
    }
}

impl DashboardRepo for LocalStore {
    async fn overview(&self, project_id: &str) -> DomainResult<Value> {
        self.dashboard_overview(project_id).await
    }
    async fn trend(&self, project_id: &str) -> DomainResult<Vec<Value>> {
        self.dashboard_trend(project_id).await
    }
    async fn contract_type(&self, project_id: &str) -> DomainResult<Vec<Value>> {
        self.dashboard_contract_type(project_id).await
    }
    async fn invoice_stats(&self, project_id: &str) -> DomainResult<Value> {
        self.dashboard_invoice_stats(project_id).await
    }
    async fn reminders(&self, project_id: &str) -> DomainResult<Value> {
        self.dashboard_reminders(project_id).await
    }
}
