//! 本地系统管理存取：用户、角色、权限、系统参数、操作日志、登录日志、MCP 审计。

use super::*;
use chrono::{NaiveDate, NaiveDateTime, TimeZone};
use cms_domain::entities::{
    LoginLog, OperationLog, OperationLogEntry, Permission, Role, SysParam, UserView,
};
use cms_domain::ports::SystemRepo;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};

const WEAK_PASSWORDS: &[&str] = &[
    "admin123",
    "admin1234",
    "admin@123",
    "administrator",
    "password",
    "password1",
    "password123",
    "passw0rd",
    "qwerty123",
    "qwertyuiop",
    "abc12345",
    "abcd1234",
    "a1234567",
    "12345678",
    "123456789",
    "cms12345",
    "welcome1",
    "letmein1",
];

pub fn is_secret_param_key(key: &str) -> bool {
    matches!(key.trim(), "ai.apiKey" | "s3_secret")
}

pub fn check_password_strength(password: &str) -> Option<&'static str> {
    if password.is_empty() {
        return Some("密码不能为空");
    }
    if password.len() < 8 {
        return Some("密码长度不能少于 8 位");
    }
    if password.len() > 128 {
        return Some("密码长度不能超过 128 位");
    }
    if !password.chars().any(|c| c.is_ascii_alphabetic()) {
        return Some("密码需包含字母（不能是纯数字）");
    }
    if !password.chars().any(|c| c.is_ascii_digit()) {
        return Some("密码需包含数字");
    }
    let lower = password.to_ascii_lowercase();
    if WEAK_PASSWORDS.iter().any(|w| *w == lower) {
        return Some("这是常见弱口令，请换一个（如「项目缩写 + 随机数字」）");
    }
    None
}

fn parse_date_ms(raw: &str, end_of_day: bool) -> Option<i64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(dt.timestamp_millis());
    }
    if let Ok(ndt) = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S") {
        return Some(Utc.from_utc_datetime(&ndt).timestamp_millis());
    }
    if let Ok(nd) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        let ndt = if end_of_day {
            nd.and_hms_milli_opt(23, 59, 59, 999)?
        } else {
            nd.and_hms_milli_opt(0, 0, 0, 0)?
        };
        return Some(Utc.from_utc_datetime(&ndt).timestamp_millis());
    }
    if let Ok(ms) = s.parse::<i64>() {
        return Some(ms);
    }
    None
}

pub(crate) fn row_to_user_view(r: &SqliteRow, roles: Option<Vec<Value>>) -> DomainResult<UserView> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    let last_login: Option<i64> = r.try_get("last_login_at").ok().flatten();
    Ok(UserView {
        id: r.try_get("id").map_err(db_err)?,
        username: r.try_get("username").map_err(db_err)?,
        real_name: r.try_get("real_name").map_err(db_err)?,
        phone: r.try_get("phone").ok().flatten(),
        email: r.try_get("email").ok().flatten(),
        status: r.try_get("status").map_err(db_err)?,
        is_super_admin: r.try_get::<i64, _>("is_super_admin").map_err(db_err)? != 0,
        token_version: r.try_get("token_version").map_err(db_err)?,
        last_login_at: last_login.map(fmt_ms),
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        roles,
    })
}

pub(crate) fn row_to_role(r: &SqliteRow, permissions: Option<Vec<Value>>) -> DomainResult<Role> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(Role {
        id: r.try_get("id").map_err(db_err)?,
        code: r.try_get("code").map_err(db_err)?,
        name: r.try_get("name").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        status: r.try_get("status").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        permissions,
    })
}

pub(crate) fn row_to_permission(r: &SqliteRow) -> DomainResult<Permission> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    Ok(Permission {
        id: r.try_get("id").map_err(db_err)?,
        code: r.try_get("code").map_err(db_err)?,
        name: r.try_get("name").map_err(db_err)?,
        module: r.try_get("module").map_err(db_err)?,
        created_at: fmt_ms(created),
    })
}

pub(crate) fn row_to_sys_param(r: &SqliteRow) -> DomainResult<SysParam> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(SysParam {
        id: r.try_get("id").map_err(db_err)?,
        key: r.try_get("key").map_err(db_err)?,
        value: r.try_get("value").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
    })
}

