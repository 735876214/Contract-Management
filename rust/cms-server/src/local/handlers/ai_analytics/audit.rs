use super::*;

// ---------- 数字提取与对账（stripNonData + scanNumbers + auditNumbers） ----------

pub fn strip_non_data(input: &str) -> String {
    let mut s = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
        let prev_alnum = i > 0 && chars[i - 1].is_ascii_alphanumeric();
        // 1. YYYY-MM-DD / YYYY/MM/DD / YYYY.MM.DD (requires two separators and 4-digit year not mid-number)
        if !prev_digit
            && i + 7 < n
            && chars[i].is_ascii_digit()
            && chars[i + 1].is_ascii_digit()
            && chars[i + 2].is_ascii_digit()
            && chars[i + 3].is_ascii_digit()
            && matches!(chars[i + 4], '-' | '/' | '.')
        {
            let mut j = i + 5;
            let m_start = j;
            while j < n && chars[j].is_ascii_digit() && j - m_start < 2 {
                j += 1;
            }
            let m_len = j - m_start;
            if (1..=2).contains(&m_len) && j < n && matches!(chars[j], '-' | '/' | '.') {
                j += 1;
                let d_start = j;
                while j < n && chars[j].is_ascii_digit() && j - d_start < 2 {
                    j += 1;
                }
                let d_len = j - d_start;
                let next_digit = j < n && chars[j].is_ascii_digit();
                if (1..=2).contains(&d_len) && !next_digit {
                    s.push(' ');
                    i = j;
                    continue;
                }
            }
        }
        // 2. 中文日期 2026年10月23日
        if !prev_digit
            && i + 4 < n
            && chars[i].is_ascii_digit()
            && chars[i + 1].is_ascii_digit()
            && chars[i + 2].is_ascii_digit()
            && chars[i + 3].is_ascii_digit()
        {
            let mut j = i + 4;
            while j < n && chars[j].is_whitespace() {
                j += 1;
            }
            if j < n && chars[j] == '年' {
                j += 1;
                while j < n && (chars[j].is_ascii_digit() || chars[j].is_whitespace() || matches!(chars[j], '月' | '日' | '号')) {
                    j += 1;
                }
                s.push(' ');
                i = j;
                continue;
            }
        }
        // 3. 单据编号 XM-2026-003
        if !prev_alnum && chars[i].is_ascii_alphabetic() {
            let mut j = i;
            while j < n && chars[j].is_ascii_alphabetic() && j - i < 12 {
                j += 1;
            }
            if j < n && chars[j] == '-' && j + 1 < n && chars[j + 1].is_ascii_digit() {
                while j < n && (chars[j] == '-' || chars[j].is_ascii_digit()) {
                    j += 1;
                }
                s.push(' ');
                i = j;
                continue;
            }
        }
        // 4. 纯数字年份编号 2026-018
        if !prev_alnum
            && i + 6 <= n
            && ((chars[i] == '1' && chars[i + 1] == '9') || (chars[i] == '2' && chars[i + 1] == '0'))
            && chars[i + 2].is_ascii_digit()
            && chars[i + 3].is_ascii_digit()
            && chars[i + 4] == '-'
            && chars[i + 5].is_ascii_digit()
        {
            let mut j = i + 5;
            while j < n && chars[j].is_ascii_digit() && j - (i + 5) < 4 {
                j += 1;
            }
            let next_alnum = j < n && chars[j].is_ascii_alphanumeric();
            if !next_alnum {
                s.push(' ');
                i = j;
                continue;
            }
        }
        s.push(chars[i]);
        i += 1;
    }

    // 4. 去掉有序列表序号 (`1. ` / `2) `)
    let lines: Vec<String> = s
        .lines()
        .map(|line| {
            let trimmed_start = line.trim_start_matches([' ', '\t']);
            let digits = trimmed_start
                .bytes()
                .take_while(|b| b.is_ascii_digit())
                .count();
            if digits > 0 {
                let after = &trimmed_start[digits..];
                if after.starts_with(". ") || after.starts_with(") ") || after.starts_with(".\t") || after.starts_with(")\t") {
                    return format!(" {}", &after[2..]);
                }
            }
            line.to_string()
        })
        .collect();
    lines.join("\n")
}

