//! Batch 5 (AI 家族) SQLite 存储实现：
//! - `sys_params` 读写与 AI 配置（`ai.apiKey` 经 `local::secret` 加密保护）
//! - `ai_analytics_reports` CRUD + `AiAnalyticsRepo`
//! - `ai_chat_runs` 持久化 + 进程内 SSE 事件缓冲（支持 `from=<idx>` 断线续传与 `stop` 标记）
//! - `ai_embeddings` 读写 + 余弦/关键词 RRF 混合检索
//! - 跨批次表（合同/结算/付款/发票/日报/采购/履约/供应商/资产/成本）自适应只读查询与登记确认写库

use super::{db_err, fmt_ms, now_ms, LocalStore};
use crate::local::ai_client::{
    ai_embedding_enabled, ai_purpose_meta, ai_purpose_param_key, embed_text, read_ai_config,
    AiConfig, AiStoredSettings, AI_PURPOSES,
};
use crate::local::secret::{protect_secret, unprotect_secret};
use crate::local::sync::entities::row_to_analytics_report;
use cms_domain::entities::{
    AiAnalyticsReport, AiAnalyticsReportSummary, AiChatRun, AiEmbedding, AiSettingPurposeView,
    AiSettingSource, AiSettingView, Supplier,
};
use cms_domain::ports::{AiAnalyticsListFilter, AiAnalyticsRepo, AiChatRunRepo, AiEmbeddingRepo};
use cms_domain::{DomainError, DomainResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{QueryBuilder, Row, Sqlite};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

// ---------- 进程内 Chat Run 事件缓冲（替代 Redis list + stop flag） ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunEvent {
    pub event: String,
    pub data: Value,
}

#[derive(Debug, Default, Clone)]
pub struct ChatRunBuffer {
    pub events: Vec<RunEvent>,
    pub stop_requested: bool,
    pub finished_at_ms: Option<i64>,
    pub updated_at_ms: i64,
}

const CHAT_RUN_BUFFER_TTL_MS: i64 = 2 * 60 * 60 * 1000;
const CHAT_RUN_BUFFER_MAX: usize = 256;

fn chat_run_buffers() -> &'static Arc<RwLock<HashMap<String, ChatRunBuffer>>> {
    static BUFFERS: OnceLock<Arc<RwLock<HashMap<String, ChatRunBuffer>>>> = OnceLock::new();
    BUFFERS.get_or_init(|| Arc::new(RwLock::new(HashMap::new())))
}

fn evict_chat_run_buffers(guard: &mut HashMap<String, ChatRunBuffer>, now: i64) {
    guard.retain(|_, buf| match buf.finished_at_ms {
        Some(fin) => now.saturating_sub(fin) <= CHAT_RUN_BUFFER_TTL_MS,
        None => buf.updated_at_ms == 0 || now.saturating_sub(buf.updated_at_ms) <= CHAT_RUN_BUFFER_TTL_MS * 2,
    });
    while guard.len() > CHAT_RUN_BUFFER_MAX {
        let victim = guard
            .iter()
            .filter(|(_, b)| b.finished_at_ms.is_some())
            .min_by_key(|(_, b)| b.updated_at_ms)
            .map(|(k, _)| k.clone())
            .or_else(|| {
                guard
                    .iter()
                    .min_by_key(|(_, b)| b.updated_at_ms)
                    .map(|(k, _)| k.clone())
            });
        let Some(k) = victim else { break };
        guard.remove(&k);
    }
}

pub async fn push_run_event(run_id: &str, event: &str, data: Value) -> usize {
    let now = now_ms();
    let mut guard = chat_run_buffers().write().await;
    evict_chat_run_buffers(&mut guard, now);
    let buf = guard.entry(run_id.to_string()).or_default();
    buf.updated_at_ms = now;
    buf.events.push(RunEvent {
        event: event.to_string(),
        data,
    });
    buf.events.len()
}

pub async fn get_run_events_from(run_id: &str, from: usize) -> Vec<RunEvent> {
    let guard = chat_run_buffers().read().await;
    match guard.get(run_id) {
        Some(buf) if from < buf.events.len() => buf.events[from..].to_vec(),
        _ => Vec::new(),
    }
}

pub async fn get_run_buffered_count(run_id: &str) -> usize {
    let guard = chat_run_buffers().read().await;
    guard.get(run_id).map(|b| b.events.len()).unwrap_or(0)
}

pub async fn set_run_stop_flag(run_id: &str) {
    let now = now_ms();
    let mut guard = chat_run_buffers().write().await;
    evict_chat_run_buffers(&mut guard, now);
    let buf = guard.entry(run_id.to_string()).or_default();
    buf.updated_at_ms = now;
    buf.stop_requested = true;
}

pub async fn mark_run_finished(run_id: &str) {
    let now = now_ms();
    let mut guard = chat_run_buffers().write().await;
    if let Some(buf) = guard.get_mut(run_id) {
        buf.finished_at_ms = Some(now);
        buf.updated_at_ms = now;
    }
    evict_chat_run_buffers(&mut guard, now);
}

pub async fn is_run_stopped(run_id: &str) -> bool {
    let guard = chat_run_buffers().read().await;
    guard
        .get(run_id)
        .map(|b| b.stop_requested)
        .unwrap_or(false)
}

// ---------- SQLite 元数据自省辅助 ----------

fn register_tx_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

