//! 本地独立模式合同路由（39 端点，对齐 `server/src/modules/contract/contract.controller.ts`）。

use super::{
    authenticate_local, raw_download_response, require_permission, require_project_id,
};
use crate::auth::{request_id_from_headers, ApiError};
use crate::local::store::{content_type_for_key, now_ms, safe_join, FileRecord};
use crate::LocalState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use chrono::Utc;
use cms_domain::entities::{
    Contract, ContractChangeLog, ContractDraftMaterial, ContractExt, ContractFulfillment,
    ContractMaterialPool,
};
use cms_domain::{paginate, ApiResponse};
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

pub fn contract_routes() -> Router<LocalState> {
    Router::new()
        .route("/contracts", get(list_contracts).post(create_contract))
        .route("/contracts/options", get(contract_options))
        .route("/contracts/check-code", get(check_code))
        .route("/contracts/next-code", get(next_code))
        .route("/contracts/name-preview", get(name_preview))
        .route("/contracts/drafts", get(drafts))
        .route("/contracts/drafts/:id", delete(remove_draft))
        .route("/contracts/published", get(published))
        .route("/contracts/template", get(template))
        .route("/contracts/import", post(import_contracts))
        .route("/contracts/import/validate", post(import_contracts_validate))
        .route(
            "/contracts/:id",
            get(get_contract).put(update_contract).delete(delete_contract),
        )
        .route("/contracts/:id/export-word", get(export_word))
        .route("/contracts/:id/sign", post(sign_contract))
        .route("/contracts/:id/signed-file", get(signed_file))
        .route(
            "/contracts/:id/material-pool",
            get(pool_list).post(pool_add),
        )
        .route(
            "/contracts/:id/material-pool/:poolId",
            delete(pool_remove),
        )
        .route(
            "/contracts/:id/draft-materials",
            get(draft_list).post(draft_derive).put(draft_save),
        )
        .route(
            "/contracts/:id/draft-materials/:rowId",
            delete(draft_remove),
        )
        .route("/contracts/:id/publish", post(publish_contract))
        .route("/contracts/:id/status", put(set_status))
        .route("/contracts/:id/reject", post(reject_to_draft))
        .route("/contracts/:id/next-supplement-code", get(next_supplement_code))
        .route("/contracts/:id/archive-check", get(archive_check))
        .route("/contracts/:id/archive", post(archive_contract))
        .route("/contracts/:id/fulfillment", get(fulfillment))
        .route(
            "/contracts/:id/milestones",
            get(list_milestones).post(create_milestone),
        )
        .route(
            "/contracts/:id/milestones/:milestoneId",
            put(update_milestone).delete(remove_milestone),
        )
        .route("/contracts/:id/changes", get(contract_changes))
        .route("/contracts/:id/ext", get(get_ext).put(save_ext))
}

pub async fn list_contracts(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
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
        .list_contracts_filtered(
            Some(&pid),
            query.get("keyword").map(|s| s.as_str()),
            &query,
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

async fn contract_options(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Vec<Value>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(
        &auth,
        &[
            "contract:view",
            "daily:edit",
            "settlement:edit",
            "payment:edit",
            "invoice:edit",
            "repayment:edit",
        ],
        rid.clone(),
    )?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let list = state
        .store
        .contract_options(&pid, query.get("keyword").map(|s| s.as_str()))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(list, rid)))
}

async fn check_code(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view", "contract:edit"], rid.clone())?;
    let _pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let code = query.get("code").map(|s| s.as_str()).unwrap_or("");
    let exclude_id = query.get("excludeId").map(|s| s.as_str());
    let exists = state
        .store
        .check_contract_code(code, exclude_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "exists": exists }),
        rid,
    )))
}

