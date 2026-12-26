//! 通用参数化写操作 handler（POST/PUT/PATCH/DELETE）：
//! - 表名/列名仅来自编译期 Prisma 模型白名单，值一律参数化 `bind`（杜绝 SQL 注入）；
//! - 模型查找禁止 `unwrap`（未知模型返回受控错误，绝不触发 `panic = "abort"`）；
//! - 项目上下文一致性：header 与 body/query 的 `projectId` 不一致即拒绝，写入强制绑定已鉴权的项目 ID；
//! - 更新/删除按目标行数据库真实 `projectId` 校验成员身份，且禁止篡改 `projectId`；
//! - 禁止客户端直写服务端生命周期字段（`status`/`execStatus`/`archivedAt`/`createdBy` 等）；
//! - 乐观锁强制要求合法 `version` 并以 `WHERE id=$1 AND version=$2` 单条原子 UPDATE 防丢失更新；
//! - 关联外键（如 `contractId`）校验归属项目一致；删除受归档锁保护并记录 `OperationLog`。

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{NaiveDateTime, Utc};
use serde_json::{json, Map, Value};
use sqlx::{Postgres, Row};
use uuid::Uuid;

use crate::auth::{authenticate, request_id_from_headers, AuthUser};
use crate::cloud::generic_crud::check_perm_list;
use crate::cloud::guard::{
    api_err, assert_fk_in_project, assert_project_member, assert_row_scope, require_scoped_project,
    write_operation_log,
};
use crate::cloud::schema::{find_model, has_column, ColumnMeta, ModelMeta};
use crate::AppState;
use sqlx::PgPool;

fn ok_resp(status: StatusCode, data: Value, rid: Option<String>) -> Response {
    (status, Json(json!({
        "code": 0,
        "data": data,
        "message": "ok",
        "timestamp": Utc::now().timestamp_millis(),
        "requestId": rid,
    })))
        .into_response()
}

