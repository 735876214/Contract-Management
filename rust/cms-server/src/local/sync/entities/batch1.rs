//! Batch 1 实体（字典 / 物资 / 分包商 / 其他项目 / 用户 / 角色 / 系统参数）的 SQLite S3 同步适配器。

use super::{exec_mark_synced, payload_opt_f64, payload_opt_str, payload_str, query_count_active, query_local_state};
use crate::local::store::{
    row_to_contract_material, row_to_dict_item, row_to_dict_type, row_to_material_base,
    row_to_other_project, row_to_role, row_to_subcontractor, row_to_sys_param, LocalStore,
};
use crate::local::sync::adapter::{BoxFuture, SyncEntityAdapter};
use cms_domain::entities::SyncEntityKind;
use cms_domain::{DomainError, DomainResult};
use cms_sync_core::{LocalSyncRecord, LocalSyncState, RemoteEntity};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

fn payload_i64(p: &Value, key: &str, default: i64) -> i64 {
    p.get(key).and_then(|v| v.as_i64()).unwrap_or(default)
}

fn payload_bool_i64(p: &Value, key: &str, default: i64) -> i64 {
    match p.get(key) {
        Some(Value::Bool(b)) => {
            if *b { 1 } else { 0 }
        }
        Some(Value::Number(n)) => n.as_i64().map(|x| if x != 0 { 1 } else { 0 }).unwrap_or(default),
        _ => default,
    }
}

fn is_secret_sys_param(key: &str) -> bool {
    matches!(key.trim(), "ai.apiKey" | "s3_secret")
}

// ==================== DictType ====================

pub struct DictTypeSyncAdapter;

impl SyncEntityAdapter for DictTypeSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::DictType.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "dictTypes"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, code, name, remark, sort, status, is_system, scope, version, synced, deleted, created_at, updated_at FROM dict_types",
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
                    payload: serde_json::to_value(row_to_dict_type(&r)?)
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "dict_types", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO dict_types (id, code, name, remark, sort, status, is_system, scope, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     code = excluded.code,
                     name = excluded.name,
                     remark = excluded.remark,
                     sort = excluded.sort,
                     status = excluded.status,
                     is_system = excluded.is_system,
                     scope = excluded.scope,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "code", &remote.entity_id))
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_i64(p, "sort", 0))
            .bind(payload_i64(p, "status", 1))
            .bind(payload_bool_i64(p, "isSystem", 0))
            .bind(payload_str(p, "scope", "GLOBAL"))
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
        Box::pin(exec_mark_synced(store, "dict_types", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "dict_types"))
    }
}

// ==================== DictItem ====================

pub struct DictItemSyncAdapter;

impl SyncEntityAdapter for DictItemSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::DictItem.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "dictItems"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, type_code, item_code, item_name, sort_order, status, color, remark, ext_field1, version, synced, deleted, created_at, updated_at FROM dict_items",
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
                    payload: serde_json::to_value(row_to_dict_item(&r)?)
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "dict_items", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO dict_items (id, type_code, item_code, item_name, sort_order, status, color, remark, ext_field1, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     type_code = excluded.type_code,
                     item_code = excluded.item_code,
                     item_name = excluded.item_name,
                     sort_order = excluded.sort_order,
                     status = excluded.status,
                     color = excluded.color,
                     remark = excluded.remark,
                     ext_field1 = excluded.ext_field1,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "typeCode", ""))
            .bind(payload_str(p, "itemCode", &remote.entity_id))
            .bind(payload_str(p, "itemName", &remote.entity_id))
            .bind(payload_i64(p, "sortOrder", 0))
            .bind(payload_i64(p, "status", 1))
            .bind(payload_opt_str(p, "color"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_str(p, "extField1"))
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
        Box::pin(exec_mark_synced(store, "dict_items", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "dict_items"))
    }
}

// ==================== MaterialBase ====================

pub struct MaterialBaseSyncAdapter;

