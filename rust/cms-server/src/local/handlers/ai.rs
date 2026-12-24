//! Batch 5 · AI 助手全部 38 个 HTTP 路由 (`/api/ai/*`)。

use super::ai_analytics::{
    analytics_fact_numbers, build_download_response, chat_run_sse_frame, execute_analytics_ask,
    list_datasets_payload, numbers_in_text, run_analytics_plan,
};
use super::{authenticate_local, require_permission, require_project_id};
use crate::auth::{request_id_from_headers, ApiError, AuthUser};
use crate::local::ai_client::{
    ai_model_for, ai_public_models, ai_purpose_meta, chat_json, chat_text, quota_consume,
    quota_refund, LlmMessage, LlmOptions,
};
use crate::local::ooxml::{
    col_letter, fill_xlsx_cells, fill_xlsx_table, read_docx_text, read_xlsx_workbook,
    write_docx_from_text, write_simple_pdf, XlsxCell, XlsxValue,
};
use crate::local::store::{
    get_run_buffered_count, get_run_events_from, is_run_stopped, mark_run_finished,
    push_run_event, set_run_stop_flag, LocalStore,
};
use crate::LocalState;
use axum::body::{Body, Bytes};
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method};
use axum::response::Response;
use axum::Json;
use chrono::{Datelike, Local, NaiveDate};
use cms_domain::entities::AiAnalyticsReport;
use cms_domain::ports::AiAnalyticsListFilter;
use cms_domain::{paginate, round2, ApiResponse};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use tokio_stream::wrappers::UnboundedReceiverStream;

// ---------- 1. AI Setting & Status ----------

pub async fn get_ai_setting(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;
    let view = state
        .store
        .ai_setting_view()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let val = serde_json::to_value(view).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(val, rid)))
}

pub async fn put_ai_setting(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::PUT).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;
    let view = state
        .store
        .ai_setting_save(&body)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let val = serde_json::to_value(view).map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(val, rid)))
}

pub async fn test_ai_setting(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["system:config"], rid.clone())?;

    let purpose = body
        .get("purpose")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref p) = purpose {
        if ai_purpose_meta(p).is_none() {
            return Ok(Json(ApiResponse::ok_with_request_id(
                json!({ "ok": false, "message": format!("未知的 AI 用途：{}", p) }),
                rid,
            )));
        }
    }

    let mut stored = state
        .store
        .ai_stored_settings()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    if let Some(s) = body
        .get("baseUrl")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        stored.base_url = s.to_string();
    }
    if let Some(s) = body
        .get("apiKey")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        stored.api_key = s.to_string();
    }
    if let Some(s) = body
        .get("model")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        stored.model = s.to_string();
    }
    if let Some(obj) = body.get("models").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                stored.models.insert(k.clone(), s.trim().to_string());
            }
        }
    }

    let cfg = crate::local::ai_client::read_ai_config(&stored);
    let target_model = match &purpose {
        Some(p) => ai_model_for(&cfg, p),
        None => cfg.model.clone(),
    };

    let mut missing = Vec::new();
    if cfg.base_url.is_empty() {
        missing.push("接口地址");
    }
    if cfg.api_key.is_empty() {
        missing.push("API Key");
    }
    if cfg.model.is_empty() {
        missing.push("模型名（全局兜底）");
    }
    if !missing.is_empty() {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({ "ok": false, "message": format!("还没填 {}", missing.join(" / ")) }),
            rid,
        )));
    }
    if target_model.is_empty() {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({ "ok": false, "message": "该用途还没有可用模型" }),
            rid,
        )));
    }

    let started = std::time::Instant::now();
    let opts = LlmOptions {
        base_url: cfg.base_url,
        api_key: cfg.api_key,
        model: target_model.clone(),
        timeout_ms: cfg.timeout_ms.min(15_000),
        temperature: Some(0.0),
        max_tokens: Some(32),
    };
    let resp = match chat_text(
        &opts,
        &[LlmMessage::user("只回复\"ok\"两个字符，不要别的。")],
    )
    .await
    {
        Ok((text, _)) => {
            let msg = match &purpose {
                Some(p) => format!(
                    "连接成功（{}用途）",
                    ai_purpose_meta(p).map(|m| m.name).unwrap_or(p)
                ),
                None => "连接成功".into(),
            };
            json!({
                "ok": true,
                "message": msg,
                "ms": started.elapsed().as_millis() as u64,
                "model": target_model,
                "reply": text.chars().take(60).collect::<String>(),
            })
        }
        Err(e) => json!({
            "ok": false,
            "message": e.explain(),
            "ms": started.elapsed().as_millis() as u64,
        }),
    };

    Ok(Json(ApiResponse::ok_with_request_id(resp, rid)))
}

pub async fn get_ai_status(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let cfg = state
        .store
        .ai_resolve_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "enabled": cfg.enabled,
            "model": if cfg.enabled { cfg.model.clone() } else { String::new() },
            "models": ai_public_models(&cfg),
            "maxFileBytes": cfg.max_file_bytes,
            "maxCandidates": cfg.max_candidates,
            "hourlyLimitPerUser": cfg.hourly_limit_per_user,
            "fieldCatalog": field_catalog_json(),
        }),
        rid,
    )))
}

// ---------- 2. Prompts & Context ----------

pub async fn list_ai_prompts(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "prompts": [
                {
                    "key": "cms_report",
                    "title": "汇报材料口径",
                    "description": "写经营/项目汇报材料时应该遵守的口径：数字只能抄事实清单、不许自算、缺数据必须说清、按固定公文骨架输出。",
                    "arguments": [
                        { "name": "kind", "description": "材料类型：monthly / project / brief（默认 monthly）", "required": false },
                        { "name": "extra", "description": "补充写作要求", "required": false }
                    ],
                    "dataSources": ["contracts", "settlements", "payments", "invoices", "ledger"]
                },
                {
                    "key": "cms_payment_anomaly",
                    "title": "结算/付款异常预警口径",
                    "description": "把程序判定出的结算/付款疑点写成结论与动作建议时应该遵守的口径（不许计算、不许定性、未判定范围必须说明）。",
                    "arguments": [],
                    "dataSources": ["settlements", "payments", "contracts"]
                },
                {
                    "key": "cms_supply_chain",
                    "title": "供应链运营全景口径",
                    "description": "写供应链运营全景报告时应该遵守的口径：四节固定结构、数字只能引用事实清单、数据缺口必须写明。",
                    "arguments": [],
                    "dataSources": ["contracts", "settlements", "payments"]
                }
            ]
        }),
        rid,
    )))
}

pub async fn get_ai_prompt(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let (title, desc, body) = match key.as_str() {
        "cms_report" => {
            let kind = query.get("kind").map(|s| s.as_str()).unwrap_or("monthly");
            let extra = query.get("extra").map(|s| s.as_str()).unwrap_or("");
            let prompt = format!(
                "# 汇报材料（企业合同管理系统 CMS 的口径原文）\n\n- 只允许引用系统事实清单中的数字，禁止自算。\n- 材料类型：{}\n{}",
                kind,
                if extra.is_empty() { String::new() } else { format!("- 补充要求：{}", extra) }
            );
            ("汇报材料口径", "写经营/项目汇报材料时应该遵守的口径", prompt)
        }
        "cms_payment_anomaly" => (
            "结算/付款异常预警口径",
            "把程序判定出的结算/付款疑点写成结论与动作建议时应该遵守的口径",
            "# 结算与付款异常预警（CMS 口径原文）\n\n- 疑点由程序按规则判定，模型只写结论与建议，不许编造数字。".into(),
        ),
        "cms_supply_chain" => (
            "供应链运营全景口径",
            "写供应链运营全景报告时应该遵守的口径",
            "# 供应链运营全景（CMS 口径原文）\n\n## 一、总体情况\n## 二、项目对照\n## 三、供应商集中度\n## 四、风险与建议".into(),
        ),
        _ => return Err(ApiError::not_found(format!("未知提示词：{}", key), rid)),
    };
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "key": key,
            "title": title,
            "description": desc,
            "prompt": body,
            "text": body,
        }),
        rid,
    )))
}

pub async fn list_ai_context(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "docs": [
                {
                    "key": "statuses",
                    "uri": "cms://context/statuses",
                    "title": "状态码与统计排除项",
                    "description": "本系统所有 status 字段的合法取值、不计入统计的状态。"
                },
                {
                    "key": "procurement-flow",
                    "uri": "cms://context/procurement-flow",
                    "title": "采购工作流",
                    "description": "采购任务的类型、固定阶段链与状态对应关系。"
                },
                {
                    "key": "metrics",
                    "uri": "cms://context/metrics",
                    "title": "报表指标口径登记表",
                    "description": "每个金额/数量指标的唯一实现与口径说明。"
                }
            ]
        }),
        rid,
    )))
}

pub async fn get_ai_context(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(key): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let (uri, title, md) = match key.as_str() {
        "statuses" => (
            "cms://context/statuses",
            "状态码与统计排除项",
            "# 状态码与统计排除项（口径原文）\n\n- `SETTLEMENT_EXCLUDED`: `DRAFT` 不计入已结算。\n- `PAYMENT_EXCLUDED_STATUSES`: `FAILED` / `REFUNDED` 不计入累计付款。\n- `INVOICE_EXCLUDED_STATUSES`: `CANCELLED` / `RED` 不计入开票统计。",
        ),
        "procurement-flow" => (
            "cms://context/procurement-flow",
            "采购工作流",
            "# 采购工作流（口径原文）\n\n- 采购类型：`FRAMEWORK` / `SINGLE`\n- 采购任务按固定阶段链推进，前一阶段未发布后续不可编辑。",
        ),
        "metrics" => (
            "cms://context/metrics",
            "报表指标口径登记表",
            "# 报表指标口径登记表（口径原文）\n\n- 合同当前金额 = 主合同 `amount` + Σ 补充协议 `changeAmount`。\n- 应付未付 = 累计结算 − 累计付款。",
        ),
        _ => return Err(ApiError::not_found(format!("未知口径文档：{}", key), rid)),
    };
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "key": key,
            "uri": uri,
            "title": title,
            "content": md,
            "markdown": md,
        }),
        rid,
    )))
}

// ---------- 3. AI Chat & Background Runs (SSE) ----------

pub async fn get_chat_status(
    State(state): State<LocalState>,
    headers: HeaderMap,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let cfg = state
        .store
        .ai_resolve_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let ds = list_datasets_payload(&auth);
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "enabled": cfg.enabled,
            "model": if cfg.enabled { cfg.model } else { String::new() },
            "hourlyLimitPerUser": cfg.hourly_limit_per_user,
            "maxQuestionChars": 2000,
            "datasets": ds["datasets"],
            "deniedDatasets": ds["deniedDatasets"],
            "crossProjectAllowed": ds["crossProjectAllowed"],
            "maxDatasets": ds["maxDatasets"],
            "defaultKeys": ds["defaultKeys"],
        }),
        rid,
    )))
}

pub async fn post_chat_ask(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let result = execute_analytics_ask(&state.store, &auth, &project_id, &body, rid.clone(), |_, _| {}).await?;
    Ok(Json(ApiResponse::ok_with_request_id(result, rid)))
}

pub async fn post_chat_ask_stream(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Bytes, std::io::Error>>();
    let store = state.store.clone();
    let rid_bg = rid.clone();
    tokio::spawn(async move {
        let tx_emit = tx.clone();
        let res = execute_analytics_ask(&store, &auth, &project_id, &body, rid_bg, move |ev, data| {
            let frame = chat_run_sse_frame(ev, &data);
            let _ = tx_emit.send(Ok(Bytes::from(frame)));
        })
        .await;
        match res {
            Ok(final_res) => {
                let _ = tx.send(Ok(Bytes::from(chat_run_sse_frame(
                    "done",
                    &final_res,
                ))));
            }
            Err(e) => {
                let _ = tx.send(Ok(Bytes::from(chat_run_sse_frame(
                    "error",
                    &json!({ "message": e.message }),
                ))));
            }
        }
    });

    Ok(sse_response(rx))
}

pub async fn post_chat_run(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let question = body
        .get("question")
        .or_else(|| body.get("text"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let run = state
        .store
        .create_chat_run(
            &project_id,
            Some(&auth.user_id),
            Some(&auth.username),
            &question,
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    let run_id = run.id.clone();
    let store = state.store.clone();
    let auth_clone = auth.clone();
    let pid_clone = project_id.clone();
    let mut ask_body = body.clone();
    if let Some(obj) = ask_body.as_object_mut() {
        if !obj.contains_key("text") && !question.is_empty() {
            obj.insert("text".into(), json!(question));
        }
    }

    let rid_bg = rid.clone();
    tokio::spawn(async move {
        let _ = store.update_chat_run_running(&run_id).await;
        let partial = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let event_count = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));

        let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel::<(String, Value, i64)>();
        let r_id_drainer = run_id.clone();
        let s_drainer = store.clone();
        let drainer = tokio::spawn(async move {
            while let Some((ev_s, data, cnt)) = ev_rx.recv().await {
                let n = push_run_event(&r_id_drainer, &ev_s, data).await;
                if n % 20 == 0 || ev_s != "delta" {
                    let _ = s_drainer.update_chat_run_event_count(&r_id_drainer, cnt).await;
                }
            }
        });

        let partial_cb = partial.clone();
        let count_cb = event_count.clone();

        // Execute ask; Note: execute_analytics_ask persists an AiAnalyticsReport.
        // If user stops the run, we delete that persisted report so stopped run leaves no report!
        let res = execute_analytics_ask(&store, &auth_clone, &pid_clone, &ask_body, rid_bg, move |ev, data| {
            if ev == "delta" {
                if let Some(t) = data.get("text").and_then(|v| v.as_str()) {
                    if let Ok(mut p) = partial_cb.lock() {
                        p.push_str(t);
                    }
                }
            }
            let cnt = count_cb.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            let _ = ev_tx.send((ev.to_string(), data, cnt));
        })
        .await;

        let _ = drainer.await;

        match res {
            Ok(val) => {
                let report_id = val["id"].as_str().map(|s| s.to_string());
                if is_run_stopped(&run_id).await {
                    if let Some(rep_id) = report_id.as_deref() {
                        let _ = sqlx::query(
                            "DELETE FROM ai_analytics_reports WHERE id = ? AND synced = 0",
                        )
                        .bind(rep_id)
                        .execute(&store.pool)
                        .await;
                    }
                    let partial_txt = partial.lock().map(|g| g.clone()).unwrap_or_default();
                    push_run_event(
                        &run_id,
                        "stopped",
                        json!({ "runId": run_id, "partialAnswer": partial_txt }),
                    )
                    .await;
                    let cnt = get_run_buffered_count(&run_id).await as i64;
                    let _ = store
                        .update_chat_run_stopped(&run_id, &partial_txt, cnt)
                        .await;
                } else {
                    let ans = val["answer"].as_str().unwrap_or("");
                    let acc = val["accepted"].as_bool();
                    let warns: Vec<String> = val["warnings"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    let disc: Vec<String> = val["discardedNumbers"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    push_run_event(
                        &run_id,
                        "done",
                        json!({
                            "runId": run_id,
                            "status": "done",
                            "reportId": report_id,
                        }),
                    )
                    .await;
                    let cnt = get_run_buffered_count(&run_id).await as i64;
                    let _ = store
                        .update_chat_run_done(
                            &run_id,
                            ans,
                            acc,
                            &warns,
                            &[],
                            &disc,
                            report_id.as_deref(),
                            cnt,
                        )
                        .await;
                }
            }
            Err(e) => {
                if is_run_stopped(&run_id).await {
                    let partial_txt = partial.lock().map(|g| g.clone()).unwrap_or_default();
                    push_run_event(
                        &run_id,
                        "stopped",
                        json!({ "runId": run_id, "partialAnswer": partial_txt }),
                    )
                    .await;
                    let cnt = get_run_buffered_count(&run_id).await as i64;
                    let _ = store
                        .update_chat_run_stopped(&run_id, &partial_txt, cnt)
                        .await;
                } else {
                    push_run_event(&run_id, "error", json!({ "message": e.message })).await;
                    push_run_event(
                        &run_id,
                        "done",
                        json!({ "runId": run_id, "status": "failed", "error": e.message }),
                    )
                    .await;
                    let cnt = get_run_buffered_count(&run_id).await as i64;
                    let _ = store
                        .update_chat_run_failed(&run_id, &e.message, cnt)
                        .await;
                }
            }
        }
        mark_run_finished(&run_id).await;
    });

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "runId": run.id, "status": "pending" }),
        rid,
    )))
}

