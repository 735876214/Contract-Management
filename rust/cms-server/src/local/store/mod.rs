//! 本地独立模式存储层：SQLite 表结构、本地账号/项目/供应商/合同/附件元数据与同步状态。

use crate::local::s3::S3Config;
use cms_domain::entities::*;
use cms_domain::ports::*;
use cms_domain::{DomainError, DomainResult};
use chrono::{DateTime, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions, SqliteRow};
use sqlx::{Executor, QueryBuilder, Row, Sqlite, SqlitePool};
use std::path::{Path, PathBuf};
use uuid::Uuid;

mod ai;
mod archive;
mod asset;
mod contracts;
mod cost;
mod daily_report;
mod dashboard;
mod dict;
mod doc_template;
mod files;
mod final_settlement;
mod finance;
mod import_task;
mod invoice;
mod labor;
mod ledger;
mod material;
mod migrations_batch1;
mod migrations_batch2;
mod migrations_batch3;
mod migrations_batch4;
mod migrations_batch5;
mod notification;
mod offline;
mod other_project;
mod payment;
mod payment_procedure;
mod procurement;
mod projects;
mod receipt_order;
mod repayment;
mod settlement;
mod subcontractor;
mod suppliers;
mod system;
mod template;

pub(crate) use dict::{row_to_dict_item, row_to_dict_type};
pub(crate) use material::{row_to_contract_material, row_to_material_base};
pub(crate) use other_project::row_to_other_project;
pub(crate) use subcontractor::row_to_subcontractor;
pub(crate) use system::{row_to_role, row_to_sys_param};

pub(crate) use finance::all_payment_modes_json;
pub use invoice::recognize_invoice_bytes;
pub(crate) use migrations_batch3::{
    row_to_factoring_cost, row_to_invoice, row_to_overdue_payable, row_to_overdue_payment,
    row_to_payment_procedure, row_to_payment_record, row_to_repayment_agreement,
};

pub use ai::{
    get_run_buffered_count, get_run_events_from, is_run_stopped, mark_run_finished,
    push_run_event, row_date_str, set_run_stop_flag, ScopedProjectRow, SupplierFullRow,
};
pub(crate) use contracts::{row_to_ext, row_to_fulfillment};
pub(crate) use daily_report::row_to_daily_report;
pub(crate) use final_settlement::{row_to_final_settlement, row_to_final_settlement_item};
pub(crate) use receipt_order::{row_to_receipt_detail, row_to_receipt_order};
pub(crate) use settlement::{row_to_settlement, row_to_settlement_item, row_to_settlement_ledger};

pub(crate) use asset::row_to_asset;
pub(crate) use cost::{row_to_lrd, row_to_lrs, row_to_mpl, row_to_mpl_detail};
pub(crate) use labor::row_to_labor;
pub(crate) use notification::row_to_notification;
pub(crate) use procurement::{
    row_to_bidder, row_to_document, row_to_evaluation, row_to_framework_explanation,
    row_to_inspection_report, row_to_notice, row_to_pre_meeting, row_to_price_compare,
    row_to_proc_task, row_to_proc_tpl, row_to_proc_tpl_ver, row_to_result_report,
    row_to_total_item,
};
pub(crate) use template::{row_to_clause, row_to_contract_template, row_to_template_variable};

