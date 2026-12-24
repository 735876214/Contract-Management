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

mod params;
mod factoring;
mod overdue;
mod overdue_payments;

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
