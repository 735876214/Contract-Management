use super::*;

// ---------- HTTP Handlers (/api/ai/analytics/*) ----------

pub async fn get_analytics_datasets(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    if let Some(scope) = query.get("scope").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if !matches!(scope, "current" | "selected" | "all") {
            return Err(ApiError::bad_request(format!("未知的 scope：{}", scope), rid));
        }
    }
    Ok(Json(ApiResponse::ok_with_request_id(
        list_datasets_payload(&auth),
        rid,
    )))
}

pub async fn post_analytics_plan(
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
    let (plan, _) = run_analytics_plan(&state.store, &auth, &project_id, &body, true, true, rid.clone()).await?;
    Ok(Json(ApiResponse::ok_with_request_id(plan, rid)))
}

pub async fn post_analytics_report(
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

    let cfg = state
        .store
        .ai_resolve_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    let wants_narrative =
        cfg.enabled && body.get("narrative").and_then(|v| v.as_bool()) != Some(false);

    let (plan, projects) =
        run_analytics_plan(&state.store, &auth, &project_id, &body, true, false, rid.clone()).await?;
    let preset = plan["intent"]["period"]["preset"]
        .as_str()
        .unwrap_or("this_month");
    let p_from = plan["intent"]["period"]["from"].as_str();
    let p_to = plan["intent"]["period"]["to"].as_str();
    let range = resolve_preset_period(preset, Local::now().date_naive(), p_from, p_to)
        .ok_or_else(|| {
            ApiError::bad_request(
                "期间无法解析：自定义期间需要合法的开始与结束日期",
                rid.clone(),
            )
        })?;
    let cmp_mode = plan["intent"]["compare"].as_str().unwrap_or("none");
    let cmp_range = compare_range(&range, cmp_mode);
    let (facts, scope_label, period_label) =
        collect_analytics_facts(&state.store, &plan, &projects, &range, cmp_range.as_ref(), rid.clone()).await?;

    let mut markdown = analytics_facts_to_markdown(&facts, None, &[]);
    let mut warnings: Vec<String> = facts["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let mut discarded_numbers: Vec<String> = Vec::new();
    let mut report_source = "template";
    let mut usage: Option<LlmUsage> = None;

    if wants_narrative && quota_consume(&auth.user_id, cfg.hourly_limit_per_user).is_ok() {
        let sys = "你是企业经营分析报告撰写助手。输出严格 JSON 对象：{ \"sections\": { \"overview\": \"...\" }, \"advice\": [\"...\"] }。所有数字必须严格来自事实清单。";
        let usr = format!(
            "事实清单：\n{}\n补充要求：{}",
            analytics_facts_to_markdown(&facts, None, &[]),
            body.get("notes").and_then(|v| v.as_str()).unwrap_or("无")
        );
        let opts = LlmOptions {
            base_url: cfg.base_url.clone(),
            api_key: cfg.api_key.clone(),
            model: ai_model_for(&cfg, "report"),
            timeout_ms: cfg.timeout_ms.max(90_000),
            temperature: Some(0.3),
            max_tokens: Some(cfg.max_tokens),
        };
        match chat_json(&opts, &[LlmMessage::system(sys), LlmMessage::user(usr)], true).await {
            Ok((Some(v), _, u)) => {
                usage = Some(u);
                let mut nar_map = HashMap::new();
                if let Some(secs) = v.get("sections").and_then(|s| s.as_object()) {
                    for (k, val) in secs {
                        if let Some(s) = val.as_str().map(|x| x.trim()).filter(|x| !x.is_empty()) {
                            nar_map.insert(k.clone(), s.to_string());
                        }
                    }
                }
                let advice: Vec<String> = v
                    .get("advice")
                    .and_then(|a| a.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                            .filter(|s| !s.is_empty())
                            .take(6)
                            .collect()
                    })
                    .unwrap_or_default();
                let combined: String = nar_map
                    .values()
                    .cloned()
                    .chain(advice.iter().cloned())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !combined.trim().is_empty() {
                    let mut allowed = analytics_fact_numbers(&facts);
                    allowed.extend(numbers_in_text(body.get("notes").and_then(|x| x.as_str())));
                    let unk = audit_numbers(&combined, &allowed, &[]);
                    if unk.is_empty() {
                        markdown = analytics_facts_to_markdown(&facts, Some(&nar_map), &advice);
                        report_source = "llm";
                    } else {
                        quota_refund(&auth.user_id);
                        discarded_numbers = unk;
                        warnings.push("模型叙述包含无法对账的数字，已整段丢弃，改用确定性报告".into());
                    }
                } else {
                    quota_refund(&auth.user_id);
                }
            }
            _ => {
                quota_refund(&auth.user_id);
                warnings.push("AI 叙述失败，已输出确定性报告".into());
            }
        }
    }

    let kind_label = match plan["intent"]["reportKind"].as_str().unwrap_or("custom") {
        "monthly" => "月度经营简报",
        "project" => "项目履约简报",
        "brief" => "领导简报",
        "comparison" => "对比简报",
        _ => "经营数据报告",
    };
    let title: String = body
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{} {} {}", scope_label, period_label, kind_label))
        .chars()
        .take(60)
        .collect();

    let ds_keys: Vec<String> = plan["intent"]["datasets"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();

    let report = AiAnalyticsReport {
        id: Uuid::new_v4().to_string(),
        project_id: project_id.clone(),
        created_by: Some(auth.user_id.clone()),
        created_by_name: Some(auth.username.clone()),
        title: title.clone(),
        raw_text: body.get("text").and_then(|v| v.as_str()).map(|s| s.to_string()),
        intent_json: Some(plan["intent"].clone()),
        scope_json: Some(facts["scope"].clone()),
        dataset_keys: ds_keys.clone(),
        facts_json: Some(facts.clone()),
        warnings_json: Some(json!(warnings)),
        unknown_numbers_json: Some(json!([])),
        discarded_numbers_json: Some(json!(discarded_numbers)),
        scope_mode: plan["intent"]["scope"]["mode"].as_str().map(|s| s.to_string()),
        project_count: projects.len() as i64,
        period_from: range.from.map(|d| format!("{}T00:00:00.000Z", d.format("%Y-%m-%d"))),
        period_to: Some(format!("{}T23:59:59.999Z", range.to.format("%Y-%m-%d"))),
        period_label: Some(period_label.clone()),
        compare_mode: Some(cmp_mode.to_string()),
        narrative: report_source == "llm",
        source: Some(report_source.to_string()),
        answer_mode: "report".into(),
        markdown: Some(markdown.clone()),
        has_report: true,
        workbook_key: None,
        workbook_name: None,
        workbook_size: None,
        has_workbook: false,
        version: 0,
        created_at: String::new(),
        updated_at: String::new(),
    };
    let mut persisted = true;
    let saved_id = match state
        .store
        .insert_analytics_report(
            &report,
            range.from.map(date_to_epoch_ms_start),
            Some(date_to_epoch_ms_end(range.to)),
        )
        .await
    {
        Ok(r) => Some(r.id),
        Err(_) => {
            persisted = false;
            None
        }
    };

    let mut sections_out = Vec::new();
    let mut seen_sec = HashSet::new();
    if let Some(arr) = facts["datasets"].as_array() {
        for d in arr {
            if let Some(sid) = d["section"].as_str() {
                if seen_sec.insert(sid.to_string()) {
                    sections_out.push(json!({ "id": sid, "title": section_title(sid) }));
                }
            }
        }
    }

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "id": saved_id,
            "persisted": persisted,
            "title": title,
            "intent": plan["intent"],
            "scope": facts["scope"],
            "period": facts["period"],
            "compareMode": facts["compareMode"],
            "comparePeriod": facts["comparePeriod"],
            "sections": sections_out,
            "markdown": markdown,
            "facts": facts,
            "unknownNumbers": [],
            "discardedNumbers": discarded_numbers,
            "warnings": warnings,
            "source": report_source,
            "usage": usage,
            "factNumbers": analytics_fact_numbers(&facts),
        }),
        rid,
    )))
}

