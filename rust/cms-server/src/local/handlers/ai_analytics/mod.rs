//! Batch 5 · AI 经营数据助手（`/api/ai/analytics/*`）与共用事实采集/对账引擎。

use super::{authenticate_local, require_permission, require_project_id};
use crate::auth::{request_id_from_headers, ApiError, AuthUser};
use crate::local::ai_client::{
    ai_model_for, chat_json, quota_consume, quota_refund, stream_chat, LlmMessage, LlmOptions,
    LlmUsage,
};
use crate::local::ooxml::{
    write_docx_from_text, write_simple_pdf, write_xlsx_analytics, AnalyticsSheetInput, XlsxValue,
};
use crate::local::store::{safe_join, FileRecord, LocalStore, ScopedProjectRow};
use crate::LocalState;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method};
use axum::response::Response;
use axum::Json;
use chrono::{Datelike, Local, NaiveDate, TimeZone};
use cms_domain::entities::AiAnalyticsReport;
use cms_domain::ports::AiAnalyticsListFilter;
use cms_domain::{paginate, round2, ApiResponse};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub const MAX_DATASETS: usize = 8;
pub const MAX_PROJECTS: usize = 50;

#[derive(Debug, Clone, Copy)]
pub struct AiDatasetDef {
    pub key: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
    pub permission: &'static str,
    pub period_field: Option<&'static str>,
    pub report_section: &'static str,
    pub default_selected: bool,
    pub columns: &'static [&'static str],
}

