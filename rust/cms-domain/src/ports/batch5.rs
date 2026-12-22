//! Batch 5 (AI 家族) 存储无关 Repository 端口。

use crate::entities::{AiAnalyticsReport, AiAnalyticsReportSummary, AiChatRun, AiEmbedding};
use crate::errors::DomainResult;
use std::future::Future;

#[derive(Debug, Clone, Default)]
pub struct AiAnalyticsListFilter {
    pub created_by: Option<String>,
    pub see_all: bool,
    pub project_id: Option<String>,
    pub has: Option<String>,
    pub answer_mode: Option<String>,
    pub keyword: Option<String>,
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
    pub page: u32,
    pub page_size: u32,
}

pub trait AiAnalyticsRepo: Send + Sync {
    fn list_reports(
        &self,
        filter: &AiAnalyticsListFilter,
    ) -> impl Future<Output = DomainResult<(Vec<AiAnalyticsReportSummary>, i64)>> + Send;

    fn get_report(&self, id: &str) -> impl Future<Output = DomainResult<Option<AiAnalyticsReport>>> + Send;

    fn create_report(&self, report: &AiAnalyticsReport) -> impl Future<Output = DomainResult<AiAnalyticsReport>> + Send;

    fn delete_report(&self, id: &str) -> impl Future<Output = DomainResult<bool>> + Send;
}

pub trait AiChatRunRepo: Send + Sync {
    fn get_run(&self, id: &str, project_id: &str) -> impl Future<Output = DomainResult<Option<AiChatRun>>> + Send;
}

pub trait AiEmbeddingRepo: Send + Sync {
    fn upsert_embedding(&self, item: &AiEmbedding) -> impl Future<Output = DomainResult<()>> + Send;
    fn list_embeddings(
        &self,
        project_id: &str,
        source: &str,
    ) -> impl Future<Output = DomainResult<Vec<AiEmbedding>>> + Send;
}
