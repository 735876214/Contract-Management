use super::*;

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
    let enabled = state
        .store
        .get_ai_sys_param("ai.anomaly.enabled")
        .await
        .ok()
        .flatten()
        .map(|s| !matches!(s.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"))
        .unwrap_or(true);
    if !enabled {
        return Ok(Json(ApiResponse::ok_with_request_id(
            json!({
                "enabled": false,
                "generatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                "summary": { "total": 0, "high": 0, "medium": 0, "byCode": {} },
                "findings": [],
                "notEvaluated": [],
                "narrative": { "conclusion": "结算异常预警已在系统参数中关闭。", "actions": [], "source": "template", "unknownNumbers": [] },
                "warnings": [],
            }),
            rid,
        )));
    }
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

    // R4: 票款不一致（累计有效发票 > 累计结算 + 1.0）
    let mut invoiced_by_c: HashMap<&str, f64> = HashMap::new();
    for inv in &invoices {
        if matches!(inv.status_code.as_deref(), Some("CANCELLED") | Some("RED")) {
            continue;
        }
        if let (Some(cid), Some(amt)) = (&inv.contract_id, inv.amount_with_tax) {
            *invoiced_by_c.entry(cid.as_str()).or_insert(0.0) += amt;
        }
    }
    for (cid, inv_amt) in &invoiced_by_c {
        let settled_amt = settled_by_c.get(cid).copied().unwrap_or(0.0);
        if *inv_amt > settled_amt + 1.0 {
            medium += 1;
            *by_code.entry("R4_INVOICE_MISMATCH".into()).or_insert(0) += 1;
            findings.push(json!({
                "code": "R4_INVOICE_MISMATCH",
                "level": "MEDIUM",
                "entity": "contract",
                "entityId": cid,
                "title": format!("合同 {} 累计开票金额超出累计结算金额", cid),
                "facts": { "累计开票": format!("{:.2}", inv_amt), "累计结算": format!("{:.2}", settled_amt) },
                "amountDiff": format!("{:.2}", inv_amt - settled_amt),
            }));
        }
    }

    // R3: 无有效合同付款（contract_id 为空或不在本项目有效非草稿合同中）
    for p in &payments {
        if matches!(p.status_code.as_deref(), Some("FAILED") | Some("REFUNDED")) {
            continue;
        }
        let missing_or_invalid = match p.contract_id.as_deref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            None => true,
            Some(cid) => !con_map.contains_key(cid),
        };
        if missing_or_invalid {
            high += 1;
            *by_code.entry("R3_PAY_WITHOUT_CONTRACT".into()).or_insert(0) += 1;
            findings.push(json!({
                "code": "R3_PAY_WITHOUT_CONTRACT",
                "level": "HIGH",
                "entity": "payment",
                "entityId": p.id,
                "contractId": p.contract_id,
                "title": "付款记录缺少有效合同关联",
                "facts": { "付款金额": format!("{:.2}", p.amount.unwrap_or(0.0)) },
                "amountDiff": format!("{:.2}", p.amount.unwrap_or(0.0)),
            }));
        }
    }

    // R6: 付款审批手续开累快照与实时台账偏离
    if state.store.table_exists("payment_procedures").await {
        if let Ok(procs) = sqlx::query(
            "SELECT id, code, contract_id, settle_cum_amount, paid_cum_amount FROM payment_procedures WHERE project_id = ? AND deleted = 0",
        )
        .bind(&project_id)
        .fetch_all(&state.store.pool)
        .await
        {
            for pr in procs {
                let pid: String = sqlx::Row::try_get(&pr, "id").unwrap_or_default();
                let pcode: String = sqlx::Row::try_get::<Option<String>, _>(&pr, "code")
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| pid.clone());
                let cid_opt: Option<String> = sqlx::Row::try_get(&pr, "contract_id").ok().flatten();
                let Some(cid) = cid_opt.as_deref().filter(|s| !s.is_empty()) else {
                    continue;
                };
                let snap_s: Option<f64> = sqlx::Row::try_get(&pr, "settle_cum_amount").ok().flatten();
                let snap_p: Option<f64> = sqlx::Row::try_get(&pr, "paid_cum_amount").ok().flatten();
                let real_s = settled_by_c.get(cid).copied().unwrap_or(0.0);
                let real_p = paid_by_c.get(cid).copied().unwrap_or(0.0);
                let diff_s = snap_s.map(|v| (v - real_s).abs()).unwrap_or(0.0);
                let diff_p = snap_p.map(|v| (v - real_p).abs()).unwrap_or(0.0);
                if diff_s > 1.0 || diff_p > 1.0 {
                    medium += 1;
                    *by_code.entry("R6_PROCEDURE_SNAPSHOT_DRIFT".into()).or_insert(0) += 1;
                    findings.push(json!({
                        "code": "R6_PROCEDURE_SNAPSHOT_DRIFT",
                        "level": "MEDIUM",
                        "entity": "payment_procedure",
                        "entityId": pid,
                        "contractId": cid,
                        "title": format!("付款手续 {} 开累金额快照与实时台账不一致", pcode),
                        "facts": { "快照结算": format!("{:.2}", snap_s.unwrap_or(0.0)), "实时结算": format!("{:.2}", real_s), "快照已付": format!("{:.2}", snap_p.unwrap_or(0.0)), "实时已付": format!("{:.2}", real_p) },
                        "amountDiff": format!("{:.2}", diff_s.max(diff_p)),
                    }));
                }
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
            for b in &bidders {
                let bid: String = sqlx::Row::try_get(b, "id").unwrap_or_default();
                let bname: String = sqlx::Row::try_get(b, "bidder_name").unwrap_or_default();
                let f1: Option<f64> = sqlx::Row::try_get(b, "first_pre_tax_total").ok().flatten();
                let f2: Option<f64> = sqlx::Row::try_get(b, "second_pre_tax_total").ok().flatten();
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
            // B6: 中标单位非最低有效报价
            let min_final = bidders
                .iter()
                .filter_map(|b| sqlx::Row::try_get::<Option<f64>, _>(b, "final_pre_tax_total").ok().flatten())
                .filter(|v| *v > 0.0)
                .reduce(f64::min);
            if let Some(min_val) = min_final {
                for b in &bidders {
                    let st_b: Option<String> = sqlx::Row::try_get(b, "status").ok().flatten();
                    let ff: Option<f64> = sqlx::Row::try_get(b, "final_pre_tax_total").ok().flatten();
                    if st_b.as_deref() == Some("WON") {
                        if let Some(fv) = ff {
                            if fv > min_val + 1.0 {
                                medium += 1;
                                *by_code.entry("B6_WINNER_NOT_LOWEST".into()).or_insert(0) += 1;
                                let bid: String = sqlx::Row::try_get(b, "id").unwrap_or_default();
                                let bname: String = sqlx::Row::try_get(b, "bidder_name").unwrap_or_default();
                                findings.push(json!({
                                    "code": "B6_WINNER_NOT_LOWEST",
                                    "level": "MEDIUM",
                                    "entity": "bidder",
                                    "entityId": bid,
                                    "taskId": tid,
                                    "taskNo": tno,
                                    "title": format!("{} 中标报价高于最低有效报价", bname),
                                    "facts": [format!("中标价 {:.2}，最低价 {:.2}", fv, min_val)],
                                    "amountDiff": format!("{:.2}", fv - min_val),
                                }));
                            }
                        }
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

    // C2: 累计结算金额超出合同金额; C3: 累计付款超出累计结算
    let (settlements, _) = state
        .store
        .list_settlements(&project_id, &HashMap::new(), 1, 5000)
        .await
        .unwrap_or_default();
    let payment_rows = sqlx::query(
        "SELECT contract_id, amount, status_code FROM payment_records WHERE project_id = ? AND deleted = 0",
    )
    .bind(&project_id)
    .fetch_all(&state.store.pool)
    .await
    .unwrap_or_default();
    let mut c_settled: HashMap<String, f64> = HashMap::new();
    for s in settlements {
        if s.status_code.as_deref() == Some("DRAFT") {
            continue;
        }
        if let (Some(cid), Some(amt)) = (s.contract_id, s.actual_amount.or(s.amount)) {
            *c_settled.entry(cid).or_default() += amt;
        }
    }
    let mut c_paid: HashMap<String, f64> = HashMap::new();
    for pr in payment_rows {
        let st_p: Option<String> = sqlx::Row::try_get(&pr, "status_code").ok().flatten();
        if matches!(st_p.as_deref(), Some("FAILED") | Some("REFUNDED")) {
            continue;
        }
        let cid_opt: Option<String> = sqlx::Row::try_get(&pr, "contract_id").ok().flatten();
        let amt_opt: Option<f64> = sqlx::Row::try_get(&pr, "amount").ok().flatten();
        if let (Some(cid), Some(amt)) = (cid_opt, amt_opt) {
            *c_paid.entry(cid).or_default() += amt;
        }
    }
    for c in &active_contracts {
        let s_amt = c_settled.get(&c.id).copied().unwrap_or(0.0);
        let p_amt = c_paid.get(&c.id).copied().unwrap_or(0.0);
        if let Some(ca) = c.amount.filter(|v| *v > 0.0) {
            if s_amt > ca + 1.0 {
                high += 1;
                *by_code.entry("C2_SETTLE_EXCEEDS_CONTRACT".into()).or_insert(0) += 1;
                findings.push(json!({
                    "code": "C2_SETTLE_EXCEEDS_CONTRACT",
                    "level": "HIGH",
                    "entity": "contract",
                    "entityId": c.id,
                    "contractId": c.id,
                    "contractCode": c.code.clone().unwrap_or_default(),
                    "contractName": c.name,
                    "title": format!("合同 {} 累计结算金额超出合同金额", c.name),
                    "facts": [format!("合同金额 {:.2}，累计结算 {:.2}", ca, s_amt)],
                    "amountDiff": format!("{:.2}", s_amt - ca),
                }));
            }
        }
        if s_amt > 0.0 && p_amt > s_amt + 1.0 {
            high += 1;
            *by_code.entry("C3_PAYMENT_EXCEEDS_SETTLE".into()).or_insert(0) += 1;
            findings.push(json!({
                "code": "C3_PAYMENT_EXCEEDS_SETTLE",
                "level": "HIGH",
                "entity": "contract",
                "entityId": c.id,
                "contractId": c.id,
                "contractCode": c.code.clone().unwrap_or_default(),
                "contractName": c.name,
                "title": format!("合同 {} 累计付款超出累计结算", c.name),
                "facts": [format!("累计结算 {:.2}，累计付款 {:.2}", s_amt, p_amt)],
                "amountDiff": format!("{:.2}", p_amt - s_amt),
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