pub async fn post_analytics_workbook(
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

    if let Some(report_id) = body
        .get("reportId")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let row = state
            .store
            .get_analytics_report(report_id)
            .await
            .map_err(|e| ApiError::from_domain(e, rid.clone()))?
            .ok_or_else(|| ApiError::not_found("记录不存在", rid.clone()))?;
        if !auth.is_super_admin && row.created_by.as_deref() != Some(&auth.user_id) {
            return Err(ApiError::not_found("记录不存在", rid));
        }
        let facts = row
            .facts_json
            .clone()
            .ok_or_else(|| ApiError::bad_request("该记录没有可用的事实快照，请重新生成报告", rid.clone()))?;
        let sheets = build_workbook_sheets(&facts);
        let sheet_names: Vec<String> = sheets.iter().map(|s| s.name.clone()).collect();
        let bytes = write_xlsx_analytics(&sheets).map_err(|e| ApiError::internal(e, rid.clone()))?;
        let file_name = format!(
            "{}.xlsx",
            row.title
                .replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_")
        );
        let month = chrono::Utc::now().format("%Y-%m").to_string();
        let storage_key = format!(
            "p/{}/ai-analytics/{}-{}.xlsx",
            row.project_id,
            month,
            &Uuid::new_v4().simple().to_string()[..8]
        );
        let abs = safe_join(&state.store.files_dir, &storage_key)
            .ok_or_else(|| ApiError::internal("非法存储路径", rid.clone()))?;
        if let Some(parent) = abs.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
        }
        tokio::fs::write(&abs, &bytes)
            .await
            .map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
        let _ = state
            .store
            .insert_file(&FileRecord {
                storage_key: storage_key.clone(),
                project_id: Some(row.project_id.clone()),
                file_name: file_name.clone(),
                size: bytes.len() as i64,
                content_type: Some(
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into(),
                ),
                local_path: storage_key.clone(),
                s3_etag: None,
                sync_state: "LOCAL_ONLY".into(),
            })
            .await;
        state
            .store
            .attach_analytics_workbook(report_id, &storage_key, &file_name, bytes.len() as i64)
            .await
            .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({
                "id": report_id,
                "fileName": file_name,
                "size": bytes.len(),
                "sheets": sheet_names,
                "warnings": row.warnings_json.unwrap_or_else(|| json!([])),
                "reportId": report_id,
            }),
            rid,
        )));
    }

    let (plan, projects) =
        run_analytics_plan(&state.store, &auth, &project_id, &body, false, false, rid.clone()).await?;
    let preset = plan["intent"]["period"]["preset"]
        .as_str()
        .unwrap_or("this_month");
    let p_from = plan["intent"]["period"]["from"].as_str();
    let p_to = plan["intent"]["period"]["to"].as_str();
    let range = resolve_preset_period(preset, Local::now().date_naive(), p_from, p_to)
        .ok_or_else(|| ApiError::bad_request("期间无法解析", rid.clone()))?;
    let cmp_mode = plan["intent"]["compare"].as_str().unwrap_or("none");
    let cmp_range = compare_range(&range, cmp_mode);
    let (facts, scope_label, period_label) =
        collect_analytics_facts(&state.store, &plan, &projects, &range, cmp_range.as_ref(), rid.clone()).await?;

    let title: String = body
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{} {} 经营数据报告", scope_label, period_label))
        .chars()
        .take(60)
        .collect();

    let sheets = build_workbook_sheets(&facts);
    let sheet_names: Vec<String> = sheets.iter().map(|s| s.name.clone()).collect();
    let bytes = write_xlsx_analytics(&sheets).map_err(|e| ApiError::internal(e, rid.clone()))?;
    let file_name = format!(
        "{}.xlsx",
        title.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_")
    );
    let month = chrono::Utc::now().format("%Y-%m").to_string();
    let storage_key = format!(
        "p/{}/ai-analytics/{}-{}.xlsx",
        project_id,
        month,
        &Uuid::new_v4().simple().to_string()[..8]
    );
    let abs = safe_join(&state.store.files_dir, &storage_key)
        .ok_or_else(|| ApiError::internal("非法存储路径", rid.clone()))?;
    if let Some(parent) = abs.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    }
    tokio::fs::write(&abs, &bytes)
        .await
        .map_err(|e| ApiError::internal(e.to_string(), rid.clone()))?;
    let _ = state
        .store
        .insert_file(&FileRecord {
            storage_key: storage_key.clone(),
            project_id: Some(project_id.clone()),
            file_name: file_name.clone(),
            size: bytes.len() as i64,
            content_type: Some(
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into(),
            ),
            local_path: storage_key.clone(),
            s3_etag: None,
            sync_state: "LOCAL_ONLY".into(),
        })
        .await;

    let ds_keys: Vec<String> = plan["intent"]["datasets"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();

    let report = AiAnalyticsReport {
        id: Uuid::new_v4().to_string(),
        project_id: project_id.clone(),
        created_by: Some(auth.user_id.clone()),
        created_by_name: Some(auth.username.clone()),
        title,
        raw_text: body.get("text").and_then(|v| v.as_str()).map(|s| s.to_string()),
        intent_json: Some(plan["intent"].clone()),
        scope_json: Some(facts["scope"].clone()),
        dataset_keys: ds_keys,
        facts_json: Some(facts.clone()),
        warnings_json: Some(facts["warnings"].clone()),
        unknown_numbers_json: Some(json!([])),
        discarded_numbers_json: Some(json!([])),
        scope_mode: plan["intent"]["scope"]["mode"].as_str().map(|s| s.to_string()),
        project_count: projects.len() as i64,
        period_from: range.from.map(|d| format!("{}T00:00:00.000Z", d.format("%Y-%m-%d"))),
        period_to: Some(format!("{}T23:59:59.999Z", range.to.format("%Y-%m-%d"))),
        period_label: Some(period_label),
        compare_mode: Some(cmp_mode.to_string()),
        narrative: false,
        source: Some("template".into()),
        answer_mode: "report".into(),
        markdown: None,
        has_report: false,
        workbook_key: Some(storage_key),
        workbook_name: Some(file_name.clone()),
        workbook_size: Some(bytes.len() as i64),
        has_workbook: true,
        version: 0,
        created_at: String::new(),
        updated_at: String::new(),
    };
    let saved = state
        .store
        .insert_analytics_report(
            &report,
            range.from.map(date_to_epoch_ms_start),
            Some(date_to_epoch_ms_end(range.to)),
        )
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "id": saved.id,
            "fileName": file_name,
            "size": bytes.len(),
            "sheets": sheet_names,
            "warnings": facts["warnings"],
            "reportId": Value::Null,
        }),
        rid,
    )))
}

