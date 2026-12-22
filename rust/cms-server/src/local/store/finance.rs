//! 本地资金费用台账（合同资金参数、保理费用、逾期利息主子表）。

use super::migrations_batch3::*;
use super::*;
use crate::local::ooxml;
use chrono::{Datelike, Duration, Local, NaiveDate};
use cms_domain::entities::{FactoringCost, OverduePayable, OverduePayment};
use cms_domain::ports::FinanceRepo;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Copy)]
pub(crate) struct PayTranche {
    pub ratio: f64,
    pub plus_months: i32,
    pub day: i64,
}

pub(crate) fn mode_tranches(mode: Option<&str>) -> Option<Vec<PayTranche>> {
    match mode.unwrap_or("") {
        "100" => Some(vec![PayTranche {
            ratio: 1.0,
            plus_months: 1,
            day: 25,
        }]),
        "3382" => Some(vec![
            PayTranche {
                ratio: 0.8,
                plus_months: 3,
                day: 25,
            },
            PayTranche {
                ratio: 0.2,
                plus_months: 6,
                day: 25,
            },
        ]),
        "M65_1" => Some(vec![PayTranche {
            ratio: 0.65,
            plus_months: 1,
            day: 30,
        }]),
        "M65_3" => Some(vec![
            PayTranche {
                ratio: 0.2,
                plus_months: 1,
                day: 30,
            },
            PayTranche {
                ratio: 0.2,
                plus_months: 2,
                day: 30,
            },
            PayTranche {
                ratio: 0.25,
                plus_months: 3,
                day: 30,
            },
        ]),
        _ => None,
    }
}

pub(crate) fn payment_mode_label(mode: &str) -> &'static str {
    match mode {
        "100" => "次月 25 日前支付 100%",
        "3382" => "第 3 个月内支付 80%，第 6 个月支付剩余（合计 100%）",
        "M65_1" => "月度结算：次月 30 日前支付 65%",
        "M65_3" => "月度结算：次月 20% + 次次月 20% + 次次次月 25%（合计 65%）",
        _ => "",
    }
}

pub(crate) fn payment_mode_violation(mode: Option<&str>) -> Option<String> {
    let Some(m) = mode.map(str::trim).filter(|s| !s.is_empty()) else {
        return None;
    };
    if matches!(m, "100" | "3382" | "M65_1" | "M65_3" | "CUSTOM") {
        None
    } else {
        Some(format!(
            "付款安排「{}」不在可选范围内，请选择：100、3382、M65_1、M65_3、CUSTOM",
            m
        ))
    }
}

pub(crate) fn all_payment_modes_json() -> Value {
    let defs = ["100", "3382", "M65_1", "M65_3"];
    let arr: Vec<Value> = defs
        .iter()
        .map(|m| {
            let tranches: Vec<Value> = mode_tranches(Some(m))
                .unwrap_or_default()
                .into_iter()
                .map(|t| {
                    json!({
                        "ratio": t.ratio,
                        "plusMonths": t.plus_months,
                        "day": t.day,
                    })
                })
                .collect();
            json!({
                "mode": m,
                "label": payment_mode_label(m),
                "tranches": tranches,
            })
        })
        .collect();
    Value::Array(arr)
}

/// US DAYS360 计算两日期间天数（每月 30 天、每年 360 天）
pub(crate) fn days360(start: NaiveDate, end: NaiveDate) -> i64 {
    let y1 = start.year();
    let y2 = end.year();
    let m1 = start.month() as i64;
    let m2 = end.month() as i64;
    let mut d1 = start.day() as i64;
    let mut d2 = end.day() as i64;

    let is_last_feb = start.month() == 2 && start.day() == days_in_month(y1, 2);
    if is_last_feb || d1 == 31 {
        d1 = 30;
    }
    if d2 == 31 && d1 >= 30 {
        d2 = 30;
    }
    ((y2 - y1) as i64) * 360 + (m2 - m1) * 30 + (d2 - d1)
}

