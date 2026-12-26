//! 云端补齐的高频业务原生 PG 接口：字典下拉与维护、通知已读/未读数、修改个人密码、项目安全更新、合同台账。

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{NaiveDateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use sqlx::{Postgres, QueryBuilder, Row};
use std::collections::HashMap;

use crate::auth::{authenticate, request_id_from_headers, ApiError};
use crate::cloud::generic_mutate::update_project_safe;
use crate::cloud::guard::{api_err, assert_project_member, has_any_perm, write_operation_log};
use crate::AppState;

pub fn ok(data: Value, status: StatusCode, rid: Option<String>) -> Response {
    (status, Json(json!({
        "code": 0,
        "data": data,
        "message": "ok",
        "timestamp": Utc::now().timestamp_millis(),
        "requestId": rid,
    })))
        .into_response()
}

pub fn check_dict_perm(user: &crate::auth::AuthUser, edit: bool, rid: Option<String>) -> Result<(), ApiError> {
    let ok_perm = if edit {
        has_any_perm(user, &["dict:edit", "system:config"])
    } else {
        has_any_perm(user, &["dict:view", "system:config"])
    };
    if ok_perm {
        Ok(())
    } else {
        Err(api_err(StatusCode::FORBIDDEN, 1403, if edit { "无权限：dict:edit" } else { "无权限：dict:view" }, rid))
    }
}

fn dict_item_to_option(r: &sqlx::postgres::PgRow) -> Value {
    json!({
        "value": r.try_get::<String, _>("itemCode").unwrap_or_default(),
        "label": r.try_get::<String, _>("itemName").unwrap_or_default(),
        "color": r.try_get::<Option<String>, _>("color").ok().flatten(),
        "extField1": r.try_get::<Option<String>, _>("extField1").ok().flatten(),
    })
}

/// GET /api/dict/options?types=a,b → { a: [...], b: [...] }
pub async fn dict_options_batch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    check_dict_perm(&user, false, rid.clone())?;
    let pool = state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid.clone()))?;

    let codes: Vec<String> = query.get("types").map(|s| s.as_str()).unwrap_or("")
        .split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
    let mut result = serde_json::Map::new();
    if codes.is_empty() {
        return Ok(ok(Value::Object(result), StatusCode::OK, rid));
    }
    let rows = sqlx::query(
        r#"SELECT "typeCode", "itemCode", "itemName", color, "extField1"
           FROM "DictItem" WHERE "typeCode" = ANY($1) AND status = 1
           ORDER BY "sortOrder" ASC, "itemCode" ASC"#,
    )
    .bind(&codes)
    .fetch_all(pool)
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询字典下拉失败: {}", e), rid.clone()))?;

    for c in &codes {
        result.insert(c.clone(), Value::Array(Vec::new()));
    }
    for r in &rows {
        let tc: String = r.get("typeCode");
        if let Some(arr) = result.get_mut(&tc).and_then(|v| v.as_array_mut()) {
            arr.push(dict_item_to_option(r));
        }
    }
    Ok(ok(Value::Object(result), StatusCode::OK, rid))
}

/// GET /api/dict/options/:typeCode?extValue=...
pub async fn dict_options_one(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(type_code): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    check_dict_perm(&user, false, rid.clone())?;
    let pool = state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid.clone()))?;

    let ext = query.get("extValue").map(|s| s.trim()).filter(|s| !s.is_empty());
    let rows = if let Some(e) = ext {
        sqlx::query(
            r#"SELECT "typeCode", "itemCode", "itemName", color, "extField1" FROM "DictItem"
               WHERE "typeCode"=$1 AND status=1 AND ("extField1"=$2 OR "extField1" IS NULL OR "extField1"='')
               ORDER BY "sortOrder" ASC, "itemCode" ASC"#,
        ).bind(&type_code).bind(e).fetch_all(pool).await
    } else {
        sqlx::query(
            r#"SELECT "typeCode", "itemCode", "itemName", color, "extField1" FROM "DictItem"
               WHERE "typeCode"=$1 AND status=1 ORDER BY "sortOrder" ASC, "itemCode" ASC"#,
        ).bind(&type_code).fetch_all(pool).await
    }.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询字典下拉失败: {}", e), rid.clone()))?;

    let list: Vec<Value> = rows.iter().map(dict_item_to_option).collect();
    Ok(ok(Value::Array(list), StatusCode::OK, rid))
}

