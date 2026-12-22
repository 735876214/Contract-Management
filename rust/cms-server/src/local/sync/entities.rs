//! 既有核心业务实体（项目 / 供应商 / 合同）及 Batch 4 全量实体的 SQLite S3 同步适配器。

pub mod batch1;
pub use batch1::*;
pub mod batch2;
pub use batch2::*;
pub mod batch3;
pub use batch3::*;
pub mod batch4;
pub use batch4::*;
pub mod batch5;
pub use batch5::*;

use crate::local::store::{parse_date_ms, row_to_project, row_to_supplier, LocalStore};
use crate::local::sync::adapter::{BoxFuture, SyncEntityAdapter};
use cms_domain::entities::SyncEntityKind;
use cms_domain::{DomainError, DomainResult};
use cms_sync_core::{LocalSyncRecord, LocalSyncState, RemoteEntity};
use serde_json::Value;
use sqlx::Row;

pub(crate) fn payload_str(payload: &Value, key: &str, default: &str) -> String {
    payload
        .get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| default.to_string())
}

pub(crate) fn payload_opt_str(payload: &Value, key: &str) -> Option<String> {
    payload.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}

pub(crate) fn payload_opt_f64(payload: &Value, key: &str) -> Option<f64> {
    payload.get(key).and_then(|v| v.as_f64())
}

pub(crate) fn payload_opt_i64(payload: &Value, key: &str) -> Option<i64> {
    let v = payload.get(key)?;
    if let Some(n) = v.as_i64() {
        return Some(n);
    }
    v.as_str().and_then(|s| s.trim().parse::<i64>().ok())
}

pub(crate) fn payload_opt_bool(payload: &Value, key: &str) -> Option<bool> {
    payload.get(key).and_then(|v| v.as_bool())
}

pub(crate) fn payload_bool(payload: &Value, key: &str) -> bool {
    let Some(v) = payload.get(key) else {
        return false;
    };
    if let Some(b) = v.as_bool() {
        return b;
    }
    if let Some(n) = v.as_i64() {
        return n != 0;
    }
    false
}

pub(crate) fn payload_opt_ms(payload: &Value, key: &str) -> Option<i64> {
    parse_date_ms(payload.get(key)).ok().flatten()
}

pub(crate) fn decode_supplier_status_payload(payload: &Value) -> i64 {
    let Some(v) = payload.get("status") else {
        return 1;
    };
    if let Some(n) = v.as_i64() {
        return if n == 0 { 0 } else { 1 };
    }
    if let Some(s) = v.as_str() {
        let up = s.trim().to_ascii_uppercase();
        if up == "DISABLED" || up == "0" || up == "FALSE" || s.trim() == "停用" {
            return 0;
        }
        return 1;
    }
    1
}

pub(crate) async fn query_local_state(
    store: &LocalStore,
    table: &'static str,
    id: &str,
) -> DomainResult<Option<LocalSyncState>> {
    let sql = format!("SELECT version, updated_at, synced FROM {} WHERE id = ?", table);
    let row = sqlx::query(&sql)
        .bind(id)
        .fetch_optional(&store.pool)
        .await
        .map_err(|e| DomainError::Internal(e.to_string()))?;
    Ok(row.map(|r| LocalSyncState {
        version: r.try_get("version").unwrap_or(0),
        updated_at: r.try_get("updated_at").unwrap_or(0),
        synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
    }))
}

pub(crate) async fn exec_mark_synced(
    store: &LocalStore,
    table: &'static str,
    id: &str,
    new_version: i64,
) -> DomainResult<()> {
    let sql = format!("UPDATE {} SET version = ?, synced = 1 WHERE id = ?", table);
    sqlx::query(&sql)
        .bind(new_version)
        .bind(id)
        .execute(&store.pool)
        .await
        .map_err(|e| DomainError::Internal(e.to_string()))?;
    Ok(())
}

