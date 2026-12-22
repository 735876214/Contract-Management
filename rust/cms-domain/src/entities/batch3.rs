//! Batch 3（资金链路）强类型实体：发票、付款记录、付款手续、还款协议、保理费用、逾期利息。

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Invoice {
    pub id: String,
    pub project_id: String,
    pub contract_id: Option<String>,
    pub settlement_id: Option<String>,
    pub goods_category: Option<String>,
    pub settle_period: Option<String>,
    pub invoice_code: Option<String>,
    pub invoice_no: Option<String>,
    pub type_code: Option<String>,
    pub invoice_date: Option<String>,
    pub issuer: Option<String>,
    pub receiver: Option<String>,
    pub amount_before_tax: Option<f64>,
    pub tax_rate_pct: Option<f64>,
    pub amount_with_tax: Option<f64>,
    pub receive_date: Option<String>,
    pub review_status: Option<String>,
    pub responsible_person: Option<String>,
    pub finance_transfer_status: Option<String>,
    pub image_url: Option<String>,
    pub status_code: Option<String>,
    pub red_of_invoice_id: Option<String>,
    pub remark: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settlement: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_of: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_invoices: Option<Vec<Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PaymentRecord {
    pub id: String,
    pub project_id: String,
    pub contract_id: Option<String>,
    pub pay_month: Option<String>,
    pub amount: Option<f64>,
    pub method_code: Option<String>,
    pub pay_date: Option<String>,
    pub receipt_url: Option<String>,
    pub status_code: Option<String>,
    pub remark: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over_amount_warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PaymentProcedure {
    pub id: String,
    pub project_id: String,
    pub supplier_id: Option<String>,
    pub contract_id: Option<String>,
    pub code: Option<String>,
    pub settle_cum_amount: Option<f64>,
    pub paid_cum_amount: Option<f64>,
    pub unpaid_amount: Option<f64>,
    pub pay_date: Option<String>,
    pub status_code: Option<String>,
    pub remark: Option<String>,
    pub created_by: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RepaymentDetail {
    pub id: String,
    pub agreement_id: String,
    pub period: Option<i64>,
    pub amount: Option<f64>,
    pub due_date: Option<String>,
    pub remark: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RepaymentAgreement {
    pub id: String,
    pub project_id: String,
    pub code: String,
    pub supplier_id: Option<String>,
    pub contract_id: Option<String>,
    pub material: Option<String>,
    pub sign_date: Option<String>,
    pub settle_amount: Option<f64>,
    pub agreed_debt_amount: Option<f64>,
    pub paid_before_sign: Option<f64>,
    pub paid_after_sign: Option<f64>,
    pub overdue_unpaid: Option<f64>,
    pub remark: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub details: Vec<RepaymentDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FactoringCost {
    pub id: String,
    pub contract_id: String,
    pub seq_no: i64,
    pub financing_date: Option<String>,
    pub financing_amount: Option<f64>,
    pub actual_receipt: Option<f64>,
    pub financing_interest: Option<f64>,
    pub handling_fee: Option<f64>,
    pub total_cost: Option<f64>,
    pub settlement_month: Option<String>,
    pub remark: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OverduePayable {
    pub id: String,
    pub contract_id: String,
    pub settlement_month: String,
    pub period_seq: i64,
    pub material_amount: Option<f64>,
    pub payment_ratio: Option<f64>,
    pub payable_amount: Option<f64>,
    pub payable_date: Option<String>,
    pub overdue_start_date: Option<String>,
    pub interest_amount: Option<f64>,
    pub overdue_days: Option<i64>,
    pub monthly_rate: Option<f64>,
    pub overdue_interest: Option<f64>,
    pub waived: bool,
    pub prev_cumulative: Option<f64>,
    pub remark: Option<String>,
    pub is_settlement_period: bool,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_amount: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunks: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OverduePayment {
    pub id: String,
    pub contract_id: String,
    pub payment_date: String,
    pub payment_amount: f64,
    pub remark: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allocations: Option<Value>,
}