pub async fn update_dict_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::PUT).await?;
    check_dict_perm(&user, true, rid.clone())?;
    let pool = state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid.clone()))?;
    let row = sqlx::query(
        r#"UPDATE "DictItem" SET
              "itemName" = COALESCE($2, "itemName"),
              color = COALESCE($3, color),
              "sortOrder" = COALESCE($4, "sortOrder"),
              remark = COALESCE($5, remark),
              status = COALESCE($6, status),
              "updatedAt" = CURRENT_TIMESTAMP
           WHERE id=$1 RETURNING *"#,
    )
    .bind(&id)
    .bind(body.get("itemName").and_then(|v| v.as_str()))
    .bind(body.get("color").and_then(|v| v.as_str()))
    .bind(body.get("sortOrder").and_then(|v| v.as_i64()).map(|n| n as i32))
    .bind(body.get("remark").and_then(|v| v.as_str()))
    .bind(body.get("status").and_then(|v| v.as_i64()).map(|n| n as i32))
    .fetch_optional(pool).await
    .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("更新字典项失败: {}", e), rid.clone()))?
    .ok_or_else(|| api_err(StatusCode::NOT_FOUND, 1404, "字典项不存在", rid.clone()))?;
    Ok(ok(dict_item_to_value(&row), StatusCode::OK, rid))
}

fn dict_item_to_value(r: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": r.get::<String, _>("id"),
        "typeCode": r.get::<String, _>("typeCode"),
        "itemCode": r.get::<String, _>("itemCode"),
        "itemName": r.get::<String, _>("itemName"),
        "sortOrder": r.get::<i32, _>("sortOrder"),
        "status": r.get::<i32, _>("status"),
        "color": r.try_get::<Option<String>, _>("color").ok().flatten(),
        "remark": r.try_get::<Option<String>, _>("remark").ok().flatten(),
        "extField1": r.try_get::<Option<String>, _>("extField1").ok().flatten(),
    })
}

pub async fn update_dict_type(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::PUT).await?;
    check_dict_perm(&user, true, rid.clone())?;
    let pool = state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid.clone()))?;
    let row = sqlx::query(
        r#"UPDATE "DictType" SET
              name = COALESCE($2, name),
              remark = COALESCE($3, remark),
              sort = COALESCE($4, sort),
              status = COALESCE($5, status),
              "updatedAt" = CURRENT_TIMESTAMP
           WHERE id=$1 RETURNING id, code, name, remark, sort, status"#,
    )
    .bind(&id)
    .bind(body.get("name").and_then(|v| v.as_str()))
    .bind(body.get("remark").and_then(|v| v.as_str()))
    .bind(body.get("sort").and_then(|v| v.as_i64()).map(|n| n as i32))
    .bind(body.get("status").and_then(|v| v.as_i64()).map(|n| n as i32))
    .fetch_optional(pool).await
    .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("更新字典类型失败: {}", e), rid.clone()))?
    .ok_or_else(|| api_err(StatusCode::NOT_FOUND, 1404, "字典类型不存在", rid.clone()))?;
    Ok(ok(json!({
        "id": row.get::<String, _>("id"),
        "code": row.get::<String, _>("code"),
        "name": row.get::<String, _>("name"),
        "remark": row.try_get::<Option<String>, _>("remark").ok().flatten(),
        "sort": row.get::<i32, _>("sort"),
        "status": row.get::<i32, _>("status"),
    }), StatusCode::OK, rid))
}

/// 更新字典类型/字典项通用 PUT（不绕过 RBAC；字典无 projectId 全局共享）。
pub async fn delete_dict_type(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::DELETE).await?;
    check_dict_perm(&user, true, rid.clone())?;
    let pool = state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid.clone()))?;
    let exists_items: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "DictItem" WHERE "typeCode" = (SELECT code FROM "DictType" WHERE id=$1))"#)
        .bind(&id).fetch_one(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("检查字典项失败: {}", e), rid.clone()))?;
    if exists_items {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, "字典类型下存在字典项，不可删除", rid));
    }
    let res = sqlx::query(r#"DELETE FROM "DictType" WHERE id=$1"#).bind(&id).execute(pool).await
        .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("删除字典类型失败: {}", e), rid.clone()))?;
    if res.rows_affected() == 0 {
        return Err(api_err(StatusCode::NOT_FOUND, 1404, "字典类型不存在", rid));
    }
    Ok(ok(json!(true), StatusCode::OK, rid))
}

