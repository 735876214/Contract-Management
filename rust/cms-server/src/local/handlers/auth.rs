//! 本地独立模式认证接口：登录、资料、文件会话 Cookie、登出、改密。

use super::authenticate_local;
use crate::auth::{request_id_from_headers, sign_jwt_hs256, ApiError, JwtClaims};
use crate::local::store::LocalStore;
use crate::LocalState;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, Method};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use cms_domain::{ApiResponse, DomainError, DomainResult};
use serde::Deserialize;
use serde_json::{json, Value};

async fn local_projects_for_auth(store: &LocalStore) -> DomainResult<Vec<Value>> {
    let (list, _) = store.list_projects(None, None, 1, 500).await?;
    let mut out = Vec::with_capacity(list.len());
    for p in list {
        let mut v = serde_json::to_value(p).map_err(|e| DomainError::Internal(e.to_string()))?;
        if let Some(obj) = v.as_object_mut() {
            obj.insert("roleCode".into(), json!("ADMIN"));
        }
        out.push(v);
    }
    Ok(out)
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
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<LoginBody>,
) -> Result<Response, ApiError> {
    let store = &state.store;
    let rid = request_id_from_headers(&headers);
    let Some(user) = store
        .find_user_by_username(body.username.trim())
        .await
        .map_err(|e| ApiError::internal(format!("查询本地用户失败: {}", e), rid.clone()))?
    else {
        let _ = store
            .insert_login_log(
                None,
                Some(body.username.trim()),
                headers.get("x-real-ip").and_then(|v| v.to_str().ok()),
                headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()),
                "FAIL",
            )
            .await;
        return Err(ApiError::unauthorized("用户名或密码错误", rid));
    };
    if user.status != 1 {
        let _ = store
            .insert_login_log(
                Some(&user.id),
                Some(&user.username),
                headers.get("x-real-ip").and_then(|v| v.to_str().ok()),
                headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()),
                "FAIL",
            )
            .await;
        return Err(ApiError::unauthorized("账号已停用", rid));
    }
    let ok = bcrypt::verify(&body.password, &user.password_hash).unwrap_or(false);
    if !ok {
        let _ = store
            .insert_login_log(
                Some(&user.id),
                Some(&user.username),
                headers.get("x-real-ip").and_then(|v| v.to_str().ok()),
                headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()),
                "FAIL",
            )
            .await;
        return Err(ApiError::unauthorized("用户名或密码错误", rid));
    }
    let _ = sqlx::query("UPDATE users SET last_login_at = ? WHERE id = ?")
        .bind(crate::local::store::now_ms())
        .bind(&user.id)
        .execute(&store.pool)
        .await;
    let _ = store
        .insert_login_log(
            Some(&user.id),
            Some(&user.username),
            headers.get("x-real-ip").and_then(|v| v.to_str().ok()),
            headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()),
            "SUCCESS",
        )
        .await;
    let exp = Utc::now().timestamp() + 7 * 24 * 3600;
    let claims = JwtClaims {
        sub: user.id.clone(),
        username: Some(user.username.clone()),
        tv: Some(user.token_version),
        exp: Some(exp),
    };
    let token = sign_jwt_hs256(&claims, &store.jwt_secret);
    let projects = local_projects_for_auth(store)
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
    res.headers_mut()
        .insert(header::SET_COOKIE, cookie_header(Some(&token)));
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
    let projects = local_projects_for_auth(store)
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

pub async fn file_session(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let _ = authenticate_local(&state.store, &headers, &Method::GET).await?;
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().strip_prefix("Bearer "))
        .map(|s| s.trim().to_string());
    let mut res =
        Json(ApiResponse::ok_with_request_id(json!({ "ok": true }), rid)).into_response();
    if let Some(t) = bearer {
        res.headers_mut()
            .insert(header::SET_COOKIE, cookie_header(Some(&t)));
    }
    Ok(res)
}

pub async fn logout(headers: HeaderMap) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let mut res = Json(ApiResponse::ok_with_request_id(true, rid)).into_response();
    res.headers_mut()
        .insert(header::SET_COOKIE, cookie_header(None));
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
        return Err(ApiError::bad_request(
            "新密码长度不能少于 8 位（且需同时包含字母和数字）",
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
