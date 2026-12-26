//! 云端供应商（`Supplier`）与导入任务查询（`ImportTask`）等模块的原生 PG handler。
//! 字段、状态码、分页与权限码对齐 NestJS `supplier.controller.ts` / `import-task.controller.ts`。

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{NaiveDateTime, SecondsFormat, Utc};
use serde_json::{json, Map, Value};
use sqlx::{Postgres, QueryBuilder, Row};
use std::collections::HashMap;

use crate::auth::{authenticate, request_id_from_headers, ApiError};
use crate::cloud::import_worker;
use crate::AppState;

fn envelope(status: StatusCode, data: Value, rid: Option<String>) -> Response {
    (status, Json(json!({
        "code": 0,
        "data": data,
        "message": "ok",
        "timestamp": Utc::now().timestamp_millis(),
        "requestId": rid,
    })))
    .into_response()
}

fn err(status: StatusCode, code: i32, msg: impl Into<String>, rid: Option<String>) -> ApiError {
    ApiError::new(status, code, msg, rid)
}

fn ts(dt: Option<NaiveDateTime>) -> Value {
    match dt {
        Some(d) => json!(d.and_utc().to_rfc3339_opts(SecondsFormat::Millis, true)),
        None => Value::Null,
    }
}

fn supplier_to_json(r: &sqlx::postgres::PgRow) -> Value {
    let s = |k: &str| r.try_get::<Option<String>, _>(k).unwrap_or(None);
    json!({
        "id": r.get::<String, _>("id"),
        "name": s("name"),
        "legalPerson": s("legalPerson"),
        "legalPhone": s("legalPhone"),
        "contractAuthPerson": s("contractAuthPerson"),
        "contractAuthPhone": s("contractAuthPhone"),
        "contractAuthIdNo": s("contractAuthIdNo"),
        "contactName": s("contactName"),
        "contactPhone": s("contactPhone"),
        "contactEmail": s("contactEmail"),
        "bankName": s("bankName"),
        "bankAccount": s("bankAccount"),
        "address": s("address"),
        "remark": s("remark"),
        "status": r.try_get::<Option<i32>, _>("status").ok().flatten(),
        "projectId": s("projectId"),
        "createdAt": ts(r.try_get("createdAt").ok()),
        "version": r.try_get::<i32, _>("version").unwrap_or(0),
        "updatedAt": ts(r.try_get("updatedAt").ok()),
    })
}

fn project_id_from_req(headers: &HeaderMap, query: &HashMap<String, String>) -> Option<String> {
    headers.get("x-project-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| query.get("projectId").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
}

fn require_pid(headers: &HeaderMap, query: &HashMap<String, String>, rid: Option<String>) -> Result<String, ApiError> {
    project_id_from_req(headers, query).ok_or_else(|| {
        err(
            StatusCode::BAD_REQUEST,
            1412,
            "缺少项目上下文（x-project-id），请刷新页面或重新登录选择项目",
            rid,
        )
    })
}

async fn assert_member(state: &AppState, user_id: &str, is_super: bool, pid: &str, rid: Option<String>) -> Result<(), ApiError> {
    if is_super {
        return Ok(());
    }
    let Some(pool) = &state.pool else {
        return Err(err(StatusCode::INTERNAL_SERVER_ERROR, 1500, "数据库未配置", rid));
    };
    let ok: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "ProjectMember" WHERE "projectId"=$1 AND "userId"=$2)"#)
        .bind(pid)
        .bind(user_id)
        .fetch_one(pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("校验项目成员失败: {}", e), rid.clone()))?;
    if !ok {
        return Err(err(StatusCode::FORBIDDEN, 1411, "无权访问该项目", rid));
    }
    Ok(())
}