async fn next_code(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    // Strictly ONLY header `x-project-id` (ignore `query.projectId`, P3-2 security audit)
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let data = state
        .store
        .next_contract_code(
            &pid,
            query.get("typeCode").map(|s| s.as_str()),
            query.get("subTypeCode").map(|s| s.as_str()),
            query.get("codeAbbr").map(|s| s.as_str()),
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

async fn name_preview(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let query_pid = query
        .get("projectId")
        .map(|s| s.as_str())
        .filter(|s| !s.trim().is_empty());
    let has_pid_ctx = headers
        .get("x-project-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
        || query_pid.is_some();
    let pid = if has_pid_ctx {
        Some(require_project_id(&state.store, &auth, &headers, query_pid, rid.clone()).await?)
    } else {
        None
    };
    let data = state
        .store
        .build_contract_name(
            query.get("typeCode").map(|s| s.as_str()),
            query.get("materialDescription").map(|s| s.as_str()),
            query.get("supplierId").map(|s| s.as_str()),
            pid.as_deref(),
            query.get("supplierName").map(|s| s.as_str()),
            query.get("projectShort").map(|s| s.as_str()),
            query.get("typeName").map(|s| s.as_str()),
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(data, rid)))
}

async fn drafts(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Vec<Contract>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let list = state
        .store
        .find_draft_contracts(
            &auth.user_id,
            &pid,
            query.get("status").map(|s| s.as_str()),
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(list, rid)))
}

async fn published(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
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
        .find_published_contracts(&pid, &query, page.page, page.page_size)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

async fn template(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let _pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let (bytes, filename) = state
        .store
        .contract_template_xlsx()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_download_response(
        bytes,
        &filename,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ))
}

async fn export_word(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let (bytes, filename) = state
        .store
        .export_contract_word(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(raw_download_response(
        bytes,
        &filename,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ))
}

async fn sign_contract(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    mut multipart: Multipart,
) -> Result<Json<ApiResponse<Contract>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;

    let mut file_bytes: Option<Vec<u8>> = None;
    let mut file_name: Option<String> = None;
    let mut content_type: Option<String> = None;
    let mut sign_date: Option<String> = None;
    let mut remark: Option<String> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("解析签章表单失败: {}", e), rid.clone()))?
    {
        let name = field.name().unwrap_or("").to_string();
        if let Some(orig_name) = field.file_name().map(|s| s.to_string()) {
            content_type = field.content_type().map(|s| s.to_string());
            let bytes = field
                .bytes()
                .await
                .map_err(|e| ApiError::bad_request(format!("读取签章文件失败: {}", e), rid.clone()))?;
            if bytes.len() > 20 * 1024 * 1024 {
                return Err(ApiError::bad_request("签章文件大小不能超过 20MB", rid));
            }
            let ext = orig_name
                .rsplit_once('.')
                .map(|(_, e)| format!(".{}", e.to_ascii_lowercase()))
                .unwrap_or_default();
            if !matches!(ext.as_str(), ".pdf" | ".jpg" | ".jpeg" | ".png" | ".docx") {
                return Err(ApiError::bad_request(
                    "签章文件仅支持 PDF/JPG/PNG/DOCX 格式",
                    rid,
                ));
            }
            file_name = Some(orig_name);
            file_bytes = Some(bytes.to_vec());
        } else if name == "signDate" {
            sign_date = field.text().await.ok().filter(|s| !s.trim().is_empty());
        } else if name == "remark" {
            remark = field.text().await.ok();
        }
    }

    let saved_path = if let (Some(bytes), Some(orig_name)) = (file_bytes, file_name.as_ref()) {
        let ext = orig_name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let safe_name = format!(
            "{}-{}{}",
            now_ms(),
            &Uuid::new_v4().simple().to_string()[..8],
            if ext.is_empty() {
                String::new()
            } else {
                format!(".{}", ext)
            }
        );
        let month = Utc::now().format("%Y-%m").to_string();
        let key = format!("p/{}/signed/{}/{}", pid, month, safe_name);
        let Some(abs) = safe_join(&state.store.files_dir, &key) else {
            return Err(ApiError::bad_request("非法存储键", rid));
        };
        if let Some(parent) = abs.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| ApiError::internal(format!("创建签章目录失败: {}", e), rid.clone()))?;
        }
        tokio::fs::write(&abs, &bytes)
            .await
            .map_err(|e| ApiError::internal(format!("保存签章文件失败: {}", e), rid.clone()))?;
        let rec = FileRecord {
            storage_key: key.clone(),
            project_id: Some(pid.clone()),
            file_name: orig_name.clone(),
            size: bytes.len() as i64,
            content_type: content_type.or_else(|| Some(content_type_for_key(&key).to_string())),
            local_path: key.clone(),
            s3_etag: None,
            sync_state: "LOCAL_ONLY".into(),
        };
        state
            .store
            .insert_file(&rec)
            .await
            .map_err(|e| ApiError::internal(format!("记录签章元数据失败: {}", e), rid.clone()))?;
        Some(key)
    } else {
        None
    };

    let Some(effective_sign_date) = sign_date else {
        return Err(ApiError::bad_request("请选择签订日期", rid));
    };
    let updated = state
        .store
        .sign_contract(
            &id,
            &pid,
            saved_path,
            file_name,
            &effective_sign_date,
            remark,
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

async fn signed_file(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let c = state
        .store
        .get_contract(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("合同不存在", rid.clone()))?;
    if c.project_id != pid {
        return Err(ApiError::not_found("合同不存在", rid));
    }
    let key = c
        .signed_file_path
        .as_deref()
        .map(|s| s.trim_start_matches("/api/files/").trim_start_matches('/'))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::not_found("该合同尚未上传签章文件", rid.clone()))?;
    let Some(abs) = safe_join(&state.store.files_dir, key) else {
        return Err(ApiError::bad_request("非法签章文件路径", rid));
    };
    let bytes = tokio::fs::read(&abs)
        .await
        .map_err(|_| ApiError::not_found("签章文件不存在或已被清理", rid.clone()))?;
    let file_name = c
        .signed_file_name
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| key.rsplit('/').next().unwrap_or("signed.pdf").to_string());
    Ok(raw_download_response(
        bytes,
        &file_name,
        content_type_for_key(key),
    ))
}

async fn pool_list(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Vec<ContractMaterialPool>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let list = state
        .store
        .pool_list(&id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(list, rid)))
}

