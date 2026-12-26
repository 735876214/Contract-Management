//! 云端系统管理（用户/角色/权限/参数/日志）与工作台看板原生 PG 接口。
//! 对齐原 NestJS `SystemService` 安全约束：禁止接口设置 `isSuperAdmin`、禁止接口授予 `SUPER_ADMIN` 角色、
//! 非超管禁止操作超管账号、改密/停用/重置口令自动 `tokenVersion + 1`、所有响应剥离 bcrypt `password`。

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::Json;
use chrono::{NaiveDateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use sqlx::{Postgres, QueryBuilder, Row};
use std::collections::HashMap;
use uuid::Uuid;

use crate::auth::{authenticate, request_id_from_headers, ApiError, AuthUser};
use crate::cloud::extra::{check_password_strength, ok};
use crate::cloud::guard::{api_err, assert_project_member, has_any_perm, write_operation_log};
use crate::cloud::schema::paginate;
use crate::AppState;

fn fmt_ts(v: Option<NaiveDateTime>) -> Value {
    v.map(|d| Value::String(d.and_utc().to_rfc3339_opts(SecondsFormat::Millis, true))).unwrap_or(Value::Null)
}

fn require_pool<'a>(state: &'a AppState, rid: Option<String>) -> Result<&'a sqlx::PgPool, ApiError> {
    state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid))
}

async fn require_perm(user: &AuthUser, codes: &[&str], pool: &sqlx::PgPool, action: &str, rid: Option<String>) -> Result<(), ApiError> {
    if has_any_perm(user, codes) {
        Ok(())
    } else {
        write_operation_log(pool, Some(user), "系统管理", action, "-", "-", None, None, rid.clone(), false, Some("无权限访问")).await;
        Err(api_err(StatusCode::FORBIDDEN, 1403, format!("无权限：{}", codes.join(" 或 ")), rid))
    }
}

/// 对齐 NestJS `stripPassword`：不返回 password 字段，并附带 roles 数组（含 role 详情）。
fn user_row_json(r: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": r.get::<String, _>("id"),
        "username": r.get::<String, _>("username"),
        "realName": r.try_get::<Option<String>, _>("realName").ok().flatten(),
        "phone": r.try_get::<Option<String>, _>("phone").ok().flatten(),
        "email": r.try_get::<Option<String>, _>("email").ok().flatten(),
        "status": r.get::<i32, _>("status"),
        "isSuperAdmin": r.get::<bool, _>("isSuperAdmin"),
        "tokenVersion": r.get::<i32, _>("tokenVersion"),
        "lastLoginAt": fmt_ts(r.try_get("lastLoginAt").ok().flatten()),
        "createdAt": fmt_ts(r.try_get("createdAt").ok().flatten()),
        "updatedAt": fmt_ts(r.try_get("updatedAt").ok().flatten()),
    })
}

async fn attach_user_roles(pool: &sqlx::PgPool, users: &mut [Value]) {
    if users.is_empty() { return; }
    let ids: Vec<String> = users.iter().filter_map(|u| u.get("id").and_then(|x| x.as_str()).map(str::to_owned)).collect();
    let rows = sqlx::query(
        r#"SELECT ur."userId", r.id, r.code, r.name, r.remark, r.status
           FROM "UserRole" ur JOIN "Role" r ON r.id = ur."roleId"
           WHERE ur."userId" = ANY($1)"#,
    )
    .bind(&ids).fetch_all(pool).await.unwrap_or_default();

    for u in users.iter_mut() {
        let uid = u.get("id").and_then(|x| x.as_str()).unwrap_or("").to_owned();
        let matched: Vec<Value> = rows.iter()
            .filter(|r| r.get::<String, _>("userId") == uid)
            .map(|r| json!({
                "roleId": r.get::<String, _>("id"),
                "role": {
                    "id": r.get::<String, _>("id"),
                    "code": r.get::<String, _>("code"),
                    "name": r.get::<String, _>("name"),
                    "remark": r.try_get::<Option<String>, _>("remark").ok().flatten(),
                    "status": r.get::<i32, _>("status"),
                }
            })).collect();
        let role_ids: Vec<Value> = matched.iter().map(|m| m["roleId"].clone()).collect();
        u["roles"] = Value::Array(matched);
        u["roleIds"] = Value::Array(role_ids);
    }
}

async fn assert_no_super_role_grant(pool: &sqlx::PgPool, role_ids: &[String], rid: Option<String>) -> Result<(), ApiError> {
    if role_ids.is_empty() { return Ok(()); }
    let has_super: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Role" WHERE id = ANY($1) AND code='SUPER_ADMIN')"#)
        .bind(role_ids).fetch_one(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("校验角色权限失败: {}", e), rid.clone()))?;
    if has_super {
        return Err(api_err(StatusCode::FORBIDDEN, 1403, "不允许通过接口授予超级管理员角色", rid));
    }
    Ok(())
}