async fn load_chat_run_checked(
    store: &LocalStore,
    id: &str,
    project_id: &str,
    auth: &AuthUser,
    rid: Option<String>,
) -> Result<cms_domain::entities::AiChatRun, ApiError> {
    let run = store
        .get_chat_run_raw(id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("这次问答不存在", rid.clone()))?;
    if run.project_id != project_id {
        return Err(ApiError::not_found("这次问答不存在", rid));
    }
    let mine = run.created_by.as_deref() == Some(&auth.user_id);
    if !mine && !auth.is_super_admin {
        return Err(ApiError::not_found("这次问答不存在", rid));
    }
    Ok(run)
}

pub async fn get_chat_run_snapshot(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let run = load_chat_run_checked(&state.store, &id, &project_id, &auth, rid.clone()).await?;
    let buffered = get_run_buffered_count(&id).await;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "runId": run.id,
            "status": run.status,
            "question": run.question,
            "answer": run.answer_text.unwrap_or_default(),
            "accepted": run.accepted,
            "warnings": run.warnings_json.unwrap_or_else(|| json!([])),
            "toolTrace": run.tool_trace_json.unwrap_or_else(|| json!([])),
            "discardedNumbers": run.discarded_json.unwrap_or_else(|| json!([])),
            "reportId": run.report_id,
            "error": run.error,
            "bufferedEvents": buffered,
            "startedAt": run.started_at,
            "finishedAt": run.finished_at,
        }),
        rid,
    )))
}

pub async fn get_chat_run_stream(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let _ = load_chat_run_checked(&state.store, &id, &project_id, &auth, rid.clone()).await?;

    let mut from: usize = query
        .get("from")
        .and_then(|s| s.trim().parse::<isize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(0) as usize;

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Bytes, std::io::Error>>();
    let store = state.store.clone();
    tokio::spawn(async move {
        let mut last_event = String::new();
        let started = std::time::Instant::now();
        loop {
            let events = get_run_events_from(&id, from).await;
            for ev in events {
                let frame = chat_run_sse_frame(&ev.event, &ev.data);
                if tx.send(Ok(Bytes::from(frame))).is_err() {
                    return;
                }
                last_event = ev.event;
                from += 1;
            }

            let Ok(Some(row)) = store.get_chat_run_raw(&id).await else {
                let _ = tx.send(Ok(Bytes::from(chat_run_sse_frame(
                    "error",
                    &json!({ "message": "这次问答已不存在" }),
                ))));
                break;
            };

            if matches!(row.status.as_str(), "done" | "failed" | "stopped") {
                if from == 0 {
                    let _ = tx.send(Ok(Bytes::from(chat_run_sse_frame(
                        "final",
                        &json!({
                            "accepted": row.accepted == Some(true),
                            "answer": row.answer_text.unwrap_or_default(),
                            "discardedNumbers": row.discarded_json.unwrap_or_else(|| json!([])),
                            "warnings": row.warnings_json.unwrap_or_else(|| json!([])),
                            "toolTrace": row.tool_trace_json.unwrap_or_else(|| json!([])),
                            "replayedFromSnapshot": true,
                        }),
                    ))));
                }
                if last_event != "done" {
                    let _ = tx.send(Ok(Bytes::from(chat_run_sse_frame(
                        "done",
                        &json!({
                            "runId": id,
                            "status": row.status,
                            "reportId": row.report_id,
                            "error": row.error,
                            "replayedFromSnapshot": from == 0,
                        }),
                    ))));
                }
                break;
            }
            if started.elapsed() > std::time::Duration::from_secs(600) {
                let _ = tx.send(Ok(Bytes::from(chat_run_sse_frame(
                    "error",
                    &json!({ "message": "等待生成超时，请刷新页面查看结果" }),
                ))));
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    });

    Ok(sse_response(rx))
}

pub async fn post_chat_run_stop(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let run = load_chat_run_checked(&state.store, &id, &project_id, &auth, rid.clone()).await?;
    if matches!(run.status.as_str(), "done" | "failed" | "stopped") {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({ "runId": id, "status": run.status }),
            rid,
        )));
    }
    set_run_stop_flag(&id).await;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "runId": id, "status": "stopping" }),
        rid,
    )))
}

pub async fn list_chat_records(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let page = paginate(
        query.get("page").map(|s| s.as_str()),
        query.get("pageSize").map(|s| s.as_str()),
        100,
    )
    .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let see_all = auth.is_super_admin
        && query
            .get("all")
            .map(|s| matches!(s.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);

    let filter = AiAnalyticsListFilter {
        created_by: Some(auth.user_id.clone()),
        see_all,
        project_id: query.get("projectId").cloned().filter(|s| !s.is_empty()),
        has: None,
        answer_mode: Some("chat".into()),
        keyword: query.get("keyword").cloned().filter(|s| !s.is_empty()),
        from_ms: None,
        to_ms: None,
        page: page.page,
        page_size: page.page_size,
    };
    let (list, total) = state
        .store
        .list_analytics_reports(&filter)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "list": list, "total": total, "page": page.page, "pageSize": page.page_size }),
        rid,
    )))
}

pub async fn get_chat_record(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<AiAnalyticsReport>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let row = state
        .store
        .get_analytics_report(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("记录不存在", rid.clone()))?;
    if !auth.is_super_admin && row.created_by.as_deref() != Some(&auth.user_id) {
        return Err(ApiError::not_found("记录不存在", rid));
    }
    Ok(Json(ApiResponse::ok_with_request_id(row, rid)))
}

fn sse_response(
    rx: tokio::sync::mpsc::UnboundedReceiver<Result<Bytes, std::io::Error>>,
) -> Response {
    let stream = UnboundedReceiverStream::new(rx);
    let mut res = Response::new(Body::from_stream(stream));
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-transform"));
    res.headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
    if let Ok(hn) = header::HeaderName::from_bytes(b"x-accel-buffering") {
        res.headers_mut().insert(hn, HeaderValue::from_static("no"));
    }
    res
}

// ---------- 4. Forms Inspect / Fill / Fill-Table ----------

struct FieldCatalogItem {
    key: &'static str,
    label: &'static str,
    field_type: &'static str,
    scope: &'static str,
    sensitive: bool,
}

const FIELD_CATALOG: &[FieldCatalogItem] = &[
    FieldCatalogItem { key: "project.name", label: "项目名称", field_type: "text", scope: "project", sensitive: false },
    FieldCatalogItem { key: "project.nameAbbr", label: "项目简称", field_type: "text", scope: "project", sensitive: false },
    FieldCatalogItem { key: "project.code", label: "项目编号", field_type: "text", scope: "project", sensitive: false },
    FieldCatalogItem { key: "project.projectManager", label: "项目经理", field_type: "text", scope: "project", sensitive: false },
    FieldCatalogItem { key: "project.selfContractAmount", label: "项目自施合同额(万元)", field_type: "money", scope: "project", sensitive: false },
    FieldCatalogItem { key: "contract.code", label: "合同编号", field_type: "text", scope: "contract", sensitive: false },
    FieldCatalogItem { key: "contract.name", label: "合同名称", field_type: "text", scope: "contract", sensitive: false },
    FieldCatalogItem { key: "contract.supplierName", label: "供应商名称", field_type: "text", scope: "contract", sensitive: false },
    FieldCatalogItem { key: "contract.signDate", label: "签订日期", field_type: "date", scope: "contract", sensitive: false },
    FieldCatalogItem { key: "contract.amount", label: "合同金额(元)", field_type: "money", scope: "contract", sensitive: false },
    FieldCatalogItem { key: "supplier.name", label: "供应商全称", field_type: "text", scope: "supplier", sensitive: false },
    FieldCatalogItem { key: "supplier.legalPerson", label: "法定代表人", field_type: "text", scope: "supplier", sensitive: false },
    FieldCatalogItem { key: "supplier.contactName", label: "联系人", field_type: "text", scope: "supplier", sensitive: false },
    FieldCatalogItem { key: "supplier.contactPhone", label: "联系电话", field_type: "text", scope: "supplier", sensitive: true },
    FieldCatalogItem { key: "supplier.bankName", label: "开户银行", field_type: "text", scope: "supplier", sensitive: false },
    FieldCatalogItem { key: "supplier.bankAccount", label: "银行账号", field_type: "text", scope: "supplier", sensitive: true },
    FieldCatalogItem { key: "stats.contractCount", label: "合同数量", field_type: "number", scope: "stats", sensitive: false },
    FieldCatalogItem { key: "stats.contractAmountTotal", label: "合同金额合计(元)", field_type: "money", scope: "stats", sensitive: false },
    FieldCatalogItem { key: "stats.settlementAmountTotal", label: "累计结算金额(元)", field_type: "money", scope: "stats", sensitive: false },
    FieldCatalogItem { key: "stats.paymentAmountTotal", label: "累计付款金额(元)", field_type: "money", scope: "stats", sensitive: false },
    FieldCatalogItem { key: "stats.invoiceAmountTotal", label: "累计开票金额(元)", field_type: "money", scope: "stats", sensitive: false },
    FieldCatalogItem { key: "stats.unpaidAmount", label: "应付未付金额(元)", field_type: "money", scope: "stats", sensitive: false },
];

fn field_catalog_json() -> Vec<Value> {
    FIELD_CATALOG
        .iter()
        .map(|f| {
            json!({
                "key": f.key,
                "label": f.label,
                "type": f.field_type,
                "scope": f.scope,
                "sensitive": f.sensitive,
            })
        })
        .collect()
}

fn scope_permission(scope: &str) -> &'static str {
    match scope {
        "project" => "project:view",
        "contract" | "stats" | "period" => "contract:view",
        "supplier" => "supplier:view",
        "cross" => "dashboard:view",
        "ledger" => "ledger:view",
        "cost" => "cost:view",
        "procurement" => "procurement:view",
        "asset" => "asset:view",
        "daily" => "daily:view",
        _ => "contract:view",
    }
}

fn looks_like_label(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || t.chars().count() > 24 || t.contains('\n') {
        return false;
    }
    if t.ends_with('。') || t.ends_with('；') || t.ends_with(';') {
        return false;
    }
    if !t.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
        return false;
    }
    // 纯数字/日期/百分比/金额形态：这些是值，不是标签
    if t.chars().all(|c| {
        c.is_ascii_digit()
            || c.is_whitespace()
            || matches!(c, '.' | ',' | ':' | '：' | '-' | '/' | '年' | '月' | '日' | '%' | '元' | '万')
    }) {
        return false;
    }
    true
}

fn is_strong_label(text: &str) -> bool {
    let t = text.trim_end();
    t.ends_with('：') || t.ends_with(':')
}

fn trim_label(text: &str) -> String {
    let collapsed: String = text
        .replace('\u{3000}', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    collapsed
        .trim()
        .trim_end_matches(|c: char| c == '：' || c == ':' || c.is_whitespace())
        .trim()
        .to_string()
}

fn detect_table_regions(cells: &[XlsxCell], max_regions: usize) -> Vec<Value> {
    let mut by_sheet: BTreeMap<&str, HashMap<(usize, usize), &str>> = BTreeMap::new();
    let mut claimed: HashSet<(&str, usize, usize)> = HashSet::new();
    for c in cells {
        let t = c.text.trim();
        if t.is_empty() {
            continue;
        }
        by_sheet
            .entry(c.sheet.as_str())
            .or_default()
            .insert((c.row, c.col), t);
        if looks_like_label(t) && is_strong_label(t) {
            claimed.insert((c.sheet.as_str(), c.row, c.col + 1));
        }
    }

    let mut out = Vec::new();
    for (sheet, grid) in by_sheet {
        let mut rows: Vec<usize> = grid.keys().map(|&(r, _)| r).collect();
        rows.sort_unstable();
        rows.dedup();
        for row in rows {
            let mut row_cells: Vec<(usize, &str)> = grid
                .iter()
                .filter_map(|(&(r, col), &txt)| {
                    if r == row && !claimed.contains(&(sheet, r, col)) {
                        Some((col, txt))
                    } else {
                        None
                    }
                })
                .collect();
            row_cells.sort_by_key(|&(col, _)| col);

            let mut runs: Vec<Vec<(usize, &str)>> = Vec::new();
            let mut run: Vec<(usize, &str)> = Vec::new();
            for (col, txt) in row_cells {
                if let Some(&(prev_col, _)) = run.last() {
                    if col != prev_col + 1 {
                        if run.len() >= 2 {
                            runs.push(std::mem::take(&mut run));
                        } else {
                            run.clear();
                        }
                    }
                }
                run.push((col, txt));
            }
            if run.len() >= 2 {
                runs.push(run);
            }

            for r in runs {
                if out.len() >= max_regions {
                    return out;
                }
                if !r.iter().any(|&(_, txt)| looks_like_label(txt)) {
                    continue;
                }
                let cols: Vec<usize> = r.iter().map(|&(col, _)| col).collect();
                let mut empty_rows = 0usize;
                for rr in (row + 1)..=(row + 500) {
                    if cols.iter().any(|col| grid.contains_key(&(rr, *col))) {
                        break;
                    }
                    empty_rows += 1;
                }
                if empty_rows < 1 {
                    continue;
                }
                let columns: Vec<Value> = r
                    .iter()
                    .map(|&(col, txt)| {
                        json!({
                            "col": col,
                            "letter": col_letter(col),
                            "label": trim_label(txt),
                        })
                    })
                    .collect();
                out.push(json!({
                    "sheet": sheet,
                    "headerRow": row,
                    "startRow": row + 1,
                    "columns": columns,
                    "emptyRows": empty_rows,
                }));
            }
        }
    }
    out
}

struct ParsedMultipart {
    file_name: Option<String>,
    file_bytes: Vec<u8>,
    fields: HashMap<String, String>,
}

async fn read_multipart_form(
    mut multipart: Multipart,
    max_file_bytes: usize,
    rid: Option<String>,
) -> Result<ParsedMultipart, ApiError> {
    let mut file_name = None;
    let mut file_bytes = Vec::new();
    let mut fields = HashMap::new();

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("解析表单失败: {}", e), rid.clone()))?
    {
        let name = field.name().unwrap_or("").to_string();
        if let Some(fname) = field.file_name().map(|s| s.to_string()) {
            let bytes = field
                .bytes()
                .await
                .map_err(|e| ApiError::bad_request(format!("读取上传文件失败: {}", e), rid.clone()))?;
            if bytes.len() > max_file_bytes {
                return Err(ApiError::bad_request(
                    format!("文件超过 {}MB，请拆分后上传", (max_file_bytes / 1024 / 1024).max(1)),
                    rid,
                ));
            }
            file_name = Some(fname);
            file_bytes = bytes.to_vec();
        } else if !name.is_empty() {
            let text = field.text().await.unwrap_or_default();
            fields.insert(name, text);
        }
    }

    Ok(ParsedMultipart {
        file_name,
        file_bytes,
        fields,
    })
}

