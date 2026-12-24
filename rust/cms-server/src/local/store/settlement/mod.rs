//! 本地结算单、清单明细、月度自动生成与结算台账（含合规性检查表、导入/导出）。

use super::migrations_batch2::*;
use super::*;
use crate::local::ooxml;
use serde_json::json;
use std::collections::{BTreeSet, HashMap, HashSet};

const SETTLEMENT_STATUS_CHAIN: [&str; 6] =
    ["DRAFT", "PENDING", "CONFIRMED", "INVOICED", "PAID", "DONE"];

const READONLY_LEDGER_FIELDS: [&str; 8] = [
    "factoringDiscount",
    "overdueInterest",
    "monthSettleAmount",
    "settleCount",
    "yearSettleAmount",
    "cumPurchaseAmount",
    "startSettleAmount",
    "monthActualPurchase",
];

pub(crate) fn row_to_settlement_item(r: &SqliteRow) -> DomainResult<SettlementItem> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    Ok(SettlementItem {
        id: r.try_get("id").map_err(db_err)?,
        settlement_id: r.try_get("settlement_id").map_err(db_err)?,
        material_base_id: r.try_get("material_base_id").map_err(db_err)?,
        qty: r.try_get("qty").ok().flatten(),
        price_before_tax: r.try_get("price_before_tax").ok().flatten(),
        tax_rate_pct: r.try_get("tax_rate_pct").ok().flatten(),
        price_with_tax: r.try_get("price_with_tax").ok().flatten(),
        total_with_tax: r.try_get("total_with_tax").ok().flatten(),
        remark: r.try_get("remark").ok().flatten(),
        sort_order: r.try_get("sort_order").unwrap_or(0),
        created_at: fmt_ms(created),
        version: r.try_get("version").unwrap_or(0),
        material_base: None,
    })
}

pub(crate) fn row_to_settlement(r: &SqliteRow) -> DomainResult<Settlement> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(Settlement {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").ok().flatten(),
        code: r.try_get("code").ok().flatten(),
        type_code: r.try_get("type_code").ok().flatten(),
        amount: r.try_get("amount").ok().flatten(),
        deduct_amount: r.try_get("deduct_amount").ok().flatten(),
        actual_amount: r.try_get("actual_amount").ok().flatten(),
        settle_date: r.try_get("settle_date").ok().flatten(),
        status_code: r.try_get("status_code").ok().flatten(),
        remark: r.try_get("remark").ok().flatten(),
        created_at: fmt_ms(created),
        version: r.try_get("version").map_err(db_err)?,
        updated_at: fmt_ms(updated),
        contract: None,
        items: None,
        ledger_entry: None,
        receipt_orders: None,
        invoices: None,
        over_amount_warning: None,
        over_qty_warning: None,
    })
}

pub(crate) fn row_to_settlement_ledger(r: &SqliteRow) -> DomainResult<SettlementLedger> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(SettlementLedger {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").ok().flatten(),
        settlement_id: r.try_get("settlement_id").ok().flatten(),
        settle_month: r.try_get("settle_month").ok().flatten(),
        month_settle_amount: r.try_get("month_settle_amount").ok().flatten(),
        month_invoice_amount: r.try_get("month_invoice_amount").ok().flatten(),
        settle_count: r.try_get("settle_count").ok().flatten(),
        year_settle_amount: r.try_get("year_settle_amount").ok().flatten(),
        cum_purchase_amount: r.try_get("cum_purchase_amount").ok().flatten(),
        start_settle_amount: r.try_get("start_settle_amount").ok().flatten(),
        month_actual_purchase: r.try_get("month_actual_purchase").ok().flatten(),
        factoring_discount: r.try_get("factoring_discount").ok().flatten(),
        overdue_interest: r.try_get("overdue_interest").ok().flatten(),
        year_settle_income: r.try_get("year_settle_income").ok().flatten(),
        cum_settle_income: r.try_get("cum_settle_income").ok().flatten(),
        is_on_account: r.try_get("is_on_account").ok().flatten(),
        remark: r.try_get("remark").ok().flatten(),
        created_at: fmt_ms(created),
        version: r.try_get("version").map_err(db_err)?,
        updated_at: fmt_ms(updated),
        contract: None,
    })
}

