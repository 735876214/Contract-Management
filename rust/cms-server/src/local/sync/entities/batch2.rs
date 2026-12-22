//! Batch 2（合同全量 + 履约节点 + 总日报 + 收领单 + 结算单 + 结算台账 + 总结算单）S3 同步适配器。

use super::{
    exec_mark_synced, payload_opt_f64, payload_opt_i64, payload_opt_str, payload_str,
    query_count_active, query_local_state,
};
use crate::local::store::{
    fmt_ms, row_to_contract, row_to_daily_report, row_to_ext, row_to_final_settlement,
    row_to_final_settlement_item, row_to_fulfillment, row_to_receipt_detail, row_to_receipt_order,
    row_to_settlement, row_to_settlement_item, row_to_settlement_ledger, LocalStore,
};
use crate::local::sync::adapter::{BoxFuture, SyncEntityAdapter};
use chrono::{DateTime, Utc};
use cms_domain::entities::SyncEntityKind;
use cms_domain::{DomainError, DomainResult};
use cms_sync_core::{LocalSyncRecord, LocalSyncState, RemoteEntity};
use serde_json::{json, Value};
use sqlx::Row;

fn payload_ts_ms(v: &Value, key: &str, fallback: i64) -> i64 {
    let Some(val) = v.get(key) else {
        return fallback;
    };
    if let Some(i) = val.as_i64() {
        return i;
    }
    if let Some(f) = val.as_f64() {
        if f.is_finite() {
            return f as i64;
        }
    }
    if let Some(s) = val.as_str() {
        let t = s.trim();
        if let Ok(dt) = DateTime::parse_from_rfc3339(t) {
            return dt.timestamp_millis();
        }
        if let Ok(i) = t.parse::<i64>() {
            return i;
        }
    }
    fallback
}

pub struct ContractSyncAdapter;

