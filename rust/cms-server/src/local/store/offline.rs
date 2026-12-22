use cms_calc::{calc_mul_decimal, calc_round2};
use cms_domain::entities::{ConflictChain, ConflictEntry, EditClaim};
use cms_domain::ports::OfflineRepo;
use cms_domain::{DomainError, DomainResult};
use cms_offline::{
    off_claim_alive, off_claim_renew_expires_at, off_claim_state, off_clock_monotonic,
    off_clock_suspicious, off_judge, off_judge_create, off_next_round,
    off_pick_default, CLAIM_FREE, CLAIM_HELD, CLAIM_OWNED, JUDGE_OK, PICK_MANUAL,
};
use serde_json::{json, Value};
use sqlx::{Row, SqliteConnection};
use std::collections::HashMap;
use uuid::Uuid;

use super::{db_err, fmt_ms, fmt_opt_ms, now_ms, num_from_val, parse_date_ms, LocalStore};

const ALLOWED_OFFLINE_ENTITIES: &[&str] = &[
    "project",
    "supplier",
    "contract",
    "dailyReport",
    "receiptOrder",
    "settlement",
    "finalSettlement",
    "invoice",
    "paymentRecord",
    "paymentProcedure",
    "repaymentAgreement",
    "assetLedger",
    "laborAuthLedger",
    "laborReceivingDoc",
    "monthlyProfitLoss",
    "procurementTask",
];

fn is_offline_entity(entity_type: &str) -> bool {
    let lower = entity_type.trim().to_ascii_lowercase();
    ALLOWED_OFFLINE_ENTITIES.iter().any(|e| {
        let el = e.to_ascii_lowercase();
        el == lower || format!("{}s", el) == lower
    })
}

fn opt_str(v: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(val) = v.get(*k) {
            if val.is_null() {
                return None;
            }
            if let Some(s) = val.as_str() {
                let t = s.trim();
                return if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                };
            }
        }
    }
    None
}

fn row_to_conflict_entry(r: &sqlx::sqlite::SqliteRow) -> ConflictEntry {
    let mine = r
        .try_get::<String, _>("mine")
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let theirs = r
        .try_get::<Option<String>, _>("theirs")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok());
    ConflictEntry {
        id: r.try_get("id").unwrap_or_default(),
        chain_id: r.try_get("chain_id").unwrap_or_default(),
        round: r.try_get("round").unwrap_or(1),
        intent_id: r.try_get("intent_id").ok().flatten(),
        mine,
        mine_user_id: r.try_get("mine_user_id").ok().flatten(),
        mine_username: r.try_get("mine_username").ok().flatten(),
        mine_client_at: fmt_ms(r.try_get("mine_client_at").unwrap_or(0)),
        theirs,
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        clock_suspicious: r
            .try_get::<Option<i64>, _>("clock_suspicious")
            .ok()
            .flatten()
            .map(|v| v != 0),
        clock_offset_ms: r.try_get::<Option<i64>, _>("clock_offset_ms").ok().flatten(),
        clock_skew_known: r
            .try_get::<Option<i64>, _>("clock_skew_known")
            .ok()
            .flatten()
            .map(|v| v != 0),
    }
}

fn row_to_conflict_chain(
    r: &sqlx::sqlite::SqliteRow,
    entries: Vec<ConflictEntry>,
) -> ConflictChain {
    let server_snapshot = r
        .try_get::<String, _>("server_snapshot")
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    ConflictChain {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        entity_type: r.try_get("entity_type").unwrap_or_default(),
        entity_id: r.try_get("entity_id").unwrap_or_default(),
        status: r.try_get("status").unwrap_or_else(|_| "OPEN".into()),
        conflict_type: r
            .try_get("conflict_type")
            .unwrap_or_else(|_| "VERSION_MISMATCH".into()),
        current_round: r.try_get("current_round").unwrap_or(1),
        server_snapshot,
        server_version: r.try_get("server_version").ok().flatten(),
        default_pick: r.try_get("default_pick").ok().flatten(),
        resolved_by: r.try_get("resolved_by").ok().flatten(),
        resolved_at: fmt_opt_ms(r.try_get("resolved_at").ok().flatten()),
        resolution: r.try_get("resolution").ok().flatten(),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
        entries,
    }
}

fn row_to_claim(r: &sqlx::sqlite::SqliteRow) -> EditClaim {
    let expires_ms: i64 = r.try_get("expires_at").unwrap_or(0);
    let alive = off_claim_alive(expires_ms as f64, now_ms() as f64);
    EditClaim {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        entity_type: r.try_get("entity_type").unwrap_or_default(),
        entity_id: r.try_get("entity_id").unwrap_or_default(),
        holder_user_id: r.try_get("holder_user_id").unwrap_or_default(),
        holder_username: r.try_get("holder_username").ok().flatten(),
        holder_device_id: r.try_get("holder_device_id").ok().flatten(),
        claimed_at: fmt_ms(r.try_get("claimed_at").unwrap_or(0)),
        last_heartbeat_at: fmt_ms(r.try_get("last_heartbeat_at").unwrap_or(0)),
        expires_at: fmt_ms(expires_ms),
        release_reason: r.try_get("release_reason").ok().flatten(),
        alive: Some(alive),
    }
}

fn norm_table(entity_type: &str) -> Option<&'static str> {
    match entity_type.trim().to_ascii_lowercase().as_str() {
        "project" | "projects" => Some("projects"),
        "supplier" | "suppliers" => Some("suppliers"),
        "contract" | "contracts" => Some("contracts"),
        "dailyreport" | "daily_report" | "daily_reports" => Some("daily_reports"),
        "receiptorder" | "receipt_order" | "receipt_orders" => Some("receipt_orders"),
        "settlement" | "settlements" => Some("settlements"),
        "finalsettlement" | "final_settlement" | "final_settlements" => Some("final_settlements"),
        "invoice" | "invoices" => Some("invoices"),
        "paymentrecord" | "payment_record" | "payment_records" => Some("payment_records"),
        "paymentprocedure" | "payment_procedure" | "payment_procedures" => {
            Some("payment_procedures")
        }
        "repaymentagreement" | "repayment_agreement" | "repayment_agreements" => {
            Some("repayment_agreements")
        }
        "assetledger" | "asset_ledger" | "asset_ledgers" | "asset" => Some("asset_ledgers"),
        "laborauthledger" | "labor_auth_ledger" | "labor_auth_ledgers" | "labor" => {
            Some("labor_auth_ledgers")
        }
        "laborreceivingdoc" | "labor_receiving_doc" | "labor_receiving_docs" => {
            Some("labor_receiving_docs")
        }
        "monthlyprofitloss" | "monthly_profit_loss" | "monthly_profit_losses" => {
            Some("monthly_profit_losses")
        }
        "procurementtask" | "procurement_task" | "procurement_tasks" => Some("procurement_tasks"),
        _ => None,
    }
}

fn mul2_opt(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(x), Some(y)) => calc_mul_decimal(&x.to_string(), &y.to_string(), 2),
        _ => None,
    }
}

fn validate_offline_asset_qty(
    source_code: Option<&str>,
    qty: Option<f64>,
    in_use: Option<f64>,
    idle: Option<f64>,
    scrap: Option<f64>,
    lost: Option<f64>,
) -> DomainResult<()> {
    if matches!(source_code, Some("TRANSFER_IN_FEE") | Some("MAINTENANCE")) {
        return Ok(());
    }
    let status_sum =
        in_use.unwrap_or(0.0) + idle.unwrap_or(0.0) + scrap.unwrap_or(0.0) + lost.unwrap_or(0.0);
    let q = qty.unwrap_or(0.0);
    if status_sum > 0.0 && q > 0.0 && (status_sum - q).abs() > 0.0001 {
        return Err(DomainError::BadRequest(format!(
            "在用/闲置/报废/丢失数量合计（{}）应等于进/出场数量（{}）",
            status_sum, q
        )));
    }
    Ok(())
}