pub(crate) fn row_to_operation_log(r: &SqliteRow) -> DomainResult<OperationLog> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    Ok(OperationLog {
        id: r.try_get("id").map_err(db_err)?,
        user_id: r.try_get("user_id").map_err(db_err)?,
        username: r.try_get("username").map_err(db_err)?,
        module: r.try_get("module").map_err(db_err)?,
        action: r.try_get("action").map_err(db_err)?,
        method: r.try_get("method").map_err(db_err)?,
        url: r.try_get("url").map_err(db_err)?,
        params: r.try_get("params").map_err(db_err)?,
        ip: r.try_get("ip").map_err(db_err)?,
        before_data: r.try_get("before_data").map_err(db_err)?,
        after_data: r.try_get("after_data").map_err(db_err)?,
        result: r.try_get("result").map_err(db_err)?,
        message: r.try_get("message").map_err(db_err)?,
        duration: r.try_get("duration").map_err(db_err)?,
        biz_type: r.try_get("biz_type").map_err(db_err)?,
        biz_id: r.try_get("biz_id").map_err(db_err)?,
        actor_tool: r.try_get("actor_tool").map_err(db_err)?,
        request_id: r.try_get("request_id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        import_file: r.try_get("import_file").map_err(db_err)?,
        import_rows: r.try_get("import_rows").map_err(db_err)?,
        success_count: r.try_get("success_count").map_err(db_err)?,
        fail_count: r.try_get("fail_count").map_err(db_err)?,
        error_file_url: r.try_get("error_file_url").map_err(db_err)?,
        created_at: fmt_ms(created),
    })
}

pub(crate) fn row_to_login_log(r: &SqliteRow) -> DomainResult<LoginLog> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    Ok(LoginLog {
        id: r.try_get("id").map_err(db_err)?,
        user_id: r.try_get("user_id").map_err(db_err)?,
        username: r.try_get("username").map_err(db_err)?,
        ip: r.try_get("ip").map_err(db_err)?,
        user_agent: r.try_get("user_agent").map_err(db_err)?,
        result: r.try_get("result").map_err(db_err)?,
        created_at: fmt_ms(created),
    })
}

impl LocalStore {
    pub async fn load_user_permissions(
        &self,
        user_id: &str,
        is_super_admin: bool,
    ) -> DomainResult<Vec<String>> {
        if is_super_admin {
            let rows = sqlx::query_scalar::<_, String>("SELECT code FROM permissions")
                .fetch_all(&self.pool)
                .await
                .map_err(db_err)?;
            return Ok(rows);
        }
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT p.code
             FROM user_roles ur
             JOIN roles r ON r.id = ur.role_id AND r.deleted = 0 AND r.status = 1
             JOIN role_permissions rp ON rp.role_id = r.id
             JOIN permissions p ON p.id = rp.permission_id
             WHERE ur.user_id = ?",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows)
    }