async fn assert_can_operate_user(pool: &sqlx::PgPool, operator: &AuthUser, target_id: &str, rid: Option<String>) -> Result<(), ApiError> {
    let target_super: Option<bool> = sqlx::query_scalar(r#"SELECT "isSuperAdmin" FROM "User" WHERE id=$1"#)
        .bind(target_id).fetch_optional(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询目标用户失败: {}", e), rid.clone()))?;
    let Some(ts) = target_super else {
        return Err(api_err(StatusCode::NOT_FOUND, 1404, "用户不存在", rid));
    };
    if ts && !operator.is_super_admin {
        return Err(api_err(StatusCode::FORBIDDEN, 1403, "无权操作超级管理员账号", rid));
    }
    Ok(())
}

// ---------------- 用户管理 ----------------

pub async fn list_users(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    require_perm(&user, &["system:user"], pool, "查看用户", rid.clone()).await?;

    let (page, page_size, skip) = paginate(&query);
    let kw = query.get("keyword").map(|s| s.trim()).filter(|s| !s.is_empty());
    let st: Option<i32> = match query.get("status").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        None => None,
        Some(s) => Some(
            s.parse::<i32>()
                .map_err(|_| api_err(StatusCode::BAD_REQUEST, 1001, "status 参数必须为整数", rid.clone()))?,
        ),
    };
    let where_sql = format!(
        " WHERE 1=1{} {}",
        if kw.is_some() { r#" AND (username ILIKE $1 OR "realName" ILIKE $1)"# } else { "" },
        if st.is_some() { " AND status = $2" } else { " AND $2::int IS NULL" },
    );
    // 参数占位固定使用 $1（keyword，可空）和 $2（status，可空），避免动态序号复杂度
    let where_fixed = r#" WHERE 1=1 AND ($1::text IS NULL OR username ILIKE '%' || $1 || '%' OR "realName" ILIKE '%' || $1 || '%') AND ($2::int IS NULL OR status = $2)"#;
    let _ = where_sql;
    let total: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*)::bigint FROM \"User\"{}", where_fixed))
        .bind(kw).bind(st).fetch_one(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询用户总数失败: {}", e), rid.clone()))?;
    let rows = sqlx::query(&format!(
        "SELECT * FROM \"User\"{} ORDER BY \"createdAt\" DESC, id DESC LIMIT $3 OFFSET $4",
        where_fixed
    )).bind(kw).bind(st).bind(page_size).bind(skip).fetch_all(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询用户失败: {}", e), rid.clone()))?;
    let mut list: Vec<Value> = rows.iter().map(user_row_json).collect();
    attach_user_roles(pool, &mut list).await;
    Ok(ok(json!({ "list": list, "total": total, "page": page, "pageSize": page_size }), StatusCode::OK, rid))
}

pub async fn create_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::POST).await?;
    require_perm(&user, &["system:user"], pool, "新增用户", rid.clone()).await?;

    let username = body.get("username").and_then(|v| v.as_str()).unwrap_or("").trim();
    let real_name = body.get("realName").and_then(|v| v.as_str()).unwrap_or("").trim();
    let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
    if username.is_empty() { return Err(api_err(StatusCode::BAD_REQUEST, 1001, "用户名不能为空", rid)); }
    if let Some(w) = check_password_strength(password) { return Err(api_err(StatusCode::BAD_REQUEST, 1001, w, rid)); }

    let role_ids: Vec<String> = body.get("roleIds").and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    assert_no_super_role_grant(pool, &role_ids, rid.clone()).await?;

    let hash = bcrypt::hash(password, 10).map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("哈希失败: {}", e), rid.clone()))?;
    let id = Uuid::new_v4().to_string();
    let mut tx = pool.begin().await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("事务失败: {}", e), rid.clone()))?;
    let row = sqlx::query(
        r#"INSERT INTO "User" (id, username, password, "realName", phone, email, status, "isSuperAdmin", "tokenVersion", "createdAt", "updatedAt")
           VALUES ($1, $2, $3, $4, $5, $6, $7, false, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP) RETURNING *"#,
    )
    .bind(&id).bind(username).bind(&hash)
    .bind(if real_name.is_empty() { username } else { real_name })
    .bind(body.get("phone").and_then(|v| v.as_str()))
    .bind(body.get("email").and_then(|v| v.as_str()))
    .bind(body.get("status").and_then(|v| v.as_i64()).map(|n| n as i32).unwrap_or(1))
    .fetch_one(&mut *tx).await
    .map_err(|_| api_err(StatusCode::BAD_REQUEST, 1001, "用户名已存在或数据不合法", rid.clone()))?;
    for r in &role_ids {
        sqlx::query(r#"INSERT INTO "UserRole" (id, "userId", "roleId") SELECT $1, $2, $3 WHERE NOT EXISTS (SELECT 1 FROM "UserRole" WHERE "userId"=$2 AND "roleId"=$3)"#)
            .bind(Uuid::new_v4().to_string()).bind(&id).bind(r).execute(&mut *tx).await
            .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("分配角色失败: {}", e), rid.clone()))?;
    }
    tx.commit().await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("提交失败: {}", e), rid.clone()))?;
    write_operation_log(pool, Some(&user), "系统管理", "新增用户", "POST", "/api/system/users", Some(json!({"username": username})), None, rid.clone(), true, None).await;
    Ok(ok(user_row_json(&row), StatusCode::CREATED, rid))
}

