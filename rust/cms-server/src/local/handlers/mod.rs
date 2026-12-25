//! 本地独立模式 HTTP 路由处理：按领域拆分到各子模块与 Batch 1..5 路由聚合。

mod ai;
mod ai_analytics;
mod archive;
mod asset;
mod auth;
mod contracts;
mod cost;
mod daily_report;
mod dashboard;
pub mod dict;
mod doc_template;
mod files;
mod final_settlement;
mod finance;
mod invoice;
mod labor;
mod ledger;
pub mod material;
mod notification;
mod offline;
mod ops;
pub mod other_project;
mod payment;
mod payment_procedure;
mod procurement;
mod projects;
mod receipt_order;
mod repayment;
mod settlement;
mod stubs;
pub mod subcontractor;
mod suppliers;
mod sync;
pub mod system;
mod template;

pub use ai::batch5_routes;
pub use auth::{change_password, file_session, login, logout, profile};
pub use contracts::contract_routes;
pub use daily_report::daily_report_routes;
pub use files::{serve_file, upload_files};
pub use final_settlement::final_settlement_routes;
pub use projects::{create_project, delete_project, get_project, list_projects, update_project};
pub use receipt_order::receipt_order_routes;
pub use settlement::settlement_routes;
pub use suppliers::{create_supplier, delete_supplier, get_supplier, list_suppliers, update_supplier};
pub use sync::{
    get_s3_config, local_backup, put_s3_config, run_sync_handler, sync_status, test_s3_config,
};

use crate::auth::{extract_token, request_id_from_headers, verify_jwt_hs256, ApiError, AuthUser};
use crate::local::store::{is_blocked_upload_ext, now_ms, LocalStore};
use crate::LocalState;
use axum::body::Body;
use axum::extract::{Multipart, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::Utc;
use cms_domain::entities::OperationLogEntry;
use cms_domain::ApiResponse;
use serde_json::{json, Value};
use std::time::Instant;
const MAX_UPLOAD_BYTES: usize = 50 * 1024 * 1024;

pub fn batch2_routes() -> Router<LocalState> {
    Router::new()
        .merge(contract_routes())
        .merge(daily_report_routes())
        .merge(receipt_order_routes())
        .merge(settlement_routes())
        .merge(final_settlement_routes())
}

pub async fn authenticate_local(
    store: &LocalStore,
    headers: &HeaderMap,
    method: &Method,
) -> Result<AuthUser, ApiError> {
    let rid = request_id_from_headers(headers);
    let Some(token) = extract_token(headers, method) else {
        return Err(ApiError::unauthorized("未登录或令牌缺失", rid));
    };
    let claims = verify_jwt_hs256(&token, &store.jwt_secret, Utc::now().timestamp())
        .map_err(|e| ApiError::unauthorized(format!("令牌无效：{}", e), rid.clone()))?;
    let user = store
        .find_user_by_id(&claims.sub)
        .await
        .map_err(|e| ApiError::internal(format!("查询本地用户失败: {}", e), rid.clone()))?
        .ok_or_else(|| ApiError::unauthorized("用户不存在", rid.clone()))?;
    if user.status != 1 {
        return Err(ApiError::unauthorized("账号已停用", rid));
    }
    if claims.tv.unwrap_or(0) != user.token_version {
        return Err(ApiError::unauthorized("令牌已失效，请重新登录", rid));
    }
    let permissions = if user.is_super_admin {
        vec!["*".to_string()]
    } else {
        store
            .load_user_permissions(&user.id, false)
            .await
            .map_err(|e| ApiError::internal(format!("加载用户权限失败: {}", e), rid.clone()))?
    };
    Ok(AuthUser {
        user_id: user.id,
        username: user.username,
        is_super_admin: user.is_super_admin,
        permissions,
    })
}

/// NestJS `PermissionsGuard` OR 语义：`is_super_admin || allowed.is_empty() || any(has_permission)`
pub fn require_permission(
    auth: &AuthUser,
    allowed: &[&str],
    rid: Option<String>,
) -> Result<(), ApiError> {
    if auth.is_super_admin
        || allowed.is_empty()
        || allowed.iter().any(|p| auth.has_permission(p))
    {
        Ok(())
    } else {
        Err(ApiError::forbidden("没有权限执行该操作", rid))
    }
}

/// 提取并校验项目上下文：`x-project-id` 请求头或 `?projectId=` 查询参数；检查项目存在性及成员归属
pub async fn require_project_id(
    store: &LocalStore,
    auth: &AuthUser,
    headers: &HeaderMap,
    query_project_id: Option<&str>,
    rid: Option<String>,
) -> Result<String, ApiError> {
    let raw = headers
        .get("x-project-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            query_project_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    let Some(pid) = raw else {
        return Err(ApiError::project_context_missing(rid));
    };
    let proj = store
        .get_project(&pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    if proj.is_none() {
        return Err(ApiError::project_not_found(rid));
    }
    if !auth.is_super_admin {
        let is_member = store
            .is_project_member(&pid, &auth.user_id)
            .await
            .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
        if !is_member {
            return Err(ApiError::project_not_member(rid));
        }
    }
    Ok(pid)
}

pub async fn optional_project_id(
    store: &LocalStore,
    auth: &AuthUser,
    headers: &HeaderMap,
    query_project_id: Option<&str>,
    rid: Option<String>,
) -> Result<Option<String>, ApiError> {
    let raw = headers
        .get("x-project-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            query_project_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    if raw.is_none() {
        return Ok(None);
    }
    let pid = require_project_id(store, auth, headers, query_project_id, rid).await?;
    Ok(Some(pid))
}

pub fn assert_version(existing: i64, provided: Option<i64>, rid: Option<String>) -> Result<(), ApiError> {
    match provided {
        Some(v) if v == existing => Ok(()),
        Some(_) => Err(ApiError::conflict("数据已被其他用户修改，请刷新后重试", rid)),
        None => Err(ApiError::conflict("缺少 version 字段（乐观锁），请刷新后重试", rid)),
    }
}

pub fn num_opt(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    if val.is_null() {
        return None;
    }
    if let Some(n) = val.as_f64() {
        return if n.is_finite() { Some(n) } else { None };
    }
    if let Some(s) = val.as_str() {
        return cms_calc::calc_num(s.trim());
    }
    None
}

pub fn no_file_import_result() -> Value {
    json!({ "total": 0, "created": 0, "updated": 0, "errors": [{ "row": 0, "message": "未上传文件" }], "valid": false })
}

pub fn no_file_import_result_legacy() -> Value {
    json!({ "created": 0, "updated": 0, "errors": ["未上传文件"] })
}

pub(crate) fn no_file_import_result_legacy_no_update() -> Value {
    json!({
        "created": 0,
        "errors": ["未上传文件"],
    })
}

pub(crate) fn xlsx_response(filename: &str, bytes: Vec<u8>) -> Response {
    raw_download_response(
        bytes,
        filename,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    )
}

pub(crate) async fn read_single_upload(
    multipart: Multipart,
    rid: Option<String>,
) -> Result<Option<(String, Vec<u8>)>, ApiError> {
    extract_multipart_file(multipart, &rid).await
}

pub async fn extract_multipart_file(
    mut multipart: Multipart,
    rid: &Option<String>,
) -> Result<Option<(String, Vec<u8>)>, ApiError> {
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("读取上传文件失败: {}", e), rid.clone()))?
    {
        let fname = field.file_name().map(|s| s.to_string());
        let name = field.name().map(|s| s.to_string());
        if fname.is_none() && name.as_deref() != Some("file") {
            continue;
        }
        let file_name = fname.unwrap_or_else(|| "upload.xlsx".to_string());
        if let Some(ext) = file_name.rsplit('.').next() {
            if file_name.contains('.') && is_blocked_upload_ext(ext) {
                return Err(ApiError::bad_request(
                    format!("不允许上传该类型文件: .{}", ext),
                    rid.clone(),
                ));
            }
        }
        let bytes = field
            .bytes()
            .await
            .map_err(|e| ApiError::bad_request(format!("读取上传内容失败: {}", e), rid.clone()))?;
        if bytes.len() > MAX_UPLOAD_BYTES {
            return Err(ApiError::bad_request("上传文件大小超过 50MB 限制", rid.clone()));
        }
        return Ok(Some((file_name, bytes.to_vec())));
    }
    Ok(None)
}