    pub async fn is_project_member(&self, project_id: &str, user_id: &str) -> DomainResult<bool> {
        let hit: Option<String> = sqlx::query_scalar(
            "SELECT id FROM project_members WHERE project_id = ? AND user_id = ? LIMIT 1",
        )
        .bind(project_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(hit.is_some())
    }

    async fn load_user_roles_map(&self, user_ids: &[String]) -> DomainResult<HashMap<String, Vec<Value>>> {
        let mut map: HashMap<String, Vec<Value>> = HashMap::new();
        if user_ids.is_empty() {
            return Ok(map);
        }
        let mut qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT ur.id as ur_id, ur.user_id, ur.role_id, r.code, r.name, r.remark, r.status, r.created_at, r.updated_at
             FROM user_roles ur
             JOIN roles r ON r.id = ur.role_id AND r.deleted = 0
             WHERE ur.user_id IN (",
        );
        for (idx, uid) in user_ids.iter().enumerate() {
            if idx > 0 {
                qb.push(", ");
            }
            qb.push_bind(uid.clone());
        }
        qb.push(")");
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        for r in rows {
            let uid: String = r.try_get("user_id").map_err(db_err)?;
            let role = Role {
                id: r.try_get("role_id").map_err(db_err)?,
                code: r.try_get("code").map_err(db_err)?,
                name: r.try_get("name").map_err(db_err)?,
                remark: r.try_get("remark").map_err(db_err)?,
                status: r.try_get("status").map_err(db_err)?,
                created_at: fmt_ms(r.try_get::<i64, _>("created_at").map_err(db_err)?),
                updated_at: fmt_ms(r.try_get::<i64, _>("updated_at").map_err(db_err)?),
                permissions: None,
            };
            let ur_id: String = r.try_get("ur_id").map_err(db_err)?;
            let rid = role.id.clone();
            map.entry(uid).or_default().push(json!({
                "id": ur_id,
                "userId": r.try_get::<String, _>("user_id").unwrap_or_default(),
                "roleId": rid,
                "role": role,
            }));
        }
        Ok(map)
    }

    async fn get_user_view(&self, id: &str) -> DomainResult<Option<UserView>> {
        let row = sqlx::query(
            "SELECT id, username, real_name, phone, email, status, is_super_admin, token_version, last_login_at, created_at, updated_at
             FROM users WHERE id = ? AND COALESCE(deleted, 0) = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let mut roles_map = self.load_user_roles_map(&[id.to_string()]).await?;
        let roles = Some(roles_map.remove(id).unwrap_or_default());
        Ok(Some(row_to_user_view(&r, roles)?))
    }

    async fn assert_no_super_admin_role_grant(&self, role_ids: &[String]) -> DomainResult<()> {
        if role_ids.is_empty() {
            return Ok(());
        }
        let mut qb: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT id FROM roles WHERE deleted = 0 AND code = 'SUPER_ADMIN' AND id IN (");
        for (idx, rid) in role_ids.iter().enumerate() {
            if idx > 0 {
                qb.push(", ");
            }
            qb.push_bind(rid.clone());
        }
        qb.push(") LIMIT 1");
        let hit: Option<String> = qb
            .build_query_scalar()
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        if hit.is_some() {
            return Err(DomainError::Forbidden("不允许通过接口授予超级管理员角色".into()));
        }
        Ok(())
    }

    async fn assert_can_operate_on_user(
        &self,
        target_id: &str,
        operator_is_super_admin: bool,
    ) -> DomainResult<()> {
        let row = sqlx::query(
            "SELECT is_super_admin FROM users WHERE id = ? AND COALESCE(deleted, 0) = 0",
        )
        .bind(target_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Err(DomainError::NotFound("用户不存在".into()));
        };
        let target_is_sa = r.try_get::<i64, _>("is_super_admin").unwrap_or(0) != 0;
        if target_is_sa && !operator_is_super_admin {
            return Err(DomainError::Forbidden("无权操作超级管理员账号".into()));
        }
        Ok(())
    }

    fn extract_str_array(v: Option<&Value>) -> Option<Vec<String>> {
        let arr = v?.as_array()?;
        Some(
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect(),
        )
    }

    pub async fn list_users(
        &self,
        keyword: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<UserView>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM users WHERE COALESCE(deleted, 0) = 0");
        push_user_filters(&mut cq, keyword, status);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, username, real_name, phone, email, status, is_super_admin, token_version, last_login_at, created_at, updated_at FROM users WHERE COALESCE(deleted, 0) = 0",
        );
        push_user_filters(&mut q, keyword, status);
        q.push(" ORDER BY created_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;

        let ids: Vec<String> = rows
            .iter()
            .filter_map(|r| r.try_get::<String, _>("id").ok())
            .collect();
        let mut roles_map = self.load_user_roles_map(&ids).await?;
        let mut list = Vec::with_capacity(rows.len());
        for r in &rows {
            let uid: String = r.try_get("id").map_err(db_err)?;
            let roles = Some(roles_map.remove(&uid).unwrap_or_default());
            list.push(row_to_user_view(r, roles)?);
        }
        Ok((list, total))
    }

    pub async fn create_user(
        &self,
        input: &Value,
        _operator_is_super_admin: bool,
    ) -> DomainResult<UserView> {
        let role_ids = Self::extract_str_array(input.get("roleIds")).unwrap_or_default();
        self.assert_no_super_admin_role_grant(&role_ids).await?;

        let username = str_field(input, "username")
            .ok_or_else(|| DomainError::BadRequest("用户名不能为空".into()))?;
        let dup: Option<String> = sqlx::query_scalar(
            "SELECT id FROM users WHERE username = ? AND COALESCE(deleted, 0) = 0 LIMIT 1",
        )
        .bind(&username)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if dup.is_some() {
            return Err(DomainError::BadRequest("用户名已存在".into()));
        }

        let raw_pw = input
            .get("password")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty());
        if let Some(ref pw) = raw_pw {
            if let Some(msg) = check_password_strength(pw) {
                return Err(DomainError::BadRequest(msg.into()));
            }
        }
        let pw_to_hash = raw_pw.as_deref().unwrap_or("123456");
        let hash = bcrypt::hash(pw_to_hash, 10).map_err(|e| DomainError::Internal(e.to_string()))?;

        let real_name = str_field(input, "realName").unwrap_or_else(|| username.clone());
        let status = input.get("status").and_then(|v| v.as_i64()).unwrap_or(1);
        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, real_name, phone, email, is_super_admin, status, token_version, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, 0, ?, 0, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&username)
        .bind(&hash)
        .bind(&real_name)
        .bind(opt_str(input, "phone"))
        .bind(opt_str(input, "email"))
        .bind(status)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        for rid in role_ids {
            sqlx::query("INSERT OR IGNORE INTO user_roles (id, user_id, role_id) VALUES (?, ?, ?)")
                .bind(Uuid::new_v4().simple().to_string())
                .bind(&id)
                .bind(&rid)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;

        self.get_user_view(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建用户后读取失败".into()))
    }

    pub async fn update_user(
        &self,
        id: &str,
        input: &Value,
        operator_is_super_admin: bool,
    ) -> DomainResult<UserView> {
        self.assert_can_operate_on_user(id, operator_is_super_admin)
            .await?;
        let role_ids_opt = Self::extract_str_array(input.get("roleIds"));
        if let Some(ref role_ids) = role_ids_opt {
            self.assert_no_super_admin_role_grant(role_ids).await?;
        }

        let existing = self
            .get_user_view(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("用户不存在".into()))?;

        let username = if input.get("username").is_some() {
            let u = str_field(input, "username")
                .ok_or_else(|| DomainError::BadRequest("用户名不能为空".into()))?;
            let dup: Option<String> = sqlx::query_scalar(
                "SELECT id FROM users WHERE username = ? AND id <> ? AND COALESCE(deleted, 0) = 0 LIMIT 1",
            )
            .bind(&u)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if dup.is_some() {
                return Err(DomainError::BadRequest("用户名已存在".into()));
            }
            u
        } else {
            existing.username.clone()
        };

        let real_name = if input.get("realName").is_some() {
            str_field(input, "realName").unwrap_or_else(|| existing.real_name.clone())
        } else {
            existing.real_name.clone()
        };
        let phone = if input.get("phone").is_some() {
            opt_str(input, "phone")
        } else {
            existing.phone.clone()
        };
        let email = if input.get("email").is_some() {
            opt_str(input, "email")
        } else {
            existing.email.clone()
        };
        let status = input
            .get("status")
            .and_then(|v| v.as_i64())
            .unwrap_or(existing.status);

        let new_hash = if let Some(pw) = input
            .get("password")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            if let Some(msg) = check_password_strength(pw) {
                return Err(DomainError::BadRequest(msg.into()));
            }
            Some(bcrypt::hash(pw, 10).map_err(|e| DomainError::Internal(e.to_string()))?)
        } else {
            None
        };

        let revoke_tokens = new_hash.is_some() || status == 0;
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;

        if let Some(role_ids) = role_ids_opt {
            sqlx::query("DELETE FROM user_roles WHERE user_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            for rid in role_ids {
                sqlx::query("INSERT OR IGNORE INTO user_roles (id, user_id, role_id) VALUES (?, ?, ?)")
                    .bind(Uuid::new_v4().simple().to_string())
                    .bind(id)
                    .bind(&rid)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
            }
        }

        if let Some(ref hash) = new_hash {
            sqlx::query(
                "UPDATE users SET username = ?, real_name = ?, phone = ?, email = ?, status = ?, password_hash = ?, token_version = token_version + 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
            )
            .bind(&username)
            .bind(&real_name)
            .bind(&phone)
            .bind(&email)
            .bind(status)
            .bind(hash)
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        } else if revoke_tokens {
            sqlx::query(
                "UPDATE users SET username = ?, real_name = ?, phone = ?, email = ?, status = ?, token_version = token_version + 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
            )
            .bind(&username)
            .bind(&real_name)
            .bind(&phone)
            .bind(&email)
            .bind(status)
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        } else {
            sqlx::query(
                "UPDATE users SET username = ?, real_name = ?, phone = ?, email = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
            )
            .bind(&username)
            .bind(&real_name)
            .bind(&phone)
            .bind(&email)
            .bind(status)
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;

        self.get_user_view(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新用户后读取失败".into()))
    }

    pub async fn remove_user(
        &self,
        id: &str,
        operator_is_super_admin: bool,
    ) -> DomainResult<bool> {
        self.assert_can_operate_on_user(id, operator_is_super_admin)
            .await?;
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM user_roles WHERE user_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query(
            "UPDATE users SET deleted = 1, status = 0, token_version = token_version + 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    pub async fn reset_password(
        &self,
        id: &str,
        password: &str,
        operator_is_super_admin: bool,
    ) -> DomainResult<UserView> {
        self.assert_can_operate_on_user(id, operator_is_super_admin)
            .await?;
        if let Some(msg) = check_password_strength(password) {
            return Err(DomainError::BadRequest(msg.into()));
        }
        let hash = bcrypt::hash(password, 10).map_err(|e| DomainError::Internal(e.to_string()))?;
        let now = now_ms();
        sqlx::query(
            "UPDATE users SET password_hash = ?, token_version = token_version + 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(&hash)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_user_view(id)
            .await?
            .ok_or_else(|| DomainError::Internal("重置密码后读取失败".into()))
    }

    // ---------------- Roles & Permissions ----------------

    async fn load_role_permissions_map(&self, role_ids: &[String]) -> DomainResult<HashMap<String, Vec<Value>>> {
        let mut map: HashMap<String, Vec<Value>> = HashMap::new();
        if role_ids.is_empty() {
            return Ok(map);
        }
        let mut qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT rp.id as rp_id, rp.role_id, rp.permission_id, p.code, p.name, p.module, p.created_at
             FROM role_permissions rp
             JOIN permissions p ON p.id = rp.permission_id
             WHERE rp.role_id IN (",
        );
        for (idx, rid) in role_ids.iter().enumerate() {
            if idx > 0 {
                qb.push(", ");
            }
            qb.push_bind(rid.clone());
        }
        qb.push(")");
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        for r in rows {
            let role_id: String = r.try_get("role_id").map_err(db_err)?;
            let perm = Permission {
                id: r.try_get("permission_id").map_err(db_err)?,
                code: r.try_get("code").map_err(db_err)?,
                name: r.try_get("name").map_err(db_err)?,
                module: r.try_get("module").map_err(db_err)?,
                created_at: fmt_ms(r.try_get::<i64, _>("created_at").map_err(db_err)?),
            };
            let rp_id: String = r.try_get("rp_id").map_err(db_err)?;
            let pid = perm.id.clone();
            map.entry(role_id.clone()).or_default().push(json!({
                "id": rp_id,
                "roleId": role_id,
                "permissionId": pid,
                "permission": perm,
            }));
        }
        Ok(map)
    }

    pub async fn get_role(&self, id: &str) -> DomainResult<Option<Role>> {
        let row = sqlx::query(
            "SELECT id, code, name, remark, status, created_at, updated_at FROM roles WHERE id = ? AND deleted = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let mut pmap = self.load_role_permissions_map(&[id.to_string()]).await?;
        let perms = Some(pmap.remove(id).unwrap_or_default());
        Ok(Some(row_to_role(&r, perms)?))
    }

    pub async fn list_roles(&self) -> DomainResult<Vec<Role>> {
        let rows = sqlx::query(
            "SELECT id, code, name, remark, status, created_at, updated_at FROM roles WHERE deleted = 0 ORDER BY created_at DESC, id DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let ids: Vec<String> = rows
            .iter()
            .filter_map(|r| r.try_get::<String, _>("id").ok())
            .collect();
        let mut pmap = self.load_role_permissions_map(&ids).await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let rid: String = r.try_get("id").map_err(db_err)?;
            let perms = Some(pmap.remove(&rid).unwrap_or_default());
            out.push(row_to_role(r, perms)?);
        }
        Ok(out)
    }

    pub async fn create_role(&self, input: &Value) -> DomainResult<Role> {
        let code = str_field(input, "code")
            .ok_or_else(|| DomainError::BadRequest("角色编码不能为空".into()))?;
        let name = str_field(input, "name")
            .ok_or_else(|| DomainError::BadRequest("角色名称不能为空".into()))?;
        let dup: Option<String> =
            sqlx::query_scalar("SELECT id FROM roles WHERE code = ? AND deleted = 0 LIMIT 1")
                .bind(&code)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
        if dup.is_some() {
            return Err(DomainError::BadRequest("角色编码已存在".into()));
        }

        let perm_ids = Self::extract_str_array(input.get("permissionIds")).unwrap_or_default();
        let status = input.get("status").and_then(|v| v.as_i64()).unwrap_or(1);
        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO roles (id, code, name, remark, status, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&code)
        .bind(&name)
        .bind(opt_str(input, "remark"))
        .bind(status)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        for pid in perm_ids {
            sqlx::query(
                "INSERT OR IGNORE INTO role_permissions (id, role_id, permission_id) VALUES (?, ?, ?)",
            )
            .bind(Uuid::new_v4().simple().to_string())
            .bind(&id)
            .bind(&pid)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;

        self.get_role(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建角色后读取失败".into()))
    }

    pub async fn update_role(&self, id: &str, input: &Value) -> DomainResult<Role> {
        let existing = self
            .get_role(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("角色不存在".into()))?;
        let code = if input.get("code").is_some() {
            let c = str_field(input, "code")
                .ok_or_else(|| DomainError::BadRequest("角色编码不能为空".into()))?;
            let dup: Option<String> = sqlx::query_scalar(
                "SELECT id FROM roles WHERE code = ? AND id <> ? AND deleted = 0 LIMIT 1",
            )
            .bind(&c)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if dup.is_some() {
                return Err(DomainError::BadRequest("角色编码已存在".into()));
            }
            c
        } else {
            existing.code.clone()
        };
        let name = if input.get("name").is_some() {
            str_field(input, "name").unwrap_or_else(|| existing.name.clone())
        } else {
            existing.name.clone()
        };
        let remark = if input.get("remark").is_some() {
            opt_str(input, "remark")
        } else {
            existing.remark.clone()
        };
        let status = input
            .get("status")
            .and_then(|v| v.as_i64())
            .unwrap_or(existing.status);
        let perm_ids_opt = Self::extract_str_array(input.get("permissionIds"));
        let now = now_ms();

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        if let Some(perm_ids) = perm_ids_opt {
            sqlx::query("DELETE FROM role_permissions WHERE role_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            for pid in perm_ids {
                sqlx::query(
                    "INSERT OR IGNORE INTO role_permissions (id, role_id, permission_id) VALUES (?, ?, ?)",
                )
                .bind(Uuid::new_v4().simple().to_string())
                .bind(id)
                .bind(&pid)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
        }
        sqlx::query(
            "UPDATE roles SET code = ?, name = ?, remark = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(&code)
        .bind(&name)
        .bind(&remark)
        .bind(status)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;

        self.get_role(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新角色后读取失败".into()))
    }

    pub async fn remove_role(&self, id: &str) -> DomainResult<bool> {
        let existing = self
            .get_role(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("角色不存在".into()))?;
        if existing.code == "SUPER_ADMIN" {
            return Err(DomainError::BadRequest("超级管理员角色不可删除".into()));
        }
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM role_permissions WHERE role_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query("DELETE FROM user_roles WHERE role_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query(
            "UPDATE roles SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    pub async fn list_permissions(&self) -> DomainResult<Vec<Permission>> {
        let rows = sqlx::query(
            "SELECT id, code, name, module, created_at FROM permissions ORDER BY module ASC, code ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(row_to_permission).collect()
    }

    pub async fn list_permissions_grouped(&self) -> DomainResult<Vec<Value>> {
        let list = self.list_permissions().await?;
        let mut order: Vec<String> = Vec::new();
        let mut groups: HashMap<String, Vec<Permission>> = HashMap::new();
        for p in list {
            if !groups.contains_key(&p.module) {
                order.push(p.module.clone());
            }
            groups.entry(p.module.clone()).or_default().push(p);
        }
        Ok(order
            .into_iter()
            .map(|m| {
                let items = groups.remove(&m).unwrap_or_default();
                json!({ "module": m, "items": items })
            })
            .collect())
    }

    // ---------------- SysParams ----------------

    pub async fn list_sys_params(&self) -> DomainResult<Vec<SysParam>> {
        let rows = sqlx::query(
            "SELECT id, key, value, remark, created_at, updated_at FROM sys_params WHERE deleted = 0 ORDER BY key ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let p = row_to_sys_param(r)?;
            if !is_secret_param_key(&p.key) {
                out.push(p);
            }
        }
        Ok(out)
    }

    pub async fn save_sys_params(&self, items: &[Value]) -> DomainResult<Vec<SysParam>> {
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for item in items {
            let Some(key) = str_field(item, "key") else {
                continue;
            };
            if is_secret_param_key(&key) {
                continue;
            }
            let val = item
                .get("value")
                .and_then(|v| if v.is_null() { None } else { v.as_str().map(|s| s.to_string()) })
                .unwrap_or_default();
            let exist: Option<String> = sqlx::query_scalar(
                "SELECT id FROM sys_params WHERE key = ? AND deleted = 0 LIMIT 1",
            )
            .bind(&key)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
            if let Some(eid) = exist {
                sqlx::query(
                    "UPDATE sys_params SET value = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(&val)
                .bind(now)
                .bind(&eid)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            } else {
                sqlx::query(
                    "INSERT INTO sys_params (id, key, value, remark, version, synced, deleted, created_at, updated_at)
                     VALUES (?, ?, ?, NULL, 0, 0, 0, ?, ?)",
                )
                .bind(Uuid::new_v4().simple().to_string())
                .bind(&key)
                .bind(&val)
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
        }
        tx.commit().await.map_err(db_err)?;
        self.list_sys_params().await
    }

    // ---------------- Logs & MCP Audit ----------------

    pub async fn insert_login_log(
        &self,
        user_id: Option<&str>,
        username: Option<&str>,
        ip: Option<&str>,
        user_agent: Option<&str>,
        result: &str,
    ) -> DomainResult<()> {
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        sqlx::query(
            "INSERT INTO login_logs (id, user_id, username, ip, user_agent, result, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(user_id)
        .bind(username)
        .bind(ip)
        .bind(user_agent)
        .bind(result)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn insert_operation_log(&self, entry: &OperationLogEntry) -> DomainResult<()> {
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        sqlx::query(
            "INSERT INTO operation_logs (id, user_id, username, module, action, method, url, params, ip, before_data, after_data, result, message, duration, biz_type, biz_id, actor_tool, request_id, project_id, import_file, import_rows, success_count, fail_count, error_file_url, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&entry.user_id)
        .bind(&entry.username)
        .bind(&entry.module)
        .bind(&entry.action)
        .bind(&entry.method)
        .bind(&entry.url)
        .bind(&entry.params)
        .bind(&entry.ip)
        .bind(&entry.before_data)
        .bind(&entry.after_data)
        .bind(&entry.result)
        .bind(&entry.message)
        .bind(entry.duration)
        .bind(&entry.biz_type)
        .bind(&entry.biz_id)
        .bind(&entry.actor_tool)
        .bind(&entry.request_id)
        .bind(&entry.project_id)
        .bind(&entry.import_file)
        .bind(entry.import_rows)
        .bind(entry.success_count)
        .bind(entry.fail_count)
        .bind(&entry.error_file_url)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn list_operation_logs(
        &self,
        filters: &Value,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<OperationLog>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM operation_logs WHERE 1=1");
        push_operation_log_filters(&mut cq, filters);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, user_id, username, module, action, method, url, params, ip, before_data, after_data, result, message, duration, biz_type, biz_id, actor_tool, request_id, project_id, import_file, import_rows, success_count, fail_count, error_file_url, created_at FROM operation_logs WHERE 1=1",
        );
        push_operation_log_filters(&mut q, filters);
        q.push(" ORDER BY created_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let list = rows
            .iter()
            .map(row_to_operation_log)
            .collect::<DomainResult<Vec<_>>>()?;
        Ok((list, total))
    }

    pub async fn list_login_logs(
        &self,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<LoginLog>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM login_logs WHERE 1=1");
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            cq.push(" AND username LIKE ");
            cq.push_bind(format!("%{}%", kw));
        }
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, user_id, username, ip, user_agent, result, created_at FROM login_logs WHERE 1=1",
        );
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push(" AND username LIKE ");
            q.push_bind(format!("%{}%", kw));
        }
        q.push(" ORDER BY created_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let list = rows
            .iter()
            .map(row_to_login_log)
            .collect::<DomainResult<Vec<_>>>()?;
        Ok((list, total))
    }

    pub async fn mcp_overview(&self) -> DomainResult<Value> {
        const WINDOW_DAYS: i64 = 30;
        const SAMPLE_LIMIT: i64 = 5000;
        let since_ms = now_ms() - WINDOW_DAYS * 24 * 3600 * 1000;
        let rows = sqlx::query(
            "SELECT actor_tool, result, duration, created_at FROM operation_logs
             WHERE actor_tool IS NOT NULL AND created_at >= ?
             ORDER BY created_at DESC LIMIT ?",
        )
        .bind(since_ms)
        .bind(SAMPLE_LIMIT)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        struct ToolAgg {
            calls: i64,
            failures: i64,
            duration_sum: i64,
            duration_count: i64,
            last_at: i64,
        }

        let mut by_tool: BTreeMap<String, ToolAgg> = BTreeMap::new();
        let mut total_failures = 0i64;

        for r in &rows {
            let tool: String = r.try_get("actor_tool").unwrap_or_default();
            if tool.is_empty() {
                continue;
            }
            let result: Option<String> = r.try_get("result").ok().flatten();
            let duration: Option<i64> = r.try_get("duration").ok().flatten();
            let created_at: i64 = r.try_get("created_at").unwrap_or(0);
            let is_fail = result.as_deref() == Some("FAIL");
            if is_fail {
                total_failures += 1;
            }
            let entry = by_tool.entry(tool).or_insert(ToolAgg {
                calls: 0,
                failures: 0,
                duration_sum: 0,
                duration_count: 0,
                last_at: 0,
            });
            entry.calls += 1;
            if is_fail {
                entry.failures += 1;
            }
            if let Some(d) = duration {
                entry.duration_sum += d;
                entry.duration_count += 1;
            }
            if created_at > entry.last_at {
                entry.last_at = created_at;
            }
        }

        let mut tools: Vec<Value> = by_tool
            .into_iter()
            .map(|(tool, t)| {
                let success_rate = if t.calls > 0 {
                    (((t.calls - t.failures) as f64 / t.calls as f64) * 100.0).round() as i64
                } else {
                    100
                };
                let avg_duration = if t.duration_count > 0 {
                    Some((t.duration_sum as f64 / t.duration_count as f64).round() as i64)
                } else {
                    None
                };
                json!({
                    "tool": tool,
                    "calls": t.calls,
                    "failures": t.failures,
                    "successRate": success_rate,
                    "avgDurationMs": avg_duration,
                    "lastAt": fmt_ms(t.last_at),
                })
            })
            .collect();
        tools.sort_by(|a, b| {
            let ca = a["calls"].as_i64().unwrap_or(0);
            let cb = b["calls"].as_i64().unwrap_or(0);
            cb.cmp(&ca)
        });

        Ok(json!({
            "windowDays": WINDOW_DAYS,
            "since": fmt_ms(since_ms),
            "sampled": rows.len(),
            "truncated": rows.len() >= SAMPLE_LIMIT as usize,
            "totals": {
                "calls": rows.len(),
                "failures": total_failures,
                "tools": tools.len(),
            },
            "tools": tools,
        }))
    }

    pub async fn mcp_calls(
        &self,
        tool: Option<&str>,
        result: Option<&str>,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<Value> {
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM operation_logs WHERE actor_tool IS NOT NULL");
        push_mcp_calls_filters(&mut cq, tool, result, keyword);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, created_at, actor_tool, username, method, url, result, duration, message, request_id
             FROM operation_logs WHERE actor_tool IS NOT NULL",
        );
        push_mcp_calls_filters(&mut q, tool, result, keyword);
        q.push(" ORDER BY created_at DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let list: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                let created: i64 = r.try_get("created_at").unwrap_or(0);
                json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "createdAt": fmt_ms(created),
                    "actorTool": r.try_get::<Option<String>, _>("actor_tool").ok().flatten(),
                    "username": r.try_get::<Option<String>, _>("username").ok().flatten(),
                    "method": r.try_get::<Option<String>, _>("method").ok().flatten(),
                    "url": r.try_get::<Option<String>, _>("url").ok().flatten(),
                    "result": r.try_get::<Option<String>, _>("result").ok().flatten(),
                    "duration": r.try_get::<Option<i64>, _>("duration").ok().flatten(),
                    "message": r.try_get::<Option<String>, _>("message").ok().flatten(),
                    "requestId": r.try_get::<Option<String>, _>("request_id").ok().flatten(),
                })
            })
            .collect();

        Ok(json!({
            "list": list,
            "total": total,
            "page": page,
            "pageSize": page_size,
        }))
    }
}

impl SystemRepo for LocalStore {
    async fn list_users(
        &self,
        keyword: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<UserView>, i64)> {
        self.list_users(keyword, status, page, page_size).await
    }

    async fn create_user(
        &self,
        input: &Value,
        operator_is_super_admin: bool,
    ) -> DomainResult<UserView> {
        self.create_user(input, operator_is_super_admin).await
    }

    async fn update_user(
        &self,
        id: &str,
        input: &Value,
        operator_is_super_admin: bool,
    ) -> DomainResult<UserView> {
        self.update_user(id, input, operator_is_super_admin).await
    }

    async fn remove_user(
        &self,
        id: &str,
        operator_is_super_admin: bool,
    ) -> DomainResult<bool> {
        self.remove_user(id, operator_is_super_admin).await
    }

    async fn reset_password(
        &self,
        id: &str,
        password: &str,
        operator_is_super_admin: bool,
    ) -> DomainResult<UserView> {
        self.reset_password(id, password, operator_is_super_admin).await
    }

    async fn list_roles(&self) -> DomainResult<Vec<Role>> {
        self.list_roles().await
    }

    async fn create_role(&self, input: &Value) -> DomainResult<Role> {
        self.create_role(input).await
    }

    async fn update_role(&self, id: &str, input: &Value) -> DomainResult<Role> {
        self.update_role(id, input).await
    }

    async fn remove_role(&self, id: &str) -> DomainResult<bool> {
        self.remove_role(id).await
    }

    async fn list_permissions(&self) -> DomainResult<Vec<Permission>> {
        self.list_permissions().await
    }

    async fn list_params(&self) -> DomainResult<Vec<SysParam>> {
        self.list_sys_params().await
    }

    async fn save_params(&self, items: &[Value]) -> DomainResult<Vec<SysParam>> {
        self.save_sys_params(items).await
    }

    async fn list_operation_logs(
        &self,
        filters: &Value,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<OperationLog>, i64)> {
        self.list_operation_logs(filters, page, page_size).await
    }

    async fn list_login_logs(
        &self,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<LoginLog>, i64)> {
        self.list_login_logs(keyword, page, page_size).await
    }
}

fn push_user_filters(q: &mut QueryBuilder<'_, Sqlite>, keyword: Option<&str>, status: Option<i64>) {
    if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let pat = format!("%{}%", kw);
        q.push(" AND (username LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR real_name LIKE ");
        q.push_bind(pat);
        q.push(")");
    }
    if let Some(st) = status {
        q.push(" AND status = ");
        q.push_bind(st);
    }
}

fn push_operation_log_filters(q: &mut QueryBuilder<'_, Sqlite>, filters: &Value) {
    let str_f = |k: &str| {
        filters
            .get(k)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    if let Some(v) = str_f("userId") {
        q.push(" AND user_id = ");
        q.push_bind(v);
    }
    if let Some(v) = str_f("module") {
        q.push(" AND module = ");
        q.push_bind(v);
    }
    if let Some(v) = str_f("action") {
        q.push(" AND action = ");
        q.push_bind(v);
    }
    if let Some(v) = str_f("result") {
        q.push(" AND result = ");
        q.push_bind(v);
    }
    if let Some(v) = str_f("bizType") {
        q.push(" AND biz_type = ");
        q.push_bind(v);
    }
    if let Some(v) = str_f("projectId") {
        q.push(" AND project_id = ");
        q.push_bind(v);
    }
    if let Some(actor) = str_f("actor") {
        if actor == "mcp" {
            q.push(" AND actor_tool IS NOT NULL");
        } else if actor == "human" {
            q.push(" AND actor_tool IS NULL");
        }
    }
    if let Some(v) = str_f("actorTool") {
        q.push(" AND actor_tool = ");
        q.push_bind(v);
    }
    if let Some(kw) = str_f("keyword") {
        let pat = format!("%{}%", kw);
        q.push(" AND (username LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR action LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR url LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR biz_id LIKE ");
        q.push_bind(pat);
        q.push(")");
    }
    if let Some(sd) = str_f("startDate").and_then(|s| parse_date_ms(&s, false)) {
        q.push(" AND created_at >= ");
        q.push_bind(sd);
    }
    if let Some(ed) = str_f("endDate").and_then(|s| parse_date_ms(&s, true)) {
        q.push(" AND created_at <= ");
        q.push_bind(ed);
    }
}

fn push_mcp_calls_filters(
    q: &mut QueryBuilder<'_, Sqlite>,
    tool: Option<&str>,
    result: Option<&str>,
    keyword: Option<&str>,
) {
    if let Some(t) = tool.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND actor_tool = ");
        q.push_bind(t.to_string());
    }
    if let Some(r) = result.map(|s| s.trim().to_ascii_uppercase()) {
        if r == "SUCCESS" || r == "FAIL" {
            q.push(" AND result = ");
            q.push_bind(r);
        }
    }
    if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let pat = format!("%{}%", kw);
        q.push(" AND (url LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR username LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR request_id LIKE ");
        q.push_bind(pat);
        q.push(")");
    }
}
