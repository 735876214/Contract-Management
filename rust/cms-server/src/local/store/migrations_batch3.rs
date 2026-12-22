//! Batch 3（资金链路）SQLite 表结构迁移。

use super::*;

impl LocalStore {
    pub async fn migrate_batch3(&self) -> DomainResult<()> {
        self.pool
            .execute(
                r#"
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
                CREATE UNIQUE INDEX IF NOT EXISTS idx_invoices_project_no
                    ON invoices(project_id, invoice_no) WHERE deleted = 0 AND invoice_no IS NOT NULL;
                CREATE INDEX IF NOT EXISTS idx_invoices_contract ON invoices(contract_id);
                CREATE INDEX IF NOT EXISTS idx_invoices_settlement ON invoices(settlement_id);
                CREATE INDEX IF NOT EXISTS idx_invoices_period ON invoices(settle_period);
                CREATE INDEX IF NOT EXISTS idx_invoices_red_of ON invoices(red_of_invoice_id);
                CREATE INDEX IF NOT EXISTS idx_invoices_project_created ON invoices(project_id, created_at);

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
                CREATE INDEX IF NOT EXISTS idx_payment_records_contract ON payment_records(contract_id);
                CREATE INDEX IF NOT EXISTS idx_payment_records_month ON payment_records(pay_month);
                CREATE INDEX IF NOT EXISTS idx_payment_records_project_created ON payment_records(project_id, created_at);

                CREATE TABLE IF NOT EXISTS payment_procedures (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    supplier_id TEXT,
                    contract_id TEXT,
                    code TEXT,
                    settle_cum_amount REAL,
                    paid_cum_amount REAL,
                    unpaid_amount REAL,
                    pay_date TEXT,
                    status_code TEXT,
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE UNIQUE INDEX IF NOT EXISTS idx_payment_procedures_project_code
                    ON payment_procedures(project_id, code) WHERE deleted = 0 AND code IS NOT NULL;
                CREATE INDEX IF NOT EXISTS idx_payment_procedures_contract ON payment_procedures(contract_id);
                CREATE INDEX IF NOT EXISTS idx_payment_procedures_supplier ON payment_procedures(supplier_id);

                CREATE TABLE IF NOT EXISTS repayment_agreements (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    code TEXT NOT NULL,
                    supplier_id TEXT,
                    contract_id TEXT,
                    material TEXT,
                    sign_date TEXT,
                    settle_amount REAL,
                    agreed_debt_amount REAL,
                    paid_before_sign REAL,
                    paid_after_sign REAL,
                    overdue_unpaid REAL,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE UNIQUE INDEX IF NOT EXISTS idx_repayment_agreements_project_code
                    ON repayment_agreements(project_id, code) WHERE deleted = 0;
                CREATE INDEX IF NOT EXISTS idx_repayment_agreements_contract ON repayment_agreements(contract_id);
                CREATE INDEX IF NOT EXISTS idx_repayment_agreements_supplier ON repayment_agreements(supplier_id);

                CREATE TABLE IF NOT EXISTS repayment_details (
                    id TEXT PRIMARY KEY,
                    agreement_id TEXT NOT NULL,
                    period INTEGER,
                    amount REAL,
                    due_date TEXT,
                    remark TEXT,
                    created_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_repayment_details_agreement ON repayment_details(agreement_id);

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
                CREATE INDEX IF NOT EXISTS idx_factoring_costs_contract ON factoring_costs(contract_id);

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
                CREATE INDEX IF NOT EXISTS idx_overdue_payables_contract_month
                    ON overdue_payables(contract_id, settlement_month);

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
                CREATE INDEX IF NOT EXISTS idx_overdue_payments_contract_date
                    ON overdue_payments(contract_id, payment_date);

                -- 跨批次协同表（IF NOT EXISTS 兜底，供独立运行及测试使用）
                CREATE TABLE IF NOT EXISTS project_members (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    user_id TEXT NOT NULL,
                    role_code TEXT NOT NULL DEFAULT 'MEMBER',
                    created_at INTEGER NOT NULL,
                    UNIQUE(project_id, user_id)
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
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS contract_materials (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    material_base_id TEXT NOT NULL,
                    unit TEXT NOT NULL DEFAULT '',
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
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS daily_reports (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    material_base_id TEXT,
                    entry_date TEXT,
                    contract_id TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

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

                CREATE TABLE IF NOT EXISTS settlement_ledgers (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT,
                    settlement_id TEXT UNIQUE,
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
                "#,
            )
            .await
            .map_err(|e| DomainError::Storage(format!("初始化 Batch 3 SQLite 表结构失败: {}", e)))?;

        // 兼容扩展 contracts / suppliers / projects 列
        for (col, def) in [
            ("code", "TEXT"),
            ("type_code", "TEXT"),
            ("amount", "REAL"),
            ("tax_rate_pct", "REAL"),
            ("payment_method_code", "TEXT"),
            ("is_supplement", "TEXT"),
            ("parent_contract_id", "TEXT"),
            ("supplement_type_code", "TEXT"),
            ("change_amount", "REAL"),
            ("exec_status", "TEXT"),
            ("payment_mode", "TEXT"),
            ("monthly_rate", "REAL"),
            ("grace_days", "INTEGER"),
            ("interest_cap_ratio", "REAL"),
            ("archived_at", "TEXT"),
        ] {
            self.ensure_column("contracts", col, def).await?;
        }
        for (col, def) in [
            ("contract_auth_person", "TEXT"),
            ("bank_name", "TEXT"),
            ("bank_account", "TEXT"),
        ] {
            self.ensure_column("suppliers", col, def).await?;
        }
        for (col, def) in [
            ("settlement_start_date", "TEXT"),
            ("code_abbr", "TEXT"),
        ] {
            self.ensure_column("projects", col, def).await?;
        }

        Ok(())
    }
}

use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, TimeZone};
use cms_domain::entities::{
    FactoringCost, Invoice, OverduePayable, OverduePayment, PaymentProcedure, PaymentRecord,
    RepaymentAgreement, RepaymentDetail,
};
use std::collections::{HashMap, HashSet};

pub(crate) fn round2(v: f64) -> f64 {
    cms_calc::calc_round2(Some(v))
}

pub(crate) fn round4(v: f64) -> f64 {
    cms_calc::calc_round4(Some(v))
}

#[allow(dead_code)]
pub(crate) fn round_digits(v: f64, digits: i32) -> f64 {
    cms_calc::calc_round(Some(v), digits).unwrap_or(0.0)
}

pub(crate) fn lenient_num(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    match v {
        Value::Null => None,
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                cms_calc::numeric::num(t)
            }
        }
        _ => None,
    }
}

pub(crate) fn strict_finite_num(v: Option<&Value>, label: &str) -> DomainResult<Option<f64>> {
    let Some(v) = v else {
        return Ok(None);
    };
    match v {
        Value::Null => Ok(None),
        Value::Number(n) => match n.as_f64() {
            Some(x) if x.is_finite() => Ok(Some(x)),
            _ => Err(DomainError::BadRequest(format!("{}必须是有效数字", label))),
        },
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                return Ok(None);
            }
            match t.parse::<f64>() {
                Ok(x) if x.is_finite() => Ok(Some(x)),
                _ => Err(DomainError::BadRequest(format!("{}必须是有效数字", label))),
            }
        }
        _ => Err(DomainError::BadRequest(format!("{}必须是有效数字", label))),
    }
}

pub(crate) fn parse_date_naive(v: &str) -> Option<NaiveDate> {
    let s = v.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc).date_naive());
    }
    if s.len() >= 10 {
        let prefix = &s[..10];
        if let Ok(d) = NaiveDate::parse_from_str(prefix, "%Y-%m-%d") {
            return Some(d);
        }
        if let Ok(d) = NaiveDate::parse_from_str(prefix, "%Y/%m/%d") {
            return Some(d);
        }
        if let Ok(d) = NaiveDate::parse_from_str(prefix, "%Y.%m.%d") {
            return Some(d);
        }
    }
    for fmt in ["%Y-%m-%d", "%Y/%m/%d", "%Y.%m.%d", "%Y-%m-%d %H:%M:%S"] {
        if let Ok(d) = NaiveDate::parse_from_str(s, fmt) {
            return Some(d);
        }
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(dt.date());
        }
    }
    None
}

