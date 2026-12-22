//! Batch 5 (AI 家族) 领域实体：`AiAnalyticsReport`, `AiChatRun`, `AiEmbedding` 与配置/诊断视图。

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiAnalyticsReport {
    pub id: String,
    pub project_id: String,
    pub created_by: Option<String>,
    pub created_by_name: Option<String>,
    pub title: String,
    pub raw_text: Option<String>,
    pub intent_json: Option<Value>,
    pub scope_json: Option<Value>,
    #[serde(default)]
    pub dataset_keys: Vec<String>,
    pub facts_json: Option<Value>,
    pub warnings_json: Option<Value>,
    pub unknown_numbers_json: Option<Value>,
    pub discarded_numbers_json: Option<Value>,
    pub scope_mode: Option<String>,
    pub project_count: i64,
    pub period_from: Option<String>,
    pub period_to: Option<String>,
    pub period_label: Option<String>,
    pub compare_mode: Option<String>,
    pub narrative: bool,
    pub source: Option<String>,
    pub answer_mode: String,
    pub markdown: Option<String>,
    pub has_report: bool,
    pub workbook_key: Option<String>,
    pub workbook_name: Option<String>,
    pub workbook_size: Option<i64>,
    pub has_workbook: bool,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiAnalyticsReportSummary {
    pub id: String,
    pub title: String,
    pub project_id: String,
    pub created_by: Option<String>,
    pub created_by_name: Option<String>,
    pub scope_mode: Option<String>,
    pub project_count: i64,
    pub period_label: Option<String>,
    pub compare_mode: Option<String>,
    #[serde(default)]
    pub dataset_keys: Vec<String>,
    pub has_report: bool,
    pub has_workbook: bool,
    pub narrative: bool,
    pub source: Option<String>,
    pub answer_mode: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiChatRun {
    pub id: String,
    pub project_id: String,
    pub created_by: Option<String>,
    pub created_by_name: Option<String>,
    pub question: String,
    pub status: String,
    pub answer_text: Option<String>,
    pub accepted: Option<bool>,
    pub warnings_json: Option<Value>,
    pub tool_trace_json: Option<Value>,
    pub discarded_json: Option<Value>,
    pub report_id: Option<String>,
    pub error: Option<String>,
    pub event_count: i64,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiEmbedding {
    pub id: String,
    pub project_id: String,
    pub source: String,
    pub ref_id: String,
    pub chunk: i64,
    pub content: String,
    pub model: String,
    pub dim: i64,
    pub vector: Vec<f64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiSettingSource {
    pub enabled: String,
    pub base_url: String,
    pub model: String,
    pub api_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiSettingPurposeView {
    pub code: String,
    pub name: String,
    pub desc: String,
    pub model: String,
    pub source: String,
    pub stored: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiSettingView {
    pub enabled: bool,
    pub model: String,
    pub base_url: String,
    pub api_key_saved: bool,
    pub source: AiSettingSource,
    pub env_configured: bool,
    pub hint: String,
    pub purposes: Vec<AiSettingPurposeView>,
}