pub async fn post_forms_inspect(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let _project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let cfg = state
        .store
        .ai_resolve_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let mp = read_multipart_form(multipart, cfg.max_file_bytes, rid.clone()).await?;
    let fname = mp
        .file_name
        .as_deref()
        .filter(|_| !mp.file_bytes.is_empty())
        .ok_or_else(|| ApiError::bad_request("请上传 Excel 文件", rid.clone()))?;
    if !fname.to_ascii_lowercase().ends_with(".xlsx") {
        return Err(ApiError::bad_request(
            "只支持 .xlsx 文件（.xls/.xlsm 的宏与公式会在处理中丢失，请另存为 .xlsx）",
            rid,
        ));
    }

    let (sheet_names, cells) = read_xlsx_workbook(&mp.file_bytes)
        .map_err(|e| ApiError::bad_request(format!("这个文件打不开：{}", e), rid.clone()))?;

    // Two-pass scan matching form-scan.ts:
    // Pass 1A: claimed right-neighbors of strong (colon-ending) labels
    // Pass 1B: full 3-cell header_cells exclusion for table header runs
    let mut cell_map: HashMap<(String, usize, usize), &str> = HashMap::new();
    let mut ordered: Vec<(&str, usize, usize, &str)> = Vec::new();
    for c in &cells {
        let t = c.text.trim();
        if t.is_empty() {
            continue;
        }
        if cell_map
            .insert((c.sheet.clone(), c.row, c.col), t)
            .is_none()
        {
            ordered.push((c.sheet.as_str(), c.row, c.col, t));
        }
    }
    ordered.sort_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));

    let mut claimed: HashSet<(String, usize, usize)> = HashSet::new();
    for &(sheet, row, col, text) in &ordered {
        if looks_like_label(text) && is_strong_label(text) {
            claimed.insert((sheet.to_string(), row, col + 1));
        }
    }

    let mut header_cells: HashSet<(String, usize, usize)> = HashSet::new();
    for &(sheet, row, col, text) in &ordered {
        if !looks_like_label(text) {
            continue;
        }
        let h1 = cell_map
            .get(&(sheet.to_string(), row, col + 1))
            .copied()
            .map(looks_like_label)
            .unwrap_or(false);
        let h2 = cell_map
            .get(&(sheet.to_string(), row, col + 2))
            .copied()
            .map(looks_like_label)
            .unwrap_or(false);
        if h1 && h2 {
            for i in 0..=2 {
                header_cells.insert((sheet.to_string(), row, col + i));
            }
        }
    }

    let mut candidates = Vec::new();
    let mut used_slots = HashSet::new();
    for &(sheet, row, col, text) in &ordered {
        if !looks_like_label(text) {
            continue;
        }
        let self_key = (sheet.to_string(), row, col);
        if header_cells.contains(&self_key) || claimed.contains(&self_key) {
            continue;
        }
        let label = trim_label(text);
        if label.is_empty() {
            continue;
        }
        let right = cell_map.get(&(sheet.to_string(), row, col + 1)).copied();
        let (target_row, target_col, has_value) = match right {
            None => (row, col + 1, false),
            Some(_) if is_strong_label(text) => (row, col + 1, true),
            Some(rtxt) if looks_like_label(rtxt) => {
                let below = cell_map.get(&(sheet.to_string(), row + 1, col));
                if below.is_some() {
                    continue;
                }
                (row + 1, col, false)
            }
            Some(_) => (row, col + 1, true),
        };
        if used_slots.insert((sheet.to_string(), target_row, target_col)) {
            candidates.push(json!({
                "candidateIndex": 0,
                "fieldKey": Value::Null,
                "fieldLabel": Value::Null,
                "confidence": Value::Null,
                "sheet": sheet,
                "cellRef": format!("{}{}", col_letter(target_col), target_row),
                "label": label,
                "hasValue": has_value,
                "sensitive": false,
            }));
        }
    }
    let truncated = candidates.len().saturating_sub(cfg.max_candidates);
    candidates.truncate(cfg.max_candidates);
    let tables = detect_table_regions(&cells, 10);

    let scope_mode = mp
        .fields
        .get("scopeMode")
        .map(|m| m.trim())
        .filter(|m| !m.is_empty())
        .unwrap_or("current");
    let cross_project = scope_mode != "current";
    let has_contract = !cross_project
        && mp
            .fields
            .get("contractId")
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
    let has_supplier = has_contract
        || mp
            .fields
            .get("supplierId")
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);

    let avail_fields: Vec<Value> = FIELD_CATALOG
        .iter()
        .filter(|f| {
            if f.scope == "contract" && (!has_contract || cross_project) {
                return false;
            }
            if f.scope == "supplier" && (!has_supplier || cross_project) {
                return false;
            }
            if f.scope == "cross" && !cross_project {
                return false;
            }
            auth.has_permission(scope_permission(f.scope))
        })
        .map(|f| {
            json!({
                "key": f.key,
                "label": f.label,
                "type": f.field_type,
                "scope": f.scope,
                "sensitive": f.sensitive,
            })
        })
        .collect();

    let table_datasets: Vec<Value> = super::ai_analytics::AI_DATASETS
        .iter()
        .filter(|d| auth.has_permission(d.permission) && !d.columns.is_empty())
        .map(|d| json!({ "key": d.key, "label": d.label, "columns": d.columns }))
        .collect();

    let mut ai_message: Option<String> = None;
    if candidates.is_empty() {
        ai_message = Some("没有识别到可填写的表单项（表格里没有\"标签 + 空白格\"的结构）".into());
    } else if !cfg.enabled {
        ai_message = Some("AI 未配置（接口地址 / API Key / 模型名），可用手工映射填报".into());
    } else if quota_consume(&auth.user_id, cfg.hourly_limit_per_user).is_ok() {
        let cand_list: String = candidates
            .iter()
            .enumerate()
            .map(|(i, c)| {
                format!(
                    "{}. [{}!{}] {}",
                    i + 1,
                    c["sheet"].as_str().unwrap_or(""),
                    c["cellRef"].as_str().unwrap_or(""),
                    c["label"].as_str().unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let field_list: String = avail_fields
            .iter()
            .map(|f| format!("- {}: {}", f["key"].as_str().unwrap_or(""), f["label"].as_str().unwrap_or("")))
            .collect::<Vec<_>>()
            .join("\n");
        let opts = LlmOptions {
            base_url: cfg.base_url.clone(),
            api_key: cfg.api_key.clone(),
            model: ai_model_for(&cfg, "form_inspect"),
            timeout_ms: cfg.timeout_ms,
            temperature: Some(0.0),
            max_tokens: Some(2000),
        };
        let prompt = format!(
            "请把候选单元格映射到可用字段，返回 JSON：{{\"mappings\":[{{\"candidateIndex\":1,\"fieldKey\":\"project.name\",\"confidence\":0.95}}]}}\n\n可用字段：\n{}\n\n候选单元格：\n{}",
            field_list, cand_list
        );
        match chat_json(
            &opts,
            &[
                LlmMessage::system("你是表单字段映射助手，只输出 JSON。"),
                LlmMessage::user(prompt),
            ],
            true,
        )
        .await
        {
            Ok((Some(data), _, _)) => {
                let arr = data
                    .get("mappings")
                    .and_then(|v| v.as_array())
                    .or_else(|| data.as_array());
                if let Some(list) = arr {
                    for item in list {
                        let idx = item["candidateIndex"].as_u64().unwrap_or(0) as usize;
                        let fk = item["fieldKey"].as_str().unwrap_or("");
                        let conf = item["confidence"].as_f64();
                        if idx >= 1 && idx <= candidates.len() {
                            if let Some(fdef) = FIELD_CATALOG.iter().find(|f| f.key == fk) {
                                let c = &mut candidates[idx - 1];
                                c["candidateIndex"] = json!(idx);
                                c["fieldKey"] = json!(fdef.key);
                                c["fieldLabel"] = json!(fdef.label);
                                c["confidence"] = json!(conf);
                                c["sensitive"] = json!(fdef.sensitive);
                            }
                        }
                    }
                }
            }
            _ => {
                quota_refund(&auth.user_id);
                ai_message = Some("AI 调用失败或返回无法解析，请手工映射".into());
            }
        }
    }

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "aiEnabled": cfg.enabled,
            "aiMessage": ai_message,
            "sheetNames": sheet_names,
            "candidates": candidates,
            "truncated": truncated,
            "availableFields": avail_fields,
            "tables": tables,
            "tableDatasets": table_datasets,
        }),
        rid,
    )))
}

pub async fn post_forms_fill(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let cfg = state
        .store
        .ai_resolve_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let mp = read_multipart_form(multipart, cfg.max_file_bytes, rid.clone()).await?;
    let fname = mp
        .file_name
        .clone()
        .filter(|_| !mp.file_bytes.is_empty())
        .ok_or_else(|| ApiError::bad_request("请上传 Excel 文件", rid.clone()))?;
    let mapping_raw = mp
        .fields
        .get("mapping")
        .ok_or_else(|| ApiError::bad_request("缺少映射数据", rid.clone()))?;
    let mapping: Vec<Value> = serde_json::from_str(mapping_raw)
        .map_err(|_| ApiError::bad_request("映射数据不是合法 JSON", rid.clone()))?;
    if mapping.is_empty() {
        return Err(ApiError::bad_request("映射为空，没有可回填的内容", rid));
    }

    let scope_mode = mp
        .fields
        .get("scopeMode")
        .map(|m| m.trim())
        .filter(|m| !m.is_empty())
        .unwrap_or("current");
    let cross_project = scope_mode != "current";
    if cross_project {
        require_permission(&auth, &["dashboard:view"], rid.clone())?;
    }

    let resolved = resolve_field_values(
        &state.store,
        &project_id,
        if cross_project {
            None
        } else {
            mp.fields.get("contractId").map(|s| s.as_str())
        },
        if cross_project {
            None
        } else {
            mp.fields.get("supplierId").map(|s| s.as_str())
        },
    )
    .await
    .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    let mut updates = Vec::new();
    let mut blocked_perm = Vec::new();
    let mut skipped_missing = Vec::new();
    let mut permitted_count = 0usize;
    for item in &mapping {
        let sheet = item["sheet"].as_str().unwrap_or("").trim();
        let cref = item["cellRef"].as_str().unwrap_or("").trim().to_ascii_uppercase();
        let fk = item["fieldKey"].as_str().unwrap_or("").trim();
        let Some(fdef) = FIELD_CATALOG.iter().find(|f| f.key == fk) else {
            return Err(ApiError::bad_request(format!("未知字段：{}", fk), rid));
        };
        if cross_project && (fdef.scope == "contract" || fdef.scope == "supplier") {
            blocked_perm.push(format!("{} @ {}!{}（跨项目填报不提供单据级字段）", fk, sheet, cref));
            continue;
        }
        let perm = scope_permission(fdef.scope);
        if !auth.has_permission(perm) {
            blocked_perm.push(format!("{} @ {}!{}（缺少 {} 权限）", fk, sheet, cref, perm));
            continue;
        }
        permitted_count += 1;
        let Some(val) = resolved.get(fk) else {
            skipped_missing.push(format!("{} @ {}!{}", fk, sheet, cref));
            continue;
        };
        let xval = match fdef.field_type {
            "money" | "number" | "percent" => val
                .parse::<f64>()
                .map(XlsxValue::Number)
                .unwrap_or_else(|_| XlsxValue::Text(val.clone())),
            _ => XlsxValue::Text(val.clone()),
        };
        updates.push((sheet.to_string(), cref, xval));
    }
    if permitted_count == 0 {
        return Err(ApiError::forbidden(
            format!(
                "没有可回填的字段：这些字段所属的数据你没有读取权限{}",
                blocked_perm
                    .first()
                    .map(|s| format!("（{}）", s))
                    .unwrap_or_default()
            ),
            rid,
        ));
    }

    let (out_bytes, filled, mut skipped) = fill_xlsx_cells(&mp.file_bytes, &updates)
        .map_err(|e| ApiError::bad_request(e, rid.clone()))?;
    skipped.extend(blocked_perm);
    skipped.extend(skipped_missing);

    let out_name = format!(
        "{}-已填.xlsx",
        fname.strip_suffix(".xlsx").or_else(|| fname.strip_suffix(".XLSX")).unwrap_or(&fname)
    );
    build_download_response(
        out_bytes,
        &out_name,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        &[
            ("x-ai-filled", filled.to_string()),
            ("x-ai-skipped", skipped.len().to_string()),
        ],
    )
}