pub(crate) fn assert_settlement_progress(from: Option<&str>, to: &str) -> DomainResult<()> {
    let cur = from.map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or("DRAFT");
    if cur == to {
        return Ok(());
    }
    if to == "DRAFT" {
        return Err(DomainError::BadRequest(
            "不能把结算单直接改回「草稿」：请用「驳回」（它还会校验合同是否已完成总结算）".into(),
        ));
    }
    let Some(from_idx) = SETTLEMENT_STATUS_CHAIN.iter().position(|s| *s == cur) else {
        return Err(DomainError::BadRequest(format!("结算状态取值非法：{}", cur)));
    };
    let Some(to_idx) = SETTLEMENT_STATUS_CHAIN.iter().position(|s| *s == to) else {
        return Err(DomainError::BadRequest(format!("结算状态取值非法：{}", to)));
    };
    if to_idx < from_idx {
        return Err(DomainError::BadRequest(format!(
            "结算状态不能从「{}」回退到「{}」：请用「驳回」退回草稿后重新提交",
            cur, to
        )));
    }
    Ok(())
}

pub(crate) fn assert_settlement_rejectable(status_code: Option<&str>) -> DomainResult<()> {
    let cur = status_code.map(|s| s.trim()).unwrap_or("");
    if matches!(cur, "PENDING" | "CONFIRMED" | "INVOICED" | "PAID" | "DONE") {
        Ok(())
    } else {
        Err(DomainError::BadRequest(
            "仅已提交（待确认及之后）的结算单可驳回回填，草稿无需驳回".into(),
        ))
    }
}

#[derive(Debug, Clone)]
struct DailyAggSource {
    material_base_id: Option<String>,
    material_name: Option<String>,
    receipt_no: Option<String>,
    settle_qty: Option<f64>,
    price_before_tax: Option<f64>,
    tax_rate_pct: Option<f64>,
    price_after_tax: Option<f64>,
    amount_before_tax: Option<f64>,
    amount_after_tax: Option<f64>,
}

#[derive(Debug, Clone)]
struct BuiltItemDraft {
    material_base_id: String,
    qty: f64,
    price_before_tax: Option<f64>,
    tax_rate_pct: Option<f64>,
    price_with_tax: Option<f64>,
    total_with_tax: Option<f64>,
    remark: String,
    sort_order: i64,
}

#[derive(Debug, Clone)]
struct BuiltItemsResult {
    items: Vec<BuiltItemDraft>,
    amount: f64,
    skipped_row_count: usize,
    skipped_names: Vec<String>,
    skipped_no_qty_row_count: usize,
    skipped_net_zero_row_count: usize,
    skipped_invalid_price_row_count: usize,
}

