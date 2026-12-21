//! 本地独立模式 HTTP 路由处理：本地登录/鉴权、项目/供应商/合同 CRUD、附件上传下载、
//! S3 配置与同步 API、以及供前端启动时使用的轻量桩接口。

use crate::auth::{extract_token, request_id_from_headers, sign_jwt_hs256, verify_jwt_hs256, ApiError, AuthUser, JwtClaims};
use crate::local::s3::S3Config;
use crate::local::store::{
    content_type_for_key, is_blocked_upload_ext, now_ms, safe_join, FileRecord, LocalStore,
};
use crate::local::sync::{run_sync, test_s3_connection};
use crate::AppState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method};
use axum::response::{IntoResponse, Response};
use axum::Json;
use cms_domain::{paginate, ApiResponse, DomainResult};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

fn require_local(state: &AppState, headers: &HeaderMap) -> Result<LocalStore, ApiError> {
    state
        .local
        .clone()
        .ok_or_else(|| ApiError::internal("当前不是本地独立模式", request_id_from_headers(headers)))
}

pub async fn authenticate_local(store: &LocalStore, headers: &HeaderMap, method: &Method) -> Result<AuthUser, ApiError> {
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
    Ok(AuthUser {
        user_id: user.id,
        username: user.username,
        is_super_admin: user.is_super_admin,
        permissions: if user.is_super_admin { vec!["*".to_string()] } else { vec![] },
    })
}

async fn local_projects_for_auth(store: &LocalStore) -> DomainResult<Vec<Value>> {
    let (mut list, _) = store.list_projects(None, None, 1, 500).await?;
    for p in &mut list {
        if let Some(obj) = p.as_object_mut() {
            obj.insert("roleCode".into(), json!("ADMIN"));
        }
    }
    Ok(list)
}

fn cookie_header(token: Option<&str>) -> HeaderValue {
    match token {
        Some(t) if !t.is_empty() => HeaderValue::from_str(&format!(
            "cms_token={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=604800",
            t
        ))
        .unwrap_or_else(|_| HeaderValue::from_static("cms_token=; Path=/; Max-Age=0")),
        _ => HeaderValue::from_static("cms_token=; Path=/; Max-Age=0"),
    }
}

#[derive(Debug, Deserialize)]
pub struct LoginBody {
    username: String,
    password: String,
}

pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LoginBody>,
) -> Result<Response, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let Some(user) = store
        .find_user_by_username(body.username.trim())
        .await
        .map_err(|e| ApiError::internal(format!("查询本地用户失败: {}", e), rid.clone()))?
    else {
        return Err(ApiError::unauthorized("用户名或密码错误", rid));
    };
    if user.status != 1 {
        return Err(ApiError::unauthorized("账号已停用", rid));
    }
    let ok = bcrypt::verify(&body.password, &user.password_hash).unwrap_or(false);
    if !ok {
        return Err(ApiError::unauthorized("用户名或密码错误", rid));
    }
    let exp = Utc::now().timestamp() + 7 * 24 * 3600;
    let claims = JwtClaims {
        sub: user.id.clone(),
        username: Some(user.username.clone()),
        tv: Some(user.token_version),
        exp: Some(exp),
    };
    let token = sign_jwt_hs256(&claims, &store.jwt_secret);
    let projects = local_projects_for_auth(&store)
        .await
        .map_err(|e| ApiError::internal(format!("加载本地项目失败: {}", e), rid.clone()))?;
    let permissions = if user.is_super_admin { vec!["*".to_string()] } else { vec![] };
    let data = json!({
        "token": token,
        "user": {
            "id": user.id,
            "username": user.username,
            "realName": user.real_name,
            "isSuperAdmin": user.is_super_admin,
            "permissions": permissions,
        },
        "projects": projects,
    });
    let mut res = Json(ApiResponse::ok_with_request_id(data, rid)).into_response();
    res.headers_mut().insert(header::SET_COOKIE, cookie_header(Some(&token)));
    Ok(res)
}