impl LocalStore {
    async fn fetch_offline_entity_snapshot_conn(
        conn: &mut SqliteConnection,
        entity_type: &str,
        entity_id: &str,
    ) -> Option<(Value, i64, i64, bool)> {
        let tbl = norm_table(entity_type)?;
        let lower = entity_type.trim().to_ascii_lowercase();
        match lower.as_str() {
            "contract" | "contracts" => {
                let row = sqlx::query(
                    "SELECT id, project_id, COALESCE(code, contract_code) AS code, name, status, version, updated_at, (archived_at IS NOT NULL AND TRIM(CAST(archived_at AS TEXT)) <> '') AS is_archived FROM contracts WHERE id = ? AND deleted = 0",
                )
                .bind(entity_id)
                .fetch_optional(&mut *conn)
                .await
                .ok()
                .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("updated_at").unwrap_or(0);
                let archived = row.try_get::<i64, _>("is_archived").unwrap_or(0) != 0;
                let val = json!({
                    "id": entity_id,
                    "projectId": row.try_get::<String, _>("project_id").unwrap_or_default(),
                    "code": row.try_get::<Option<String>, _>("code").ok().flatten(),
                    "name": row.try_get::<String, _>("name").unwrap_or_default(),
                    "status": row.try_get::<Option<String>, _>("status").ok().flatten(),
                    "version": ver,
                    "updatedAt": fmt_ms(upd),
                });
                Some((val, ver, upd, archived))
            }
            "receiptorder" | "receipt_order" | "receipt_orders" => {
                let row = sqlx::query(
                    "SELECT id, project_id, material_contract_id, status, version, updated_at FROM receipt_orders WHERE id = ? AND deleted = 0",
                )
                .bind(entity_id)
                .fetch_optional(&mut *conn)
                .await
                .ok()
                .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("updated_at").unwrap_or(0);
                let cid: Option<String> = row.try_get("material_contract_id").ok().flatten();
                let archived = Self::is_contract_archived_conn(conn, cid.as_deref()).await;
                Some((
                    json!({
                        "id": entity_id,
                        "projectId": row.try_get::<String, _>("project_id").unwrap_or_default(),
                        "materialContractId": cid,
                        "status": row.try_get::<Option<String>, _>("status").ok().flatten(),
                        "version": ver,
                        "updatedAt": fmt_ms(upd),
                    }),
                    ver,
                    upd,
                    archived,
                ))
            }
            "settlement" | "settlements" | "finalsettlement" | "final_settlement" | "final_settlements"
            | "invoice" | "invoices" | "paymentrecord" | "payment_record" | "payment_records"
            | "paymentprocedure" | "payment_procedure" | "payment_procedures"
            | "repaymentagreement" | "repayment_agreement" | "repayment_agreements"
            | "dailyreport" | "daily_report" | "daily_reports" => {
                let sql = format!(
                    "SELECT id, project_id, contract_id, version, updated_at FROM {} WHERE id = ? AND deleted = 0",
                    tbl
                );
                let row = sqlx::query(&sql)
                    .bind(entity_id)
                    .fetch_optional(&mut *conn)
                    .await
                    .ok()
                    .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("updated_at").unwrap_or(0);
                let cid: Option<String> = row.try_get("contract_id").ok().flatten();
                let archived = Self::is_contract_archived_conn(conn, cid.as_deref()).await;
                Some((
                    json!({
                        "id": entity_id,
                        "projectId": row.try_get::<String, _>("project_id").unwrap_or_default(),
                        "contractId": cid,
                        "version": ver,
                        "updatedAt": fmt_ms(upd),
                    }),
                    ver,
                    upd,
                    archived,
                ))
            }
            _ => {
                let sql = format!(
                    "SELECT id, version, updated_at FROM {} WHERE id = ? AND deleted = 0",
                    tbl
                );
                let row = sqlx::query(&sql)
                    .bind(entity_id)
                    .fetch_optional(&mut *conn)
                    .await
                    .ok()
                    .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("updated_at").unwrap_or(0);
                Some((
                    json!({ "id": entity_id, "version": ver, "updatedAt": fmt_ms(upd) }),
                    ver,
                    upd,
                    false,
                ))
            }
        }
    }

