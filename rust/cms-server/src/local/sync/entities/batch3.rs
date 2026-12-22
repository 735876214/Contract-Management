//! Batch 3（资金链路）SQLite S3 同步适配器。

use super::{
    exec_mark_synced, payload_opt_bool, payload_opt_f64, payload_opt_i64, payload_opt_str,
    payload_str, query_count_active, query_local_state,
};
use crate::local::store::{
    row_to_factoring_cost, row_to_invoice, row_to_overdue_payable, row_to_overdue_payment,
    row_to_payment_procedure, row_to_payment_record, row_to_repayment_agreement, LocalStore,
};
use crate::local::sync::adapter::{BoxFuture, SyncEntityAdapter};
use cms_domain::entities::{RepaymentDetail, SyncEntityKind};
use cms_domain::{DomainError, DomainResult};
use cms_sync_core::{LocalSyncRecord, LocalSyncState, RemoteEntity};
use serde_json::Value;
use sqlx::Row;

pub struct InvoiceSyncAdapter;

impl SyncEntityAdapter for InvoiceSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::Invoice.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "invoices"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM invoices")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let entity = row_to_invoice(&r)?;
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "invoices", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO invoices (
                    id, project_id, contract_id, settlement_id, goods_category, settle_period,
                    invoice_code, invoice_no, type_code, invoice_date, issuer, receiver,
                    amount_before_tax, tax_rate_pct, amount_with_tax, receive_date, review_status,
                    responsible_person, finance_transfer_status, image_url, status_code, red_of_invoice_id,
                    remark, version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id,
                    contract_id = excluded.contract_id,
                    settlement_id = excluded.settlement_id,
                    goods_category = excluded.goods_category,
                    settle_period = excluded.settle_period,
                    invoice_code = excluded.invoice_code,
                    invoice_no = excluded.invoice_no,
                    type_code = excluded.type_code,
                    invoice_date = excluded.invoice_date,
                    issuer = excluded.issuer,
                    receiver = excluded.receiver,
                    amount_before_tax = excluded.amount_before_tax,
                    tax_rate_pct = excluded.tax_rate_pct,
                    amount_with_tax = excluded.amount_with_tax,
                    receive_date = excluded.receive_date,
                    review_status = excluded.review_status,
                    responsible_person = excluded.responsible_person,
                    finance_transfer_status = excluded.finance_transfer_status,
                    image_url = excluded.image_url,
                    status_code = excluded.status_code,
                    red_of_invoice_id = excluded.red_of_invoice_id,
                    remark = excluded.remark,
                    version = excluded.version,
                    synced = 1,
                    deleted = excluded.deleted,
                    updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_opt_str(p, "contractId"))
            .bind(payload_opt_str(p, "settlementId"))
            .bind(payload_opt_str(p, "goodsCategory"))
            .bind(payload_opt_str(p, "settlePeriod"))
            .bind(payload_opt_str(p, "invoiceCode"))
            .bind(payload_opt_str(p, "invoiceNo"))
            .bind(payload_opt_str(p, "typeCode"))
            .bind(payload_opt_str(p, "invoiceDate"))
            .bind(payload_opt_str(p, "issuer"))
            .bind(payload_opt_str(p, "receiver"))
            .bind(payload_opt_f64(p, "amountBeforeTax"))
            .bind(payload_opt_f64(p, "taxRatePct"))
            .bind(payload_opt_f64(p, "amountWithTax"))
            .bind(payload_opt_str(p, "receiveDate"))
            .bind(payload_opt_str(p, "reviewStatus"))
            .bind(payload_opt_str(p, "responsiblePerson"))
            .bind(payload_opt_str(p, "financeTransferStatus"))
            .bind(payload_opt_str(p, "imageUrl"))
            .bind(payload_opt_str(p, "statusCode"))
            .bind(payload_opt_str(p, "redOfInvoiceId"))
            .bind(payload_opt_str(p, "remark"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "invoices", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "invoices"))
    }
}

