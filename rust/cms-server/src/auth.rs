//! JWT（HS256）校验 + `User.tokenVersion`（`tv`）版本检查 + RBAC 权限码加载。
//!
//! 对齐 `server/src/modules/auth/jwt.strategy.ts` 与 `auth.service.ts`：
//! - 支持 `Authorization: Bearer <jwt>`；GET 请求额外接受 `cms_token` Cookie；
//! - 载荷 `{ sub, username, tv }`；`exp` 存在时校验过期；
//! - 查库校验 `status === 1` 且 `tv === User.tokenVersion`；
//! - 超管加载全部权限码，普通用户按 UserRole → RolePermission → Permission 去重汇总。

use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use cms_domain::{err_codes, ApiResponse};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use sqlx::{PgPool, Row};

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JwtClaims {
    pub sub: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub tv: Option<i64>,
    #[serde(default)]
    pub exp: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user_id: String,
    pub username: String,
    pub is_super_admin: bool,
    pub permissions: Vec<String>,
}

impl AuthUser {
    pub fn has_permission(&self, code: &str) -> bool {
        self.is_super_admin || self.permissions.iter().any(|p| p == code)
    }
}

/// 统一 API 错误 → HTTP 状态码 + 标准响应信封
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: i32,
    pub message: String,
    pub request_id: Option<String>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: i32, message: impl Into<String>, request_id: Option<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            request_id,
        }
    }

    pub fn bad_request(msg: impl Into<String>, rid: Option<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, err_codes::BAD_REQUEST, msg, rid)
    }

    pub fn unauthorized(msg: impl Into<String>, rid: Option<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, err_codes::UNAUTHORIZED, msg, rid)
    }

    pub fn forbidden(msg: impl Into<String>, rid: Option<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, err_codes::FORBIDDEN, msg, rid)
    }

    pub fn not_found(msg: impl Into<String>, rid: Option<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, err_codes::NOT_FOUND, msg, rid)
    }

    pub fn project_context_missing(rid: Option<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, 1412, "缺少项目上下文（x-project-id）", rid)
    }

    pub fn project_not_member(rid: Option<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, 1411, "无权访问该项目", rid)
    }

    pub fn project_not_found(rid: Option<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, 1410, "项目不存在", rid)
    }

    pub fn conflict(msg: impl Into<String>, rid: Option<String>) -> Self {
        Self::new(StatusCode::CONFLICT, err_codes::CONFLICT, msg, rid)
    }

    pub fn internal(msg: impl Into<String>, rid: Option<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, err_codes::INTERNAL_ERROR, msg, rid)
    }

    pub fn upstream(msg: impl Into<String>, rid: Option<String>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, err_codes::UPSTREAM_UNAVAILABLE, msg, rid)
    }
}

impl ApiError {
    /// 领域错误 → HTTP 错误（code 取自 `DomainError::code`，属契约）
    pub fn from_domain(e: cms_domain::DomainError, rid: Option<String>) -> Self {
        let status = StatusCode::from_u16(e.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        Self::new(status, e.code(), e.message().to_string(), rid)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body: ApiResponse<()> =
            ApiResponse::err_with_request_id(self.code, self.message, self.request_id);
        (self.status, Json(body)).into_response()
    }
}

pub fn request_id_from_headers(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn b64_decode(s: &str) -> Result<Vec<u8>, &'static str> {
    URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .map_err(|_| "invalid base64url")
}

/// 校验 HS256 JWT：拆三段 → base64url 解头/载荷 → HMAC-SHA256 验签 → 校验 exp
pub fn verify_jwt_hs256(token: &str, secret: &str, now_secs: i64) -> Result<JwtClaims, &'static str> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Err("invalid token format");
    }
    let (h_b64, p_b64, s_b64) = (parts[0], parts[1], parts[2]);

    let header_bytes = b64_decode(h_b64)?;
    let header: serde_json::Value = serde_json::from_slice(&header_bytes).map_err(|_| "invalid header")?;
    if header.get("alg").and_then(|v| v.as_str()) != Some("HS256") {
        return Err("unsupported alg");
    }

    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).map_err(|_| "invalid secret")?;
    let signing_input = format!("{}.{}", h_b64, p_b64);
    mac.update(signing_input.as_bytes());
    let sig = b64_decode(s_b64)?;
    mac.verify_slice(&sig).map_err(|_| "invalid signature")?;

    let payload_bytes = b64_decode(p_b64)?;
    let claims: JwtClaims = serde_json::from_slice(&payload_bytes).map_err(|_| "invalid claims")?;
    if let Some(exp) = claims.exp {
        if exp <= now_secs {
            return Err("token expired");
        }
    }
    Ok(claims)
}

/// 测试/本地工具：签一个 HS256 JWT
pub fn sign_jwt_hs256(claims: &JwtClaims, secret: &str) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let payload_json = serde_json::to_vec(claims).expect("serialize claims");
    let payload = URL_SAFE_NO_PAD.encode(payload_json);
    let signing_input = format!("{}.{}", header, payload);
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac key");
    mac.update(signing_input.as_bytes());
    let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    format!("{}.{}", signing_input, sig)
}

/// 提取 token：Bearer 头优先；GET 请求额外接受 `cms_token` Cookie
pub fn extract_token(headers: &HeaderMap, method: &Method) -> Option<String> {
    if let Some(v) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        let trimmed = v.trim();
        if let Some(rest) = trimmed.strip_prefix("Bearer ").or_else(|| trimmed.strip_prefix("bearer ")) {
            let t = rest.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    if method == Method::GET {
        if let Some(raw) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
            for part in raw.split(';') {
                if let Some(val) = part.trim().strip_prefix("cms_token=") {
                    let t = val.trim();
                    if !t.is_empty() {
                        return Some(t.to_string());
                    }
                }
            }
        }
    }
    None
}