pub async fn update_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::PUT).await?;
    require_perm(&user, &["system:user"], pool, "修改用户", rid.clone()).await?;
    assert_can_operate_user(pool, &user, &id, rid.clone()).await?;

    let new_status = body.get("status").and_then(|v| v.as_i64()).map(|n| n as i32);
    let mut tx = pool.begin().await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("开启事务失败: {}", e), rid.clone()))?;
    let updated = sqlx::query(
        r#"UPDATE "User" SET
              username = COALESCE(NULLIF(TRIM($2), ''), username),
              "realName" = COALESCE($3, "realName"),
              phone = COALESCE($4, phone),
              email = COALESCE($5, email),
              status = COALESCE($6, status),
              "tokenVersion" = "tokenVersion" + (CASE WHEN $6 = 0 THEN 1 ELSE 0 END),
              "updatedAt" = CURRENT_TIMESTAMP
           WHERE id=$1 RETURNING *"#,
    )
    .bind(&id)
    .bind(body.get("username").and_then(|v| v.as_str()))
    .bind(body.get("realName").and_then(|v| v.as_str()))
    .bind(body.get("phone").and_then(|v| v.as_str()))
    .bind(body.get("email").and_then(|v| v.as_str()))
    .bind(new_status)
    .fetch_optional(&mut *tx).await
    .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("更新用户失败: {}", e), rid.clone()))?
    .ok_or_else(|| api_err(StatusCode::NOT_FOUND, 1404, "用户不存在", rid.clone()))?;

    if let Some(arr) = body.get("roleIds").and_then(|v| v.as_array()) {
        let role_ids: Vec<String> = arr.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect();
        assert_no_super_role_grant(pool, &role_ids, rid.clone()).await?;
        sqlx::query(r#"DELETE FROM "UserRole" WHERE "userId"=$1"#)
            .bind(&id)
            .execute(&mut *tx)
            .await
            .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("更新用户角色失败: {}", e), rid.clone()))?;
        for r in &role_ids {
            sqlx::query(r#"INSERT INTO "UserRole" (id, "userId", "roleId") SELECT $1, $2, $3 WHERE NOT EXISTS (SELECT 1 FROM "UserRole" WHERE "userId"=$2 AND "roleId"=$3)"#)
                .bind(Uuid::new_v4().to_string()).bind(&id).bind(r)
                .execute(&mut *tx)
                .await
                .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("分配角色失败: {}", e), rid.clone()))?;
        }
    }
    tx.commit().await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("提交事务失败: {}", e), rid.clone()))?;
    write_operation_log(pool, Some(&user), "系统管理", "修改用户", "PUT", &format!("/api/system/users/{}", id), None, None, rid.clone(), true, None).await;
    Ok(ok(user_row_json(&updated), StatusCode::OK, rid))
}

pub async fn delete_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::DELETE).await?;
    require_perm(&user, &["system:user"], pool, "删除用户", rid.clone()).await?;
    assert_can_operate_user(pool, &user, &id, rid.clone()).await?;
    let mut tx = pool.begin().await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("开启事务失败: {}", e), rid.clone()))?;
    sqlx::query(r#"DELETE FROM "UserRole" WHERE "userId"=$1"#).bind(&id).execute(&mut *tx).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("清理用户角色失败: {}", e), rid.clone()))?;
    sqlx::query(r#"DELETE FROM "User" WHERE id=$1"#).bind(&id).execute(&mut *tx).await
        .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("删除用户失败: {}", e), rid.clone()))?;
    tx.commit().await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("提交删除事务失败: {}", e), rid.clone()))?;
    write_operation_log(pool, Some(&user), "系统管理", "删除用户", "DELETE", &format!("/api/system/users/{}", id), None, None, rid.clone(), true, None).await;
    Ok(ok(json!(true), StatusCode::OK, rid))
}

pub async fn reset_user_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::POST).await?;
    require_perm(&user, &["system:user"], pool, "重置密码", rid.clone()).await?;
    assert_can_operate_user(pool, &user, &id, rid.clone()).await?;
    let pw = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(w) = check_password_strength(pw) { return Err(api_err(StatusCode::BAD_REQUEST, 1001, w, rid)); }
    let hash = bcrypt::hash(pw, 10).map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("哈希失败: {}", e), rid.clone()))?;
    let row = sqlx::query(r#"UPDATE "User" SET password=$2, "tokenVersion"="tokenVersion"+1, "updatedAt"=CURRENT_TIMESTAMP WHERE id=$1 RETURNING *"#)
        .bind(&id).bind(&hash).fetch_optional(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("重置密码失败: {}", e), rid.clone()))?
        .ok_or_else(|| api_err(StatusCode::NOT_FOUND, 1404, "用户不存在", rid.clone()))?;
    write_operation_log(pool, Some(&user), "系统管理", "重置密码", "POST", &format!("/api/system/users/{}/reset-password", id), None, None, rid.clone(), true, None).await;
    Ok(ok(user_row_json(&row), StatusCode::OK, rid))
}

// ---------------- 角色与权限 ----------------