pub const AI_DATASETS: &[AiDatasetDef] = &[
    AiDatasetDef {
        key: "project.base",
        label: "项目概况",
        desc: "项目基本信息与合同额等概况字段",
        permission: "project:view",
        period_field: None,
        report_section: "projects",
        default_selected: false,
        columns: &["项目", "简称", "项目经理", "开始日期", "结束日期"],
    },
    AiDatasetDef {
        key: "contract.summary",
        label: "合同汇总",
        desc: "按合同链口径汇总签约额与合同数量",
        permission: "contract:view",
        period_field: Some("signDate"),
        report_section: "contracts",
        default_selected: true,
        columns: &["项目", "本期新签合同", "本期新签金额", "链金额合计", "执行中合同"],
    },
    AiDatasetDef {
        key: "contract.detail",
        label: "合同清单",
        desc: "逐份合同的编号、名称、供应商、金额与执行状态",
        permission: "contract:view",
        period_field: Some("signDate"),
        report_section: "contracts",
        default_selected: false,
        columns: &["项目", "合同编号", "合同名称", "供应商", "签约日期", "链当前金额", "执行状态"],
    },
    AiDatasetDef {
        key: "settlement.summary",
        label: "结算汇总",
        desc: "排除草稿的结算金额与结算单数量",
        permission: "settlement:view",
        period_field: Some("settleDate"),
        report_section: "settlements",
        default_selected: true,
        columns: &["项目", "结算单数", "结算金额"],
    },
    AiDatasetDef {
        key: "settlement.detail",
        label: "结算单清单",
        desc: "逐张结算单的账期、金额与状态",
        permission: "settlement:view",
        period_field: Some("settleDate"),
        report_section: "settlements",
        default_selected: false,
        columns: &["项目", "合同编号", "单据编号", "结算日期", "结算金额", "状态"],
    },
    AiDatasetDef {
        key: "settlement.ledger",
        label: "结算台账",
        desc: "台账行与结算单 1:1 的开累金额、比例与欠款",
        permission: "settlement:view",
        period_field: Some("settleMonth"),
        report_section: "settlements",
        default_selected: false,
        columns: &["项目", "合同编号", "结算月份", "本月结算额", "本月开票额", "保理贴息", "逾期利息"],
    },
    AiDatasetDef {
        key: "payment.records",
        label: "付款记录",
        desc: "已完成付款记录（排除失败/退款）",
        permission: "payment:view",
        period_field: Some("payDate"),
        report_section: "settlements",
        default_selected: true,
        columns: &["项目", "合同编号", "付款日", "付款月份", "金额", "状态"],
    },
    AiDatasetDef {
        key: "invoice.records",
        label: "发票记录",
        desc: "有效发票（排除作废/红冲）的含税金额与张数",
        permission: "invoice:view",
        period_field: Some("invoiceDate"),
        report_section: "settlements",
        default_selected: true,
        columns: &["项目", "合同编号", "开票日期", "含税金额", "状态"],
    },
    AiDatasetDef {
        key: "contract.fulfillment",
        label: "履约进度",
        desc: "合同链的已收/已结/已付比例与逾期节点",
        permission: "contract:view",
        period_field: Some("asOf"),
        report_section: "fulfillment",
        default_selected: false,
        columns: &["项目", "合同当前金额", "已收数量", "已结算", "已付款", "已开票", "已收比例(%)", "已结比例(%)", "已付占比(%)", "开票比例(%)"],
    },
    AiDatasetDef {
        key: "cost.profit_loss",
        label: "月度盈亏",
        desc: "月度盈亏快照与六项降本创效金额",
        permission: "cost:view",
        period_field: Some("period"),
        report_section: "cost",
        default_selected: false,
        columns: &["项目", "结算期", "六项降本创效", "劳务计价累计扣款", "明细行数"],
    },
    AiDatasetDef {
        key: "cost.labor_receiving",
        label: "分包领用汇总",
        desc: "分包单位 × 结算期 × 材料的领用与节超",
        permission: "cost:view",
        period_field: Some("period"),
        report_section: "cost",
        default_selected: false,
        columns: &["项目", "分包商", "结算期", "物资名称", "规格型号", "单位", "平均单价", "退库数量", "本期盘点", "设计量开累", "损耗率(%)"],
    },
    AiDatasetDef {
        key: "procurement.task",
        label: "采购任务",
        desc: "采购任务与工作流阶段状态",
        permission: "contract:view",
        period_field: Some("createdAt"),
        report_section: "procurement",
        default_selected: false,
        columns: &["项目", "采购编号", "类型", "状态"],
    },
    AiDatasetDef {
        key: "procurement.result",
        label: "成交/报价",
        desc: "投标单位、两轮报价与定标结果",
        permission: "contract:view",
        period_field: Some("createdAt"),
        report_section: "procurement",
        default_selected: false,
        columns: &["项目", "采购编号", "投标单位", "状态", "最终确认价"],
    },
    AiDatasetDef {
        key: "daily.report",
        label: "总日报",
        desc: "总日报行与现场确认状态",
        permission: "daily:view",
        period_field: Some("entryDate"),
        report_section: "daily",
        default_selected: false,
        columns: &["项目", "日报条数", "结算量合计", "含税金额合计"],
    },
    AiDatasetDef {
        key: "receipt.order",
        label: "收领单",
        desc: "到货验收与实收数量",
        permission: "receipt:view",
        period_field: Some("orderDate"),
        report_section: "daily",
        default_selected: false,
        columns: &["项目", "收领单号", "日期", "供应单位", "状态", "明细数"],
    },
    AiDatasetDef {
        key: "finance.cost",
        label: "保理/逾期利息",
        desc: "保理费用与逾期利息台账",
        permission: "finance:view",
        period_field: Some("financingDate"),
        report_section: "funds",
        default_selected: false,
        columns: &["类型", "项目", "合同编号", "期间", "金额"],
    },
    AiDatasetDef {
        key: "asset.flow",
        label: "资产进出场",
        desc: "物资进场、出场与费用汇总",
        permission: "asset:view",
        period_field: Some("date"),
        report_section: "assets",
        default_selected: false,
        columns: &["项目", "进场数量", "进场金额", "出场数量", "出场金额", "费用金额", "未知来源"],
    },
    AiDatasetDef {
        key: "supplier.concentration",
        label: "供应商集中度",
        desc: "按签约额计算的供应商份额与集中风险",
        permission: "contract:view",
        period_field: None,
        report_section: "supplier",
        default_selected: false,
        columns: &["供应商", "合同链数", "签约额", "占比(%)"],
    },
    AiDatasetDef {
        key: "repayment.agreement",
        label: "还款协议",
        desc: "还款协议约定金额、已付与逾期未付",
        permission: "repayment:view",
        period_field: Some("signDate"),
        report_section: "funds",
        default_selected: false,
        columns: &["项目", "协议编号", "供应单位", "供应材料", "签订日期", "结算金额", "约定欠款", "签约前已付", "签约后已付", "逾期未付"],
    },
    AiDatasetDef {
        key: "final_settlement.summary",
        label: "工作总结算",
        desc: "总结算单与月度金额快照（附件上传完成即已结算）",
        permission: "settlement:view",
        period_field: None,
        report_section: "settlements",
        default_selected: false,
        columns: &["项目", "合同编号", "单据编号", "状态", "结算金额", "结算时间"],
    },
    AiDatasetDef {
        key: "payment_procedure.records",
        label: "付款手续",
        desc: "付款手续单与开累结算/付款快照",
        permission: "payment:view",
        period_field: Some("createdAt"),
        report_section: "settlements",
        default_selected: false,
        columns: &["项目", "单据编号", "合同编号", "开累结算", "开累付款", "未付款", "付款时间", "状态"],
    },
    AiDatasetDef {
        key: "contract.change_log",
        label: "合同变更日志",
        desc: "合同字段级变更与补充协议增量",
        permission: "contract:view",
        period_field: Some("createdAt"),
        report_section: "contracts",
        default_selected: false,
        columns: &["项目", "合同编号", "变更字段", "变更前", "变更后", "操作人", "时间"],
    },
    AiDatasetDef {
        key: "material.base",
        label: "物资主数据",
        desc: "物资基础库（名称/规格/分类/单位）",
        permission: "material:view",
        period_field: None,
        report_section: "materials",
        default_selected: false,
        columns: &["物资名称", "规格型号", "一级分类", "二级分类", "单位", "是否资产", "状态"],
    },
    AiDatasetDef {
        key: "material.contract",
        label: "合同物资清单",
        desc: "合同物资行的数量、单价与标准成本",
        permission: "material:view",
        period_field: None,
        report_section: "materials",
        default_selected: false,
        columns: &["项目", "合同编号", "物资名称", "规格型号", "数量", "税前单价", "含税单价", "含税合价", "收入单价", "标准成本价"],
    },
    AiDatasetDef {
        key: "labor.auth",
        label: "分包授权台账",
        desc: "分包商档案与材料员授权委托书",
        permission: "labor:view",
        period_field: None,
        report_section: "labor",
        default_selected: false,
        columns: &["项目", "分包商", "法人代表", "授权材料员", "授权起", "授权止", "状态"],
    },
    AiDatasetDef {
        key: "labor.receiving_doc",
        label: "分包领用单据",
        desc: "分包领用单据头与汇总行（单据维度）",
        permission: "labor:view",
        period_field: Some("period"),
        report_section: "labor",
        default_selected: false,
        columns: &["项目", "单据编号", "分包商", "结算期", "状态", "明细数"],
    },
    AiDatasetDef {
        key: "procurement.documents",
        label: "采购过程文件",
        desc: "采购公告/文件/价格对比/采前会/框架说明/考察报告/评标",
        permission: "contract:view",
        period_field: Some("createdAt"),
        report_section: "procurement",
        default_selected: false,
        columns: &["项目", "采购编号", "文件类型", "日期", "说明"],
    },
];

