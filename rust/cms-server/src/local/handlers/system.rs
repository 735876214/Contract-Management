//! 本地系统管理 HTTP 接口（用户、角色、权限、系统参数、操作/登录日志、动态菜单、插件、MCP 审计）。

use super::{authenticate_local, require_permission};
use crate::auth::{request_id_from_headers, ApiError};
use crate::LocalState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::Json;
use cms_domain::{paginate, ApiResponse};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize)]
struct MenuNode {
    key: &'static str,
    label: &'static str,
    icon: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    permission: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    children: Option<Vec<MenuNode>>,
}

fn leaf(key: &'static str, label: &'static str, icon: &'static str, path: &'static str, perm: Option<&'static str>) -> MenuNode {
    MenuNode { key, label, icon, path: Some(path), permission: perm, children: None }
}

fn group(key: &'static str, label: &'static str, icon: &'static str, children: Vec<MenuNode>) -> MenuNode {
    MenuNode { key, label, icon, path: None, permission: None, children: Some(children) }
}

fn disabled_plugins_from_env() -> Vec<String> {
    std::env::var("CMS_PLUGINS_DISABLED")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn build_menu_tree(dev_example_enabled: bool) -> Vec<MenuNode> {
    let mut system_children = vec![
        leaf("system-user", "用户管理", "UserOutlined", "/system/user", Some("system:user")),
        leaf("system-role", "角色管理", "SafetyOutlined", "/system/role", Some("system:role")),
        leaf("system-params", "系统参数", "ControlOutlined", "/system/params", Some("system:config")),
        leaf("system-dict", "字典管理", "BookOutlined", "/system/dict", Some("dict:view")),
        leaf("system-log", "日志", "FileSearchOutlined", "/system/log", Some("system:user")),
        leaf("system-ai-register", "AI 信息登记", "RobotOutlined", "/system/ai-register", Some("system:config")),
        leaf("system-plugins", "插件管理", "AppstoreOutlined", "/system/plugins", Some("system:config")),
        leaf("system-mcp", "MCP 调用", "ApiOutlined", "/system/mcp", Some("system:config")),
    ];
    if dev_example_enabled {
        system_children.push(leaf(
            "system-dev-example",
            "插件开发示例",
            "SolutionOutlined",
            "/plugin/dev-example",
            Some("dev-example:view"),
        ));
    }

    vec![
        leaf("dashboard", "工作台", "DashboardOutlined", "/dashboard", Some("dashboard:view")),
        group(
            "procurement",
            "采购管理",
            "ShoppingCartOutlined",
            vec![
                leaf("procurement-initiate", "采购发起", "RocketOutlined", "/procurement/initiate", Some("procurement:view")),
                leaf("procurement-pre-meeting", "采前会会议纪要", "FileDoneOutlined", "/procurement/pre-meeting", Some("procurement:view")),
                leaf("procurement-notice", "采购公告", "NotificationOutlined", "/procurement/notice", Some("procurement:view")),
                leaf("procurement-document", "采购文件", "FolderOpenOutlined", "/procurement/document", Some("procurement:view")),
                leaf("procurement-result-report", "成交报告", "TrophyOutlined", "/procurement/result-report", Some("procurement:view")),
                leaf("procurement-price-compare", "采购价格对比表", "BarChartOutlined", "/procurement/price-compare", Some("procurement:view")),
                leaf("procurement-framework", "框架协议事前说明", "FileSyncOutlined", "/procurement/framework", Some("procurement:view")),
            ],
        ),
        group(
            "contract",
            "合同管理",
            "FileTextOutlined",
            vec![
                leaf("contract-draft", "合同起草", "FileAddOutlined", "/contract/draft", Some("contract:view")),
                leaf("contract-query", "合同查询", "SearchOutlined", "/contract/query", Some("contract:view")),
                leaf("contract-list", "合同台账", "UnorderedListOutlined", "/contract/list", Some("contract:view")),
                leaf("contract-material", "合同物资清单", "AppstoreOutlined", "/contract/material", Some("material:view")),
            ],
        ),
        group(
            "daily",
            "现场管理",
            "CalendarOutlined",
            vec![
                leaf("daily-report", "总日报", "FileExcelOutlined", "/daily/report", Some("daily:view")),
                leaf("daily-receipt", "收领单", "ContainerOutlined", "/daily/receipt", Some("receipt:view")),
                leaf("daily-asset", "资产台账", "FundOutlined", "/daily/asset", Some("asset:view")),
            ],
        ),
        group(
            "settlement",
            "结算及付款管理",
            "DollarOutlined",
            vec![
                leaf("settlement-order", "结算单", "AuditOutlined", "/settlement/order", Some("settlement:view")),
                leaf("settlement-factoring", "保理费用台账", "MoneyCollectOutlined", "/settlement/factoring", Some("finance:view")),
                leaf("settlement-overdue", "逾期利息台账", "FundOutlined", "/settlement/overdue", Some("finance:view")),
                leaf("settlement-ledger", "结算台账", "BookOutlined", "/settlement/ledger", Some("settlement:view")),
                leaf("settlement-payment", "付款管理", "PayCircleOutlined", "/settlement/payment", Some("payment:view")),
                leaf("settlement-final", "总结算单", "FileDoneOutlined", "/settlement/final-settlement", Some("settlement:view")),
                leaf("settlement-payment-procedure", "付款手续", "FileDoneOutlined", "/settlement/payment-procedure", Some("payment:view")),
            ],
        ),
        leaf("invoice", "发票管理", "FileInvoiceOutlined", "/invoice", Some("invoice:view")),
        leaf("repayment", "还款协议", "FileProtectOutlined", "/repayment", Some("repayment:view")),
        group(
            "cost",
            "分包与成本管理",
            "FundProjectionScreenOutlined",
            vec![
                leaf("labor-auth", "分包授权台账", "SolutionOutlined", "/labor/auth", Some("labor:view")),
                leaf("cost-labor-receiving", "分包单位领用汇总", "CalculatorOutlined", "/cost/labor-receiving", Some("cost:view")),
                leaf("cost-profit-loss", "盈亏分析", "PieChartOutlined", "/cost/profit-loss", Some("cost:view")),
            ],
        ),
        leaf("message", "消息中心", "BellOutlined", "/message", None),
        group(
            "ai",
            "AI 助手",
            "RobotOutlined",
            vec![
                leaf("ai-assistant", "文件登记与填报", "EditOutlined", "/ai/assistant", Some("ai:view")),
                leaf("ai-analytics", "经营数据助手", "BarChartOutlined", "/ai/analytics", Some("ai:view")),
            ],
        ),
        group(
            "ai-insight",
            "智能分析",
            "BarChartOutlined",
            vec![
                leaf("ai-anomaly", "结算异常预警", "SafetyOutlined", "/ai/anomaly", Some("ai:view")),
                leaf("ai-quote", "报价异常预警", "AuditOutlined", "/ai/quote", Some("ai:view")),
                leaf("ai-fulfillment", "履约偏差预警", "AuditOutlined", "/ai/fulfillment", Some("ai:view")),
                leaf("ai-analysis", "供应链全景", "BarChartOutlined", "/ai/analysis", Some("ai:view")),
            ],
        ),
        leaf("statistics", "统计报表", "BarChartOutlined", "/statistics", Some("dashboard:view")),
        leaf("archive", "项目资料归档", "FolderOpenOutlined", "/archive", Some("archive:view")),
        leaf("offline-conflicts", "冲突中心", "WarningOutlined", "/offline/conflicts", Some("offline:view")),
        leaf("offline-outbox", "离线队列", "SyncOutlined", "/offline/outbox", Some("offline:view")),
        leaf("offline-sync", "S3 云同步", "SyncOutlined", "/offline/sync", Some("offline:view")),
        group(
            "base",
            "基础信息管理",
            "DatabaseOutlined",
            vec![
                leaf("base-project", "项目管理", "ProjectOutlined", "/base/project", Some("project:view")),
                leaf("base-supplier", "供应商库", "TeamOutlined", "/base/supplier", Some("supplier:view")),
                leaf("base-other-project", "其他项目库", "ApartmentOutlined", "/base/other-project", Some("other-project:view")),
                leaf("base-material", "物资基础库", "DatabaseOutlined", "/base/material", Some("material:view")),
                leaf("base-template", "合同模板", "SnippetsOutlined", "/base/template", Some("template:view")),
                leaf("base-doc-template", "单据模板", "FileDoneOutlined", "/base/doc-template", Some("template:view")),
                leaf("base-procurement-template", "采购模板", "ShoppingOutlined", "/base/procurement-template", Some("procurement-template:view")),
                leaf("base-clause", "合同条款", "FileTextOutlined", "/base/clause", Some("template:view")),
            ],
        ),
        group("system", "系统管理", "SettingOutlined", system_children),
    ]
}

fn filter_menu(nodes: Vec<MenuNode>, is_super_admin: bool, perms: &HashSet<String>) -> Vec<MenuNode> {
    let mut out = Vec::new();
    for mut node in nodes {
        if let Some(p) = node.permission {
            if !is_super_admin && !perms.contains(p) {
                continue;
            }
        }
        if let Some(children) = node.children.take() {
            let filtered = filter_menu(children, is_super_admin, perms);
            if filtered.is_empty() {
                continue;
            }
            node.children = Some(filtered);
        }
        out.push(node);
    }
    out
}

// ==================== 用户管理 ====================

pub async fn list_users(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["system:user"], rid.clone())?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let status = query
        .get("status")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<i64>().ok());
    let (list, total) = state
        .store
        .list_users(
            query.get("keyword").map(|s| s.as_str()),
            status,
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

pub async fn create_user(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["system:user"], rid.clone())?;
    let created = state
        .store
        .create_user(&body, auth.is_super_admin)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(created).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn update_user(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["system:user"], rid.clone())?;
    let updated = state
        .store
        .update_user(&id, &body, auth.is_super_admin)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(updated).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn remove_user(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["system:user"], rid.clone())?;
    let ok = state
        .store
        .remove_user(&id, auth.is_super_admin)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

pub async fn reset_password(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["system:user"], rid.clone())?;
    let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
    let updated = state
        .store
        .reset_password(&id, password, auth.is_super_admin)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(updated).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

// ==================== 角色与权限 ====================

pub async fn list_roles(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["system:role", "system:user"], rid.clone())?;
    let roles = state
        .store
        .list_roles()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(roles).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn create_role(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["system:role", "system:user"], rid.clone())?;
    let created = state
        .store
        .create_role(&body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(created).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn update_role(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["system:role", "system:user"], rid.clone())?;
    let updated = state
        .store
        .update_role(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(updated).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn remove_role(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["system:role", "system:user"], rid.clone())?;
    let ok = state
        .store
        .remove_role(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

pub async fn list_permissions(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["system:role", "system:user"], rid.clone())?;
    let grouped = state
        .store
        .list_permissions_grouped()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(Value::Array(grouped), rid)))
}

// ==================== 系统参数 ====================

pub async fn list_params(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;
    let list = state
        .store
        .list_sys_params()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(list).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

pub async fn save_params(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;
    let items = body.as_array().cloned().unwrap_or_default();
    let list = state
        .store
        .save_sys_params(&items)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let v = serde_json::to_value(list).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

// ==================== 日志 ====================

pub async fn list_operation_logs(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["system:log", "system:user"], rid.clone())?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let filters = serde_json::to_value(&query).unwrap_or_else(|_| json!({}));
    let (list, total) = state
        .store
        .list_operation_logs(&filters, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn list_login_logs(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["system:log", "system:user"], rid.clone())?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let (list, total) = state
        .store
        .list_login_logs(
            query.get("keyword").map(|s| s.as_str()),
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

// ==================== 动态菜单 ====================

pub async fn get_menu(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    let disabled = disabled_plugins_from_env();
    let dev_example_enabled = !disabled.iter().any(|k| k == "dev-example");
    let perms: HashSet<String> = auth.permissions.into_iter().collect();
    let filtered = filter_menu(
        build_menu_tree(dev_example_enabled),
        auth.is_super_admin,
        &perms,
    );
    let v = serde_json::to_value(filtered).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(v, rid)))
}

// ==================== 插件管理 & MCP 审计 ====================

pub async fn list_plugins(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;

    let env_keys = disabled_plugins_from_env();
    let unknown_env_keys: Vec<String> = env_keys
        .iter()
        .filter(|k| k.as_str() != "dev-example")
        .cloned()
        .collect();
    let disabled_by_env = env_keys.iter().any(|k| k == "dev-example");

    let dev_example = json!({
        "key": "dev-example",
        "displayName": "插件开发示例",
        "description": "构建期插件（B 档）的最小子集示范：一个后端模块 + 一个前端页面 + 一条菜单 + 一个权限码，全部由 plugin.json 声明后生成装配",
        "version": "0.1.0",
        "author": "CMS",
        "enabled": !disabled_by_env,
        "enabledByDefault": true,
        "disabledBy": if disabled_by_env { json!("env") } else { Value::Null },
        "blockedBy": [],
        "dependencies": ["core>=1.1.0"],
        "permissions": [
            { "code": "dev-example:view", "name": "查看插件开发示例", "group": "插件" }
        ],
        "menus": [
            {
                "key": "system-dev-example",
                "label": "插件开发示例",
                "icon": "SolutionOutlined",
                "path": "/plugin/dev-example",
                "permission": "dev-example:view",
                "parent": "system"
            }
        ],
        "mcpTools": [
            { "name": "dev_example_summary", "description": "读取「插件开发示例」的装配事实：插件是否被挂载、对外接口/权限码/菜单/前端页面从哪里来（只读）。可用 cms_whoami 先确认当前账号权限。" },
            { "name": "dev_example_permissions", "description": "列出「插件开发示例」声明的权限码与所属分组，用于确认插件授权是否已同步（只读）。" }
        ],
        "apiPrefix": "plugin/dev-example",
        "nestModule": "DevExampleModule",
        "webEntry": "web/src/plugins/dev-example/index.tsx"
    });

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "coreVersion": "1.1.0",
            "unknownEnvKeys": unknown_env_keys,
            "envDisabled": env_keys,
            "plugins": [dev_example],
        }),
        rid,
    )))
}

pub async fn mcp_overview(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;
    let data = state
        .store
        .mcp_overview()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

pub async fn mcp_calls(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        100,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let data = state
        .store
        .mcp_calls(
            query.get("tool").map(|s| s.as_str()),
            query.get("result").map(|s| s.as_str()),
            query.get("keyword").map(|s| s.as_str()),
            page.page,
            page.page_size,
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}
