//! 强类型实体（JSON 形状与前端既有契约一致：camelCase、时间为 RFC3339 毫秒串）。

pub mod batch1;
pub use batch1::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod batch2;
pub use batch2::*;

pub mod batch3;
pub use batch3::*;
pub mod batch5;
pub use batch5::*;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub code: String,
    pub name: String,
    pub name_abbr: Option<String>,
    pub status: Option<String>,
    pub description: Option<String>,
    pub self_contract_amount: Option<f64>,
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
    pub contact_name: Option<String>,
    pub contact_phone: Option<String>,
    pub status: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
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
}

impl SyncEntityKind {
    pub const ALL: [SyncEntityKind; 26] = [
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
            status: None,
            description: None,
            self_contract_amount: Some(1.5),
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
    fn sync_kind_roundtrip() {
        for k in SyncEntityKind::ALL {
            assert_eq!(SyncEntityKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(SyncEntityKind::parse("nope"), None);
    }
}
