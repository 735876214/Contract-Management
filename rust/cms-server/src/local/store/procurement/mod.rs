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

mod templates;
mod tasks;
mod details;
mod report;
mod publish;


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