pub(crate) fn normalize_date_str(v: Option<&Value>) -> DomainResult<Option<String>> {
    let Some(v) = v else {
        return Ok(None);
    };
    match v {
        Value::Null => Ok(None),
        Value::Number(n) => {
            if let Some(serial) = n.as_f64() {
                if serial > 25_000.0 && serial < 100_000.0 {
                    let base = NaiveDate::from_ymd_opt(1899, 12, 30).unwrap();
                    let d = base + Duration::days(serial.floor() as i64);
                    return Ok(Some(format!("{}T00:00:00.000Z", d.format("%Y-%m-%d"))));
                }
            }
            Ok(None)
        }
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                return Ok(None);
            }
            if let Ok(dt) = DateTime::parse_from_rfc3339(t) {
                return Ok(Some(
                    dt.with_timezone(&Utc)
                        .to_rfc3339_opts(SecondsFormat::Millis, true),
                ));
            }
            if let Some(d) = parse_date_naive(t) {
                return Ok(Some(format!("{}T00:00:00.000Z", d.format("%Y-%m-%d"))));
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

pub(crate) fn normalize_date_strict(v: Option<&Value>, label: &str) -> DomainResult<Option<String>> {
    let Some(v) = v else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    if let Some(s) = v.as_str() {
        if s.trim().is_empty() {
            return Ok(None);
        }
    }
    let parsed = normalize_date_str(Some(v))?;
    if parsed.is_none() {
        return Err(DomainError::BadRequest(format!("{}不是有效日期", label)));
    }
    Ok(parsed)
}

pub(crate) fn day_key_opt(s: Option<&str>) -> String {
    match s.and_then(parse_date_naive) {
        Some(d) => d.format("%Y-%m-%d").to_string(),
        None => String::new(),
    }
}

pub(crate) fn parse_year_month_strict(s: &str) -> Option<String> {
    let t = s.trim();
    let bytes = t.as_bytes();
    if bytes.len() != 7 || bytes[4] != b'-' {
        return None;
    }
    let y: i32 = t[..4].parse().ok()?;
    let m: u32 = t[5..7].parse().ok()?;
    if y > 0 && (1..=12).contains(&m) {
        Some(format!("{:04}-{:02}", y, m))
    } else {
        None
    }
}

pub(crate) fn assert_year_month(s: &str, label: &str) -> DomainResult<String> {
    parse_year_month_strict(s)
        .ok_or_else(|| DomainError::BadRequest(format!("{}格式必须为 YYYY-MM（如 2026-09）", label)))
}

pub(crate) fn period_month_key(text: Option<&str>) -> Option<String> {
    let s = text?.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(strict) = parse_year_month_strict(s) {
        return Some(strict);
    }
    // 容错: YYYY-M, YYYY/M, YYYY.M, YYYY年M月, YYYYMM, YYYY-MM-DD
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i + 5 <= chars.len() {
        if chars[i..i + 4].iter().all(|c| c.is_ascii_digit()) {
            let y_str: String = chars[i..i + 4].iter().collect();
            let y: i32 = y_str.parse().unwrap_or(0);
            let mut j = i + 4;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && matches!(chars[j], '-' | '/' | '.' | '年') {
                j += 1;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                let mut m_digits = String::new();
                while j < chars.len() && chars[j].is_ascii_digit() && m_digits.len() < 2 {
                    m_digits.push(chars[j]);
                    j += 1;
                }
                if let Ok(m) = m_digits.parse::<u32>() {
                    if y > 0 && (1..=12).contains(&m) {
                        return Some(format!("{:04}-{:02}", y, m));
                    }
                }
            } else if i + 6 <= chars.len()
                && chars[i + 4].is_ascii_digit()
                && chars[i + 5].is_ascii_digit()
                && (i + 6 == chars.len() || !chars[i + 6].is_ascii_digit())
            {
                let m_str: String = chars[i + 4..i + 6].iter().collect();
                if let Ok(m) = m_str.parse::<u32>() {
                    if y > 0 && (1..=12).contains(&m) {
                        return Some(format!("{:04}-{:02}", y, m));
                    }
                }
            }
        }
        i += 1;
    }
    None
}

pub(crate) fn canonical_month_key(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    parse_year_month_strict(s).or_else(|| period_month_key(Some(s)))
}

pub(crate) fn compare_month_asc_empty_first(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => std::cmp::Ordering::Equal,
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (false, false) => a.cmp(b),
    }
}

pub(crate) fn days_in_month(y: i32, m: u32) -> u32 {
    let next_m = if m == 12 {
        NaiveDate::from_ymd_opt(y + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(y, m + 1, 1)
    };
    let cur_m = NaiveDate::from_ymd_opt(y, m, 1).unwrap();
    (next_m.unwrap() - cur_m).num_days() as u32
}

pub(crate) fn start_day_from_opt(s: Option<&str>) -> u32 {
    s.and_then(parse_date_naive).map(|d| d.day()).unwrap_or(1)
}

pub(crate) fn period_key_of(start_day: u32, date_str: Option<&str>) -> Option<String> {
    let d = date_str.and_then(parse_date_naive)?;
    let sd = start_day.clamp(1, 31);
    let y = d.year();
    let m = d.month();
    let this_start_day = sd.min(days_in_month(y, m));
    let this_start = NaiveDate::from_ymd_opt(y, m, this_start_day)?;
    let (next_y, next_m) = if d >= this_start {
        if m == 12 { (y + 1, 1) } else { (y, m + 1) }
    } else {
        (y, m)
    };
    let next_start_day = sd.min(days_in_month(next_y, next_m));
    let next_start = NaiveDate::from_ymd_opt(next_y, next_m, next_start_day)?;
    let end = next_start - Duration::days(1);
    Some(format!("{:04}-{:02}", end.year(), end.month()))
}

pub(crate) fn row_to_invoice(r: &SqliteRow) -> DomainResult<Invoice> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(Invoice {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").map_err(db_err)?,
        settlement_id: r.try_get("settlement_id").map_err(db_err)?,
        goods_category: r.try_get("goods_category").map_err(db_err)?,
        settle_period: r.try_get("settle_period").map_err(db_err)?,
        invoice_code: r.try_get("invoice_code").map_err(db_err)?,
        invoice_no: r.try_get("invoice_no").map_err(db_err)?,
        type_code: r.try_get("type_code").map_err(db_err)?,
        invoice_date: r.try_get("invoice_date").map_err(db_err)?,
        issuer: r.try_get("issuer").map_err(db_err)?,
        receiver: r.try_get("receiver").map_err(db_err)?,
        amount_before_tax: r.try_get("amount_before_tax").map_err(db_err)?,
        tax_rate_pct: r.try_get("tax_rate_pct").map_err(db_err)?,
        amount_with_tax: r.try_get("amount_with_tax").map_err(db_err)?,
        receive_date: r.try_get("receive_date").map_err(db_err)?,
        review_status: r.try_get("review_status").map_err(db_err)?,
        responsible_person: r.try_get("responsible_person").map_err(db_err)?,
        finance_transfer_status: r.try_get("finance_transfer_status").map_err(db_err)?,
        image_url: r.try_get("image_url").map_err(db_err)?,
        status_code: r.try_get("status_code").map_err(db_err)?,
        red_of_invoice_id: r.try_get("red_of_invoice_id").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        contract: None,
        settlement: None,
        red_of: None,
        red_invoices: None,
    })
}

pub(crate) fn row_to_payment_record(r: &SqliteRow) -> DomainResult<PaymentRecord> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(PaymentRecord {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").map_err(db_err)?,
        pay_month: r.try_get("pay_month").map_err(db_err)?,
        amount: r.try_get("amount").map_err(db_err)?,
        method_code: r.try_get("method_code").map_err(db_err)?,
        pay_date: r.try_get("pay_date").map_err(db_err)?,
        receipt_url: r.try_get("receipt_url").map_err(db_err)?,
        status_code: r.try_get("status_code").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        contract: None,
        over_amount_warning: None,
    })
}