pub(crate) async fn query_count_active(store: &LocalStore, table: &'static str) -> DomainResult<i64> {
    let sql = format!("SELECT COUNT(*) FROM {} WHERE deleted = 0", table);
    sqlx::query_scalar::<_, i64>(&sql)
        .fetch_one(&store.pool)
        .await
        .map_err(|e| DomainError::Internal(e.to_string()))
}

pub struct ProjectSyncAdapter;

impl SyncEntityAdapter for ProjectSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::Project.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "projects"
    }

    fn list_local<'a>(
        &'a self,
        store: &'a LocalStore,
    ) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM projects")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| DomainError::Internal(e.to_string()))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let mut proj = row_to_project(&r)?;
                let members = store.list_project_members_raw(&proj.id, false).await.unwrap_or_default();
                proj.members = members;
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: proj.id.clone(),
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(&proj)
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(
        &'a self,
        store: &'a LocalStore,
        id: &'a str,
    ) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "projects", id))
    }

    fn apply_remote<'a>(
        &'a self,
        store: &'a LocalStore,
        remote: &'a RemoteEntity,
    ) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO projects (
                    id, code, name, name_abbr, code_abbr, branch_company, branch_company_abbr,
                    undertaker, package_leader, project_manager, self_contract_amount,
                    industry_type, province_city, site_location, project_address, material_origin,
                    status, description, settlement_start_date, start_date, end_date, manager_id,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     code = excluded.code,
                     name = excluded.name,
                     name_abbr = excluded.name_abbr,
                     code_abbr = excluded.code_abbr,
                     branch_company = excluded.branch_company,
                     branch_company_abbr = excluded.branch_company_abbr,
                     undertaker = excluded.undertaker,
                     package_leader = excluded.package_leader,
                     project_manager = excluded.project_manager,
                     self_contract_amount = excluded.self_contract_amount,
                     industry_type = excluded.industry_type,
                     province_city = excluded.province_city,
                     site_location = excluded.site_location,
                     project_address = excluded.project_address,
                     material_origin = excluded.material_origin,
                     status = excluded.status,
                     description = excluded.description,
                     settlement_start_date = excluded.settlement_start_date,
                     start_date = excluded.start_date,
                     end_date = excluded.end_date,
                     manager_id = excluded.manager_id,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "code", &remote.entity_id))
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "nameAbbr"))
            .bind(payload_opt_str(p, "codeAbbr"))
            .bind(payload_opt_str(p, "branchCompany"))
            .bind(payload_opt_str(p, "branchCompanyAbbr"))
            .bind(payload_opt_str(p, "undertaker"))
            .bind(payload_opt_str(p, "packageLeader"))
            .bind(payload_opt_str(p, "projectManager"))
            .bind(payload_opt_f64(p, "selfContractAmount"))
            .bind(payload_opt_str(p, "industryType"))
            .bind(payload_opt_str(p, "provinceCity"))
            .bind(payload_opt_str(p, "siteLocation"))
            .bind(payload_opt_str(p, "projectAddress"))
            .bind(payload_opt_str(p, "materialOrigin"))
            .bind(payload_opt_str(p, "status"))
            .bind(payload_opt_str(p, "description"))
            .bind(payload_opt_ms(p, "settlementStartDate"))
            .bind(payload_opt_ms(p, "startDate"))
            .bind(payload_opt_ms(p, "endDate"))
            .bind(payload_opt_str(p, "managerId"))
            .bind(remote.version)
            .bind(deleted)
            .bind(created_at)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))?;

            if remote.deleted {
                let _ = sqlx::query("DELETE FROM project_members WHERE project_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&store.pool)
                    .await;
            } else if let Some(members) = p.get("members").and_then(|v| v.as_array()) {
                let mut keep_uids = Vec::new();
                for m in members {
                    if let Some(uid) = m.get("userId").and_then(|v| v.as_str()).map(|s| s.trim()).filter(|s| !s.is_empty()) {
                        keep_uids.push(uid.to_string());
                    }
                }
                let existing_uids: Vec<String> = sqlx::query_scalar(
                    "SELECT user_id FROM project_members WHERE project_id = ?",
                )
                .bind(&remote.entity_id)
                .fetch_all(&store.pool)
                .await
                .unwrap_or_default();
                for euid in existing_uids {
                    if !keep_uids.iter().any(|k| k == &euid) {
                        let _ = sqlx::query(
                            "DELETE FROM project_members WHERE project_id = ? AND user_id = ?",
                        )
                        .bind(&remote.entity_id)
                        .bind(&euid)
                        .execute(&store.pool)
                        .await;
                    }
                }
                for m in members {
                    if let Some(uid) = m.get("userId").and_then(|v| v.as_str()).map(|s| s.trim()).filter(|s| !s.is_empty()) {
                        let role = m.get("roleCode").and_then(|v| v.as_str()).unwrap_or("MEMBER");
                        let mid = m
                            .get("id")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                        let m_created = payload_opt_ms(m, "createdAt").unwrap_or(remote.updated_at);
                        let _ = sqlx::query(
                            "INSERT INTO project_members (id, project_id, user_id, role_code, created_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT(project_id, user_id) DO UPDATE SET role_code = excluded.role_code",
                        )
                        .bind(mid)
                        .bind(&remote.entity_id)
                        .bind(uid)
                        .bind(role)
                        .bind(m_created)
                        .execute(&store.pool)
                        .await;
                    }
                }
            }
            Ok(())
        })
    }

    fn mark_synced<'a>(
        &'a self,
        store: &'a LocalStore,
        id: &'a str,
        new_version: i64,
    ) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "projects", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "projects"))
    }
}

