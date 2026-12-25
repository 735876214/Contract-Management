//! 本地独立模式认证接口：登录限流/审计、资料、文件会话 Cookie、登出、改密。

use super::{authenticate_local, extract_client_ip};
use crate::auth::{extract_token, request_id_from_headers, sign_jwt_hs256, ApiError, JwtClaims};
use crate::local::store::{fmt_ms, now_ms, LocalStore};
use crate::LocalState;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use cms_domain::{ApiResponse, DomainError, DomainResult};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const THROTTLE_WINDOW_MS: i64 = 15 * 60 * 1000;
const THROTTLE_MAX_ATTEMPTS: u32 = 5;

static THROTTLE_MAP: OnceLock<Mutex<HashMap<String, Vec<i64>>>> = OnceLock::new();
static DUMMY_BCRYPT_HASH: OnceLock<String> = OnceLock::new();

fn throttle_map() -> &'static Mutex<HashMap<String, Vec<i64>>> {
    THROTTLE_MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn dummy_bcrypt_hash() -> &'static str {
    DUMMY_BCRYPT_HASH
        .get_or_init(|| bcrypt::hash("dummy-constant-time-secret", 4).unwrap_or_default())
}

fn evict_expired_throttle(map: &mut HashMap<String, Vec<i64>>, cutoff: i64) {
    if map.len() > 256 {
        map.retain(|_, v| {
            v.retain(|&ts| ts >= cutoff);
            !v.is_empty()
        });
    }
    if map.len() >= 4096 {
        map.retain(|_, v| {
            v.retain(|&ts| ts >= cutoff);
            !v.is_empty()
        });
        if map.len() >= 4096 {
            let excess = map.len() - 3072;
            let keys: Vec<String> = map.keys().take(excess).cloned().collect();
            for k in keys {
                map.remove(&k);
            }
        }
    }
}

fn check_throttle(key: &str, now: i64) -> Result<(), String> {
    let mut map = throttle_map().lock().unwrap_or_else(|e| e.into_inner());
    let cutoff = now - THROTTLE_WINDOW_MS;
    evict_expired_throttle(&mut map, cutoff);
    if let Some(list) = map.get_mut(key) {
        list.retain(|&ts| ts >= cutoff);
        if list.len() as u32 >= THROTTLE_MAX_ATTEMPTS {
            return Err("尝试次数过多，请 15 分钟后再试".to_string());
        }
        if list.is_empty() {
            map.remove(key);
        }
    }
    Ok(())
}

fn record_throttle_failure(key: &str, now: i64) {
    let mut map = throttle_map().lock().unwrap_or_else(|e| e.into_inner());
    let cutoff = now - THROTTLE_WINDOW_MS;
    evict_expired_throttle(&mut map, cutoff);
    let list = map.entry(key.to_string()).or_default();
    list.retain(|&ts| ts >= cutoff);
    list.push(now);
}

fn clear_throttle(key: &str) {
    let mut map = throttle_map().lock().unwrap_or_else(|e| e.into_inner());
    map.remove(key);
}

fn cookie_is_secure(headers: &HeaderMap) -> bool {
    match std::env::var("CMS_COOKIE_SECURE")
        .unwrap_or_else(|_| "auto".to_string())
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "true" | "1" | "yes" => true,
        "false" | "0" | "no" => false,
        _ => headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.split(',').next().unwrap_or("").trim().eq_ignore_ascii_case("https"))
            .unwrap_or(false),
    }
}

fn cookie_header(token: Option<&str>, path: &str, secure: bool) -> HeaderValue {
    let sec_attr = if secure { "; Secure" } else { "" };
    match token {
        Some(t) if !t.is_empty() => HeaderValue::from_str(&format!(
            "cms_token={}; Path={}; HttpOnly; SameSite=Lax; Max-Age=604800{}",
            t, path, sec_attr
        ))
        .unwrap_or_else(|_| HeaderValue::from_static("cms_token=; Path=/; Max-Age=0")),
        _ => HeaderValue::from_str(&format!(
            "cms_token=; Path={}; HttpOnly; SameSite=Lax; Max-Age=0{}",
            path, sec_attr
        ))
        .unwrap_or_else(|_| HeaderValue::from_static("cms_token=; Path=/; Max-Age=0")),
    }
}

async fn projects_for_user(
    store: &LocalStore,
    user_id: &str,
    is_super_admin: bool,
) -> DomainResult<Vec<Value>> {
    let mut projects = store.list_user_projects(user_id, is_super_admin).await?;
    let multi = store
        .get_sys_param_opt("multi.project.enabled")
        .await?
        .unwrap_or_else(|| "true".to_string());
    if multi.eq_ignore_ascii_case("false") && projects.len() > 1 {
        projects.truncate(1);
    }
    Ok(projects)
}