pub(crate) fn row_to_payment_procedure(r: &SqliteRow) -> DomainResult<PaymentProcedure> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(PaymentProcedure {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        supplier_id: r.try_get("supplier_id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").map_err(db_err)?,
        code: r.try_get("code").map_err(db_err)?,
        settle_cum_amount: r.try_get("settle_cum_amount").map_err(db_err)?,
        paid_cum_amount: r.try_get("paid_cum_amount").map_err(db_err)?,
        unpaid_amount: r.try_get("unpaid_amount").map_err(db_err)?,
        pay_date: r.try_get("pay_date").map_err(db_err)?,
        status_code: r.try_get("status_code").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        created_by: r.try_get("created_by").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        supplier: None,
        contract: None,
    })
}

pub(crate) fn row_to_repayment_detail(r: &SqliteRow) -> DomainResult<RepaymentDetail> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    Ok(RepaymentDetail {
        id: r.try_get("id").map_err(db_err)?,
        agreement_id: r.try_get("agreement_id").map_err(db_err)?,
        period: r.try_get("period").map_err(db_err)?,
        amount: r.try_get("amount").map_err(db_err)?,
        due_date: r.try_get("due_date").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        created_at: fmt_ms(created),
    })
}

pub(crate) fn row_to_repayment_agreement(r: &SqliteRow) -> DomainResult<RepaymentAgreement> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(RepaymentAgreement {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        code: r.try_get("code").map_err(db_err)?,
        supplier_id: r.try_get("supplier_id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").map_err(db_err)?,
        material: r.try_get("material").map_err(db_err)?,
        sign_date: r.try_get("sign_date").map_err(db_err)?,
        settle_amount: r.try_get("settle_amount").map_err(db_err)?,
        agreed_debt_amount: r.try_get("agreed_debt_amount").map_err(db_err)?,
        paid_before_sign: r.try_get("paid_before_sign").map_err(db_err)?,
        paid_after_sign: r.try_get("paid_after_sign").map_err(db_err)?,
        overdue_unpaid: r.try_get("overdue_unpaid").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        details: vec![],
        supplier: None,
        contract: None,
    })
}

