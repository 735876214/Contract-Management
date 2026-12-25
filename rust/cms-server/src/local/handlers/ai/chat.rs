use super::*;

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
        let mut last_ping = std::time::Instant::now();
        loop {
            let events = get_run_events_from(&id, from).await;
            for ev in events {
                let frame = chat_run_sse_frame(&ev.event, &ev.data);
                if tx.send(Ok(Bytes::from(frame))).is_err() {
                    return;
                }
                last_event = ev.event;
                last_ping = std::time::Instant::now();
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
            if last_ping.elapsed() >= std::time::Duration::from_secs(15) {
                if tx.send(Ok(Bytes::from(": ping\n\n"))).is_err() {
                    return;
                }
                last_ping = std::time::Instant::now();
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