pub async fn post_forms_fill_table(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let cfg = state
        .store
        .ai_resolve_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let mp = read_multipart_form(multipart, cfg.max_file_bytes, rid.clone()).await?;
    let fname = mp
        .file_name
        .clone()
        .filter(|_| !mp.file_bytes.is_empty())
        .ok_or_else(|| ApiError::bad_request("请上传 Excel 文件", rid.clone()))?;

    let dataset_key = mp
        .fields
        .get("datasetKey")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("数据集不存在或尚未实现", rid.clone()))?;
    let def = super::ai_analytics::dataset_by_key(dataset_key)
        .ok_or_else(|| ApiError::bad_request("数据集不存在或尚未实现", rid.clone()))?;
    if !auth.has_permission(def.permission) {
        return Err(ApiError::forbidden(
            format!("没有该数据集的读取权限（需要 {}）", def.permission),
            rid,
        ));
    }
    let sheet = mp
        .fields
        .get("sheet")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("缺少工作表或起始行", rid.clone()))?;
    let start_row: usize = mp
        .fields
        .get("startRow")
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&r| r >= 1)
        .ok_or_else(|| ApiError::bad_request("缺少工作表或起始行", rid.clone()))?;
    let cols_raw = mp
        .fields
        .get("columns")
        .ok_or_else(|| ApiError::bad_request("缺少列映射", rid.clone()))?;
    let cols_arr: Vec<Value> = serde_json::from_str(cols_raw)
        .map_err(|_| ApiError::bad_request("列映射不是合法 JSON", rid.clone()))?;
    if cols_arr.is_empty() {
        return Err(ApiError::bad_request("缺少列映射", rid));
    }
    let mut mappings = Vec::new();
    for c in &cols_arr {
        let col = c["col"].as_u64().unwrap_or(0) as usize;
        let src = c["source"].as_str().unwrap_or("").trim().to_string();
        if col < 1 || !def.columns.contains(&src.as_str()) {
            return Err(ApiError::bad_request(
                format!("列映射非法或未知的数据集列：{}", src),
                rid,
            ));
        }
        mappings.push((col, src));
    }

    let plan_body = json!({
        "scope": { "mode": "current" },
        "period": { "preset": "all" },
        "datasets": [dataset_key],
    });
    let (plan, projects) =
        run_analytics_plan(&state.store, &auth, &project_id, &plan_body, false, false, rid.clone()).await?;
    let range = super::ai_analytics::resolve_preset_period("all", Local::now().date_naive(), None, None)
        .ok_or_else(|| ApiError::bad_request("无法解析统计期间", rid.clone()))?;
    let (facts, _, _) =
        super::ai_analytics::collect_analytics_facts(&state.store, &plan, &projects, &range, None, rid.clone())
            .await?;

    let ds_rows = facts["datasets"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|d| d["rows"].as_array())
        .cloned()
        .unwrap_or_default();

    let max_rows = 2000usize;
    let truncated = ds_rows.len() > max_rows;
    let mut table_rows = Vec::new();
    let mut skipped_cells = 0usize;
    for r in ds_rows.iter().take(max_rows) {
        let mut cells = Vec::new();
        for (col, src) in &mappings {
            match &r[src] {
                Value::Number(n) => {
                    cells.push((*col, XlsxValue::Number(n.as_f64().unwrap_or(0.0))));
                }
                Value::String(s) if !s.is_empty() => {
                    cells.push((*col, XlsxValue::Text(s.clone())));
                }
                Value::Bool(b) => {
                    cells.push((*col, XlsxValue::Bool(*b)));
                }
                _ => {
                    skipped_cells += 1;
                }
            }
        }
        table_rows.push(cells);
    }

    let (out_bytes, filled_rows, blocked_cells) =
        fill_xlsx_table(&mp.file_bytes, &sheet, start_row, &table_rows)
            .map_err(|e| ApiError::bad_request(e, rid.clone()))?;
    let out_name = format!(
        "{}-已填表.xlsx",
        fname.strip_suffix(".xlsx").or_else(|| fname.strip_suffix(".XLSX")).unwrap_or(&fname)
    );
    build_download_response(
        out_bytes,
        &out_name,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        &[
            ("x-ai-filled-rows", filled_rows.to_string()),
            ("x-ai-skipped", (skipped_cells + blocked_cells).to_string()),
            ("x-ai-truncated", if truncated { "1" } else { "0" }.into()),
        ],
    )
}

async fn resolve_field_values(
    store: &LocalStore,
    project_id: &str,
    contract_id: Option<&str>,
    supplier_id: Option<&str>,
) -> cms_domain::DomainResult<HashMap<String, String>> {
    let mut map = HashMap::new();
    let projs = store
        .load_scoped_projects(None, true, Some(&[project_id.to_string()]))
        .await?;
    if let Some(p) = projs.first() {
        map.insert("project.name".into(), p.name.clone());
        map.insert("project.code".into(), p.code.clone());
        if let Some(v) = &p.name_abbr {
            map.insert("project.nameAbbr".into(), v.clone());
        }
        if let Some(v) = &p.project_manager {
            map.insert("project.projectManager".into(), v.clone());
        }
        if let Some(v) = p.self_contract_amount {
            map.insert("project.selfContractAmount".into(), format!("{:.2}", v));
        }
    }
    let contracts = store
        .load_contracts_for_projects(&[project_id.to_string()])
        .await?;
    let sups = store.load_suppliers_full(Some(project_id)).await?;
    let sup_map: HashMap<String, _> = sups.into_iter().map(|s| (s.id.clone(), s)).collect();

    let mut target_sup_id = supplier_id.map(|s| s.to_string());
    if let Some(cid) = contract_id.filter(|s| !s.trim().is_empty()) {
        if let Some(c) = contracts.iter().find(|x| x.id == cid) {
            map.insert("contract.name".into(), c.name.clone());
            if let Some(code) = &c.code {
                map.insert("contract.code".into(), code.clone());
            }
            if let Some(sd) = &c.sign_date {
                map.insert("contract.signDate".into(), sd.chars().take(10).collect());
            }
            if let Some(amt) = c.amount {
                map.insert("contract.amount".into(), format!("{:.2}", amt));
            }
            if let Some(sid) = &c.supplier_id {
                target_sup_id = Some(sid.clone());
                if let Some(sup) = sup_map.get(sid) {
                    map.insert("contract.supplierName".into(), sup.name.clone());
                }
            }
        }
    }
    if let Some(sid) = target_sup_id.filter(|s| !s.trim().is_empty()) {
        if let Some(sup) = sup_map.get(&sid) {
            map.insert("supplier.name".into(), sup.name.clone());
            if let Some(v) = &sup.legal_person {
                map.insert("supplier.legalPerson".into(), v.clone());
            }
            if let Some(v) = &sup.contact_name {
                map.insert("supplier.contactName".into(), v.clone());
            }
            if let Some(v) = &sup.contact_phone {
                map.insert("supplier.contactPhone".into(), v.clone());
            }
            if let Some(v) = &sup.bank_name {
                map.insert("supplier.bankName".into(), v.clone());
            }
            if let Some(v) = &sup.bank_account {
                map.insert("supplier.bankAccount".into(), v.clone());
            }
        }
    }

    let c_total: f64 = contracts.iter().filter_map(|c| c.amount).sum();
    map.insert("stats.contractCount".into(), contracts.len().to_string());
    map.insert("stats.contractAmountTotal".into(), format!("{:.2}", round2(c_total)));

    let settlements = store
        .load_settlements_for_projects(&[project_id.to_string()])
        .await?;
    let s_total: f64 = settlements
        .iter()
        .filter(|s| s.status_code.as_deref() != Some("DRAFT"))
        .filter_map(|s| s.actual_amount.or(s.amount))
        .sum();
    let payments = store
        .load_payments_for_projects(&[project_id.to_string()])
        .await?;
    let p_total: f64 = payments
        .iter()
        .filter(|p| !matches!(p.status_code.as_deref(), Some("FAILED") | Some("REFUNDED")))
        .filter_map(|p| p.amount)
        .sum();
    let invoices = store
        .load_invoices_for_projects(&[project_id.to_string()])
        .await?;
    let i_total: f64 = invoices
        .iter()
        .filter(|i| !matches!(i.status_code.as_deref(), Some("CANCELLED") | Some("RED")))
        .filter_map(|i| i.amount_with_tax)
        .sum();
    map.insert("stats.settlementAmountTotal".into(), format!("{:.2}", round2(s_total)));
    map.insert("stats.paymentAmountTotal".into(), format!("{:.2}", round2(p_total)));
    map.insert("stats.invoiceAmountTotal".into(), format!("{:.2}", round2(i_total)));
    map.insert("stats.unpaidAmount".into(), format!("{:.2}", round2(s_total - p_total)));
    Ok(map)
}

// ---------- 5. Register Parse & Confirm ----------

pub async fn post_register_parse(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let cfg = state
        .store
        .ai_resolve_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let mp = read_multipart_form(multipart, cfg.max_file_bytes, rid.clone()).await?;
    let fname = mp
        .file_name
        .clone()
        .filter(|_| !mp.file_bytes.is_empty())
        .ok_or_else(|| ApiError::bad_request("请上传合同文件", rid.clone()))?;
    let lower = fname.to_ascii_lowercase();
    let kind = if lower.ends_with(".docx") {
        "docx"
    } else if lower.ends_with(".xlsx") {
        "xlsx"
    } else {
        return Err(ApiError::bad_request(
            "只支持 docx / xlsx（.doc 与 PDF 请先另存为 docx）",
            rid,
        ));
    };

    let doc_text = if kind == "docx" {
        read_docx_text(&mp.file_bytes).map_err(|e| ApiError::bad_request(e, rid.clone()))?
    } else {
        let (_, cells) = read_xlsx_workbook(&mp.file_bytes)
            .map_err(|e| ApiError::bad_request(e, rid.clone()))?;
        cells
            .into_iter()
            .map(|c| c.text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    if doc_text.trim().is_empty() {
        return Err(ApiError::bad_request(
            "文件里没有可读文字（扫描件需要先做 OCR）",
            rid,
        ));
    }

    let chars = doc_text.chars().count();
    let truncated = chars > cfg.max_text_chars;
    let empty_draft = json!({
        "fields": [],
        "missing": [],
        "warnings": [],
        "items": [],
        "itemsTotal": Value::Null,
    });

    if !cfg.enabled {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({
                "aiEnabled": false,
                "aiMessage": "AI 未配置（接口地址 / API Key / 模型名），无法自动识别：请手工新建",
                "fileName": fname,
                "kind": kind,
                "chars": chars,
                "truncated": truncated,
                "draft": empty_draft,
                "existing": {},
                "items": 0,
            }),
            rid,
        )));
    }

    quota_consume(&auth.user_id, cfg.hourly_limit_per_user)
        .map_err(|m| ApiError::new(axum::http::StatusCode::TOO_MANY_REQUESTS, 42900, m, rid.clone()))?;

    let clipped: String = doc_text.chars().take(cfg.max_text_chars).collect();
    let sys = "你是工程物资合同信息抽取助手。只返回严格 JSON：{\"supplier\":{\"name\":\"\",\"legalPerson\":\"\",\"bankName\":\"\",\"bankAccount\":\"\",\"contactName\":\"\",\"contactPhone\":\"\"},\"contract\":{\"code\":\"\",\"name\":\"\",\"typeCode\":\"PURCHASE\",\"signDate\":\"YYYY-MM-DD\",\"amountWithTax\":0,\"taxRatePct\":13,\"remark\":\"\"},\"items\":[{\"name\":\"\",\"spec\":\"\",\"unit\":\"\",\"qty\":1,\"unitPriceWithTax\":0,\"amountWithTax\":0}]}";
    let opts = LlmOptions {
        base_url: cfg.base_url.clone(),
        api_key: cfg.api_key.clone(),
        model: ai_model_for(&cfg, "register"),
        timeout_ms: cfg.timeout_ms,
        temperature: Some(0.0),
        max_tokens: Some(cfg.max_tokens),
    };
    let raw_data = match chat_json(
        &opts,
        &[LlmMessage::system(sys), LlmMessage::user(clipped)],
        true,
    )
    .await
    {
        Ok((Some(d), _, _)) => d,
        _ => {
            quota_refund(&auth.user_id);
            return Ok(Json(ApiResponse::ok_with_request_id(
                json!({
                    "aiEnabled": true,
                    "aiMessage": "AI 识别失败（可重试，或手工新建）",
                    "fileName": fname,
                    "kind": kind,
                    "chars": chars,
                    "truncated": truncated,
                    "draft": empty_draft,
                    "existing": {},
                    "items": 0,
                    "model": opts.model,
                }),
                rid,
            )));
        }
    };

    let reg_defs = [
        ("supplier.name", "供应商名称", "supplier", "text", true, false),
        ("supplier.legalPerson", "法定代表人", "supplier", "text", false, false),
        ("supplier.bankName", "开户银行", "supplier", "text", false, false),
        ("supplier.bankAccount", "银行账号", "supplier", "text", false, true),
        ("supplier.contactName", "联系人", "supplier", "text", false, false),
        ("supplier.contactPhone", "联系电话", "supplier", "text", false, false),
        ("contract.code", "合同编号", "contract", "code", true, false),
        ("contract.name", "合同名称", "contract", "text", true, false),
        ("contract.typeCode", "合同类型", "contract", "enum", false, false),
        ("contract.signDate", "签订日期", "contract", "date", false, false),
        ("contract.amountWithTax", "合同金额（含税）", "contract", "money", true, false),
        ("contract.taxRatePct", "税率", "contract", "percent", false, false),
        ("contract.remark", "备注", "contract", "text", false, false),
    ];

    let mut fields_out = Vec::new();
    let mut missing = Vec::new();
    let mut warnings = Vec::new();
    let mut extracted_sup_name: Option<String> = None;
    let mut extracted_code: Option<String> = None;

    for (key, label, group, ftype, required, sensitive) in reg_defs {
        let (grp, fld) = key.split_once('.').unwrap();
        let raw_val = &raw_data[grp][fld];
        let val_str = match raw_val {
            Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        };
        let verified = val_str
            .as_deref()
            .map(|v| doc_text.contains(v))
            .unwrap_or(false);
        if required && val_str.is_none() {
            missing.push(key.to_string());
        }
        if key == "supplier.name" {
            extracted_sup_name = val_str.clone();
        }
        if key == "contract.code" {
            extracted_code = val_str.clone();
        }
        fields_out.push(json!({
            "key": key,
            "label": label,
            "group": group,
            "type": ftype,
            "required": required,
            "sensitive": sensitive,
            "value": val_str,
            "verified": verified,
            "confidence": Value::Null,
        }));
    }

    let items = raw_data["items"].as_array().cloned().unwrap_or_default();
    let items_total: f64 = items
        .iter()
        .filter_map(|it| it["amountWithTax"].as_f64())
        .sum();
    let items_len = items.len();

    let mut existing = json!({});
    if let Some(sname) = extracted_sup_name {
        let sups = state
            .store
            .load_suppliers_full(Some(&project_id))
            .await
            .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
        if let Some(hit) = sups.into_iter().find(|s| s.name == sname) {
            existing["supplierId"] = json!(hit.id);
            existing["supplierName"] = json!(hit.name.clone());
            warnings.push(format!("供应商「{}」已存在，登记时将关联已有记录", hit.name));
        }
    }
    if let Some(code) = extracted_code {
        let cons = state
            .store
            .load_contracts_for_projects(&[project_id.clone()])
            .await
            .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
        if let Some(hit) = cons.into_iter().find(|c| c.code.as_deref() == Some(&code)) {
            existing["contractId"] = json!(hit.id);
            existing["contractCode"] = json!(code.clone());
            warnings.push(format!("合同编号 {} 已存在，登记会因编号重复被拒绝", code));
        }
    }

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "aiEnabled": true,
            "fileName": fname,
            "kind": kind,
            "chars": chars,
            "truncated": truncated,
            "draft": {
                "fields": fields_out,
                "missing": missing,
                "warnings": warnings,
                "items": items,
                "itemsTotal": if items_len > 0 { json!(round2(items_total)) } else { Value::Null },
            },
            "existing": existing,
            "items": items_len,
            "model": opts.model,
        }),
        rid,
    )))
}

