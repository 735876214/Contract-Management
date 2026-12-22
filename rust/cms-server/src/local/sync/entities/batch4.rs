//! Batch 4 18 个新增 S3 同步实体的 SQLite 适配器。

use super::{
    exec_mark_synced, payload_bool, payload_opt_f64, payload_opt_i64, payload_opt_ms,
    payload_opt_str, payload_str, query_count_active, query_local_state,
};
use crate::local::store::{
    row_to_asset, row_to_bidder, row_to_clause, row_to_contract_template, row_to_document,
    row_to_evaluation, row_to_framework_explanation, row_to_inspection_report, row_to_labor,
    row_to_lrd, row_to_lrs, row_to_mpl, row_to_mpl_detail, row_to_notice, row_to_notification,
    row_to_pre_meeting, row_to_price_compare, row_to_proc_task, row_to_proc_tpl,
    row_to_proc_tpl_ver, row_to_result_report, row_to_template_variable, row_to_total_item,
    LocalStore,
};
use crate::local::sync::adapter::{BoxFuture, SyncEntityAdapter};
use cms_domain::entities::SyncEntityKind;
use cms_domain::{DomainError, DomainResult};
use cms_sync_core::{LocalSyncRecord, LocalSyncState, RemoteEntity};
use serde_json::Value;
use sqlx::Row;

fn payload_json_text(p: &Value, key: &str) -> Option<String> {
    let v = p.get(key)?;
    if v.is_null() {
        return None;
    }
    if let Some(s) = v.as_str() {
        return Some(s.to_string());
    }
    serde_json::to_string(v).ok()
}

macro_rules! simple_list_local {
    ($self:expr, $store:expr, $table:literal, $mapper:path) => {{
        let sql = concat!("SELECT * FROM ", $table);
        let rows = sqlx::query(sql)
            .fetch_all(&$store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(LocalSyncRecord {
                entity_type: $self.entity_type().into(),
                id: r
                    .try_get::<String, _>("id")
                    .map_err(|e| DomainError::Internal(e.to_string()))?,
                version: r.try_get("version").unwrap_or(0),
                updated_at: r.try_get("updated_at").unwrap_or(0),
                synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                payload: serde_json::to_value($mapper(&r))
                    .map_err(|e| DomainError::Internal(e.to_string()))?,
            });
        }
        Ok(out)
    }};
}

