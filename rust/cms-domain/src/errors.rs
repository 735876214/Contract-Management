//! 统一领域错误：取代各层 `Result<_, String>`，保留语义并映射到稳定错误码（ADR-003）。

use crate::err_codes;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainError {
    BadRequest(String),
    Unauthorized(String),
    Forbidden(String),
    ProjectRequired(String),
    NotFound(String),
    /// 版本/并发冲突
    Conflict(String),
    /// 存储层（SQLite / PostgreSQL / 文件系统）
    Storage(String),
    /// 外部依赖（S3、上游服务）
    External(String),
    Internal(String),
}

pub type DomainResult<T> = Result<T, DomainError>;

impl DomainError {
    /// 稳定错误码（契约）
    pub fn code(&self) -> i32 {
        match self {
            Self::BadRequest(_) => err_codes::BAD_REQUEST,
            Self::Unauthorized(_) => err_codes::UNAUTHORIZED,
            Self::Forbidden(_) => err_codes::FORBIDDEN,
            Self::ProjectRequired(_) => err_codes::PROJECT_REQUIRED,
            Self::NotFound(_) => err_codes::NOT_FOUND,
            Self::Conflict(_) => err_codes::CONFLICT,
            Self::External(_) => err_codes::UPSTREAM_UNAVAILABLE,
            Self::Storage(_) | Self::Internal(_) => err_codes::INTERNAL_ERROR,
        }
    }

    /// 对应 HTTP 状态码数值（不引入 http crate 依赖）
    pub fn http_status(&self) -> u16 {
        match self {
            Self::BadRequest(_) => 400,
            Self::Unauthorized(_) => 401,
            Self::Forbidden(_) | Self::ProjectRequired(_) => 403,
            Self::NotFound(_) => 404,
            Self::Conflict(_) => 409,
            Self::External(_) => 502,
            Self::Storage(_) | Self::Internal(_) => 500,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::BadRequest(m)
            | Self::Unauthorized(m)
            | Self::Forbidden(m)
            | Self::ProjectRequired(m)
            | Self::NotFound(m)
            | Self::Conflict(m)
            | Self::Storage(m)
            | Self::External(m)
            | Self::Internal(m) => m,
        }
    }
}

impl fmt::Display for DomainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message())
    }
}

impl std::error::Error for DomainError {}

impl From<&str> for DomainError {
    fn from(s: &str) -> Self {
        Self::Internal(s.to_string())
    }
}

/// 兼容尚未迁移的 `Result<_, String>` 调用点
impl From<String> for DomainError {
    fn from(s: String) -> Self {
        Self::Internal(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_status_are_stable() {
        assert_eq!(DomainError::NotFound("x".into()).code(), 40400);
        assert_eq!(DomainError::NotFound("x".into()).http_status(), 404);
        assert_eq!(DomainError::Conflict("x".into()).code(), 40900);
        assert_eq!(DomainError::Storage("x".into()).code(), 50000);
        assert_eq!(DomainError::External("x".into()).http_status(), 502);
    }

    #[test]
    fn from_string_is_internal() {
        let e: DomainError = String::from("boom").into();
        assert_eq!(e, DomainError::Internal("boom".into()));
        assert_eq!(e.to_string(), "boom");
    }
}