impl SyncEntityAdapter for MaterialBaseSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::MaterialBase.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "materialBases"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, name, spec, category_level1, category_level2, mdm_code, dsc_code, unit, is_asset, is_safety_material, status, remark, version, synced, deleted, created_at, updated_at FROM material_bases",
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
                    payload: serde_json::to_value(row_to_material_base(&r)?)
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "material_bases", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO material_bases (id, name, spec, category_level1, category_level2, mdm_code, dsc_code, unit, is_asset, is_safety_material, status, remark, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     name = excluded.name,
                     spec = excluded.spec,
                     category_level1 = excluded.category_level1,
                     category_level2 = excluded.category_level2,
                     mdm_code = excluded.mdm_code,
                     dsc_code = excluded.dsc_code,
                     unit = excluded.unit,
                     is_asset = excluded.is_asset,
                     is_safety_material = excluded.is_safety_material,
                     status = excluded.status,
                     remark = excluded.remark,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_str(p, "spec", ""))
            .bind(payload_opt_str(p, "categoryLevel1"))
            .bind(payload_opt_str(p, "categoryLevel2"))
            .bind(payload_opt_str(p, "mdmCode"))
            .bind(payload_opt_str(p, "dscCode"))
            .bind(payload_opt_str(p, "unit"))
            .bind(payload_bool_i64(p, "isAsset", 0))
            .bind(payload_bool_i64(p, "isSafetyMaterial", 0))
            .bind(payload_i64(p, "status", 1))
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
        Box::pin(exec_mark_synced(store, "material_bases", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "material_bases"))
    }
}

// ==================== ContractMaterial ====================

pub struct ContractMaterialSyncAdapter;

impl SyncEntityAdapter for ContractMaterialSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::ContractMaterial.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "contractMaterials"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, contract_id, material_base_id, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, income_price, income_total, std_price, std_total, sort_order, version, synced, deleted, created_at, updated_at FROM contract_materials",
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
                    payload: serde_json::to_value(row_to_contract_material(&r, None)?)
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "contract_materials", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO contract_materials (id, contract_id, material_base_id, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, income_price, income_total, std_price, std_total, sort_order, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     contract_id = excluded.contract_id,
                     material_base_id = excluded.material_base_id,
                     unit = excluded.unit,
                     qty = excluded.qty,
                     price_before_tax = excluded.price_before_tax,
                     tax_rate_pct = excluded.tax_rate_pct,
                     price_with_tax = excluded.price_with_tax,
                     total_with_tax = excluded.total_with_tax,
                     remark = excluded.remark,
                     income_price = excluded.income_price,
                     income_total = excluded.income_total,
                     std_price = excluded.std_price,
                     std_total = excluded.std_total,
                     sort_order = excluded.sort_order,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "contractId", ""))
            .bind(payload_str(p, "materialBaseId", ""))
            .bind(payload_str(p, "unit", ""))
            .bind(payload_opt_f64(p, "qty"))
            .bind(payload_opt_f64(p, "priceBeforeTax"))
            .bind(payload_opt_f64(p, "taxRatePct"))
            .bind(payload_opt_f64(p, "priceWithTax"))
            .bind(payload_opt_f64(p, "totalWithTax"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_opt_f64(p, "incomePrice"))
            .bind(payload_opt_f64(p, "incomeTotal"))
            .bind(payload_opt_f64(p, "stdPrice"))
            .bind(payload_opt_f64(p, "stdTotal"))
            .bind(payload_i64(p, "sortOrder", 0))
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
        Box::pin(exec_mark_synced(store, "contract_materials", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "contract_materials"))
    }
}

// ==================== Subcontractor ====================

pub struct SubcontractorSyncAdapter;

impl SyncEntityAdapter for SubcontractorSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::Subcontractor.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "subcontractors"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, project_id, name, credit_code, legal_person, contact_name, contact_phone, remark, status, version, synced, deleted, created_at, updated_at FROM subcontractors",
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
                    payload: serde_json::to_value(row_to_subcontractor(&r)?)
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "subcontractors", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO subcontractors (id, project_id, name, credit_code, legal_person, contact_name, contact_phone, remark, status, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id,
                     name = excluded.name,
                     credit_code = excluded.credit_code,
                     legal_person = excluded.legal_person,
                     contact_name = excluded.contact_name,
                     contact_phone = excluded.contact_phone,
                     remark = excluded.remark,
                     status = excluded.status,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_opt_str(p, "projectId"))
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "creditCode"))
            .bind(payload_opt_str(p, "legalPerson"))
            .bind(payload_opt_str(p, "contactName"))
            .bind(payload_opt_str(p, "contactPhone"))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_i64(p, "status", 1))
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
        Box::pin(exec_mark_synced(store, "subcontractors", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "subcontractors"))
    }
}

