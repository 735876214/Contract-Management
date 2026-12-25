//! 本地合同台账查询、派生计算、汇总与导出。

use super::migrations_batch3::*;
use super::*;
use crate::local::ooxml;
use chrono::Datelike;
use cms_domain::ports::LedgerRepo;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

struct LedgerColDef {
    key: &'static str,
    title: &'static str,
    width: i64,
    default_hidden: bool,
}

const LEDGER_COLUMNS: &[LedgerColDef] = &[
    LedgerColDef { key: "index", title: "序号", width: 8, default_hidden: false },
    LedgerColDef { key: "contractCode", title: "合同编号", width: 20, default_hidden: false },
    LedgerColDef { key: "financeCode", title: "财务一体化合同编号", width: 22, default_hidden: false },
    LedgerColDef { key: "supplierName", title: "供应单位", width: 28, default_hidden: false },
    LedgerColDef { key: "materialNames", title: "供应材料", width: 24, default_hidden: false },
    LedgerColDef { key: "procurementSource", title: "采购来源", width: 14, default_hidden: false },
    LedgerColDef { key: "isDirectPurchase", title: "是否厂家直采", width: 14, default_hidden: false },
    LedgerColDef { key: "contractName", title: "合同名称", width: 30, default_hidden: false },
    LedgerColDef { key: "bidName", title: "招标名称", width: 24, default_hidden: false },
    LedgerColDef { key: "execStatus", title: "合同执行情况", width: 14, default_hidden: false },
    LedgerColDef { key: "supplierCategory", title: "分供方类别", width: 14, default_hidden: false },
    LedgerColDef { key: "legalPerson", title: "法人", width: 12, default_hidden: false },
    LedgerColDef { key: "authPerson", title: "授权人", width: 12, default_hidden: false },
    LedgerColDef { key: "contactName", title: "联系人", width: 12, default_hidden: false },
    LedgerColDef { key: "contactPhone", title: "联系人电话", width: 14, default_hidden: false },
    LedgerColDef { key: "amount", title: "合同额", width: 16, default_hidden: false },
    LedgerColDef { key: "currentAmount", title: "合同当前金额", width: 18, default_hidden: false },
    LedgerColDef { key: "taxRate", title: "税率", width: 10, default_hidden: false },
    LedgerColDef { key: "currentPayRatio", title: "当前合同付款比例", width: 16, default_hidden: false },
    LedgerColDef { key: "paymentMethod", title: "合同约定付款方式", width: 16, default_hidden: false },
    LedgerColDef { key: "isSupplement", title: "是否补充协议", width: 14, default_hidden: false },
    LedgerColDef { key: "supplementType", title: "补充协议类型", width: 16, default_hidden: false },
    LedgerColDef { key: "bidStartDate", title: "开始招标时间", width: 14, default_hidden: false },
    LedgerColDef { key: "bidWinDate", title: "定标时间", width: 14, default_hidden: false },
    LedgerColDef { key: "signDate", title: "合同签订时间", width: 14, default_hidden: false },
    LedgerColDef { key: "disclosureDate", title: "合同交底时间", width: 14, default_hidden: false },
    LedgerColDef { key: "firstEntryDate", title: "首次进场时间", width: 14, default_hidden: false },
    LedgerColDef { key: "compliance", title: "合规性问题", width: 18, default_hidden: false },
    LedgerColDef { key: "complaint", title: "投诉情况", width: 18, default_hidden: false },
    LedgerColDef { key: "cumSettleAmount", title: "开累结算金额", width: 16, default_hidden: false },
    LedgerColDef { key: "auditedSettleAmount", title: "审定结算额", width: 16, default_hidden: false },
    LedgerColDef { key: "cumSettleBeforeTax", title: "开累发票税前金额", width: 18, default_hidden: false },
    LedgerColDef { key: "cumInputTax", title: "开累发票进项税额", width: 16, default_hidden: false },
    LedgerColDef { key: "cumInvoiceAmount", title: "开累发票金额", width: 16, default_hidden: false },
    LedgerColDef { key: "cumPaidAmount", title: "开累付款金额", width: 16, default_hidden: false },
    LedgerColDef { key: "payableAmount", title: "应付款金额", width: 16, default_hidden: false },
    LedgerColDef { key: "unpaidAmount", title: "应付未付金额", width: 16, default_hidden: false },
    LedgerColDef { key: "debt100", title: "100%欠款", width: 16, default_hidden: false },
    LedgerColDef { key: "settleRatio", title: "已结算金额占合同比例", width: 18, default_hidden: false },
    LedgerColDef { key: "paidRatio", title: "已付款金额占结算比例", width: 18, default_hidden: false },
    LedgerColDef { key: "settleReduceAmount", title: "总结算审减额", width: 16, default_hidden: false },
    LedgerColDef { key: "yearSettle", title: "每年结算金额", width: 20, default_hidden: true },
    LedgerColDef { key: "yearPaid", title: "每年付款金额", width: 20, default_hidden: true },
];

fn ledger_column_width_px(chars: i64) -> i64 {
    (chars * 8).max(100)
}