impl SyncEntityAdapter for ContractSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::Contract.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "contracts"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM contracts")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let id: String = r.try_get("id").map_err(|e| e.to_string())?;
                let contract = row_to_contract(&r)?;
                let mut payload = serde_json::to_value(&contract)
                    .map_err(|e| DomainError::Internal(e.to_string()))?;

                if let Some(obj) = payload.as_object_mut() {
                    if let Some(er) = sqlx::query("SELECT * FROM contract_exts WHERE contract_id = ?")
                        .bind(&id)
                        .fetch_optional(&store.pool)
                        .await
                        .map_err(|e| e.to_string())?
                    {
                        obj.insert(
                            "ext".into(),
                            serde_json::to_value(row_to_ext(&er)?).unwrap_or(Value::Null),
                        );
                    }
                    let atts = sqlx::query(
                        "SELECT id, contract_id, file_name, url, size, created_at FROM contract_attachments WHERE contract_id = ?",
                    )
                    .bind(&id)
                    .fetch_all(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                    obj.insert(
                        "attachments".into(),
                        Value::Array(
                            atts.iter()
                                .map(|a| {
                                    json!({
                                        "id": a.try_get::<String, _>("id").unwrap_or_default(),
                                        "contractId": a.try_get::<String, _>("contract_id").unwrap_or_default(),
                                        "fileName": a.try_get::<String, _>("file_name").unwrap_or_default(),
                                        "url": a.try_get::<String, _>("url").unwrap_or_default(),
                                        "size": a.try_get::<Option<i64>, _>("size").ok().flatten(),
                                        "createdAt": fmt_ms(a.try_get::<i64, _>("created_at").unwrap_or(0)),
                                    })
                                })
                                .collect(),
                        ),
                    );
                    let pools = sqlx::query(
                        "SELECT id, contract_id, material_base_id, sort_order, created_at, updated_at FROM contract_material_pools WHERE contract_id = ?",
                    )
                    .bind(&id)
                    .fetch_all(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                    obj.insert(
                        "materialPools".into(),
                        Value::Array(
                            pools
                                .iter()
                                .map(|p| {
                                    json!({
                                        "id": p.try_get::<String, _>("id").unwrap_or_default(),
                                        "contractId": p.try_get::<String, _>("contract_id").unwrap_or_default(),
                                        "materialBaseId": p.try_get::<String, _>("material_base_id").unwrap_or_default(),
                                        "sortOrder": p.try_get::<i64, _>("sort_order").unwrap_or(0),
                                        "createdAt": fmt_ms(p.try_get::<i64, _>("created_at").unwrap_or(0)),
                                        "updatedAt": fmt_ms(p.try_get::<i64, _>("updated_at").unwrap_or(0)),
                                    })
                                })
                                .collect(),
                        ),
                    );
                    let drafts = sqlx::query(
                        "SELECT id, contract_id, material_base_id, seq_no, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, created_at, updated_at FROM contract_draft_materials WHERE contract_id = ?",
                    )
                    .bind(&id)
                    .fetch_all(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                    obj.insert(
                        "draftMaterials".into(),
                        Value::Array(
                            drafts
                                .iter()
                                .map(|d| {
                                    json!({
                                        "id": d.try_get::<String, _>("id").unwrap_or_default(),
                                        "contractId": d.try_get::<String, _>("contract_id").unwrap_or_default(),
                                        "materialBaseId": d.try_get::<String, _>("material_base_id").unwrap_or_default(),
                                        "seqNo": d.try_get::<Option<i64>, _>("seq_no").ok().flatten(),
                                        "unit": d.try_get::<Option<String>, _>("unit").ok().flatten(),
                                        "qty": d.try_get::<Option<f64>, _>("qty").ok().flatten(),
                                        "priceBeforeTax": d.try_get::<Option<f64>, _>("price_before_tax").ok().flatten(),
                                        "taxRatePct": d.try_get::<Option<f64>, _>("tax_rate_pct").ok().flatten(),
                                        "priceWithTax": d.try_get::<Option<f64>, _>("price_with_tax").ok().flatten(),
                                        "totalWithTax": d.try_get::<Option<f64>, _>("total_with_tax").ok().flatten(),
                                        "remark": d.try_get::<Option<String>, _>("remark").ok().flatten(),
                                        "sortOrder": d.try_get::<i64, _>("sort_order").unwrap_or(0),
                                        "createdAt": fmt_ms(d.try_get::<i64, _>("created_at").unwrap_or(0)),
                                        "updatedAt": fmt_ms(d.try_get::<i64, _>("updated_at").unwrap_or(0)),
                                    })
                                })
                                .collect(),
                        ),
                    );
                }

                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id,
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "contracts", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            let code = payload_opt_str(p, "code").or_else(|| payload_opt_str(p, "contractCode"));
            let amount = payload_opt_f64(p, "amount").or_else(|| payload_opt_f64(p, "contractAmount"));
            sqlx::query(
                r#"INSERT INTO contracts (
                    id, project_id, code, contract_code, name, type_code, sub_type_code, supplier_id,
                    sign_date, amount, contract_amount, tax_rate_pct, payment_method_code,
                    is_framework, is_supplement, parent_contract_id, year_seq, code_abbr_used,
                    supplement_seq, supplement_type_code, change_amount, change_qty, change_effective_date,
                    exec_status, status, template_id, form_data, material_description,
                    technical_clause_id, quality_clause_id, payment_clause_id, acceptance_clause_id,
                    signed_file_path, signed_file_name, signed_date, signed_remark, signed_at,
                    supplier_snapshot, remark, payment_mode, monthly_rate, grace_days, interest_cap_ratio,
                    created_by, task_id, archived_at, archived_by,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (
                    ?, ?, ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?,
                    ?, 1, ?, ?, ?
                ) ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id,
                    code = excluded.code,
                    contract_code = excluded.contract_code,
                    name = excluded.name,
                    type_code = excluded.type_code,
                    sub_type_code = excluded.sub_type_code,
                    supplier_id = excluded.supplier_id,
                    sign_date = excluded.sign_date,
                    amount = excluded.amount,
                    contract_amount = excluded.contract_amount,
                    tax_rate_pct = excluded.tax_rate_pct,
                    payment_method_code = excluded.payment_method_code,
                    is_framework = excluded.is_framework,
                    is_supplement = excluded.is_supplement,
                    parent_contract_id = excluded.parent_contract_id,
                    year_seq = excluded.year_seq,
                    code_abbr_used = excluded.code_abbr_used,
                    supplement_seq = excluded.supplement_seq,
                    supplement_type_code = excluded.supplement_type_code,
                    change_amount = excluded.change_amount,
                    change_qty = excluded.change_qty,
                    change_effective_date = excluded.change_effective_date,
                    exec_status = excluded.exec_status,
                    status = excluded.status,
                    template_id = excluded.template_id,
                    form_data = excluded.form_data,
                    material_description = excluded.material_description,
                    technical_clause_id = excluded.technical_clause_id,
                    quality_clause_id = excluded.quality_clause_id,
                    payment_clause_id = excluded.payment_clause_id,
                    acceptance_clause_id = excluded.acceptance_clause_id,
                    signed_file_path = excluded.signed_file_path,
                    signed_file_name = excluded.signed_file_name,
                    signed_date = excluded.signed_date,
                    signed_remark = excluded.signed_remark,
                    signed_at = excluded.signed_at,
                    supplier_snapshot = excluded.supplier_snapshot,
                    remark = excluded.remark,
                    payment_mode = excluded.payment_mode,
                    monthly_rate = excluded.monthly_rate,
                    grace_days = excluded.grace_days,
                    interest_cap_ratio = excluded.interest_cap_ratio,
                    created_by = excluded.created_by,
                    task_id = excluded.task_id,
                    archived_at = excluded.archived_at,
                    archived_by = excluded.archived_by,
                    version = excluded.version,
                    synced = 1,
                    deleted = excluded.deleted,
                    updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(&code)
            .bind(&code)
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "typeCode"))
            .bind(payload_opt_str(p, "subTypeCode"))
            .bind(payload_opt_str(p, "supplierId"))
            .bind(payload_opt_str(p, "signDate"))
            .bind(amount)
            .bind(amount)
            .bind(payload_opt_f64(p, "taxRatePct"))
            .bind(payload_opt_str(p, "paymentMethodCode"))
            .bind(payload_opt_str(p, "isFramework"))
            .bind(payload_opt_str(p, "isSupplement"))
            .bind(payload_opt_str(p, "parentContractId"))
            .bind(payload_opt_str(p, "yearSeq"))
            .bind(payload_opt_str(p, "codeAbbrUsed"))
            .bind(payload_opt_i64(p, "supplementSeq"))
            .bind(payload_opt_str(p, "supplementTypeCode"))
            .bind(payload_opt_f64(p, "changeAmount"))
            .bind(payload_opt_f64(p, "changeQty"))
            .bind(payload_opt_str(p, "changeEffectiveDate"))
            .bind(payload_opt_str(p, "execStatus"))
            .bind(payload_opt_str(p, "status"))
            .bind(payload_opt_str(p, "templateId"))
            .bind(payload_opt_str(p, "formData"))
            .bind(payload_opt_str(p, "materialDescription"))
            .bind(payload_opt_str(p, "technicalClauseId"))
            .bind(payload_opt_str(p, "qualityClauseId"))
            .bind(payload_opt_str(p, "paymentClauseId"))
            .bind(payload_opt_str(p, "acceptanceClauseId"))
            .bind(payload_opt_str(p, "signedFilePath"))
            .bind(payload_opt_str(p, "signedFileName"))
            .bind(payload_opt_str(p, "signedDate"))
            .bind(payload_opt_str(p, "signedRemark"))
            .bind(payload_opt_str(p, "signedAt"))
            .bind(payload_opt_str(p, "supplierSnapshot"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_str(p, "paymentMode"))
            .bind(payload_opt_f64(p, "monthlyRate"))
            .bind(payload_opt_i64(p, "graceDays"))
            .bind(payload_opt_f64(p, "interestCapRatio"))
            .bind(payload_opt_str(p, "createdBy"))
            .bind(payload_opt_str(p, "taskId"))
            .bind(payload_opt_str(p, "archivedAt"))
            .bind(payload_opt_str(p, "archivedBy"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;

            if let Some(ext) = p.get("ext").filter(|v| v.is_object()) {
                let eid = payload_str(ext, "id", &format!("{}-ext", remote.entity_id));
                sqlx::query(
                    "INSERT INTO contract_exts (id, contract_id, finance_code, procurement_src, is_direct_purchase, bid_name, current_pay_ratio, settlement_pay_ratio, supplier_category, bid_start_date, bid_win_date, disclosure_date, complaint, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                     ON CONFLICT(contract_id) DO UPDATE SET
                       finance_code = excluded.finance_code, procurement_src = excluded.procurement_src,
                       is_direct_purchase = excluded.is_direct_purchase, bid_name = excluded.bid_name,
                       current_pay_ratio = excluded.current_pay_ratio, settlement_pay_ratio = excluded.settlement_pay_ratio,
                       supplier_category = excluded.supplier_category, bid_start_date = excluded.bid_start_date,
                       bid_win_date = excluded.bid_win_date, disclosure_date = excluded.disclosure_date,
                       complaint = excluded.complaint, updated_at = excluded.updated_at",
                )
                .bind(&eid)
                .bind(&remote.entity_id)
                .bind(payload_opt_str(ext, "financeCode"))
                .bind(payload_opt_str(ext, "procurementSrc"))
                .bind(payload_opt_str(ext, "isDirectPurchase"))
                .bind(payload_opt_str(ext, "bidName"))
                .bind(payload_opt_f64(ext, "currentPayRatio"))
                .bind(payload_opt_f64(ext, "settlementPayRatio"))
                .bind(payload_opt_str(ext, "supplierCategory"))
                .bind(payload_opt_str(ext, "bidStartDate"))
                .bind(payload_opt_str(ext, "bidWinDate"))
                .bind(payload_opt_str(ext, "disclosureDate"))
                .bind(payload_opt_str(ext, "complaint"))
                .bind(payload_ts_ms(ext, "createdAt", remote.updated_at))
                .bind(payload_ts_ms(ext, "updatedAt", remote.updated_at))
                .execute(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            }
            if let Some(atts) = p.get("attachments").and_then(|v| v.as_array()) {
                sqlx::query("DELETE FROM contract_attachments WHERE contract_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                for a in atts {
                    let aid = payload_str(a, "id", &uuid::Uuid::new_v4().simple().to_string());
                    sqlx::query(
                        "INSERT INTO contract_attachments (id, contract_id, file_name, url, size, created_at) VALUES (?, ?, ?, ?, ?, ?)",
                    )
                    .bind(&aid)
                    .bind(&remote.entity_id)
                    .bind(payload_str(a, "fileName", "file"))
                    .bind(payload_str(a, "url", "/"))
                    .bind(payload_opt_i64(a, "size"))
                    .bind(payload_ts_ms(a, "createdAt", remote.updated_at))
                    .execute(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                }
            }
            if let Some(pools) = p.get("materialPools").and_then(|v| v.as_array()) {
                sqlx::query("DELETE FROM contract_material_pools WHERE contract_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                for mp in pools {
                    let mpid = payload_str(mp, "id", &uuid::Uuid::new_v4().simple().to_string());
                    sqlx::query(
                        "INSERT INTO contract_material_pools (id, contract_id, material_base_id, sort_order, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)",
                    )
                    .bind(&mpid)
                    .bind(&remote.entity_id)
                    .bind(payload_str(mp, "materialBaseId", ""))
                    .bind(payload_opt_i64(mp, "sortOrder").unwrap_or(0))
                    .bind(payload_ts_ms(mp, "createdAt", remote.updated_at))
                    .bind(payload_ts_ms(mp, "updatedAt", remote.updated_at))
                    .execute(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                }
            }
            if let Some(drafts) = p.get("draftMaterials").and_then(|v| v.as_array()) {
                sqlx::query("DELETE FROM contract_draft_materials WHERE contract_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                for dm in drafts {
                    let dmid = payload_str(dm, "id", &uuid::Uuid::new_v4().simple().to_string());
                    sqlx::query(
                        "INSERT INTO contract_draft_materials (id, contract_id, material_base_id, seq_no, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    )
                    .bind(&dmid)
                    .bind(&remote.entity_id)
                    .bind(payload_str(dm, "materialBaseId", ""))
                    .bind(payload_opt_i64(dm, "seqNo"))
                    .bind(payload_opt_str(dm, "unit"))
                    .bind(payload_opt_f64(dm, "qty"))
                    .bind(payload_opt_f64(dm, "priceBeforeTax"))
                    .bind(payload_opt_f64(dm, "taxRatePct"))
                    .bind(payload_opt_f64(dm, "priceWithTax"))
                    .bind(payload_opt_f64(dm, "totalWithTax"))
                    .bind(payload_opt_str(dm, "remark"))
                    .bind(payload_opt_i64(dm, "sortOrder").unwrap_or(0))
                    .bind(payload_ts_ms(dm, "createdAt", remote.updated_at))
                    .bind(payload_ts_ms(dm, "updatedAt", remote.updated_at))
                    .execute(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        })
    }

    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "contracts", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "contracts"))
    }
}

pub struct ContractFulfillmentSyncAdapter;

impl SyncEntityAdapter for ContractFulfillmentSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::ContractFulfillment.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "contractFulfillments"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM contract_fulfillments")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let today = Utc::now().date_naive();
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let entity = row_to_fulfillment(&r, today)?;
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: entity.version,
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(&entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "contract_fulfillments", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                "INSERT INTO contract_fulfillments (id, project_id, contract_id, name, plan_date, actual_date, owner, status_code, remark, created_by, version, synced, deleted, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                 ON CONFLICT(id) DO UPDATE SET
                   project_id = excluded.project_id, contract_id = excluded.contract_id, name = excluded.name,
                   plan_date = excluded.plan_date, actual_date = excluded.actual_date, owner = excluded.owner,
                   status_code = excluded.status_code, remark = excluded.remark, created_by = excluded.created_by,
                   version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at",
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "contractId", ""))
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "planDate"))
            .bind(payload_opt_str(p, "actualDate"))
            .bind(payload_opt_str(p, "owner"))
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
        Box::pin(exec_mark_synced(store, "contract_fulfillments", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "contract_fulfillments"))
    }
}