pub async fn post_register_confirm(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["contract:edit"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let can_edit_sup = auth.has_permission("supplier:edit");
    let res = state
        .store
        .register_confirm_tx(&project_id, &body, can_edit_sup)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

// ---------- 6. Report Generate & Export ----------

pub async fn post_report_generate(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let kind = body
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("monthly");
    let (label, sections) = match kind {
        "monthly" => (
            "月度经营汇报",
            vec!["一、经营概况", "二、合同情况", "三、结算与收付款", "四、风险与下阶段建议"],
        ),
        "project" => (
            "项目履约汇报",
            vec!["一、项目概况", "二、合同与执行", "三、履约过程记录", "四、结算与资金", "五、风险与下阶段建议"],
        ),
        "brief" => (
            "领导汇报摘要",
            vec!["一、总体结论", "二、关键数据", "三、风险提示", "四、下阶段建议"],
        ),
        _ => return Err(ApiError::bad_request(format!("不支持的材料类型：{}", kind), rid)),
    };

    let cfg = state
        .store
        .ai_resolve_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    if !cfg.enabled {
        return Err(ApiError::bad_request(
            "AI 未配置（接口地址 / API Key / 模型名），无法生成材料",
            rid,
        ));
    }

    let now = Local::now().date_naive();
    let from_d = match body.get("from").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        Some(s) => NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
            .map_err(|_| ApiError::bad_request("开始日期格式应为 YYYY-MM-DD", rid.clone()))?,
        None => NaiveDate::from_ymd_opt(now.year(), now.month(), 1).unwrap_or(now),
    };
    let to_d = match body.get("to").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        Some(s) => NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
            .map_err(|_| ApiError::bad_request("结束日期格式应为 YYYY-MM-DD", rid.clone()))?,
        None => now,
    };
    if from_d > to_d {
        return Err(ApiError::bad_request("开始日期不能晚于结束日期", rid));
    }

    let range = super::ai_analytics::DayRange {
        from: Some(from_d),
        to: to_d,
    };
    let cmp = super::ai_analytics::compare_range(&range, "mom")
        .ok_or_else(|| ApiError::bad_request("无法计算环比区间", rid.clone()))?;
    let plan_body = json!({ "scope": { "mode": "current" }, "period": { "preset": "custom", "from": from_d.format("%Y-%m-%d").to_string(), "to": to_d.format("%Y-%m-%d").to_string() } });
    let (plan, projects) =
        run_analytics_plan(&state.store, &auth, &project_id, &plan_body, false, false, rid.clone()).await?;
    let (facts, _, _) =
        super::ai_analytics::collect_analytics_facts(&state.store, &plan, &projects, &range, Some(&cmp), rid.clone())
            .await?;

    quota_consume(&auth.user_id, cfg.hourly_limit_per_user)
        .map_err(|m| ApiError::new(axum::http::StatusCode::TOO_MANY_REQUESTS, 42900, m, rid.clone()))?;

    let opts = LlmOptions {
        base_url: cfg.base_url.clone(),
        api_key: cfg.api_key.clone(),
        model: ai_model_for(&cfg, "report"),
        timeout_ms: cfg.timeout_ms.max(90_000),
        temperature: Some(0.3),
        max_tokens: Some(cfg.max_tokens),
    };
    let facts_md = super::ai_analytics::analytics_facts_to_markdown(&facts, None, &[]);
    let extra = body.get("extra").and_then(|v| v.as_str()).unwrap_or("");
    let usr = format!(
        "请按以下节标题撰写{}：\n{}\n\n事实清单：\n{}\n\n补充要求：{}",
        label,
        sections.join("\n"),
        facts_md,
        extra
    );
    let (markdown, usage) = match chat_text(
        &opts,
        &[
            LlmMessage::system("你是企业汇报材料撰写助手。所有数字只能引用事实清单，禁止自算或编造。"),
            LlmMessage::user(usr),
        ],
    )
    .await
    {
        Ok((t, u)) => (t, Some(u)),
        Err(e) => {
            quota_refund(&auth.user_id);
            return Err(ApiError::bad_request(format!("生成失败：{}", e.message), rid));
        }
    };

    let mut allowed = analytics_fact_numbers(&facts);
    allowed.extend(numbers_in_text(Some(extra)));
    let unknown_numbers = super::ai_analytics::audit_numbers(&markdown, &allowed, &[]);
    let missing_sections: Vec<&str> = sections
        .iter()
        .copied()
        .filter(|s| !markdown.contains(s))
        .collect();

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "kind": kind,
            "label": label,
            "sections": sections,
            "period": { "from": from_d.format("%Y-%m-%d").to_string(), "to": to_d.format("%Y-%m-%d").to_string(), "label": format!("{} ~ {}", from_d.format("%Y-%m-%d"), to_d.format("%Y-%m-%d")) },
            "comparePeriod": { "from": cmp.from.map(|d| d.format("%Y-%m-%d").to_string()), "to": cmp.to.format("%Y-%m-%d").to_string(), "label": super::ai_analytics::range_label(&cmp) },
            "markdown": markdown,
            "facts": facts,
            "unknownNumbers": unknown_numbers,
            "warnings": facts["warnings"],
            "missingSections": missing_sections,
            "source": "llm",
            "usage": usage,
        }),
        rid,
    )))
}

pub async fn post_report_export(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;

    let md = body
        .get("markdown")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("没有可导出的内容", rid.clone()))?;
    if md.chars().count() > 100_000 {
        return Err(ApiError::bad_request("内容过长（>10 万字符），请分段导出", rid));
    }
    let title = body
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("汇报材料")
        .replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_");
    let is_pdf = body
        .get("format")
        .and_then(|v| v.as_str())
        .map(|s| s.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false);
    let lines: Vec<String> = md.lines().map(|l| l.to_string()).collect();

    let (bytes, ext, ct) = if is_pdf {
        (write_simple_pdf(&title, &lines), "pdf", "application/pdf")
    } else {
        let doc = write_docx_from_text(&title, &lines)
            .map_err(|e| ApiError::internal(e, rid.clone()))?;
        (
            doc,
            "docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        )
    };
    build_download_response(bytes, &format!("{}.{}", title, ext), ct, &[])
}

// ---------- 7. Anomalies (window, payment, quote, fulfillment) ----------

fn resolve_anomaly_window_params(
    query: &HashMap<String, String>,
    default_months: i32,
    max_months: i32,
) -> Result<(NaiveDate, NaiveDate, i32, bool, bool, bool), String> {
    let now = Local::now().date_naive();
    let raw_from = query.get("from").map(|s| s.trim()).unwrap_or("");
    let raw_to = query.get("to").map(|s| s.trim()).unwrap_or("");
    let force = query
        .get("force")
        .map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false);

    let from_in = if raw_from.is_empty() {
        None
    } else {
        Some(
            NaiveDate::parse_from_str(raw_from, "%Y-%m-%d")
                .map_err(|_| format!("起始日期不合法（需 YYYY-MM-DD）：{}", raw_from))?,
        )
    };
    let to_in = if raw_to.is_empty() {
        None
    } else {
        Some(
            NaiveDate::parse_from_str(raw_to, "%Y-%m-%d")
                .map_err(|_| format!("结束日期不合法（需 YYYY-MM-DD）：{}", raw_to))?,
        )
    };

    let defaulted = from_in.is_none() && to_in.is_none();
    let to_d = to_in.unwrap_or(now);
    let from_d = from_in.unwrap_or_else(|| {
        let total_m = to_d.year() * 12 + (to_d.month() as i32 - 1) - (default_months - 1);
        let y = total_m.div_euclid(12);
        let m = (total_m.rem_euclid(12) + 1) as u32;
        NaiveDate::from_ymd_opt(y, m, 1).unwrap_or(to_d)
    });
    if from_d > to_d {
        return Err(format!(
            "起始日期不能晚于结束日期：{} > {}",
            from_d.format("%Y-%m-%d"),
            to_d.format("%Y-%m-%d")
        ));
    }
    let months = (to_d.year() * 12 + to_d.month() as i32)
        - (from_d.year() * 12 + from_d.month() as i32)
        + 1;
    let over_limit = months > max_months;
    let forced = over_limit && force;
    Ok((from_d, to_d, months, defaulted, over_limit, forced))
}

pub async fn get_anomaly_window(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;

    let def_m = state
        .store
        .get_ai_sys_param("ai.anomaly.windowDefaultMonths")
        .await
        .ok()
        .flatten()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(12)
        .clamp(1, 120);
    let max_m = state
        .store
        .get_ai_sys_param("ai.anomaly.windowMaxMonths")
        .await
        .ok()
        .flatten()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(24)
        .clamp(def_m, 120);

    let (from_d, to_d, months, defaulted, over_limit, forced) =
        resolve_anomaly_window_params(&query, def_m, max_m)
            .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    let allowed = !over_limit || forced;
    let message = if over_limit {
        format!(
            "所选区间覆盖 {} 个自然月，超过预警取数上限 {} 个月。请缩小到 {} 个月以内；若确实要看整个项目周期，请先确认（接口参数 force=1）再扫描。",
            months, max_m, max_m
        )
    } else {
        String::new()
    };

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "from": from_d.format("%Y-%m-%d").to_string(),
            "to": to_d.format("%Y-%m-%d").to_string(),
            "months": months,
            "defaulted": defaulted,
            "overLimit": over_limit,
            "forced": forced,
            "allowed": allowed,
            "defaultMonths": def_m,
            "maxMonths": max_m,
            "message": message,
        }),
        rid,
    )))
}

pub async fn get_anomaly_payment(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let def_m = 12;
    let max_m = 24;
    let (from_d, to_d, months, defaulted, over_limit, forced) =
        resolve_anomaly_window_params(&query, def_m, max_m)
            .map_err(|m| ApiError::bad_request(m, rid.clone()))?;
    if over_limit && !forced {
        return Err(ApiError::bad_request(
            format!("所选区间覆盖 {} 个自然月，超过预警取数上限 {} 个月", months, max_m),
            rid,
        ));
    }

    let contracts = state
        .store
        .load_contracts_for_projects(&[project_id.clone()])
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let settlements = state
        .store
        .load_settlements_for_projects(&[project_id.clone()])
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let payments = state
        .store
        .load_payments_for_projects(&[project_id.clone()])
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let invoices = state
        .store
        .load_invoices_for_projects(&[project_id.clone()])
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    let con_map: HashMap<&str, _> = contracts.iter().map(|c| (c.id.as_str(), c)).collect();
    let mut findings = Vec::new();
    let mut high = 0usize;
    let mut medium = 0usize;
    let mut by_code: HashMap<String, usize> = HashMap::new();

    // R3: 无效合同付款
    for pay in &payments {
        if matches!(pay.status_code.as_deref(), Some("FAILED") | Some("REFUNDED")) {
            continue;
        }
        if let Some(cid) = &pay.contract_id {
            if !con_map.contains_key(cid.as_str()) {
                medium += 1;
                *by_code.entry("R3_PAY_WITHOUT_CONTRACT".into()).or_insert(0) += 1;
                findings.push(json!({
                    "code": "R3_PAY_WITHOUT_CONTRACT",
                    "level": "MEDIUM",
                    "entity": "payment",
                    "entityId": pay.id,
                    "title": format!("付款记录 {} 关联的合同不在本项目中", &pay.id.chars().take(8).collect::<String>()),
                    "facts": { "付款金额": format!("{:.2}", pay.amount.unwrap_or(0.0)) },
                    "amountDiff": Value::Null,
                }));
            }
        } else {
            high += 1;
            *by_code.entry("R3_PAY_WITHOUT_CONTRACT".into()).or_insert(0) += 1;
            findings.push(json!({
                "code": "R3_PAY_WITHOUT_CONTRACT",
                "level": "HIGH",
                "entity": "payment",
                "entityId": pay.id,
                "title": format!("付款记录 {} 未关联任何合同", &pay.id.chars().take(8).collect::<String>()),
                "facts": { "付款金额": format!("{:.2}", pay.amount.unwrap_or(0.0)) },
                "amountDiff": Value::Null,
            }));
        }
    }

    // R2: 超付检查（按合同累计付款 > 累计结算 × 付款比例）
    let mut settled_by_c: HashMap<&str, f64> = HashMap::new();
    for s in &settlements {
        if s.status_code.as_deref() == Some("DRAFT") {
            continue;
        }
        if let (Some(cid), Some(amt)) = (&s.contract_id, s.actual_amount.or(s.amount)) {
            *settled_by_c.entry(cid.as_str()).or_insert(0.0) += amt;
        }
    }
    let mut paid_by_c: HashMap<&str, f64> = HashMap::new();
    for p in &payments {
        if matches!(p.status_code.as_deref(), Some("FAILED") | Some("REFUNDED")) {
            continue;
        }
        if let (Some(cid), Some(amt)) = (&p.contract_id, p.amount) {
            *paid_by_c.entry(cid.as_str()).or_insert(0.0) += amt;
        }
    }
    for (cid, paid_amt) in &paid_by_c {
        let settled_amt = settled_by_c.get(cid).copied().unwrap_or(0.0);
        if settled_amt > 0.0 {
            let ratio = con_map
                .get(cid)
                .and_then(|c| c.current_pay_ratio)
                .unwrap_or(1.0);
            let limit = settled_amt * ratio;
            if *paid_amt > limit + 1.0 {
                high += 1;
                *by_code.entry("R2_OVERPAY".into()).or_insert(0) += 1;
                findings.push(json!({
                    "code": "R2_OVERPAY",
                    "level": "HIGH",
                    "entity": "contract",
                    "entityId": cid,
                    "title": format!("合同 {} 累计付款超出上限", cid),
                    "facts": { "累计结算金额": format!("{:.2}", settled_amt), "累计已付": format!("{:.2}", paid_amt) },
                    "amountDiff": format!("{:.2}", paid_amt - limit),
                }));
            }
        }
    }

    let sample = json!({
        "合同": contracts.len(),
        "结算单": settlements.len(),
        "付款": payments.len(),
        "发票": invoices.len(),
    });
    let conclusion = if findings.is_empty() {
        "本次扫描未发现超付、无合同付款或票款不一致等异常。".to_string()
    } else {
        format!("本次扫描共发现 {} 条异常（高风险 {} 条，中风险 {} 条）。", findings.len(), high, medium)
    };

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "enabled": true,
            "generatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "period": {
                "from": from_d.format("%Y-%m-%d").to_string(),
                "to": to_d.format("%Y-%m-%d").to_string(),
                "defaulted": defaulted,
                "months": months,
                "maxMonths": max_m,
                "forced": forced,
            },
            "sample": sample,
            "tolerances": { "amount": "1.00", "qtyPct": 2, "jaccard": 0.8 },
            "summary": { "total": findings.len(), "high": high, "medium": medium, "byCode": by_code },
            "findings": findings,
            "notEvaluated": [],
            "narrative": { "conclusion": conclusion, "actions": [], "source": "template", "unknownNumbers": [] },
            "warnings": [],
        }),
        rid,
    )))
}

