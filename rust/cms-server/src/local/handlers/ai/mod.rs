//! Batch 5 · AI 助手全部 38 个 HTTP 路由 (`/api/ai/*`)。

use super::ai_analytics::{
    analytics_fact_numbers, build_download_response, chat_run_sse_frame, execute_analytics_ask,
    list_datasets_payload, numbers_in_text, run_analytics_plan,
};
use super::{authenticate_local, require_permission, require_project_id};
use crate::auth::{request_id_from_headers, ApiError, AuthUser};
use crate::local::ai_client::{
    ai_model_for, ai_public_models, ai_purpose_meta, chat_json, chat_text, quota_consume,
    quota_refund, LlmMessage, LlmOptions,
};
use crate::local::ooxml::{
    col_letter, fill_xlsx_cells, fill_xlsx_table, read_docx_text, read_xlsx_workbook,
    write_docx_from_text, write_simple_pdf, XlsxCell, XlsxValue,
};
use crate::local::store::{
    get_run_buffered_count, get_run_events_from, is_run_stopped, mark_run_finished,
    push_run_event, set_run_stop_flag, LocalStore,
};
use crate::LocalState;
use axum::body::{Body, Bytes};
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method};
use axum::response::Response;
use axum::Json;
use chrono::{Datelike, Local, NaiveDate};
use cms_domain::entities::AiAnalyticsReport;
use cms_domain::ports::AiAnalyticsListFilter;
use cms_domain::{paginate, round2, ApiResponse};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use tokio_stream::wrappers::UnboundedReceiverStream;

// ---------- 1. AI Setting & Status ----------


mod settings;
mod chat;
mod forms;
mod reports;
mod anomaly;
mod assistant;

use self::settings::*;
use self::chat::*;
use self::forms::*;
use self::reports::*;
use self::anomaly::*;
use self::assistant::*;

struct FieldCatalogItem {
    key: &'static str,
    label: &'static str,
    field_type: &'static str,
    scope: &'static str,
    sensitive: bool,
}

const FIELD_CATALOG: &[FieldCatalogItem] = &[
    FieldCatalogItem { key: "project.name", label: "项目名称", field_type: "text", scope: "project", sensitive: false },
    FieldCatalogItem { key: "project.nameAbbr", label: "项目简称", field_type: "text", scope: "project", sensitive: false },
    FieldCatalogItem { key: "project.code", label: "项目编号", field_type: "text", scope: "project", sensitive: false },
    FieldCatalogItem { key: "project.projectManager", label: "项目经理", field_type: "text", scope: "project", sensitive: false },
    FieldCatalogItem { key: "project.selfContractAmount", label: "项目自施合同额(万元)", field_type: "money", scope: "project", sensitive: false },
    FieldCatalogItem { key: "contract.code", label: "合同编号", field_type: "text", scope: "contract", sensitive: false },
    FieldCatalogItem { key: "contract.name", label: "合同名称", field_type: "text", scope: "contract", sensitive: false },
    FieldCatalogItem { key: "contract.supplierName", label: "供应商名称", field_type: "text", scope: "contract", sensitive: false },
    FieldCatalogItem { key: "contract.signDate", label: "签订日期", field_type: "date", scope: "contract", sensitive: false },
    FieldCatalogItem { key: "contract.amount", label: "合同金额(元)", field_type: "money", scope: "contract", sensitive: false },
    FieldCatalogItem { key: "supplier.name", label: "供应商全称", field_type: "text", scope: "supplier", sensitive: false },
    FieldCatalogItem { key: "supplier.legalPerson", label: "法定代表人", field_type: "text", scope: "supplier", sensitive: false },
    FieldCatalogItem { key: "supplier.contactName", label: "联系人", field_type: "text", scope: "supplier", sensitive: false },
    FieldCatalogItem { key: "supplier.contactPhone", label: "联系电话", field_type: "text", scope: "supplier", sensitive: true },
    FieldCatalogItem { key: "supplier.bankName", label: "开户银行", field_type: "text", scope: "supplier", sensitive: false },
    FieldCatalogItem { key: "supplier.bankAccount", label: "银行账号", field_type: "text", scope: "supplier", sensitive: true },
    FieldCatalogItem { key: "stats.contractCount", label: "合同数量", field_type: "number", scope: "stats", sensitive: false },
    FieldCatalogItem { key: "stats.contractAmountTotal", label: "合同金额合计(元)", field_type: "money", scope: "stats", sensitive: false },
    FieldCatalogItem { key: "stats.settlementAmountTotal", label: "累计结算金额(元)", field_type: "money", scope: "stats", sensitive: false },
    FieldCatalogItem { key: "stats.paymentAmountTotal", label: "累计付款金额(元)", field_type: "money", scope: "stats", sensitive: false },
    FieldCatalogItem { key: "stats.invoiceAmountTotal", label: "累计开票金额(元)", field_type: "money", scope: "stats", sensitive: false },
    FieldCatalogItem { key: "stats.unpaidAmount", label: "应付未付金额(元)", field_type: "money", scope: "stats", sensitive: false },
];

