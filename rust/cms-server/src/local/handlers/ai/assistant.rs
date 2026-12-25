use super::*;
use crate::local::store::now_ms;
use sqlx::Row;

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

        let mut p_milestone_count: i64 = 0;
        let mut p_overdue_milestones: i64 = 0;
        let today_ms = Local::now()
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .map(|dt| dt.and_utc().timestamp_millis())
            .unwrap_or_else(now_ms);
        if let Ok(m_rows) = sqlx::query(
            "SELECT f.status, f.plan_date FROM contract_fulfillments f JOIN contracts c ON c.id = f.contract_id WHERE c.project_id = ? AND c.deleted = 0 AND f.deleted = 0",
        )
        .bind(&p.id)
        .fetch_all(&state.store.pool)
        .await
        {
            p_milestone_count = m_rows.len() as i64;
            for mr in m_rows {
                let st: Option<String> = mr.try_get("status").ok().flatten();
                let pd: Option<i64> = mr.try_get("plan_date").ok().flatten();
                if !matches!(st.as_deref(), Some("DONE") | Some("SKIPPED")) {
                    if let Some(pms) = pd {
                        if pms < today_ms {
                            p_overdue_milestones += 1;
                        }
                    }
                }
            }
        }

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
            "milestoneCount": p_milestone_count,
            "overdueMilestones": p_overdue_milestones,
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

    let tot_overdue_milestones: i64 = proj_facts
        .iter()
        .filter_map(|p| p["overdueMilestones"].as_i64())
        .sum();
    let mut risks: Vec<Value> = Vec::new();
    if tot_overdue_milestones > 0 {
        risks.push(json!({
            "code": "OVERDUE_MILESTONES",
            "level": "HIGH",
            "message": format!("共有 {} 个履约里程碑已逾期未完成", tot_overdue_milestones),
        }));
    }
    if tot_settled > 0.0 && (tot_settled - tot_invoiced) / tot_settled * 100.0 >= 20.0 {
        risks.push(json!({
            "code": "INVOICE_GAP",
            "level": "MEDIUM",
            "message": format!("累计未开票缺口 {:.2} 元（超过 20% 阈值）", round2(tot_settled - tot_invoiced)),
        }));
    }
    if let Some(top_sup) = sup_facts.first() {
        let share = top_sup["sharePct"].as_f64().unwrap_or(0.0);
        if share >= 50.0 {
            risks.push(json!({
                "code": "SUPPLIER_CONCENTRATION",
                "level": "MEDIUM",
                "message": format!("单一供应商「{}」签约占比达 {:.2}%", top_sup["name"].as_str().unwrap_or(""), share),
            }));
        }
    }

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
                    "overdueMilestones": tot_overdue_milestones,
                },
                "projects": proj_facts,
                "suppliers": sup_facts,
                "risks": risks,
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

