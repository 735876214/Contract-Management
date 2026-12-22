//! Batch 5 (AI 家族) SQLite 迁移：`sys_params`（兜底）、`ai_analytics_reports`、`ai_chat_runs`、`ai_embeddings`。

use super::LocalStore;
use cms_domain::{DomainError, DomainResult};
use sqlx::Executor;

impl LocalStore {
    pub async fn migrate_batch5(&self) -> DomainResult<()> {
        self.pool
            .execute(
                r#"
                CREATE TABLE IF NOT EXISTS sys_params (
                    id TEXT PRIMARY KEY,
                    key TEXT NOT NULL UNIQUE,
                    value TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS ai_analytics_reports (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    created_by TEXT,
                    created_by_name TEXT,
                    title TEXT NOT NULL,
                    raw_text TEXT,
                    intent_json TEXT,
                    scope_json TEXT,
                    dataset_keys_json TEXT NOT NULL DEFAULT '[]',
                    facts_json TEXT,
                    warnings_json TEXT,
                    unknown_numbers_json TEXT,
                    discarded_numbers_json TEXT,
                    scope_mode TEXT,
                    project_count INTEGER NOT NULL DEFAULT 0,
                    period_from INTEGER,
                    period_to INTEGER,
                    period_label TEXT,
                    compare_mode TEXT,
                    narrative INTEGER NOT NULL DEFAULT 0,
                    source TEXT,
                    answer_mode TEXT NOT NULL DEFAULT 'report',
                    markdown TEXT,
                    has_report INTEGER NOT NULL DEFAULT 0,
                    workbook_key TEXT,
                    workbook_name TEXT,
                    workbook_size INTEGER,
                    has_workbook INTEGER NOT NULL DEFAULT 0,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_ai_reports_proj_created ON ai_analytics_reports(project_id, created_at);
                CREATE INDEX IF NOT EXISTS idx_ai_reports_user_mode ON ai_analytics_reports(created_by, answer_mode, created_at);
                CREATE TABLE IF NOT EXISTS ai_chat_runs (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    created_by TEXT,
                    created_by_name TEXT,
                    question TEXT NOT NULL,
                    status TEXT NOT NULL DEFAULT 'pending',
                    answer_text TEXT,
                    accepted INTEGER,
                    warnings_json TEXT,
                    tool_trace_json TEXT,
                    discarded_json TEXT,
                    report_id TEXT,
                    error TEXT,
                    event_count INTEGER NOT NULL DEFAULT 0,
                    started_at INTEGER,
                    finished_at INTEGER,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_ai_chat_runs_user ON ai_chat_runs(created_by, created_at);
                CREATE INDEX IF NOT EXISTS idx_ai_chat_runs_status ON ai_chat_runs(status, updated_at);
                CREATE TABLE IF NOT EXISTS ai_embeddings (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    source TEXT NOT NULL,
                    ref_id TEXT NOT NULL,
                    chunk INTEGER NOT NULL DEFAULT 0,
                    content TEXT NOT NULL,
                    model TEXT NOT NULL,
                    dim INTEGER NOT NULL,
                    vector_json TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    UNIQUE(project_id, source, ref_id, chunk, model)
                );
                CREATE INDEX IF NOT EXISTS idx_ai_embeddings_proj_src ON ai_embeddings(project_id, source);
                "#,
            )
            .await
            .map_err(|e| DomainError::Storage(format!("初始化 Batch 5 AI 表结构失败: {}", e)))?;
        Ok(())
    }
}