// 1. ProcurementTemplate
pub struct ProcurementTemplateSyncAdapter;
impl SyncEntityAdapter for ProcurementTemplateSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::ProcurementTemplate.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "procurementTemplates"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM procurement_templates")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| DomainError::Internal(e.to_string()))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let id: String = r
                    .try_get("id")
                    .map_err(|e| DomainError::Internal(e.to_string()))?;
                let mut payload = serde_json::to_value(row_to_proc_tpl(&r))
                    .map_err(|e| DomainError::Internal(e.to_string()))?;
                let ver_rows = sqlx::query(
                    "SELECT * FROM procurement_template_versions WHERE template_id = ? ORDER BY version ASC",
                )
                .bind(&id)
                .fetch_all(&store.pool)
                .await
                .unwrap_or_default();
                let versions: Vec<_> = ver_rows.iter().map(row_to_proc_tpl_ver).collect();
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert(
                        "versions".into(),
                        serde_json::to_value(&versions).unwrap_or_else(|_| Value::Array(vec![])),
                    );
                }
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id,
                    version: r.try_get("version").unwrap_or(1),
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
        Box::pin(query_local_state(store, "procurement_templates", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO procurement_templates (id, project_id, module_type, template_name, content, variables, tags, status, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id,
                     module_type = excluded.module_type,
                     template_name = excluded.template_name,
                     content = excluded.content,
                     variables = excluded.variables,
                     tags = excluded.tags,
                     status = excluded.status,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_opt_str(p, "projectId"))
            .bind(payload_str(p, "moduleType", &remote.entity_id))
            .bind(payload_str(p, "templateName", &remote.entity_id))
            .bind(payload_str(p, "content", ""))
            .bind(payload_json_text(p, "variables"))
            .bind(payload_json_text(p, "tags"))
            .bind(payload_opt_i64(p, "status").unwrap_or(1))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;

            if remote.deleted {
                let _ = sqlx::query("DELETE FROM procurement_template_versions WHERE template_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await;
            } else if let Some(vers) = p.get("versions").and_then(|v| v.as_array()) {
                let _ = sqlx::query("DELETE FROM procurement_template_versions WHERE template_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await;
                for v in vers {
                    let vid = payload_str(v, "id", &uuid::Uuid::new_v4().to_string());
                    let vname = payload_str(v, "templateName", "");
                    let vcontent = payload_str(v, "content", "");
                    let vvars = payload_json_text(v, "variables");
                    let vtags = payload_json_text(v, "tags");
                    let vnum = payload_opt_i64(v, "version").unwrap_or(1);
                    let vop = payload_opt_str(v, "operator");
                    let vcreated = payload_opt_ms(v, "createdAt").unwrap_or(remote.updated_at);
                    let _ = sqlx::query(
                        "INSERT OR REPLACE INTO procurement_template_versions (id, template_id, template_name, content, variables, tags, version, operator, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    )
                    .bind(vid)
                    .bind(&remote.entity_id)
                    .bind(vname)
                    .bind(vcontent)
                    .bind(vvars)
                    .bind(vtags)
                    .bind(vnum)
                    .bind(vop)
                    .bind(vcreated)
                    .execute(&store.pool)
                    .await;
                }
            }
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "procurement_templates", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "procurement_templates"))
    }
}

// 2. ProcurementTask
pub struct ProcurementTaskSyncAdapter;
impl SyncEntityAdapter for ProcurementTaskSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::ProcurementTask.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "procurementTasks"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM procurement_tasks")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| DomainError::Internal(e.to_string()))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let id: String = r
                    .try_get("id")
                    .map_err(|e| DomainError::Internal(e.to_string()))?;
                let mut payload = serde_json::to_value(row_to_proc_task(&r))
                    .map_err(|e| DomainError::Internal(e.to_string()))?;
                let item_rows = sqlx::query(
                    "SELECT * FROM procurement_total_items WHERE task_id = ? AND deleted = 0 ORDER BY sort_order ASC",
                )
                .bind(&id)
                .fetch_all(&store.pool)
                .await
                .unwrap_or_default();
                let items: Vec<_> = item_rows.iter().map(row_to_total_item).collect();
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert(
                        "totalItems".into(),
                        serde_json::to_value(&items).unwrap_or_else(|_| Value::Array(vec![])),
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
        Box::pin(query_local_state(store, "procurement_tasks", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            let task_project_id = payload_str(p, "projectId", "local-default-project");
            sqlx::query(
                r#"INSERT INTO procurement_tasks (
                    id, project_id, task_no, type, content, purpose, status, stage, pre_meeting_required,
                    total_list_id, procurement_category, tech_quality, acceptance_method, payment_method,
                    technical_clause_id, quality_clause_id, payment_clause_id, acceptance_clause_id,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id,
                     task_no = excluded.task_no,
                     type = excluded.type,
                     content = excluded.content,
                     purpose = excluded.purpose,
                     status = excluded.status,
                     stage = excluded.stage,
                     pre_meeting_required = excluded.pre_meeting_required,
                     total_list_id = excluded.total_list_id,
                     procurement_category = excluded.procurement_category,
                     tech_quality = excluded.tech_quality,
                     acceptance_method = excluded.acceptance_method,
                     payment_method = excluded.payment_method,
                     technical_clause_id = excluded.technical_clause_id,
                     quality_clause_id = excluded.quality_clause_id,
                     payment_clause_id = excluded.payment_clause_id,
                     acceptance_clause_id = excluded.acceptance_clause_id,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(&task_project_id)
            .bind(payload_str(p, "taskNo", &remote.entity_id))
            .bind(payload_str(p, "type", "SINGLE"))
            .bind(payload_str(p, "content", ""))
            .bind(payload_opt_str(p, "purpose"))
            .bind(payload_str(p, "status", "NOT_STARTED"))
            .bind(payload_opt_i64(p, "stage").unwrap_or(0))
            .bind(if payload_bool(p, "preMeetingRequired") { 1_i64 } else { 0_i64 })
            .bind(payload_opt_str(p, "totalListId"))
            .bind(payload_opt_str(p, "procurementCategory"))
            .bind(payload_opt_str(p, "techQuality"))
            .bind(payload_opt_str(p, "acceptanceMethod"))
            .bind(payload_opt_str(p, "paymentMethod"))
            .bind(payload_opt_str(p, "technicalClauseId"))
            .bind(payload_opt_str(p, "qualityClauseId"))
            .bind(payload_opt_str(p, "paymentClauseId"))
            .bind(payload_opt_str(p, "acceptanceClauseId"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;

            if remote.deleted {
                let _ = sqlx::query("DELETE FROM procurement_total_items WHERE task_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await;
            } else if let Some(items) = p.get("totalItems").and_then(|v| v.as_array()) {
                let _ = sqlx::query("DELETE FROM procurement_total_items WHERE task_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await;
                for (idx, it) in items.iter().enumerate() {
                    let iid = payload_str(it, "id", &uuid::Uuid::new_v4().to_string());
                    let ipid = payload_opt_str(it, "projectId").unwrap_or_else(|| task_project_id.clone());
                    let _ = sqlx::query(
                        r#"INSERT OR REPLACE INTO procurement_total_items (
                            id, project_id, task_id, material_base_id, material_name, spec, unit,
                            qty, income_price, std_cost, market_price, info_price, plan_price,
                            sort_order, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, 0, ?, ?)"#,
                    )
                    .bind(iid)
                    .bind(ipid)
                    .bind(&remote.entity_id)
                    .bind(payload_str(it, "materialBaseId", ""))
                    .bind(payload_str(it, "materialName", ""))
                    .bind(payload_str(it, "spec", ""))
                    .bind(payload_str(it, "unit", ""))
                    .bind(payload_opt_f64(it, "qty"))
                    .bind(payload_opt_f64(it, "incomePrice"))
                    .bind(payload_opt_f64(it, "stdCost"))
                    .bind(payload_opt_f64(it, "marketPrice"))
                    .bind(payload_opt_f64(it, "infoPrice"))
                    .bind(payload_opt_f64(it, "planPrice"))
                    .bind(payload_opt_i64(it, "sortOrder").unwrap_or(idx as i64))
                    .bind(payload_opt_i64(it, "version").unwrap_or(0))
                    .bind(created_at)
                    .bind(remote.updated_at)
                    .execute(&store.pool)
                    .await;
                }
            }
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "procurement_tasks", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "procurement_tasks"))
    }
}

// 3. FrameworkExplanation
pub struct FrameworkExplanationSyncAdapter;
impl SyncEntityAdapter for FrameworkExplanationSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::FrameworkExplanation.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "frameworkExplanations"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            simple_list_local!(self, store, "framework_explanations", row_to_framework_explanation)
        })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "framework_explanations", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO framework_explanations (
                    id, project_id, task_id, framework_intro, negotiation, inquiry_rows, price_compare_rows,
                    execution, cost_rows, attachments, reference_suppliers, published_at,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, task_id = excluded.task_id,
                     framework_intro = excluded.framework_intro, negotiation = excluded.negotiation,
                     inquiry_rows = excluded.inquiry_rows, price_compare_rows = excluded.price_compare_rows,
                     execution = excluded.execution, cost_rows = excluded.cost_rows,
                     attachments = excluded.attachments, reference_suppliers = excluded.reference_suppliers,
                     published_at = excluded.published_at,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "taskId", &remote.entity_id))
            .bind(payload_opt_str(p, "frameworkIntro"))
            .bind(payload_opt_str(p, "negotiation"))
            .bind(payload_json_text(p, "inquiryRows"))
            .bind(payload_json_text(p, "priceCompareRows"))
            .bind(payload_opt_str(p, "execution"))
            .bind(payload_json_text(p, "costRows"))
            .bind(payload_json_text(p, "attachments"))
            .bind(payload_json_text(p, "referenceSuppliers"))
            .bind(payload_opt_ms(p, "publishedAt"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "framework_explanations", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "framework_explanations"))
    }
}