#[derive(Debug, Clone)]
pub struct LocalUser {
    pub id: String,
    pub username: String,
    pub password_hash: String,
    pub real_name: String,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub is_super_admin: bool,
    pub status: i64,
    pub token_version: i64,
    pub last_login_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct FileRecord {
    pub storage_key: String,
    pub project_id: Option<String>,
    pub file_name: String,
    pub size: i64,
    pub content_type: Option<String>,
    pub local_path: String,
    pub s3_etag: Option<String>,
    pub sync_state: String,
}

impl From<&FileRecord> for FileAsset {
    fn from(r: &FileRecord) -> Self {
        Self {
            storage_key: r.storage_key.clone(),
            project_id: r.project_id.clone(),
            file_name: r.file_name.clone(),
            size: r.size,
            content_type: r.content_type.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LocalStore {
    pub pool: SqlitePool,
    pub files_dir: PathBuf,
    pub db_path: String,
    pub jwt_secret: String,
    pub device_id: String,
}

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn fmt_ms(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .map(|d| d.to_rfc3339_opts(SecondsFormat::Millis, true))
        .unwrap_or_else(|| "1970-01-01T00:00:00.000Z".to_string())
}

pub fn content_type_for_key(key: &str) -> &'static str {
    let ext = key.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "json" => "application/json",
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "txt" | "csv" => "text/plain; charset=utf-8",
        "wasm" => "application/wasm",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

/// 与云端 upload-rules 同口径：拒绝可执行/脚本类扩展名
pub fn is_blocked_upload_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "html"
            | "htm"
            | "xhtml"
            | "xht"
            | "shtml"
            | "svg"
            | "svgz"
            | "js"
            | "mjs"
            | "cjs"
            | "exe"
            | "bat"
            | "cmd"
            | "com"
            | "scr"
            | "msi"
            | "dll"
            | "sh"
            | "ps1"
            | "vbs"
            | "vbe"
            | "wsf"
            | "wsh"
            | "hta"
            | "php"
            | "jsp"
            | "asp"
            | "aspx"
            | "cgi"
            | "pl"
            | "py"
            | "jar"
            | "war"
            | "mht"
            | "mhtml"
    )
}

pub fn is_safe_storage_key(key: &str) -> bool {
    if key.is_empty() || key.starts_with('/') || key.starts_with('\\') || key.contains('\\') || key.contains(':') {
        return false;
    }
    !key.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..")
}

pub fn safe_join(base: &Path, key: &str) -> Option<PathBuf> {
    if !is_safe_storage_key(key) {
        return None;
    }
    Some(base.join(key))
}

pub(crate) fn db_err(e: sqlx::Error) -> DomainError {
    DomainError::Storage(e.to_string())
}

pub fn fmt_opt_ms(ms: Option<i64>) -> Option<String> {
    ms.map(fmt_ms)
}

pub fn parse_date_ms(v: Option<&Value>) -> DomainResult<Option<i64>> {
    let Some(val) = v else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    if let Some(n) = val.as_i64() {
        return Ok(Some(n));
    }
    if let Some(f) = val.as_f64() {
        if f.is_finite() {
            return Ok(Some(f as i64));
        }
        return Err(DomainError::BadRequest("日期格式无效".into()));
    }
    if let Some(s) = val.as_str() {
        let s = s.trim();
        if s.is_empty() {
            return Ok(None);
        }
        if let Ok(ms) = s.parse::<i64>() {
            return Ok(Some(ms));
        }
        if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
            return Ok(Some(dt.timestamp_millis()));
        }
        if let Ok(nd) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
            let ndt = nd.and_hms_opt(0, 0, 0).unwrap();
            return Ok(Some(Utc.from_utc_datetime(&ndt).timestamp_millis()));
        }
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S") {
            return Ok(Some(Utc.from_utc_datetime(&ndt).timestamp_millis()));
        }
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S") {
            return Ok(Some(Utc.from_utc_datetime(&ndt).timestamp_millis()));
        }
        return Err(DomainError::BadRequest(format!("日期格式无效: {}", s)));
    }
    Err(DomainError::BadRequest("日期格式无效".into()))
}

pub fn num_from_val(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    if val.is_null() {
        return None;
    }
    if let Some(f) = val.as_f64() {
        return if f.is_finite() { Some(f) } else { None };
    }
    if let Some(s) = val.as_str() {
        let t = s.trim();
        if t.is_empty() {
            return None;
        }
        if let Ok(f) = t.parse::<f64>() {
            return if f.is_finite() { Some(f) } else { None };
        }
    }
    None
}

pub fn decode_supplier_status(r: &SqliteRow) -> i64 {
    if let Ok(n) = r.try_get::<i64, _>("status") {
        return if n == 0 { 0 } else { 1 };
    }
    if let Ok(s) = r.try_get::<String, _>("status") {
        let up = s.trim().to_ascii_uppercase();
        if up == "DISABLED" || up == "0" || up == "FALSE" || s.trim() == "停用" {
            return 0;
        }
    }
    1
}

