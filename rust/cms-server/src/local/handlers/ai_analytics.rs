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

// ---------- 期间与对比 ----------

#[derive(Debug, Clone)]
pub struct DayRange {
    pub from: Option<NaiveDate>,
    pub to: NaiveDate,
}

pub fn resolve_preset_period(
    preset: &str,
    now: NaiveDate,
    from_str: Option<&str>,
    to_str: Option<&str>,
) -> Option<DayRange> {
    let y = now.year();
    let m = now.month();
    match preset {
        "this_month" => Some(DayRange {
            from: NaiveDate::from_ymd_opt(y, m, 1),
            to: now,
        }),
        "last_month" => {
            let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
            let first = NaiveDate::from_ymd_opt(py, pm, 1)?;
            let this_first = NaiveDate::from_ymd_opt(y, m, 1)?;
            let last = this_first.pred_opt()?;
            Some(DayRange {
                from: Some(first),
                to: last,
            })
        }
        "this_quarter" => {
            let qm = ((m - 1) / 3) * 3 + 1;
            Some(DayRange {
                from: NaiveDate::from_ymd_opt(y, qm, 1),
                to: now,
            })
        }
        "this_year" | "ytd" => Some(DayRange {
            from: NaiveDate::from_ymd_opt(y, 1, 1),
            to: now,
        }),
        "last_30_days" => Some(DayRange {
            from: now.checked_sub_days(chrono::Days::new(29)),
            to: now,
        }),
        "last_90_days" => Some(DayRange {
            from: now.checked_sub_days(chrono::Days::new(89)),
            to: now,
        }),
        "all" => Some(DayRange {
            from: None,
            to: now,
        }),
        "custom" => {
            let f = NaiveDate::parse_from_str(from_str?.trim(), "%Y-%m-%d").ok()?;
            let t = NaiveDate::parse_from_str(to_str?.trim(), "%Y-%m-%d").ok()?;
            if f > t {
                return None;
            }
            Some(DayRange {
                from: Some(f),
                to: t,
            })
        }
        _ => None,
    }
}

pub fn compare_range(range: &DayRange, mode: &str) -> Option<DayRange> {
    let from = range.from?;
    if mode == "none" {
        return None;
    }
    if mode == "yoy" {
        let cf = NaiveDate::from_ymd_opt(from.year() - 1, from.month(), from.day().min(28))?;
        let ct = NaiveDate::from_ymd_opt(range.to.year() - 1, range.to.month(), range.to.day().min(28))?;
        return Some(DayRange {
            from: Some(cf),
            to: ct,
        });
    }
    // mom
    let days = (range.to - from).num_days().max(0) as u64;
    let cmp_to = from.pred_opt()?;
    let cmp_from = cmp_to.checked_sub_days(chrono::Days::new(days))?;
    Some(DayRange {
        from: Some(cmp_from),
        to: cmp_to,
    })
}

pub fn range_label(range: &DayRange) -> String {
    match range.from {
        None => format!("累计至今（截至 {}）", range.to.format("%Y-%m-%d")),
        Some(f) => format!("{} ~ {}", f.format("%Y-%m-%d"), range.to.format("%Y-%m-%d")),
    }
}

fn parse_naive_date(raw: Option<&str>) -> Option<NaiveDate> {
    let s = raw?.trim();
    let prefix: String = s.chars().take(10).collect();
    if prefix.len() == 10 && prefix.is_ascii() {
        if let Ok(d) = NaiveDate::parse_from_str(&prefix, "%Y-%m-%d") {
            return Some(d);
        }
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Local).date_naive());
    }
    None
}

fn month_in_range(raw: Option<&str>, range: &DayRange) -> bool {
    let Some(from) = range.from else {
        return true;
    };
    let Some(s) = raw.map(|x| x.trim()).filter(|x| !x.is_empty()) else {
        return false;
    };
    let ym: String = s.chars().take(7).collect();
    if ym.len() < 7 || !ym.is_ascii() {
        return false;
    }
    let from_ym = format!("{:04}-{:02}", from.year(), from.month());
    let to_ym = format!("{:04}-{:02}", range.to.year(), range.to.month());
    ym >= from_ym && ym <= to_ym
}

fn date_in_range(raw: Option<&str>, range: &DayRange) -> bool {
    let Some(d) = parse_naive_date(raw) else {
        return range.from.is_none();
    };
    if let Some(f) = range.from {
        if d < f {
            return false;
        }
    }
    d <= range.to
}