// 4. PreMeetingMinutes
pub struct PreMeetingMinutesSyncAdapter;
impl SyncEntityAdapter for PreMeetingMinutesSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::PreMeetingMinutes.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "preMeetingMinutes"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move { simple_list_local!(self, store, "pre_meeting_minutes", row_to_pre_meeting) })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "pre_meeting_minutes", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO pre_meeting_minutes (
                    id, project_id, task_id, meeting_time, content, host, attendees, writer, reviewer,
                    purchase_items, tech_quality, acceptance, payment_terms, cost_rows, inquiry_sheets, published_at,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, task_id = excluded.task_id,
                     meeting_time = excluded.meeting_time, content = excluded.content,
                     host = excluded.host, attendees = excluded.attendees, writer = excluded.writer, reviewer = excluded.reviewer,
                     purchase_items = excluded.purchase_items, tech_quality = excluded.tech_quality,
                     acceptance = excluded.acceptance, payment_terms = excluded.payment_terms,
                     cost_rows = excluded.cost_rows, inquiry_sheets = excluded.inquiry_sheets, published_at = excluded.published_at,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "taskId", &remote.entity_id))
            .bind(payload_opt_ms(p, "meetingTime"))
            .bind(payload_opt_str(p, "content"))
            .bind(payload_opt_str(p, "host"))
            .bind(payload_json_text(p, "attendees"))
            .bind(payload_opt_str(p, "writer"))
            .bind(payload_opt_str(p, "reviewer"))
            .bind(payload_json_text(p, "purchaseItems"))
            .bind(payload_opt_str(p, "techQuality"))
            .bind(payload_opt_str(p, "acceptance"))
            .bind(payload_opt_str(p, "paymentTerms"))
            .bind(payload_json_text(p, "costRows"))
            .bind(payload_json_text(p, "inquirySheets"))
            .bind(payload_opt_ms(p, "publishedAt"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "pre_meeting_minutes", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "pre_meeting_minutes"))
    }
}

// 5. ProcurementNotice
pub struct ProcurementNoticeSyncAdapter;
impl SyncEntityAdapter for ProcurementNoticeSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::ProcurementNotice.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "procurementNotices"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move { simple_list_local!(self, store, "procurement_notices", row_to_notice) })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "procurement_notices", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO procurement_notices (
                    id, project_id, task_id, procurement_no, procurement_time, content,
                    tech_quality, acceptance_method, payment_method, contacts, contact_phones, published_at,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, task_id = excluded.task_id,
                     procurement_no = excluded.procurement_no, procurement_time = excluded.procurement_time,
                     content = excluded.content, tech_quality = excluded.tech_quality,
                     acceptance_method = excluded.acceptance_method, payment_method = excluded.payment_method,
                     contacts = excluded.contacts, contact_phones = excluded.contact_phones,
                     published_at = excluded.published_at,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "taskId", &remote.entity_id))
            .bind(payload_opt_str(p, "procurementNo"))
            .bind(payload_opt_ms(p, "procurementTime"))
            .bind(payload_opt_str(p, "content"))
            .bind(payload_opt_str(p, "techQuality"))
            .bind(payload_opt_str(p, "acceptanceMethod"))
            .bind(payload_opt_str(p, "paymentMethod"))
            .bind(payload_json_text(p, "contacts"))
            .bind(payload_json_text(p, "contactPhones"))
            .bind(payload_opt_ms(p, "publishedAt"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "procurement_notices", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "procurement_notices"))
    }
}

// 6. ProcurementDocument
pub struct ProcurementDocumentSyncAdapter;
impl SyncEntityAdapter for ProcurementDocumentSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::ProcurementDocument.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "procurementDocuments"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move { simple_list_local!(self, store, "procurement_documents", row_to_document) })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "procurement_documents", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO procurement_documents (
                    id, project_id, task_id, procurement_time, response_deposit, quote_description, published_at,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, task_id = excluded.task_id,
                     procurement_time = excluded.procurement_time, response_deposit = excluded.response_deposit,
                     quote_description = excluded.quote_description, published_at = excluded.published_at,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "taskId", &remote.entity_id))
            .bind(payload_opt_ms(p, "procurementTime"))
            .bind(payload_opt_f64(p, "responseDeposit"))
            .bind(payload_opt_str(p, "quoteDescription"))
            .bind(payload_opt_ms(p, "publishedAt"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "procurement_documents", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "procurement_documents"))
    }
}