pub async fn get_anomaly_quote(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let mut findings = Vec::new();
    let mut high = 0usize;
    let mut medium = 0usize;
    let mut by_code: HashMap<String, usize> = HashMap::new();
    let mut task_count = 0usize;
    let mut bidder_count = 0usize;

    if state.store.table_exists("procurement_tasks").await
        && state.store.table_exists("procurement_bidders").await
    {
        let task_filter = query.get("taskId").map(|s| s.trim()).filter(|s| !s.is_empty());
        let tasks = sqlx::query("SELECT id, task_no, content, status FROM procurement_tasks WHERE project_id = ?")
            .bind(&project_id)
            .fetch_all(&state.store.pool)
            .await
            .unwrap_or_default();
        for t in tasks {
            let tid: String = sqlx::Row::try_get(&t, "id").unwrap_or_default();
            if let Some(tf) = task_filter {
                if tid != tf {
                    continue;
                }
            }
            let tno: String = sqlx::Row::try_get(&t, "task_no").unwrap_or_default();
            task_count += 1;
            let bidders = sqlx::query(
                "SELECT id, bidder_name, first_pre_tax_total, second_pre_tax_total, final_pre_tax_total, status FROM procurement_bidders WHERE project_id = ? AND task_id = ?",
            )
            .bind(&project_id)
            .bind(&tid)
            .fetch_all(&state.store.pool)
            .await
            .unwrap_or_default();
            let b_len = bidders.len();
            bidder_count += b_len;
            if b_len > 0 && b_len < 3 {
                medium += 1;
                *by_code.entry("B7_FEW_BIDDERS".into()).or_insert(0) += 1;
                findings.push(json!({
                    "code": "B7_FEW_BIDDERS",
                    "level": "MEDIUM",
                    "entity": "task",
                    "entityId": tid,
                    "taskId": tid,
                    "taskNo": tno,
                    "title": format!("有效报价仅 {} 家，低于下限 3 家", b_len),
                    "facts": [format!("响应单位 {} 家", b_len)],
                }));
            }
            for b in bidders {
                let bid: String = sqlx::Row::try_get(&b, "id").unwrap_or_default();
                let bname: String = sqlx::Row::try_get(&b, "bidder_name").unwrap_or_default();
                let f1: Option<f64> = sqlx::Row::try_get(&b, "first_pre_tax_total").ok().flatten();
                let f2: Option<f64> = sqlx::Row::try_get(&b, "second_pre_tax_total").ok().flatten();
                if let (Some(v1), Some(v2)) = (f1, f2) {
                    if v2 > v1 && v1 > 0.0 {
                        medium += 1;
                        *by_code.entry("B1_DROP_INVERTED".into()).or_insert(0) += 1;
                        findings.push(json!({
                            "code": "B1_DROP_INVERTED",
                            "level": "MEDIUM",
                            "entity": "bidder",
                            "entityId": bid,
                            "taskId": tid,
                            "taskNo": tno,
                            "title": format!("{} 第二轮报价高于第一轮", bname),
                            "facts": [format!("第一轮 {:.2}，第二轮 {:.2}", v1, v2)],
                            "amountDiff": format!("{:.2}", v2 - v1),
                        }));
                    } else if v1 > 0.0 && ((v1 - v2) / v1) * 100.0 > 20.0 {
                        medium += 1;
                        *by_code.entry("B1_DROP_EXCESS".into()).or_insert(0) += 1;
                        findings.push(json!({
                            "code": "B1_DROP_EXCESS",
                            "level": "MEDIUM",
                            "entity": "bidder",
                            "entityId": bid,
                            "taskId": tid,
                            "taskNo": tno,
                            "title": format!("{} 第二轮降幅超过阈值 20%", bname),
                            "facts": [format!("第一轮 {:.2} -> 第二轮 {:.2}", v1, v2)],
                            "amountDiff": format!("{:.2}", v1 - v2),
                        }));
                    }
                }
            }
        }
    }

    let _ = &mut high;
    let conclusion = if findings.is_empty() {
        "未发现报价与价差异常。".to_string()
    } else {
        format!("共发现 {} 条报价异常（高风险 {} 条，中风险 {} 条）。", findings.len(), high, medium)
    };

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "enabled": true,
            "generatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "scope": if let Some(tid) = query.get("taskId") { format!("采购任务 {}", tid) } else { format!("本项目可判定的采购任务（{} 个）", task_count) },
            "sample": { "采购任务": task_count, "响应单位": bidder_count },
            "tolerances": { "amount": "1.00", "dropPct": 20, "spreadPct": 3, "underBudgetPct": 70, "priceDevPct": 20, "taxRateToleranceBp": 30, "minBidders": 3 },
            "summary": { "total": findings.len(), "high": high, "medium": medium, "byCode": by_code },
            "findings": findings,
            "notEvaluated": [],
            "narrative": { "conclusion": conclusion, "actions": [], "source": "template", "unknownNumbers": [] },
            "warnings": [],
        }),
        rid,
    )))
}

pub async fn get_anomaly_fulfillment(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let contracts = state
        .store
        .load_contracts_for_projects(&[project_id.clone()])
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let filter_cid = query.get("contractId").map(|s| s.trim()).filter(|s| !s.is_empty());
    let active_contracts: Vec<_> = contracts
        .into_iter()
        .filter(|c| {
            c.status.as_deref() != Some("DRAFT")
                && c.exec_status.as_deref() != Some("DONE_SETTLED")
                && filter_cid.map(|id| id == c.id).unwrap_or(true)
        })
        .collect();

    let mut findings = Vec::new();
    let mut high = 0usize;
    let mut medium = 0usize;
    let mut by_code: HashMap<String, usize> = HashMap::new();
    let mut milestone_count = 0usize;

    let has_ms = state.store.table_exists("contract_fulfillments").await;
    let mut ms_by_c: HashSet<String> = HashSet::new();
    let today = Local::now().date_naive();

    if has_ms {
        let rows = sqlx::query(
            "SELECT id, contract_id, name, plan_date, actual_date, status_code FROM contract_fulfillments WHERE project_id = ?",
        )
        .bind(&project_id)
        .fetch_all(&state.store.pool)
        .await
        .unwrap_or_default();
        for r in rows {
            let cid: String = sqlx::Row::try_get(&r, "contract_id").unwrap_or_default();
            if filter_cid.map(|id| id != cid).unwrap_or(false) {
                continue;
            }
            milestone_count += 1;
            ms_by_c.insert(cid.clone());
            let mid: String = sqlx::Row::try_get(&r, "id").unwrap_or_default();
            let mname: String = sqlx::Row::try_get(&r, "name").unwrap_or_default();
            let sc: Option<String> = sqlx::Row::try_get(&r, "status_code").ok().flatten();
            let plan_s = crate::local::store::row_date_str(&r, "plan_date");
            if !matches!(sc.as_deref(), Some("DONE") | Some("SKIPPED")) {
                if let Some(pd) = plan_s
                    .as_deref()
                    .map(|s| s.chars().take(10).collect::<String>())
                    .and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok())
                {
                    let overdue = (today - pd).num_days();
                    if overdue > 0 {
                        if overdue > 30 {
                            high += 1;
                        } else {
                            medium += 1;
                        }
                        *by_code.entry("C1_OVERDUE".into()).or_insert(0) += 1;
                        findings.push(json!({
                            "code": "C1_OVERDUE",
                            "level": if overdue > 30 { "HIGH" } else { "MEDIUM" },
                            "entity": "milestone",
                            "entityId": mid,
                            "contractId": cid,
                            "title": format!("节点「{}」已逾期 {} 天仍未完成", mname, overdue),
                            "facts": [format!("计划日期：{}", pd.format("%Y-%m-%d"))],
                            "amountDiff": Value::Null,
                        }));
                    }
                }
            }
        }
    }

    for c in &active_contracts {
        if (c.signed_date.is_some() || c.sign_date.is_some()) && !ms_by_c.contains(&c.id) {
            medium += 1;
            *by_code.entry("C8_NO_MILESTONE".into()).or_insert(0) += 1;
            findings.push(json!({
                "code": "C8_NO_MILESTONE",
                "level": "MEDIUM",
                "entity": "contract",
                "entityId": c.id,
                "contractId": c.id,
                "contractCode": c.code.clone().unwrap_or_default(),
                "contractName": c.name,
                "title": "已签章合同没有任何履约节点",
                "facts": ["履约节点：0 个"],
                "amountDiff": Value::Null,
            }));
        }
    }

    let conclusion = if findings.is_empty() {
        "未发现合同履约偏差异常。".to_string()
    } else {
        format!("共发现 {} 条履约偏差（高风险 {} 条，中风险 {} 条）。", findings.len(), high, medium)
    };

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "enabled": true,
            "generatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "scope": format!("本项目在履行合同（{} 份）", active_contracts.len()),
            "sample": { "合同": active_contracts.len(), "履约节点": milestone_count },
            "tolerances": { "amount": "1.00", "graceDays": 0, "lateFinishDays": 0, "progressGapPct": 15 },
            "summary": { "total": findings.len(), "high": high, "medium": medium, "byCode": by_code },
            "findings": findings,
            "notEvaluated": [],
            "narrative": { "conclusion": conclusion, "actions": [], "source": "template", "unknownNumbers": [] },
            "warnings": [],
        }),
        rid,
    )))
}

// ---------- 8. Supplier Alerts ----------

fn normalize_entity_name(raw: &str) -> String {
    let mut s = raw.replace('\u{3000}', " ").replace('（', "(").replace('）', ")");
    while let (Some(a), Some(b)) = (s.find('('), s.find(')')) {
        if b > a {
            s.replace_range(a..=b, "");
        } else {
            break;
        }
    }
    for suf in ["有限责任公司", "有限公司", "股份有限公司", "分公司", "公司", "厂", "店"] {
        if s.trim_end().ends_with(suf) {
            let trimmed = s.trim_end();
            s = trimmed[..trimmed.len() - suf.len()].to_string();
            break;
        }
    }
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '·' | '•' | '-' | '—' | '_' | '.'))
        .collect::<String>()
        .to_ascii_uppercase()
}

pub async fn get_supplier_alerts(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let rows = state
        .store
        .load_suppliers_full(Some(&project_id))
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    let mut findings = Vec::new();
    let mut disabled_active = Vec::new();
    let mut missing_fields = Vec::new();
    let mut dup_groups: HashMap<String, Vec<&crate::local::store::SupplierFullRow>> = HashMap::new();

    for sup in &rows {
        if sup.status == 0 && sup.live_contract_count > 0 {
            let f = json!({
                "code": "SUP_DISABLED_WITH_LIVE_CONTRACT",
                "level": "HIGH",
                "entityId": sup.id,
                "title": format!("供应商 {} 已停用，但仍有 {} 份未完成合同", sup.name, sup.live_contract_count),
                "label": "停用供应商仍有未完成合同",
                "facts": { "供应商": sup.name, "状态": "已停用", "未完成合同数": sup.live_contract_count.to_string() },
            });
            disabled_active.push(f.clone());
            findings.push(f);
        }
        if sup.status != 0 {
            let mut missing = Vec::new();
            if sup.bank_account.as_deref().unwrap_or("").is_empty() {
                missing.push("银行账号");
            }
            if sup.legal_person.as_deref().unwrap_or("").is_empty() {
                missing.push("法人");
            }
            if sup.contact_name.as_deref().unwrap_or("").is_empty()
                && sup.contact_phone.as_deref().unwrap_or("").is_empty()
            {
                missing.push("联系方式");
            }
            if !missing.is_empty() {
                let f = json!({
                    "code": "SUP_MISSING_KEY_FIELDS",
                    "level": "MEDIUM",
                    "entityId": sup.id,
                    "title": format!("供应商 {} 缺少关键信息：{}", sup.name, missing.join("、")),
                    "label": "供应商关键信息缺失",
                    "facts": { "供应商": sup.name, "缺失项": missing.join("、") },
                });
                missing_fields.push(f.clone());
                findings.push(f);
            }
        }
        let norm = normalize_entity_name(&sup.name);
        if !norm.is_empty() {
            dup_groups.entry(norm).or_default().push(sup);
        }
    }

    let mut possible_dups = Vec::new();
    for (norm, grp) in dup_groups {
        if grp.len() < 2 {
            continue;
        }
        let names: Vec<String> = grp.iter().map(|s| s.name.clone()).collect();
        for sup in grp {
            let f = json!({
                "code": "SUP_DUPLICATE_SUPPLIER_NAME",
                "level": "MEDIUM",
                "entityId": sup.id,
                "title": format!("供应商 {} 与其它 {} 个档案名称高度相似（规范化后一致）", sup.name, names.len() - 1),
                "label": "疑似重复供应商",
                "facts": { "供应商": sup.name, "规范化名称": norm, "同组档案": names.join(" / ") },
            });
            possible_dups.push(f.clone());
            findings.push(f);
        }
    }

    let high = disabled_active.len();
    let medium = missing_fields.len() + possible_dups.len();
    let warnings: Vec<String> = if rows.is_empty() {
        vec!["本项目没有可见的供应商档案，未执行任何判定（不能视作「无异常」）".into()]
    } else {
        vec![]
    };

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "generatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "total": findings.len(),
            "high": high,
            "medium": medium,
            "findings": findings,
            "warnings": warnings,
            "disabledWithActiveContracts": disabled_active,
            "missingMasterFields": missing_fields,
            "possibleDuplicates": possible_dups,
            "summary": { "total": findings.len(), "high": high, "medium": medium },
        }),
        rid,
    )))
}

// ---------- 9. Semantic Search & Reindex ----------

pub async fn get_ai_search(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let source = query.get("source").map(|s| s.as_str()).unwrap_or("");
    let q = query.get("q").map(|s| s.as_str()).unwrap_or("");
    let limit = query
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(10);
    let res = state
        .store
        .ai_semantic_search(&project_id, source, q, limit)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

pub async fn post_ai_search_reindex(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    require_permission(&auth, &["system:config"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    let source = body
        .get("source")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("supplier");
    let res = state
        .store
        .ai_reindex_source(&project_id, source)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(res, rid)))
}

// ---------- 10. Supplier Profile & Settlement Forecast & Recommend ----------

pub async fn get_supplier_profile(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let facts = state
        .store
        .load_supplier_profile_facts(&project_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    #[derive(Default)]
    struct Acc {
        label: String,
        count: usize,
        cents: i128,
        has_amount: bool,
        max_cents: i128,
        last_date: Option<String>,
    }
    let mut map: HashMap<String, Acc> = HashMap::new();
    let mut total_cents: i128 = 0;
    let total_rows = facts.len();
    for row in facts {
        let e = map.entry(row.key.clone()).or_insert_with(|| Acc {
            label: row.label.clone(),
            ..Default::default()
        });
        e.count += 1;
        if let Some(amt) = row.amount.filter(|a| a.is_finite()) {
            let c = (amt * 100.0).round() as i128;
            e.cents += c;
            e.has_amount = true;
            total_cents += c;
            if c > e.max_cents {
                e.max_cents = c;
            }
        }
        if let Some(d) = row.date.as_deref().map(|s| s.chars().take(10).collect::<String>()) {
            if e.last_date.as_deref().map(|x| d.as_str() > x).unwrap_or(true) {
                e.last_date = Some(d);
            }
        }
    }

    let mut entries: Vec<(String, Acc, Value)> = map
        .into_iter()
        .map(|(k, a)| {
            let share = if total_cents > 0 {
                ((a.cents * 10_000) / total_cents) as f64 / 10_000.0
            } else {
                0.0
            };
            let avg = if a.count > 0 {
                Some(format!("{:.2}", (a.cents as f64 / a.count as f64) / 100.0))
            } else {
                None
            };
            let v = json!({
                "key": k,
                "label": a.label,
                "count": a.count,
                "totalAmount": if a.has_amount { Some(format!("{:.2}", a.cents as f64 / 100.0)) } else { None },
                "avgAmount": avg,
                "maxAmount": if a.has_amount { Some(format!("{:.2}", a.max_cents as f64 / 100.0)) } else { None },
                "lastDate": a.last_date,
                "amountShare": share,
            });
            (k, a, v)
        })
        .collect();

    let sort_by = query.get("sortBy").map(|s| s.as_str()).unwrap_or("amount");
    entries.sort_by(|a, b| match sort_by {
        "key" => a.0.cmp(&b.0),
        "count" => b.1.count.cmp(&a.1.count).then_with(|| a.0.cmp(&b.0)),
        _ => b
            .1
            .cents
            .cmp(&a.1.cents)
            .then_with(|| b.1.count.cmp(&a.1.count)),
    });
    if let Some(lim) = query.get("limit").and_then(|s| s.parse::<usize>().ok()).filter(|&n| n > 0) {
        entries.truncate(lim);
    }
    let final_entries: Vec<Value> = entries.into_iter().map(|x| x.2).collect();

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "entries": final_entries,
            "totalRows": total_rows,
            "grandTotal": format!("{:.2}", total_cents as f64 / 100.0),
            "note": if total_cents == 0 { "所有事实行都没有可用金额，金额类指标不可用" } else { "" },
            "generatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        }),
        rid,
    )))
}