fn date_to_epoch_ms_start(d: NaiveDate) -> i64 {
    let ndt = d.and_hms_opt(0, 0, 0).unwrap_or_default();
    Local
        .from_local_datetime(&ndt)
        .earliest()
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

fn date_to_epoch_ms_end(d: NaiveDate) -> i64 {
    let ndt = d.and_hms_milli_opt(23, 59, 59, 999).unwrap_or_default();
    Local
        .from_local_datetime(&ndt)
        .earliest()
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

// ---------- 意图解析 ----------

const SCOPE_MODES: &[&str] = &["current", "selected", "all"];
const PERIOD_PRESETS: &[&str] = &[
    "this_month",
    "last_month",
    "this_quarter",
    "this_year",
    "last_30_days",
    "last_90_days",
    "ytd",
    "all",
    "custom",
];
const COMPARE_MODES: &[&str] = &["none", "mom", "yoy"];
const REPORT_KINDS: &[&str] = &["monthly", "project", "brief", "custom", "comparison"];
const DETAIL_LEVELS: &[&str] = &["summary", "detail", "both"];

fn parse_intent_rules(body: &Value, model_patch: Option<&Value>) -> (Value, Vec<String>, Vec<String>) {
    let mut warnings = Vec::new();
    let mut unknown_datasets = Vec::new();
    let text = body
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .chars()
        .take(2000)
        .collect::<String>();
    let notes = body
        .get("notes")
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(300).collect::<String>())
        .filter(|s| !s.is_empty());

    let mut scope_mode = if ["全部项目", "所有项目", "全公司", "跨项目", "各项目", "横向对比"]
        .iter()
        .any(|w| text.contains(w))
    {
        "all".to_string()
    } else {
        "current".to_string()
    };
    if let Some(m) = model_patch
        .and_then(|p| p.get("scope").and_then(|s| s.get("mode")))
        .and_then(|v| v.as_str())
    {
        if SCOPE_MODES.contains(&m) {
            scope_mode = m.to_string();
        }
    }
    if let Some(m) = body
        .get("scope")
        .and_then(|s| s.get("mode"))
        .and_then(|v| v.as_str())
    {
        if SCOPE_MODES.contains(&m) {
            scope_mode = m.to_string();
        } else {
            warnings.push(format!("忽略未知的范围：{}", m));
        }
    }

    let mut preset = if text.contains("本月") || text.contains("这个月") {
        "this_month"
    } else if text.contains("上月") || text.contains("上个月") {
        "last_month"
    } else if text.contains("本季度") || text.contains("这个季度") {
        "this_quarter"
    } else if text.contains("近30天") || text.contains("最近30天") {
        "last_30_days"
    } else if text.contains("近90天") || text.contains("最近90天") {
        "last_90_days"
    } else if text.contains("年初至今") || text.contains("开年至今") || text.contains("年初以来") {
        "ytd"
    } else if text.contains("今年") || text.contains("本年") || text.contains("本年度") {
        "this_year"
    } else if text.contains("全部") || text.contains("累计至今") || text.contains("历史至今") || text.contains("至今") {
        "all"
    } else {
        "this_month"
    }
    .to_string();

    if let Some(p) = model_patch
        .and_then(|m| m.get("period").and_then(|x| x.get("preset")))
        .and_then(|v| v.as_str())
    {
        if PERIOD_PRESETS.contains(&p) {
            preset = p.to_string();
        }
    }
    if let Some(p) = body
        .get("period")
        .and_then(|x| x.get("preset"))
        .and_then(|v| v.as_str())
    {
        if PERIOD_PRESETS.contains(&p) {
            preset = p.to_string();
        } else {
            warnings.push(format!("忽略未知的期间：{}", p));
        }
    }
    let mut p_from = body
        .get("period")
        .and_then(|x| x.get("from"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let mut p_to = body
        .get("period")
        .and_then(|x| x.get("to"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    if preset == "custom" && (p_from.is_none() || p_to.is_none()) {
        warnings.push("自定义期间缺少开始或结束日期，已回落到本月".into());
        preset = "this_month".into();
        p_from = None;
        p_to = None;
    }

    let mut compare = if text.contains("同比") || text.contains("去年同期") || text.contains("上年同期") {
        "yoy"
    } else {
        "mom"
    }
    .to_string();
    if preset == "all" {
        compare = "none".into();
    }
    if let Some(c) = model_patch.and_then(|m| m.get("compare")).and_then(|v| v.as_str()) {
        if COMPARE_MODES.contains(&c) {
            compare = c.to_string();
        }
    }
    if let Some(c) = body.get("compare").and_then(|v| v.as_str()) {
        if COMPARE_MODES.contains(&c) {
            compare = c.to_string();
        } else {
            warnings.push(format!("忽略未知的对比方式：{}", c));
        }
    }
    if preset == "all" {
        compare = "none".into();
    }

    let mut report_kind = if text.contains("简报") || text.contains("摘要") || text.contains("领导") {
        "brief"
    } else if text.contains("月度") || text.contains("月报") {
        "monthly"
    } else if text.contains("对比") || text.contains("对照") {
        "comparison"
    } else if text.contains("履约") || text.contains("项目汇报") {
        "project"
    } else {
        "custom"
    }
    .to_string();
    if let Some(k) = body.get("reportKind").and_then(|v| v.as_str()) {
        if REPORT_KINDS.contains(&k) {
            report_kind = k.to_string();
        }
    }

    let mut detail = if text.contains("明细和汇总") || text.contains("汇总和明细") {
        "both"
    } else if text.contains("明细") || text.contains("清单") {
        "detail"
    } else {
        "summary"
    }
    .to_string();
    if let Some(d) = body.get("detail").and_then(|v| v.as_str()) {
        if DETAIL_LEVELS.contains(&d) {
            detail = d.to_string();
        }
    }

    // 数据集匹配
    let mut ds_keys: Vec<String> = Vec::new();
    if let Some(arr) = body.get("datasets").and_then(|v| v.as_array()) {
        if !arr.is_empty() {
            for item in arr {
                let k = item.as_str().unwrap_or("").trim();
                if k.is_empty() {
                    continue;
                }
                if dataset_by_key(k).is_some() {
                    if !ds_keys.contains(&k.to_string()) {
                        ds_keys.push(k.to_string());
                    }
                } else {
                    unknown_datasets.push(k.to_string());
                }
            }
        }
    }
    if ds_keys.is_empty() && unknown_datasets.is_empty() {
        if let Some(arr) = model_patch
            .and_then(|m| m.get("datasets"))
            .and_then(|v| v.as_array())
        {
            for item in arr {
                if let Some(k) = item.as_str() {
                    if dataset_by_key(k).is_some() && !ds_keys.contains(&k.to_string()) {
                        ds_keys.push(k.to_string());
                    }
                }
            }
        }
    }
    if ds_keys.is_empty() && unknown_datasets.is_empty() {
        let kw_map: &[(&str, &[&str])] = &[
            ("final_settlement.summary", &["工作总结算", "总结算"]),
            ("settlement.ledger", &["结算台账"]),
            ("settlement.detail", &["结算单清单", "结算明细", "结算单"]),
            ("settlement.summary", &["结算汇总", "结算情况", "结算"]),
            ("contract.change_log", &["合同变更", "变更日志"]),
            ("contract.fulfillment", &["履约进度", "履约"]),
            ("contract.detail", &["合同清单", "合同明细"]),
            ("contract.summary", &["合同汇总", "合同情况", "合同"]),
            ("payment_procedure.records", &["付款手续"]),
            ("payment.records", &["付款"]),
            ("invoice.records", &["发票", "开票"]),
            ("repayment.agreement", &["还款协议", "还款"]),
            ("finance.cost", &["保理", "逾期利息", "资金费用"]),
            ("cost.profit_loss", &["盈亏", "利润", "成本分析"]),
            ("cost.labor_receiving", &["领用汇总", "分包领用"]),
            ("labor.auth", &["分包授权", "授权台账"]),
            ("labor.receiving_doc", &["领用单据", "领用单"]),
            ("procurement.documents", &["采购公告", "采购文件", "价格对比", "采前会", "考察报告", "评标"]),
            ("procurement.result", &["成交", "报价", "定标"]),
            ("procurement.task", &["采购任务", "采购"]),
            ("daily.report", &["总日报", "日报"]),
            ("receipt.order", &["收领单", "到货"]),
            ("asset.flow", &["资产进出场", "进出场", "资产"]),
            ("material.base", &["物资主数据"]),
            ("material.contract", &["合同物资清单", "物资清单"]),
            ("supplier.concentration", &["供应商集中", "供应商结构", "供应商"]),
            ("project.base", &["项目概况", "项目基本情况"]),
        ];
        for (k, words) in kw_map {
            if words.iter().any(|w| text.contains(w)) && !ds_keys.contains(&(*k).to_string()) {
                ds_keys.push((*k).to_string());
            }
        }
    }
    if ds_keys.is_empty() {
        for d in AI_DATASETS {
            if d.default_selected {
                ds_keys.push(d.key.to_string());
            }
        }
    }
    if ds_keys.len() > MAX_DATASETS {
        let trunc = ds_keys.len() - MAX_DATASETS;
        ds_keys.truncate(MAX_DATASETS);
        warnings.push(format!("数据集超过 {} 个，已截断 {} 个", MAX_DATASETS, trunc));
    }

    let period_obj = if preset == "custom" {
        json!({ "preset": preset, "from": p_from, "to": p_to })
    } else {
        json!({ "preset": preset })
    };

    let intent = json!({
        "version": 1,
        "scope": { "mode": scope_mode, "mentions": body.get("scope").and_then(|s| s.get("mentions")) },
        "period": period_obj,
        "datasets": ds_keys,
        "groupBy": "project",
        "detail": detail,
        "focus": body.get("focus").cloned().unwrap_or_else(|| json!([])),
        "outputs": { "report": true, "workbook": text.to_ascii_lowercase().contains("xlsx") || text.contains("表格") || text.contains("工作簿") },
        "reportKind": report_kind,
        "compare": compare,
        "notes": notes,
        "rawText": if text.is_empty() { Value::Null } else { json!(text) },
    });

    (intent, warnings, unknown_datasets)
}

pub async fn run_analytics_plan(
    store: &LocalStore,
    auth: &AuthUser,
    project_id: &str,
    body: &Value,
    use_intent_llm: bool,
    consume_quota_flag: bool,
    rid: Option<String>,
) -> Result<(Value, Vec<ScopedProjectRow>), ApiError> {
    require_permission(auth, &["ai:use"], rid.clone())?;
    let allowed = store
        .load_scoped_projects(Some(&auth.user_id), auth.is_super_admin, None)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    let mut warnings: Vec<String> = Vec::new();
    let mut source = "rules";
    let mut model_patch: Option<Value> = None;

    let text = body
        .get("text")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .unwrap_or("");

    if !text.is_empty() && use_intent_llm {
        let cfg = store
            .ai_resolve_config()
            .await
            .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
        if cfg.enabled {
            let mut proceed = true;
            if consume_quota_flag && quota_consume(&auth.user_id, cfg.hourly_limit_per_user).is_err()
            {
                proceed = false;
            }
            if proceed {
                let names: Vec<&str> = allowed.iter().map(|p| p.name.as_str()).collect();
                let sys = "你是企业合同管理系统（CMS）的意图解析器。只输出合法 JSON 对象，字段包含 scope:{mode}, period:{preset}, compare, datasets:[], reportKind, detail。不要输出项目 ID、金额或日期。";
                let usr = format!(
                    "可用项目：{}\n可用数据集：{}\n用户输入：{}",
                    names.join("、"),
                    AI_DATASETS.iter().map(|d| d.key).collect::<Vec<_>>().join(", "),
                    text
                );
                let opts = LlmOptions {
                    base_url: cfg.base_url.clone(),
                    api_key: cfg.api_key.clone(),
                    model: ai_model_for(&cfg, "intent"),
                    timeout_ms: cfg.timeout_ms.min(15_000),
                    temperature: Some(0.0),
                    max_tokens: Some(500),
                };
                match chat_json(&opts, &[LlmMessage::system(sys), LlmMessage::user(usr)], true).await
                {
                    Ok((Some(v), _, _)) => {
                        model_patch = Some(v);
                        source = "llm";
                    }
                    Ok((None, _, _)) => {
                        if consume_quota_flag {
                            quota_refund(&auth.user_id);
                        }
                        warnings.push("AI 意图解析返回非 JSON，已按规则解析".into());
                    }
                    Err(e) => {
                        if consume_quota_flag {
                            quota_refund(&auth.user_id);
                        }
                        warnings.push(format!("AI 意图解析失败，已按规则解析：{}", e.message));
                    }
                }
            }
        }
    }

    let (mut intent, rule_warns, unknown_ds) = parse_intent_rules(body, model_patch.as_ref());
    warnings.extend(rule_warns);

    let scope_mode = intent["scope"]["mode"]
        .as_str()
        .unwrap_or("current")
        .to_string();

    let mut projects: Vec<ScopedProjectRow> = if scope_mode == "current" {
        let cur = allowed
            .iter()
            .find(|p| p.id == project_id)
            .cloned()
            .ok_or_else(|| ApiError::forbidden("当前项目不在你的成员范围内", rid.clone()))?;
        vec![cur]
    } else if scope_mode == "selected" {
        let wanted: Vec<String> = body
            .get("scope")
            .and_then(|s| s.get("projectIds"))
            .and_then(|a| a.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        if wanted.len() > MAX_PROJECTS {
            return Err(ApiError::bad_request(
                format!("显式选择的项目不能超过 {} 个", MAX_PROJECTS),
                rid,
            ));
        }
        let selected: Vec<ScopedProjectRow> = allowed
            .iter()
            .filter(|p| wanted.contains(&p.id))
            .cloned()
            .collect();
        if selected.is_empty() {
            return Err(ApiError::bad_request(
                "没有匹配到有权限的项目：请先在项目选择器里选择项目，或改用「全部项目」",
                rid,
            ));
        }
        selected
    } else {
        if allowed.is_empty() {
            return Err(ApiError::forbidden(
                "你的成员范围内没有项目，无法生成跨项目报告",
                rid,
            ));
        }
        allowed.into_iter().take(MAX_PROJECTS).collect()
    };

    if projects.len() > MAX_PROJECTS {
        projects.truncate(MAX_PROJECTS);
    }

    if scope_mode == "all" || projects.len() > 1 {
        require_permission(auth, &["dashboard:view"], rid.clone())?;
    }

    // 权限过滤数据集
    let req_ds: Vec<String> = intent["datasets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let mut kept = Vec::new();
    let mut denied = Vec::new();
    for k in req_ds {
        if let Some(def) = dataset_by_key(&k) {
            if auth.has_permission(def.permission) {
                if !kept.contains(&k) {
                    kept.push(k);
                }
            } else {
                denied.push(k);
            }
        }
    }
    if !denied.is_empty() {
        warnings.push(format!("以下数据集无查看权限：{}", denied.join("、")));
    }
    if kept.is_empty() {
        for d in AI_DATASETS {
            if d.default_selected && auth.has_permission(d.permission) {
                kept.push(d.key.to_string());
            }
        }
        if kept.is_empty() {
            return Err(ApiError::bad_request(
                "没有可用的数据集：缺少所选数据集的查看权限",
                rid,
            ));
        }
        warnings.push("所选数据集均不可用，已回落到默认数据集".into());
    }
    intent["datasets"] = json!(kept);

    let proj_views: Vec<Value> = projects
        .iter()
        .map(|p| json!({ "id": p.id, "code": p.code, "name": p.name }))
        .collect();

    let plan = json!({
        "intent": intent,
        "warnings": warnings,
        "unknownTerms": [],
        "unknownDatasets": unknown_ds,
        "deniedDatasets": denied,
        "projects": proj_views,
        "source": source,
    });
    Ok((plan, projects))
}

// ---------- 事实采集与计算 ----------

#[derive(Debug, Clone, Default)]
pub struct TotalsAccum {
    pub project_count: usize,
    pub contract_count: usize,
    pub signed_yuan: f64,
    pub settled_yuan: f64,
    pub paid_yuan: f64,
    pub invoiced_yuan: f64,
    pub unpaid_yuan: f64,
    pub uninvoiced_yuan: f64,
    pub overdue_yuan: f64,
    pub cost_savings_yuan: f64,
    pub asset_in_yuan: f64,
    pub finance_cost_yuan: f64,
    pub daily_reports: usize,
    pub procurement_tasks: usize,
}

impl TotalsAccum {
    pub fn to_json(&self) -> Value {
        json!({
            "projectCount": self.project_count,
            "contractCount": self.contract_count,
            "signedYuan": self.signed_yuan,
            "settledYuan": self.settled_yuan,
            "paidYuan": self.paid_yuan,
            "invoicedYuan": self.invoiced_yuan,
            "unpaidYuan": self.unpaid_yuan,
            "uninvoicedYuan": self.uninvoiced_yuan,
            "overdueYuan": self.overdue_yuan,
            "costSavingsYuan": self.cost_savings_yuan,
            "assetInYuan": self.asset_in_yuan,
            "financeCostYuan": self.finance_cost_yuan,
            "dailyReports": self.daily_reports,
            "procurementTasks": self.procurement_tasks,
        })
    }
}

pub async fn collect_analytics_facts(
    store: &LocalStore,
    plan: &Value,
    projects: &[ScopedProjectRow],
    range: &DayRange,
    cmp_range: Option<&DayRange>,
    rid: Option<String>,
) -> Result<(Value, String, String), ApiError> {
    let project_ids: Vec<String> = projects.iter().map(|p| p.id.clone()).collect();
    let contracts = store
        .load_contracts_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let settlements = store
        .load_settlements_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let payments = store
        .load_payments_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let invoices = store
        .load_invoices_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let daily_rows = store
        .load_daily_reports_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let task_rows = store
        .load_procurement_tasks_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let profit_losses = store
        .load_profit_losses_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let asset_ledgers = store
        .load_asset_ledgers_for_projects(&project_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    let contract_ids: Vec<String> = contracts.iter().map(|c| c.id.clone()).collect();
    let factoring_costs = store
        .load_factoring_costs_for_contracts(&contract_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let overdue_payables = store
        .load_overdue_payables_for_contracts(&contract_ids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    let sups = store
        .load_suppliers_full(None)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let sup_names: HashMap<String, String> = sups.into_iter().map(|s| (s.id, s.name)).collect();

    let is_signed = |status: Option<&str>| -> bool {
        matches!(status, Some("SIGNED") | Some("COMPLETED"))
    };

    // Contract chain root resolution & chain current amount:
    // main_contract.amount + SUM(supplements.change_amount)
    let parent_of: HashMap<&str, &str> = contracts
        .iter()
        .filter_map(|c| c.parent_contract_id.as_deref().map(|pid| (c.id.as_str(), pid)))
        .collect();
    let resolve_root_id = |cid: &str| -> String {
        let mut cur = cid;
        let mut steps = 0usize;
        while let Some(&p) = parent_of.get(cur) {
            cur = p;
            steps += 1;
            if steps > 32 {
                break;
            }
        }
        cur.to_string()
    };
    let mut supp_delta_by_root: HashMap<String, f64> = HashMap::new();
    for c in &contracts {
        if c.parent_contract_id.is_some() {
            let root = resolve_root_id(&c.id);
            let e = supp_delta_by_root.entry(root).or_insert(0.0);
            *e = round2(*e + c.change_amount.unwrap_or(0.0));
        }
    }
    let mut root_chain_amount: HashMap<String, Option<f64>> = HashMap::new();
    for c in &contracts {
        if c.parent_contract_id.is_none() {
            let delta = supp_delta_by_root.get(&c.id).copied().unwrap_or(0.0);
            let val = c.amount.map(|a| round2(a + delta));
            root_chain_amount.insert(c.id.clone(), val);
        }
    }
    let chain_amount_of = |cid: &str| -> Option<f64> {
        let root = resolve_root_id(cid);
        root_chain_amount.get(&root).copied().flatten()
    };
    let mut chain_sum_by_proj: HashMap<String, (f64, bool)> = HashMap::new();
    for c in &contracts {
        if c.parent_contract_id.is_some() || !is_signed(c.status.as_deref()) {
            continue;
        }
        let entry = chain_sum_by_proj
            .entry(c.project_id.clone())
            .or_insert((0.0, false));
        match root_chain_amount.get(&c.id).copied().flatten() {
            Some(v) => entry.0 = round2(entry.0 + v),
            None => entry.1 = true,
        }
    }
    let project_of_contract: HashMap<&str, &str> = contracts
        .iter()
        .map(|c| (c.id.as_str(), c.project_id.as_str()))
        .collect();

    let compute_window = |r: &DayRange| -> (TotalsAccum, Vec<Value>) {
        let mut tot = TotalsAccum {
            project_count: projects.len(),
            ..Default::default()
        };
        let mut by_proj = Vec::with_capacity(projects.len());
        for p in projects {
            let p_contracts: Vec<_> = contracts
                .iter()
                .filter(|c| {
                    c.project_id == p.id
                        && is_signed(c.status.as_deref())
                        && date_in_range(c.sign_date.as_deref().or(c.signed_date.as_deref()), r)
                })
                .collect();
            let p_contract_chains = p_contracts
                .iter()
                .filter(|c| c.parent_contract_id.is_none())
                .count();
            let signed_vals: Vec<f64> = p_contracts
                .iter()
                .map(|c| {
                    if c.parent_contract_id.is_some() {
                        c.change_amount.unwrap_or(0.0)
                    } else {
                        c.amount.unwrap_or(0.0)
                    }
                })
                .collect();
            let p_signed = round2(cms_calc::calc_sum_rounded(&signed_vals, 2));

            let p_settle_vals: Vec<f64> = settlements
                .iter()
                .filter(|s| {
                    s.project_id == p.id
                        && s.status_code.as_deref() != Some("DRAFT")
                        && date_in_range(s.settle_date.as_deref(), r)
                })
                .filter_map(|s| s.actual_amount.or(s.amount))
                .collect();
            let p_settled = round2(cms_calc::calc_sum_rounded(&p_settle_vals, 2));

            let p_paid_vals: Vec<f64> = payments
                .iter()
                .filter(|pay| {
                    pay.project_id == p.id
                        && !matches!(pay.status_code.as_deref(), Some("FAILED") | Some("REFUNDED"))
                        && date_in_range(pay.pay_date.as_deref(), r)
                })
                .filter_map(|pay| pay.amount)
                .collect();
            let p_paid = round2(cms_calc::calc_sum_rounded(&p_paid_vals, 2));

            let p_inv_vals: Vec<f64> = invoices
                .iter()
                .filter(|inv| {
                    inv.project_id == p.id
                        && !matches!(inv.status_code.as_deref(), Some("CANCELLED") | Some("RED"))
                        && date_in_range(inv.invoice_date.as_deref(), r)
                })
                .filter_map(|inv| inv.amount_with_tax)
                .collect();
            let p_inv = round2(cms_calc::calc_sum_rounded(&p_inv_vals, 2));

            let p_daily = daily_rows
                .iter()
                .filter(|d| {
                    d.project_id == p.id
                        && d.confirm_status_code
                            .as_deref()
                            .map(|s| s == "CONFIRMED")
                            .unwrap_or(true)
                        && date_in_range(d.entry_date.as_deref(), r)
                })
                .count();
            let p_tasks = task_rows
                .iter()
                .filter(|t| t.project_id == p.id && date_in_range(t.created_at.as_deref(), r))
                .count();
            let p_cost_savings = round2(
                profit_losses
                    .iter()
                    .filter(|pl| pl.project_id == p.id && month_in_range(Some(&pl.period), r))
                    .filter_map(|pl| pl.six_savings_amount)
                    .sum::<f64>(),
            );
            let p_finance_cost = round2(
                factoring_costs
                    .iter()
                    .filter(|f| {
                        project_of_contract.get(f.contract_id.as_str()).copied() == Some(p.id.as_str())
                            && (if f.financing_date.is_some() {
                                date_in_range(f.financing_date.as_deref(), r)
                            } else {
                                month_in_range(f.settlement_month.as_deref(), r)
                            })
                    })
                    .filter_map(|f| f.total_cost)
                    .sum::<f64>(),
            );
            let p_overdue = round2(
                overdue_payables
                    .iter()
                    .filter(|o| {
                        project_of_contract.get(o.contract_id.as_str()).copied() == Some(p.id.as_str())
                            && month_in_range(Some(&o.settlement_month), r)
                    })
                    .filter_map(|o| o.overdue_interest)
                    .sum::<f64>(),
            );
            let p_asset_in = round2(
                asset_ledgers
                    .iter()
                    .filter(|a| {
                        a.project_id == p.id
                            && matches!(a.source_code.as_deref(), Some("PURCHASE") | Some("TRANSFER_IN") | Some("IN"))
                            && date_in_range(a.date.as_deref(), r)
                    })
                    .filter_map(|a| a.total_amount)
                    .sum::<f64>(),
            );

            let p_unpaid = round2(p_settled - p_paid);
            let p_uninvoiced = round2(p_settled - p_inv);

            tot.contract_count += p_contract_chains;
            tot.signed_yuan = round2(tot.signed_yuan + p_signed);
            tot.settled_yuan = round2(tot.settled_yuan + p_settled);
            tot.paid_yuan = round2(tot.paid_yuan + p_paid);
            tot.invoiced_yuan = round2(tot.invoiced_yuan + p_inv);
            tot.unpaid_yuan = round2(tot.unpaid_yuan + p_unpaid);
            tot.uninvoiced_yuan = round2(tot.uninvoiced_yuan + p_uninvoiced);
            tot.overdue_yuan = round2(tot.overdue_yuan + p_overdue);
            tot.cost_savings_yuan = round2(tot.cost_savings_yuan + p_cost_savings);
            tot.asset_in_yuan = round2(tot.asset_in_yuan + p_asset_in);
            tot.finance_cost_yuan = round2(tot.finance_cost_yuan + p_finance_cost);
            tot.daily_reports += p_daily;
            tot.procurement_tasks += p_tasks;

            by_proj.push(json!({
                "projectId": p.id,
                "code": p.code,
                "name": p.name,
                "contractCount": p_contract_chains,
                "signedYuan": p_signed,
                "settledYuan": p_settled,
                "paidYuan": p_paid,
                "invoicedYuan": p_inv,
                "unpaidYuan": p_unpaid,
                "uninvoicedYuan": p_uninvoiced,
                "overdueYuan": p_overdue,
                "costSavingsYuan": p_cost_savings,
                "assetInYuan": p_asset_in,
                "financeCostYuan": p_finance_cost,
                "dailyReports": p_daily,
                "procurementTasks": p_tasks,
            }));
        }
        (tot, by_proj)
    };

    let (totals, by_project) = compute_window(range);
    let cmp_mode = plan["intent"]["compare"].as_str().unwrap_or("none");
    let compare_res = cmp_range.and_then(|cr| {
        if cmp_mode == "none" {
            return None;
        }
        let (ct, _) = compute_window(cr);
        if ct.contract_count > 0 || ct.settled_yuan != 0.0 || ct.paid_yuan != 0.0 || ct.invoiced_yuan != 0.0 {
            Some((cr, ct))
        } else {
            None
        }
    });

    let selected_ds: Vec<String> = plan["intent"]["datasets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let proj_map: HashMap<&str, &ScopedProjectRow> =
        projects.iter().map(|p| (p.id.as_str(), p)).collect();
    let con_code_map: HashMap<&str, String> = contracts
        .iter()
        .map(|c| (c.id.as_str(), c.code.clone().unwrap_or_else(|| c.name.clone())))
        .collect();

    let mut datasets_json = Vec::new();
    let mut warnings: Vec<String> = plan["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let mut data_gaps = Vec::new();

    for key in &selected_ds {
        let Some(def) = dataset_by_key(key) else { continue };
        let mut rows: Vec<Value> = Vec::new();
        match key.as_str() {
            "project.base" => {
                for p in projects {
                    rows.push(json!({
                        "项目": format!("{} {}", p.code, p.name),
                        "简称": p.name_abbr.clone().unwrap_or_default(),
                        "项目经理": p.project_manager.clone().unwrap_or_default(),
                        "开始日期": p.start_date.clone().unwrap_or_default(),
                        "结束日期": p.end_date.clone().unwrap_or_default(),
                    }));
                }
            }
            "contract.summary" => {
                for bp in &by_project {
                    let pid = bp["projectId"].as_str().unwrap_or("");
                    let pname = format!("{} {}", bp["code"].as_str().unwrap_or(""), bp["name"].as_str().unwrap_or(""));
                    let period_rows: Vec<_> = contracts
                        .iter()
                        .filter(|c| {
                            c.project_id == pid
                                && is_signed(c.status.as_deref())
                                && date_in_range(c.sign_date.as_deref().or(c.signed_date.as_deref()), range)
                        })
                        .collect();
                    let chain_total = match chain_sum_by_proj.get(pid) {
                        Some((sum, false)) => json!(sum),
                        _ => Value::Null,
                    };
                    let executing_count = contracts
                        .iter()
                        .filter(|c| c.project_id == pid && c.exec_status.as_deref() == Some("EXECUTING"))
                        .count();
                    rows.push(json!({
                        "项目": pname,
                        "本期新签合同": period_rows.len(),
                        "本期新签金额": bp["signedYuan"],
                        "链金额合计": chain_total,
                        "执行中合同": executing_count,
                    }));
                }
            }
            "contract.detail" => {
                for c in &contracts {
                    if !is_signed(c.status.as_deref())
                        || !date_in_range(c.sign_date.as_deref().or(c.signed_date.as_deref()), range)
                    {
                        continue;
                    }
                    let pname = proj_map
                        .get(c.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let sname = c
                        .supplier_id
                        .as_deref()
                        .and_then(|sid| sup_names.get(sid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": c.code.clone().unwrap_or_default(),
                        "合同名称": c.name,
                        "供应商": sname,
                        "签约日期": c.sign_date.clone().or_else(|| c.signed_date.clone()).unwrap_or_default(),
                        "链当前金额": chain_amount_of(&c.id).map(|v| json!(v)).unwrap_or(Value::Null),
                        "执行状态": c.exec_status.clone().unwrap_or_default(),
                    }));
                }
            }
            "settlement.summary" => {
                for bp in &by_project {
                    let pid = bp["projectId"].as_str().unwrap_or("");
                    let cnt = settlements
                        .iter()
                        .filter(|s| {
                            s.project_id == pid
                                && s.status_code.as_deref() != Some("DRAFT")
                                && date_in_range(s.settle_date.as_deref(), range)
                        })
                        .count();
                    rows.push(json!({
                        "项目": format!("{} {}", bp["code"].as_str().unwrap_or(""), bp["name"].as_str().unwrap_or("")),
                        "结算单数": cnt,
                        "结算金额": bp["settledYuan"],
                    }));
                }
            }
            "settlement.detail" => {
                for s in &settlements {
                    if s.status_code.as_deref() == Some("DRAFT")
                        || !date_in_range(s.settle_date.as_deref(), range)
                    {
                        continue;
                    }
                    let pname = proj_map
                        .get(s.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = s
                        .contract_id
                        .as_deref()
                        .and_then(|cid| con_code_map.get(cid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "单据编号": s.code.clone().unwrap_or_else(|| s.id.clone()),
                        "结算日期": s.settle_date.clone().unwrap_or_default(),
                        "结算金额": s.actual_amount.or(s.amount).unwrap_or(0.0),
                        "状态": s.status_code.clone().unwrap_or_default(),
                    }));
                }
            }
            "payment.records" => {
                for pay in &payments {
                    if matches!(pay.status_code.as_deref(), Some("FAILED") | Some("REFUNDED"))
                        || !date_in_range(pay.pay_date.as_deref(), range)
                    {
                        continue;
                    }
                    let pname = proj_map
                        .get(pay.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = pay
                        .contract_id
                        .as_deref()
                        .and_then(|cid| con_code_map.get(cid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "付款日": pay.pay_date.clone().unwrap_or_default(),
                        "付款月份": pay.pay_month.clone().unwrap_or_default(),
                        "金额": pay.amount.unwrap_or(0.0),
                        "状态": pay.status_code.clone().unwrap_or_default(),
                    }));
                }
            }
            "invoice.records" => {
                for inv in &invoices {
                    if matches!(inv.status_code.as_deref(), Some("CANCELLED") | Some("RED"))
                        || !date_in_range(inv.invoice_date.as_deref(), range)
                    {
                        continue;
                    }
                    let pname = proj_map
                        .get(inv.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = inv
                        .contract_id
                        .as_deref()
                        .and_then(|cid| con_code_map.get(cid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "开票日期": inv.invoice_date.clone().unwrap_or_default(),
                        "含税金额": inv.amount_with_tax.unwrap_or(0.0),
                        "状态": inv.status_code.clone().unwrap_or_default(),
                    }));
                }
            }
            "supplier.concentration" => {
                let mut by_sup: HashMap<String, (usize, f64)> = HashMap::new();
                let mut total_signed = 0.0;
                for c in &contracts {
                    if c.parent_contract_id.is_some() || !is_signed(c.status.as_deref()) {
                        continue;
                    }
                    if let Some(amt) = chain_amount_of(&c.id) {
                        let sname = c
                            .supplier_id
                            .as_deref()
                            .and_then(|sid| sup_names.get(sid))
                            .cloned()
                            .unwrap_or_else(|| "（未填供应商）".into());
                        let entry = by_sup.entry(sname).or_insert((0, 0.0));
                        entry.0 += 1;
                        entry.1 = round2(entry.1 + amt);
                        total_signed = round2(total_signed + amt);
                    }
                }
                let mut list: Vec<(String, usize, f64)> = by_sup
                    .into_iter()
                    .map(|(sname, (cnt, amt))| (sname, cnt, amt))
                    .collect();
                list.sort_by(|a, b| {
                    b.2.partial_cmp(&a.2)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.0.cmp(&b.0))
                });
                for (sname, cnt, amt) in list {
                    let pct = if total_signed > 0.0 {
                        json!(round2((amt / total_signed) * 100.0))
                    } else {
                        Value::Null
                    };
                    rows.push(json!({
                        "供应商": sname,
                        "合同链数": cnt,
                        "签约额": amt,
                        "占比(%)": pct,
                    }));
                }
            }
            "settlement.ledger" => {
                let ledgers = store
                    .load_settlement_ledgers_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for l in ledgers {
                    if !month_in_range(l.settle_month.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(l.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = l
                        .contract_id
                        .as_deref()
                        .and_then(|cid| con_code_map.get(cid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "结算月份": l.settle_month.unwrap_or_default(),
                        "本月结算额": l.month_settle_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "本月开票额": l.month_invoice_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "保理贴息": l.factoring_discount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "逾期利息": l.overdue_interest.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                    }));
                }
            }
            "contract.fulfillment" => {
                let cm_rows = store
                    .load_contract_materials_for_contracts(&contract_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                let mut ordered_by_proj: HashMap<String, (f64, bool)> = HashMap::new();
                for cm in cm_rows {
                    let Some(&pid) = project_of_contract.get(cm.contract_id.as_str()) else { continue };
                    let e = ordered_by_proj.entry(pid.to_string()).or_insert((0.0, false));
                    match cm.qty {
                        Some(q) => e.0 += q,
                        None => e.1 = true,
                    }
                }
                for p in projects {
                    let current_amount = match chain_sum_by_proj.get(&p.id) {
                        Some((sum, false)) => Some(*sum),
                        _ => None,
                    };
                    let recv_qty = cms_calc::calc_round4(Some(
                        daily_rows
                            .iter()
                            .filter(|d| {
                                d.project_id == p.id
                                    && d.confirm_status_code
                                        .as_deref()
                                        .map(|s| s == "CONFIRMED")
                                        .unwrap_or(true)
                            })
                            .filter_map(|d| d.settle_qty)
                            .sum::<f64>(),
                    ));
                    let settled_all = round2(
                        settlements
                            .iter()
                            .filter(|s| s.project_id == p.id && s.status_code.as_deref() != Some("DRAFT"))
                            .filter_map(|s| s.actual_amount.or(s.amount))
                            .sum::<f64>(),
                    );
                    let paid_all = round2(
                        payments
                            .iter()
                            .filter(|pay| {
                                pay.project_id == p.id
                                    && !matches!(pay.status_code.as_deref(), Some("FAILED") | Some("REFUNDED"))
                            })
                            .filter_map(|pay| pay.amount)
                            .sum::<f64>(),
                    );
                    let inv_all = round2(
                        invoices
                            .iter()
                            .filter(|inv| {
                                inv.project_id == p.id
                                    && !matches!(inv.status_code.as_deref(), Some("CANCELLED") | Some("RED"))
                            })
                            .filter_map(|inv| inv.amount_with_tax)
                            .sum::<f64>(),
                    );
                    let recv_pct = match ordered_by_proj.get(&p.id) {
                        Some((oq, false)) if *oq > 0.0 => json!(round2((recv_qty / *oq) * 100.0)),
                        _ => Value::Null,
                    };
                    let settle_pct = match current_amount {
                        Some(ca) if ca > 0.0 => json!(round2((settled_all / ca) * 100.0)),
                        _ => Value::Null,
                    };
                    let paid_pct = if settled_all > 0.0 {
                        json!(round2((paid_all / settled_all) * 100.0))
                    } else {
                        Value::Null
                    };
                    let inv_pct = if settled_all > 0.0 {
                        json!(round2((inv_all / settled_all) * 100.0))
                    } else {
                        Value::Null
                    };
                    rows.push(json!({
                        "项目": format!("{} {}", p.code, p.name),
                        "合同当前金额": current_amount.map(|v| json!(v)).unwrap_or(Value::Null),
                        "已收数量": recv_qty,
                        "已结算": settled_all,
                        "已付款": paid_all,
                        "已开票": inv_all,
                        "已收比例(%)": recv_pct,
                        "已结比例(%)": settle_pct,
                        "已付占比(%)": paid_pct,
                        "开票比例(%)": inv_pct,
                    }));
                }
            }
            "cost.profit_loss" => {
                for pl in &profit_losses {
                    if !month_in_range(Some(&pl.period), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(pl.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "结算期": pl.period,
                        "六项降本创效": pl.six_savings_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "劳务计价累计扣款": pl.total_deduct_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "明细行数": pl.detail_count,
                    }));
                }
            }
            "cost.labor_receiving" => {
                let summaries = store
                    .load_labor_receiving_summaries_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for s in summaries {
                    if !month_in_range(Some(&s.period), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(s.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "分包商": s.subcontractor_name,
                        "结算期": s.period,
                        "物资名称": s.material_name,
                        "规格型号": s.spec,
                        "单位": s.unit.unwrap_or_default(),
                        "平均单价": s.unit_price.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "退库数量": s.return_qty.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "本期盘点": s.stock_take_qty.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "设计量开累": s.design_qty_cum.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "损耗率(%)": s.loss_rate.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                    }));
                }
            }
            "procurement.task" => {
                for t in &task_rows {
                    if !date_in_range(t.created_at.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(t.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "采购编号": t.task_no,
                        "类型": t.task_type,
                        "状态": t.status,
                    }));
                }
            }
            "procurement.result" => {
                let bidders = store
                    .load_procurement_bidders_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                let tno_map: HashMap<&str, &str> = task_rows
                    .iter()
                    .map(|t| (t.id.as_str(), t.task_no.as_str()))
                    .collect();
                for b in bidders {
                    if !date_in_range(b.created_at.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(b.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let tno = tno_map.get(b.task_id.as_str()).copied().unwrap_or("");
                    rows.push(json!({
                        "项目": pname,
                        "采购编号": tno,
                        "投标单位": b.bidder_name,
                        "状态": b.status,
                        "最终确认价": b.final_pre_tax_total.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                    }));
                }
            }
            "daily.report" => {
                for p in projects {
                    let matching: Vec<_> = daily_rows
                        .iter()
                        .filter(|d| {
                            d.project_id == p.id
                                && d.confirm_status_code
                                    .as_deref()
                                    .map(|s| s == "CONFIRMED")
                                    .unwrap_or(true)
                                && date_in_range(d.entry_date.as_deref(), range)
                        })
                        .collect();
                    if matching.is_empty() {
                        continue;
                    }
                    let qty_sum = cms_calc::calc_round4(Some(
                        matching.iter().filter_map(|d| d.settle_qty).sum::<f64>(),
                    ));
                    let amt_sum = round2(
                        matching.iter().filter_map(|d| d.amount_after_tax).sum::<f64>(),
                    );
                    rows.push(json!({
                        "项目": format!("{} {}", p.code, p.name),
                        "日报条数": matching.len(),
                        "结算量合计": qty_sum,
                        "含税金额合计": amt_sum,
                    }));
                }
            }
            "receipt.order" => {
                let receipts = store
                    .load_receipt_orders_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for r in receipts {
                    if !date_in_range(r.order_date.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(r.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "收领单号": r.order_no,
                        "日期": r.order_date.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                        "供应单位": r.supplier_name.unwrap_or_default(),
                        "状态": r.status,
                        "明细数": r.detail_count,
                    }));
                }
            }
            "finance.cost" => {
                for f in &factoring_costs {
                    let in_win = if f.financing_date.is_some() {
                        date_in_range(f.financing_date.as_deref(), range)
                    } else {
                        month_in_range(f.settlement_month.as_deref(), range)
                    };
                    if !in_win {
                        continue;
                    }
                    let pname = project_of_contract
                        .get(f.contract_id.as_str())
                        .and_then(|pid| proj_map.get(pid))
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = con_code_map
                        .get(f.contract_id.as_str())
                        .cloned()
                        .unwrap_or_default();
                    let period_s = f
                        .financing_date
                        .as_deref()
                        .map(|s| s.chars().take(10).collect::<String>())
                        .or_else(|| f.settlement_month.clone())
                        .unwrap_or_default();
                    rows.push(json!({
                        "类型": "保理费用",
                        "项目": pname,
                        "合同编号": ccode,
                        "期间": period_s,
                        "金额": f.total_cost.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                    }));
                }
                for o in &overdue_payables {
                    if !month_in_range(Some(&o.settlement_month), range) {
                        continue;
                    }
                    let pname = project_of_contract
                        .get(o.contract_id.as_str())
                        .and_then(|pid| proj_map.get(pid))
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = con_code_map
                        .get(o.contract_id.as_str())
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "类型": "逾期利息",
                        "项目": pname,
                        "合同编号": ccode,
                        "期间": o.settlement_month,
                        "金额": o.overdue_interest.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                    }));
                }
            }
            "asset.flow" => {
                for p in projects {
                    let mut in_qty = 0.0;
                    let mut in_amt = 0.0;
                    let mut out_qty = 0.0;
                    let mut out_amt = 0.0;
                    let mut fee_amt = 0.0;
                    let mut unknown_qty = 0.0;
                    for a in asset_ledgers
                        .iter()
                        .filter(|a| a.project_id == p.id && date_in_range(a.date.as_deref(), range))
                    {
                        let q = a.qty.unwrap_or(0.0);
                        let amt = a.total_amount.unwrap_or(0.0);
                        match a.source_code.as_deref() {
                            Some("PURCHASE") | Some("TRANSFER_IN") | Some("IN") => {
                                in_qty += q;
                                in_amt += amt;
                            }
                            Some("OUT") | Some("TRANSFER_OUT") | Some("DISPOSE_SELL") | Some("DISPOSE_RENT") => {
                                out_qty += q;
                                out_amt += amt;
                            }
                            Some("FEE") | Some("TRANSFER_FEE") | Some("MAINTENANCE_FEE") => {
                                fee_amt += amt;
                            }
                            _ => {
                                unknown_qty += q;
                            }
                        }
                    }
                    rows.push(json!({
                        "项目": format!("{} {}", p.code, p.name),
                        "进场数量": cms_calc::calc_round4(Some(in_qty)),
                        "进场金额": round2(in_amt),
                        "出场数量": cms_calc::calc_round4(Some(out_qty)),
                        "出场金额": round2(out_amt),
                        "费用金额": round2(fee_amt),
                        "未知来源": cms_calc::calc_round4(Some(unknown_qty)),
                    }));
                }
            }
            "repayment.agreement" => {
                let reps = store
                    .load_repayment_agreements_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for r in reps {
                    if !date_in_range(r.sign_date.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(r.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let sname = r
                        .supplier_id
                        .as_deref()
                        .and_then(|sid| sup_names.get(sid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "协议编号": r.code,
                        "供应单位": sname,
                        "供应材料": r.material.unwrap_or_default(),
                        "签订日期": r.sign_date.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                        "结算金额": r.settle_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "约定欠款": r.agreed_debt_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "签约前已付": r.paid_before_sign.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "签约后已付": r.paid_after_sign.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "逾期未付": r.overdue_unpaid.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                    }));
                }
            }
            "final_settlement.summary" => {
                let fss = store
                    .load_final_settlements_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for fs in fss {
                    let pname = proj_map
                        .get(fs.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = fs
                        .contract_id
                        .as_deref()
                        .and_then(|cid| con_code_map.get(cid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "单据编号": fs.code.unwrap_or_default(),
                        "状态": fs.status_code.unwrap_or_default(),
                        "结算金额": fs.total_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "结算时间": fs.settled_at.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                    }));
                }
            }
            "payment_procedure.records" => {
                let pps = store
                    .load_payment_procedures_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for pp in pps {
                    if !date_in_range(pp.created_at.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(pp.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = pp
                        .contract_id
                        .as_deref()
                        .and_then(|cid| con_code_map.get(cid))
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "单据编号": pp.code.unwrap_or_default(),
                        "合同编号": ccode,
                        "开累结算": pp.settle_cum_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "开累付款": pp.paid_cum_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "未付款": pp.unpaid_amount.map(|v| json!(round2(v))).unwrap_or(Value::Null),
                        "付款时间": pp.pay_date.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                        "状态": pp.status_code.unwrap_or_default(),
                    }));
                }
            }
            "contract.change_log" => {
                let logs = store
                    .load_contract_change_logs_for_contracts(&contract_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for l in logs {
                    if !date_in_range(l.created_at.as_deref(), range) {
                        continue;
                    }
                    let pname = project_of_contract
                        .get(l.contract_id.as_str())
                        .and_then(|pid| proj_map.get(pid))
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = con_code_map
                        .get(l.contract_id.as_str())
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "变更字段": l.field_label.unwrap_or(l.field),
                        "变更前": l.before_value.unwrap_or_default(),
                        "变更后": l.after_value.unwrap_or_default(),
                        "操作人": l.operator.unwrap_or_default(),
                        "时间": l.created_at.as_deref().map(|s| s.chars().take(10).collect::<String>()).unwrap_or_default(),
                    }));
                }
            }
            "material.base" => {
                let mbs = store
                    .load_material_bases_all()
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for m in mbs {
                    rows.push(json!({
                        "物资名称": m.name,
                        "规格型号": m.spec,
                        "一级分类": m.category_level1.unwrap_or_default(),
                        "二级分类": m.category_level2.unwrap_or_default(),
                        "单位": m.unit.unwrap_or_default(),
                        "是否资产": if m.is_asset { "是" } else { "否" },
                        "状态": if m.status == 1 { "启用" } else { "停用" },
                    }));
                }
            }
            "material.contract" => {
                let cms = store
                    .load_contract_materials_for_contracts(&contract_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for cm in cms {
                    let pname = project_of_contract
                        .get(cm.contract_id.as_str())
                        .and_then(|pid| proj_map.get(pid))
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    let ccode = con_code_map
                        .get(cm.contract_id.as_str())
                        .cloned()
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "合同编号": ccode,
                        "物资名称": cm.material_name,
                        "规格型号": cm.spec,
                        "数量": cm.qty.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "税前单价": cm.price_before_tax.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "含税单价": cm.price_with_tax.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "含税合价": cm.total_with_tax.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "收入单价": cm.income_price.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                        "标准成本价": cm.std_price.map(|v| json!(cms_calc::calc_round4(Some(v)))).unwrap_or(Value::Null),
                    }));
                }
            }
            "labor.auth" => {
                let auths = store
                    .load_labor_auths_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for a in auths {
                    let pname = proj_map
                        .get(a.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "分包商": a.subcontractor_name,
                        "法人代表": a.legal_person.unwrap_or_default(),
                        "授权材料员": a.authorized_person.unwrap_or_default(),
                        "授权起": a.auth_start_date.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                        "授权止": a.auth_end_date.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                        "状态": a.status.unwrap_or_default(),
                    }));
                }
            }
            "labor.receiving_doc" => {
                let docs = store
                    .load_labor_receiving_docs_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for d in docs {
                    if !month_in_range(Some(&d.period), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(d.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "单据编号": d.doc_no,
                        "分包商": d.subcontractor_name,
                        "结算期": d.period,
                        "状态": d.status.unwrap_or_default(),
                        "明细数": d.detail_count,
                    }));
                }
            }
            "procurement.documents" => {
                let docs = store
                    .load_procurement_documents_for_projects(&project_ids)
                    .await
                    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
                for d in docs {
                    if !date_in_range(d.date.as_deref(), range) {
                        continue;
                    }
                    let pname = proj_map
                        .get(d.project_id.as_str())
                        .map(|p| format!("{} {}", p.code, p.name))
                        .unwrap_or_default();
                    rows.push(json!({
                        "项目": pname,
                        "采购编号": d.task_no,
                        "文件类型": d.doc_type,
                        "日期": d.date.as_deref().map(|s| s.chars().take(10).collect::<String>()),
                        "说明": d.note,
                    }));
                }
            }
            _ => {}
        }

        let empty = rows.is_empty();
        if empty {
            let msg = format!("数据集「{}」在所选范围没有数据", def.label);
            warnings.push(msg.clone());
            data_gaps.push(msg);
        }
        let summary = format!("{}：共 {} 条记录", def.label, rows.len());
        datasets_json.push(json!({
            "key": def.key,
            "label": def.label,
            "section": def.report_section,
            "columns": def.columns,
            "rows": rows,
            "totalRows": rows.len(),
            "truncated": false,
            "summary": summary,
            "empty": empty,
        }));
    }

    let mut risks = Vec::new();
    if totals.settled_yuan > 0.0 && totals.paid_yuan > totals.settled_yuan {
        risks.push(json!({
            "code": "OVERPAID",
            "level": "RED",
            "text": format!("付款超过结算 {:.2} 元（付款 {:.2} > 结算 {:.2}）", totals.paid_yuan - totals.settled_yuan, totals.paid_yuan, totals.settled_yuan),
        }));
    }
    if totals.daily_reports == 0 {
        risks.push(json!({
            "code": "NO_DAILY",
            "level": "INFO",
            "text": "所选期间没有总日报记录，履约进度缺少数据支撑",
        }));
    }

    let scope_mode = plan["intent"]["scope"]["mode"].as_str().unwrap_or("current");
    let scope_label = match scope_mode {
        "all" => format!("全部项目（{} 个）", projects.len()),
        "selected" => format!("已选 {} 个项目", projects.len()),
        _ => projects
            .first()
            .map(|p| format!("{} {}", p.code, p.name))
            .unwrap_or_else(|| "当前项目".into()),
    };
    let period_label = range_label(range);

    let cmp_period_json = compare_res.as_ref().map(|(cr, _)| {
        json!({
            "from": cr.from.map(|d| d.format("%Y-%m-%d").to_string()),
            "to": cr.to.format("%Y-%m-%d").to_string(),
            "label": range_label(cr),
            "mode": cmp_mode,
        })
    });
    let cmp_totals_json = compare_res.as_ref().map(|(_, ct)| ct.to_json());

    let facts = json!({
        "version": 1,
        "generatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "asOf": Local::now().date_naive().format("%Y-%m-%d").to_string(),
        "scope": {
            "mode": scope_mode,
            "label": scope_label,
            "projects": plan["projects"],
            "projectCount": projects.len(),
        },
        "period": {
            "from": range.from.map(|d| d.format("%Y-%m-%d").to_string()),
            "to": range.to.format("%Y-%m-%d").to_string(),
            "label": period_label,
            "preset": plan["intent"]["period"]["preset"],
        },
        "compareMode": if compare_res.is_some() { cmp_mode } else { "none" },
        "comparePeriod": cmp_period_json,
        "totals": totals.to_json(),
        "compareTotals": cmp_totals_json,
        "byProject": by_project,
        "datasets": datasets_json,
        "dataGaps": data_gaps,
        "risks": risks,
        "warnings": warnings,
    });

    Ok((facts, scope_label, period_label))
}

// ---------- 数字提取与对账（stripNonData + scanNumbers + auditNumbers） ----------

pub fn strip_non_data(input: &str) -> String {
    let mut s = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
        let prev_alnum = i > 0 && chars[i - 1].is_ascii_alphanumeric();
        // 1. YYYY-MM-DD / YYYY/MM/DD / YYYY.MM.DD (requires two separators and 4-digit year not mid-number)
        if !prev_digit
            && i + 7 < n
            && chars[i].is_ascii_digit()
            && chars[i + 1].is_ascii_digit()
            && chars[i + 2].is_ascii_digit()
            && chars[i + 3].is_ascii_digit()
            && matches!(chars[i + 4], '-' | '/' | '.')
        {
            let mut j = i + 5;
            let m_start = j;
            while j < n && chars[j].is_ascii_digit() && j - m_start < 2 {
                j += 1;
            }
            let m_len = j - m_start;
            if (1..=2).contains(&m_len) && j < n && matches!(chars[j], '-' | '/' | '.') {
                j += 1;
                let d_start = j;
                while j < n && chars[j].is_ascii_digit() && j - d_start < 2 {
                    j += 1;
                }
                let d_len = j - d_start;
                let next_digit = j < n && chars[j].is_ascii_digit();
                if (1..=2).contains(&d_len) && !next_digit {
                    s.push(' ');
                    i = j;
                    continue;
                }
            }
        }
        // 2. 中文日期 2026年10月23日
        if !prev_digit
            && i + 4 < n
            && chars[i].is_ascii_digit()
            && chars[i + 1].is_ascii_digit()
            && chars[i + 2].is_ascii_digit()
            && chars[i + 3].is_ascii_digit()
        {
            let mut j = i + 4;
            while j < n && chars[j].is_whitespace() {
                j += 1;
            }
            if j < n && chars[j] == '年' {
                j += 1;
                while j < n && (chars[j].is_ascii_digit() || chars[j].is_whitespace() || matches!(chars[j], '月' | '日' | '号')) {
                    j += 1;
                }
                s.push(' ');
                i = j;
                continue;
            }
        }
        // 3. 单据编号 XM-2026-003
        if !prev_alnum && chars[i].is_ascii_alphabetic() {
            let mut j = i;
            while j < n && chars[j].is_ascii_alphabetic() && j - i < 12 {
                j += 1;
            }
            if j < n && chars[j] == '-' && j + 1 < n && chars[j + 1].is_ascii_digit() {
                while j < n && (chars[j] == '-' || chars[j].is_ascii_digit()) {
                    j += 1;
                }
                s.push(' ');
                i = j;
                continue;
            }
        }
        // 4. 纯数字年份编号 2026-018
        if !prev_alnum
            && i + 6 <= n
            && ((chars[i] == '1' && chars[i + 1] == '9') || (chars[i] == '2' && chars[i + 1] == '0'))
            && chars[i + 2].is_ascii_digit()
            && chars[i + 3].is_ascii_digit()
            && chars[i + 4] == '-'
            && chars[i + 5].is_ascii_digit()
        {
            let mut j = i + 5;
            while j < n && chars[j].is_ascii_digit() && j - (i + 5) < 4 {
                j += 1;
            }
            let next_alnum = j < n && chars[j].is_ascii_alphanumeric();
            if !next_alnum {
                s.push(' ');
                i = j;
                continue;
            }
        }
        s.push(chars[i]);
        i += 1;
    }

    // 4. 去掉有序列表序号 (`1. ` / `2) `)
    let lines: Vec<String> = s
        .lines()
        .map(|line| {
            let trimmed_start = line.trim_start_matches([' ', '\t']);
            let digits = trimmed_start
                .bytes()
                .take_while(|b| b.is_ascii_digit())
                .count();
            if digits > 0 {
                let after = &trimmed_start[digits..];
                if after.starts_with(". ") || after.starts_with(") ") || after.starts_with(".\t") || after.starts_with(")\t") {
                    return format!(" {}", &after[2..]);
                }
            }
            line.to_string()
        })
        .collect();
    lines.join("\n")
}