#[derive(Clone)]
struct ChainRow {
    id: String,
    parent_contract_id: Option<String>,
    amount: Option<f64>,
    change_amount: Option<f64>,
}

fn resolve_chain_root(by_id: &HashMap<String, &ChainRow>, id: &str) -> String {
    let mut cur = match by_id.get(id) {
        Some(r) => *r,
        None => return id.to_string(),
    };
    for _ in 0..8 {
        let Some(ref pid) = cur.parent_contract_id.as_ref().filter(|s| !s.is_empty()) else {
            return cur.id.clone();
        };
        match by_id.get(pid.as_str()) {
            Some(parent) => cur = *parent,
            None => return cur.id.clone(),
        }
    }
    cur.id.clone()
}

fn resolve_chain_amounts(rows: &[ChainRow], contract_id: &str) -> (Option<String>, Option<f64>) {
    let by_id: HashMap<String, &ChainRow> = rows.iter().map(|r| (r.id.clone(), r)).collect();
    if !by_id.contains_key(contract_id) {
        return (None, None);
    }
    let root_id = resolve_chain_root(&by_id, contract_id);
    let Some(root_row) = by_id.get(&root_id) else {
        return (None, None);
    };
    let main_amt = root_row.amount.filter(|v| v.is_finite()).map(round2);
    let supp_total: f64 = round2(
        rows.iter()
            .filter(|r| r.id != root_id && resolve_chain_root(&by_id, &r.id) == root_id)
            .filter_map(|r| r.change_amount.filter(|v| v.is_finite()))
            .sum(),
    );
    let current = main_amt.map(|m| round2(m + supp_total));
    (Some(root_id), current)
}

fn calc_ledger_compliance(
    type_code: &str,
    first_entry: Option<&str>,
    bid_start: Option<&str>,
    bid_win: Option<&str>,
    sign_date: Option<&str>,
) -> &'static str {
    let entry_d = first_entry.and_then(parse_date_naive);
    if matches!(type_code, "PURCHASE_EXEC" | "LEASE_EXEC") {
        let Some(ed) = entry_d else {
            return "";
        };
        let Some(sd) = sign_date.and_then(parse_date_naive) else {
            return "时间数据不完整";
        };
        return if ed >= sd {
            "无问题"
        } else {
            "未签合同先进场"
        };
    }

    let Some(ed) = entry_d else {
        return "时间数据不完整";
    };
    let bs = bid_start.and_then(parse_date_naive);
    let bw = bid_win.and_then(parse_date_naive);
    let sd = sign_date.and_then(parse_date_naive);
    if bs.is_none() && bw.is_none() && sd.is_none() {
        return "时间数据不完整";
    }
    if let Some(d) = bs {
        if ed < d {
            return "未招标进场";
        }
    }
    if let Some(d) = bw {
        if ed < d {
            return "未定标进场";
        }
    }
    if let Some(d) = sd {
        if ed < d {
            return "未签合同进场";
        }
    }
    "无问题"
}

fn sum_invoice_tax(rows: &[(Option<f64>, Option<f64>, Option<f64>)]) -> (Option<f64>, Option<f64>) {
    if rows.is_empty() {
        return (Some(0.0), Some(0.0));
    }
    let mut before_sum = 0.0;
    let mut tax_sum = 0.0;
    let mut before_known = 0usize;
    let mut tax_known = 0usize;

    for &(before_opt, with_opt, rate_opt) in rows {
        let before = if let Some(b) = before_opt.filter(|v| v.is_finite()) {
            Some(round2(b))
        } else if let (Some(w), Some(r)) = (with_opt.filter(|v| v.is_finite()), rate_opt.filter(|v| v.is_finite())) {
            let denom = 1.0 + r / 100.0;
            if denom.is_finite() && denom != 0.0 {
                Some(round2(w / denom))
            } else {
                None
            }
        } else {
            None
        };
        let tax = if let Some(b) = before {
            if let Some(w) = with_opt.filter(|v| v.is_finite()) {
                Some(round2(w - b))
            } else if let Some(r) = rate_opt.filter(|v| v.is_finite()) {
                Some(round2((b * r) / 100.0))
            } else {
                None
            }
        } else {
            None
        };
        if let Some(b) = before {
            before_sum += b;
            before_known += 1;
        }
        if let Some(t) = tax {
            tax_sum += t;
            tax_known += 1;
        }
    }
    (
        if before_known > 0 { Some(round2(before_sum)) } else { None },
        if tax_known > 0 { Some(round2(tax_sum)) } else { None },
    )
}

fn group_sum_by_year(items: &[(Option<String>, Option<f64>)]) -> BTreeMap<String, f64> {
    let mut acc: BTreeMap<String, f64> = BTreeMap::new();
    for (month_opt, amt_opt) in items {
        let Some(k) = canonical_month_key(month_opt.as_deref()) else {
            continue;
        };
        let year = &k[..4];
        let amt = amt_opt.filter(|v| v.is_finite()).unwrap_or(0.0);
        let prev = acc.get(year).copied().unwrap_or(0.0);
        acc.insert(year.to_string(), round2(prev + amt));
    }
    acc
}

