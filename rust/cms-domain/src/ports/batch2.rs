//! Batch 2 存储无关 Repository 端口。

use crate::entities::{
    DailyReport, FinalSettlement, ReceiptOrder, Settlement, SettlementLedger,
};
use crate::errors::DomainResult;
use std::future::Future;

pub trait DailyReportRepo: Send + Sync {
    fn list(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<DailyReport>, i64)>> + Send;

    fn get(
        &self,
        project_id: &str,
        id: &str,
    ) -> impl Future<Output = DomainResult<Option<DailyReport>>> + Send;
}

pub trait ReceiptOrderRepo: Send + Sync {
    fn list(
        &self,
        project_id: &str,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<ReceiptOrder>, i64)>> + Send;

    fn get(
        &self,
        project_id: &str,
        id: &str,
    ) -> impl Future<Output = DomainResult<Option<ReceiptOrder>>> + Send;
}

pub trait SettlementRepo: Send + Sync {
    fn list(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<Settlement>, i64)>> + Send;

    fn get(
        &self,
        project_id: &str,
        id: &str,
    ) -> impl Future<Output = DomainResult<Option<Settlement>>> + Send;

    fn list_ledger(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        settle_month: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<SettlementLedger>, i64)>> + Send;

    fn get_ledger(
        &self,
        project_id: &str,
        id: &str,
    ) -> impl Future<Output = DomainResult<Option<SettlementLedger>>> + Send;
}

pub trait FinalSettlementRepo: Send + Sync {
    fn list(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<FinalSettlement>, i64)>> + Send;

    fn get(
        &self,
        project_id: &str,
        id: &str,
    ) -> impl Future<Output = DomainResult<Option<FinalSettlement>>> + Send;
}
