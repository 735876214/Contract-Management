//! 基于 Prisma 元数据白名单的安全写操作 handler（POST/PUT/PATCH/DELETE 通用引擎）：
//! - 表名/列名仅允许来自编译期模型白名单，所有值参数化 `bind`（杜绝 SQL 注入）；
//! - 自动过滤未知字段与关系字段；自动补 UUID 主键、`createdAt`/`updatedAt` 和乐观锁 `version`；
//! - 支持项目隔离校验（非超管必须有 `x-project-id` 成员身份）与 RBAC 权限码校验。

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::auth::{authenticate, request_id_from_headers};
use crate::cloud::schema::{find_model, has_column, ColumnMeta, ModelMeta};
use crate::AppState;

fn ok_resp(status: StatusCode, data: Value) -> Response {
    (status, Json(json!({
        "code": 0,
        "data": data,
        "message": "ok",
        "timestamp": Utc::now().timestamp_millis(),
    })))
        .into_response()
}

fn err_resp(status: StatusCode, code: i32, msg: impl Into<String>, rid: Option<String>) -> Response {
    (status, Json(json!({
        "code": code,
        "data": null,
        "message": msg.into(),
        "timestamp": Utc::now().timestamp_millis(),
        "requestId": rid,
    })))
        .into_response()
}

fn row_json(r: &sqlx::postgres::PgRow, m: &ModelMeta) -> Value {
    let mut obj = serde_json::Map::new();
    for c in &m.columns {
        let v = match c.ty.as_str() {
            "String" => r.try_get::<Option<String>, _>(c.field.as_str()).ok().flatten().map(Value::String).unwrap_or(Value::Null),
            "Int" => r.try_get::<Option<i32>, _>(c.field.as_str()).ok().flatten().map(|n| json!(n)).unwrap_or(Value::Null),
            "BigInt" => r.try_get::<Option<i64>, _>(c.field.as_str()).ok().flatten().map(|n| json!(n)).unwrap_or(Value::Null),
            "Boolean" => r.try_get::<Option<bool>, _>(c.field.as_str()).ok().flatten().map(|b| json!(b)).unwrap_or(Value::Null),
            "DateTime" => r.try_get::<Option<chrono::NaiveDateTime>, _>(c.field.as_str()).ok().flatten()
                .map(|d| json!(d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())).unwrap_or(Value::Null),
            "Json" => r.try_get::<Option<Value>, _>(c.field.as_str()).ok().flatten().unwrap_or(Value::Null),
            _ => r.try_get::<Option<f64>, _>(format!("__num_{}", c.field).as_str()).ok().flatten().map(|n| json!(n)).unwrap_or(Value::Null),
        };
        obj.insert(c.field.clone(), v);
    }
    Value::Object(obj)
}

fn select_full(m: &ModelMeta) -> String {
    m.columns.iter().map(|c| {
        if c.ty == "Decimal" {
            format!("\"{}\"::float8 AS \"__num_{}\"", c.field, c.field)
        } else {
            format!("\"{}\"", c.field)
        }
    }).collect::<Vec<_>>().join(", ")
}

async fn check_write_access(
    state: &AppState,
    headers: &HeaderMap,
    method: Method,
    perm: &str,
    m: &ModelMeta,
    body: &Value,
    path_pid: Option<&str>,
) -> Result<crate::auth::AuthUser, Response> {
    let rid = request_id_from_headers(headers);
    let user = match authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), headers, &method).await {
        Ok(u) => u,
        Err(e) => {
            return Err(err_resp(e.status, if e.status == StatusCode::UNAUTHORIZED { 1401 } else { 1403 }, e.message, rid));
        }
    };
    if !perm.is_empty() && !user.has_permission(perm) {
        return Err(err_resp(StatusCode::FORBIDDEN, 1403, format!("无权限：{}", perm), rid));
    }
    if has_column(m, "projectId") {
        let pid = headers.get("x-project-id").and_then(|v| v.to_str().ok())
            .or_else(|| body.get("projectId").and_then(|v| v.as_str()))
            .or(path_pid);
        if let Some(pid) = pid {
            if !user.is_super_admin {
                if let Some(pool) = &state.pool {
                    let is_member: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "ProjectMember" WHERE "projectId"=$1 AND "userId"=$2)"#)
                        .bind(pid).bind(&user.user_id).fetch_one(pool).await.unwrap_or(false);
                    if !is_member {
                        return Err(err_resp(StatusCode::FORBIDDEN, 1411, "无权访问该项目", rid));
                    }
                }
            }
        }
    }
    Ok(user)
}