pub async fn list_roles(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    require_perm(&user, &["system:role", "system:user"], pool, "查看角色", rid.clone()).await?;

    let roles = sqlx::query(r#"SELECT * FROM "Role" ORDER BY "createdAt" DESC, id DESC"#).fetch_all(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询角色失败: {}", e), rid.clone()))?;
    let rps = sqlx::query(
        r#"SELECT rp."roleId", p.id, p.code, p.name, p.module
           FROM "RolePermission" rp JOIN "Permission" p ON p.id = rp."permissionId""#,
    ).fetch_all(pool).await.unwrap_or_default();

    let mut list = Vec::new();
    for r in &roles {
        let rid_s: String = r.get("id");
        let matched: Vec<&sqlx::postgres::PgRow> = rps.iter().filter(|x| x.get::<String, _>("roleId") == rid_s).collect();
        let perm_ids: Vec<Value> = matched.iter().map(|m| Value::String(m.get("id"))).collect();
        let perms: Vec<Value> = matched.iter().map(|m| json!({
            "permissionId": m.get::<String, _>("id"),
            "permission": {
                "id": m.get::<String, _>("id"),
                "code": m.get::<String, _>("code"),
                "name": m.get::<String, _>("name"),
                "module": m.get::<String, _>("module"),
            }
        })).collect();
        list.push(json!({
            "id": rid_s,
            "code": r.get::<String, _>("code"),
            "name": r.get::<String, _>("name"),
            "remark": r.try_get::<Option<String>, _>("remark").ok().flatten(),
            "status": r.get::<i32, _>("status"),
            "createdAt": fmt_ts(r.try_get("createdAt").ok().flatten()),
            "updatedAt": fmt_ts(r.try_get("updatedAt").ok().flatten()),
            "permissions": perms,
            "permissionIds": perm_ids,
        }));
    }
    Ok(ok(Value::Array(list), StatusCode::OK, rid))
}

pub async fn create_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::POST).await?;
    require_perm(&user, &["system:role", "system:user"], pool, "新增角色", rid.clone()).await?;
    let code = body.get("code").and_then(|v| v.as_str()).unwrap_or("").trim();
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
    if code.is_empty() || name.is_empty() { return Err(api_err(StatusCode::BAD_REQUEST, 1001, "角色编码和名称不能为空", rid)); }
    if code == "SUPER_ADMIN" && !user.is_super_admin { return Err(api_err(StatusCode::FORBIDDEN, 1403, "无权创建超级管理员角色", rid)); }
    let id = Uuid::new_v4().to_string();
    let mut tx = pool.begin().await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("开启事务失败: {}", e), rid.clone()))?;
    sqlx::query(r#"INSERT INTO "Role" (id, code, name, remark, status, "createdAt", "updatedAt") VALUES ($1,$2,$3,$4,1,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)"#)
        .bind(&id).bind(code).bind(name).bind(body.get("remark").and_then(|v| v.as_str()))
        .execute(&mut *tx).await.map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("创建角色失败: {}", e), rid.clone()))?;
    if let Some(arr) = body.get("permissionIds").and_then(|v| v.as_array()) {
        for pid in arr.iter().filter_map(|x| x.as_str()) {
            sqlx::query(r#"INSERT INTO "RolePermission" (id, "roleId", "permissionId") SELECT $1,$2,$3 WHERE NOT EXISTS (SELECT 1 FROM "RolePermission" WHERE "roleId"=$2 AND "permissionId"=$3)"#)
                .bind(Uuid::new_v4().to_string()).bind(&id).bind(pid).execute(&mut *tx).await
                .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("分配角色权限失败: {}", e), rid.clone()))?;
        }
    }
    tx.commit().await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("提交事务失败: {}", e), rid.clone()))?;
    Ok(ok(json!({"id": id, "code": code, "name": name}), StatusCode::CREATED, rid))
}

pub async fn update_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::PUT).await?;
    require_perm(&user, &["system:role", "system:user"], pool, "修改角色", rid.clone()).await?;
    let is_super_role: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Role" WHERE id=$1 AND code='SUPER_ADMIN')"#)
        .bind(&id).fetch_one(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询角色失败: {}", e), rid.clone()))?;
    if is_super_role && !user.is_super_admin {
        return Err(api_err(StatusCode::FORBIDDEN, 1403, "无权修改超级管理员角色", rid));
    }
    let mut tx = pool.begin().await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("开启事务失败: {}", e), rid.clone()))?;
    let upd = sqlx::query(
        r#"UPDATE "Role" SET name=COALESCE($2, name), remark=COALESCE($3, remark), status=COALESCE($4, status), "updatedAt"=CURRENT_TIMESTAMP WHERE id=$1"#,
    )
    .bind(&id).bind(body.get("name").and_then(|v| v.as_str())).bind(body.get("remark").and_then(|v| v.as_str()))
    .bind(body.get("status").and_then(|v| v.as_i64()).map(|n| n as i32)).execute(&mut *tx).await
        .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("修改角色失败: {}", e), rid.clone()))?;
    if upd.rows_affected() == 0 {
        return Err(api_err(StatusCode::NOT_FOUND, 1404, "角色不存在", rid));
    }
    if let Some(arr) = body.get("permissionIds").and_then(|v| v.as_array()) {
        sqlx::query(r#"DELETE FROM "RolePermission" WHERE "roleId"=$1"#).bind(&id).execute(&mut *tx).await
            .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("清空角色权限失败: {}", e), rid.clone()))?;
        for pid in arr.iter().filter_map(|x| x.as_str()) {
            sqlx::query(r#"INSERT INTO "RolePermission" (id, "roleId", "permissionId") SELECT $1,$2,$3 WHERE NOT EXISTS (SELECT 1 FROM "RolePermission" WHERE "roleId"=$2 AND "permissionId"=$3)"#)
                .bind(Uuid::new_v4().to_string()).bind(&id).bind(pid).execute(&mut *tx).await
                .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("分配角色权限失败: {}", e), rid.clone()))?;
        }
    }
    tx.commit().await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("提交修改角色事务失败: {}", e), rid.clone()))?;
    Ok(ok(json!({"id": id}), StatusCode::OK, rid))
}

pub async fn delete_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::DELETE).await?;
    require_perm(&user, &["system:role", "system:user"], pool, "删除角色", rid.clone()).await?;
    let is_super_role: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Role" WHERE id=$1 AND code='SUPER_ADMIN')"#)
        .bind(&id).fetch_one(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询角色失败: {}", e), rid.clone()))?;
    if is_super_role {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, "内置超级管理员角色不可删除", rid));
    }
    let mut tx = pool.begin().await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("开启事务失败: {}", e), rid.clone()))?;
    sqlx::query(r#"DELETE FROM "RolePermission" WHERE "roleId"=$1"#).bind(&id).execute(&mut *tx).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("清理角色权限失败: {}", e), rid.clone()))?;
    sqlx::query(r#"DELETE FROM "UserRole" WHERE "roleId"=$1"#).bind(&id).execute(&mut *tx).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("清理用户角色失败: {}", e), rid.clone()))?;
    let res = sqlx::query(r#"DELETE FROM "Role" WHERE id=$1"#).bind(&id).execute(&mut *tx).await
        .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("删除角色失败: {}", e), rid.clone()))?;
    if res.rows_affected() == 0 {
        return Err(api_err(StatusCode::NOT_FOUND, 1404, "角色不存在", rid));
    }
    tx.commit().await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("提交删除事务失败: {}", e), rid.clone()))?;
    Ok(ok(json!(true), StatusCode::OK, rid))
}