// 7. ProcurementResultReport
pub struct ProcurementResultReportSyncAdapter;
impl SyncEntityAdapter for ProcurementResultReportSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::ProcurementResultReport.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "procurementResultReports"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move { simple_list_local!(self, store, "procurement_result_reports", row_to_result_report) })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "procurement_result_reports", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO procurement_result_reports (
                    id, project_id, task_id, unit_count, open_time, open_place, review_members,
                    approved_count, participant_count, abstain_count, valid_file_count,
                    suppliers, candidates, published_at, version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, task_id = excluded.task_id,
                     unit_count = excluded.unit_count, open_time = excluded.open_time, open_place = excluded.open_place,
                     review_members = excluded.review_members, approved_count = excluded.approved_count,
                     participant_count = excluded.participant_count, abstain_count = excluded.abstain_count,
                     valid_file_count = excluded.valid_file_count, suppliers = excluded.suppliers,
                     candidates = excluded.candidates, published_at = excluded.published_at,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "taskId", &remote.entity_id))
            .bind(payload_opt_i64(p, "unitCount"))
            .bind(payload_opt_ms(p, "openTime"))
            .bind(payload_opt_str(p, "openPlace"))
            .bind(payload_json_text(p, "reviewMembers"))
            .bind(payload_opt_i64(p, "approvedCount"))
            .bind(payload_opt_i64(p, "participantCount"))
            .bind(payload_opt_i64(p, "abstainCount"))
            .bind(payload_opt_i64(p, "validFileCount"))
            .bind(payload_json_text(p, "suppliers"))
            .bind(payload_json_text(p, "candidates"))
            .bind(payload_opt_ms(p, "publishedAt"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "procurement_result_reports", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "procurement_result_reports"))
    }
}

// 8. ProcurementPriceCompare
pub struct ProcurementPriceCompareSyncAdapter;
impl SyncEntityAdapter for ProcurementPriceCompareSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::ProcurementPriceCompare.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "procurementPriceCompares"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move { simple_list_local!(self, store, "procurement_price_compares", row_to_price_compare) })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "procurement_price_compares", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO procurement_price_compares (
                    id, project_id, task_id, pricing_method, benefit_analysis, items, published_at,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, task_id = excluded.task_id,
                     pricing_method = excluded.pricing_method, benefit_analysis = excluded.benefit_analysis,
                     items = excluded.items, published_at = excluded.published_at,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "taskId", &remote.entity_id))
            .bind(payload_opt_str(p, "pricingMethod"))
            .bind(payload_opt_str(p, "benefitAnalysis"))
            .bind(payload_json_text(p, "items"))
            .bind(payload_opt_ms(p, "publishedAt"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "procurement_price_compares", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "procurement_price_compares"))
    }
}

// 9. InspectionReport
pub struct InspectionReportSyncAdapter;
impl SyncEntityAdapter for InspectionReportSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::InspectionReport.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "inspectionReports"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move { simple_list_local!(self, store, "inspection_reports", row_to_inspection_report) })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "inspection_reports", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO inspection_reports (
                    id, project_id, unit_name, inspection_time, inspection_place, inspectors, content, conclusion, photos, published_at,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, unit_name = excluded.unit_name,
                     inspection_time = excluded.inspection_time, inspection_place = excluded.inspection_place,
                     inspectors = excluded.inspectors, content = excluded.content, conclusion = excluded.conclusion,
                     photos = excluded.photos, published_at = excluded.published_at,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "unitName", &remote.entity_id))
            .bind(payload_opt_ms(p, "inspectionTime"))
            .bind(payload_opt_str(p, "inspectionPlace"))
            .bind(payload_opt_str(p, "inspectors"))
            .bind(payload_opt_str(p, "content"))
            .bind(payload_opt_str(p, "conclusion"))
            .bind(payload_json_text(p, "photos"))
            .bind(payload_opt_ms(p, "publishedAt"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "inspection_reports", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "inspection_reports"))
    }
}

// 10. ProcurementBidder
pub struct ProcurementBidderSyncAdapter;
impl SyncEntityAdapter for ProcurementBidderSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::ProcurementBidder.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "procurementBidders"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move { simple_list_local!(self, store, "procurement_bidders", row_to_bidder) })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "procurement_bidders", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO procurement_bidders (
                    id, project_id, task_id, supplier_id, bidder_name, seq, deposit_paid, sealed, passed_first,
                    first_pre_tax_total, first_tax, second_pre_tax_total, second_tax, final_pre_tax_total,
                    status, bid_file_url, remark, created_by, version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, task_id = excluded.task_id, supplier_id = excluded.supplier_id,
                     bidder_name = excluded.bidder_name, seq = excluded.seq,
                     deposit_paid = excluded.deposit_paid, sealed = excluded.sealed, passed_first = excluded.passed_first,
                     first_pre_tax_total = excluded.first_pre_tax_total, first_tax = excluded.first_tax,
                     second_pre_tax_total = excluded.second_pre_tax_total, second_tax = excluded.second_tax,
                     final_pre_tax_total = excluded.final_pre_tax_total, status = excluded.status,
                     bid_file_url = excluded.bid_file_url, remark = excluded.remark,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "taskId", &remote.entity_id))
            .bind(payload_opt_str(p, "supplierId"))
            .bind(payload_str(p, "bidderName", &remote.entity_id))
            .bind(payload_opt_i64(p, "seq"))
            .bind(payload_opt_str(p, "depositPaid"))
            .bind(payload_opt_str(p, "sealed"))
            .bind(payload_opt_str(p, "passedFirst"))
            .bind(payload_opt_f64(p, "firstPreTaxTotal"))
            .bind(payload_opt_f64(p, "firstTax"))
            .bind(payload_opt_f64(p, "secondPreTaxTotal"))
            .bind(payload_opt_f64(p, "secondTax"))
            .bind(payload_opt_f64(p, "finalPreTaxTotal"))
            .bind(payload_str(p, "status", "SUBMITTED"))
            .bind(payload_opt_str(p, "bidFileUrl"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_str(p, "createdBy"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "procurement_bidders", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "procurement_bidders"))
    }
}