fn row_json(r: &sqlx::postgres::PgRow, m: &ModelMeta) -> Value {
    let mut obj = Map::new();
    for c in &m.columns {
        let v: Value = match c.ty.as_str() {
            "String" => r.try_get::<Option<String>, _>(c.field.as_str()).ok().flatten().map(Value::String).unwrap_or(Value::Null),
            "Int" => r.try_get::<Option<i32>, _>(c.field.as_str()).ok().flatten().map(|n| json!(n)).unwrap_or(Value::Null),
            "BigInt" => r.try_get::<Option<i64>, _>(c.field.as_str()).ok().flatten().map(|n| json!(n)).unwrap_or(Value::Null),
            "Boolean" => r.try_get::<Option<bool>, _>(c.field.as_str()).ok().flatten().map(|b| json!(b)).unwrap_or(Value::Null),
            "DateTime" => r.try_get::<Option<NaiveDateTime>, _>(c.field.as_str()).ok().flatten()
                .map(|d| Value::String(d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())).unwrap_or(Value::Null),
            "Json" => r.try_get::<Option<Value>, _>(c.field.as_str()).ok().flatten().unwrap_or(Value::Null),
            "Decimal" => r.try_get::<Option<f64>, _>(format!("__num_{}", c.field).as_str()).ok().flatten()
                .map(|n| json!((n * 10000.0).round() / 10000.0)).unwrap_or(Value::Null),
            _ => Value::Null,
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

/// 解析乐观锁版本号：接受非负整数或纯十进制非负整数字符串（与 NestJS `parseVersion` 一致）。
pub fn parse_version_strict(v: &Value) -> Option<i32> {
    if let Some(n) = v.as_i64() {
        if n >= 0 && n <= i32::MAX as i64 {
            return Some(n as i32);
        }
        return None;
    }
    if let Some(s) = v.as_str() {
        let t = s.trim();
        if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(n) = t.parse::<i64>() {
                if n >= 0 && n <= i32::MAX as i64 {
                    return Some(n as i32);
                }
            }
        }
    }
    None
}

/// 客户端禁止直写的字段（归属、版本、审计时间与生命周期状态字段）。
fn field_writable_by_client(model: &str, c: &ColumnMeta) -> bool {
    let f = c.field.as_str();
    if matches!(f, "id" | "projectId" | "version" | "createdAt" | "updatedAt" | "createdBy" | "creatorId" | "updatedBy") {
        return false;
    }
    match model {
        "Contract" => !matches!(f, "status" | "execStatus" | "archivedAt" | "yearSeq" | "signSeq"),
        "Invoice" => !matches!(f, "statusCode" | "reviewStatus" | "redOfInvoiceId" | "redInvoiceId"),
        "FinalSettlement" => !matches!(f, "status"),
        _ => true,
    }
}

fn parse_datetime_value(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|d| d.naive_utc())
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S"))
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S"))
        .or_else(|_| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").map(|d| d.and_hms_opt(0, 0, 0).unwrap()))
        .ok()
}

fn bind_value<'q>(
    mut qb: sqlx::QueryBuilder<'q, Postgres>,
    c: &ColumnMeta,
    val: &Value,
) -> Result<sqlx::QueryBuilder<'q, Postgres>, String> {
    let empty_optional = c.optional
        && c.ty != "String"
        && c.ty != "Json"
        && val.as_str().map(|s| s.trim().is_empty()).unwrap_or(false);
    if val.is_null() || empty_optional {
        match c.ty.as_str() {
            "Int" => { qb.push_bind(None::<i32>); }
            "BigInt" => { qb.push_bind(None::<i64>); }
            "Float" | "Decimal" => { qb.push_bind(None::<f64>); }
            "Boolean" => { qb.push_bind(None::<bool>); }
            "DateTime" => { qb.push_bind(None::<NaiveDateTime>); }
            "Json" => { qb.push_bind(None::<Value>); }
            _ => { qb.push_bind(None::<String>); }
        }
        return Ok(qb);
    }
    match c.ty.as_str() {
        "Int" => {
            let n = val
                .as_i64()
                .or_else(|| val.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                .ok_or_else(|| format!("字段 {} 需为整数", c.field))?;
            let i = i32::try_from(n).map_err(|_| format!("字段 {} 超出整数范围", c.field))?;
            qb.push_bind(Some(i));
        }
        "BigInt" => {
            let n = val
                .as_i64()
                .or_else(|| val.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                .ok_or_else(|| format!("字段 {} 需为整数", c.field))?;
            qb.push_bind(Some(n));
        }
        "Float" | "Decimal" => {
            let f = val
                .as_f64()
                .or_else(|| val.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
                .filter(|x| x.is_finite())
                .ok_or_else(|| format!("字段 {} 需为有效数值", c.field))?;
            qb.push_bind(Some(f));
        }
        "Boolean" => {
            let b = val.as_bool().ok_or_else(|| format!("字段 {} 需为布尔值", c.field))?;
            qb.push_bind(Some(b));
        }
        "DateTime" => {
            let s = val.as_str().map(str::trim).filter(|s| !s.is_empty())
                .ok_or_else(|| format!("字段 {} 需为有效日期时间", c.field))?;
            let dt = parse_datetime_value(s)
                .ok_or_else(|| format!("字段 {} 日期时间格式非法", c.field))?;
            qb.push_bind(Some(dt));
        }
        "Json" => { qb.push_bind(val.clone()); }
        _ => { qb.push_bind(val.as_str().map(str::to_owned).or_else(|| Some(val.to_string()))); }
    }
    Ok(qb)
}

fn sanitize_db_err(e: &sqlx::Error) -> String {
    if let sqlx::Error::Database(d) = e {
        let code = d.code().map(|c| c.to_string()).unwrap_or_default();
        if code == "23505" {
            return "记录已存在（唯一性冲突）".into();
        }
        if code == "23503" {
            return "关联数据不存在或被其他数据引用（外键约束）".into();
        }
        if code == "23502" {
            return "缺少必填字段".into();
        }
        if code == "22003" || code == "22P02" {
            return "字段数值或格式不合法".into();
        }
    }
    "写入失败，请检查输入数据".into()
}

fn require_pool<'a>(state: &'a AppState, rid: Option<String>) -> Result<&'a PgPool, axum::response::Response> {
    state.pool.as_ref().ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid).into_response())
}

fn find_model_safe(model_name: &str, rid: Option<String>) -> Result<&'static ModelMeta, axum::response::Response> {
    find_model(model_name).ok_or_else(|| {
        api_err(StatusCode::BAD_REQUEST, 1001, format!("不支持的数据模型：{}", model_name), rid).into_response()
    })
}

fn allows_archived_contract_child(model_name: &str) -> bool {
    matches!(
        model_name,
        "Invoice"
            | "PaymentRecord"
            | "PaymentProcedure"
            | "RepaymentAgreement"
            | "FactoringCost"
            | "OverduePayable"
            | "OverduePayment"
    )
}

async fn assert_contract_not_archived(
    pool: &PgPool,
    contract_id: &str,
    rid: Option<String>,
) -> Result<(), axum::response::Response> {
    let row: Option<(bool, String)> = sqlx::query_as(
        r#"SELECT ("archivedAt" IS NOT NULL), COALESCE(status, '') FROM "Contract" WHERE id=$1"#,
    )
    .bind(contract_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("校验合同归档状态失败: {}", e), rid.clone()).into_response())?;
    if let Some((has_archived_at, status)) = row {
        if has_archived_at || status == "ARCHIVED" {
            return Err(api_err(StatusCode::BAD_REQUEST, 1400, "关联合同已归档锁定，禁止写入", rid).into_response());
        }
    }
    Ok(())
}