pub(crate) fn row_to_project(r: &SqliteRow) -> DomainResult<Project> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    let settle_start: Option<i64> = r.try_get("settlement_start_date").unwrap_or(None);
    let start_date: Option<i64> = r.try_get("start_date").unwrap_or(None);
    let end_date: Option<i64> = r.try_get("end_date").unwrap_or(None);
    Ok(Project {
        id: r.try_get("id").map_err(db_err)?,
        code: r.try_get("code").map_err(db_err)?,
        name: r.try_get("name").map_err(db_err)?,
        name_abbr: r.try_get("name_abbr").unwrap_or(None),
        code_abbr: r.try_get("code_abbr").unwrap_or(None),
        branch_company: r.try_get("branch_company").unwrap_or(None),
        branch_company_abbr: r.try_get("branch_company_abbr").unwrap_or(None),
        undertaker: r.try_get("undertaker").unwrap_or(None),
        package_leader: r.try_get("package_leader").unwrap_or(None),
        project_manager: r.try_get("project_manager").unwrap_or(None),
        self_contract_amount: r.try_get("self_contract_amount").unwrap_or(None),
        industry_type: r.try_get("industry_type").unwrap_or(None),
        province_city: r.try_get("province_city").unwrap_or(None),
        site_location: r.try_get("site_location").unwrap_or(None),
        project_address: r.try_get("project_address").unwrap_or(None),
        material_origin: r.try_get("material_origin").unwrap_or(None),
        status: r.try_get("status").unwrap_or(None),
        description: r.try_get("description").unwrap_or(None),
        settlement_start_date: fmt_opt_ms(settle_start),
        start_date: fmt_opt_ms(start_date),
        end_date: fmt_opt_ms(end_date),
        manager_id: r.try_get("manager_id").unwrap_or(None),
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        members: vec![],
    })
}

pub(crate) fn row_to_supplier(r: &SqliteRow) -> DomainResult<Supplier> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(Supplier {
        id: r.try_get("id").map_err(db_err)?,
        name: r.try_get("name").map_err(db_err)?,
        legal_person: r.try_get("legal_person").unwrap_or(None),
        legal_phone: r.try_get("legal_phone").unwrap_or(None),
        contract_auth_person: r.try_get("contract_auth_person").unwrap_or(None),
        contract_auth_phone: r.try_get("contract_auth_phone").unwrap_or(None),
        contract_auth_id_no: r.try_get("contract_auth_id_no").unwrap_or(None),
        contact_name: r.try_get("contact_name").unwrap_or(None),
        contact_phone: r.try_get("contact_phone").unwrap_or(None),
        contact_email: r.try_get("contact_email").unwrap_or(None),
        bank_name: r.try_get("bank_name").unwrap_or(None),
        bank_account: r.try_get("bank_account").unwrap_or(None),
        address: r.try_get("address").unwrap_or(None),
        remark: r.try_get("remark").unwrap_or(None),
        status: decode_supplier_status(r),
        project_id: r.try_get("project_id").unwrap_or(None),
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        contract_count: None,
    })
}

pub(crate) fn row_to_contract(r: &SqliteRow) -> DomainResult<Contract> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    let code: Option<String> = r
        .try_get::<Option<String>, _>("code")
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
        .or_else(|| r.try_get::<Option<String>, _>("contract_code").ok().flatten());
    let amount: Option<f64> = r
        .try_get::<Option<f64>, _>("amount")
        .ok()
        .flatten()
        .or_else(|| r.try_get::<Option<f64>, _>("contract_amount").ok().flatten());
    Ok(Contract {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        code,
        name: r.try_get("name").map_err(db_err)?,
        type_code: r.try_get("type_code").ok().flatten(),
        sub_type_code: r.try_get("sub_type_code").ok().flatten(),
        supplier_id: r.try_get("supplier_id").ok().flatten(),
        sign_date: r.try_get("sign_date").ok().flatten(),
        amount,
        tax_rate_pct: r.try_get("tax_rate_pct").ok().flatten(),
        payment_method_code: r.try_get("payment_method_code").ok().flatten(),
        is_framework: r.try_get("is_framework").ok().flatten(),
        is_supplement: r.try_get("is_supplement").ok().flatten(),
        parent_contract_id: r.try_get("parent_contract_id").ok().flatten(),
        year_seq: r.try_get("year_seq").ok().flatten(),
        code_abbr_used: r.try_get("code_abbr_used").ok().flatten(),
        supplement_seq: r.try_get("supplement_seq").ok().flatten(),
        supplement_type_code: r.try_get("supplement_type_code").ok().flatten(),
        change_amount: r.try_get("change_amount").ok().flatten(),
        change_qty: r.try_get("change_qty").ok().flatten(),
        change_effective_date: r.try_get("change_effective_date").ok().flatten(),
        exec_status: r.try_get("exec_status").ok().flatten(),
        status: r.try_get("status").ok().flatten(),
        template_id: r.try_get("template_id").ok().flatten(),
        form_data: r.try_get("form_data").ok().flatten(),
        material_description: r.try_get("material_description").ok().flatten(),
        technical_clause_id: r.try_get("technical_clause_id").ok().flatten(),
        quality_clause_id: r.try_get("quality_clause_id").ok().flatten(),
        payment_clause_id: r.try_get("payment_clause_id").ok().flatten(),
        acceptance_clause_id: r.try_get("acceptance_clause_id").ok().flatten(),
        signed_file_path: r.try_get("signed_file_path").ok().flatten(),
        signed_file_name: r.try_get("signed_file_name").ok().flatten(),
        signed_date: r.try_get("signed_date").ok().flatten(),
        signed_remark: r.try_get("signed_remark").ok().flatten(),
        signed_at: r.try_get("signed_at").ok().flatten(),
        supplier_snapshot: r.try_get("supplier_snapshot").ok().flatten(),
        remark: r.try_get("remark").ok().flatten(),
        payment_mode: r.try_get("payment_mode").ok().flatten(),
        monthly_rate: r.try_get("monthly_rate").ok().flatten(),
        grace_days: r.try_get("grace_days").ok().flatten(),
        interest_cap_ratio: r.try_get("interest_cap_ratio").ok().flatten(),
        created_by: r.try_get("created_by").ok().flatten(),
        task_id: r.try_get("task_id").ok().flatten(),
        archived_at: r.try_get("archived_at").ok().flatten(),
        archived_by: r.try_get("archived_by").ok().flatten(),
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        supplier: None,
        ext: None,
        attachments: None,
        project: None,
        parent_contract: None,
        supplements: None,
        clauses: None,
    })
}