pub struct DailyReportSyncAdapter;

impl SyncEntityAdapter for DailyReportSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::DailyReport.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "dailyReports"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM daily_reports")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let entity = row_to_daily_report(&r)?;
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: entity.version,
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(&entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "daily_reports", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                "INSERT INTO daily_reports (
                    id, project_id, material_base_id, period_year, period_month, entry_date, exit_date,
                    contract_id, is_asset, is_safety_material, asset_supervision, department, personnel,
                    asset_status, source_code, material_category, material_type, material_name, steel_brand,
                    steel_count, spec, unit, weigh_qty, deduct_qty, settle_qty, is_weighed, no_accept_reason,
                    price_before_tax, tax_rate_pct, price_after_tax, amount_before_tax, amount_after_tax,
                    supplier_id, receive_unit, receiver, labor_contract, use_position, is_proxy, plate_no,
                    receipt_no, receipt_order_id, remark, subcontract_period, income_price, income_amount,
                    std_price, std_amount, confirm_status_code, confirmed_by, confirmed_at, confirm_remark,
                    version, synced, deleted, created_at, updated_at
                 ) VALUES (
                    ?, ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?, ?,
                    ?, 1, ?, ?, ?
                 ) ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id, material_base_id = excluded.material_base_id,
                    period_year = excluded.period_year, period_month = excluded.period_month,
                    entry_date = excluded.entry_date, exit_date = excluded.exit_date,
                    contract_id = excluded.contract_id, is_asset = excluded.is_asset,
                    is_safety_material = excluded.is_safety_material,
                    asset_supervision = excluded.asset_supervision, department = excluded.department,
                    personnel = excluded.personnel, asset_status = excluded.asset_status,
                    source_code = excluded.source_code, material_category = excluded.material_category,
                    material_type = excluded.material_type, material_name = excluded.material_name,
                    steel_brand = excluded.steel_brand, steel_count = excluded.steel_count,
                    spec = excluded.spec, unit = excluded.unit, weigh_qty = excluded.weigh_qty,
                    deduct_qty = excluded.deduct_qty, settle_qty = excluded.settle_qty,
                    is_weighed = excluded.is_weighed, no_accept_reason = excluded.no_accept_reason,
                    price_before_tax = excluded.price_before_tax, tax_rate_pct = excluded.tax_rate_pct,
                    price_after_tax = excluded.price_after_tax, amount_before_tax = excluded.amount_before_tax,
                    amount_after_tax = excluded.amount_after_tax, supplier_id = excluded.supplier_id,
                    receive_unit = excluded.receive_unit, receiver = excluded.receiver,
                    labor_contract = excluded.labor_contract, use_position = excluded.use_position,
                    is_proxy = excluded.is_proxy, plate_no = excluded.plate_no,
                    receipt_no = excluded.receipt_no, receipt_order_id = excluded.receipt_order_id,
                    remark = excluded.remark, subcontract_period = excluded.subcontract_period,
                    income_price = excluded.income_price, income_amount = excluded.income_amount,
                    std_price = excluded.std_price, std_amount = excluded.std_amount,
                    confirm_status_code = excluded.confirm_status_code,
                    confirmed_by = excluded.confirmed_by, confirmed_at = excluded.confirmed_at,
                    confirm_remark = excluded.confirm_remark,
                    version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at",
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_opt_str(p, "materialBaseId"))
            .bind(payload_opt_i64(p, "periodYear"))
            .bind(payload_opt_i64(p, "periodMonth"))
            .bind(payload_opt_str(p, "entryDate"))
            .bind(payload_opt_str(p, "exitDate"))
            .bind(payload_opt_str(p, "contractId"))
            .bind(payload_opt_str(p, "isAsset"))
            .bind(payload_opt_str(p, "isSafetyMaterial"))
            .bind(payload_opt_str(p, "assetSupervision"))
            .bind(payload_opt_str(p, "department"))
            .bind(payload_opt_str(p, "personnel"))
            .bind(payload_opt_str(p, "assetStatus"))
            .bind(payload_opt_str(p, "sourceCode"))
            .bind(payload_opt_str(p, "materialCategory"))
            .bind(payload_opt_str(p, "materialType"))
            .bind(payload_opt_str(p, "materialName"))
            .bind(payload_opt_str(p, "steelBrand"))
            .bind(payload_opt_i64(p, "steelCount"))
            .bind(payload_opt_str(p, "spec"))
            .bind(payload_opt_str(p, "unit"))
            .bind(payload_opt_f64(p, "weighQty"))
            .bind(payload_opt_f64(p, "deductQty"))
            .bind(payload_opt_f64(p, "settleQty"))
            .bind(payload_opt_str(p, "isWeighed"))
            .bind(payload_opt_str(p, "noAcceptReason"))
            .bind(payload_opt_f64(p, "priceBeforeTax"))
            .bind(payload_opt_f64(p, "taxRatePct"))
            .bind(payload_opt_f64(p, "priceAfterTax"))
            .bind(payload_opt_f64(p, "amountBeforeTax"))
            .bind(payload_opt_f64(p, "amountAfterTax"))
            .bind(payload_opt_str(p, "supplierId"))
            .bind(payload_opt_str(p, "receiveUnit"))
            .bind(payload_opt_str(p, "receiver"))
            .bind(payload_opt_str(p, "laborContract"))
            .bind(payload_opt_str(p, "usePosition"))
            .bind(payload_opt_str(p, "isProxy"))
            .bind(payload_opt_str(p, "plateNo"))
            .bind(payload_opt_str(p, "receiptNo"))
            .bind(payload_opt_str(p, "receiptOrderId"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_str(p, "subcontractPeriod"))
            .bind(payload_opt_f64(p, "incomePrice"))
            .bind(payload_opt_f64(p, "incomeAmount"))
            .bind(payload_opt_f64(p, "stdPrice"))
            .bind(payload_opt_f64(p, "stdAmount"))
            .bind(payload_opt_str(p, "confirmStatusCode"))
            .bind(payload_opt_str(p, "confirmedBy"))
            .bind(payload_opt_str(p, "confirmedAt"))
            .bind(payload_opt_str(p, "confirmRemark"))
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
        Box::pin(exec_mark_synced(store, "daily_reports", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "daily_reports"))
    }
}