impl LocalStore {
    pub async fn table_exists(&self, table: &str) -> bool {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name = ?",
        )
        .bind(table)
        .fetch_one(&self.pool)
        .await
        .unwrap_or(0);
        count > 0
    }

    pub async fn ai_table_columns(&self, table: &str) -> HashSet<String> {
        if !self.table_exists(table).await {
            return HashSet::new();
        }
        let sql = format!("PRAGMA table_info({})", table);
        let rows = sqlx::query(&sql)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();
        rows.into_iter()
            .filter_map(|r| r.try_get::<String, _>("name").ok())
            .collect()
    }

    // ---------- SysParam 读写与 AI Setting ----------

    pub async fn get_sys_params_map(&self) -> DomainResult<HashMap<String, String>> {
        if !self.table_exists("sys_params").await {
            return Ok(HashMap::new());
        }
        let cols = self.ai_table_columns("sys_params").await;
        let sql = if cols.contains("deleted") {
            "SELECT key, value FROM sys_params WHERE deleted = 0"
        } else {
            "SELECT key, value FROM sys_params"
        };
        let rows = sqlx::query(sql)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        let mut map = HashMap::new();
        for r in rows {
            let k: String = r.try_get("key").unwrap_or_default();
            let v: Option<String> = r.try_get("value").unwrap_or(None);
            if !k.is_empty() {
                map.insert(k, v.unwrap_or_default());
            }
        }
        Ok(map)
    }

    pub async fn get_ai_sys_param(&self, key: &str) -> DomainResult<Option<String>> {
        if !self.table_exists("sys_params").await {
            return Ok(None);
        }
        let cols = self.ai_table_columns("sys_params").await;
        let sql = if cols.contains("deleted") {
            "SELECT value FROM sys_params WHERE key = ? AND deleted = 0"
        } else {
            "SELECT value FROM sys_params WHERE key = ?"
        };
        let val: Option<Option<String>> = sqlx::query_scalar(sql)
            .bind(key)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(val.flatten())
    }

    pub async fn set_sys_params_many(
        &self,
        writes: &[(String, String)],
        remark: &str,
    ) -> DomainResult<()> {
        let now = now_ms();
        let cols = self.ai_table_columns("sys_params").await;
        let has_sync = cols.contains("version") && cols.contains("synced") && cols.contains("deleted");
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for (k, v) in writes {
            let id = Uuid::new_v4().to_string();
            if has_sync {
                let res = sqlx::query(
                    r#"UPDATE sys_params
                       SET value = ?,
                           remark = ?,
                           version = version + 1,
                           synced = 0,
                           deleted = 0,
                           updated_at = ?
                       WHERE key = ?"#,
                )
                .bind(v)
                .bind(remark)
                .bind(now)
                .bind(k)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                if res.rows_affected() == 0 {
                    sqlx::query(
                        r#"INSERT INTO sys_params (id, key, value, remark, version, synced, deleted, created_at, updated_at)
                           VALUES (?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(id)
                    .bind(k)
                    .bind(v)
                    .bind(remark)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
                }
            } else {
                let res = sqlx::query(
                    r#"UPDATE sys_params
                       SET value = ?,
                           remark = ?,
                           updated_at = ?
                       WHERE key = ?"#,
                )
                .bind(v)
                .bind(remark)
                .bind(now)
                .bind(k)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                if res.rows_affected() == 0 {
                    sqlx::query(
                        r#"INSERT INTO sys_params (id, key, value, remark, created_at, updated_at)
                           VALUES (?, ?, ?, ?, ?, ?)"#,
                    )
                    .bind(id)
                    .bind(k)
                    .bind(v)
                    .bind(remark)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
                }
            }
        }
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }

    pub async fn ai_stored_settings(&self) -> DomainResult<AiStoredSettings> {
        let all = self.get_sys_params_map().await?;
        let enabled_raw = all
            .get("ai.enabled")
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let enabled = match enabled_raw.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        };
        let api_key = all
            .get("ai.apiKey")
            .map(|raw| {
                let t = raw.trim();
                if t.is_empty() {
                    String::new()
                } else {
                    unprotect_secret(t).unwrap_or_default()
                }
            })
            .unwrap_or_default();
        let mut models = HashMap::new();
        for p in AI_PURPOSES {
            let pk = ai_purpose_param_key(p.code);
            let v = all.get(&pk).map(|s| s.trim().to_string()).unwrap_or_default();
            models.insert(p.code.to_string(), v);
        }
        Ok(AiStoredSettings {
            enabled,
            base_url: all.get("ai.baseUrl").map(|s| s.trim().to_string()).unwrap_or_default(),
            api_key,
            model: all.get("ai.model").map(|s| s.trim().to_string()).unwrap_or_default(),
            models,
        })
    }

    pub async fn ai_resolve_config(&self) -> DomainResult<AiConfig> {
        let stored = self.ai_stored_settings().await?;
        Ok(read_ai_config(&stored))
    }

    pub async fn ai_setting_view(&self) -> DomainResult<AiSettingView> {
        let stored = self.ai_stored_settings().await?;
        let cfg = read_ai_config(&stored);
        let env_cfg = read_ai_config(&AiStoredSettings::default());
        let env_configured =
            !env_cfg.base_url.is_empty() && !env_cfg.api_key.is_empty() && !env_cfg.model.is_empty();

        let has_env = |k: &str| !std::env::var(k).unwrap_or_default().trim().is_empty();
        let source = AiSettingSource {
            enabled: if stored.enabled.is_some() {
                "db"
            } else if has_env("AI_ENABLED") {
                "env"
            } else {
                "default"
            }
            .into(),
            base_url: if !stored.base_url.is_empty() {
                "db"
            } else if has_env("AI_BASE_URL") {
                "env"
            } else {
                "default"
            }
            .into(),
            model: if !stored.model.is_empty() {
                "db"
            } else if has_env("AI_MODEL") {
                "env"
            } else {
                "default"
            }
            .into(),
            api_key: if !stored.api_key.is_empty() {
                "db"
            } else if has_env("AI_API_KEY") {
                "env"
            } else {
                "none"
            }
            .into(),
        };

        let mut missing = Vec::new();
        if cfg.base_url.is_empty() {
            missing.push("接口地址");
        }
        if cfg.api_key.is_empty() {
            missing.push("API Key");
        }
        if cfg.model.is_empty() {
            missing.push("模型名");
        }

        let purposes: Vec<AiSettingPurposeView> = AI_PURPOSES
            .iter()
            .map(|p| AiSettingPurposeView {
                code: p.code.into(),
                name: p.name.into(),
                desc: p.desc.into(),
                model: cfg.models.get(p.code).cloned().unwrap_or_default(),
                source: cfg
                    .model_sources
                    .get(p.code)
                    .cloned()
                    .unwrap_or_else(|| "default".into()),
                stored: stored.models.get(p.code).cloned().unwrap_or_default(),
            })
            .collect();

        let hint = if !missing.is_empty() {
            format!(
                "还缺 {}，填完并保存后 AI 功能即可使用",
                missing.join(" / ")
            )
        } else if cfg.enabled {
            let own: Vec<String> = purposes
                .iter()
                .filter(|p| p.source != "default")
                .map(|p| format!("{}={}", p.name, p.model))
                .collect();
            let suffix = if own.is_empty() {
                "（各用途均跟随全局模型）".to_string()
            } else {
                format!("（{} 个用途单独指定：{}）", own.len(), own.join("、"))
            };
            format!(
                "已启用，全局模型 {}{}{}",
                cfg.model,
                if source.api_key == "env" {
                    "（密钥来自环境变量）"
                } else {
                    ""
                },
                suffix
            )
        } else {
            "配置齐全但已停用：打开上方开关即可恢复使用".to_string()
        };

        Ok(AiSettingView {
            enabled: cfg.enabled,
            model: cfg.model,
            base_url: cfg.base_url,
            api_key_saved: !cfg.api_key.is_empty(),
            source,
            env_configured,
            hint,
            purposes,
        })
    }

    pub async fn ai_setting_save(&self, input: &Value) -> DomainResult<AiSettingView> {
        let mut writes: Vec<(String, String)> = Vec::new();
        if let Some(b) = input.get("enabled").and_then(|v| v.as_bool()) {
            writes.push((
                "ai.enabled".into(),
                if b { "true" } else { "false" }.into(),
            ));
        }
        if let Some(s) = input.get("baseUrl").and_then(|v| v.as_str()) {
            writes.push(("ai.baseUrl".into(), s.trim().to_string()));
        }
        if let Some(s) = input.get("model").and_then(|v| v.as_str()) {
            writes.push(("ai.model".into(), s.trim().to_string()));
        }
        if let Some(obj) = input.get("models").and_then(|v| v.as_object()) {
            for (code, val) in obj {
                if ai_purpose_meta(code).is_none() {
                    return Err(DomainError::BadRequest(format!("未知的 AI 用途：{}", code)));
                }
                if let Some(s) = val.as_str() {
                    writes.push((ai_purpose_param_key(code), s.trim().to_string()));
                }
            }
        }
        if let Some(s) = input.get("apiKey").and_then(|v| v.as_str()) {
            let raw = s.trim();
            let stored = if raw.is_empty() {
                String::new()
            } else {
                protect_secret(raw)
            };
            writes.push(("ai.apiKey".into(), stored));
        }

        if writes.is_empty() {
            return Err(DomainError::BadRequest("没有需要保存的内容".into()));
        }
        self.set_sys_params_many(&writes, "AI 信息登记（系统管理页面维护）")
            .await?;
        self.ai_setting_view().await
    }

    // ---------- AiAnalyticsReport CRUD ----------

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_analytics_report(
        &self,
        report: &AiAnalyticsReport,
        period_from_ms: Option<i64>,
        period_to_ms: Option<i64>,
    ) -> DomainResult<AiAnalyticsReport> {
        let now = now_ms();
        let id = if report.id.is_empty() {
            Uuid::new_v4().to_string()
        } else {
            report.id.clone()
        };
        let dataset_keys_json = serde_json::to_string(&report.dataset_keys).unwrap_or_else(|_| "[]".into());
        let opt_json = |v: &Option<Value>| v.as_ref().map(|x| x.to_string());

        sqlx::query(
            r#"INSERT INTO ai_analytics_reports (
                id, project_id, created_by, created_by_name, title, raw_text,
                intent_json, scope_json, dataset_keys_json, facts_json, warnings_json,
                unknown_numbers_json, discarded_numbers_json, scope_mode, project_count,
                period_from, period_to, period_label, compare_mode, narrative, source,
                answer_mode, markdown, has_report, workbook_key, workbook_name,
                workbook_size, has_workbook, version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(&report.project_id)
        .bind(&report.created_by)
        .bind(&report.created_by_name)
        .bind(&report.title)
        .bind(&report.raw_text)
        .bind(opt_json(&report.intent_json))
        .bind(opt_json(&report.scope_json))
        .bind(&dataset_keys_json)
        .bind(opt_json(&report.facts_json))
        .bind(opt_json(&report.warnings_json))
        .bind(opt_json(&report.unknown_numbers_json))
        .bind(opt_json(&report.discarded_numbers_json))
        .bind(&report.scope_mode)
        .bind(report.project_count)
        .bind(period_from_ms)
        .bind(period_to_ms)
        .bind(&report.period_label)
        .bind(&report.compare_mode)
        .bind(if report.narrative { 1i64 } else { 0i64 })
        .bind(&report.source)
        .bind(&report.answer_mode)
        .bind(&report.markdown)
        .bind(if report.has_report { 1i64 } else { 0i64 })
        .bind(&report.workbook_key)
        .bind(&report.workbook_name)
        .bind(report.workbook_size)
        .bind(if report.has_workbook { 1i64 } else { 0i64 })
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_analytics_report(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建报告后读取失败".into()))
    }

    pub async fn attach_analytics_workbook(
        &self,
        id: &str,
        workbook_key: &str,
        workbook_name: &str,
        workbook_size: i64,
    ) -> DomainResult<AiAnalyticsReport> {
        let now = now_ms();
        let res = sqlx::query(
            r#"UPDATE ai_analytics_reports
               SET workbook_key = ?, workbook_name = ?, workbook_size = ?, has_workbook = 1,
                   version = version + 1, synced = 0, updated_at = ?
               WHERE id = ? AND deleted = 0"#,
        )
        .bind(workbook_key)
        .bind(workbook_name)
        .bind(workbook_size)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::NotFound("记录不存在".into()));
        }
        self.get_analytics_report(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("记录不存在".into()))
    }

    pub async fn get_analytics_report(&self, id: &str) -> DomainResult<Option<AiAnalyticsReport>> {
        let row = sqlx::query(
            r#"SELECT id, project_id, created_by, created_by_name, title, raw_text,
               intent_json, scope_json, dataset_keys_json, facts_json, warnings_json,
               unknown_numbers_json, discarded_numbers_json, scope_mode, project_count,
               period_from, period_to, period_label, compare_mode, narrative, source,
               answer_mode, markdown, has_report, workbook_key, workbook_name,
               workbook_size, has_workbook, version, created_at, updated_at
               FROM ai_analytics_reports WHERE id = ? AND deleted = 0"#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        match row {
            Some(r) => Ok(Some(row_to_analytics_report(&r)?)),
            None => Ok(None),
        }
    }

    pub async fn list_analytics_reports(
        &self,
        filter: &AiAnalyticsListFilter,
    ) -> DomainResult<(Vec<AiAnalyticsReportSummary>, i64)> {
        let mut count_qb =
            QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM ai_analytics_reports WHERE deleted = 0");
        let mut list_qb = QueryBuilder::<Sqlite>::new(
            r#"SELECT id, title, project_id, created_by, created_by_name, scope_mode,
               project_count, period_label, compare_mode, dataset_keys_json, has_report,
               has_workbook, narrative, source, answer_mode, created_at
               FROM ai_analytics_reports WHERE deleted = 0"#,
        );

        let apply_where = |qb: &mut QueryBuilder<Sqlite>| {
            if !filter.see_all {
                let uid = filter.created_by.as_deref().unwrap_or("");
                qb.push(" AND created_by = ");
                qb.push_bind(uid.to_string());
            }
            if let Some(pid) = filter.project_id.as_deref().filter(|s| !s.is_empty()) {
                qb.push(" AND project_id = ");
                qb.push_bind(pid.to_string());
            }
            if let Some(has) = filter.has.as_deref() {
                if has.eq_ignore_ascii_case("report") {
                    qb.push(" AND has_report = 1");
                } else if has.eq_ignore_ascii_case("workbook") {
                    qb.push(" AND has_workbook = 1");
                }
            }
            if let Some(am) = filter.answer_mode.as_deref() {
                if am.eq_ignore_ascii_case("report") || am.eq_ignore_ascii_case("chat") {
                    qb.push(" AND answer_mode = ");
                    qb.push_bind(am.to_ascii_lowercase());
                }
            }
            if let Some(kw) = filter.keyword.as_deref().filter(|s| !s.trim().is_empty()) {
                let pat = format!("%{}%", kw.trim());
                qb.push(" AND LOWER(title) LIKE LOWER(");
                qb.push_bind(pat);
                qb.push(")");
            }
            if let Some(from_ms) = filter.from_ms {
                qb.push(" AND created_at >= ");
                qb.push_bind(from_ms);
            }
            if let Some(to_ms) = filter.to_ms {
                qb.push(" AND created_at <= ");
                qb.push_bind(to_ms);
            }
        };

        apply_where(&mut count_qb);
        apply_where(&mut list_qb);

        let page = filter.page.max(1);
        let page_size = filter.page_size.clamp(1, 100);
        let offset = ((page - 1) * page_size) as i64;
        list_qb.push(" ORDER BY created_at DESC LIMIT ");
        list_qb.push_bind(page_size as i64);
        list_qb.push(" OFFSET ");
        list_qb.push_bind(offset);

        let total: i64 = count_qb
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let rows = list_qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut list = Vec::with_capacity(rows.len());
        for r in rows {
            let dk_raw: Option<String> = r.try_get("dataset_keys_json").map_err(db_err)?;
            let dataset_keys: Vec<String> = dk_raw
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            let created: i64 = r.try_get("created_at").map_err(db_err)?;
            list.push(AiAnalyticsReportSummary {
                id: r.try_get("id").map_err(db_err)?,
                title: r.try_get("title").map_err(db_err)?,
                project_id: r.try_get("project_id").map_err(db_err)?,
                created_by: r.try_get("created_by").map_err(db_err)?,
                created_by_name: r.try_get("created_by_name").map_err(db_err)?,
                scope_mode: r.try_get("scope_mode").map_err(db_err)?,
                project_count: r.try_get("project_count").map_err(db_err)?,
                period_label: r.try_get("period_label").map_err(db_err)?,
                compare_mode: r.try_get("compare_mode").map_err(db_err)?,
                dataset_keys,
                has_report: r.try_get::<i64, _>("has_report").map_err(db_err)? != 0,
                has_workbook: r.try_get::<i64, _>("has_workbook").map_err(db_err)? != 0,
                narrative: r.try_get::<i64, _>("narrative").map_err(db_err)? != 0,
                source: r.try_get("source").map_err(db_err)?,
                answer_mode: r.try_get("answer_mode").map_err(db_err)?,
                created_at: fmt_ms(created),
            });
        }
        Ok((list, total))
    }

    pub async fn delete_analytics_report(&self, id: &str) -> DomainResult<bool> {
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE ai_analytics_reports SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() > 0)
    }

    // ---------- AiChatRun CRUD ----------

    pub async fn create_chat_run(
        &self,
        project_id: &str,
        created_by: Option<&str>,
        created_by_name: Option<&str>,
        question: &str,
    ) -> DomainResult<AiChatRun> {
        let id = Uuid::new_v4().to_string();
        let now = now_ms();
        sqlx::query(
            r#"INSERT INTO ai_chat_runs (
                id, project_id, created_by, created_by_name, question, status, event_count, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, 'pending', 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(project_id)
        .bind(created_by)
        .bind(created_by_name)
        .bind(question)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_chat_run_raw(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建 ChatRun 失败".into()))
    }

    pub async fn update_chat_run_running(&self, id: &str) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query(
            "UPDATE ai_chat_runs SET status = 'running', started_at = ?, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn update_chat_run_event_count(&self, id: &str, count: i64) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query("UPDATE ai_chat_runs SET event_count = ?, updated_at = ? WHERE id = ?")
            .bind(count)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_chat_run_done(
        &self,
        id: &str,
        answer_text: &str,
        accepted: Option<bool>,
        warnings: &[String],
        tool_trace: &[Value],
        discarded: &[String],
        report_id: Option<&str>,
        event_count: i64,
    ) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query(
            r#"UPDATE ai_chat_runs SET
                status = 'done',
                answer_text = ?,
                accepted = ?,
                warnings_json = ?,
                tool_trace_json = ?,
                discarded_json = ?,
                report_id = ?,
                event_count = ?,
                finished_at = ?,
                updated_at = ?
               WHERE id = ?"#,
        )
        .bind(answer_text)
        .bind(accepted.map(|b| if b { 1i64 } else { 0i64 }))
        .bind(serde_json::to_string(warnings).unwrap_or_else(|_| "[]".into()))
        .bind(serde_json::to_string(tool_trace).unwrap_or_else(|_| "[]".into()))
        .bind(serde_json::to_string(discarded).unwrap_or_else(|_| "[]".into()))
        .bind(report_id)
        .bind(event_count)
        .bind(now)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn update_chat_run_stopped(
        &self,
        id: &str,
        partial_answer: &str,
        event_count: i64,
    ) -> DomainResult<()> {
        let now = now_ms();
        let trimmed: String = partial_answer.chars().take(20_000).collect();
        sqlx::query(
            r#"UPDATE ai_chat_runs SET
                status = 'stopped',
                answer_text = ?,
                accepted = 0,
                event_count = ?,
                finished_at = ?,
                updated_at = ?
               WHERE id = ?"#,
        )
        .bind(trimmed)
        .bind(event_count)
        .bind(now)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn update_chat_run_failed(
        &self,
        id: &str,
        error: &str,
        event_count: i64,
    ) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query(
            r#"UPDATE ai_chat_runs SET
                status = 'failed',
                error = ?,
                event_count = ?,
                finished_at = ?,
                updated_at = ?
               WHERE id = ?"#,
        )
        .bind(error)
        .bind(event_count)
        .bind(now)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn get_chat_run_raw(&self, id: &str) -> DomainResult<Option<AiChatRun>> {
        let row = sqlx::query(
            r#"SELECT id, project_id, created_by, created_by_name, question, status,
               answer_text, accepted, warnings_json, tool_trace_json, discarded_json,
               report_id, error, event_count, started_at, finished_at, created_at, updated_at
               FROM ai_chat_runs WHERE id = ?"#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;

        let Some(r) = row else { return Ok(None) };
        let parse_json = |col: &str| -> Option<Value> {
            r.try_get::<Option<String>, _>(col)
                .ok()
                .flatten()
                .and_then(|s| serde_json::from_str(&s).ok())
        };
        let accepted_i: Option<i64> = r.try_get("accepted").map_err(db_err)?;
        let started: Option<i64> = r.try_get("started_at").map_err(db_err)?;
        let finished: Option<i64> = r.try_get("finished_at").map_err(db_err)?;
        let created: i64 = r.try_get("created_at").map_err(db_err)?;
        let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
        Ok(Some(AiChatRun {
            id: r.try_get("id").map_err(db_err)?,
            project_id: r.try_get("project_id").map_err(db_err)?,
            created_by: r.try_get("created_by").map_err(db_err)?,
            created_by_name: r.try_get("created_by_name").map_err(db_err)?,
            question: r.try_get("question").map_err(db_err)?,
            status: r.try_get("status").map_err(db_err)?,
            answer_text: r.try_get("answer_text").map_err(db_err)?,
            accepted: accepted_i.map(|v| v != 0),
            warnings_json: parse_json("warnings_json"),
            tool_trace_json: parse_json("tool_trace_json"),
            discarded_json: parse_json("discarded_json"),
            report_id: r.try_get("report_id").map_err(db_err)?,
            error: r.try_get("error").map_err(db_err)?,
            event_count: r.try_get("event_count").map_err(db_err)?,
            started_at: started.map(fmt_ms),
            finished_at: finished.map(fmt_ms),
            created_at: fmt_ms(created),
            updated_at: fmt_ms(updated),
        }))
    }

    // ---------- AiEmbedding + 混合检索 (余弦 + 关键词 RRF) ----------

    pub async fn upsert_embedding_row(&self, item: &AiEmbedding) -> DomainResult<()> {
        let now = now_ms();
        let id = if item.id.is_empty() {
            Uuid::new_v4().to_string()
        } else {
            item.id.clone()
        };
        let vec_json = serde_json::to_string(&item.vector).unwrap_or_else(|_| "[]".into());
        sqlx::query(
            r#"INSERT INTO ai_embeddings (
                id, project_id, source, ref_id, chunk, content, model, dim, vector_json, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(project_id, source, ref_id, chunk, model) DO UPDATE SET
                content = excluded.content,
                dim = excluded.dim,
                vector_json = excluded.vector_json,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&item.project_id)
        .bind(&item.source)
        .bind(&item.ref_id)
        .bind(item.chunk)
        .bind(&item.content)
        .bind(&item.model)
        .bind(item.dim)
        .bind(&vec_json)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn list_embedding_rows(
        &self,
        project_id: &str,
        source: &str,
    ) -> DomainResult<Vec<AiEmbedding>> {
        let rows = sqlx::query(
            r#"SELECT id, project_id, source, ref_id, chunk, content, model, dim, vector_json, created_at, updated_at
               FROM ai_embeddings WHERE project_id = ? AND source = ?"#,
        )
        .bind(project_id)
        .bind(source)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let vraw: String = r.try_get("vector_json").map_err(db_err)?;
            let vector: Vec<f64> = serde_json::from_str(&vraw).unwrap_or_default();
            let created: i64 = r.try_get("created_at").map_err(db_err)?;
            let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
            out.push(AiEmbedding {
                id: r.try_get("id").map_err(db_err)?,
                project_id: r.try_get("project_id").map_err(db_err)?,
                source: r.try_get("source").map_err(db_err)?,
                ref_id: r.try_get("ref_id").map_err(db_err)?,
                chunk: r.try_get("chunk").map_err(db_err)?,
                content: r.try_get("content").map_err(db_err)?,
                model: r.try_get("model").map_err(db_err)?,
                dim: r.try_get("dim").map_err(db_err)?,
                vector,
                created_at: fmt_ms(created),
                updated_at: fmt_ms(updated),
            });
        }
        Ok(out)
    }

    pub async fn ai_reindex_source(
        &self,
        project_id: &str,
        source: &str,
    ) -> DomainResult<Value> {
        if source != "supplier" {
            return Ok(json!({
                "source": source,
                "total": 0,
                "written": false,
                "count": 0,
                "skippedReason": format!("不支持的来源域：{}", source),
            }));
        }
        let facts = self.load_supplier_profile_facts(project_id).await?;
        let mut items: Vec<(String, String)> = Vec::new();
        let mut seen = HashSet::new();
        for f in &facts {
            if !f.key.is_empty() && !f.label.is_empty() && seen.insert(f.key.clone()) {
                items.push((f.key.clone(), f.label.clone()));
            }
        }
        let total = items.len();
        if total == 0 {
            return Ok(json!({
                "source": source,
                "total": 0,
                "written": false,
                "count": 0,
                "skippedReason": "没有有效文本块",
            }));
        }

        let cfg = self.ai_resolve_config().await?;
        if !ai_embedding_enabled(&cfg) {
            // 即使未配向量模型，也写入内容以便关键词检索可命中（vector=[]）
            return Ok(json!({
                "source": source,
                "total": total,
                "written": false,
                "count": 0,
                "skippedReason": "未配置 embedding 模型或 AI 未启用",
            }));
        }

        let mut count = 0usize;
        for chunk in items.chunks(16) {
            let texts: Vec<String> = chunk.iter().map(|(_, c)| c.clone()).collect();
            let vecs = match embed_text(
                &cfg.base_url,
                &cfg.api_key,
                &cfg.embedding_model,
                cfg.timeout_ms,
                Some(cfg.embedding_dim),
                &texts,
            )
            .await
            {
                Ok(v) => v,
                Err(_) => continue,
            };
            for ((ref_id, content), vec) in chunk.iter().zip(vecs.into_iter()) {
                if vec.len() != cfg.embedding_dim {
                    continue;
                }
                let emb = AiEmbedding {
                    id: String::new(),
                    project_id: project_id.to_string(),
                    source: source.to_string(),
                    ref_id: ref_id.clone(),
                    chunk: 0,
                    content: content.clone(),
                    model: cfg.embedding_model.clone(),
                    dim: cfg.embedding_dim as i64,
                    vector: vec,
                    created_at: String::new(),
                    updated_at: String::new(),
                };
                self.upsert_embedding_row(&emb).await?;
                count += 1;
            }
        }

        Ok(json!({
            "source": source,
            "total": total,
            "written": true,
            "count": count,
        }))
    }

    pub async fn ai_semantic_search(
        &self,
        project_id: &str,
        source: &str,
        query: &str,
        limit: usize,
    ) -> DomainResult<Value> {
        let project_id = project_id.trim();
        let source = source.trim();
        let query = query.trim();
        if project_id.is_empty() || source.is_empty() || query.is_empty() {
            return Ok(json!({
                "hits": [],
                "vectorUsed": false,
                "note": "projectId / source / query 不能为空",
            }));
        }
        let limit = limit.clamp(1, 200);
        let cand_limit = (limit * 4).min(200);
        let cfg = self.ai_resolve_config().await?;
        let can_vec = ai_embedding_enabled(&cfg);

        let rows = self.list_embedding_rows(project_id, source).await?;

        let mut vector_used = false;
        let mut note: Option<String> = None;
        let mut vec_ranked: Vec<(String, i64, String, Option<f64>)> = Vec::new();

        if can_vec {
            match embed_text(
                &cfg.base_url,
                &cfg.api_key,
                &cfg.embedding_model,
                cfg.timeout_ms,
                Some(cfg.embedding_dim),
                &[query.to_string()],
            )
            .await
            {
                Ok(mut vecs) if !vecs.is_empty() => {
                    let qvec = vecs.remove(0);
                    let mut scored: Vec<(f64, &AiEmbedding)> = rows
                        .iter()
                        .filter(|r| r.model == cfg.embedding_model && r.vector.len() == qvec.len())
                        .map(|r| (cosine_similarity(&qvec, &r.vector), r))
                        .collect();
                    scored.sort_by(|a, b| {
                        b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal)
                    });
                    for (sim, r) in scored.into_iter().take(cand_limit) {
                        vec_ranked.push((r.ref_id.clone(), r.chunk, r.content.clone(), Some(sim)));
                    }
                    vector_used = true;
                }
                Ok(_) => {
                    note = Some("向量化返回空向量，已降级为关键词".into());
                }
                Err(e) => {
                    note = Some(format!("向量检索失败，已降级为关键词：{}", e.message));
                }
            }
        } else {
            note = Some("未配置 embedding 模型，语义检索已降级为关键词".into());
        }

        // 关键词路：从 ai_embeddings 匹配；若索引为空且 source == "supplier"，兜底匹配 suppliers 表
        let q_lower = query.to_ascii_lowercase();
        let mut kw_ranked: Vec<(String, i64, String)> = rows
            .iter()
            .filter(|r| r.content.to_ascii_lowercase().contains(&q_lower))
            .map(|r| (r.ref_id.clone(), r.chunk, r.content.clone()))
            .collect();
        if kw_ranked.is_empty() && rows.is_empty() && source == "supplier" {
            let sups = self.load_supplier_profile_facts(project_id).await?;
            let mut seen = HashSet::new();
            for s in sups {
                if s.label.to_ascii_lowercase().contains(&q_lower) && seen.insert(s.key.clone()) {
                    kw_ranked.push((s.key, 0, s.label));
                }
            }
        }
        kw_ranked.sort_by_key(|x| x.2.len());
        kw_ranked.truncate(cand_limit);

        // RRF (k = 60)
        #[derive(Default)]
        struct AccHit {
            ref_id: String,
            chunk: i64,
            content: String,
            similarity: Option<f64>,
            score: f64,
            in_vec: bool,
            in_kw: bool,
        }
        let mut acc: HashMap<String, AccHit> = HashMap::new();
        for (rank, (ref_id, chunk, content, sim)) in vec_ranked.into_iter().enumerate() {
            let key = format!("{}#{}", ref_id, chunk);
            let e = acc.entry(key).or_insert_with(|| AccHit {
                ref_id,
                chunk,
                content,
                similarity: sim,
                ..Default::default()
            });
            e.score += 1.0 / (60.0 + (rank + 1) as f64);
            e.in_vec = true;
            if e.similarity.is_none() {
                e.similarity = sim;
            }
        }
        for (rank, (ref_id, chunk, content)) in kw_ranked.into_iter().enumerate() {
            let key = format!("{}#{}", ref_id, chunk);
            let e = acc.entry(key).or_insert_with(|| AccHit {
                ref_id,
                chunk,
                content,
                similarity: None,
                ..Default::default()
            });
            e.score += 1.0 / (60.0 + (rank + 1) as f64);
            e.in_kw = true;
        }

        let mut list: Vec<AccHit> = acc.into_values().collect();
        list.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.ref_id.cmp(&b.ref_id))
        });
        list.truncate(limit);

        let hits: Vec<Value> = list
            .into_iter()
            .map(|h| {
                let via = match (h.in_vec, h.in_kw) {
                    (true, true) => "both",
                    (true, false) => "vector",
                    _ => "keyword",
                };
                json!({
                    "refId": h.ref_id,
                    "chunk": h.chunk,
                    "content": h.content,
                    "similarity": h.similarity,
                    "score": h.score,
                    "via": via,
                })
            })
            .collect();

        Ok(json!({
            "hits": hits,
            "vectorUsed": vector_used,
            "note": note,
        }))
    }
}

