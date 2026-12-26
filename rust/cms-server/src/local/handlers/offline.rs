//! 离线变更意图回放、冲突链裁决、编辑锁认领与服务器时间接口（11 endpoints）。

use super::{authenticate_local, require_permission, require_project_id};
use crate::auth::{request_id_from_headers, ApiError};
use crate::local::store::{fmt_ms, now_ms};
use crate::LocalState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::Json;
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;

pub async fn server_time_full(headers: HeaderMap) -> Json<ApiResponse<Value>> {
    let rid = request_id_from_headers(&headers);
    let now = now_ms();
    Json(ApiResponse::ok_with_request_id(
        json!({
            "serverNow": now,
            "serverIso": fmt_ms(now),
            "timeZone": std::env::var("TZ").unwrap_or_else(|_| "Asia/Shanghai".to_string()),
        }),
        rid,
    ))
}

pub async fn apply_intents(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["offline:view", "system:config"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let intents = if let Some(arr) = body.as_array() {
        arr.clone()
    } else if let Some(arr) = body.get("intents").and_then(|v| v.as_array()) {
        arr.clone()
    } else {
        vec![body]
    };
    let out = state
        .store
        .apply_offline_intents(&pid, &auth.user_id, Some(&auth.username), &intents)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(out, rid)))
}

pub async fn list_conflicts(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["offline:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let status = query.get("status").map(|s| s.as_str());
    let (list, total) = state
        .store
        .list_conflicts(&pid, status, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn get_conflict(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["offline:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let item = state
        .store
        .get_conflict(&pid, &id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("冲突记录不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(item), rid)))
}

pub async fn resolve_conflict(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["offline:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let decision = body
        .get("decision")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("缺少裁决 decision", rid.clone()))?;
    let item = state
        .store
        .resolve_conflict(&pid, &id, &auth.user_id, decision)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(json!(item), rid)))
}

pub async fn acquire_claim(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let res = state
        .store
        .acquire_claim(&pid, &auth.user_id, Some(&auth.username), &body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn heartbeat_claim(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    let et = body
        .get("entityType")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("entityType 不能为空", rid.clone()))?;
    let eid = body
        .get("entityId")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("entityId 不能为空", rid.clone()))?;
    if let Some(claim) = state
        .store
        .get_claim_state(et, eid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
    {
        if !auth.is_super_admin
            && !state
                .store
                .is_project_member(&claim.project_id, &auth.user_id)
                .await
                .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        {
            return Err(ApiError::forbidden("无权操作该项目的编辑锁", rid));
        }
    }
    let ttl = body.get("ttlMs").and_then(|v| v.as_i64());
    let res = state
        .store
        .heartbeat_claim(&auth.user_id, et, eid, ttl)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn release_claim(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    let et = body
        .get("entityType")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("entityType 不能为空", rid.clone()))?;
    let eid = body
        .get("entityId")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("entityId 不能为空", rid.clone()))?;
    if let Some(claim) = state
        .store
        .get_claim_state(et, eid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
    {
        if !auth.is_super_admin
            && !state
                .store
                .is_project_member(&claim.project_id, &auth.user_id)
                .await
                .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        {
            return Err(ApiError::forbidden("无权操作该项目的编辑锁", rid));
        }
    }
    let reason = body.get("reason").and_then(|v| v.as_str());
    let res = state
        .store
        .release_claim(&auth.user_id, et, eid, reason)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn get_claim_state(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let et = query
        .get("entityType")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("entityType 不能为空", rid.clone()))?;
    let eid = query
        .get("entityId")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("entityId 不能为空", rid.clone()))?;
    let claim = state
        .store
        .get_claim_state(et, eid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    if let Some(ref c) = claim {
        if c.project_id != pid {
            return Err(ApiError::forbidden("无权访问其他项目的编辑锁", rid));
        }
    }
    Ok(Json(ApiResponse::ok_with_request_id(json!(claim), rid)))
}

pub async fn list_my_claims(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        500,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let (list, total) = state
        .store
        .list_my_claims(&pid, &auth.user_id, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn purge_expired_claims(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;
    let res = state
        .store
        .purge_expired_claims()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}