/// 校验模型上的关键外键（如 contractId）归属当前项目（无 projectId 列时也校验用户对合同所属项目的成员权限），并校验关联合同未归档。
async fn check_model_fks(
    pool: &PgPool,
    user: &crate::auth::AuthUser,
    m: &ModelMeta,
    body: &Map<String, Value>,
    project_id: Option<&str>,
    rid: Option<String>,
) -> Result<(), axum::response::Response> {
    if !has_column(m, "contractId") {
        return Ok(());
    }
    let cid_val = body.get("contractId");
    if let Some(pid) = project_id {
        assert_fk_in_project(pool, "Contract", cid_val, pid, "关联合同", rid.clone()).await.map_err(IntoResponse::into_response)?;
    } else if let Some(cid) = cid_val.and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        let contract_pid: Option<String> = sqlx::query_scalar(r#"SELECT "projectId" FROM "Contract" WHERE id=$1"#)
            .bind(cid)
            .fetch_optional(pool)
            .await
            .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("校验关联合同失败: {}", e), rid.clone()).into_response())?;
        let Some(cpid) = contract_pid else {
            return Err(api_err(StatusCode::BAD_REQUEST, 1001, "关联合同不存在", rid).into_response());
        };
        if !user.is_super_admin {
            assert_project_member(pool, user, &cpid, rid.clone()).await.map_err(IntoResponse::into_response)?;
        }
    }
    if !allows_archived_contract_child(&m.name) {
        if let Some(cid) = cid_val.and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
            assert_contract_not_archived(pool, cid, rid).await?;
        }
    }
    Ok(())
}

async fn check_not_archived(pool: &PgPool, m: &ModelMeta, id: &str, rid: Option<String>) -> Result<(), axum::response::Response> {
    if m.name == "Contract" {
        return assert_contract_not_archived(pool, id, rid).await;
    }
    if has_column(m, "archivedAt") {
        let archived: Option<bool> = sqlx::query_scalar(&format!(
            "SELECT (\"archivedAt\" IS NOT NULL) FROM \"{}\" WHERE id=$1",
            m.name
        ))
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("校验归档状态失败: {}", e), rid.clone()).into_response())?;
        if archived == Some(true) {
            return Err(api_err(StatusCode::BAD_REQUEST, 1400, "记录已归档锁定，禁止修改或删除", rid).into_response());
        }
    }
    if has_column(m, "contractId") && !allows_archived_contract_child(&m.name) {
        let cid: Option<Option<String>> = sqlx::query_scalar(&format!(
            "SELECT \"contractId\" FROM \"{}\" WHERE id=$1",
            m.name
        ))
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询关联合同失败: {}", e), rid.clone()).into_response())?;
        if let Some(Some(contract_id)) = cid {
            if !contract_id.trim().is_empty() {
                assert_contract_not_archived(pool, &contract_id, rid).await?;
            }
        }
    }
    Ok(())
}

pub fn make_create_handler(model_name: &'static str, edit_perm: &'static str) -> axum::routing::MethodRouter<AppState> {
    axum::routing::post(move |State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>| async move {
        create_model_row(model_name, edit_perm, state, headers, body).await
    })
}

