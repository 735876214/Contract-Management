use super::*;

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