fn percent_encode_utf8(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for b in input.as_bytes() {
        let ch = *b as char;
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
            out.push(ch);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn raw_download_response(bytes: Vec<u8>, filename: &str, content_type: &str) -> Response {
    let ascii: String = filename
        .chars()
        .map(|c| {
            if c.is_ascii() && !c.is_control() && c != '"' && c != '\\' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let ascii = if ascii.is_empty() { "download".to_string() } else { ascii };
    let encoded = percent_encode_utf8(filename);
    let cd = format!("attachment; filename=\"{}\"; filename*=UTF-8''{}", ascii, encoded);

    let mut res = (StatusCode::OK, bytes).into_response();
    if let Ok(ct) = HeaderValue::from_str(content_type) {
        res.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    if let Ok(cd_val) = HeaderValue::from_str(&cd) {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, cd_val);
    }
    res
}

pub async fn record_operation_log(store: &LocalStore, entry: OperationLogEntry) {
    let _ = store.insert_operation_log(&entry).await;
}

fn mask_json_secrets(v: &mut Value) {
    match v {
        Value::Object(map) => {
            for (k, val) in map.iter_mut() {
                let kl = k.to_ascii_lowercase().replace('_', "");
                if matches!(
                    kl.as_str(),
                    "password"
                        | "oldpassword"
                        | "newpassword"
                        | "confirmpassword"
                        | "pwd"
                        | "apikey"
                        | "secretkey"
                        | "token"
                        | "accesstoken"
                        | "refreshtoken"
                        | "authorization"
                        | "bankaccount"
                        | "bankaccountno"
                        | "accountno"
                        | "idno"
                        | "idnumber"
                        | "contractauthidno"
                        | "authorizedpersonidno"
                        | "legalpersonidno"
                        | "phone"
                        | "mobile"
                        | "legalphone"
                        | "contractauthphone"
                        | "contactphone"
                        | "contactphones"
                        | "tel"
                        | "email"
                        | "contactemail"
                ) {
                    *val = Value::String("***".to_string());
                } else {
                    mask_json_secrets(val);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                mask_json_secrets(item);
            }
        }
        _ => {}
    }
}

fn map_route_module_and_biz(seg: &str) -> (&'static str, &'static str) {
    match seg {
        "projects" => ("项目信息", "project"),
        "suppliers" => ("供应商库", "supplier"),
        "other-projects" => ("其他项目库", "otherProject"),
        "subcontractors" => ("分包商库", "subcontractor"),
        "contracts" => ("合同台账", "contract"),
        "contract-materials" => ("合同物资清单", "contractMaterial"),
        "materials" => ("物资基础库", "materialBase"),
        "daily-reports" => ("物资日报", "dailyReport"),
        "settlements" => ("结算单", "settlement"),
        "settlement-ledgers" => ("结算台账", "settlementLedger"),
        "payments" => ("付款台账", "paymentRecord"),
        "invoices" => ("发票台账", "invoice"),
        "ledger" => ("合同台账", "contract"),
        "repayments" => ("还款协议", "repaymentAgreement"),
        "assets" => ("资产管理台账", "assetLedger"),
        "dict" => ("数据字典", "dictItem"),
        "templates" => ("合同模板", "contractTemplate"),
        "finance" => ("资金费用", "finance"),
        "system" | "menu" => ("系统管理", "system"),
        "auth" => ("认证授权", "auth"),
        "files" => ("文件管理", "file"),
        "notifications" => ("消息中心", "notification"),
        "receipt-orders" => ("收领单", "receiptOrder"),
        "payment-procedures" => ("付款手续", "paymentProcedure"),
        "final-settlements" => ("总结算单", "finalSettlement"),
        "procurement-tasks" => ("采购任务", "procurementTask"),
        "procurement-templates" => ("采购模板", "procurementTemplate"),
        "labor" => ("分包授权台账", "laborAuthLedger"),
        "doc-templates" => ("公文模板", "contractTemplate"),
        "cost" => ("成本管理", "cost"),
        "archive" => ("合同归档", "archive"),
        "dashboard" => ("看板", "dashboard"),
        "ai" => ("AI 助手", "ai"),
        _ => ("系统操作", "unknown"),
    }
}

fn is_action_segment(seg: &str) -> bool {
    matches!(
        seg,
        "import" | "export" | "template" | "options" | "logs" | "params" | "validate"
            | "submit" | "reject" | "publish" | "sign" | "status" | "toggle" | "reset-password"
            | "refresh" | "detail" | "sync" | "close" | "confirm" | "derive" | "sort"
            | "types" | "items" | "users" | "roles" | "permissions" | "plugins" | "mcp"
            | "overview" | "calls" | "operations" | "logins" | "all" | "usage" | "cache"
    )
}

fn normalize_actor_tool(raw: &str) -> String {
    let cleaned: String = raw
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

fn is_export_get_path(path_and_query: &str) -> bool {
    let lower = path_and_query.to_ascii_lowercase();
    lower.contains("export")
        || lower.contains("download")
        || lower.contains("signed-file")
        || lower.contains("archive")
        || lower.contains("attachment")
}

pub(crate) fn extract_client_ip(headers: &HeaderMap) -> Option<String> {
    let trust_proxy = std::env::var("CMS_TRUST_PROXY")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
        .unwrap_or(false);
    if !trust_proxy {
        return None;
    }
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
}
pub async fn operation_log_middleware(
    State(state): State<LocalState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let method = req.method().clone();
    let path_and_query = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| req.uri().path().to_string());

    let is_write = matches!(
        method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    let is_read_export = method == Method::GET && is_export_get_path(&path_and_query);
    let is_mcp = req
        .headers()
        .get("x-cms-actor")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().eq_ignore_ascii_case("mcp"))
        .unwrap_or(false);

    if !is_write && !is_read_export && !is_mcp {
        return next.run(req).await;
    }

    let started = Instant::now();
    let headers = req.headers().clone();
    let actor_tool = if is_mcp {
        let raw_tool = headers
            .get("x-cms-tool")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        Some(normalize_actor_tool(raw_tool))
    } else {
        None
    };

    let (user_id, username) = if let Some(token) = extract_token(&headers, &method) {
        if let Ok(claims) = verify_jwt_hs256(&token, &state.store.jwt_secret, Utc::now().timestamp()) {
            let uname = match state.store.find_user_by_id(&claims.sub).await {
                Ok(Some(u)) => Some(u.username),
                _ => claims.username.clone(),
            };
            (Some(claims.sub), uname.or_else(|| Some("anonymous".to_string())))
        } else {
            (None, Some("anonymous".to_string()))
        }
    } else {
        (None, Some("anonymous".to_string()))
    };

    let request_id = request_id_from_headers(&headers);
    let query_str = req.uri().query().unwrap_or("");
    let query_project_id = query_str.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        if k == "projectId" && !v.trim().is_empty() {
            Some(v.trim().to_string())
        } else {
            None
        }
    });
    let project_id = headers
        .get("x-project-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or(query_project_id);

    let ip = extract_client_ip(&headers).or_else(|| Some("127.0.0.1".to_string()));

    let path_only = req.uri().path().to_string();
    let segs: Vec<&str> = path_only.split('/').filter(|s| !s.is_empty()).collect();
    let api_idx = segs.iter().position(|s| *s == "api").map(|i| i + 1).unwrap_or(0);
    let biz_seg = segs.get(api_idx).copied().unwrap_or("");
    let (module_name, biz_type) = map_route_module_and_biz(biz_seg);

    let rest = if segs.len() > api_idx + 1 {
        &segs[api_idx + 1..]
    } else {
        &[]
    };
    let biz_id = rest
        .iter()
        .rev()
        .find(|s| !is_action_segment(s))
        .map(|s| (*s).to_string());

    let lower_url = path_and_query.to_ascii_lowercase();
    let mut action = match method {
        Method::POST => "新增",
        Method::PUT | Method::PATCH => "修改",
        Method::DELETE => "删除",
        Method::GET => "查询",
        _ => "操作",
    };
    if lower_url.contains("import") {
        action = "导入";
    }
    if lower_url.contains("export") || lower_url.contains("download") {
        action = "导出";
    }
    if lower_url.contains("toggle") {
        action = "启停";
    }

    // Best-effort JSON body capture with secret masking (skip multipart/large payloads)
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (req, masked_params) = if content_type.contains("application/json") {
        let (parts, body) = req.into_parts();
        match axum::body::to_bytes(body, 52 * 1024 * 1024).await {
            Ok(bytes) => {
                let params_str = if !bytes.is_empty() && bytes.len() <= 1024 * 1024 {
                    if let Ok(mut val) = serde_json::from_slice::<Value>(&bytes) {
                        mask_json_secrets(&mut val);
                        serde_json::to_string(&val).ok().map(|s| {
                            if s.chars().count() > 4000 {
                                let prefix: String = s.chars().take(4000).collect();
                                format!("{}…（已截断）", prefix)
                            } else {
                                s
                            }
                        })
                    } else {
                        None
                    }
                } else if bytes.len() > 1024 * 1024 {
                    Some(format!("<JSON {} bytes（已截断）>", bytes.len()))
                } else {
                    None
                };
                (Request::from_parts(parts, Body::from(bytes)), params_str)
            }
            Err(_) => {
                return ApiError::bad_request("请求体过大或读取失败", request_id).into_response();
            }
        }
    } else {
        (req, None)
    };

    let res = next.run(req).await;
    let duration = started.elapsed().as_millis() as i64;
    let status = res.status();
    let result_str = if status.is_success() || status.is_redirection() {
        "SUCCESS"
    } else {
        "FAIL"
    };

    let entry = OperationLogEntry {
        user_id,
        username,
        module: Some(module_name.to_string()),
        action: Some(action.to_string()),
        method: Some(method.as_str().to_string()),
        url: Some(path_and_query),
        params: masked_params,
        ip,
        result: Some(result_str.to_string()),
        message: if result_str == "FAIL" {
            Some(format!("HTTP {}", status.as_u16()))
        } else {
            None
        },
        duration: Some(duration),
        biz_type: Some(biz_type.to_string()),
        biz_id,
        actor_tool,
        request_id,
        project_id,
        ..Default::default()
    };
    record_operation_log(&state.store, entry).await;
    res
}

pub fn batch1_routes() -> Router<LocalState> {
    Router::new()
        // dict
        .route("/dict/types", get(dict::list_types).post(dict::create_type))
        .route("/dict/types/:id", put(dict::update_type).delete(dict::remove_type))
        .route("/dict/items", get(dict::list_items).post(dict::create_item))
        .route("/dict/items/sort", post(dict::sort_items))
        .route("/dict/items/usage/:id", get(dict::item_usage))
        .route("/dict/items/:id", put(dict::update_item).delete(dict::remove_item))
        .route("/dict/items/:id/toggle", post(dict::toggle_item))
        .route("/dict/options/:type_code", get(dict::options))
        .route("/dict/options", get(dict::options_batch))
        .route("/dict/export", get(dict::export_items))
        .route("/dict/import", post(dict::import_items))
        .route("/dict/import/validate", post(dict::import_validate))
        .route("/dict/cache/refresh", post(dict::refresh_cache))
        // material bases
        .route("/materials", get(material::list_bases).post(material::create_base))
        .route("/materials/options", get(material::base_options))
        .route("/materials/export", get(material::export_bases))
        .route("/materials/template", get(material::template_bases))
        .route("/materials/import", post(material::import_bases))
        .route("/materials/import/validate", post(material::import_bases_validate))
        .route("/materials/:id", put(material::update_base).delete(material::remove_base))
        .route("/materials/:id/toggle", post(material::toggle_base))
        // contract materials
        .route("/contract-materials", get(material::list_rows).post(material::create_row))
        .route("/contract-materials/all", get(material::list_all_rows))
        .route("/contract-materials/template", get(material::template_rows))
        .route("/contract-materials/derive", post(material::derive_rows))
        .route("/contract-materials/export", get(material::export_rows))
        .route("/contract-materials/import", post(material::import_rows))
        .route("/contract-materials/import/validate", post(material::import_rows_validate))
        .route("/contract-materials/sort", put(material::sort_rows))
        .route("/contract-materials/:id", put(material::update_row).delete(material::remove_row))
        // subcontractors
        .route("/subcontractors", get(subcontractor::list).post(subcontractor::create))
        .route("/subcontractors/options", get(subcontractor::options))
        .route("/subcontractors/export", get(subcontractor::export))
        .route("/subcontractors/template", get(subcontractor::template))
        .route("/subcontractors/import", post(subcontractor::import))
        .route("/subcontractors/import/validate", post(subcontractor::import_validate))
        .route("/subcontractors/:id", get(subcontractor::get).put(subcontractor::update).delete(subcontractor::remove))
        .route("/subcontractors/:id/toggle", post(subcontractor::toggle))
        // other-projects
        .route("/other-projects", get(other_project::list).post(other_project::create))
        .route("/other-projects/options", get(other_project::options))
        .route("/other-projects/export", get(other_project::export))
        .route("/other-projects/template", get(other_project::template))
        .route("/other-projects/import", post(other_project::import))
        .route("/other-projects/import/validate", post(other_project::import_validate))
        .route("/other-projects/:id", get(other_project::get).put(other_project::update).delete(other_project::remove))
        .route("/other-projects/:id/toggle", post(other_project::toggle))
        // system & menu
        .route("/system/users", get(system::list_users).post(system::create_user))
        .route("/system/users/:id", put(system::update_user).delete(system::remove_user))
        .route("/system/users/:id/reset-password", post(system::reset_password))
        .route("/system/roles", get(system::list_roles).post(system::create_role))
        .route("/system/roles/:id", put(system::update_role).delete(system::remove_role))
        .route("/system/permissions", get(system::list_permissions))
        .route("/system/params", get(system::list_params).put(system::save_params))
        .route("/system/logs/operations", get(system::list_operation_logs))
        .route("/system/logs/logins", get(system::list_login_logs))
        .route("/system/plugins", get(system::list_plugins))
        .route("/system/mcp/overview", get(system::mcp_overview))
        .route("/system/mcp/calls", get(system::mcp_calls))
        .route("/menu", get(system::get_menu))
}

pub fn batch3_routes() -> Router<LocalState> {
    Router::new()
        // ---------- invoice ----------
        .route(
            "/invoices",
            get(invoice::list_invoices).post(invoice::create_invoice),
        )
        .route("/invoices/check-no", get(invoice::check_invoice_no))
        .route("/invoices/export", get(invoice::export_invoices))
        .route("/invoices/template", get(invoice::template_invoices))
        .route("/invoices/recognize", post(invoice::recognize_invoices))
        .route("/invoices/batch", post(invoice::batch_create_invoices))
        .route("/invoices/import", post(invoice::import_invoices))
        .route(
            "/invoices/import/validate",
            post(invoice::validate_import_invoices),
        )
        .route(
            "/invoices/:id",
            get(invoice::get_invoice)
                .put(invoice::update_invoice)
                .delete(invoice::delete_invoice),
        )
        .route("/invoices/:id/verify", post(invoice::verify_invoice))
        .route("/invoices/:id/cancel", post(invoice::cancel_invoice))
        .route("/invoices/:id/red", post(invoice::red_invoice))
        // ---------- payment ----------
        .route(
            "/payments/records",
            get(payment::list_payment_records).post(payment::create_payment_record),
        )
        .route(
            "/payments/records/export",
            get(payment::export_payment_records),
        )
        .route(
            "/payments/records/template",
            get(payment::template_payment_records),
        )
        .route(
            "/payments/records/import",
            post(payment::import_payment_records),
        )
        .route(
            "/payments/records/import/validate",
            post(payment::validate_import_payment_records),
        )
        .route(
            "/payments/records/:id",
            axum::routing::put(payment::update_payment_record)
                .delete(payment::delete_payment_record),
        )
        // ---------- payment-procedure ----------
        .route(
            "/payment-procedures",
            get(payment_procedure::list_payment_procedures)
                .post(payment_procedure::create_payment_procedure),
        )
        .route(
            "/payment-procedures/:id",
            get(payment_procedure::get_payment_procedure)
                .put(payment_procedure::update_payment_procedure)
                .delete(payment_procedure::delete_payment_procedure),
        )
        // ---------- repayment ----------
        .route(
            "/repayments",
            get(repayment::list_repayments).post(repayment::create_repayment),
        )
        .route("/repayments/suggest-code", get(repayment::suggest_code))
        .route("/repayments/check-code", get(repayment::check_code))
        .route("/repayments/export", get(repayment::export_repayments))
        .route(
            "/repayments/:id",
            get(repayment::get_repayment)
                .put(repayment::update_repayment)
                .delete(repayment::delete_repayment),
        )
        // ---------- ledger ----------
        .route("/ledger/contracts", get(ledger::list_ledger_contracts))
        .route(
            "/ledger/columns",
            get(ledger::get_ledger_columns).put(ledger::save_ledger_columns),
        )
        .route("/ledger/summary", get(ledger::get_ledger_summary))
        .route("/ledger/export", get(ledger::export_ledger))
        // ---------- finance ----------
        .route(
            "/finance/contract-params/:contractId",
            get(finance::get_contract_params).put(finance::update_contract_params),
        )
        .route(
            "/finance/factoring-costs",
            get(finance::list_factoring_costs).post(finance::create_factoring_cost),
        )
        .route(
            "/finance/factoring-costs/export",
            get(finance::export_factoring_costs),
        )
        .route(
            "/finance/factoring-costs/:id",
            axum::routing::put(finance::update_factoring_cost)
                .delete(finance::delete_factoring_cost),
        )
        .route("/finance/payment-modes", get(finance::payment_modes))
        .route(
            "/finance/overdue-interests",
            get(finance::list_overdue_interests).post(finance::create_overdue_interest),
        )
        .route(
            "/finance/overdue-interests/export",
            get(finance::export_overdue_interests),
        )
        .route(
            "/finance/overdue-interests/preview",
            post(finance::preview_overdue_interests),
        )
        .route(
            "/finance/overdue-interests/generate",
            post(finance::generate_overdue_interests),
        )
        .route(
            "/finance/overdue-interests/:id",
            axum::routing::put(finance::update_overdue_interest)
                .delete(finance::delete_overdue_interest),
        )
        .route(
            "/finance/overdue-payments",
            get(finance::list_overdue_payments).post(finance::create_overdue_payment),
        )
        .route(
            "/finance/overdue-payments/:id",
            axum::routing::put(finance::update_overdue_payment)
                .delete(finance::delete_overdue_payment),
        )
}

pub(crate) async fn read_single_multipart_file(
    mut multipart: Multipart,
    rid: &Option<String>,
) -> Result<(String, Vec<u8>), ApiError> {
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("解析上传表单失败: {}", e), rid.clone()))?
    {
        let Some(name) = field.file_name().map(|s| s.to_string()) else {
            continue;
        };
        let bytes = field
            .bytes()
            .await
            .map_err(|e| ApiError::bad_request(format!("读取上传文件失败: {}", e), rid.clone()))?;
        if bytes.is_empty() {
            return Err(ApiError::bad_request("上传文件不能为空", rid.clone()));
        }
        return Ok((name, bytes.to_vec()));
    }
    Err(ApiError::bad_request("请上传文件", rid.clone()))
}

pub(crate) fn optional_project_id_header(headers: &HeaderMap, query_project_id: Option<&str>) -> Option<String> {
    headers
        .get("x-project-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            query_project_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
}

pub(crate) fn raw_file_response(
    bytes: Vec<u8>,
    content_type: &str,
    content_disposition: &str,
) -> Response {
    let mut res = Response::new(Body::from(bytes));
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        axum::http::HeaderValue::from_str(content_type)
            .unwrap_or_else(|_| axum::http::HeaderValue::from_static("application/octet-stream")),
    );
    if let Ok(cd) = axum::http::HeaderValue::from_str(content_disposition) {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
    }
    res
}

pub(crate) fn encode_rfc5987_disposition(filename: &str) -> String {
    let safe_ascii: String = filename
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded: String = filename
        .as_bytes()
        .iter()
        .map(|b| match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (*b as char).to_string()
            }
            _ => format!("%{:02X}", b),
        })
        .collect();
    format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        safe_ascii, encoded
    )
}