// ==================== OtherProject ====================

pub struct OtherProjectSyncAdapter;

impl SyncEntityAdapter for OtherProjectSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::OtherProject.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "otherProjects"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, project_id, code, name, remark, status, version, synced, deleted, created_at, updated_at FROM other_projects",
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
                    payload: serde_json::to_value(row_to_other_project(&r)?)
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "other_projects", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO other_projects (id, project_id, code, name, remark, status, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     project_id = excluded.project_id,
                     code = excluded.code,
                     name = excluded.name,
                     remark = excluded.remark,
                     status = excluded.status,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_opt_str(p, "projectId"))
            .bind(payload_opt_str(p, "code"))
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_i64(p, "status", 1))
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
        Box::pin(exec_mark_synced(store, "other_projects", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "other_projects"))
    }
}

// ==================== User ====================

pub struct UserSyncAdapter;

impl SyncEntityAdapter for UserSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::User.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "users"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, username, real_name, phone, email, is_super_admin, status, token_version, last_login_at, version, synced, deleted, created_at, updated_at FROM users",
            )
            .fetch_all(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let uid: String = r.try_get("id").map_err(|e| e.to_string())?;
                let role_ids: Vec<String> = sqlx::query_scalar(
                    "SELECT role_id FROM user_roles WHERE user_id = ?",
                )
                .bind(&uid)
                .fetch_all(&store.pool)
                .await
                .unwrap_or_default();
                let payload = json!({
                    "id": uid,
                    "username": r.try_get::<String, _>("username").unwrap_or_default(),
                    "realName": r.try_get::<String, _>("real_name").unwrap_or_default(),
                    "phone": r.try_get::<Option<String>, _>("phone").ok().flatten(),
                    "email": r.try_get::<Option<String>, _>("email").ok().flatten(),
                    "isSuperAdmin": r.try_get::<i64, _>("is_super_admin").unwrap_or(0) != 0,
                    "status": r.try_get::<i64, _>("status").unwrap_or(1),
                    "tokenVersion": r.try_get::<i64, _>("token_version").unwrap_or(0),
                    "lastLoginAt": r.try_get::<Option<i64>, _>("last_login_at").ok().flatten(),
                    "roleIds": role_ids,
                });
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: uid,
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
        Box::pin(query_local_state(store, "users", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            let mut tx = store.pool.begin().await.map_err(|e| e.to_string())?;
            let pw_hash = payload_opt_str(p, "passwordHash").unwrap_or_else(|| "!".to_string());
            sqlx::query(
                r#"INSERT INTO users (id, username, password_hash, real_name, phone, email, is_super_admin, status, token_version, last_login_at, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     username = excluded.username,
                     real_name = excluded.real_name,
                     phone = excluded.phone,
                     email = excluded.email,
                     is_super_admin = excluded.is_super_admin,
                     status = excluded.status,
                     token_version = excluded.token_version,
                     last_login_at = excluded.last_login_at,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "username", &remote.entity_id))
            .bind(&pw_hash)
            .bind(payload_str(p, "realName", &remote.entity_id))
            .bind(payload_opt_str(p, "phone"))
            .bind(payload_opt_str(p, "email"))
            .bind(payload_bool_i64(p, "isSuperAdmin", 0))
            .bind(payload_i64(p, "status", 1))
            .bind(payload_i64(p, "tokenVersion", 0))
            .bind(p.get("lastLoginAt").and_then(|v| v.as_i64()))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;

            if let Some(arr) = p.get("roleIds").and_then(|v| v.as_array()) {
                sqlx::query("DELETE FROM user_roles WHERE user_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                for r in arr {
                    if let Some(rid) = r.as_str() {
                        sqlx::query("INSERT OR IGNORE INTO user_roles (id, user_id, role_id) VALUES (?, ?, ?)")
                            .bind(Uuid::new_v4().simple().to_string())
                            .bind(&remote.entity_id)
                            .bind(rid)
                            .execute(&mut *tx)
                            .await
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
            tx.commit().await.map_err(|e| e.to_string())?;
            Ok(())
        })
    }

    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "users", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(async move {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users WHERE COALESCE(deleted, 0) = 0")
                .fetch_one(&store.pool)
                .await
                .map_err(|e| DomainError::Internal(e.to_string()))
        })
    }
}