impl LocalStore {
    pub async fn get_ledger_columns(&self) -> DomainResult<Vec<Value>> {
        let raw = self.get_sys_param("ledger.columns.config", "{}").await?;
        let cfg: HashMap<String, bool> = serde_json::from_str(&raw).unwrap_or_default();
        Ok(LEDGER_COLUMNS
            .iter()
            .map(|c| {
                let visible = cfg.get(c.key).copied().unwrap_or(!c.default_hidden);
                json!({
                    "key": c.key,
                    "title": c.title,
                    "width": ledger_column_width_px(c.width),
                    "visible": visible,
                })
            })
            .collect())
    }

    pub async fn save_ledger_columns(&self, config: &Value) -> DomainResult<Vec<Value>> {
        let serialized = serde_json::to_string(config).unwrap_or_else(|_| "{}".into());
        self.set_sys_param("ledger.columns.config", &serialized, Some("合同台账列显隐配置"))
            .await?;
        self.get_ledger_columns().await
    }

    pub async fn list_ledger_contracts_page(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Value>, i64)> {
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT c.id, c.project_id, COALESCE(c.code, c.contract_code) AS code, c.name, c.type_code, c.supplier_id,
                    c.sign_date, COALESCE(c.amount, c.contract_amount) AS amount, c.tax_rate_pct, c.payment_method_code,
                    c.is_supplement, c.parent_contract_id, c.supplement_type_code, c.change_amount,
                    c.exec_status, c.archived_at, c.created_at,
                    s.name AS sup_name, s.legal_person AS sup_legal_person, s.contract_auth_person AS sup_auth_person,
                    s.contact_name AS sup_contact_name, s.contact_phone AS sup_contact_phone,
                    e.finance_code, e.procurement_src, e.is_direct_purchase, e.bid_name, e.current_pay_ratio,
                    e.supplier_category, e.bid_start_date, e.bid_win_date, e.disclosure_date, e.complaint
             FROM contracts c
             LEFT JOIN suppliers s ON s.id = c.supplier_id
             LEFT JOIN contract_exts e ON e.contract_id = c.id
             WHERE c.deleted = 0 AND c.project_id = ",
        );
        q.push_bind(project_id);
        if let Some(kw) = query.get("keyword").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            let pat = format!("%{}%", kw);
            q.push(" AND (COALESCE(c.code, c.contract_code) LIKE ");
            q.push_bind(pat.clone());
            q.push(" OR c.name LIKE ");
            q.push_bind(pat);
            q.push(")");
        }
        if let Some(cc) = query.get("contractCode").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            q.push(" AND COALESCE(c.code, c.contract_code) LIKE ");
            q.push_bind(format!("%{}%", cc));
        }
        if let Some(sid) = query.get("supplierId").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            q.push(" AND c.supplier_id = ");
            q.push_bind(sid.to_string());
        }
        if let Some(tc) = query.get("typeCode").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            q.push(" AND c.type_code = ");
            q.push_bind(tc.to_string());
        }
        if let Some(es) = query.get("execStatus").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            q.push(" AND c.exec_status = ");
            q.push_bind(es.to_string());
        }
        if let Some(sc) = query.get("supplierCategory").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            q.push(" AND e.supplier_category = ");
            q.push_bind(sc.to_string());
        }
        q.push(" ORDER BY c.created_at DESC, c.id DESC");

        let contract_rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;

        // 链计算需要项目全部合同
        let chain_db_rows = sqlx::query(
            "SELECT id, parent_contract_id, COALESCE(amount, contract_amount) AS amount, change_amount FROM contracts WHERE deleted = 0 AND project_id = ?",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let chain_rows: Vec<ChainRow> = chain_db_rows
            .into_iter()
            .map(|r| ChainRow {
                id: r.try_get("id").unwrap_or_default(),
                parent_contract_id: r.try_get("parent_contract_id").unwrap_or(None),
                amount: r.try_get("amount").unwrap_or(None),
                change_amount: r.try_get("change_amount").unwrap_or(None),
            })
            .collect();

        let all_cids: Vec<String> = contract_rows
            .iter()
            .filter_map(|r| r.try_get::<String, _>("id").ok())
            .collect();

        // 日报最早进场日期（合规性过滤需要）
        let mut entry_map: HashMap<String, Vec<String>> = HashMap::new();
        if !all_cids.is_empty() {
            let mut dq: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                "SELECT contract_id, entry_date FROM daily_reports WHERE deleted = 0 AND entry_date IS NOT NULL AND contract_id IN (",
            );
            let mut sep = dq.separated(", ");
            for id in &all_cids {
                sep.push_bind(id);
            }
            sep.push_unseparated(")");
            for r in dq.build().fetch_all(&self.pool).await.map_err(db_err)? {
                let cid: String = r.try_get("contract_id").unwrap_or_default();
                let ed: String = r.try_get("entry_date").unwrap_or_default();
                if !cid.is_empty() && !ed.is_empty() {
                    entry_map.entry(cid).or_default().push(ed);
                }
            }
        }

        // 若有 compliance 过滤，先计算合规性筛选再分页
        let compliance_filter = query
            .get("compliance")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let mut filtered_indices: Vec<usize> = Vec::new();
        let mut first_entries: Vec<Option<String>> = Vec::with_capacity(contract_rows.len());
        let mut compliances: Vec<&'static str> = Vec::with_capacity(contract_rows.len());
        for (i, r) in contract_rows.iter().enumerate() {
            let cid: String = r.try_get("id").unwrap_or_default();
            let type_code: String = r.try_get::<Option<String>, _>("type_code").unwrap_or(None).unwrap_or_default();
            let sign_date: Option<String> = r.try_get("sign_date").unwrap_or(None);
            let bid_start: Option<String> = r.try_get("bid_start_date").unwrap_or(None);
            let bid_win: Option<String> = r.try_get("bid_win_date").unwrap_or(None);
            let first_entry = entry_map.get(&cid).and_then(|dates| {
                dates
                    .iter()
                    .filter_map(|d| parse_date_naive(d).map(|nd| (nd, d.clone())))
                    .min_by_key(|(nd, _)| *nd)
                    .map(|(_, raw)| raw)
            });
            let comp = calc_ledger_compliance(
                &type_code,
                first_entry.as_deref(),
                bid_start.as_deref(),
                bid_win.as_deref(),
                sign_date.as_deref(),
            );
            first_entries.push(first_entry);
            compliances.push(comp);
            if let Some(ref cf) = compliance_filter {
                if comp == cf.as_str() {
                    filtered_indices.push(i);
                }
            } else {
                filtered_indices.push(i);
            }
        }

        let total = filtered_indices.len() as i64;
        let skip = ((page.saturating_sub(1)) * page_size) as usize;
        let page_indices: Vec<usize> = filtered_indices
            .into_iter()
            .skip(skip)
            .take(page_size as usize)
            .collect();
        let page_cids: Vec<String> = page_indices
            .iter()
            .filter_map(|&idx| contract_rows[idx].try_get::<String, _>("id").ok())
            .collect();

        // 批量查当页合同的 6 张侧表
        let mut mat_map: HashMap<String, Vec<String>> = HashMap::new();
        let mut sl_map: HashMap<String, Vec<(Option<String>, Option<f64>)>> = HashMap::new();
        let mut settle_map: HashMap<String, Vec<(Option<f64>, Option<f64>)>> = HashMap::new();
        let mut inv_map: HashMap<String, Vec<(Option<f64>, Option<f64>, Option<f64>)>> = HashMap::new();
        let mut pay_map: HashMap<String, Vec<(Option<String>, Option<f64>)>> = HashMap::new();
        let mut final_map: HashMap<String, f64> = HashMap::new();

        if !page_cids.is_empty() {
            // contract_materials
            {
                let mut mq: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                    "SELECT cm.contract_id, mb.name FROM contract_materials cm LEFT JOIN material_bases mb ON mb.id = cm.material_base_id WHERE cm.deleted = 0 AND cm.contract_id IN (",
                );
                let mut sep = mq.separated(", ");
                for id in &page_cids {
                    sep.push_bind(id);
                }
                sep.push_unseparated(")");
                for r in mq.build().fetch_all(&self.pool).await.map_err(db_err)? {
                    let cid: String = r.try_get("contract_id").unwrap_or_default();
                    if let Some(name) = r.try_get::<Option<String>, _>("name").unwrap_or(None) {
                        if !name.is_empty() {
                            let list = mat_map.entry(cid).or_default();
                            if !list.contains(&name) {
                                list.push(name);
                            }
                        }
                    }
                }
            }
            // settlement_ledgers
            {
                let mut sq: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                    "SELECT contract_id, settle_month, month_settle_amount FROM settlement_ledgers WHERE deleted = 0 AND contract_id IN (",
                );
                let mut sep = sq.separated(", ");
                for id in &page_cids {
                    sep.push_bind(id);
                }
                sep.push_unseparated(")");
                for r in sq.build().fetch_all(&self.pool).await.map_err(db_err)? {
                    let cid: String = r.try_get("contract_id").unwrap_or_default();
                    sl_map.entry(cid).or_default().push((
                        r.try_get("settle_month").unwrap_or(None),
                        r.try_get("month_settle_amount").unwrap_or(None),
                    ));
                }
            }
            // settlements (not DRAFT)
            {
                let mut sq: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                    "SELECT contract_id, actual_amount, amount FROM settlements WHERE deleted = 0 AND (status_code IS NULL OR status_code <> 'DRAFT') AND contract_id IN (",
                );
                let mut sep = sq.separated(", ");
                for id in &page_cids {
                    sep.push_bind(id);
                }
                sep.push_unseparated(")");
                for r in sq.build().fetch_all(&self.pool).await.map_err(db_err)? {
                    let cid: String = r.try_get("contract_id").unwrap_or_default();
                    settle_map.entry(cid).or_default().push((
                        r.try_get("actual_amount").unwrap_or(None),
                        r.try_get("amount").unwrap_or(None),
                    ));
                }
            }
            // invoices (counted)
            {
                let mut iq: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                    "SELECT contract_id, amount_before_tax, amount_with_tax, tax_rate_pct FROM invoices WHERE deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED')) AND contract_id IN (",
                );
                let mut sep = iq.separated(", ");
                for id in &page_cids {
                    sep.push_bind(id);
                }
                sep.push_unseparated(")");
                for r in iq.build().fetch_all(&self.pool).await.map_err(db_err)? {
                    let cid: String = r.try_get("contract_id").unwrap_or_default();
                    inv_map.entry(cid).or_default().push((
                        r.try_get("amount_before_tax").unwrap_or(None),
                        r.try_get("amount_with_tax").unwrap_or(None),
                        r.try_get("tax_rate_pct").unwrap_or(None),
                    ));
                }
            }
            // payment_records (counted)
            {
                let mut pq: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                    "SELECT contract_id, pay_month, amount FROM payment_records WHERE deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('FAILED', 'REFUNDED')) AND contract_id IN (",
                );
                let mut sep = pq.separated(", ");
                for id in &page_cids {
                    sep.push_bind(id);
                }
                sep.push_unseparated(")");
                for r in pq.build().fetch_all(&self.pool).await.map_err(db_err)? {
                    let cid: String = r.try_get("contract_id").unwrap_or_default();
                    pay_map.entry(cid).or_default().push((
                        r.try_get("pay_month").unwrap_or(None),
                        r.try_get("amount").unwrap_or(None),
                    ));
                }
            }
            // final_settlements (SETTLED)
            {
                let mut fq: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                    "SELECT contract_id, total_amount FROM final_settlements WHERE deleted = 0 AND status_code = 'SETTLED' AND contract_id IN (",
                );
                let mut sep = fq.separated(", ");
                for id in &page_cids {
                    sep.push_bind(id);
                }
                sep.push_unseparated(")");
                for r in fq.build().fetch_all(&self.pool).await.map_err(db_err)? {
                    let cid: String = r.try_get("contract_id").unwrap_or_default();
                    if let Some(ta) = r.try_get::<Option<f64>, _>("total_amount").unwrap_or(None) {
                        final_map.insert(cid, ta);
                    }
                }
            }
        }

        let exec_map = self.dict_name_map("contract_execution_status").await?;
        let pay_method_map = self.dict_name_map("payment_method").await?;
        let yes_no_map = self.dict_name_map("yes_no").await?;
        let sup_type_map = self.dict_name_map("supplement_agreement_type").await?;
        let proc_map = self.dict_name_map("procurement_source").await?;
        let direct_map = self.dict_name_map("is_direct_purchase").await?;
        let sup_cat_map = self.dict_name_map("supplier_category").await?;

        let dict_label = |map: &HashMap<String, String>, code: Option<&str>| -> String {
            match code.filter(|s| !s.is_empty()) {
                Some(c) => map.get(c).cloned().unwrap_or_else(|| c.to_string()),
                None => String::new(),
            }
        };

        let mut out = Vec::with_capacity(page_indices.len());
        for (pos, &idx) in page_indices.iter().enumerate() {
            let r = &contract_rows[idx];
            let cid: String = r.try_get("id").map_err(db_err)?;
            let code: Option<String> = r.try_get("code").unwrap_or(None);
            let name: String = r.try_get("name").unwrap_or_default();
            let amount: Option<f64> = r.try_get::<Option<f64>, _>("amount").unwrap_or(None).filter(|v| v.is_finite());
            let tax_rate: Option<f64> = r.try_get::<Option<f64>, _>("tax_rate_pct").unwrap_or(None).filter(|v| v.is_finite());
            let current_pay_ratio: Option<f64> = r.try_get::<Option<f64>, _>("current_pay_ratio").unwrap_or(None).filter(|v| v.is_finite());

            let (chain_root_id, current_amount) = resolve_chain_amounts(&chain_rows, &cid);
            let material_names = mat_map.get(&cid).map(|v| v.join("、")).unwrap_or_default();

            let sl_rows = sl_map.get(&cid).map(Vec::as_slice).unwrap_or(&[]);
            let cum_settle_amount: f64 = sl_rows.iter().filter_map(|(_, a)| *a).sum();
            let settle_rows = settle_map.get(&cid).map(Vec::as_slice).unwrap_or(&[]);
            let audited_settle_amount: f64 = settle_rows
                .iter()
                .filter_map(|(act, amt)| act.or(*amt))
                .sum();
            let submitted_settle_amount: f64 = settle_rows
                .iter()
                .filter_map(|(act, amt)| amt.or(*act))
                .sum();

            let inv_rows = inv_map.get(&cid).map(Vec::as_slice).unwrap_or(&[]);
            let (cum_settle_before_tax, cum_input_tax) = sum_invoice_tax(inv_rows);
            let cum_invoice_amount: f64 = inv_rows.iter().filter_map(|(_, wt, _)| *wt).sum();

            let pay_rows = pay_map.get(&cid).map(Vec::as_slice).unwrap_or(&[]);
            let cum_paid_amount: f64 = pay_rows.iter().filter_map(|(_, a)| *a).sum();

            let year_settle = group_sum_by_year(sl_rows);
            let year_paid = group_sum_by_year(pay_rows);

            let final_settle_amount = final_map.get(&cid).copied();
            let debt_base = final_settle_amount.map(round2).unwrap_or_else(|| round2(cum_settle_amount));
            let payable_amount = current_pay_ratio.map(|pr| round2(round2(audited_settle_amount) * pr));
            let unpaid_amount = payable_amount.map(|pa| round2(pa - round2(cum_paid_amount)));
            let debt100 = round2(debt_base - round2(cum_paid_amount));
            let settle_ratio = current_amount
                .filter(|ca| *ca != 0.0)
                .map(|ca| round2((round2(cum_settle_amount) / ca) * 100.0));
            let paid_ratio = if round2(cum_settle_amount) != 0.0 {
                Some(round2((round2(cum_paid_amount) / round2(cum_settle_amount)) * 100.0))
            } else {
                None
            };
            let amount_filled = current_amount.is_some();

            let sign_date: Option<String> = r.try_get("sign_date").unwrap_or(None);
            let bid_start: Option<String> = r.try_get("bid_start_date").unwrap_or(None);
            let bid_win: Option<String> = r.try_get("bid_win_date").unwrap_or(None);
            let disclosure: Option<String> = r.try_get("disclosure_date").unwrap_or(None);

            let fmt_d = |d: Option<&str>| -> Option<String> {
                let k = day_key_opt(d);
                if k.is_empty() { None } else { Some(k) }
            };

            let row_index = if compliance_filter.is_some() {
                skip + pos + 1
            } else {
                pos + 1
            };

            let mut obj = Map::new();
            obj.insert("id".into(), json!(cid));
            obj.insert("index".into(), json!(row_index));
            obj.insert("contractCode".into(), json!(code));
            obj.insert("archivedAt".into(), json!(r.try_get::<Option<String>, _>("archived_at").unwrap_or(None)));
            obj.insert("financeCode".into(), json!(r.try_get::<Option<String>, _>("finance_code").unwrap_or(None)));
            obj.insert("supplierName".into(), json!(r.try_get::<Option<String>, _>("sup_name").unwrap_or(None)));
            obj.insert("materialNames".into(), json!(material_names));
            obj.insert("procurementSource".into(), json!(dict_label(&proc_map, r.try_get::<Option<String>, _>("procurement_src").unwrap_or(None).as_deref())));
            obj.insert("isDirectPurchase".into(), json!(dict_label(&direct_map, r.try_get::<Option<String>, _>("is_direct_purchase").unwrap_or(None).as_deref())));
            obj.insert("contractName".into(), json!(name));
            obj.insert("bidName".into(), json!(r.try_get::<Option<String>, _>("bid_name").unwrap_or(None)));
            obj.insert("execStatus".into(), json!(dict_label(&exec_map, r.try_get::<Option<String>, _>("exec_status").unwrap_or(None).as_deref())));
            obj.insert("supplierCategory".into(), json!(dict_label(&sup_cat_map, r.try_get::<Option<String>, _>("supplier_category").unwrap_or(None).as_deref())));
            obj.insert("legalPerson".into(), json!(r.try_get::<Option<String>, _>("sup_legal_person").unwrap_or(None)));
            obj.insert("authPerson".into(), json!(r.try_get::<Option<String>, _>("sup_auth_person").unwrap_or(None)));
            obj.insert("contactName".into(), json!(r.try_get::<Option<String>, _>("sup_contact_name").unwrap_or(None)));
            obj.insert("contactPhone".into(), json!(r.try_get::<Option<String>, _>("sup_contact_phone").unwrap_or(None)));
            obj.insert("amount".into(), json!(amount));
            obj.insert("currentAmount".into(), json!(current_amount));
            obj.insert("taxRate".into(), json!(tax_rate));
            obj.insert("taxRatePct".into(), json!(tax_rate));
            obj.insert("currentPayRatio".into(), json!(current_pay_ratio));
            obj.insert("paymentMethod".into(), json!(dict_label(&pay_method_map, r.try_get::<Option<String>, _>("payment_method_code").unwrap_or(None).as_deref())));
            obj.insert("isSupplement".into(), json!(dict_label(&yes_no_map, r.try_get::<Option<String>, _>("is_supplement").unwrap_or(None).as_deref())));
            obj.insert("chainRootId".into(), json!(chain_root_id));
            obj.insert("supplementType".into(), json!(dict_label(&sup_type_map, r.try_get::<Option<String>, _>("supplement_type_code").unwrap_or(None).as_deref())));
            obj.insert("bidStartDate".into(), json!(fmt_d(bid_start.as_deref())));
            obj.insert("bidWinDate".into(), json!(fmt_d(bid_win.as_deref())));
            obj.insert("signDate".into(), json!(fmt_d(sign_date.as_deref())));
            obj.insert("disclosureDate".into(), json!(fmt_d(disclosure.as_deref())));
            obj.insert("firstEntryDate".into(), json!(fmt_d(first_entries[idx].as_deref())));
            obj.insert("compliance".into(), json!(compliances[idx]));
            obj.insert("complaint".into(), json!(r.try_get::<Option<String>, _>("complaint").unwrap_or(None)));
            obj.insert("cumSettleAmount".into(), json!(round4(cum_settle_amount)));
            obj.insert("auditedSettleAmount".into(), json!(round4(audited_settle_amount)));
            obj.insert("cumSettleBeforeTax".into(), json!(cum_settle_before_tax));
            obj.insert("cumInputTax".into(), json!(cum_input_tax));
            obj.insert("cumInvoiceAmount".into(), json!(round4(cum_invoice_amount)));
            obj.insert("cumPaidAmount".into(), json!(round4(cum_paid_amount)));
            obj.insert("payableAmount".into(), json!(payable_amount));
            obj.insert("unpaidAmount".into(), json!(unpaid_amount));
            obj.insert("debt100".into(), json!(debt100));
            obj.insert("settleRatio".into(), json!(settle_ratio));
            obj.insert("paidRatio".into(), json!(paid_ratio));
            obj.insert("amountFilled".into(), json!(amount_filled));
            obj.insert("settleReduceAmount".into(), json!(round4(submitted_settle_amount - audited_settle_amount)));
            obj.insert("yearSettle".into(), json!(year_settle));
            obj.insert("yearPaid".into(), json!(year_paid));
            out.push(Value::Object(obj));
        }

        Ok((out, total))
    }

    pub async fn get_ledger_summary(&self, project_id: &str) -> DomainResult<Value> {
        let (list, _) = self
            .list_ledger_contracts_page(project_id, &HashMap::new(), 1, 10_000)
            .await?;

        let mut by_root: HashMap<String, Option<f64>> = HashMap::new();
        let mut settle_amount = 0.0;
        let mut invoice_amount = 0.0;
        let mut paid_amount = 0.0;
        let mut payable_amount = 0.0;
        let mut debt100 = 0.0;
        let mut compliance_issues = 0usize;

        for r in &list {
            let id = r.get("id").and_then(Value::as_str).unwrap_or("");
            let root = r
                .get("chainRootId")
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_string();
            let curr = r.get("currentAmount").and_then(Value::as_f64);
            by_root.entry(root).or_insert(curr);

            settle_amount += r.get("cumSettleAmount").and_then(Value::as_f64).unwrap_or(0.0);
            invoice_amount += r.get("cumInvoiceAmount").and_then(Value::as_f64).unwrap_or(0.0);
            paid_amount += r.get("cumPaidAmount").and_then(Value::as_f64).unwrap_or(0.0);
            payable_amount += r.get("payableAmount").and_then(Value::as_f64).unwrap_or(0.0);
            debt100 += r.get("debt100").and_then(Value::as_f64).unwrap_or(0.0);

            if let Some(comp) = r.get("compliance").and_then(Value::as_str) {
                if !comp.is_empty() && comp != "无问题" {
                    compliance_issues += 1;
                }
            }
        }

        let amount_missing_count = by_root.values().filter(|v| v.is_none()).count();
        let contract_amount = round2(by_root.values().filter_map(|v| *v).sum());

        Ok(json!({
            "contractCount": list.len(),
            "amountMissingCount": amount_missing_count,
            "contractAmount": contract_amount,
            "settleAmount": round4(settle_amount),
            "invoiceAmount": round4(invoice_amount),
            "paidAmount": round4(paid_amount),
            "payableAmount": round4(payable_amount),
            "debt100": round4(debt100),
            "complianceIssues": compliance_issues,
        }))
    }

    pub async fn export_ledger_xlsx(&self, project_id: &str) -> DomainResult<Vec<u8>> {
        let (list, _) = self
            .list_ledger_contracts_page(project_id, &HashMap::new(), 1, 10_000)
            .await?;
        let now_year = chrono::Local::now().year();
        let mut years: BTreeSet<String> = BTreeSet::new();
        for y in (now_year - 2)..=now_year {
            years.insert(y.to_string());
        }
        for r in &list {
            if let Some(obj) = r.get("yearSettle").and_then(Value::as_object) {
                for k in obj.keys() {
                    if k.len() == 4 && k.chars().all(|c| c.is_ascii_digit()) {
                        years.insert(k.clone());
                    }
                }
            }
            if let Some(obj) = r.get("yearPaid").and_then(Value::as_object) {
                for k in obj.keys() {
                    if k.len() == 4 && k.chars().all(|c| c.is_ascii_digit()) {
                        years.insert(k.clone());
                    }
                }
            }
            for k in ["signDate", "firstEntryDate"] {
                if let Some(s) = r.get(k).and_then(Value::as_str) {
                    if s.len() >= 4 && s[..4].chars().all(|c| c.is_ascii_digit()) {
                        years.insert(s[..4].to_string());
                    }
                }
            }
        }
        let year_list: Vec<String> = years.into_iter().collect();

        let mut header_strings: Vec<String> = vec![
            "序号".into(),
            "合同编号".into(),
            "财务一体化合同编号".into(),
            "供应单位".into(),
            "供应材料".into(),
            "采购来源".into(),
            "是否厂家直采".into(),
            "合同名称".into(),
            "招标名称".into(),
            "合同执行情况".into(),
            "分供方类别".into(),
            "法人".into(),
            "授权人".into(),
            "联系人".into(),
            "联系电话".into(),
            "合同额".into(),
            "税率".into(),
            "当前合同付款比例".into(),
            "合同约定付款方式".into(),
            "是否补充协议".into(),
            "补充协议类型".into(),
            "开始招标时间".into(),
            "定标时间".into(),
            "合同签订时间".into(),
            "合同交底时间".into(),
            "首次进场时间".into(),
            "合规性问题".into(),
            "投诉情况".into(),
            "开累结算金额".into(),
            "审定结算额".into(),
            "开累发票税前金额".into(),
            "开累发票进项税额".into(),
            "开累发票金额".into(),
            "开累付款金额".into(),
            "应付款金额".into(),
            "应付未付金额".into(),
            "100%欠款".into(),
            "合同当前金额".into(),
            "已结算金额占合同比例".into(),
            "已付款金额占结算比例".into(),
            "总结算审减额".into(),
        ];
        for y in &year_list {
            header_strings.push(format!("{}年结算金额", y));
        }
        for y in &year_list {
            header_strings.push(format!("{}年付款金额", y));
        }
        let headers: Vec<&str> = header_strings.iter().map(String::as_str).collect();

        let s_val = |r: &Value, k: &str| -> String {
            r.get(k).and_then(Value::as_str).unwrap_or("").to_string()
        };
        let n_val = |r: &Value, k: &str| -> String {
            r.get(k)
                .and_then(Value::as_f64)
                .map(|v| format!("{:.2}", v))
                .unwrap_or_default()
        };

        let mut rows = Vec::with_capacity(list.len());
        for r in &list {
            let mut row = vec![
                r.get("index").and_then(Value::as_i64).map(|v| v.to_string()).unwrap_or_default(),
                s_val(r, "contractCode"),
                s_val(r, "financeCode"),
                s_val(r, "supplierName"),
                s_val(r, "materialNames"),
                s_val(r, "procurementSource"),
                s_val(r, "isDirectPurchase"),
                s_val(r, "contractName"),
                s_val(r, "bidName"),
                s_val(r, "execStatus"),
                s_val(r, "supplierCategory"),
                s_val(r, "legalPerson"),
                s_val(r, "authPerson"),
                s_val(r, "contactName"),
                s_val(r, "contactPhone"),
                n_val(r, "amount"),
                r.get("taxRatePct").and_then(Value::as_f64).map(|v| format!("{}%", v)).unwrap_or_default(),
                r.get("currentPayRatio").and_then(Value::as_f64).map(|v| format!("{:.2}%", v * 100.0)).unwrap_or_default(),
                s_val(r, "paymentMethod"),
                s_val(r, "isSupplement"),
                s_val(r, "supplementType"),
                s_val(r, "bidStartDate"),
                s_val(r, "bidWinDate"),
                s_val(r, "signDate"),
                s_val(r, "disclosureDate"),
                s_val(r, "firstEntryDate"),
                s_val(r, "compliance"),
                s_val(r, "complaint"),
                n_val(r, "cumSettleAmount"),
                n_val(r, "auditedSettleAmount"),
                n_val(r, "cumSettleBeforeTax"),
                n_val(r, "cumInputTax"),
                n_val(r, "cumInvoiceAmount"),
                n_val(r, "cumPaidAmount"),
                n_val(r, "payableAmount"),
                n_val(r, "unpaidAmount"),
                n_val(r, "debt100"),
                n_val(r, "currentAmount"),
                r.get("settleRatio").and_then(Value::as_f64).map(|v| format!("{:.2}%", v)).unwrap_or_default(),
                r.get("paidRatio").and_then(Value::as_f64).map(|v| format!("{:.2}%", v)).unwrap_or_default(),
                n_val(r, "settleReduceAmount"),
            ];
            let ys = r.get("yearSettle").and_then(Value::as_object).cloned().unwrap_or_else(Map::new);
            for y in &year_list {
                row.push(ys.get(y).and_then(Value::as_f64).map(|v| format!("{:.2}", v)).unwrap_or_default());
            }
            let yp = r.get("yearPaid").and_then(Value::as_object).cloned().unwrap_or_else(Map::new);
            for y in &year_list {
                row.push(yp.get(y).and_then(Value::as_f64).map(|v| format!("{:.2}", v)).unwrap_or_default());
            }
            rows.push(row);
        }

        ooxml::write_xlsx("合同台账", &headers, &rows)
            .map_err(|e| DomainError::Internal(format!("生成合同台账导出失败: {}", e)))
    }
}

impl LedgerRepo for LocalStore {
    async fn list_ledger_contracts(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Value>, i64)> {
        self.list_ledger_contracts_page(project_id, query, page, page_size)
            .await
    }

    async fn ledger_summary(&self, project_id: &str) -> DomainResult<Value> {
        self.get_ledger_summary(project_id).await
    }
}