pub struct PaymentRecordSyncAdapter;

impl SyncEntityAdapter for PaymentRecordSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::PaymentRecord.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "paymentRecords"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM payment_records")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let entity = row_to_payment_record(&r)?;
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "payment_records", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO payment_records (
                    id, project_id, contract_id, pay_month, amount, method_code, pay_date,
                    receipt_url, status_code, remark, version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id,
                    contract_id = excluded.contract_id,
                    pay_month = excluded.pay_month,
                    amount = excluded.amount,
                    method_code = excluded.method_code,
                    pay_date = excluded.pay_date,
                    receipt_url = excluded.receipt_url,
                    status_code = excluded.status_code,
                    remark = excluded.remark,
                    version = excluded.version,
                    synced = 1,
                    deleted = excluded.deleted,
                    updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_opt_str(p, "contractId"))
            .bind(payload_opt_str(p, "payMonth"))
            .bind(payload_opt_f64(p, "amount"))
            .bind(payload_opt_str(p, "methodCode"))
            .bind(payload_opt_str(p, "payDate"))
            .bind(payload_opt_str(p, "receiptUrl"))
            .bind(payload_opt_str(p, "statusCode"))
            .bind(payload_opt_str(p, "remark"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "payment_records", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "payment_records"))
    }
}

pub struct PaymentProcedureSyncAdapter;

impl SyncEntityAdapter for PaymentProcedureSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::PaymentProcedure.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "paymentProcedures"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM payment_procedures")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let entity = row_to_payment_procedure(&r)?;
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "payment_procedures", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO payment_procedures (
                    id, project_id, supplier_id, contract_id, code, settle_cum_amount,
                    paid_cum_amount, unpaid_amount, pay_date, status_code, remark, created_by,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id,
                    supplier_id = excluded.supplier_id,
                    contract_id = excluded.contract_id,
                    code = excluded.code,
                    settle_cum_amount = excluded.settle_cum_amount,
                    paid_cum_amount = excluded.paid_cum_amount,
                    unpaid_amount = excluded.unpaid_amount,
                    pay_date = excluded.pay_date,
                    status_code = excluded.status_code,
                    remark = excluded.remark,
                    created_by = excluded.created_by,
                    version = excluded.version,
                    synced = 1,
                    deleted = excluded.deleted,
                    updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_opt_str(p, "supplierId"))
            .bind(payload_opt_str(p, "contractId"))
            .bind(payload_opt_str(p, "code"))
            .bind(payload_opt_f64(p, "settleCumAmount"))
            .bind(payload_opt_f64(p, "paidCumAmount"))
            .bind(payload_opt_f64(p, "unpaidAmount"))
            .bind(payload_opt_str(p, "payDate"))
            .bind(payload_opt_str(p, "statusCode"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_str(p, "createdBy"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "payment_procedures", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "payment_procedures"))
    }
}

pub struct RepaymentAgreementSyncAdapter;

