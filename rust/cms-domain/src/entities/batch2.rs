//! Batch 2（履约链：合同扩展/明细/里程碑/变更日志 + 日报 + 收领单 + 结算/台账 + 总结算）强类型实体。

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ContractClausesView {
    pub technical: Option<Value>,
    pub quality: Option<Value>,
    pub payment: Option<Value>,
    pub acceptance: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContractExt {
    pub id: String,
    pub contract_id: String,
    pub finance_code: Option<String>,
    pub procurement_src: Option<String>,
    pub is_direct_purchase: Option<String>,
    pub bid_name: Option<String>,
    pub current_pay_ratio: Option<f64>,
    pub settlement_pay_ratio: Option<f64>,
    pub supplier_category: Option<String>,
    pub bid_start_date: Option<String>,
    pub bid_win_date: Option<String>,
    pub disclosure_date: Option<String>,
    pub complaint: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContractAttachment {
    pub id: String,
    pub contract_id: String,
    pub file_name: String,
    pub url: String,
    pub size: Option<i64>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContractFulfillment {
    pub id: String,
    pub project_id: String,
    pub contract_id: String,
    pub name: String,
    pub plan_date: Option<String>,
    pub actual_date: Option<String>,
    pub owner: Option<String>,
    pub status_code: Option<String>,
    pub remark: Option<String>,
    pub created_by: Option<String>,
    pub created_at: String,
    pub version: i64,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overdue: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContractChangeLog {
    pub id: String,
    pub contract_id: String,
    pub field: String,
    pub field_label: Option<String>,
    pub before_value: Option<String>,
    pub after_value: Option<String>,
    pub operator_id: Option<String>,
    pub operator: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContractMaterialPool {
    pub id: String,
    pub contract_id: String,
    pub material_base_id: String,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mdm_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dsc_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContractDraftMaterial {
    pub id: String,
    pub contract_id: String,
    pub material_base_id: String,
    pub seq_no: Option<i64>,
    pub unit: Option<String>,
    pub qty: Option<f64>,
    pub price_before_tax: Option<f64>,
    pub tax_rate_pct: Option<f64>,
    pub price_with_tax: Option<f64>,
    pub total_with_tax: Option<f64>,
    pub remark: Option<String>,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DailyReport {
    pub id: String,
    pub project_id: String,
    pub material_base_id: Option<String>,
    pub period_year: Option<i64>,
    pub period_month: Option<i64>,
    pub entry_date: Option<String>,
    pub exit_date: Option<String>,
    pub contract_id: Option<String>,
    pub is_asset: Option<String>,
    pub is_safety_material: Option<String>,
    pub asset_supervision: Option<String>,
    pub department: Option<String>,
    pub personnel: Option<String>,
    pub asset_status: Option<String>,
    pub source_code: Option<String>,
    pub material_category: Option<String>,
    pub material_type: Option<String>,
    pub material_name: Option<String>,
    pub steel_brand: Option<String>,
    pub steel_count: Option<i64>,
    pub spec: Option<String>,
    pub unit: Option<String>,
    pub weigh_qty: Option<f64>,
    pub deduct_qty: Option<f64>,
    pub settle_qty: Option<f64>,
    pub is_weighed: Option<String>,
    pub no_accept_reason: Option<String>,
    pub price_before_tax: Option<f64>,
    pub tax_rate_pct: Option<f64>,
    pub price_after_tax: Option<f64>,
    pub amount_before_tax: Option<f64>,
    pub amount_after_tax: Option<f64>,
    pub supplier_id: Option<String>,
    pub receive_unit: Option<String>,
    pub receiver: Option<String>,
    pub labor_contract: Option<String>,
    pub use_position: Option<String>,
    pub is_proxy: Option<String>,
    pub plate_no: Option<String>,
    pub receipt_no: Option<String>,
    pub receipt_order_id: Option<String>,
    pub remark: Option<String>,
    pub subcontract_period: Option<String>,
    pub income_price: Option<f64>,
    pub income_amount: Option<f64>,
    pub std_price: Option<f64>,
    pub std_amount: Option<f64>,
    pub confirm_status_code: Option<String>,
    pub confirmed_by: Option<String>,
    pub confirmed_at: Option<String>,
    pub confirm_remark: Option<String>,
    pub created_at: String,
    pub version: i64,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supplier: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptOrderDetail {
    pub id: String,
    pub order_id: String,
    pub material_id: Option<String>,
    pub category_level1: Option<String>,
    pub category_level2: Option<String>,
    pub material_name: Option<String>,
    pub spec_model: Option<String>,
    pub unit: Option<String>,
    pub contract_qty: Option<f64>,
    pub delivery_qty: Option<f64>,
    pub received_qty: Option<f64>,
    pub price_before_tax: Option<f64>,
    pub tax_rate_pct: Option<f64>,
    pub price_with_tax: Option<f64>,
    pub total_price: Option<f64>,
    pub usage_part: Option<String>,
    pub custodian: Option<String>,
    pub brand: Option<String>,
    pub remark: Option<String>,
    pub is_agent_purchase: Option<String>,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptOrder {
    pub id: String,
    pub project_id: String,
    pub order_no: String,
    pub supplier_id: Option<String>,
    pub supplier_name: Option<String>,
    pub supplier_type: Option<String>,
    pub supply_unit_id: Option<String>,
    pub receiving_unit_id: Option<String>,
    pub receiving_unit_name: Option<String>,
    pub receiving_unit_type: Option<String>,
    pub subcontract_id: Option<String>,
    pub subcontract_name: Option<String>,
    pub supply_subcontract_id: Option<String>,
    pub supply_subcontract_name: Option<String>,
    pub subcontractor_id: Option<String>,
    pub is_asset_flag: Option<String>,
    pub order_date: Option<String>,
    pub receiver: Option<String>,
    pub material_contract_id: Option<String>,
    pub material_contract_no: Option<String>,
    pub settlement_id: Option<String>,
    pub status: String,
    pub scan_url: Option<String>,
    pub scan_file_name: Option<String>,
    pub pushed_at: Option<String>,
    pub remark: Option<String>,
    pub created_by: Option<String>,
    pub created_at: String,
    pub version: i64,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supplier: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material_contract: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subcontract: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settlement: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Vec<ReceiptOrderDetail>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SettlementItem {
    pub id: String,
    pub settlement_id: String,
    pub material_base_id: String,
    pub qty: Option<f64>,
    pub price_before_tax: Option<f64>,
    pub tax_rate_pct: Option<f64>,
    pub price_with_tax: Option<f64>,
    pub total_with_tax: Option<f64>,
    pub remark: Option<String>,
    pub sort_order: i64,
    pub created_at: String,
    pub version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material_base: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Settlement {
    pub id: String,
    pub project_id: String,
    pub contract_id: Option<String>,
    pub code: Option<String>,
    pub type_code: Option<String>,
    pub amount: Option<f64>,
    pub deduct_amount: Option<f64>,
    pub actual_amount: Option<f64>,
    pub settle_date: Option<String>,
    pub status_code: Option<String>,
    pub remark: Option<String>,
    pub created_at: String,
    pub version: i64,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<SettlementItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ledger_entry: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receipt_orders: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invoices: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub over_amount_warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub over_qty_warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SettlementLedger {
    pub id: String,
    pub project_id: String,
    pub contract_id: Option<String>,
    pub settlement_id: Option<String>,
    pub settle_month: Option<String>,
    pub month_settle_amount: Option<f64>,
    pub month_invoice_amount: Option<f64>,
    pub settle_count: Option<i64>,
    pub year_settle_amount: Option<f64>,
    pub cum_purchase_amount: Option<f64>,
    pub start_settle_amount: Option<f64>,
    pub month_actual_purchase: Option<f64>,
    pub factoring_discount: Option<f64>,
    pub overdue_interest: Option<f64>,
    pub year_settle_income: Option<f64>,
    pub cum_settle_income: Option<f64>,
    pub is_on_account: Option<String>,
    pub remark: Option<String>,
    pub created_at: String,
    pub version: i64,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FinalSettlementItem {
    pub id: String,
    pub final_settlement_id: String,
    pub settle_month: String,
    pub amount: Option<f64>,
    pub settlement_id: Option<String>,
    pub sort_order: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FinalSettlement {
    pub id: String,
    pub project_id: String,
    pub contract_id: String,
    pub code: Option<String>,
    pub status_code: String,
    pub settled_at: Option<String>,
    pub total_amount: Option<f64>,
    pub reduce_amount: Option<f64>,
    pub doc_number: Option<String>,
    pub attachment_url: Option<String>,
    pub attachment_name: Option<String>,
    pub remark: Option<String>,
    pub created_by: Option<String>,
    pub created_at: String,
    pub version: i64,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<FinalSettlementItem>>,
}
