use super::*;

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

    let table_datasets: Vec<Value> = crate::local::handlers::ai_analytics::AI_DATASETS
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
    let def = crate::local::handlers::ai_analytics::dataset_by_key(dataset_key)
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
    let range = crate::local::handlers::ai_analytics::resolve_preset_period("all", Local::now().date_naive(), None, None)
        .ok_or_else(|| ApiError::bad_request("无法解析统计期间", rid.clone()))?;
    let (facts, _, _) =
        crate::local::handlers::ai_analytics::collect_analytics_facts(&state.store, &plan, &projects, &range, None, rid.clone())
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