pub async fn list_permissions(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    require_perm(&user, &["system:role", "system:user"], pool, "查看权限", rid.clone()).await?;
    let rows = sqlx::query(r#"SELECT id, code, name, module FROM "Permission" ORDER BY module ASC, code ASC"#)
        .fetch_all(pool).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询权限失败: {}", e), rid.clone()))?;
    let list: Vec<Value> = rows.iter().map(|r| json!({
        "id": r.get::<String, _>("id"),
        "code": r.get::<String, _>("code"),
        "name": r.get::<String, _>("name"),
        "module": r.get::<String, _>("module"),
    })).collect();
    Ok(ok(Value::Array(list), StatusCode::OK, rid))
}

// ---------------- 系统参数与日志 ----------------

pub async fn list_params(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    require_perm(&user, &["system:config"], pool, "查看系统参数", rid.clone()).await?;
    let rows = sqlx::query(
        r#"SELECT id, key, value, remark, "updatedAt" FROM "SysParam"
           WHERE lower(key) NOT IN ('ai.apikey', 's3.secretkey', 's3_secret')
             AND lower(key) NOT LIKE '%secret%'
             AND lower(key) NOT LIKE '%password%'
             AND lower(key) NOT LIKE '%apikey%'
           ORDER BY key ASC"#,
    )
        .fetch_all(pool).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询参数失败: {}", e), rid.clone()))?;
    let list: Vec<Value> = rows.iter().map(|r| json!({
        "id": r.get::<String, _>("id"),
        "key": r.get::<String, _>("key"),
        "value": r.try_get::<Option<String>, _>("value").ok().flatten(),
        "remark": r.try_get::<Option<String>, _>("remark").ok().flatten(),
        "updatedAt": fmt_ts(r.try_get("updatedAt").ok().flatten()),
    })).collect();
    Ok(ok(Value::Array(list), StatusCode::OK, rid))
}

pub async fn save_params(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::PUT).await?;
    require_perm(&user, &["system:config"], pool, "保存系统参数", rid.clone()).await?;
    let Some(arr) = body.as_array() else {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, "请求体须为 [{key, value}] 数组", rid));
    };
    for item in arr {
        let Some(key) = item.get("key").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) else { continue };
        let lower = key.to_ascii_lowercase();
        if lower == "ai.apikey" || lower.contains("secret") || lower.contains("password") || lower.contains("apikey") {
            continue;
        } // 敏感参数不允许批量覆盖
        let value = match item.get("value") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        };
        sqlx::query(
            r#"INSERT INTO "SysParam" (id, key, value, "createdAt", "updatedAt") VALUES ($1, $2, $3, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
               ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, "updatedAt" = CURRENT_TIMESTAMP"#,
        ).bind(Uuid::new_v4().to_string()).bind(key).bind(value).execute(pool).await
            .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("保存参数 {} 失败: {}", key, e), rid.clone()))?;
    }
    write_operation_log(pool, Some(&user), "系统管理", "保存系统参数", "PUT", "/api/system/params", None, None, rid.clone(), true, None).await;
    list_params(State(state), headers).await
}

