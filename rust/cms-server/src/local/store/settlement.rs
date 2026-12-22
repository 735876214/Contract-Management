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

impl LocalStore {
    async fn hydrate_settlement_list_relations(&self, s: &mut Settlement) -> DomainResult<()> {
        if let Some(cid) = &s.contract_id {
            if let Some(r) = sqlx::query(
                "SELECT c.id, COALESCE(c.code, c.contract_code) AS code, c.name, c.supplier_id, sup.name AS sup_name
                 FROM contracts c
                 LEFT JOIN suppliers sup ON sup.id = c.supplier_id AND sup.deleted = 0
                 WHERE c.id = ? AND c.deleted = 0",
            )
            .bind(cid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            {
                let sup_id: Option<String> = r.try_get("supplier_id").ok().flatten();
                let sup_name: Option<String> = r.try_get("sup_name").ok().flatten();
                let supplier = sup_id.map(|sid| {
                    json!({
                        "id": sid,
                        "name": sup_name.unwrap_or_default(),
                    })
                });
                s.contract = Some(json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    "supplierId": r.try_get::<Option<String>, _>("supplier_id").ok().flatten(),
                    "supplier": supplier,
                }));
            }
        }
        if let Some(lr) = sqlx::query("SELECT * FROM settlement_ledgers WHERE settlement_id = ? AND deleted = 0 LIMIT 1")
            .bind(&s.id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            s.ledger_entry = Some(serde_json::to_value(row_to_settlement_ledger(&lr)?).unwrap_or(Value::Null));
        }
        Ok(())
    }

    async fn hydrate_settlement_detail(&self, s: &mut Settlement) -> DomainResult<()> {
        if let Some(cid) = &s.contract_id {
            if let Some(c) = self.get_contract_detail(cid, None).await? {
                s.contract = Some(serde_json::to_value(&c).unwrap_or(Value::Null));
            }
        }
        let item_rows = sqlx::query(
            "SELECT i.*, mb.name AS mb_name, mb.spec AS mb_spec, mb.unit AS mb_unit
             FROM settlement_items i
             LEFT JOIN material_bases mb ON mb.id = i.material_base_id
             WHERE i.settlement_id = ?
             ORDER BY i.sort_order ASC, i.created_at ASC",
        )
        .bind(&s.id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut items = Vec::with_capacity(item_rows.len());
        for r in &item_rows {
            let mut it = row_to_settlement_item(r)?;
            if let Ok(Some(name)) = r.try_get::<Option<String>, _>("mb_name") {
                it.material_base = Some(json!({
                    "id": it.material_base_id,
                    "name": name,
                    "spec": r.try_get::<Option<String>, _>("mb_spec").ok().flatten(),
                    "unit": r.try_get::<Option<String>, _>("mb_unit").ok().flatten(),
                }));
            }
            items.push(it);
        }
        s.items = Some(items);

        if let Some(lr) = sqlx::query("SELECT * FROM settlement_ledgers WHERE settlement_id = ? AND deleted = 0 LIMIT 1")
            .bind(&s.id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            s.ledger_entry = Some(serde_json::to_value(row_to_settlement_ledger(&lr)?).unwrap_or(Value::Null));
        }
        let ro_rows = sqlx::query(
            "SELECT id, order_no, order_date, status FROM receipt_orders WHERE settlement_id = ? AND deleted = 0 ORDER BY order_date ASC",
        )
        .bind(&s.id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        s.receipt_orders = Some(
            ro_rows
                .iter()
                .map(|r| {
                    json!({
                        "id": r.try_get::<String, _>("id").unwrap_or_default(),
                        "orderNo": r.try_get::<String, _>("order_no").unwrap_or_default(),
                        "orderDate": r.try_get::<Option<String>, _>("order_date").ok().flatten(),
                        "status": r.try_get::<String, _>("status").unwrap_or_default(),
                    })
                })
                .collect(),
        );
        let inv_rows = sqlx::query(
            "SELECT id, invoice_no, invoice_date, amount_with_tax, status_code FROM invoices WHERE settlement_id = ? AND deleted = 0 ORDER BY invoice_date ASC",
        )
        .bind(&s.id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        s.invoices = Some(
            inv_rows
                .iter()
                .map(|r| {
                    json!({
                        "id": r.try_get::<String, _>("id").unwrap_or_default(),
                        "invoiceNo": r.try_get::<Option<String>, _>("invoice_no").ok().flatten(),
                        "invoiceDate": r.try_get::<Option<String>, _>("invoice_date").ok().flatten(),
                        "amountWithTax": r.try_get::<Option<f64>, _>("amount_with_tax").ok().flatten(),
                        "statusCode": r.try_get::<Option<String>, _>("status_code").ok().flatten(),
                    })
                })
                .collect(),
        );
        Ok(())
    }

    pub async fn list_settlements(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Settlement>, i64)> {
        let mut cq = QueryBuilder::<Sqlite>::new(
            "SELECT COUNT(*) FROM settlements s LEFT JOIN contracts c ON c.id = s.contract_id WHERE s.deleted = 0 AND s.project_id = ",
        );
        cq.push_bind(project_id.to_string());
        push_settlement_filters(&mut cq, query);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT s.* FROM settlements s LEFT JOIN contracts c ON c.id = s.contract_id WHERE s.deleted = 0 AND s.project_id = ",
        );
        q.push_bind(project_id.to_string());
        push_settlement_filters(&mut q, query);
        q.push(" ORDER BY s.created_at DESC, s.id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut list = rows
            .iter()
            .map(row_to_settlement)
            .collect::<DomainResult<Vec<_>>>()?;
        for s in &mut list {
            self.hydrate_settlement_list_relations(s).await?;
        }
        Ok((list, total))
    }

    pub async fn get_settlement(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Option<Settlement>> {
        let row = sqlx::query("SELECT * FROM settlements WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let mut s = row_to_settlement(&r)?;
        if let Some(pid) = project_id {
            if s.project_id != pid {
                return Ok(None);
            }
        }
        self.hydrate_settlement_detail(&mut s).await?;
        Ok(Some(s))
    }

    async fn assert_month_unique_for_contract(
        &self,
        contract_id: Option<&str>,
        settle_date: Option<&str>,
        exclude_id: Option<&str>,
    ) -> DomainResult<()> {
        let (Some(cid), Some(sd)) = (
            contract_id.map(|s| s.trim()).filter(|s| !s.is_empty()),
            settle_date.map(|s| s.trim()).filter(|s| !s.is_empty()),
        ) else {
            return Ok(());
        };
        let proj_id: Option<String> = sqlx::query_scalar(
            "SELECT project_id FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(cid)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let start_day = match proj_id {
            Some(ref pid) => self.b2_project_start_day(pid).await,
            None => 1,
        };
        let Some(period) = period_key_of(start_day, Some(sd)) else {
            return Ok(());
        };
        let rows = sqlx::query(
            "SELECT id, code, settle_date FROM settlements WHERE contract_id = ? AND deleted = 0",
        )
        .bind(cid)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for r in rows {
            let rid: String = r.try_get("id").unwrap_or_default();
            if exclude_id == Some(rid.as_str()) {
                continue;
            }
            let r_date: Option<String> = r.try_get("settle_date").ok().flatten();
            if period_key_of(start_day, r_date.as_deref()).as_deref() == Some(period.as_str()) {
                let r_code: Option<String> = r.try_get("code").ok().flatten();
                return Err(DomainError::BadRequest(format!(
                    "该合同本期（账期 {}）已有结算单{}：同一合同同一结算期只允许一张结算单。",
                    period,
                    r_code.map(|c| format!("（{}）", c)).unwrap_or_default()
                )));
            }
        }
        Ok(())
    }

    async fn check_over_settlement(
        &self,
        contract_id: Option<&str>,
        current_amount: f64,
        exclude_id: Option<&str>,
    ) -> DomainResult<Option<String>> {
        let Some(cid) = contract_id.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let policy = self
            .b2_get_sys_param("settlement.over_amount_policy", "WARN")
            .await
            .to_ascii_uppercase();
        if policy == "OFF" {
            return Ok(None);
        }
        let Some(limit) = self.contract_chain_amount(cid).await? else {
            return Ok(None);
        };
        let used = self.b2_chain_settled_total(cid, exclude_id).await?;
        let next_total = cms_calc::calc_round2(Some(used + current_amount));
        if next_total <= limit {
            return Ok(None);
        }
        let msg = format!(
            "累计结算金额（已结 {:.2} + 本次 {:.2} = {:.2}）超过合同当前金额（{:.2}）",
            used, current_amount, next_total, limit
        );
        if policy == "BLOCK" {
            return Err(DomainError::BadRequest(msg));
        }
        Ok(Some(msg))
    }

    async fn check_over_settlement_qty(
        &self,
        contract_id: Option<&str>,
        items: &[(String, Option<f64>)],
        exclude_id: Option<&str>,
    ) -> DomainResult<Option<String>> {
        let Some(cid) = contract_id.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        if items.is_empty() {
            return Ok(None);
        }
        let policy = self
            .b2_get_sys_param("settlement.over_amount_policy", "WARN")
            .await
            .to_ascii_uppercase();
        if policy == "OFF" {
            return Ok(None);
        }
        let chain_ids = self.b2_contract_chain_ids(cid).await?;
        if chain_ids.is_empty() {
            return Ok(None);
        }
        // Baseline qty per materialBaseId on contract chain
        let mut bq = QueryBuilder::<Sqlite>::new(
            "SELECT material_base_id, qty FROM contract_materials WHERE deleted = 0 AND contract_id IN (",
        );
        for (i, id) in chain_ids.iter().enumerate() {
            if i > 0 {
                bq.push(", ");
            }
            bq.push_bind(id.clone());
        }
        bq.push(")");
        let brows = bq.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut baselines: HashMap<String, f64> = HashMap::new();
        for r in brows {
            let mid: String = r.try_get("material_base_id").unwrap_or_default();
            if let Some(q) = r.try_get::<Option<f64>, _>("qty").ok().flatten() {
                *baselines.entry(mid).or_insert(0.0) += q;
            }
        }
        if baselines.is_empty() {
            return Ok(None);
        }
        // Settled qty per materialBaseId on non-draft settlements excluding exclude_id
        let mut uq = QueryBuilder::<Sqlite>::new(
            "SELECT si.material_base_id, si.qty FROM settlement_items si JOIN settlements s ON s.id = si.settlement_id WHERE s.deleted = 0 AND (s.status_code IS NULL OR s.status_code <> 'DRAFT') AND s.contract_id IN (",
        );
        for (i, id) in chain_ids.iter().enumerate() {
            if i > 0 {
                uq.push(", ");
            }
            uq.push_bind(id.clone());
        }
        uq.push(")");
        if let Some(ex) = exclude_id {
            uq.push(" AND s.id <> ");
            uq.push_bind(ex.to_string());
        }
        let urows = uq.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut used: HashMap<String, f64> = HashMap::new();
        for r in urows {
            let mid: String = r.try_get("material_base_id").unwrap_or_default();
            let q = r.try_get::<Option<f64>, _>("qty").ok().flatten().unwrap_or(0.0);
            *used.entry(mid).or_insert(0.0) += q;
        }
        let mut incoming: HashMap<String, f64> = HashMap::new();
        for (mid, q) in items {
            *incoming.entry(mid.clone()).or_insert(0.0) += q.unwrap_or(0.0);
        }
        let mut overs = Vec::new();
        for (mid, q) in incoming {
            let Some(base) = baselines.get(&mid) else {
                continue;
            };
            let already = used.get(&mid).copied().unwrap_or(0.0);
            if already + q > *base {
                overs.push(format!("{}（已结 {} + 本单 {} ＞ 清单 {}）", mid, already, q, base));
            }
        }
        if overs.is_empty() {
            return Ok(None);
        }
        let msg = format!("结算量超过合同清单量：{}", overs.join("；"));
        if policy == "BLOCK" {
            return Err(DomainError::BadRequest(msg));
        }
        Ok(Some(msg))
    }

    pub async fn create_settlement(&self, data: &Value, project_id: &str) -> DomainResult<Settlement> {
        let status_code = opt_str(data, "statusCode")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "DRAFT".into());
        let contract_id = opt_str(data, "contractId").filter(|s| !s.is_empty());
        self.assert_contract_writable(contract_id.as_deref(), "新增结算单")
            .await?;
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
        let settle_date = normalize_date_str(data.get("settleDate"));
        self.assert_month_unique_for_contract(contract_id.as_deref(), settle_date.as_deref(), None)
            .await?;

        let raw_items = data
            .get("items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut norm_items = Vec::with_capacity(raw_items.len());
        for (i, d) in raw_items.iter().enumerate() {
            norm_items.push(normalize_settlement_item(d, i)?);
        }

        let amount = json_num(data.get("amount"));
        let deduct_amount = json_num(data.get("deductAmount"));
        let actual_amount = json_num(data.get("actualAmount")).or_else(|| {
            if amount.is_some() || deduct_amount.is_some() {
                Some(cms_calc::calc_round2(Some(
                    amount.unwrap_or(0.0) - deduct_amount.unwrap_or(0.0),
                )))
            } else {
                None
            }
        });

        let is_draft = status_code == "DRAFT";
        let over_amount_warning = if !is_draft {
            self.check_over_settlement(contract_id.as_deref(), actual_amount.unwrap_or(0.0), None)
                .await?
        } else {
            None
        };
        let over_qty_warning = if !is_draft {
            let pairs: Vec<(String, Option<f64>)> = norm_items
                .iter()
                .map(|it| (it.material_base_id.clone(), it.qty))
                .collect();
            self.check_over_settlement_qty(contract_id.as_deref(), &pairs, None)
                .await?
        } else {
            None
        };

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO settlements (id, project_id, contract_id, code, type_code, amount, deduct_amount, actual_amount, settle_date, status_code, remark, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(project_id)
        .bind(&contract_id)
        .bind(opt_str(data, "code"))
        .bind(opt_str(data, "typeCode"))
        .bind(amount)
        .bind(deduct_amount)
        .bind(actual_amount)
        .bind(&settle_date)
        .bind(&status_code)
        .bind(opt_str(data, "remark"))
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        for it in &norm_items {
            let iid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO settlement_items (id, settlement_id, material_base_id, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, version, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?)",
            )
            .bind(&iid)
            .bind(&id)
            .bind(&it.material_base_id)
            .bind(it.qty)
            .bind(it.price_before_tax)
            .bind(it.tax_rate_pct)
            .bind(it.price_with_tax)
            .bind(it.total_with_tax)
            .bind(&it.remark)
            .bind(it.sort_order)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;

        if let Some(ref cid) = contract_id {
            let _ = self.b2_link_orphans_for_contract(cid).await;
            let _ = self.b2_sync_ledger_by_contract(cid).await;
        }

        let mut out = self
            .get_settlement(&id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("创建结算单后读取失败".into()))?;
        out.over_amount_warning = over_amount_warning;
        out.over_qty_warning = over_qty_warning;
        Ok(out)
    }

    pub async fn update_settlement(
        &self,
        id: &str,
        data: &Value,
        project_id: &str,
        strict_version: bool,
    ) -> DomainResult<Settlement> {
        let Some(before) = self.get_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算单不存在".into()));
        };
        if let Some(v) = data.get("version") {
            let provided = v.as_i64().ok_or_else(|| {
                DomainError::Conflict("缺少或非法的 version 字段（乐观锁），请刷新后重试".into())
            })?;
            if provided != before.version {
                return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
            }
        } else if strict_version {
            return Err(DomainError::Conflict("缺少 version 字段（乐观锁），请刷新后重试".into()));
        }

        self.assert_contract_writable(before.contract_id.as_deref(), "修改结算单")
            .await?;

        let new_contract_id = if data.get("contractId").is_some() {
            let cid = opt_str(data, "contractId").filter(|s| !s.is_empty());
            if let Some(ref c) = cid {
                let exists: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM contracts WHERE id = ? AND project_id = ? AND deleted = 0",
                )
                .bind(c)
                .bind(project_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                if exists.is_none() {
                    return Err(DomainError::BadRequest("合同不存在或不属于当前项目".into()));
                }
                self.assert_contract_writable(Some(c), "修改结算单").await?;
            }
            cid
        } else {
            before.contract_id.clone()
        };

        let new_status = if let Some(st) = opt_str(data, "statusCode").filter(|s| !s.is_empty()) {
            assert_settlement_progress(before.status_code.as_deref(), &st)?;
            st
        } else {
            before.status_code.clone().unwrap_or_else(|| "DRAFT".into())
        };

        let new_settle_date = if data.get("settleDate").is_some() {
            normalize_date_str(data.get("settleDate"))
        } else {
            before.settle_date.clone()
        };

        self.assert_month_unique_for_contract(
            new_contract_id.as_deref(),
            new_settle_date.as_deref(),
            Some(id),
        )
        .await?;

        let new_amount = if data.get("amount").is_some() {
            json_num(data.get("amount"))
        } else {
            before.amount
        };
        let new_deduct = if data.get("deductAmount").is_some() {
            json_num(data.get("deductAmount"))
        } else {
            before.deduct_amount
        };
        let new_actual = if data.get("actualAmount").is_some() {
            json_num(data.get("actualAmount"))
        } else if data.get("amount").is_some() || data.get("deductAmount").is_some() {
            Some(cms_calc::calc_round2(Some(
                new_amount.unwrap_or(0.0) - new_deduct.unwrap_or(0.0),
            )))
        } else {
            before.actual_amount
        };

        let before_is_draft = before.status_code.as_deref().unwrap_or("DRAFT") == "DRAFT";
        let result_is_draft = new_status == "DRAFT";
        if !result_is_draft && before_is_draft {
            if let Some(ref cid) = new_contract_id {
                let settled: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM final_settlements WHERE contract_id = ? AND status_code = 'SETTLED' AND deleted = 0 LIMIT 1",
                )
                .bind(cid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                if settled.is_some() {
                    return Err(DomainError::BadRequest(
                        "合同已完成总结算，月度结算不可再提交；如需调整请先作废总结算单".into(),
                    ));
                }
            }
        }

        let norm_items = if let Some(arr) = data.get("items").and_then(|v| v.as_array()) {
            let mut out = Vec::with_capacity(arr.len());
            for (i, d) in arr.iter().enumerate() {
                out.push(normalize_settlement_item(d, i)?);
            }
            Some(out)
        } else {
            None
        };

        let over_amount_warning = if !result_is_draft {
            self.check_over_settlement(new_contract_id.as_deref(), new_actual.unwrap_or(0.0), Some(id))
                .await?
        } else {
            None
        };
        let over_qty_warning = if !result_is_draft {
            let pairs: Vec<(String, Option<f64>)> = match &norm_items {
                Some(its) => its.iter().map(|it| (it.material_base_id.clone(), it.qty)).collect(),
                None => before
                    .items
                    .as_ref()
                    .map(|its| its.iter().map(|it| (it.material_base_id.clone(), it.qty)).collect())
                    .unwrap_or_default(),
            };
            self.check_over_settlement_qty(new_contract_id.as_deref(), &pairs, Some(id))
                .await?
        } else {
            None
        };

        let new_code = if data.get("code").is_some() {
            opt_str(data, "code")
        } else {
            before.code.clone()
        };
        let new_type = if data.get("typeCode").is_some() {
            opt_str(data, "typeCode")
        } else {
            before.type_code.clone()
        };
        let new_remark = if data.get("remark").is_some() {
            opt_str(data, "remark")
        } else {
            before.remark.clone()
        };

        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        if new_contract_id != before.contract_id {
            sqlx::query("UPDATE invoices SET settlement_id = NULL, version = version + 1, synced = 0, updated_at = ? WHERE settlement_id = ?")
                .bind(now)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            sqlx::query("UPDATE receipt_orders SET settlement_id = NULL, version = version + 1, synced = 0, updated_at = ? WHERE settlement_id = ?")
                .bind(now)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        let res = sqlx::query(
            "UPDATE settlements SET contract_id = ?, code = ?, type_code = ?, amount = ?, deduct_amount = ?, actual_amount = ?, settle_date = ?, status_code = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ?",
        )
        .bind(&new_contract_id)
        .bind(&new_code)
        .bind(&new_type)
        .bind(new_amount)
        .bind(new_deduct)
        .bind(new_actual)
        .bind(&new_settle_date)
        .bind(&new_status)
        .bind(&new_remark)
        .bind(now)
        .bind(id)
        .bind(before.version)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }

        if let Some(its) = &norm_items {
            sqlx::query("DELETE FROM settlement_items WHERE settlement_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            for it in its {
                let iid = Uuid::new_v4().simple().to_string();
                sqlx::query(
                    "INSERT INTO settlement_items (id, settlement_id, material_base_id, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, version, created_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?)",
                )
                .bind(&iid)
                .bind(id)
                .bind(&it.material_base_id)
                .bind(it.qty)
                .bind(it.price_before_tax)
                .bind(it.tax_rate_pct)
                .bind(it.price_with_tax)
                .bind(it.total_with_tax)
                .bind(&it.remark)
                .bind(it.sort_order)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
        }
        tx.commit().await.map_err(db_err)?;

        let mut affected = HashSet::new();
        if let Some(c) = before.contract_id {
            affected.insert(c);
        }
        if let Some(c) = new_contract_id {
            affected.insert(c);
        }
        for cid in affected {
            let _ = self.b2_link_orphans_for_contract(&cid).await;
            let _ = self.b2_sync_ledger_by_contract(&cid).await;
        }

        let mut out = self
            .get_settlement(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("更新结算单后读取失败".into()))?;
        out.over_amount_warning = over_amount_warning;
        out.over_qty_warning = over_qty_warning;
        Ok(out)
    }

    pub async fn reject_settlement(
        &self,
        id: &str,
        project_id: &str,
        version: Option<i64>,
    ) -> DomainResult<Settlement> {
        let Some(before) = self.get_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算单不存在".into()));
        };
        if let Some(v) = version {
            if v != before.version {
                return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
            }
        }
        self.assert_contract_writable(before.contract_id.as_deref(), "驳回结算单")
            .await?;
        assert_settlement_rejectable(before.status_code.as_deref())?;
        if let Some(ref cid) = before.contract_id {
            let settled: Option<String> = sqlx::query_scalar(
                "SELECT id FROM final_settlements WHERE contract_id = ? AND status_code = 'SETTLED' AND deleted = 0 LIMIT 1",
            )
            .bind(cid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if settled.is_some() {
                return Err(DomainError::BadRequest(
                    "合同已完成总结算，月度结算不可驳回；请先在总结算单上作废并回退已结算状态".into(),
                ));
            }
        }
        sqlx::query(
            "UPDATE settlements SET status_code = 'DRAFT', version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now_ms())
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if let Some(ref cid) = before.contract_id {
            let _ = self.b2_link_orphans_for_contract(cid).await;
            let _ = self.b2_sync_ledger_by_contract(cid).await;
        }
        self.get_settlement(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("驳回结算单后读取失败".into()))
    }

    pub async fn delete_settlement(&self, id: &str, project_id: &str) -> DomainResult<bool> {
        let Some(before) = self.get_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算单不存在".into()));
        };
        self.assert_contract_writable(before.contract_id.as_deref(), "删除结算单")
            .await?;
        if let Some(ref cid) = before.contract_id {
            let settled: Option<String> = sqlx::query_scalar(
                "SELECT id FROM final_settlements WHERE contract_id = ? AND status_code = 'SETTLED' AND deleted = 0 LIMIT 1",
            )
            .bind(cid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if settled.is_some() {
                return Err(DomainError::BadRequest(
                    "合同已完成总结算，月度结算不可删除；请先在总结算单上作废并回退已结算状态".into(),
                ));
            }
        }
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("UPDATE invoices SET settlement_id = NULL, version = version + 1, synced = 0, updated_at = ? WHERE settlement_id = ?")
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query("UPDATE receipt_orders SET settlement_id = NULL, version = version + 1, synced = 0, updated_at = ? WHERE settlement_id = ?")
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query("UPDATE settlement_ledgers SET settlement_id = NULL, version = version + 1, synced = 0, updated_at = ? WHERE settlement_id = ?")
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query(
            "UPDATE settlements SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;

        if let Some(ref cid) = before.contract_id {
            let _ = self.b2_sync_ledger_by_contract(cid).await;
        }
        Ok(true)
    }

    async fn load_items_from_linked_receipts(
        &self,
        settlement_id: &str,
    ) -> DomainResult<(Vec<DailyAggSource>, usize, usize, usize, Vec<String>)> {
        let orders = sqlx::query(
            "SELECT id, order_no FROM receipt_orders WHERE settlement_id = ? AND deleted = 0 ORDER BY order_date ASC, order_no ASC",
        )
        .bind(settlement_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let order_count = orders.len();
        let mut all_sources = Vec::new();
        let mut detail_row_count = 0usize;
        let mut daily_fallback_order_count = 0usize;
        let mut orders_without_items = Vec::new();

        for o in &orders {
            let oid: String = o.try_get("id").unwrap_or_default();
            let ono: String = o.try_get("order_no").unwrap_or_default();
            let drows = sqlx::query(
                "SELECT material_id, received_qty, price_before_tax, tax_rate_pct, price_with_tax, total_price
                 FROM receipt_order_details WHERE order_id = ? ORDER BY sort_order ASC, created_at ASC",
            )
            .bind(&oid)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

            let from_details: Vec<DailyAggSource> = drows
                .iter()
                .filter_map(|r| {
                    let mid: Option<String> = r.try_get("material_id").ok().flatten();
                    let mid = mid.filter(|s| !s.trim().is_empty())?;
                    Some(DailyAggSource {
                        material_base_id: Some(mid),
                        material_name: None,
                        receipt_no: Some(ono.clone()),
                        settle_qty: r.try_get("received_qty").ok().flatten(),
                        price_before_tax: r.try_get("price_before_tax").ok().flatten(),
                        tax_rate_pct: r.try_get("tax_rate_pct").ok().flatten(),
                        price_after_tax: r.try_get("price_with_tax").ok().flatten(),
                        amount_before_tax: None,
                        amount_after_tax: r.try_get("total_price").ok().flatten(),
                    })
                })
                .collect();

            if !from_details.is_empty() {
                detail_row_count += from_details.len();
                all_sources.extend(from_details);
                continue;
            }

            let daily_rows = sqlx::query(
                "SELECT material_base_id, material_name, receipt_no, settle_qty, price_before_tax, tax_rate_pct, price_after_tax, amount_before_tax, amount_after_tax
                 FROM daily_reports WHERE receipt_order_id = ? AND deleted = 0",
            )
            .bind(&oid)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
            let from_daily: Vec<DailyAggSource> = daily_rows
                .iter()
                .filter_map(|r| {
                    let mid: Option<String> = r.try_get("material_base_id").ok().flatten();
                    let mid = mid.filter(|s| !s.trim().is_empty())?;
                    Some(DailyAggSource {
                        material_base_id: Some(mid),
                        material_name: r.try_get("material_name").ok().flatten(),
                        receipt_no: r.try_get("receipt_no").ok().flatten(),
                        settle_qty: r.try_get("settle_qty").ok().flatten(),
                        price_before_tax: r.try_get("price_before_tax").ok().flatten(),
                        tax_rate_pct: r.try_get("tax_rate_pct").ok().flatten(),
                        price_after_tax: r.try_get("price_after_tax").ok().flatten(),
                        amount_before_tax: r.try_get("amount_before_tax").ok().flatten(),
                        amount_after_tax: r.try_get("amount_after_tax").ok().flatten(),
                    })
                })
                .collect();
            if !from_daily.is_empty() {
                daily_fallback_order_count += 1;
                all_sources.extend(from_daily);
                continue;
            }
            if orders_without_items.len() < 5 {
                orders_without_items.push(ono);
            }
        }
        Ok((
            all_sources,
            order_count,
            detail_row_count,
            daily_fallback_order_count,
            orders_without_items,
        ))
    }

    pub async fn preview_items_from_receipts(&self, id: &str, project_id: &str) -> DomainResult<Value> {
        let Some(s) = self.get_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算单不存在".into()));
        };
        let (sources, order_count, detail_count, fallback_count, without_items) =
            self.load_items_from_linked_receipts(id).await?;
        let built = build_items_from_daily_rows(&sources, "来自收领单");
        let diff = s
            .actual_amount
            .map(|ha| cms_calc::calc_round2(Some(built.amount - ha)));
        let items_json: Vec<Value> = built
            .items
            .iter()
            .map(|it| {
                json!({
                    "materialBaseId": it.material_base_id,
                    "qty": it.qty,
                    "priceBeforeTax": it.price_before_tax,
                    "taxRatePct": it.tax_rate_pct,
                    "priceWithTax": it.price_with_tax,
                    "totalWithTax": it.total_with_tax,
                    "remark": it.remark,
                    "sortOrder": it.sort_order,
                })
            })
            .collect();
        Ok(json!({
            "settlementId": s.id,
            "code": s.code,
            "contractId": s.contract_id,
            "headerAmount": s.actual_amount,
            "itemsAmount": built.amount,
            "itemsTotal": built.amount,
            "diff": diff,
            "items": items_json,
            "receiptOrderCount": order_count,
            "detailRowCount": detail_count,
            "dailyFallbackOrderCount": fallback_count,
            "ordersWithoutItems": without_items,
            "skippedRowCount": built.skipped_row_count,
            "skippedNames": built.skipped_names,
            "skippedNoQtyRowCount": built.skipped_no_qty_row_count,
            "skippedNetZeroRowCount": built.skipped_net_zero_row_count,
            "skippedInvalidPriceRowCount": built.skipped_invalid_price_row_count,
            "warnings": [],
        }))
    }

    pub async fn rebuild_items_from_receipts(&self, id: &str, project_id: &str) -> DomainResult<Value> {
        let Some(s) = self.get_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算单不存在".into()));
        };
        self.assert_contract_writable(s.contract_id.as_deref(), "按收领单带出结算明细")
            .await?;
        let (sources, order_count, detail_count, fallback_count, without_items) =
            self.load_items_from_linked_receipts(id).await?;
        if order_count == 0 {
            return Err(DomainError::BadRequest(
                "该结算单还没有挂接收领单，无法带出明细；请先在收领单上选择结算单".into(),
            ));
        }
        let built = build_items_from_daily_rows(&sources, "来自收领单");
        if built.items.is_empty() {
            return Err(DomainError::BadRequest(
                "已挂收领单带不出可用明细，请先在收领单上补全物资与实收数量".into(),
            ));
        }
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM settlement_items WHERE settlement_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        for it in &built.items {
            let iid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO settlement_items (id, settlement_id, material_base_id, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, version, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?)",
            )
            .bind(&iid)
            .bind(id)
            .bind(&it.material_base_id)
            .bind(it.qty)
            .bind(it.price_before_tax)
            .bind(it.tax_rate_pct)
            .bind(it.price_with_tax)
            .bind(it.total_with_tax)
            .bind(&it.remark)
            .bind(it.sort_order)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;

        let updated = self
            .get_settlement(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("重建明细后读取失败".into()))?;
        let diff = s
            .actual_amount
            .map(|ha| cms_calc::calc_round2(Some(built.amount - ha)));
        Ok(json!({
            "settlementId": s.id,
            "code": s.code,
            "contractId": s.contract_id,
            "headerAmount": s.actual_amount,
            "itemsAmount": built.amount,
            "itemsTotal": built.amount,
            "diff": diff,
            "items": updated.items.unwrap_or_default(),
            "receiptOrderCount": order_count,
            "detailRowCount": detail_count,
            "dailyFallbackOrderCount": fallback_count,
            "ordersWithoutItems": without_items,
            "saved": true,
        }))
    }

    pub async fn preview_previous_period(&self, project_id: &str, ref_date: Option<&str>) -> DomainResult<Value> {
        let start_day = self.b2_project_start_day(project_id).await;
        let ref_d = ref_date
            .and_then(parse_date_ymd)
            .unwrap_or_else(|| Utc::now().date_naive());
        let period = previous_settlement_period(start_day, ref_d);
        let gated = self.require_confirmed_daily().await;
        let s_str = format_ymd(period.start);
        let e_str = format_ymd(period.end_exclusive);

        let sql = if gated {
            "SELECT id, contract_id FROM daily_reports WHERE deleted = 0 AND project_id = ? AND contract_id IS NOT NULL AND substr(entry_date, 1, 10) >= ? AND substr(entry_date, 1, 10) < ? AND confirm_status_code = 'CONFIRMED'"
        } else {
            "SELECT id, contract_id FROM daily_reports WHERE deleted = 0 AND project_id = ? AND contract_id IS NOT NULL AND substr(entry_date, 1, 10) >= ? AND substr(entry_date, 1, 10) < ?"
        };
        let rows = sqlx::query(sql)
            .bind(project_id)
            .bind(&s_str)
            .bind(&e_str)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let contract_ids: Vec<String> = {
            let mut seen = HashSet::new();
            rows.iter()
                .filter_map(|r| r.try_get::<Option<String>, _>("contract_id").ok().flatten())
                .filter(|c| seen.insert(c.clone()))
                .collect()
        };
        let mut done = HashSet::new();
        if !contract_ids.is_empty() {
            let existing = sqlx::query(
                "SELECT contract_id FROM settlements WHERE deleted = 0 AND project_id = ? AND contract_id IS NOT NULL AND substr(settle_date, 1, 10) >= ? AND substr(settle_date, 1, 10) < ?",
            )
            .bind(project_id)
            .bind(&s_str)
            .bind(&e_str)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
            for r in existing {
                if let Ok(Some(cid)) = r.try_get::<Option<String>, _>("contract_id") {
                    done.insert(cid);
                }
            }
        }
        let pending: Vec<String> = contract_ids.into_iter().filter(|c| !done.contains(c)).collect();
        let unlinked_receipts: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM receipt_orders WHERE deleted = 0 AND project_id = ? AND settlement_id IS NULL AND substr(order_date, 1, 10) >= ? AND substr(order_date, 1, 10) < ?",
        )
        .bind(project_id)
        .bind(&s_str)
        .bind(&e_str)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        Ok(json!({
            "period": period.month,
            "month": period.month,
            "startDate": format_ymd(period.start),
            "endDate": format_ymd(period.end),
            "startDay": start_day,
            "dailyRowCount": rows.len(),
            "orderCount": rows.len(),
            "unlinkedReceiptCount": unlinked_receipts,
            "contractsPending": pending.len(),
            "pendingContracts": pending.len(),
            "contracts": pending,
            "empty": rows.is_empty(),
        }))
    }

    pub async fn generate_for_period(
        &self,
        project_id: &str,
        ref_date: Option<&str>,
        contract_id_filter: Option<&str>,
    ) -> DomainResult<Value> {
        let start_day = self.b2_project_start_day(project_id).await;
        let ref_d = ref_date
            .and_then(parse_date_ymd)
            .unwrap_or_else(|| Utc::now().date_naive());
        let period = previous_settlement_period(start_day, ref_d);
        let gated = self.require_confirmed_daily().await;
        let s_str = format_ymd(period.start);
        let e_str = format_ymd(period.end_exclusive);

        let mut dq = QueryBuilder::<Sqlite>::new(
            "SELECT contract_id, material_base_id, material_name, receipt_no, settle_qty, price_before_tax, tax_rate_pct, price_after_tax, amount_before_tax, amount_after_tax FROM daily_reports WHERE deleted = 0 AND project_id = ",
        );
        dq.push_bind(project_id.to_string());
        dq.push(" AND contract_id IS NOT NULL AND substr(entry_date, 1, 10) >= ");
        dq.push_bind(s_str.clone());
        dq.push(" AND substr(entry_date, 1, 10) < ");
        dq.push_bind(e_str.clone());
        if let Some(cid) = contract_id_filter.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            dq.push(" AND contract_id = ");
            dq.push_bind(cid.to_string());
        }
        if gated {
            dq.push(" AND confirm_status_code = 'CONFIRMED'");
        }
        let daily_rows = dq.build().fetch_all(&self.pool).await.map_err(db_err)?;

        let mut rq = QueryBuilder::<Sqlite>::new(
            "SELECT id, material_contract_id FROM receipt_orders WHERE deleted = 0 AND project_id = ",
        );
        rq.push_bind(project_id.to_string());
        rq.push(" AND settlement_id IS NULL AND material_contract_id IS NOT NULL AND substr(order_date, 1, 10) >= ");
        rq.push_bind(s_str);
        rq.push(" AND substr(order_date, 1, 10) < ");
        rq.push_bind(e_str);
        if let Some(cid) = contract_id_filter.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            rq.push(" AND material_contract_id = ");
            rq.push_bind(cid.to_string());
        }
        let receipts = rq.build().fetch_all(&self.pool).await.map_err(db_err)?;

        let mut rows_by_contract: HashMap<String, Vec<DailyAggSource>> = HashMap::new();
        for r in &daily_rows {
            let Some(cid) = r.try_get::<Option<String>, _>("contract_id").ok().flatten() else {
                continue;
            };
            rows_by_contract.entry(cid).or_default().push(DailyAggSource {
                material_base_id: r.try_get("material_base_id").ok().flatten(),
                material_name: r.try_get("material_name").ok().flatten(),
                receipt_no: r.try_get("receipt_no").ok().flatten(),
                settle_qty: r.try_get("settle_qty").ok().flatten(),
                price_before_tax: r.try_get("price_before_tax").ok().flatten(),
                tax_rate_pct: r.try_get("tax_rate_pct").ok().flatten(),
                price_after_tax: r.try_get("price_after_tax").ok().flatten(),
                amount_before_tax: r.try_get("amount_before_tax").ok().flatten(),
                amount_after_tax: r.try_get("amount_after_tax").ok().flatten(),
            });
        }
        let mut receipts_by_contract: HashMap<String, Vec<String>> = HashMap::new();
        for r in &receipts {
            if let (Ok(rid), Ok(Some(mcid))) = (
                r.try_get::<String, _>("id"),
                r.try_get::<Option<String>, _>("material_contract_id"),
            ) {
                receipts_by_contract.entry(mcid).or_default().push(rid);
            }
        }

        let mut sorted_cids: Vec<String> = rows_by_contract.keys().cloned().collect();
        sorted_cids.sort();

        let mut created = 0usize;
        let mut skipped = 0usize;
        let mut skipped_archived = 0usize;
        let mut skipped_no_items = 0usize;
        let mut warnings: Vec<String> = Vec::new();
        let mut created_items: Vec<Value> = Vec::new();

        let end_date_iso = format!("{}T00:00:00.000Z", format_ymd(period.end));
        for cid in sorted_cids {
            if self.is_contract_archived(&cid).await {
                skipped_archived += 1;
                continue;
            }
            let contract_receipts = receipts_by_contract.get(&cid).cloned().unwrap_or_default();
            if let Some(existing_id) = self.b2_find_settlement_id_for(Some(&cid), Some(&end_date_iso)).await? {
                if !contract_receipts.is_empty() {
                    let now = now_ms();
                    for rid in &contract_receipts {
                        sqlx::query("UPDATE receipt_orders SET settlement_id = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
                            .bind(&existing_id)
                            .bind(now)
                            .bind(rid)
                            .execute(&self.pool)
                            .await
                            .map_err(db_err)?;
                    }
                    skipped += 1;
                } else {
                    skipped += 1;
                }
                continue;
            }

            let list = &rows_by_contract[&cid];
            let built = build_items_from_daily_rows(list, "来自总日报");
            let code = sqlx::query_scalar::<_, Option<String>>(
                "SELECT COALESCE(code, contract_code) FROM contracts WHERE id = ? AND deleted = 0",
            )
            .bind(&cid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .flatten()
            .unwrap_or_else(|| cid.clone());
            if built.skipped_row_count > 0 {
                warnings.push(format!("{}：{} 条总日报行缺少物资主数据，未带出明细", code, built.skipped_row_count));
            }
            if built.items.is_empty() {
                skipped_no_items += 1;
                continue;
            }
            let items_json: Vec<Value> = built
                .items
                .iter()
                .map(|it| {
                    json!({
                        "materialBaseId": it.material_base_id,
                        "qty": it.qty,
                        "priceBeforeTax": it.price_before_tax,
                        "taxRatePct": it.tax_rate_pct,
                        "remark": it.remark,
                        "sortOrder": it.sort_order,
                    })
                })
                .collect();
            let s_code = format!("JS{}-{}", period.month.replace('-', ""), code);
            let remark = format!(
                "按月度结算期自动生成（{} ~ {}，含 {} 条总日报行）",
                format_ymd(period.start),
                format_ymd(period.end),
                list.len()
            );
            let settlement = self
                .create_settlement(
                    &json!({
                        "contractId": cid,
                        "code": s_code,
                        "typeCode": "PROGRESS",
                        "statusCode": "DRAFT",
                        "amount": built.amount,
                        "actualAmount": built.amount,
                        "settleDate": end_date_iso,
                        "items": items_json,
                        "remark": remark,
                    }),
                    project_id,
                )
                .await?;
            if !contract_receipts.is_empty() {
                let now = now_ms();
                for rid in &contract_receipts {
                    sqlx::query("UPDATE receipt_orders SET settlement_id = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
                        .bind(&settlement.id)
                        .bind(now)
                        .bind(rid)
                        .execute(&self.pool)
                        .await
                        .map_err(db_err)?;
                }
                let _ = self.b2_sync_ledger_by_contract(&cid).await;
            }
            created += 1;
            created_items.push(json!({
                "id": settlement.id,
                "code": settlement.code,
                "contractId": cid,
                "amount": built.amount,
                "items": built.items.len(),
                "dailyRows": list.len(),
                "receiptOrders": contract_receipts.len(),
            }));
        }

        Ok(json!({
            "month": period.month,
            "startDate": format_ymd(period.start),
            "endDate": format_ymd(period.end),
            "startDay": start_day,
            "dailyRows": daily_rows.len(),
            "receiptOrders": receipts.len(),
            "created": created,
            "skipped": skipped,
            "skippedArchived": skipped_archived,
            "skippedNoItems": skipped_no_items,
            "warnings": warnings,
            "createdItems": created_items,
            "contracts": created_items,
        }))
    }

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
        if period_of.is_empty() {
            return Ok(());
        }
        let now = now_ms();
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

    async fn compute_ledger_auto_fields(&self, contract_id: &str, settle_month: &str) -> DomainResult<Value> {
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

    async fn upsert_ledger_row(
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

    fn assert_ledger_writable(data: &Value) -> DomainResult<()> {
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
            opt_str(data, "contractId").filter(|s| !s.is_empty())
        } else {
            old.contract_id.clone()
        };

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
                    "UPDATE settlement_ledgers SET year_settle_income = ?, cum_settle_income = ?, is_on_account = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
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