pub(crate) fn row_to_factoring_cost(r: &SqliteRow) -> DomainResult<FactoringCost> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(FactoringCost {
        id: r.try_get("id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").map_err(db_err)?,
        seq_no: r.try_get("seq_no").map_err(db_err)?,
        financing_date: r.try_get("financing_date").map_err(db_err)?,
        financing_amount: r.try_get("financing_amount").map_err(db_err)?,
        actual_receipt: r.try_get("actual_receipt").map_err(db_err)?,
        financing_interest: r.try_get("financing_interest").map_err(db_err)?,
        handling_fee: r.try_get("handling_fee").map_err(db_err)?,
        total_cost: r.try_get("total_cost").map_err(db_err)?,
        settlement_month: r.try_get("settlement_month").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        supplier_name: None,
        contract_code: None,
        contract_name: None,
        contract: None,
    })
}

pub(crate) fn row_to_overdue_payable(r: &SqliteRow) -> DomainResult<OverduePayable> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    let waived_i: i64 = r.try_get("waived").unwrap_or(0);
    let is_sp_i: i64 = r.try_get("is_settlement_period").unwrap_or(1);
    Ok(OverduePayable {
        id: r.try_get("id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").map_err(db_err)?,
        settlement_month: r.try_get("settlement_month").map_err(db_err)?,
        period_seq: r.try_get("period_seq").map_err(db_err)?,
        material_amount: r.try_get("material_amount").map_err(db_err)?,
        payment_ratio: r.try_get("payment_ratio").map_err(db_err)?,
        payable_amount: r.try_get("payable_amount").map_err(db_err)?,
        payable_date: r.try_get("payable_date").map_err(db_err)?,
        overdue_start_date: r.try_get("overdue_start_date").map_err(db_err)?,
        interest_amount: r.try_get("interest_amount").map_err(db_err)?,
        overdue_days: r.try_get("overdue_days").map_err(db_err)?,
        monthly_rate: r.try_get("monthly_rate").map_err(db_err)?,
        overdue_interest: r.try_get("overdue_interest").map_err(db_err)?,
        waived: waived_i != 0,
        prev_cumulative: r.try_get("prev_cumulative").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        is_settlement_period: is_sp_i != 0,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        paid_amount: None,
        remaining: None,
        chunks: None,
        supplier_name: None,
        contract_code: None,
        contract_name: None,
    })
}

pub(crate) fn row_to_overdue_payment(r: &SqliteRow) -> DomainResult<OverduePayment> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(OverduePayment {
        id: r.try_get("id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").map_err(db_err)?,
        payment_date: r.try_get("payment_date").map_err(db_err)?,
        payment_amount: r.try_get("payment_amount").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        allocations: None,
    })
}

impl LocalStore {
    pub(crate) async fn get_sys_param(&self, key: &str, default: &str) -> DomainResult<String> {
        let val: Option<String> = sqlx::query_scalar(
            "SELECT value FROM sys_params WHERE key = ? AND deleted = 0 LIMIT 1",
        )
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(val.filter(|s| !s.is_empty()).unwrap_or_else(|| default.to_string()))
    }

    #[allow(dead_code)]
    pub(crate) async fn get_sys_param_opt(&self, key: &str) -> DomainResult<Option<String>> {
        sqlx::query_scalar("SELECT value FROM sys_params WHERE key = ? AND deleted = 0 LIMIT 1")
            .bind(key)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }

