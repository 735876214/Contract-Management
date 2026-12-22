//! 强类型实体（JSON 形状与前端既有契约一致：camelCase、时间为 RFC3339 毫秒串）。

pub mod batch1;
pub use batch1::*;
pub mod batch2;
pub use batch2::*;
pub mod batch3;
pub use batch3::*;
pub mod batch4;
pub use batch4::*;
pub mod batch5;
pub use batch5::*;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// 兼容反序列化 `Supplier.status`：接受 `1`/`0`（整数）及历史字符串 `"ACTIVE"` / `"DISABLED"`。
pub fn deserialize_supplier_status<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    let v = serde_json::Value::deserialize(deserializer)?;
    match v {
        serde_json::Value::Null => Ok(1),
        serde_json::Value::Number(n) => Ok(n.as_i64().unwrap_or(1)),
        serde_json::Value::Bool(b) => Ok(if b { 1 } else { 0 }),
        serde_json::Value::String(s) => {
            let up = s.trim().to_ascii_uppercase();
            if up == "DISABLED" || up == "0" || up == "FALSE" || s.trim() == "停用" {
                Ok(0)
            } else {
                Ok(1)
            }
        }
        _ => Ok(1),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub code: String,
    pub name: String,
    pub name_abbr: Option<String>,
    #[serde(default)]
    pub code_abbr: Option<String>,
    #[serde(default)]
    pub branch_company: Option<String>,
    #[serde(default)]
    pub branch_company_abbr: Option<String>,
    #[serde(default)]
    pub undertaker: Option<String>,
    #[serde(default)]
    pub package_leader: Option<String>,
    #[serde(default)]
    pub project_manager: Option<String>,
    pub self_contract_amount: Option<f64>,
    #[serde(default)]
    pub industry_type: Option<String>,
    #[serde(default)]
    pub province_city: Option<String>,
    #[serde(default)]
    pub site_location: Option<String>,
    #[serde(default)]
    pub project_address: Option<String>,
    #[serde(default)]
    pub material_origin: Option<String>,
    pub status: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub settlement_start_date: Option<String>,
    #[serde(default)]
    pub start_date: Option<String>,
    #[serde(default)]
    pub end_date: Option<String>,
    #[serde(default)]
    pub manager_id: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub members: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Supplier {
    pub id: String,
    pub name: String,
    pub legal_person: Option<String>,
    #[serde(default)]
    pub legal_phone: Option<String>,
    #[serde(default)]
    pub contract_auth_person: Option<String>,
    #[serde(default)]
    pub contract_auth_phone: Option<String>,
    #[serde(default)]
    pub contract_auth_id_no: Option<String>,
    pub contact_name: Option<String>,
    pub contact_phone: Option<String>,
    #[serde(default)]
    pub contact_email: Option<String>,
    #[serde(default)]
    pub bank_name: Option<String>,
    #[serde(default)]
    pub bank_account: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub remark: Option<String>,
    #[serde(default = "default_supplier_status", deserialize_with = "deserialize_supplier_status")]
    pub status: i64,
    #[serde(default)]
    pub project_id: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_count: Option<i64>,
}

fn default_supplier_status() -> i64 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Contract {
    pub id: String,
    pub project_id: String,
    #[serde(alias = "contractCode")]
    pub code: Option<String>,
    pub name: String,
    pub type_code: Option<String>,
    pub sub_type_code: Option<String>,
    pub supplier_id: Option<String>,
    pub sign_date: Option<String>,
    #[serde(alias = "contractAmount")]
    pub amount: Option<f64>,
    pub tax_rate_pct: Option<f64>,
    pub payment_method_code: Option<String>,
    pub is_framework: Option<String>,
    pub is_supplement: Option<String>,
    pub parent_contract_id: Option<String>,
    pub year_seq: Option<String>,
    pub code_abbr_used: Option<String>,
    pub supplement_seq: Option<i64>,
    pub supplement_type_code: Option<String>,
    pub change_amount: Option<f64>,
    pub change_qty: Option<f64>,
    pub change_effective_date: Option<String>,
    pub exec_status: Option<String>,
    pub status: Option<String>,
    pub template_id: Option<String>,
    pub form_data: Option<String>,
    pub material_description: Option<String>,
    pub technical_clause_id: Option<String>,
    pub quality_clause_id: Option<String>,
    pub payment_clause_id: Option<String>,
    pub acceptance_clause_id: Option<String>,
    pub signed_file_path: Option<String>,
    pub signed_file_name: Option<String>,
    pub signed_date: Option<String>,
    pub signed_remark: Option<String>,
    pub signed_at: Option<String>,
    pub supplier_snapshot: Option<String>,
    pub remark: Option<String>,
    pub payment_mode: Option<String>,
    pub monthly_rate: Option<f64>,
    pub grace_days: Option<i64>,
    pub interest_cap_ratio: Option<f64>,
    pub created_by: Option<String>,
    pub task_id: Option<String>,
    pub archived_at: Option<String>,
    pub archived_by: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supplier: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<ContractExt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<ContractAttachment>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_contract: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supplements: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clauses: Option<ContractClausesView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileAsset {
    pub storage_key: String,
    pub project_id: Option<String>,
    pub file_name: String,
    pub size: i64,
    pub content_type: Option<String>,
}

/// 可参与 S3 同步的实体类型（同步引擎按此注册，避免硬编码表名）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncEntityKind {
    Project,
    Supplier,
    Contract,
    DictType,
    DictItem,
    MaterialBase,
    ContractMaterial,
    Subcontractor,
    OtherProject,
    User,
    Role,
    SysParam,
    ContractFulfillment,
    DailyReport,
    ReceiptOrder,
    Settlement,
    SettlementLedger,
    FinalSettlement,
    Invoice,
    PaymentRecord,
    PaymentProcedure,
    RepaymentAgreement,
    FactoringCost,
    OverduePayable,
    OverduePayment,
    AiAnalyticsReport,
    ProcurementTemplate,
    ProcurementTask,
    FrameworkExplanation,
    PreMeetingMinutes,
    ProcurementNotice,
    ProcurementDocument,
    ProcurementResultReport,
    ProcurementPriceCompare,
    InspectionReport,
    ProcurementBidder,
    ProcurementEvaluation,
    ContractTemplate,
    Clause,
    AssetLedger,
    LaborAuthLedger,
    LaborReceivingDoc,
    MonthlyProfitLoss,
    Notification,
}

impl SyncEntityKind {
    pub const ALL: [SyncEntityKind; 44] = [
        Self::Project,
        Self::Supplier,
        Self::Contract,
        Self::DictType,
        Self::DictItem,
        Self::MaterialBase,
        Self::ContractMaterial,
        Self::Subcontractor,
        Self::OtherProject,
        Self::User,
        Self::Role,
        Self::SysParam,
        Self::ContractFulfillment,
        Self::DailyReport,
        Self::ReceiptOrder,
        Self::Settlement,
        Self::SettlementLedger,
        Self::FinalSettlement,
        Self::Invoice,
        Self::PaymentRecord,
        Self::PaymentProcedure,
        Self::RepaymentAgreement,
        Self::FactoringCost,
        Self::OverduePayable,
        Self::OverduePayment,
        Self::AiAnalyticsReport,
        Self::ProcurementTemplate,
        Self::ProcurementTask,
        Self::FrameworkExplanation,
        Self::PreMeetingMinutes,
        Self::ProcurementNotice,
        Self::ProcurementDocument,
        Self::ProcurementResultReport,
        Self::ProcurementPriceCompare,
        Self::InspectionReport,
        Self::ProcurementBidder,
        Self::ProcurementEvaluation,
        Self::ContractTemplate,
        Self::Clause,
        Self::AssetLedger,
        Self::LaborAuthLedger,
        Self::LaborReceivingDoc,
        Self::MonthlyProfitLoss,
        Self::Notification,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Supplier => "supplier",
            Self::Contract => "contract",
            Self::DictType => "dict_type",
            Self::DictItem => "dict_item",
            Self::MaterialBase => "material_base",
            Self::ContractMaterial => "contract_material",
            Self::Subcontractor => "subcontractor",
            Self::OtherProject => "other_project",
            Self::User => "user",
            Self::Role => "role",
            Self::SysParam => "sys_param",
            Self::ContractFulfillment => "contract_fulfillment",
            Self::DailyReport => "daily_report",
            Self::ReceiptOrder => "receipt_order",
            Self::Settlement => "settlement",
            Self::SettlementLedger => "settlement_ledger",
            Self::FinalSettlement => "final_settlement",
            Self::Invoice => "invoice",
            Self::PaymentRecord => "payment_record",
            Self::PaymentProcedure => "payment_procedure",
            Self::RepaymentAgreement => "repayment_agreement",
            Self::FactoringCost => "factoring_cost",
            Self::OverduePayable => "overdue_payable",
            Self::OverduePayment => "overdue_payment",
            Self::AiAnalyticsReport => "ai_analytics_report",
            Self::ProcurementTemplate => "procurement_template",
            Self::ProcurementTask => "procurement_task",
            Self::FrameworkExplanation => "framework_explanation",
            Self::PreMeetingMinutes => "pre_meeting_minutes",
            Self::ProcurementNotice => "procurement_notice",
            Self::ProcurementDocument => "procurement_document",
            Self::ProcurementResultReport => "procurement_result_report",
            Self::ProcurementPriceCompare => "procurement_price_compare",
            Self::InspectionReport => "inspection_report",
            Self::ProcurementBidder => "procurement_bidder",
            Self::ProcurementEvaluation => "procurement_evaluation",
            Self::ContractTemplate => "contract_template",
            Self::Clause => "clause",
            Self::AssetLedger => "asset_ledger",
            Self::LaborAuthLedger => "labor_auth_ledger",
            Self::LaborReceivingDoc => "labor_receiving_doc",
            Self::MonthlyProfitLoss => "monthly_profit_loss",
            Self::Notification => "notification",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_serializes_camel_case() {
        let p = Project {
            id: "1".into(),
            code: "P".into(),
            name: "n".into(),
            name_abbr: None,
            code_abbr: None,
            branch_company: None,
            branch_company_abbr: None,
            undertaker: None,
            package_leader: None,
            project_manager: None,
            self_contract_amount: Some(1.5),
            industry_type: None,
            province_city: None,
            site_location: None,
            project_address: None,
            material_origin: None,
            status: None,
            description: None,
            settlement_start_date: None,
            start_date: None,
            end_date: None,
            manager_id: None,
            version: 2,
            created_at: "t".into(),
            updated_at: "t".into(),
            members: vec![],
        };
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["selfContractAmount"], 1.5);
        assert!(v.get("self_contract_amount").is_none());
    }

    #[test]
    fn supplier_status_accepts_int_and_legacy_string() {
        let s1: Supplier = serde_json::from_str(
            r#"{"id":"1","name":"S","legalPerson":null,"contactName":null,"contactPhone":null,"status":"ACTIVE","version":0,"createdAt":"t","updatedAt":"t"}"#,
        )
        .unwrap();
        assert_eq!(s1.status, 1);
        let s2: Supplier = serde_json::from_str(
            r#"{"id":"1","name":"S","legalPerson":null,"contactName":null,"contactPhone":null,"status":"DISABLED","version":0,"createdAt":"t","updatedAt":"t"}"#,
        )
        .unwrap();
        assert_eq!(s2.status, 0);
        let s3: Supplier = serde_json::from_str(
            r#"{"id":"1","name":"S","legalPerson":null,"contactName":null,"contactPhone":null,"status":0,"version":0,"createdAt":"t","updatedAt":"t"}"#,
        )
        .unwrap();
        assert_eq!(s3.status, 0);
    }

    #[test]
    fn sync_kind_roundtrip() {
        for k in SyncEntityKind::ALL {
            assert_eq!(SyncEntityKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(SyncEntityKind::parse("nope"), None);
    }
}
