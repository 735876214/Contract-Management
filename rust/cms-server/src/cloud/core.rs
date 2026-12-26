//! 云端核心模块（认证 / 菜单 / 项目 / 供应商 / 字典基础查询），直接走 Prisma PostgreSQL 原生表，
//! 响应信封与 HTTP 状态码（NestJS `POST` 默认 201）严格对齐 NestJS。

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{NaiveDateTime, SecondsFormat, Utc};
use serde_json::{json, Map, Value};
use sqlx::{Postgres, QueryBuilder, Row};
use std::collections::HashMap;

use crate::auth::{authenticate, request_id_from_headers, ApiError};
use crate::AppState;

fn ok_json(value: Value, rid: Option<String>) -> Value {
    let mut m = Map::new();
    m.insert("code".into(), json!(0));
    m.insert("data".into(), value);
    m.insert("message".into(), json!("ok"));
    m.insert("timestamp".into(), json!(Utc::now().timestamp_millis()));
    if let Some(r) = rid {
        m.insert("requestId".into(), json!(r));
    }
    Value::Object(m)
}

fn ok_resp(status: StatusCode, value: Value, rid: Option<String>) -> Response {
    (status, Json(ok_json(value, rid))).into_response()
}

fn api_err(status: StatusCode, code: i32, msg: impl Into<String>, rid: Option<String>) -> ApiError {
    ApiError::new(status, code, msg, rid)
}

pub async fn cloud_health(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let rid = request_id_from_headers(&headers);
    let db_ok = match &state.pool {
        Some(p) => sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(p).await.is_ok(),
        None => false,
    };
    ok_resp(
        if db_ok { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE },
        json!({
            "status": if db_ok { "ok" } else { "down" },
            "db": if db_ok { "up" } else { "down" },
            "dbLatencyMs": 1,
            "redis": "off",
            "redisBackend": "memory",
            "uptimeSec": 0,
        }),
        rid,
    )
}

fn fmt_ts(dt: Option<NaiveDateTime>) -> Value {
    match dt {
        Some(d) => json!(d.and_utc().to_rfc3339_opts(SecondsFormat::Millis, true)),
        None => Value::Null,
    }
}

fn paginate(query: &HashMap<String, String>, max_page_size: i64) -> Result<(i64, i64, i64), ApiError> {
    let raw_page = query.get("page").and_then(|s| s.parse::<f64>().ok()).unwrap_or(1.0).floor();
    let page = if raw_page.is_finite() && raw_page >= 1.0 { raw_page as i64 } else { 1 };
    if page > 1_000_000 {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, "分页页码过大", None));
    }
    let raw_ps = query.get("pageSize").and_then(|s| s.parse::<f64>().ok()).unwrap_or(20.0);
    let page_size = if raw_ps.is_finite() && raw_ps > 0.0 {
        (raw_ps.floor() as i64).min(max_page_size).max(1)
    } else {
        20
    };
    Ok((page, page_size, (page - 1) * page_size))
}

async fn require_pool<'a>(state: &'a AppState, rid: Option<String>) -> Result<&'a sqlx::postgres::PgPool, ApiError> {
    state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置（DATABASE_URL）", rid))
}

async fn get_permissions(pool: &sqlx::postgres::PgPool, user_id: &str, is_super: bool, rid: Option<String>) -> Result<Vec<String>, ApiError> {
    if is_super {
        return Ok(sqlx::query(r#"SELECT code FROM "Permission""#)
            .fetch_all(pool)
            .await
            .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询权限失败: {}", e), rid.clone()))?
            .into_iter()
            .filter_map(|r| r.try_get::<String, _>("code").ok())
            .collect());
    }
    Ok(sqlx::query(
        r#"SELECT DISTINCT p.code FROM "UserRole" ur
           JOIN "Role" r ON r."id" = ur."roleId"
           JOIN "RolePermission" rp ON rp."roleId" = r."id"
           JOIN "Permission" p ON p.id = rp."permissionId"
           WHERE ur."userId" = $1 AND r."status" = 1"#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询用户权限失败: {}", e), rid.clone()))?
    .into_iter()
    .filter_map(|r| r.try_get::<String, _>("code").ok())
    .collect())
}

