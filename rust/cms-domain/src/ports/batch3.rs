//! Batch 3（资金链路）存储无关 Repository 端口。

use crate::entities::{
    FactoringCost, Invoice, OverduePayable, OverduePayment, PaymentProcedure, PaymentRecord,
    RepaymentAgreement,
};
use crate::errors::DomainResult;
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;

pub trait InvoiceRepo: Send + Sync {
    fn list_invoices(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<Invoice>, i64)>> + Send;

    fn get_invoice(&self, project_id: &str, id: &str) -> impl Future<Output = DomainResult<Option<Invoice>>> + Send;
}

pub trait PaymentRepo: Send + Sync {
    fn list_payment_records(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<PaymentRecord>, i64)>> + Send;

    fn get_payment_record(
        &self,
        project_id: &str,
        id: &str,
    ) -> impl Future<Output = DomainResult<Option<PaymentRecord>>> + Send;
}

pub trait PaymentProcedureRepo: Send + Sync {
    fn list_payment_procedures(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<PaymentProcedure>, i64)>> + Send;

    fn get_payment_procedure(
        &self,
        project_id: &str,
        id: &str,
    ) -> impl Future<Output = DomainResult<Option<PaymentProcedure>>> + Send;
}

pub trait RepaymentRepo: Send + Sync {
    fn list_repayments(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<RepaymentAgreement>, i64)>> + Send;

    fn get_repayment(
        &self,
        project_id: &str,
        id: &str,
    ) -> impl Future<Output = DomainResult<Option<RepaymentAgreement>>> + Send;
}

pub trait LedgerRepo: Send + Sync {
    fn list_ledger_contracts(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<Value>, i64)>> + Send;

    fn ledger_summary(&self, project_id: &str) -> impl Future<Output = DomainResult<Value>> + Send;
}

pub trait FinanceRepo: Send + Sync {
    fn list_factoring_costs(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        query: &HashMap<String, String>,
    ) -> impl Future<Output = DomainResult<(Vec<FactoringCost>, Value)>> + Send;

    fn list_overdue_payables(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        query: &HashMap<String, String>,
    ) -> impl Future<Output = DomainResult<(Vec<OverduePayable>, Value)>> + Send;

    fn list_overdue_payments(
        &self,
        project_id: &str,
        contract_id: &str,
    ) -> impl Future<Output = DomainResult<Vec<OverduePayment>>> + Send;
}