pub struct ReceiptOrderSyncAdapter;

impl SyncEntityAdapter for ReceiptOrderSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::ReceiptOrder.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "receiptOrders"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM receipt_orders")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let mut entity = row_to_receipt_order(&r)?;
                let drows = sqlx::query(
                    "SELECT * FROM receipt_order_details WHERE order_id = ? ORDER BY sort_order ASC",
                )
                .bind(&entity.id)
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
                entity.details = Some(
                    drows
                        .iter()
                        .map(row_to_receipt_detail)
                        .collect::<DomainResult<Vec<_>>>()?,
                );
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: entity.version,
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(&entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "receipt_orders", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                "INSERT INTO receipt_orders (
                    id, project_id, order_no, supplier_id, supplier_name, supplier_type, supply_unit_id,
                    receiving_unit_id, receiving_unit_name, receiving_unit_type, subcontract_id, subcontract_name,
                    supply_subcontract_id, supply_subcontract_name, subcontractor_id, is_asset_flag, order_date,
                    receiver, material_contract_id, material_contract_no, settlement_id, status, scan_url,
                    scan_file_name, pushed_at, remark, created_by, version, synced, deleted, created_at, updated_at
                 ) VALUES (
                    ?, ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?, 1, ?, ?, ?
                 ) ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id, order_no = excluded.order_no, supplier_id = excluded.supplier_id,
                    supplier_name = excluded.supplier_name, supplier_type = excluded.supplier_type,
                    supply_unit_id = excluded.supply_unit_id, receiving_unit_id = excluded.receiving_unit_id,
                    receiving_unit_name = excluded.receiving_unit_name, receiving_unit_type = excluded.receiving_unit_type,
                    subcontract_id = excluded.subcontract_id, subcontract_name = excluded.subcontract_name,
                    supply_subcontract_id = excluded.supply_subcontract_id, supply_subcontract_name = excluded.supply_subcontract_name,
                    subcontractor_id = excluded.subcontractor_id, is_asset_flag = excluded.is_asset_flag,
                    order_date = excluded.order_date, receiver = excluded.receiver,
                    material_contract_id = excluded.material_contract_id, material_contract_no = excluded.material_contract_no,
                    settlement_id = excluded.settlement_id, status = excluded.status, scan_url = excluded.scan_url,
                    scan_file_name = excluded.scan_file_name, pushed_at = excluded.pushed_at, remark = excluded.remark,
                    version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at",
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "orderNo", &remote.entity_id))
            .bind(payload_opt_str(p, "supplierId"))
            .bind(payload_opt_str(p, "supplierName"))
            .bind(payload_opt_str(p, "supplierType"))
            .bind(payload_opt_str(p, "supplyUnitId"))
            .bind(payload_opt_str(p, "receivingUnitId"))
            .bind(payload_opt_str(p, "receivingUnitName"))
            .bind(payload_opt_str(p, "receivingUnitType"))
            .bind(payload_opt_str(p, "subcontractId"))
            .bind(payload_opt_str(p, "subcontractName"))
            .bind(payload_opt_str(p, "supplySubcontractId"))
            .bind(payload_opt_str(p, "supplySubcontractName"))
            .bind(payload_opt_str(p, "subcontractorId"))
            .bind(payload_opt_str(p, "isAssetFlag"))
            .bind(payload_opt_str(p, "orderDate"))
            .bind(payload_opt_str(p, "receiver"))
            .bind(payload_opt_str(p, "materialContractId"))
            .bind(payload_opt_str(p, "materialContractNo"))
            .bind(payload_opt_str(p, "settlementId"))
            .bind(payload_str(p, "status", "SAVED"))
            .bind(payload_opt_str(p, "scanUrl"))
            .bind(payload_opt_str(p, "scanFileName"))
            .bind(payload_opt_str(p, "pushedAt"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_str(p, "createdBy"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;

            if let Some(details) = p.get("details").and_then(|v| v.as_array()) {
                sqlx::query("DELETE FROM receipt_order_details WHERE order_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                for (i, d) in details.iter().enumerate() {
                    let did = payload_str(d, "id", &uuid::Uuid::new_v4().simple().to_string());
                    sqlx::query(
                        "INSERT INTO receipt_order_details (id, order_id, material_id, category_level1, category_level2, material_name, spec_model, unit, contract_qty, delivery_qty, received_qty, price_before_tax, tax_rate_pct, price_with_tax, total_price, usage_part, custodian, brand, remark, is_agent_purchase, sort_order, created_at, updated_at)
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    )
                    .bind(&did)
                    .bind(&remote.entity_id)
                    .bind(payload_opt_str(d, "materialId"))
                    .bind(payload_opt_str(d, "categoryLevel1"))
                    .bind(payload_opt_str(d, "categoryLevel2"))
                    .bind(payload_opt_str(d, "materialName"))
                    .bind(payload_opt_str(d, "specModel"))
                    .bind(payload_opt_str(d, "unit"))
                    .bind(payload_opt_f64(d, "contractQty"))
                    .bind(payload_opt_f64(d, "deliveryQty"))
                    .bind(payload_opt_f64(d, "receivedQty"))
                    .bind(payload_opt_f64(d, "priceBeforeTax"))
                    .bind(payload_opt_f64(d, "taxRatePct"))
                    .bind(payload_opt_f64(d, "priceWithTax"))
                    .bind(payload_opt_f64(d, "totalPrice"))
                    .bind(payload_opt_str(d, "usagePart"))
                    .bind(payload_opt_str(d, "custodian"))
                    .bind(payload_opt_str(d, "brand"))
                    .bind(payload_opt_str(d, "remark"))
                    .bind(payload_opt_str(d, "isAgentPurchase"))
                    .bind(payload_opt_i64(d, "sortOrder").unwrap_or((i + 1) as i64))
                    .bind(remote.updated_at)
                    .bind(remote.updated_at)
                    .execute(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        })
    }

    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "receipt_orders", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "receipt_orders"))
    }
}

