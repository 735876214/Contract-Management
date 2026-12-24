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


mod run_buffer;
mod config;
mod reports;
mod chat_runs;
mod embeddings;
mod facts_types;
mod facts_loaders;
mod register_confirm;
mod facts_more;

pub use self::run_buffer::*;
pub use self::facts_types::*;