pub async fn list_analytics_history(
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
    let from_ms = query
        .get("from")
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
        .map(date_to_epoch_ms_start);
    let to_ms = query
        .get("to")
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
        .map(date_to_epoch_ms_end);

    let filter = AiAnalyticsListFilter {
        created_by: Some(auth.user_id.clone()),
        see_all,
        project_id: query.get("projectId").cloned().filter(|s| !s.is_empty()),
        has: query.get("has").cloned().filter(|s| !s.is_empty()),
        answer_mode: query.get("answerMode").cloned().filter(|s| !s.is_empty()),
        keyword: query.get("keyword").cloned().filter(|s| !s.is_empty()),
        from_ms,
        to_ms,
        page: page.page,
        page_size: page.page_size,
    };
    let (list, total) = state
        .store
        .list_analytics_reports(&filter)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    Ok(Json(ApiResponse::ok_with_request_id(
        json!({
            "list": list,
            "total": total,
            "page": page.page,
            "pageSize": page.page_size,
        }),
        rid,
    )))
}

pub(super) fn check_report_access(row: &AiAnalyticsReport, auth: &AuthUser, rid: Option<String>) -> Result<(), ApiError> {
    if !auth.is_super_admin && row.created_by.as_deref() != Some(&auth.user_id) {
        return Err(ApiError::not_found("记录不存在", rid));
    }
    for k in &row.dataset_keys {
        if let Some(def) = dataset_by_key(k) {
            if !auth.has_permission(def.permission) {
                return Err(ApiError::not_found("记录不存在", rid));
            }
        }
    }
    Ok(())
}