pub async fn profile(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&store, &headers, &Method::GET).await?;
    let user = store
        .find_user_by_id(&auth.user_id)
        .await
        .map_err(|e| ApiError::internal(format!("查询本地用户失败: {}", e), rid.clone()))?
        .ok_or_else(|| ApiError::unauthorized("用户不存在", rid.clone()))?;
    let projects = local_projects_for_auth(&store)
        .await
        .map_err(|e| ApiError::internal(format!("加载本地项目失败: {}", e), rid.clone()))?;
    let permissions = if user.is_super_admin { vec!["*".to_string()] } else { vec![] };
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "id": user.id,
            "username": user.username,
            "realName": user.real_name,
            "isSuperAdmin": user.is_super_admin,
            "permissions": permissions,
            "projects": projects,
            "params": {},
        }),
        rid,
    )))
}

pub async fn file_session(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _ = authenticate_local(&store, &headers, &Method::GET).await?;
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().strip_prefix("Bearer "))
        .map(|s| s.trim().to_string());
    let mut res = Json(ApiResponse::ok_with_request_id(json!({ "ok": true }), rid)).into_response();
    if let Some(t) = bearer {
        res.headers_mut().insert(header::SET_COOKIE, cookie_header(Some(&t)));
    }
    Ok(res)
}

pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    let _store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let mut res = Json(ApiResponse::ok_with_request_id(true, rid)).into_response();
    res.headers_mut().insert(header::SET_COOKIE, cookie_header(None));
    Ok(res)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordBody {
    old_password: String,
    new_password: String,
}

pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ChangePasswordBody>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&store, &headers, &Method::POST).await?;
    let user = store
        .find_user_by_id(&auth.user_id)
        .await
        .map_err(|e| ApiError::internal(format!("查询本地用户失败: {}", e), rid.clone()))?
        .ok_or_else(|| ApiError::unauthorized("用户不存在", rid.clone()))?;
    if !bcrypt::verify(&body.old_password, &user.password_hash).unwrap_or(false) {
        return Err(ApiError::forbidden("原密码不正确", rid));
    }
    let has_letter = body.new_password.chars().any(|c| c.is_ascii_alphabetic());
    let has_digit = body.new_password.chars().any(|c| c.is_ascii_digit());
    if body.new_password.len() < 8 || !has_letter || !has_digit {
        return Err(ApiError::bad_request("新密码长度不能少于 8 位（且需同时包含字母和数字）", rid));
    }
    let hash = bcrypt::hash(&body.new_password, bcrypt::DEFAULT_COST)
        .map_err(|e| ApiError::internal(format!("密码哈希失败: {}", e), rid.clone()))?;
    store
        .update_password(&user.id, &hash)
        .await
        .map_err(|e| ApiError::internal(format!("更新密码失败: {}", e), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(true, rid)))
}

pub async fn server_time(headers: HeaderMap) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    Json(ApiResponse::ok_with_request_id(json!({ "serverNow": now_ms() }), rid))
}

// ---------- Projects ----------