fn field_catalog_json() -> Vec<Value> {
    FIELD_CATALOG
        .iter()
        .map(|f| {
            json!({
                "key": f.key,
                "label": f.label,
                "type": f.field_type,
                "scope": f.scope,
                "sensitive": f.sensitive,
            })
        })
        .collect()
}

fn scope_permission(scope: &str) -> &'static str {
    match scope {
        "project" => "project:view",
        "contract" | "stats" | "period" => "contract:view",
        "supplier" => "supplier:view",
        "cross" => "dashboard:view",
        "ledger" => "ledger:view",
        "cost" => "cost:view",
        "procurement" => "procurement:view",
        "asset" => "asset:view",
        "daily" => "daily:view",
        _ => "contract:view",
    }
}

fn looks_like_label(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || t.chars().count() > 24 || t.contains('\n') {
        return false;
    }
    if t.ends_with('。') || t.ends_with('；') || t.ends_with(';') {
        return false;
    }
    if !t.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
        return false;
    }
    // 纯数字/日期/百分比/金额形态：这些是值，不是标签
    if t.chars().all(|c| {
        c.is_ascii_digit()
            || c.is_whitespace()
            || matches!(c, '.' | ',' | ':' | '：' | '-' | '/' | '年' | '月' | '日' | '%' | '元' | '万')
    }) {
        return false;
    }
    true
}

fn is_strong_label(text: &str) -> bool {
    let t = text.trim_end();
    t.ends_with('：') || t.ends_with(':')
}

fn trim_label(text: &str) -> String {
    let collapsed: String = text
        .replace('\u{3000}', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    collapsed
        .trim()
        .trim_end_matches(|c: char| c == '：' || c == ':' || c.is_whitespace())
        .trim()
        .to_string()
}

fn detect_table_regions(cells: &[XlsxCell], max_regions: usize) -> Vec<Value> {
    let mut by_sheet: BTreeMap<&str, HashMap<(usize, usize), &str>> = BTreeMap::new();
    let mut claimed: HashSet<(&str, usize, usize)> = HashSet::new();
    for c in cells {
        let t = c.text.trim();
        if t.is_empty() {
            continue;
        }
        by_sheet
            .entry(c.sheet.as_str())
            .or_default()
            .insert((c.row, c.col), t);
        if looks_like_label(t) && is_strong_label(t) {
            claimed.insert((c.sheet.as_str(), c.row, c.col + 1));
        }
    }

    let mut out = Vec::new();
    for (sheet, grid) in by_sheet {
        let mut rows: Vec<usize> = grid.keys().map(|&(r, _)| r).collect();
        rows.sort_unstable();
        rows.dedup();
        for row in rows {
            let mut row_cells: Vec<(usize, &str)> = grid
                .iter()
                .filter_map(|(&(r, col), &txt)| {
                    if r == row && !claimed.contains(&(sheet, r, col)) {
                        Some((col, txt))
                    } else {
                        None
                    }
                })
                .collect();
            row_cells.sort_by_key(|&(col, _)| col);

            let mut runs: Vec<Vec<(usize, &str)>> = Vec::new();
            let mut run: Vec<(usize, &str)> = Vec::new();
            for (col, txt) in row_cells {
                if let Some(&(prev_col, _)) = run.last() {
                    if col != prev_col + 1 {
                        if run.len() >= 2 {
                            runs.push(std::mem::take(&mut run));
                        } else {
                            run.clear();
                        }
                    }
                }
                run.push((col, txt));
            }
            if run.len() >= 2 {
                runs.push(run);
            }

            for r in runs {
                if out.len() >= max_regions {
                    return out;
                }
                if !r.iter().any(|&(_, txt)| looks_like_label(txt)) {
                    continue;
                }
                let cols: Vec<usize> = r.iter().map(|&(col, _)| col).collect();
                let mut empty_rows = 0usize;
                for rr in (row + 1)..=(row + 500) {
                    if cols.iter().any(|col| grid.contains_key(&(rr, *col))) {
                        break;
                    }
                    empty_rows += 1;
                }
                if empty_rows < 1 {
                    continue;
                }
                let columns: Vec<Value> = r
                    .iter()
                    .map(|&(col, txt)| {
                        json!({
                            "col": col,
                            "letter": col_letter(col),
                            "label": trim_label(txt),
                        })
                    })
                    .collect();
                out.push(json!({
                    "sheet": sheet,
                    "headerRow": row,
                    "startRow": row + 1,
                    "columns": columns,
                    "emptyRows": empty_rows,
                }));
            }
        }
    }
    out
}

struct ParsedMultipart {
    file_name: Option<String>,
    file_bytes: Vec<u8>,
    fields: HashMap<String, String>,
}

async fn read_multipart_form(
    mut multipart: Multipart,
    max_file_bytes: usize,
    rid: Option<String>,
) -> Result<ParsedMultipart, ApiError> {
    let mut file_name = None;
    let mut file_bytes = Vec::new();
    let mut fields = HashMap::new();

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("解析表单失败: {}", e), rid.clone()))?
    {
        let name = field.name().unwrap_or("").to_string();
        if let Some(fname) = field.file_name().map(|s| s.to_string()) {
            let bytes = field
                .bytes()
                .await
                .map_err(|e| ApiError::bad_request(format!("读取上传文件失败: {}", e), rid.clone()))?;
            if bytes.len() > max_file_bytes {
                return Err(ApiError::bad_request(
                    format!("文件超过 {}MB，请拆分后上传", (max_file_bytes / 1024 / 1024).max(1)),
                    rid,
                ));
            }
            file_name = Some(fname);
            file_bytes = bytes.to_vec();
        } else if !name.is_empty() {
            let text = field.text().await.unwrap_or_default();
            fields.insert(name, text);
        }
    }

    Ok(ParsedMultipart {
        file_name,
        file_bytes,
        fields,
    })
}


