//! 项目模块（已迁移至 Rust + SQLx）：
//! - `GET /api/projects`：分页列表 + 关键字/状态筛选 + 非超管按 ProjectMember 隔离；
//! - `GET /api/projects/:id`：详情（含成员） + 项目级访问校验（防跨项目 IDOR）。

use crate::auth::{authenticate, request_id_from_headers, ApiError, AuthUser};
use crate::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::Json;
use cms_domain::{paginate, ApiResponse};
use chrono::{NaiveDateTime, SecondsFormat};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, QueryBuilder, Row};
use std::collections::HashMap;

fn fmt_ts(v: Option<NaiveDateTime>) -> Value {
    match v {
        Some(dt) => json!(dt.and_utc().to_rfc3339_opts(SecondsFormat::Millis, true)),
        None => Value::Null,
    }
}

fn row_to_project(r: &sqlx::postgres::PgRow) -> Result<Value, sqlx::Error> {
    let created_at: Option<NaiveDateTime> = r.try_get("createdAt")?;
    let updated_at: Option<NaiveDateTime> = r.try_get("updatedAt")?;
    let settlement_start: Option<NaiveDateTime> = r.try_get("settlementStartDate")?;
    let start_date: Option<NaiveDateTime> = r.try_get("startDate")?;
    let end_date: Option<NaiveDateTime> = r.try_get("endDate")?;
    Ok(json!({
        "id": r.try_get::<String, _>("id")?,
        "code": r.try_get::<String, _>("code")?,
        "name": r.try_get::<String, _>("name")?,
        "nameAbbr": r.try_get::<Option<String>, _>("nameAbbr")?,
        "codeAbbr": r.try_get::<Option<String>, _>("codeAbbr")?,
        "branchCompany": r.try_get::<Option<String>, _>("branchCompany")?,
        "branchCompanyAbbr": r.try_get::<Option<String>, _>("branchCompanyAbbr")?,
        "undertaker": r.try_get::<Option<String>, _>("undertaker")?,
        "packageLeader": r.try_get::<Option<String>, _>("packageLeader")?,
        "projectManager": r.try_get::<Option<String>, _>("projectManager")?,
        "selfContractAmount": r.try_get::<Option<f64>, _>("selfContractAmount")?,
        "industryType": r.try_get::<Option<String>, _>("industryType")?,
        "provinceCity": r.try_get::<Option<String>, _>("provinceCity")?,
        "siteLocation": r.try_get::<Option<String>, _>("siteLocation")?,
        "projectAddress": r.try_get::<Option<String>, _>("projectAddress")?,
        "materialOrigin": r.try_get::<Option<String>, _>("materialOrigin")?,
        "status": r.try_get::<Option<String>, _>("status")?,
        "description": r.try_get::<Option<String>, _>("description")?,
        "settlementStartDate": fmt_ts(settlement_start),
        "startDate": fmt_ts(start_date),
        "endDate": fmt_ts(end_date),
        "managerId": r.try_get::<Option<String>, _>("managerId")?,
        "version": r.try_get::<i32, _>("version")?,
        "createdAt": fmt_ts(created_at),
        "updatedAt": fmt_ts(updated_at),
    }))
}

fn query_param<'a>(q: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    q.get(key).map(|s| s.as_str())
}

/// 非超管的项目集合隔离条件（对齐 ProjectService.findAll）
fn apply_member_scope(builder: &mut QueryBuilder<'_, Postgres>, user: &AuthUser) {
    if !user.is_super_admin {
        builder.push(
            r#" AND EXISTS (SELECT 1 FROM "ProjectMember" pm WHERE pm."projectId" = p."id" AND pm."userId" = "#,
        );
        builder.push_bind(user.user_id.clone());
        builder.push(")");
    }
}