pub(crate) fn payable_date_of(settlement_month: &str, plus_months: i32, day: i64) -> Option<NaiveDate> {
    let ym = parse_year_month_strict(settlement_month)?;
    let y: i32 = ym[..4].parse().ok()?;
    let m: i32 = ym[5..7].parse().ok()?;
    let total_m = y * 12 + (m - 1) + plus_months;
    let ty = total_m.div_euclid(12);
    let tm = (total_m.rem_euclid(12) + 1) as u32;
    let first = NaiveDate::from_ymd_opt(ty, tm, 1)?;
    Some(first + Duration::days(day - 1))
}

fn fmt_naive_rfc3339(d: NaiveDate) -> String {
    format!("{}T00:00:00.000Z", d.format("%Y-%m-%d"))
}

fn slice_by_query<T: Clone>(rows: &[T], query: &HashMap<String, String>) -> Vec<T> {
    let page_raw = query.get("page").and_then(|s| s.trim().parse::<usize>().ok());
    let size_raw = query
        .get("pageSize")
        .and_then(|s| s.trim().parse::<usize>().ok());
    match (page_raw, size_raw) {
        (None, None) => rows.to_vec(),
        _ => {
            let page = page_raw.filter(|&p| p >= 1).unwrap_or(1);
            let size = size_raw.filter(|&s| s >= 1).unwrap_or(20).min(500);
            let skip = (page - 1).saturating_mul(size);
            rows.iter().skip(skip).take(size).cloned().collect()
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct PayableCalcInput {
    pub id: Option<String>,
    pub settlement_month: String,
    pub period_seq: i64,
    pub material_amount: Option<f64>,
    pub payment_ratio: Option<f64>,
    pub payable_date: Option<String>,
    pub waived: bool,
    pub prev_cumulative: Option<f64>,
    pub remark: Option<String>,
    pub is_settlement_period: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PaymentCalcInput {
    pub id: Option<String>,
    pub payment_date: String,
    pub payment_amount: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct ChunkDerived {
    pub payment_id: Option<String>,
    pub payment_date: String,
    pub amount: f64,
    pub overdue_days: i64,
    pub interest: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct PayableDerived {
    pub payable_amount: Option<f64>,
    pub overdue_start_date: Option<String>,
    pub interest_amount: Option<f64>,
    pub overdue_days: Option<i64>,
    pub overdue_interest: Option<f64>,
    pub paid_amount: f64,
    pub remaining: f64,
    pub chunks: Vec<ChunkDerived>,
}

impl Default for PayableDerived {
    fn default() -> Self {
        Self {
            payable_amount: None,
            overdue_start_date: None,
            interest_amount: None,
            overdue_days: None,
            overdue_interest: None,
            paid_amount: 0.0,
            remaining: 0.0,
            chunks: vec![],
        }
    }
}

struct CalcEntry {
    src_idx: usize,
    month: String,
    period_seq: i64,
    payable_amount: f64,
    overdue_start: NaiveDate,
    remaining: f64,
    paid: f64,
    chunks: Vec<(Option<String>, NaiveDate, f64)>,
}

#[derive(Debug, Clone)]
pub(crate) struct OverdueStatsVal {
    pub total_material: f64,
    pub total_payment: f64,
    pub current_cumulative: f64,
    pub cumulative_by_month: BTreeMap<String, f64>,
    pub current_month: String,
    pub prev_cumulative: f64,
    pub current_settlement: f64,
    pub cap_ratio: f64,
    pub cap_amount: f64,
    pub cap_usage: f64,
    pub interest_ratio: f64,
}

impl OverdueStatsVal {
    pub fn to_json(&self) -> Value {
        json!({
            "totalMaterial": self.total_material,
            "totalPayment": self.total_payment,
            "currentCumulative": self.current_cumulative,
            "cumulativeByMonth": self.cumulative_by_month,
            "currentMonth": self.current_month,
            "prevCumulative": self.prev_cumulative,
            "currentSettlement": self.current_settlement,
            "totalInterest": self.current_cumulative,
            "capRatio": self.cap_ratio,
            "capAmount": self.cap_amount,
            "capUsage": self.cap_usage,
            "interestRatio": self.interest_ratio,
        })
    }
}

pub(crate) fn summarize_overdue_rows(
    rows: &[(String, Option<f64>, bool, Option<f64>, f64)],
    total_payment: f64,
    cap_ratio: f64,
) -> OverdueStatsVal {
    let total_material = round2(
        rows.iter()
            .filter_map(|(_, mat, _, _, _)| mat.filter(|v| v.is_finite()))
            .sum(),
    );
    let total_payment = round2(if total_payment.is_finite() {
        total_payment
    } else {
        0.0
    });

    let month_of = |s: &str| canonical_month_key(Some(s)).unwrap_or_default();
    let mut months: Vec<String> = rows
        .iter()
        .map(|(m, _, _, _, _)| month_of(m))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    months.sort_by(|a, b| compare_month_asc_empty_first(a, b));

    let mut interest_by_month: HashMap<String, f64> = HashMap::new();
    for (m, _, waived, _, interest) in rows {
        let mk = month_of(m);
        let add = if *waived { 0.0 } else { round2(*interest) };
        let prev = interest_by_month.get(&mk).copied().unwrap_or(0.0);
        interest_by_month.insert(mk, round2(prev + add));
    }

    let mut cumulative_by_month = BTreeMap::new();
    let mut cum = 0.0;
    for m in &months {
        cum = round2(cum + interest_by_month.get(m).copied().unwrap_or(0.0));
        cumulative_by_month.insert(m.clone(), cum);
    }

    let current_month = months.last().cloned().unwrap_or_default();
    let current_cumulative = if current_month.is_empty() {
        0.0
    } else {
        cumulative_by_month
            .get(&current_month)
            .copied()
            .unwrap_or(0.0)
    };

    let manual_prev = rows
        .iter()
        .find(|(m, _, _, _, _)| month_of(m) == current_month)
        .and_then(|(_, _, _, prev_c, _)| prev_c.filter(|v| v.is_finite()));
    let prev_month_cum = months
        .iter()
        .filter(|m| compare_month_asc_empty_first(m, &current_month) == std::cmp::Ordering::Less)
        .last()
        .and_then(|m| cumulative_by_month.get(m).copied())
        .unwrap_or(0.0);
    let prev_cumulative = round2(manual_prev.unwrap_or(prev_month_cum));
    let current_settlement = round2(current_cumulative - prev_cumulative);

    let ratio = if cap_ratio.is_finite() { cap_ratio } else { 0.0 };
    let cap_amount = round2(total_material * ratio);
    let cap_usage = if cap_amount != 0.0 {
        round2((current_cumulative / cap_amount) * 100.0)
    } else {
        0.0
    };
    let interest_ratio = if total_material != 0.0 {
        round2((current_cumulative / total_material) * 100.0)
    } else {
        0.0
    };

    OverdueStatsVal {
        total_material,
        total_payment,
        current_cumulative,
        cumulative_by_month,
        current_month,
        prev_cumulative,
        current_settlement,
        cap_ratio: ratio,
        cap_amount,
        cap_usage,
        interest_ratio,
    }
}

pub(crate) fn recalculate_payables(
    payables: &[PayableCalcInput],
    payments: &[PaymentCalcInput],
    monthly_rate: f64,
    grace_days: i64,
    as_of: NaiveDate,
    interest_cap_ratio: f64,
) -> (BTreeMap<usize, PayableDerived>, OverdueStatsVal) {
    let rate = if monthly_rate.is_finite() {
        monthly_rate
    } else {
        0.0
    };

    let mut entries: Vec<CalcEntry> = Vec::new();
    for (idx, p) in payables.iter().enumerate() {
        let material = p.material_amount.filter(|v| v.is_finite()).unwrap_or(0.0);
        if material <= 0.0 {
            continue;
        }
        let payable_amount = round2(material);
        let Some(p_date) = p.payable_date.as_deref().and_then(parse_date_naive) else {
            continue;
        };
        let Some(overdue_start) = p_date.checked_add_signed(Duration::days(grace_days + 1)) else {
            continue;
        };
        entries.push(CalcEntry {
            src_idx: idx,
            month: p.settlement_month.clone(),
            period_seq: p.period_seq.max(1),
            payable_amount,
            overdue_start,
            remaining: payable_amount,
            paid: 0.0,
            chunks: vec![],
        });
    }

    entries.sort_by(|a, b| {
        a.overdue_start
            .cmp(&b.overdue_start)
            .then_with(|| a.month.cmp(&b.month))
            .then_with(|| a.period_seq.cmp(&b.period_seq))
            .then_with(|| a.src_idx.cmp(&b.src_idx))
    });

    let mut pay_list: Vec<(usize, Option<&str>, NaiveDate, f64)> = payments
        .iter()
        .enumerate()
        .filter_map(|(idx, p)| {
            if !p.payment_amount.is_finite() || p.payment_amount <= 0.0 {
                return None;
            }
            let d = parse_date_naive(&p.payment_date)?;
            Some((idx, p.id.as_deref(), d, p.payment_amount))
        })
        .collect();
    pay_list.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.0.cmp(&b.0)));

    for (_, pid, pay_date, amount) in &pay_list {
        let mut pay = *amount;
        // 1. 优先已逾期 (overdue_start <= pay_date)
        for e in entries.iter_mut() {
            if pay <= 0.0 {
                break;
            }
            if e.remaining > 0.0 && e.overdue_start <= *pay_date {
                let alloc = round2(pay.min(e.remaining));
                if alloc <= 0.0 {
                    continue;
                }
                e.remaining = round2(e.remaining - alloc);
                e.paid = round2(e.paid + alloc);
                e.chunks
                    .push((pid.map(|s| s.to_string()), *pay_date, alloc));
                pay = round2(pay - alloc);
            }
        }
        // 2. 再分配未到期 (overdue_start > pay_date)
        for e in entries.iter_mut() {
            if pay <= 0.0 {
                break;
            }
            if e.remaining > 0.0 && e.overdue_start > *pay_date {
                let alloc = round2(pay.min(e.remaining));
                if alloc <= 0.0 {
                    continue;
                }
                e.remaining = round2(e.remaining - alloc);
                e.paid = round2(e.paid + alloc);
                e.chunks
                    .push((pid.map(|s| s.to_string()), *pay_date, alloc));
                pay = round2(pay - alloc);
            }
        }
    }

    let mut derived: BTreeMap<usize, PayableDerived> = BTreeMap::new();
    for e in &entries {
        let mut chunks: Vec<ChunkDerived> = Vec::with_capacity(e.chunks.len());
        let mut paid_interest = 0.0;
        let mut max_chunk_days = 0i64;
        for (cid, pdate, camt) in &e.chunks {
            let days = days360(e.overdue_start, *pdate).max(0);
            let intr = round2((*camt * (days as f64) * rate) / 30.0);
            paid_interest += intr;
            if days > max_chunk_days {
                max_chunk_days = days;
            }
            chunks.push(ChunkDerived {
                payment_id: cid.clone(),
                payment_date: fmt_naive_rfc3339(*pdate),
                amount: *camt,
                overdue_days: days,
                interest: intr,
            });
        }
        let open_days = if e.remaining > 0.0 {
            days360(e.overdue_start, as_of).max(0)
        } else {
            0
        };
        let open_interest = if e.remaining > 0.0 {
            round2((e.remaining * (open_days as f64) * rate) / 30.0)
        } else {
            0.0
        };
        let overdue_days = max_chunk_days.max(open_days);
        let overdue_interest = round2(paid_interest + open_interest);

        derived.insert(
            e.src_idx,
            PayableDerived {
                payable_amount: Some(e.payable_amount),
                overdue_start_date: Some(fmt_naive_rfc3339(e.overdue_start)),
                interest_amount: Some(round2(e.paid + e.remaining)),
                overdue_days: Some(overdue_days),
                overdue_interest: Some(overdue_interest),
                paid_amount: e.paid,
                remaining: e.remaining,
                chunks,
            },
        );
    }

    let summary_rows: Vec<(String, Option<f64>, bool, Option<f64>, f64)> = payables
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let intr = if p.waived {
                0.0
            } else {
                derived
                    .get(&i)
                    .and_then(|d| d.overdue_interest)
                    .unwrap_or(0.0)
            };
            (
                p.settlement_month.clone(),
                p.material_amount,
                p.waived,
                p.prev_cumulative,
                intr,
            )
        })
        .collect();
    let total_pay_vals: Vec<f64> = pay_list.iter().map(|(_, _, _, a)| *a).collect();
    let total_payment = cms_calc::calc_sum_rounded(&total_pay_vals, 2);
    let stats = summarize_overdue_rows(&summary_rows, total_payment, interest_cap_ratio);

    (derived, stats)
}

#[derive(Debug, Clone)]
pub struct ContractFinanceParams {
    pub contract_id: String,
    pub contract_code: String,
    pub contract_name: String,
    pub supplier_name: String,
    pub project_name: String,
    pub archived_at: Option<String>,
    pub payment_mode: String,
    pub monthly_rate: f64,
    pub grace_days: i64,
    pub interest_cap_ratio: f64,
    pub mode_100_description: String,
    pub mode_3382_description: String,
    pub raw_monthly_rate: Option<f64>,
    pub raw_grace_days: Option<i64>,
    pub raw_interest_cap_ratio: Option<f64>,
    pub raw_payment_mode: Option<String>,
}

impl ContractFinanceParams {
    pub fn to_json(&self) -> Value {
        json!({
            "contractId": self.contract_id,
            "contractCode": self.contract_code,
            "contractName": self.contract_name,
            "supplierName": self.supplier_name,
            "projectName": self.project_name,
            "paymentMode": self.payment_mode,
            "monthlyRate": self.monthly_rate,
            "graceDays": self.grace_days,
            "interestCapRatio": self.interest_cap_ratio,
            "mode100Description": self.mode_100_description,
            "mode3382Description": self.mode_3382_description,
            "overrides": {
                "monthlyRate": self.raw_monthly_rate,
                "graceDays": self.raw_grace_days,
                "interestCapRatio": self.raw_interest_cap_ratio,
                "paymentMode": self.raw_payment_mode,
            },
        })
    }
}

impl LocalStore {
    async fn contract_scope_params(
        &self,
        contract_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<ContractFinanceParams> {
        let cid = contract_id.trim();
        if cid.is_empty() {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        let row = sqlx::query(
            "SELECT c.id, c.project_id, COALESCE(c.code, c.contract_code) AS code, c.name,
                    c.payment_mode, c.monthly_rate, c.grace_days, c.interest_cap_ratio, c.archived_at,
                    s.name AS supplier_name, p.name AS project_name
             FROM contracts c
             LEFT JOIN suppliers s ON s.id = c.supplier_id
             LEFT JOIN projects p ON p.id = c.project_id
             WHERE c.id = ? AND c.deleted = 0 LIMIT 1",
        )
        .bind(cid)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("合同不存在".into()))?;

        let c_pid: String = row.try_get("project_id").unwrap_or_default();
        if let Some(pid) = project_id {
            if c_pid != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }

        let def_rate_s = self
            .get_sys_param("finance.overdue.default_monthly_rate", "0.006")
            .await?;
        let def_grace_s = self
            .get_sys_param("finance.overdue.default_grace_days", "7")
            .await?;
        let def_cap_s = self
            .get_sys_param("finance.overdue.interest_cap_ratio", "0.05")
            .await?;
        let mode100 = self
            .get_sys_param("finance.payment.mode_100_description", "")
            .await?;
        let mode3382 = self
            .get_sys_param("finance.payment.mode_3382_description", "")
            .await?;

        let def_rate = cms_calc::calc_finite_or(&def_rate_s, 0.006);
        let def_grace = cms_calc::calc_finite_or(&def_grace_s, 7.0) as i64;
        let def_cap = cms_calc::calc_finite_or(&def_cap_s, 0.05);

        let raw_pm: Option<String> = row
            .try_get::<Option<String>, _>("payment_mode")
            .unwrap_or(None)
            .filter(|s| !s.is_empty());
        let raw_rate: Option<f64> = row
            .try_get::<Option<f64>, _>("monthly_rate")
            .unwrap_or(None)
            .filter(|v| v.is_finite());
        let raw_grace: Option<i64> = row.try_get("grace_days").unwrap_or(None);
        let raw_cap: Option<f64> = row
            .try_get::<Option<f64>, _>("interest_cap_ratio")
            .unwrap_or(None)
            .filter(|v| v.is_finite());

        Ok(ContractFinanceParams {
            contract_id: cid.to_string(),
            contract_code: row
                .try_get::<Option<String>, _>("code")
                .unwrap_or(None)
                .unwrap_or_default(),
            contract_name: row.try_get("name").unwrap_or_default(),
            supplier_name: row
                .try_get::<Option<String>, _>("supplier_name")
                .unwrap_or(None)
                .unwrap_or_default(),
            project_name: row
                .try_get::<Option<String>, _>("project_name")
                .unwrap_or(None)
                .unwrap_or_default(),
            archived_at: row.try_get("archived_at").unwrap_or(None),
            payment_mode: raw_pm.clone().unwrap_or_else(|| "100".to_string()),
            monthly_rate: raw_rate.unwrap_or(def_rate),
            grace_days: raw_grace.unwrap_or(def_grace),
            interest_cap_ratio: raw_cap.unwrap_or(def_cap),
            mode_100_description: mode100,
            mode_3382_description: mode3382,
            raw_monthly_rate: raw_rate,
            raw_grace_days: raw_grace,
            raw_interest_cap_ratio: raw_cap,
            raw_payment_mode: raw_pm,
        })
    }

    pub async fn get_contract_params(
        &self,
        project_id: &str,
        contract_id: &str,
    ) -> DomainResult<Value> {
        let p = self
            .contract_scope_params(contract_id, Some(project_id))
            .await?;
        Ok(p.to_json())
    }

    async fn sync_contract_pay_ratio(&self, contract_id: &str) -> DomainResult<()> {
        let row = sqlx::query(
            "SELECT c.exec_status, c.payment_mode, e.settlement_pay_ratio
             FROM contracts c
             LEFT JOIN contract_exts e ON e.contract_id = c.id
             WHERE c.id = ? AND c.deleted = 0 LIMIT 1",
        )
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(());
        };
        let exec_status: Option<String> = r.try_get("exec_status").unwrap_or(None);
        let payment_mode: Option<String> = r.try_get("payment_mode").unwrap_or(None);
        let custom_ratio: Option<f64> = r.try_get("settlement_pay_ratio").unwrap_or(None);

        let ratio = if exec_status.as_deref() == Some("DONE_SETTLED") {
            Some(1.0)
        } else if let Some(tranches) = mode_tranches(payment_mode.as_deref()) {
            let vals: Vec<f64> = tranches.iter().map(|t| t.ratio).collect();
            Some(cms_calc::calc_sum_rounded(&vals, 4))
        } else {
            custom_ratio.filter(|v| v.is_finite() && *v > 0.0)
        };

        if let Some(val) = ratio {
            let now = now_ms();
            let eid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO contract_exts (id, contract_id, current_pay_ratio, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(contract_id) DO UPDATE SET current_pay_ratio = excluded.current_pay_ratio, updated_at = excluded.updated_at",
            )
            .bind(&eid)
            .bind(contract_id)
            .bind(val)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(())
    }

    pub async fn update_contract_params(
        &self,
        project_id: &str,
        contract_id: &str,
        data: &Value,
    ) -> DomainResult<Value> {
        let before = self
            .contract_scope_params(contract_id, Some(project_id))
            .await?;
        if before.archived_at.is_some() {
            return Err(DomainError::BadRequest(
                "合同已归档，禁止修改资金参数".into(),
            ));
        }

        let pm_supplied = data.get("paymentMode").is_some();
        let next_pm = if pm_supplied {
            let s = opt_str(data, "paymentMode").filter(|x| !x.is_empty());
            if let Some(msg) = payment_mode_violation(s.as_deref()) {
                return Err(DomainError::BadRequest(msg));
            }
            s
        } else {
            before.raw_payment_mode.clone()
        };

        let mr_supplied = data.get("monthlyRate").is_some();
        let next_mr = if mr_supplied {
            let v = strict_finite_num(data.get("monthlyRate"), "月利率")?;
            if let Some(n) = v {
                if n <= 0.0 {
                    return Err(DomainError::BadRequest("月利率必须为正数".into()));
                }
            }
            v
        } else {
            before.raw_monthly_rate
        };

        let gd_supplied = data.get("graceDays").is_some();
        let next_gd = if gd_supplied {
            let v = strict_finite_num(data.get("graceDays"), "宽限期")?;
            match v {
                None => None,
                Some(n) if n.fract() == 0.0 && n >= 0.0 => Some(n as i64),
                _ => {
                    return Err(DomainError::BadRequest(
                        "宽限期必须为非负整数".into(),
                    ))
                }
            }
        } else {
            before.raw_grace_days
        };

        let cap_supplied = data.get("interestCapRatio").is_some();
        let next_cap = if cap_supplied {
            let v = strict_finite_num(data.get("interestCapRatio"), "利息上限比例")?;
            if let Some(n) = v {
                if n < 0.0 {
                    return Err(DomainError::BadRequest(
                        "利息上限比例必须为非负数".into(),
                    ));
                }
            }
            v
        } else {
            before.raw_interest_cap_ratio
        };

        let now = now_ms();
        sqlx::query(
            "UPDATE contracts SET payment_mode = ?, monthly_rate = ?, grace_days = ?, interest_cap_ratio = ?,
             version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(&next_pm)
        .bind(next_mr)
        .bind(next_gd)
        .bind(next_cap)
        .bind(now)
        .bind(contract_id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        if mr_supplied || gd_supplied || pm_supplied {
            self.recalc_overdue(contract_id).await?;
            self.sync_ledger_by_contract(contract_id).await?;
        }
        if pm_supplied {
            self.sync_contract_pay_ratio(contract_id).await?;
        }

        self.get_contract_params(project_id, contract_id).await
    }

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

    // ==================== 逾期利息台账 ====================

    async fn load_overdue_tables(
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

    fn to_calc_inputs(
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

    fn apply_derived_to_payable(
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

        let max_seq: Option<i64> = sqlx::query_scalar(
            "SELECT MAX(period_seq) FROM overdue_payables WHERE contract_id = ? AND settlement_month = ? AND deleted = 0",
        )
        .bind(&contract_id)
        .bind(&settlement_month)
        .fetch_optional(&self.pool)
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
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            created_ids.push(id);
        }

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

impl FinanceRepo for LocalStore {
    async fn list_factoring_costs(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        query: &HashMap<String, String>,
    ) -> DomainResult<(Vec<FactoringCost>, Value)> {
        let (head, list, total, totals) = self
            .list_factoring_costs_full(project_id, contract_id, query)
            .await?;
        Ok((
            list,
            json!({ "contract": head, "total": total, "totals": totals }),
        ))
    }

    async fn list_overdue_payables(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        query: &HashMap<String, String>,
    ) -> DomainResult<(Vec<OverduePayable>, Value)> {
        let (head, list, total, stats) = self
            .list_overdue_payables_full(project_id, contract_id, query)
            .await?;
        Ok((
            list,
            json!({ "contract": head, "total": total, "stats": stats }),
        ))
    }

    async fn list_overdue_payments(
        &self,
        project_id: &str,
        contract_id: &str,
    ) -> DomainResult<Vec<OverduePayment>> {
        let (_, list) = self
            .list_overdue_payments_full(project_id, contract_id)
            .await?;
        Ok(list)
    }
}