// 11. ProcurementEvaluation
pub struct ProcurementEvaluationSyncAdapter;
impl SyncEntityAdapter for ProcurementEvaluationSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::ProcurementEvaluation.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "procurementEvaluations"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move { simple_list_local!(self, store, "procurement_evaluations", row_to_evaluation) })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "procurement_evaluations", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO procurement_evaluations (
                    id, project_id, task_id, bidder_id, evaluator, score, rank, conclusion, comment, evaluated_at,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, task_id = excluded.task_id, bidder_id = excluded.bidder_id,
                     evaluator = excluded.evaluator, score = excluded.score, rank = excluded.rank,
                     conclusion = excluded.conclusion, comment = excluded.comment, evaluated_at = excluded.evaluated_at,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "taskId", &remote.entity_id))
            .bind(payload_str(p, "bidderId", &remote.entity_id))
            .bind(payload_str(p, "evaluator", ""))
            .bind(payload_opt_f64(p, "score"))
            .bind(payload_opt_i64(p, "rank"))
            .bind(payload_opt_str(p, "conclusion"))
            .bind(payload_opt_str(p, "comment"))
            .bind(payload_opt_ms(p, "evaluatedAt"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "procurement_evaluations", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "procurement_evaluations"))
    }
}

// 12. ContractTemplate
pub struct ContractTemplateSyncAdapter;
impl SyncEntityAdapter for ContractTemplateSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::ContractTemplate.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "contractTemplates"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM contract_templates")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| DomainError::Internal(e.to_string()))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let id: String = r
                    .try_get("id")
                    .map_err(|e| DomainError::Internal(e.to_string()))?;
                let var_rows = sqlx::query(
                    "SELECT * FROM template_variables WHERE template_id = ? ORDER BY created_at ASC, id ASC",
                )
                .bind(&id)
                .fetch_all(&store.pool)
                .await
                .unwrap_or_default();
                let vars: Vec<_> = var_rows.iter().map(row_to_template_variable).collect();
                let tpl = row_to_contract_template(&r, vars);
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id,
                    version: r.try_get("version").unwrap_or(1),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(tpl)
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "contract_templates", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO contract_templates (
                    id, name, category_code, tags, status, version, content, file_url, file_name,
                    page_setup, project_id, parent_id, created_by, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     name = excluded.name, category_code = excluded.category_code, tags = excluded.tags,
                     status = excluded.status, version = excluded.version, content = excluded.content,
                     file_url = excluded.file_url, file_name = excluded.file_name, page_setup = excluded.page_setup,
                     project_id = excluded.project_id, parent_id = excluded.parent_id,
                     synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "categoryCode"))
            .bind(payload_json_text(p, "tags"))
            .bind(payload_opt_i64(p, "status").unwrap_or(1))
            .bind(remote.version)
            .bind(payload_opt_str(p, "content"))
            .bind(payload_opt_str(p, "fileUrl"))
            .bind(payload_opt_str(p, "fileName"))
            .bind(payload_json_text(p, "pageSetup"))
            .bind(payload_opt_str(p, "projectId"))
            .bind(payload_opt_str(p, "parentId"))
            .bind(payload_opt_str(p, "createdBy"))
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;

            if remote.deleted {
                let _ = sqlx::query("DELETE FROM template_variables WHERE template_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await;
            } else if let Some(vars) = p.get("variables").and_then(|v| v.as_array()) {
                let _ = sqlx::query("DELETE FROM template_variables WHERE template_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await;
                for v in vars {
                    let vid = payload_str(v, "id", &uuid::Uuid::new_v4().to_string());
                    let vkey = payload_str(v, "varKey", "");
                    if vkey.is_empty() {
                        continue;
                    }
                    let _ = sqlx::query(
                        "INSERT OR REPLACE INTO template_variables (id, template_id, var_key, var_label, source_type, default_value, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
                    )
                    .bind(vid)
                    .bind(&remote.entity_id)
                    .bind(vkey)
                    .bind(payload_opt_str(v, "varLabel"))
                    .bind(payload_str(v, "sourceType", "MANUAL"))
                    .bind(payload_opt_str(v, "defaultValue"))
                    .bind(payload_opt_ms(v, "createdAt").unwrap_or(remote.updated_at))
                    .execute(&store.pool)
                    .await;
                }
            }
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "contract_templates", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "contract_templates"))
    }
}

// 13. Clause
pub struct ClauseSyncAdapter;
impl SyncEntityAdapter for ClauseSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::Clause.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "clauses"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move { simple_list_local!(self, store, "clauses", row_to_clause) })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "clauses", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO clauses (
                    id, title, content, category_code, type, sort_order, status, created_by,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     title = excluded.title, content = excluded.content, category_code = excluded.category_code,
                     type = excluded.type, sort_order = excluded.sort_order, status = excluded.status,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "title", &remote.entity_id))
            .bind(payload_str(p, "content", ""))
            .bind(payload_opt_str(p, "categoryCode"))
            .bind(payload_opt_str(p, "type"))
            .bind(payload_opt_i64(p, "sortOrder").unwrap_or(0))
            .bind(payload_opt_i64(p, "status").unwrap_or(1))
            .bind(payload_opt_str(p, "createdBy"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "clauses", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "clauses"))
    }
}