#[derive(Debug, Deserialize)]
pub struct LoginBody {
    username: String,
    password: String,
}

pub async fn login(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<LoginBody>,
) -> Result<Response, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let username = body.username.trim().to_string();
    let ip = extract_client_ip(&headers);
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let throttle_key = format!(
        "login:{}:{}",
        username.to_ascii_lowercase(),
        ip.as_deref().unwrap_or("local")
    );
    let now = now_ms();

    if let Err(msg) = check_throttle(&throttle_key, now) {
        let _ = store
            .record_login_log(None, &username, "FAIL", ip.as_deref(), ua.as_deref(), Some(&msg))
            .await;
        return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, 42900, msg, rid));
    }

    let user_opt = store
        .find_user_by_username(&username)
        .await
        .map_err(|e| ApiError::internal(format!("查询本地用户失败: {}", e), rid.clone()))?;

    let hash_to_check = user_opt
        .as_ref()
        .map(|u| u.password_hash.as_str())
        .unwrap_or_else(|| dummy_bcrypt_hash());
    let pw_ok = bcrypt::verify(&body.password, hash_to_check).unwrap_or(false);

    let Some(user) = user_opt else {
        record_throttle_failure(&throttle_key, now);
        let _ = store
            .record_login_log(
                None,
                &username,
                "FAIL",
                ip.as_deref(),
                ua.as_deref(),
                Some("用户名或密码错误"),
            )
            .await;
        return Err(ApiError::unauthorized("用户名或密码错误", rid));
    };

    if !pw_ok {
        record_throttle_failure(&throttle_key, now);
        let _ = store
            .record_login_log(
                Some(&user.id),
                &username,
                "FAIL",
                ip.as_deref(),
                ua.as_deref(),
                Some("用户名或密码错误"),
            )
            .await;
        return Err(ApiError::unauthorized("用户名或密码错误", rid));
    }

    if user.status != 1 {
        let _ = store
            .record_login_log(
                Some(&user.id),
                &username,
                "FAIL",
                ip.as_deref(),
                ua.as_deref(),
                Some("账号已停用"),
            )
            .await;
        return Err(ApiError::unauthorized("账号已停用", rid));
    }

    clear_throttle(&throttle_key);
    let _ = store.touch_user_last_login(&user.id).await;
    let _ = store
        .record_login_log(Some(&user.id), &username, "SUCCESS", ip.as_deref(), ua.as_deref(), None)
        .await;
    let exp = Utc::now().timestamp() + 7 * 24 * 3600;
    let claims = JwtClaims {
        sub: user.id.clone(),
        username: Some(user.username.clone()),
        tv: Some(user.token_version),
        exp: Some(exp),
    };
    let token = sign_jwt_hs256(&claims, &store.jwt_secret);
    let projects = projects_for_user(store, &user.id, user.is_super_admin)
        .await
        .map_err(|e| ApiError::internal(format!("加载本地项目失败: {}", e), rid.clone()))?;
    let permissions = if user.is_super_admin {
        vec!["*".to_string()]
    } else {
        store
            .load_user_permissions(&user.id, false)
            .await
            .map_err(|e| ApiError::internal(format!("加载用户权限失败: {}", e), rid.clone()))?
    };
    let roles = store.load_user_roles(&user.id).await.unwrap_or_default();

    let data = json!({
        "token": token,
        "user": {
            "id": user.id,
            "username": user.username,
            "realName": user.real_name,
            "phone": user.phone,
            "email": user.email,
            "status": user.status,
            "isSuperAdmin": user.is_super_admin,
            "roles": roles,
            "permissions": permissions,
        },
        "projects": projects,
    });
    let secure = cookie_is_secure(&headers);
    let mut res = Json(ApiResponse::ok_with_request_id(data, rid)).into_response();
    res.headers_mut()
        .insert(header::SET_COOKIE, cookie_header(Some(&token), "/", secure));
    Ok(res)
}

