use chrono::Utc;
use cms_calc::{calc_mul_decimal, calc_round2};
use cms_domain::entities::{
    FrameworkExplanation, InspectionReport, PreMeetingMinutes, ProcurementBidder,
    ProcurementDocument, ProcurementEvaluation, ProcurementNotice, ProcurementPriceCompare,
    ProcurementResultReport, ProcurementTask, ProcurementTemplate, ProcurementTemplateVersion,
    ProcurementTotalItem,
};
use cms_domain::ports::ProcurementRepo;
use cms_domain::{DomainError, DomainResult};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use super::{db_err, fmt_ms, fmt_opt_ms, now_ms, num_from_val, parse_date_ms, LocalStore};

const PROC_MODULE_TYPES: &[&str] = &[
    "INITIATE",
    "PRE_MEETING",
    "NOTICE",
    "DOCUMENT",
    "RESULT_REPORT",
    "PRICE_COMPARE",
    "FRAMEWORK",
];

fn opt_str(v: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(val) = v.get(*k) {
            if val.is_null() {
                return None;
            }
            if let Some(s) = val.as_str() {
                let t = s.trim();
                return if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                };
            }
        }
    }
    None
}

fn parse_json_or_empty(s: Option<String>, fallback: Value) -> Value {
    s.and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or(fallback)
}

fn require_version(input: &Value, expected: i64) -> DomainResult<()> {
    let raw = input
        .get("version")
        .ok_or_else(|| DomainError::Conflict("缺少数据版本号 version，请刷新后重试".into()))?;
    let v = raw
        .as_i64()
        .ok_or_else(|| DomainError::Conflict("数据版本号无效，请刷新后重试".into()))?;
    if v != expected {
        return Err(DomainError::Conflict(
            "数据已被他人修改，请刷新后重试".into(),
        ));
    }
    Ok(())
}

fn check_opt_version(input: &Value, expected: i64) -> DomainResult<()> {
    let Some(raw) = input.get("version") else {
        return Ok(());
    };
    if raw.is_null() || raw.as_str().map(|s| s.trim().is_empty()).unwrap_or(false) {
        return Ok(());
    }
    let v = raw
        .as_i64()
        .ok_or_else(|| DomainError::Conflict("数据版本号无效，请刷新后重试".into()))?;
    if v != expected {
        return Err(DomainError::Conflict(
            "数据已被他人修改，请刷新后重试".into(),
        ));
    }
    Ok(())
}

fn stage_status_fields(published: bool) -> (&'static str, &'static str) {
    if published {
        ("COMPLETED", "已完成")
    } else {
        ("EDITING", "编辑中")
    }
}

fn parse_str_vec(s: Option<String>) -> Vec<String> {
    s.and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default()
}

pub fn task_status_label(status: &str) -> &'static str {
    match status {
        "NOT_STARTED" => "未开始",
        "LIST_EDITING" => "总清单编制中",
        "PRE_MEETING_EDITING" => "采前会纪要编制中",
        "NOTICE_EDITING" => "采购公告编制中",
        "DOCUMENT_EDITING" => "采购文件编制中",
        "RESULT_EDITING" => "成交报告编制中",
        "PRICE_COMPARE_EDITING" => "价格对比表编制中",
        "FRAMEWORK_EDITING" => "事前说明编制中",
        "CONTRACT_EDITING" => "合同编制中",
        "CONTRACT_APPROVING" => "合同待签章",
        "COMPLETED" => "已完成",
        _ => "进行中",
    }
}

pub fn stage_chain(task_type: &str, pre_meeting_required: bool) -> DomainResult<Vec<(&'static str, &'static str, &'static str)>> {
    match task_type {
        "EMERGENCY" => Ok(vec![("TOTAL_LIST", "编制总采购清单", "LIST_EDITING")]),
        "FRAMEWORK" => Ok(vec![
            ("TOTAL_LIST", "编制总采购清单", "LIST_EDITING"),
            ("PRICE_COMPARE", "采购价格对比表", "PRICE_COMPARE_EDITING"),
            ("FRAMEWORK_EXPLAIN", "框架协议事前说明", "FRAMEWORK_EDITING"),
        ]),
        "SINGLE" => {
            let mut chain = vec![("TOTAL_LIST", "编制总采购清单", "LIST_EDITING")];
            if pre_meeting_required {
                chain.push(("PRE_MEETING", "采前会会议纪要", "PRE_MEETING_EDITING"));
            }
            chain.push(("NOTICE", "采购公告", "NOTICE_EDITING"));
            chain.push(("DOCUMENT", "采购文件", "DOCUMENT_EDITING"));
            chain.push(("RESULT_REPORT", "成交报告", "RESULT_EDITING"));
            chain.push(("PRICE_COMPARE", "采购价格对比表", "PRICE_COMPARE_EDITING"));
            Ok(chain)
        }
        _ => Err(DomainError::BadRequest("无效的采购类型".into())),
    }
}

fn bidder_status_when_not_won(passed_first: Option<&str>) -> &'static str {
    if passed_first.map(|s| s.trim()) == Some("是") {
        "SHORTLISTED"
    } else {
        "SUBMITTED"
    }
}