pub async fn get_analytics_detail(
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
    check_report_access(&row, &auth, rid.clone())?;
    Ok(Json(ApiResponse::ok_with_request_id(row, rid)))
}

pub async fn export_analytics_record(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let row = state
        .store
        .get_analytics_report(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("记录不存在", rid.clone()))?;
    check_report_access(&row, &auth, rid.clone())?;

    let md = row
        .markdown
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::not_found("该记录没有报告正文，无法导出", rid.clone()))?;
    let is_pdf = query
        .get("format")
        .map(|s| s.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false);
    let lines: Vec<String> = md.lines().map(|l| l.to_string()).collect();
    let (bytes, ext, ct) = if is_pdf {
        (write_simple_pdf(&row.title, &lines), "pdf", "application/pdf")
    } else {
        let doc = write_docx_from_text(&row.title, &lines)
            .map_err(|e| ApiError::internal(e, rid.clone()))?;
        (
            doc,
            "docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        )
    };
    let safe_title = row
        .title
        .replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_");
    let file_name = format!("{}.{}", safe_title, ext);
    build_download_response(bytes, &file_name, ct, &[])
}

pub async fn download_analytics_workbook(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::GET).await?;
    require_permission(&auth, &["ai:view"], rid.clone())?;
    let row = state
        .store
        .get_analytics_report(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("记录不存在", rid.clone()))?;
    check_report_access(&row, &auth, rid.clone())?;

    let key = row
        .workbook_key
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::not_found("该记录没有表格文件", rid.clone()))?;
    let abs = safe_join(&state.store.files_dir, key)
        .ok_or_else(|| ApiError::bad_request("非法存储键", rid.clone()))?;
    let bytes = tokio::fs::read(&abs)
        .await
        .map_err(|_| ApiError::not_found("表格文件不存在或已被清理", rid.clone()))?;
    let fname = row
        .workbook_name
        .as_deref()
        .unwrap_or("analytics.xlsx");
    build_download_response(
        bytes,
        fname,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        &[],
    )
}