// 14. AssetLedger
pub struct AssetLedgerSyncAdapter;
impl SyncEntityAdapter for AssetLedgerSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::AssetLedger.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "assetLedgers"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move { simple_list_local!(self, store, "asset_ledgers", row_to_asset) })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "asset_ledgers", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO asset_ledgers (
                    id, project_id, date, source_code, category_l1_code, category_focus_code,
                    name, spec, unit, qty, price, total_amount, supplier_id, receive_unit, responsible,
                    in_use_qty, idle_qty, scrap_qty, lost_qty,
                    in_use_amount, idle_amount, scrap_amount, lost_amount,
                    remark, turnover_count, original_price, original_total, transfer_out_price, transfer_out_amount,
                    receipt_order_id, receipt_detail_id, version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, date = excluded.date, source_code = excluded.source_code,
                     category_l1_code = excluded.category_l1_code, category_focus_code = excluded.category_focus_code,
                     name = excluded.name, spec = excluded.spec, unit = excluded.unit, qty = excluded.qty,
                     price = excluded.price, total_amount = excluded.total_amount, supplier_id = excluded.supplier_id,
                     receive_unit = excluded.receive_unit, responsible = excluded.responsible,
                     in_use_qty = excluded.in_use_qty, idle_qty = excluded.idle_qty,
                     scrap_qty = excluded.scrap_qty, lost_qty = excluded.lost_qty,
                     in_use_amount = excluded.in_use_amount, idle_amount = excluded.idle_amount,
                     scrap_amount = excluded.scrap_amount, lost_amount = excluded.lost_amount,
                     remark = excluded.remark, turnover_count = excluded.turnover_count,
                     original_price = excluded.original_price, original_total = excluded.original_total,
                     transfer_out_price = excluded.transfer_out_price, transfer_out_amount = excluded.transfer_out_amount,
                     receipt_order_id = excluded.receipt_order_id, receipt_detail_id = excluded.receipt_detail_id,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_opt_ms(p, "date"))
            .bind(payload_opt_str(p, "sourceCode"))
            .bind(payload_opt_str(p, "categoryL1Code"))
            .bind(payload_opt_str(p, "categoryFocusCode"))
            .bind(payload_opt_str(p, "name"))
            .bind(payload_opt_str(p, "spec"))
            .bind(payload_opt_str(p, "unit"))
            .bind(payload_opt_f64(p, "qty"))
            .bind(payload_opt_f64(p, "price"))
            .bind(payload_opt_f64(p, "totalAmount"))
            .bind(payload_opt_str(p, "supplierId"))
            .bind(payload_opt_str(p, "receiveUnit"))
            .bind(payload_opt_str(p, "responsible"))
            .bind(payload_opt_f64(p, "inUseQty"))
            .bind(payload_opt_f64(p, "idleQty"))
            .bind(payload_opt_f64(p, "scrapQty"))
            .bind(payload_opt_f64(p, "lostQty"))
            .bind(payload_opt_f64(p, "inUseAmount"))
            .bind(payload_opt_f64(p, "idleAmount"))
            .bind(payload_opt_f64(p, "scrapAmount"))
            .bind(payload_opt_f64(p, "lostAmount"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_i64(p, "turnoverCount"))
            .bind(payload_opt_f64(p, "originalPrice"))
            .bind(payload_opt_f64(p, "originalTotal"))
            .bind(payload_opt_f64(p, "transferOutPrice"))
            .bind(payload_opt_f64(p, "transferOutAmount"))
            .bind(payload_opt_str(p, "receiptOrderId"))
            .bind(payload_opt_str(p, "receiptDetailId"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "asset_ledgers", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "asset_ledgers"))
    }
}

// 15. LaborAuthLedger
pub struct LaborAuthLedgerSyncAdapter;
impl SyncEntityAdapter for LaborAuthLedgerSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::LaborAuthLedger.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "laborAuthLedgers"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move { simple_list_local!(self, store, "labor_auth_ledgers", row_to_labor) })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "labor_auth_ledgers", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO labor_auth_ledgers (
                    id, project_id, subcontractor_id, subcontractor_name, subcontract_content, subcontract_id,
                    legal_person, authorized_person, authorized_person_id_no, project_name,
                    id_card_front, id_card_back, signature_screenshot, signed_auth_file,
                    auth_start_date, auth_end_date, status, remark, created_by,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, subcontractor_id = excluded.subcontractor_id,
                     subcontractor_name = excluded.subcontractor_name, subcontract_content = excluded.subcontract_content,
                     subcontract_id = excluded.subcontract_id, legal_person = excluded.legal_person,
                     authorized_person = excluded.authorized_person, authorized_person_id_no = excluded.authorized_person_id_no,
                     project_name = excluded.project_name, id_card_front = excluded.id_card_front,
                     id_card_back = excluded.id_card_back, signature_screenshot = excluded.signature_screenshot,
                     signed_auth_file = excluded.signed_auth_file, auth_start_date = excluded.auth_start_date,
                     auth_end_date = excluded.auth_end_date, status = excluded.status, remark = excluded.remark,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_opt_str(p, "subcontractorId"))
            .bind(payload_str(p, "subcontractorName", &remote.entity_id))
            .bind(payload_opt_str(p, "subcontractContent"))
            .bind(payload_opt_str(p, "subcontractId"))
            .bind(payload_opt_str(p, "legalPerson"))
            .bind(payload_opt_str(p, "authorizedPerson"))
            .bind(payload_opt_str(p, "authorizedPersonIdNo"))
            .bind(payload_opt_str(p, "projectName"))
            .bind(payload_opt_str(p, "idCardFront"))
            .bind(payload_opt_str(p, "idCardBack"))
            .bind(payload_opt_str(p, "signatureScreenshot"))
            .bind(payload_opt_str(p, "signedAuthFile"))
            .bind(payload_opt_ms(p, "authStartDate"))
            .bind(payload_opt_ms(p, "authEndDate"))
            .bind(payload_str(p, "status", "EDITING"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_str(p, "createdBy"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "labor_auth_ledgers", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "labor_auth_ledgers"))
    }
}