pub fn batch4_routes() -> Router<LocalState> {
    Router::new()
        // Time & Auth (5 endpoints + /time)
        .route("/time", get(offline::server_time_full))
        .route("/auth/login", post(auth::login))
        .route("/auth/profile", get(auth::profile))
        .route("/auth/file-session", get(auth::file_session))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/password", post(auth::change_password))
        // Projects (11 endpoints)
        .route("/projects", get(projects::list_projects).post(projects::create_project))
        .route("/projects/template", get(projects::project_template))
        .route("/projects/import", post(projects::import_projects))
        .route("/projects/import/validate", post(projects::validate_import_projects))
        .route(
            "/projects/:id",
            get(projects::get_project)
                .put(projects::update_project)
                .delete(projects::delete_project),
        )
        .route(
            "/projects/:id/members",
            get(projects::list_project_members).post(projects::add_project_member),
        )
        .route(
            "/projects/:id/members/:user_id",
            axum::routing::delete(projects::remove_project_member),
        )
        // Suppliers (11 endpoints)
        .route(
            "/suppliers",
            get(suppliers::list_suppliers).post(suppliers::create_supplier),
        )
        .route("/suppliers/options", get(suppliers::supplier_options))
        .route("/suppliers/export", get(suppliers::export_suppliers))
        .route("/suppliers/template", get(suppliers::supplier_template))
        .route("/suppliers/import", post(suppliers::import_suppliers))
        .route(
            "/suppliers/import/validate",
            post(suppliers::validate_import_suppliers),
        )
        .route(
            "/suppliers/:id",
            get(suppliers::get_supplier)
                .put(suppliers::update_supplier)
                .delete(suppliers::delete_supplier),
        )
        .route("/suppliers/:id/toggle", post(suppliers::toggle_supplier))
        // Files (2 endpoints)
        .route("/files/upload", post(files::upload_files))
        .route("/files/*key", get(files::serve_file))
        // Procurement Tasks (25 endpoints)
        .route(
            "/procurement-tasks",
            get(procurement::list_tasks).post(procurement::create_task),
        )
        .route(
            "/procurement-tasks/:id",
            get(procurement::get_task)
                .put(procurement::update_task)
                .delete(procurement::delete_task),
        )
        .route(
            "/procurement-tasks/:id/total-list",
            get(procurement::get_total_list).put(procurement::save_total_list),
        )
        .route(
            "/procurement-tasks/:id/framework-explanation",
            get(procurement::get_framework_explanation)
                .put(procurement::save_framework_explanation),
        )
        .route(
            "/procurement-tasks/:id/framework-explanation/import-price-compare",
            post(procurement::import_price_compare_to_framework),
        )
        .route(
            "/procurement-tasks/:id/reject-result-report",
            post(procurement::reject_result_report),
        )
        .route(
            "/procurement-tasks/:id/pre-meeting-minutes",
            get(procurement::get_pre_meeting_minutes).put(procurement::save_pre_meeting_minutes),
        )
        .route(
            "/procurement-tasks/:id/notice",
            get(procurement::get_notice).put(procurement::save_notice),
        )
        .route(
            "/procurement-tasks/:id/document",
            get(procurement::get_document).put(procurement::save_document),
        )
        .route(
            "/procurement-tasks/:id/contract-template",
            get(procurement::get_task_contract_template),
        )
        .route(
            "/procurement-tasks/:id/result-report",
            get(procurement::get_result_report).put(procurement::save_result_report),
        )
        .route(
            "/procurement-tasks/:id/result-report/import",
            post(procurement::import_result_report),
        )
        .route(
            "/procurement-tasks/:id/result-report/template",
            get(procurement::result_report_template),
        )
        .route(
            "/procurement-tasks/:id/bidders",
            get(procurement::get_bidders).put(procurement::save_bidders),
        )
        .route(
            "/procurement-tasks/:id/evaluations",
            put(procurement::save_evaluations),
        )
        .route(
            "/procurement-tasks/:id/price-compare",
            get(procurement::get_price_compare).put(procurement::save_price_compare),
        )
        .route(
            "/procurement-tasks/:id/publish",
            post(procurement::publish_task),
        )
        .route(
            "/procurement-tasks/:id/sync-contract-status",
            post(procurement::sync_contract_status),
        )
        .route(
            "/procurement-tasks/:id/modules/:module_key",
            axum::routing::delete(procurement::delete_module),
        )
        // Procurement Templates (7 endpoints)
        .route(
            "/procurement-templates",
            get(procurement::list_templates).post(procurement::create_template),
        )
        .route(
            "/procurement-templates/:id",
            get(procurement::get_template)
                .put(procurement::update_template)
                .delete(procurement::delete_template),
        )
        .route(
            "/procurement-templates/:id/versions",
            get(procurement::list_template_versions),
        )
        .route(
            "/procurement-templates/:id/rollback",
            post(procurement::rollback_template),
        )
        // Templates (15 endpoints)
        .route(
            "/templates",
            get(template::list_templates).post(template::create_template),
        )
        .route("/templates/guide/categories", get(template::guide_categories))
        .route("/templates/guide/generate", post(template::guide_generate))
        .route(
            "/templates/clauses",
            get(template::list_clauses).post(template::create_clause),
        )
        .route(
            "/templates/clauses/:id",
            put(template::update_clause).delete(template::delete_clause),
        )
        .route(
            "/templates/:id",
            get(template::get_template)
                .put(template::update_template)
                .delete(template::delete_template),
        )
        .route(
            "/templates/:id/word-template",
            post(template::upload_word_template),
        )
        .route("/templates/:id/versions", get(template::list_versions))
        .route("/templates/:id/toggle", post(template::toggle_template))
        .route("/templates/:id/rollback", post(template::rollback_template))
        // Doc Templates (6 endpoints)
        .route(
            "/doc-templates",
            get(doc_template::list_doc_templates).post(doc_template::create_doc_template),
        )
        .route(
            "/doc-templates/render/payment-procedure/:procedure_id",
            get(doc_template::render_payment_procedure),
        )
        .route(
            "/doc-templates/:id",
            get(doc_template::get_doc_template)
                .put(doc_template::update_doc_template)
                .delete(doc_template::delete_doc_template),
        )
        // Archive (4 endpoints)
        .route("/archive/entries", get(archive::archive_entries))
        .route("/archive/map", get(archive::archive_map))
        .route("/archive/file", get(archive::archive_file))
        .route("/archive/download", get(archive::archive_download))
        // Dashboard (6 endpoints)
        .route("/dashboard/overview", get(dashboard::overview))
        .route("/dashboard/trend", get(dashboard::trend))
        .route("/dashboard/contract-type", get(dashboard::contract_type))
        .route("/dashboard/invoice-stats", get(dashboard::invoice_stats))
        .route("/dashboard/reminders", get(dashboard::reminders))
        .route("/dashboard/todos", get(dashboard::todos))
        // Notifications (4 endpoints)
        .route("/notifications", get(notification::list_notifications))
        .route("/notifications/unread-count", get(notification::unread_count))
        .route("/notifications/read-all", post(notification::read_all))
        .route("/notifications/:id/read", post(notification::mark_read))
        // Assets (9 endpoints)
        .route(
            "/assets",
            get(asset::list_assets).post(asset::create_asset),
        )
        .route("/assets/flow-summary", get(asset::flow_summary))
        .route("/assets/export", get(asset::export_assets))
        .route("/assets/template", get(asset::asset_template))
        .route("/assets/import", post(asset::import_assets))
        .route("/assets/import/validate", post(asset::validate_import_assets))
        .route(
            "/assets/:id",
            put(asset::update_asset).delete(asset::delete_asset),
        )
        // Labor Auth Ledger (12 endpoints)
        .route(
            "/labor/auth-ledger",
            get(labor::list_ledgers).post(labor::create_ledger),
        )
        .route("/labor/auth-ledger/options", get(labor::options))
        .route("/labor/auth-ledger/export", get(labor::export_ledgers))
        .route("/labor/auth-ledger/preview", post(labor::preview_letter))
        .route(
            "/labor/auth-ledger/export-mark",
            post(labor::export_mark),
        )
        .route(
            "/labor/auth-ledger/:id",
            get(labor::get_ledger)
                .put(labor::update_ledger)
                .delete(labor::delete_ledger),
        )
        .route("/labor/auth-ledger/:id/letter", get(labor::get_letter))
        .route(
            "/labor/auth-ledger/:id/letter-filename",
            get(labor::get_letter_filename),
        )
        .route("/labor/auth-ledger/:id/complete", post(labor::complete_ledger))
        // Cost Management (14 endpoints)
        .route(
            "/cost/labor-receiving/options",
            get(cost::labor_receiving_options),
        )
        .route(
            "/cost/labor-receiving/docs",
            get(cost::list_receiving_docs).post(cost::create_receiving_doc),
        )
        .route(
            "/cost/labor-receiving/docs/:id",
            get(cost::get_receiving_doc)
                .put(cost::update_receiving_doc)
                .delete(cost::delete_receiving_doc),
        )
        .route(
            "/cost/labor-receiving/docs/:id/export",
            get(cost::export_receiving_doc),
        )
        .route(
            "/cost/monthly-profit-loss",
            get(cost::list_profit_losses).post(cost::create_profit_loss),
        )
        .route(
            "/cost/monthly-profit-loss/:id",
            get(cost::get_profit_loss)
                .put(cost::update_profit_loss)
                .delete(cost::delete_profit_loss),
        )
        .route(
            "/cost/monthly-profit-loss/:id/re-snapshot",
            post(cost::re_snapshot_profit_loss),
        )
        .route(
            "/cost/monthly-profit-loss/:id/export",
            get(cost::export_profit_loss),
        )
        // Offline & Claims (10 endpoints)
        .route("/offline/intents", post(offline::apply_intents))
        .route("/offline/conflicts", get(offline::list_conflicts))
        .route("/offline/conflicts/:id", get(offline::get_conflict))
        .route(
            "/offline/conflicts/:id/resolve",
            post(offline::resolve_conflict),
        )
        .route("/claims", post(offline::acquire_claim))
        .route("/claims/heartbeat", post(offline::heartbeat_claim))
        .route("/claims/release", post(offline::release_claim))
        .route("/claims/state", get(offline::get_claim_state))
        .route("/claims/mine", get(offline::list_my_claims))
        .route("/claims/purge-expired", post(offline::purge_expired_claims))
        // Import tasks & Dev-example plugin (4 endpoints)
        .route("/import-tasks", get(ops::list_import_tasks))
        .route("/import-tasks/:id", get(ops::get_import_task))
        .route("/plugin/dev-example/summary", get(ops::dev_example_summary))
        .route(
            "/plugin/dev-example/permissions",
            get(ops::dev_example_permissions),
        )
}
pub async fn local_health(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    let db_ok = sqlx::query("SELECT 1").execute(&state.store.pool).await.is_ok();
    Json(ApiResponse::ok_with_request_id(
        json!({
            "status": "ok",
            "service": "cms-server",
            "runtime": "rust",
            "dbConnected": db_ok,
            "dbMode": "sqlite",
            "localMode": true,
            "upstreamProxy": false,
        }),
        rid,
    ))
}

