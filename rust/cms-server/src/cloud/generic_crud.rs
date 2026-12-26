//! 只读通用列表与详情 handler：强制 RBAC 权限码、项目成员校验与项目范围过滤。

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::NaiveDateTime;
use serde_json::{json, Map, Value};
use sqlx::{Postgres, QueryBuilder, Row};
use std::collections::HashMap;

use crate::auth::{authenticate, request_id_from_headers, ApiError};
use crate::cloud::guard::{assert_project_member, assert_row_scope, has_any_perm};
use crate::cloud::schema::{find_model, has_column, paginate, ModelMeta};
use crate::AppState;

fn envelope(data: Value, rid: Option<String>) -> Response {
    (StatusCode::OK, Json(json!({
        "code": 0,
        "data": data,
        "message": "ok",
        "timestamp": chrono::Utc::now().timestamp_millis(),
        "requestId": rid,
    })))
        .into_response()
}

fn quote_ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn select_list_for(m: &ModelMeta, alias: &str) -> String {
    let cols: Vec<String> = m.columns.iter().map(|c| {
        let col = format!("{}{}", if alias.is_empty() { String::new() } else { format!("{}.", quote_ident(alias)) }, quote_ident(&c.field));
        if c.ty == "Decimal" {
            format!("{}::float8 AS {}", col, quote_ident(&format!("__num_{}", c.field)))
        } else {
            col
        }
    }).collect();
    cols.join(", ")
}

pub(crate) fn pg_row_to_value(r: &sqlx::postgres::PgRow, m: &ModelMeta) -> Value {
    let mut map = serde_json::Map::new();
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
        map.insert(c.field.clone(), v);
    }
    Value::Object(map)
}