pub struct SettlementSyncAdapter;

impl SyncEntityAdapter for SettlementSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::Settlement.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "settlements"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM settlements")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let mut entity = row_to_settlement(&r)?;
                let irows = sqlx::query(
                    "SELECT * FROM settlement_items WHERE settlement_id = ? ORDER BY sort_order ASC",
                )
                .bind(&entity.id)
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
                entity.items = Some(
                    irows
                        .iter()
                        .map(row_to_settlement_item)
                        .collect::<DomainResult<Vec<_>>>()?,
                );
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: entity.version,
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(&entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "settlements", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                "INSERT INTO settlements (id, project_id, contract_id, code, type_code, amount, deduct_amount, actual_amount, settle_date, status_code, remark, version, synced, deleted, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                 ON CONFLICT(id) DO UPDATE SET
                   project_id = excluded.project_id, contract_id = excluded.contract_id, code = excluded.code,
                   type_code = excluded.type_code, amount = excluded.amount, deduct_amount = excluded.deduct_amount,
                   actual_amount = excluded.actual_amount, settle_date = excluded.settle_date,
                   status_code = excluded.status_code, remark = excluded.remark,
                   version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at",
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_opt_str(p, "contractId"))
            .bind(payload_opt_str(p, "code"))
            .bind(payload_opt_str(p, "typeCode"))
            .bind(payload_opt_f64(p, "amount"))
            .bind(payload_opt_f64(p, "deductAmount"))
            .bind(payload_opt_f64(p, "actualAmount"))
            .bind(payload_opt_str(p, "settleDate"))
            .bind(payload_opt_str(p, "statusCode"))
            .bind(payload_opt_str(p, "remark"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;

            if let Some(items) = p.get("items").and_then(|v| v.as_array()) {
                sqlx::query("DELETE FROM settlement_items WHERE settlement_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                for (i, it) in items.iter().enumerate() {
                    let iid = payload_str(it, "id", &uuid::Uuid::new_v4().simple().to_string());
                    sqlx::query(
                        "INSERT INTO settlement_items (id, settlement_id, material_base_id, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, version, created_at)
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    )
                    .bind(&iid)
                    .bind(&remote.entity_id)
                    .bind(payload_str(it, "materialBaseId", ""))
                    .bind(payload_opt_f64(it, "qty"))
                    .bind(payload_opt_f64(it, "priceBeforeTax"))
                    .bind(payload_opt_f64(it, "taxRatePct"))
                    .bind(payload_opt_f64(it, "priceWithTax"))
                    .bind(payload_opt_f64(it, "totalWithTax"))
                    .bind(payload_opt_str(it, "remark"))
                    .bind(payload_opt_i64(it, "sortOrder").unwrap_or((i + 1) as i64))
                    .bind(payload_opt_i64(it, "version").unwrap_or(0))
                    .bind(remote.updated_at)
                    .execute(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        })
    }

    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "settlements", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "settlements"))
    }
}