async fn create_model_row(model_name: &str, edit_perm: &str, state: AppState, headers: HeaderMap, body: Value) -> Response {
    let rid = request_id_from_headers(&headers);
    let m = match find_model_safe(model_name, rid.clone()) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let pool = match require_pool(&state, rid.clone()) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let user = match authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::POST).await {
        Ok(u) => u,
        Err(e) => return e.into_response(),
    };
    if let Err(e) = check_perm_list(&user, edit_perm, rid.clone()) {
        return e.into_response();
    }
    let Some(obj) = body.as_object() else {
        return api_err(StatusCode::BAD_REQUEST, 1001, "请求体必须为对象", rid).into_response();
    };

    // 解析并强制校验写入项目上下文（可选 projectId 模型允许留空建全局项，但仍校验一致性）
    let target_pid: Option<String> = if has_column(&m, "projectId") {
        let header_or_query = headers.get("x-project-id").and_then(|v| v.to_str().ok()).map(str::trim).filter(|s| !s.is_empty());
        let body_pid = obj.get("projectId").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
        if header_or_query.is_some() || body_pid.is_some() || m.columns.iter().any(|c| c.field == "projectId" && !c.optional) {
            match require_scoped_project(pool, &user, &headers, None, Some(&body), rid.clone()).await {
                Ok(p) => Some(p),
                Err(e) => return e.into_response(),
            }
        } else {
            None
        }
    } else {
        None
    };

    if let Err(r) = check_model_fks(pool, &user, &m, obj, target_pid.as_deref(), rid.clone()).await {
        return r;
    }

    let mut cols: Vec<ColumnMeta> = Vec::new();
    let mut vals: Vec<Value> = Vec::new();
    let id_val = Uuid::new_v4().to_string();
    let now_str = Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();

    for c in &m.columns {
        if c.field == "id" {
            cols.push(c.clone());
            vals.push(json!(id_val));
            continue;
        }
        if c.field == "projectId" {
            if let Some(pid) = &target_pid {
                cols.push(c.clone());
                vals.push(json!(pid));
            }
            continue;
        }
        if c.updated_at || c.field == "createdAt" {
            cols.push(c.clone());
            vals.push(json!(now_str));
            continue;
        }
        if c.field == "version" && c.ty == "Int" {
            cols.push(c.clone());
            vals.push(json!(0));
            continue;
        }
        if !field_writable_by_client(model_name, c) {
            continue;
        }
        if let Some(v) = obj.get(&c.field) {
            if c.field == "code" || c.field == "name" {
                if let Some(s) = v.as_str() {
                    if s.trim().is_empty() && c.field == "name" {
                        return api_err(StatusCode::BAD_REQUEST, 1001, "名称不能为空", rid).into_response();
                    }
                }
            }
            cols.push(c.clone());
            vals.push(v.clone());
        } else if model_name == "Contract" && c.field == "code" {
            // 未传合同编号时服务端生成（禁止依赖用户自填编号冲突）
            let auto_code = format!("HT-{}", &Uuid::new_v4().simple().to_string()[..10].to_uppercase());
            cols.push(c.clone());
            vals.push(json!(auto_code));
        } else if model_name == "Contract" && c.field == "name" {
            cols.push(c.clone());
            vals.push(json!("未命名合同"));
        }
    }

    let col_names: Vec<String> = cols.iter().map(|c| format!("\"{}\"", c.field)).collect();
    let mut qb: sqlx::QueryBuilder<Postgres> = sqlx::QueryBuilder::new(format!(
        "INSERT INTO \"{}\" ({}) VALUES (",
        m.name,
        col_names.join(", ")
    ));
    for (idx, (c, v)) in cols.iter().zip(vals.iter()).enumerate() {
        if idx > 0 { qb.push(", "); }
        qb = match bind_value(qb, c, v) {
            Ok(q) => q,
            Err(msg) => return api_err(StatusCode::BAD_REQUEST, 1001, msg, rid).into_response(),
        };
    }
    qb.push(")");
    if let Err(e) = qb.build().execute(pool).await {
        tracing::warn!("create {} failed: {}", model_name, e);
        let msg = sanitize_db_err(&e);
        write_operation_log(pool, Some(&user), model_name, "新增", "POST", &format!("/api/{}", model_name), None, target_pid.as_deref(), rid.clone(), false, Some(&msg)).await;
        return api_err(StatusCode::BAD_REQUEST, 1001, msg, rid).into_response();
    }

    write_operation_log(pool, Some(&user), model_name, "新增", "POST", &format!("/api/{}", model_name), Some(Value::Object(obj.clone())), target_pid.as_deref(), rid.clone(), true, None).await;

    let sel = format!("SELECT {} FROM \"{}\" WHERE id=$1", select_full(&m), m.name);
    match sqlx::query(&sel).bind(&id_val).fetch_one(pool).await {
        Ok(r) => ok_resp(StatusCode::CREATED, row_json(&r, &m), rid),
        Err(_) => api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "读取新建记录失败", rid).into_response(),
    }
}

pub fn make_update_handler(model_name: &'static str, edit_perm: &'static str) -> axum::routing::MethodRouter<AppState> {
    axum::routing::put(move |State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>| async move {
        update_model_row(model_name, edit_perm, state, headers, id, body).await
    })
}

