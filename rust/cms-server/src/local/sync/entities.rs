//! 既有核心业务实体（项目 / 供应商 / 合同）的 SQLite S3 同步适配器。

pub mod batch1;
pub use batch1::*;

use crate::local::store::{row_to_contract, row_to_project, row_to_supplier, LocalStore};

pub mod batch5;
pub use batch5::*;
use crate::local::sync::adapter::{BoxFuture, SyncEntityAdapter};
use cms_domain::entities::SyncEntityKind;
use cms_domain::{DomainError, DomainResult};
use cms_sync_core::{LocalSyncRecord, LocalSyncState, RemoteEntity};
use serde_json::Value;
use sqlx::Row;

pub mod batch3;
pub use batch3::*;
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
    payload.get(key).and_then(|v| v.as_i64())
}

pub(crate) fn payload_opt_bool(payload: &Value, key: &str) -> Option<bool> {
    payload.get(key).and_then(|v| v.as_bool())
}
pub(crate) async fn query_local_state(store: &LocalStore, table: &'static str, id: &str) -> DomainResult<Option<LocalSyncState>> {
    let sql = format!("SELECT version, updated_at, synced FROM {} WHERE id = ?", table);
    let row = sqlx::query(&sql)
        .bind(id)
        .fetch_optional(&store.pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(row.map(|r| LocalSyncState {
        version: r.try_get("version").unwrap_or(0),
        updated_at: r.try_get("updated_at").unwrap_or(0),
        synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
    }))
}

pub(crate) async fn exec_mark_synced(store: &LocalStore, table: &'static str, id: &str, new_version: i64) -> DomainResult<()> {
    let sql = format!("UPDATE {} SET version = ?, synced = 1 WHERE id = ?", table);
    sqlx::query(&sql)
        .bind(new_version)
        .bind(id)
        .execute(&store.pool)
        .await
        .map_err(|e| e.to_string())?;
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

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, code, name, name_abbr, status, description, self_contract_amount, version, synced, deleted, created_at, updated_at FROM projects",
            )
            .fetch_all(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: r.try_get::<String, _>("id").map_err(|e| e.to_string())?,
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(row_to_project(&r)?)
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "projects", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO projects (id, code, name, name_abbr, status, description, self_contract_amount, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     code = excluded.code,
                     name = excluded.name,
                     name_abbr = excluded.name_abbr,
                     status = excluded.status,
                     description = excluded.description,
                     self_contract_amount = excluded.self_contract_amount,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "code", &remote.entity_id))
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "nameAbbr"))
            .bind(payload_opt_str(p, "status"))
            .bind(payload_opt_str(p, "description"))
            .bind(payload_opt_f64(p, "selfContractAmount"))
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

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, name, legal_person, contact_name, contact_phone, status, version, synced, deleted, created_at, updated_at FROM suppliers",
            )
            .fetch_all(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: r.try_get::<String, _>("id").map_err(|e| e.to_string())?,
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

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "suppliers", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO suppliers (id, name, legal_person, contact_name, contact_phone, status, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     name = excluded.name,
                     legal_person = excluded.legal_person,
                     contact_name = excluded.contact_name,
                     contact_phone = excluded.contact_phone,
                     status = excluded.status,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "legalPerson"))
            .bind(payload_opt_str(p, "contactName"))
            .bind(payload_opt_str(p, "contactPhone"))
            .bind(payload_opt_str(p, "status"))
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
        Box::pin(exec_mark_synced(store, "suppliers", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "suppliers"))
    }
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
            let rows = sqlx::query(
                "SELECT id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, remark, version, synced, deleted, created_at, updated_at FROM contracts",
            )
            .fetch_all(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: r.try_get::<String, _>("id").map_err(|e| e.to_string())?,
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(row_to_contract(&r)?)
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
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
            sqlx::query(
                r#"INSERT INTO contracts (id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, remark, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id,
                     contract_code = excluded.contract_code,
                     name = excluded.name,
                     supplier_id = excluded.supplier_id,
                     contract_amount = excluded.contract_amount,
                     status = excluded.status,
                     sign_date = excluded.sign_date,
                     remark = excluded.remark,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "projectId", "local-default-project"))
            .bind(payload_opt_str(p, "contractCode"))
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "supplierId"))
            .bind(payload_opt_f64(p, "contractAmount"))
            .bind(payload_opt_str(p, "status"))
            .bind(payload_opt_str(p, "signDate"))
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
        Box::pin(exec_mark_synced(store, "contracts", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "contracts"))
    }
}