pub async fn list_operation_logs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    require_perm(&user, &["system:log", "system:user"], pool, "查看操作日志", rid.clone()).await?;
    let (page, page_size, skip) = paginate(&query);
    let kw = query.get("keyword").map(|s| s.trim()).filter(|s| !s.is_empty());
    let module = query.get("module").map(|s| s.trim()).filter(|s| !s.is_empty());
    let total: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*)::bigint FROM "OperationLog" WHERE ($1::text IS NULL OR username ILIKE '%'||$1||'%' OR action ILIKE '%'||$1||'%' OR url ILIKE '%'||$1||'%') AND ($2::text IS NULL OR module=$2)"#,
    ).bind(kw).bind(module).fetch_one(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询操作日志总数失败: {}", e), rid.clone()))?;
    let rows = sqlx::query(
        r#"SELECT * FROM "OperationLog" WHERE ($1::text IS NULL OR username ILIKE '%'||$1||'%' OR action ILIKE '%'||$1||'%' OR url ILIKE '%'||$1||'%') AND ($2::text IS NULL OR module=$2) ORDER BY "createdAt" DESC, id DESC LIMIT $3 OFFSET $4"#,
    ).bind(kw).bind(module).bind(page_size).bind(skip).fetch_all(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询操作日志失败: {}", e), rid.clone()))?;
    let list: Vec<Value> = rows.iter().map(|r| json!({
        "id": r.get::<String, _>("id"),
        "userId": r.try_get::<Option<String>, _>("userId").ok().flatten(),
        "username": r.try_get::<Option<String>, _>("username").ok().flatten(),
        "module": r.try_get::<Option<String>, _>("module").ok().flatten(),
        "action": r.try_get::<Option<String>, _>("action").ok().flatten(),
        "method": r.try_get::<Option<String>, _>("method").ok().flatten(),
        "url": r.try_get::<Option<String>, _>("url").ok().flatten(),
        "result": r.try_get::<Option<String>, _>("result").ok().flatten(),
        "message": r.try_get::<Option<String>, _>("message").ok().flatten(),
        "projectId": r.try_get::<Option<String>, _>("projectId").ok().flatten(),
        "createdAt": fmt_ts(r.try_get("createdAt").ok().flatten()),
    })).collect();
    Ok(ok(json!({"list": list, "total": total, "page": page, "pageSize": page_size}), StatusCode::OK, rid))
}

pub async fn list_login_logs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    require_perm(&user, &["system:log", "system:user"], pool, "查看登录日志", rid.clone()).await?;
    let (page, page_size, skip) = paginate(&query);
    let kw = query.get("keyword").map(|s| s.trim()).filter(|s| !s.is_empty());
    let total: i64 = sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "LoginLog" WHERE ($1::text IS NULL OR username ILIKE '%'||$1||'%')"#)
        .bind(kw).fetch_one(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询登录日志总数失败: {}", e), rid.clone()))?;
    let rows = sqlx::query(
        r#"SELECT * FROM "LoginLog" WHERE ($1::text IS NULL OR username ILIKE '%'||$1||'%') ORDER BY "createdAt" DESC, id DESC LIMIT $2 OFFSET $3"#,
    ).bind(kw).bind(page_size).bind(skip).fetch_all(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询登录日志失败: {}", e), rid.clone()))?;
    let list: Vec<Value> = rows.iter().map(|r| json!({
        "id": r.get::<String, _>("id"),
        "userId": r.try_get::<Option<String>, _>("userId").ok().flatten(),
        "username": r.try_get::<Option<String>, _>("username").ok().flatten(),
        "ip": r.try_get::<Option<String>, _>("ip").ok().flatten(),
        "result": r.try_get::<Option<String>, _>("result").ok().flatten(),
        "createdAt": fmt_ts(r.try_get("createdAt").ok().flatten()),
    })).collect();
    Ok(ok(json!({"list": list, "total": total, "page": page, "pageSize": page_size}), StatusCode::OK, rid))
}

// ---------------- 工作台看板（`dashboard:view` + 项目上下文校验） ----------------

async fn dashboard_pid(pool: &sqlx::PgPool, user: &AuthUser, headers: &HeaderMap, query: &HashMap<String, String>, rid: Option<String>) -> Result<String, ApiError> {
    if !user.has_permission("dashboard:view") {
        return Err(api_err(StatusCode::FORBIDDEN, 1403, "无权限：dashboard:view", rid));
    }
    let pid = headers.get("x-project-id").and_then(|v| v.to_str().ok()).map(str::trim).filter(|s| !s.is_empty())
        .or_else(|| query.get("projectId").map(|s| s.trim()).filter(|s| !s.is_empty()));
    let Some(p) = pid else {
        return Err(api_err(StatusCode::BAD_REQUEST, 1412, "缺少项目上下文 projectId", rid));
    };
    assert_project_member(pool, user, p, rid).await?;
    Ok(p.to_owned())
}

fn round4(n: f64) -> f64 { (n * 10000.0).round() / 10000.0 }

pub async fn dashboard_overview(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    let pid = dashboard_pid(pool, &user, &headers, &query, rid.clone()).await?;

    let row = sqlx::query(
        r#"
        SELECT
          (SELECT COUNT(*)::bigint FROM "Contract" WHERE "projectId"=$1) AS contract_count,
          (SELECT COUNT(*)::bigint FROM "Contract" WHERE "projectId"=$1 AND "parentContractId" IS NULL) AS chain_count,
          (SELECT COUNT(*)::bigint FROM "Contract" WHERE "projectId"=$1 AND "parentContractId" IS NOT NULL) AS supplement_count,
          (SELECT COALESCE(SUM(CASE WHEN "parentContractId" IS NULL THEN amount ELSE COALESCE("changeAmount", 0) END), 0)::float8 FROM "Contract" WHERE "projectId"=$1) AS contract_amount,
          (SELECT COUNT(*)::bigint FROM "Settlement" WHERE "projectId"=$1) AS settlement_count,
          (SELECT COUNT(*)::bigint FROM "Contract" WHERE "projectId"=$1 AND "execStatus"='EXECUTING') AS executing_count,
          (SELECT COALESCE(SUM(amount), 0)::float8 FROM "Settlement" WHERE "projectId"=$1) AS settle_amount,
          (SELECT COALESCE(SUM(amount), 0)::float8 FROM "PaymentRecord" WHERE "projectId"=$1) AS paid_amount,
          (SELECT COALESCE(SUM("amountWithTax"), 0)::float8 FROM "Invoice" WHERE "projectId"=$1) AS invoice_amount
        "#,
    ).bind(&pid).fetch_one(pool).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询看板概览失败: {}", e), rid.clone()))?;

    Ok(ok(json!({
        "contractCount": row.get::<i64, _>("contract_count"),
        "contractChainCount": row.get::<i64, _>("chain_count"),
        "supplementCount": row.get::<i64, _>("supplement_count"),
        "contractAmount": round4(row.get::<f64, _>("contract_amount")),
        "settleAmount": round4(row.get::<f64, _>("settle_amount")),
        "paidAmount": round4(row.get::<f64, _>("paid_amount")),
        "invoiceAmount": round4(row.get::<f64, _>("invoice_amount")),
        "settlementCount": row.get::<i64, _>("settlement_count"),
        "executingCount": row.get::<i64, _>("executing_count"),
    }), StatusCode::OK, rid))
}

pub async fn dashboard_trend(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    let pid = dashboard_pid(pool, &user, &headers, &query, rid.clone()).await?;
    let rows = sqlx::query(
        r#"
        WITH months AS (
          SELECT to_char(generate_series(date_trunc('month', CURRENT_DATE) - interval '11 months', date_trunc('month', CURRENT_DATE), interval '1 month'), 'YYYY-MM') AS m
        )
        SELECT m.m AS month,
          COALESCE((SELECT SUM(amount)::float8 FROM "Settlement" WHERE "projectId"=$1 AND to_char("createdAt", 'YYYY-MM')=m.m), 0) AS settle_amount,
          COALESCE((SELECT SUM(amount)::float8 FROM "PaymentRecord" WHERE "projectId"=$1 AND to_char("createdAt", 'YYYY-MM')=m.m), 0) AS paid_amount
        FROM months m ORDER BY m.m ASC
        "#,
    ).bind(&pid).fetch_all(pool).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询趋势失败: {}", e), rid.clone()))?;
    let list: Vec<Value> = rows.iter().map(|r| json!({
        "month": r.get::<String, _>("month"),
        "settleAmount": round4(r.get::<f64, _>("settle_amount")),
        "paidAmount": round4(r.get::<f64, _>("paid_amount")),
    })).collect();
    Ok(ok(Value::Array(list), StatusCode::OK, rid))
}

pub async fn dashboard_contract_type(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    let pid = dashboard_pid(pool, &user, &headers, &query, rid.clone()).await?;
    let rows = sqlx::query(
        r#"SELECT COALESCE("typeCode", 'OTHER') AS type_code, COUNT(*)::bigint AS cnt,
                  COUNT(DISTINCT COALESCE("parentContractId", id))::bigint AS chain_cnt,
                  COALESCE(SUM(CASE WHEN "parentContractId" IS NULL THEN amount ELSE COALESCE("changeAmount", 0) END), 0)::float8 AS amount
           FROM "Contract" WHERE "projectId"=$1 GROUP BY COALESCE("typeCode", 'OTHER') ORDER BY amount DESC"#,
    ).bind(&pid).fetch_all(pool).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询合同类型分布失败: {}", e), rid.clone()))?;
    let list: Vec<Value> = rows.iter().map(|r| json!({
        "typeCode": r.get::<String, _>("type_code"),
        "count": r.get::<i64, _>("cnt"),
        "chainCount": r.get::<i64, _>("chain_cnt"),
        "amount": round4(r.get::<f64, _>("amount")),
    })).collect();
    Ok(ok(Value::Array(list), StatusCode::OK, rid))
}

pub async fn dashboard_invoice_stats(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    let pid = dashboard_pid(pool, &user, &headers, &query, rid.clone()).await?;
    let by_type_rows = sqlx::query(
        r#"SELECT COALESCE("typeCode", 'OTHER') AS tc, COUNT(*)::bigint AS cnt, COALESCE(SUM("amountWithTax"), 0)::float8 AS amt
           FROM "Invoice" WHERE "projectId"=$1 GROUP BY COALESCE("typeCode", 'OTHER')"#,
    ).bind(&pid).fetch_all(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询发票类型统计失败: {}", e), rid.clone()))?;
    let by_status_rows = sqlx::query(
        r#"SELECT COALESCE("statusCode", 'NORMAL') AS sc, COUNT(*)::bigint AS cnt
           FROM "Invoice" WHERE "projectId"=$1 GROUP BY COALESCE("statusCode", 'NORMAL')"#,
    ).bind(&pid).fetch_all(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询发票状态统计失败: {}", e), rid.clone()))?;

    let by_type: Vec<Value> = by_type_rows.iter().map(|r| json!({
        "typeCode": r.get::<String, _>("tc"),
        "count": r.get::<i64, _>("cnt"),
        "amount": round4(r.get::<f64, _>("amt")),
    })).collect();
    let by_status: Vec<Value> = by_status_rows.iter().map(|r| json!({
        "statusCode": r.get::<String, _>("sc"),
        "count": r.get::<i64, _>("cnt"),
    })).collect();
    Ok(ok(json!({ "byType": by_type, "byStatus": by_status }), StatusCode::OK, rid))
}

pub async fn dashboard_reminders(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    let pid = dashboard_pid(pool, &user, &headers, &query, rid.clone()).await?;
    let rows = sqlx::query(
        r#"SELECT id, "invoiceNo", COALESCE(issuer, '') AS issuer, "amountWithTax"::text AS amt
           FROM "Invoice" WHERE "projectId"=$1 AND "reviewStatus" IS DISTINCT FROM 'APPROVED' ORDER BY "createdAt" DESC LIMIT 10"#,
    ).bind(&pid).fetch_all(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询待办提醒失败: {}", e), rid.clone()))?;
    let pending: Vec<Value> = rows.iter().map(|r| json!({
        "id": r.get::<String, _>("id"),
        "invoiceNo": r.try_get::<Option<String>, _>("invoiceNo").ok().flatten().unwrap_or_default(),
        "issuer": r.get::<String, _>("issuer"),
        "amountWithTax": r.try_get::<Option<String>, _>("amt").ok().flatten().unwrap_or_else(|| "0".into()),
    })).collect();
    Ok(ok(json!({
        "pendingInvoices": pending,
        "amountAlerts": [],
        "amountAlertTotal": 0,
        "paymentRatioAlerts": [],
        "paymentRatioAlertTotal": 0,
    }), StatusCode::OK, rid))
}

pub async fn dashboard_todos(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    let _pid = dashboard_pid(pool, &user, &headers, &query, rid.clone()).await?;
    Ok(ok(json!({
        "generatedAt": Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
        "total": 0,
        "groups": [],
    }), StatusCode::OK, rid))
}

/// 项目成员管理（对齐 NestJS `POST /projects/:id/members` / `DELETE /projects/:id/members/:userId`）。
pub async fn add_project_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::POST).await?;
    let uid = body.get("userId").and_then(|v| v.as_str()).unwrap_or("").trim();
    if uid.is_empty() { return Err(api_err(StatusCode::BAD_REQUEST, 1001, "userId 不能为空", rid)); }
    let role_code = body.get("roleCode").and_then(|v| v.as_str()).unwrap_or("MEMBER").trim();
    if !matches!(role_code, "OWNER" | "ADMIN" | "MEMBER" | "VIEWER") {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, "非法项目角色 roleCode", rid));
    }

    if !user.is_super_admin {
        if !user.has_permission("project:edit") {
            return Err(api_err(StatusCode::FORBIDDEN, 1403, "无权限：project:edit", rid));
        }
        assert_project_member(pool, &user, &id, rid.clone()).await?;
        let actor_role: Option<String> = sqlx::query_scalar(
            r#"SELECT "roleCode" FROM "ProjectMember" WHERE "projectId"=$1 AND "userId"=$2"#,
        )
        .bind(&id)
        .bind(&user.user_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询成员角色失败: {}", e), rid.clone()))?;
        let actor_role = actor_role.unwrap_or_default();
        if !matches!(actor_role.as_str(), "OWNER" | "ADMIN") {
            return Err(api_err(StatusCode::FORBIDDEN, 1403, "仅项目管理员(OWNER/ADMIN)可维护项目成员", rid));
        }
        if role_code == "OWNER" && actor_role != "OWNER" {
            return Err(api_err(StatusCode::FORBIDDEN, 1403, "仅项目 OWNER 可授予 OWNER 角色", rid));
        }
        let target_role: Option<String> = sqlx::query_scalar(
            r#"SELECT "roleCode" FROM "ProjectMember" WHERE "projectId"=$1 AND "userId"=$2"#,
        )
        .bind(&id)
        .bind(uid)
        .fetch_optional(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询目标成员角色失败: {}", e), rid.clone()))?;
        if target_role.as_deref() == Some("OWNER") && actor_role != "OWNER" {
            return Err(api_err(StatusCode::FORBIDDEN, 1403, "无权变更项目 OWNER 的角色", rid));
        }
    }

    sqlx::query(
        r#"INSERT INTO "ProjectMember" (id, "projectId", "userId", "roleCode", "createdAt") VALUES ($1, $2, $3, $4, CURRENT_TIMESTAMP) ON CONFLICT ("projectId", "userId") DO UPDATE SET "roleCode"=EXCLUDED."roleCode""#,
    ).bind(Uuid::new_v4().to_string()).bind(&id).bind(uid).bind(role_code).execute(pool).await
        .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("添加成员失败: {}", e), rid.clone()))?;
    let uid_s = uid.to_owned();
    let role_code_s = role_code.to_owned();
    write_operation_log(pool, Some(&user), "Project", "添加项目成员", "POST", &format!("/api/projects/{}/members", id), Some(body), Some(&id), rid.clone(), true, None).await;
    Ok(ok(json!({"projectId": id, "userId": uid_s, "roleCode": role_code_s}), StatusCode::CREATED, rid))
}

pub async fn remove_project_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, user_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = require_pool(&state, rid.clone())?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::DELETE).await?;
    let target_role: Option<String> = sqlx::query_scalar(
        r#"SELECT "roleCode" FROM "ProjectMember" WHERE "projectId"=$1 AND "userId"=$2"#,
    )
    .bind(&id)
    .bind(&user_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询目标成员失败: {}", e), rid.clone()))?;
    let Some(target_role) = target_role else {
        return Err(api_err(StatusCode::NOT_FOUND, 1404, "项目成员不存在", rid));
    };

    if !user.is_super_admin {
        if !user.has_permission("project:edit") {
            return Err(api_err(StatusCode::FORBIDDEN, 1403, "无权限：project:edit", rid));
        }
        assert_project_member(pool, &user, &id, rid.clone()).await?;
        let actor_role: Option<String> = sqlx::query_scalar(
            r#"SELECT "roleCode" FROM "ProjectMember" WHERE "projectId"=$1 AND "userId"=$2"#,
        )
        .bind(&id)
        .bind(&user.user_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询操作者角色失败: {}", e), rid.clone()))?;
        let actor_role = actor_role.unwrap_or_default();
        if !matches!(actor_role.as_str(), "OWNER" | "ADMIN") {
            return Err(api_err(StatusCode::FORBIDDEN, 1403, "仅项目管理员(OWNER/ADMIN)可移除项目成员", rid));
        }
        if target_role == "OWNER" && actor_role != "OWNER" {
            return Err(api_err(StatusCode::FORBIDDEN, 1403, "无权移除项目 OWNER", rid));
        }
    }

    let total_members: i64 = sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "ProjectMember" WHERE "projectId"=$1"#)
        .bind(&id)
        .fetch_one(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("统计项目成员失败: {}", e), rid.clone()))?;
    if total_members <= 1 {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, "不可移除项目最后一名成员", rid));
    }
    if target_role == "OWNER" {
        let owner_cnt: i64 = sqlx::query_scalar(
            r#"SELECT COUNT(*)::bigint FROM "ProjectMember" WHERE "projectId"=$1 AND "roleCode"='OWNER'"#,
        )
        .bind(&id)
        .fetch_one(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("统计项目 OWNER 失败: {}", e), rid.clone()))?;
        if owner_cnt <= 1 {
            return Err(api_err(StatusCode::BAD_REQUEST, 1001, "不可移除项目最后一名 OWNER", rid));
        }
    }

    let res = sqlx::query(r#"DELETE FROM "ProjectMember" WHERE "projectId"=$1 AND "userId"=$2"#)
        .bind(&id).bind(&user_id).execute(pool).await
        .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("移除成员失败: {}", e), rid.clone()))?;
    if res.rows_affected() == 0 {
        return Err(api_err(StatusCode::NOT_FOUND, 1404, "项目成员不存在", rid));
    }
    write_operation_log(pool, Some(&user), "Project", "移除项目成员", "DELETE", &format!("/api/projects/{}/members/{}", id, user_id), None, Some(&id), rid.clone(), true, None).await;
    Ok(ok(json!(true), StatusCode::OK, rid))
}

pub fn _unused_qb(_q: QueryBuilder<Postgres>) {}