async fn get_supplier_share_scope(pool: &sqlx::PgPool, rid: Option<String>) -> Result<String, ApiError> {
    let val: Option<String> = sqlx::query_scalar(r#"SELECT value FROM "SysParam" WHERE key='supplier.share.scope'"#)
        .fetch_optional(pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询供应商共享范围失败: {}", e), rid))?;
    Ok(val.unwrap_or_else(|| "GLOBAL".into()))
}

pub async fn list_suppliers(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    if !user.has_permission("supplier:view") {
        return Err(err(StatusCode::FORBIDDEN, 1403, "无权限：supplier:view", rid));
    }
    let pid = require_pid(&headers, &query, rid.clone())?;
    assert_member(&state, &user.user_id, user.is_super_admin, &pid, rid.clone()).await?;
    let pool = state.pool.as_ref().ok_or_else(|| err(StatusCode::SERVICE_UNAVAILABLE, 1503, "数据库未初始化", rid.clone()))?;
    let (page, page_size, skip) = crate::cloud::schema::paginate(&query);

    let scope = get_supplier_share_scope(pool, rid.clone()).await?;

    let mut cq: QueryBuilder<Postgres> = QueryBuilder::new(r#"SELECT COUNT(*)::bigint FROM "Supplier" WHERE 1=1"#);
    let mut lq: QueryBuilder<Postgres> = QueryBuilder::new(r#"SELECT * FROM "Supplier" WHERE 1=1"#);
    for qb in [&mut cq, &mut lq] {
        if scope == "PROJECT" {
            qb.push(r#" AND ("projectId" = "#);
            qb.push_bind(pid.clone());
            qb.push(r#" OR "projectId" IS NULL)"#);
        }
        if let Some(kw) = query.get("keyword").filter(|s| !s.is_empty()) {
            qb.push(r#" AND (name ILIKE "#);
            qb.push_bind(format!("%{}%", kw));
            qb.push(r#" OR "legalPerson" ILIKE "#);
            qb.push_bind(format!("%{}%", kw));
            qb.push(")");
        }
        if let Some(st) = query.get("status").filter(|s| !s.is_empty()) {
            let n = st.parse::<i32>()
                .map_err(|_| err(StatusCode::BAD_REQUEST, 1001, "status 参数必须为整数", rid.clone()))?;
            qb.push(" AND status = ");
            qb.push_bind(n);
        }
    }
    let total: i64 = cq.build_query_scalar::<i64>().fetch_one(pool).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询供应商总数失败: {}", e), rid.clone()))?;
    lq.push(r#" ORDER BY "createdAt" DESC, id DESC LIMIT "#);
    lq.push_bind(page_size);
    lq.push(" OFFSET ");
    lq.push_bind(skip);
    let rows = lq.build().fetch_all(pool).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询供应商列表失败: {}", e), rid.clone()))?;
    let list: Vec<Value> = rows.iter().map(supplier_to_json).collect();
    Ok(envelope(StatusCode::OK, json!({ "list": list, "total": total, "page": page, "pageSize": page_size }), rid))
}

pub async fn get_supplier(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    if !user.has_permission("supplier:view") {
        return Err(err(StatusCode::FORBIDDEN, 1403, "无权限：supplier:view", rid));
    }
    let pool = state.pool.as_ref().ok_or_else(|| err(StatusCode::SERVICE_UNAVAILABLE, 1503, "数据库未初始化", rid.clone()))?;
    let row = sqlx::query(r#"SELECT * FROM "Supplier" WHERE id=$1"#)
        .bind(&id)
        .fetch_optional(pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, e.to_string(), rid.clone()))?
        .ok_or_else(|| err(StatusCode::NOT_FOUND, 1404, "供应商不存在", rid.clone()))?;
    // 项目级供应商隔离：当 supplier.share.scope=PROJECT 且非超管时，仅允许查看本项目或全局共享（projectId 为空）供应商
    if !user.is_super_admin {
        let scope = get_supplier_share_scope(pool, rid.clone()).await?;
        if scope == "PROJECT" {
            let owner_pid: Option<String> = row.try_get("projectId").ok().flatten();
            if let Some(op) = owner_pid.filter(|s| !s.trim().is_empty()) {
                assert_member(&state, &user.user_id, false, &op, rid.clone()).await?;
            }
        }
    }
    Ok(envelope(StatusCode::OK, supplier_to_json(&row), rid))
}

pub async fn create_supplier(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::POST).await?;
    if !user.has_permission("supplier:edit") {
        return Err(err(StatusCode::FORBIDDEN, 1403, "无权限：supplier:edit", rid));
    }
    let empty_q = HashMap::new();
    let _pid_ctx = require_pid(&headers, &empty_q, rid.clone())?;
    assert_member(&state, &user.user_id, user.is_super_admin, &_pid_ctx, rid.clone()).await?;
    let pool = state.pool.as_ref().ok_or_else(|| err(StatusCode::SERVICE_UNAVAILABLE, 1503, "数据库未初始化", rid.clone()))?;
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if name.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, 1001, "供应商名称不能为空", rid));
    }
    let exists: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Supplier" WHERE name=$1)"#)
        .bind(&name)
        .fetch_one(pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("检查供应商名称失败: {}", e), rid.clone()))?;
    if exists {
        return Err(err(StatusCode::BAD_REQUEST, 1001, "供应商名称已存在（系统内唯一）", rid));
    }
    let scope = get_supplier_share_scope(pool, rid.clone()).await?;
    let owner_pid = if scope == "PROJECT" { Some(_pid_ctx) } else { None };

    let id = uuid::Uuid::new_v4().to_string();
    let now = Utc::now().naive_utc();
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).map(|x| x.to_string());
    let status = body.get("status").and_then(|v| v.as_i64()).map(|v| v as i32).or(Some(1));
    sqlx::query(
        r#"INSERT INTO "Supplier" (id, name, "legalPerson", "legalPhone", "contactName", "contactPhone", "contactEmail", "contractAuthPerson", "contractAuthPhone", "contractAuthIdNo", address, "bankName", "bankAccount", remark, status, "projectId", "createdAt", "updatedAt")
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$17)"#,
    )
    .bind(&id)
    .bind(&name)
    .bind(s("legalPerson"))
    .bind(s("legalPhone"))
    .bind(s("contactName"))
    .bind(s("contactPhone"))
    .bind(s("contactEmail"))
    .bind(s("contractAuthPerson"))
    .bind(s("contractAuthPhone"))
    .bind(s("contractAuthIdNo"))
    .bind(s("address"))
    .bind(s("bankName"))
    .bind(s("bankAccount"))
    .bind(s("remark"))
    .bind(status)
    .bind(owner_pid)
    .bind(now)
    .execute(pool)
    .await
    .map_err(|e| err(StatusCode::BAD_REQUEST, 1001, format!("创建供应商失败: {}", e), rid.clone()))?;

    let row = sqlx::query(r#"SELECT * FROM "Supplier" WHERE id=$1"#)
        .bind(&id)
        .fetch_one(pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询新建供应商失败: {}", e), rid.clone()))?;
    Ok(envelope(StatusCode::CREATED, supplier_to_json(&row), rid))
}

pub async fn list_import_tasks(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    let pool = state.pool.as_ref().ok_or_else(|| err(StatusCode::SERVICE_UNAVAILABLE, 1503, "数据库未初始化", rid.clone()))?;
    let (page, page_size, skip) = crate::cloud::schema::paginate(&query);

    let mut cq: QueryBuilder<Postgres> = QueryBuilder::new(r#"SELECT COUNT(*)::bigint FROM "ImportTask" WHERE 1=1"#);
    let mut lq: QueryBuilder<Postgres> = QueryBuilder::new(r#"SELECT * FROM "ImportTask" WHERE 1=1"#);
    for qb in [&mut cq, &mut lq] {
        if !user.is_super_admin {
            qb.push(r#" AND "userId" = "#);
            qb.push_bind(user.user_id.clone());
        }
        if let Some(pid) = project_id_from_req(&headers, &query) {
            qb.push(r#" AND ("projectId" = "#);
            qb.push_bind(pid);
            qb.push(" OR \"projectId\" IS NULL)");
        }
        if let Some(st) = query.get("status").filter(|s| !s.is_empty()) {
            qb.push(" AND status = ");
            qb.push_bind(st.clone());
        }
    }
    let total: i64 = cq.build_query_scalar::<i64>().fetch_one(pool).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询导入任务总数失败: {}", e), rid.clone()))?;
    lq.push(r#" ORDER BY "createdAt" DESC LIMIT "#);
    lq.push_bind(page_size);
    lq.push(" OFFSET ");
    lq.push_bind(skip);
    let rows = lq.build().fetch_all(pool).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询导入任务列表失败: {}", e), rid.clone()))?;
    let list: Vec<Value> = rows.iter().map(import_worker::row_to_task).collect();
    Ok(envelope(StatusCode::OK, json!({ "list": list, "total": total, "page": page, "pageSize": page_size }), rid))
}

pub async fn get_import_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    let pool = state.pool.as_ref().ok_or_else(|| err(StatusCode::SERVICE_UNAVAILABLE, 1503, "数据库未初始化", rid.clone()))?;
    let row = sqlx::query(r#"SELECT * FROM "ImportTask" WHERE id=$1"#)
        .bind(&id)
        .fetch_optional(pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, e.to_string(), rid.clone()))?
        .ok_or_else(|| err(StatusCode::NOT_FOUND, 1404, "导入任务不存在", rid.clone()))?;
    let owner: Option<String> = row.try_get("userId").unwrap_or(None);
    if !user.is_super_admin && owner.as_deref() != Some(user.user_id.as_str()) {
        return Err(err(StatusCode::NOT_FOUND, 1404, "导入任务不存在", rid));
    }
    Ok(envelope(StatusCode::OK, import_worker::row_to_task(&row), rid))
}

pub fn dict_type_list_placeholder() -> Map<String, Value> {
    Map::new()
}

pub async fn list_dict_types(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    if !(user.has_permission("dict:view") || user.has_permission("system:config")) {
        return Err(err(StatusCode::FORBIDDEN, 1403, "无权限：dict:view", rid));
    }
    let pool = state.pool.as_ref().ok_or_else(|| err(StatusCode::SERVICE_UNAVAILABLE, 1503, "数据库未初始化", rid.clone()))?;
    let (page, page_size, skip) = crate::cloud::schema::paginate(&query);
    let kw = query.get("keyword").filter(|s| !s.is_empty());
    let total: i64 = if let Some(k) = kw {
        sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "DictType" WHERE code ILIKE $1 OR name ILIKE $1"#).bind(format!("%{}%", k)).fetch_one(pool).await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询字典类型总数失败: {}", e), rid.clone()))?
    } else {
        sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "DictType""#).fetch_one(pool).await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询字典类型总数失败: {}", e), rid.clone()))?
    };
    let rows = if let Some(k) = kw {
        sqlx::query(r#"SELECT *, (SELECT COUNT(*) FROM "DictItem" di WHERE di."typeCode" = t.code)::int AS "itemCount" FROM "DictType" t WHERE code ILIKE $1 OR name ILIKE $1 ORDER BY sort ASC, "createdAt" ASC LIMIT $2 OFFSET $3"#)
            .bind(format!("%{}%", k)).bind(page_size).bind(skip).fetch_all(pool).await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询字典类型列表失败: {}", e), rid.clone()))?
    } else {
        sqlx::query(r#"SELECT *, (SELECT COUNT(*) FROM "DictItem" di WHERE di."typeCode" = t.code)::int AS "itemCount" FROM "DictType" t ORDER BY sort ASC, "createdAt" ASC LIMIT $1 OFFSET $2"#)
            .bind(page_size).bind(skip).fetch_all(pool).await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询字典类型列表失败: {}", e), rid.clone()))?
    };
    let list: Vec<Value> = rows.iter().map(|r| json!({
        "id": r.get::<String, _>("id"),
        "code": r.get::<String, _>("code"),
        "name": r.get::<String, _>("name"),
        "remark": r.try_get::<Option<String>, _>("remark").unwrap_or(None),
        "sort": r.get::<i32, _>("sort"),
        "status": r.get::<i32, _>("status"),
        "isSystem": r.get::<bool, _>("isSystem"),
        "scope": r.get::<String, _>("scope"),
        "itemCount": r.try_get::<i32, _>("itemCount").unwrap_or(0),
        "createdAt": ts(r.try_get("createdAt").ok()),
        "updatedAt": ts(r.try_get("updatedAt").ok()),
    })).collect();
    Ok(envelope(StatusCode::OK, json!({ "list": list, "total": total, "page": page, "pageSize": page_size }), rid))
}

pub async fn list_dict_items(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    if !(user.has_permission("dict:view") || user.has_permission("system:config")) {
        return Err(err(StatusCode::FORBIDDEN, 1403, "无权限：dict:view", rid));
    }
    let pool = state.pool.as_ref().ok_or_else(|| err(StatusCode::SERVICE_UNAVAILABLE, 1503, "数据库未初始化", rid.clone()))?;
    let (page, page_size, skip) = crate::cloud::schema::paginate(&query);
    let tc = query.get("typeCode").filter(|s| !s.is_empty());
    let (total, rows) = if let Some(t) = tc {
        let total: i64 = sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "DictItem" WHERE "typeCode"=$1"#)
            .bind(t).fetch_one(pool).await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询字典项总数失败: {}", e), rid.clone()))?;
        let rows = sqlx::query(r#"SELECT * FROM "DictItem" WHERE "typeCode"=$1 ORDER BY "sortOrder" ASC, "createdAt" ASC LIMIT $2 OFFSET $3"#)
            .bind(t).bind(page_size).bind(skip).fetch_all(pool).await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询字典项列表失败: {}", e), rid.clone()))?;
        (total, rows)
    } else {
        let total: i64 = sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "DictItem""#)
            .fetch_one(pool).await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询字典项总数失败: {}", e), rid.clone()))?;
        let rows = sqlx::query(r#"SELECT * FROM "DictItem" ORDER BY "sortOrder" ASC, "createdAt" ASC LIMIT $1 OFFSET $2"#)
            .bind(page_size).bind(skip).fetch_all(pool).await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询字典项列表失败: {}", e), rid.clone()))?;
        (total, rows)
    };
    let list: Vec<Value> = rows.iter().map(|r| json!({
        "id": r.get::<String, _>("id"),
        "typeCode": r.get::<String, _>("typeCode"),
        "itemCode": r.get::<String, _>("itemCode"),
        "itemName": r.get::<String, _>("itemName"),
        "sortOrder": r.get::<i32, _>("sortOrder"),
        "status": r.get::<i32, _>("status"),
        "color": r.try_get::<Option<String>, _>("color").unwrap_or(None),
        "remark": r.try_get::<Option<String>, _>("remark").unwrap_or(None),
        "extField1": r.try_get::<Option<String>, _>("extField1").unwrap_or(None),
        "createdAt": ts(r.try_get("createdAt").ok()),
        "updatedAt": ts(r.try_get("updatedAt").ok()),
    })).collect();
    Ok(envelope(StatusCode::OK, json!({ "list": list, "total": total, "page": page, "pageSize": page_size }), rid))
}

pub async fn list_contracts_cloud(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    if !user.has_permission("contract:view") {
        return Err(err(StatusCode::FORBIDDEN, 1403, "无权限：contract:view", rid));
    }
    let pool = state.pool.as_ref().ok_or_else(|| err(StatusCode::SERVICE_UNAVAILABLE, 1503, "数据库未初始化", rid.clone()))?;
    let pid = project_id_from_req(&headers, &query);
    if let Some(p) = &pid {
        assert_member(&state, &user.user_id, user.is_super_admin, p, rid.clone()).await?;
    }
    let (page, page_size, skip) = crate::cloud::schema::paginate(&query);

    let mut cq: QueryBuilder<Postgres> = QueryBuilder::new(r#"SELECT COUNT(*)::bigint FROM "Contract" c WHERE 1=1"#);
    let mut lq: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"SELECT c.id, c."projectId", c.code, c.name, c."typeCode", c."subTypeCode", c."supplierId",
           c."signDate", c."amount"::float8 AS "amount", c."taxRatePct"::float8 AS "taxRatePct",
           c."paymentMethodCode", c."execStatus", c.status, c.remark, c."createdAt", c.version, c."updatedAt"
           FROM "Contract" c WHERE 1=1"#,
    );
    for qb in [&mut cq, &mut lq] {
        if let Some(p) = &pid {
            qb.push(r#" AND c."projectId" = "#);
            qb.push_bind(p.clone());
        } else if !user.is_super_admin {
            qb.push(r#" AND EXISTS (SELECT 1 FROM "ProjectMember" pm WHERE pm."projectId" = c."projectId" AND pm."userId" = "#);
            qb.push_bind(user.user_id.clone());
            qb.push(")");
        }
        if let Some(kw) = query.get("keyword").filter(|s| !s.is_empty()) {
            qb.push(r#" AND (c.name ILIKE "#);
            qb.push_bind(format!("%{}%", kw));
            qb.push(r#" OR c.code ILIKE "#);
            qb.push_bind(format!("%{}%", kw));
            qb.push(")");
        }
        if let Some(st) = query.get("status").filter(|s| !s.is_empty()) {
            qb.push(r#" AND c.status = "#);
            qb.push_bind(st.clone());
        }
    }
    let total: i64 = cq.build_query_scalar::<i64>().fetch_one(pool).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询合同总数失败: {}", e), rid.clone()))?;
    lq.push(r#" ORDER BY c."createdAt" DESC, c.id DESC LIMIT "#);
    lq.push_bind(page_size);
    lq.push(" OFFSET ");
    lq.push_bind(skip);
    let rows = lq.build().fetch_all(pool).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, format!("查询合同列表失败: {}", e), rid.clone()))?;
    let list: Vec<Value> = rows.iter().map(|r| json!({
        "id": r.get::<String, _>("id"),
        "projectId": r.get::<String, _>("projectId"),
        "code": r.try_get::<Option<String>, _>("code").unwrap_or(None),
        "name": r.get::<String, _>("name"),
        "typeCode": r.try_get::<Option<String>, _>("typeCode").unwrap_or(None),
        "subTypeCode": r.try_get::<Option<String>, _>("subTypeCode").unwrap_or(None),
        "supplierId": r.try_get::<Option<String>, _>("supplierId").unwrap_or(None),
        "signDate": ts(r.try_get("signDate").ok()),
        "amount": r.try_get::<Option<f64>, _>("amount").ok().flatten(),
        "taxRatePct": r.try_get::<Option<f64>, _>("taxRatePct").ok().flatten(),
        "paymentMethodCode": r.try_get::<Option<String>, _>("paymentMethodCode").unwrap_or(None),
        "execStatus": r.try_get::<Option<String>, _>("execStatus").unwrap_or(None),
        "status": r.try_get::<Option<String>, _>("status").unwrap_or(None),
        "remark": r.try_get::<Option<String>, _>("remark").unwrap_or(None),
        "createdAt": ts(r.try_get("createdAt").ok()),
        "version": r.try_get::<i32, _>("version").unwrap_or(0),
        "updatedAt": ts(r.try_get("updatedAt").ok()),
    })).collect();
    Ok(envelope(StatusCode::OK, json!({ "list": list, "total": total, "page": page, "pageSize": page_size }), rid))
}

pub async fn get_contract_cloud(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    if !user.has_permission("contract:view") {
        return Err(err(StatusCode::FORBIDDEN, 1403, "无权限：contract:view", rid));
    }
    let pool = state.pool.as_ref().ok_or_else(|| err(StatusCode::SERVICE_UNAVAILABLE, 1503, "数据库未初始化", rid.clone()))?;
    let row = sqlx::query(r#"SELECT id, "projectId", code, name, "amount"::float8 AS amount, status, "createdAt", "updatedAt" FROM "Contract" WHERE id=$1"#)
        .bind(&id)
        .fetch_optional(pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, 1500, e.to_string(), rid.clone()))?
        .ok_or_else(|| err(StatusCode::NOT_FOUND, 1404, "合同不存在", rid.clone()))?;
    let pid: String = row.get("projectId");
    assert_member(&state, &user.user_id, user.is_super_admin, &pid, rid.clone()).await?;
    Ok(envelope(StatusCode::OK, json!({
        "id": row.get::<String, _>("id"),
        "projectId": pid,
        "code": row.try_get::<Option<String>, _>("code").unwrap_or(None),
        "name": row.get::<String, _>("name"),
        "amount": row.try_get::<Option<f64>, _>("amount").ok().flatten(),
        "status": row.try_get::<Option<String>, _>("status").unwrap_or(None),
        "createdAt": ts(row.try_get("createdAt").ok()),
        "updatedAt": ts(row.try_get("updatedAt").ok()),
    }), rid))
}