pub struct SettlementLedgerSyncAdapter;

impl SyncEntityAdapter for SettlementLedgerSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::SettlementLedger.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "settlementLedgers"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM settlement_ledgers")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let entity = row_to_settlement_ledger(&r)?;
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: entity.version,
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(&entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "settlement_ledgers", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                "INSERT INTO settlement_ledgers (
                    id, project_id, contract_id, settlement_id, settle_month,
                    month_settle_amount, month_invoice_amount, settle_count, year_settle_amount,
                    cum_purchase_amount, start_settle_amount, month_actual_purchase,
                    factoring_discount, overdue_interest, year_settle_income, cum_settle_income,
                    is_on_account, remark, version, synced, deleted, created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                 ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id, contract_id = excluded.contract_id,
                    settlement_id = excluded.settlement_id, settle_month = excluded.settle_month,
                    month_settle_amount = excluded.month_settle_amount, month_invoice_amount = excluded.month_invoice_amount,
                    settle_count = excluded.settle_count, year_settle_amount = excluded.year_settle_amount,
                    cum_purchase_amount = excluded.cum_purchase_amount, start_settle_amount = excluded.start_settle_amount,
                    month_actual_purchase = excluded.month_actual_purchase, factoring_discount = excluded.factoring_discount,
                    overdue_interest = excluded.overdue_interest, year_settle_income = excluded.year_settle_income,
                    cum_settle_income = excluded.cum_settle_income, is_on_account = excluded.is_on_account,
                    remark = excluded.remark, version = excluded.version, synced = 1, deleted = excluded.deleted,
                    updated_at = excluded.updated_at",
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_opt_str(p, "contractId"))
            .bind(payload_opt_str(p, "settlementId"))
            .bind(payload_opt_str(p, "settleMonth"))
            .bind(payload_opt_f64(p, "monthSettleAmount"))
            .bind(payload_opt_f64(p, "monthInvoiceAmount"))
            .bind(payload_opt_i64(p, "settleCount"))
            .bind(payload_opt_f64(p, "yearSettleAmount"))
            .bind(payload_opt_f64(p, "cumPurchaseAmount"))
            .bind(payload_opt_f64(p, "startSettleAmount"))
            .bind(payload_opt_f64(p, "monthActualPurchase"))
            .bind(payload_opt_f64(p, "factoringDiscount"))
            .bind(payload_opt_f64(p, "overdueInterest"))
            .bind(payload_opt_f64(p, "yearSettleIncome"))
            .bind(payload_opt_f64(p, "cumSettleIncome"))
            .bind(payload_opt_str(p, "isOnAccount"))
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
        Box::pin(exec_mark_synced(store, "settlement_ledgers", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "settlement_ledgers"))
    }
}

