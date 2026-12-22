//! Batch 4（Docs & Ops）领域实体定义。
//! 保持与 NestJS + Prisma 一致的 camelCase JSON 序列化格式、RFC3339 毫秒时间串与数值口径。

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMember {
    pub id: String,
    pub project_id: String,
    pub user_id: String,
    pub role_code: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcurementTemplate {
    pub id: String,
    pub module_type: String,
    pub template_name: String,
    pub content: String,
    #[serde(default)]
    pub variables: Vec<String>,
    pub tags: Option<String>,
    pub status: i64,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcurementTemplateVersion {
    pub id: String,
    pub template_id: String,
    pub template_name: String,
    pub content: String,
    pub variables: Option<String>,
    pub tags: Option<String>,
    pub version: i64,
    pub operator: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcurementTask {
    pub id: String,
    pub project_id: String,
    pub task_no: String,
    #[serde(rename = "type")]
    pub task_type: String,
    pub content: String,
    pub purpose: String,
    pub status: String,
    pub status_label: String,
    pub stage: i64,
    pub version: i64,
    pub pre_meeting_required: bool,
    pub total_list_id: Option<String>,
    pub contract_id: Option<String>,
    pub procurement_category: Option<String>,
    pub tech_quality: String,
    pub acceptance_method: String,
    pub payment_method: String,
    pub technical_clause_id: Option<String>,
    pub quality_clause_id: Option<String>,
    pub payment_clause_id: Option<String>,
    pub acceptance_clause_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcurementTotalItem {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub material_base_id: String,
    pub material_name: String,
    pub spec: String,
    pub unit: String,
    pub qty: Option<f64>,
    pub income_price: Option<f64>,
    pub std_cost: Option<f64>,
    pub market_price: Option<f64>,
    pub info_price: Option<f64>,
    pub plan_price: Option<f64>,
    pub sort_order: i64,
    pub version: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FrameworkExplanation {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub framework_intro: String,
    pub negotiation: String,
    pub inquiry_rows: Value,
    pub price_compare_rows: Value,
    pub execution: String,
    pub cost_rows: Value,
    pub attachments: Value,
    pub reference_suppliers: Value,
    pub published_at: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PreMeetingMinutes {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub meeting_time: Option<String>,
    pub content: String,
    pub host: String,
    pub attendees: String,
    pub writer: String,
    pub reviewer: String,
    pub purchase_items: Value,
    pub tech_quality: String,
    pub acceptance: String,
    pub payment_terms: String,
    pub cost_rows: Value,
    pub inquiry_sheets: Value,
    pub published_at: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcurementNotice {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub procurement_no: String,
    pub procurement_time: Option<String>,
    pub content: String,
    pub tech_quality: String,
    pub acceptance_method: String,
    pub payment_method: String,
    #[serde(default)]
    pub contacts: Vec<String>,
    #[serde(default)]
    pub contact_phones: Vec<String>,
    pub published_at: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcurementDocument {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub procurement_time: Option<String>,
    pub response_deposit: Option<f64>,
    pub quote_description: String,
    pub published_at: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcurementResultReport {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub unit_count: Option<i64>,
    pub open_time: Option<String>,
    pub open_place: String,
    pub review_members: String,
    pub approved_count: Option<i64>,
    pub participant_count: Option<i64>,
    pub abstain_count: Option<i64>,
    pub valid_file_count: Option<i64>,
    pub suppliers: Value,
    pub candidates: Value,
    pub published_at: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcurementPriceCompare {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub pricing_method: String,
    pub benefit_analysis: String,
    pub items: Value,
    pub published_at: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InspectionReport {
    pub id: String,
    pub project_id: String,
    pub unit_name: String,
    pub inspection_time: Option<String>,
    pub inspection_place: String,
    pub inspectors: String,
    pub content: String,
    pub conclusion: String,
    pub photos: Value,
    pub published_at: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcurementBidder {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub supplier_id: Option<String>,
    pub bidder_name: String,
    pub seq: Option<i64>,
    pub deposit_paid: String,
    pub sealed: String,
    pub passed_first: String,
    pub first_pre_tax_total: Option<f64>,
    pub first_tax: Option<f64>,
    pub second_pre_tax_total: Option<f64>,
    pub second_tax: Option<f64>,
    pub final_pre_tax_total: Option<f64>,
    pub status: String,
    pub bid_file_url: String,
    pub remark: String,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcurementEvaluation {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub bidder_id: String,
    pub evaluator: String,
    pub score: Option<f64>,
    pub rank: Option<i64>,
    pub conclusion: String,
    pub comment: String,
    pub evaluated_at: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TemplateVariable {
    pub id: String,
    pub template_id: String,
    pub var_key: String,
    pub var_label: Option<String>,
    pub source_type: String,
    pub default_value: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContractTemplate {
    pub id: String,
    pub name: String,
    pub category_code: Option<String>,
    pub tags: Option<String>,
    pub status: i64,
    pub version: i64,
    pub content: Option<String>,
    pub file_url: Option<String>,
    pub file_name: Option<String>,
    pub page_setup: Option<String>,
    pub project_id: Option<String>,
    pub parent_id: Option<String>,
    pub created_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub variables: Vec<TemplateVariable>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Clause {
    pub id: String,
    pub title: String,
    pub content: String,
    pub category_code: Option<String>,
    #[serde(rename = "type")]
    pub clause_type: Option<String>,
    pub sort_order: i64,
    pub status: i64,
    pub created_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssetLedger {
    pub id: String,
    pub project_id: String,
    pub date: Option<String>,
    pub source_code: Option<String>,
    pub category_l1_code: Option<String>,
    pub category_focus_code: Option<String>,
    pub name: Option<String>,
    pub spec: Option<String>,
    pub unit: Option<String>,
    pub qty: Option<f64>,
    pub price: Option<f64>,
    pub total_amount: Option<f64>,
    pub supplier_id: Option<String>,
    pub receive_unit: Option<String>,
    pub responsible: Option<String>,
    pub in_use_qty: Option<f64>,
    pub idle_qty: Option<f64>,
    pub scrap_qty: Option<f64>,
    pub lost_qty: Option<f64>,
    pub in_use_amount: Option<f64>,
    pub idle_amount: Option<f64>,
    pub scrap_amount: Option<f64>,
    pub lost_amount: Option<f64>,
    pub remark: Option<String>,
    pub turnover_count: Option<i64>,
    pub original_price: Option<f64>,
    pub original_total: Option<f64>,
    pub transfer_out_price: Option<f64>,
    pub transfer_out_amount: Option<f64>,
    pub receipt_order_id: Option<String>,
    pub receipt_detail_id: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LaborAuthLedger {
    pub id: String,
    pub project_id: String,
    pub subcontractor_id: Option<String>,
    pub subcontractor_name: String,
    pub subcontract_content: Option<String>,
    pub subcontract_id: Option<String>,
    pub legal_person: Option<String>,
    pub authorized_person: Option<String>,
    pub authorized_person_id_no: Option<String>,
    pub project_name: Option<String>,
    pub id_card_front: Option<String>,
    pub id_card_back: Option<String>,
    pub signature_screenshot: Option<String>,
    pub signed_auth_file: Option<String>,
    pub auth_start_date: Option<String>,
    pub auth_end_date: Option<String>,
    pub status: String,
    pub remark: Option<String>,
    pub created_by: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LaborReceivingDoc {
    pub id: String,
    pub project_id: String,
    pub doc_no: String,
    pub subcontractor_id: String,
    pub subcontractor_name: String,
    pub period: String,
    pub contract_name: String,
    pub status: String,
    pub remark: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_count: Option<i64>,
    pub created_by: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LaborReceivingSummary {
    pub id: String,
    pub project_id: String,
    pub doc_id: String,
    pub subcontractor_id: String,
    pub subcontractor_name: String,
    pub period: String,
    pub material_name: String,
    pub spec: String,
    pub unit: String,
    pub unit_price: Option<f64>,
    pub design_qty_cum: Option<f64>,
    pub loss_rate: Option<f64>,
    pub return_qty: Option<f64>,
    pub stock_take_qty: Option<f64>,
    pub remark: Option<String>,
    pub created_by: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MonthlyProfitLoss {
    pub id: String,
    pub project_id: String,
    pub period: String,
    pub six_savings_amount: Option<f64>,
    pub total_deduct_amount: Option<f64>,
    pub remark: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_count: Option<i64>,
    pub created_by: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MonthlyProfitLossDetail {
    pub id: String,
    pub profit_loss_id: String,
    pub sort_order: i64,
    pub subcontractor_id: Option<String>,
    pub labor_team_name: String,
    pub owner: String,
    pub material_name: String,
    pub spec: String,
    pub unit: String,
    pub unit_price: Option<f64>,
    pub entry_qty: Option<f64>,
    pub design_qty: Option<f64>,
    pub loss_rate: Option<f64>,
    pub theory_use_qty: Option<f64>,
    pub actual_use_qty: Option<f64>,
    pub stock_qty: Option<f64>,
    pub save_over_qty: Option<f64>,
    pub save_over_amount: Option<f64>,
    pub save_rate: Option<f64>,
    pub deduct_amount: Option<f64>,
    pub remark: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub id: String,
    pub user_id: Option<String>,
    pub title: String,
    pub content: Option<String>,
    #[serde(rename = "type")]
    pub notification_type: String,
    pub biz_type: Option<String>,
    pub biz_id: Option<String>,
    pub project_id: Option<String>,
    pub is_read: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportTask {
    pub id: String,
    pub module: String,
    pub module_name: Option<String>,
    pub file_name: Option<String>,
    pub total_rows: i64,
    pub processed_rows: i64,
    pub success_count: i64,
    pub fail_count: i64,
    pub status: String,
    pub error_file_url: Option<String>,
    pub message: Option<String>,
    pub project_id: Option<String>,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub locked_at: Option<String>,
    pub dedupe_key: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveLog {
    pub id: String,
    pub table: String,
    pub from_date: Option<String>,
    pub to_date: Option<String>,
    pub rows: i64,
    pub file_path: Option<String>,
    pub created_by: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChangeIntent {
    pub id: String,
    pub device_id: String,
    pub user_id: String,
    pub username: Option<String>,
    pub project_id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub op: String,
    pub base_version: Option<i64>,
    pub payload: Value,
    pub client_at: String,
    pub clock_offset_ms: i64,
    pub clock_skew_known: bool,
    pub received_at: String,
    pub idempotency_key: String,
    pub status: String,
    pub conflict_id: Option<String>,
    pub result_version: Option<i64>,
    pub group_id: Option<String>,
    pub depends_on: Option<String>,
    pub clock_suspicious: bool,
    pub error_code: Option<String>,
    pub message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConflictEntry {
    pub id: String,
    pub chain_id: String,
    pub round: i64,
    pub intent_id: Option<String>,
    pub mine: Value,
    pub mine_user_id: Option<String>,
    pub mine_username: Option<String>,
    pub mine_client_at: String,
    pub theirs: Option<Value>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_suspicious: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_offset_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_skew_known: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConflictChain {
    pub id: String,
    pub project_id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub status: String,
    pub conflict_type: String,
    pub current_round: i64,
    pub server_snapshot: Value,
    pub server_version: Option<i64>,
    pub default_pick: Option<i64>,
    pub resolved_by: Option<String>,
    pub resolved_at: Option<String>,
    pub resolution: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub entries: Vec<ConflictEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EditClaim {
    pub id: String,
    pub project_id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub holder_user_id: String,
    pub holder_username: Option<String>,
    pub holder_device_id: Option<String>,
    pub claimed_at: String,
    pub last_heartbeat_at: String,
    pub expires_at: String,
    pub release_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alive: Option<bool>,
}
