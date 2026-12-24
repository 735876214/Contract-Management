use super::*;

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

    let range = crate::local::handlers::ai_analytics::DayRange {
        from: Some(from_d),
        to: to_d,
    };
    let cmp = crate::local::handlers::ai_analytics::compare_range(&range, "mom")
        .ok_or_else(|| ApiError::bad_request("无法计算环比区间", rid.clone()))?;
    let plan_body = json!({ "scope": { "mode": "current" }, "period": { "preset": "custom", "from": from_d.format("%Y-%m-%d").to_string(), "to": to_d.format("%Y-%m-%d").to_string() } });
    let (plan, projects) =
        run_analytics_plan(&state.store, &auth, &project_id, &plan_body, false, false, rid.clone()).await?;
    let (facts, _, _) =
        crate::local::handlers::ai_analytics::collect_analytics_facts(&state.store, &plan, &projects, &range, Some(&cmp), rid.clone())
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
    let facts_md = crate::local::handlers::ai_analytics::analytics_facts_to_markdown(&facts, None, &[]);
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
    let unknown_numbers = crate::local::handlers::ai_analytics::audit_numbers(&markdown, &allowed, &[]);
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
            "comparePeriod": { "from": cmp.from.map(|d| d.format("%Y-%m-%d").to_string()), "to": cmp.to.format("%Y-%m-%d").to_string(), "label": crate::local::handlers::ai_analytics::range_label(&cmp) },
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