async fn pool_add(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let mids: Vec<String> = body
        .get("materialIds")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let res = state
        .store
        .pool_add(&id, &mids, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn pool_remove(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path((id, pool_id)): Path<(String, String)>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let ok = state
        .store
        .pool_remove(&id, &pool_id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

async fn draft_list(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Vec<ContractDraftMaterial>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let list = state
        .store
        .draft_material_list(&id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(list, rid)))
}

async fn draft_derive(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let mb_ids: Vec<String> = body
        .get("materialBaseIds")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let res = state
        .store
        .draft_material_derive(&id, &mb_ids, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn draft_save(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let rows = body
        .get("rows")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let res = state
        .store
        .draft_material_save(&id, &rows, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn draft_remove(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path((id, row_id)): Path<(String, String)>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let ok = state
        .store
        .draft_material_remove(&id, &row_id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

async fn publish_contract(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let res = state
        .store
        .publish_contract(&id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn set_status(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let status = body.get("status").and_then(|v| v.as_str()).unwrap_or("");
    let res = state
        .store
        .set_contract_status(&id, status, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn reject_to_draft(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Contract>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let c = state
        .store
        .reject_contract_to_draft(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(c, rid)))
}

async fn remove_draft(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let ok = state
        .store
        .remove_draft_contract(&id, &auth.user_id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

async fn next_supplement_code(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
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
        .next_supplement_code(&id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn archive_check(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let (res, _) = state
        .store
        .archive_check(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn archive_contract(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Contract>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let c = state
        .store
        .archive_contract(&id, &pid, Some(&auth.user_id), &auth.username)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(c, rid)))
}

async fn fulfillment(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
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
        .fulfillment_summary(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn list_milestones(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Vec<ContractFulfillment>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let list = state
        .store
        .list_milestones(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(list, rid)))
}

async fn create_milestone(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<ContractFulfillment>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let created = state
        .store
        .create_milestone(&id, &body, &pid, Some(&auth.user_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

async fn update_milestone(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path((id, milestone_id)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<ContractFulfillment>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let updated = state
        .store
        .update_milestone(&id, &milestone_id, &body, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

async fn remove_milestone(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path((id, milestone_id)): Path<(String, String)>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let ok = state
        .store
        .delete_milestone(&id, &milestone_id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

pub async fn get_contract(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Contract>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let c = state
        .store
        .get_contract_detail(&id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("合同不存在", rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(c, rid)))
}

async fn contract_changes(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Vec<ContractChangeLog>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let list = state
        .store
        .contract_changes(&id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(list, rid)))
}

pub async fn create_contract(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Contract>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let created = state
        .store
        .create_contract_full(&body, Some(&pid), Some(&auth.user_id), true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(created, rid)))
}

pub async fn update_contract(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Contract>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let updated = state
        .store
        .update_contract_full(
            &id,
            &body,
            Some(&pid),
            Some((&auth.user_id, &auth.username)),
            true,
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(updated, rid)))
}

pub async fn delete_contract(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let ok = state
        .store
        .delete_contract_strict(&id, &pid)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ok, rid)))
}

async fn get_ext(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Option<ContractExt>>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let pid = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let ext = state
        .store
        .get_contract_ext(&id, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ext, rid)))
}

async fn save_ext(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<ContractExt>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let ext = state
        .store
        .save_contract_ext(&id, &body, Some(&pid))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(ext, rid)))
}

async fn extract_multipart_file(
    multipart: &mut Multipart,
    rid: Option<String>,
) -> Result<Option<(Vec<u8>, String)>, ApiError> {
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("解析导入表单失败: {}", e), rid.clone()))?
    {
        if let Some(name) = field.file_name().map(|s| s.to_string()) {
            let bytes = field
                .bytes()
                .await
                .map_err(|e| ApiError::bad_request(format!("读取导入文件失败: {}", e), rid.clone()))?;
            if bytes.len() > 50 * 1024 * 1024 {
                return Err(ApiError::bad_request("导入文件不能超过 50MB", rid));
            }
            return Ok(Some((bytes.to_vec(), name)));
        }
    }
    Ok(None)
}

async fn import_contracts(
    State(state): State<LocalState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let Some((bytes, file_name)) = extract_multipart_file(&mut multipart, rid.clone()).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({ "created": 0, "errors": ["未上传文件"] }),
            rid,
        )));
    };
    let res = state
        .store
        .import_contracts(&bytes, &file_name, &pid, Some(&auth.user_id), false)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

async fn import_contracts_validate(
    State(state): State<LocalState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let pid = require_project_id(&state.store, &auth, &headers, None, rid.clone()).await?;
    let Some((bytes, file_name)) = extract_multipart_file(&mut multipart, rid.clone()).await? else {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({ "total": 0, "created": 0, "updated": 0, "errors": [{ "row": 0, "message": "未上传文件" }], "valid": false }),
            rid,
        )));
    };
    let res = state
        .store
        .import_contracts(&bytes, &file_name, &pid, Some(&auth.user_id), true)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}