pub fn dataset_by_key(key: &str) -> Option<&'static AiDatasetDef> {
    AI_DATASETS.iter().find(|d| d.key == key)
}

pub fn section_title(id: &str) -> &'static str {
    match id {
        "overview" => "经营总览",
        "projects" => "项目概况",
        "contracts" => "合同情况",
        "fulfillment" => "履约进度",
        "settlements" => "结算、付款与发票",
        "funds" => "资金与还款",
        "cost" => "成本与盈亏",
        "labor" => "分包授权与领用",
        "procurement" => "采购执行",
        "daily" => "日报与收领",
        "assets" => "资产进出场",
        "materials" => "物资目录与清单",
        "supplier" => "供应商集中度",
        "risks" => "风险与提示",
        "advice" => "建议",
        _ => "其他",
    }
}

pub fn list_datasets_payload(auth: &AuthUser) -> Value {
    let mut datasets = Vec::new();
    let mut denied = Vec::new();
    let mut default_keys = Vec::new();
    for d in AI_DATASETS {
        if auth.has_permission(d.permission) {
            if d.default_selected {
                default_keys.push(d.key);
            }
            datasets.push(json!({
                "key": d.key,
                "label": d.label,
                "desc": d.desc,
                "permission": d.permission,
                "periodField": d.period_field,
                "reportSection": d.report_section,
                "defaultSelected": d.default_selected,
            }));
        } else {
            denied.push(d.key);
        }
    }
    json!({
        "datasets": datasets,
        "deniedDatasets": denied,
        "crossProjectAllowed": auth.has_permission("dashboard:view"),
        "maxDatasets": MAX_DATASETS,
        "defaultKeys": default_keys,
    })
}


mod periods;
mod intent;
mod facts;
mod audit;
mod handlers;

pub use self::periods::*;
pub use self::intent::*;
pub use self::facts::*;
pub use self::audit::*;
pub use self::handlers::*;