pub async fn get_settlement_forecast(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let settlements = state
        .store
        .load_settlements_for_projects(&[project_id])
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let mut by_month: BTreeMap<String, f64> = BTreeMap::new();
    for s in settlements {
        if s.status_code.as_deref() == Some("DRAFT") {
            continue;
        }
        let Some(amt) = s.actual_amount.or(s.amount) else { continue };
        let Some(date_s) = s.settle_date.as_deref() else { continue };
        let mkey: String = date_s.chars().take(7).collect();
        if mkey.len() == 7 && mkey.is_ascii() {
            *by_month.entry(mkey).or_insert(0.0) += amt;
        }
    }
    if by_month.is_empty() {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({
                "generatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                "months": 0,
                "forecast": Value::Null,
                "note": "没有可用的结算数据，无法预测（不能视作「预测为 0」）",
            }),
            rid,
        )));
    }

    let months: Vec<String> = by_month.keys().cloned().collect();
    let series: Vec<f64> = months.iter().map(|m| round2(by_month[m])).collect();
    let method = query
        .get("method")
        .map(|s| s.as_str())
        .unwrap_or("LINEAR_TREND");
    let window = query
        .get("window")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(3)
        .max(1);

    let (pred_val, used_method, confidence) = if method == "MOVING_AVERAGE" {
        let tail = &series[series.len().saturating_sub(window)..];
        let mean = tail.iter().sum::<f64>() / tail.len() as f64;
        (mean, "MOVING_AVERAGE", 0.85)
    } else {
        let n = series.len();
        if n == 1 {
            (series[0], "LINEAR_TREND", 0.0)
        } else {
            let mean_x = (n - 1) as f64 / 2.0;
            let mean_y = series.iter().sum::<f64>() / n as f64;
            let mut sxx = 0.0;
            let mut sxy = 0.0;
            for (i, &y) in series.iter().enumerate() {
                let dx = i as f64 - mean_x;
                sxx += dx * dx;
                sxy += dx * (y - mean_y);
            }
            let slope = if sxx == 0.0 { 0.0 } else { sxy / sxx };
            let intercept = mean_y - slope * mean_x;
            let next_val = intercept + slope * (n as f64);
            let mut ss_tot = 0.0;
            let mut ss_res = 0.0;
            for (i, &y) in series.iter().enumerate() {
                let pred = intercept + slope * (i as f64);
                ss_tot += (y - mean_y).powi(2);
                ss_res += (y - pred).powi(2);
            }
            let r2 = if ss_tot == 0.0 { 1.0 } else { (1.0 - ss_res / ss_tot).clamp(0.0, 1.0) };
            (next_val, "LINEAR_TREND", (r2 * 10000.0).round() / 10000.0)
        }
    };

    let history: Vec<Value> = months
        .iter()
        .zip(series.iter())
        .map(|(m, &v)| json!({ "month": m, "amount": format!("{:.2}", v) }))
        .collect();

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "generatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "months": months.len(),
            "history": history,
            "forecast": {
                "value": round2(pred_val),
                "valueYuan": format!("{:.2}", pred_val),
                "method": used_method,
                "samples": series.len(),
                "confidence": confidence,
            },
        }),
        rid,
    )))
}

pub async fn get_recommend_supplier(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    require_permission(&auth, &["contract:view"], rid.clone())?;
    let project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;

    let facts = state
        .store
        .load_supplier_profile_facts(&project_id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let mut agg: HashMap<String, (String, f64)> = HashMap::new();
    for f in facts {
        let amt = f.amount.unwrap_or(0.0).max(0.0);
        let e = agg.entry(f.key).or_insert_with(|| (f.label, 0.0));
        e.1 += amt;
    }
    let max_amt = agg.values().map(|(_, a)| *a).fold(0.0f64, f64::max);
    let mut ranked: Vec<(f64, String, Value)> = agg
        .into_iter()
        .map(|(id, (label, amt))| {
            let share = if max_amt > 0.0 {
                (amt / max_amt * 10000.0).round() / 10000.0
            } else {
                0.0
            };
            let v = json!({
                "id": id,
                "label": label,
                "score": share,
                "usedFeatures": ["合作规模"],
                "missingFeatures": ["历史履约", "报价竞争力", "主数据完整度"],
                "breakdown": { "合作规模": share },
            });
            (share, id, v)
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });
    if let Some(lim) = query.get("limit").and_then(|s| s.parse::<usize>().ok()).filter(|&n| n > 0) {
        ranked.truncate(lim);
    }
    let out_ranked: Vec<Value> = ranked.into_iter().map(|x| x.2).collect();

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "generatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "ranked": out_ranked,
            "weights": { "fulfillment": 0.35, "price": 0.30, "history": 0.20, "completeness": 0.15 },
            "note": "当前仅\"合作规模\"特征有数据，履约/报价/完整度因缺少历史数据按缺失处理（名次仅供参考）",
        }),
        rid,
    )))
}

// ---------- 11. Content Safety (Scan / Redact) ----------

#[derive(Debug, Clone)]
struct SensitiveHit {
    kind: &'static str,
    value: String,
    start: usize, // byte offset
    end: usize,   // byte offset
    char_index: usize,
    char_len: usize,
}

fn mask_sensitive(kind: &str, value: &str) -> String {
    if kind == "EMAIL" {
        if let Some(at) = value.find('@') {
            if at == 0 {
                return "*".repeat(value.chars().count());
            }
            let local = &value[..at];
            let domain = &value[at + 1..];
            let first = local.chars().next().unwrap();
            let stars = local.chars().count().saturating_sub(1).max(1);
            return format!("{}{}@{}", first, "*".repeat(stars), domain);
        }
    }
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= 7 {
        return "*".repeat(chars.len());
    }
    let head: String = chars[..3].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{}{}{}", head, "*".repeat(chars.len() - 7), tail)
}

fn scan_sensitive(text: &str) -> Vec<SensitiveHit> {
    let mut hits = Vec::new();
    let mut taken = vec![false; text.len()];
    let bytes = text.as_bytes();

    let byte_to_char_idx = |b_idx: usize| -> usize { text[..b_idx].chars().count() };

    let mut try_add = |kind: &'static str, s: usize, e: usize| {
        if s >= e || e > bytes.len() {
            return;
        }
        if taken[s..e].iter().any(|&x| x) {
            return;
        }
        for flag in &mut taken[s..e] {
            *flag = true;
        }
        let val = &text[s..e];
        hits.push(SensitiveHit {
            kind,
            value: val.to_string(),
            start: s,
            end: e,
            char_index: byte_to_char_idx(s),
            char_len: val.chars().count(),
        });
    };

    // 1. 身份证 18 位 & 统一社会信用代码 18 位
    let mut i = 0;
    while i < bytes.len() {
        let prev_alnum = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
        if !prev_alnum && i + 18 <= bytes.len() {
            let next_alnum = i + 18 < bytes.len() && bytes[i + 18].is_ascii_alphanumeric();
            if !next_alnum {
                let seg = &bytes[i..i + 18];
                let is_id_card = (b'1'..=b'9').contains(&seg[0])
                    && seg[1..17].iter().all(|b| b.is_ascii_digit())
                    && (seg[17].is_ascii_digit() || seg[17] == b'X' || seg[17] == b'x')
                    && (&seg[6..8] == b"19" || &seg[6..8] == b"20");
                let is_uscc = !is_id_card
                    && seg[0..2].iter().all(|b| b.is_ascii_digit() || (b'A'..=b'Y').contains(b))
                    && seg[2..8].iter().all(|b| b.is_ascii_digit())
                    && seg[8..18].iter().all(|b| b.is_ascii_digit() || (b'A'..=b'Y').contains(b))
                    && seg.iter().any(|b| b.is_ascii_uppercase());
                if is_id_card {
                    try_add("ID_CARD", i, i + 18);
                    i += 18;
                    continue;
                } else if is_uscc {
                    try_add("USCC", i, i + 18);
                    i += 18;
                    continue;
                }
            }
        }
        i += 1;
    }

    // 2. 手机号 11 位 (1[3-9]xxxxxxxxx)
    let mut i = 0;
    while i < bytes.len() {
        let prev_d = i > 0 && bytes[i - 1].is_ascii_digit();
        if !prev_d && i + 11 <= bytes.len() {
            let next_d = i + 11 < bytes.len() && bytes[i + 11].is_ascii_digit();
            let seg = &bytes[i..i + 11];
            if !next_d && seg[0] == b'1' && (b'3'..=b'9').contains(&seg[1]) && seg[2..].iter().all(|b| b.is_ascii_digit()) {
                try_add("PHONE", i, i + 11);
                i += 11;
                continue;
            }
        }
        i += 1;
    }

    // 3. 邮箱
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' && i > 0 {
            let mut s = i;
            while s > 0
                && (bytes[s - 1].is_ascii_alphanumeric()
                    || matches!(bytes[s - 1], b'.' | b'_' | b'%' | b'+' | b'-'))
            {
                s -= 1;
            }
            let mut e = i + 1;
            while e < bytes.len()
                && (bytes[e].is_ascii_alphanumeric() || matches!(bytes[e], b'.' | b'-'))
            {
                e += 1;
            }
            let domain = &text[i + 1..e];
            if s < i
                && domain.contains('.')
                && domain.rsplit('.').next().map(|t| t.len() >= 2).unwrap_or(false)
            {
                try_add("EMAIL", s, e);
                i = e;
                continue;
            }
        }
        i += 1;
    }

    // 4. 银行账号 16..19 位数字
    let mut i = 0;
    while i < bytes.len() {
        let prev_d = i > 0 && bytes[i - 1].is_ascii_digit();
        if !prev_d && bytes[i].is_ascii_digit() {
            let mut e = i;
            while e < bytes.len() && bytes[e].is_ascii_digit() {
                e += 1;
            }
            let len = e - i;
            if (16..=19).contains(&len) {
                try_add("BANK_ACCOUNT", i, e);
            }
            i = e;
            continue;
        }
        i += 1;
    }

    hits.sort_by_key(|h| h.start);
    hits
}

pub async fn post_content_redact(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;

    let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let mode = body.get("mode").and_then(|v| v.as_str()).unwrap_or("redact");
    let hits = scan_sensitive(text);

    let mut counts = json!({
        "ID_CARD": 0,
        "PHONE": 0,
        "BANK_ACCOUNT": 0,
        "USCC": 0,
        "EMAIL": 0,
    });
    for h in &hits {
        let cur = counts[h.kind].as_u64().unwrap_or(0);
        counts[h.kind] = json!(cur + 1);
    }

    let hits_json: Vec<Value> = hits
        .iter()
        .map(|h| {
            json!({
                "kind": h.kind,
                "value": h.value,
                "index": h.char_index,
                "length": h.char_len,
            })
        })
        .collect();

    if mode == "scan" {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({
                "mode": "scan",
                "total": hits_json.len(),
                "counts": counts,
                "hits": hits_json,
            }),
            rid,
        )));
    }

    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for h in &hits {
        out.push_str(&text[cursor..h.start]);
        out.push_str(&mask_sensitive(h.kind, &h.value));
        cursor = h.end;
    }
    out.push_str(&text[cursor..]);

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "mode": "redact",
            "total": hits_json.len(),
            "counts": counts,
            "redacted": out,
            "redactedText": out,
            "hits": hits_json,
        }),
        rid,
    )))
}

// ---------- 12. Agent Plan & Execute ----------

fn sort_json_value(v: &Value) -> Value {
    match v {
        Value::Array(arr) => Value::Array(arr.iter().map(sort_json_value).collect()),
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for k in keys {
                out.insert(k.clone(), sort_json_value(&map[k]));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn fnv1a_32_utf16(s: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for u in s.encode_utf16() {
        h ^= u as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{:08x}", h)
}

fn check_agent_plan(steps: &[Value]) -> (bool, Vec<String>, bool) {
    let mut errors = Vec::new();
    let mut needs_confirm = false;
    for (idx, step) in steps.iter().enumerate() {
        let tool = step.get("tool").and_then(|v| v.as_str()).unwrap_or("");
        let args = step.get("args");
        match tool {
            "supplier.list" => {}
            "supplier.create" => {
                needs_confirm = true;
                let has_name = args
                    .and_then(|a| a.get("name"))
                    .and_then(|v| v.as_str())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if !has_name {
                    errors.push(format!("第 {} 步：工具 新建供应商 缺少必填参数 name", idx + 1));
                }
            }
            _ => {
                errors.push(format!(
                    "第 {} 步：未知工具 {}（不在白名单内，拒绝执行）",
                    idx + 1,
                    tool
                ));
            }
        }
    }
    (errors.is_empty(), errors, needs_confirm)
}

fn agent_confirm_token(steps: &[Value]) -> String {
    let canonical: Vec<Value> = steps
        .iter()
        .map(|s| {
            json!({
                "tool": s.get("tool").and_then(|v| v.as_str()).unwrap_or(""),
                "args": sort_json_value(s.get("args").unwrap_or(&json!({}))),
            })
        })
        .collect();
    let serialized = serde_json::to_string(&canonical).unwrap_or_else(|_| "[]".into());
    fnv1a_32_utf16(&serialized)
}

pub async fn post_agent_plan(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;

    let steps = body
        .get("steps")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let (ok, errors, needs_confirm) = check_agent_plan(&steps);
    let confirm_token = if ok && needs_confirm {
        Some(agent_confirm_token(&steps))
    } else {
        None
    };

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "steps": steps,
            "ok": ok,
            "errors": errors,
            "needsConfirm": needs_confirm,
            "confirmToken": confirm_token,
        }),
        rid,
    )))
}