    async fn is_contract_archived_conn(
        conn: &mut SqliteConnection,
        contract_id: Option<&str>,
    ) -> bool {
        let Some(cid) = contract_id.filter(|s| !s.trim().is_empty()) else {
            return false;
        };
        let archived: Option<i64> = sqlx::query_scalar(
            "SELECT CASE WHEN archived_at IS NOT NULL AND TRIM(CAST(archived_at AS TEXT)) <> '' THEN 1 ELSE 0 END FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(cid)
        .fetch_optional(&mut *conn)
        .await
        .ok()
        .flatten();
        archived.unwrap_or(0) != 0
    }

    async fn apply_offline_entity_mutation_conn(
        &self,
        conn: &mut SqliteConnection,
        project_id: &str,
        user_id: &str,
        entity_type: &str,
        entity_id: &str,
        op: &str,
        payload: &Value,
    ) -> DomainResult<i64> {
        let tbl = norm_table(entity_type).ok_or_else(|| {
            DomainError::BadRequest(format!("暂不支持的离线实体类型: {}", entity_type))
        })?;
        let now = now_ms();

        if op == "DELETE" {
            let has_proj = tbl != "projects" && tbl != "suppliers";
            let sql = if has_proj {
                format!("UPDATE {} SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ? AND deleted = 0", tbl)
            } else {
                format!("UPDATE {} SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0", tbl)
            };
            let mut q = sqlx::query(&sql).bind(now).bind(entity_id);
            if has_proj {
                q = q.bind(project_id);
            }
            let res = q.execute(&mut *conn).await.map_err(db_err)?;
            if res.rows_affected() == 0 {
                return Err(DomainError::NotFound("目标记录不存在".into()));
            }
            return Ok(0);
        }

        let lower = entity_type.trim().to_ascii_lowercase();
        match lower.as_str() {
            "project" | "projects" => match op {
                "CREATE" => {
                    let code = opt_str(payload, &["code"])
                        .ok_or_else(|| DomainError::BadRequest("项目编号不能为空".into()))?;
                    let name = opt_str(payload, &["name"])
                        .ok_or_else(|| DomainError::BadRequest("项目名称不能为空".into()))?;
                    sqlx::query(
                        r#"INSERT INTO projects (
                            id, code, name, name_abbr, status, description, self_contract_amount,
                            undertaker, package_leader, project_manager, material_origin,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, COALESCE(?, 'IN_PROGRESS'), ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(&code)
                    .bind(&name)
                    .bind(opt_str(payload, &["nameAbbr"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["description"]))
                    .bind(num_from_val(payload.get("selfContractAmount")))
                    .bind(opt_str(payload, &["undertaker"]))
                    .bind(opt_str(payload, &["packageLeader"]))
                    .bind(opt_str(payload, &["projectManager"]))
                    .bind(opt_str(payload, &["materialOrigin"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE projects SET
                            code = COALESCE(?, code),
                            name = COALESCE(?, name),
                            name_abbr = COALESCE(?, name_abbr),
                            status = COALESCE(?, status),
                            description = COALESCE(?, description),
                            self_contract_amount = COALESCE(?, self_contract_amount),
                            undertaker = COALESCE(?, undertaker),
                            package_leader = COALESCE(?, package_leader),
                            project_manager = COALESCE(?, project_manager),
                            material_origin = COALESCE(?, material_origin),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["code"]))
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["nameAbbr"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["description"]))
                    .bind(num_from_val(payload.get("selfContractAmount")))
                    .bind(opt_str(payload, &["undertaker"]))
                    .bind(opt_str(payload, &["packageLeader"]))
                    .bind(opt_str(payload, &["projectManager"]))
                    .bind(opt_str(payload, &["materialOrigin"]))
                    .bind(now)
                    .bind(entity_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM projects WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "supplier" | "suppliers" => match op {
                "CREATE" => {
                    let name = opt_str(payload, &["name"])
                        .ok_or_else(|| DomainError::BadRequest("供应商名称不能为空".into()))?;
                    let scope_pid = if self.supplier_share_scope().await == "PROJECT" {
                        Some(project_id)
                    } else {
                        None
                    };
                    sqlx::query(
                        r#"INSERT INTO suppliers (
                            id, project_id, name, legal_person, contact_name, contact_phone, contact_email,
                            address, bank_name, bank_account, contract_auth_person, contract_auth_phone,
                            contract_auth_id_no, status, remark, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'ACTIVE'), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(scope_pid)
                    .bind(&name)
                    .bind(opt_str(payload, &["legalPerson"]))
                    .bind(opt_str(payload, &["contactName"]))
                    .bind(opt_str(payload, &["contactPhone"]))
                    .bind(opt_str(payload, &["contactEmail"]))
                    .bind(opt_str(payload, &["address"]))
                    .bind(opt_str(payload, &["bankName"]))
                    .bind(opt_str(payload, &["bankAccount"]))
                    .bind(opt_str(payload, &["contractAuthPerson"]))
                    .bind(opt_str(payload, &["contractAuthPhone"]))
                    .bind(opt_str(payload, &["contractAuthIdNo"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE suppliers SET
                            name = COALESCE(?, name),
                            legal_person = COALESCE(?, legal_person),
                            contact_name = COALESCE(?, contact_name),
                            contact_phone = COALESCE(?, contact_phone),
                            contact_email = COALESCE(?, contact_email),
                            address = COALESCE(?, address),
                            bank_name = COALESCE(?, bank_name),
                            bank_account = COALESCE(?, bank_account),
                            status = COALESCE(?, status),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["legalPerson"]))
                    .bind(opt_str(payload, &["contactName"]))
                    .bind(opt_str(payload, &["contactPhone"]))
                    .bind(opt_str(payload, &["contactEmail"]))
                    .bind(opt_str(payload, &["address"]))
                    .bind(opt_str(payload, &["bankName"]))
                    .bind(opt_str(payload, &["bankAccount"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM suppliers WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "contract" | "contracts" => match op {
                "CREATE" => {
                    let name = opt_str(payload, &["name"])
                        .ok_or_else(|| DomainError::BadRequest("合同名称不能为空".into()))?;
                    let code = opt_str(payload, &["contractCode", "code"]);
                    let amt = num_from_val(payload.get("contractAmount").or_else(|| payload.get("amount")));
                    let status = opt_str(payload, &["status"]).unwrap_or_else(|| "DRAFT".into());
                    let sign_date = opt_str(payload, &["signDate"]);
                    sqlx::query(
                        r#"INSERT INTO contracts (
                            id, project_id, contract_code, code, name, type_code, supplier_id,
                            contract_amount, amount, status, sign_date, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&code)
                    .bind(&code)
                    .bind(&name)
                    .bind(opt_str(payload, &["typeCode"]))
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(amt)
                    .bind(amt)
                    .bind(&status)
                    .bind(&sign_date)
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let code = opt_str(payload, &["contractCode", "code"]);
                    let amt = num_from_val(payload.get("contractAmount").or_else(|| payload.get("amount")));
                    let res = sqlx::query(
                        r#"UPDATE contracts SET
                            contract_code = COALESCE(?, contract_code),
                            code = COALESCE(?, code),
                            name = COALESCE(?, name),
                            type_code = COALESCE(?, type_code),
                            supplier_id = COALESCE(?, supplier_id),
                            contract_amount = COALESCE(?, contract_amount),
                            amount = COALESCE(?, amount),
                            status = COALESCE(?, status),
                            sign_date = COALESCE(?, sign_date),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(&code)
                    .bind(&code)
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["typeCode"]))
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(amt)
                    .bind(amt)
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["signDate"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    if res.rows_affected() == 0 {
                        return Err(DomainError::NotFound("合同不存在".into()));
                    }
                    let v: i64 = sqlx::query_scalar("SELECT version FROM contracts WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "assetledger" | "asset_ledger" | "asset_ledgers" | "asset" => match op {
                "CREATE" => {
                    let source_code = opt_str(payload, &["sourceCode"]);
                    let qty = num_from_val(payload.get("qty"));
                    let price = num_from_val(payload.get("price"));
                    let in_use_qty = num_from_val(payload.get("inUseQty"));
                    let idle_qty = num_from_val(payload.get("idleQty"));
                    let scrap_qty = num_from_val(payload.get("scrapQty"));
                    let lost_qty = num_from_val(payload.get("lostQty"));
                    validate_offline_asset_qty(
                        source_code.as_deref(),
                        qty,
                        in_use_qty,
                        idle_qty,
                        scrap_qty,
                        lost_qty,
                    )?;
                    let total_amount = mul2_opt(qty, price)
                        .or_else(|| num_from_val(payload.get("totalAmount")).map(|x| calc_round2(Some(x))));
                    let date = parse_date_ms(payload.get("date"))?;
                    sqlx::query(
                        r#"INSERT INTO asset_ledgers (
                            id, project_id, date, source_code, category_l1_code, category_focus_code,
                            name, spec, unit, qty, price, total_amount, supplier_id, receive_unit,
                            responsible, in_use_qty, idle_qty, scrap_qty, lost_qty,
                            in_use_amount, idle_amount, scrap_amount, lost_amount, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(date)
                    .bind(&source_code)
                    .bind(opt_str(payload, &["categoryL1Code"]))
                    .bind(opt_str(payload, &["categoryFocusCode"]))
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["spec"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(qty)
                    .bind(price)
                    .bind(total_amount)
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(opt_str(payload, &["receiveUnit"]))
                    .bind(opt_str(payload, &["responsible"]))
                    .bind(in_use_qty)
                    .bind(idle_qty)
                    .bind(scrap_qty)
                    .bind(lost_qty)
                    .bind(mul2_opt(in_use_qty, price))
                    .bind(mul2_opt(idle_qty, price))
                    .bind(mul2_opt(scrap_qty, price))
                    .bind(mul2_opt(lost_qty, price))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let row = sqlx::query(
                        "SELECT source_code, qty, price, in_use_qty, idle_qty, scrap_qty, lost_qty FROM asset_ledgers WHERE id = ? AND project_id = ? AND deleted = 0",
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db_err)?
                    .ok_or_else(|| DomainError::NotFound("资产台账记录不存在".into()))?;
                    let source_code = if payload.get("sourceCode").is_some() {
                        opt_str(payload, &["sourceCode"])
                    } else {
                        row.try_get("source_code").ok().flatten()
                    };
                    let qty = if payload.get("qty").is_some() {
                        num_from_val(payload.get("qty"))
                    } else {
                        row.try_get("qty").ok().flatten()
                    };
                    let price = if payload.get("price").is_some() {
                        num_from_val(payload.get("price"))
                    } else {
                        row.try_get("price").ok().flatten()
                    };
                    let in_use_qty = if payload.get("inUseQty").is_some() {
                        num_from_val(payload.get("inUseQty"))
                    } else {
                        row.try_get("in_use_qty").ok().flatten()
                    };
                    let idle_qty = if payload.get("idleQty").is_some() {
                        num_from_val(payload.get("idleQty"))
                    } else {
                        row.try_get("idle_qty").ok().flatten()
                    };
                    let scrap_qty = if payload.get("scrapQty").is_some() {
                        num_from_val(payload.get("scrapQty"))
                    } else {
                        row.try_get("scrap_qty").ok().flatten()
                    };
                    let lost_qty = if payload.get("lostQty").is_some() {
                        num_from_val(payload.get("lostQty"))
                    } else {
                        row.try_get("lost_qty").ok().flatten()
                    };
                    validate_offline_asset_qty(
                        source_code.as_deref(),
                        qty,
                        in_use_qty,
                        idle_qty,
                        scrap_qty,
                        lost_qty,
                    )?;
                    let total_amount = mul2_opt(qty, price);
                    sqlx::query(
                        r#"UPDATE asset_ledgers SET
                            source_code = ?, category_l1_code = COALESCE(?, category_l1_code),
                            category_focus_code = COALESCE(?, category_focus_code),
                            name = COALESCE(?, name), spec = COALESCE(?, spec), unit = COALESCE(?, unit),
                            qty = ?, price = ?, total_amount = COALESCE(?, total_amount),
                            receive_unit = COALESCE(?, receive_unit), responsible = COALESCE(?, responsible),
                            in_use_qty = ?, idle_qty = ?, scrap_qty = ?, lost_qty = ?,
                            in_use_amount = ?, idle_amount = ?, scrap_amount = ?, lost_amount = ?,
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(&source_code)
                    .bind(opt_str(payload, &["categoryL1Code"]))
                    .bind(opt_str(payload, &["categoryFocusCode"]))
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["spec"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(qty)
                    .bind(price)
                    .bind(total_amount)
                    .bind(opt_str(payload, &["receiveUnit"]))
                    .bind(opt_str(payload, &["responsible"]))
                    .bind(in_use_qty)
                    .bind(idle_qty)
                    .bind(scrap_qty)
                    .bind(lost_qty)
                    .bind(mul2_opt(in_use_qty, price))
                    .bind(mul2_opt(idle_qty, price))
                    .bind(mul2_opt(scrap_qty, price))
                    .bind(mul2_opt(lost_qty, price))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM asset_ledgers WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "laborauthledger" | "labor_auth_ledger" | "labor_auth_ledgers" | "labor" => match op {
                "CREATE" => {
                    let sub_name = opt_str(payload, &["subcontractorName"])
                        .ok_or_else(|| DomainError::BadRequest("分包商名称不能为空".into()))?;
                    sqlx::query(
                        r#"INSERT INTO labor_auth_ledgers (
                            id, project_id, subcontractor_id, subcontractor_name, subcontract_content,
                            legal_person, authorized_person, authorized_person_id_no, project_name,
                            status, remark, created_by, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'EDITING', ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(opt_str(payload, &["subcontractorId"]))
                    .bind(&sub_name)
                    .bind(opt_str(payload, &["subcontractContent"]))
                    .bind(opt_str(payload, &["legalPerson"]))
                    .bind(opt_str(payload, &["authorizedPerson"]))
                    .bind(opt_str(payload, &["authorizedPersonIdNo"]))
                    .bind(opt_str(payload, &["projectName"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(user_id)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE labor_auth_ledgers SET
                            subcontractor_name = COALESCE(?, subcontractor_name),
                            subcontract_content = COALESCE(?, subcontract_content),
                            legal_person = COALESCE(?, legal_person),
                            authorized_person = COALESCE(?, authorized_person),
                            authorized_person_id_no = COALESCE(?, authorized_person_id_no),
                            project_name = COALESCE(?, project_name),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["subcontractorName"]))
                    .bind(opt_str(payload, &["subcontractContent"]))
                    .bind(opt_str(payload, &["legalPerson"]))
                    .bind(opt_str(payload, &["authorizedPerson"]))
                    .bind(opt_str(payload, &["authorizedPersonIdNo"]))
                    .bind(opt_str(payload, &["projectName"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM labor_auth_ledgers WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "procurementtask" | "procurement_task" | "procurement_tasks" => match op {
                "CREATE" => {
                    let task_type = opt_str(payload, &["type"]).unwrap_or_else(|| "SINGLE".into());
                    let content = opt_str(payload, &["content"])
                        .ok_or_else(|| DomainError::BadRequest("采购内容不能为空".into()))?;
                    let task_no = opt_str(payload, &["taskNo"])
                        .unwrap_or_else(|| format!("PROC-OFF-{}", &entity_id[..entity_id.len().min(8)]));
                    sqlx::query(
                        r#"INSERT INTO procurement_tasks (
                            id, project_id, task_no, type, content, purpose, status, stage, pre_meeting_required,
                            procurement_category, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, 'NOT_STARTED', 0, 0, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&task_no)
                    .bind(&task_type)
                    .bind(&content)
                    .bind(opt_str(payload, &["purpose"]))
                    .bind(opt_str(payload, &["procurementCategory"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE procurement_tasks SET
                            content = COALESCE(?, content),
                            purpose = COALESCE(?, purpose),
                            procurement_category = COALESCE(?, procurement_category),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["content"]))
                    .bind(opt_str(payload, &["purpose"]))
                    .bind(opt_str(payload, &["procurementCategory"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM procurement_tasks WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "laborreceivingdoc" | "labor_receiving_doc" | "labor_receiving_docs" => match op {
                "CREATE" => {
                    let sub_id = opt_str(payload, &["subcontractorId"])
                        .ok_or_else(|| DomainError::BadRequest("请选择分包单位".into()))?;
                    let sub_name = opt_str(payload, &["subcontractorName"]).unwrap_or_else(|| sub_id.clone());
                    let period = opt_str(payload, &["period"])
                        .ok_or_else(|| DomainError::BadRequest("请选择结算期".into()))?;
                    let doc_no = opt_str(payload, &["docNo"])
                        .unwrap_or_else(|| format!("LRD-OFF-{}", &entity_id[..entity_id.len().min(6)]));
                    sqlx::query(
                        r#"INSERT INTO labor_receiving_docs (
                            id, project_id, doc_no, subcontractor_id, subcontractor_name, period,
                            contract_name, status, remark, created_by, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'DRAFT'), ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&doc_no)
                    .bind(&sub_id)
                    .bind(&sub_name)
                    .bind(&period)
                    .bind(opt_str(payload, &["contractName"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(user_id)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE labor_receiving_docs SET
                            contract_name = COALESCE(?, contract_name),
                            status = COALESCE(?, status),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["contractName"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM labor_receiving_docs WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "monthlyprofitloss" | "monthly_profit_loss" | "monthly_profit_losses" => match op {
                "CREATE" => {
                    let period = opt_str(payload, &["period"])
                        .ok_or_else(|| DomainError::BadRequest("请选择结算期".into()))?;
                    sqlx::query(
                        r#"INSERT INTO monthly_profit_losses (
                            id, project_id, period, six_savings_amount, total_deduct_amount, remark,
                            created_by, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&period)
                    .bind(num_from_val(payload.get("sixSavingsAmount")))
                    .bind(num_from_val(payload.get("totalDeductAmount")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(user_id)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE monthly_profit_losses SET
                            six_savings_amount = COALESCE(?, six_savings_amount),
                            total_deduct_amount = COALESCE(?, total_deduct_amount),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("sixSavingsAmount")))
                    .bind(num_from_val(payload.get("totalDeductAmount")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM monthly_profit_losses WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "dailyreport" | "daily_report" | "daily_reports" => match op {
                "CREATE" => {
                    sqlx::query(
                        r#"INSERT INTO daily_reports (
                            id, project_id, material_base_id, contract_id, supplier_id,
                            material_name, spec, unit, settle_qty, amount_after_tax, entry_date,
                            confirm_status_code, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'PENDING'), 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(opt_str(payload, &["materialBaseId"]))
                    .bind(opt_str(payload, &["contractId"]))
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(opt_str(payload, &["materialName"]))
                    .bind(opt_str(payload, &["spec"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(num_from_val(payload.get("settleQty")))
                    .bind(num_from_val(payload.get("amountAfterTax")))
                    .bind(parse_date_ms(payload.get("entryDate"))?)
                    .bind(opt_str(payload, &["confirmStatusCode"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE daily_reports SET
                            material_name = COALESCE(?, material_name),
                            spec = COALESCE(?, spec),
                            unit = COALESCE(?, unit),
                            settle_qty = COALESCE(?, settle_qty),
                            amount_after_tax = COALESCE(?, amount_after_tax),
                            confirm_status_code = COALESCE(?, confirm_status_code),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["materialName"]))
                    .bind(opt_str(payload, &["spec"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(num_from_val(payload.get("settleQty")))
                    .bind(num_from_val(payload.get("amountAfterTax")))
                    .bind(opt_str(payload, &["confirmStatusCode"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM daily_reports WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "receiptorder" | "receipt_order" | "receipt_orders" => match op {
                "CREATE" => {
                    let order_no = opt_str(payload, &["orderNo"])
                        .unwrap_or_else(|| format!("RO-OFF-{}", &entity_id[..entity_id.len().min(6)]));
                    sqlx::query(
                        r#"INSERT INTO receipt_orders (
                            id, project_id, order_no, supplier_id, supplier_name, receiving_unit_id,
                            receiving_unit_name, receiving_unit_type, order_date, status, remark,
                            created_by, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'DRAFT'), ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&order_no)
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(opt_str(payload, &["supplierName"]))
                    .bind(opt_str(payload, &["receivingUnitId"]))
                    .bind(opt_str(payload, &["receivingUnitName"]))
                    .bind(opt_str(payload, &["receivingUnitType"]))
                    .bind(parse_date_ms(payload.get("orderDate"))?)
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(user_id)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE receipt_orders SET
                            order_no = COALESCE(?, order_no),
                            status = COALESCE(?, status),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["orderNo"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM receipt_orders WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "settlement" | "settlements" => match op {
                "CREATE" => {
                    sqlx::query(
                        r#"INSERT INTO settlements (
                            id, project_id, contract_id, code, type_code, amount, deduct_amount,
                            actual_amount, settle_date, status_code, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'DRAFT'), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(opt_str(payload, &["contractId"]))
                    .bind(opt_str(payload, &["code"]))
                    .bind(opt_str(payload, &["typeCode"]))
                    .bind(num_from_val(payload.get("amount")))
                    .bind(num_from_val(payload.get("deductAmount")))
                    .bind(num_from_val(payload.get("actualAmount")))
                    .bind(parse_date_ms(payload.get("settleDate"))?)
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE settlements SET
                            amount = COALESCE(?, amount),
                            deduct_amount = COALESCE(?, deduct_amount),
                            actual_amount = COALESCE(?, actual_amount),
                            status_code = COALESCE(?, status_code),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("amount")))
                    .bind(num_from_val(payload.get("deductAmount")))
                    .bind(num_from_val(payload.get("actualAmount")))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM settlements WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "finalsettlement" | "final_settlement" | "final_settlements" => match op {
                "CREATE" => {
                    let cid = opt_str(payload, &["contractId"])
                        .ok_or_else(|| DomainError::BadRequest("contractId 不能为空".into()))?;
                    sqlx::query(
                        r#"INSERT INTO final_settlements (
                            id, project_id, contract_id, code, status_code, settled_at,
                            total_amount, reduce_amount, doc_number, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, COALESCE(?, 'PENDING_ATTACHMENT'), ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&cid)
                    .bind(opt_str(payload, &["code"]))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(parse_date_ms(payload.get("settledAt"))?)
                    .bind(num_from_val(payload.get("totalAmount")))
                    .bind(num_from_val(payload.get("reduceAmount")))
                    .bind(opt_str(payload, &["docNumber"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE final_settlements SET
                            status_code = COALESCE(?, status_code),
                            total_amount = COALESCE(?, total_amount),
                            reduce_amount = COALESCE(?, reduce_amount),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(num_from_val(payload.get("totalAmount")))
                    .bind(num_from_val(payload.get("reduceAmount")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM final_settlements WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "invoice" | "invoices" => match op {
                "CREATE" => {
                    sqlx::query(
                        r#"INSERT INTO invoices (
                            id, project_id, contract_id, settlement_id, goods_category, settle_period,
                            invoice_code, invoice_no, type_code, invoice_date, issuer, receiver,
                            amount_with_tax, status_code, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'WAIT_VERIFY'), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(opt_str(payload, &["contractId"]))
                    .bind(opt_str(payload, &["settlementId"]))
                    .bind(opt_str(payload, &["goodsCategory"]))
                    .bind(opt_str(payload, &["settlePeriod"]))
                    .bind(opt_str(payload, &["invoiceCode"]))
                    .bind(opt_str(payload, &["invoiceNo"]))
                    .bind(opt_str(payload, &["typeCode"]))
                    .bind(parse_date_ms(payload.get("invoiceDate"))?)
                    .bind(opt_str(payload, &["issuer"]))
                    .bind(opt_str(payload, &["receiver"]))
                    .bind(num_from_val(payload.get("amountWithTax")))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE invoices SET
                            invoice_no = COALESCE(?, invoice_no),
                            amount_with_tax = COALESCE(?, amount_with_tax),
                            status_code = COALESCE(?, status_code),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["invoiceNo"]))
                    .bind(num_from_val(payload.get("amountWithTax")))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM invoices WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "paymentrecord" | "payment_record" | "payment_records" => match op {
                "CREATE" => {
                    sqlx::query(
                        r#"INSERT INTO payment_records (
                            id, project_id, contract_id, pay_month, amount, method_code, pay_date,
                            status_code, remark, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'PAID'), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(opt_str(payload, &["contractId"]))
                    .bind(opt_str(payload, &["payMonth"]))
                    .bind(num_from_val(payload.get("amount")))
                    .bind(opt_str(payload, &["methodCode"]))
                    .bind(parse_date_ms(payload.get("payDate"))?)
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE payment_records SET
                            amount = COALESCE(?, amount),
                            pay_month = COALESCE(?, pay_month),
                            status_code = COALESCE(?, status_code),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("amount")))
                    .bind(opt_str(payload, &["payMonth"]))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM payment_records WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "paymentprocedure" | "payment_procedure" | "payment_procedures" => match op {
                "CREATE" => {
                    sqlx::query(
                        r#"INSERT INTO payment_procedures (
                            id, project_id, supplier_id, contract_id, code, settle_cum_amount,
                            paid_cum_amount, unpaid_amount, pay_date, status_code, remark,
                            created_by, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'DRAFT'), ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(opt_str(payload, &["contractId"]))
                    .bind(opt_str(payload, &["code"]))
                    .bind(num_from_val(payload.get("settleCumAmount")))
                    .bind(num_from_val(payload.get("paidCumAmount")))
                    .bind(num_from_val(payload.get("unpaidAmount")))
                    .bind(parse_date_ms(payload.get("payDate"))?)
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(user_id)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE payment_procedures SET
                            settle_cum_amount = COALESCE(?, settle_cum_amount),
                            paid_cum_amount = COALESCE(?, paid_cum_amount),
                            unpaid_amount = COALESCE(?, unpaid_amount),
                            status_code = COALESCE(?, status_code),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("settleCumAmount")))
                    .bind(num_from_val(payload.get("paidCumAmount")))
                    .bind(num_from_val(payload.get("unpaidAmount")))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM payment_procedures WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "repaymentagreement" | "repayment_agreement" | "repayment_agreements" => match op {
                "CREATE" => {
                    let code = opt_str(payload, &["code"])
                        .unwrap_or_else(|| format!("RA-OFF-{}", &entity_id[..entity_id.len().min(6)]));
                    sqlx::query(
                        r#"INSERT INTO repayment_agreements (
                            id, project_id, code, supplier_id, contract_id, material, sign_date,
                            settle_amount, agreed_debt_amount, paid_before_sign, paid_after_sign,
                            overdue_unpaid, status_code, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'ACTIVE'), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&code)
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(opt_str(payload, &["contractId"]))
                    .bind(opt_str(payload, &["material"]))
                    .bind(parse_date_ms(payload.get("signDate"))?)
                    .bind(num_from_val(payload.get("settleAmount")))
                    .bind(num_from_val(payload.get("agreedDebtAmount")))
                    .bind(num_from_val(payload.get("paidBeforeSign")))
                    .bind(num_from_val(payload.get("paidAfterSign")))
                    .bind(num_from_val(payload.get("overdueUnpaid")))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE repayment_agreements SET
                            settle_amount = COALESCE(?, settle_amount),
                            agreed_debt_amount = COALESCE(?, agreed_debt_amount),
                            overdue_unpaid = COALESCE(?, overdue_unpaid),
                            status_code = COALESCE(?, status_code),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("settleAmount")))
                    .bind(num_from_val(payload.get("agreedDebtAmount")))
                    .bind(num_from_val(payload.get("overdueUnpaid")))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM repayment_agreements WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            _ => Err(DomainError::BadRequest(format!(
                "暂不支持的离线实体类型: {}",
                entity_type
            ))),
        }
    }

    async fn upsert_conflict_chain_conn(
        conn: &mut SqliteConnection,
        project_id: &str,
        entity_type: &str,
        entity_id: &str,
        conflict_type: &str,
        intent_id: &str,
        mine: &Value,
        mine_user_id: &str,
        mine_username: Option<&str>,
        mine_client_at: i64,
        server_snapshot: &Value,
        server_version: Option<i64>,
        default_pick: i32,
    ) -> DomainResult<String> {
        let now = now_ms();
        let existing = sqlx::query(
            "SELECT id, current_round FROM conflict_chains WHERE project_id = ? AND entity_type = ? AND entity_id = ? AND status = 'OPEN'",
        )
        .bind(project_id)
        .bind(entity_type)
        .bind(entity_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)?;

        let snap_str = serde_json::to_string(server_snapshot).unwrap_or_else(|_| "{}".into());
        let (chain_id, round) = if let Some(ch) = existing {
            let cid: String = ch.try_get("id").unwrap_or_default();
            let cur: i64 = ch.try_get("current_round").unwrap_or(1);
            let next_round = off_next_round(cur as i32) as i64;
            sqlx::query(
                "UPDATE conflict_chains SET conflict_type = ?, current_round = ?, server_snapshot = ?, server_version = ?, default_pick = ?, updated_at = ? WHERE id = ?",
            )
            .bind(conflict_type)
            .bind(next_round)
            .bind(&snap_str)
            .bind(server_version)
            .bind(default_pick as i64)
            .bind(now)
            .bind(&cid)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
            (cid, next_round)
        } else {
            let cid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                r#"INSERT INTO conflict_chains (
                    id, project_id, entity_type, entity_id, status, conflict_type, current_round,
                    server_snapshot, server_version, default_pick, created_at, updated_at
                ) VALUES (?, ?, ?, ?, 'OPEN', ?, 1, ?, ?, ?, ?, ?)"#,
            )
            .bind(&cid)
            .bind(project_id)
            .bind(entity_type)
            .bind(entity_id)
            .bind(conflict_type)
            .bind(&snap_str)
            .bind(server_version)
            .bind(default_pick as i64)
            .bind(now)
            .bind(now)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
            (cid, 1_i64)
        };

        let eid = Uuid::new_v4().simple().to_string();
        let mine_str = serde_json::to_string(mine).unwrap_or_else(|_| "{}".into());
        sqlx::query(
            r#"INSERT INTO conflict_entries (
                id, chain_id, round, intent_id, mine, mine_user_id, mine_username,
                mine_client_at, theirs, created_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        )
        .bind(&eid)
        .bind(&chain_id)
        .bind(round)
        .bind(intent_id)
        .bind(&mine_str)
        .bind(mine_user_id)
        .bind(mine_username)
        .bind(mine_client_at)
        .bind(&snap_str)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;

        Ok(chain_id)
    }

    pub async fn apply_offline_intents(
        &self,
        project_id: &str,
        user_id: &str,
        username: Option<&str>,
        intents: &[Value],
    ) -> DomainResult<Value> {
        let mut results = Vec::new();
        let mut order = Vec::new();
        let mut groups: HashMap<String, Vec<Value>> = HashMap::new();

        for intent in intents {
            let gid = opt_str(intent, &["groupId"]).unwrap_or_default();
            if gid.is_empty() {
                results.push(
                    self.apply_single_intent(project_id, user_id, username, intent)
                        .await?,
                );
            } else {
                if !groups.contains_key(&gid) {
                    order.push(gid.clone());
                }
                groups.entry(gid).or_default().push(intent.clone());
            }
        }

        for gid in order {
            let items = groups.remove(&gid).unwrap_or_default();
            let mut group_res = self
                .apply_group_intents(project_id, user_id, username, &gid, &items)
                .await?;
            results.append(&mut group_res);
        }

        Ok(json!({ "results": results }))
    }

    async fn apply_group_intents(
        &self,
        project_id: &str,
        user_id: &str,
        username: Option<&str>,
        group_id: &str,
        items: &[Value],
    ) -> DomainResult<Vec<Value>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let mut partial = Vec::with_capacity(items.len());
        let mut bad_idx: Option<usize> = None;

        for (i, item) in items.iter().enumerate() {
            match self
                .apply_single_intent_on_conn(&mut tx, project_id, user_id, username, item)
                .await
            {
                Ok(r) => {
                    let is_applied = r.get("status").and_then(|v| v.as_str()) == Some("APPLIED");
                    partial.push(r);
                    if !is_applied {
                        bad_idx = Some(i);
                        break;
                    }
                }
                Err(e) => {
                    partial.push(json!({
                        "idempotencyKey": opt_str(item, &["idempotencyKey"]).unwrap_or_default(),
                        "status": "REJECTED",
                        "errorCode": "APPLY_ERROR",
                        "message": e.to_string(),
                    }));
                    bad_idx = Some(i);
                    break;
                }
            }
        }

        let Some(bad) = bad_idx else {
            tx.commit().await.map_err(db_err)?;
            return Ok(partial
                .into_iter()
                .map(|mut r| {
                    if let Some(obj) = r.as_object_mut() {
                        obj.insert("groupId".into(), json!(group_id));
                        obj.insert("groupStatus".into(), json!("APPLIED"));
                    }
                    r
                })
                .collect());
        };

        // Genuine SQLite transaction rollback: undoes ALL earlier APPLIED writes & conflict/intent rows!
        tx.rollback().await.map_err(db_err)?;

        // Re-record the offending intent outside the rolled-back tx (e.g. creates ConflictChain)
        let bad_result = self
            .apply_single_intent(project_id, user_id, username, &items[bad])
            .await;

        let mut out = Vec::with_capacity(items.len());
        let now = now_ms();
        for (i, item) in items.iter().enumerate() {
            if i == bad {
                let mut r = match bad_result {
                    Ok(ref val) => val.clone(),
                    Err(ref e) => json!({
                        "idempotencyKey": opt_str(item, &["idempotencyKey"]).unwrap_or_default(),
                        "status": "REJECTED",
                        "errorCode": "APPLY_ERROR",
                        "message": e.to_string(),
                    }),
                };
                if let Some(obj) = r.as_object_mut() {
                    obj.insert("groupId".into(), json!(group_id));
                    obj.insert("groupStatus".into(), json!("ROLLED_BACK"));
                }
                out.push(r);
            } else {
                let idem = opt_str(item, &["idempotencyKey"]).unwrap_or_default();
                if !idem.is_empty() {
                    let cid = Uuid::new_v4().simple().to_string();
                    let client_at = parse_date_ms(item.get("clientAt"))
                        .ok()
                        .flatten()
                        .unwrap_or(now);
                    let _ = sqlx::query(
                        r#"INSERT OR IGNORE INTO change_intents (
                            id, device_id, user_id, username, project_id, entity_type, entity_id,
                            op, base_version, payload, client_at, clock_offset_ms, clock_skew_known,
                            received_at, idempotency_key, status, group_id, depends_on,
                            clock_suspicious, error_code, message, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, ?, ?, 'SUPERSEDED', ?, ?, 0, 'GROUP_ROLLED_BACK', '同组其它 intent 未通过，整组回滚', ?, ?)"#,
                    )
                    .bind(&cid)
                    .bind(opt_str(item, &["deviceId"]).unwrap_or_else(|| "desktop".into()))
                    .bind(user_id)
                    .bind(username)
                    .bind(project_id)
                    .bind(opt_str(item, &["entityType"]).unwrap_or_default())
                    .bind(opt_str(item, &["entityId"]).unwrap_or_default())
                    .bind(opt_str(item, &["op"]).unwrap_or_else(|| "UPDATE".into()))
                    .bind(item.get("baseVersion").and_then(|v| v.as_i64()))
                    .bind(serde_json::to_string(item.get("payload").unwrap_or(&json!({}))).unwrap_or_else(|_| "{}".into()))
                    .bind(client_at)
                    .bind(now)
                    .bind(&idem)
                    .bind(group_id)
                    .bind(opt_str(item, &["dependsOn"]))
                    .bind(now)
                    .bind(now)
                    .execute(&self.pool)
                    .await;
                }
                out.push(json!({
                    "idempotencyKey": idem,
                    "status": "SUPERSEDED",
                    "errorCode": "GROUP_ROLLED_BACK",
                    "groupId": group_id,
                    "groupStatus": "ROLLED_BACK",
                }));
            }
        }
        Ok(out)
    }

    async fn apply_single_intent(
        &self,
        project_id: &str,
        user_id: &str,
        username: Option<&str>,
        intent: &Value,
    ) -> DomainResult<Value> {
        let idem = opt_str(intent, &["idempotencyKey"])
            .ok_or_else(|| DomainError::BadRequest("idempotencyKey 不能为空".into()))?;
        if let Some(prev) = sqlx::query(
            "SELECT id, status, conflict_id, result_version FROM change_intents WHERE idempotency_key = ?",
        )
        .bind(&idem)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        {
            let st: String = prev.try_get("status").unwrap_or_default();
            if st != "PENDING" {
                return Ok(json!({
                    "id": prev.try_get::<String, _>("id").unwrap_or_default(),
                    "idempotencyKey": idem,
                    "status": st,
                    "idempotent": true,
                    "resultVersion": prev.try_get::<Option<i64>, _>("result_version").ok().flatten(),
                    "conflictId": prev.try_get::<Option<String>, _>("conflict_id").ok().flatten(),
                }));
            }
        }

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let res = self
            .apply_single_intent_on_conn(&mut tx, project_id, user_id, username, intent)
            .await;
        match res {
            Ok(val) => {
                tx.commit().await.map_err(db_err)?;
                Ok(val)
            }
            Err(DomainError::Conflict(ref msg)) if msg == "__IDEM_CONTENTION__" => {
                let _ = tx.rollback().await;
                for _ in 0..25 {
                    if let Some(prev) = sqlx::query(
                        "SELECT id, status, conflict_id, result_version FROM change_intents WHERE idempotency_key = ?",
                    )
                    .bind(&idem)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(db_err)?
                    {
                        let st: String = prev.try_get("status").unwrap_or_default();
                        if st != "PENDING" {
                            return Ok(json!({
                                "id": prev.try_get::<String, _>("id").unwrap_or_default(),
                                "idempotencyKey": idem,
                                "status": st,
                                "idempotent": true,
                                "resultVersion": prev.try_get::<Option<i64>, _>("result_version").ok().flatten(),
                                "conflictId": prev.try_get::<Option<String>, _>("conflict_id").ok().flatten(),
                            }));
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(15)).await;
                }
                Err(DomainError::Conflict("并发幂等请求处理中，请稍后重试".into()))
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }

    async fn apply_single_intent_on_conn(
        &self,
        conn: &mut SqliteConnection,
        project_id: &str,
        user_id: &str,
        username: Option<&str>,
        intent: &Value,
    ) -> DomainResult<Value> {
        let now = now_ms();
        let idem = opt_str(intent, &["idempotencyKey"])
            .ok_or_else(|| DomainError::BadRequest("idempotencyKey 不能为空".into()))?;
        let device_id = opt_str(intent, &["deviceId"]).unwrap_or_else(|| "desktop".into());
        let entity_type = opt_str(intent, &["entityType"])
            .ok_or_else(|| DomainError::BadRequest("entityType 不能为空".into()))?;
        let entity_id = opt_str(intent, &["entityId"])
            .ok_or_else(|| DomainError::BadRequest("entityId 不能为空".into()))?;
        let op = opt_str(intent, &["op"])
            .unwrap_or_else(|| "UPDATE".into())
            .to_ascii_uppercase();
        let base_version = intent.get("baseVersion").and_then(|v| v.as_i64());
        let payload = intent.get("payload").cloned().unwrap_or_else(|| json!({}));
        let client_at = parse_date_ms(intent.get("clientAt"))?.unwrap_or(now);
        let clock_offset_ms = intent
            .get("clockOffsetMs")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let clock_skew_known = intent
            .get("clockSkewKnown")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let group_id = opt_str(intent, &["groupId"]);
        let depends_on = opt_str(intent, &["dependsOn"]);

        if !is_offline_entity(&entity_type) {
            return Err(DomainError::BadRequest(format!(
                "entityType「{}」不在离线可写白名单内",
                entity_type
            )));
        }

        let intent_id = opt_str(intent, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        // First write in tx: reserve idempotencyKey atomically (acquires SQLite RESERVED lock cleanly)
        let reserve = sqlx::query(
            r#"INSERT OR IGNORE INTO change_intents (
                id, device_id, user_id, username, project_id, entity_type, entity_id,
                op, base_version, payload, client_at, clock_offset_ms, clock_skew_known,
                received_at, idempotency_key, status, group_id, depends_on,
                clock_suspicious, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'PENDING', ?, ?, 0, ?, ?)"#,
        )
        .bind(&intent_id)
        .bind(&device_id)
        .bind(user_id)
        .bind(username)
        .bind(project_id)
        .bind(&entity_type)
        .bind(&entity_id)
        .bind(&op)
        .bind(base_version)
        .bind(serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into()))
        .bind(client_at)
        .bind(clock_offset_ms)
        .bind(if clock_skew_known { 1_i64 } else { 0_i64 })
        .bind(now)
        .bind(&idem)
        .bind(&group_id)
        .bind(&depends_on)
        .bind(now)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;

        if reserve.rows_affected() == 0 {
            if let Some(prev) = sqlx::query(
                "SELECT id, status, conflict_id, result_version FROM change_intents WHERE idempotency_key = ?",
            )
            .bind(&idem)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?
            {
                let st: String = prev.try_get("status").unwrap_or_default();
                if st != "PENDING" {
                    return Ok(json!({
                        "id": prev.try_get::<String, _>("id").unwrap_or_default(),
                        "idempotencyKey": idem,
                        "status": st,
                        "idempotent": true,
                        "resultVersion": prev.try_get::<Option<i64>, _>("result_version").ok().flatten(),
                        "conflictId": prev.try_get::<Option<String>, _>("conflict_id").ok().flatten(),
                    }));
                }
            }
            return Err(DomainError::Conflict("__IDEM_CONTENTION__".into()));
        }

        // 2. dependsOn check
        if let Some(ref dep) = depends_on {
            let dep_st: Option<String> = sqlx::query_scalar(
                "SELECT status FROM change_intents WHERE id = ? OR idempotency_key = ?",
            )
            .bind(dep)
            .bind(dep)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
            if dep_st.as_deref() != Some("APPLIED") {
                sqlx::query(
                    "UPDATE change_intents SET status = 'SUPERSEDED', error_code = 'DEPENDENCY_FAILED', message = '前置变更未成功应用', updated_at = ? WHERE id = ?",
                )
                .bind(now)
                .bind(&intent_id)
                .execute(&mut *conn)
                .await
                .map_err(db_err)?;
                return Ok(json!({
                    "id": intent_id,
                    "idempotencyKey": idem,
                    "status": "SUPERSEDED",
                    "errorCode": "DEPENDENCY_FAILED",
                    "message": "前置变更未成功应用",
                }));
            }
        }

        // 3. Clock skew & monotonicity check
        let prev_client_at: Option<i64> = sqlx::query_scalar(
            "SELECT MAX(client_at) FROM change_intents WHERE device_id = ? AND id <> ?",
        )
        .bind(&device_id)
        .bind(&intent_id)
        .fetch_one(&mut *conn)
        .await
        .ok()
        .flatten();
        let monotonic_ok = prev_client_at
            .map(|p| off_clock_monotonic(p as f64, client_at as f64))
            .unwrap_or(true);
        let clock_suspicious = !clock_skew_known
            || !monotonic_ok
            || off_clock_suspicious(client_at as f64, clock_offset_ms as f64, now as f64, 0.0);

        // 4. Judge state vs server
        let snap = Self::fetch_offline_entity_snapshot_conn(conn, &entity_type, &entity_id).await;
        let mut is_archived = snap.as_ref().map(|(_, _, _, arch)| *arch).unwrap_or(false);
        if !is_archived && op == "CREATE" {
            let linked_cid = opt_str(&payload, &["contractId", "materialContractId"]);
            if Self::is_contract_archived_conn(conn, linked_cid.as_deref()).await {
                is_archived = true;
            }
        }
        let judge = if is_archived {
            -99
        } else if op == "CREATE" {
            off_judge_create(snap.is_some())
        } else {
            let server_ver = snap.as_ref().map(|(_, v, _, _)| *v as f64);
            let base_ver = base_version.map(|v| v as f64);
            off_judge(server_ver, base_ver, snap.is_some())
        };

        if judge != JUDGE_OK {
            let conflict_type = if is_archived {
                "ARCHIVED"
            } else if snap.is_none() && op != "CREATE" {
                "CONCURRENT_DELETE"
            } else {
                "VERSION_MISMATCH"
            };
            let (server_snap, server_ver, server_upd) = match snap {
                Some((s, v, u, _)) => (s, Some(v), u),
                None => (json!({}), None, now),
            };
            let default_pick = if is_archived || clock_suspicious {
                PICK_MANUAL
            } else {
                off_pick_default(client_at as f64, server_upd as f64)
            };
            let chain_id = Self::upsert_conflict_chain_conn(
                conn,
                project_id,
                &entity_type,
                &entity_id,
                conflict_type,
                &intent_id,
                &payload,
                user_id,
                username,
                client_at,
                &server_snap,
                server_ver,
                default_pick,
            )
            .await?;

            sqlx::query(
                "UPDATE change_intents SET status = 'CONFLICT', conflict_id = ?, clock_suspicious = ?, error_code = ?, message = ?, updated_at = ? WHERE id = ?",
            )
            .bind(&chain_id)
            .bind(if clock_suspicious { 1_i64 } else { 0_i64 })
            .bind(conflict_type)
            .bind(format!("离线冲突: {}", conflict_type))
            .bind(now)
            .bind(&intent_id)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;

            return Ok(json!({
                "id": intent_id,
                "idempotencyKey": idem,
                "status": "CONFLICT",
                "conflictType": conflict_type,
                "conflictId": chain_id,
                "clockSuspicious": clock_suspicious,
                "defaultPick": default_pick,
            }));
        }

        match self
            .apply_offline_entity_mutation_conn(
                conn,
                project_id,
                user_id,
                &entity_type,
                &entity_id,
                &op,
                &payload,
            )
            .await
        {
            Ok(new_ver) => {
                sqlx::query(
                    "UPDATE change_intents SET status = 'APPLIED', result_version = ?, clock_suspicious = ?, updated_at = ? WHERE id = ?",
                )
                .bind(new_ver)
                .bind(if clock_suspicious { 1_i64 } else { 0_i64 })
                .bind(now)
                .bind(&intent_id)
                .execute(&mut *conn)
                .await
                .map_err(db_err)?;

                Ok(json!({
                    "id": intent_id,
                    "idempotencyKey": idem,
                    "status": "APPLIED",
                    "resultVersion": new_ver,
                    "clockSuspicious": clock_suspicious,
                }))
            }
            Err(e) => {
                let err_msg = e.to_string();
                sqlx::query(
                    "UPDATE change_intents SET status = 'REJECTED', clock_suspicious = ?, error_code = 'APPLY_ERROR', message = ?, updated_at = ? WHERE id = ?",
                )
                .bind(if clock_suspicious { 1_i64 } else { 0_i64 })
                .bind(&err_msg)
                .bind(now)
                .bind(&intent_id)
                .execute(&mut *conn)
                .await
                .map_err(db_err)?;
                Ok(json!({
                    "id": intent_id,
                    "idempotencyKey": idem,
                    "status": "REJECTED",
                    "errorCode": "APPLY_ERROR",
                    "message": err_msg,
                }))
            }
        }
    }

    async fn load_conflict_entries(&self, chain_id: &str) -> DomainResult<Vec<ConflictEntry>> {
        let entry_rows = sqlx::query(
            r#"SELECT ce.*, ci.clock_suspicious, ci.clock_offset_ms, ci.clock_skew_known
               FROM conflict_entries ce
               LEFT JOIN change_intents ci ON ci.id = ce.intent_id
               WHERE ce.chain_id = ?
               ORDER BY ce.round DESC, ce.created_at DESC"#,
        )
        .bind(chain_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(entry_rows.iter().map(row_to_conflict_entry).collect())
    }

    pub async fn list_conflicts(
        &self,
        project_id: &str,
        status: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<ConflictChain>, i64)> {
        let page = page.max(1) as i64;
        let page_size = page_size.clamp(1, 200) as i64;
        let offset = (page - 1) * page_size;
        let mut conds = vec!["project_id = ?".to_string()];
        if status.is_some() {
            conds.push("status = ?".to_string());
        }
        let where_sql = conds.join(" AND ");

        let count_sql = format!("SELECT COUNT(*) FROM conflict_chains WHERE {}", where_sql);
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql).bind(project_id);
        if let Some(st) = status {
            cq = cq.bind(st);
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT * FROM conflict_chains WHERE {} ORDER BY updated_at DESC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql).bind(project_id);
        if let Some(st) = status {
            lq = lq.bind(st);
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let mut list = Vec::with_capacity(rows.len());
        for r in rows {
            let cid: String = r.try_get("id").unwrap_or_default();
            let entries = self.load_conflict_entries(&cid).await?;
            list.push(row_to_conflict_chain(&r, entries));
        }
        Ok((list, total))
    }

    pub async fn get_conflict(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Option<ConflictChain>> {
        let row = sqlx::query("SELECT * FROM conflict_chains WHERE id = ? AND project_id = ?")
            .bind(id)
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let entries = self.load_conflict_entries(id).await?;
        Ok(Some(row_to_conflict_chain(&r, entries)))
    }

    pub async fn resolve_conflict(
        &self,
        project_id: &str,
        id: &str,
        user_id: &str,
        decision: &str,
    ) -> DomainResult<ConflictChain> {
        let chain = self
            .get_conflict(project_id, id)
            .await?
            .ok_or_else(|| DomainError::NotFound("冲突记录不存在".into()))?;
        if chain.status != "OPEN" {
            return Err(DomainError::BadRequest("该冲突已解决，不可重复裁决".into()));
        }
        let res_upper = decision.trim().to_ascii_uppercase();
        if res_upper != "TAKE_MINE" && res_upper != "TAKE_THEIRS" {
            return Err(DomainError::BadRequest(
                "decision 仅支持 TAKE_MINE / TAKE_THEIRS".into(),
            ));
        }

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        if res_upper == "TAKE_MINE" {
            if let Some(latest_entry) = chain.entries.first() {
                let snap = Self::fetch_offline_entity_snapshot_conn(
                    &mut tx,
                    &chain.entity_type,
                    &chain.entity_id,
                )
                .await;
                if let Some((_, cur_ver, _, is_arch)) = snap {
                    if is_arch {
                        return Err(DomainError::Conflict("关联合同已归档，无法采纳本地版本".into()));
                    }
                    if chain.server_version != Some(cur_ver) {
                        return Err(DomainError::Conflict(
                            "服务端数据在冲突期间已再次变更，请刷新后重新裁决".into(),
                        ));
                    }
                } else if chain.server_version.is_some() {
                    return Err(DomainError::Conflict(
                        "服务端数据已被删除，请刷新后重新裁决".into(),
                    ));
                }
                let op = if snap.is_some() { "UPDATE" } else { "CREATE" };
                self.apply_offline_entity_mutation_conn(
                    &mut tx,
                    project_id,
                    user_id,
                    &chain.entity_type,
                    &chain.entity_id,
                    op,
                    &latest_entry.mine,
                )
                .await?;
            }
        }

        let now = now_ms();
        sqlx::query(
            "UPDATE conflict_chains SET status = 'RESOLVED', resolved_by = ?, resolved_at = ?, resolution = ?, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(user_id)
        .bind(now)
        .bind(&res_upper)
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;

        self.get_conflict(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("读取冲突链失败".into()))
    }

    // ---------- EditClaim ----------

    fn normalize_ttl_ms(ttl_ms: Option<i64>) -> i64 {
        let raw = ttl_ms.unwrap_or(5 * 60_000);
        raw.clamp(60_000, 60 * 60_000)
    }

    pub async fn acquire_claim(
        &self,
        project_id: &str,
        user_id: &str,
        username: Option<&str>,
        input: &Value,
    ) -> DomainResult<Value> {
        let entity_type = opt_str(input, &["entityType"])
            .ok_or_else(|| DomainError::BadRequest("entityType 不能为空".into()))?;
        let entity_id = opt_str(input, &["entityId"])
            .ok_or_else(|| DomainError::BadRequest("entityId 不能为空".into()))?;
        if !is_offline_entity(&entity_type) {
            return Err(DomainError::BadRequest(format!(
                "entityType「{}」不在离线可写白名单内",
                entity_type
            )));
        }
        let device_id = opt_str(input, &["deviceId"]);
        let ttl_ms = Self::normalize_ttl_ms(input.get("ttlMs").and_then(|v| v.as_i64()));
        let now = now_ms();

        let existing = sqlx::query(
            "SELECT * FROM edit_claims WHERE entity_type = ? AND entity_id = ?",
        )
        .bind(&entity_type)
        .bind(&entity_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;

        let (holder_uid, expires_ms) = match &existing {
            Some(r) => (
                r.try_get::<String, _>("holder_user_id").unwrap_or_default(),
                r.try_get::<i64, _>("expires_at").unwrap_or(0),
            ),
            None => (String::new(), 0),
        };

        let state = off_claim_state(&holder_uid, expires_ms as f64, now as f64, user_id);
        if state == CLAIM_HELD {
            let holder_name = existing
                .as_ref()
                .and_then(|r| r.try_get::<Option<String>, _>("holder_username").ok().flatten())
                .unwrap_or(holder_uid);
            return Err(DomainError::Conflict(format!(
                "该记录已被 {} 占用（到期 {}）",
                holder_name,
                fmt_ms(expires_ms)
            )));
        }

        let new_expires = off_claim_renew_expires_at(now as f64, ttl_ms as f64) as i64;
        let action = if let Some(r) = existing {
            let id: String = r.try_get("id").unwrap_or_default();
            let claimed_at: i64 = if state == CLAIM_OWNED {
                r.try_get("claimed_at").unwrap_or(now)
            } else {
                now
            };
            sqlx::query(
                "UPDATE edit_claims SET project_id = ?, holder_user_id = ?, holder_username = ?, holder_device_id = ?, claimed_at = ?, last_heartbeat_at = ?, expires_at = ?, release_reason = NULL WHERE id = ?",
            )
            .bind(project_id)
            .bind(user_id)
            .bind(username)
            .bind(&device_id)
            .bind(claimed_at)
            .bind(now)
            .bind(new_expires)
            .bind(&id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            if state == CLAIM_OWNED { "RENEWED" } else { "TAKEN_OVER" }
        } else {
            let id = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO edit_claims (id, project_id, entity_type, entity_id, holder_user_id, holder_username, holder_device_id, claimed_at, last_heartbeat_at, expires_at, release_reason) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)",
            )
            .bind(&id)
            .bind(project_id)
            .bind(&entity_type)
            .bind(&entity_id)
            .bind(user_id)
            .bind(username)
            .bind(&device_id)
            .bind(now)
            .bind(now)
            .bind(new_expires)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            "CLAIMED"
        };

        let row = sqlx::query("SELECT * FROM edit_claims WHERE entity_type = ? AND entity_id = ?")
            .bind(&entity_type)
            .bind(&entity_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        let claim = row_to_claim(&row);
        let mut val = serde_json::to_value(claim).map_err(|e| DomainError::Internal(e.to_string()))?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert("action".into(), json!(action));
        }
        Ok(val)
    }

    pub async fn heartbeat_claim(
        &self,
        user_id: &str,
        entity_type: &str,
        entity_id: &str,
        ttl_ms: Option<i64>,
    ) -> DomainResult<Value> {
        let now = now_ms();
        let row = sqlx::query("SELECT * FROM edit_claims WHERE entity_type = ? AND entity_id = ?")
            .bind(entity_type)
            .bind(entity_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let (holder_uid, expires_ms, id) = match row {
            Some(r) => (
                r.try_get::<String, _>("holder_user_id").unwrap_or_default(),
                r.try_get::<i64, _>("expires_at").unwrap_or(0),
                r.try_get::<String, _>("id").unwrap_or_default(),
            ),
            None => return Err(DomainError::NotFound("占位锁不存在或已过期".into())),
        };
        let state = off_claim_state(&holder_uid, expires_ms as f64, now as f64, user_id);
        if state == CLAIM_FREE {
            return Err(DomainError::NotFound("占位锁不存在或已过期".into()));
        }
        if state == CLAIM_HELD {
            return Err(DomainError::Conflict("该记录被他人占用，不能续期".into()));
        }
        let ttl = Self::normalize_ttl_ms(ttl_ms);
        let new_expires = off_claim_renew_expires_at(now as f64, ttl as f64) as i64;
        sqlx::query("UPDATE edit_claims SET last_heartbeat_at = ?, expires_at = ? WHERE id = ?")
            .bind(now)
            .bind(new_expires)
            .bind(&id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        let updated = sqlx::query("SELECT * FROM edit_claims WHERE id = ?")
            .bind(&id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        let mut val = serde_json::to_value(row_to_claim(&updated))
            .map_err(|e| DomainError::Internal(e.to_string()))?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert("action".into(), json!("RENEWED"));
        }
        Ok(val)
    }

    pub async fn release_claim(
        &self,
        user_id: &str,
        entity_type: &str,
        entity_id: &str,
        reason: Option<&str>,
    ) -> DomainResult<Value> {
        let now = now_ms();
        let row = sqlx::query("SELECT * FROM edit_claims WHERE entity_type = ? AND entity_id = ?")
            .bind(entity_type)
            .bind(entity_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let (holder_uid, expires_ms, id) = match row {
            Some(r) => (
                r.try_get::<String, _>("holder_user_id").unwrap_or_default(),
                r.try_get::<i64, _>("expires_at").unwrap_or(0),
                r.try_get::<String, _>("id").unwrap_or_default(),
            ),
            None => return Err(DomainError::NotFound("占位锁不存在或已过期".into())),
        };
        let state = off_claim_state(&holder_uid, expires_ms as f64, now as f64, user_id);
        if state == CLAIM_FREE {
            return Err(DomainError::NotFound("占位锁不存在或已过期".into()));
        }
        if state == CLAIM_HELD {
            return Err(DomainError::Conflict("该记录被他人占用，不能释放".into()));
        }
        let r = match reason {
            Some("SAVED") => "SAVED",
            Some("KICKED") => "KICKED",
            _ => "CANCELLED",
        };
        sqlx::query("UPDATE edit_claims SET release_reason = ?, expires_at = 0 WHERE id = ?")
            .bind(r)
            .bind(&id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(json!({ "id": id, "released": true, "releaseReason": r }))
    }

    pub async fn get_claim_state(
        &self,
        entity_type: &str,
        entity_id: &str,
    ) -> DomainResult<Option<EditClaim>> {
        let row = sqlx::query("SELECT * FROM edit_claims WHERE entity_type = ? AND entity_id = ?")
            .bind(entity_type)
            .bind(entity_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(row.as_ref().map(row_to_claim))
    }

    pub async fn list_my_claims(
        &self,
        project_id: &str,
        user_id: &str,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<EditClaim>, i64)> {
        let now = now_ms();
        let page = page.max(1) as i64;
        let page_size = page_size.clamp(1, 200) as i64;
        let offset = (page - 1) * page_size;
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM edit_claims WHERE project_id = ? AND holder_user_id = ? AND expires_at > ?",
        )
        .bind(project_id)
        .bind(user_id)
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        let rows = sqlx::query(
            "SELECT * FROM edit_claims WHERE project_id = ? AND holder_user_id = ? AND expires_at > ? ORDER BY last_heartbeat_at DESC LIMIT ? OFFSET ?",
        )
        .bind(project_id)
        .bind(user_id)
        .bind(now)
        .bind(page_size)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok((rows.iter().map(row_to_claim).collect(), total))
    }

    pub async fn purge_expired_claims(&self) -> DomainResult<Value> {
        let now = now_ms();
        let res = sqlx::query("DELETE FROM edit_claims WHERE expires_at <= ?")
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(json!({ "purged": res.rows_affected() }))
    }
}

impl OfflineRepo for LocalStore {
    async fn list_conflicts(
        &self,
        project_id: &str,
        status: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<ConflictChain>, i64)> {
        self.list_conflicts(project_id, status, page, page_size).await
    }

    async fn get_claim(
        &self,
        entity_type: &str,
        entity_id: &str,
    ) -> DomainResult<Option<EditClaim>> {
        self.get_claim_state(entity_type, entity_id).await
    }
}