/// GET /api/projects?page=&pageSize=&keyword=&status=
pub async fn list_projects(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    if let Some(local_store) = state.local.clone() {
        return crate::local::handlers::local_list_projects(&local_store, &headers, query).await;
    }
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    if !user.has_permission("project:view") {
        return Err(ApiError::forbidden("无权限：project:view", rid));
    }
    let pool = state
        .pool
        .as_ref()
        .ok_or_else(|| ApiError::internal("数据库未配置", rid.clone()))?;

    let page = paginate(
        query_param(&query, "page"),
        query_param(&query, "pageSize"),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;

    // count 查询
    let mut count_builder: QueryBuilder<'_, Postgres> =
        QueryBuilder::new(r#"SELECT COUNT(*)::bigint AS cnt FROM "Project" p WHERE 1=1"#);
    push_base_filters(&mut count_builder, &query);
    apply_member_scope(&mut count_builder, &user);
    let total: i64 = count_builder
        .build_query_scalar::<i64>()
        .fetch_one(pool)
        .await
        .map_err(|e| {
            tracing::error!("项目分页 count 失败: {}", e);
            ApiError::internal("查询项目总数失败", rid.clone())
        })?;

    // list 查询
    let mut list_builder: QueryBuilder<'_, Postgres> = QueryBuilder::new(
        r#"SELECT p."id", p."code", p."name", p."nameAbbr", p."codeAbbr", p."branchCompany",
                  p."branchCompanyAbbr", p."undertaker", p."packageLeader", p."projectManager",
                  p."selfContractAmount"::float8 AS "selfContractAmount", p."industryType",
                  p."provinceCity", p."siteLocation", p."projectAddress", p."materialOrigin",
                  p."status", p."description", p."settlementStartDate", p."startDate", p."endDate",
                  p."managerId", p."version", p."createdAt", p."updatedAt"
           FROM "Project" p WHERE 1=1"#,
    );
    push_base_filters(&mut list_builder, &query);
    apply_member_scope(&mut list_builder, &user);
    list_builder.push(r#" ORDER BY p."createdAt" DESC, p."id" DESC"#);
    list_builder.push(" LIMIT ");
    list_builder.push_bind(page.take as i64);
    list_builder.push(" OFFSET ");
    list_builder.push_bind(page.skip as i64);

    let rows = list_builder
        .build()
        .fetch_all(pool)
        .await
        .map_err(|e| {
            tracing::error!("项目分页列表失败: {}", e);
            ApiError::internal("查询项目列表失败", rid.clone())
        })?;

    let mut list: Vec<Value> = Vec::with_capacity(rows.len());
    for r in &rows {
        list.push(row_to_project(r).map_err(|e| ApiError::internal(format!("序列化项目失败: {}", e), rid.clone()))?);
    }

    // 批量加载当前页成员，避免 N+1
    if !list.is_empty() {
        let ids: Vec<String> = rows
            .iter()
            .filter_map(|r| r.try_get::<String, _>("id").ok())
            .collect();
        let members = load_members(pool, &ids).await.map_err(|e| {
            tracing::error!("加载项目成员失败: {}", e);
            ApiError::internal("查询项目成员失败", rid.clone())
        })?;
        for p in &mut list {
            let pid = p.get("id").and_then(|v| v.as_str()).unwrap_or_default().to_string();
            p["members"] = json!(members.get(&pid).cloned().unwrap_or_default());
        }
    }

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "list": list,
            "total": total,
            "page": page.page,
            "pageSize": page.page_size,
        }),
        rid,
    )))
}