fn build_items_from_daily_rows(rows: &[DailyAggSource], source_label: &str) -> BuiltItemsResult {
    struct Group {
        material_base_id: String,
        qty: f64,
        sum_before: Option<f64>,
        sum_after: Option<f64>,
        sum_tax_qty: f64,
        tax_qty: f64,
        last_before: Option<f64>,
        last_after: Option<f64>,
        last_tax: Option<f64>,
        receipt_nos: Vec<String>,
        count: usize,
    }

    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Group> = HashMap::new();
    let mut skipped_names: Vec<String> = Vec::new();
    let mut skipped_row_count = 0usize;
    let mut skipped_no_qty_row_count = 0usize;

    for r in rows {
        let mbid = r
            .material_base_id
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        let Some(mbid) = mbid else {
            skipped_row_count += 1;
            if let Some(name) = r.material_name.as_deref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                if !skipped_names.iter().any(|x| x == name) && skipped_names.len() < 5 {
                    skipped_names.push(name.to_string());
                }
            }
            continue;
        };
        let qty = match r.settle_qty {
            Some(q) if q.is_finite() && q != 0.0 => q,
            _ => {
                skipped_no_qty_row_count += 1;
                continue;
            }
        };
        let amt_before = r.amount_before_tax.or_else(|| {
            r.price_before_tax
                .map(|p| cms_calc::calc_calc_amount(&p.to_string(), &qty.to_string(), 2))
        });
        let amt_after = r.amount_after_tax.or_else(|| {
            r.price_after_tax
                .map(|p| cms_calc::calc_calc_amount(&p.to_string(), &qty.to_string(), 2))
        });

        let g = groups.entry(mbid.to_string()).or_insert_with(|| {
            order.push(mbid.to_string());
            Group {
                material_base_id: mbid.to_string(),
                qty: 0.0,
                sum_before: None,
                sum_after: None,
                sum_tax_qty: 0.0,
                tax_qty: 0.0,
                last_before: None,
                last_after: None,
                last_tax: None,
                receipt_nos: Vec::new(),
                count: 0,
            }
        });
        g.count += 1;
        g.qty += qty;
        if let Some(ab) = amt_before {
            g.sum_before = Some(g.sum_before.unwrap_or(0.0) + ab);
        }
        if let Some(aa) = amt_after {
            g.sum_after = Some(g.sum_after.unwrap_or(0.0) + aa);
        }
        if let Some(t) = r.tax_rate_pct {
            g.sum_tax_qty += t * qty;
            g.tax_qty += qty;
            g.last_tax = Some(t);
        }
        if let Some(pb) = r.price_before_tax {
            g.last_before = Some(pb);
        }
        if let Some(pa) = r.price_after_tax {
            g.last_after = Some(pa);
        }
        if let Some(no) = r.receipt_no.as_deref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            if !g.receipt_nos.iter().any(|x| x == no) && g.receipt_nos.len() < 5 {
                g.receipt_nos.push(no.to_string());
            }
        }
    }

    let mut items = Vec::new();
    let mut skipped_net_zero_row_count = 0usize;
    let mut skipped_invalid_price_row_count = 0usize;

    for key in order {
        let g = &groups[&key];
        let qty4 = cms_calc::calc_round4(Some(g.qty));
        if qty4 == 0.0 {
            skipped_net_zero_row_count += g.count;
            continue;
        }
        let mut price_before = g
            .sum_before
            .map(|sb| cms_calc::calc_round4(Some(sb / g.qty)))
            .or(g.last_before);
        let target_after = g
            .sum_after
            .map(|sa| cms_calc::calc_round4(Some(sa / g.qty)))
            .or(g.last_after);

        let mut tax_rate_pct = match (price_before, target_after) {
            (Some(pb), Some(ta)) if pb > 0.0 => {
                Some(cms_calc::calc_round2(Some(((ta - pb) / pb) * 100.0)))
            }
            _ if g.tax_qty != 0.0 => Some(cms_calc::calc_round2(Some(g.sum_tax_qty / g.tax_qty))),
            _ => g.last_tax,
        };
        if price_before.is_none() {
            if let Some(ta) = target_after {
                price_before = Some(ta);
                tax_rate_pct = tax_rate_pct.or(Some(0.0));
            }
        }

        if price_before.map(|p| !p.is_finite() || p < 0.0).unwrap_or(false)
            || tax_rate_pct
                .map(|t| !t.is_finite() || t.abs() > 999.99)
                .unwrap_or(false)
        {
            skipped_invalid_price_row_count += g.count;
            continue;
        }

        let price_with_tax = price_before
            .and_then(|pb| cms_calc::calc_calc_price_with_tax(&pb.to_string(), &tax_rate_pct.unwrap_or(0.0).to_string(), 4))
            .or(price_before);
        let total_with_tax = price_with_tax
            .and_then(|pwt| cms_calc::calc_mul_decimal(&pwt.to_string(), &qty4.to_string(), 2));
        let remark = if g.receipt_nos.is_empty() {
            source_label.to_string()
        } else {
            format!("{}（收领单 {}）", source_label, g.receipt_nos.join("、"))
        };
        let sort_order = (items.len() + 1) as i64;
        items.push(BuiltItemDraft {
            material_base_id: g.material_base_id.clone(),
            qty: qty4,
            price_before_tax: price_before,
            tax_rate_pct,
            price_with_tax,
            total_with_tax,
            remark,
            sort_order,
        });
    }

    let totals: Vec<f64> = items.iter().filter_map(|it| it.total_with_tax).collect();
    let amount = sum_amounts_2(&totals);
    BuiltItemsResult {
        items,
        amount,
        skipped_row_count,
        skipped_names,
        skipped_no_qty_row_count,
        skipped_net_zero_row_count,
        skipped_invalid_price_row_count,
    }
}

#[derive(Debug, Clone)]
struct NormalizedItem {
    material_base_id: String,
    qty: Option<f64>,
    price_before_tax: Option<f64>,
    tax_rate_pct: Option<f64>,
    price_with_tax: Option<f64>,
    total_with_tax: Option<f64>,
    remark: Option<String>,
    sort_order: i64,
}