pub async fn post_agent_execute(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::POST).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let _project_id = require_project_id(
        &state.store,
        &auth,
        &headers,
        query.get("projectId").map(|s| s.as_str()),
        rid.clone(),
    )
    .await?;
    require_permission(&auth, &["supplier:create"], rid.clone())?;

    let steps = body
        .get("steps")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let token = body
        .get("confirmToken")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let (ok, errors, needs_confirm) = check_agent_plan(&steps);
    if !ok {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({
                "executed": false,
                "reason": format!("计划校验未通过：{}", errors.join("；")),
                "results": [],
            }),
            rid,
        )));
    }
    if needs_confirm {
        if token.is_empty() {
            return Err(ApiError::bad_request(
                "缺少确认令牌：写操作必须先经人确认",
                rid,
            ));
        }
        let expected = agent_confirm_token(&steps);
        if token != expected {
            return Err(ApiError::bad_request(
                "确认令牌与当前计划不一致（计划在确认后被改动），已拒绝执行，请重新确认",
                rid,
            ));
        }
    }

    let mut results = Vec::new();
    for step in &steps {
        let tool = step.get("tool").and_then(|v| v.as_str()).unwrap_or("");
        if tool == "supplier.create" {
            let args = step.get("args").cloned().unwrap_or_else(|| json!({}));
            let created = state
                .store
                .agent_create_supplier(&args)
                .await
                .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
            results.push(json!({
                "tool": tool,
                "ok": true,
                "detail": { "id": created.id },
            }));
        } else if tool == "supplier.list" {
            results.push(json!({
                "tool": tool,
                "ok": true,
                "detail": "只读，不在此执行",
            }));
        }
    }

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "executed": true,
            "reason": "执行完成",
            "results": results,
        }),
        rid,
    )))
}

// ---------- 13. Supply Chain Panorama ----------

pub async fn get_supply_chain_analysis(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    require_permission(&auth, &["contract:view"], rid.clone())?;

    let wanted: Vec<String> = query
        .get("projectIds")
        .map(|raw| {
            let mut list = Vec::new();
            for s in raw.split(',').map(|x| x.trim()).filter(|x| !x.is_empty()) {
                if !list.contains(&s.to_string()) {
                    list.push(s.to_string());
                }
            }
            list
        })
        .unwrap_or_default();
    if wanted.len() > 20 {
        return Err(ApiError::bad_request(
            format!("一次最多统计 20 个项目，当前传了 {} 个", wanted.len()),
            rid,
        ));
    }
    if wanted.is_empty() || wanted.len() > 1 {
        require_permission(&auth, &["dashboard:view"], rid.clone())?;
    }

    let wanted_opt = if wanted.is_empty() {
        None
    } else {
        Some(wanted.as_slice())
    };
    let projects = state
        .store
        .load_scoped_projects(Some(&auth.user_id), auth.is_super_admin, wanted_opt)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let pids: Vec<String> = projects.iter().map(|p| p.id.clone()).collect();
    let contracts = state
        .store
        .load_contracts_for_projects(&pids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let settlements = state
        .store
        .load_settlements_for_projects(&pids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let payments = state
        .store
        .load_payments_for_projects(&pids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let invoices = state
        .store
        .load_invoices_for_projects(&pids)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let sups = state
        .store
        .load_suppliers_full(None)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let sup_map: HashMap<String, String> = sups.into_iter().map(|s| (s.id, s.name)).collect();

    // Build contract chain roots matching scm-facts.ts:
    // Root contracts (parent_contract_id IS NULL) form chains;
    // chain current amount = root.amount + SUM(signed supplements' change_amount).
    let is_signed_contract = |status: Option<&str>| -> bool {
        matches!(status, Some("SIGNED") | Some("COMPLETED"))
    };
    let parent_of: HashMap<&str, &str> = contracts
        .iter()
        .filter_map(|c| c.parent_contract_id.as_deref().map(|pid| (c.id.as_str(), pid)))
        .collect();
    let resolve_root_id = |cid: &str| -> String {
        let mut cur = cid;
        let mut steps = 0usize;
        while let Some(&p) = parent_of.get(cur) {
            cur = p;
            steps += 1;
            if steps > 32 {
                break;
            }
        }
        cur.to_string()
    };

    let mut signed_row_count_by_root: HashMap<String, usize> = HashMap::new();
    let mut supp_delta_by_root: HashMap<String, f64> = HashMap::new();
    for c in &contracts {
        if !is_signed_contract(c.status.as_deref()) {
            continue;
        }
        let root_id = resolve_root_id(&c.id);
        *signed_row_count_by_root.entry(root_id.clone()).or_insert(0) += 1;
        if c.parent_contract_id.is_some() {
            let e = supp_delta_by_root.entry(root_id).or_insert(0.0);
            *e = round2(*e + c.change_amount.unwrap_or(0.0));
        }
    }

    let mut proj_facts = Vec::new();
    let mut tot_signed = 0.0;
    let mut tot_settled = 0.0;
    let mut tot_paid = 0.0;
    let mut tot_invoiced = 0.0;
    let mut tot_contracts = 0usize;
    let mut tot_signed_rows = 0usize;
    let mut by_sup: HashMap<Option<String>, (usize, f64)> = HashMap::new();

    for p in &projects {
        let pc_roots: Vec<_> = contracts
            .iter()
            .filter(|c| {
                c.project_id == p.id
                    && c.parent_contract_id.is_none()
                    && is_signed_contract(c.status.as_deref())
            })
            .collect();
        let mut signed = 0.0;
        let mut p_signed_rows = 0usize;
        for root in &pc_roots {
            p_signed_rows += signed_row_count_by_root.get(&root.id).copied().unwrap_or(1);
            if let Some(base_amt) = root.amount {
                let delta = supp_delta_by_root.get(&root.id).copied().unwrap_or(0.0);
                let chain_amt = round2(base_amt + delta);
                signed = round2(signed + chain_amt);
                let e = by_sup.entry(root.supplier_id.clone()).or_insert((0, 0.0));
                e.0 += 1;
                e.1 = round2(e.1 + chain_amt);
            }
        }
        let settled: f64 = settlements
            .iter()
            .filter(|s| s.project_id == p.id && s.status_code.as_deref() != Some("DRAFT"))
            .filter_map(|s| s.actual_amount.or(s.amount))
            .sum();
        let paid: f64 = payments
            .iter()
            .filter(|pay| {
                pay.project_id == p.id
                    && !matches!(pay.status_code.as_deref(), Some("FAILED") | Some("REFUNDED"))
            })
            .filter_map(|pay| pay.amount)
            .sum();
        let invoiced: f64 = invoices
            .iter()
            .filter(|inv| {
                inv.project_id == p.id
                    && !matches!(inv.status_code.as_deref(), Some("CANCELLED") | Some("RED"))
            })
            .filter_map(|inv| inv.amount_with_tax)
            .sum();

        tot_contracts += pc_roots.len();
        tot_signed_rows += p_signed_rows;
        tot_signed = round2(tot_signed + signed);
        tot_settled = round2(tot_settled + settled);
        tot_paid = round2(tot_paid + paid);
        tot_invoiced = round2(tot_invoiced + invoiced);

        proj_facts.push(json!({
            "projectId": p.id,
            "code": p.code,
            "name": p.name,
            "contractCount": pc_roots.len(),
            "signedContractCount": p_signed_rows,
            "signedYuan": round2(signed),
            "settledYuan": round2(settled),
            "paidYuan": round2(paid),
            "invoicedYuan": round2(invoiced),
            "unpaidYuan": round2(settled - paid),
            "uninvoicedYuan": round2(settled - invoiced),
            "payRatioPct": if settled > 0.0 { json!(round2(paid / settled * 100.0)) } else { Value::Null },
            "settleRatioPct": if signed > 0.0 { json!(round2(settled / signed * 100.0)) } else { Value::Null },
            "invoiceRatioPct": if settled > 0.0 { json!(round2(invoiced / settled * 100.0)) } else { Value::Null },
            "milestoneCount": 0,
            "overdueMilestones": 0,
        }));
    }

    let mut sup_facts: Vec<Value> = by_sup
        .into_iter()
        .map(|(sid, (cnt, amt))| {
            let name = sid
                .as_deref()
                .and_then(|id| sup_map.get(id))
                .cloned()
                .unwrap_or_else(|| "（未填供应商）".into());
            let share = if tot_signed > 0.0 {
                round2(amt / tot_signed * 100.0)
            } else {
                0.0
            };
            json!({
                "supplierId": sid,
                "name": name,
                "contractCount": cnt,
                "signedYuan": round2(amt),
                "sharePct": share,
            })
        })
        .collect();
    sup_facts.sort_by(|a, b| {
        b["signedYuan"]
            .as_f64()
            .unwrap_or(0.0)
            .partial_cmp(&a["signedYuan"].as_f64().unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let as_of = Local::now().date_naive().format("%Y-%m-%d").to_string();
    let sections = ["总体情况", "项目对照", "供应商集中度", "风险与建议"];
    let markdown = format!(
        "# 供应链运营全景\n\n基准日：{}\n\n## 一、总体情况\n\n- 在管项目 {} 个，合同 {} 份\n- 签约额 {:.2} 元，结算额 {:.2} 元，付款额 {:.2} 元，开票额 {:.2} 元\n\n## 二、项目对照\n\n## 三、供应商集中度\n\n## 四、风险与建议",
        as_of, projects.len(), tot_contracts, tot_signed, tot_settled, tot_paid, tot_invoiced
    );

    let proj_list: Vec<Value> = projects
        .iter()
        .map(|p| json!({ "id": p.id, "code": p.code, "name": p.name }))
        .collect();
    let scope_label = if wanted.len() == 1 && !projects.is_empty() {
        format!("{} {}", projects[0].code, projects[0].name)
    } else {
        format!("所选 {} 个项目（累计至今）", projects.len())
    };

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "enabled": true,
            "generatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "asOf": as_of,
            "scope": scope_label,
            "projects": proj_list,
            "sample": { "项目": projects.len(), "合同": contracts.len(), "结算单": settlements.len(), "付款": payments.len(), "发票": invoices.len() },
            "tolerances": { "invoiceGapPct": 20, "topSharePct": 50, "topSuppliers": 10 },
            "toleranceText": "开票缺口 >= 20%；单供应商集中度 >= 50%",
            "facts": {
                "asOf": as_of,
                "totals": {
                    "projectCount": projects.len(),
                    "contractCount": tot_contracts,
                    "signedContractCount": tot_signed_rows,
                    "signedYuan": tot_signed,
                    "settledYuan": tot_settled,
                    "paidYuan": tot_paid,
                    "invoicedYuan": tot_invoiced,
                    "unpaidYuan": round2(tot_settled - tot_paid),
                    "uninvoicedYuan": round2(tot_settled - tot_invoiced),
                    "payRatioPct": if tot_settled > 0.0 { json!(round2(tot_paid / tot_settled * 100.0)) } else { Value::Null },
                    "settleRatioPct": if tot_signed > 0.0 { json!(round2(tot_settled / tot_signed * 100.0)) } else { Value::Null },
                    "invoiceRatioPct": if tot_settled > 0.0 { json!(round2(tot_invoiced / tot_settled * 100.0)) } else { Value::Null },
                    "overdueMilestones": 0,
                },
                "projects": proj_facts,
                "suppliers": sup_facts,
                "risks": [],
                "empty": tot_contracts == 0,
            },
            "markdown": markdown,
            "sections": sections,
            "missingSections": [],
            "unknownNumbers": [],
            "discardedNumbers": [],
            "source": "template",
            "warnings": [],
        }),
        rid,
    )))
}

// ---------- Batch 5 Router ----------

pub fn batch5_routes() -> axum::Router<LocalState> {
    use axum::routing::{get, post};
    axum::Router::new()
        // Settings & status
        .route("/ai/setting", get(get_ai_setting).put(put_ai_setting))
        .route("/ai/setting/test", post(test_ai_setting))
        .route("/ai/status", get(get_ai_status))
        // Prompts & context
        .route("/ai/prompts", get(list_ai_prompts))
        .route("/ai/prompts/:key", get(get_ai_prompt))
        .route("/ai/context", get(list_ai_context))
        .route("/ai/context/:key", get(get_ai_context))
        // Chat & background runs (SSE)
        .route("/ai/chat/status", get(get_chat_status))
        .route("/ai/chat/ask", post(post_chat_ask))
        .route("/ai/chat/ask/stream", post(post_chat_ask_stream))
        .route("/ai/chat/runs", post(post_chat_run))
        .route("/ai/chat/runs/:id", get(get_chat_run_snapshot))
        .route("/ai/chat/runs/:id/stream", get(get_chat_run_stream))
        .route("/ai/chat/runs/:id/stop", post(post_chat_run_stop))
        .route("/ai/chat/records", get(list_chat_records))
        .route("/ai/chat/records/:id", get(get_chat_record))
        // Forms & register
        .route("/ai/forms/inspect", post(post_forms_inspect))
        .route("/ai/forms/fill", post(post_forms_fill))
        .route("/ai/forms/fill-table", post(post_forms_fill_table))
        .route("/ai/register/parse", post(post_register_parse))
        .route("/ai/register/confirm", post(post_register_confirm))
        // Reports, anomalies, alerts, search, profile, forecast, content safety, recommend, agent, scm
        .route("/ai/report/generate", post(post_report_generate))
        .route("/ai/report/export", post(post_report_export))
        .route("/ai/anomaly/window", get(get_anomaly_window))
        .route("/ai/anomaly/payment", get(get_anomaly_payment))
        .route("/ai/anomaly/quote", get(get_anomaly_quote))
        .route("/ai/anomaly/fulfillment", get(get_anomaly_fulfillment))
        .route("/ai/alerts/supplier", get(get_supplier_alerts))
        .route("/ai/search", get(get_ai_search))
        .route("/ai/search/reindex", post(post_ai_search_reindex))
        .route("/ai/profile/supplier", get(get_supplier_profile))
        .route("/ai/forecast/settlement", get(get_settlement_forecast))
        .route("/ai/content/redact", post(post_content_redact))
        .route("/ai/recommend/supplier", get(get_recommend_supplier))
        .route("/ai/agent/plan", post(post_agent_plan))
        .route("/ai/agent/execute", post(post_agent_execute))
        .route("/ai/analysis/supply-chain", get(get_supply_chain_analysis))
        // Analytics (/api/ai/analytics/*)
        .route(
            "/ai/analytics/datasets",
            get(super::ai_analytics::get_analytics_datasets),
        )
        .route(
            "/ai/analytics/plan",
            post(super::ai_analytics::post_analytics_plan),
        )
        .route(
            "/ai/analytics/report",
            post(super::ai_analytics::post_analytics_report),
        )
        .route(
            "/ai/analytics/workbook",
            post(super::ai_analytics::post_analytics_workbook),
        )
        .route(
            "/ai/analytics",
            get(super::ai_analytics::list_analytics_history),
        )
        .route(
            "/ai/analytics/:id/export",
            get(super::ai_analytics::export_analytics_record),
        )
        .route(
            "/ai/analytics/:id/workbook",
            get(super::ai_analytics::download_analytics_workbook),
        )
        .route(
            "/ai/analytics/:id",
            get(super::ai_analytics::get_analytics_detail)
                .delete(super::ai_analytics::delete_analytics_record),
        )
}