pub(crate) fn row_to_file(r: &SqliteRow) -> DomainResult<FileRecord> {
    Ok(FileRecord {
        storage_key: r.try_get("storage_key").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        file_name: r.try_get("file_name").map_err(db_err)?,
        size: r.try_get("size").map_err(db_err)?,
        content_type: r.try_get("content_type").map_err(db_err)?,
        local_path: r.try_get("local_path").map_err(db_err)?,
        s3_etag: r.try_get("s3_etag").map_err(db_err)?,
        sync_state: r.try_get("sync_state").map_err(db_err)?,
    })
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn opt_str(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| {
        if x.is_null() {
            None
        } else {
            x.as_str().map(|s| s.trim().to_string())
        }
    })
}

impl LocalStore {
    pub async fn open(
        db_path: &Path,
        files_dir: &Path,
        device_id_override: Option<String>,
    ) -> DomainResult<Self> {
        std::fs::create_dir_all(files_dir)
            .map_err(|e| DomainError::Storage(format!("创建本地文件目录失败({}): {}", files_dir.display(), e)))?;
        let db_str = db_path.to_string_lossy().to_string();
        let pool = if db_str == ":memory:" || db_str.contains(":memory:") {
            SqlitePoolOptions::new()
                .max_connections(1)
                .connect("sqlite::memory:")
                .await
                .map_err(|e| DomainError::Storage(format!("打开内存 SQLite 失败: {}", e)))?
        } else {
            if let Some(parent) = db_path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| DomainError::Storage(format!("创建本地数据库目录失败: {}", e)))?;
            }
            let opts = SqliteConnectOptions::new()
                .filename(db_path)
                .create_if_missing(true)
                .foreign_keys(true)
                .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
                .busy_timeout(std::time::Duration::from_secs(10));
            SqlitePoolOptions::new()
                .max_connections(5)
                .connect_with(opts)
                .await
                .map_err(|e| DomainError::Storage(format!("打开本地 SQLite 失败({}): {}", db_path.display(), e)))?
        };

        let me = LocalStore {
            pool,
            files_dir: files_dir.to_path_buf(),
            db_path: db_str,
            jwt_secret: String::new(),
            device_id: String::new(),
        };
        me.migrate().await?;
        me.seed().await?;
        let secret = me.get_or_create_meta("jwt_secret", || {
            format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
        }).await?;
        let env_device = device_id_override
            .filter(|s| !s.trim().is_empty())
            .or_else(|| std::env::var("CMS_DEVICE_ID").ok().filter(|s| !s.trim().is_empty()));
        let device_id = if let Some(d) = env_device {
            me.set_meta("device_id", d.trim()).await?;
            d.trim().to_string()
        } else {
            let host = std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .unwrap_or_else(|_| "unknown".into());
            me.get_or_create_meta("device_id", || format!("{}-desktop", host.to_lowercase()))
                .await?
        };

        Ok(LocalStore {
            jwt_secret: secret,
            device_id,
            ..me
        })
    }

    pub async fn open_in_memory(files_dir: &Path) -> DomainResult<Self> {
        Self::open(Path::new(":memory:"), files_dir, Some("test-device".into())).await
    }

    async fn migrate(&self) -> DomainResult<()> {
        self.pool
            .execute(
                r#"
                CREATE TABLE IF NOT EXISTS _local_meta (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS users (
                    id TEXT PRIMARY KEY,
                    username TEXT NOT NULL,
                    password_hash TEXT NOT NULL,
                    real_name TEXT NOT NULL,
                    is_super_admin INTEGER NOT NULL DEFAULT 0,
                    status INTEGER NOT NULL DEFAULT 1,
                    token_version INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS projects (
                    id TEXT PRIMARY KEY,
                    code TEXT NOT NULL UNIQUE,
                    name TEXT NOT NULL,
                    name_abbr TEXT,
                    status TEXT NOT NULL DEFAULT 'IN_PROGRESS',
                    description TEXT,
                    self_contract_amount REAL,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS suppliers (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL UNIQUE,
                    legal_person TEXT,
                    contact_name TEXT,
                    contact_phone TEXT,
                    status TEXT NOT NULL DEFAULT 'ACTIVE',
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS contracts (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_code TEXT,
                    name TEXT NOT NULL,
                    supplier_id TEXT,
                    contract_amount REAL,
                    status TEXT NOT NULL DEFAULT 'DRAFT',
                    sign_date TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_contracts_project ON contracts(project_id, deleted);
                CREATE TABLE IF NOT EXISTS files (
                    storage_key TEXT PRIMARY KEY,
                    project_id TEXT,
                    file_name TEXT NOT NULL,
                    size INTEGER NOT NULL,
                    content_type TEXT,
                    local_path TEXT NOT NULL,
                    s3_etag TEXT,
                    sync_state TEXT NOT NULL DEFAULT 'LOCAL_ONLY',
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS sync_log (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    started_at INTEGER NOT NULL,
                    finished_at INTEGER NOT NULL,
                    pushed INTEGER NOT NULL DEFAULT 0,
                    pulled INTEGER NOT NULL DEFAULT 0,
                    files_up INTEGER NOT NULL DEFAULT 0,
                    files_down INTEGER NOT NULL DEFAULT 0,
                    conflicts INTEGER NOT NULL DEFAULT 0,
                    errors TEXT
                );
                "#,
            )
            .await
            .map_err(|e| DomainError::Storage(format!("初始化本地 SQLite 表结构失败: {}", e)))?;
        self.migrate_batch1().await?;
        self.migrate_batch2().await?;
        self.migrate_batch3().await?;
        self.migrate_batch4().await?;
        self.migrate_batch5().await?;
        Ok(())
    }

    async fn seed(&self) -> DomainResult<()> {
        let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        if user_count == 0 {
            let pw = std::env::var("CMS_LOCAL_ADMIN_PASSWORD")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "admin123".to_string());
            let hash = bcrypt::hash(&pw, bcrypt::DEFAULT_COST).map_err(|e| DomainError::Storage(e.to_string()))?;
            let now = now_ms();
            sqlx::query(
                "INSERT INTO users (id, username, password_hash, real_name, is_super_admin, status, token_version, created_at, updated_at)
                 VALUES ('local-admin', 'admin', ?, '本地管理员', 1, 1, 0, ?, ?)",
            )
            .bind(hash)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(format!("初始化本地管理员失败: {}", e)))?;
        }
        let proj_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        if proj_count == 0 {
            let now = now_ms();
            sqlx::query(
                "INSERT INTO projects (id, code, name, name_abbr, status, description, version, synced, deleted, created_at, updated_at)
                 VALUES ('local-default-project', 'LOCAL', '本地默认项目', '默认项目', 'IN_PROGRESS', '本地独立模式初始化项目', 0, 0, 0, ?, ?)",
            )
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(format!("初始化默认项目失败: {}", e)))?;
        }
        self.seed_batch1().await?;
        self.seed_batch4_defaults().await?;
        Ok(())
    }

    pub async fn get_meta(&self, key: &str) -> DomainResult<Option<String>> {
        let v: Option<String> = sqlx::query_scalar("SELECT value FROM _local_meta WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(v)
    }

    pub async fn set_meta(&self, key: &str, value: &str) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO _local_meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(key)
        .bind(value)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(())
    }

    async fn get_or_create_meta<F: FnOnce() -> String>(&self, key: &str, gen: F) -> DomainResult<String> {
        if let Some(v) = self.get_meta(key).await? {
            if !v.is_empty() {
                return Ok(v);
            }
        }
        let v = gen();
        self.set_meta(key, &v).await?;
        Ok(v)
    }

    // ---------- Auth ----------

    pub async fn find_user_by_username(&self, username: &str) -> DomainResult<Option<LocalUser>> {
        let row = sqlx::query(
            "SELECT id, username, password_hash, real_name, phone, email, is_super_admin, status, token_version, last_login_at, created_at, updated_at FROM users WHERE username = ? AND COALESCE(deleted, 0) = 0 LIMIT 1",
        )
        .bind(username)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(row.map(|r| LocalUser {
            id: r.try_get("id").unwrap_or_default(),
            username: r.try_get("username").unwrap_or_default(),
            password_hash: r.try_get("password_hash").unwrap_or_default(),
            real_name: r.try_get("real_name").unwrap_or_default(),
            phone: r.try_get("phone").ok().flatten(),
            email: r.try_get("email").ok().flatten(),
            is_super_admin: r.try_get::<i64, _>("is_super_admin").unwrap_or(0) != 0,
            status: r.try_get("status").unwrap_or(0),
            token_version: r.try_get("token_version").unwrap_or(0),
            last_login_at: r.try_get("last_login_at").ok().flatten(),
            created_at: r.try_get("created_at").unwrap_or(0),
            updated_at: r.try_get("updated_at").unwrap_or(0),
        }))
    }

    pub async fn find_user_by_id(&self, id: &str) -> DomainResult<Option<LocalUser>> {
        let row = sqlx::query(
            "SELECT id, username, password_hash, real_name, phone, email, is_super_admin, status, token_version, last_login_at, created_at, updated_at FROM users WHERE id = ? AND COALESCE(deleted, 0) = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(row.map(|r| LocalUser {
            id: r.try_get("id").unwrap_or_default(),
            username: r.try_get("username").unwrap_or_default(),
            password_hash: r.try_get("password_hash").unwrap_or_default(),
            real_name: r.try_get("real_name").unwrap_or_default(),
            phone: r.try_get("phone").ok().flatten(),
            email: r.try_get("email").ok().flatten(),
            is_super_admin: r.try_get::<i64, _>("is_super_admin").unwrap_or(0) != 0,
            status: r.try_get("status").unwrap_or(0),
            token_version: r.try_get("token_version").unwrap_or(0),
            last_login_at: r.try_get("last_login_at").ok().flatten(),
            created_at: r.try_get("created_at").unwrap_or(0),
            updated_at: r.try_get("updated_at").unwrap_or(0),
        }))
    }

    pub async fn load_user_roles(&self, user_id: &str) -> DomainResult<Vec<Value>> {
        let rows = sqlx::query(
            r#"SELECT r.id, r.code, r.name FROM roles r
               INNER JOIN user_roles ur ON ur.role_id = r.id
               WHERE ur.user_id = ?
               ORDER BY r.code ASC"#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| {
                serde_json::json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "code": r.try_get::<String, _>("code").unwrap_or_default(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                })
            })
            .collect())
    }

    pub async fn touch_user_last_login(&self, user_id: &str) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query("UPDATE users SET last_login_at = ?, updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(now)
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(())
    }

    pub async fn record_login_log(
        &self,
        user_id: Option<&str>,
        username: &str,
        status: &str,
        ip: Option<&str>,
        user_agent: Option<&str>,
        _fail_reason: Option<&str>,
    ) -> DomainResult<()> {
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO login_logs (id, user_id, username, ip, user_agent, result, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(user_id)
        .bind(username)
        .bind(ip)
        .bind(user_agent)
        .bind(status)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(())
    }

    pub async fn get_public_params(&self) -> DomainResult<serde_json::Map<String, Value>> {
        let rows = sqlx::query(
            "SELECT key, value FROM sys_params WHERE key NOT LIKE 'ai.apiKey%' AND key NOT LIKE 's3_secret%' AND key NOT LIKE '%secret%' AND key NOT LIKE '%password%'",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        let mut map = serde_json::Map::new();
        for r in rows {
            if let (Ok(k), Ok(v)) = (
                r.try_get::<String, _>("key"),
                r.try_get::<String, _>("value"),
            ) {
                if k == "ai.apiKey" || k == "s3_secret" {
                    continue;
                }
                map.insert(k, Value::String(v));
            }
        }
        Ok(map)
    }

    pub async fn dict_options_json(&self, type_code: &str) -> DomainResult<Vec<Value>> {
        let rows = sqlx::query(
            "SELECT id, type_code, item_code, item_name, sort_order, color, remark, ext_field1 FROM dict_items WHERE type_code = ? AND status = 1 AND deleted = 0 ORDER BY sort_order ASC, item_code ASC",
        )
        .bind(type_code)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let code = r.try_get::<String, _>("item_code").unwrap_or_default();
                let name = r.try_get::<String, _>("item_name").unwrap_or_default();
                serde_json::json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "typeCode": r.try_get::<String, _>("type_code").unwrap_or_default(),
                    "itemCode": code,
                    "itemName": name,
                    "code": code,
                    "label": name,
                    "sortOrder": r.try_get::<i64, _>("sort_order").unwrap_or(0),
                    "color": r.try_get::<Option<String>, _>("color").ok().flatten(),
                    "remark": r.try_get::<Option<String>, _>("remark").ok().flatten(),
                    "extField1": r.try_get::<Option<String>, _>("ext_field1").ok().flatten(),
                })
            })
            .collect())
    }

    pub async fn dict_validate(&self, type_code: &str, code: &str) -> DomainResult<bool> {
        let cnt: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM dict_items WHERE type_code = ? AND item_code = ? AND status = 1 AND deleted = 0",
        )
        .bind(type_code)
        .bind(code)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(cnt > 0)
    }

    pub async fn update_password(&self, user_id: &str, new_hash: &str) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query("UPDATE users SET password_hash = ?, token_version = token_version + 1, updated_at = ? WHERE id = ?")
            .bind(new_hash)
            .bind(now)
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(())
    }


    // ---------- S3 config ----------

    pub async fn get_s3_config(&self) -> DomainResult<Option<S3Config>> {
        let Some(raw) = self.get_meta("s3_config").await? else {
            return Ok(None);
        };
        let mut cfg: S3Config =
            serde_json::from_str(&raw).map_err(|e| DomainError::Storage(format!("解析 S3 配置失败: {}", e)))?;
        if cfg.secret_key.is_empty() {
            if let Some(stored) = self.get_meta("s3_secret").await? {
                if !stored.is_empty() {
                    cfg.secret_key = crate::local::secret::unprotect_secret(&stored)?;
                }
            }
        }
        Ok(Some(cfg))
    }

    pub async fn save_s3_config(&self, cfg: &S3Config) -> DomainResult<()> {
        let mut meta_cfg = cfg.clone();
        let secret = std::mem::take(&mut meta_cfg.secret_key);
        let raw = serde_json::to_string(&meta_cfg).map_err(|e| DomainError::Storage(e.to_string()))?;
        self.set_meta("s3_config", &raw).await?;
        if secret.is_empty() {
            self.set_meta("s3_secret", "").await?;
        } else {
            let protected = crate::local::secret::protect_secret(&secret);
            self.set_meta("s3_secret", &protected).await?;
        }
        Ok(())
    }

    pub async fn record_sync_log(
        &self,
        started_at: i64,
        finished_at: i64,
        pushed: i64,
        pulled: i64,
        files_up: i64,
        files_down: i64,
        conflicts: i64,
        errors: Option<&str>,
    ) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO sync_log (started_at, finished_at, pushed, pulled, files_up, files_down, conflicts, errors) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(started_at)
        .bind(finished_at)
        .bind(pushed)
        .bind(pulled)
        .bind(files_up)
        .bind(files_down)
        .bind(conflicts)
        .bind(errors)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::env;

    #[tokio::test]
    async fn open_in_memory_seeds_admin_and_project() {
        let dir = env::temp_dir().join(format!("cms-local-test-{}", Uuid::new_v4().simple()));
        let store = LocalStore::open_in_memory(&dir).await.unwrap();
        let admin = store.find_user_by_username("admin").await.unwrap().unwrap();
        assert_eq!(admin.username, "admin");
        assert!(admin.is_super_admin);
        assert!(store.get_project("local-default-project").await.unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn project_crud_bumps_version_and_marks_unsynced() {
        let dir = env::temp_dir().join(format!("cms-local-test-{}", Uuid::new_v4().simple()));
        let store = LocalStore::open_in_memory(&dir).await.unwrap();
        let created = store
            .create_project(&json!({"code": "P001", "name": "测试项目", "status": "ACTIVE"}))
            .await
            .unwrap();
        let id = created.id.clone();
        assert_eq!(created.version, 0);
        let updated = store.update_project(&id, &json!({"name": "测试项目改名"})).await.unwrap();
        assert_eq!(updated.version, 1);
        assert_eq!(updated.name, "测试项目改名");
        let synced: i64 = sqlx::query_scalar("SELECT synced FROM projects WHERE id = ?")
            .bind(&id)
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(synced, 0);
        let (list, total) = store.list_projects(Some("改名"), None, 1, 20).await.unwrap();
        assert_eq!(total, 1);
        assert_eq!(list.len(), 1);
        assert!(store.delete_project(&id).await.unwrap());
        assert!(store.get_project(&id).await.unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn supplier_and_contract_crud() {
        let dir = env::temp_dir().join(format!("cms-local-test-{}", Uuid::new_v4().simple()));
        let store = LocalStore::open_in_memory(&dir).await.unwrap();
        let sup = store.create_supplier(&json!({"name": "供应商A", "contactPhone": "13800000000"})).await.unwrap();
        let sup_id = sup.id.clone();
        let con = store
            .create_contract(&json!({"name": "施工合同", "supplierId": sup_id, "contractAmount": 100.5}), Some("local-default-project"))
            .await
            .unwrap();
        assert_eq!(con.project_id, "local-default-project");
        let (list, total) = store.list_contracts(Some("local-default-project"), Some("施工"), 1, 10).await.unwrap();
        assert_eq!(total, 1);
        assert_eq!(list.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn repo_traits_work_for_local_store() {
        async fn check_project(repo: &impl ProjectRepo, id: &str) -> Project {
            let (list, total) = repo.list(None, 1, 10).await.unwrap();
            assert!(total >= 1 && !list.is_empty());
            repo.get(id).await.unwrap().unwrap()
        }
        async fn check_supplier(repo: &impl SupplierRepo, id: &str) -> Supplier {
            let (list, total) = repo.list(None, 1, 10).await.unwrap();
            assert!(total >= 1 && !list.is_empty());
            repo.get(id).await.unwrap().unwrap()
        }
        async fn check_contract(repo: &impl ContractRepo, project_id: &str, id: &str) -> Contract {
            let (list, total) = repo.list(project_id, None, 1, 10).await.unwrap();
            assert_eq!(total, 1);
            assert_eq!(list.len(), 1);
            assert!(repo.get("other-project", id).await.unwrap().is_none());
            repo.get(project_id, id).await.unwrap().unwrap()
        }
        async fn check_file(repo: &impl FileRepo, key: &str) -> FileAsset {
            repo.get(key).await.unwrap().unwrap()
        }

        let dir = env::temp_dir().join(format!("cms-local-repo-{}", Uuid::new_v4().simple()));
        let store = LocalStore::open_in_memory(&dir).await.unwrap();
        let proj = store.create_project(&json!({"code": "RP1", "name": "端口项目"})).await.unwrap();
        let sup = store.create_supplier(&json!({"name": "端口供应商"})).await.unwrap();
        let con = store
            .create_contract(&json!({"name": "端口合同", "supplierId": sup.id}), Some(&proj.id))
            .await
            .unwrap();
        store
            .insert_file(&FileRecord {
                storage_key: "p/rp/a.txt".into(),
                project_id: Some(proj.id.clone()),
                file_name: "a.txt".into(),
                size: 4,
                content_type: Some("text/plain".into()),
                local_path: "p/rp/a.txt".into(),
                s3_etag: None,
                sync_state: "LOCAL_ONLY".into(),
            })
            .await
            .unwrap();

        assert_eq!(check_project(&store, &proj.id).await.code, "RP1");
        assert_eq!(check_supplier(&store, &sup.id).await.name, "端口供应商");
        assert_eq!(check_contract(&store, &proj.id, &con.id).await.name, "端口合同");
        assert_eq!(check_file(&store, "p/rp/a.txt").await.file_name, "a.txt");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn storage_key_safety_and_content_type() {
        assert!(is_safe_storage_key("p/proj/2026-12/a.pdf"));
        assert!(!is_safe_storage_key("../etc/passwd"));
        assert!(!is_safe_storage_key("/abs/path"));
        assert!(!is_safe_storage_key("a\\b"));
        assert_eq!(content_type_for_key("a.pdf"), "application/pdf");
        assert!(is_blocked_upload_ext("exe"));
        assert!(!is_blocked_upload_ext("pdf"));
    }
}