fn normalize_settlement_item(d: &Value, index: usize) -> DomainResult<NormalizedItem> {
    let mbid = str_field(d, "materialBaseId").ok_or_else(|| {
        DomainError::BadRequest(format!(
            "结算明细第 {} 行缺少物资（materialBaseId）：明细必须挂物资主数据",
            index + 1
        ))
    })?;
    let qty = match d.get("qty") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n = json_num(Some(v)).ok_or_else(|| {
                DomainError::BadRequest(format!("结算明细第 {} 行数量（qty）非法", index + 1))
            })?;
            Some(cms_calc::calc_round4(Some(n)))
        }
    };
    let price_before = json_num(d.get("priceBeforeTax"));
    let tax_pct = json_num(d.get("taxRatePct"));
    let price_with_tax = price_before.and_then(|pb| {
        cms_calc::calc_calc_price_with_tax(&pb.to_string(), &tax_pct.unwrap_or(0.0).to_string(), 4)
    });
    let total_with_tax = match (price_with_tax, qty) {
        (Some(pwt), Some(q)) => cms_calc::calc_calc_total_with_tax(&pwt.to_string(), &q.to_string(), 2),
        _ => None,
    };
    let sort_order = json_i64(d.get("sortOrder")).unwrap_or((index + 1) as i64);
    Ok(NormalizedItem {
        material_base_id: mbid,
        qty,
        price_before_tax: price_before,
        tax_rate_pct: tax_pct,
        price_with_tax,
        total_with_tax,
        remark: opt_str(d, "remark"),
        sort_order,
    })
}

fn assert_year_month(val: Option<&str>, label: &str) -> DomainResult<()> {
    let Some(s) = val.map(|x| x.trim()).filter(|x| !x.is_empty()) else {
        return Ok(());
    };
    let valid = s.len() == 7
        && s.as_bytes()[4] == b'-'
        && s[..4].chars().all(|c| c.is_ascii_digit())
        && s[5..].chars().all(|c| c.is_ascii_digit())
        && (1..=12).contains(&s[5..].parse::<u32>().unwrap_or(0));
    if !valid {
        return Err(DomainError::BadRequest(format!(
            "{}格式应为 YYYY-MM（如 2026-08）",
            label
        )));
    }
    Ok(())
}

mod core;
mod receipts;
mod ledger_ops;
mod ledger_crud;


fn push_settlement_filters(q: &mut QueryBuilder<'_, Sqlite>, query: &HashMap<String, String>) {
    if let Some(v) = query.get("contractId").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND s.contract_id = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("typeCode").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND s.type_code = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("statusCode").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND s.status_code = ");
        q.push_bind(v.to_string());
    }
    if let Some(kw) = query.get("keyword").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (s.code LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR c.name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
    if let Some(sd) = query.get("startDate").and_then(|s| parse_date_ymd(s)) {
        q.push(" AND substr(s.settle_date, 1, 10) >= ");
        q.push_bind(format_ymd(sd));
    }
    if let Some(ed) = query.get("endDate").and_then(|s| parse_date_ymd(s)) {
        q.push(" AND substr(s.settle_date, 1, 10) <= ");
        q.push_bind(format_ymd(ed));
    }
}

fn push_ledger_filters(q: &mut QueryBuilder<'_, Sqlite>, query: &HashMap<String, String>) {
    if let Some(v) = query.get("contractId").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND l.contract_id = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("settleMonth").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND l.settle_month = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("isOnAccount").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND l.is_on_account = ");
        q.push_bind(v.to_string());
    }
    if let Some(kw) = query.get("keyword").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (c.name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR COALESCE(c.code, c.contract_code, '') LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR l.settle_month LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
}

impl SettlementRepo for LocalStore {
    async fn list(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Settlement>, i64)> {
        let mut q = HashMap::new();
        if let Some(c) = contract_id {
            q.insert("contractId".into(), c.to_string());
        }
        if let Some(k) = keyword {
            q.insert("keyword".into(), k.to_string());
        }
        self.list_settlements(project_id, &q, page, page_size).await
    }

    async fn get(&self, project_id: &str, id: &str) -> DomainResult<Option<Settlement>> {
        self.get_settlement(id, Some(project_id)).await
    }

    async fn list_ledger(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        settle_month: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<SettlementLedger>, i64)> {
        let mut q = HashMap::new();
        if let Some(c) = contract_id {
            q.insert("contractId".into(), c.to_string());
        }
        if let Some(m) = settle_month {
            q.insert("settleMonth".into(), m.to_string());
        }
        self.list_settlement_ledgers(project_id, &q, page, page_size).await
    }

    async fn get_ledger(&self, project_id: &str, id: &str) -> DomainResult<Option<SettlementLedger>> {
        self.get_settlement_ledger(id, Some(project_id)).await
    }
}