#[derive(Debug, Clone)]
pub struct ScannedNumber {
    pub value: f64,
    pub is_pct: bool,
    pub token: String,
}

pub fn scan_numbers(text: &str) -> Vec<ScannedNumber> {
    let cleaned = strip_non_data(text);
    let chars: Vec<char> = cleaned.chars().collect();
    let n = chars.len();
    let mut out = Vec::new();
    let mut i = 0;

    while i < n {
        let prev_alnum = i > 0 && (chars[i - 1].is_ascii_alphanumeric());
        let is_neg = chars[i] == '-' && i + 1 < n && chars[i + 1].is_ascii_digit();
        if !prev_alnum && (chars[i].is_ascii_digit() || is_neg) {
            let start = i;
            if is_neg {
                i += 1;
            }
            while i < n && (chars[i].is_ascii_digit() || chars[i] == ',') {
                i += 1;
            }
            if i < n && chars[i] == '.' && i + 1 < n && chars[i + 1].is_ascii_digit() {
                i += 1;
                while i < n && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let raw_num: String = chars[start..i].iter().collect();
            let mut j = i;
            while j < n && chars[j].is_whitespace() {
                j += 1;
            }
            let has_wan = j < n && chars[j] == '万';
            if has_wan {
                j += 1;
            }
            // 检查非数据单位尾巴
            let mut k = j;
            while k < n && chars[k].is_whitespace() {
                k += 1;
            }
            let tail_char = chars.get(k).copied();
            if matches!(
                tail_char,
                Some('年' | '月' | '日' | '号' | '期' | '章' | '节' | '页')
            ) {
                i = j;
                continue;
            }
            let is_pct = matches!(tail_char, Some('%' | '％'));
            let num_clean = raw_num.replace(',', "");
            if let Ok(mut val) = num_clean.parse::<f64>() {
                if val.is_finite() {
                    if has_wan {
                        val *= 10_000.0;
                    }
                    let token = if has_wan {
                        format!("{}万", raw_num)
                    } else {
                        raw_num
                    };
                    out.push(ScannedNumber {
                        value: val,
                        is_pct,
                        token,
                    });
                }
            }
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

pub fn numbers_in_text(text: Option<&str>) -> Vec<f64> {
    match text {
        Some(t) if !t.is_empty() => scan_numbers(t).into_iter().map(|s| s.value).collect(),
        _ => Vec::new(),
    }
}

pub fn audit_numbers(text: &str, allowed: &[f64], pct_allowed: &[f64]) -> Vec<String> {
    let mut unknown = Vec::new();
    for t in scan_numbers(text) {
        let hit = allowed.iter().any(|&a| (a - t.value).abs() < 0.011)
            || (t.is_pct
                && (allowed.iter().any(|&a| (a.round() - t.value).abs() < 0.51)
                    || pct_allowed.iter().any(|&a| (a - t.value).abs() < 0.011 || (a.round() - t.value).abs() < 0.51)));
        if !hit && !unknown.contains(&t.token) {
            unknown.push(t.token);
            if unknown.len() >= 20 {
                break;
            }
        }
    }
    unknown
}

pub fn analytics_fact_numbers(facts: &Value) -> Vec<f64> {
    let mut out = Vec::new();
    fn collect_nums(v: &Value, out: &mut Vec<f64>) {
        match v {
            Value::Number(n) => {
                if let Some(f) = n.as_f64().filter(|x| x.is_finite()) {
                    out.push(f);
                    if f < 0.0 {
                        out.push(f.abs());
                    }
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    collect_nums(item, out);
                }
            }
            Value::Object(map) => {
                for val in map.values() {
                    collect_nums(val, out);
                }
            }
            _ => {}
        }
    }
    collect_nums(&facts["totals"], &mut out);
    collect_nums(&facts["compareTotals"], &mut out);
    collect_nums(&facts["byProject"], &mut out);
    if let Some(datasets) = facts["datasets"].as_array() {
        for ds in datasets {
            collect_nums(&ds["totalRows"], &mut out);
            collect_nums(&ds["rows"], &mut out);
        }
    }
    if let Some(risks) = facts["risks"].as_array() {
        for r in risks {
            if let Some(t) = r["text"].as_str() {
                out.extend(numbers_in_text(Some(t)));
            }
        }
    }
    out
}

pub fn analytics_facts_to_markdown(
    facts: &Value,
    narratives: Option<&HashMap<String, String>>,
    advice: &[String],
) -> String {
    let mut lines = Vec::new();
    let scope_label = facts["scope"]["label"].as_str().unwrap_or("当前项目");
    let period_label = facts["period"]["label"].as_str().unwrap_or("");
    lines.push(format!("# {} · {}", scope_label, period_label));
    lines.push(String::new());
    lines.push("> 口径：按业务发生日归期（合同签订日 / 结算日 / 付款日 / 开票日 / 进场日）；合同金额按合同链（主合同 + Σ 补充协议增量）；发票排除作废与红冲；未填金额视为未知，不按 0 参与比例。".into());
    lines.push(String::new());
    lines.push("## 一、经营总览".into());
    lines.push(String::new());
    lines.push("| 指标 | 本期 |".into());
    lines.push("| --- | --- |".into());
    let labels = [
        ("projectCount", "项目数", false),
        ("contractCount", "新签合同数", false),
        ("signedYuan", "新签合同金额", true),
        ("settledYuan", "结算金额", true),
        ("paidYuan", "付款金额", true),
        ("invoicedYuan", "开票金额", true),
        ("unpaidYuan", "应付未付", true),
        ("uninvoicedYuan", "已结未开票", true),
        ("dailyReports", "日报条数", false),
    ];
    for (k, lbl, is_money) in labels {
        let v = facts["totals"][k].as_f64().unwrap_or(0.0);
        let vs = if is_money {
            format!("{:.2}", v)
        } else {
            format!("{}", v as i64)
        };
        lines.push(format!("| {} | {} |", lbl, vs));
    }
    lines.push(String::new());
    if let Some(ov) = narratives.and_then(|m| m.get("overview")) {
        lines.push(ov.clone());
        lines.push(String::new());
    }

    lines.push("## 二、项目对照".into());
    lines.push(String::new());
    if let Some(arr) = facts["byProject"].as_array() {
        if arr.is_empty() {
            lines.push("- 无项目数据".into());
        } else {
            lines.push("| 项目 | 新签合同 | 签约额 | 结算额 | 付款额 | 开票额 | 已结未开票 |".into());
            lines.push("| --- | --- | --- | --- | --- | --- | --- |".into());
            for p in arr.iter().take(20) {
                lines.push(format!(
                    "| {} {} | {} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} |",
                    p["code"].as_str().unwrap_or(""),
                    p["name"].as_str().unwrap_or(""),
                    p["contractCount"].as_u64().unwrap_or(0),
                    p["signedYuan"].as_f64().unwrap_or(0.0),
                    p["settledYuan"].as_f64().unwrap_or(0.0),
                    p["paidYuan"].as_f64().unwrap_or(0.0),
                    p["invoicedYuan"].as_f64().unwrap_or(0.0),
                    p["uninvoicedYuan"].as_f64().unwrap_or(0.0),
                ));
            }
        }
    }
    lines.push(String::new());

    if let Some(datasets) = facts["datasets"].as_array() {
        for ds in datasets {
            let lbl = ds["label"].as_str().unwrap_or("");
            let summary = ds["summary"].as_str().unwrap_or("");
            lines.push(format!("### {}", lbl));
            lines.push(String::new());
            lines.push(format!("- {}", summary));
            lines.push(String::new());
        }
    }

    lines.push("## 三、风险与提示".into());
    lines.push(String::new());
    if let Some(risks) = facts["risks"].as_array() {
        for r in risks {
            lines.push(format!("- {}", r["text"].as_str().unwrap_or("")));
        }
    }
    if !advice.is_empty() {
        lines.push(String::new());
        lines.push("## 四、建议".into());
        lines.push(String::new());
        for a in advice {
            lines.push(format!("- {}", a));
        }
    }
    lines.join("\n")
}

// ---------- 工作簿导出 ----------

fn build_workbook_sheets(facts: &Value) -> Vec<AnalyticsSheetInput> {
    let mut sheets = Vec::new();
    let label_pairs = [
        ("projectCount", "项目数"),
        ("contractCount", "新签合同数"),
        ("signedYuan", "新签合同金额"),
        ("settledYuan", "结算金额"),
        ("paidYuan", "付款金额"),
        ("invoicedYuan", "开票金额"),
        ("unpaidYuan", "应付未付"),
        ("uninvoicedYuan", "已结未开票"),
        ("overdueYuan", "逾期利息"),
        ("costSavingsYuan", "六项降本创效"),
        ("assetInYuan", "资产进场金额"),
        ("financeCostYuan", "保理费用"),
        ("dailyReports", "日报条数"),
        ("procurementTasks", "采购任务数"),
    ];
    let ov_rows: Vec<Vec<XlsxValue>> = label_pairs
        .iter()
        .map(|(k, lbl)| {
            vec![
                XlsxValue::Text((*lbl).to_string()),
                XlsxValue::Number(facts["totals"][*k].as_f64().unwrap_or(0.0)),
            ]
        })
        .collect();
    sheets.push(AnalyticsSheetInput {
        name: "经营总览".into(),
        columns: vec!["指标".into(), "本期".into()],
        rows: ov_rows,
        note: Some(format!(
            "范围：{}；期间：{}",
            facts["scope"]["label"].as_str().unwrap_or(""),
            facts["period"]["label"].as_str().unwrap_or("")
        )),
    });

    let proj_rows: Vec<Vec<XlsxValue>> = facts["byProject"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|p| {
                    vec![
                        XlsxValue::Text(p["code"].as_str().unwrap_or("").into()),
                        XlsxValue::Text(p["name"].as_str().unwrap_or("").into()),
                        XlsxValue::Number(p["contractCount"].as_f64().unwrap_or(0.0)),
                        XlsxValue::Number(p["signedYuan"].as_f64().unwrap_or(0.0)),
                        XlsxValue::Number(p["settledYuan"].as_f64().unwrap_or(0.0)),
                        XlsxValue::Number(p["paidYuan"].as_f64().unwrap_or(0.0)),
                        XlsxValue::Number(p["invoicedYuan"].as_f64().unwrap_or(0.0)),
                        XlsxValue::Number(p["unpaidYuan"].as_f64().unwrap_or(0.0)),
                        XlsxValue::Number(p["uninvoicedYuan"].as_f64().unwrap_or(0.0)),
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    sheets.push(AnalyticsSheetInput {
        name: "项目对照".into(),
        columns: vec![
            "项目编码".into(),
            "项目名称".into(),
            "新签合同数".into(),
            "签约额".into(),
            "结算额".into(),
            "付款额".into(),
            "开票额".into(),
            "应付未付".into(),
            "已结未开票".into(),
        ],
        rows: proj_rows,
        note: None,
    });

    if let Some(datasets) = facts["datasets"].as_array() {
        for ds in datasets {
            let cols: Vec<String> = ds["columns"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let rows: Vec<Vec<XlsxValue>> = ds["rows"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .take(5000)
                        .map(|r| {
                            cols.iter()
                                .map(|c| match &r[c] {
                                    Value::Number(n) => XlsxValue::Number(n.as_f64().unwrap_or(0.0)),
                                    Value::Bool(b) => XlsxValue::Bool(*b),
                                    Value::String(s) => XlsxValue::Text(s.clone()),
                                    _ => XlsxValue::Text(String::new()),
                                })
                                .collect()
                        })
                        .collect()
                })
                .unwrap_or_default();
            sheets.push(AnalyticsSheetInput {
                name: ds["label"].as_str().unwrap_or("明细").into(),
                columns: cols,
                rows,
                note: None,
            });
        }
    }

    let mut risk_rows = Vec::new();
    if let Some(risks) = facts["risks"].as_array() {
        for r in risks {
            risk_rows.push(vec![
                XlsxValue::Text(r["level"].as_str().unwrap_or("INFO").into()),
                XlsxValue::Text(r["text"].as_str().unwrap_or("").into()),
            ]);
        }
    }
    sheets.push(AnalyticsSheetInput {
        name: "风险与提示".into(),
        columns: vec!["类型".into(), "内容".into()],
        rows: risk_rows,
        note: None,
    });

    sheets
}

// ---------- 问数（Chat Ask / StreamAsk）共用逻辑 ----------

pub async fn execute_analytics_ask<F>(
    store: &LocalStore,
    auth: &AuthUser,
    project_id: &str,
    body: &Value,
    rid: Option<String>,
    mut emit: F,
) -> Result<Value, ApiError>
where
    F: FnMut(&str, Value),
{
    require_permission(auth, &["ai:use"], rid.clone())?;
    let question = body
        .get("text")
        .or_else(|| body.get("question"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if question.is_empty() {
        return Err(ApiError::bad_request("请输入问题", rid));
    }
    if question.chars().count() > 2000 {
        return Err(ApiError::bad_request("问题过长（上限 2000 字）", rid));
    }

    let cfg = store
        .ai_resolve_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    if !cfg.enabled {
        return Err(ApiError::bad_request(
            "AI 未启用：请先在「系统管理 → AI 信息登记」配置上游地址与密钥",
            rid,
        ));
    }
    quota_consume(&auth.user_id, cfg.hourly_limit_per_user)
        .map_err(|m| ApiError::new(axum::http::StatusCode::TOO_MANY_REQUESTS, 42900, m, rid.clone()))?;

    emit("phase", json!({ "phase": "planning", "message": "解析问题并取数…" }));

    let mut plan_body = body.clone();
    if let Some(obj) = plan_body.as_object_mut() {
        obj.insert("text".into(), json!(question));
        if !obj.contains_key("scope") {
            obj.insert("scope".into(), json!({ "mode": "current" }));
        }
    }
    let (plan, projects) = match run_analytics_plan(store, auth, project_id, &plan_body, true, false, rid.clone()).await {
        Ok(res) => res,
        Err(e) => {
            quota_refund(&auth.user_id);
            return Err(e);
        }
    };

    let preset = plan["intent"]["period"]["preset"].as_str().unwrap_or("this_month");
    let p_from = plan["intent"]["period"]["from"].as_str();
    let p_to = plan["intent"]["period"]["to"].as_str();
    let now = Local::now().date_naive();
    let Some(range) = resolve_preset_period(preset, now, p_from, p_to) else {
        quota_refund(&auth.user_id);
        return Err(ApiError::bad_request(
            "期间无法解析：自定义期间需要合法的开始与结束日期",
            rid,
        ));
    };
    let cmp_mode = plan["intent"]["compare"].as_str().unwrap_or("none");
    let cmp_range = compare_range(&range, cmp_mode);

    let (facts, scope_label, period_label) =
        collect_analytics_facts(store, &plan, &projects, &range, cmp_range.as_ref(), rid.clone()).await?;

    let ds_keys: Vec<String> = plan["intent"]["datasets"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();

    emit(
        "phase",
        json!({
            "phase": "collected",
            "scopeLabel": scope_label,
            "periodLabel": period_label,
            "datasets": ds_keys,
        }),
    );

    let facts_md = analytics_facts_to_markdown(&facts, None, &[]);
    let sys_prompt = "你是企业合同管理系统（CMS）的数据问答助手，用中文回答用户问题。硬性规则：只能引用事实清单里已经出现的数字，禁止任何计算或编造数字。";
    let usr_prompt = format!(
        "【统计范围】{}\n【统计期间】{}\n\n【事实清单】\n{}\n\n【问题】\n{}",
        scope_label, period_label, facts_md, question
    );
    let opts = LlmOptions {
        base_url: cfg.base_url.clone(),
        api_key: cfg.api_key.clone(),
        model: ai_model_for(&cfg, "report"),
        timeout_ms: cfg.timeout_ms.clamp(60_000, 120_000),
        temperature: Some(0.2),
        max_tokens: Some(cfg.max_tokens.min(1200)),
    };

    emit("phase", json!({ "phase": "answering", "round": 1 }));

    let mut warnings: Vec<String> = facts["warnings"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let mut raw_answer = String::new();
    let mut usage: Option<LlmUsage> = None;
    let mut llm_err: Option<String> = None;

    match stream_chat(
        &opts,
        &[LlmMessage::system(sys_prompt), LlmMessage::user(usr_prompt)],
        None,
        |chunk| {
            emit("delta", json!({ "text": chunk }));
        },
    )
    .await
    {
        Ok(res) => {
            raw_answer = res.text;
            usage = res.usage;
        }
        Err(e) => {
            quota_refund(&auth.user_id);
            llm_err = Some(e.message);
        }
    }

    let mut allowed = analytics_fact_numbers(&facts);
    allowed.extend(numbers_in_text(Some(&question)));

    let (answer, accepted, discarded, source) = if let Some(err_msg) = llm_err {
        warnings.push(format!("AI 回答失败：{}", err_msg));
        (
            format!("> AI 回答失败，以下是本期间的事实汇总：{}\n\n{}", err_msg, facts_md),
            false,
            Vec::new(),
            "template",
        )
    } else if raw_answer.trim().is_empty() {
        quota_refund(&auth.user_id);
        warnings.push("模型返回空回答，已改为事实摘要".into());
        (
            format!("> 模型没有给出可用回答，以下是本期间的事实汇总。\n\n{}", facts_md),
            false,
            Vec::new(),
            "template",
        )
    } else {
        let unk = audit_numbers(&raw_answer, &allowed, &[]);
        if !unk.is_empty() {
            quota_refund(&auth.user_id);
            warnings.push(format!("模型回答含 {} 个无法对账的数字，已整段丢弃", unk.len()));
            (
                format!(
                    "> 模型回答包含无法对账的数字（{}），已改为事实汇总。\n\n{}",
                    unk.iter().take(5).cloned().collect::<Vec<_>>().join("、"),
                    facts_md
                ),
                false,
                unk,
                "template",
            )
        } else {
            (raw_answer, true, Vec::new(), "llm")
        }
    };

    emit(
        "final",
        json!({
            "accepted": accepted,
            "answer": answer,
            "discardedNumbers": discarded,
            "warnings": warnings,
            "toolTrace": [],
        }),
    );

    let title: String = question.chars().take(60).collect();
    let report = AiAnalyticsReport {
        id: Uuid::new_v4().to_string(),
        project_id: project_id.to_string(),
        created_by: Some(auth.user_id.clone()),
        created_by_name: Some(auth.username.clone()),
        title,
        raw_text: Some(question.clone()),
        intent_json: Some(plan["intent"].clone()),
        scope_json: Some(facts["scope"].clone()),
        dataset_keys: ds_keys.clone(),
        facts_json: Some(facts.clone()),
        warnings_json: Some(json!(warnings)),
        unknown_numbers_json: Some(json!([])),
        discarded_numbers_json: Some(json!(discarded)),
        scope_mode: plan["intent"]["scope"]["mode"].as_str().map(|s| s.to_string()),
        project_count: projects.len() as i64,
        period_from: range.from.map(|d| format!("{}T00:00:00.000Z", d.format("%Y-%m-%d"))),
        period_to: Some(format!("{}T23:59:59.999Z", range.to.format("%Y-%m-%d"))),
        period_label: Some(period_label.clone()),
        compare_mode: Some(cmp_mode.to_string()),
        narrative: source == "llm",
        source: Some(source.to_string()),
        answer_mode: "chat".into(),
        markdown: Some(answer.clone()),
        has_report: false,
        workbook_key: None,
        workbook_name: None,
        workbook_size: None,
        has_workbook: false,
        version: 0,
        created_at: String::new(),
        updated_at: String::new(),
    };
    let mut persisted = true;
    let saved_id = match store
        .insert_analytics_report(
            &report,
            range.from.map(date_to_epoch_ms_start),
            Some(date_to_epoch_ms_end(range.to)),
        )
        .await
    {
        Ok(r) => Some(r.id),
        Err(_) => {
            persisted = false;
            None
        }
    };

    Ok(json!({
        "id": saved_id,
        "reportId": saved_id,
        "persisted": persisted,
        "title": report.title,
        "question": question,
        "answer": answer,
        "accepted": accepted,
        "unknownNumbers": [],
        "discardedNumbers": discarded,
        "facts": facts,
        "toolTrace": [],
        "scope": facts["scope"],
        "period": facts["period"],
        "scopeLabel": scope_label,
        "periodLabel": period_label,
        "datasetKeys": ds_keys,
        "source": source,
        "usage": usage,
        "warnings": warnings,
        "factNumbers": allowed,
    }))
}

// ---------- HTTP Handlers (/api/ai/analytics/*) ----------

pub async fn get_analytics_datasets(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    if let Some(scope) = query.get("scope").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if !matches!(scope, "current" | "selected" | "all") {
            return Err(ApiError::bad_request(format!("未知的 scope：{}", scope), rid));
        }
    }
    Ok(Json(ApiResponse::ok_with_request_id(
        list_datasets_payload(&auth),
        rid,
    )))
}

pub async fn post_analytics_plan(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let (plan, _) = run_analytics_plan(&state.store, &auth, &project_id, &body, true, true, rid.clone()).await?;
    Ok(Json(ApiResponse::ok_with_request_id(plan, rid)))
}

pub async fn post_analytics_report(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let cfg = state
        .store
        .ai_resolve_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let wants_narrative =
        cfg.enabled && body.get("narrative").and_then(|v| v.as_bool()) != Some(false);

    let (plan, projects) =
        run_analytics_plan(&state.store, &auth, &project_id, &body, true, false, rid.clone()).await?;
    let preset = plan["intent"]["period"]["preset"]
        .as_str()
        .unwrap_or("this_month");
    let p_from = plan["intent"]["period"]["from"].as_str();
    let p_to = plan["intent"]["period"]["to"].as_str();
    let range = resolve_preset_period(preset, Local::now().date_naive(), p_from, p_to)
        .ok_or_else(|| {
            ApiError::bad_request(
                "期间无法解析：自定义期间需要合法的开始与结束日期",
                rid.clone(),
            )
        })?;
    let cmp_mode = plan["intent"]["compare"].as_str().unwrap_or("none");
    let cmp_range = compare_range(&range, cmp_mode);
    let (facts, scope_label, period_label) =
        collect_analytics_facts(&state.store, &plan, &projects, &range, cmp_range.as_ref(), rid.clone()).await?;

    let mut markdown = analytics_facts_to_markdown(&facts, None, &[]);
    let mut warnings: Vec<String> = facts["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let mut discarded_numbers: Vec<String> = Vec::new();
    let mut report_source = "template";
    let mut usage: Option<LlmUsage> = None;

    if wants_narrative && quota_consume(&auth.user_id, cfg.hourly_limit_per_user).is_ok() {
        let sys = "你是企业经营分析报告撰写助手。输出严格 JSON 对象：{ \"sections\": { \"overview\": \"...\" }, \"advice\": [\"...\"] }。所有数字必须严格来自事实清单。";
        let usr = format!(
            "事实清单：\n{}\n补充要求：{}",
            analytics_facts_to_markdown(&facts, None, &[]),
            body.get("notes").and_then(|v| v.as_str()).unwrap_or("无")
        );
        let opts = LlmOptions {
            base_url: cfg.base_url.clone(),
            api_key: cfg.api_key.clone(),
            model: ai_model_for(&cfg, "report"),
            timeout_ms: cfg.timeout_ms.max(90_000),
            temperature: Some(0.3),
            max_tokens: Some(cfg.max_tokens),
        };
        match chat_json(&opts, &[LlmMessage::system(sys), LlmMessage::user(usr)], true).await {
            Ok((Some(v), _, u)) => {
                usage = Some(u);
                let mut nar_map = HashMap::new();
                if let Some(secs) = v.get("sections").and_then(|s| s.as_object()) {
                    for (k, val) in secs {
                        if let Some(s) = val.as_str().map(|x| x.trim()).filter(|x| !x.is_empty()) {
                            nar_map.insert(k.clone(), s.to_string());
                        }
                    }
                }
                let advice: Vec<String> = v
                    .get("advice")
                    .and_then(|a| a.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                            .filter(|s| !s.is_empty())
                            .take(6)
                            .collect()
                    })
                    .unwrap_or_default();
                let combined: String = nar_map
                    .values()
                    .cloned()
                    .chain(advice.iter().cloned())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !combined.trim().is_empty() {
                    let mut allowed = analytics_fact_numbers(&facts);
                    allowed.extend(numbers_in_text(body.get("notes").and_then(|x| x.as_str())));
                    let unk = audit_numbers(&combined, &allowed, &[]);
                    if unk.is_empty() {
                        markdown = analytics_facts_to_markdown(&facts, Some(&nar_map), &advice);
                        report_source = "llm";
                    } else {
                        quota_refund(&auth.user_id);
                        discarded_numbers = unk;
                        warnings.push("模型叙述包含无法对账的数字，已整段丢弃，改用确定性报告".into());
                    }
                } else {
                    quota_refund(&auth.user_id);
                }
            }
            _ => {
                quota_refund(&auth.user_id);
                warnings.push("AI 叙述失败，已输出确定性报告".into());
            }
        }
    }

    let kind_label = match plan["intent"]["reportKind"].as_str().unwrap_or("custom") {
        "monthly" => "月度经营简报",
        "project" => "项目履约简报",
        "brief" => "领导简报",
        "comparison" => "对比简报",
        _ => "经营数据报告",
    };
    let title: String = body
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{} {} {}", scope_label, period_label, kind_label))
        .chars()
        .take(60)
        .collect();

    let ds_keys: Vec<String> = plan["intent"]["datasets"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();

    let report = AiAnalyticsReport {
        id: Uuid::new_v4().to_string(),
        project_id: project_id.clone(),
        created_by: Some(auth.user_id.clone()),
        created_by_name: Some(auth.username.clone()),
        title: title.clone(),
        raw_text: body.get("text").and_then(|v| v.as_str()).map(|s| s.to_string()),
        intent_json: Some(plan["intent"].clone()),
        scope_json: Some(facts["scope"].clone()),
        dataset_keys: ds_keys.clone(),
        facts_json: Some(facts.clone()),
        warnings_json: Some(json!(warnings)),
        unknown_numbers_json: Some(json!([])),
        discarded_numbers_json: Some(json!(discarded_numbers)),
        scope_mode: plan["intent"]["scope"]["mode"].as_str().map(|s| s.to_string()),
        project_count: projects.len() as i64,
        period_from: range.from.map(|d| format!("{}T00:00:00.000Z", d.format("%Y-%m-%d"))),
        period_to: Some(format!("{}T23:59:59.999Z", range.to.format("%Y-%m-%d"))),
        period_label: Some(period_label.clone()),
        compare_mode: Some(cmp_mode.to_string()),
        narrative: report_source == "llm",
        source: Some(report_source.to_string()),
        answer_mode: "report".into(),
        markdown: Some(markdown.clone()),
        has_report: true,
        workbook_key: None,
        workbook_name: None,
        workbook_size: None,
        has_workbook: false,
        version: 0,
        created_at: String::new(),
        updated_at: String::new(),
    };
    let mut persisted = true;
    let saved_id = match state
        .store
        .insert_analytics_report(
            &report,
            range.from.map(date_to_epoch_ms_start),
            Some(date_to_epoch_ms_end(range.to)),
        )
        .await
    {
        Ok(r) => Some(r.id),
        Err(_) => {
            persisted = false;
            None
        }
    };

    let mut sections_out = Vec::new();
    let mut seen_sec = HashSet::new();
    if let Some(arr) = facts["datasets"].as_array() {
        for d in arr {
            if let Some(sid) = d["section"].as_str() {
                if seen_sec.insert(sid.to_string()) {
                    sections_out.push(json!({ "id": sid, "title": section_title(sid) }));
                }
            }
        }
    }

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "id": saved_id,
            "persisted": persisted,
            "title": title,
            "intent": plan["intent"],
            "scope": facts["scope"],
            "period": facts["period"],
            "compareMode": facts["compareMode"],
            "comparePeriod": facts["comparePeriod"],
            "sections": sections_out,
            "markdown": markdown,
            "facts": facts,
            "unknownNumbers": [],
            "discardedNumbers": discarded_numbers,
            "warnings": warnings,
            "source": report_source,
            "usage": usage,
            "factNumbers": analytics_fact_numbers(&facts),
        }),
        rid,
    )))
}

pub async fn post_analytics_workbook(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    if let Some(report_id) = body
        .get("reportId")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let row = state
            .store
            .get_analytics_report(report_id)
            .await
            .map_err(|e| ApiError::from_domain(e, rid.clone()))?
            .ok_or_else(|| ApiError::not_found("记录不存在", rid.clone()))?;
        if !auth.is_super_admin && row.created_by.as_deref() != Some(&auth.user_id) {
            return Err(ApiError::not_found("记录不存在", rid));
        }
        let facts = row
            .facts_json
            .clone()
            .ok_or_else(|| ApiError::bad_request("该记录没有可用的事实快照，请重新生成报告", rid.clone()))?;
        let sheets = build_workbook_sheets(&facts);
        let sheet_names: Vec<String> = sheets.iter().map(|s| s.name.clone()).collect();
        let bytes = write_xlsx_analytics(&sheets).map_err(|e| ApiError::internal(e, rid.clone()))?;
        let file_name = format!(
            "{}.xlsx",
            row.title
                .replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_")
        );
        let month = chrono::Utc::now().format("%Y-%m").to_string();
        let storage_key = format!(
            "p/{}/ai-analytics/{}-{}.xlsx",
            row.project_id,
            month,
            &Uuid::new_v4().simple().to_string()[..8]
        );
        let abs = safe_join(&state.store.files_dir, &storage_key)
            .ok_or_else(|| ApiError::internal("非法存储路径", rid.clone()))?;
        if let Some(parent) = abs.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
        }
        tokio::fs::write(&abs, &bytes)
            .await
            .map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
        let _ = state
            .store
            .insert_file(&FileRecord {
                storage_key: storage_key.clone(),
                project_id: Some(row.project_id.clone()),
                file_name: file_name.clone(),
                size: bytes.len() as i64,
                content_type: Some(
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into(),
                ),
                local_path: storage_key.clone(),
                s3_etag: None,
                sync_state: "LOCAL_ONLY".into(),
            })
            .await;
        state
            .store
            .attach_analytics_workbook(report_id, &storage_key, &file_name, bytes.len() as i64)
            .await
            .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({
                "id": report_id,
                "fileName": file_name,
                "size": bytes.len(),
                "sheets": sheet_names,
                "warnings": row.warnings_json.unwrap_or_else(|| json!([])),
                "reportId": report_id,
            }),
            rid,
        )));
    }

    let (plan, projects) =
        run_analytics_plan(&state.store, &auth, &project_id, &body, false, false, rid.clone()).await?;
    let preset = plan["intent"]["period"]["preset"]
        .as_str()
        .unwrap_or("this_month");
    let p_from = plan["intent"]["period"]["from"].as_str();
    let p_to = plan["intent"]["period"]["to"].as_str();
    let range = resolve_preset_period(preset, Local::now().date_naive(), p_from, p_to)
        .ok_or_else(|| ApiError::bad_request("期间无法解析", rid.clone()))?;
    let cmp_mode = plan["intent"]["compare"].as_str().unwrap_or("none");
    let cmp_range = compare_range(&range, cmp_mode);
    let (facts, scope_label, period_label) =
        collect_analytics_facts(&state.store, &plan, &projects, &range, cmp_range.as_ref(), rid.clone()).await?;

    let title: String = body
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{} {} 经营数据报告", scope_label, period_label))
        .chars()
        .take(60)
        .collect();

    let sheets = build_workbook_sheets(&facts);
    let sheet_names: Vec<String> = sheets.iter().map(|s| s.name.clone()).collect();
    let bytes = write_xlsx_analytics(&sheets).map_err(|e| ApiError::internal(e, rid.clone()))?;
    let file_name = format!(
        "{}.xlsx",
        title.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_")
    );
    let month = chrono::Utc::now().format("%Y-%m").to_string();
    let storage_key = format!(
        "p/{}/ai-analytics/{}-{}.xlsx",
        project_id,
        month,
        &Uuid::new_v4().simple().to_string()[..8]
    );
    let abs = safe_join(&state.store.files_dir, &storage_key)
        .ok_or_else(|| ApiError::internal("非法存储路径", rid.clone()))?;
    if let Some(parent) = abs.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    }
    tokio::fs::write(&abs, &bytes)
        .await
        .map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    let _ = state
        .store
        .insert_file(&FileRecord {
            storage_key: storage_key.clone(),
            project_id: Some(project_id.clone()),
            file_name: file_name.clone(),
            size: bytes.len() as i64,
            content_type: Some(
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into(),
            ),
            local_path: storage_key.clone(),
            s3_etag: None,
            sync_state: "LOCAL_ONLY".into(),
        })
        .await;

    let ds_keys: Vec<String> = plan["intent"]["datasets"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();

    let report = AiAnalyticsReport {
        id: Uuid::new_v4().to_string(),
        project_id: project_id.clone(),
        created_by: Some(auth.user_id.clone()),
        created_by_name: Some(auth.username.clone()),
        title,
        raw_text: body.get("text").and_then(|v| v.as_str()).map(|s| s.to_string()),
        intent_json: Some(plan["intent"].clone()),
        scope_json: Some(facts["scope"].clone()),
        dataset_keys: ds_keys,
        facts_json: Some(facts.clone()),
        warnings_json: Some(facts["warnings"].clone()),
        unknown_numbers_json: Some(json!([])),
        discarded_numbers_json: Some(json!([])),
        scope_mode: plan["intent"]["scope"]["mode"].as_str().map(|s| s.to_string()),
        project_count: projects.len() as i64,
        period_from: range.from.map(|d| format!("{}T00:00:00.000Z", d.format("%Y-%m-%d"))),
        period_to: Some(format!("{}T23:59:59.999Z", range.to.format("%Y-%m-%d"))),
        period_label: Some(period_label),
        compare_mode: Some(cmp_mode.to_string()),
        narrative: false,
        source: Some("template".into()),
        answer_mode: "report".into(),
        markdown: None,
        has_report: false,
        workbook_key: Some(storage_key),
        workbook_name: Some(file_name.clone()),
        workbook_size: Some(bytes.len() as i64),
        has_workbook: true,
        version: 0,
        created_at: String::new(),
        updated_at: String::new(),
    };
    let saved = state
        .store
        .insert_analytics_report(
            &report,
            range.from.map(date_to_epoch_ms_start),
            Some(date_to_epoch_ms_end(range.to)),
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "id": saved.id,
            "fileName": file_name,
            "size": bytes.len(),
            "sheets": sheet_names,
            "warnings": facts["warnings"],
            "reportId": Value::Null,
        }),
        rid,
    )))
}

