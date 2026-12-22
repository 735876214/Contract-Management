//! 导入任务查询与 dev-example 插件接口（4 endpoints）。

use super::{authenticate_local, require_permission};
use crate::auth::{request_id_from_headers, ApiError};
use crate::local::store::{fmt_ms, now_ms};
use crate::LocalState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::Json;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

pub async fn list_import_tasks(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let (list, total) = state
        .store
        .list_import_tasks(
            &auth.user_id,
            auth.is_super_admin,
            query.get("module").map(|s| s.as_str()),
            query.get("status").map(|s| s.as_str()),
            page.page,
            page.page_size,
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn get_import_task(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    let item = state
        .store
        .get_import_task(&id, &auth.user_id, auth.is_super_admin)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("导入任务不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(item), rid)))
}

fn is_plugin_disabled(key: &str) -> bool {
    std::env::var("CMS_PLUGINS_DISABLED")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim())
        .any(|s| s == key)
}

pub async fn dev_example_summary(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    if is_plugin_disabled("dev-example") {
        return Err(ApiError::not_found("插件 dev-example 已禁用", rid));
    }
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["dev-example:view"], rid.clone())?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "ok": true,
            "runtime": {
                "key": "dev-example",
                "displayName": "插件开发示例",
                "description": "构建期插件（B 档）的最小子集示范：一个后端模块 + 一个前端页面 + 一条菜单 + 一个权限码，全部由 plugin.json 声明后生成装配",
                "version": "0.1.0",
                "author": "CMS",
                "enabledByDefault": true,
                "dependencies": ["core>=1.1.0"],
                "permissions": [
                    { "code": "dev-example:view", "name": "查看插件开发示例", "group": "插件" }
                ],
                "menus": [
                    { "key": "system-dev-example", "label": "插件开发示例", "icon": "SolutionOutlined", "path": "/plugin/dev-example", "permission": "dev-example:view", "parent": "system" }
                ],
                "apiPrefix": "plugin/dev-example",
                "nestModule": "DevExampleModule",
                "webEntry": "web/src/plugins/dev-example/index.tsx",
                "enabled": true,
                "disabledBy": null,
                "blockedBy": null
            },
            "servedAt": fmt_ms(now_ms()),
            "runtimeEngine": "rust",
        }),
        rid,
    )))
}

pub async fn dev_example_permissions(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    if is_plugin_disabled("dev-example") {
        return Err(ApiError::not_found("插件 dev-example 已禁用", rid));
    }
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["dev-example:view"], rid.clone())?;
    let wanted = query.get("group").map(|s| s.trim()).unwrap_or("");
    let all = vec![json!({
        "code": "dev-example:view",
        "name": "查看插件开发示例",
        "group": "插件",
        "module": "dev-example",
    })];
    let rows: Vec<Value> = all
        .into_iter()
        .filter(|p| {
            wanted.is_empty()
                || p.get("module").and_then(|v| v.as_str()) == Some(wanted)
                || p.get("group").and_then(|v| v.as_str()) == Some(wanted)
        })
        .collect();
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "total": rows.len(), "rows": rows }),
        rid,
    )))
}