impl SyncEntityAdapter for RepaymentAgreementSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::RepaymentAgreement.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "repaymentAgreements"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM repayment_agreements")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let mut entity = row_to_repayment_agreement(&r)?;
                entity.details = store.list_repayment_details(&entity.id).await?;
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "repayment_agreements", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            let mut tx = store.pool.begin().await.map_err(|e| e.to_string())?;
            sqlx::query(
                r#"INSERT INTO repayment_agreements (
                    id, project_id, code, supplier_id, contract_id, material, sign_date,
                    settle_amount, agreed_debt_amount, paid_before_sign, paid_after_sign, overdue_unpaid,
                    remark, version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id,
                    code = excluded.code,
                    supplier_id = excluded.supplier_id,
                    contract_id = excluded.contract_id,
                    material = excluded.material,
                    sign_date = excluded.sign_date,
                    settle_amount = excluded.settle_amount,
                    agreed_debt_amount = excluded.agreed_debt_amount,
                    paid_before_sign = excluded.paid_before_sign,
                    paid_after_sign = excluded.paid_after_sign,
                    overdue_unpaid = excluded.overdue_unpaid,
                    remark = excluded.remark,
                    version = excluded.version,
                    synced = 1,
                    deleted = excluded.deleted,
                    updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "code", &remote.entity_id))
            .bind(payload_opt_str(p, "supplierId"))
            .bind(payload_opt_str(p, "contractId"))
            .bind(payload_opt_str(p, "material"))
            .bind(payload_opt_str(p, "signDate"))
            .bind(payload_opt_f64(p, "settleAmount"))
            .bind(payload_opt_f64(p, "agreedDebtAmount"))
            .bind(payload_opt_f64(p, "paidBeforeSign"))
            .bind(payload_opt_f64(p, "paidAfterSign"))
            .bind(payload_opt_f64(p, "overdueUnpaid"))
            .bind(payload_opt_str(p, "remark"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;

            sqlx::query("DELETE FROM repayment_details WHERE agreement_id = ?")
                .bind(&remote.entity_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;

            if let Some(arr) = p.get("details").and_then(Value::as_array) {
                for d in arr {
                    let detail_id = payload_str(d, "id", &uuid::Uuid::new_v4().simple().to_string());
                    let period = payload_opt_i64(d, "period");
                    let amount = payload_opt_f64(d, "amount");
                    let due_date = payload_opt_str(d, "dueDate");
                    let remark = payload_opt_str(d, "remark");
                    sqlx::query(
                        "INSERT INTO repayment_details (id, agreement_id, period, amount, due_date, remark, created_at)
                         VALUES (?, ?, ?, ?, ?, ?, ?)",
                    )
                    .bind(&detail_id)
                    .bind(&remote.entity_id)
                    .bind(period)
                    .bind(amount)
                    .bind(due_date)
                    .bind(remark)
                    .bind(remote.updated_at)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                }
            } else if let Ok(details) = serde_json::from_value::<Vec<RepaymentDetail>>(
                p.get("details").cloned().unwrap_or(Value::Null),
            ) {
                for d in details {
                    sqlx::query(
                        "INSERT INTO repayment_details (id, agreement_id, period, amount, due_date, remark, created_at)
                         VALUES (?, ?, ?, ?, ?, ?, ?)",
                    )
                    .bind(&d.id)
                    .bind(&remote.entity_id)
                    .bind(d.period)
                    .bind(d.amount)
                    .bind(&d.due_date)
                    .bind(&d.remark)
                    .bind(remote.updated_at)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                }
            }

            tx.commit().await.map_err(|e| e.to_string())?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "repayment_agreements", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "repayment_agreements"))
    }
}

pub struct FactoringCostSyncAdapter;

impl SyncEntityAdapter for FactoringCostSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::FactoringCost.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "factoringCosts"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM factoring_costs")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let entity = row_to_factoring_cost(&r)?;
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "factoring_costs", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO factoring_costs (
                    id, contract_id, seq_no, financing_date, financing_amount, actual_receipt,
                    financing_interest, handling_fee, total_cost, settlement_month, remark,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    contract_id = excluded.contract_id,
                    seq_no = excluded.seq_no,
                    financing_date = excluded.financing_date,
                    financing_amount = excluded.financing_amount,
                    actual_receipt = excluded.actual_receipt,
                    financing_interest = excluded.financing_interest,
                    handling_fee = excluded.handling_fee,
                    total_cost = excluded.total_cost,
                    settlement_month = excluded.settlement_month,
                    remark = excluded.remark,
                    version = excluded.version,
                    synced = 1,
                    deleted = excluded.deleted,
                    updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "contractId", ""))
            .bind(payload_opt_i64(p, "seqNo").unwrap_or(0))
            .bind(payload_opt_str(p, "financingDate"))
            .bind(payload_opt_f64(p, "financingAmount"))
            .bind(payload_opt_f64(p, "actualReceipt"))
            .bind(payload_opt_f64(p, "financingInterest"))
            .bind(payload_opt_f64(p, "handlingFee"))
            .bind(payload_opt_f64(p, "totalCost"))
            .bind(payload_opt_str(p, "settlementMonth"))
            .bind(payload_opt_str(p, "remark"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "factoring_costs", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "factoring_costs"))
    }
}