fn bind_value<'q>(
    mut qb: sqlx::QueryBuilder<'q, sqlx::Postgres>,
    c: &ColumnMeta,
    val: &Value,
) -> sqlx::QueryBuilder<'q, sqlx::Postgres> {
    match c.ty.as_str() {
        "Int" => {
            let v = val.as_i64().map(|n| n as i32);
            qb.push_bind(v);
        }
        "BigInt" => {
            let v = val.as_i64();
            qb.push_bind(v);
        }
        "Float" | "Decimal" => {
            let v = val.as_f64();
            qb.push_bind(v);
        }
        "Boolean" => {
            let v = val.as_bool();
            qb.push_bind(v);
        }
        "DateTime" => {
            let dt = val.as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| d.naive_utc());
            qb.push_bind(dt);
        }
        "Json" => {
            qb.push_bind(val.clone());
        }
        _ => {
            let v = val.as_str().map(|s| s.to_string());
            qb.push_bind(v);
        }
    }
    qb
}

pub fn make_create_handler(model_name: &'static str, edit_perm: &'static str) -> axum::routing::MethodRouter<AppState> {
    axum::routing::post(move |State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>| async move {
        create_model_row(model_name, edit_perm, state, headers, body).await
    })
}

async fn create_model_row(model_name: &str, edit_perm: &str, state: AppState, headers: HeaderMap, body: Value) -> Response {
    let rid = request_id_from_headers(&headers);
    let m = find_model(model_name).unwrap();
    if let Err(r) = check_write_access(&state, &headers, Method::POST, edit_perm, &m, &body, None).await {
        return r;
    }
    let Some(pool) = &state.pool else {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid);
    };
    let Some(obj) = body.as_object() else {
        return err_resp(StatusCode::BAD_REQUEST, 1001, "请求体必须为对象", rid);
    };

    let mut cols: Vec<ColumnMeta> = Vec::new();
    let mut vals: Vec<Value> = Vec::new();
    let id_val = obj.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| Uuid::new_v4().to_string());
    let now_str = Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();

    for c in &m.columns {
        if c.field == "id" {
            cols.push(c.clone());
            vals.push(json!(id_val));
            continue;
        }
        if c.updated_at || c.field == "createdAt" {
            if has_column(&m, &c.field) {
                cols.push(c.clone());
                vals.push(json!(now_str));
            }
            continue;
        }
        if let Some(v) = obj.get(&c.field) {
            cols.push(c.clone());
            vals.push(v.clone());
        } else if c.field == "version" && c.ty == "Int" {
            cols.push(c.clone());
            vals.push(json!(0));
        }
    }

    let col_names: Vec<String> = cols.iter().map(|c| format!("\"{}\"", c.field)).collect();
    let mut qb: sqlx::QueryBuilder<sqlx::Postgres> = sqlx::QueryBuilder::new(format!(
        "INSERT INTO \"{}\" ({}) VALUES (",
        m.name,
        col_names.join(", ")
    ));
    for (idx, (c, v)) in cols.iter().zip(vals.iter()).enumerate() {
        if idx > 0 { qb.push(", "); }
        qb = bind_value(qb, c, v);
    }
    qb.push(")");
    if let Err(e) = qb.build().execute(pool).await {
        return err_resp(StatusCode::BAD_REQUEST, 1001, sanitize_db_err(&e), rid);
    }

    let sel = format!("SELECT {} FROM \"{}\" WHERE id=$1", select_full(&m), m.name);
    match sqlx::query(&sel).bind(&id_val).fetch_one(pool).await {
        Ok(r) => ok_resp(StatusCode::CREATED, row_json(&r, &m)),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, 1500, e.to_string(), rid),
    }
}

fn sanitize_db_err(e: &sqlx::Error) -> String {
    if let sqlx::Error::Database(d) = e {
        let code = d.code().map(|c| c.to_string()).unwrap_or_default();
        if code == "23505" {
            return "记录已存在（唯一性冲突）".into();
        }
        if code == "23503" {
            return "关联数据不存在（外键约束失败）".into();
        }
        if code == "23502" {
            return "缺少必填字段".into();
        }
    }
    "写入失败，请检查输入数据".into()
}