pub async fn delete_dict_item(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::DELETE).await?;
    check_dict_perm(&user, true, rid.clone())?;
    let pool = state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid.clone()))?;
    let res = sqlx::query(r#"DELETE FROM "DictItem" WHERE id=$1"#).bind(&id).execute(pool).await
        .map_err(|e| api_err(StatusCode::BAD_REQUEST, 1001, format!("删除字典项失败: {}", e), rid.clone()))?;
    if res.rows_affected() == 0 {
        return Err(api_err(StatusCode::NOT_FOUND, 1404, "字典项不存在", rid));
    }
    Ok(ok(json!(true), StatusCode::OK, rid))
}

/// GET /api/notifications/unread-count → { count: number }（仅当前用户）
pub async fn notification_unread_count(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    let pool = state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid.clone()))?;
    let n: i64 = sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "Notification" WHERE "userId"=$1 AND "isRead"=false"#)
        .bind(&user.user_id).fetch_one(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询未读通知数失败: {}", e), rid.clone()))?;
    Ok(ok(json!({ "count": n }), StatusCode::OK, rid))
}

/// POST /api/notifications/:id/read（仅可标记自己的通知）
pub async fn notification_read(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::POST).await?;
    let pool = state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid.clone()))?;
    let row = sqlx::query(
        r#"UPDATE "Notification" SET "isRead"=true WHERE id=$1 AND "userId"=$2
           RETURNING id, title, content, "bizType", "bizId", "isRead", "createdAt""#,
    )
    .bind(&id).bind(&user.user_id).fetch_optional(pool).await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("标记已读失败: {}", e), rid.clone()))?
    .ok_or_else(|| api_err(StatusCode::NOT_FOUND, 1404, "通知不存在", rid.clone()))?;
    let created: Option<NaiveDateTime> = row.try_get("createdAt").ok().flatten();
    Ok(ok(json!({
        "id": row.get::<String, _>("id"),
        "title": row.get::<String, _>("title"),
        "content": row.try_get::<Option<String>, _>("content").ok().flatten(),
        "bizType": row.try_get::<Option<String>, _>("bizType").ok().flatten(),
        "bizId": row.try_get::<Option<String>, _>("bizId").ok().flatten(),
        "isRead": true,
        "createdAt": created.map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()),
    }), StatusCode::OK, rid))
}

/// POST /api/notifications/read-all
pub async fn notification_read_all(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::POST).await?;
    let pool = state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid.clone()))?;
    sqlx::query(r#"UPDATE "Notification" SET "isRead"=true WHERE "userId"=$1"#)
        .bind(&user.user_id).execute(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("全部标记已读失败: {}", e), rid.clone()))?;
    Ok(ok(json!(true), StatusCode::OK, rid))
}

/// 口令强度校验（长度 8-128 + 字母与数字 + 非高频弱口令）。
pub fn check_password_strength(pw: &str) -> Option<String> {
    if pw.is_empty() { return Some("密码不能为空".into()); }
    if pw.chars().count() < 8 { return Some("密码长度不能少于 8 位".into()); }
    if pw.chars().count() > 128 { return Some("密码长度不能超过 128 位".into()); }
    if !pw.chars().any(|c| c.is_ascii_alphabetic()) { return Some("密码需包含字母（不能是纯数字）".into()); }
    if !pw.chars().any(|c| c.is_ascii_digit()) { return Some("密码需包含数字".into()); }
    let lower = pw.to_lowercase();
    let weak = ["admin123", "admin1234", "admin@123", "password", "password1", "password123", "qwerty123", "12345678", "cms12345", "welcome1", "letmein1"];
    if weak.contains(&lower.as_str()) {
        return Some("这是常见弱口令，请换一个".into());
    }
    None
}