pub async fn list_analytics_history(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        100,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;

    let see_all = auth.is_super_admin
        && query
            .get("all")
            .map(|s| matches!(s.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);
    let from_ms = query
        .get("from")
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
        .map(date_to_epoch_ms_start);
    let to_ms = query
        .get("to")
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
        .map(date_to_epoch_ms_end);

    let filter = AiAnalyticsListFilter {
        created_by: Some(auth.user_id.clone()),
        see_all,
        project_id: query.get("projectId").cloned().filter(|s| !s.is_empty()),
        has: query.get("has").cloned().filter(|s| !s.is_empty()),
        answer_mode: query.get("answerMode").cloned().filter(|s| !s.is_empty()),
        keyword: query.get("keyword").cloned().filter(|s| !s.is_empty()),
        from_ms,
        to_ms,
        page: page.page,
        page_size: page.page_size,
    };
    let (list, total) = state
        .store
        .list_analytics_reports(&filter)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "list": list,
            "total": total,
            "page": page.page,
            "pageSize": page.page_size,
        }),
        rid,
    )))
}

fn check_report_access(row: &AiAnalyticsReport, auth: &AuthUser, rid: Option<String>) -> Result<(), ApiError> {
    if !auth.is_super_admin && row.created_by.as_deref() != Some(&auth.user_id) {
        return Err(ApiError::not_found("记录不存在", rid));
    }
    for k in &row.dataset_keys {
        if let Some(def) = dataset_by_key(k) {
            if !auth.has_permission(def.permission) {
                return Err(ApiError::not_found("记录不存在", rid));
            }
        }
    }
    Ok(())
}