pub async fn profile(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(store, &headers, &Method::GET).await?;
    let user = store
        .find_user_by_id(&auth.user_id)
        .await
        .map_err(|e| ApiError::internal(format!("查询本地用户失败: {}", e), rid.clone()))?
        .ok_or_else(|| ApiError::unauthorized("用户不存在", rid.clone()))?;
    let projects = projects_for_user(store, &user.id, user.is_super_admin)
        .await
        .map_err(|e| ApiError::internal(format!("加载本地项目失败: {}", e), rid.clone()))?;
    let permissions = if user.is_super_admin {
        vec!["*".to_string()]
    } else {
        store
            .load_user_permissions(&user.id, false)
            .await
            .map_err(|e| ApiError::internal(format!("加载用户权限失败: {}", e), rid.clone()))?
    };
    let roles = store.load_user_roles(&user.id).await.unwrap_or_default();
    let params = store
        .get_public_params()
        .await
        .map_err(|e| ApiError::from_domain(DomainError::Storage(e.to_string()), rid.clone()))?;

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "id": user.id,
            "username": user.username,
            "realName": user.real_name,
            "phone": user.phone,
            "email": user.email,
            "status": user.status,
            "isSuperAdmin": user.is_super_admin,
            "tokenVersion": user.token_version,
            "lastLoginAt": user.last_login_at.map(fmt_ms),
            "createdAt": fmt_ms(user.created_at),
            "updatedAt": fmt_ms(user.updated_at),
            "roles": roles,
            "permissions": permissions,
            "projects": projects,
            "params": params,
        }),
        rid,
    )))
}

pub async fn file_session(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let _ = authenticate_local(&state.store, &headers, &Method::GET).await?;
    let tok = extract_token(&headers, &Method::GET);
    let secure = cookie_is_secure(&headers);
    let mut res =
        Json(ApiResponse::ok_with_request_id(json!({ "ok": true }), rid)).into_response();
    if let Some(t) = tok {
        res.headers_mut().insert(
            header::SET_COOKIE,
            cookie_header(Some(&t), "/", secure),
        );
    }
    Ok(res)
}

pub async fn logout(headers: HeaderMap) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let secure = cookie_is_secure(&headers);
    let mut res = Json(ApiResponse::ok_with_request_id(true, rid)).into_response();
    res.headers_mut()
        .append(header::SET_COOKIE, cookie_header(None, "/", secure));
    res.headers_mut()
        .append(header::SET_COOKIE, cookie_header(None, "/api/files", secure));
    Ok(res)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordBody {
    old_password: String,
    new_password: String,
}

pub async fn change_password(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<ChangePasswordBody>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(store, &headers, &Method::POST).await?;
    let pwd_key = format!("pwd:{}", auth.user_id);
    let now = now_ms();
    if let Err(msg) = check_throttle(&pwd_key, now) {
        return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, 42900, msg, rid));
    }
    let user = store
        .find_user_by_id(&auth.user_id)
        .await
        .map_err(|e| ApiError::internal(format!("查询本地用户失败: {}", e), rid.clone()))?
        .ok_or_else(|| ApiError::unauthorized("用户不存在", rid.clone()))?;
    if !bcrypt::verify(&body.old_password, &user.password_hash).unwrap_or(false) {
        record_throttle_failure(&pwd_key, now);
        return Err(ApiError::forbidden("原密码不正确", rid));
    }
    clear_throttle(&pwd_key);
    let has_letter = body.new_password.chars().any(|c| c.is_ascii_alphabetic());
    let has_digit = body.new_password.chars().any(|c| c.is_ascii_digit());
    if body.new_password.len() < 8 || !has_letter || !has_digit {
        return Err(ApiError::bad_request(
            "新密码长度不能少于 8 位（且需同时包含字母和数字）",
            rid,
        ));
    }
    if body.new_password.len() > 128 {
        return Err(ApiError::bad_request("新密码长度不能超过 128 位", rid));
    }
    const WEAK_PASSWORDS: &[&str] = &[
        "admin123",
        "admin1234",
        "admin@123",
        "administrator",
        "password",
        "password1",
        "password123",
        "passw0rd",
        "qwerty123",
        "qwertyuiop",
        "abc12345",
        "abcd1234",
        "a1234567",
        "12345678",
        "123456789",
        "cms12345",
        "welcome1",
        "letmein1",
    ];
    let lower_pwd = body.new_password.to_ascii_lowercase();
    if WEAK_PASSWORDS.contains(&lower_pwd.as_str()) {
        return Err(ApiError::bad_request(
            "这是常见弱口令，请换一个（如「项目缩写 + 随机数字」）",
            rid,
        ));
    }
    let hash = bcrypt::hash(&body.new_password, bcrypt::DEFAULT_COST)
        .map_err(|e| ApiError::internal(format!("密码哈希失败: {}", e), rid.clone()))?;
    store
        .update_password(&user.id, &hash)
        .await
        .map_err(|e| ApiError::internal(format!("更新密码失败: {}", e), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(true, rid)))
}