pub struct SupplierSyncAdapter;

impl SyncEntityAdapter for SupplierSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::Supplier.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "suppliers"
    }

    fn list_local<'a>(
        &'a self,
        store: &'a LocalStore,
    ) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query("SELECT * FROM suppliers")
                .fetch_all(&store.pool)
                .await
                .map_err(|e| DomainError::Internal(e.to_string()))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: r
                        .try_get::<String, _>("id")
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(row_to_supplier(&r)?)
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(
        &'a self,
        store: &'a LocalStore,
        id: &'a str,
    ) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "suppliers", id))
    }

    fn apply_remote<'a>(
        &'a self,
        store: &'a LocalStore,
        remote: &'a RemoteEntity,
    ) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            let status_int = decode_supplier_status_payload(p);
            let created_at = payload_opt_ms(p, "createdAt").unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO suppliers (
                    id, name, legal_person, legal_phone, contact_name, contact_phone,
                    contract_auth_person, contract_auth_phone, contract_auth_id_no,
                    contact_email, bank_name, bank_account, address, remark, project_id, status,
                    version, synced, deleted, created_at, updated_at
                   ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     name = excluded.name,
                     legal_person = excluded.legal_person,
                     legal_phone = excluded.legal_phone,
                     contact_name = excluded.contact_name,
                     contact_phone = excluded.contact_phone,
                     contract_auth_person = excluded.contract_auth_person,
                     contract_auth_phone = excluded.contract_auth_phone,
                     contract_auth_id_no = excluded.contract_auth_id_no,
                     contact_email = excluded.contact_email,
                     bank_name = excluded.bank_name,
                     bank_account = excluded.bank_account,
                     address = excluded.address,
                     remark = excluded.remark,
                     project_id = excluded.project_id,
                     status = excluded.status,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "legalPerson"))
            .bind(payload_opt_str(p, "legalPhone"))
            .bind(payload_opt_str(p, "contactName"))
            .bind(payload_opt_str(p, "contactPhone"))
            .bind(payload_opt_str(p, "contractAuthPerson"))
            .bind(payload_opt_str(p, "contractAuthPhone"))
            .bind(payload_opt_str(p, "contractAuthIdNo"))
            .bind(payload_opt_str(p, "contactEmail"))
            .bind(payload_opt_str(p, "bankName"))
            .bind(payload_opt_str(p, "bankAccount"))
            .bind(payload_opt_str(p, "address"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_str(p, "projectId"))
            .bind(status_int)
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

    fn mark_synced<'a>(
        &'a self,
        store: &'a LocalStore,
        id: &'a str,
        new_version: i64,
    ) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "suppliers", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "suppliers"))
    }
}