pub async fn get_analytics_detail(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<AiAnalyticsReport>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let row = state
        .store
        .get_analytics_report(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("记录不存在", rid.clone()))?;
    check_report_access(&row, &auth, rid.clone())?;
    Ok(Json(ApiResponse::ok_with_request_id(row, rid)))
}

pub async fn export_analytics_record(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let row = state
        .store
        .get_analytics_report(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("记录不存在", rid.clone()))?;
    check_report_access(&row, &auth, rid.clone())?;

    let md = row
        .markdown
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::not_found("该记录没有报告正文，无法导出", rid.clone()))?;
    let is_pdf = query
        .get("format")
        .map(|s| s.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false);
    let lines: Vec<String> = md.lines().map(|l| l.to_string()).collect();
    let (bytes, ext, ct) = if is_pdf {
        (write_simple_pdf(&row.title, &lines), "pdf", "application/pdf")
    } else {
        let doc = write_docx_from_text(&row.title, &lines)
            .map_err(|e| ApiError::internal(e, rid.clone()))?;
        (
            doc,
            "docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        )
    };
    let safe_title = row
        .title
        .replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_");
    let file_name = format!("{}.{}", safe_title, ext);
    build_download_response(bytes, &file_name, ct, &[])
}

pub async fn download_analytics_workbook(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let row = state
        .store
        .get_analytics_report(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("记录不存在", rid.clone()))?;
    check_report_access(&row, &auth, rid.clone())?;

    let key = row
        .workbook_key
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::not_found("该记录没有表格文件", rid.clone()))?;
    let abs = safe_join(&state.store.files_dir, key)
        .ok_or_else(|| ApiError::bad_request("非法存储键", rid.clone()))?;
    let bytes = tokio::fs::read(&abs)
        .await
        .map_err(|_| ApiError::not_found("表格文件不存在或已被清理", rid.clone()))?;
    let fname = row
        .workbook_name
        .as_deref()
        .unwrap_or("analytics.xlsx");
    build_download_response(
        bytes,
        fname,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        &[],
    )
}

