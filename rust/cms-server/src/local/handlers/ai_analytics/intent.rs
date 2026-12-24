use super::*;

// ---------- 意图解析 ----------

const SCOPE_MODES: &[&str] = &["current", "selected", "all"];
const PERIOD_PRESETS: &[&str] = &[
    "this_month",
    "last_month",
    "this_quarter",
    "this_year",
    "last_30_days",
    "last_90_days",
    "ytd",
    "all",
    "custom",
];
const COMPARE_MODES: &[&str] = &["none", "mom", "yoy"];
const REPORT_KINDS: &[&str] = &["monthly", "project", "brief", "custom", "comparison"];
const DETAIL_LEVELS: &[&str] = &["summary", "detail", "both"];

pub(super) fn parse_intent_rules(body: &Value, model_patch: Option<&Value>) -> (Value, Vec<String>, Vec<String>) {
    let mut warnings = Vec::new();
    let mut unknown_datasets = Vec::new();
    let text = body
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .chars()
        .take(2000)
        .collect::<String>();
    let notes = body
        .get("notes")
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(300).collect::<String>())
        .filter(|s| !s.is_empty());

    let mut scope_mode = if ["全部项目", "所有项目", "全公司", "跨项目", "各项目", "横向对比"]
        .iter()
        .any(|w| text.contains(w))
    {
        "all".to_string()
    } else {
        "current".to_string()
    };
    if let Some(m) = model_patch
        .and_then(|p| p.get("scope").and_then(|s| s.get("mode")))
        .and_then(|v| v.as_str())
    {
        if SCOPE_MODES.contains(&m) {
            scope_mode = m.to_string();
        }
    }
    if let Some(m) = body
        .get("scope")
        .and_then(|s| s.get("mode"))
        .and_then(|v| v.as_str())
    {
        if SCOPE_MODES.contains(&m) {
            scope_mode = m.to_string();
        } else {
            warnings.push(format!("忽略未知的范围：{}", m));
        }
    }

    let mut preset = if text.contains("本月") || text.contains("这个月") {
        "this_month"
    } else if text.contains("上月") || text.contains("上个月") {
        "last_month"
    } else if text.contains("本季度") || text.contains("这个季度") {
        "this_quarter"
    } else if text.contains("近30天") || text.contains("最近30天") {
        "last_30_days"
    } else if text.contains("近90天") || text.contains("最近90天") {
        "last_90_days"
    } else if text.contains("年初至今") || text.contains("开年至今") || text.contains("年初以来") {
        "ytd"
    } else if text.contains("今年") || text.contains("本年") || text.contains("本年度") {
        "this_year"
    } else if text.contains("全部") || text.contains("累计至今") || text.contains("历史至今") || text.contains("至今") {
        "all"
    } else {
        "this_month"
    }
    .to_string();

    if let Some(p) = model_patch
        .and_then(|m| m.get("period").and_then(|x| x.get("preset")))
        .and_then(|v| v.as_str())
    {
        if PERIOD_PRESETS.contains(&p) {
            preset = p.to_string();
        }
    }
    if let Some(p) = body
        .get("period")
        .and_then(|x| x.get("preset"))
        .and_then(|v| v.as_str())
    {
        if PERIOD_PRESETS.contains(&p) {
            preset = p.to_string();
        } else {
            warnings.push(format!("忽略未知的期间：{}", p));
        }
    }
    let mut p_from = body
        .get("period")
        .and_then(|x| x.get("from"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let mut p_to = body
        .get("period")
        .and_then(|x| x.get("to"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    if preset == "custom" && (p_from.is_none() || p_to.is_none()) {
        warnings.push("自定义期间缺少开始或结束日期，已回落到本月".into());
        preset = "this_month".into();
        p_from = None;
        p_to = None;
    }

    let mut compare = if text.contains("同比") || text.contains("去年同期") || text.contains("上年同期") {
        "yoy"
    } else {
        "mom"
    }
    .to_string();
    if preset == "all" {
        compare = "none".into();
    }
    if let Some(c) = model_patch.and_then(|m| m.get("compare")).and_then(|v| v.as_str()) {
        if COMPARE_MODES.contains(&c) {
            compare = c.to_string();
        }
    }
    if let Some(c) = body.get("compare").and_then(|v| v.as_str()) {
        if COMPARE_MODES.contains(&c) {
            compare = c.to_string();
        } else {
            warnings.push(format!("忽略未知的对比方式：{}", c));
        }
    }
    if preset == "all" {
        compare = "none".into();
    }

    let mut report_kind = if text.contains("简报") || text.contains("摘要") || text.contains("领导") {
        "brief"
    } else if text.contains("月度") || text.contains("月报") {
        "monthly"
    } else if text.contains("对比") || text.contains("对照") {
        "comparison"
    } else if text.contains("履约") || text.contains("项目汇报") {
        "project"
    } else {
        "custom"
    }
    .to_string();
    if let Some(k) = body.get("reportKind").and_then(|v| v.as_str()) {
        if REPORT_KINDS.contains(&k) {
            report_kind = k.to_string();
        }
    }

    let mut detail = if text.contains("明细和汇总") || text.contains("汇总和明细") {
        "both"
    } else if text.contains("明细") || text.contains("清单") {
        "detail"
    } else {
        "summary"
    }
    .to_string();
    if let Some(d) = body.get("detail").and_then(|v| v.as_str()) {
        if DETAIL_LEVELS.contains(&d) {
            detail = d.to_string();
        }
    }

    // 数据集匹配
    let mut ds_keys: Vec<String> = Vec::new();
    if let Some(arr) = body.get("datasets").and_then(|v| v.as_array()) {
        if !arr.is_empty() {
            for item in arr {
                let k = item.as_str().unwrap_or("").trim();
                if k.is_empty() {
                    continue;
                }
                if dataset_by_key(k).is_some() {
                    if !ds_keys.contains(&k.to_string()) {
                        ds_keys.push(k.to_string());
                    }
                } else {
                    unknown_datasets.push(k.to_string());
                }
            }
        }
    }
    if ds_keys.is_empty() && unknown_datasets.is_empty() {
        if let Some(arr) = model_patch
            .and_then(|m| m.get("datasets"))
            .and_then(|v| v.as_array())
        {
            for item in arr {
                if let Some(k) = item.as_str() {
                    if dataset_by_key(k).is_some() && !ds_keys.contains(&k.to_string()) {
                        ds_keys.push(k.to_string());
                    }
                }
            }
        }
    }
    if ds_keys.is_empty() && unknown_datasets.is_empty() {
        let kw_map: &[(&str, &[&str])] = &[
            ("final_settlement.summary", &["工作总结算", "总结算"]),
            ("settlement.ledger", &["结算台账"]),
            ("settlement.detail", &["结算单清单", "结算明细", "结算单"]),
            ("settlement.summary", &["结算汇总", "结算情况", "结算"]),
            ("contract.change_log", &["合同变更", "变更日志"]),
            ("contract.fulfillment", &["履约进度", "履约"]),
            ("contract.detail", &["合同清单", "合同明细"]),
            ("contract.summary", &["合同汇总", "合同情况", "合同"]),
            ("payment_procedure.records", &["付款手续"]),
            ("payment.records", &["付款"]),
            ("invoice.records", &["发票", "开票"]),
            ("repayment.agreement", &["还款协议", "还款"]),
            ("finance.cost", &["保理", "逾期利息", "资金费用"]),
            ("cost.profit_loss", &["盈亏", "利润", "成本分析"]),
            ("cost.labor_receiving", &["领用汇总", "分包领用"]),
            ("labor.auth", &["分包授权", "授权台账"]),
            ("labor.receiving_doc", &["领用单据", "领用单"]),
            ("procurement.documents", &["采购公告", "采购文件", "价格对比", "采前会", "考察报告", "评标"]),
            ("procurement.result", &["成交", "报价", "定标"]),
            ("procurement.task", &["采购任务", "采购"]),
            ("daily.report", &["总日报", "日报"]),
            ("receipt.order", &["收领单", "到货"]),
            ("asset.flow", &["资产进出场", "进出场", "资产"]),
            ("material.base", &["物资主数据"]),
            ("material.contract", &["合同物资清单", "物资清单"]),
            ("supplier.concentration", &["供应商集中", "供应商结构", "供应商"]),
            ("project.base", &["项目概况", "项目基本情况"]),
        ];
        for (k, words) in kw_map {
            if words.iter().any(|w| text.contains(w)) && !ds_keys.contains(&(*k).to_string()) {
                ds_keys.push((*k).to_string());
            }
        }
    }
    if ds_keys.is_empty() {
        for d in AI_DATASETS {
            if d.default_selected {
                ds_keys.push(d.key.to_string());
            }
        }
    }
    if ds_keys.len() > MAX_DATASETS {
        let trunc = ds_keys.len() - MAX_DATASETS;
        ds_keys.truncate(MAX_DATASETS);
        warnings.push(format!("数据集超过 {} 个，已截断 {} 个", MAX_DATASETS, trunc));
    }

    let period_obj = if preset == "custom" {
        json!({ "preset": preset, "from": p_from, "to": p_to })
    } else {
        json!({ "preset": preset })
    };

    let intent = json!({
        "version": 1,
        "scope": { "mode": scope_mode, "mentions": body.get("scope").and_then(|s| s.get("mentions")) },
        "period": period_obj,
        "datasets": ds_keys,
        "groupBy": "project",
        "detail": detail,
        "focus": body.get("focus").cloned().unwrap_or_else(|| json!([])),
        "outputs": { "report": true, "workbook": text.to_ascii_lowercase().contains("xlsx") || text.contains("表格") || text.contains("工作簿") },
        "reportKind": report_kind,
        "compare": compare,
        "notes": notes,
        "rawText": if text.is_empty() { Value::Null } else { json!(text) },
    });

    (intent, warnings, unknown_datasets)
}

pub async fn run_analytics_plan(
    store: &LocalStore,
    auth: &AuthUser,
    project_id: &str,
    body: &Value,
    use_intent_llm: bool,
    consume_quota_flag: bool,
    rid: Option<String>,
) -> Result<(Value, Vec<ScopedProjectRow>), ApiError> {
    require_permission(auth, &["ai:use"], rid.clone())?;
    let allowed = store
        .load_scoped_projects(Some(&auth.user_id), auth.is_super_admin, None)
        .await
        .map_err(|e| ApiError::from_domain(e, rid.clone()))?;

    let mut warnings: Vec<String> = Vec::new();
    let mut source = "rules";
    let mut model_patch: Option<Value> = None;

    let text = body
        .get("text")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .unwrap_or("");

    if !text.is_empty() && use_intent_llm {
        let cfg = store
            .ai_resolve_config()
            .await
            .map_err(|e| ApiError::from_domain(e, rid.clone()))?;
        if cfg.enabled {
            let mut proceed = true;
            if consume_quota_flag && quota_consume(&auth.user_id, cfg.hourly_limit_per_user).is_err()
            {
                proceed = false;
            }
            if proceed {
                let names: Vec<&str> = allowed.iter().map(|p| p.name.as_str()).collect();
                let sys = "你是企业合同管理系统（CMS）的意图解析器。只输出合法 JSON 对象，字段包含 scope:{mode}, period:{preset}, compare, datasets:[], reportKind, detail。不要输出项目 ID、金额或日期。";
                let usr = format!(
                    "可用项目：{}\n可用数据集：{}\n用户输入：{}",
                    names.join("、"),
                    AI_DATASETS.iter().map(|d| d.key).collect::<Vec<_>>().join(", "),
                    text
                );
                let opts = LlmOptions {
                    base_url: cfg.base_url.clone(),
                    api_key: cfg.api_key.clone(),
                    model: ai_model_for(&cfg, "intent"),
                    timeout_ms: cfg.timeout_ms.min(15_000),
                    temperature: Some(0.0),
                    max_tokens: Some(500),
                };
                match chat_json(&opts, &[LlmMessage::system(sys), LlmMessage::user(usr)], true).await
                {
                    Ok((Some(v), _, _)) => {
                        model_patch = Some(v);
                        source = "llm";
                    }
                    Ok((None, _, _)) => {
                        if consume_quota_flag {
                            quota_refund(&auth.user_id);
                        }
                        warnings.push("AI 意图解析返回非 JSON，已按规则解析".into());
                    }
                    Err(e) => {
                        if consume_quota_flag {
                            quota_refund(&auth.user_id);
                        }
                        warnings.push(format!("AI 意图解析失败，已按规则解析：{}", e.message));
                    }
                }
            }
        }
    }

    let (mut intent, rule_warns, unknown_ds) = parse_intent_rules(body, model_patch.as_ref());
    warnings.extend(rule_warns);

    let scope_mode = intent["scope"]["mode"]
        .as_str()
        .unwrap_or("current")
        .to_string();

    let mut projects: Vec<ScopedProjectRow> = if scope_mode == "current" {
        let cur = allowed
            .iter()
            .find(|p| p.id == project_id)
            .cloned()
            .ok_or_else(|| ApiError::forbidden("当前项目不在你的成员范围内", rid.clone()))?;
        vec![cur]
    } else if scope_mode == "selected" {
        let wanted: Vec<String> = body
            .get("scope")
            .and_then(|s| s.get("projectIds"))
            .and_then(|a| a.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        if wanted.len() > MAX_PROJECTS {
            return Err(ApiError::bad_request(
                format!("显式选择的项目不能超过 {} 个", MAX_PROJECTS),
                rid,
            ));
        }
        let selected: Vec<ScopedProjectRow> = allowed
            .iter()
            .filter(|p| wanted.contains(&p.id))
            .cloned()
            .collect();
        if selected.is_empty() {
            return Err(ApiError::bad_request(
                "没有匹配到有权限的项目：请先在项目选择器里选择项目，或改用「全部项目」",
                rid,
            ));
        }
        selected
    } else {
        if allowed.is_empty() {
            return Err(ApiError::forbidden(
                "你的成员范围内没有项目，无法生成跨项目报告",
                rid,
            ));
        }
        allowed.into_iter().take(MAX_PROJECTS).collect()
    };

    if projects.len() > MAX_PROJECTS {
        projects.truncate(MAX_PROJECTS);
    }

    if scope_mode == "all" || projects.len() > 1 {
        require_permission(auth, &["dashboard:view"], rid.clone())?;
    }

    // 权限过滤数据集
    let req_ds: Vec<String> = intent["datasets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let mut kept = Vec::new();
    let mut denied = Vec::new();
    for k in req_ds {
        if let Some(def) = dataset_by_key(&k) {
            if auth.has_permission(def.permission) {
                if !kept.contains(&k) {
                    kept.push(k);
                }
            } else {
                denied.push(k);
            }
        }
    }
    if !denied.is_empty() {
        warnings.push(format!("以下数据集无查看权限：{}", denied.join("、")));
    }
    if kept.is_empty() {
        for d in AI_DATASETS {
            if d.default_selected && auth.has_permission(d.permission) {
                kept.push(d.key.to_string());
            }
        }
        if kept.is_empty() {
            return Err(ApiError::bad_request(
                "没有可用的数据集：缺少所选数据集的查看权限",
                rid,
            ));
        }
        warnings.push("所选数据集均不可用，已回落到默认数据集".into());
    }
    intent["datasets"] = json!(kept);

    let proj_views: Vec<Value> = projects
        .iter()
        .map(|p| json!({ "id": p.id, "code": p.code, "name": p.name }))
        .collect();

    let plan = json!({
        "intent": intent,
        "warnings": warnings,
        "unknownTerms": [],
        "unknownDatasets": unknown_ds,
        "deniedDatasets": denied,
        "projects": proj_views,
        "source": source,
    });
    Ok((plan, projects))
}

