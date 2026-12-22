//! Batch 4（Docs & Ops）存储无关 Repository 端口定义。

use crate::entities::{
    AssetLedger, Clause, ConflictChain, ContractTemplate, EditClaim, LaborAuthLedger,
    LaborReceivingDoc, MonthlyProfitLoss, Notification, ProcurementTask, ProcurementTemplate,
};
use crate::errors::DomainResult;
use serde_json::Value;
use std::future::Future;

pub trait ProcurementRepo: Send + Sync {
    fn list_tasks(
        &self,
        project_id: &str,
        query: &Value,
    ) -> impl Future<Output = DomainResult<(Vec<Value>, i64)>> + Send;
    fn get_task(&self, id: &str) -> impl Future<Output = DomainResult<Option<ProcurementTask>>> + Send;
    fn list_templates(
        &self,
        query: &Value,
    ) -> impl Future<Output = DomainResult<(Vec<ProcurementTemplate>, i64)>> + Send;
}

pub trait TemplateRepo: Send + Sync {
    fn list_templates(
        &self,
        project_id: Option<&str>,
        query: &Value,
    ) -> impl Future<Output = DomainResult<(Vec<ContractTemplate>, i64)>> + Send;
    fn get_template(
        &self,
        id: &str,
    ) -> impl Future<Output = DomainResult<Option<ContractTemplate>>> + Send;
    fn list_clauses(&self, query: &Value) -> impl Future<Output = DomainResult<Vec<Clause>>> + Send;
}

pub trait DocTemplateRepo: Send + Sync {
    fn list_doc_templates(
        &self,
        project_id: Option<&str>,
        query: &Value,
    ) -> impl Future<Output = DomainResult<Vec<ContractTemplate>>> + Send;
    fn get_doc_template(
        &self,
        id: &str,
    ) -> impl Future<Output = DomainResult<Option<ContractTemplate>>> + Send;
}

pub trait AssetRepo: Send + Sync {
    fn list_assets(
        &self,
        project_id: &str,
        query: &Value,
    ) -> impl Future<Output = DomainResult<(Vec<AssetLedger>, i64)>> + Send;
    fn flow_summary(
        &self,
        project_id: &str,
        start_date: Option<&str>,
        end_date: Option<&str>,
    ) -> impl Future<Output = DomainResult<Value>> + Send;
}

pub trait LaborRepo: Send + Sync {
    fn list_labor(
        &self,
        project_id: &str,
        query: &Value,
    ) -> impl Future<Output = DomainResult<(Vec<LaborAuthLedger>, i64)>> + Send;
    fn get_labor(
        &self,
        project_id: &str,
        id: &str,
    ) -> impl Future<Output = DomainResult<Option<LaborAuthLedger>>> + Send;
}

pub trait CostRepo: Send + Sync {
    fn list_receiving_docs(
        &self,
        project_id: &str,
        query: &Value,
    ) -> impl Future<Output = DomainResult<(Vec<LaborReceivingDoc>, i64)>> + Send;
    fn list_profit_losses(
        &self,
        project_id: &str,
        query: &Value,
    ) -> impl Future<Output = DomainResult<(Vec<MonthlyProfitLoss>, i64)>> + Send;
}

pub trait NotificationRepo: Send + Sync {
    fn list_notifications(
        &self,
        user_id: &str,
        query: &Value,
    ) -> impl Future<Output = DomainResult<(Vec<Notification>, i64)>> + Send;
    fn unread_count(&self, user_id: &str) -> impl Future<Output = DomainResult<i64>> + Send;
}

pub trait DashboardRepo: Send + Sync {
    fn overview(&self, project_id: &str) -> impl Future<Output = DomainResult<Value>> + Send;
    fn trend(&self, project_id: &str) -> impl Future<Output = DomainResult<Vec<Value>>> + Send;
    fn contract_type(&self, project_id: &str) -> impl Future<Output = DomainResult<Vec<Value>>> + Send;
    fn invoice_stats(&self, project_id: &str) -> impl Future<Output = DomainResult<Value>> + Send;
    fn reminders(&self, project_id: &str) -> impl Future<Output = DomainResult<Value>> + Send;
}

pub trait OfflineRepo: Send + Sync {
    fn list_conflicts(
        &self,
        project_id: &str,
        status: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<ConflictChain>, i64)>> + Send;
    fn get_claim(
        &self,
        entity_type: &str,
        entity_id: &str,
    ) -> impl Future<Output = DomainResult<Option<EditClaim>>> + Send;
}