fn row_to_project_full(r: &sqlx::postgres::PgRow) -> Value {
    let cols_str = |k: &str| r.try_get::<Option<String>, _>(k).unwrap_or(None);
    let num_val = |k: &str| -> Value {
        if let Ok(v) = r.try_get::<Option<f64>, _>(k) {
            return v.map(|n| json!(n)).unwrap_or(Value::Null);
        }
        if let Ok(v) = r.try_get::<Option<f64>, _>(format!("{}Float", k).as_str()) {
            return v.map(|n| json!(n)).unwrap_or(Value::Null);
        }
        Value::Null
    };
    json!({
        "id": r.try_get::<String, _>("id").unwrap_or_default(),
        "code": cols_str("code"),
        "name": cols_str("name"),
        "nameAbbr": cols_str("nameAbbr"),
        "codeAbbr": cols_str("codeAbbr"),
        "branchCompany": cols_str("branchCompany"),
        "branchCompanyAbbr": cols_str("branchCompanyAbbr"),
        "undertaker": cols_str("undertaker"),
        "packageLeader": cols_str("packageLeader"),
        "projectManager": cols_str("projectManager"),
        "selfContractAmount": num_val("selfContractAmount"),
        "industryType": cols_str("industryType"),
        "provinceCity": cols_str("provinceCity"),
        "siteLocation": cols_str("siteLocation"),
        "projectAddress": cols_str("projectAddress"),
        "materialOrigin": cols_str("materialOrigin"),
        "status": cols_str("status"),
        "description": cols_str("description"),
        "settlementStartDate": fmt_ts(r.try_get("settlementStartDate").ok()),
        "startDate": fmt_ts(r.try_get("startDate").ok()),
        "endDate": fmt_ts(r.try_get("endDate").ok()),
        "managerId": cols_str("managerId"),
        "createdAt": fmt_ts(r.try_get("createdAt").ok()),
        "version": r.try_get::<i32, _>("version").unwrap_or(0),
        "updatedAt": fmt_ts(r.try_get("updatedAt").ok()),
    })
}

const PROJECT_SELECT: &str = r#"SELECT id, code, name, "nameAbbr", "codeAbbr", "branchCompany", "branchCompanyAbbr",
    undertaker, "packageLeader", "projectManager", "selfContractAmount"::float8 AS "selfContractAmount",
    "industryType", "provinceCity", "siteLocation", "projectAddress", "materialOrigin", status, description,
    "settlementStartDate", "startDate", "endDate", "managerId", "createdAt", version, "updatedAt" FROM "Project""#;

async fn load_user_projects(pool: &sqlx::postgres::PgPool, user_id: &str, is_super: bool, rid: Option<String>) -> Result<Vec<Value>, ApiError> {
    let rows = if is_super {
        sqlx::query(r#"SELECT p.*, p."selfContractAmount"::float8 AS "selfContractAmountFloat", 'ADMIN'::text AS "roleCode" FROM "Project" p ORDER BY p."createdAt" ASC"#)
            .fetch_all(pool)
            .await
            .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询项目列表失败: {}", e), rid.clone()))?
    } else {
        sqlx::query(
            r#"SELECT p.*, p."selfContractAmount"::float8 AS "selfContractAmountFloat", pm."roleCode" AS "roleCode" FROM "ProjectMember" pm
               JOIN "Project" p ON p.id = pm."projectId"
               WHERE pm."userId" = $1 ORDER BY pm."createdAt" ASC"#,
        )
        .bind(user_id)
        .fetch_all(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询用户项目失败: {}", e), rid.clone()))?
    };
    Ok(rows.iter()
        .map(|r| {
            let mut v = row_to_project_full(r);
            v["roleCode"] = json!(r.try_get::<Option<String>, _>("roleCode").unwrap_or(Some("MEMBER".into())));
            v
        })
        .collect())
}

/// 登录防爆破（内存滑动窗口：同一 username+IP 15 分钟内失败 5 次锁定 15 分钟）。
fn login_attempts() -> &'static std::sync::Mutex<std::collections::HashMap<String, Vec<i64>>> {
    static MAP: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Vec<i64>>>> = std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn trust_proxy_headers() -> bool {
    matches!(
        std::env::var("CMS_TRUST_PROXY").as_deref(),
        Ok("1") | Ok("true") | Ok("TRUE")
    )
}

fn client_ip_of(headers: &HeaderMap) -> String {
    if !trust_proxy_headers() {
        return "local".into();
    }
    headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            headers
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.split(',').rev().map(str::trim).find(|x| !x.is_empty()))
                .map(str::to_string)
        })
        .unwrap_or_else(|| "local".into())
}