pub async fn local_rust_info(headers: HeaderMap) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    Json(ApiResponse::ok_with_request_id(
        json!({
            "ffiAbiVersion": cms_ffi::cms_ffi_abi_version(),
            "migratedRoutes": [
                "GET /api/health",
                "GET /api/meta/rust",
                "GET /api/projects",
                "GET /api/projects/:id",
                "/api/contracts/*",
                "/api/daily-reports/*",
                "/api/receipt-orders/*",
                "/api/settlements/*",
                "/api/final-settlements/*",
                "ALL /api/procurement-tasks/*",
                "ALL /api/procurement-templates/*",
                "ALL /api/templates/*",
                "ALL /api/doc-templates/*",
                "ALL /api/archive/*",
                "ALL /api/dashboard/*",
                "ALL /api/notifications/*",
                "ALL /api/assets/*",
                "ALL /api/labor/auth-ledger/*",
                "ALL /api/cost/*",
                "ALL /api/offline/*",
                "ALL /api/claims/*"
            ],
            "fallback": "local-only",
        }),
        rid,
    ))
}

pub async fn local_not_found(headers: HeaderMap) -> ApiError {
    let rid = request_id_from_headers(&headers);
    ApiError::not_found("本地模式暂未实现该接口", rid)
}

pub async fn server_time(headers: HeaderMap) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    Json(ApiResponse::ok_with_request_id(
        json!({ "serverNow": now_ms() }),
        rid,
    ))
}