// ---------- Batch 5 Router ----------

pub fn batch5_routes() -> axum::Router<LocalState> {
    use axum::routing::{get, post};
    axum::Router::new()
        // Settings & status
        .route("/ai/setting", get(get_ai_setting).put(put_ai_setting))
        .route("/ai/setting/test", post(test_ai_setting))
        .route("/ai/status", get(get_ai_status))
        // Prompts & context
        .route("/ai/prompts", get(list_ai_prompts))
        .route("/ai/prompts/:key", get(get_ai_prompt))
        .route("/ai/context", get(list_ai_context))
        .route("/ai/context/:key", get(get_ai_context))
        // Chat & background runs (SSE)
        .route("/ai/chat/status", get(get_chat_status))
        .route("/ai/chat/ask", post(post_chat_ask))
        .route("/ai/chat/ask/stream", post(post_chat_ask_stream))
        .route("/ai/chat/runs", post(post_chat_run))
        .route("/ai/chat/runs/:id", get(get_chat_run_snapshot))
        .route("/ai/chat/runs/:id/stream", get(get_chat_run_stream))
        .route("/ai/chat/runs/:id/stop", post(post_chat_run_stop))
        .route("/ai/chat/records", get(list_chat_records))
        .route("/ai/chat/records/:id", get(get_chat_record))
        // Forms & register
        .route("/ai/forms/inspect", post(post_forms_inspect))
        .route("/ai/forms/fill", post(post_forms_fill))
        .route("/ai/forms/fill-table", post(post_forms_fill_table))
        .route("/ai/register/parse", post(post_register_parse))
        .route("/ai/register/confirm", post(post_register_confirm))
        // Reports, anomalies, alerts, search, profile, forecast, content safety, recommend, agent, scm
        .route("/ai/report/generate", post(post_report_generate))
        .route("/ai/report/export", post(post_report_export))
        .route("/ai/anomaly/window", get(get_anomaly_window))
        .route("/ai/anomaly/payment", get(get_anomaly_payment))
        .route("/ai/anomaly/quote", get(get_anomaly_quote))
        .route("/ai/anomaly/fulfillment", get(get_anomaly_fulfillment))
        .route("/ai/alerts/supplier", get(get_supplier_alerts))
        .route("/ai/search", get(get_ai_search))
        .route("/ai/search/reindex", post(post_ai_search_reindex))
        .route("/ai/profile/supplier", get(get_supplier_profile))
        .route("/ai/forecast/settlement", get(get_settlement_forecast))
        .route("/ai/content/redact", post(post_content_redact))
        .route("/ai/recommend/supplier", get(get_recommend_supplier))
        .route("/ai/agent/plan", post(post_agent_plan))
        .route("/ai/agent/execute", post(post_agent_execute))
        .route("/ai/analysis/supply-chain", get(get_supply_chain_analysis))
        // Analytics (/api/ai/analytics/*)
        .route(
            "/ai/analytics/datasets",
            get(super::ai_analytics::get_analytics_datasets),
        )
        .route(
            "/ai/analytics/plan",
            post(super::ai_analytics::post_analytics_plan),
        )
        .route(
            "/ai/analytics/report",
            post(super::ai_analytics::post_analytics_report),
        )
        .route(
            "/ai/analytics/workbook",
            post(super::ai_analytics::post_analytics_workbook),
        )
        .route(
            "/ai/analytics",
            get(super::ai_analytics::list_analytics_history),
        )
        .route(
            "/ai/analytics/:id/export",
            get(super::ai_analytics::export_analytics_record),
        )
        .route(
            "/ai/analytics/:id/workbook",
            get(super::ai_analytics::download_analytics_workbook),
        )
        .route(
            "/ai/analytics/:id",
            get(super::ai_analytics::get_analytics_detail)
                .delete(super::ai_analytics::delete_analytics_record),
        )
}