#[derive(Debug, Clone)]
pub struct ScannedNumber {
    pub value: f64,
    pub is_pct: bool,
    pub token: String,
}

pub fn scan_numbers(text: &str) -> Vec<ScannedNumber> {
    let cleaned = strip_non_data(text);
    let chars: Vec<char> = cleaned.chars().collect();
    let n = chars.len();
    let mut out = Vec::new();
    let mut i = 0;

    while i < n {
        let prev_alnum = i > 0 && (chars[i - 1].is_ascii_alphanumeric());
        let is_neg = chars[i] == '-' && i + 1 < n && chars[i + 1].is_ascii_digit();
        if !prev_alnum && (chars[i].is_ascii_digit() || is_neg) {
            let start = i;
            if is_neg {
                i += 1;
            }
            while i < n && (chars[i].is_ascii_digit() || chars[i] == ',') {
                i += 1;
            }
            if i < n && chars[i] == '.' && i + 1 < n && chars[i + 1].is_ascii_digit() {
                i += 1;
                while i < n && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let raw_num: String = chars[start..i].iter().collect();
            let mut j = i;
            while j < n && chars[j].is_whitespace() {
                j += 1;
            }
            let has_wan = j < n && chars[j] == '万';
            if has_wan {
                j += 1;
            }
            // 检查非数据单位尾巴
            let mut k = j;
            while k < n && chars[k].is_whitespace() {
                k += 1;
            }
            let tail_char = chars.get(k).copied();
            if matches!(
                tail_char,
                Some('年' | '月' | '日' | '号' | '期' | '章' | '节' | '页')
            ) {
                i = j;
                continue;
            }
            let is_pct = matches!(tail_char, Some('%' | '％'));
            let num_clean = raw_num.replace(',', "");
            if let Ok(mut val) = num_clean.parse::<f64>() {
                if val.is_finite() {
                    if has_wan {
                        val *= 10_000.0;
                    }
                    let token = if has_wan {
                        format!("{}万", raw_num)
                    } else {
                        raw_num
                    };
                    out.push(ScannedNumber {
                        value: val,
                        is_pct,
                        token,
                    });
                }
            }
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

pub fn numbers_in_text(text: Option<&str>) -> Vec<f64> {
    match text {
        Some(t) if !t.is_empty() => scan_numbers(t).into_iter().map(|s| s.value).collect(),
        _ => Vec::new(),
    }
}

pub fn audit_numbers(text: &str, allowed: &[f64], pct_allowed: &[f64]) -> Vec<String> {
    let mut unknown = Vec::new();
    for t in scan_numbers(text) {
        let hit = allowed.iter().any(|&a| (a - t.value).abs() < 0.011)
            || (t.is_pct
                && (allowed.iter().any(|&a| (a.round() - t.value).abs() < 0.51)
                    || pct_allowed.iter().any(|&a| (a - t.value).abs() < 0.011 || (a.round() - t.value).abs() < 0.51)));
        if !hit && !unknown.contains(&t.token) {
            unknown.push(t.token);
            if unknown.len() >= 20 {
                break;
            }
        }
    }
    unknown
}

pub fn analytics_fact_numbers(facts: &Value) -> Vec<f64> {
    let mut out = Vec::new();
    fn collect_nums(v: &Value, out: &mut Vec<f64>) {
        match v {
            Value::Number(n) => {
                if let Some(f) = n.as_f64().filter(|x| x.is_finite()) {
                    out.push(f);
                    if f < 0.0 {
                        out.push(f.abs());
                    }
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    collect_nums(item, out);
                }
            }
            Value::Object(map) => {
                for val in map.values() {
                    collect_nums(val, out);
                }
            }
            _ => {}
        }
    }
    collect_nums(&facts["totals"], &mut out);
    collect_nums(&facts["compareTotals"], &mut out);
    collect_nums(&facts["byProject"], &mut out);
    if let Some(datasets) = facts["datasets"].as_array() {
        for ds in datasets {
            collect_nums(&ds["totalRows"], &mut out);
            collect_nums(&ds["rows"], &mut out);
        }
    }
    if let Some(risks) = facts["risks"].as_array() {
        for r in risks {
            if let Some(t) = r["text"].as_str() {
                out.extend(numbers_in_text(Some(t)));
            }
        }
    }
    out
}

pub fn analytics_facts_to_markdown(
    facts: &Value,
    narratives: Option<&HashMap<String, String>>,
    advice: &[String],
) -> String {
    let mut lines = Vec::new();
    let scope_label = facts["scope"]["label"].as_str().unwrap_or("当前项目");
    let period_label = facts["period"]["label"].as_str().unwrap_or("");
    lines.push(format!("# {} · {}", scope_label, period_label));
    lines.push(String::new());
    lines.push("> 口径：按业务发生日归期（合同签订日 / 结算日 / 付款日 / 开票日 / 进场日）；合同金额按合同链（主合同 + Σ 补充协议增量）；发票排除作废与红冲；未填金额视为未知，不按 0 参与比例。".into());
    lines.push(String::new());
    lines.push("## 一、经营总览".into());
    lines.push(String::new());
    lines.push("| 指标 | 本期 |".into());
    lines.push("| --- | --- |".into());
    let labels = [
        ("projectCount", "项目数", false),
        ("contractCount", "新签合同数", false),
        ("signedYuan", "新签合同金额", true),
        ("settledYuan", "结算金额", true),
        ("paidYuan", "付款金额", true),
        ("invoicedYuan", "开票金额", true),
        ("unpaidYuan", "应付未付", true),
        ("uninvoicedYuan", "已结未开票", true),
        ("dailyReports", "日报条数", false),
    ];
    for (k, lbl, is_money) in labels {
        let v = facts["totals"][k].as_f64().unwrap_or(0.0);
        let vs = if is_money {
            format!("{:.2}", v)
        } else {
            format!("{}", v as i64)
        };
        lines.push(format!("| {} | {} |", lbl, vs));
    }
    lines.push(String::new());
    if let Some(ov) = narratives.and_then(|m| m.get("overview")) {
        lines.push(ov.clone());
        lines.push(String::new());
    }

    lines.push("## 二、项目对照".into());
    lines.push(String::new());
    if let Some(arr) = facts["byProject"].as_array() {
        if arr.is_empty() {
            lines.push("- 无项目数据".into());
        } else {
            lines.push("| 项目 | 新签合同 | 签约额 | 结算额 | 付款额 | 开票额 | 已结未开票 |".into());
            lines.push("| --- | --- | --- | --- | --- | --- | --- |".into());
            for p in arr.iter().take(20) {
                lines.push(format!(
                    "| {} {} | {} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} |",
                    p["code"].as_str().unwrap_or(""),
                    p["name"].as_str().unwrap_or(""),
                    p["contractCount"].as_u64().unwrap_or(0),
                    p["signedYuan"].as_f64().unwrap_or(0.0),
                    p["settledYuan"].as_f64().unwrap_or(0.0),
                    p["paidYuan"].as_f64().unwrap_or(0.0),
                    p["invoicedYuan"].as_f64().unwrap_or(0.0),
                    p["uninvoicedYuan"].as_f64().unwrap_or(0.0),
                ));
            }
        }
    }
    lines.push(String::new());

    if let Some(datasets) = facts["datasets"].as_array() {
        for ds in datasets {
            let lbl = ds["label"].as_str().unwrap_or("");
            let summary = ds["summary"].as_str().unwrap_or("");
            lines.push(format!("### {}", lbl));
            lines.push(String::new());
            lines.push(format!("- {}", summary));
            lines.push(String::new());
        }
    }

    lines.push("## 三、风险与提示".into());
    lines.push(String::new());
    if let Some(risks) = facts["risks"].as_array() {
        for r in risks {
            lines.push(format!("- {}", r["text"].as_str().unwrap_or("")));
        }
    }
    if !advice.is_empty() {
        lines.push(String::new());
        lines.push("## 四、建议".into());
        lines.push(String::new());
        for a in advice {
            lines.push(format!("- {}", a));
        }
    }
    lines.join("\n")
}

// ---------- 工作簿导出 ----------

pub(super) fn build_workbook_sheets(facts: &Value) -> Vec<AnalyticsSheetInput> {
    let mut sheets = Vec::new();
    let label_pairs = [
        ("projectCount", "项目数"),
        ("contractCount", "新签合同数"),
        ("signedYuan", "新签合同金额"),
        ("settledYuan", "结算金额"),
        ("paidYuan", "付款金额"),
        ("invoicedYuan", "开票金额"),
        ("unpaidYuan", "应付未付"),
        ("uninvoicedYuan", "已结未开票"),
        ("overdueYuan", "逾期利息"),
        ("costSavingsYuan", "六项降本创效"),
        ("assetInYuan", "资产进场金额"),
        ("financeCostYuan", "保理费用"),
        ("dailyReports", "日报条数"),
        ("procurementTasks", "采购任务数"),
    ];
    let ov_rows: Vec<Vec<XlsxValue>> = label_pairs
        .iter()
        .map(|(k, lbl)| {
            vec![
                XlsxValue::Text((*lbl).to_string()),
                XlsxValue::Number(facts["totals"][*k].as_f64().unwrap_or(0.0)),
            ]
        })
        .collect();
    sheets.push(AnalyticsSheetInput {
        name: "经营总览".into(),
        columns: vec!["指标".into(), "本期".into()],
        rows: ov_rows,
        note: Some(format!(
            "范围：{}；期间：{}",
            facts["scope"]["label"].as_str().unwrap_or(""),
            facts["period"]["label"].as_str().unwrap_or("")
        )),
    });

    let proj_rows: Vec<Vec<XlsxValue>> = facts["byProject"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|p| {
                    vec![
                        XlsxValue::Text(p["code"].as_str().unwrap_or("").into()),
                        XlsxValue::Text(p["name"].as_str().unwrap_or("").into()),
                        XlsxValue::Number(p["contractCount"].as_f64().unwrap_or(0.0)),
                        XlsxValue::Number(p["signedYuan"].as_f64().unwrap_or(0.0)),
                        XlsxValue::Number(p["settledYuan"].as_f64().unwrap_or(0.0)),
                        XlsxValue::Number(p["paidYuan"].as_f64().unwrap_or(0.0)),
                        XlsxValue::Number(p["invoicedYuan"].as_f64().unwrap_or(0.0)),
                        XlsxValue::Number(p["unpaidYuan"].as_f64().unwrap_or(0.0)),
                        XlsxValue::Number(p["uninvoicedYuan"].as_f64().unwrap_or(0.0)),
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    sheets.push(AnalyticsSheetInput {
        name: "项目对照".into(),
        columns: vec![
            "项目编码".into(),
            "项目名称".into(),
            "新签合同数".into(),
            "签约额".into(),
            "结算额".into(),
            "付款额".into(),
            "开票额".into(),
            "应付未付".into(),
            "已结未开票".into(),
        ],
        rows: proj_rows,
        note: None,
    });

    if let Some(datasets) = facts["datasets"].as_array() {
        for ds in datasets {
            let cols: Vec<String> = ds["columns"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let rows: Vec<Vec<XlsxValue>> = ds["rows"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .take(5000)
                        .map(|r| {
                            cols.iter()
                                .map(|c| match &r[c] {
                                    Value::Number(n) => XlsxValue::Number(n.as_f64().unwrap_or(0.0)),
                                    Value::Bool(b) => XlsxValue::Bool(*b),
                                    Value::String(s) => XlsxValue::Text(s.clone()),
                                    _ => XlsxValue::Text(String::new()),
                                })
                                .collect()
                        })
                        .collect()
                })
                .unwrap_or_default();
            sheets.push(AnalyticsSheetInput {
                name: ds["label"].as_str().unwrap_or("明细").into(),
                columns: cols,
                rows,
                note: None,
            });
        }
    }

    let mut risk_rows = Vec::new();
    if let Some(risks) = facts["risks"].as_array() {
        for r in risks {
            risk_rows.push(vec![
                XlsxValue::Text(r["level"].as_str().unwrap_or("INFO").into()),
                XlsxValue::Text(r["text"].as_str().unwrap_or("").into()),
            ]);
        }
    }
    sheets.push(AnalyticsSheetInput {
        name: "风险与提示".into(),
        columns: vec!["类型".into(), "内容".into()],
        rows: risk_rows,
        note: None,
    });

    sheets
}

// ---------- 问数（Chat Ask / StreamAsk）共用逻辑 ----------

pub async fn execute_analytics_ask<F>(
    store: &LocalStore,
    auth: &AuthUser,
    project_id: &str,
    body: &Value,
    rid: Option<String>,
    mut emit: F,
) -> Result<Value, ApiError>
where
    F: FnMut(&str, Value),
{
    require_permission(auth, &["ai:use"], rid.clone())?;
    let question = body
        .get("text")
        .or_else(|| body.get("question"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if question.is_empty() {
        return Err(ApiError::bad_request("请输入问题", rid));
    }
    if question.chars().count() > 2000 {
        return Err(ApiError::bad_request("问题过长（上限 2000 字）", rid));
    }

    let cfg = store
        .ai_resolve_config()
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
    if !cfg.enabled {
        return Err(ApiError::bad_request(
            "AI 未启用：请先在「系统管理 → AI 信息登记」配置上游地址与密钥",
            rid,
        ));
    }
    quota_consume(&auth.user_id, cfg.hourly_limit_per_user)
        .map_err(|m| ApiError::new(axum::http::StatusCode::TOO_MANY_REQUESTS, 42900, m, rid.clone()))?;

    emit("phase", json!({ "phase": "planning", "message": "解析问题并取数…" }));

    let mut plan_body = body.clone();
    if let Some(obj) = plan_body.as_object_mut() {
        obj.insert("text".into(), json!(question));
        if !obj.contains_key("scope") {
            obj.insert("scope".into(), json!({ "mode": "current" }));
        }
    }
    let (plan, projects) = match run_analytics_plan(store, auth, project_id, &plan_body, true, false, rid.clone()).await {
        Ok(res) => res,
        Err(e) => {
            quota_refund(&auth.user_id);
            return Err(e);
        }
    };

    let preset = plan["intent"]["period"]["preset"].as_str().unwrap_or("this_month");
    let p_from = plan["intent"]["period"]["from"].as_str();
    let p_to = plan["intent"]["period"]["to"].as_str();
    let now = Local::now().date_naive();
    let Some(range) = resolve_preset_period(preset, now, p_from, p_to) else {
        quota_refund(&auth.user_id);
        return Err(ApiError::bad_request(
            "期间无法解析：自定义期间需要合法的开始与结束日期",
            rid,
        ));
    };
    let cmp_mode = plan["intent"]["compare"].as_str().unwrap_or("none");
    let cmp_range = compare_range(&range, cmp_mode);

    let (facts, scope_label, period_label) =
        collect_analytics_facts(store, &plan, &projects, &range, cmp_range.as_ref(), rid.clone()).await?;

    let ds_keys: Vec<String> = plan["intent"]["datasets"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();

    emit(
        "phase",
        json!({
            "phase": "collected",
            "scopeLabel": scope_label,
            "periodLabel": period_label,
            "datasets": ds_keys,
        }),
    );

    let facts_md = analytics_facts_to_markdown(&facts, None, &[]);
    let sys_prompt = "你是企业合同管理系统（CMS）的数据问答助手，用中文回答用户问题。硬性规则：只能引用事实清单里已经出现的数字，禁止任何计算或编造数字。";
    let usr_prompt = format!(
        "【统计范围】{}\n【统计期间】{}\n\n【事实清单】\n{}\n\n【问题】\n{}",
        scope_label, period_label, facts_md, question
    );
    let opts = LlmOptions {
        base_url: cfg.base_url.clone(),
        api_key: cfg.api_key.clone(),
        model: ai_model_for(&cfg, "report"),
        timeout_ms: cfg.timeout_ms.clamp(60_000, 120_000),
        temperature: Some(0.2),
        max_tokens: Some(cfg.max_tokens.min(1200)),
    };

    emit("phase", json!({ "phase": "answering", "round": 1 }));

    let mut warnings: Vec<String> = facts["warnings"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let mut raw_answer = String::new();
    let mut usage: Option<LlmUsage> = None;
    let mut llm_err: Option<String> = None;

    match stream_chat(
        &opts,
        &[LlmMessage::system(sys_prompt), LlmMessage::user(usr_prompt)],
        None,
        |chunk| {
            emit("delta", json!({ "text": chunk }));
        },
    )
    .await
    {
        Ok(res) => {
            raw_answer = res.text;
            usage = res.usage;
        }
        Err(e) => {
            quota_refund(&auth.user_id);
            llm_err = Some(e.message);
        }
    }

    let mut allowed = analytics_fact_numbers(&facts);
    allowed.extend(numbers_in_text(Some(&question)));

    let (answer, accepted, discarded, source) = if let Some(err_msg) = llm_err {
        warnings.push(format!("AI 回答失败：{}", err_msg));
        (
            format!("> AI 回答失败，以下是本期间的事实汇总：{}\n\n{}", err_msg, facts_md),
            false,
            Vec::new(),
            "template",
        )
    } else if raw_answer.trim().is_empty() {
        quota_refund(&auth.user_id);
        warnings.push("模型返回空回答，已改为事实摘要".into());
        (
            format!("> 模型没有给出可用回答，以下是本期间的事实汇总。\n\n{}", facts_md),
            false,
            Vec::new(),
            "template",
        )
    } else {
        let unk = audit_numbers(&raw_answer, &allowed, &[]);
        if !unk.is_empty() {
            quota_refund(&auth.user_id);
            warnings.push(format!("模型回答含 {} 个无法对账的数字，已整段丢弃", unk.len()));
            (
                format!(
                    "> 模型回答包含无法对账的数字（{}），已改为事实汇总。\n\n{}",
                    unk.iter().take(5).cloned().collect::<Vec<_>>().join("、"),
                    facts_md
                ),
                false,
                unk,
                "template",
            )
        } else {
            (raw_answer, true, Vec::new(), "llm")
        }
    };

    emit(
        "final",
        json!({
            "accepted": accepted,
            "answer": answer,
            "discardedNumbers": discarded,
            "warnings": warnings,
            "toolTrace": [],
        }),
    );

    let title: String = question.chars().take(60).collect();
    let report = AiAnalyticsReport {
        id: Uuid::new_v4().to_string(),
        project_id: project_id.to_string(),
        created_by: Some(auth.user_id.clone()),
        created_by_name: Some(auth.username.clone()),
        title,
        raw_text: Some(question.clone()),
        intent_json: Some(plan["intent"].clone()),
        scope_json: Some(facts["scope"].clone()),
        dataset_keys: ds_keys.clone(),
        facts_json: Some(facts.clone()),
        warnings_json: Some(json!(warnings)),
        unknown_numbers_json: Some(json!([])),
        discarded_numbers_json: Some(json!(discarded)),
        scope_mode: plan["intent"]["scope"]["mode"].as_str().map(|s| s.to_string()),
        project_count: projects.len() as i64,
        period_from: range.from.map(|d| format!("{}T00:00:00.000Z", d.format("%Y-%m-%d"))),
        period_to: Some(format!("{}T23:59:59.999Z", range.to.format("%Y-%m-%d"))),
        period_label: Some(period_label.clone()),
        compare_mode: Some(cmp_mode.to_string()),
        narrative: source == "llm",
        source: Some(source.to_string()),
        answer_mode: "chat".into(),
        markdown: Some(answer.clone()),
        has_report: false,
        workbook_key: None,
        workbook_name: None,
        workbook_size: None,
        has_workbook: false,
        version: 0,
        created_at: String::new(),
        updated_at: String::new(),
    };
    let mut persisted = true;
    let saved_id = match store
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

    Ok(json!({
        "id": saved_id,
        "reportId": saved_id,
        "persisted": persisted,
        "title": report.title,
        "question": question,
        "answer": answer,
        "accepted": accepted,
        "unknownNumbers": [],
        "discardedNumbers": discarded,
        "facts": facts,
        "toolTrace": [],
        "scope": facts["scope"],
        "period": facts["period"],
        "scopeLabel": scope_label,
        "periodLabel": period_label,
        "datasetKeys": ds_keys,
        "source": source,
        "usage": usage,
        "warnings": warnings,
        "factNumbers": allowed,
    }))
}