// 16. LaborReceivingDoc
pub struct LaborReceivingDocSyncAdapter;
impl SyncEntityAdapter for LaborReceivingDocSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::LaborReceivingDoc.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "laborReceivingDocs"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM labor_receiving_docs")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| DomainError::Internal(e.to_string()))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let id: String = r
                    .try_get("id")
                    .map_err(|e| DomainError::Internal(e.to_string()))?;
                let mut payload = serde_json::to_value(row_to_lrd(&r))
                    .map_err(|e| DomainError::Internal(e.to_string()))?;
                let det_rows = sqlx::query(
                    "SELECT * FROM labor_receiving_summaries WHERE doc_id = ? ORDER BY created_at ASC, id ASC",
                )
                .bind(&id)
                .fetch_all(&store.pool)
                .await
                .unwrap_or_default();
                let details: Vec<_> = det_rows.iter().map(row_to_lrs).collect();
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert(
                        "details".into(),
                        serde_json::to_value(&details).unwrap_or_else(|_| Value::Array(vec![])),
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
        Box::pin(query_local_state(store, "labor_receiving_docs", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            let doc_pid = payload_str(p, "projectId", "local-default-project");
            let doc_sub_id = payload_str(p, "subcontractorId", "");
            let doc_sub_name = payload_str(p, "subcontractorName", "");
            let doc_period = payload_str(p, "period", "");
            sqlx::query(
                r#"INSERT INTO labor_receiving_docs (
                    id, project_id, doc_no, subcontractor_id, subcontractor_name, period, contract_name,
                    status, remark, created_by, version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, doc_no = excluded.doc_no,
                     subcontractor_id = excluded.subcontractor_id, subcontractor_name = excluded.subcontractor_name,
                     period = excluded.period, contract_name = excluded.contract_name,
                     status = excluded.status, remark = excluded.remark,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(&doc_pid)
            .bind(payload_str(p, "docNo", &remote.entity_id))
            .bind(&doc_sub_id)
            .bind(&doc_sub_name)
            .bind(&doc_period)
            .bind(payload_opt_str(p, "contractName"))
            .bind(payload_str(p, "status", "DRAFT"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_str(p, "createdBy"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;

            if remote.deleted {
                let _ = sqlx::query("DELETE FROM labor_receiving_summaries WHERE doc_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await;
            } else if let Some(details) = p.get("details").and_then(|v| v.as_array()) {
                let _ = sqlx::query("DELETE FROM labor_receiving_summaries WHERE doc_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await;
                for d in details {
                    let did = payload_str(d, "id", &uuid::Uuid::new_v4().to_string());
                    let d_created = payload_opt_ms(d, "createdAt").unwrap_or(remote.updated_at);
                    let d_updated = payload_opt_ms(d, "updatedAt").unwrap_or(remote.updated_at);
                    let _ = sqlx::query(
                        r#"INSERT OR REPLACE INTO labor_receiving_summaries (
                            id, project_id, doc_id, subcontractor_id, subcontractor_name, period,
                            material_name, spec, unit, unit_price, price_overridden,
                            design_qty_cum, loss_rate, return_qty, stock_take_qty, remark,
                            created_by, version, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
                    )
                    .bind(did)
                    .bind(payload_opt_str(d, "projectId").unwrap_or_else(|| doc_pid.clone()))
                    .bind(&remote.entity_id)
                    .bind(payload_opt_str(d, "subcontractorId").unwrap_or_else(|| doc_sub_id.clone()))
                    .bind(payload_opt_str(d, "subcontractorName").unwrap_or_else(|| doc_sub_name.clone()))
                    .bind(payload_opt_str(d, "period").unwrap_or_else(|| doc_period.clone()))
                    .bind(payload_str(d, "materialName", ""))
                    .bind(payload_str(d, "spec", ""))
                    .bind(payload_str(d, "unit", ""))
                    .bind(payload_opt_f64(d, "unitPrice"))
                    .bind(if payload_bool(d, "priceOverridden") { 1_i64 } else { 0_i64 })
                    .bind(payload_opt_f64(d, "designQtyCum"))
                    .bind(payload_opt_f64(d, "lossRate"))
                    .bind(payload_opt_f64(d, "returnQty"))
                    .bind(payload_opt_f64(d, "stockTakeQty"))
                    .bind(payload_opt_str(d, "remark"))
                    .bind(payload_opt_str(d, "createdBy"))
                    .bind(payload_opt_i64(d, "version").unwrap_or(0))
                    .bind(d_created)
                    .bind(d_updated)
                    .execute(&store.pool)
                    .await;
                }
            }
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "labor_receiving_docs", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "labor_receiving_docs"))
    }
}

// 17. MonthlyProfitLoss
pub struct MonthlyProfitLossSyncAdapter;
impl SyncEntityAdapter for MonthlyProfitLossSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::MonthlyProfitLoss.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "monthlyProfitLosses"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM monthly_profit_losses")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| DomainError::Internal(e.to_string()))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let id: String = r
                    .try_get("id")
                    .map_err(|e| DomainError::Internal(e.to_string()))?;
                let mut payload = serde_json::to_value(row_to_mpl(&r))
                    .map_err(|e| DomainError::Internal(e.to_string()))?;
                let det_rows = sqlx::query(
                    "SELECT * FROM monthly_profit_loss_details WHERE profit_loss_id = ? ORDER BY sort_order ASC, id ASC",
                )
                .bind(&id)
                .fetch_all(&store.pool)
                .await
                .unwrap_or_default();
                let details: Vec<_> = det_rows.iter().map(row_to_mpl_detail).collect();
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert(
                        "details".into(),
                        serde_json::to_value(&details).unwrap_or_else(|_| Value::Array(vec![])),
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
        Box::pin(query_local_state(store, "monthly_profit_losses", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO monthly_profit_losses (
                    id, project_id, period, six_savings_amount, total_deduct_amount, remark, created_by,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id, period = excluded.period,
                     six_savings_amount = excluded.six_savings_amount, total_deduct_amount = excluded.total_deduct_amount,
                     remark = excluded.remark,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_str(p, "period", ""))
            .bind(payload_opt_f64(p, "sixSavingsAmount"))
            .bind(payload_opt_f64(p, "totalDeductAmount"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_str(p, "createdBy"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;

            if remote.deleted {
                let _ = sqlx::query("DELETE FROM monthly_profit_loss_details WHERE profit_loss_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await;
            } else if let Some(details) = p.get("details").and_then(|v| v.as_array()) {
                let _ = sqlx::query("DELETE FROM monthly_profit_loss_details WHERE profit_loss_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await;
                for (idx, d) in details.iter().enumerate() {
                    let did = payload_str(d, "id", &uuid::Uuid::new_v4().to_string());
                    let _ = sqlx::query(
                        r#"INSERT OR REPLACE INTO monthly_profit_loss_details (
                            id, profit_loss_id, sort_order, subcontractor_id, labor_team_name, owner,
                            material_name, spec, unit, unit_price, entry_qty, design_qty, loss_rate,
                            theory_use_qty, actual_use_qty, stock_qty, save_over_qty, save_over_amount,
                            save_rate, deduct_amount, remark, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
                    )
                    .bind(did)
                    .bind(&remote.entity_id)
                    .bind(payload_opt_i64(d, "sortOrder").unwrap_or(idx as i64))
                    .bind(payload_opt_str(d, "subcontractorId"))
                    .bind(payload_str(d, "laborTeamName", ""))
                    .bind(payload_opt_str(d, "owner"))
                    .bind(payload_str(d, "materialName", ""))
                    .bind(payload_opt_str(d, "spec"))
                    .bind(payload_opt_str(d, "unit"))
                    .bind(payload_opt_f64(d, "unitPrice"))
                    .bind(payload_opt_f64(d, "entryQty"))
                    .bind(payload_opt_f64(d, "designQty"))
                    .bind(payload_opt_f64(d, "lossRate"))
                    .bind(payload_opt_f64(d, "theoryUseQty"))
                    .bind(payload_opt_f64(d, "actualUseQty"))
                    .bind(payload_opt_f64(d, "stockQty"))
                    .bind(payload_opt_f64(d, "saveOverQty"))
                    .bind(payload_opt_f64(d, "saveOverAmount"))
                    .bind(payload_opt_f64(d, "saveRate"))
                    .bind(payload_opt_f64(d, "deductAmount"))
                    .bind(payload_opt_str(d, "remark"))
                    .bind(remote.updated_at)
                    .bind(remote.updated_at)
                    .execute(&store.pool)
                    .await;
                }
            }
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "monthly_profit_losses", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "monthly_profit_losses"))
    }
}

// 18. Notification
pub struct NotificationSyncAdapter;
impl SyncEntityAdapter for NotificationSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::Notification.as_str()
    }
    fn manifest_count_key(&self) -> &'static str {
        "notifications"
    }
    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move { simple_list_local!(self, store, "notifications", row_to_notification) })
    }
    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "notifications", id))
    }
    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted = if remote.deleted { 1_i64 } else { 0_i64 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            let is_read = if payload_bool(p, "isRead") { 1_i64 } else { 0_i64 };
            sqlx::query(
                r#"INSERT INTO notifications (
                    id, user_id, title, content, type, biz_type, biz_id, project_id, is_read,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     user_id = excluded.user_id, title = excluded.title, content = excluded.content,
                     type = excluded.type, biz_type = excluded.biz_type, biz_id = excluded.biz_id,
                     project_id = excluded.project_id, is_read = excluded.is_read,
                     version = excluded.version, synced = 1, deleted = excluded.deleted, updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_opt_str(p, "userId"))
            .bind(payload_str(p, "title", ""))
            .bind(payload_opt_str(p, "content"))
            .bind(payload_str(p, "type", "SYSTEM"))
            .bind(payload_opt_str(p, "bizType"))
            .bind(payload_opt_str(p, "bizId"))
            .bind(payload_opt_str(p, "projectId"))
            .bind(is_read)
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;
            Ok(())
        })
    }
    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "notifications", id, new_version))
    }
    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "notifications"))
    }
}