pub async fn local_list_projects(
    store: &LocalStore,
    headers: &HeaderMap,
    query: HashMap<String, String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(headers);
    let _auth = authenticate_local(store, headers, &Method::GET).await?;
    let page = paginate(query.get("page").map(|s| s.as_str()), query.get("pageSize").map(|s| s.as_str()), 500)
        .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let keyword = query.get("keyword").map(|s| s.as_str());
    let status = query.get("status").map(|s| s.as_str());
    let (list, total) = store
        .list_projects(keyword, status, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::internal(format!("查询本地项目失败: {}", e), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn local_get_project(
    store: &LocalStore,
    headers: &HeaderMap,
    id: &str,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(headers);
    let _auth = authenticate_local(store, headers, &Method::GET).await?;
    let p = store
        .get_project(id)
        .await
        .map_err(|e| ApiError::internal(format!("查询本地项目失败: {}", e), rid.clone()))?
        .ok_or_else(|| ApiError::not_found("项目不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(p, rid)))
}

pub async fn create_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::POST).await?;
    let created = store
        .create_project(&body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::PUT).await?;
    let updated = store
        .update_project(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::DELETE).await?;
    let ok = store
        .delete_project(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    if !ok {
        return Err(ApiError::not_found("项目不存在", rid));
    }
    Ok(Json(ApiResponse::ok_with_request_id(true, rid)))
}

// ---------- Suppliers ----------

pub async fn list_suppliers(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::GET).await?;
    let page = paginate(query.get("page").map(|s| s.as_str()), query.get("pageSize").map(|s| s.as_str()), 500)
        .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let (list, total) = store
        .list_suppliers(query.get("keyword").map(|s| s.as_str()), page.page, page.page_size)
        .await
        .map_err(|e| ApiError::internal(format!("查询本地供应商失败: {}", e), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn get_supplier(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::GET).await?;
    let s = store
        .get_supplier(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("供应商不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(s, rid)))
}

pub async fn create_supplier(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::POST).await?;
    let created = store
        .create_supplier(&body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_supplier(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::PUT).await?;
    let updated = store
        .update_supplier(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_supplier(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::DELETE).await?;
    let ok = store
        .delete_supplier(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    if !ok {
        return Err(ApiError::not_found("供应商不存在", rid));
    }
    Ok(Json(ApiResponse::ok_with_request_id(true, rid)))
}

// ---------- Contracts ----------

pub async fn list_contracts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::GET).await?;
    let page = paginate(query.get("page").map(|s| s.as_str()), query.get("pageSize").map(|s| s.as_str()), 500)
        .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let header_pid = headers.get("x-project-id").and_then(|v| v.to_str().ok());
    let project_id = query.get("projectId").map(|s| s.as_str()).or(header_pid);
    let (list, total) = store
        .list_contracts(project_id, query.get("keyword").map(|s| s.as_str()), page.page, page.page_size)
        .await
        .map_err(|e| ApiError::internal(format!("查询本地合同失败: {}", e), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn get_contract(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::GET).await?;
    let c = store
        .get_contract(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("合同不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(c, rid)))
}

pub async fn create_contract(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::POST).await?;
    let header_pid = headers.get("x-project-id").and_then(|v| v.to_str().ok());
    let created = store
        .create_contract(&body, header_pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_contract(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::PUT).await?;
    let updated = store
        .update_contract(&id, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_contract(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::DELETE).await?;
    let ok = store
        .delete_contract(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    if !ok {
        return Err(ApiError::not_found("合同不存在", rid));
    }
    Ok(Json(ApiResponse::ok_with_request_id(true, rid)))
}

// ---------- Files ----------

pub async fn upload_files(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    mut multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::POST).await?;
    let project_id = headers
        .get("x-project-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| query.get("projectId").cloned().filter(|s| !s.is_empty()));
    let month = Utc::now().format("%Y-%m").to_string();
    let mut uploaded = Vec::new();

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("解析上传表单失败: {}", e), rid.clone()))?
    {
        let Some(orig_name) = field.file_name().map(|s| s.to_string()) else { continue };
        let content_type = field.content_type().map(|s| s.to_string());
        let bytes = field
            .bytes()
            .await
            .map_err(|e| ApiError::bad_request(format!("读取上传文件失败: {}", e), rid.clone()))?;
        if bytes.len() > 50 * 1024 * 1024 {
            return Err(ApiError::bad_request("单文件大小不能超过 50MB", rid));
        }
        let ext = orig_name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if is_blocked_upload_ext(&ext) {
            return Err(ApiError::bad_request(format!("不允许上传该类型文件: {}", orig_name), rid));
        }
        let safe_name = format!(
            "{}-{}{}",
            now_ms(),
            &Uuid::new_v4().simple().to_string()[..8],
            if ext.is_empty() { String::new() } else { format!(".{}", ext) }
        );
        let key = match &project_id {
            Some(pid) => format!("p/{}/{}/{}", pid, month, safe_name),
            None => format!("global/{}/{}", month, safe_name),
        };
        let Some(abs) = safe_join(&store.files_dir, &key) else {
            return Err(ApiError::bad_request("非法存储键", rid));
        };
        if let Some(parent) = abs.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| ApiError::internal(format!("创建附件目录失败: {}", e), rid.clone()))?;
        }
        tokio::fs::write(&abs, &bytes)
            .await
            .map_err(|e| ApiError::internal(format!("写入附件失败: {}", e), rid.clone()))?;
        let rec = FileRecord {
            storage_key: key.clone(),
            project_id: project_id.clone(),
            file_name: orig_name.clone(),
            size: bytes.len() as i64,
            content_type: content_type.or_else(|| Some(content_type_for_key(&key).to_string())),
            local_path: key.clone(),
            s3_etag: None,
            sync_state: "LOCAL_ONLY".into(),
        };
        store
            .insert_file(&rec)
            .await
            .map_err(|e| ApiError::internal(format!("记录附件元数据失败: {}", e), rid.clone()))?;
        uploaded.push(json!({
            "fileName": orig_name,
            "url": format!("/api/files/{}", key),
            "key": key,
            "size": bytes.len(),
        }));
    }
    if uploaded.is_empty() {
        return Err(ApiError::bad_request("未选择文件", rid));
    }
    Ok(Json(ApiResponse::ok_with_request_id(Value::Array(uploaded), rid)))
}

pub async fn serve_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(key): Path<String>,
) -> Result<Response, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::GET).await?;
    let key = key.trim_start_matches('/').to_string();
    let Some(abs) = safe_join(&store.files_dir, &key) else {
        return Err(ApiError::bad_request("非法文件键", rid));
    };
    let bytes = match tokio::fs::read(&abs).await {
        Ok(b) => b,
        Err(_) => return Err(ApiError::not_found("文件不存在或已被清理", rid)),
    };
    let rec = store.get_file(&key).await.map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let ct = rec
        .as_ref()
        .and_then(|r| r.content_type.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| content_type_for_key(&key).to_string());
    let file_name = rec
        .as_ref()
        .map(|r| r.file_name.clone())
        .unwrap_or_else(|| key.rsplit('/').next().unwrap_or("file").to_string());
    let mut res = Response::new(axum::body::Body::from(bytes));
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&ct).unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    if let Ok(cd) = HeaderValue::from_str(&format!("inline; filename=\"{}\"", file_name.replace('"', ""))) {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
    }
    Ok(res)
}

// ---------- S3 config & sync ----------

fn masked_s3(cfg: Option<S3Config>) -> Value {
    match cfg {
        Some(c) => json!({
            "configured": true,
            "endpoint": c.endpoint,
            "region": c.region,
            "bucket": c.bucket,
            "accessKey": c.access_key,
            "prefix": c.prefix,
            "forcePathStyle": c.force_path_style,
            "hasSecretKey": !c.secret_key.is_empty(),
            "secretKey": "",
        }),
        None => json!({
            "configured": false,
            "endpoint": "",
            "region": "us-east-1",
            "bucket": "",
            "accessKey": "",
            "prefix": "cms/v1",
            "forcePathStyle": true,
            "hasSecretKey": false,
            "secretKey": "",
        }),
    }
}

async fn merge_s3_config(store: &LocalStore, body: &Value) -> DomainResult<S3Config> {
    let existing = store.get_s3_config().await?;
    let get_str = |key: &str| -> Option<String> {
        body.get(key).and_then(|v| v.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    };
    let endpoint = get_str("endpoint")
        .or_else(|| existing.as_ref().map(|c| c.endpoint.clone()))
        .ok_or_else(|| "S3 endpoint 不能为空".to_string())?;
    let bucket = get_str("bucket")
        .or_else(|| existing.as_ref().map(|c| c.bucket.clone()))
        .ok_or_else(|| "S3 bucket 不能为空".to_string())?;
    let access_key = get_str("accessKey")
        .or_else(|| existing.as_ref().map(|c| c.access_key.clone()))
        .ok_or_else(|| "S3 accessKey 不能为空".to_string())?;
    let input_secret = body.get("secretKey").and_then(|v| v.as_str()).map(|s| s.trim().to_string());
    let secret_key = match input_secret {
        Some(s) if !s.is_empty() && s != "***" => s,
        _ => existing
            .as_ref()
            .map(|c| c.secret_key.clone())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "S3 secretKey 不能为空".to_string())?,
    };
    let cfg = S3Config {
        endpoint,
        region: get_str("region")
            .or_else(|| existing.as_ref().map(|c| c.region.clone()))
            .unwrap_or_else(|| "us-east-1".into()),
        bucket,
        access_key,
        secret_key,
        prefix: get_str("prefix")
            .or_else(|| existing.as_ref().map(|c| c.prefix.clone()))
            .unwrap_or_else(|| "cms/v1".into()),
        force_path_style: body
            .get("forcePathStyle")
            .and_then(|v| v.as_bool())
            .or_else(|| existing.as_ref().map(|c| c.force_path_style))
            .unwrap_or(true),
    }
    .normalized();
    cfg.validate()?;
    Ok(cfg)
}

pub async fn get_s3_config(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::GET).await?;
    let cfg = store
        .get_s3_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(masked_s3(cfg), rid)))
}

pub async fn put_s3_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::PUT).await?;
    let cfg = merge_s3_config(&store, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    store
        .save_s3_config(&cfg)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(masked_s3(Some(cfg)), rid)))
}

