//! Batch 2 数据库迁移（contracts 扩表 + 履约链 14 张业务表 + 跨模块引用的幂等建表/补列）。

use super::LocalStore;
pub(crate) use chrono::{Datelike, NaiveDate};
use chrono::{DateTime, SecondsFormat, Utc};
use cms_domain::{DomainError, DomainResult};
use serde_json::Value;
use sqlx::Executor;

pub(crate) fn json_num(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    if v.is_null() {
        return None;
    }
    if let Some(n) = v.as_f64() {
        return n.is_finite().then_some(n);
    }
    if let Some(s) = v.as_str() {
        return cms_calc::calc_num(s);
    }
    None
}

pub(crate) fn json_i64(v: Option<&Value>) -> Option<i64> {
    let v = v?;
    if v.is_null() {
        return None;
    }
    if let Some(i) = v.as_i64() {
        return Some(i);
    }
    if let Some(f) = v.as_f64() {
        return f.is_finite().then_some(f.trunc() as i64);
    }
    if let Some(s) = v.as_str() {
        return cms_calc::calc_num(s).map(|n| n.trunc() as i64);
    }
    None
}

#[allow(dead_code)]
pub(crate) fn round2_opt(v: Option<f64>) -> Option<f64> {
    v.and_then(|n| cms_calc::calc_round(Some(n), 2))
}

pub(crate) fn round4_opt(v: Option<f64>) -> Option<f64> {
    v.and_then(|n| cms_calc::calc_round(Some(n), 4))
}

pub(crate) fn calc_price_with_tax_opt(price_before: Option<f64>, tax_pct: Option<f64>) -> Option<f64> {
    let p = price_before?;
    let t = tax_pct?;
    cms_calc::calc_calc_price_with_tax(&p.to_string(), &t.to_string(), 4)
}

pub(crate) fn calc_total_with_tax_opt(price_with_tax: Option<f64>, qty: Option<f64>, digits: i32) -> Option<f64> {
    let p = price_with_tax?;
    let q = qty?;
    cms_calc::calc_calc_total_with_tax(&p.to_string(), &q.to_string(), digits)
}

pub(crate) fn sum_amounts_2(vals: &[f64]) -> f64 {
    cms_calc::calc_sum_rounded(vals, 2)
}

pub(crate) fn parse_date_ymd(s: &str) -> Option<NaiveDate> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(t) {
        return Some(dt.with_timezone(&Utc).date_naive());
    }
    if t.len() >= 10 {
        if let Ok(d) = NaiveDate::parse_from_str(&t[..10], "%Y-%m-%d") {
            return Some(d);
        }
        if let Ok(d) = NaiveDate::parse_from_str(&t[..10], "%Y/%m/%d") {
            return Some(d);
        }
    }
    None
}

pub(crate) fn normalize_date_str(v: Option<&Value>) -> Option<String> {
    let v = v?;
    if v.is_null() {
        return None;
    }
    let s = v.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true));
    }
    if let Some(d) = parse_date_ymd(s) {
        return Some(format!("{}T00:00:00.000Z", d.format("%Y-%m-%d")));
    }
    None
}

pub(crate) fn format_ymd(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

pub(crate) fn start_day_of_date(s: Option<&str>) -> u32 {
    s.and_then(parse_date_ymd).map(|d| d.day()).unwrap_or(1)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (ny, nm) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1)
        .and_then(|d| d.pred_opt())
        .map(|d| d.day())
        .unwrap_or(28)
}