pub struct OverduePayableSyncAdapter;

impl SyncEntityAdapter for OverduePayableSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::OverduePayable.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "overduePayables"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM overdue_payables")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let entity = row_to_overdue_payable(&r)?;
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "overdue_payables", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            let waived: i64 = if payload_opt_bool(p, "waived").unwrap_or(false) { 1 } else { 0 };
            let is_sp: i64 = if payload_opt_bool(p, "isSettlementPeriod").unwrap_or(true) { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO overdue_payables (
                    id, contract_id, settlement_month, period_seq, material_amount, payment_ratio,
                    payable_amount, payable_date, overdue_start_date, interest_amount, overdue_days,
                    monthly_rate, overdue_interest, waived, prev_cumulative, remark, is_settlement_period,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    contract_id = excluded.contract_id,
                    settlement_month = excluded.settlement_month,
                    period_seq = excluded.period_seq,
                    material_amount = excluded.material_amount,
                    payment_ratio = excluded.payment_ratio,
                    payable_amount = excluded.payable_amount,
                    payable_date = excluded.payable_date,
                    overdue_start_date = excluded.overdue_start_date,
                    interest_amount = excluded.interest_amount,
                    overdue_days = excluded.overdue_days,
                    monthly_rate = excluded.monthly_rate,
                    overdue_interest = excluded.overdue_interest,
                    waived = excluded.waived,
                    prev_cumulative = excluded.prev_cumulative,
                    remark = excluded.remark,
                    is_settlement_period = excluded.is_settlement_period,
                    version = excluded.version,
                    synced = 1,
                    deleted = excluded.deleted,
                    updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "contractId", ""))
            .bind(payload_str(p, "settlementMonth", ""))
            .bind(payload_opt_i64(p, "periodSeq").unwrap_or(1))
            .bind(payload_opt_f64(p, "materialAmount"))
            .bind(payload_opt_f64(p, "paymentRatio"))
            .bind(payload_opt_f64(p, "payableAmount"))
            .bind(payload_opt_str(p, "payableDate"))
            .bind(payload_opt_str(p, "overdueStartDate"))
            .bind(payload_opt_f64(p, "interestAmount"))
            .bind(payload_opt_i64(p, "overdueDays"))
            .bind(payload_opt_f64(p, "monthlyRate"))
            .bind(payload_opt_f64(p, "overdueInterest"))
            .bind(waived)
            .bind(payload_opt_f64(p, "prevCumulative"))
            .bind(payload_opt_str(p, "remark"))
            .bind(is_sp)
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "overdue_payables", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "overdue_payables"))
    }
}

pub struct OverduePaymentSyncAdapter;

impl SyncEntityAdapter for OverduePaymentSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::OverduePayment.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "overduePayments"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM overdue_payments")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let entity = row_to_overdue_payment(&r)?;
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "overdue_payments", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO overdue_payments (
                    id, contract_id, payment_date, payment_amount, remark,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    contract_id = excluded.contract_id,
                    payment_date = excluded.payment_date,
                    payment_amount = excluded.payment_amount,
                    remark = excluded.remark,
                    version = excluded.version,
                    synced = 1,
                    deleted = excluded.deleted,
                    updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "contractId", ""))
            .bind(payload_str(p, "paymentDate", ""))
            .bind(payload_opt_f64(p, "paymentAmount").unwrap_or(0.0))
            .bind(payload_opt_str(p, "remark"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "overdue_payments", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "overdue_payments"))
    }
}