/// POST /api/auth/password：校验原密码、改密并 `tokenVersion+1` 失效所有旧 token。
pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::POST).await?;
    let pool = state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid.clone()))?;
    let old_pw = body.get("oldPassword").and_then(|v| v.as_str()).unwrap_or("");
    let new_pw = body.get("newPassword").and_then(|v| v.as_str()).unwrap_or("");

    let hash: Option<String> = sqlx::query_scalar(r#"SELECT password FROM "User" WHERE id=$1"#)
        .bind(&user.user_id).fetch_optional(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询用户信息失败: {}", e), rid.clone()))?;
    let Some(hash) = hash else {
        return Err(api_err(StatusCode::NOT_FOUND, 1404, "用户不存在", rid));
    };
    let ok_old = bcrypt::verify(old_pw, &hash).unwrap_or(false);
    if !ok_old {
        return Err(api_err(StatusCode::FORBIDDEN, 1403, "原密码不正确", rid));
    }
    if let Some(weak) = check_password_strength(new_pw) {
        return Err(api_err(StatusCode::BAD_REQUEST, 1001, weak, rid));
    }
    let new_hash = bcrypt::hash(new_pw, 10).map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("哈希失败: {}", e), rid.clone()))?;
    sqlx::query(r#"UPDATE "User" SET password=$2, "tokenVersion"="tokenVersion"+1, "updatedAt"=CURRENT_TIMESTAMP WHERE id=$1"#)
        .bind(&user.user_id).bind(&new_hash).execute(pool).await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("更新密码失败: {}", e), rid.clone()))?;
    write_operation_log(pool, Some(&user), "认证", "修改密码", "POST", "/api/auth/password", None, None, rid.clone(), true, None).await;
    Ok(ok(json!(true), StatusCode::OK, rid))
}

/// PUT /api/projects/:id（安全行级鉴权 + 乐观锁）
pub async fn put_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let pool = state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid.clone()))?;
    let user = authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::PUT).await?;
    let obj = body.as_object().cloned().unwrap_or_default();
    Ok(update_project_safe(pool, &user, &headers, &id, &obj).await)
}

/// 通用合同台账/列表补充接口 `/ledger/contracts`：按项目过滤（校验成员身份）。
pub async fn ledger_contracts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    if !user.has_permission("ledger:view") && !user.has_permission("contract:view") {
        return Err(api_err(StatusCode::FORBIDDEN, 1403, "无权限：ledger:view", rid));
    }
    let pool = state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid.clone()))?;
    let pid = headers.get("x-project-id").and_then(|v| v.to_str().ok()).map(str::trim).filter(|s| !s.is_empty())
        .or_else(|| query.get("projectId").map(|s| s.trim()).filter(|s| !s.is_empty()));
    if let Some(p) = pid {
        assert_project_member(pool, &user, p, rid.clone()).await?;
    }
    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"SELECT c.id, c."projectId", c.code, c.name, c."typeCode", c."supplierId", c."signDate",
                  c.amount::float8 AS amount, c."execStatus", c.status
           FROM "Contract" c WHERE 1=1"#,
    );
    if let Some(p) = pid {
        qb.push(r#" AND c."projectId" = "#);
        qb.push_bind(p.to_string());
    } else if !user.is_super_admin {
        qb.push(r#" AND EXISTS (SELECT 1 FROM "ProjectMember" pm WHERE pm."projectId"=c."projectId" AND pm."userId"="#);
        qb.push_bind(user.user_id.clone());
        qb.push(")");
    }
    qb.push(" ORDER BY c.\"createdAt\" DESC LIMIT 500");
    let rows = qb.build().fetch_all(pool).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询台账失败: {}", e), rid.clone()))?;
    let list: Vec<Value> = rows.iter().map(|r| json!({
        "id": r.get::<String, _>("id"),
        "projectId": r.get::<String, _>("projectId"),
        "code": r.get::<String, _>("code"),
        "name": r.get::<String, _>("name"),
        "typeCode": r.try_get::<Option<String>, _>("typeCode").ok().flatten(),
        "supplierId": r.try_get::<Option<String>, _>("supplierId").ok().flatten(),
        "amount": r.try_get::<Option<f64>, _>("amount").ok().flatten(),
        "status": r.try_get::<Option<String>, _>("status").ok().flatten(),
        "execStatus": r.try_get::<Option<String>, _>("execStatus").ok().flatten(),
    })).collect();
    Ok(ok(Value::Array(list), StatusCode::OK, rid))
}

pub fn _unused_ts(d: NaiveDateTime) -> String {
    d.and_utc().to_rfc3339_opts(SecondsFormat::Millis, true)
}
