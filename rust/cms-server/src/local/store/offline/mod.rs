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

mod snapshots;
mod apply;
mod claims;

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