pub async fn delete_analytics_record(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let row = state
        .store
        .get_analytics_report(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("记录不存在", rid.clone()))?;
    if !auth.is_super_admin && row.created_by.as_deref() != Some(&auth.user_id) {
        return Err(ApiError::not_found("记录不存在", rid));
    }
    state
        .store
        .delete_analytics_report(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "id": id, "deleted": true }),
        rid,
    )))
}

pub fn build_download_response(
    bytes: Vec<u8>,
    file_name: &str,
    content_type: &str,
    extra_headers: &[(&str, String)],
) -> Result<Response, ApiError> {
    let mut res = Response::new(Body::from(bytes));
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    let encoded_name = percent_encode_filename(file_name);
    if let Ok(cd) = HeaderValue::from_str(&format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        file_name.replace('"', "_"),
        encoded_name
    )) {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
    }
    let mut expose = vec!["Content-Disposition".to_string()];
    for (k, v) in extra_headers {
        if let (Ok(hn), Ok(hv)) = (
            header::HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            res.headers_mut().insert(hn, hv);
            expose.push((*k).to_string());
        }
    }
    if let Ok(hv) = HeaderValue::from_str(&expose.join(", ")) {
        res.headers_mut()
            .insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, hv);
    }
    Ok(res)
}

fn percent_encode_filename(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn chat_run_sse_frame(event: &str, data: &Value) -> String {
    format!("event: {}\ndata: {}\n\n", event, data)
}