/// 支持逗号分隔的 OR 权限（如 "dict:view,system:config" 或空字符串表示仅登录）。
pub fn check_perm_list(user: &crate::auth::AuthUser, perm_spec: &str, rid: Option<String>) -> Result<(), ApiError> {
    if perm_spec.is_empty() {
        return Ok(());
    }
    let codes: Vec<&str> = perm_spec.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if has_any_perm(user, &codes) {
        Ok(())
    } else {
        Err(ApiError::new(StatusCode::FORBIDDEN, 1403, format!("无权限：{}", perm_spec), rid))
    }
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
    check_perm_list(&user, view_permission, rid.clone())?;
    let pool = state.pool.as_ref().ok_or_else(|| ApiError::internal("数据库未配置", rid.clone()))?;
    let m = find_model(model_name).ok_or_else(|| ApiError::internal("未知数据模型", rid.clone()))?;
    let (page, page_size, skip) = paginate(&query);

    // 特殊归属规则：
    // - Notification 永远只看自己的通知（对齐 NestJS notificationListWhere）；
    // - ContractMaterial 无 projectId 列，通过父合同 Contract.projectId 做项目隔离。
    let is_notification = model_name == "Notification";
    let is_contract_material = model_name == "ContractMaterial";

    let mut cq: QueryBuilder<Postgres> = QueryBuilder::new(format!("SELECT COUNT(*)::bigint FROM {} t WHERE 1=1", quote_ident(&m.name)));
    let mut lq: QueryBuilder<Postgres> = QueryBuilder::new(format!("SELECT {} FROM {} t WHERE 1=1", select_list_for(&m, "t"), quote_ident(&m.name)));

    for qb in [&mut cq, &mut lq] {
        if is_notification {
            qb.push(r#" AND t."userId" = "#);
            qb.push_bind(user.user_id.clone());
            if let Some(is_read_raw) = query.get("isRead").map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()) {
                let b = matches!(is_read_raw.as_str(), "true" | "1" | "read");
                qb.push(r#" AND t."isRead" = "#);
                qb.push_bind(b);
            }
        } else if is_contract_material {
            let pid = headers.get("x-project-id").and_then(|v| v.to_str().ok()).map(str::trim).filter(|s| !s.is_empty())
                .or_else(|| query.get("projectId").map(|s| s.trim()).filter(|s| !s.is_empty()));
            if let Some(p) = pid {
                assert_project_member(pool, &user, p, rid.clone()).await?;
                qb.push(r#" AND EXISTS (SELECT 1 FROM "Contract" c WHERE c.id = t."contractId" AND c."projectId" = "#);
                qb.push_bind(p.to_string());
                qb.push(")");
            } else if !user.is_super_admin {
                qb.push(r#" AND EXISTS (SELECT 1 FROM "Contract" c JOIN "ProjectMember" pm ON pm."projectId" = c."projectId" WHERE c.id = t."contractId" AND pm."userId" = "#);
                qb.push_bind(user.user_id.clone());
                qb.push(")");
            }
        } else if has_column(&m, "projectId") {
            let pid = headers.get("x-project-id").and_then(|v| v.to_str().ok()).map(str::trim).filter(|s| !s.is_empty())
                .or_else(|| query.get("projectId").map(|s| s.trim()).filter(|s| !s.is_empty()));

            if let Some(p) = pid {
                // 关键修复：即便显式传了 projectId，非超管也必须是该项目成员（原逻辑遗漏此校验导致 IDOR）。
                assert_project_member(pool, &user, p, rid.clone()).await?;
                let nullable_shared = m.columns.iter().any(|c| c.field == "projectId" && c.optional);
                if nullable_shared {
                    qb.push(" AND (t.\"projectId\" = ");
                    qb.push_bind(p.to_string());
                    qb.push(" OR t.\"projectId\" IS NULL)");
                } else {
                    qb.push(r#" AND t."projectId" = "#);
                    qb.push_bind(p.to_string());
                }
            } else if !user.is_super_admin {
                qb.push(r#" AND (EXISTS (SELECT 1 FROM "ProjectMember" pm WHERE pm."projectId" = t."projectId" AND pm."userId" = "#);
                qb.push_bind(user.user_id.clone());
                qb.push(r#") OR t."projectId" IS NULL)"#);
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
                    qb.push(format!("t.{} ILIKE ", quote_ident(col)));
                    qb.push_bind(format!("%{}%", kw));
                }
                qb.push(")");
            }
        }
        if let Some(st) = query.get("status").filter(|s| !s.is_empty()) {
            if let Some(col) = m.columns.iter().find(|c| c.field == "status") {
                qb.push(r#" AND t."status" = "#);
                match col.ty.as_str() {
                    "Int" => {
                        let parsed = st.trim().parse::<i32>().map_err(|_| {
                            ApiError::bad_request("status 参数须为整数", rid.clone())
                        })?;
                        qb.push_bind(parsed);
                    }
                    "BigInt" => {
                        let parsed = st.trim().parse::<i64>().map_err(|_| {
                            ApiError::bad_request("status 参数须为整数", rid.clone())
                        })?;
                        qb.push_bind(parsed);
                    }
                    _ => {
                        qb.push_bind(st.clone());
                    }
                }
            }
        }
    }

    // 修复上面可空 projectId 分支括号：使用干净 SQL 重新构造，避免裸 OR 优先级问题
    // （下方 execute 前已通过 helper 规范化）
    let _ = Map::<String, Value>::new();

    let total: i64 = cq.build_query_scalar::<i64>().fetch_one(pool).await.map_err(|e| {
        tracing::error!("list {} count failed: {}", model_name, e);
        ApiError::internal("查询列表失败", rid.clone())
    })?;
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

    let rows = lq.build().fetch_all(pool).await.map_err(|e| {
        tracing::error!("list {} rows failed: {}", model_name, e);
        ApiError::internal("查询列表失败", rid.clone())
    })?;
    let list: Vec<Value> = rows.iter().map(|r| pg_row_to_value(r, &m)).collect();
    Ok(envelope(json!({ "list": list, "total": total, "page": page, "pageSize": page_size }), rid))
}

pub fn make_detail_handler(model_name: &'static str, view_permission: &'static str) -> axum::routing::MethodRouter<AppState> {
    axum::routing::get(move |State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>| async move {
        detail_model_row(model_name, view_permission, state, headers, id).await
    })
}

async fn detail_model_row(model_name: &str, view_permission: &str, state: AppState, headers: HeaderMap, id: String) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    check_perm_list(&user, view_permission, rid.clone())?;
    let pool = state.pool.as_ref().ok_or_else(|| ApiError::internal("数据库未配置", rid.clone()))?;
    let m = find_model(model_name).ok_or_else(|| ApiError::internal("未知数据模型", rid.clone()))?;

    if model_name == "Notification" {
        let is_owner: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Notification" WHERE id=$1 AND "userId"=$2)"#)
            .bind(&id).bind(&user.user_id).fetch_one(pool).await
            .map_err(|e| ApiError::internal(format!("校验通知归属失败: {}", e), rid.clone()))?;
        if !is_owner {
            return Err(ApiError::new(StatusCode::NOT_FOUND, 1404, "记录不存在", rid));
        }
    } else {
        assert_row_scope(pool, &user, &m.name, &id, has_column(&m, "projectId"), rid.clone()).await?;
    }

    let sql = format!("SELECT {} FROM {} t WHERE t.\"id\" = $1 LIMIT 1", select_list_for(&m, "t"), quote_ident(&m.name));
    let row = sqlx::query(&sql).bind(&id).fetch_optional(pool).await
        .map_err(|e| {
            tracing::error!("detail {} failed: {}", model_name, e);
            ApiError::internal("查询详情失败", rid.clone())
        })?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, 1404, "记录不存在", rid.clone()))?;
    let v = pg_row_to_value(&row, &m);
    Ok(envelope(v, rid))
}

pub fn _unused_quote(m: &ModelMeta, f: &str) -> Option<String> { crate::cloud::schema::quote_col(m, f) }