    pub(crate) async fn set_sys_param(
        &self,
        key: &str,
        value: &str,
        remark: Option<&str>,
    ) -> DomainResult<()> {
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE sys_params SET value = ?, remark = COALESCE(?, remark),
             version = version + 1, synced = 0, deleted = 0, updated_at = ?
             WHERE key = ?",
        )
        .bind(value)
        .bind(remark)
        .bind(now)
        .bind(key)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            let id = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO sys_params (id, key, value, remark, version, synced, deleted, created_at, updated_at)
                 VALUES (?, ?, ?, ?, 0, 0, 0, ?, ?)",
            )
            .bind(&id)
            .bind(key)
            .bind(value)
            .bind(remark)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(())
    }

    pub(crate) async fn dict_name_map(&self, type_code: &str) -> DomainResult<HashMap<String, String>> {
        let rows = sqlx::query(
            "SELECT item_code, item_name FROM dict_items WHERE type_code = ? AND deleted = 0 AND status = 1 ORDER BY sort_order ASC",
        )
        .bind(type_code)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut map = HashMap::new();
        for r in rows {
            let code: String = r.try_get("item_code").unwrap_or_default();
            let name: String = r.try_get("item_name").unwrap_or_default();
            if !code.is_empty() {
                map.insert(code, name);
            }
        }
        Ok(map)
    }

    pub(crate) async fn dict_option_pairs(&self, type_code: &str) -> DomainResult<Vec<(String, String)>> {
        let rows = sqlx::query(
            "SELECT item_code, item_name FROM dict_items WHERE type_code = ? AND deleted = 0 AND status = 1 ORDER BY sort_order ASC",
        )
        .bind(type_code)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    r.try_get::<String, _>("item_code").unwrap_or_default(),
                    r.try_get::<String, _>("item_name").unwrap_or_default(),
                )
            })
            .collect())
    }

    pub(crate) async fn validate_dict_code(
        &self,
        type_code: &str,
        code: Option<&str>,
    ) -> DomainResult<()> {
        let Some(code) = code.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        let opts = self.dict_option_pairs(type_code).await?;
        if opts.is_empty() {
            return Ok(());
        }
        if !opts.iter().any(|(c, _)| c == code) {
            return Err(DomainError::BadRequest(format!(
                "字典 {} 不存在编码「{}」",
                type_code, code
            )));
        }
        Ok(())
    }

    pub(crate) async fn assert_contract_in_project_opt(
        &self,
        contract_id: Option<&str>,
        project_id: &str,
        label: &str,
    ) -> DomainResult<()> {
        let Some(cid) = contract_id.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        let pid: Option<String> = sqlx::query_scalar(
            "SELECT project_id FROM contracts WHERE id = ? AND deleted = 0 LIMIT 1",
        )
        .bind(cid)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        match pid {
            Some(p) if p == project_id => Ok(()),
            _ => Err(DomainError::BadRequest(format!(
                "{}不存在或不属于当前项目",
                label
            ))),
        }
    }

    pub(crate) async fn contract_chain_ids(&self, contract_id: &str) -> DomainResult<Vec<String>> {
        let mut cur = contract_id.to_string();
        let mut root_id = None;
        for depth in 0..8 {
            let row = sqlx::query(
                "SELECT id, parent_contract_id FROM contracts WHERE id = ? AND deleted = 0",
            )
            .bind(&cur)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            let Some(r) = row else {
                if depth == 0 {
                    return Ok(vec![]);
                }
                root_id = Some(cur.clone());
                break;
            };
            let parent: Option<String> = r.try_get("parent_contract_id").unwrap_or(None);
            match parent.filter(|s| !s.is_empty()) {
                Some(p) => cur = p,
                None => {
                    root_id = Some(r.try_get::<String, _>("id").map_err(db_err)?);
                    break;
                }
            }
        }
        let root = root_id.unwrap_or(cur);
        let children: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM contracts WHERE parent_contract_id = ? AND deleted = 0",
        )
        .bind(&root)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut ids = Vec::with_capacity(1 + children.len());
        ids.push(root);
        for c in children {
            if !ids.contains(&c) {
                ids.push(c);
            }
        }
        Ok(ids)
    }

    pub(crate) async fn chain_settled_total(
        &self,
        contract_id: &str,
        exclude_id: Option<&str>,
    ) -> DomainResult<f64> {
        let ids = self.contract_chain_ids(contract_id).await?;
        if ids.is_empty() {
            return Ok(0.0);
        }
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT COALESCE(actual_amount, amount) AS val FROM settlements WHERE deleted = 0 AND (status_code IS NULL OR status_code <> 'DRAFT') AND contract_id IN (",
        );
        let mut sep = q.separated(", ");
        for id in &ids {
            sep.push_bind(id);
        }
        sep.push_unseparated(")");
        if let Some(ex) = exclude_id {
            q.push(" AND id <> ");
            q.push_bind(ex);
        }
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let total: f64 = rows
            .iter()
            .filter_map(|r| r.try_get::<Option<f64>, _>("val").ok().flatten())
            .sum();
        Ok(round2(total))
    }

    pub(crate) async fn chain_paid_total(
        &self,
        contract_id: &str,
        exclude_id: Option<&str>,
    ) -> DomainResult<f64> {
        let ids = self.contract_chain_ids(contract_id).await?;
        if ids.is_empty() {
            return Ok(0.0);
        }
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT amount FROM payment_records WHERE deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('FAILED', 'REFUNDED')) AND contract_id IN (",
        );
        let mut sep = q.separated(", ");
        for id in &ids {
            sep.push_bind(id);
        }
        sep.push_unseparated(")");
        if let Some(ex) = exclude_id {
            q.push(" AND id <> ");
            q.push_bind(ex);
        }
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let total: f64 = rows
            .iter()
            .filter_map(|r| r.try_get::<Option<f64>, _>("amount").ok().flatten())
            .sum();
        Ok(round2(total))
    }

    pub(crate) async fn project_start_day(&self, project_id: &str) -> DomainResult<u32> {
        let sd: Option<String> = sqlx::query_scalar(
            "SELECT settlement_start_date FROM projects WHERE id = ? AND deleted = 0 LIMIT 1",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .flatten();
        Ok(start_day_from_opt(sd.as_deref()))
    }

    pub(crate) async fn find_settlement_id_for(
        &self,
        contract_id: Option<&str>,
        date_str: Option<&str>,
    ) -> DomainResult<Option<String>> {
        let Some(cid) = contract_id.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let Some(dstr) = date_str else {
            return Ok(None);
        };
        let pid: Option<String> = sqlx::query_scalar(
            "SELECT project_id FROM contracts WHERE id = ? AND deleted = 0 LIMIT 1",
        )
        .bind(cid)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(project_id) = pid else {
            return Ok(None);
        };
        let start_day = self.project_start_day(&project_id).await?;
        let Some(want) = period_key_of(start_day, Some(dstr)) else {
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
            let sd: Option<String> = r.try_get("settle_date").unwrap_or(None);
            if period_key_of(start_day, sd.as_deref()).as_deref() == Some(want.as_str()) {
                return Ok(Some(r.try_get("id").map_err(db_err)?));
            }
        }
        Ok(None)
    }

    pub(crate) async fn assert_settlement_linkable(
        &self,
        settlement_id: &str,
        project_id: &str,
        contract_id: Option<&str>,
        date_str: Option<&str>,
        label: &str,
    ) -> DomainResult<()> {
        let row = sqlx::query(
            "SELECT id, project_id, contract_id, settle_date FROM settlements WHERE id = ? AND deleted = 0",
        )
        .bind(settlement_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("结算单不存在".into()))?;

        let s_pid: String = row.try_get("project_id").map_err(db_err)?;
        if s_pid != project_id {
            return Err(DomainError::NotFound("结算单不存在".into()));
        }
        let s_cid: Option<String> = row.try_get("contract_id").unwrap_or(None);
        let mine_cid = contract_id.map(str::trim).filter(|s| !s.is_empty());
        if mine_cid != s_cid.as_deref() {
            return Err(DomainError::BadRequest(format!(
                "该结算单不属于本{}的合同，无法关联。",
                label
            )));
        }
        let start_day = self.project_start_day(project_id).await?;
        let s_date: Option<String> = row.try_get("settle_date").unwrap_or(None);
        let own = period_key_of(start_day, s_date.as_deref());
        let mine = period_key_of(start_day, date_str);
        if let (Some(o), Some(m)) = (own, mine) {
            if o != m {
                return Err(DomainError::BadRequest(format!(
                    "该结算单的结算期是 {}，与本{}的日期不在同一个结算期：只能关联同期的结算单。",
                    o, label
                )));
            }
        }
        Ok(())
    }

    pub(crate) async fn link_orphans_for_contract(&self, contract_id: &str) -> DomainResult<()> {
        if contract_id.trim().is_empty() {
            return Ok(());
        }
        let pid: Option<String> = sqlx::query_scalar(
            "SELECT project_id FROM contracts WHERE id = ? AND deleted = 0 LIMIT 1",
        )
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(project_id) = pid else {
            return Ok(());
        };
        let settlements = sqlx::query(
            "SELECT id, settle_date FROM settlements WHERE contract_id = ? AND deleted = 0 ORDER BY settle_date DESC, id DESC",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        if settlements.is_empty() {
            return Ok(());
        }
        let start_day = self.project_start_day(&project_id).await?;
        let mut period_of: HashMap<String, String> = HashMap::new();
        let mut sid_to_period: HashMap<String, String> = HashMap::new();
        for s in settlements {
            let sid: String = s.try_get("id").map_err(db_err)?;
            let sd: Option<String> = s.try_get("settle_date").unwrap_or(None);
            if let Some(key) = period_key_of(start_day, sd.as_deref()) {
                period_of.entry(key.clone()).or_insert_with(|| {
                    sid_to_period.insert(sid.clone(), key);
                    sid
                });
            }
        }
        if period_of.is_empty() {
            return Ok(());
        }

        // 解绑过期/错合同发票
        let mut linked_q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, settlement_id, settle_period, invoice_date, contract_id FROM invoices WHERE deleted = 0 AND settlement_id IN (",
        );
        let mut sep = linked_q.separated(", ");
        for sid in period_of.values() {
            sep.push_bind(sid);
        }
        sep.push_unseparated(")");
        let linked = linked_q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let now = now_ms();
        for r in linked {
            let iid: String = r.try_get("id").map_err(db_err)?;
            let sid: String = r.try_get("settlement_id").unwrap_or_default();
            let sp: Option<String> = r.try_get("settle_period").unwrap_or(None);
            let idate: Option<String> = r.try_get("invoice_date").unwrap_or(None);
            let cid: Option<String> = r.try_get("contract_id").unwrap_or(None);
            let period = sid_to_period.get(&sid);
            let own = period_month_key(sp.as_deref())
                .or_else(|| period_key_of(start_day, idate.as_deref()));
            let stale_period = matches!((period, own), (Some(p), Some(o)) if p != &o);
            let wrong_contract = matches!(cid.as_deref(), Some(c) if !c.is_empty() && c != contract_id);
            if stale_period || wrong_contract {
                sqlx::query(
                    "UPDATE invoices SET settlement_id = NULL, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(now)
                .bind(&iid)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            }
        }

        // 挂载未关联且有效发票
        let orphans = sqlx::query(
            "SELECT id, settle_period, invoice_date FROM invoices WHERE deleted = 0 AND settlement_id IS NULL AND contract_id = ? AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED'))",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for r in orphans {
            let iid: String = r.try_get("id").map_err(db_err)?;
            let sp: Option<String> = r.try_get("settle_period").unwrap_or(None);
            let idate: Option<String> = r.try_get("invoice_date").unwrap_or(None);
            let inv_period = period_month_key(sp.as_deref())
                .or_else(|| period_key_of(start_day, idate.as_deref()));
            if let Some(p) = inv_period {
                if let Some(sid) = period_of.get(&p) {
                    sqlx::query(
                        "UPDATE invoices SET settlement_id = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                    )
                    .bind(sid)
                    .bind(now)
                    .bind(&iid)
                    .execute(&self.pool)
                    .await
                    .map_err(db_err)?;
                }
            }
        }
        Ok(())
    }

    pub(crate) async fn sync_ledger_by_contract(&self, contract_id: &str) -> DomainResult<usize> {
        if contract_id.trim().is_empty() {
            return Ok(0);
        }
        let pid: Option<String> = sqlx::query_scalar(
            "SELECT project_id FROM contracts WHERE id = ? AND deleted = 0 LIMIT 1",
        )
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(project_id) = pid else {
            return Ok(0);
        };
        let start_day = self.project_start_day(&project_id).await?;

        let all_settlements = sqlx::query(
            "SELECT id, settle_date, actual_amount, amount FROM settlements WHERE contract_id = ? AND deleted = 0 ORDER BY settle_date DESC, id DESC",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let existing_ledgers = sqlx::query(
            "SELECT settle_month FROM settlement_ledgers WHERE contract_id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut months = HashSet::new();
        for s in &all_settlements {
            let sd: Option<String> = s.try_get("settle_date").unwrap_or(None);
            if let Some(m) = period_key_of(start_day, sd.as_deref()) {
                months.insert(m);
            }
        }
        for r in &existing_ledgers {
            let m: Option<String> = r.try_get("settle_month").unwrap_or(None);
            if let Some(m) = m.filter(|x| !x.is_empty()) {
                months.insert(m);
            }
        }

        let invoices = sqlx::query(
            "SELECT id, contract_id, settlement_id, settle_period, invoice_date, amount_with_tax FROM invoices WHERE deleted = 0 AND (contract_id = ? OR settlement_id IN (SELECT id FROM settlements WHERE contract_id = ? AND deleted = 0)) AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED'))",
        )
        .bind(contract_id)
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let factoring = sqlx::query(
            "SELECT settlement_month, total_cost, financing_interest, handling_fee FROM factoring_costs WHERE contract_id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let overdue = sqlx::query(
            "SELECT settlement_month, waived, overdue_interest FROM overdue_payables WHERE contract_id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        // 供月份归集（保理/逾期也建行或仅刷新已有）
        // 结算单、保理、逾期、有效发票涉及月份
        let mut settle_by_period: HashMap<String, f64> = HashMap::new();
        let mut sid_by_period: HashMap<String, String> = HashMap::new();
        for s in &all_settlements {
            let sid: String = s.try_get("id").map_err(db_err)?;
            let sd: Option<String> = s.try_get("settle_date").unwrap_or(None);
            let amt: Option<f64> = s
                .try_get::<Option<f64>, _>("actual_amount")
                .unwrap_or(None)
                .or_else(|| s.try_get::<Option<f64>, _>("amount").unwrap_or(None));
            if let Some(k) = period_key_of(start_day, sd.as_deref()) {
                sid_by_period.entry(k.clone()).or_insert(sid);
                let prev = settle_by_period.get(&k).copied().unwrap_or(0.0);
                settle_by_period.insert(k, round2(prev + amt.unwrap_or(0.0)));
            }
        }
        let mut settlement_periods: Vec<String> = sid_by_period.keys().cloned().collect();
        settlement_periods.sort();

        let mut factoring_by_period: HashMap<String, f64> = HashMap::new();
        for f in &factoring {
            let sm: Option<String> = f.try_get("settlement_month").unwrap_or(None);
            if let Some(k) = canonical_month_key(sm.as_deref()) {
                let tc: Option<f64> = f.try_get("total_cost").unwrap_or(None);
                let fi: f64 = f.try_get::<Option<f64>, _>("financing_interest").unwrap_or(None).unwrap_or(0.0);
                let hf: f64 = f.try_get::<Option<f64>, _>("handling_fee").unwrap_or(None).unwrap_or(0.0);
                let cost = tc.unwrap_or(fi + hf);
                let prev = factoring_by_period.get(&k).copied().unwrap_or(0.0);
                factoring_by_period.insert(k, round2(prev + cost));
            }
        }

        let mut overdue_by_period: HashMap<String, f64> = HashMap::new();
        for o in &overdue {
            let sm: Option<String> = o.try_get("settlement_month").unwrap_or(None);
            if let Some(k) = canonical_month_key(sm.as_deref()) {
                let waived = o.try_get::<i64, _>("waived").unwrap_or(0) != 0;
                let interest = if waived {
                    0.0
                } else {
                    o.try_get::<Option<f64>, _>("overdue_interest").unwrap_or(None).unwrap_or(0.0)
                };
                let prev = overdue_by_period.get(&k).copied().unwrap_or(0.0);
                overdue_by_period.insert(k, round2(prev + interest));
            }
        }

        let mut all_periods: HashSet<String> = HashSet::new();
        all_periods.extend(settle_by_period.keys().cloned());
        all_periods.extend(factoring_by_period.keys().cloned());
        all_periods.extend(overdue_by_period.keys().cloned());

        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;

        // 先清 settlement_id（唯一约束保护）
        sqlx::query("UPDATE settlement_ledgers SET settlement_id = NULL WHERE contract_id = ? AND settlement_id IS NOT NULL")
            .bind(contract_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;

        for m in &months {
            let period = canonical_month_key(Some(m)).unwrap_or_else(|| m.clone());
            let settlement_id = sid_by_period.get(&period).cloned();
            let month_settle_amount = settle_by_period.get(&period).copied().unwrap_or(0.0);
            let settle_count = if settlement_id.is_some() {
                settlement_periods
                    .iter()
                    .position(|x| x == &period)
                    .map(|p| (p + 1) as i64)
                    .unwrap_or(0)
            } else {
                0
            };
            let target_year = period.get(..4).unwrap_or("");
            let year_settle_amount = round2(
                settle_by_period
                    .iter()
                    .filter(|(k, _)| k.get(..4).unwrap_or("") == target_year)
                    .map(|(_, v)| *v)
                    .sum(),
            );
            let mut month_invoice_amount = 0.0;
            for inv in &invoices {
                let i_sid: Option<String> = inv.try_get("settlement_id").unwrap_or(None);
                let i_cid: Option<String> = inv.try_get("contract_id").unwrap_or(None);
                let sp: Option<String> = inv.try_get("settle_period").unwrap_or(None);
                let idate: Option<String> = inv.try_get("invoice_date").unwrap_or(None);
                let amt: f64 = inv.try_get::<Option<f64>, _>("amount_with_tax").unwrap_or(None).unwrap_or(0.0);
                let matched_by_sid = settlement_id.is_some()
                    && i_sid.as_deref() == settlement_id.as_deref()
                    && (i_cid.as_deref() == Some(contract_id) || i_cid.as_deref().map(|s| s.is_empty()).unwrap_or(true));
                let matched_by_period = i_sid.is_none()
                    && i_cid.as_deref() == Some(contract_id)
                    && (period_month_key(sp.as_deref())
                        .or_else(|| period_key_of(start_day, idate.as_deref()))
                        .as_deref()
                        == Some(period.as_str()));
                if matched_by_sid || matched_by_period {
                    month_invoice_amount += amt;
                }
            }
            month_invoice_amount = round2(month_invoice_amount);
            let factoring_discount = round2(factoring_by_period.get(&period).copied().unwrap_or(0.0));
            let overdue_interest = round2(overdue_by_period.get(&period).copied().unwrap_or(0.0));
            let start_settle_amount = round2(all_periods.iter().map(|k| settle_by_period.get(k).copied().unwrap_or(0.0)).sum());
            let cum_purchase_amount = round2(
                all_periods
                    .iter()
                    .filter(|k| k.as_str() <= period.as_str())
                    .map(|k| {
                        settle_by_period.get(k).copied().unwrap_or(0.0)
                            - factoring_by_period.get(k).copied().unwrap_or(0.0)
                            - overdue_by_period.get(k).copied().unwrap_or(0.0)
                    })
                    .sum(),
            );
            let month_actual_purchase = round2(month_settle_amount - factoring_discount - overdue_interest);

            let exist_id: Option<String> = sqlx::query_scalar(
                "SELECT id FROM settlement_ledgers WHERE project_id = ? AND contract_id = ? AND settle_month = ? AND deleted = 0 LIMIT 1",
            )
            .bind(&project_id)
            .bind(contract_id)
            .bind(m)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;

            if let Some(eid) = exist_id {
                sqlx::query(
                    "UPDATE settlement_ledgers SET settlement_id = ?, month_settle_amount = ?, month_invoice_amount = ?, settle_count = ?, year_settle_amount = ?, cum_purchase_amount = ?, start_settle_amount = ?, month_actual_purchase = ?, factoring_discount = ?, overdue_interest = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(&settlement_id)
                .bind(month_settle_amount)
                .bind(month_invoice_amount)
                .bind(settle_count)
                .bind(year_settle_amount)
                .bind(cum_purchase_amount)
                .bind(start_settle_amount)
                .bind(month_actual_purchase)
                .bind(factoring_discount)
                .bind(overdue_interest)
                .bind(now)
                .bind(&eid)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            } else {
                let nid = Uuid::new_v4().simple().to_string();
                sqlx::query(
                    "INSERT INTO settlement_ledgers (id, project_id, contract_id, settlement_id, settle_month, month_settle_amount, month_invoice_amount, settle_count, year_settle_amount, cum_purchase_amount, start_settle_amount, month_actual_purchase, factoring_discount, overdue_interest, version, synced, deleted, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
                )
                .bind(&nid)
                .bind(&project_id)
                .bind(contract_id)
                .bind(&settlement_id)
                .bind(m)
                .bind(month_settle_amount)
                .bind(month_invoice_amount)
                .bind(settle_count)
                .bind(year_settle_amount)
                .bind(cum_purchase_amount)
                .bind(start_settle_amount)
                .bind(month_actual_purchase)
                .bind(factoring_discount)
                .bind(overdue_interest)
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
        }

        // 剪除纯自动空行
        sqlx::query(
            "DELETE FROM settlement_ledgers WHERE contract_id = ? AND settlement_id IS NULL
             AND (month_settle_amount IS NULL OR month_settle_amount = 0)
             AND (month_invoice_amount IS NULL OR month_invoice_amount = 0)
             AND (factoring_discount IS NULL OR factoring_discount = 0)
             AND (overdue_interest IS NULL OR overdue_interest = 0)
             AND (settle_count IS NULL OR settle_count = 0)
             AND (month_actual_purchase IS NULL OR month_actual_purchase = 0)
             AND is_on_account IS NULL AND remark IS NULL AND year_settle_income IS NULL AND cum_settle_income IS NULL",
        )
        .bind(contract_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        tx.commit().await.map_err(db_err)?;
        Ok(months.len())
    }
}

pub(crate) fn check_over_amount(
    limit: Option<f64>,
    used: f64,
    current: f64,
    label: &str,
) -> Option<String> {
    let limit = limit?;
    if !limit.is_finite() {
        return None;
    }
    let limit = round2(limit);
    let used = round2(if used.is_finite() { used } else { 0.0 });
    let current = round2(if current.is_finite() { current } else { 0.0 });
    let total = round2(used + current);
    let over_by = round2(total - limit);
    if over_by > 0.0 {
        Some(format!(
            "累计{}将达 ¥{:.2}，超过上限 ¥{:.2}（其中已发生 ¥{:.2}，本次 ¥{:.2}，超出 ¥{:.2}）",
            label, total, limit, used, current, over_by
        ))
    } else {
        None
    }
}

pub(crate) fn normalize_over_policy(raw: &str) -> &'static str {
    match raw.trim().to_ascii_uppercase().as_str() {
        "BLOCK" => "BLOCK",
        "OFF" => "OFF",
        _ => "WARN",
    }
}

#[allow(dead_code)]
pub(crate) fn local_today_ymd() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub(crate) fn local_today_yyyymmdd() -> String {
    Local::now().format("%Y%m%d").to_string()
}

pub(crate) fn local_today_yyyymm() -> String {
    Local::now().format("%Y%m").to_string()
}

pub(crate) fn parse_local_day(date_str: Option<&str>) -> String {
    if let Some(s) = date_str {
        if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
            return dt.with_timezone(&Local).format("%Y%m%d").to_string();
        }
        if let Some(d) = parse_date_naive(s) {
            return d.format("%Y%m%d").to_string();
        }
    }
    local_today_yyyymmdd()
}

pub(crate) fn today_utc_rfc3339() -> String {
    let d = Local::now().date_naive();
    Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).unwrap())
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}