pub struct FinalSettlementSyncAdapter;

impl SyncEntityAdapter for FinalSettlementSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::FinalSettlement.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "finalSettlements"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM final_settlements")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let mut entity = row_to_final_settlement(&r)?;
                let irows = sqlx::query(
                    "SELECT * FROM final_settlement_items WHERE final_settlement_id = ? ORDER BY sort_order ASC",
                )
                .bind(&entity.id)
                .fetch_all(&store.pool)
                .await
                .map_err(|e| e.to_string())?;
                entity.items = Some(
                    irows
                        .iter()
                        .map(row_to_final_settlement_item)
                        .collect::<DomainResult<Vec<_>>>()?,
                );
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: entity.id.clone(),
                    version: entity.version,
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(&entity).map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "final_settlements", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                "INSERT INTO final_settlements (
                    id, project_id, contract_id, code, status_code, settled_at,
                    total_amount, reduce_amount, doc_number, attachment_url, attachment_name,
                    remark, created_by, version, synced, deleted, created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                 ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id, contract_id = excluded.contract_id, code = excluded.code,
                    status_code = excluded.status_code, settled_at = excluded.settled_at,
                    total_amount = excluded.total_amount, reduce_amount = excluded.reduce_amount,
                    doc_number = excluded.doc_number, attachment_url = excluded.attachment_url,
                    attachment_name = excluded.attachment_name, remark = excluded.remark,
                    version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at",
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "contractId", ""))
            .bind(payload_opt_str(p, "code"))
            .bind(payload_str(p, "statusCode", "PENDING_ATTACHMENT"))
            .bind(payload_opt_str(p, "settledAt"))
            .bind(payload_opt_f64(p, "totalAmount"))
            .bind(payload_opt_f64(p, "reduceAmount"))
            .bind(payload_opt_str(p, "docNumber"))
            .bind(payload_opt_str(p, "attachmentUrl"))
            .bind(payload_opt_str(p, "attachmentName"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_str(p, "createdBy"))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| e.to_string())?;

            if let Some(items) = p.get("items").and_then(|v| v.as_array()) {
                sqlx::query("DELETE FROM final_settlement_items WHERE final_settlement_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                for (i, it) in items.iter().enumerate() {
                    let iid = payload_str(it, "id", &uuid::Uuid::new_v4().simple().to_string());
                    sqlx::query(
                        "INSERT INTO final_settlement_items (id, final_settlement_id, settle_month, amount, settlement_id, sort_order, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
                    )
                    .bind(&iid)
                    .bind(&remote.entity_id)
                    .bind(payload_str(it, "settleMonth", ""))
                    .bind(payload_opt_f64(it, "amount"))
                    .bind(payload_opt_str(it, "settlementId"))
                    .bind(payload_opt_i64(it, "sortOrder").unwrap_or((i + 1) as i64))
                    .bind(remote.updated_at)
                    .execute(&store.pool)
                    .await
                    .map_err(|e| e.to_string())?;
                }
            }
            let _ = fmt_ms(remote.updated_at);
            Ok(())
        })
    }

    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "final_settlements", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "final_settlements"))
    }
}