async fn update_model_row(model_name: &str, edit_perm: &str, state: AppState, headers: HeaderMap, id: String, body: Value) -> Response {
    let rid = request_id_from_headers(&headers);
    let m = match find_model_safe(model_name, rid.clone()) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let pool = match require_pool(&state, rid.clone()) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let user = match authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::PUT).await {
        Ok(u) => u,
        Err(e) => return e.into_response(),
    };
    if let Err(e) = check_perm_list(&user, edit_perm, rid.clone()) {
        return e.into_response();
    }

    // 1. 行级归属校验：按目标行真实 projectId 检查成员身份（即使不传 x-project-id 也逃不掉）
    if let Err(e) = assert_row_scope(pool, &user, &m.name, &id, has_column(&m, "projectId"), rid.clone()).await {
        return e.into_response();
    }
    if let Err(r) = check_not_archived(pool, &m, &id, rid.clone()).await {
        return r;
    }

    let Some(obj) = body.as_object() else {
        return api_err(StatusCode::BAD_REQUEST, 1001, "请求体必须为对象", rid).into_response();
    };

    // 2. 强制解析乐观锁版本号（有 version 列的模型必须传合法整数）
    let client_version: Option<i32> = if has_column(&m, "version") {
        let raw = obj.get("version").unwrap_or(&Value::Null);
        match parse_version_strict(raw) {
            Some(v) => Some(v),
            None => return api_err(StatusCode::CONFLICT, 40900, "缺少或非法的 version 字段（乐观锁），请刷新后重试", rid).into_response(),
        }
    } else {
        None
    };

    // 3. 禁止通过请求体改归属 projectId（即使值相同也只读校验）
    if let (Some(new_pid), true) = (obj.get("projectId").and_then(|v| v.as_str()), has_column(&m, "projectId")) {
        let cur_pid: Option<String> = sqlx::query_scalar(&format!("SELECT \"projectId\" FROM \"{}\" WHERE id=$1", m.name))
            .bind(&id).fetch_optional(pool).await.ok().flatten().flatten();
        if cur_pid.as_deref() != Some(new_pid) {
            return api_err(StatusCode::FORBIDDEN, 1414, "禁止通过更新接口变更记录所属项目", rid).into_response();
        }
    }

    // 4. 外键归属校验（若修改 contractId，需仍归属原 projectId）
    let target_pid: Option<String> = if has_column(&m, "projectId") {
        match sqlx::query_scalar::<_, Option<String>>(&format!("SELECT \"projectId\" FROM \"{}\" WHERE id=$1", m.name))
            .bind(&id)
            .fetch_optional(pool)
            .await
        {
            Ok(v) => v.flatten(),
            Err(e) => {
                return api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询记录所属项目失败: {}", e), rid).into_response();
            }
        }
    } else {
        None
    };
    if let Err(r) = check_model_fks(pool, &user, &m, obj, target_pid.as_deref(), rid.clone()).await {
        return r;
    }

    let updatable: Vec<&ColumnMeta> = m.columns.iter().filter(|c| {
        field_writable_by_client(model_name, c) && obj.contains_key(&c.field)
    }).collect();

    let mut qb: sqlx::QueryBuilder<Postgres> = sqlx::QueryBuilder::new(format!("UPDATE \"{}\" SET ", m.name));
    let mut pushed = 0usize;
    for c in &updatable {
        let val = obj.get(&c.field).cloned().unwrap_or(Value::Null);
        if c.field == "name" {
            if let Some(s) = val.as_str() {
                if s.trim().is_empty() {
                    return api_err(StatusCode::BAD_REQUEST, 1001, "名称不能为空", rid).into_response();
                }
            }
        }
        if pushed > 0 { qb.push(", "); }
        qb.push(format!("\"{}\" = ", c.field));
        qb = match bind_value(qb, c, &val) {
            Ok(q) => q,
            Err(msg) => return api_err(StatusCode::BAD_REQUEST, 1001, msg, rid).into_response(),
        };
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
    if pushed == 0 {
        return api_err(StatusCode::BAD_REQUEST, 1001, "无可更新字段", rid).into_response();
    }
    qb.push(" WHERE id = ");
    qb.push_bind(id.clone());
    if let Some(ver) = client_version {
        qb.push(r#" AND "version" = "#);
        qb.push_bind(ver);
    }

    let res = qb.build().execute(pool).await;
    let done = match res {
        Ok(r) => r.rows_affected(),
        Err(e) => {
            tracing::warn!("update {} {} failed: {}", model_name, id, e);
            return api_err(StatusCode::BAD_REQUEST, 1001, sanitize_db_err(&e), rid).into_response();
        }
    };
    if done == 0 {
        if has_column(&m, "version") {
            return api_err(StatusCode::CONFLICT, 40900, "数据已被其他用户修改或已删除，请刷新后重试", rid).into_response();
        }
        return api_err(StatusCode::NOT_FOUND, 1404, "记录不存在", rid).into_response();
    }

    write_operation_log(pool, Some(&user), model_name, "修改", "PUT", &format!("/api/{}/{}", model_name, id), Some(Value::Object(obj.clone())), target_pid.as_deref(), rid.clone(), true, None).await;

    let sel = format!("SELECT {} FROM \"{}\" WHERE id=$1", select_full(&m), m.name);
    match sqlx::query(&sel).bind(&id).fetch_optional(pool).await {
        Ok(Some(r)) => ok_resp(StatusCode::OK, row_json(&r, &m), rid),
        _ => api_err(StatusCode::NOT_FOUND, 1404, "记录不存在", rid).into_response(),
    }
}

pub fn make_delete_handler(model_name: &'static str, edit_perm: &'static str) -> axum::routing::MethodRouter<AppState> {
    axum::routing::delete(move |State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>| async move {
        delete_model_row(model_name, edit_perm, state, headers, id).await
    })
}

/// 项目下业务表清点清单（与 NestJS `PROJECT_SCOPED_TABLES` 对齐，映射 Prisma 表名），防删除项目级联清空业务数据。
const PROJECT_SCOPED_BUSINESS_TABLES: &[(&str, &str)] = &[
    ("Contract", "合同"),
    ("ContractFulfillment", "合同履约节点"),
    ("DailyReport", "总日报"),
    ("Settlement", "结算单"),
    ("SettlementLedger", "结算台账"),
    ("Invoice", "发票"),
    ("PaymentRecord", "付款记录"),
    ("PaymentProcedure", "付款手续"),
    ("FinalSettlement", "总结算单"),
    ("ReceiptOrder", "收领单"),
    ("AssetLedger", "资产台账"),
    ("RepaymentAgreement", "还款协议"),
    ("LaborAuthLedger", "分包授权台账"),
    ("LaborReceivingDoc", "分包领用单据"),
    ("LaborReceivingSummary", "分包领用汇总"),
    ("MonthlyProfitLoss", "月度盈亏分析"),
    ("InspectionReport", "检查报告"),
    ("ProcurementTemplate", "项目级采购模板"),
    ("ProcurementTask", "采购任务"),
    ("ProcurementTotalItem", "采购总量明细"),
    ("ProcurementNotice", "采购公告"),
    ("ProcurementDocument", "采购过程文件"),
    ("ProcurementPriceCompare", "价格对比表"),
    ("ProcurementResultReport", "成交报告"),
    ("ProcurementBidder", "投标单位"),
    ("ProcurementEvaluation", "评标记录"),
    ("FrameworkExplanation", "框架说明"),
    ("PreMeetingMinutes", "会前会议纪要"),
    ("AiAnalyticsReport", "AI 经营分析报告"),
];

async fn delete_project_safe(pool: &PgPool, user: &AuthUser, id: &str, rid: Option<String>) -> Response {
    if let Err(e) = assert_project_member(pool, user, id, rid.clone()).await {
        return e.into_response();
    }
    let exists: bool = match sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Project" WHERE id=$1)"#)
        .bind(id)
        .fetch_one(pool)
        .await
    {
        Ok(b) => b,
        Err(e) => {
            return api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询项目失败: {}", e), rid).into_response();
        }
    };
    if !exists {
        return api_err(StatusCode::NOT_FOUND, 1410, "项目不存在", rid).into_response();
    }

    let mut details: Vec<String> = Vec::new();
    for (table, label) in PROJECT_SCOPED_BUSINESS_TABLES {
        // 仅统计 prisma-models.json 中存在的模型对应表，避免表不存在时报错
        if find_model(table).is_none() {
            continue;
        }
        let n: i64 = match sqlx::query_scalar(&format!("SELECT COUNT(*)::bigint FROM \"{}\" WHERE \"projectId\"=$1", table))
            .bind(id)
            .fetch_one(pool)
            .await
        {
            Ok(cnt) => cnt,
            Err(e) => {
                return api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("检查项目关联数据({})失败: {}", label, e), rid).into_response();
            }
        };
        if n > 0 {
            details.push(format!("{} {} 条", label, n));
        }
    }
    if !details.is_empty() {
        return api_err(
            StatusCode::BAD_REQUEST,
            1001,
            format!("该项目下存在业务数据（{}），不可删除，建议归档", details.join("、")),
            rid,
        )
        .into_response();
    }

    let sel_proj = format!("SELECT {} FROM \"Project\" WHERE id=$1", find_model("Project").map(|m| select_full(&m)).unwrap_or_default());
    let mut tx = match pool.begin().await {
        Ok(t) => t,
        Err(_) => return api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "开启事务失败", rid).into_response(),
    };
    let old_row = sqlx::query(&sel_proj).bind(id).fetch_optional(pool).await.ok().flatten();
    let old_val = old_row.as_ref().and_then(|r| find_model("Project").map(|m| row_json(r, &m))).unwrap_or_else(|| json!({"id": id}));
    let _ = sqlx::query(r#"DELETE FROM "ProjectMember" WHERE "projectId"=$1"#).bind(id).execute(&mut *tx).await;
    let del_res = sqlx::query(r#"DELETE FROM "Project" WHERE id=$1"#).bind(id).execute(&mut *tx).await;
    match del_res {
        Ok(r) if r.rows_affected() > 0 => {
            if let Err(e) = tx.commit().await {
                return api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("提交事务失败: {}", e), rid).into_response();
            }
            write_operation_log(pool, Some(user), "Project", "删除项目", "DELETE", &format!("/api/projects/{}", id), Some(old_val.clone()), None, rid.clone(), true, None).await;
            ok_resp(StatusCode::OK, old_val, rid)
        }
        _ => api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "删除项目失败", rid).into_response(),
    }
}

