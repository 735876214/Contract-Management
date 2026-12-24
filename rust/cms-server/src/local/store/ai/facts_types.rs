use super::*;

// ---------- 跨批次业务表自适应查询结构 ----------

#[derive(Debug, Clone)]
pub struct ScopedProjectRow {
    pub id: String,
    pub code: String,
    pub name: String,
    pub name_abbr: Option<String>,
    pub code_abbr: Option<String>,
    pub undertaker: Option<String>,
    pub package_leader: Option<String>,
    pub project_manager: Option<String>,
    pub province_city: Option<String>,
    pub site_location: Option<String>,
    pub project_address: Option<String>,
    pub material_origin: Option<String>,
    pub self_contract_amount: Option<f64>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub settlement_start_date: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ContractFactRow {
    pub id: String,
    pub project_id: String,
    pub code: Option<String>,
    pub name: String,
    pub supplier_id: Option<String>,
    pub type_code: Option<String>,
    pub status: Option<String>,
    pub exec_status: Option<String>,
    pub sign_date: Option<String>,
    pub signed_date: Option<String>,
    pub amount: Option<f64>,
    pub change_amount: Option<f64>,
    pub parent_contract_id: Option<String>,
    pub tax_rate_pct: Option<f64>,
    pub payment_mode: Option<String>,
    pub current_pay_ratio: Option<f64>,
    pub remark: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SettlementFactRow {
    pub id: String,
    pub project_id: String,
    pub contract_id: Option<String>,
    pub code: Option<String>,
    pub status_code: Option<String>,
    pub settle_date: Option<String>,
    pub amount: Option<f64>,
    pub actual_amount: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct PaymentFactRow {
    pub id: String,
    pub project_id: String,
    pub contract_id: Option<String>,
    pub status_code: Option<String>,
    pub pay_date: Option<String>,
    pub pay_month: Option<String>,
    pub amount: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct InvoiceFactRow {
    pub id: String,
    pub project_id: String,
    pub contract_id: Option<String>,
    pub settlement_id: Option<String>,
    pub status_code: Option<String>,
    pub invoice_date: Option<String>,
    pub amount_with_tax: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct SupplierProfileFact {
    pub key: String,
    pub label: String,
    pub amount: Option<f64>,
    pub date: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SupplierFullRow {
    pub id: String,
    pub name: String,
    pub status: i64,
    pub legal_person: Option<String>,
    pub contact_name: Option<String>,
    pub contact_phone: Option<String>,
    pub contact_email: Option<String>,
    pub bank_name: Option<String>,
    pub bank_account: Option<String>,
    pub address: Option<String>,
    pub project_id: Option<String>,
    pub live_contract_count: i64,
}

#[derive(Debug, Clone)]
pub struct DailyReportFactRow {
    pub project_id: String,
    pub entry_date: Option<String>,
    pub settle_qty: Option<f64>,
    pub amount_after_tax: Option<f64>,
    pub confirm_status_code: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProcurementTaskFactRow {
    pub id: String,
    pub project_id: String,
    pub task_no: String,
    pub task_type: String,
    pub status: String,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProcurementBidderFactRow {
    pub project_id: String,
    pub task_id: String,
    pub bidder_name: String,
    pub status: String,
    pub final_pre_tax_total: Option<f64>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SettlementLedgerFactRow {
    pub project_id: String,
    pub contract_id: Option<String>,
    pub settle_month: Option<String>,
    pub month_settle_amount: Option<f64>,
    pub month_invoice_amount: Option<f64>,
    pub factoring_discount: Option<f64>,
    pub overdue_interest: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct ProfitLossFactRow {
    pub project_id: String,
    pub period: String,
    pub six_savings_amount: Option<f64>,
    pub total_deduct_amount: Option<f64>,
    pub detail_count: i64,
}

#[derive(Debug, Clone)]
pub struct LaborSummaryFactRow {
    pub project_id: String,
    pub subcontractor_name: String,
    pub period: String,
    pub material_name: String,
    pub spec: String,
    pub unit: Option<String>,
    pub unit_price: Option<f64>,
    pub return_qty: Option<f64>,
    pub stock_take_qty: Option<f64>,
    pub design_qty_cum: Option<f64>,
    pub loss_rate: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct ReceiptOrderFactRow {
    pub project_id: String,
    pub order_no: String,
    pub order_date: Option<String>,
    pub supplier_name: Option<String>,
    pub status: String,
    pub detail_count: i64,
}

#[derive(Debug, Clone)]
pub struct FactoringCostFactRow {
    pub contract_id: String,
    pub financing_date: Option<String>,
    pub settlement_month: Option<String>,
    pub total_cost: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct OverduePayableFactRow {
    pub contract_id: String,
    pub settlement_month: String,
    pub overdue_interest: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct AssetLedgerFactRow {
    pub project_id: String,
    pub date: Option<String>,
    pub source_code: Option<String>,
    pub qty: Option<f64>,
    pub total_amount: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct RepaymentFactRow {
    pub project_id: String,
    pub code: String,
    pub supplier_id: Option<String>,
    pub material: Option<String>,
    pub sign_date: Option<String>,
    pub settle_amount: Option<f64>,
    pub agreed_debt_amount: Option<f64>,
    pub paid_before_sign: Option<f64>,
    pub paid_after_sign: Option<f64>,
    pub overdue_unpaid: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct FinalSettlementFactRow {
    pub project_id: String,
    pub contract_id: Option<String>,
    pub code: Option<String>,
    pub status_code: Option<String>,
    pub total_amount: Option<f64>,
    pub settled_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PaymentProcedureFactRow {
    pub project_id: String,
    pub code: Option<String>,
    pub contract_id: Option<String>,
    pub settle_cum_amount: Option<f64>,
    pub paid_cum_amount: Option<f64>,
    pub unpaid_amount: Option<f64>,
    pub pay_date: Option<String>,
    pub status_code: Option<String>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ContractChangeLogFactRow {
    pub contract_id: String,
    pub field: String,
    pub field_label: Option<String>,
    pub before_value: Option<String>,
    pub after_value: Option<String>,
    pub operator: Option<String>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MaterialBaseFactRow {
    pub name: String,
    pub spec: String,
    pub category_level1: Option<String>,
    pub category_level2: Option<String>,
    pub unit: Option<String>,
    pub is_asset: bool,
    pub status: i64,
}

#[derive(Debug, Clone)]
pub struct ContractMaterialFactRow {
    pub contract_id: String,
    pub material_name: String,
    pub spec: String,
    pub qty: Option<f64>,
    pub price_before_tax: Option<f64>,
    pub price_with_tax: Option<f64>,
    pub total_with_tax: Option<f64>,
    pub income_price: Option<f64>,
    pub std_price: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct LaborAuthFactRow {
    pub project_id: String,
    pub subcontractor_name: String,
    pub legal_person: Option<String>,
    pub authorized_person: Option<String>,
    pub auth_start_date: Option<String>,
    pub auth_end_date: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LaborDocFactRow {
    pub project_id: String,
    pub doc_no: String,
    pub subcontractor_name: String,
    pub period: String,
    pub status: Option<String>,
    pub detail_count: i64,
}

#[derive(Debug, Clone)]
pub struct ProcurementDocFactRow {
    pub project_id: String,
    pub task_no: String,
    pub doc_type: String,
    pub date: Option<String>,
    pub note: String,
}

pub(super) fn push_in_binds(qb: &mut QueryBuilder<'_, Sqlite>, items: &[String]) {
    let mut first = true;
    for item in items {
        if !first {
            qb.push(", ");
        }
        first = false;
        qb.push_bind(item.clone());
    }
}

pub fn row_str(r: &sqlx::sqlite::SqliteRow, col: &str) -> Option<String> {
    r.try_get::<Option<String>, _>(col).ok().flatten()
}

pub fn row_f64(r: &sqlx::sqlite::SqliteRow, col: &str) -> Option<f64> {
    if let Ok(v) = r.try_get::<Option<f64>, _>(col) {
        return v;
    }
    if let Ok(v) = r.try_get::<Option<i64>, _>(col) {
        return v.map(|n| n as f64);
    }
    if let Ok(v) = r.try_get::<Option<String>, _>(col) {
        return v.and_then(|s| s.parse::<f64>().ok());
    }
    None
}

pub fn row_date_str(r: &sqlx::sqlite::SqliteRow, col: &str) -> Option<String> {
    if let Ok(Some(ms)) = r.try_get::<Option<i64>, _>(col) {
        return Some(fmt_ms(ms));
    }
    r.try_get::<Option<String>, _>(col).ok().flatten()
}