// ==================== Role ====================

pub struct RoleSyncAdapter;

impl SyncEntityAdapter for RoleSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::Role.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "roles"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, code, name, remark, status, version, synced, deleted, created_at, updated_at FROM roles",
            )
            .fetch_all(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let role = row_to_role(&r, None)?;
                let perm_ids: Vec<String> = sqlx::query_scalar(
                    "SELECT permission_id FROM role_permissions WHERE role_id = ?",
                )
                .bind(&role.id)
                .fetch_all(&store.pool)
                .await
                .unwrap_or_default();
                let mut payload = serde_json::to_value(&role)
                    .map_err(|e| DomainError::Internal(e.to_string()))?;
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("permissionIds".into(), json!(perm_ids));
                }
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: role.id,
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
        Box::pin(query_local_state(store, "roles", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            let mut tx = store.pool.begin().await.map_err(|e| e.to_string())?;
            sqlx::query(
                r#"INSERT INTO roles (id, code, name, remark, status, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     code = excluded.code,
                     name = excluded.name,
                     remark = excluded.remark,
                     status = excluded.status,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(payload_str(p, "code", &remote.entity_id))
            .bind(payload_str(p, "name", &remote.entity_id))
            .bind(payload_opt_str(p, "remark"))
            .bind(payload_i64(p, "status", 1))
            .bind(remote.version)
            .bind(deleted)
            .bind(remote.updated_at)
            .bind(remote.updated_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;

            if let Some(arr) = p.get("permissionIds").and_then(|v| v.as_array()) {
                sqlx::query("DELETE FROM role_permissions WHERE role_id = ?")
                    .bind(&remote.entity_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                for perm in arr {
                    if let Some(pid) = perm.as_str() {
                        sqlx::query("INSERT OR IGNORE INTO role_permissions (id, role_id, permission_id) VALUES (?, ?, ?)")
                            .bind(Uuid::new_v4().simple().to_string())
                            .bind(&remote.entity_id)
                            .bind(pid)
                            .execute(&mut *tx)
                            .await
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
            tx.commit().await.map_err(|e| e.to_string())?;
            Ok(())
        })
    }

    fn mark_synced<'a>(&'a self, store: &'a LocalStore, id: &'a str, new_version: i64) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(exec_mark_synced(store, "roles", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(query_count_active(store, "roles"))
    }
}

// ==================== SysParam ====================

pub struct SysParamSyncAdapter;

impl SyncEntityAdapter for SysParamSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::SysParam.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "sysParams"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "SELECT id, key, value, remark, version, synced, deleted, created_at, updated_at FROM sys_params",
            )
            .fetch_all(&store.pool)
            .await
            .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let param = row_to_sys_param(&r)?;
                if is_secret_sys_param(&param.key) {
                    continue;
                }
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id: param.id.clone(),
                    version: r.try_get("version").unwrap_or(0),
                    updated_at: r.try_get("updated_at").unwrap_or(0),
                    synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
                    deleted: r.try_get::<i64, _>("deleted").unwrap_or(0) != 0,
                    payload: serde_json::to_value(&param)
                        .map_err(|e| DomainError::Internal(e.to_string()))?,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(&'a self, store: &'a LocalStore, id: &'a str) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(query_local_state(store, "sys_params", id))
    }

    fn apply_remote<'a>(&'a self, store: &'a LocalStore, remote: &'a RemoteEntity) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let key = payload_str(p, "key", &remote.entity_id);
            if is_secret_sys_param(&key) {
                return Ok(());
            }
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            sqlx::query(
                r#"INSERT INTO sys_params (id, key, value, remark, version, synced, deleted, created_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, 1, ?, ?, ?)
                   ON CONFLICT(id) DO UPDATE SET
                     key = excluded.key,
                     value = excluded.value,
                     remark = excluded.remark,
                     version = excluded.version,
                     synced = 1,
                     deleted = excluded.deleted,
                     updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(&key)
            .bind(payload_opt_str(p, "value"))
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
        Box::pin(exec_mark_synced(store, "sys_params", id, new_version))
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM sys_params WHERE deleted = 0 AND key NOT IN ('ai.apiKey', 's3_secret')",
            )
            .fetch_one(&store.pool)
            .await
            .map_err(|e| DomainError::Internal(e.to_string()))
        })
    }
}
