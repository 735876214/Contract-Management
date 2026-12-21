//! CMS 领域契约与纯函数原语（单一事实源）。
//!
//! 对齐 `CLAUDE.md` 铁律：
//! - 接口统一返回 `{ code, data, message, timestamp[, requestId] }`，`code === 0` 为成功；
//! - 字典驱动 + 状态常量（避免裸字符串）；
//! - 显式项目隔离上下文（`project_id`）。

pub mod entities;
pub mod errors;
pub mod ports;

pub use errors::{DomainError, DomainResult};

use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// 统一 HTTP 响应包（对齐 server/src/common/utils/api-envelope.ts 与 response.interceptor.ts）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ApiResponse<T> {
    pub code: i32,
    pub data: Option<T>,
    pub message: String,
    pub timestamp: u64,
    /// 链路 id：仅在存在时序列化（对齐 `ApiEnvelope.requestId?: string`）
    #[serde(
        rename = "requestId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub request_id: Option<String>,
}

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl<T> ApiResponse<T> {
    pub fn ok(data: T) -> Self {
        Self {
            code: 0,
            data: Some(data),
            message: "ok".to_string(),
            timestamp: now_epoch_ms(),
            request_id: None,
        }
    }

    pub fn ok_with_request_id(data: T, request_id: Option<String>) -> Self {
        Self {
            code: 0,
            data: Some(data),
            message: "ok".to_string(),
            timestamp: now_epoch_ms(),
            request_id: request_id.filter(|s| !s.is_empty()),
        }
    }

    pub fn err(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            data: None,
            message: message.into(),
            timestamp: now_epoch_ms(),
            request_id: None,
        }
    }

    pub fn err_with_request_id(code: i32, message: impl Into<String>, request_id: Option<String>) -> Self {
        Self {
            code,
            data: None,
            message: message.into(),
            timestamp: now_epoch_ms(),
            request_id: request_id.filter(|s| !s.is_empty()),
        }
    }
}

/// 请求上下文（对应 NestJS AsyncLocalStorage requestContext）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestContext {
    pub project_id: Option<String>,
    pub request_id: String,
    pub user_id: Option<String>,
}

/// 稳定错误码（ADR-003：code 属契约，message 文案不属契约）
pub mod err_codes {
    pub const OK: i32 = 0;
    pub const BAD_REQUEST: i32 = 40000;
    pub const UNAUTHORIZED: i32 = 40100;
    pub const FORBIDDEN: i32 = 40300;
    pub const PROJECT_REQUIRED: i32 = 40301;
    pub const NOT_FOUND: i32 = 40400;
    pub const CONFLICT: i32 = 40900;
    pub const INTERNAL_ERROR: i32 = 50000;
    pub const UPSTREAM_UNAVAILABLE: i32 = 50200;
}

/// 状态常量（对齐 server/src/constants/statuses.ts）
pub mod statuses {
    pub const SETTLEMENT_DRAFT: &str = "DRAFT";
    pub const SETTLEMENT_SUBMITTED: &str = "SUBMITTED";
    pub const SETTLEMENT_APPROVED: &str = "APPROVED";
    pub const SETTLEMENT_REJECTED: &str = "REJECTED";

    pub const CONTRACT_DRAFT: &str = "DRAFT";
    pub const CONTRACT_ACTIVE: &str = "ACTIVE";
    pub const CONTRACT_CLOSED: &str = "CLOSED";
    pub const CONTRACT_ARCHIVED: &str = "ARCHIVED";
}

/// 金额两位小数舍入（复用 cms-calc 精确口径）
pub fn round2(v: f64) -> f64 {
    cms_calc::calc_round2(Some(v))
}

/// 页码上限（对齐 server/src/common/utils/helpers.ts MAX_PAGE）
pub const MAX_PAGE: u32 = 10_000;

/// 分页参数与列表响应（对齐 helpers.ts paginate / buildResult）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pagination {
    pub page: u32,
    pub page_size: u32,
    pub skip: u32,
    pub take: u32,
}

pub fn paginate(raw_page: Option<&str>, raw_page_size: Option<&str>, max_page_size: u32) -> Result<Pagination, &'static str> {
    let page_num: f64 = raw_page.and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(1.0);
    let page = if page_num.is_finite() {
        (page_num.floor().max(1.0)) as u32
    } else {
        1
    };
    if page > MAX_PAGE {
        return Err("分页页码过大");
    }
    let ps_num: f64 = raw_page_size
        .and_then(|s| s.trim().parse::<f64>().ok())
        .unwrap_or(20.0);
    let ps = if ps_num.is_finite() && ps_num >= 1.0 {
        (ps_num as u32).min(max_page_size)
    } else {
        20
    };
    Ok(Pagination {
        page,
        page_size: ps,
        skip: (page - 1) * ps,
        take: ps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_response_ok_has_code_zero() {
        let r = ApiResponse::ok("hello");
        assert_eq!(r.code, 0);
        assert_eq!(r.data, Some("hello"));
        assert_eq!(r.message, "ok");
        assert!(r.timestamp > 0);
    }

    #[test]
    fn api_response_err_has_nonzero_code_and_none_data() {
        let r: ApiResponse<()> = ApiResponse::err(err_codes::PROJECT_REQUIRED, "missing projectId");
        assert_eq!(r.code, err_codes::PROJECT_REQUIRED);
        assert!(r.data.is_none());
    }

    #[test]
    fn api_response_request_id_serialized_only_when_present() {
        let with_id = ApiResponse::ok_with_request_id(1, Some("abc12345".into()));
        let v = serde_json::to_value(&with_id).unwrap();
        assert_eq!(v["requestId"], "abc12345");
        assert!(v.get("request_id").is_none());

        let without_id = ApiResponse::ok(1);
        let v2 = serde_json::to_value(&without_id).unwrap();
        assert!(v2.get("requestId").is_none());
    }

    #[test]
    fn round2_matches_cms_calc() {
        assert_eq!(round2(12.345), 12.35);
        assert_eq!(round2(1.005), 1.01);
    }

    #[test]
    fn paginate_matches_contract() {
        let p = paginate(None, None, 500).unwrap();
        assert_eq!((p.page, p.page_size, p.skip, p.take), (1, 20, 0, 20));
        let p2 = paginate(Some("3"), Some("10"), 500).unwrap();
        assert_eq!((p2.page, p2.page_size, p2.skip, p2.take), (3, 10, 20, 10));
        let p3 = paginate(Some("bad"), Some("9999"), 500).unwrap();
        assert_eq!((p3.page, p3.page_size), (1, 500));
        assert!(paginate(Some("999999"), None, 500).is_err());
    }
}
