//! Batch 1 主数据与系统管理领域实体（JSON 形状与 NestJS + Prisma 完全一致：camelCase、RFC3339 毫秒时间串、数值字段为 number）。

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DictType {
    pub id: String,
    pub code: String,
    pub name: String,
    pub remark: Option<String>,
    pub sort: i64,
    pub status: i64,
    pub is_system: bool,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_count: Option<i64>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DictItem {
    pub id: String,
    pub type_code: String,
    pub item_code: String,
    pub item_name: String,
    pub sort_order: i64,
    pub status: i64,
    pub color: Option<String>,
    pub remark: Option<String>,
    pub ext_field1: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DictOption {
    pub value: String,
    pub label: String,
    pub color: Option<String>,
    pub ext_field1: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MaterialBase {
    pub id: String,
    pub name: String,
    pub spec: String,
    pub category_level1: Option<String>,
    pub category_level2: Option<String>,
    pub mdm_code: Option<String>,
    pub dsc_code: Option<String>,
    pub unit: Option<String>,
    pub is_asset: bool,
    pub is_safety_material: bool,
    pub status: i64,
    pub remark: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_count: Option<i64>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContractMaterial {
    pub id: String,
    pub contract_id: String,
    pub material_base_id: String,
    pub unit: String,
    pub qty: Option<f64>,
    pub price_before_tax: Option<f64>,
    pub tax_rate_pct: Option<f64>,
    pub price_with_tax: Option<f64>,
    pub total_with_tax: Option<f64>,
    pub remark: Option<String>,
    pub income_price: Option<f64>,
    pub income_total: Option<f64>,
    pub std_price: Option<f64>,
    pub std_total: Option<f64>,
    pub sort_order: i64,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_base: Option<MaterialBase>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Subcontractor {
    pub id: String,
    pub project_id: Option<String>,
    pub name: String,
    pub credit_code: Option<String>,
    pub legal_person: Option<String>,
    pub contact_name: Option<String>,
    pub contact_phone: Option<String>,
    pub remark: Option<String>,
    pub status: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger_count: Option<i64>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OtherProject {
    pub id: String,
    pub project_id: Option<String>,
    pub code: Option<String>,
    pub name: String,
    pub remark: Option<String>,
    pub status: i64,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// 用户对外视图（严禁序列化 password 字段）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UserView {
    pub id: String,
    pub username: String,
    pub real_name: String,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub status: i64,
    pub is_super_admin: bool,
    pub token_version: i64,
    pub last_login_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roles: Option<Vec<Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Role {
    pub id: String,
    pub code: String,
    pub name: String,
    pub remark: Option<String>,
    pub status: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<Vec<Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Permission {
    pub id: String,
    pub code: String,
    pub name: String,
    pub module: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SysParam {
    pub id: String,
    pub key: String,
    pub value: Option<String>,
    pub remark: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OperationLog {
    pub id: String,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub module: Option<String>,
    pub action: Option<String>,
    pub method: Option<String>,
    pub url: Option<String>,
    pub params: Option<String>,
    pub ip: Option<String>,
    pub before_data: Option<String>,
    pub after_data: Option<String>,
    pub result: Option<String>,
    pub message: Option<String>,
    pub duration: Option<i64>,
    pub biz_type: Option<String>,
    pub biz_id: Option<String>,
    pub actor_tool: Option<String>,
    pub request_id: Option<String>,
    pub project_id: Option<String>,
    pub import_file: Option<String>,
    pub import_rows: Option<i64>,
    pub success_count: Option<i64>,
    pub fail_count: Option<i64>,
    pub error_file_url: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LoginLog {
    pub id: String,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub result: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct OperationLogEntry {
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub module: Option<String>,
    pub action: Option<String>,
    pub method: Option<String>,
    pub url: Option<String>,
    pub params: Option<String>,
    pub ip: Option<String>,
    pub before_data: Option<String>,
    pub after_data: Option<String>,
    pub result: Option<String>,
    pub message: Option<String>,
    pub duration: Option<i64>,
    pub biz_type: Option<String>,
    pub biz_id: Option<String>,
    pub actor_tool: Option<String>,
    pub request_id: Option<String>,
    pub project_id: Option<String>,
    pub import_file: Option<String>,
    pub import_rows: Option<i64>,
    pub success_count: Option<i64>,
    pub fail_count: Option<i64>,
    pub error_file_url: Option<String>,
}