pub(crate) fn row_to_proc_tpl(r: &sqlx::sqlite::SqliteRow) -> ProcurementTemplate {
    ProcurementTemplate {
        id: r.try_get("id").unwrap_or_default(),
        module_type: r.try_get("module_type").unwrap_or_default(),
        template_name: r.try_get("template_name").unwrap_or_default(),
        content: r.try_get("content").unwrap_or_default(),
        variables: parse_str_vec(r.try_get("variables").ok().flatten()),
        tags: r.try_get("tags").ok().flatten(),
        status: r.try_get("status").unwrap_or(1),
        version: r.try_get("version").unwrap_or(1),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_proc_tpl_ver(r: &sqlx::sqlite::SqliteRow) -> ProcurementTemplateVersion {
    ProcurementTemplateVersion {
        id: r.try_get("id").unwrap_or_default(),
        template_id: r.try_get("template_id").unwrap_or_default(),
        template_name: r.try_get("template_name").unwrap_or_default(),
        content: r.try_get("content").unwrap_or_default(),
        variables: r.try_get("variables").ok().flatten(),
        tags: r.try_get("tags").ok().flatten(),
        version: r.try_get("version").unwrap_or(1),
        operator: r.try_get("operator").ok().flatten(),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_proc_task(r: &sqlx::sqlite::SqliteRow) -> ProcurementTask {
    let status: String = r.try_get("status").unwrap_or_else(|_| "NOT_STARTED".into());
    ProcurementTask {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        task_no: r.try_get("task_no").unwrap_or_default(),
        task_type: r.try_get("type").unwrap_or_else(|_| "SINGLE".into()),
        content: r.try_get("content").unwrap_or_default(),
        purpose: r.try_get::<Option<String>, _>("purpose").ok().flatten().unwrap_or_default(),
        status_label: task_status_label(&status).to_string(),
        status,
        stage: r.try_get("stage").unwrap_or(0),
        version: r.try_get("version").unwrap_or(0),
        pre_meeting_required: r.try_get::<i64, _>("pre_meeting_required").unwrap_or(0) != 0,
        total_list_id: r.try_get("total_list_id").ok().flatten(),
        contract_id: None,
        procurement_category: r.try_get("procurement_category").ok().flatten(),
        tech_quality: r.try_get::<Option<String>, _>("tech_quality").ok().flatten().unwrap_or_default(),
        acceptance_method: r.try_get::<Option<String>, _>("acceptance_method").ok().flatten().unwrap_or_default(),
        payment_method: r.try_get::<Option<String>, _>("payment_method").ok().flatten().unwrap_or_default(),
        technical_clause_id: r.try_get("technical_clause_id").ok().flatten(),
        quality_clause_id: r.try_get("quality_clause_id").ok().flatten(),
        payment_clause_id: r.try_get("payment_clause_id").ok().flatten(),
        acceptance_clause_id: r.try_get("acceptance_clause_id").ok().flatten(),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_total_item(r: &sqlx::sqlite::SqliteRow) -> ProcurementTotalItem {
    ProcurementTotalItem {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        task_id: r.try_get("task_id").unwrap_or_default(),
        material_base_id: r.try_get("material_base_id").unwrap_or_default(),
        material_name: r.try_get("material_name").unwrap_or_default(),
        spec: r.try_get("spec").unwrap_or_default(),
        unit: r.try_get("unit").unwrap_or_default(),
        qty: r.try_get("qty").ok().flatten(),
        income_price: r.try_get("income_price").ok().flatten(),
        std_cost: r.try_get("std_cost").ok().flatten(),
        market_price: r.try_get("market_price").ok().flatten(),
        info_price: r.try_get("info_price").ok().flatten(),
        plan_price: r.try_get("plan_price").ok().flatten(),
        sort_order: r.try_get("sort_order").unwrap_or(0),
        version: r.try_get("version").unwrap_or(0),
    }
}

pub(crate) fn row_to_framework_explanation(r: &sqlx::sqlite::SqliteRow) -> FrameworkExplanation {
    FrameworkExplanation {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        task_id: r.try_get("task_id").unwrap_or_default(),
        framework_intro: r.try_get::<Option<String>, _>("framework_intro").ok().flatten().unwrap_or_default(),
        negotiation: r.try_get::<Option<String>, _>("negotiation").ok().flatten().unwrap_or_default(),
        inquiry_rows: parse_json_or_empty(r.try_get("inquiry_rows").ok().flatten(), json!([])),
        price_compare_rows: parse_json_or_empty(r.try_get("price_compare_rows").ok().flatten(), json!([])),
        execution: r.try_get::<Option<String>, _>("execution").ok().flatten().unwrap_or_default(),
        cost_rows: parse_json_or_empty(r.try_get("cost_rows").ok().flatten(), json!([])),
        attachments: parse_json_or_empty(r.try_get("attachments").ok().flatten(), json!([])),
        reference_suppliers: parse_json_or_empty(r.try_get("reference_suppliers").ok().flatten(), json!([])),
        published_at: fmt_opt_ms(r.try_get("published_at").ok().flatten()),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_pre_meeting(r: &sqlx::sqlite::SqliteRow) -> PreMeetingMinutes {
    PreMeetingMinutes {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        task_id: r.try_get("task_id").unwrap_or_default(),
        meeting_time: fmt_opt_ms(r.try_get("meeting_time").ok().flatten()),
        content: r.try_get::<Option<String>, _>("content").ok().flatten().unwrap_or_default(),
        host: r.try_get::<Option<String>, _>("host").ok().flatten().unwrap_or_default(),
        attendees: r.try_get::<Option<String>, _>("attendees").ok().flatten().unwrap_or_default(),
        writer: r.try_get::<Option<String>, _>("writer").ok().flatten().unwrap_or_default(),
        reviewer: r.try_get::<Option<String>, _>("reviewer").ok().flatten().unwrap_or_default(),
        purchase_items: parse_json_or_empty(r.try_get("purchase_items").ok().flatten(), json!([])),
        tech_quality: r.try_get::<Option<String>, _>("tech_quality").ok().flatten().unwrap_or_default(),
        acceptance: r.try_get::<Option<String>, _>("acceptance").ok().flatten().unwrap_or_default(),
        payment_terms: r.try_get::<Option<String>, _>("payment_terms").ok().flatten().unwrap_or_default(),
        cost_rows: parse_json_or_empty(r.try_get("cost_rows").ok().flatten(), json!([])),
        inquiry_sheets: parse_json_or_empty(r.try_get("inquiry_sheets").ok().flatten(), json!([])),
        published_at: fmt_opt_ms(r.try_get("published_at").ok().flatten()),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_notice(r: &sqlx::sqlite::SqliteRow) -> ProcurementNotice {
    ProcurementNotice {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        task_id: r.try_get("task_id").unwrap_or_default(),
        procurement_no: r.try_get::<Option<String>, _>("procurement_no").ok().flatten().unwrap_or_default(),
        procurement_time: fmt_opt_ms(r.try_get("procurement_time").ok().flatten()),
        content: r.try_get::<Option<String>, _>("content").ok().flatten().unwrap_or_default(),
        tech_quality: r.try_get::<Option<String>, _>("tech_quality").ok().flatten().unwrap_or_default(),
        acceptance_method: r.try_get::<Option<String>, _>("acceptance_method").ok().flatten().unwrap_or_default(),
        payment_method: r.try_get::<Option<String>, _>("payment_method").ok().flatten().unwrap_or_default(),
        contacts: parse_str_vec(r.try_get("contacts").ok().flatten()),
        contact_phones: parse_str_vec(r.try_get("contact_phones").ok().flatten()),
        published_at: fmt_opt_ms(r.try_get("published_at").ok().flatten()),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_document(r: &sqlx::sqlite::SqliteRow) -> ProcurementDocument {
    ProcurementDocument {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        task_id: r.try_get("task_id").unwrap_or_default(),
        procurement_time: fmt_opt_ms(r.try_get("procurement_time").ok().flatten()),
        response_deposit: r.try_get("response_deposit").ok().flatten(),
        quote_description: r.try_get::<Option<String>, _>("quote_description").ok().flatten().unwrap_or_default(),
        published_at: fmt_opt_ms(r.try_get("published_at").ok().flatten()),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_result_report(r: &sqlx::sqlite::SqliteRow) -> ProcurementResultReport {
    ProcurementResultReport {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        task_id: r.try_get("task_id").unwrap_or_default(),
        unit_count: r.try_get("unit_count").ok().flatten(),
        open_time: fmt_opt_ms(r.try_get("open_time").ok().flatten()),
        open_place: r.try_get::<Option<String>, _>("open_place").ok().flatten().unwrap_or_default(),
        review_members: r.try_get::<Option<String>, _>("review_members").ok().flatten().unwrap_or_default(),
        approved_count: r.try_get("approved_count").ok().flatten(),
        participant_count: r.try_get("participant_count").ok().flatten(),
        abstain_count: r.try_get("abstain_count").ok().flatten(),
        valid_file_count: r.try_get("valid_file_count").ok().flatten(),
        suppliers: parse_json_or_empty(r.try_get("suppliers").ok().flatten(), json!([])),
        candidates: parse_json_or_empty(r.try_get("candidates").ok().flatten(), json!([])),
        published_at: fmt_opt_ms(r.try_get("published_at").ok().flatten()),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_price_compare(r: &sqlx::sqlite::SqliteRow) -> ProcurementPriceCompare {
    ProcurementPriceCompare {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        task_id: r.try_get("task_id").unwrap_or_default(),
        pricing_method: r.try_get::<Option<String>, _>("pricing_method").ok().flatten().unwrap_or_default(),
        benefit_analysis: r.try_get::<Option<String>, _>("benefit_analysis").ok().flatten().unwrap_or_default(),
        items: parse_json_or_empty(r.try_get("items").ok().flatten(), json!([])),
        published_at: fmt_opt_ms(r.try_get("published_at").ok().flatten()),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_inspection_report(r: &sqlx::sqlite::SqliteRow) -> InspectionReport {
    InspectionReport {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        unit_name: r.try_get("unit_name").unwrap_or_default(),
        inspection_time: fmt_opt_ms(r.try_get("inspection_time").ok().flatten()),
        inspection_place: r.try_get::<Option<String>, _>("inspection_place").ok().flatten().unwrap_or_default(),
        inspectors: r.try_get::<Option<String>, _>("inspectors").ok().flatten().unwrap_or_default(),
        content: r.try_get::<Option<String>, _>("content").ok().flatten().unwrap_or_default(),
        conclusion: r.try_get::<Option<String>, _>("conclusion").ok().flatten().unwrap_or_default(),
        photos: parse_json_or_empty(r.try_get("photos").ok().flatten(), json!([])),
        published_at: fmt_opt_ms(r.try_get("published_at").ok().flatten()),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_bidder(r: &sqlx::sqlite::SqliteRow) -> ProcurementBidder {
    ProcurementBidder {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        task_id: r.try_get("task_id").unwrap_or_default(),
        supplier_id: r.try_get("supplier_id").ok().flatten(),
        bidder_name: r.try_get("bidder_name").unwrap_or_default(),
        seq: r.try_get("seq").ok().flatten(),
        deposit_paid: r.try_get::<Option<String>, _>("deposit_paid").ok().flatten().unwrap_or_default(),
        sealed: r.try_get::<Option<String>, _>("sealed").ok().flatten().unwrap_or_default(),
        passed_first: r.try_get::<Option<String>, _>("passed_first").ok().flatten().unwrap_or_default(),
        first_pre_tax_total: r.try_get("first_pre_tax_total").ok().flatten(),
        first_tax: r.try_get("first_tax").ok().flatten(),
        second_pre_tax_total: r.try_get("second_pre_tax_total").ok().flatten(),
        second_tax: r.try_get("second_tax").ok().flatten(),
        final_pre_tax_total: r.try_get("final_pre_tax_total").ok().flatten(),
        status: r.try_get("status").unwrap_or_else(|_| "SUBMITTED".into()),
        bid_file_url: r.try_get::<Option<String>, _>("bid_file_url").ok().flatten().unwrap_or_default(),
        remark: r.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_evaluation(r: &sqlx::sqlite::SqliteRow) -> ProcurementEvaluation {
    ProcurementEvaluation {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        task_id: r.try_get("task_id").unwrap_or_default(),
        bidder_id: r.try_get("bidder_id").unwrap_or_default(),
        evaluator: r.try_get("evaluator").unwrap_or_default(),
        score: r.try_get("score").ok().flatten(),
        rank: r.try_get("rank").ok().flatten(),
        conclusion: r.try_get::<Option<String>, _>("conclusion").ok().flatten().unwrap_or_default(),
        comment: r.try_get::<Option<String>, _>("comment").ok().flatten().unwrap_or_default(),
        evaluated_at: fmt_opt_ms(r.try_get("evaluated_at").ok().flatten()),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

fn parse_proc_tpl_status(v: Option<&Value>, fallback: i64) -> DomainResult<i64> {
    let Some(val) = v else {
        return Ok(fallback);
    };
    if val.is_null() {
        return Ok(fallback);
    }
    if let Some(n) = val.as_i64() {
        if n == 0 || n == 1 {
            return Ok(n);
        }
    }
    if let Some(b) = val.as_bool() {
        return Ok(if b { 1 } else { 0 });
    }
    if let Some(s) = val.as_str() {
        if s == "1" || s.eq_ignore_ascii_case("true") {
            return Ok(1);
        }
        if s == "0" || s.eq_ignore_ascii_case("false") {
            return Ok(0);
        }
    }
    Err(DomainError::BadRequest("状态只能为 0（停用）或 1（启用）".into()))
}

impl LocalStore {
    // ---------- Procurement Templates ----------

    pub async fn list_procurement_templates(
        &self,
        query: &Value,
    ) -> DomainResult<(Vec<ProcurementTemplate>, i64)> {
        let page = query.get("page").and_then(|v| v.as_i64()).unwrap_or(1).max(1);
        let page_size = query
            .get("pageSize")
            .and_then(|v| v.as_i64())
            .unwrap_or(20)
            .clamp(1, 500);
        let offset = (page - 1) * page_size;
        let keyword = opt_str(query, &["keyword", "search"]).map(|s| format!("%{}%", s));
        let module_type = opt_str(query, &["moduleType"]);
        if let Some(ref mt) = module_type {
            if !PROC_MODULE_TYPES.contains(&mt.as_str()) {
                return Err(DomainError::BadRequest("无效的采购模块类型".into()));
            }
        }
        let status = if let Some(v) = query.get("status") {
            if v.as_str().map(|s| s.trim().is_empty()).unwrap_or(false) {
                None
            } else {
                Some(parse_proc_tpl_status(Some(v), 1)?)
            }
        } else {
            None
        };

        let mut conds = vec!["deleted = 0".to_string()];
        if keyword.is_some() {
            conds.push("(template_name LIKE ? OR COALESCE(tags,'') LIKE ?)".to_string());
        }
        if module_type.is_some() {
            conds.push("module_type = ?".to_string());
        }
        if status.is_some() {
            conds.push("status = ?".to_string());
        }
        let where_sql = conds.join(" AND ");

        let count_sql = format!("SELECT COUNT(*) FROM procurement_templates WHERE {}", where_sql);
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql);
        if let Some(ref k) = keyword {
            cq = cq.bind(k).bind(k);
        }
        if let Some(ref mt) = module_type {
            cq = cq.bind(mt);
        }
        if let Some(st) = status {
            cq = cq.bind(st);
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT * FROM procurement_templates WHERE {} ORDER BY module_type ASC, updated_at DESC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql);
        if let Some(ref k) = keyword {
            lq = lq.bind(k).bind(k);
        }
        if let Some(ref mt) = module_type {
            lq = lq.bind(mt);
        }
        if let Some(st) = status {
            lq = lq.bind(st);
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok((rows.iter().map(row_to_proc_tpl).collect(), total))
    }

    pub async fn get_procurement_template(
        &self,
        id: &str,
    ) -> DomainResult<Option<ProcurementTemplate>> {
        let row = sqlx::query("SELECT * FROM procurement_templates WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(row.as_ref().map(row_to_proc_tpl))
    }

    pub async fn create_procurement_template(
        &self,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<Value> {
        let module_type = opt_str(input, &["moduleType"])
            .ok_or_else(|| DomainError::BadRequest("无效的采购模块类型".into()))?;
        if !PROC_MODULE_TYPES.contains(&module_type.as_str()) {
            return Err(DomainError::BadRequest("无效的采购模块类型".into()));
        }
        let template_name = opt_str(input, &["templateName"])
            .ok_or_else(|| DomainError::BadRequest("请填写模板名称".into()))?;
        let content = input
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if content.trim().is_empty() {
            return Err(DomainError::BadRequest("请填写模板内容".into()));
        }
        let status = parse_proc_tpl_status(input.get("status"), 1)?;
        let vars: Vec<String> = input
            .get("variables")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let vars_json = serde_json::to_string(&vars).unwrap_or_else(|_| "[]".into());
        let tags = opt_str(input, &["tags"]);
        let now = now_ms();

        if let Some(existing_row) = sqlx::query(
            "SELECT * FROM procurement_templates WHERE module_type = ? AND deleted = 0",
        )
        .bind(&module_type)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        {
            let ex = row_to_proc_tpl(&existing_row);
            let ex_vars: Option<String> = existing_row.try_get("variables").ok().flatten();
            let vid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO procurement_template_versions (id, template_id, template_name, content, variables, tags, version, operator, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&vid)
            .bind(&ex.id)
            .bind(&ex.template_name)
            .bind(&ex.content)
            .bind(ex_vars)
            .bind(&ex.tags)
            .bind(ex.version)
            .bind(user_id)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

            sqlx::query(
                "UPDATE procurement_templates SET template_name = ?, content = ?, variables = ?, tags = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
            )
            .bind(&template_name)
            .bind(&content)
            .bind(&vars_json)
            .bind(tags.or(ex.tags))
            .bind(status)
            .bind(now)
            .bind(&ex.id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

            let updated = self
                .get_procurement_template(&ex.id)
                .await?
                .ok_or_else(|| DomainError::Internal("更新采购模板失败".into()))?;
            let mut val = serde_json::to_value(updated).map_err(|e| DomainError::Internal(e.to_string()))?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert("overwritten".into(), json!(true));
            }
            return Ok(val);
        }

        let id = opt_str(input, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        sqlx::query(
            r#"INSERT INTO procurement_templates (
                id, project_id, module_type, template_name, content, variables, tags,
                status, version, synced, deleted, created_at, updated_at
            ) VALUES (?, NULL, ?, ?, ?, ?, ?, ?, 1, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(&module_type)
        .bind(&template_name)
        .bind(&content)
        .bind(&vars_json)
        .bind(&tags)
        .bind(status)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let created = self
            .get_procurement_template(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建采购模板失败".into()))?;
        serde_json::to_value(created).map_err(|e| DomainError::Internal(e.to_string()))
    }

    pub async fn update_procurement_template(
        &self,
        id: &str,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<ProcurementTemplate> {
        let row = sqlx::query("SELECT * FROM procurement_templates WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("采购模板不存在".into()))?;
        let ex = row_to_proc_tpl(&row);
        require_version(input, ex.version)?;
        let now = now_ms();
        let module_type = opt_str(input, &["moduleType"]).unwrap_or_else(|| ex.module_type.clone());
        if !PROC_MODULE_TYPES.contains(&module_type.as_str()) {
            return Err(DomainError::BadRequest("无效的采购模块类型".into()));
        }
        let template_name = opt_str(input, &["templateName"]).unwrap_or_else(|| ex.template_name.clone());
        let content = input
            .get("content")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| ex.content.clone());
        let ex_vars: Option<String> = row.try_get("variables").ok().flatten();
        let vars_json = if let Some(arr) = input.get("variables").and_then(|v| v.as_array()) {
            let list: Vec<String> = arr.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
            Some(serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()))
        } else {
            ex_vars.clone()
        };
        let tags = if input.get("tags").is_some() {
            opt_str(input, &["tags"])
        } else {
            ex.tags.clone()
        };
        let status = parse_proc_tpl_status(input.get("status"), ex.status)?;

        if module_type != ex.module_type {
            if let Some(conflict_row) = sqlx::query(
                "SELECT * FROM procurement_templates WHERE module_type = ? AND id <> ? AND deleted = 0",
            )
            .bind(&module_type)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            {
                let c_ex = row_to_proc_tpl(&conflict_row);
                let c_vars: Option<String> = conflict_row.try_get("variables").ok().flatten();
                let cvid = Uuid::new_v4().simple().to_string();
                sqlx::query(
                    "INSERT INTO procurement_template_versions (id, template_id, template_name, content, variables, tags, version, operator, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(&cvid)
                .bind(&c_ex.id)
                .bind(&c_ex.template_name)
                .bind(&c_ex.content)
                .bind(&c_vars)
                .bind(&c_ex.tags)
                .bind(c_ex.version)
                .bind(user_id)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
                sqlx::query("DELETE FROM procurement_templates WHERE id = ?")
                    .bind(&c_ex.id)
                    .execute(&self.pool)
                    .await
                    .map_err(db_err)?;
            }
        }

        let vid = Uuid::new_v4().simple().to_string();
        sqlx::query(
            "INSERT INTO procurement_template_versions (id, template_id, template_name, content, variables, tags, version, operator, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&vid)
        .bind(&ex.id)
        .bind(&ex.template_name)
        .bind(&ex.content)
        .bind(&ex_vars)
        .bind(&ex.tags)
        .bind(ex.version)
        .bind(user_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        sqlx::query(
            "UPDATE procurement_templates SET module_type = ?, template_name = ?, content = ?, variables = ?, tags = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(&module_type)
        .bind(&template_name)
        .bind(&content)
        .bind(&vars_json)
        .bind(&tags)
        .bind(status)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_procurement_template(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新采购模板失败".into()))
    }

    pub async fn list_procurement_template_versions(
        &self,
        id: &str,
    ) -> DomainResult<Vec<ProcurementTemplateVersion>> {
        let _ = self
            .get_procurement_template(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购模板不存在".into()))?;
        let rows = sqlx::query(
            "SELECT * FROM procurement_template_versions WHERE template_id = ? ORDER BY version DESC, created_at DESC",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.iter().map(row_to_proc_tpl_ver).collect())
    }

    pub async fn rollback_procurement_template(
        &self,
        id: &str,
        version_id: &str,
        user_id: Option<&str>,
    ) -> DomainResult<ProcurementTemplate> {
        let cur_row = sqlx::query("SELECT * FROM procurement_templates WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("采购模板不存在".into()))?;
        let cur = row_to_proc_tpl(&cur_row);
        let cur_vars: Option<String> = cur_row.try_get("variables").ok().flatten();

        let ver_row = sqlx::query(
            "SELECT * FROM procurement_template_versions WHERE id = ? AND template_id = ?",
        )
        .bind(version_id)
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("目标版本不存在".into()))?;
        let ver = row_to_proc_tpl_ver(&ver_row);

        let now = now_ms();
        let snap_id = Uuid::new_v4().simple().to_string();
        sqlx::query(
            "INSERT INTO procurement_template_versions (id, template_id, template_name, content, variables, tags, version, operator, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&snap_id)
        .bind(&cur.id)
        .bind(&cur.template_name)
        .bind(&cur.content)
        .bind(&cur_vars)
        .bind(&cur.tags)
        .bind(cur.version)
        .bind(user_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        sqlx::query(
            "UPDATE procurement_templates SET template_name = ?, content = ?, variables = ?, tags = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(&ver.template_name)
        .bind(&ver.content)
        .bind(&ver.variables)
        .bind(&ver.tags)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_procurement_template(id)
            .await?
            .ok_or_else(|| DomainError::Internal("回滚采购模板失败".into()))
    }

    pub async fn delete_procurement_template(&self, id: &str) -> DomainResult<bool> {
        let _ = self
            .get_procurement_template(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购模板不存在".into()))?;
        sqlx::query("DELETE FROM procurement_template_versions WHERE template_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        let now = now_ms();
        sqlx::query(
            "UPDATE procurement_templates SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    // ---------- Procurement Tasks ----------

    async fn decorate_task(&self, task: ProcurementTask) -> DomainResult<Value> {
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage = task.stage;
        let stage_chain_json: Vec<Value> = chain
            .iter()
            .map(|(k, l, s)| json!({ "key": k, "label": l, "status": s }))
            .collect();
        let stage_view: Vec<&str> = chain
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let idx = i as i64;
                if idx < stage {
                    "done"
                } else if idx == stage {
                    "editing"
                } else {
                    "locked"
                }
            })
            .collect();
        let contract_stage_state = if task.status == "COMPLETED" {
            "done"
        } else if stage < chain.len() as i64 {
            "locked"
        } else {
            "editing"
        };

        let contract_rows = sqlx::query(
            "SELECT id, COALESCE(code, contract_code, '') AS code, name, status FROM contracts WHERE task_id = ? AND deleted = 0 ORDER BY created_at ASC",
        )
        .bind(&task.id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let contracts: Vec<Value> = contract_rows
            .into_iter()
            .map(|r| {
                json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "code": r.try_get::<String, _>("code").unwrap_or_default(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    "status": r.try_get::<Option<String>, _>("status").ok().flatten(),
                })
            })
            .collect();

        let mut val = serde_json::to_value(task).map_err(|e| DomainError::Internal(e.to_string()))?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert("stageChain".into(), Value::Array(stage_chain_json));
            obj.insert("stageView".into(), json!(stage_view));
            obj.insert("contractStageState".into(), json!(contract_stage_state));
            obj.insert("contracts".into(), Value::Array(contracts));
        }
        Ok(val)
    }

    pub async fn list_procurement_tasks(
        &self,
        project_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<Value>, i64)> {
        let page = query.get("page").and_then(|v| v.as_i64()).unwrap_or(1).max(1);
        let page_size = query
            .get("pageSize")
            .and_then(|v| v.as_i64())
            .unwrap_or(20)
            .clamp(1, 500);
        let offset = (page - 1) * page_size;
        let status = opt_str(query, &["status"]);
        let task_type = opt_str(query, &["type"]);
        let keyword = opt_str(query, &["keyword", "search"]).map(|s| format!("%{}%", s));
        let task_no = opt_str(query, &["taskNo"]).map(|s| format!("%{}%", s));
        let content = opt_str(query, &["content"]).map(|s| format!("%{}%", s));
        let pre_req = query
            .get("preMeetingRequired")
            .and_then(|v| v.as_str())
            .map(|s| s == "true");
        let module = opt_str(query, &["module"]);
        let module_status = opt_str(query, &["moduleStatus"]);
        let pub_from = parse_date_ms(query.get("publishedFrom"))?;
        let pub_to = parse_date_ms(query.get("publishedTo"))?;
        let meeting_from = parse_date_ms(query.get("meetingFrom"))?;
        let meeting_to = parse_date_ms(query.get("meetingTo"))?;
        let host = opt_str(query, &["host"]).map(|s| format!("%{}%", s));
        let proc_from = parse_date_ms(query.get("procTimeFrom"))?;
        let proc_to = parse_date_ms(query.get("procTimeTo"))?;
        let contact = opt_str(query, &["contact"]).map(|s| format!("%{}%", s));
        let open_from = parse_date_ms(query.get("openFrom"))?;
        let open_to = parse_date_ms(query.get("openTo"))?;
        let pricing_method = opt_str(query, &["pricingMethod"]);

        let mut conds = vec![
            "t.project_id = ?".to_string(),
            "t.deleted = 0".to_string(),
        ];
        // We'll build SQL with `sqlx::query` using dynamic typed bind queue:
        enum BindVal {
            Str(String),
            Int(i64),
        }
        let mut qbinds: Vec<BindVal> = vec![BindVal::Str(project_id.to_string())];

        if let Some(ref s) = status {
            conds.push("t.status = ?".to_string());
            qbinds.push(BindVal::Str(s.clone()));
        }
        if let Some(ref t) = task_type {
            conds.push("t.type = ?".to_string());
            qbinds.push(BindVal::Str(t.clone()));
        }
        if let Some(ref k) = keyword {
            conds.push("(t.task_no LIKE ? OR t.content LIKE ?)".to_string());
            qbinds.push(BindVal::Str(k.clone()));
            qbinds.push(BindVal::Str(k.clone()));
        }
        if let Some(ref tn) = task_no {
            conds.push("t.task_no LIKE ?".to_string());
            qbinds.push(BindVal::Str(tn.clone()));
        }
        if let Some(ref c) = content {
            conds.push("t.content LIKE ?".to_string());
            qbinds.push(BindVal::Str(c.clone()));
        }
        if pre_req == Some(true) {
            conds.push("t.pre_meeting_required = 1".to_string());
        }

        let mod_table: Option<&str> = match module.as_deref() {
            Some("FRAMEWORK_EXPLANATION") => {
                conds.push("(t.type = 'FRAMEWORK' AND t.stage >= 2)".to_string());
                Some("framework_explanations")
            }
            Some("PRE_MEETING") => {
                conds.push("(t.type = 'SINGLE' AND t.pre_meeting_required = 1 AND t.stage >= 1)".to_string());
                Some("pre_meeting_minutes")
            }
            Some("NOTICE") => {
                conds.push("(t.type = 'SINGLE' AND ((t.pre_meeting_required = 0 AND t.stage >= 1) OR (t.pre_meeting_required = 1 AND t.stage >= 2)))".to_string());
                Some("procurement_notices")
            }
            Some("DOCUMENT") => {
                conds.push("(t.type = 'SINGLE' AND ((t.pre_meeting_required = 0 AND t.stage >= 2) OR (t.pre_meeting_required = 1 AND t.stage >= 3)))".to_string());
                Some("procurement_documents")
            }
            Some("RESULT_REPORT") => {
                conds.push("(t.type = 'SINGLE' AND ((t.pre_meeting_required = 0 AND t.stage >= 3) OR (t.pre_meeting_required = 1 AND t.stage >= 4)))".to_string());
                Some("procurement_result_reports")
            }
            Some("PRICE_COMPARE") => {
                conds.push("((t.type = 'FRAMEWORK' AND t.stage >= 1) OR (t.type = 'SINGLE' AND ((t.pre_meeting_required = 0 AND t.stage >= 4) OR (t.pre_meeting_required = 1 AND t.stage >= 5))))".to_string());
                Some("procurement_price_compares")
            }
            _ => None,
        };

        if let Some(tbl) = mod_table {
            let mut sub_conds = vec!["m.task_id = t.id".to_string(), "m.deleted = 0".to_string()];
            let mut has_rec_filter = false;
            if let Some(pf) = pub_from {
                sub_conds.push("m.published_at >= ?".to_string());
                qbinds.push(BindVal::Int(pf));
                has_rec_filter = true;
            }
            if let Some(pt) = pub_to {
                sub_conds.push("m.published_at <= ?".to_string());
                qbinds.push(BindVal::Int(pt));
                has_rec_filter = true;
            }
            match module_status.as_deref() {
                Some("PUBLISHED") => {
                    sub_conds.push("m.published_at IS NOT NULL".to_string());
                    has_rec_filter = true;
                }
                Some("EDITING") => {
                    sub_conds.push("m.published_at IS NULL".to_string());
                    has_rec_filter = true;
                }
                _ => {}
            }
            match module.as_deref() {
                Some("PRE_MEETING") => {
                    if let Some(mf) = meeting_from {
                        sub_conds.push("m.meeting_time >= ?".to_string());
                        qbinds.push(BindVal::Int(mf));
                        has_rec_filter = true;
                    }
                    if let Some(mt) = meeting_to {
                        sub_conds.push("m.meeting_time <= ?".to_string());
                        qbinds.push(BindVal::Int(mt));
                        has_rec_filter = true;
                    }
                    if let Some(ref h) = host {
                        sub_conds.push("m.host LIKE ?".to_string());
                        qbinds.push(BindVal::Str(h.clone()));
                        has_rec_filter = true;
                    }
                }
                Some("NOTICE") => {
                    if let Some(pf) = proc_from {
                        sub_conds.push("m.procurement_time >= ?".to_string());
                        qbinds.push(BindVal::Int(pf));
                        has_rec_filter = true;
                    }
                    if let Some(pt) = proc_to {
                        sub_conds.push("m.procurement_time <= ?".to_string());
                        qbinds.push(BindVal::Int(pt));
                        has_rec_filter = true;
                    }
                    if let Some(ref ct) = contact {
                        sub_conds.push("m.contacts LIKE ?".to_string());
                        qbinds.push(BindVal::Str(ct.clone()));
                        has_rec_filter = true;
                    }
                }
                Some("DOCUMENT") => {
                    if let Some(pf) = proc_from {
                        sub_conds.push("m.procurement_time >= ?".to_string());
                        qbinds.push(BindVal::Int(pf));
                        has_rec_filter = true;
                    }
                    if let Some(pt) = proc_to {
                        sub_conds.push("m.procurement_time <= ?".to_string());
                        qbinds.push(BindVal::Int(pt));
                        has_rec_filter = true;
                    }
                }
                Some("RESULT_REPORT") => {
                    if let Some(of) = open_from {
                        sub_conds.push("m.open_time >= ?".to_string());
                        qbinds.push(BindVal::Int(of));
                        has_rec_filter = true;
                    }
                    if let Some(ot) = open_to {
                        sub_conds.push("m.open_time <= ?".to_string());
                        qbinds.push(BindVal::Int(ot));
                        has_rec_filter = true;
                    }
                }
                Some("PRICE_COMPARE") => {
                    if let Some(ref pm) = pricing_method {
                        sub_conds.push("m.pricing_method = ?".to_string());
                        qbinds.push(BindVal::Str(pm.clone()));
                        has_rec_filter = true;
                    }
                }
                _ => {}
            }
            if module_status.as_deref() == Some("UNFILLED") {
                conds.push(format!(
                    "NOT EXISTS (SELECT 1 FROM {} m WHERE m.task_id = t.id AND m.deleted = 0)",
                    tbl
                ));
                // Pop any non-UNFILLED binds pushed above if any — none should coexist with UNFILLED,
                // unless caller combined UNFILLED with record filters, which means empty:
                if has_rec_filter {
                    conds.push("1 = 0".to_string());
                }
            } else if has_rec_filter {
                conds.push(format!(
                    "EXISTS (SELECT 1 FROM {} m WHERE {})",
                    tbl,
                    sub_conds.join(" AND ")
                ));
            }
        }

        let where_sql = conds.join(" AND ");
        let count_sql = format!("SELECT COUNT(*) FROM procurement_tasks t WHERE {}", where_sql);
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql);
        for b in &qbinds {
            cq = match b {
                BindVal::Str(s) => cq.bind(s),
                BindVal::Int(i) => cq.bind(*i),
            };
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT t.* FROM procurement_tasks t WHERE {} ORDER BY t.created_at DESC, t.id DESC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql);
        for b in &qbinds {
            lq = match b {
                BindVal::Str(s) => lq.bind(s),
                BindVal::Int(i) => lq.bind(*i),
            };
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let mut list = Vec::with_capacity(rows.len());
        for r in rows {
            let task = row_to_proc_task(&r);
            let tid = task.id.clone();
            let item_rows = sqlx::query(
                "SELECT qty, plan_price FROM procurement_total_items WHERE task_id = ? AND deleted = 0",
            )
            .bind(&tid)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();
            let mut total_yuan = 0.0_f64;
            for ir in item_rows {
                let q: Option<f64> = ir.try_get("qty").ok().flatten();
                let p: Option<f64> = ir.try_get("plan_price").ok().flatten();
                if let (Some(qv), Some(pv)) = (q, p) {
                    total_yuan += calc_mul_decimal(&qv.to_string(), &pv.to_string(), 2).unwrap_or(0.0);
                }
            }
            let est_wan = calc_round2(Some(total_yuan / 10_000.0));
            let mod_val = match module.as_deref() {
                Some("FRAMEWORK_EXPLANATION") => {
                    sqlx::query("SELECT published_at, reference_suppliers FROM framework_explanations WHERE task_id = ? AND deleted = 0")
                        .bind(&tid).fetch_optional(&self.pool).await.ok().flatten().map(|mr| json!({
                            "publishedAt": fmt_opt_ms(mr.try_get("published_at").ok().flatten()),
                            "referenceSuppliers": parse_json_or_empty(mr.try_get("reference_suppliers").ok().flatten(), json!([])),
                        }))
                }
                Some("PRE_MEETING") => {
                    sqlx::query("SELECT meeting_time, host, writer, published_at FROM pre_meeting_minutes WHERE task_id = ? AND deleted = 0")
                        .bind(&tid).fetch_optional(&self.pool).await.ok().flatten().map(|mr| json!({
                            "meetingTime": fmt_opt_ms(mr.try_get("meeting_time").ok().flatten()),
                            "host": mr.try_get::<Option<String>, _>("host").ok().flatten(),
                            "writer": mr.try_get::<Option<String>, _>("writer").ok().flatten(),
                            "publishedAt": fmt_opt_ms(mr.try_get("published_at").ok().flatten()),
                        }))
                }
                Some("NOTICE") => {
                    sqlx::query("SELECT procurement_no, procurement_time, contacts, contact_phones, published_at FROM procurement_notices WHERE task_id = ? AND deleted = 0")
                        .bind(&tid).fetch_optional(&self.pool).await.ok().flatten().map(|mr| json!({
                            "procurementNo": mr.try_get::<Option<String>, _>("procurement_no").ok().flatten(),
                            "procurementTime": fmt_opt_ms(mr.try_get("procurement_time").ok().flatten()),
                            "contacts": parse_json_or_empty(mr.try_get("contacts").ok().flatten(), json!([])),
                            "contactPhones": parse_json_or_empty(mr.try_get("contact_phones").ok().flatten(), json!([])),
                            "publishedAt": fmt_opt_ms(mr.try_get("published_at").ok().flatten()),
                        }))
                }
                Some("DOCUMENT") => {
                    sqlx::query("SELECT procurement_time, response_deposit, published_at FROM procurement_documents WHERE task_id = ? AND deleted = 0")
                        .bind(&tid).fetch_optional(&self.pool).await.ok().flatten().map(|mr| json!({
                            "procurementTime": fmt_opt_ms(mr.try_get("procurement_time").ok().flatten()),
                            "responseDeposit": mr.try_get::<Option<f64>, _>("response_deposit").ok().flatten(),
                            "publishedAt": fmt_opt_ms(mr.try_get("published_at").ok().flatten()),
                        }))
                }
                Some("RESULT_REPORT") => {
                    sqlx::query("SELECT open_time, unit_count, approved_count, candidates, published_at FROM procurement_result_reports WHERE task_id = ? AND deleted = 0")
                        .bind(&tid).fetch_optional(&self.pool).await.ok().flatten().map(|mr| json!({
                            "openTime": fmt_opt_ms(mr.try_get("open_time").ok().flatten()),
                            "unitCount": mr.try_get::<Option<i64>, _>("unit_count").ok().flatten(),
                            "approvedCount": mr.try_get::<Option<i64>, _>("approved_count").ok().flatten(),
                            "candidates": parse_json_or_empty(mr.try_get("candidates").ok().flatten(), json!([])),
                            "publishedAt": fmt_opt_ms(mr.try_get("published_at").ok().flatten()),
                        }))
                }
                Some("PRICE_COMPARE") => {
                    sqlx::query("SELECT pricing_method, published_at FROM procurement_price_compares WHERE task_id = ? AND deleted = 0")
                        .bind(&tid).fetch_optional(&self.pool).await.ok().flatten().map(|mr| json!({
                            "pricingMethod": mr.try_get::<Option<String>, _>("pricing_method").ok().flatten(),
                            "publishedAt": fmt_opt_ms(mr.try_get("published_at").ok().flatten()),
                        }))
                }
                _ => None,
            };

            let mut val = self.decorate_task(task).await?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert("estimatedAmountWan".into(), json!(est_wan));
                obj.insert("module".into(), mod_val.unwrap_or(Value::Null));
            }
            list.push(val);
        }
        Ok((list, total))
    }

    pub async fn get_procurement_task(&self, id: &str) -> DomainResult<Option<ProcurementTask>> {
        let row = sqlx::query("SELECT * FROM procurement_tasks WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(row.as_ref().map(row_to_proc_task))
    }

    pub async fn get_procurement_task_detail(&self, id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let mut val = self.decorate_task(task).await?;
        let total_list = self.get_procurement_total_list(id).await?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert("totalList".into(), total_list);
        }
        Ok(val)
    }

    async fn fetch_validated_clause_content(
        &self,
        id: &str,
        expected_type: &str,
        slot_label: &str,
    ) -> DomainResult<String> {
        let row = sqlx::query("SELECT type, content FROM clauses WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::BadRequest("所选条款不存在，请刷新后重试".into()))?;
        let actual_type: String = row.try_get("type").unwrap_or_default();
        if actual_type != expected_type {
            return Err(DomainError::BadRequest(format!(
                "条款类型与所选槽位不匹配（{} 需要 {}，实际为 {}）",
                slot_label, expected_type, actual_type
            )));
        }
        Ok(row.try_get("content").unwrap_or_default())
    }

    async fn resolve_clause_snapshots(
        &self,
        input: &Value,
        existing: Option<&ProcurementTask>,
    ) -> DomainResult<(Option<String>, Option<String>, Option<String>)> {
        let tech_in = input.get("technicalClauseId").is_some();
        let qual_in = input.get("qualityClauseId").is_some();
        let pay_in = input.get("paymentClauseId").is_some();
        let acc_in = input.get("acceptanceClauseId").is_some();

        let tech_id = if tech_in {
            opt_str(input, &["technicalClauseId"])
        } else {
            existing.and_then(|e| e.technical_clause_id.clone())
        };
        let qual_id = if qual_in {
            opt_str(input, &["qualityClauseId"])
        } else {
            existing.and_then(|e| e.quality_clause_id.clone())
        };
        let pay_id = if pay_in {
            opt_str(input, &["paymentClauseId"])
        } else {
            existing.and_then(|e| e.payment_clause_id.clone())
        };
        let acc_id = if acc_in {
            opt_str(input, &["acceptanceClauseId"])
        } else {
            existing.and_then(|e| e.acceptance_clause_id.clone())
        };

        let tech = if let Some(ref id) = tech_id {
            if tech_in || qual_in {
                Some(self.fetch_validated_clause_content(id, "TECHNICAL", "技术条款").await?)
            } else {
                None
            }
        } else {
            None
        };
        let qual = if let Some(ref id) = qual_id {
            if tech_in || qual_in {
                Some(self.fetch_validated_clause_content(id, "QUALITY", "质量条款").await?)
            } else {
                None
            }
        } else {
            None
        };
        let pay = if pay_in {
            if let Some(ref id) = pay_id {
                Some(self.fetch_validated_clause_content(id, "PAYMENT", "付款条件").await?)
            } else {
                Some(String::new())
            }
        } else {
            None
        };
        let acc = if acc_in {
            if let Some(ref id) = acc_id {
                Some(self.fetch_validated_clause_content(id, "ACCEPTANCE", "验收方式").await?)
            } else {
                Some(String::new())
            }
        } else {
            None
        };

        let tech_quality = if tech_in || qual_in {
            let parts: Vec<String> = [tech, qual].into_iter().flatten().filter(|s| !s.is_empty()).collect();
            Some(parts.join("\n"))
        } else if input.get("techQuality").is_some() {
            Some(opt_str(input, &["techQuality"]).unwrap_or_default())
        } else {
            None
        };
        let payment_method = if pay_in {
            pay
        } else if input.get("paymentMethod").is_some() {
            Some(opt_str(input, &["paymentMethod"]).unwrap_or_default())
        } else {
            None
        };
        let acceptance_method = if acc_in {
            acc
        } else if input.get("acceptanceMethod").is_some() {
            Some(opt_str(input, &["acceptanceMethod"]).unwrap_or_default())
        } else {
            None
        };
        Ok((tech_quality, acceptance_method, payment_method))
    }

    async fn next_task_no(&self, project_id: &str) -> String {
        let day = Utc::now().format("%Y%m%d").to_string();
        let prefix = format!("PROC-{}-", day);
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT task_no FROM procurement_tasks WHERE project_id = ? AND task_no LIKE ?",
        )
        .bind(project_id)
        .bind(format!("{}%", prefix))
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let max_seq = rows
            .iter()
            .filter_map(|no| no.strip_prefix(&prefix)?.parse::<i64>().ok())
            .max()
            .unwrap_or(0);
        format!("{}{:03}", prefix, max_seq + 1)
    }

    pub async fn create_procurement_task(
        &self,
        project_id: &str,
        input: &Value,
    ) -> DomainResult<Value> {
        let task_type = opt_str(input, &["type"])
            .ok_or_else(|| DomainError::BadRequest("无效的采购类型".into()))?;
        let _ = stage_chain(&task_type, false)?;
        let content = opt_str(input, &["content"])
            .ok_or_else(|| DomainError::BadRequest("采购内容不能为空".into()))?;
        let id = opt_str(input, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let task_no = opt_str(input, &["taskNo"]).unwrap_or(self.next_task_no(project_id).await);
        let (tech_quality, acceptance_method, payment_method) =
            self.resolve_clause_snapshots(input, None).await?;
        let pre_meeting = if task_type == "SINGLE"
            && input.get("preMeetingRequired").and_then(|v| v.as_bool()) == Some(true)
        {
            1_i64
        } else {
            0_i64
        };
        let now = now_ms();

        sqlx::query(
            r#"INSERT INTO procurement_tasks (
                id, project_id, task_no, type, content, purpose, status, stage, pre_meeting_required,
                total_list_id, procurement_category, tech_quality, acceptance_method, payment_method,
                technical_clause_id, quality_clause_id, payment_clause_id, acceptance_clause_id,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, 'NOT_STARTED', 0, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(project_id)
        .bind(&task_no)
        .bind(&task_type)
        .bind(&content)
        .bind(opt_str(input, &["purpose"]))
        .bind(pre_meeting)
        .bind(opt_str(input, &["totalListId"]))
        .bind(opt_str(input, &["procurementCategory"]))
        .bind(&tech_quality)
        .bind(&acceptance_method)
        .bind(&payment_method)
        .bind(opt_str(input, &["technicalClauseId"]))
        .bind(opt_str(input, &["qualityClauseId"]))
        .bind(opt_str(input, &["paymentClauseId"]))
        .bind(opt_str(input, &["acceptanceClauseId"]))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_procurement_task_detail(&id).await
    }

    pub async fn update_procurement_task(
        &self,
        id: &str,
        input: &Value,
    ) -> DomainResult<Value> {
        let existing = self
            .get_procurement_task(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if existing.status != "NOT_STARTED" && existing.status != "LIST_EDITING" {
            return Err(DomainError::BadRequest(
                "仅未发起或清单编制中的任务可修改基本信息".into(),
            ));
        }
        require_version(input, existing.version)?;
        let mut pre_meeting = if existing.pre_meeting_required { 1_i64 } else { 0_i64 };
        if let Some(pm_val) = input.get("preMeetingRequired").and_then(|v| v.as_bool()) {
            if existing.task_type != "SINGLE" {
                return Err(DomainError::BadRequest("仅单项采购可设置采前会要求".into()));
            }
            if existing.stage >= 1 {
                return Err(DomainError::BadRequest("总采购清单已发布，不可调整采前会要求".into()));
            }
            pre_meeting = if pm_val { 1 } else { 0 };
        }
        let (tq, am, pm) = self.resolve_clause_snapshots(input, Some(&existing)).await?;
        let now = now_ms();
        sqlx::query(
            r#"UPDATE procurement_tasks SET
                content = ?, purpose = ?, procurement_category = ?, pre_meeting_required = ?,
                tech_quality = ?, acceptance_method = ?, payment_method = ?,
                technical_clause_id = ?, quality_clause_id = ?, payment_clause_id = ?, acceptance_clause_id = ?,
                version = version + 1, synced = 0, updated_at = ?
               WHERE id = ?"#,
        )
        .bind(opt_str(input, &["content"]).unwrap_or(existing.content))
        .bind(if input.get("purpose").is_some() { opt_str(input, &["purpose"]) } else { Some(existing.purpose) })
        .bind(if input.get("procurementCategory").is_some() { opt_str(input, &["procurementCategory"]) } else { existing.procurement_category })
        .bind(pre_meeting)
        .bind(tq.unwrap_or(existing.tech_quality))
        .bind(am.unwrap_or(existing.acceptance_method))
        .bind(pm.unwrap_or(existing.payment_method))
        .bind(if input.get("technicalClauseId").is_some() { opt_str(input, &["technicalClauseId"]) } else { existing.technical_clause_id })
        .bind(if input.get("qualityClauseId").is_some() { opt_str(input, &["qualityClauseId"]) } else { existing.quality_clause_id })
        .bind(if input.get("paymentClauseId").is_some() { opt_str(input, &["paymentClauseId"]) } else { existing.payment_clause_id })
        .bind(if input.get("acceptanceClauseId").is_some() { opt_str(input, &["acceptanceClauseId"]) } else { existing.acceptance_clause_id })
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_procurement_task_detail(id).await
    }

    pub async fn get_procurement_total_list(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let rows = sqlx::query(
            "SELECT * FROM procurement_total_items WHERE task_id = ? AND deleted = 0 ORDER BY sort_order ASC, created_at ASC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let items: Vec<ProcurementTotalItem> = rows.iter().map(row_to_total_item).collect();
        let mut total_yuan = 0.0_f64;
        for it in &items {
            if let (Some(q), Some(p)) = (it.qty, it.plan_price) {
                total_yuan += calc_mul_decimal(&q.to_string(), &p.to_string(), 2).unwrap_or(0.0);
            }
        }
        let estimated_amount_wan = calc_round2(Some(total_yuan / 10_000.0));
        Ok(json!({
            "items": items,
            "frozen": task.stage > 0,
            "estimatedAmountWan": estimated_amount_wan,
        }))
    }

    pub async fn save_procurement_total_list(
        &self,
        task_id: &str,
        items: &[Value],
    ) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.stage > 0 {
            return Err(DomainError::BadRequest("总采购清单已发布冻结，不可修改".into()));
        }
        if task.status != "NOT_STARTED" {
            return Err(DomainError::BadRequest("任务已进入后续流程，总采购清单不可修改".into()));
        }

        let mb_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM material_bases WHERE deleted = 0")
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0);
        let unit_opts = self.dict_options_json("measurement_unit").await?;
        let mut valid_units = std::collections::HashSet::new();
        for o in &unit_opts {
            if let Some(c) = o.get("itemCode").and_then(|x| x.as_str()) {
                valid_units.insert(c.to_string());
            }
            if let Some(n) = o.get("itemName").and_then(|x| x.as_str()) {
                valid_units.insert(n.to_string());
            }
        }

        let now = now_ms();
        let mut total_yuan = 0.0_f64;
        let mut parsed = Vec::with_capacity(items.len());
        for (idx, it) in items.iter().enumerate() {
            let mb_id = opt_str(it, &["materialBaseId"])
                .ok_or_else(|| DomainError::BadRequest("物资名称/规格型号必须从物资基础库选择".into()))?;
            let mb_row = sqlx::query(
                "SELECT id, name, spec, unit FROM material_bases WHERE id = ? AND deleted = 0",
            )
            .bind(&mb_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            let (mat_name, spec, default_unit) = match mb_row {
                Some(r) => (
                    r.try_get::<String, _>("name").unwrap_or_default(),
                    r.try_get::<String, _>("spec").unwrap_or_default(),
                    r.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default(),
                ),
                None => {
                    if mb_count > 0 {
                        return Err(DomainError::BadRequest("所选物资不存在于物资基础库，请重新选择".into()));
                    }
                    (
                        opt_str(it, &["materialName"]).unwrap_or_else(|| mb_id.clone()),
                        opt_str(it, &["spec"]).unwrap_or_default(),
                        opt_str(it, &["unit"]).unwrap_or_default(),
                    )
                }
            };
            let unit = opt_str(it, &["unit"]).unwrap_or(default_unit);
            if unit.is_empty() {
                return Err(DomainError::BadRequest("计量单位不能为空".into()));
            }
            if !valid_units.is_empty() && !valid_units.contains(&unit) {
                return Err(DomainError::BadRequest(format!(
                    "计量单位「{}」不在字典范围内，请先在字典管理中添加",
                    unit
                )));
            }
            let qty = num_from_val(it.get("qty"));
            if let Some(q) = qty {
                if q < 0.0 {
                    return Err(DomainError::BadRequest("暂定数量不能为负数".into()));
                }
            }
            let market_price = num_from_val(it.get("marketPrice"));
            let plan_price = num_from_val(it.get("planPrice"));
            if let (Some(pp), Some(mp)) = (plan_price, market_price) {
                if pp > mp {
                    return Err(DomainError::BadRequest(format!(
                        "物资「{}」预计采购单价({})不能大于市场单价({})",
                        mat_name, pp, mp
                    )));
                }
            }
            if let (Some(q), Some(pp)) = (qty, plan_price) {
                total_yuan += calc_mul_decimal(&q.to_string(), &pp.to_string(), 2).unwrap_or(0.0);
            }
            parsed.push((
                mb_id,
                mat_name,
                spec,
                unit,
                qty,
                num_from_val(it.get("incomePrice")),
                num_from_val(it.get("stdCost")),
                market_price,
                num_from_val(it.get("infoPrice")),
                plan_price,
                it.get("sortOrder").and_then(|v| v.as_i64()).unwrap_or(idx as i64),
            ));
        }

        sqlx::query("DELETE FROM procurement_total_items WHERE task_id = ?")
            .bind(task_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

        for (mb_id, mat_name, spec, unit, qty, inc, std_c, mkt, info, plan, sort_order) in parsed {
            let iid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                r#"INSERT INTO procurement_total_items (
                    id, project_id, task_id, material_base_id, material_name, spec, unit,
                    qty, income_price, std_cost, market_price, info_price, plan_price, sort_order,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
            )
            .bind(&iid)
            .bind(&task.project_id)
            .bind(task_id)
            .bind(&mb_id)
            .bind(&mat_name)
            .bind(&spec)
            .bind(&unit)
            .bind(qty)
            .bind(inc)
            .bind(std_c)
            .bind(mkt)
            .bind(info)
            .bind(plan)
            .bind(sort_order)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

            if !unit.is_empty() {
                let _ = sqlx::query(
                    "UPDATE material_bases SET unit = ?, updated_at = ? WHERE id = ?",
                )
                .bind(&unit)
                .bind(now)
                .bind(&mb_id)
                .execute(&self.pool)
                .await;
            }
        }

        let pre_meeting = if task.task_type == "SINGLE" && total_yuan >= 1_000_000.0 {
            1_i64
        } else {
            0_i64
        };
        if (pre_meeting != 0) != task.pre_meeting_required {
            sqlx::query(
                "UPDATE procurement_tasks SET pre_meeting_required = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
            )
            .bind(pre_meeting)
            .bind(now)
            .bind(task_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }

        let mut list = self.get_procurement_total_list(task_id).await?;
        if let Some(obj) = list.as_object_mut() {
            obj.insert("preMeetingRequired".into(), json!(pre_meeting != 0));
            obj.insert("estimatedAmountYuan".into(), json!(calc_round2(Some(total_yuan))));
        }
        Ok(list)
    }

    // ---------- Stage Forms ----------

    async fn stage_estimated_amount_yuan(&self, task_id: &str) -> f64 {
        let rows = sqlx::query(
            "SELECT qty, plan_price FROM procurement_total_items WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let mut total = 0.0_f64;
        for r in rows {
            let q: Option<f64> = r.try_get("qty").ok().flatten();
            let p: Option<f64> = r.try_get("plan_price").ok().flatten();
            if let (Some(qv), Some(pv)) = (q, p) {
                total += calc_mul_decimal(&qv.to_string(), &pv.to_string(), 2).unwrap_or(0.0);
            }
        }
        total
    }

    pub async fn get_framework_explanation(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "FRAMEWORK" {
            return Err(DomainError::BadRequest("仅引用框架协议任务支持事前说明".into()));
        }
        let stage_idx = 2_i64;
        let reached = task.stage >= 1;
        let published = task.stage >= 2;
        let (status, status_label) = stage_status_fields(published);
        let row = sqlx::query(
            "SELECT * FROM framework_explanations WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let data = row
            .map(|r| serde_json::to_value(row_to_framework_explanation(&r)).unwrap_or(Value::Null))
            .unwrap_or(Value::Null);
        let task_val = self.decorate_task(task).await?;
        Ok(json!({
            "task": task_val,
            "stageIndex": stage_idx,
            "reached": reached,
            "editable": reached && !published,
            "published": published,
            "status": status,
            "statusLabel": status_label,
            "data": data,
        }))
    }

    pub async fn save_framework_explanation(
        &self,
        task_id: &str,
        input: &Value,
    ) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "FRAMEWORK" {
            return Err(DomainError::BadRequest("仅引用框架协议任务支持事前说明".into()));
        }
        if task.stage < 1 {
            return Err(DomainError::BadRequest("总采购清单发布后才能编辑框架协议事前说明".into()));
        }
        if let Some(ex_row) = sqlx::query("SELECT version FROM framework_explanations WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            check_opt_version(input, ex_row.try_get("version").unwrap_or(0))?;
        }
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        let dump = |k: &str| input.get(k).and_then(|v| serde_json::to_string(v).ok());
        sqlx::query(
            r#"INSERT INTO framework_explanations (
                id, project_id, task_id, framework_intro, negotiation, inquiry_rows,
                price_compare_rows, execution, cost_rows, attachments, reference_suppliers,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)
            ON CONFLICT(task_id) DO UPDATE SET
                framework_intro = COALESCE(excluded.framework_intro, framework_explanations.framework_intro),
                negotiation = COALESCE(excluded.negotiation, framework_explanations.negotiation),
                inquiry_rows = COALESCE(excluded.inquiry_rows, framework_explanations.inquiry_rows),
                price_compare_rows = COALESCE(excluded.price_compare_rows, framework_explanations.price_compare_rows),
                execution = COALESCE(excluded.execution, framework_explanations.execution),
                cost_rows = COALESCE(excluded.cost_rows, framework_explanations.cost_rows),
                attachments = COALESCE(excluded.attachments, framework_explanations.attachments),
                reference_suppliers = COALESCE(excluded.reference_suppliers, framework_explanations.reference_suppliers),
                version = framework_explanations.version + 1,
                synced = 0,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&task.project_id)
        .bind(task_id)
        .bind(opt_str(input, &["frameworkIntro"]))
        .bind(opt_str(input, &["negotiation"]))
        .bind(dump("inquiryRows"))
        .bind(dump("priceCompareRows"))
        .bind(opt_str(input, &["execution"]))
        .bind(dump("costRows"))
        .bind(dump("attachments"))
        .bind(dump("referenceSuppliers"))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM framework_explanations WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::Internal("保存框架协议事前说明失败".into()))?;
        Ok(serde_json::to_value(row_to_framework_explanation(&row)).unwrap_or(Value::Null))
    }

    pub async fn import_price_compare_to_framework(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "FRAMEWORK" {
            return Err(DomainError::BadRequest("仅「引用框架协议」类型的采购任务可导入价格对比表".into()));
        }
        let pc_row = sqlx::query("SELECT items FROM procurement_price_compares WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let saved_items: Vec<Value> = pc_row
            .and_then(|r| r.try_get::<Option<String>, _>("items").ok().flatten())
            .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
            .unwrap_or_default();
        if saved_items.is_empty() {
            return Err(DomainError::BadRequest(
                "采购价格对比表暂无明细，无法导入（请先在「采购价格对比表」录入成交价）".into(),
            ));
        }
        let pc = self.get_price_compare(task_id).await?;
        let merged_items = pc.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let rows: Vec<Value> = merged_items
            .iter()
            .map(|it| {
                let name = it.get("materialName").and_then(|v| v.as_str()).unwrap_or("");
                let spec = it.get("spec").and_then(|v| v.as_str()).unwrap_or("");
                let content = if spec.is_empty() {
                    name.to_string()
                } else {
                    format!("{}（{}）", name, spec)
                };
                json!({
                    "unit": "",
                    "content": content,
                    "execPrice": it.get("dealPrice").cloned().unwrap_or(Value::Null),
                    "note": it.get("remark").and_then(|v| v.as_str()).unwrap_or(""),
                })
            })
            .collect();
        self.save_framework_explanation(task_id, &json!({ "priceCompareRows": rows }))
            .await
    }

    pub async fn get_pre_meeting_minutes(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用采前会会议纪要模块".into()));
        }
        let amount_yuan = self.stage_estimated_amount_yuan(task_id).await;
        let generated = task.pre_meeting_required || amount_yuan >= 1_000_000.0;
        let stage_idx = 1_i64;
        let reached = task.stage >= stage_idx;
        let published = task.stage >= 2;
        let (status, status_label) = stage_status_fields(published);
        let row = sqlx::query(
            "SELECT * FROM pre_meeting_minutes WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let mut data = row
            .map(|r| serde_json::to_value(row_to_pre_meeting(&r)).unwrap_or(Value::Null))
            .unwrap_or(Value::Null);
        if let Some(obj) = data.as_object_mut() {
            if obj.get("techQuality").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
                obj.insert("techQuality".into(), json!(task.tech_quality));
            }
            if obj.get("acceptance").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
                obj.insert("acceptance".into(), json!(task.acceptance_method));
            }
            if obj.get("paymentTerms").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
                obj.insert("paymentTerms".into(), json!(task.payment_method));
            }
        }
        let task_val = self.decorate_task(task).await?;
        Ok(json!({
            "task": task_val,
            "stageIndex": stage_idx,
            "generated": generated,
            "thresholdWan": 100.0,
            "estimatedAmountWan": calc_round2(Some(amount_yuan / 10_000.0)),
            "reached": reached,
            "editable": reached && !published,
            "published": published,
            "status": status,
            "statusLabel": status_label,
            "data": data,
        }))
    }

    pub async fn save_pre_meeting_minutes(&self, task_id: &str, input: &Value) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用采前会会议纪要模块".into()));
        }
        if task.stage < 1 {
            return Err(DomainError::BadRequest("总采购清单发布后才能编辑采前会会议纪要".into()));
        }
        let amount_yuan = self.stage_estimated_amount_yuan(task_id).await;
        if !task.pre_meeting_required && amount_yuan < 1_000_000.0 {
            return Err(DomainError::BadRequest("预计采购金额不足 100 万元，无需编制采前会会议纪要".into()));
        }
        if let Some(ex_row) = sqlx::query("SELECT version FROM pre_meeting_minutes WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            check_opt_version(input, ex_row.try_get("version").unwrap_or(0))?;
        }
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        let dump = |k: &str| input.get(k).and_then(|v| serde_json::to_string(v).ok());
        let meeting_time = parse_date_ms(input.get("meetingTime"))?;
        sqlx::query(
            r#"INSERT INTO pre_meeting_minutes (
                id, project_id, task_id, meeting_time, content, host, attendees, writer, reviewer,
                purchase_items, tech_quality, acceptance, payment_terms, cost_rows, inquiry_sheets,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)
            ON CONFLICT(task_id) DO UPDATE SET
                meeting_time = COALESCE(excluded.meeting_time, pre_meeting_minutes.meeting_time),
                content = COALESCE(excluded.content, pre_meeting_minutes.content),
                host = COALESCE(excluded.host, pre_meeting_minutes.host),
                attendees = COALESCE(excluded.attendees, pre_meeting_minutes.attendees),
                writer = COALESCE(excluded.writer, pre_meeting_minutes.writer),
                reviewer = COALESCE(excluded.reviewer, pre_meeting_minutes.reviewer),
                purchase_items = COALESCE(excluded.purchase_items, pre_meeting_minutes.purchase_items),
                tech_quality = COALESCE(excluded.tech_quality, pre_meeting_minutes.tech_quality),
                acceptance = COALESCE(excluded.acceptance, pre_meeting_minutes.acceptance),
                payment_terms = COALESCE(excluded.payment_terms, pre_meeting_minutes.payment_terms),
                cost_rows = COALESCE(excluded.cost_rows, pre_meeting_minutes.cost_rows),
                inquiry_sheets = COALESCE(excluded.inquiry_sheets, pre_meeting_minutes.inquiry_sheets),
                version = pre_meeting_minutes.version + 1,
                synced = 0,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&task.project_id)
        .bind(task_id)
        .bind(meeting_time)
        .bind(opt_str(input, &["content"]))
        .bind(opt_str(input, &["host"]))
        .bind(opt_str(input, &["attendees"]))
        .bind(opt_str(input, &["writer"]))
        .bind(opt_str(input, &["reviewer"]))
        .bind(dump("purchaseItems"))
        .bind(opt_str(input, &["techQuality"]))
        .bind(opt_str(input, &["acceptance"]))
        .bind(opt_str(input, &["paymentTerms"]))
        .bind(dump("costRows"))
        .bind(dump("inquirySheets"))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM pre_meeting_minutes WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::Internal("保存采前会会议纪要失败".into()))?;
        Ok(serde_json::to_value(row_to_pre_meeting(&row)).unwrap_or(Value::Null))
    }

    pub async fn get_notice(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用采购公告模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "NOTICE").unwrap_or(1) as i64;
        let reached = task.stage >= stage_idx;
        let published = task.stage > stage_idx;
        let (status, status_label) = stage_status_fields(published);
        let row = sqlx::query(
            "SELECT * FROM procurement_notices WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let total_rows = sqlx::query(
            "SELECT material_name, spec, unit, qty FROM procurement_total_items WHERE task_id = ? AND deleted = 0 ORDER BY sort_order ASC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let purchase_items: Vec<Value> = total_rows
            .into_iter()
            .map(|ir| json!({
                "materialName": ir.try_get::<String, _>("material_name").unwrap_or_default(),
                "spec": ir.try_get::<Option<String>, _>("spec").ok().flatten().unwrap_or_default(),
                "unit": ir.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default(),
                "qty": ir.try_get::<Option<f64>, _>("qty").ok().flatten(),
                "remark": "",
            }))
            .collect();
        let data = row
            .map(|r| serde_json::to_value(row_to_notice(&r)).unwrap_or(Value::Null))
            .unwrap_or(Value::Null);
        let task_val = self.decorate_task(task).await?;
        Ok(json!({
            "task": task_val,
            "stageIndex": stage_idx,
            "reached": reached,
            "editable": reached && !published,
            "published": published,
            "status": status,
            "statusLabel": status_label,
            "purchaseItems": purchase_items,
            "data": data,
        }))
    }

    pub async fn save_notice(&self, task_id: &str, input: &Value) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用采购公告模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "NOTICE").unwrap_or(1) as i64;
        if task.stage < stage_idx {
            return Err(DomainError::BadRequest("请先发布前置阶段后再编制采购公告".into()));
        }
        if let Some(ex_row) = sqlx::query("SELECT version FROM procurement_notices WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            check_opt_version(input, ex_row.try_get("version").unwrap_or(0))?;
        }
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        let proc_time = parse_date_ms(input.get("procurementTime"))?;
        let contacts = input.get("contacts").and_then(|v| serde_json::to_string(v).ok());
        let phones = input
            .get("contactPhones")
            .and_then(|v| serde_json::to_string(v).ok());

        sqlx::query(
            r#"INSERT INTO procurement_notices (
                id, project_id, task_id, procurement_no, procurement_time, content,
                tech_quality, acceptance_method, payment_method, contacts, contact_phones,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)
            ON CONFLICT(task_id) DO UPDATE SET
                procurement_no = COALESCE(excluded.procurement_no, procurement_notices.procurement_no),
                procurement_time = COALESCE(excluded.procurement_time, procurement_notices.procurement_time),
                content = COALESCE(excluded.content, procurement_notices.content),
                tech_quality = COALESCE(excluded.tech_quality, procurement_notices.tech_quality),
                acceptance_method = COALESCE(excluded.acceptance_method, procurement_notices.acceptance_method),
                payment_method = COALESCE(excluded.payment_method, procurement_notices.payment_method),
                contacts = COALESCE(excluded.contacts, procurement_notices.contacts),
                contact_phones = COALESCE(excluded.contact_phones, procurement_notices.contact_phones),
                version = procurement_notices.version + 1,
                synced = 0,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&task.project_id)
        .bind(task_id)
        .bind(opt_str(input, &["procurementNo"]))
        .bind(proc_time)
        .bind(opt_str(input, &["content"]))
        .bind(opt_str(input, &["techQuality"]))
        .bind(opt_str(input, &["acceptanceMethod"]))
        .bind(opt_str(input, &["paymentMethod"]))
        .bind(contacts)
        .bind(phones)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM procurement_notices WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::Internal("保存采购公告失败".into()))?;
        Ok(serde_json::to_value(row_to_notice(&row)).unwrap_or(Value::Null))
    }

    pub async fn get_document(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用采购文件模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let notice_idx = chain.iter().position(|(k, _, _)| *k == "NOTICE").unwrap_or(1) as i64;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "DOCUMENT").unwrap_or(2) as i64;
        let reached = task.stage >= stage_idx;
        let published = task.stage > stage_idx;
        let (status, status_label) = stage_status_fields(published);
        let row = sqlx::query(
            "SELECT * FROM procurement_documents WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let notice_row = sqlx::query(
            "SELECT procurement_no, content FROM procurement_notices WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let notice_val = notice_row.map(|nr| json!({
            "procurementNo": nr.try_get::<Option<String>, _>("procurement_no").ok().flatten().unwrap_or_default(),
            "content": nr.try_get::<Option<String>, _>("content").ok().flatten().unwrap_or_default(),
            "techQuality": task.tech_quality,
            "acceptanceMethod": task.acceptance_method,
            "paymentMethod": task.payment_method,
        }));
        let total_rows = sqlx::query(
            "SELECT material_name, spec, unit, qty FROM procurement_total_items WHERE task_id = ? AND deleted = 0 ORDER BY sort_order ASC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let purchase_items: Vec<Value> = total_rows
            .into_iter()
            .map(|ir| json!({
                "materialName": ir.try_get::<String, _>("material_name").unwrap_or_default(),
                "spec": ir.try_get::<Option<String>, _>("spec").ok().flatten().unwrap_or_default(),
                "unit": ir.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default(),
                "qty": ir.try_get::<Option<f64>, _>("qty").ok().flatten(),
                "preTaxPrice": Value::Null,
                "taxRate": Value::Null,
                "unitPrice": Value::Null,
                "amount": Value::Null,
                "remark": "",
            }))
            .collect();
        let data = row
            .map(|r| serde_json::to_value(row_to_document(&r)).unwrap_or(Value::Null))
            .unwrap_or(Value::Null);
        let notice_completed = task.stage > notice_idx;
        let task_val = self.decorate_task(task).await?;
        Ok(json!({
            "task": task_val,
            "stageIndex": stage_idx,
            "noticeStageIndex": notice_idx,
            "noticeCompleted": notice_completed,
            "reached": reached,
            "editable": reached && !published,
            "published": published,
            "status": status,
            "statusLabel": status_label,
            "notice": notice_val,
            "purchaseItems": purchase_items,
            "data": data,
        }))
    }

    pub async fn save_document(&self, task_id: &str, input: &Value) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用采购文件模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "DOCUMENT").unwrap_or(2) as i64;
        if task.stage < stage_idx {
            return Err(DomainError::BadRequest("请先发布采购公告（采购公告已完成）后再编制采购文件".into()));
        }
        if let Some(ex_row) = sqlx::query("SELECT version FROM procurement_documents WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            check_opt_version(input, ex_row.try_get("version").unwrap_or(0))?;
        }
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        let proc_time = parse_date_ms(input.get("procurementTime"))?;
        let deposit = num_from_val(input.get("responseDeposit"));
        sqlx::query(
            r#"INSERT INTO procurement_documents (
                id, project_id, task_id, procurement_time, response_deposit, quote_description,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)
            ON CONFLICT(task_id) DO UPDATE SET
                procurement_time = COALESCE(excluded.procurement_time, procurement_documents.procurement_time),
                response_deposit = COALESCE(excluded.response_deposit, procurement_documents.response_deposit),
                quote_description = COALESCE(excluded.quote_description, procurement_documents.quote_description),
                version = procurement_documents.version + 1,
                synced = 0,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&task.project_id)
        .bind(task_id)
        .bind(proc_time)
        .bind(deposit)
        .bind(opt_str(input, &["quoteDescription"]))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM procurement_documents WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::Internal("保存采购文件失败".into()))?;
        Ok(serde_json::to_value(row_to_document(&row)).unwrap_or(Value::Null))
    }

    pub async fn get_task_contract_template(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let is_lease = task.procurement_category.as_deref() == Some("租赁");
        let cat = match task.task_type.as_str() {
            "EMERGENCY" => "EMERGENCY",
            "FRAMEWORK" => if is_lease { "LEASE_EXEC" } else { "PURCHASE_EXEC" },
            _ => if is_lease { "LEASE" } else { "PURCHASE" },
        };
        let row = sqlx::query(
            "SELECT * FROM contract_templates WHERE category_code = ? AND status = 1 AND deleted = 0 ORDER BY version DESC LIMIT 1",
        )
        .bind(cat)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(json!({
            "categoryCode": cat,
            "template": row.map(|r| super::template::row_to_contract_template(&r, vec![])),
        }))
    }

    pub async fn get_result_report(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用成交报告模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let doc_idx = chain.iter().position(|(k, _, _)| *k == "DOCUMENT").unwrap_or(2) as i64;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "RESULT_REPORT").unwrap_or(3) as i64;
        let reached = task.stage >= stage_idx;
        let published = task.stage > stage_idx;
        let (status, status_label) = stage_status_fields(published);
        let row = sqlx::query(
            "SELECT * FROM procurement_result_reports WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let doc_val = sqlx::query("SELECT * FROM procurement_documents WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
            .map(|r| serde_json::to_value(row_to_document(&r)).unwrap_or(Value::Null));
        let notice_content: Option<String> = sqlx::query_scalar(
            "SELECT content FROM procurement_notices WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let estimated_yuan = self.stage_estimated_amount_yuan(task_id).await;
        let (suppliers, candidates, data) = if let Some(r) = row {
            let rr = row_to_result_report(&r);
            let s = rr.suppliers.clone();
            let c = rr.candidates.clone();
            (s, c, serde_json::to_value(rr).unwrap_or(Value::Null))
        } else {
            (json!([]), json!([]), Value::Null)
        };
        let content = notice_content.unwrap_or_else(|| task.content.clone());
        let doc_completed = task.stage > doc_idx;
        let task_val = self.decorate_task(task).await?;
        Ok(json!({
            "task": task_val,
            "stageIndex": stage_idx,
            "documentStageIndex": doc_idx,
            "documentCompleted": doc_completed,
            "reached": reached,
            "editable": reached && !published,
            "published": published,
            "status": status,
            "statusLabel": status_label,
            "content": content,
            "estimatedAmount": calc_round2(Some(estimated_yuan)),
            "document": doc_val,
            "suppliers": suppliers,
            "candidates": candidates,
            "data": data,
        }))
    }

    pub async fn save_result_report(&self, task_id: &str, input: &Value) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用成交报告模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "RESULT_REPORT").unwrap_or(3) as i64;
        if task.stage < stage_idx {
            return Err(DomainError::BadRequest("请先发布采购文件（采购文件已完成）后再编制成交报告".into()));
        }
        if let Some(ex_row) = sqlx::query("SELECT version FROM procurement_result_reports WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            check_opt_version(input, ex_row.try_get("version").unwrap_or(0))?;
        }
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        let open_time = parse_date_ms(input.get("openTime"))?;
        let dump = |k: &str| input.get(k).and_then(|v| serde_json::to_string(v).ok());

        sqlx::query(
            r#"INSERT INTO procurement_result_reports (
                id, project_id, task_id, unit_count, open_time, open_place, review_members,
                approved_count, participant_count, abstain_count, valid_file_count,
                suppliers, candidates, version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)
            ON CONFLICT(task_id) DO UPDATE SET
                unit_count = COALESCE(excluded.unit_count, procurement_result_reports.unit_count),
                open_time = COALESCE(excluded.open_time, procurement_result_reports.open_time),
                open_place = COALESCE(excluded.open_place, procurement_result_reports.open_place),
                review_members = COALESCE(excluded.review_members, procurement_result_reports.review_members),
                approved_count = COALESCE(excluded.approved_count, procurement_result_reports.approved_count),
                participant_count = COALESCE(excluded.participant_count, procurement_result_reports.participant_count),
                abstain_count = COALESCE(excluded.abstain_count, procurement_result_reports.abstain_count),
                valid_file_count = COALESCE(excluded.valid_file_count, procurement_result_reports.valid_file_count),
                suppliers = COALESCE(excluded.suppliers, procurement_result_reports.suppliers),
                candidates = COALESCE(excluded.candidates, procurement_result_reports.candidates),
                version = procurement_result_reports.version + 1,
                synced = 0,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&task.project_id)
        .bind(task_id)
        .bind(input.get("unitCount").and_then(|v| v.as_i64()))
        .bind(open_time)
        .bind(opt_str(input, &["openPlace"]))
        .bind(opt_str(input, &["reviewMembers"]))
        .bind(input.get("approvedCount").and_then(|v| v.as_i64()))
        .bind(input.get("participantCount").and_then(|v| v.as_i64()))
        .bind(input.get("abstainCount").and_then(|v| v.as_i64()))
        .bind(input.get("validFileCount").and_then(|v| v.as_i64()))
        .bind(dump("suppliers"))
        .bind(dump("candidates"))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        // Sync suppliers JSON into procurement_bidders if provided
        if let Some(sups) = input.get("suppliers").and_then(|v| v.as_array()) {
            self.sync_bidders_from_suppliers(&task.project_id, task_id, sups)
                .await?;
        }

        let row = sqlx::query("SELECT * FROM procurement_result_reports WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::Internal("保存成交报告失败".into()))?;
        Ok(serde_json::to_value(row_to_result_report(&row)).unwrap_or(Value::Null))
    }

    async fn sync_bidders_from_suppliers(
        &self,
        project_id: &str,
        task_id: &str,
        sups: &[Value],
    ) -> DomainResult<()> {
        let now = now_ms();
        for (idx, s) in sups.iter().enumerate() {
            let Some(name) = opt_str(s, &["bidderName", "name", "unitName"]) else {
                continue;
            };
            let sup_id: Option<String> = sqlx::query_scalar(
                "SELECT id FROM suppliers WHERE name = ? AND deleted = 0 LIMIT 1",
            )
            .bind(&name)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten();
            let bid = Uuid::new_v4().simple().to_string();
            let passed_first = opt_str(s, &["passedFirst"]);
            let status = bidder_status_when_not_won(passed_first.as_deref());
            sqlx::query(
                r#"INSERT INTO procurement_bidders (
                    id, project_id, task_id, supplier_id, bidder_name, seq,
                    deposit_paid, sealed, passed_first, first_pre_tax_total, first_tax,
                    second_pre_tax_total, second_tax, final_pre_tax_total, status,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?, 0, 0, 0, ?, ?)
                ON CONFLICT(task_id, bidder_name) DO UPDATE SET
                    supplier_id = COALESCE(excluded.supplier_id, procurement_bidders.supplier_id),
                    seq = excluded.seq,
                    deposit_paid = COALESCE(excluded.deposit_paid, procurement_bidders.deposit_paid),
                    sealed = COALESCE(excluded.sealed, procurement_bidders.sealed),
                    passed_first = COALESCE(excluded.passed_first, procurement_bidders.passed_first),
                    first_pre_tax_total = COALESCE(excluded.first_pre_tax_total, procurement_bidders.first_pre_tax_total),
                    first_tax = COALESCE(excluded.first_tax, procurement_bidders.first_tax),
                    second_pre_tax_total = COALESCE(excluded.second_pre_tax_total, procurement_bidders.second_pre_tax_total),
                    second_tax = COALESCE(excluded.second_tax, procurement_bidders.second_tax),
                    updated_at = excluded.updated_at"#,
            )
            .bind(&bid)
            .bind(project_id)
            .bind(task_id)
            .bind(sup_id)
            .bind(&name)
            .bind((idx + 1) as i64)
            .bind(opt_str(s, &["depositPaid"]))
            .bind(opt_str(s, &["sealed"]))
            .bind(&passed_first)
            .bind(num_from_val(s.get("firstPreTaxTotal")))
            .bind(num_from_val(s.get("firstTax")))
            .bind(num_from_val(s.get("secondPreTaxTotal")))
            .bind(num_from_val(s.get("secondTax")))
            .bind(status)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(())
    }

    pub fn result_report_template_xlsx(&self) -> DomainResult<Vec<u8>> {
        let headers = [
            "序号",
            "响应单位名称",
            "保证金是否缴纳",
            "密封是否完整",
            "是否通过第一轮",
            "第一轮不含税总额",
            "第一轮税金",
            "第二轮不含税总额",
            "第二轮税金",
        ];
        let sample = ["1", "某某供应商有限公司", "是", "是", "是", "100000", "13000", "98000", "12740"];
        crate::local::ooxml::write_xlsx(
            "响应单位情况汇总表",
            &headers,
            &[sample.iter().map(|s| s.to_string()).collect()],
        )
        .map_err(DomainError::Storage)
    }

    pub async fn import_result_report(
        &self,
        task_id: &str,
        bytes: &[u8],
        file_name: &str,
    ) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用成交报告模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "RESULT_REPORT").unwrap_or(3) as i64;
        if task.stage < stage_idx {
            return Err(DomainError::BadRequest("请先发布采购文件（采购文件已完成）后再导入响应单位情况汇总表".into()));
        }
        let rows = crate::local::ooxml::read_xlsx_or_csv(bytes, file_name)
            .map_err(DomainError::BadRequest)?;
        if rows.len() <= 1 {
            return Err(DomainError::BadRequest("响应单位汇总表数据为空".into()));
        }
        let mut suppliers = Vec::new();
        for (idx, r) in rows[1..].iter().enumerate() {
            let name = r.get(1).map(|s| s.trim()).unwrap_or("");
            if name.is_empty() {
                continue;
            }
            let pf = r.get(4).map(|s| s.trim()).unwrap_or("");
            suppliers.push(json!({
                "seq": idx + 1,
                "name": name,
                "bidderName": name,
                "depositPaid": r.get(2).map(|s| s.trim()).unwrap_or("是"),
                "sealed": r.get(3).map(|s| s.trim()).unwrap_or("是"),
                "passedFirst": pf,
                "firstPreTaxTotal": r.get(5).and_then(|s| s.trim().parse::<f64>().ok()),
                "firstTax": r.get(6).and_then(|s| s.trim().parse::<f64>().ok()),
                "secondPreTaxTotal": r.get(7).and_then(|s| s.trim().parse::<f64>().ok()),
                "secondTax": r.get(8).and_then(|s| s.trim().parse::<f64>().ok()),
            }));
        }
        self.save_result_report(
            task_id,
            &json!({
                "unitCount": suppliers.len(),
                "participantCount": suppliers.len(),
                "suppliers": suppliers,
            }),
        )
        .await
    }

    pub async fn reject_result_report(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅单项采购任务支持退回成交报告".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let report_idx = chain
            .iter()
            .position(|(k, _, _)| *k == "RESULT_REPORT")
            .ok_or_else(|| DomainError::BadRequest("当前任务不包含成交报告阶段".into()))?
            as i64;
        if task.stage < report_idx {
            return Err(DomainError::BadRequest("当前尚未进入成交报告阶段".into()));
        }
        let non_draft: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM contracts WHERE task_id = ? AND deleted = 0 AND COALESCE(status,'DRAFT') <> 'DRAFT'",
        )
        .bind(task_id)
        .fetch_one(&self.pool)
        .await
        .unwrap_or(0);
        if non_draft > 0 {
            return Err(DomainError::BadRequest(
                "已存在非草稿状态的关联合同，不可退回成交报告".into(),
            ));
        }

        let now = now_ms();
        let draft_ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM contracts WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        for cid in draft_ids {
            let _ = sqlx::query("DELETE FROM contract_draft_materials WHERE contract_id = ?")
                .bind(&cid)
                .execute(&self.pool)
                .await;
        }
        let _ = sqlx::query("DELETE FROM contracts WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .execute(&self.pool)
            .await;
        let _ = sqlx::query(
            "UPDATE procurement_result_reports SET published_at = NULL, updated_at = ? WHERE task_id = ?",
        )
        .bind(now)
        .bind(task_id)
        .execute(&self.pool)
        .await;
        let _ = sqlx::query(
            "UPDATE procurement_price_compares SET published_at = NULL, updated_at = ? WHERE task_id = ?",
        )
        .bind(now)
        .bind(task_id)
        .execute(&self.pool)
        .await;
        sqlx::query(
            "UPDATE procurement_tasks SET stage = ?, status = 'RESULT_EDITING', version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(report_idx)
        .bind(now)
        .bind(task_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_procurement_task_detail(task_id).await
    }

    pub async fn get_bidders(&self, task_id: &str) -> DomainResult<Value> {
        let _ = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let bidder_rows = sqlx::query(
            "SELECT * FROM procurement_bidders WHERE task_id = ? AND deleted = 0 ORDER BY seq ASC, created_at ASC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let eval_rows = sqlx::query(
            "SELECT * FROM procurement_evaluations WHERE task_id = ? AND deleted = 0 ORDER BY rank ASC, created_at ASC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let bidders: Vec<ProcurementBidder> = bidder_rows.iter().map(row_to_bidder).collect();
        let evaluations: Vec<ProcurementEvaluation> = eval_rows.iter().map(row_to_evaluation).collect();
        Ok(json!({ "bidders": bidders, "evaluations": evaluations }))
    }

    pub async fn save_bidders(&self, task_id: &str, bidders_input: &[Value]) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let now = now_ms();
        for b in bidders_input {
            let id = opt_str(b, &["id"]);
            let bidder_name = opt_str(b, &["bidderName"]);
            let existing_row = if let Some(ref bid) = id {
                sqlx::query("SELECT * FROM procurement_bidders WHERE id = ? AND task_id = ? AND deleted = 0")
                    .bind(bid)
                    .bind(task_id)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(db_err)?
            } else if let Some(ref bn) = bidder_name {
                sqlx::query("SELECT * FROM procurement_bidders WHERE bidder_name = ? AND task_id = ? AND deleted = 0")
                    .bind(bn)
                    .bind(task_id)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(db_err)?
            } else {
                None
            };

            if let Some(er) = existing_row {
                let ex = row_to_bidder(&er);
                let req_status = opt_str(b, &["status"]).unwrap_or_else(|| ex.status.clone());
                let status = if req_status == "WON" {
                    "WON".to_string()
                } else if ex.status == "WON" && req_status != "WON" {
                    bidder_status_when_not_won(Some(&ex.passed_first)).to_string()
                } else {
                    req_status
                };
                let final_price = if b.get("finalPreTaxTotal").is_some() {
                    num_from_val(b.get("finalPreTaxTotal"))
                } else {
                    ex.final_pre_tax_total
                };
                sqlx::query(
                    "UPDATE procurement_bidders SET status = ?, bid_file_url = ?, final_pre_tax_total = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(&status)
                .bind(if b.get("bidFileUrl").is_some() { opt_str(b, &["bidFileUrl"]) } else { Some(ex.bid_file_url) })
                .bind(final_price)
                .bind(if b.get("remark").is_some() { opt_str(b, &["remark"]) } else { Some(ex.remark) })
                .bind(now)
                .bind(&ex.id)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            } else if let Some(bn) = bidder_name {
                let nid = id.unwrap_or_else(|| Uuid::new_v4().simple().to_string());
                let passed_first = opt_str(b, &["passedFirst"]);
                let status = opt_str(b, &["status"]).unwrap_or_else(|| {
                    bidder_status_when_not_won(passed_first.as_deref()).to_string()
                });
                sqlx::query(
                    r#"INSERT INTO procurement_bidders (
                        id, project_id, task_id, supplier_id, bidder_name, seq, deposit_paid,
                        sealed, passed_first, first_pre_tax_total, first_tax,
                        second_pre_tax_total, second_tax, final_pre_tax_total, status,
                        bid_file_url, remark, version, synced, deleted, created_at, updated_at
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                )
                .bind(&nid)
                .bind(&task.project_id)
                .bind(task_id)
                .bind(opt_str(b, &["supplierId"]))
                .bind(&bn)
                .bind(b.get("seq").and_then(|v| v.as_i64()))
                .bind(opt_str(b, &["depositPaid"]))
                .bind(opt_str(b, &["sealed"]))
                .bind(passed_first)
                .bind(num_from_val(b.get("firstPreTaxTotal")))
                .bind(num_from_val(b.get("firstTax")))
                .bind(num_from_val(b.get("secondPreTaxTotal")))
                .bind(num_from_val(b.get("secondTax")))
                .bind(num_from_val(b.get("finalPreTaxTotal")))
                .bind(&status)
                .bind(opt_str(b, &["bidFileUrl"]))
                .bind(opt_str(b, &["remark"]))
                .bind(now)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            }
        }
        self.get_bidders(task_id).await
    }

    pub async fn save_evaluations(
        &self,
        task_id: &str,
        evaluations: &[Value],
    ) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let now = now_ms();
        sqlx::query("DELETE FROM procurement_evaluations WHERE task_id = ?")
            .bind(task_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        for e in evaluations {
            let bidder_id = opt_str(e, &["bidderId"])
                .ok_or_else(|| DomainError::BadRequest("bidderId 不能为空".into()))?;
            let evaluator = opt_str(e, &["evaluator"])
                .ok_or_else(|| DomainError::BadRequest("evaluator 不能为空".into()))?;
            let eid = Uuid::new_v4().simple().to_string();
            let eval_at = parse_date_ms(e.get("evaluatedAt"))?;
            sqlx::query(
                r#"INSERT INTO procurement_evaluations (
                    id, project_id, task_id, bidder_id, evaluator, score, rank,
                    conclusion, comment, evaluated_at, version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
            )
            .bind(&eid)
            .bind(&task.project_id)
            .bind(task_id)
            .bind(&bidder_id)
            .bind(&evaluator)
            .bind(num_from_val(e.get("score")))
            .bind(e.get("rank").and_then(|v| v.as_i64()))
            .bind(opt_str(e, &["conclusion"]))
            .bind(opt_str(e, &["comment"]))
            .bind(eval_at)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        self.get_bidders(task_id).await
    }

    pub async fn get_price_compare(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" && task.task_type != "FRAMEWORK" {
            return Err(DomainError::BadRequest("仅「单项采购 / 引用框架协议」类型的采购任务可使用采购价格对比表模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let report_idx = chain.iter().position(|(k, _, _)| *k == "RESULT_REPORT").map(|i| i as i64).unwrap_or(-1);
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "PRICE_COMPARE").unwrap_or(1) as i64;
        let reached = task.stage >= stage_idx;
        let published = task.stage > stage_idx;
        let (status, status_label) = stage_status_fields(published);

        let row = sqlx::query(
            "SELECT * FROM procurement_price_compares WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let notice_content: Option<String> = sqlx::query_scalar(
            "SELECT content FROM procurement_notices WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let total_rows = sqlx::query(
            "SELECT * FROM procurement_total_items WHERE task_id = ? AND deleted = 0 ORDER BY sort_order ASC, created_at ASC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let totals: Vec<ProcurementTotalItem> = total_rows.iter().map(row_to_total_item).collect();

        let saved_rows: Vec<Value> = row
            .as_ref()
            .and_then(|r| r.try_get::<Option<String>, _>("items").ok().flatten())
            .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
            .unwrap_or_default();
        let mut saved_map: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
        for (i, sr) in saved_rows.iter().enumerate() {
            if let Some(k) = sr.get("materialBaseId").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                saved_map.insert(k.to_string(), sr.clone());
            } else if let Some(t) = totals.get(i) {
                saved_map.insert(t.id.clone(), sr.clone());
            }
        }
        let items: Vec<Value> = if totals.is_empty() && !saved_rows.is_empty() {
            saved_rows
        } else {
            totals
                .iter()
                .map(|t| {
                    let s = saved_map.get(&t.id);
                    json!({
                        "materialBaseId": t.id,
                        "materialName": t.material_name,
                        "spec": t.spec,
                        "unit": t.unit,
                        "qty": t.qty,
                        "incomePrice": t.income_price,
                        "stdCost": t.std_cost,
                        "planPrice": t.plan_price,
                        "infoPrice": t.info_price,
                        "dealPrice": s.and_then(|x| x.get("dealPrice")).cloned().unwrap_or(Value::Null),
                        "remark": s.and_then(|x| x.get("remark")).and_then(|v| v.as_str()).unwrap_or(""),
                    })
                })
                .collect()
        };

        let data = if let Some(r) = row {
            let mut pc_val = serde_json::to_value(row_to_price_compare(&r)).unwrap_or(Value::Null);
            if let Some(obj) = pc_val.as_object_mut() {
                obj.insert("items".into(), Value::Array(items.clone()));
            }
            pc_val
        } else {
            Value::Null
        };
        let content = notice_content.unwrap_or_else(|| task.content.clone());
        let report_completed = report_idx < 0 || task.stage > report_idx;
        let task_val = self.decorate_task(task).await?;
        Ok(json!({
            "task": task_val,
            "stageIndex": stage_idx,
            "resultReportStageIndex": report_idx,
            "resultReportCompleted": report_completed,
            "reached": reached,
            "editable": reached && !published,
            "published": published,
            "status": status,
            "statusLabel": status_label,
            "content": content,
            "items": items,
            "data": data,
        }))
    }

    pub async fn save_price_compare(&self, task_id: &str, input: &Value) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" && task.task_type != "FRAMEWORK" {
            return Err(DomainError::BadRequest("仅「单项采购 / 引用框架协议」类型的采购任务可使用采购价格对比表模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "PRICE_COMPARE").unwrap_or(1) as i64;
        if task.stage < stage_idx {
            return Err(DomainError::BadRequest("请先发布前置阶段后再编制采购价格对比表".into()));
        }
        if let Some(pm) = opt_str(input, &["pricingMethod"]) {
            if pm != "FIXED" && pm != "FLOATING" {
                return Err(DomainError::BadRequest("无效的计价方式，只允许 FIXED 或 FLOATING".into()));
            }
        }
        if let Some(ex_row) = sqlx::query("SELECT version FROM procurement_price_compares WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            check_opt_version(input, ex_row.try_get("version").unwrap_or(0))?;
        }
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        let items_str = input.get("items").and_then(|v| {
            if v.is_string() {
                v.as_str().map(str::to_string)
            } else {
                serde_json::to_string(v).ok()
            }
        });
        sqlx::query(
            r#"INSERT INTO procurement_price_compares (
                id, project_id, task_id, pricing_method, benefit_analysis, items,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)
            ON CONFLICT(task_id) DO UPDATE SET
                pricing_method = COALESCE(excluded.pricing_method, procurement_price_compares.pricing_method),
                benefit_analysis = COALESCE(excluded.benefit_analysis, procurement_price_compares.benefit_analysis),
                items = COALESCE(excluded.items, procurement_price_compares.items),
                version = procurement_price_compares.version + 1,
                synced = 0,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&task.project_id)
        .bind(task_id)
        .bind(opt_str(input, &["pricingMethod"]))
        .bind(opt_str(input, &["benefitAnalysis"]))
        .bind(items_str)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM procurement_price_compares WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::Internal("保存采购价格对比表失败".into()))?;
        Ok(serde_json::to_value(row_to_price_compare(&row)).unwrap_or(Value::Null))
    }

    pub async fn publish_procurement_task(&self, task_id: &str) -> DomainResult<Value> {
        let mut task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;

        let mut pre_meeting_required = task.pre_meeting_required;
        if task.stage == 0 && task.task_type == "SINGLE" {
            let amount_yuan = self.stage_estimated_amount_yuan(task_id).await;
            pre_meeting_required = amount_yuan >= 1_000_000.0;
        }
        let chain = stage_chain(&task.task_type, pre_meeting_required)?;
        let cur_idx = task.stage as usize;
        if cur_idx >= chain.len() {
            return Err(DomainError::BadRequest("采购任务全部阶段已发布".into()));
        }

        let (stage_key, _, _) = chain[cur_idx];
        match stage_key {
            "TOTAL_LIST" => {
                let cnt: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM procurement_total_items WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_one(&self.pool)
                .await
                .unwrap_or(0);
                if cnt == 0 {
                    return Err(DomainError::BadRequest(
                        "请先编制总采购清单（至少一条明细）后再发布".into(),
                    ));
                }
            }
            "FRAMEWORK_EXPLAIN" => {
                let row = sqlx::query(
                    "SELECT framework_intro, reference_suppliers FROM framework_explanations WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let intro_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("framework_intro").ok().flatten())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if !intro_ok {
                    return Err(DomainError::BadRequest(
                        "请先编辑并保存框架协议事前说明（至少填写框架简介）后再发布".into(),
                    ));
                }
                let ref_sups: Vec<Value> = row
                    .and_then(|r| r.try_get::<Option<String>, _>("reference_suppliers").ok().flatten())
                    .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
                    .unwrap_or_default();
                let has_sup = ref_sups.iter().any(|r| {
                    r.get("supplier")
                        .and_then(|v| v.as_str())
                        .map(|s| !s.trim().is_empty())
                        .unwrap_or(false)
                });
                if !has_sup {
                    return Err(DomainError::BadRequest(
                        "请先在「引用供应商及金额」中勾选至少一家单位后再发布框架协议事前说明".into(),
                    ));
                }
            }
            "PRE_MEETING" => {
                let row = sqlx::query(
                    "SELECT meeting_time, content FROM pre_meeting_minutes WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let mt_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<i64>, _>("meeting_time").ok().flatten())
                    .is_some();
                let content_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("content").ok().flatten())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if !mt_ok || !content_ok {
                    return Err(DomainError::BadRequest(
                        "请先编辑并保存采前会会议纪要（至少填写会议时间与采购内容）后再发布".into(),
                    ));
                }
            }
            "NOTICE" => {
                let row = sqlx::query(
                    "SELECT procurement_no, procurement_time, content FROM procurement_notices WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let no_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("procurement_no").ok().flatten())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                let pt_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<i64>, _>("procurement_time").ok().flatten())
                    .is_some();
                let content_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("content").ok().flatten())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if !no_ok || !pt_ok || !content_ok {
                    return Err(DomainError::BadRequest(
                        "请先编辑并保存采购公告（至少填写采购编号、采购时间与采购内容）后再发布".into(),
                    ));
                }
            }
            "DOCUMENT" => {
                let row = sqlx::query(
                    "SELECT procurement_time, response_deposit FROM procurement_documents WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let pt_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<i64>, _>("procurement_time").ok().flatten())
                    .is_some();
                let dep_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<f64>, _>("response_deposit").ok().flatten())
                    .is_some();
                if !pt_ok || !dep_ok {
                    return Err(DomainError::BadRequest(
                        "请先编辑并保存采购文件（至少填写采购时间与响应保证金）后再发布".into(),
                    ));
                }
            }
            "RESULT_REPORT" => {
                let row = sqlx::query(
                    "SELECT open_time, suppliers FROM procurement_result_reports WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let ot_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<i64>, _>("open_time").ok().flatten())
                    .is_some();
                if !ot_ok {
                    return Err(DomainError::BadRequest(
                        "请先编辑并保存成交报告（至少填写采购开启时间）后再发布".into(),
                    ));
                }
                let sup_cnt = row
                    .and_then(|r| r.try_get::<Option<String>, _>("suppliers").ok().flatten())
                    .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
                    .map(|v| v.len())
                    .unwrap_or(0);
                if sup_cnt == 0 {
                    return Err(DomainError::BadRequest(
                        "请先导入「响应单位情况汇总表」（至少一条响应单位）后再发布".into(),
                    ));
                }
            }
            "PRICE_COMPARE" => {
                let row = sqlx::query(
                    "SELECT pricing_method, benefit_analysis FROM procurement_price_compares WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let pm_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("pricing_method").ok().flatten())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                let ba_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("benefit_analysis").ok().flatten())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if !pm_ok || !ba_ok {
                    return Err(DomainError::BadRequest(
                        "请先编辑并保存采购价格对比表（至少填写计价方式与采购效益分析说明）后再发布".into(),
                    ));
                }
            }
            _ => {}
        }

        let now = now_ms();
        match stage_key {
            "FRAMEWORK_EXPLAIN" => {
                let _ = sqlx::query("UPDATE framework_explanations SET published_at = COALESCE(published_at, ?), updated_at = ? WHERE task_id = ?")
                    .bind(now).bind(now).bind(task_id).execute(&self.pool).await;
            }
            "PRE_MEETING" => {
                let _ = sqlx::query("UPDATE pre_meeting_minutes SET published_at = COALESCE(published_at, ?), updated_at = ? WHERE task_id = ?")
                    .bind(now).bind(now).bind(task_id).execute(&self.pool).await;
            }
            "NOTICE" => {
                let _ = sqlx::query("UPDATE procurement_notices SET published_at = COALESCE(published_at, ?), updated_at = ? WHERE task_id = ?")
                    .bind(now).bind(now).bind(task_id).execute(&self.pool).await;
            }
            "DOCUMENT" => {
                let _ = sqlx::query("UPDATE procurement_documents SET published_at = COALESCE(published_at, ?), updated_at = ? WHERE task_id = ?")
                    .bind(now).bind(now).bind(task_id).execute(&self.pool).await;
            }
            "RESULT_REPORT" => {
                let _ = sqlx::query("UPDATE procurement_result_reports SET published_at = COALESCE(published_at, ?), updated_at = ? WHERE task_id = ?")
                    .bind(now).bind(now).bind(task_id).execute(&self.pool).await;
            }
            "PRICE_COMPARE" => {
                let _ = sqlx::query("UPDATE procurement_price_compares SET published_at = COALESCE(published_at, ?), updated_at = ? WHERE task_id = ?")
                    .bind(now).bind(now).bind(task_id).execute(&self.pool).await;
            }
            _ => {}
        }

        task.pre_meeting_required = pre_meeting_required;
        let next_stage = (cur_idx + 1) as i64;
        let next_status = if next_stage >= chain.len() as i64 {
            let existing_cnt: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM contracts WHERE task_id = ? AND deleted = 0",
            )
            .bind(task_id)
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0);
            if existing_cnt == 0 {
                self.auto_create_draft_contracts_for_task(&task).await?;
            }
            "CONTRACT_EDITING"
        } else {
            chain[next_stage as usize].2
        };

        sqlx::query(
            "UPDATE procurement_tasks SET stage = ?, status = ?, pre_meeting_required = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(next_stage)
        .bind(next_status)
        .bind(if pre_meeting_required { 1_i64 } else { 0_i64 })
        .bind(now)
        .bind(task_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        if task.task_type == "FRAMEWORK" && stage_key == "PRICE_COMPARE" {
            let fe_rows: Option<String> = sqlx::query_scalar(
                "SELECT price_compare_rows FROM framework_explanations WHERE task_id = ? AND deleted = 0",
            )
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
            .flatten();
            if fe_rows.map(|s| s.trim().is_empty()).unwrap_or(true) {
                let _ = self.import_price_compare_to_framework(task_id).await;
            }
        }

        self.get_procurement_task_detail(task_id).await
    }

    async fn auto_create_draft_contracts_for_task(&self, task: &ProcurementTask) -> DomainResult<()> {
        let mut units: Vec<(Option<String>, Option<String>, Option<f64>)> = Vec::new();
        if task.task_type == "SINGLE" {
            let rows = sqlx::query(
                "SELECT * FROM procurement_bidders WHERE task_id = ? AND status = 'WON' AND deleted = 0 ORDER BY seq ASC",
            )
            .bind(&task.id)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();
            for r in rows {
                let b = row_to_bidder(&r);
                let amt = b.final_pre_tax_total.or_else(|| {
                    if b.passed_first.trim() == "是" {
                        b.second_pre_tax_total.or(b.first_pre_tax_total)
                    } else {
                        b.first_pre_tax_total
                    }
                });
                units.push((Some(b.bidder_name), b.supplier_id, amt));
            }
        } else if task.task_type == "FRAMEWORK" {
            let fe = self.get_framework_explanation(&task.id).await?;
            let fe_data = fe.get("data").unwrap_or(&fe);
            if let Some(arr) = fe_data.get("referenceSuppliers").and_then(|v| v.as_array()) {
                for item in arr {
                    let sname = opt_str(item, &["supplier", "name"]);
                    let amt = num_from_val(item.get("amount"));
                    if sname.is_some() {
                        units.push((sname, None, amt));
                    }
                }
            }
        }
        if units.is_empty() {
            units.push((None, None, None));
        }

        let now = now_ms();
        let is_lease = task.procurement_category.as_deref() == Some("租赁");
        let type_code = match task.task_type.as_str() {
            "EMERGENCY" => "EMERGENCY",
            "FRAMEWORK" => if is_lease { "LEASE_EXEC" } else { "PURCHASE_EXEC" },
            _ => if is_lease { "LEASE" } else { "PURCHASE" },
        };
        let type_name = match type_code {
            "PURCHASE" => "采购合同",
            "LEASE" => "租赁合同",
            "PURCHASE_EXEC" => "采购执行合同",
            "LEASE_EXEC" => "租赁执行合同",
            _ => "紧急采购合同",
        };
        let tpl_rows = sqlx::query(
            "SELECT id, name FROM contract_templates WHERE status = 1 AND deleted = 0 AND name LIKE ? ORDER BY created_at ASC",
        )
        .bind(format!("%{}%", type_name))
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let want_exec = type_code.ends_with("_EXEC");
        let mut template_id: Option<String> = tpl_rows
            .iter()
            .find(|r| {
                let n: String = r.try_get("name").unwrap_or_default();
                if want_exec { n.contains("执行") } else { !n.contains("执行") }
            })
            .or_else(|| tpl_rows.first())
            .and_then(|r| r.try_get::<String, _>("id").ok());
        if template_id.is_none() {
            template_id = sqlx::query_scalar(
                "SELECT id FROM contract_templates WHERE category_code = ? AND status = 1 AND deleted = 0 ORDER BY version DESC LIMIT 1",
            )
            .bind(type_code)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten();
        }
        let is_framework = if task.task_type == "FRAMEWORK" { "Y" } else { "N" };
        let form_data = serde_json::to_string(&json!({
            "技术质量标准": task.tech_quality,
            "验收方式": task.acceptance_method,
            "付款方式": task.payment_method,
        }))
        .ok();
        let total_items = sqlx::query(
            "SELECT material_base_id, unit, qty, plan_price, sort_order FROM procurement_total_items WHERE task_id = ? AND deleted = 0 ORDER BY sort_order ASC",
        )
        .bind(&task.id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        for (idx, (unit_name, sup_id, amt)) in units.into_iter().enumerate() {
            let cid = Uuid::new_v4().simple().to_string();
            let cname = match unit_name {
                Some(ref u) => format!("{}（{}）", task.content, u),
                None => task.content.clone(),
            };
            let code = format!("{}-HT-{:02}", task.task_no, idx + 1);
            sqlx::query(
                r#"INSERT INTO contracts (
                    id, project_id, contract_code, code, name, type_code, supplier_id,
                    contract_amount, amount, status, task_id, is_framework, template_id, form_data,
                    technical_clause_id, quality_clause_id, payment_clause_id, acceptance_clause_id,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'DRAFT', ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
            )
            .bind(&cid)
            .bind(&task.project_id)
            .bind(&code)
            .bind(&code)
            .bind(&cname)
            .bind(type_code)
            .bind(sup_id)
            .bind(amt)
            .bind(amt)
            .bind(&task.id)
            .bind(is_framework)
            .bind(&template_id)
            .bind(&form_data)
            .bind(&task.technical_clause_id)
            .bind(&task.quality_clause_id)
            .bind(&task.payment_clause_id)
            .bind(&task.acceptance_clause_id)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

            for (m_idx, ti) in total_items.iter().enumerate() {
                let dmid = Uuid::new_v4().simple().to_string();
                let mb_id: String = ti.try_get("material_base_id").unwrap_or_default();
                let unit: Option<String> = ti.try_get("unit").ok().flatten();
                let qty: Option<f64> = ti.try_get("qty").ok().flatten();
                let plan_price: Option<f64> = ti.try_get("plan_price").ok().flatten();
                let sort_order: i64 = ti.try_get("sort_order").unwrap_or(m_idx as i64);
                sqlx::query(
                    r#"INSERT INTO contract_draft_materials (
                        id, contract_id, material_base_id, seq_no, unit, qty, price_before_tax, sort_order, created_at, updated_at
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
                )
                .bind(&dmid)
                .bind(&cid)
                .bind(&mb_id)
                .bind((m_idx + 1) as i64)
                .bind(&unit)
                .bind(qty)
                .bind(plan_price)
                .bind(sort_order)
                .bind(now)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            }
        }
        Ok(())
    }

    pub async fn sync_contract_status(&self, task_id: &str) -> DomainResult<Value> {
        let _ = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let contract_status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM contracts WHERE task_id = ? AND deleted = 0 ORDER BY created_at DESC LIMIT 1",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()
        .flatten();
        let next_status = match contract_status.as_deref() {
            Some("SIGNED") => "COMPLETED",
            Some("APPROVING") => "CONTRACT_APPROVING",
            _ => "CONTRACT_EDITING",
        };
        sqlx::query(
            "UPDATE procurement_tasks SET status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(next_status)
        .bind(now_ms())
        .bind(task_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_procurement_task_detail(task_id).await
    }

    pub async fn delete_procurement_task(&self, id: &str) -> DomainResult<bool> {
        let task = self
            .get_procurement_task(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        if task.stage >= chain.len() as i64 {
            return Err(DomainError::BadRequest("任务已进入合同阶段，不可删除".into()));
        }
        let now = now_ms();
        sqlx::query(
            "UPDATE procurement_tasks SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    pub async fn delete_procurement_module(
        &self,
        task_id: &str,
        module_key: &str,
    ) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        if task.stage >= chain.len() as i64 {
            return Err(DomainError::BadRequest("任务已进入合同阶段，不可删除模块".into()));
        }
        let norm_key = match module_key {
            "FRAMEWORK_EXPLANATION" => "FRAMEWORK_EXPLAIN",
            other => other,
        };
        let pos = chain
            .iter()
            .position(|(k, _, _)| *k == norm_key)
            .ok_or_else(|| DomainError::BadRequest("无效的采购子模块".into()))?;
        if (pos as i64) > task.stage || task.stage > (pos as i64) + 1 {
            return Err(DomainError::BadRequest("后续阶段已编制/发布，请先删除后面的阶段模块".into()));
        }

        let table = match norm_key {
            "PRE_MEETING" => Some("pre_meeting_minutes"),
            "NOTICE" => Some("procurement_notices"),
            "DOCUMENT" => Some("procurement_documents"),
            "RESULT_REPORT" => Some("procurement_result_reports"),
            "PRICE_COMPARE" => Some("procurement_price_compares"),
            "FRAMEWORK_EXPLAIN" => Some("framework_explanations"),
            _ => None,
        };
        if let Some(tbl) = table {
            let exists: i64 = sqlx::query_scalar(&format!(
                "SELECT COUNT(*) FROM {} WHERE task_id = ? AND deleted = 0",
                tbl
            ))
            .bind(task_id)
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0);
            if exists == 0 {
                return Err(DomainError::NotFound("该模块尚未填写内容".into()));
            }
            sqlx::query(&format!("DELETE FROM {} WHERE task_id = ?", tbl))
                .bind(task_id)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
        }
        let next_stage = pos as i64;
        let next_status = chain[pos].2;
        sqlx::query(
            "UPDATE procurement_tasks SET stage = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(next_stage)
        .bind(next_status)
        .bind(now_ms())
        .bind(task_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_procurement_task_detail(task_id).await
    }
}

impl ProcurementRepo for LocalStore {
    async fn list_tasks(
        &self,
        project_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<Value>, i64)> {
        self.list_procurement_tasks(project_id, query).await
    }

    async fn get_task(&self, id: &str) -> DomainResult<Option<ProcurementTask>> {
        self.get_procurement_task(id).await
    }

    async fn list_templates(
        &self,
        query: &Value,
    ) -> DomainResult<(Vec<ProcurementTemplate>, i64)> {
        self.list_procurement_templates(query).await
    }
}
