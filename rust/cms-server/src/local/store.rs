//! 本地独立模式存储层：SQLite 表结构、本地账号/项目/供应商/合同/附件元数据与同步状态。

use crate::local::s3::S3Config;
use cms_domain::{DomainError, DomainResult};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions, SqliteRow};
use sqlx::{Executor, QueryBuilder, Row, Sqlite, SqlitePool};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct LocalUser {
    pub id: String,
    pub username: String,
    pub password_hash: String,
    pub real_name: String,
    pub is_super_admin: bool,
    pub status: i64,
    pub token_version: i64,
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
        "html" | "htm" | "svg" | "js" | "mjs" | "exe" | "bat" | "cmd" | "sh" | "ps1" | "php" | "jsp" | "jar"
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

pub(crate) fn row_to_project(r: &SqliteRow) -> Value {
    let created: i64 = r.try_get("created_at").unwrap_or(0);
    let updated: i64 = r.try_get("updated_at").unwrap_or(0);
    json!({
        "id": r.try_get::<String, _>("id").unwrap_or_default(),
        "code": r.try_get::<String, _>("code").unwrap_or_default(),
        "name": r.try_get::<String, _>("name").unwrap_or_default(),
        "nameAbbr": r.try_get::<Option<String>, _>("name_abbr").unwrap_or(None),
        "codeAbbr": Value::Null,
        "branchCompany": Value::Null,
        "branchCompanyAbbr": Value::Null,
        "undertaker": Value::Null,
        "packageLeader": Value::Null,
        "projectManager": Value::Null,
        "selfContractAmount": r.try_get::<Option<f64>, _>("self_contract_amount").unwrap_or(None),
        "industryType": Value::Null,
        "provinceCity": Value::Null,
        "siteLocation": Value::Null,
        "projectAddress": Value::Null,
        "materialOrigin": Value::Null,
        "status": r.try_get::<Option<String>, _>("status").unwrap_or(None),
        "description": r.try_get::<Option<String>, _>("description").unwrap_or(None),
        "settlementStartDate": Value::Null,
        "startDate": Value::Null,
        "endDate": Value::Null,
        "managerId": Value::Null,
        "version": r.try_get::<i64, _>("version").unwrap_or(0),
        "createdAt": fmt_ms(created),
        "updatedAt": fmt_ms(updated),
        "members": [],
    })
}

pub(crate) fn row_to_supplier(r: &SqliteRow) -> Value {
    json!({
        "id": r.try_get::<String, _>("id").unwrap_or_default(),
        "name": r.try_get::<String, _>("name").unwrap_or_default(),
        "legalPerson": r.try_get::<Option<String>, _>("legal_person").unwrap_or(None),
        "contactName": r.try_get::<Option<String>, _>("contact_name").unwrap_or(None),
        "contactPhone": r.try_get::<Option<String>, _>("contact_phone").unwrap_or(None),
        "status": r.try_get::<Option<String>, _>("status").unwrap_or(None),
        "version": r.try_get::<i64, _>("version").unwrap_or(0),
        "createdAt": fmt_ms(r.try_get::<i64, _>("created_at").unwrap_or(0)),
        "updatedAt": fmt_ms(r.try_get::<i64, _>("updated_at").unwrap_or(0)),
    })
}

pub(crate) fn row_to_contract(r: &SqliteRow) -> Value {
    json!({
        "id": r.try_get::<String, _>("id").unwrap_or_default(),
        "projectId": r.try_get::<String, _>("project_id").unwrap_or_default(),
        "contractCode": r.try_get::<Option<String>, _>("contract_code").unwrap_or(None),
        "name": r.try_get::<String, _>("name").unwrap_or_default(),
        "supplierId": r.try_get::<Option<String>, _>("supplier_id").unwrap_or(None),
        "contractAmount": r.try_get::<Option<f64>, _>("contract_amount").unwrap_or(None),
        "status": r.try_get::<Option<String>, _>("status").unwrap_or(None),
        "signDate": r.try_get::<Option<String>, _>("sign_date").unwrap_or(None),
        "remark": r.try_get::<Option<String>, _>("remark").unwrap_or(None),
        "version": r.try_get::<i64, _>("version").unwrap_or(0),
        "createdAt": fmt_ms(r.try_get::<i64, _>("created_at").unwrap_or(0)),
        "updatedAt": fmt_ms(r.try_get::<i64, _>("updated_at").unwrap_or(0)),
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
                .foreign_keys(true);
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
                    username TEXT NOT NULL UNIQUE,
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
            "SELECT id, username, password_hash, real_name, is_super_admin, status, token_version FROM users WHERE username = ?",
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
            is_super_admin: r.try_get::<i64, _>("is_super_admin").unwrap_or(0) != 0,
            status: r.try_get("status").unwrap_or(0),
            token_version: r.try_get("token_version").unwrap_or(0),
        }))
    }

    pub async fn find_user_by_id(&self, id: &str) -> DomainResult<Option<LocalUser>> {
        let row = sqlx::query(
            "SELECT id, username, password_hash, real_name, is_super_admin, status, token_version FROM users WHERE id = ?",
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
            is_super_admin: r.try_get::<i64, _>("is_super_admin").unwrap_or(0) != 0,
            status: r.try_get("status").unwrap_or(0),
            token_version: r.try_get("token_version").unwrap_or(0),
        }))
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

    // ---------- Projects ----------

    pub async fn list_projects(&self, keyword: Option<&str>, status: Option<&str>, page: u32, page_size: u32) -> DomainResult<(Vec<Value>, i64)> {
        let mut count_q: QueryBuilder<'_, Sqlite> = QueryBuilder::new("SELECT COUNT(*) FROM projects WHERE deleted = 0");
        push_project_filters(&mut count_q, keyword, status);
        let total: i64 = count_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, code, name, name_abbr, status, description, self_contract_amount, version, created_at, updated_at FROM projects WHERE deleted = 0",
        );
        push_project_filters(&mut q, keyword, status);
        q.push(" ORDER BY updated_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(|e| DomainError::Storage(e.to_string()))?;
        let list: Vec<Value> = rows.iter().map(row_to_project).collect();
        Ok((list, total))
    }

    pub async fn get_project(&self, id: &str) -> DomainResult<Option<Value>> {
        let row = sqlx::query(
            "SELECT id, code, name, name_abbr, status, description, self_contract_amount, version, created_at, updated_at FROM projects WHERE id = ? AND deleted = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(row.as_ref().map(row_to_project))
    }

    pub async fn create_project(&self, input: &Value) -> DomainResult<Value> {
        let code = str_field(input, "code").ok_or_else(|| "项目编码不能为空".to_string())?;
        let name = str_field(input, "name").ok_or_else(|| "项目名称不能为空".to_string())?;
        let exists: Option<String> = sqlx::query_scalar("SELECT id FROM projects WHERE code = ? LIMIT 1")
            .bind(&code)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        if exists.is_some() {
            return Err(DomainError::Conflict("项目编码已存在".into()));
        }
        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let status = str_field(input, "status").unwrap_or_else(|| "IN_PROGRESS".into());
        let amount = input.get("selfContractAmount").and_then(|v| v.as_f64());
        sqlx::query(
            "INSERT INTO projects (id, code, name, name_abbr, status, description, self_contract_amount, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&code)
        .bind(&name)
        .bind(opt_str(input, "nameAbbr"))
        .bind(&status)
        .bind(opt_str(input, "description"))
        .bind(amount)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        self.get_project(&id).await?.ok_or_else(|| "创建项目后读取失败".into())
    }

    pub async fn update_project(&self, id: &str, input: &Value) -> DomainResult<Value> {
        let Some(existing) = self.get_project(id).await? else {
            return Err(DomainError::NotFound("项目不存在".into()));
        };
        let code = str_field(input, "code").unwrap_or_else(|| existing["code"].as_str().unwrap_or_default().to_string());
        let name = str_field(input, "name").unwrap_or_else(|| existing["name"].as_str().unwrap_or_default().to_string());
        let dup: Option<String> = sqlx::query_scalar("SELECT id FROM projects WHERE code = ? AND id <> ? LIMIT 1")
            .bind(&code)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        if dup.is_some() {
            return Err(DomainError::Conflict("项目编码已存在".into()));
        }
        let name_abbr = if input.get("nameAbbr").is_some() {
            opt_str(input, "nameAbbr")
        } else {
            existing["nameAbbr"].as_str().map(|s| s.to_string())
        };
        let status = if input.get("status").is_some() {
            opt_str(input, "status")
        } else {
            existing["status"].as_str().map(|s| s.to_string())
        };
        let description = if input.get("description").is_some() {
            opt_str(input, "description")
        } else {
            existing["description"].as_str().map(|s| s.to_string())
        };
        let amount = if input.get("selfContractAmount").is_some() {
            input.get("selfContractAmount").and_then(|v| v.as_f64())
        } else {
            existing["selfContractAmount"].as_f64()
        };
        let now = now_ms();
        sqlx::query(
            "UPDATE projects SET code = ?, name = ?, name_abbr = ?, status = ?, description = ?, self_contract_amount = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(code)
        .bind(name)
        .bind(name_abbr)
        .bind(status)
        .bind(description)
        .bind(amount)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        self.get_project(id).await?.ok_or_else(|| "更新项目后读取失败".into())
    }

    pub async fn delete_project(&self, id: &str) -> DomainResult<bool> {
        let now = now_ms();
        let res = sqlx::query("UPDATE projects SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0")
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }

    // ---------- Suppliers ----------

    pub async fn list_suppliers(&self, keyword: Option<&str>, page: u32, page_size: u32) -> DomainResult<(Vec<Value>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> = QueryBuilder::new("SELECT COUNT(*) FROM suppliers WHERE deleted = 0");
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            cq.push(" AND (name LIKE ");
            cq.push_bind(format!("%{}%", kw));
            cq.push(" OR legal_person LIKE ");
            cq.push_bind(format!("%{}%", kw));
            cq.push(")");
        }
        let total: i64 = cq.build_query_scalar().fetch_one(&self.pool).await.map_err(|e| DomainError::Storage(e.to_string()))?;
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, name, legal_person, contact_name, contact_phone, status, version, created_at, updated_at FROM suppliers WHERE deleted = 0",
        );
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push(" AND (name LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(" OR legal_person LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(")");
        }
        q.push(" ORDER BY updated_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok((rows.iter().map(row_to_supplier).collect(), total))
    }

    pub async fn get_supplier(&self, id: &str) -> DomainResult<Option<Value>> {
        let row = sqlx::query(
            "SELECT id, name, legal_person, contact_name, contact_phone, status, version, created_at, updated_at FROM suppliers WHERE id = ? AND deleted = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(row.as_ref().map(row_to_supplier))
    }

    pub async fn create_supplier(&self, input: &Value) -> DomainResult<Value> {
        let name = str_field(input, "name").ok_or_else(|| "供应商名称不能为空".to_string())?;
        let exists: Option<String> = sqlx::query_scalar("SELECT id FROM suppliers WHERE name = ? LIMIT 1")
            .bind(&name)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        if exists.is_some() {
            return Err(DomainError::Conflict("供应商名称已存在".into()));
        }
        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let status = str_field(input, "status").unwrap_or_else(|| "ACTIVE".into());
        sqlx::query(
            "INSERT INTO suppliers (id, name, legal_person, contact_name, contact_phone, status, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&name)
        .bind(opt_str(input, "legalPerson"))
        .bind(opt_str(input, "contactName"))
        .bind(opt_str(input, "contactPhone"))
        .bind(&status)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        self.get_supplier(&id).await?.ok_or_else(|| "创建供应商后读取失败".into())
    }

    pub async fn update_supplier(&self, id: &str, input: &Value) -> DomainResult<Value> {
        let Some(existing) = self.get_supplier(id).await? else {
            return Err(DomainError::NotFound("供应商不存在".into()));
        };
        let name = str_field(input, "name").unwrap_or_else(|| existing["name"].as_str().unwrap_or_default().to_string());
        let dup: Option<String> = sqlx::query_scalar("SELECT id FROM suppliers WHERE name = ? AND id <> ? LIMIT 1")
            .bind(&name)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        if dup.is_some() {
            return Err(DomainError::Conflict("供应商名称已存在".into()));
        }
        let legal = if input.get("legalPerson").is_some() { opt_str(input, "legalPerson") } else { existing["legalPerson"].as_str().map(|s| s.to_string()) };
        let contact = if input.get("contactName").is_some() { opt_str(input, "contactName") } else { existing["contactName"].as_str().map(|s| s.to_string()) };
        let phone = if input.get("contactPhone").is_some() { opt_str(input, "contactPhone") } else { existing["contactPhone"].as_str().map(|s| s.to_string()) };
        let status = if input.get("status").is_some() { opt_str(input, "status") } else { existing["status"].as_str().map(|s| s.to_string()) };
        let now = now_ms();
        sqlx::query(
            "UPDATE suppliers SET name = ?, legal_person = ?, contact_name = ?, contact_phone = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(name)
        .bind(legal)
        .bind(contact)
        .bind(phone)
        .bind(status)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        self.get_supplier(id).await?.ok_or_else(|| "更新供应商后读取失败".into())
    }

    pub async fn delete_supplier(&self, id: &str) -> DomainResult<bool> {
        let now = now_ms();
        let res = sqlx::query("UPDATE suppliers SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0")
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }

    // ---------- Contracts ----------

    pub async fn list_contracts(&self, project_id: Option<&str>, keyword: Option<&str>, page: u32, page_size: u32) -> DomainResult<(Vec<Value>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> = QueryBuilder::new("SELECT COUNT(*) FROM contracts WHERE deleted = 0");
        push_contract_filters(&mut cq, project_id, keyword);
        let total: i64 = cq.build_query_scalar().fetch_one(&self.pool).await.map_err(|e| DomainError::Storage(e.to_string()))?;
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, remark, version, created_at, updated_at FROM contracts WHERE deleted = 0",
        );
        push_contract_filters(&mut q, project_id, keyword);
        q.push(" ORDER BY updated_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok((rows.iter().map(row_to_contract).collect(), total))
    }

    pub async fn get_contract(&self, id: &str) -> DomainResult<Option<Value>> {
        let row = sqlx::query(
            "SELECT id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, remark, version, created_at, updated_at FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(row.as_ref().map(row_to_contract))
    }

    pub async fn create_contract(&self, input: &Value, header_project_id: Option<&str>) -> DomainResult<Value> {
        let name = str_field(input, "name").ok_or_else(|| "合同名称不能为空".to_string())?;
        let project_id = str_field(input, "projectId")
            .or_else(|| header_project_id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
            .ok_or_else(|| "缺少项目上下文（projectId / x-project-id）".to_string())?;
        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let status = str_field(input, "status").unwrap_or_else(|| "DRAFT".into());
        let amount = input.get("contractAmount").and_then(|v| v.as_f64());
        sqlx::query(
            "INSERT INTO contracts (id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, remark, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&project_id)
        .bind(opt_str(input, "contractCode"))
        .bind(&name)
        .bind(opt_str(input, "supplierId"))
        .bind(amount)
        .bind(&status)
        .bind(opt_str(input, "signDate"))
        .bind(opt_str(input, "remark"))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        self.get_contract(&id).await?.ok_or_else(|| "创建合同后读取失败".into())
    }

    pub async fn update_contract(&self, id: &str, input: &Value) -> DomainResult<Value> {
        let Some(existing) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        let name = str_field(input, "name").unwrap_or_else(|| existing["name"].as_str().unwrap_or_default().to_string());
        let code = if input.get("contractCode").is_some() { opt_str(input, "contractCode") } else { existing["contractCode"].as_str().map(|s| s.to_string()) };
        let supplier = if input.get("supplierId").is_some() { opt_str(input, "supplierId") } else { existing["supplierId"].as_str().map(|s| s.to_string()) };
        let amount = if input.get("contractAmount").is_some() { input.get("contractAmount").and_then(|v| v.as_f64()) } else { existing["contractAmount"].as_f64() };
        let status = if input.get("status").is_some() { opt_str(input, "status") } else { existing["status"].as_str().map(|s| s.to_string()) };
        let sign = if input.get("signDate").is_some() { opt_str(input, "signDate") } else { existing["signDate"].as_str().map(|s| s.to_string()) };
        let remark = if input.get("remark").is_some() { opt_str(input, "remark") } else { existing["remark"].as_str().map(|s| s.to_string()) };
        let now = now_ms();
        sqlx::query(
            "UPDATE contracts SET contract_code = ?, name = ?, supplier_id = ?, contract_amount = ?, status = ?, sign_date = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(code)
        .bind(name)
        .bind(supplier)
        .bind(amount)
        .bind(status)
        .bind(sign)
        .bind(remark)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        self.get_contract(id).await?.ok_or_else(|| "更新合同后读取失败".into())
    }

    pub async fn delete_contract(&self, id: &str) -> DomainResult<bool> {
        let now = now_ms();
        let res = sqlx::query("UPDATE contracts SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0")
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }

    // ---------- Files ----------

    pub async fn insert_file(&self, rec: &FileRecord) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query(
            "INSERT INTO files (storage_key, project_id, file_name, size, content_type, local_path, s3_etag, sync_state, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(storage_key) DO UPDATE SET size = excluded.size, content_type = excluded.content_type, local_path = excluded.local_path, updated_at = excluded.updated_at",
        )
        .bind(&rec.storage_key)
        .bind(&rec.project_id)
        .bind(&rec.file_name)
        .bind(rec.size)
        .bind(&rec.content_type)
        .bind(&rec.local_path)
        .bind(&rec.s3_etag)
        .bind(&rec.sync_state)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(())
    }

    pub async fn get_file(&self, key: &str) -> DomainResult<Option<FileRecord>> {
        let row = sqlx::query(
            "SELECT storage_key, project_id, file_name, size, content_type, local_path, s3_etag, sync_state FROM files WHERE storage_key = ?",
        )
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(row.map(|r| FileRecord {
            storage_key: r.try_get("storage_key").unwrap_or_default(),
            project_id: r.try_get("project_id").unwrap_or(None),
            file_name: r.try_get("file_name").unwrap_or_default(),
            size: r.try_get("size").unwrap_or(0),
            content_type: r.try_get("content_type").unwrap_or(None),
            local_path: r.try_get("local_path").unwrap_or_default(),
            s3_etag: r.try_get("s3_etag").unwrap_or(None),
            sync_state: r.try_get("sync_state").unwrap_or_default(),
        }))
    }

    pub async fn list_files(&self) -> DomainResult<Vec<FileRecord>> {
        let rows = sqlx::query(
            "SELECT storage_key, project_id, file_name, size, content_type, local_path, s3_etag, sync_state FROM files ORDER BY updated_at DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| FileRecord {
                storage_key: r.try_get("storage_key").unwrap_or_default(),
                project_id: r.try_get("project_id").unwrap_or(None),
                file_name: r.try_get("file_name").unwrap_or_default(),
                size: r.try_get("size").unwrap_or(0),
                content_type: r.try_get("content_type").unwrap_or(None),
                local_path: r.try_get("local_path").unwrap_or_default(),
                s3_etag: r.try_get("s3_etag").unwrap_or(None),
                sync_state: r.try_get("sync_state").unwrap_or_default(),
            })
            .collect())
    }

    pub async fn mark_file_synced(&self, key: &str, etag: &str) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query("UPDATE files SET s3_etag = ?, sync_state = 'SYNCED', updated_at = ? WHERE storage_key = ?")
            .bind(etag)
            .bind(now)
            .bind(key)
            .execute(&self.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(())
    }

    pub async fn list_unsynced_files(&self) -> DomainResult<Vec<FileRecord>> {
        let rows = sqlx::query(
            "SELECT storage_key, project_id, file_name, size, content_type, local_path, s3_etag, sync_state FROM files WHERE sync_state <> 'SYNCED' OR s3_etag IS NULL",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DomainError::Storage(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| FileRecord {
                storage_key: r.try_get("storage_key").unwrap_or_default(),
                project_id: r.try_get("project_id").unwrap_or(None),
                file_name: r.try_get("file_name").unwrap_or_default(),
                size: r.try_get("size").unwrap_or(0),
                content_type: r.try_get("content_type").unwrap_or(None),
                local_path: r.try_get("local_path").unwrap_or_default(),
                s3_etag: r.try_get("s3_etag").unwrap_or(None),
                sync_state: r.try_get("sync_state").unwrap_or_default(),
            })
            .collect())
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

fn push_project_filters(q: &mut QueryBuilder<'_, Sqlite>, keyword: Option<&str>, status: Option<&str>) {
    if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR code LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
    if let Some(st) = status.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND status = ");
        q.push_bind(st.to_string());
    }
}

fn push_contract_filters(q: &mut QueryBuilder<'_, Sqlite>, project_id: Option<&str>, keyword: Option<&str>) {
    if let Some(pid) = project_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND project_id = ");
        q.push_bind(pid.to_string());
    }
    if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR contract_code LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let id = created["id"].as_str().unwrap().to_string();
        assert_eq!(created["version"], 0);
        let updated = store.update_project(&id, &json!({"name": "测试项目改名"})).await.unwrap();
        assert_eq!(updated["version"], 1);
        assert_eq!(updated["name"], "测试项目改名");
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
        let sup_id = sup["id"].as_str().unwrap().to_string();
        let con = store
            .create_contract(&json!({"name": "施工合同", "supplierId": sup_id, "contractAmount": 100.5}), Some("local-default-project"))
            .await
            .unwrap();
        assert_eq!(con["projectId"], "local-default-project");
        let (list, total) = store.list_contracts(Some("local-default-project"), Some("施工"), 1, 10).await.unwrap();
        assert_eq!(total, 1);
        assert_eq!(list.len(), 1);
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