pub fn cosine_similarity(a: &[f64], b: &[f64]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let n = a.len().min(b.len());
    let mut dot = 0.0;
    let mut na = 0.0;
    let mut nb = 0.0;
    for i in 0..n {
        dot += a[i] * b[i];
        na += a[i] * a[i];
        nb += b[i] * b[i];
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom == 0.0 {
        0.0
    } else {
        dot / denom
    }
}

impl AiAnalyticsRepo for LocalStore {
    async fn list_reports(
        &self,
        filter: &AiAnalyticsListFilter,
    ) -> DomainResult<(Vec<AiAnalyticsReportSummary>, i64)> {
        self.list_analytics_reports(filter).await
    }

    async fn get_report(&self, id: &str) -> DomainResult<Option<AiAnalyticsReport>> {
        self.get_analytics_report(id).await
    }

    async fn create_report(&self, report: &AiAnalyticsReport) -> DomainResult<AiAnalyticsReport> {
        self.insert_analytics_report(report, None, None).await
    }

    async fn delete_report(&self, id: &str) -> DomainResult<bool> {
        self.delete_analytics_report(id).await
    }
}

impl AiChatRunRepo for LocalStore {
    async fn get_run(&self, id: &str, project_id: &str) -> DomainResult<Option<AiChatRun>> {
        let Some(run) = self.get_chat_run_raw(id).await? else {
            return Ok(None);
        };
        if run.project_id == project_id {
            Ok(Some(run))
        } else {
            Ok(None)
        }
    }
}

impl AiEmbeddingRepo for LocalStore {
    async fn upsert_embedding(&self, item: &AiEmbedding) -> DomainResult<()> {
        self.upsert_embedding_row(item).await
    }

    async fn list_embeddings(
        &self,
        project_id: &str,
        source: &str,
    ) -> DomainResult<Vec<AiEmbedding>> {
        self.list_embedding_rows(project_id, source).await
    }
}

// ---------- 跨批次业务表自适应查询结构 ----------

#[derive(Debug, Clone)]
pub struct ScopedProjectRow {
    pub id: String,
    pub code: String,
    pub name: String,
    pub name_abbr: Option<String>,
    pub code_abbr: Option<String>,
    pub undertaker: Option<String>,
    pub package_leader: Option<String>,
    pub project_manager: Option<String>,
    pub province_city: Option<String>,
    pub site_location: Option<String>,
    pub project_address: Option<String>,
    pub material_origin: Option<String>,
    pub self_contract_amount: Option<f64>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub settlement_start_date: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ContractFactRow {
    pub id: String,
    pub project_id: String,
    pub code: Option<String>,
    pub name: String,
    pub supplier_id: Option<String>,
    pub type_code: Option<String>,
    pub status: Option<String>,
    pub exec_status: Option<String>,
    pub sign_date: Option<String>,
    pub signed_date: Option<String>,
    pub amount: Option<f64>,
    pub change_amount: Option<f64>,
    pub parent_contract_id: Option<String>,
    pub tax_rate_pct: Option<f64>,
    pub payment_mode: Option<String>,
    pub current_pay_ratio: Option<f64>,
    pub remark: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SettlementFactRow {
    pub id: String,
    pub project_id: String,
    pub contract_id: Option<String>,
    pub code: Option<String>,
    pub status_code: Option<String>,
    pub settle_date: Option<String>,
    pub amount: Option<f64>,
    pub actual_amount: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct PaymentFactRow {
    pub id: String,
    pub project_id: String,
    pub contract_id: Option<String>,
    pub status_code: Option<String>,
    pub pay_date: Option<String>,
    pub pay_month: Option<String>,
    pub amount: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct InvoiceFactRow {
    pub id: String,
    pub project_id: String,
    pub contract_id: Option<String>,
    pub settlement_id: Option<String>,
    pub status_code: Option<String>,
    pub invoice_date: Option<String>,
    pub amount_with_tax: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct SupplierProfileFact {
    pub key: String,
    pub label: String,
    pub amount: Option<f64>,
    pub date: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SupplierFullRow {
    pub id: String,
    pub name: String,
    pub status: i64,
    pub legal_person: Option<String>,
    pub contact_name: Option<String>,
    pub contact_phone: Option<String>,
    pub contact_email: Option<String>,
    pub bank_name: Option<String>,
    pub bank_account: Option<String>,
    pub address: Option<String>,
    pub project_id: Option<String>,
    pub live_contract_count: i64,
}

#[derive(Debug, Clone)]
pub struct DailyReportFactRow {
    pub project_id: String,
    pub entry_date: Option<String>,
    pub settle_qty: Option<f64>,
    pub amount_after_tax: Option<f64>,
    pub confirm_status_code: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProcurementTaskFactRow {
    pub id: String,
    pub project_id: String,
    pub task_no: String,
    pub task_type: String,
    pub status: String,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProcurementBidderFactRow {
    pub project_id: String,
    pub task_id: String,
    pub bidder_name: String,
    pub status: String,
    pub final_pre_tax_total: Option<f64>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SettlementLedgerFactRow {
    pub project_id: String,
    pub contract_id: Option<String>,
    pub settle_month: Option<String>,
    pub month_settle_amount: Option<f64>,
    pub month_invoice_amount: Option<f64>,
    pub factoring_discount: Option<f64>,
    pub overdue_interest: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct ProfitLossFactRow {
    pub project_id: String,
    pub period: String,
    pub six_savings_amount: Option<f64>,
    pub total_deduct_amount: Option<f64>,
    pub detail_count: i64,
}

#[derive(Debug, Clone)]
pub struct LaborSummaryFactRow {
    pub project_id: String,
    pub subcontractor_name: String,
    pub period: String,
    pub material_name: String,
    pub spec: String,
    pub unit: Option<String>,
    pub unit_price: Option<f64>,
    pub return_qty: Option<f64>,
    pub stock_take_qty: Option<f64>,
    pub design_qty_cum: Option<f64>,
    pub loss_rate: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct ReceiptOrderFactRow {
    pub project_id: String,
    pub order_no: String,
    pub order_date: Option<String>,
    pub supplier_name: Option<String>,
    pub status: String,
    pub detail_count: i64,
}

#[derive(Debug, Clone)]
pub struct FactoringCostFactRow {
    pub contract_id: String,
    pub financing_date: Option<String>,
    pub settlement_month: Option<String>,
    pub total_cost: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct OverduePayableFactRow {
    pub contract_id: String,
    pub settlement_month: String,
    pub overdue_interest: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct AssetLedgerFactRow {
    pub project_id: String,
    pub date: Option<String>,
    pub source_code: Option<String>,
    pub qty: Option<f64>,
    pub total_amount: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct RepaymentFactRow {
    pub project_id: String,
    pub code: String,
    pub supplier_id: Option<String>,
    pub material: Option<String>,
    pub sign_date: Option<String>,
    pub settle_amount: Option<f64>,
    pub agreed_debt_amount: Option<f64>,
    pub paid_before_sign: Option<f64>,
    pub paid_after_sign: Option<f64>,
    pub overdue_unpaid: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct FinalSettlementFactRow {
    pub project_id: String,
    pub contract_id: Option<String>,
    pub code: Option<String>,
    pub status_code: Option<String>,
    pub total_amount: Option<f64>,
    pub settled_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PaymentProcedureFactRow {
    pub project_id: String,
    pub code: Option<String>,
    pub contract_id: Option<String>,
    pub settle_cum_amount: Option<f64>,
    pub paid_cum_amount: Option<f64>,
    pub unpaid_amount: Option<f64>,
    pub pay_date: Option<String>,
    pub status_code: Option<String>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ContractChangeLogFactRow {
    pub contract_id: String,
    pub field: String,
    pub field_label: Option<String>,
    pub before_value: Option<String>,
    pub after_value: Option<String>,
    pub operator: Option<String>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MaterialBaseFactRow {
    pub name: String,
    pub spec: String,
    pub category_level1: Option<String>,
    pub category_level2: Option<String>,
    pub unit: Option<String>,
    pub is_asset: bool,
    pub status: i64,
}

#[derive(Debug, Clone)]
pub struct ContractMaterialFactRow {
    pub contract_id: String,
    pub material_name: String,
    pub spec: String,
    pub qty: Option<f64>,
    pub price_before_tax: Option<f64>,
    pub price_with_tax: Option<f64>,
    pub total_with_tax: Option<f64>,
    pub income_price: Option<f64>,
    pub std_price: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct LaborAuthFactRow {
    pub project_id: String,
    pub subcontractor_name: String,
    pub legal_person: Option<String>,
    pub authorized_person: Option<String>,
    pub auth_start_date: Option<String>,
    pub auth_end_date: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LaborDocFactRow {
    pub project_id: String,
    pub doc_no: String,
    pub subcontractor_name: String,
    pub period: String,
    pub status: Option<String>,
    pub detail_count: i64,
}

#[derive(Debug, Clone)]
pub struct ProcurementDocFactRow {
    pub project_id: String,
    pub task_no: String,
    pub doc_type: String,
    pub date: Option<String>,
    pub note: String,
}

fn push_in_binds(qb: &mut QueryBuilder<'_, Sqlite>, items: &[String]) {
    let mut first = true;
    for item in items {
        if !first {
            qb.push(", ");
        }
        first = false;
        qb.push_bind(item.clone());
    }
}

pub fn row_str(r: &sqlx::sqlite::SqliteRow, col: &str) -> Option<String> {
    r.try_get::<Option<String>, _>(col).ok().flatten()
}

pub fn row_f64(r: &sqlx::sqlite::SqliteRow, col: &str) -> Option<f64> {
    if let Ok(v) = r.try_get::<Option<f64>, _>(col) {
        return v;
    }
    if let Ok(v) = r.try_get::<Option<i64>, _>(col) {
        return v.map(|n| n as f64);
    }
    if let Ok(v) = r.try_get::<Option<String>, _>(col) {
        return v.and_then(|s| s.parse::<f64>().ok());
    }
    None
}

pub fn row_date_str(r: &sqlx::sqlite::SqliteRow, col: &str) -> Option<String> {
    if let Ok(Some(ms)) = r.try_get::<Option<i64>, _>(col) {
        return Some(fmt_ms(ms));
    }
    r.try_get::<Option<String>, _>(col).ok().flatten()
}

impl LocalStore {
    pub async fn load_scoped_projects(
        &self,
        user_id: Option<&str>,
        is_super_admin: bool,
        wanted_ids: Option<&[String]>,
    ) -> DomainResult<Vec<ScopedProjectRow>> {
        let cols = self.ai_table_columns("projects").await;
        let has_members = self.table_exists("project_members").await;
        let select_cols = [
            "id",
            "code",
            "name",
            "name_abbr",
            "self_contract_amount",
        ];
        let opt_cols = [
            "code_abbr",
            "undertaker",
            "package_leader",
            "project_manager",
            "province_city",
            "site_location",
            "project_address",
            "material_origin",
            "start_date",
            "end_date",
            "settlement_start_date",
        ];
        let mut exprs: Vec<String> = select_cols.iter().map(|c| c.to_string()).collect();
        for c in opt_cols {
            if cols.contains(c) {
                exprs.push(c.to_string());
            } else {
                exprs.push(format!("NULL AS {}", c));
            }
        }
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT {} FROM projects WHERE deleted = 0",
            exprs.join(", ")
        ));
        if !is_super_admin && has_members {
            if let Some(uid) = user_id {
                qb.push(" AND id IN (SELECT project_id FROM project_members WHERE user_id = ");
                qb.push_bind(uid.to_string());
                qb.push(")");
            }
        }
        qb.push(" ORDER BY code ASC");
        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let mut out = Vec::new();
        for r in rows {
            let id: String = r.try_get("id").map_err(db_err)?;
            if let Some(ids) = wanted_ids {
                if !ids.is_empty() && !ids.contains(&id) {
                    continue;
                }
            }
            out.push(ScopedProjectRow {
                id,
                code: r.try_get("code").map_err(db_err)?,
                name: r.try_get("name").map_err(db_err)?,
                name_abbr: row_str(&r, "name_abbr"),
                code_abbr: row_str(&r, "code_abbr"),
                undertaker: row_str(&r, "undertaker"),
                package_leader: row_str(&r, "package_leader"),
                project_manager: row_str(&r, "project_manager"),
                province_city: row_str(&r, "province_city"),
                site_location: row_str(&r, "site_location"),
                project_address: row_str(&r, "project_address"),
                material_origin: row_str(&r, "material_origin"),
                self_contract_amount: row_f64(&r, "self_contract_amount"),
                start_date: row_date_str(&r, "start_date"),
                end_date: row_date_str(&r, "end_date"),
                settlement_start_date: row_date_str(&r, "settlement_start_date"),
            });
        }
        Ok(out)
    }

    pub async fn load_contracts_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<ContractFactRow>> {
        if project_ids.is_empty() || !self.table_exists("contracts").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("contracts").await;
        let has_ext = self.table_exists("contract_exts").await;
        let code_expr = if cols.contains("code") {
            "COALESCE(c.code, c.contract_code) AS code"
        } else {
            "c.contract_code AS code"
        };
        let amount_expr = if cols.contains("amount") {
            "COALESCE(c.amount, c.contract_amount) AS amount"
        } else {
            "c.contract_amount AS amount"
        };
        let opt = |col: &str| -> String {
            if cols.contains(col) {
                format!("c.{}", col)
            } else {
                format!("NULL AS {}", col)
            }
        };
        let pay_ratio_expr = if has_ext {
            "ext.current_pay_ratio AS current_pay_ratio"
        } else {
            "NULL AS current_pay_ratio"
        };
        let join_ext = if has_ext {
            "LEFT JOIN contract_exts ext ON ext.contract_id = c.id"
        } else {
            ""
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT c.id, c.project_id, {code_expr}, c.name, c.supplier_id, c.status, c.sign_date, c.remark, {amount_expr}, {type_code}, {exec_status}, {signed_date}, {change_amount}, {parent_contract_id}, {tax_rate_pct}, {payment_mode}, {pay_ratio_expr}
             FROM contracts c {join_ext}
             WHERE c.deleted = 0 AND c.project_id IN (",
            type_code = opt("type_code"),
            exec_status = opt("exec_status"),
            signed_date = opt("signed_date"),
            change_amount = opt("change_amount"),
            parent_contract_id = opt("parent_contract_id"),
            tax_rate_pct = opt("tax_rate_pct"),
            payment_mode = opt("payment_mode"),
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(") ORDER BY c.created_at DESC");

        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(ContractFactRow {
                id: r.try_get("id").map_err(db_err)?,
                project_id: r.try_get("project_id").map_err(db_err)?,
                code: row_str(&r, "code"),
                name: r.try_get("name").map_err(db_err)?,
                supplier_id: row_str(&r, "supplier_id"),
                type_code: row_str(&r, "type_code"),
                status: row_str(&r, "status"),
                exec_status: row_str(&r, "exec_status"),
                sign_date: row_date_str(&r, "sign_date"),
                signed_date: row_date_str(&r, "signed_date"),
                amount: row_f64(&r, "amount"),
                change_amount: row_f64(&r, "change_amount"),
                parent_contract_id: row_str(&r, "parent_contract_id"),
                tax_rate_pct: row_f64(&r, "tax_rate_pct"),
                payment_mode: row_str(&r, "payment_mode"),
                current_pay_ratio: row_f64(&r, "current_pay_ratio"),
                remark: row_str(&r, "remark"),
            });
        }
        Ok(out)
    }

    pub async fn load_settlements_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<SettlementFactRow>> {
        if project_ids.is_empty() || !self.table_exists("settlements").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("settlements").await;
        let del = if cols.contains("deleted") {
            " AND deleted = 0"
        } else {
            ""
        };
        let actual_expr = if cols.contains("actual_amount") {
            "actual_amount"
        } else {
            "NULL AS actual_amount"
        };
        let code_expr = if cols.contains("code") {
            "code"
        } else {
            "NULL AS code"
        };
        let sc_expr = if cols.contains("status_code") {
            "status_code"
        } else {
            "NULL AS status_code"
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT id, project_id, contract_id, {code_expr}, {sc_expr}, settle_date, amount, {actual_expr}
             FROM settlements WHERE project_id IN ("
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if !del.is_empty() {
            qb.push(del);
        }
        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| SettlementFactRow {
                id: r.try_get("id").unwrap_or_default(),
                project_id: r.try_get("project_id").unwrap_or_default(),
                contract_id: row_str(&r, "contract_id"),
                code: row_str(&r, "code"),
                status_code: row_str(&r, "status_code"),
                settle_date: row_date_str(&r, "settle_date"),
                amount: row_f64(&r, "amount"),
                actual_amount: row_f64(&r, "actual_amount"),
            })
            .collect())
    }

    pub async fn load_payments_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<PaymentFactRow>> {
        if project_ids.is_empty() || !self.table_exists("payment_records").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("payment_records").await;
        let del = if cols.contains("deleted") {
            " AND deleted = 0"
        } else {
            ""
        };
        let sc_expr = if cols.contains("status_code") {
            "status_code"
        } else {
            "NULL AS status_code"
        };
        let pm_expr = if cols.contains("pay_month") {
            "pay_month"
        } else {
            "NULL AS pay_month"
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT id, project_id, contract_id, {sc_expr}, pay_date, {pm_expr}, amount
             FROM payment_records WHERE project_id IN ("
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if !del.is_empty() {
            qb.push(del);
        }
        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| PaymentFactRow {
                id: r.try_get("id").unwrap_or_default(),
                project_id: r.try_get("project_id").unwrap_or_default(),
                contract_id: row_str(&r, "contract_id"),
                status_code: row_str(&r, "status_code"),
                pay_date: row_date_str(&r, "pay_date"),
                pay_month: row_str(&r, "pay_month"),
                amount: row_f64(&r, "amount"),
            })
            .collect())
    }

    pub async fn load_invoices_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<InvoiceFactRow>> {
        if project_ids.is_empty() || !self.table_exists("invoices").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("invoices").await;
        let del = if cols.contains("deleted") {
            " AND deleted = 0"
        } else {
            ""
        };
        let sc_expr = if cols.contains("status_code") {
            "status_code"
        } else {
            "NULL AS status_code"
        };
        let sid_expr = if cols.contains("settlement_id") {
            "settlement_id"
        } else {
            "NULL AS settlement_id"
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT id, project_id, contract_id, {sid_expr}, {sc_expr}, invoice_date, amount_with_tax
             FROM invoices WHERE project_id IN ("
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if !del.is_empty() {
            qb.push(del);
        }
        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| InvoiceFactRow {
                id: r.try_get("id").unwrap_or_default(),
                project_id: r.try_get("project_id").unwrap_or_default(),
                contract_id: row_str(&r, "contract_id"),
                settlement_id: row_str(&r, "settlement_id"),
                status_code: row_str(&r, "status_code"),
                invoice_date: row_date_str(&r, "invoice_date"),
                amount_with_tax: row_f64(&r, "amount_with_tax"),
            })
            .collect())
    }

    pub async fn count_daily_reports_for_projects(&self, project_ids: &[String]) -> i64 {
        if project_ids.is_empty() || !self.table_exists("daily_reports").await {
            return 0;
        }
        let cols = self.ai_table_columns("daily_reports").await;
        let del = if cols.contains("deleted") {
            " AND deleted = 0"
        } else {
            ""
        };
        let mut qb = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM daily_reports WHERE project_id IN (");
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if !del.is_empty() {
            qb.push(del);
        }
        qb.build_query_scalar::<i64>()
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0)
    }

    pub async fn load_supplier_profile_facts(
        &self,
        project_id: &str,
    ) -> DomainResult<Vec<SupplierProfileFact>> {
        let contracts = self
            .load_contracts_for_projects(&[project_id.to_string()])
            .await?;
        let sups = self.load_suppliers_full(Some(project_id)).await?;
        let name_map: HashMap<String, String> =
            sups.into_iter().map(|s| (s.id, s.name)).collect();

        let mut facts = Vec::new();
        for c in contracts {
            if let Some(sid) = c.supplier_id {
                let label = name_map
                    .get(&sid)
                    .cloned()
                    .unwrap_or_else(|| sid.chars().take(8).collect());
                facts.push(SupplierProfileFact {
                    key: sid,
                    label,
                    amount: c.amount,
                    date: c.sign_date.or(c.signed_date),
                });
            }
        }
        Ok(facts)
    }

    pub async fn load_suppliers_full(
        &self,
        project_id: Option<&str>,
    ) -> DomainResult<Vec<SupplierFullRow>> {
        if !self.table_exists("suppliers").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("suppliers").await;
        let opt = |c: &str| {
            if cols.contains(c) {
                c.to_string()
            } else {
                format!("NULL AS {}", c)
            }
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT id, name, status, legal_person, contact_name, contact_phone, {}, {}, {}, {}, {} FROM suppliers WHERE deleted = 0",
            opt("contact_email"),
            opt("bank_name"),
            opt("bank_account"),
            opt("address"),
            opt("project_id"),
        ));
        if let Some(pid) = project_id {
            if cols.contains("project_id") {
                qb.push(" AND (project_id IS NULL OR project_id = ");
                qb.push_bind(pid.to_string());
                qb.push(")");
            }
        }
        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let mut live_counts: HashMap<String, i64> = HashMap::new();
        if let Some(pid) = project_id {
            for c in self.load_contracts_for_projects(&[pid.to_string()]).await? {
                if let Some(sid) = c.supplier_id {
                    if c.exec_status.as_deref() != Some("DONE_SETTLED") {
                        *live_counts.entry(sid).or_insert(0) += 1;
                    }
                }
            }
        }

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let id: String = r.try_get("id").map_err(db_err)?;
            let status_int: i64 = match r.try_get::<i64, _>("status") {
                Ok(n) => n,
                Err(_) => {
                    let s = row_str(&r, "status").unwrap_or_else(|| "ACTIVE".into());
                    if s == "0" || s.eq_ignore_ascii_case("INACTIVE") || s.eq_ignore_ascii_case("DISABLED") {
                        0
                    } else {
                        1
                    }
                }
            };
            let live_contract_count = live_counts.get(&id).copied().unwrap_or(0);
            out.push(SupplierFullRow {
                id,
                name: r.try_get("name").map_err(db_err)?,
                status: status_int,
                legal_person: row_str(&r, "legal_person"),
                contact_name: row_str(&r, "contact_name"),
                contact_phone: row_str(&r, "contact_phone"),
                contact_email: row_str(&r, "contact_email"),
                bank_name: row_str(&r, "bank_name"),
                bank_account: row_str(&r, "bank_account"),
                address: row_str(&r, "address"),
                project_id: row_str(&r, "project_id"),
                live_contract_count,
            });
        }
        Ok(out)
    }

    pub async fn agent_create_supplier(&self, args: &Value) -> DomainResult<Supplier> {
        self.create_supplier(args).await
    }

    pub async fn register_confirm_tx(
        &self,
        project_id: &str,
        body: &Value,
        can_edit_supplier: bool,
    ) -> DomainResult<Value> {
        let c = body.get("contract").and_then(|v| v.as_object());
        let s = body.get("supplier").and_then(|v| v.as_object());
        let str_of = |obj: Option<&serde_json::Map<String, Value>>, k: &str| -> Option<String> {
            obj.and_then(|m| m.get(k))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let num_of = |obj: Option<&serde_json::Map<String, Value>>, k: &str| -> Option<f64> {
            obj.and_then(|m| m.get(k)).and_then(|v| {
                v.as_f64().or_else(|| {
                    v.as_str().and_then(|s| {
                        let cleaned = s.replace([',', '，', '￥', '¥', '元', ' '], "");
                        cleaned.parse::<f64>().ok()
                    })
                })
            })
        };

        let code = str_of(c, "code")
            .ok_or_else(|| DomainError::BadRequest("合同编号不能为空".into()))?;
        let name = str_of(c, "name")
            .ok_or_else(|| DomainError::BadRequest("合同名称不能为空".into()))?;
        let amount = num_of(c, "amountWithTax")
            .or_else(|| num_of(c, "amount"))
            .filter(|&a| a.is_finite() && a >= 0.0)
            .ok_or_else(|| DomainError::BadRequest("合同金额必须是不小于 0 的数字".into()))?;

        let sign_date = str_of(c, "signDate");
        if let Some(sd) = &sign_date {
            if chrono::NaiveDate::parse_from_str(sd, "%Y-%m-%d").is_err() {
                return Err(DomainError::BadRequest(
                    "签订日期不是有效日期（应为 YYYY-MM-DD，例如 2026-02-28）".into(),
                ));
            }
        }
        let tax_rate_pct = match num_of(c, "taxRatePct") {
            None => None,
            Some(r) => {
                if !r.is_finite() || r < 0.0 {
                    return Err(DomainError::BadRequest("税率不能为负数".into()));
                }
                let norm = if r > 0.0 && r <= 1.0 { r * 100.0 } else { r };
                if norm > 100.0 {
                    return Err(DomainError::BadRequest(
                        "税率超过 100%：这里要填百分数，13 表示 13%".into(),
                    ));
                }
                Some(cms_calc::calc_round4(Some(norm)))
            }
        };

        let mut supplier_id = body
            .get("supplierId")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let skip_supplier = body
            .get("skipSupplier")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let supplier_name = str_of(s, "name");

        if let Some(sid) = &supplier_id {
            if self.get_supplier(sid).await?.is_none() {
                return Err(DomainError::NotFound("供应商不存在".into()));
            }
        }

        let will_create_supplier =
            supplier_id.is_none() && !skip_supplier && supplier_name.is_some();
        if will_create_supplier && !can_edit_supplier {
            return Err(DomainError::Forbidden(
                "新增供应商需要「供应商-编辑」权限：可以改选已有供应商，或请管理员授权后再登记".into(),
            ));
        }

        // Pre-prepare material rows and read table metadata BEFORE opening the SQLite transaction
        // (essential for `:memory:` pools with `max_connections = 1`).
        let write_materials = body
            .get("writeMaterials")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let mut material_skipped = 0usize;
        let mut material_merged = 0usize;
        let mut merged_rows: Vec<(String, String, String, Option<f64>, Option<f64>, Option<f64>)> =
            Vec::new();
        if write_materials {
            if let Some(items) = body.get("items").and_then(|v| v.as_array()) {
                let mut key_idx: HashMap<String, usize> = HashMap::new();
                for raw in items {
                    let mname = raw
                        .get("name")
                        .or_else(|| raw.get("物资名称"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default();
                    if mname.is_empty() {
                        material_skipped += 1;
                        continue;
                    }
                    let spec = raw
                        .get("spec")
                        .or_else(|| raw.get("规格型号"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default();
                    let unit = raw
                        .get("unit")
                        .or_else(|| raw.get("计量单位"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "项".to_string());
                    let qty = raw
                        .get("qty")
                        .or_else(|| raw.get("数量"))
                        .and_then(|v| v.as_f64());
                    let pwt = raw
                        .get("priceWithTax")
                        .or_else(|| raw.get("unitPriceWithTax"))
                        .or_else(|| raw.get("含税单价"))
                        .and_then(|v| v.as_f64());
                    let twt = raw
                        .get("totalWithTax")
                        .or_else(|| raw.get("amountWithTax"))
                        .or_else(|| raw.get("含税合价"))
                        .and_then(|v| v.as_f64())
                        .or_else(|| match (qty, pwt) {
                            (Some(q), Some(p)) => Some(cms_calc::calc_round4(Some(q * p))),
                            _ => None,
                        });
                    let key = format!("{}||{}", mname, spec);
                    if let Some(&idx) = key_idx.get(&key) {
                        material_merged += 1;
                        let r = &mut merged_rows[idx];
                        r.3 = match (r.3, qty) {
                            (Some(a), Some(b)) => Some(cms_calc::calc_round4(Some(a + b))),
                            (a, b) => a.or(b),
                        };
                        r.5 = match (r.5, twt) {
                            (Some(a), Some(b)) => Some(cms_calc::calc_round4(Some(a + b))),
                            (a, b) => a.or(b),
                        };
                    } else {
                        key_idx.insert(key, merged_rows.len());
                        merged_rows.push((mname, spec, unit, qty, pwt, twt));
                    }
                }
            }
        }

        let s_cols = self.ai_table_columns("suppliers").await;
        let c_cols = self.ai_table_columns("contracts").await;
        let has_mb = self.table_exists("material_bases").await;
        let has_cm = self.table_exists("contract_materials").await;

        let _write_guard = register_tx_lock().lock().await;
        let mut conn = self.pool.acquire().await.map_err(db_err)?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
        let now = now_ms();

        let tx_res: DomainResult<Value> = async {
            // 1) 检查或新建供应商（在同一事务内）
            let mut supplier_created = false;
            if will_create_supplier {
                if let Some(sname) = &supplier_name {
                    let existing: Option<String> = sqlx::query_scalar(
                        "SELECT id FROM suppliers WHERE name = ? AND deleted = 0 LIMIT 1",
                    )
                    .bind(sname)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    if let Some(eid) = existing {
                        supplier_id = Some(eid);
                    } else {
                        let any_dup: Option<String> = sqlx::query_scalar(
                            "SELECT id FROM suppliers WHERE name = ? LIMIT 1",
                        )
                        .bind(sname)
                        .fetch_optional(&mut *conn)
                        .await
                        .map_err(db_err)?;
                        if any_dup.is_some() {
                            return Err(DomainError::Conflict("供应商名称已存在".into()));
                        }
                        let sid = Uuid::new_v4().simple().to_string();
                        sqlx::query(
                            "INSERT INTO suppliers (id, name, legal_person, contact_name, contact_phone, status, version, synced, deleted, created_at, updated_at)
                             VALUES (?, ?, ?, ?, ?, 'ACTIVE', 0, 0, 0, ?, ?)",
                        )
                        .bind(&sid)
                        .bind(sname)
                        .bind(str_of(s, "legalPerson"))
                        .bind(str_of(s, "contactName"))
                        .bind(str_of(s, "contactPhone"))
                        .bind(now)
                        .bind(now)
                        .execute(&mut *conn)
                        .await
                        .map_err(db_err)?;
                        for (col, val) in [
                            ("contact_email", str_of(s, "contactEmail")),
                            ("bank_name", str_of(s, "bankName")),
                            ("bank_account", str_of(s, "bankAccount")),
                            ("address", str_of(s, "address")),
                        ] {
                            if s_cols.contains(col) {
                                if let Some(sv) = val {
                                    let q = format!("UPDATE suppliers SET {} = ? WHERE id = ?", col);
                                    sqlx::query(&q)
                                        .bind(sv)
                                        .bind(&sid)
                                        .execute(&mut *conn)
                                        .await
                                        .map_err(db_err)?;
                                }
                            }
                        }
                        supplier_id = Some(sid);
                        supplier_created = true;
                    }
                }
            }

            // 2) 合同编号查重 + 写入合同（在同一事务内）
            let dup_sql = if c_cols.contains("code") {
                "SELECT COUNT(*) FROM contracts WHERE deleted = 0 AND (code = ? OR contract_code = ?)"
            } else {
                "SELECT COUNT(*) FROM contracts WHERE deleted = 0 AND contract_code = ?"
            };
            let dup_count: i64 = if c_cols.contains("code") {
                sqlx::query_scalar(dup_sql)
                    .bind(&code)
                    .bind(&code)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db_err)?
            } else {
                sqlx::query_scalar(dup_sql)
                    .bind(&code)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db_err)?
            };
            if dup_count > 0 {
                return Err(DomainError::BadRequest(format!(
                    "合同编号 {} 已存在",
                    code
                )));
            }

            let contract_id = Uuid::new_v4().to_string();
            let remark = str_of(c, "remark");
            sqlx::query(
                r#"INSERT INTO contracts (
                    id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, remark,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, 'DRAFT', ?, ?, 0, 0, 0, ?, ?)"#,
            )
            .bind(&contract_id)
            .bind(project_id)
            .bind(&code)
            .bind(&name)
            .bind(&supplier_id)
            .bind(amount)
            .bind(&sign_date)
            .bind(&remark)
            .bind(now)
            .bind(now)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;

            // 若 Batch 2 扩展列已存在，一并写入
            for (col, val_str, val_num) in [
                ("code", Some(code.clone()), None),
                ("type_code", str_of(c, "typeCode"), None),
                ("payment_mode", str_of(c, "paymentMode"), None),
                ("material_description", str_of(c, "materialDescription"), None),
                ("amount", None, Some(amount)),
                ("tax_rate_pct", None, tax_rate_pct),
            ] {
                if c_cols.contains(col) {
                    if let Some(sv) = val_str {
                        let q = format!("UPDATE contracts SET {} = ? WHERE id = ?", col);
                        sqlx::query(&q)
                            .bind(sv)
                            .bind(&contract_id)
                            .execute(&mut *conn)
                            .await
                            .map_err(db_err)?;
                    } else if let Some(nv) = val_num {
                        let q = format!("UPDATE contracts SET {} = ? WHERE id = ?", col);
                        sqlx::query(&q)
                            .bind(nv)
                            .bind(&contract_id)
                            .execute(&mut *conn)
                            .await
                            .map_err(db_err)?;
                    }
                }
            }

            // 3) 可选写入物资明细（在同一事务内）
            let mut material_count = 0usize;
            let mut material_base_created = 0usize;

            if write_materials && has_mb && has_cm && !merged_rows.is_empty() {
                for (sort_i, (mname, spec, unit, qty, pwt, twt)) in merged_rows.into_iter().enumerate() {
                    let mb_id: Option<String> = sqlx::query_scalar(
                        "SELECT id FROM material_bases WHERE name = ? AND spec = ? AND status = 1 LIMIT 1",
                    )
                    .bind(&mname)
                    .bind(&spec)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let base_id = if let Some(eid) = mb_id {
                        eid
                    } else {
                        let nid = Uuid::new_v4().to_string();
                        sqlx::query(
                            "INSERT INTO material_bases (id, name, spec, unit, is_asset, is_safety_material, status, remark, version, synced, deleted, created_at, updated_at)
                             VALUES (?, ?, ?, ?, 0, 0, 1, '由 AI 文件登记自动创建', 0, 0, 0, ?, ?)",
                        )
                        .bind(&nid)
                        .bind(&mname)
                        .bind(&spec)
                        .bind(&unit)
                        .bind(now)
                        .bind(now)
                        .execute(&mut *conn)
                        .await
                        .map_err(db_err)?;
                        material_base_created += 1;
                        nid
                    };
                    let cm_id = Uuid::new_v4().to_string();
                    let pbt = match (pwt, tax_rate_pct) {
                        (Some(p), Some(r)) if r > -100.0 => {
                            Some(cms_calc::calc_round4(Some(p / (1.0 + r / 100.0))))
                        }
                        _ => None,
                    };
                    sqlx::query(
                        "INSERT INTO contract_materials (id, contract_id, material_base_id, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, sort_order, version, synced, deleted, created_at, updated_at)
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
                    )
                    .bind(&cm_id)
                    .bind(&contract_id)
                    .bind(&base_id)
                    .bind(&unit)
                    .bind(qty)
                    .bind(pbt)
                    .bind(tax_rate_pct)
                    .bind(pwt)
                    .bind(twt)
                    .bind((sort_i + 1) as i64)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    material_count += 1;
                }
            }

            Ok(json!({
                "supplierId": supplier_id,
                "supplierCreated": supplier_created,
                "contractId": contract_id,
                "code": code,
                "name": name,
                "materialCount": material_count,
                "materialBaseCreated": material_base_created,
                "materialSkipped": material_skipped,
                "materialMerged": material_merged,
            }))
        }
        .await;

        match tx_res {
            Ok(val) => {
                if let Err(e) = sqlx::query("COMMIT").execute(&mut *conn).await {
                    let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                    return Err(db_err(e));
                }
                Ok(val)
            }
            Err(e) => {
                let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                Err(e)
            }
        }
    }

    // ---------- 自适应跨批次数据集采集（表存在才查询） ----------

    pub async fn load_daily_reports_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<DailyReportFactRow>> {
        if project_ids.is_empty() || !self.table_exists("daily_reports").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("daily_reports").await;
        let opt = |c: &str| -> String {
            if cols.contains(c) {
                c.to_string()
            } else {
                format!("NULL AS {}", c)
            }
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT project_id, {}, {}, {}, {} FROM daily_reports WHERE project_id IN (",
            opt("entry_date"),
            opt("settle_qty"),
            opt("amount_after_tax"),
            opt("confirm_status_code"),
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| DailyReportFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                entry_date: row_date_str(&r, "entry_date"),
                settle_qty: row_f64(&r, "settle_qty"),
                amount_after_tax: row_f64(&r, "amount_after_tax"),
                confirm_status_code: row_str(&r, "confirm_status_code"),
            })
            .collect())
    }

    pub async fn load_procurement_tasks_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<ProcurementTaskFactRow>> {
        if project_ids.is_empty() || !self.table_exists("procurement_tasks").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("procurement_tasks").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT id, project_id, task_no, type, status, created_at FROM procurement_tasks WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| ProcurementTaskFactRow {
                id: r.try_get("id").unwrap_or_default(),
                project_id: r.try_get("project_id").unwrap_or_default(),
                task_no: row_str(&r, "task_no").unwrap_or_default(),
                task_type: row_str(&r, "type").unwrap_or_default(),
                status: row_str(&r, "status").unwrap_or_default(),
                created_at: row_date_str(&r, "created_at"),
            })
            .collect())
    }

    pub async fn load_procurement_bidders_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<ProcurementBidderFactRow>> {
        if project_ids.is_empty() || !self.table_exists("procurement_bidders").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("procurement_bidders").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, task_id, bidder_name, status, final_pre_tax_total, created_at FROM procurement_bidders WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| ProcurementBidderFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                task_id: r.try_get("task_id").unwrap_or_default(),
                bidder_name: row_str(&r, "bidder_name").unwrap_or_default(),
                status: row_str(&r, "status").unwrap_or_default(),
                final_pre_tax_total: row_f64(&r, "final_pre_tax_total"),
                created_at: row_date_str(&r, "created_at"),
            })
            .collect())
    }

    pub async fn load_settlement_ledgers_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<SettlementLedgerFactRow>> {
        if project_ids.is_empty() || !self.table_exists("settlement_ledgers").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("settlement_ledgers").await;
        let opt = |c: &str| {
            if cols.contains(c) {
                c.to_string()
            } else {
                format!("NULL AS {}", c)
            }
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT project_id, {}, {}, {}, {}, {}, {} FROM settlement_ledgers WHERE project_id IN (",
            opt("contract_id"),
            opt("settle_month"),
            opt("month_settle_amount"),
            opt("month_invoice_amount"),
            opt("factoring_discount"),
            opt("overdue_interest"),
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| SettlementLedgerFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                contract_id: row_str(&r, "contract_id"),
                settle_month: row_str(&r, "settle_month"),
                month_settle_amount: row_f64(&r, "month_settle_amount"),
                month_invoice_amount: row_f64(&r, "month_invoice_amount"),
                factoring_discount: row_f64(&r, "factoring_discount"),
                overdue_interest: row_f64(&r, "overdue_interest"),
            })
            .collect())
    }

    pub async fn load_profit_losses_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<ProfitLossFactRow>> {
        if project_ids.is_empty() || !self.table_exists("monthly_profit_losses").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("monthly_profit_losses").await;
        let has_det = self.table_exists("monthly_profit_loss_details").await;
        let det_expr = if has_det {
            "(SELECT COUNT(*) FROM monthly_profit_loss_details d WHERE d.profit_loss_id = m.id) AS detail_count"
        } else {
            "0 AS detail_count"
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT m.project_id, m.period, m.six_savings_amount, m.total_deduct_amount, {} FROM monthly_profit_losses m WHERE m.project_id IN (",
            det_expr
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND m.deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| ProfitLossFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                period: row_str(&r, "period").unwrap_or_default(),
                six_savings_amount: row_f64(&r, "six_savings_amount"),
                total_deduct_amount: row_f64(&r, "total_deduct_amount"),
                detail_count: r.try_get::<i64, _>("detail_count").unwrap_or(0),
            })
            .collect())
    }

    pub async fn load_labor_receiving_summaries_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<LaborSummaryFactRow>> {
        if project_ids.is_empty() || !self.table_exists("labor_receiving_summaries").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("labor_receiving_summaries").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, subcontractor_name, period, material_name, spec, unit, unit_price, return_qty, stock_take_qty, design_qty_cum, loss_rate FROM labor_receiving_summaries WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| LaborSummaryFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                subcontractor_name: row_str(&r, "subcontractor_name").unwrap_or_default(),
                period: row_str(&r, "period").unwrap_or_default(),
                material_name: row_str(&r, "material_name").unwrap_or_default(),
                spec: row_str(&r, "spec").unwrap_or_default(),
                unit: row_str(&r, "unit"),
                unit_price: row_f64(&r, "unit_price"),
                return_qty: row_f64(&r, "return_qty"),
                stock_take_qty: row_f64(&r, "stock_take_qty"),
                design_qty_cum: row_f64(&r, "design_qty_cum"),
                loss_rate: row_f64(&r, "loss_rate"),
            })
            .collect())
    }

    pub async fn load_receipt_orders_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<ReceiptOrderFactRow>> {
        if project_ids.is_empty() || !self.table_exists("receipt_orders").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("receipt_orders").await;
        let has_det = self.table_exists("receipt_order_details").await;
        let det_expr = if has_det {
            "(SELECT COUNT(*) FROM receipt_order_details d WHERE d.order_id = r.id) AS detail_count"
        } else {
            "0 AS detail_count"
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT r.project_id, r.order_no, r.order_date, r.supplier_name, r.status, {} FROM receipt_orders r WHERE r.project_id IN (",
            det_expr
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND r.deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| ReceiptOrderFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                order_no: row_str(&r, "order_no").unwrap_or_default(),
                order_date: row_date_str(&r, "order_date"),
                supplier_name: row_str(&r, "supplier_name"),
                status: row_str(&r, "status").unwrap_or_default(),
                detail_count: r.try_get::<i64, _>("detail_count").unwrap_or(0),
            })
            .collect())
    }

    pub async fn load_factoring_costs_for_contracts(
        &self,
        contract_ids: &[String],
    ) -> DomainResult<Vec<FactoringCostFactRow>> {
        if contract_ids.is_empty() || !self.table_exists("factoring_costs").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("factoring_costs").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT contract_id, financing_date, settlement_month, total_cost FROM factoring_costs WHERE contract_id IN (",
        );
        push_in_binds(&mut qb, contract_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| FactoringCostFactRow {
                contract_id: r.try_get("contract_id").unwrap_or_default(),
                financing_date: row_date_str(&r, "financing_date"),
                settlement_month: row_str(&r, "settlement_month"),
                total_cost: row_f64(&r, "total_cost"),
            })
            .collect())
    }

    pub async fn load_overdue_payables_for_contracts(
        &self,
        contract_ids: &[String],
    ) -> DomainResult<Vec<OverduePayableFactRow>> {
        if contract_ids.is_empty() || !self.table_exists("overdue_payables").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("overdue_payables").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT contract_id, settlement_month, overdue_interest FROM overdue_payables WHERE contract_id IN (",
        );
        push_in_binds(&mut qb, contract_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| OverduePayableFactRow {
                contract_id: r.try_get("contract_id").unwrap_or_default(),
                settlement_month: row_str(&r, "settlement_month").unwrap_or_default(),
                overdue_interest: row_f64(&r, "overdue_interest"),
            })
            .collect())
    }

    pub async fn load_asset_ledgers_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<AssetLedgerFactRow>> {
        if project_ids.is_empty() || !self.table_exists("asset_ledgers").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("asset_ledgers").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, date, source_code, qty, total_amount FROM asset_ledgers WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| AssetLedgerFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                date: row_date_str(&r, "date"),
                source_code: row_str(&r, "source_code"),
                qty: row_f64(&r, "qty"),
                total_amount: row_f64(&r, "total_amount"),
            })
            .collect())
    }

    pub async fn load_repayment_agreements_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<RepaymentFactRow>> {
        if project_ids.is_empty() || !self.table_exists("repayment_agreements").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("repayment_agreements").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, code, supplier_id, material, sign_date, settle_amount, agreed_debt_amount, paid_before_sign, paid_after_sign, overdue_unpaid FROM repayment_agreements WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| RepaymentFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                code: row_str(&r, "code").unwrap_or_default(),
                supplier_id: row_str(&r, "supplier_id"),
                material: row_str(&r, "material"),
                sign_date: row_date_str(&r, "sign_date"),
                settle_amount: row_f64(&r, "settle_amount"),
                agreed_debt_amount: row_f64(&r, "agreed_debt_amount"),
                paid_before_sign: row_f64(&r, "paid_before_sign"),
                paid_after_sign: row_f64(&r, "paid_after_sign"),
                overdue_unpaid: row_f64(&r, "overdue_unpaid"),
            })
            .collect())
    }

    pub async fn load_final_settlements_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<FinalSettlementFactRow>> {
        if project_ids.is_empty() || !self.table_exists("final_settlements").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("final_settlements").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, contract_id, code, status_code, total_amount, settled_at FROM final_settlements WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| FinalSettlementFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                contract_id: row_str(&r, "contract_id"),
                code: row_str(&r, "code"),
                status_code: row_str(&r, "status_code"),
                total_amount: row_f64(&r, "total_amount"),
                settled_at: row_date_str(&r, "settled_at"),
            })
            .collect())
    }

    pub async fn load_payment_procedures_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<PaymentProcedureFactRow>> {
        if project_ids.is_empty() || !self.table_exists("payment_procedures").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("payment_procedures").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, code, contract_id, settle_cum_amount, paid_cum_amount, unpaid_amount, pay_date, status_code, created_at FROM payment_procedures WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| PaymentProcedureFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                code: row_str(&r, "code"),
                contract_id: row_str(&r, "contract_id"),
                settle_cum_amount: row_f64(&r, "settle_cum_amount"),
                paid_cum_amount: row_f64(&r, "paid_cum_amount"),
                unpaid_amount: row_f64(&r, "unpaid_amount"),
                pay_date: row_date_str(&r, "pay_date"),
                status_code: row_str(&r, "status_code"),
                created_at: row_date_str(&r, "created_at"),
            })
            .collect())
    }

    pub async fn load_contract_change_logs_for_contracts(
        &self,
        contract_ids: &[String],
    ) -> DomainResult<Vec<ContractChangeLogFactRow>> {
        if contract_ids.is_empty() || !self.table_exists("contract_change_logs").await {
            return Ok(Vec::new());
        }
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT contract_id, field, field_label, before_value, after_value, operator, created_at FROM contract_change_logs WHERE contract_id IN (",
        );
        push_in_binds(&mut qb, contract_ids);
        qb.push(") ORDER BY created_at DESC");
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| ContractChangeLogFactRow {
                contract_id: r.try_get("contract_id").unwrap_or_default(),
                field: row_str(&r, "field").unwrap_or_default(),
                field_label: row_str(&r, "field_label"),
                before_value: row_str(&r, "before_value"),
                after_value: row_str(&r, "after_value"),
                operator: row_str(&r, "operator"),
                created_at: row_date_str(&r, "created_at"),
            })
            .collect())
    }

    pub async fn load_material_bases_all(&self) -> DomainResult<Vec<MaterialBaseFactRow>> {
        if !self.table_exists("material_bases").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("material_bases").await;
        let opt = |c: &str| {
            if cols.contains(c) {
                c.to_string()
            } else {
                format!("NULL AS {}", c)
            }
        };
        let del = if cols.contains("deleted") {
            " WHERE deleted = 0"
        } else {
            ""
        };
        let sql = format!(
            "SELECT name, spec, {}, {}, {}, is_asset, status FROM material_bases{}",
            opt("category_level1"),
            opt("category_level2"),
            opt("unit"),
            del
        );
        let rows = sqlx::query(&sql).fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| MaterialBaseFactRow {
                name: row_str(&r, "name").unwrap_or_default(),
                spec: row_str(&r, "spec").unwrap_or_default(),
                category_level1: row_str(&r, "category_level1"),
                category_level2: row_str(&r, "category_level2"),
                unit: row_str(&r, "unit"),
                is_asset: r.try_get::<i64, _>("is_asset").unwrap_or(0) != 0,
                status: r.try_get::<i64, _>("status").unwrap_or(1),
            })
            .collect())
    }

    pub async fn load_contract_materials_for_contracts(
        &self,
        contract_ids: &[String],
    ) -> DomainResult<Vec<ContractMaterialFactRow>> {
        if contract_ids.is_empty()
            || !self.table_exists("contract_materials").await
            || !self.table_exists("material_bases").await
        {
            return Ok(Vec::new());
        }
        let cm_cols = self.ai_table_columns("contract_materials").await;
        let opt = |c: &str| {
            if cm_cols.contains(c) {
                format!("cm.{}", c)
            } else {
                format!("NULL AS {}", c)
            }
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT cm.contract_id, mb.name AS material_name, mb.spec AS spec, {}, {}, {}, {}, {}, {}
             FROM contract_materials cm
             LEFT JOIN material_bases mb ON mb.id = cm.material_base_id
             WHERE cm.contract_id IN (",
            opt("qty"),
            opt("price_before_tax"),
            opt("price_with_tax"),
            opt("total_with_tax"),
            opt("income_price"),
            opt("std_price"),
        ));
        push_in_binds(&mut qb, contract_ids);
        qb.push(")");
        if cm_cols.contains("deleted") {
            qb.push(" AND cm.deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| ContractMaterialFactRow {
                contract_id: r.try_get("contract_id").unwrap_or_default(),
                material_name: row_str(&r, "material_name").unwrap_or_default(),
                spec: row_str(&r, "spec").unwrap_or_default(),
                qty: row_f64(&r, "qty"),
                price_before_tax: row_f64(&r, "price_before_tax"),
                price_with_tax: row_f64(&r, "price_with_tax"),
                total_with_tax: row_f64(&r, "total_with_tax"),
                income_price: row_f64(&r, "income_price"),
                std_price: row_f64(&r, "std_price"),
            })
            .collect())
    }

    pub async fn load_labor_auths_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<LaborAuthFactRow>> {
        if project_ids.is_empty() || !self.table_exists("labor_auth_ledgers").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("labor_auth_ledgers").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, subcontractor_name, legal_person, authorized_person, auth_start_date, auth_end_date, status FROM labor_auth_ledgers WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| LaborAuthFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                subcontractor_name: row_str(&r, "subcontractor_name").unwrap_or_default(),
                legal_person: row_str(&r, "legal_person"),
                authorized_person: row_str(&r, "authorized_person"),
                auth_start_date: row_date_str(&r, "auth_start_date"),
                auth_end_date: row_date_str(&r, "auth_end_date"),
                status: row_str(&r, "status"),
            })
            .collect())
    }

    pub async fn load_labor_receiving_docs_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<LaborDocFactRow>> {
        if project_ids.is_empty() || !self.table_exists("labor_receiving_docs").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("labor_receiving_docs").await;
        let has_det = self.table_exists("labor_receiving_summaries").await;
        let det_expr = if has_det {
            "(SELECT COUNT(*) FROM labor_receiving_summaries s WHERE s.doc_id = d.id) AS detail_count"
        } else {
            "0 AS detail_count"
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT d.project_id, d.doc_no, d.subcontractor_name, d.period, d.status, {} FROM labor_receiving_docs d WHERE d.project_id IN (",
            det_expr
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND d.deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| LaborDocFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                doc_no: row_str(&r, "doc_no").unwrap_or_default(),
                subcontractor_name: row_str(&r, "subcontractor_name").unwrap_or_default(),
                period: row_str(&r, "period").unwrap_or_default(),
                status: row_str(&r, "status"),
                detail_count: r.try_get::<i64, _>("detail_count").unwrap_or(0),
            })
            .collect())
    }

    pub async fn load_procurement_documents_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<ProcurementDocFactRow>> {
        if project_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let tasks = self.load_procurement_tasks_for_projects(project_ids).await?;
        let task_map: HashMap<String, (String, String)> = tasks
            .into_iter()
            .map(|t| (t.id, (t.project_id, t.task_no)))
            .collect();

        for (tbl, doc_type, date_col) in [
            ("procurement_notices", "采购公告", "procurement_time"),
            ("procurement_documents", "采购文件", "procurement_time"),
            ("procurement_price_compares", "价格对比", "published_at"),
            ("pre_meeting_minutes", "采前会纪要", "meeting_time"),
            ("framework_explanations", "框架协议事前说明", "published_at"),
            ("procurement_result_reports", "成交报告", "open_time"),
        ] {
            if !self.table_exists(tbl).await {
                continue;
            }
            let cols = self.ai_table_columns(tbl).await;
            let dc = if cols.contains(date_col) {
                format!("COALESCE({}, created_at) AS doc_date", date_col)
            } else {
                "created_at AS doc_date".to_string()
            };
            let mut qb = QueryBuilder::<Sqlite>::new(format!(
                "SELECT project_id, task_id, {} FROM {} WHERE project_id IN (",
                dc, tbl
            ));
            push_in_binds(&mut qb, project_ids);
            qb.push(")");
            if let Ok(rows) = qb.build().fetch_all(&self.pool).await {
                for r in rows {
                    let pid: String = r.try_get("project_id").unwrap_or_default();
                    let tid: String = r.try_get("task_id").unwrap_or_default();
                    let tno = task_map
                        .get(&tid)
                        .map(|(_, no)| no.clone())
                        .unwrap_or_default();
                    out.push(ProcurementDocFactRow {
                        project_id: pid,
                        task_no: tno,
                        doc_type: doc_type.to_string(),
                        date: row_date_str(&r, "doc_date"),
                        note: String::new(),
                    });
                }
            }
        }

        if self.table_exists("procurement_evaluations").await {
            let mut qb = QueryBuilder::<Sqlite>::new(
                "SELECT project_id, task_id, evaluator, conclusion, evaluated_at, created_at FROM procurement_evaluations WHERE project_id IN (",
            );
            push_in_binds(&mut qb, project_ids);
            qb.push(")");
            if let Ok(rows) = qb.build().fetch_all(&self.pool).await {
                for r in rows {
                    let pid: String = r.try_get("project_id").unwrap_or_default();
                    let tid: String = r.try_get("task_id").unwrap_or_default();
                    let tno = task_map
                        .get(&tid)
                        .map(|(_, no)| no.clone())
                        .unwrap_or_default();
                    let ev = row_str(&r, "evaluator").unwrap_or_default();
                    let conc = row_str(&r, "conclusion").unwrap_or_default();
                    let note = format!("{} {}", ev, conc).trim().to_string();
                    let dt = row_date_str(&r, "evaluated_at")
                        .or_else(|| row_date_str(&r, "created_at"));
                    out.push(ProcurementDocFactRow {
                        project_id: pid,
                        task_no: tno,
                        doc_type: "评标记录".into(),
                        date: dt,
                        note,
                    });
                }
            }
        }

        if self.table_exists("inspection_reports").await {
            let mut qb = QueryBuilder::<Sqlite>::new(
                "SELECT project_id, unit_name, inspection_time, published_at, created_at FROM inspection_reports WHERE project_id IN (",
            );
            push_in_binds(&mut qb, project_ids);
            qb.push(")");
            if let Ok(rows) = qb.build().fetch_all(&self.pool).await {
                for r in rows {
                    let pid: String = r.try_get("project_id").unwrap_or_default();
                    let unit = row_str(&r, "unit_name").unwrap_or_default();
                    let dt = row_date_str(&r, "inspection_time")
                        .or_else(|| row_date_str(&r, "published_at"))
                        .or_else(|| row_date_str(&r, "created_at"));
                    out.push(ProcurementDocFactRow {
                        project_id: pid,
                        task_no: String::new(),
                        doc_type: "考察报告".into(),
                        date: dt,
                        note: unit,
                    });
                }
            }
        }

        Ok(out)
    }
}