fn period_start_date(year: i32, month: u32, start_day: u32) -> NaiveDate {
    let dim = days_in_month(year, month);
    let day = start_day.max(1).min(dim);
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn shift_month(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let total = year * 12 + (month as i32 - 1) + delta;
    let ny = total.div_euclid(12);
    let nm = (total.rem_euclid(12) + 1) as u32;
    (ny, nm)
}

#[derive(Debug, Clone)]
pub(crate) struct SettlementPeriodBounds {
    pub month: String,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub end_exclusive: NaiveDate,
}

pub(crate) fn current_settlement_period(start_day: u32, ref_date: NaiveDate) -> SettlementPeriodBounds {
    let y = ref_date.year();
    let m = ref_date.month();
    let this_start = period_start_date(y, m, start_day);
    let (start, next_start) = if ref_date >= this_start {
        let (ny, nm) = shift_month(y, m, 1);
        (this_start, period_start_date(ny, nm, start_day))
    } else {
        let (py, pm) = shift_month(y, m, -1);
        (period_start_date(py, pm, start_day), this_start)
    };
    let end = next_start.pred_opt().unwrap_or(next_start);
    let month = format!("{:04}-{:02}", end.year(), end.month());
    SettlementPeriodBounds {
        month,
        start,
        end,
        end_exclusive: next_start,
    }
}

pub(crate) fn previous_settlement_period(start_day: u32, ref_date: NaiveDate) -> SettlementPeriodBounds {
    let cur = current_settlement_period(start_day, ref_date);
    let day_before = cur.start.pred_opt().unwrap_or(cur.start);
    current_settlement_period(start_day, day_before)
}

pub(crate) fn period_key_of(start_day: u32, date_str: Option<&str>) -> Option<String> {
    let d = date_str.and_then(parse_date_ymd)?;
    Some(current_settlement_period(start_day, d).month)
}

pub(crate) fn canonical_month_key(s: Option<&str>) -> Option<String> {
    let raw = s?.trim();
    if raw.is_empty() {
        return None;
    }
    let digits: Vec<char> = raw.chars().collect();
    if digits.len() >= 6 && digits[..4].iter().all(|c| c.is_ascii_digit()) {
        let y: i32 = raw[..4].parse().ok()?;
        let rest = raw[4..].trim_start_matches(['-', '/', '.', '年']);
        let m_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let m: u32 = m_str.parse().ok()?;
        if (1..=12).contains(&m) {
            return Some(format!("{:04}-{:02}", y, m));
        }
    }
    None
}

pub(crate) fn period_month_key(text: Option<&str>) -> Option<String> {
    canonical_month_key(text)
}

impl LocalStore {
    pub async fn migrate_batch2(&self) -> DomainResult<()> {
        // 1. 升级 contracts 表（保留既有 contract_code / contract_amount 兼容列）
        let contract_cols = [
            ("code", "TEXT"),
            ("type_code", "TEXT"),
            ("sub_type_code", "TEXT"),
            ("amount", "REAL"),
            ("tax_rate_pct", "REAL"),
            ("payment_method_code", "TEXT"),
            ("is_framework", "TEXT"),
            ("is_supplement", "TEXT"),
            ("parent_contract_id", "TEXT"),
            ("year_seq", "TEXT"),
            ("code_abbr_used", "TEXT"),
            ("supplement_seq", "INTEGER"),
            ("supplement_type_code", "TEXT"),
            ("change_amount", "REAL"),
            ("change_qty", "REAL"),
            ("change_effective_date", "TEXT"),
            ("exec_status", "TEXT"),
            ("template_id", "TEXT"),
            ("form_data", "TEXT"),
            ("material_description", "TEXT"),
            ("technical_clause_id", "TEXT"),
            ("quality_clause_id", "TEXT"),
            ("payment_clause_id", "TEXT"),
            ("acceptance_clause_id", "TEXT"),
            ("signed_file_path", "TEXT"),
            ("signed_file_name", "TEXT"),
            ("signed_date", "TEXT"),
            ("signed_remark", "TEXT"),
            ("signed_at", "TEXT"),
            ("supplier_snapshot", "TEXT"),
            ("payment_mode", "TEXT"),
            ("monthly_rate", "REAL"),
            ("grace_days", "INTEGER"),
            ("interest_cap_ratio", "REAL"),
            ("created_by", "TEXT"),
            ("task_id", "TEXT"),
            ("archived_at", "TEXT"),
            ("archived_by", "TEXT"),
        ];
        for (col, def) in contract_cols {
            self.ensure_column("contracts", col, def).await?;
        }

        // 回填旧行 code / amount
        self.pool
            .execute(
                r#"
                UPDATE contracts
                SET code = COALESCE(NULLIF(code, ''), contract_code)
                WHERE (code IS NULL OR code = '') AND contract_code IS NOT NULL AND contract_code <> '';
                UPDATE contracts
                SET amount = COALESCE(amount, contract_amount)
                WHERE amount IS NULL AND contract_amount IS NOT NULL;
                CREATE UNIQUE INDEX IF NOT EXISTS idx_contracts_code_unique
                    ON contracts(code) WHERE deleted = 0 AND code IS NOT NULL AND code <> '';
                CREATE UNIQUE INDEX IF NOT EXISTS idx_contracts_parent_supp_seq
                    ON contracts(parent_contract_id, supplement_seq)
                    WHERE deleted = 0 AND parent_contract_id IS NOT NULL AND supplement_seq IS NOT NULL;
                "#,
            )
            .await
            .map_err(|e| DomainError::Storage(format!("升级 contracts 索引失败: {}", e)))?;

        // 2. projects / suppliers 扩展列（供编号规则、结算起始日、供应商快照、Word 导出读取）
        for (col, def) in [
            ("code_abbr", "TEXT"),
            ("branch_company", "TEXT"),
            ("branch_company_abbr", "TEXT"),
            ("undertaker", "TEXT"),
            ("package_leader", "TEXT"),
            ("project_manager", "TEXT"),
            ("industry_type", "TEXT"),
            ("material_origin", "TEXT"),
            ("settlement_start_date", "TEXT"),
        ] {
            self.ensure_column("projects", col, def).await?;
        }
        for (col, def) in [
            ("legal_phone", "TEXT"),
            ("contract_auth_person", "TEXT"),
            ("contract_auth_phone", "TEXT"),
            ("contract_auth_id_no", "TEXT"),
            ("contact_email", "TEXT"),
            ("bank_name", "TEXT"),
            ("bank_account", "TEXT"),
            ("address", "TEXT"),
            ("remark", "TEXT"),
            ("project_id", "TEXT"),
        ] {
            self.ensure_column("suppliers", col, def).await?;
        }

        // 3. Batch 2 自有表 + 跨模块引用表（均 CREATE TABLE IF NOT EXISTS，兼容其他 Batch 并行合并）
        self.pool
            .execute(
                r#"
                CREATE TABLE IF NOT EXISTS contract_exts (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL UNIQUE,
                    finance_code TEXT,
                    procurement_src TEXT,
                    is_direct_purchase TEXT,
                    bid_name TEXT,
                    current_pay_ratio REAL,
                    settlement_pay_ratio REAL,
                    supplier_category TEXT,
                    bid_start_date TEXT,
                    bid_win_date TEXT,
                    disclosure_date TEXT,
                    complaint TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS contract_attachments (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    file_name TEXT NOT NULL,
                    url TEXT NOT NULL,
                    size INTEGER,
                    created_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_contract_attachments_contract ON contract_attachments(contract_id);

                CREATE TABLE IF NOT EXISTS contract_fulfillments (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT NOT NULL,
                    name TEXT NOT NULL,
                    plan_date TEXT,
                    actual_date TEXT,
                    owner TEXT,
                    status_code TEXT,
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_contract_fulfillments_proj_contract ON contract_fulfillments(project_id, contract_id, deleted);

                CREATE TABLE IF NOT EXISTS contract_change_logs (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    field TEXT NOT NULL,
                    field_label TEXT,
                    before_value TEXT,
                    after_value TEXT,
                    operator_id TEXT,
                    operator TEXT,
                    created_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_contract_change_logs_contract ON contract_change_logs(contract_id, created_at);

                CREATE TABLE IF NOT EXISTS contract_material_pools (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    material_base_id TEXT NOT NULL,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    UNIQUE(contract_id, material_base_id)
                );
                CREATE INDEX IF NOT EXISTS idx_contract_material_pools_contract ON contract_material_pools(contract_id);

                CREATE TABLE IF NOT EXISTS contract_draft_materials (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    material_base_id TEXT NOT NULL,
                    seq_no INTEGER,
                    unit TEXT,
                    qty REAL,
                    price_before_tax REAL,
                    tax_rate_pct REAL,
                    price_with_tax REAL,
                    total_with_tax REAL,
                    remark TEXT,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    UNIQUE(contract_id, material_base_id)
                );
                CREATE INDEX IF NOT EXISTS idx_contract_draft_materials_contract ON contract_draft_materials(contract_id);

                CREATE TABLE IF NOT EXISTS daily_reports (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    material_base_id TEXT,
                    period_year INTEGER,
                    period_month INTEGER,
                    entry_date TEXT,
                    exit_date TEXT,
                    contract_id TEXT,
                    is_asset TEXT,
                    is_safety_material TEXT,
                    asset_supervision TEXT,
                    department TEXT,
                    personnel TEXT,
                    asset_status TEXT,
                    source_code TEXT,
                    material_category TEXT,
                    material_type TEXT,
                    material_name TEXT,
                    steel_brand TEXT,
                    steel_count INTEGER,
                    spec TEXT,
                    unit TEXT,
                    weigh_qty REAL,
                    deduct_qty REAL,
                    settle_qty REAL,
                    is_weighed TEXT,
                    no_accept_reason TEXT,
                    price_before_tax REAL,
                    tax_rate_pct REAL,
                    price_after_tax REAL,
                    amount_before_tax REAL,
                    amount_after_tax REAL,
                    supplier_id TEXT,
                    receive_unit TEXT,
                    receiver TEXT,
                    labor_contract TEXT,
                    use_position TEXT,
                    is_proxy TEXT,
                    plate_no TEXT,
                    receipt_no TEXT,
                    receipt_order_id TEXT,
                    remark TEXT,
                    subcontract_period TEXT,
                    income_price REAL,
                    income_amount REAL,
                    std_price REAL,
                    std_amount REAL,
                    confirm_status_code TEXT,
                    confirmed_by TEXT,
                    confirmed_at TEXT,
                    confirm_remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_daily_reports_proj_contract ON daily_reports(project_id, contract_id, deleted);
                CREATE INDEX IF NOT EXISTS idx_daily_reports_receipt ON daily_reports(receipt_order_id);

                CREATE TABLE IF NOT EXISTS receipt_orders (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    order_no TEXT NOT NULL,
                    supplier_id TEXT,
                    supplier_name TEXT,
                    supplier_type TEXT,
                    supply_unit_id TEXT,
                    receiving_unit_id TEXT,
                    receiving_unit_name TEXT,
                    receiving_unit_type TEXT,
                    subcontract_id TEXT,
                    subcontract_name TEXT,
                    supply_subcontract_id TEXT,
                    supply_subcontract_name TEXT,
                    subcontractor_id TEXT,
                    is_asset_flag TEXT,
                    order_date TEXT,
                    receiver TEXT,
                    material_contract_id TEXT,
                    material_contract_no TEXT,
                    settlement_id TEXT,
                    status TEXT NOT NULL DEFAULT 'DRAFT',
                    scan_url TEXT,
                    scan_file_name TEXT,
                    pushed_at TEXT,
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE UNIQUE INDEX IF NOT EXISTS idx_receipt_orders_proj_no
                    ON receipt_orders(project_id, order_no) WHERE deleted = 0;
                CREATE INDEX IF NOT EXISTS idx_receipt_orders_contract ON receipt_orders(material_contract_id);
                CREATE INDEX IF NOT EXISTS idx_receipt_orders_settlement ON receipt_orders(settlement_id);

                CREATE TABLE IF NOT EXISTS receipt_order_details (
                    id TEXT PRIMARY KEY,
                    order_id TEXT NOT NULL,
                    material_id TEXT,
                    category_level1 TEXT,
                    category_level2 TEXT,
                    material_name TEXT,
                    spec_model TEXT,
                    unit TEXT,
                    contract_qty REAL,
                    delivery_qty REAL,
                    received_qty REAL,
                    price_before_tax REAL,
                    tax_rate_pct REAL,
                    price_with_tax REAL,
                    total_price REAL,
                    usage_part TEXT,
                    custodian TEXT,
                    brand TEXT,
                    remark TEXT,
                    is_agent_purchase TEXT,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_receipt_order_details_order ON receipt_order_details(order_id);

                CREATE TABLE IF NOT EXISTS settlements (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT,
                    code TEXT,
                    type_code TEXT,
                    amount REAL,
                    deduct_amount REAL,
                    actual_amount REAL,
                    settle_date TEXT,
                    status_code TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_settlements_proj_contract ON settlements(project_id, contract_id, deleted);

                CREATE TABLE IF NOT EXISTS settlement_items (
                    id TEXT PRIMARY KEY,
                    settlement_id TEXT NOT NULL,
                    material_base_id TEXT NOT NULL,
                    qty REAL,
                    price_before_tax REAL,
                    tax_rate_pct REAL,
                    price_with_tax REAL,
                    total_with_tax REAL,
                    remark TEXT,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    version INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    UNIQUE(settlement_id, material_base_id)
                );
                CREATE INDEX IF NOT EXISTS idx_settlement_items_settlement ON settlement_items(settlement_id);

                CREATE TABLE IF NOT EXISTS settlement_ledgers (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT,
                    settlement_id TEXT,
                    settle_month TEXT,
                    month_settle_amount REAL,
                    month_invoice_amount REAL,
                    settle_count INTEGER,
                    year_settle_amount REAL,
                    cum_purchase_amount REAL,
                    start_settle_amount REAL,
                    month_actual_purchase REAL,
                    factoring_discount REAL,
                    overdue_interest REAL,
                    year_settle_income REAL,
                    cum_settle_income REAL,
                    is_on_account TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE UNIQUE INDEX IF NOT EXISTS idx_settlement_ledgers_unique
                    ON settlement_ledgers(project_id, contract_id, settle_month)
                    WHERE deleted = 0 AND contract_id IS NOT NULL AND settle_month IS NOT NULL;
                CREATE UNIQUE INDEX IF NOT EXISTS idx_settlement_ledgers_settlement
                    ON settlement_ledgers(settlement_id)
                    WHERE deleted = 0 AND settlement_id IS NOT NULL;

                CREATE TABLE IF NOT EXISTS final_settlements (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT NOT NULL,
                    code TEXT,
                    status_code TEXT NOT NULL DEFAULT 'PENDING_ATTACHMENT',
                    settled_at TEXT,
                    total_amount REAL,
                    reduce_amount REAL DEFAULT 0,
                    doc_number TEXT,
                    attachment_url TEXT,
                    attachment_name TEXT,
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE UNIQUE INDEX IF NOT EXISTS idx_final_settlements_proj_contract
                    ON final_settlements(project_id, contract_id) WHERE deleted = 0;
                CREATE UNIQUE INDEX IF NOT EXISTS idx_final_settlements_proj_code
                    ON final_settlements(project_id, code) WHERE deleted = 0 AND code IS NOT NULL;

                CREATE TABLE IF NOT EXISTS final_settlement_items (
                    id TEXT PRIMARY KEY,
                    final_settlement_id TEXT NOT NULL,
                    settle_month TEXT NOT NULL,
                    amount REAL,
                    settlement_id TEXT,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_final_settlement_items_parent ON final_settlement_items(final_settlement_id);

                -- 跨模块依赖表（幂等创建，不破坏所属 Batch 的建表逻辑）
                CREATE TABLE IF NOT EXISTS dict_types (
                    id TEXT PRIMARY KEY,
                    code TEXT NOT NULL UNIQUE,
                    name TEXT NOT NULL,
                    remark TEXT,
                    sort INTEGER NOT NULL DEFAULT 0,
                    status INTEGER NOT NULL DEFAULT 1,
                    is_system INTEGER NOT NULL DEFAULT 0,
                    scope TEXT NOT NULL DEFAULT 'GLOBAL',
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS dict_items (
                    id TEXT PRIMARY KEY,
                    type_code TEXT NOT NULL,
                    item_code TEXT NOT NULL,
                    item_name TEXT NOT NULL,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    status INTEGER NOT NULL DEFAULT 1,
                    color TEXT,
                    remark TEXT,
                    ext_field1 TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    UNIQUE(type_code, item_code)
                );
                CREATE TABLE IF NOT EXISTS sys_params (
                    id TEXT PRIMARY KEY,
                    key TEXT NOT NULL UNIQUE,
                    value TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS material_bases (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    spec TEXT NOT NULL,
                    category_level1 TEXT,
                    category_level2 TEXT,
                    mdm_code TEXT,
                    dsc_code TEXT,
                    unit TEXT,
                    is_asset INTEGER NOT NULL DEFAULT 0,
                    is_safety_material INTEGER NOT NULL DEFAULT 0,
                    status INTEGER NOT NULL DEFAULT 1,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    UNIQUE(name, spec)
                );
                CREATE TABLE IF NOT EXISTS contract_materials (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    material_base_id TEXT NOT NULL,
                    unit TEXT NOT NULL,
                    qty REAL,
                    price_before_tax REAL,
                    tax_rate_pct REAL,
                    price_with_tax REAL,
                    total_with_tax REAL,
                    remark TEXT,
                    income_price REAL,
                    income_total REAL,
                    std_price REAL,
                    std_total REAL,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    UNIQUE(contract_id, material_base_id)
                );
                CREATE TABLE IF NOT EXISTS subcontractors (
                    id TEXT PRIMARY KEY,
                    project_id TEXT,
                    name TEXT NOT NULL,
                    credit_code TEXT,
                    legal_person TEXT,
                    contact_name TEXT,
                    contact_phone TEXT,
                    remark TEXT,
                    status INTEGER NOT NULL DEFAULT 1,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS other_projects (
                    id TEXT PRIMARY KEY,
                    project_id TEXT,
                    code TEXT,
                    name TEXT NOT NULL,
                    remark TEXT,
                    status INTEGER NOT NULL DEFAULT 1,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS labor_auth_ledgers (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    subcontractor_id TEXT,
                    subcontractor_name TEXT NOT NULL,
                    subcontract_content TEXT,
                    subcontract_id TEXT,
                    legal_person TEXT,
                    authorized_person TEXT,
                    authorized_person_id_no TEXT,
                    project_name TEXT,
                    status TEXT NOT NULL DEFAULT 'EDITING',
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS asset_ledgers (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    date TEXT,
                    source_code TEXT,
                    category_l1_code TEXT,
                    category_focus_code TEXT,
                    name TEXT,
                    spec TEXT,
                    unit TEXT,
                    qty REAL,
                    price REAL,
                    total_amount REAL,
                    supplier_id TEXT,
                    receive_unit TEXT,
                    responsible TEXT,
                    in_use_qty REAL,
                    idle_qty REAL,
                    scrap_qty REAL,
                    lost_qty REAL,
                    in_use_amount REAL,
                    idle_amount REAL,
                    scrap_amount REAL,
                    lost_amount REAL,
                    remark TEXT,
                    turnover_count INTEGER,
                    original_price REAL,
                    original_total REAL,
                    transfer_out_price REAL,
                    transfer_out_amount REAL,
                    receipt_order_id TEXT,
                    receipt_detail_id TEXT UNIQUE,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS invoices (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT,
                    settlement_id TEXT,
                    goods_category TEXT,
                    settle_period TEXT,
                    invoice_code TEXT,
                    invoice_no TEXT,
                    type_code TEXT,
                    invoice_date TEXT,
                    issuer TEXT,
                    receiver TEXT,
                    amount_before_tax REAL,
                    tax_rate_pct REAL,
                    amount_with_tax REAL,
                    receive_date TEXT,
                    review_status TEXT,
                    responsible_person TEXT,
                    finance_transfer_status TEXT,
                    image_url TEXT,
                    status_code TEXT,
                    red_of_invoice_id TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS payment_records (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT,
                    pay_month TEXT,
                    amount REAL,
                    method_code TEXT,
                    pay_date TEXT,
                    receipt_url TEXT,
                    status_code TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS factoring_costs (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    seq_no INTEGER NOT NULL DEFAULT 0,
                    financing_date TEXT,
                    financing_amount REAL,
                    actual_receipt REAL,
                    financing_interest REAL,
                    handling_fee REAL,
                    total_cost REAL,
                    settlement_month TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS overdue_payables (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    settlement_month TEXT NOT NULL,
                    period_seq INTEGER NOT NULL DEFAULT 1,
                    material_amount REAL,
                    payment_ratio REAL,
                    payable_amount REAL,
                    payable_date TEXT,
                    overdue_start_date TEXT,
                    interest_amount REAL,
                    overdue_days INTEGER,
                    monthly_rate REAL,
                    overdue_interest REAL,
                    waived INTEGER NOT NULL DEFAULT 0,
                    prev_cumulative REAL,
                    remark TEXT,
                    is_settlement_period INTEGER NOT NULL DEFAULT 1,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS overdue_payments (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    payment_date TEXT NOT NULL,
                    payment_amount REAL NOT NULL,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS contract_templates (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    category_code TEXT,
                    tags TEXT,
                    status INTEGER NOT NULL DEFAULT 1,
                    version INTEGER NOT NULL DEFAULT 1,
                    content TEXT,
                    file_url TEXT,
                    file_name TEXT,
                    page_setup TEXT,
                    project_id TEXT,
                    parent_id TEXT,
                    created_by TEXT,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS template_variables (
                    id TEXT PRIMARY KEY,
                    template_id TEXT NOT NULL,
                    var_key TEXT NOT NULL,
                    var_label TEXT,
                    source_type TEXT NOT NULL DEFAULT 'MANUAL',
                    default_value TEXT,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS clauses (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    content TEXT NOT NULL,
                    category_code TEXT,
                    type TEXT,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    status INTEGER NOT NULL DEFAULT 1,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS project_members (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    user_id TEXT NOT NULL,
                    role_code TEXT NOT NULL DEFAULT 'MEMBER',
                    created_at INTEGER NOT NULL,
                    UNIQUE(project_id, user_id)
                );
                CREATE TABLE IF NOT EXISTS roles (
                    id TEXT PRIMARY KEY,
                    code TEXT NOT NULL UNIQUE,
                    name TEXT NOT NULL,
                    remark TEXT,
                    status INTEGER NOT NULL DEFAULT 1,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS permissions (
                    id TEXT PRIMARY KEY,
                    code TEXT NOT NULL UNIQUE,
                    name TEXT NOT NULL,
                    module TEXT NOT NULL,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS user_roles (
                    id TEXT PRIMARY KEY,
                    user_id TEXT NOT NULL,
                    role_id TEXT NOT NULL,
                    UNIQUE(user_id, role_id)
                );
                CREATE TABLE IF NOT EXISTS role_permissions (
                    id TEXT PRIMARY KEY,
                    role_id TEXT NOT NULL,
                    permission_id TEXT NOT NULL,
                    UNIQUE(role_id, permission_id)
                );
                CREATE TABLE IF NOT EXISTS operation_logs (
                    id TEXT PRIMARY KEY,
                    user_id TEXT,
                    username TEXT,
                    module TEXT,
                    action TEXT,
                    method TEXT,
                    url TEXT,
                    params TEXT,
                    ip TEXT,
                    before_data TEXT,
                    after_data TEXT,
                    result TEXT,
                    message TEXT,
                    duration INTEGER,
                    biz_type TEXT,
                    biz_id TEXT,
                    actor_tool TEXT,
                    request_id TEXT,
                    project_id TEXT,
                    import_file TEXT,
                    import_rows INTEGER,
                    success_count INTEGER,
                    fail_count INTEGER,
                    error_file_url TEXT,
                    created_at INTEGER NOT NULL
                );
                "#,
            )
            .await
            .map_err(|e| DomainError::Storage(format!("初始化 Batch 2 SQLite 表结构失败: {}", e)))?;

        Ok(())
    }
}