pub async fn delete_analytics_record(
    State(state): State<LocalState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ApiResponse<Value>>, ApiError> {
    let rid = request_id_from_headers(&headers);
    let auth = authenticate_local(&state.store, &headers, &Method::DELETE).await?;
    require_permission(&auth, &["ai:use"], rid.clone())?;
    let row = state
        .store
        .get_analytics_report(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?
        .ok_or_else(|| ApiError::not_found("记录不存在", rid.clone()))?;
    if !auth.is_super_admin && row.created_by.as_deref() != Some(&auth.user_id) {
        return Err(ApiError::not_found("记录不存在", rid));
    }
    state
        .store
        .delete_analytics_report(&id)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    Ok(Json(ApiResponse::ok_with_request_id(
        json!({ "id": id, "deleted": true }),
        rid,
    )))
}

pub fn build_download_response(
    bytes: Vec<u8>,
    file_name: &str,
    content_type: &str,
    extra_headers: &[(&str, String)],
) -> Result<Response, ApiError> {
    let mut res = Response::new(Body::from(bytes));
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    let encoded_name = percent_encode_filename(file_name);
    if let Ok(cd) = HeaderValue::from_str(&format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        file_name.replace('"', "_"),
        encoded_name
    )) {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
    }
    let mut expose = vec!["Content-Disposition".to_string()];
    for (k, v) in extra_headers {
        if let (Ok(hn), Ok(hv)) = (
            header::HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            res.headers_mut().insert(hn, hv);
            expose.push((*k).to_string());
        }
    }
    if let Ok(hv) = HeaderValue::from_str(&expose.join(", ")) {
        res.headers_mut()
            .insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, hv);
    }
    Ok(res)
}

pub(super) fn percent_encode_filename(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn chat_run_sse_frame(event: &str, data: &Value) -> String {
    format!("event: {}\ndata: {}\n\n", event, data)
}