pub async fn test_s3_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::POST).await?;
    let cfg = merge_s3_config(&store, &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let count = test_s3_connection(cfg.clone())
        .await
        .map_err(|e| ApiError::upstream(format!("S3 连接失败: {}", e), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "ok": true, "endpoint": cfg.endpoint, "bucket": cfg.bucket, "prefix": cfg.prefix, "objects": count }),
        rid,
    )))
}

pub async fn run_sync_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::POST).await?;
    let report = run_sync(&store)
        .await
        .map_err(|e| ApiError::upstream(format!("同步失败: {}", e), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        serde_json::to_value(report).unwrap_or(Value::Null),
        rid,
    )))
}

pub async fn sync_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::GET).await?;
    let cfg = store
        .get_s3_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let last_sync_at = store
        .get_meta("last_sync_at")
        .await
        .ok()
        .flatten()
        .and_then(|s| s.parse::<i64>().ok());
    let last_report: Value = store
        .get_meta("last_sync_report")
        .await
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "deviceId": store.device_id,
            "configured": cfg.is_some(),
            "lastSyncAt": last_sync_at,
            "lastReport": last_report,
            "s3": masked_s3(cfg),
        }),
        rid,
    )))
}

pub async fn local_backup(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = require_local(&state, &headers)?;
    let rid = request_id_from_headers(&headers);
    let _auth = authenticate_local(&store, &headers, &Method::POST).await?;
    let info = crate::local::backup::create_backup(&store)
        .await
        .map_err(|e| ApiError::internal(format!("本地备份失败: {}", e), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(info, rid)))
}

// ---------- UI bootstrap stubs ----------

pub async fn unread_count(headers: HeaderMap) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    Json(ApiResponse::ok_with_request_id(json!({ "count": 0 }), rid))
}

pub async fn dict_options(Path(_type_code): Path<String>, headers: HeaderMap) -> Json<ApiResponse<Vec<Value>>> {
    let rid = request_id_from_headers(&headers);
    Json(ApiResponse::ok_with_request_id(Vec::new(), rid))
}

pub async fn dict_options_batch(
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    let mut out = serde_json::Map::new();
    if let Some(types) = query.get("types") {
        for t in types.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
            out.insert(t.to_string(), json!([]));
        }
    }
    Json(ApiResponse::ok_with_request_id(Value::Object(out), rid))
}

pub async fn dict_items(headers: HeaderMap) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    Json(ApiResponse::ok_with_request_id(
        json!({ "list": [], "total": 0, "page": 1, "pageSize": 20 }),
        rid,
    ))
}