fn push_base_filters(builder: &mut QueryBuilder<'_, Postgres>, query: &HashMap<String, String>) {
    if let Some(kw) = query_param(query, "keyword").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let pattern = format!("%{}%", kw);
        builder.push(r#" AND (p."name" ILIKE "#);
        builder.push_bind(pattern.clone());
        builder.push(r#" OR p."code" ILIKE "#);
        builder.push_bind(pattern);
        builder.push(")");
    }
    if let Some(st) = query_param(query, "status").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        builder.push(r#" AND p."status" = "#);
        builder.push_bind(st.to_string());
    }
}

async fn load_members(
    pool: &PgPool,
    project_ids: &[String],
) -> Result<HashMap<String, Vec<Value>>, sqlx::Error> {
    if project_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(
        r#"SELECT pm."id", pm."projectId", pm."userId", pm."roleCode", pm."createdAt",
                  u."realName" AS u_real_name, u."username" AS u_username, u."phone" AS u_phone
           FROM "ProjectMember" pm
           JOIN "User" u ON u."id" = pm."userId"
           WHERE pm."projectId" = ANY($1)
           ORDER BY pm."createdAt" ASC"#,
    )
    .bind(project_ids)
    .fetch_all(pool)
    .await?;

    let mut map: HashMap<String, Vec<Value>> = HashMap::new();
    for r in rows {
        let pid: String = r.try_get("projectId")?;
        let created_at: Option<NaiveDateTime> = r.try_get("createdAt")?;
        let member = json!({
            "id": r.try_get::<String, _>("id")?,
            "projectId": pid,
            "userId": r.try_get::<String, _>("userId")?,
            "roleCode": r.try_get::<String, _>("roleCode")?,
            "createdAt": fmt_ts(created_at),
            "user": {
                "id": r.try_get::<String, _>("userId")?,
                "realName": r.try_get::<String, _>("u_real_name")?,
                "username": r.try_get::<String, _>("u_username")?,
                "phone": r.try_get::<Option<String>, _>("u_phone")?,
            }
        });
        map.entry(pid).or_default().push(member);
    }
    Ok(map)
}

/// 项目级访问校验：超管放行；普通用户必须是 ProjectMember（防跨项目 IDOR）
async fn assert_project_access(pool: &PgPool, user: &AuthUser, project_id: &str, rid: &Option<String>) -> Result<(), ApiError> {
    if user.is_super_admin {
        return Ok(());
    }
    let found: Option<String> = sqlx::query_scalar(
        r#"SELECT "id" FROM "ProjectMember" WHERE "projectId" = $1 AND "userId" = $2 LIMIT 1"#,
    )
    .bind(project_id)
    .bind(&user.user_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| {
        tracing::error!("项目访问校验失败: {}", e);
        ApiError::internal("校验项目权限失败", rid.clone())
    })?;
    if found.is_none() {
        return Err(ApiError::forbidden("无权访问该项目", rid.clone()));
    }
    Ok(())
}

/// GET /api/projects/:id
pub async fn get_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    if let Some(local_store) = state.local.clone() {
        return crate::local::handlers::local_get_project(&local_store, &headers, &id).await;
    }
    let rid = request_id_from_headers(&headers);
    let user = authenticate(state.pool.as_ref(), state.jwt_secret.as_deref(), &headers, &Method::GET).await?;
    if !user.has_permission("project:view") {
        return Err(ApiError::forbidden("无权限：project:view", rid));
    }
    let pool = state
        .pool
        .as_ref()
        .ok_or_else(|| ApiError::internal("数据库未配置", rid.clone()))?;

    assert_project_access(pool, &user, &id, &rid).await?;

    let row = sqlx::query(
        r#"SELECT p."id", p."code", p."name", p."nameAbbr", p."codeAbbr", p."branchCompany",
                  p."branchCompanyAbbr", p."undertaker", p."packageLeader", p."projectManager",
                  p."selfContractAmount"::float8 AS "selfContractAmount", p."industryType",
                  p."provinceCity", p."siteLocation", p."projectAddress", p."materialOrigin",
                  p."status", p."description", p."settlementStartDate", p."startDate", p."endDate",
                  p."managerId", p."version", p."createdAt", p."updatedAt"
           FROM "Project" p WHERE p."id" = $1"#,
    )
    .bind(&id)
    .fetch_optional(pool)
    .await
    .map_err(|e| {
        tracing::error!("查询项目详情失败: {}", e);
        ApiError::internal("查询项目详情失败", rid.clone())
    })?;

    let Some(row) = row else {
        return Err(ApiError::not_found("项目不存在", rid));
    };
    let mut project =
        row_to_project(&row).map_err(|e| ApiError::internal(format!("序列化项目失败: {}", e), rid.clone()))?;

    // 详情含完整电话（对齐 ProjectService.findOne）
    let members_rows = sqlx::query(
        r#"SELECT pm."id", pm."projectId", pm."userId", pm."roleCode", pm."createdAt",
                  u."realName" AS u_real_name, u."username" AS u_username, u."phone" AS u_phone
           FROM "ProjectMember" pm
           JOIN "User" u ON u."id" = pm."userId"
           WHERE pm."projectId" = $1
           ORDER BY pm."createdAt" ASC"#,
    )
    .bind(&id)
    .fetch_all(pool)
    .await
    .map_err(|e| {
        tracing::error!("加载项目详情成员失败: {}", e);
        ApiError::internal("查询项目成员失败", rid.clone())
    })?;

    let members: Vec<Value> = members_rows
        .iter()
        .map(|r| {
            let created_at: Option<NaiveDateTime> = r.try_get("createdAt").unwrap_or(None);
            json!({
                "id": r.try_get::<String, _>("id").unwrap_or_default(),
                "projectId": r.try_get::<String, _>("projectId").unwrap_or_default(),
                "userId": r.try_get::<String, _>("userId").unwrap_or_default(),
                "roleCode": r.try_get::<String, _>("roleCode").unwrap_or_default(),
                "createdAt": fmt_ts(created_at),
                "user": {
                    "id": r.try_get::<String, _>("userId").unwrap_or_default(),
                    "realName": r.try_get::<String, _>("u_real_name").unwrap_or_default(),
                    "username": r.try_get::<String, _>("u_username").unwrap_or_default(),
                    "phone": r.try_get::<Option<String>, _>("u_phone").unwrap_or(None),
                }
            })
        })
        .collect();
    project["members"] = json!(members);

    Ok(Json(ApiResponse::ok_with_request_id(project, rid)))
}