async fn delete_model_row(model_name: &str, edit_perm: &str, state: AppState, headers: HeaderMap, id: String) -> Response {
    let rid = request_id_from_headers(&headers);
    let m = match find_model_safe(model_name, rid.clone()) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let pool = match require_pool(&state, rid.clone()) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let user = match authenticate(Some(pool), state.jwt_secret.as_deref(), &headers, &Method::DELETE).await {
        Ok(u) => u,
        Err(e) => return e.into_response(),
    };
    if let Err(e) = check_perm_list(&user, edit_perm, rid.clone()) {
        return e.into_response();
    }

    if model_name == "Project" {
        return delete_project_safe(pool, &user, &id, rid).await;
    }

    // 行级真实 projectId 鉴权（不传 x-project-id 也受保护）
    let row_pid = match assert_row_scope(pool, &user, &m.name, &id, has_column(&m, "projectId"), rid.clone()).await {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    if let Err(r) = check_not_archived(pool, &m, &id, rid.clone()).await {
        return r;
    }

    // 已审核/红冲/作废等非草稿发票禁止物理删除，防绕过红冲台账
    if model_name == "Invoice" {
        let st: Option<Option<String>> = sqlx::query_scalar(r#"SELECT "statusCode" FROM "Invoice" WHERE id=$1"#)
            .bind(&id).fetch_optional(pool).await.ok().flatten();
        if let Some(Some(code)) = st {
            if code != "NORMAL" && code != "DRAFT" {
                return api_err(StatusCode::BAD_REQUEST, 1001, "非草稿/已开票状态发票不可直接删除，请走红冲/作废流程", rid).into_response();
            }
        }
    }

    let sel = format!("SELECT {} FROM \"{}\" WHERE id=$1", select_full(&m), m.name);
    let existing = sqlx::query(&sel).bind(&id).fetch_optional(pool).await.ok().flatten();
    let Some(r) = existing else {
        return api_err(StatusCode::NOT_FOUND, 1404, "记录不存在", rid).into_response();
    };
    let payload = row_json(&r, &m);

    // 防止误删子数据导致外键级联污染：Contract 若有结算/发票/付款/总结算/合同物资关联则拦截
    if model_name == "Contract" {
        let ref_cnt: i64 = match sqlx::query_scalar(
            r#"SELECT (SELECT COUNT(*) FROM "Settlement" WHERE "contractId"=$1)
                    + (SELECT COUNT(*) FROM "Invoice" WHERE "contractId"=$1)
                    + (SELECT COUNT(*) FROM "PaymentRecord" WHERE "contractId"=$1)
                    + (SELECT COUNT(*) FROM "FinalSettlement" WHERE "contractId"=$1)
                    + (SELECT COUNT(*) FROM "ContractMaterial" WHERE "contractId"=$1)"#,
        )
        .bind(&id)
        .fetch_one(pool)
        .await
        {
            Ok(n) => n,
            Err(e) => {
                tracing::warn!("check contract references failed for {}: {}", id, e);
                return api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "校验合同关联数据失败", rid).into_response();
            }
        };
        if ref_cnt > 0 {
            return api_err(StatusCode::BAD_REQUEST, 1001, "合同已关联结算单、发票、付款记录或合同物资，不可直接删除，请归档或变更状态", rid).into_response();
        }
    }

    let del = format!("DELETE FROM \"{}\" WHERE id=$1", m.name);
    if let Err(e) = sqlx::query(&del).bind(&id).execute(pool).await {
        tracing::warn!("delete {} {} failed: {}", model_name, id, e);
        return api_err(StatusCode::BAD_REQUEST, 1001, sanitize_db_err(&e), rid).into_response();
    }

    write_operation_log(pool, Some(&user), model_name, "删除", "DELETE", &format!("/api/{}/{}", model_name, id), Some(payload.clone()), row_pid.as_deref(), rid.clone(), true, None).await;
    ok_resp(StatusCode::OK, payload, rid)
}

fn parse_optional_f64(v: &Value) -> Result<Option<f64>, &'static str> {
    if v.is_null() || v.as_str().map(|s| s.trim().is_empty()).unwrap_or(false) {
        return Ok(None);
    }
    let f = v
        .as_f64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
        .filter(|x| x.is_finite())
        .ok_or("需为有效数值")?;
    Ok(Some(f))
}