/// 校验当前请求用户并加载权限（需 DB 连接与 JWT_SECRET）
pub async fn authenticate(
    pool: Option<&PgPool>,
    jwt_secret: Option<&str>,
    headers: &HeaderMap,
    method: &Method,
) -> Result<AuthUser, ApiError> {
    let rid = request_id_from_headers(headers);
    let Some(token) = extract_token(headers, method) else {
        return Err(ApiError::unauthorized("未登录或令牌缺失", rid));
    };
    let Some(secret) = jwt_secret.filter(|s| !s.is_empty()) else {
        return Err(ApiError::internal("JWT_SECRET 未配置", rid));
    };
    let now = chrono::Utc::now().timestamp();
    let claims = verify_jwt_hs256(&token, secret, now)
        .map_err(|e| ApiError::unauthorized(format!("令牌无效：{}", e), rid.clone()))?;
    let Some(pool) = pool else {
        return Err(ApiError::internal("数据库未配置（DATABASE_URL）", rid));
    };

    let row = sqlx::query(
        r#"SELECT "id", "username", "status", "isSuperAdmin", "tokenVersion" FROM "User" WHERE "id" = $1"#,
    )
    .bind(&claims.sub)
    .fetch_optional(pool)
    .await
    .map_err(|e| {
        tracing::error!("加载用户失败: {}", e);
        ApiError::internal("查询用户失败", rid.clone())
    })?;

    let Some(row) = row else {
        return Err(ApiError::unauthorized("用户不存在", rid));
    };
    let status: i32 = row.try_get("status").map_err(|_| ApiError::internal("读取用户状态失败", rid.clone()))?;
    if status != 1 {
        return Err(ApiError::unauthorized("账号已停用", rid));
    }
    let token_version: i32 = row
        .try_get("tokenVersion")
        .map_err(|_| ApiError::internal("读取令牌版本失败", rid.clone()))?;
    let claims_tv = claims.tv.unwrap_or(0);
    if claims_tv != token_version as i64 {
        return Err(ApiError::unauthorized("令牌已失效，请重新登录", rid));
    }
    let username: String = row.try_get("username").unwrap_or_default();
    let is_super_admin: bool = row.try_get("isSuperAdmin").unwrap_or(false);

    let permissions: Vec<String> = if is_super_admin {
        sqlx::query(r#"SELECT "code" FROM "Permission""#)
            .fetch_all(pool)
            .await
            .map_err(|e| {
                tracing::error!("加载全部权限失败: {}", e);
                ApiError::internal("查询权限失败", rid.clone())
            })?
            .into_iter()
            .filter_map(|r| r.try_get::<String, _>("code").ok())
            .collect()
    } else {
        sqlx::query(
            r#"SELECT DISTINCT p."code"
               FROM "UserRole" ur
               JOIN "Role" r ON r."id" = ur."roleId"
               JOIN "RolePermission" rp ON rp."roleId" = r."id"
               JOIN "Permission" p ON p."id" = rp."permissionId"
               WHERE ur."userId" = $1 AND r."status" = 1"#,
        )
        .bind(&claims.sub)
        .fetch_all(pool)
        .await
        .map_err(|e| {
            tracing::error!("加载用户权限失败: {}", e);
            ApiError::internal("查询权限失败", rid.clone())
        })?
        .into_iter()
        .filter_map(|r| r.try_get::<String, _>("code").ok())
        .collect()
    };

    Ok(AuthUser {
        user_id: claims.sub,
        username,
        is_super_admin,
        permissions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_and_verify_hs256_roundtrip() {
        let secret = "test-secret-please-change-32bytes!";
        let claims = JwtClaims {
            sub: "u-1".into(),
            username: Some("admin".into()),
            tv: Some(2),
            exp: Some(4_102_444_800),
        };
        let token = sign_jwt_hs256(&claims, secret);
        let decoded = verify_jwt_hs256(&token, secret, 1_700_000_000).unwrap();
        assert_eq!(decoded, claims);
        assert!(verify_jwt_hs256(&token, "wrong-secret", 1_700_000_000).is_err());
        assert!(verify_jwt_hs256(&token, secret, 4_102_444_900).is_err(), "过期令牌应被拒绝");
    }

    #[test]
    fn tampered_payload_rejected() {
        let secret = "test-secret-please-change-32bytes!";
        let claims = JwtClaims {
            sub: "u-1".into(),
            username: None,
            tv: Some(10),
            exp: None,
        };
        let token = sign_jwt_hs256(&claims, secret);
        let parts: Vec<&str> = token.split('.').collect();
        let forged_payload = URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&JwtClaims {
                sub: "u-1".into(),
                username: None,
                tv: Some(999),
                exp: None,
            })
            .unwrap(),
        );
        let forged = format!("{}.{}.{}", parts[0], forged_payload, parts[2]);
        assert!(verify_jwt_hs256(&forged, secret, 1_700_000_000).is_err());
    }

    #[test]
    fn extract_token_bearer_and_cookie() {
        let mut h = HeaderMap::new();
        h.insert(header::AUTHORIZATION, "Bearer abc.def.ghi".parse().unwrap());
        assert_eq!(extract_token(&h, &Method::POST).as_deref(), Some("abc.def.ghi"));

        let mut h2 = HeaderMap::new();
        h2.insert(header::COOKIE, "foo=1; cms_token=xyz.123.456; bar=2".parse().unwrap());
        assert_eq!(extract_token(&h2, &Method::GET).as_deref(), Some("xyz.123.456"));
        // 非 GET 不认 Cookie
        assert!(extract_token(&h2, &Method::POST).is_none());
    }
}