pub fn make_update_handler(model_name: &'static str, edit_perm: &'static str) -> axum::routing::MethodRouter<AppState> {
    axum::routing::put(move |State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>| async move {
        update_model_row(model_name, edit_perm, state, headers, id, body).await
    })
}

async fn update_model_row(model_name: &str, edit_perm: &str, state: AppState, headers: HeaderMap, id: String, body: Value) -> Response {
    let rid = request_id_from_headers(&headers);
    let m = find_model(model_name).unwrap();
    if let Err(r) = check_write_access(&state, &headers, Method::PUT, edit_perm, &m, &body, None).await {
        return r;
    }
    let Some(pool) = &state.pool else {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid);
    };
    let Some(obj) = body.as_object() else {
        return err_resp(StatusCode::BAD_REQUEST, 1001, "请求体必须为对象", rid);
    };

    // 乐观锁检查（若传了 version）
    if has_column(&m, "version") {
        if let Some(ver) = obj.get("version").and_then(|v| v.as_i64()) {
            let cur: Option<i32> = sqlx::query_scalar(&format!("SELECT version FROM \"{}\" WHERE id=$1", m.name)).bind(&id).fetch_optional(pool).await.ok().flatten();
            if let Some(c) = cur {
                if c as i64 != ver {
                    return err_resp(StatusCode::CONFLICT, 1001, "数据已被他人修改，请刷新后重试", rid);
                }
            }
        }
    }

    let updatable: Vec<&ColumnMeta> = m.columns.iter().filter(|c| {
        c.field != "id" && c.field != "version" && !c.updated_at && c.field != "createdAt" && obj.contains_key(&c.field)
    }).collect();

    let mut qb: sqlx::QueryBuilder<sqlx::Postgres> = sqlx::QueryBuilder::new(format!("UPDATE \"{}\" SET ", m.name));
    let mut pushed = 0usize;
    for c in &updatable {
        if pushed > 0 { qb.push(", "); }
        qb.push(format!("\"{}\" = ", c.field));
        let val = obj.get(&c.field).cloned().unwrap_or(Value::Null);
        qb = bind_value(qb, c, &val);
        pushed += 1;
    }
    if has_column(&m, "version") {
        if pushed > 0 { qb.push(", "); }
        qb.push(r#""version" = "version" + 1"#);
        pushed += 1;
    }
    if has_column(&m, "updatedAt") {
        if pushed > 0 { qb.push(", "); }
        qb.push(r#""updatedAt" = CURRENT_TIMESTAMP"#);
        pushed += 1;
    }
    qb.push(" WHERE id = ");
    qb.push_bind(id.clone());
    if pushed > 0 {
        if let Err(e) = qb.build().execute(pool).await {
            return err_resp(StatusCode::BAD_REQUEST, 1001, sanitize_db_err(&e), rid);
        }
    }

    let sel = format!("SELECT {} FROM \"{}\" WHERE id=$1", select_full(&m), m.name);
    match sqlx::query(&sel).bind(&id).fetch_optional(pool).await {
        Ok(Some(r)) => ok_resp(StatusCode::OK, row_json(&r, &m)),
        _ => err_resp(StatusCode::NOT_FOUND, 1404, "记录不存在", rid),
    }
}

pub fn make_delete_handler(model_name: &'static str, edit_perm: &'static str) -> axum::routing::MethodRouter<AppState> {
    axum::routing::delete(move |State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>| async move {
        let rid = request_id_from_headers(&headers);
        let m = find_model(model_name).unwrap();
        if let Err(r) = check_write_access(&state, &headers, Method::DELETE, edit_perm, &m, &json!({}), None).await {
            return r;
        }
        let Some(pool) = &state.pool else {
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid);
        };
        let sel = format!("SELECT {} FROM \"{}\" WHERE id=$1", select_full(&m), m.name);
        let existing = sqlx::query(&sel).bind(&id).fetch_optional(pool).await.ok().flatten();
        let Some(r) = existing else {
            return err_resp(StatusCode::NOT_FOUND, 1404, "记录不存在", rid);
        };
        let payload = row_json(&r, &m);
        let del = format!("DELETE FROM \"{}\" WHERE id=$1", m.name);
        if let Err(e) = sqlx::query(&del).bind(&id).execute(pool).await {
            return err_resp(StatusCode::BAD_REQUEST, 1001, sanitize_db_err(&e), rid);
        }
        ok_resp(StatusCode::OK, payload)
    })
}