/// 项目更新（专用入口，先校验目标项目成员身份，禁止改 code 冲突和越权）。
pub async fn update_project_safe(
    pool: &PgPool,
    user: &AuthUser,
    headers: &HeaderMap,
    id: &str,
    body: &Map<String, Value>,
) -> Response {
    let rid = request_id_from_headers(headers);
    if let Err(e) = assert_project_member(pool, user, id, rid.clone()).await {
        return e.into_response();
    }
    if let Err(e) = check_perm_list(user, "project:edit", rid.clone()) {
        return e.into_response();
    }
    let Some(m) = find_model("Project") else {
        return api_err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "模型元数据缺失", rid).into_response();
    };
    let ver = match parse_version_strict(body.get("version").unwrap_or(&Value::Null)) {
        Some(v) => v,
        None => return api_err(StatusCode::CONFLICT, 40900, "缺少或非法的 version 字段（乐观锁），请刷新后重试", rid).into_response(),
    };
    let allowed = ["name", "nameAbbr", "codeAbbr", "branchCompany", "branchCompanyAbbr", "undertaker", "packageLeader", "projectManager", "industryType", "provinceCity", "siteLocation", "projectAddress", "materialOrigin", "status", "description", "managerId", "settlementStartDate", "startDate", "endDate"];
    let mut qb: sqlx::QueryBuilder<Postgres> = sqlx::QueryBuilder::new("UPDATE \"Project\" SET ");
    let mut pushed = 0usize;
    for field in allowed {
        if let Some(v) = body.get(field) {
            if pushed > 0 { qb.push(", "); }
            qb.push(format!("\"{}\" = ", field));
            if matches!(field, "settlementStartDate" | "startDate" | "endDate") {
                if v.is_null() || v.as_str().map(|s| s.trim().is_empty()).unwrap_or(false) {
                    qb.push_bind(None::<NaiveDateTime>);
                } else if let Some(dt) = v.as_str().and_then(parse_datetime_value) {
                    qb.push_bind(Some(dt));
                } else {
                    return api_err(StatusCode::BAD_REQUEST, 1001, format!("字段 {} 日期时间格式非法", field), rid).into_response();
                }
            } else if v.is_null() {
                qb.push_bind(None::<String>);
            } else if let Some(s) = v.as_str() {
                qb.push_bind(Some(s.to_owned()));
            } else {
                return api_err(StatusCode::BAD_REQUEST, 1001, format!("字段 {} 必须为字符串", field), rid).into_response();
            }
            pushed += 1;
        }
    }
    if let Some(v) = body.get("selfContractAmount") {
        let parsed = match parse_optional_f64(v) {
            Ok(val) => val,
            Err(msg) => return api_err(StatusCode::BAD_REQUEST, 1001, format!("字段 selfContractAmount {}", msg), rid).into_response(),
        };
        if pushed > 0 { qb.push(", "); }
        qb.push(r#""selfContractAmount" = "#);
        qb.push_bind(parsed);
        pushed += 1;
    }
    if pushed > 0 { qb.push(", "); }
    qb.push(r#""version" = "version" + 1, "updatedAt" = CURRENT_TIMESTAMP WHERE id = "#);
    qb.push_bind(id.to_string());
    qb.push(r#" AND "version" = "#);
    qb.push_bind(ver);
    match qb.build().execute(pool).await {
        Ok(r) if r.rows_affected() == 1 => {
            write_operation_log(pool, Some(user), "Project", "修改项目", "PUT", &format!("/api/projects/{}", id), Some(Value::Object(body.clone())), Some(id), rid.clone(), true, None).await;
            let sel = format!("SELECT {} FROM \"Project\" WHERE id=$1", select_full(&m));
            if let Ok(Some(row)) = sqlx::query(&sel).bind(id).fetch_optional(pool).await {
                return ok_resp(StatusCode::OK, row_json(&row, &m), rid);
            }
            ok_resp(StatusCode::OK, json!({"id": id}), rid)
        }
        Ok(_) => api_err(StatusCode::CONFLICT, 40900, "数据已被其他用户修改，请刷新后重试", rid).into_response(),
        Err(e) => api_err(StatusCode::BAD_REQUEST, 1001, sanitize_db_err(&e), rid).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_datetime_and_bind_value_handles_strings_and_empty_optional() {
        assert!(parse_datetime_value("2026-12-26T10:00:00Z").is_some());
        assert!(parse_datetime_value("2026-12-26 10:00:00").is_some());
        assert!(parse_datetime_value("2026-12-26T10:00:00").is_some());
        assert!(parse_datetime_value("2026-12-26").is_some());
        assert!(parse_datetime_value("not-a-date").is_none());

        let opt_int = ColumnMeta { field: "age".into(), ty: "Int".into(), optional: true, id: false, updated_at: false, has_default: false };
        let req_int = ColumnMeta { field: "age".into(), ty: "Int".into(), optional: false, id: false, updated_at: false, has_default: false };
        assert!(bind_value(sqlx::QueryBuilder::new("SELECT "), &opt_int, &json!("")).is_ok());
        assert!(bind_value(sqlx::QueryBuilder::new("SELECT "), &opt_int, &json!("42")).is_ok());
        assert!(bind_value(sqlx::QueryBuilder::new("SELECT "), &req_int, &json!("")).is_err());
        assert!(bind_value(sqlx::QueryBuilder::new("SELECT "), &opt_int, &json!("abc")).is_err());

        assert_eq!(parse_optional_f64(&json!(null)).unwrap(), None);
        assert_eq!(parse_optional_f64(&json!("")).unwrap(), None);
        assert_eq!(parse_optional_f64(&json!(" 123.45 ")).unwrap(), Some(123.45));
        assert!(parse_optional_f64(&json!("NaN")).is_err());
    }
}
