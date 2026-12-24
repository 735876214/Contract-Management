//! 基于 Prisma 模型元数据白名单的通用只读列表/详情查询器（直连 PG，值全部参数化）。
//! 用于承接已定义标准列表路由但尚未编写专用业务 service 的模块，保持 `{list,total,page,pageSize}` 分页与项目隔离。

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{NaiveDateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use sqlx::{Postgres, QueryBuilder, Row};
use std::collections::HashMap;

use crate::auth::{authenticate, request_id_from_headers, ApiError};
use crate::cloud::schema::{find_model, has_column, paginate, quote_col, quote_ident, ModelMeta};
use crate::AppState;

fn envelope(data: Value, rid: Option<String>) -> Response {
    (StatusCode::OK, Json(json!({
        "code": 0,
        "data": data,
        "message": "ok",
        "timestamp": Utc::now().timestamp_millis(),
        "requestId": rid,
    })))
    .into_response()
}

fn pg_row_to_value(r: &sqlx::postgres::PgRow, m: &ModelMeta) -> Value {
    let mut map = serde_json::Map::new();
    for c in &m.columns {
        let v = match c.ty.as_str() {
            "String" => r.try_get::<Option<String>, _>(c.field.as_str()).ok().flatten().map(Value::String).unwrap_or(Value::Null),
            "Int" => r.try_get::<Option<i32>, _>(c.field.as_str()).ok().flatten().map(|n| json!(n)).unwrap_or(Value::Null),
            "BigInt" => r.try_get::<Option<i64>, _>(c.field.as_str()).ok().flatten().map(|n| json!(n)).unwrap_or(Value::Null),
            "Boolean" => r.try_get::<Option<bool>, _>(c.field.as_str()).ok().flatten().map(|b| json!(b)).unwrap_or(Value::Null),
            "DateTime" => r
                .try_get::<Option<NaiveDateTime>, _>(c.field.as_str())
                .ok()
                .flatten()
                .map(|d| json!(d.and_utc().to_rfc3339_opts(SecondsFormat::Millis, true)))
                .unwrap_or(Value::Null),
            "Json" => r.try_get::<Option<Value>, _>(c.field.as_str()).ok().flatten().unwrap_or(Value::Null),
            "Float" => r.try_get::<Option<f64>, _>(c.field.as_str()).ok().flatten().map(|n| json!(n)).unwrap_or(Value::Null),
            "Decimal" => {
                // SQL 查询时已将 numeric 转 float8 别名；若查询中未 cast 则回退 null
                r.try_get::<Option<f64>, _>(format!("__num_{}", c.field).as_str()).ok().flatten().map(|n| json!(n)).unwrap_or(Value::Null)
            }
            _ => Value::Null,
        };
        map.insert(c.field.clone(), v);
    }
    Value::Object(map)
}

fn select_list_for(m: &ModelMeta, alias: &str) -> String {
    let prefix = if alias.is_empty() { String::new() } else { format!("{}. ", alias) };
    let cols: Vec<String> = m.columns.iter().map(|c| {
        let q = format!("{}\"{}\"", if alias.is_empty() { String::new() } else { format!("{}.", alias) }, c.field);
        let _ = prefix;
        if c.ty == "Decimal" {
            format!("{}::float8 AS \"__num_{}\"", q, c.field)
        } else {
            q
        }
    }).collect();
    cols.join(", ")
}

pub fn make_list_handler(
    model_name: &'static str,
    view_permission: &'static str,
) -> axum::routing::MethodRouter<AppState> {
    axum::routing::get(move |State(state): State<AppState>, headers: HeaderMap, Query(query): Query<HashMap<String, String>>| async move {
        list_model_rows(model_name, view_permission, state, headers, query).await
    })
}

async fn list_model_rows(
    model_name: &str,
    view_permission: &str,
    state: AppState,
    headers: HeaderMap,
    query: HashMap<String, String>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    if !view_permission.is_empty() && !user.has_permission(view_permission) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, 1403, format!("无权限：{}", view_permission), rid));
    }
    let pool = state.pool.as_ref().ok_or_else(|| ApiError::internal("数据库未配置", rid.clone()))?;
    let m = find_model(model_name).ok_or_else(|| ApiError::internal("未知数据模型", rid.clone()))?;
    let (page, page_size, skip) = paginate(&query);

    let mut cq: QueryBuilder<Postgres> = QueryBuilder::new(format!("SELECT COUNT(*)::bigint FROM {} t WHERE 1=1", quote_ident(&m.name)));
    let mut lq: QueryBuilder<Postgres> = QueryBuilder::new(format!("SELECT {} FROM {} t WHERE 1=1", select_list_for(&m, "t"), quote_ident(&m.name)));

    for qb in [&mut cq, &mut lq] {
        if has_column(&m, "projectId") {
            let pid = headers.get("x-project-id").and_then(|v| v.to_str().ok()).or_else(|| query.get("projectId").map(|s| s.as_str()));
            if let Some(pid) = pid.filter(|s| !s.is_empty()) {
                qb.push(r#" AND t."projectId" = "#);
                qb.push_bind(pid.to_string());
            } else if !user.is_super_admin {
                qb.push(r#" AND EXISTS (SELECT 1 FROM "ProjectMember" pm WHERE pm."projectId" = t."projectId" AND pm."userId" = "#);
                qb.push_bind(user.user_id.clone());
                qb.push(")");
            }
        }
        if let Some(kw) = query.get("keyword").filter(|s| !s.is_empty()) {
            let mut text_cols: Vec<&str> = Vec::new();
            for cand in ["name", "title", "code"] {
                if has_column(&m, cand) { text_cols.push(cand); }
            }
            if !text_cols.is_empty() {
                qb.push(" AND (");
                for (i, col) in text_cols.iter().enumerate() {
                    if i > 0 { qb.push(" OR "); }
                    qb.push(format!("t.\"{}\" ILIKE ", col));
                    qb.push_bind(format!("%{}%", kw));
                }
                qb.push(")");
            }
        }
        if let Some(st) = query.get("status").filter(|s| !s.is_empty()) {
            if has_column(&m, "status") {
                qb.push(" AND t.\"status\" = ");
                qb.push_bind(st.clone());
            }
        }
    }
    let total: i64 = cq.build_query_scalar::<i64>().fetch_one(pool).await.unwrap_or(0);
    if has_column(&m, "createdAt") {
        lq.push(r#" ORDER BY t."createdAt" DESC"#);
        if has_column(&m, "id") { lq.push(r#", t.id DESC"#); }
    } else if has_column(&m, "id") {
        lq.push(" ORDER BY t.id ASC");
    }
    lq.push(" LIMIT ");
    lq.push_bind(page_size);
    lq.push(" OFFSET ");
    lq.push_bind(skip);

    let rows = lq.build().fetch_all(pool).await.map_err(|e| ApiError::internal(format!("查询 {} 失败: {}", model_name, e), rid.clone()))?;
    let list: Vec<Value> = rows.iter().map(|r| pg_row_to_value(r, &m)).collect();
    Ok(envelope(json!({ "list": list, "total": total, "page": page, "pageSize": page_size }), rid))
}

pub fn make_detail_handler(model_name: &'static str) -> axum::routing::MethodRouter<AppState> {
    axum::routing::get(move |State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>| async move {
        let rid = request_id_from_headers(&headers);
        let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
        let pool = state.pool.as_ref().ok_or_else(|| ApiError::internal("数据库未配置", rid.clone()))?;
        let m = find_model(model_name).ok_or_else(|| ApiError::internal("未知数据模型", rid.clone()))?;
        let sql = format!("SELECT {} FROM {} WHERE \"id\" = $1 LIMIT 1", select_list_for(&m, ""), quote_ident(&m.name));
        let row = sqlx::query(&sql).bind(&id).fetch_optional(pool).await
            .map_err(|e| ApiError::internal(format!("查询详情失败: {}", e), rid.clone()))?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, 1404, "记录不存在", rid.clone()))?;
        let v = pg_row_to_value(&row, &m);
        if has_column(&m, "projectId") && !user.is_super_admin {
            if let Some(pid) = v.get("projectId").and_then(|x| x.as_str()) {
                let is_member: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "ProjectMember" WHERE "projectId"=$1 AND "userId"=$2)"#)
                    .bind(pid).bind(&user.user_id).fetch_one(pool).await.unwrap_or(false);
                if !is_member {
                    return Err(ApiError::new(StatusCode::FORBIDDEN, 1411, "无权访问该项目", rid));
                }
            }
        }
        Ok(envelope(v, rid))
    })
}

pub fn _unused_quote(m: &ModelMeta, f: &str) -> Option<String> { quote_col(m, f) }