fn check_login_throttle(key: &str, ip_key: &str) -> bool {
    let now = Utc::now().timestamp();
    let window = 15 * 60;
    let mut guard = login_attempts().lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() > 10_000 {
        guard.retain(|_, ts| {
            ts.retain(|t| now - *t < window);
            !ts.is_empty()
        });
    }
    let user_ip_ok = {
        let entry = guard.entry(key.to_owned()).or_default();
        entry.retain(|t| now - *t < window);
        entry.len() < 5
    };
    let ip_ok = if ip_key == "ip:local" {
        true
    } else {
        let entry = guard.entry(ip_key.to_owned()).or_default();
        entry.retain(|t| now - *t < window);
        entry.len() < 30
    };
    user_ip_ok && ip_ok
}

fn record_login_fail(key: &str, user_key: &str) {
    let now = Utc::now().timestamp();
    let window = 15 * 60;
    let mut g = login_attempts().lock().unwrap_or_else(|e| e.into_inner());
    if g.len() > 20_000 {
        g.retain(|_, ts| {
            ts.retain(|t| now - *t < window);
            !ts.is_empty()
        });
        if g.len() > 20_000 {
            let mut by_age: Vec<(String, i64)> = g
                .iter()
                .map(|(k, ts)| (k.clone(), ts.iter().copied().max().unwrap_or(0)))
                .collect();
            by_age.sort_by_key(|(_, t)| *t);
            let drop_count = g.len() - 15_000;
            for (k, _) in by_age.into_iter().take(drop_count) {
                g.remove(&k);
            }
        }
    }
    g.entry(key.to_owned()).or_default().push(now);
    g.entry(user_key.to_owned()).or_default().push(now);
}

fn clear_login_fail(key: &str, user_key: &str) {
    let mut g = login_attempts().lock().unwrap_or_else(|e| e.into_inner());
    g.remove(key);
    g.remove(user_key);
}

async fn write_login_log(pool: &sqlx::postgres::PgPool, user_id: Option<&str>, username: &str, ip: &str, result: &str) {
    let id = uuid::Uuid::new_v4().to_string();
    let _ = sqlx::query(
        r#"INSERT INTO "LoginLog" (id, "userId", username, ip, result, "createdAt") VALUES ($1, $2, $3, $4, $5, CURRENT_TIMESTAMP)"#,
    )
    .bind(&id).bind(user_id).bind(username).bind(ip).bind(result)
    .execute(pool).await;
}

pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let username = body.get("username").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if username.is_empty() {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, "用户名不能为空", rid));
    }
    if password.is_empty() {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, "密码不能为空", rid));
    }
    let ip = client_ip_of(&headers);
    let user_throttle_key = format!("ip:{}", ip);
    let throttle_key = format!("{}|{}", username.to_lowercase(), ip);
    if !check_login_throttle(&throttle_key, &user_throttle_key) {
        if let Ok(pool) = require_pool(&state, rid.clone()).await {
            write_login_log(pool, None, &username, &ip, "THROTTLED").await;
        }
        return Err(api_err(StatusCode::TOO_MANY_REQUESTS, 1429, "登录失败次数过多，请 15 分钟后再试", rid));
    }

    let pool = require_pool(&state, rid.clone()).await?;
    let row = sqlx::query(r#"SELECT id, username, password, "realName", status, "isSuperAdmin", "tokenVersion" FROM "User" WHERE username = $1"#)
        .bind(&username)
        .fetch_optional(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询用户失败: {}", e), rid.clone()))?;

    let Some(row) = row else {
        record_login_fail(&throttle_key, &user_throttle_key);
        write_login_log(pool, None, &username, &ip, "FAIL").await;
        return Err(api_err(StatusCode::UNAUTHORIZED, 1401, "用户名或密码错误", rid));
    };
    let hash: String = row.get("password");
    if !bcrypt::verify(&password, &hash).unwrap_or(false) {
        record_login_fail(&throttle_key, &user_throttle_key);
        write_login_log(pool, row.try_get::<String, _>("id").ok().as_deref(), &username, &ip, "FAIL").await;
        return Err(api_err(StatusCode::UNAUTHORIZED, 1401, "用户名或密码错误", rid));
    }
    let status: i32 = row.get("status");
    if status != 1 {
        write_login_log(pool, row.try_get::<String, _>("id").ok().as_deref(), &username, &ip, "DISABLED").await;
        return Err(api_err(StatusCode::UNAUTHORIZED, 1401, "账号已停用", rid));
    }
    clear_login_fail(&throttle_key, &user_throttle_key);
    let uid: String = row.get("id");
    write_login_log(pool, Some(&uid), &username, &ip, "SUCCESS").await;
    let uname: String = row.get("username");
    let real_name: String = row.get("realName");
    let is_super: bool = row.get("isSuperAdmin");
    let tv: i32 = row.get("tokenVersion");

    let perms = get_permissions(pool, &uid, is_super, rid.clone()).await?;
    let projects = load_user_projects(pool, &uid, is_super, rid.clone()).await?;
    let now = Utc::now().naive_utc();
    let _ = sqlx::query(r#"UPDATE "User" SET "lastLoginAt" = $1 WHERE id = $2"#).bind(now).bind(&uid).execute(pool).await;

    let Some(jwt_secret) = state.jwt_secret.as_deref().filter(|s| !s.is_empty()) else {
        return Err(api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "JWT_SECRET 未配置", rid));
    };
    let token = crate::auth::sign_jwt_hs256(
        &crate::auth::JwtClaims {
            sub: uid.clone(),
            username: Some(uname.clone()),
            tv: Some(tv as i64),
            exp: Some(Utc::now().timestamp() + 7 * 24 * 3600),
        },
        jwt_secret,
    );

    let payload = json!({
        "token": token,
        "user": { "id": uid, "username": uname, "realName": real_name, "isSuperAdmin": is_super, "permissions": perms },
        "projects": projects,
    });

    let mut res = ok_resp(StatusCode::CREATED, payload, rid);
    let cookie = format!(
        "cms_token={}; Max-Age=604800; Path=/; Expires={}; HttpOnly; SameSite=Lax{}",
        token,
        (Utc::now() + chrono::Duration::days(7)).format("%a, %d %b %Y %H:%M:%S GMT"),
        if is_https_request(&headers) { "; Secure" } else { "" }
    );
    if let Ok(hv) = axum::http::HeaderValue::from_str(&cookie) {
        res.headers_mut().append(axum::http::header::SET_COOKIE, hv);
    }
    Ok(res)
}

fn is_https_request(headers: &HeaderMap) -> bool {
    if let Ok(mode) = std::env::var("CMS_COOKIE_SECURE") {
        if mode.eq_ignore_ascii_case("true") {
            return true;
        }
        if mode.eq_ignore_ascii_case("false") {
            return false;
        }
    }
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}

pub async fn profile(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    let pool = require_pool(&state, rid.clone()).await?;
    let row = sqlx::query(
        r#"SELECT id, username, "realName", phone, email, status, "isSuperAdmin", "tokenVersion", "lastLoginAt", "createdAt", "updatedAt"
           FROM "User" WHERE id = $1"#,
    )
    .bind(&user.user_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询用户失败: {}", e), rid.clone()))?
    .ok_or_else(|| api_err(StatusCode::UNAUTHORIZED, 1401, "用户不存在", rid.clone()))?;

    let roles = sqlx::query(
        r#"SELECT r.id, r.code, r.name, r.remark, r.status, r."createdAt", r."updatedAt"
           FROM "UserRole" ur JOIN "Role" r ON r.id = ur."roleId" WHERE ur."userId" = $1"#,
    )
    .bind(&user.user_id)
    .fetch_all(pool)
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询用户角色失败: {}", e), rid.clone()))?
    .into_iter()
    .map(|r| json!({
        "id": r.try_get::<String, _>("id").unwrap_or_default(),
        "code": r.try_get::<String, _>("code").unwrap_or_default(),
        "name": r.try_get::<String, _>("name").unwrap_or_default(),
        "remark": r.try_get::<Option<String>, _>("remark").unwrap_or(None),
        "status": r.try_get::<i32, _>("status").unwrap_or(1),
    }))
    .collect::<Vec<_>>();

    let perms = get_permissions(pool, &user.user_id, user.is_super_admin, rid.clone()).await?;
    let projects = load_user_projects(pool, &user.user_id, user.is_super_admin, rid.clone()).await?;
    let param_rows = sqlx::query(r#"SELECT key, value FROM "SysParam""#)
        .fetch_all(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询系统参数失败: {}", e), rid.clone()))?;
    let mut params = Map::new();
    for pr in param_rows {
        let k: String = pr.try_get("key").unwrap_or_default();
        let lower = k.to_ascii_lowercase();
        if lower == "ai.apikey" || lower.contains("secret") || lower.contains("password") || lower.contains("apikey") {
            continue;
        }
        if let Ok(Some(v)) = pr.try_get::<Option<String>, _>("value") {
            params.insert(k, json!(v));
        }
    }

    Ok(ok_resp(
        StatusCode::OK,
        json!({
            "id": row.get::<String, _>("id"),
            "username": row.get::<String, _>("username"),
            "realName": row.get::<String, _>("realName"),
            "phone": row.try_get::<Option<String>, _>("phone").unwrap_or(None),
            "email": row.try_get::<Option<String>, _>("email").unwrap_or(None),
            "status": row.get::<i32, _>("status"),
            "isSuperAdmin": row.get::<bool, _>("isSuperAdmin"),
            "tokenVersion": row.get::<i32, _>("tokenVersion"),
            "lastLoginAt": fmt_ts(row.try_get("lastLoginAt").ok()),
            "createdAt": fmt_ts(row.try_get("createdAt").ok()),
            "updatedAt": fmt_ts(row.try_get("updatedAt").ok()),
            "roles": roles,
            "permissions": perms,
            "projects": projects,
            "params": params,
        }),
        rid,
    ))
}

pub async fn file_session(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let _ = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    let token = crate::auth::extract_token(&headers, &Method::GET).unwrap_or_default();
    let mut res = ok_resp(StatusCode::OK, json!({ "ok": !token.is_empty() }), rid);
    if !token.is_empty() {
        let secure_attr = if is_https_request(&headers) { "; Secure" } else { "" };
        let cookie = format!(
            "cms_token={}; Max-Age=604800; Path=/; Expires={}; HttpOnly; SameSite=Lax{}",
            token,
            (Utc::now() + chrono::Duration::days(7)).format("%a, %d %b %Y %H:%M:%S GMT"),
            secure_attr
        );
        if let Ok(hv) = axum::http::HeaderValue::from_str(&cookie) {
            res.headers_mut().append(axum::http::header::SET_COOKIE, hv);
        }
    }
    Ok(res)
}

pub async fn logout(headers: HeaderMap) -> Response {
    let rid = request_id_from_headers(&headers);
    let mut res = ok_resp(StatusCode::CREATED, Value::Bool(true), rid);
    if let Ok(hv) = axum::http::HeaderValue::from_str("cms_token=; Max-Age=0; Path=/; HttpOnly; SameSite=Lax") {
        res.headers_mut().append(axum::http::header::SET_COOKIE, hv);
    }
    res
}

pub async fn menu(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let _ = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    Ok(ok_resp(StatusCode::OK, serde_json::from_str(include_str!("menu.json")).unwrap_or(json!([])), rid))
}

pub async fn list_projects_cloud(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    if !user.has_permission("project:view") {
        return Err(api_err(StatusCode::FORBIDDEN, 1403, "无权限：project:view", rid));
    }
    let pool = require_pool(&state, rid.clone()).await?;
    let (page, page_size, skip) = paginate(&query, 500).map_err(|e| ApiError { request_id: rid.clone(), ..e })?;

    let mut cq: QueryBuilder<Postgres> = QueryBuilder::new(r#"SELECT COUNT(*)::bigint AS c FROM "Project" WHERE 1=1"#);
    let mut lq: QueryBuilder<Postgres> = QueryBuilder::new(&format!(r#"SELECT *, "selfContractAmount"::float8 AS "selfContractAmountFloat" FROM "Project" WHERE 1=1"#));
    for qb in [&mut cq, &mut lq] {
        if !user.is_super_admin {
            qb.push(r#" AND EXISTS (SELECT 1 FROM "ProjectMember" pm WHERE pm."projectId" = "Project".id AND pm."userId" = "#);
            qb.push_bind(user.user_id.clone());
            qb.push(")");
        }
        if let Some(kw) = query.get("keyword").filter(|s| !s.is_empty()) {
            qb.push(r#" AND (name ILIKE "#);
            qb.push_bind(format!("%{}%", kw));
            qb.push(r#" OR code ILIKE "#);
            qb.push_bind(format!("%{}%", kw));
            qb.push(")");
        }
        if let Some(st) = query.get("status").filter(|s| !s.is_empty()) {
            qb.push(r#" AND status = "#);
            qb.push_bind(st.clone());
        }
    }
    let total: i64 = cq.build_query_scalar::<i64>().fetch_one(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询项目总数失败: {}", e), rid.clone()))?;
    lq.push(r#" ORDER BY "createdAt" DESC, id DESC LIMIT "#);
    lq.push_bind(page_size);
    lq.push(" OFFSET ");
    lq.push_bind(skip);
    let rows = lq.build().fetch_all(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询项目列表失败: {}", e), rid.clone()))?;
    let mut list: Vec<Value> = rows.iter().map(row_to_project_full).collect();
    if !list.is_empty() {
        let ids: Vec<String> = list.iter().filter_map(|p| p.get("id").and_then(|v| v.as_str()).map(|s| s.to_string())).collect();
        let mrows = sqlx::query(
            r#"SELECT pm.id, pm."projectId", pm."userId", pm."roleCode", pm."createdAt",
                      u.id AS uid, u."realName", u.username
               FROM "ProjectMember" pm JOIN "User" u ON u.id = pm."userId"
               WHERE pm."projectId" = ANY($1)"#,
        )
        .bind(&ids[..])
        .fetch_all(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询项目成员失败: {}", e), rid.clone()))?;
        for p in &mut list {
            let pid = p.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let members: Vec<Value> = mrows.iter().filter(|m| m.try_get::<String, _>("projectId").unwrap_or_default() == pid).map(|m| json!({
                "id": m.get::<String, _>("id"),
                "projectId": m.get::<String, _>("projectId"),
                "userId": m.get::<String, _>("userId"),
                "roleCode": m.get::<String, _>("roleCode"),
                "createdAt": fmt_ts(m.try_get("createdAt").ok()),
                "user": {
                    "id": m.get::<String, _>("uid"),
                    "realName": m.get::<String, _>("realName"),
                    "username": m.get::<String, _>("username"),
                }
            })).collect();
            p["members"] = json!(members);
        }
    }

    Ok(ok_resp(
        StatusCode::OK,
        json!({ "list": list, "total": total, "page": page, "pageSize": page_size }),
        rid,
    ))
}

pub async fn get_project_cloud(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    if !user.has_permission("project:view") {
        return Err(api_err(StatusCode::FORBIDDEN, 1403, "无权限：project:view", rid));
    }
    let pool = require_pool(&state, rid.clone()).await?;
    let row = sqlx::query(r#"SELECT *, "selfContractAmount"::float8 AS "selfContractAmountFloat" FROM "Project" WHERE id = $1"#)
        .bind(&id)
        .fetch_optional(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询项目失败: {}", e), rid.clone()))?
        .ok_or_else(|| api_err(StatusCode::NOT_FOUND, 1410, "项目不存在", rid.clone()))?;
    if !user.is_super_admin {
        let is_member: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "ProjectMember" WHERE "projectId"=$1 AND "userId"=$2)"#)
            .bind(&id)
            .bind(&user.user_id)
            .fetch_one(pool)
            .await
            .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("校验项目成员失败: {}", e), rid.clone()))?;
        if !is_member {
            return Err(api_err(StatusCode::FORBIDDEN, 1411, "无权访问该项目", rid));
        }
    }
    let mut out = row_to_project_full(&row);
    let mrows = sqlx::query(
        r#"SELECT pm.id, pm."projectId", pm."userId", pm."roleCode", pm."createdAt",
                  u.id AS uid, u."realName", u.username, u.phone
           FROM "ProjectMember" pm JOIN "User" u ON u.id = pm."userId"
           WHERE pm."projectId" = $1"#,
    )
    .bind(&id)
    .fetch_all(pool)
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询项目成员失败: {}", e), rid.clone()))?;
    let members: Vec<Value> = mrows.iter().map(|m| json!({
        "id": m.get::<String, _>("id"),
        "projectId": m.get::<String, _>("projectId"),
        "userId": m.get::<String, _>("userId"),
        "roleCode": m.get::<String, _>("roleCode"),
        "createdAt": fmt_ts(m.try_get("createdAt").ok()),
        "user": {
            "id": m.get::<String, _>("uid"),
            "realName": m.get::<String, _>("realName"),
            "username": m.get::<String, _>("username"),
            "phone": m.try_get::<Option<String>, _>("phone").unwrap_or(None),
        }
    })).collect();
    out["members"] = json!(members);
    Ok(ok_resp(StatusCode::OK, out, rid))
}
pub async fn create_project_cloud(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::POST).await?;
    if !user.has_permission("project:edit") {
        return Err(api_err(StatusCode::FORBIDDEN, 1403, "无权限：project:edit", rid));
    }
    let pool = require_pool(&state, rid.clone()).await?;
    let code = body.get("code").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if code.is_empty() {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, "项目编码不能为空", rid));
    }
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if name.is_empty() {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, "项目名称不能为空", rid));
    }
    let dup: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Project" WHERE code=$1)"#)
        .bind(&code)
        .fetch_one(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("校验项目编码失败: {}", e), rid.clone()))?;
    if dup {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, "项目编码已存在", rid));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let now = Utc::now().naive_utc();
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).map(|x| x.to_string());
    let amount: Option<f64> = match body.get("selfContractAmount") {
        None | Some(Value::Null) => None,
        Some(v) if v.as_str().map(|s| s.trim().is_empty()).unwrap_or(false) => None,
        Some(v) => {
            let f = v
                .as_f64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
                .filter(|x| x.is_finite())
                .ok_or_else(|| api_err(StatusCode::BAD_REQUEST, 1001, "字段 selfContractAmount 需为有效数值", rid.clone()))?;
            Some(f)
        }
    };
    let mut tx = pool.begin().await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("开启事务失败: {}", e), rid.clone()))?;
    sqlx::query(
        r#"INSERT INTO "Project" (id, code, name, "nameAbbr", "codeAbbr", description, "selfContractAmount", status, "createdAt", "updatedAt")
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$9)"#,
    )
    .bind(&id)
    .bind(code)
    .bind(name)
    .bind(s("nameAbbr"))
    .bind(s("codeAbbr"))
    .bind(s("description"))
    .bind(amount)
    .bind(s("status"))
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("创建项目失败: {}", e), rid.clone()))?;
    sqlx::query(
        r#"INSERT INTO "ProjectMember" (id, "projectId", "userId", "roleCode", "createdAt")
           SELECT $1, $2, $3, 'OWNER', $4
           WHERE NOT EXISTS (SELECT 1 FROM "ProjectMember" WHERE "projectId"=$2 AND "userId"=$3)"#,
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(&id)
    .bind(&user.user_id)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("写入项目成员失败: {}", e), rid.clone()))?;
    tx.commit().await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("提交项目创建失败: {}", e), rid.clone()))?;

    let row = sqlx::query(&format!("{} WHERE id = $1", PROJECT_SELECT))
        .bind(&id)
        .fetch_one(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("读取新项目失败: {}", e), rid.clone()))?;
    Ok(ok_resp(StatusCode::CREATED, row_to_project_full(&row), rid))
}
