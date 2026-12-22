//! S3 同步实体适配器接口与注册表。
//!
//! 后续迁移新模块时，只需实现 [`SyncEntityAdapter`] 并在 [`SyncRegistry::default_registry`]
//! 中注册即可接入双向同步与 manifest 统计，无需改动同步引擎主流程。

use crate::local::store::LocalStore;
use crate::local::sync::entities::{
    AiAnalyticsReportSyncAdapter, AssetLedgerSyncAdapter, ClauseSyncAdapter,
    ContractFulfillmentSyncAdapter, ContractMaterialSyncAdapter, ContractSyncAdapter,
    ContractTemplateSyncAdapter, DailyReportSyncAdapter, DictItemSyncAdapter,
    DictTypeSyncAdapter, FactoringCostSyncAdapter, FinalSettlementSyncAdapter,
    FrameworkExplanationSyncAdapter, InspectionReportSyncAdapter, InvoiceSyncAdapter,
    LaborAuthLedgerSyncAdapter, LaborReceivingDocSyncAdapter, MaterialBaseSyncAdapter,
    MonthlyProfitLossSyncAdapter, NotificationSyncAdapter, OtherProjectSyncAdapter,
    OverduePayableSyncAdapter, OverduePaymentSyncAdapter, PaymentProcedureSyncAdapter,
    PaymentRecordSyncAdapter, PreMeetingMinutesSyncAdapter, ProcurementBidderSyncAdapter,
    ProcurementDocumentSyncAdapter, ProcurementEvaluationSyncAdapter,
    ProcurementNoticeSyncAdapter, ProcurementPriceCompareSyncAdapter,
    ProcurementResultReportSyncAdapter, ProcurementTaskSyncAdapter,
    ProcurementTemplateSyncAdapter, ProjectSyncAdapter, ReceiptOrderSyncAdapter,
    RepaymentAgreementSyncAdapter, RoleSyncAdapter, SettlementLedgerSyncAdapter,
    SettlementSyncAdapter, SubcontractorSyncAdapter, SupplierSyncAdapter, SysParamSyncAdapter,
    UserSyncAdapter,
};
use cms_domain::DomainResult;
use cms_sync_core::{LocalSyncRecord, LocalSyncState, RemoteEntity};
use std::future::Future;
use std::pin::Pin;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait SyncEntityAdapter: Send + Sync {
    /// 对象键与协议中的实体类型标识（如 `"project"`）
    fn entity_type(&self) -> &'static str;

    /// `manifest.json` 的 `counts` 字段键名（如 `"projects"`）
    fn manifest_count_key(&self) -> &'static str;

    /// 列出本地该实体的全部同步快照
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>>;

    /// 查询本地单条记录的同步元数据
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>>;

    /// 将远端对象幂等写入本地存储
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>>;

    /// 标记本地记录已同步并更新版本号
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>>;

    /// 统计本地未软删除记录数
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>>;
}

/// 已注册的同步实体适配器集合
pub struct SyncRegistry {
    adapters: Vec<Box<dyn SyncEntityAdapter>>,
}

impl SyncRegistry {
    pub fn new() -> Self {
        Self { adapters: Vec::new() }
    }

    pub fn register(&mut self, adapter: Box<dyn SyncEntityAdapter>) {
        self.adapters.push(adapter);
    }

    pub fn get(&self, entity_type: &str) -> Option<&dyn SyncEntityAdapter> {
        self.adapters
            .iter()
            .find(|a| a.entity_type() == entity_type)
            .map(|a| a.as_ref())
    }

    pub fn iter(&self) -> impl Iterator<Item = &dyn SyncEntityAdapter> {
        self.adapters.iter().map(|a| a.as_ref())
    }

    pub fn default_registry() -> Self {
        let mut reg = Self::new();
        reg.register(Box::new(ProjectSyncAdapter));
        reg.register(Box::new(SupplierSyncAdapter));
        reg.register(Box::new(ContractSyncAdapter));
        reg.register(Box::new(DictTypeSyncAdapter));
        reg.register(Box::new(DictItemSyncAdapter));
        reg.register(Box::new(MaterialBaseSyncAdapter));
        reg.register(Box::new(ContractMaterialSyncAdapter));
        reg.register(Box::new(SubcontractorSyncAdapter));
        reg.register(Box::new(OtherProjectSyncAdapter));
        reg.register(Box::new(UserSyncAdapter));
        reg.register(Box::new(RoleSyncAdapter));
        reg.register(Box::new(SysParamSyncAdapter));
        reg.register(Box::new(ContractFulfillmentSyncAdapter));
        reg.register(Box::new(DailyReportSyncAdapter));
        reg.register(Box::new(ReceiptOrderSyncAdapter));
        reg.register(Box::new(SettlementSyncAdapter));
        reg.register(Box::new(SettlementLedgerSyncAdapter));
        reg.register(Box::new(FinalSettlementSyncAdapter));
        reg.register(Box::new(InvoiceSyncAdapter));
        reg.register(Box::new(PaymentRecordSyncAdapter));
        reg.register(Box::new(PaymentProcedureSyncAdapter));
        reg.register(Box::new(RepaymentAgreementSyncAdapter));
        reg.register(Box::new(FactoringCostSyncAdapter));
        reg.register(Box::new(OverduePayableSyncAdapter));
        reg.register(Box::new(OverduePaymentSyncAdapter));
        reg.register(Box::new(AiAnalyticsReportSyncAdapter));
        reg.register(Box::new(ProcurementTemplateSyncAdapter));
        reg.register(Box::new(ProcurementTaskSyncAdapter));
        reg.register(Box::new(FrameworkExplanationSyncAdapter));
        reg.register(Box::new(PreMeetingMinutesSyncAdapter));
        reg.register(Box::new(ProcurementNoticeSyncAdapter));
        reg.register(Box::new(ProcurementDocumentSyncAdapter));
        reg.register(Box::new(ProcurementResultReportSyncAdapter));
        reg.register(Box::new(ProcurementPriceCompareSyncAdapter));
        reg.register(Box::new(InspectionReportSyncAdapter));
        reg.register(Box::new(ProcurementBidderSyncAdapter));
        reg.register(Box::new(ProcurementEvaluationSyncAdapter));
        reg.register(Box::new(ContractTemplateSyncAdapter));
        reg.register(Box::new(ClauseSyncAdapter));
        reg.register(Box::new(AssetLedgerSyncAdapter));
        reg.register(Box::new(LaborAuthLedgerSyncAdapter));
        reg.register(Box::new(LaborReceivingDocSyncAdapter));
        reg.register(Box::new(MonthlyProfitLossSyncAdapter));
        reg.register(Box::new(NotificationSyncAdapter));
        reg
    }
}

impl Default for SyncRegistry {
    fn default() -> Self {
        Self::default_registry()
    }
}
