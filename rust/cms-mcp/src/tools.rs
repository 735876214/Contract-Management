use serde_json::{json, Map, Value};
use std::path::Path;

use crate::client::{CmsApiError, CmsClient};

static GOLDEN_JSON: &str = include_str!("../tests/fixtures/mcp-tools.golden.json");
static RESOURCES_JSON: &str = include_str!("data/resources.json");
static PLUGIN_TOOLS_JSON: &str = include_str!("data/plugin-tools.json");

pub fn list_tools_value() -> Value {
    let v: Value = serde_json::from_str(GOLDEN_JSON).expect("valid golden json");
    json!({ "tools": v["tools"] })
}

pub fn list_resources_value() -> Value {
    let v: Value = serde_json::from_str(GOLDEN_JSON).expect("valid golden json");
    json!({ "resources": v["resources"] })
}

pub async fn list_resources_with_dicts(client: &CmsClient) -> Value {
    let mut base = list_resources_value();
    let codes = client.dict_types("resources/list").await;
    if let Some(arr) = base.get_mut("resources").and_then(|r| r.as_array_mut()) {
        for code in codes {
            arr.push(json!({
                "uri": format!("cms://dict/{}", code),
                "name": format!("dict:{}", code),
                "description": format!("数据字典 {} 选项", code),
                "mimeType": "application/json",
            }));
        }
    }
    base
}

pub fn list_resource_templates_value() -> Value {
    let v: Value = serde_json::from_str(GOLDEN_JSON).expect("valid golden json");
    json!({ "resourceTemplates": v["resourceTemplates"] })
}

pub fn list_prompts_value() -> Value {
    let v: Value = serde_json::from_str(GOLDEN_JSON).expect("valid golden json");
    json!({ "prompts": v["prompts"] })
}

fn ok_result(data: Value) -> Value {
    let text = if let Some(s) = data.as_str() {
        s.to_string()
    } else {
        serde_json::to_string_pretty(&data).unwrap_or_default()
    };
    let structured = if data.is_object() { data } else { json!({ "data": data }) };
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": structured,
    })
}

fn fail_result(msg: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": format!("错误：{}", msg) }],
        "isError": true,
    })
}

fn redact_secrets(v: &Value) -> Value {
    match v {
        Value::Array(arr) => Value::Array(arr.iter().map(redact_secrets).collect()),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, val) in map {
                let kl = k.to_lowercase();
                let norm = kl.replace('-', "_");
                if norm.contains("password") || norm.contains("passwd") || norm.contains("secret")
                    || norm.contains("apikey") || norm.contains("api_key") || norm.contains("token")
                    || norm.contains("credential") || norm.contains("private")
                {
                    out.insert(k.clone(), json!("***"));
                } else {
                    out.insert(k.clone(), redact_secrets(val));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn get_resource<'a>(resources: &'a Value, key: &str) -> Option<&'a Value> {
    resources.as_array()?.iter().find(|r| r.get("key").and_then(|k| k.as_str()) == Some(key))
}

fn capability_label(cap: &str) -> &str {
    match cap {
        "query" => "查询",
        "export" => "导出",
        "template" => "下载模板",
        "import" => "导入（会写库）",
        _ => cap,
    }
}

fn permission_codes_for(r: &Value, capability: &str) -> Vec<String> {
    let perms = r.get("permissions");
    let arr = if capability == "import" {
        perms.and_then(|p| p.get("write")).and_then(|v| v.as_array())
    } else {
        perms.and_then(|p| p.get("read")).and_then(|v| v.as_array())
    };
    arr.map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default()
}

fn filter_off() -> bool {
    std::env::var("CMS_MCP_PERMISSION_FILTER").unwrap_or_default().eq_ignore_ascii_case("off")
}

fn can_codes(scope: &crate::client::UserScope, codes: &[String]) -> bool {
    if filter_off() || codes.is_empty() || scope.is_super_admin {
        return true;
    }
    codes.iter().any(|c| scope.permissions.contains(c))
}

async fn assert_allowed(client: &CmsClient, r: &Value, cap: &str) -> Result<(), String> {
    if filter_off() {
        return Ok(());
    }
    let scope = client.scope("").await.map_err(|e| format!("{}", e))?;
    let codes = permission_codes_for(r, cap);
    if can_codes(&scope, &codes) {
        return Ok(());
    }
    let label = r.get("label").and_then(|v| v.as_str()).unwrap_or("");
    let key = r.get("key").and_then(|v| v.as_str()).unwrap_or("");
    Err(format!(
        "当前账号无权对「{}({})」执行{}：需 {}。本系统按角色授权，请联系管理员分配后再试（可用 cms_whoami 查看当前权限码）。这不是接口故障，重试同样会失败。",
        label, key, capability_label(cap), codes.join(" 或 ")
    ))
}

fn assert_required_query(r: &Value, cap: &str, query: &Map<String, Value>) -> Result<(), String> {
    let required: Vec<String> = r
        .get("requiredQuery")
        .and_then(|rq| rq.get(cap))
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let label = r.get("label").and_then(|v| v.as_str()).unwrap_or("");
    let key = r.get("key").and_then(|v| v.as_str()).unwrap_or("");
    for field in required {
        let missing = match query.get(&field) {
            None | Some(Value::Null) => true,
            Some(Value::String(s)) => s.is_empty(),
            _ => false,
        };
        if missing {
            return Err(format!(
                "资源「{}({})」的{}操作缺少必填查询参数 {}（通过 query/filter 或工具参数传入）",
                label, key, cap, field
            ));
        }
    }
    Ok(())
}

pub async fn call_tool(client: &CmsClient, name: &str, args: &Value) -> Value {
    match call_tool_inner(client, name, args).await {
        Ok(v) => ok_result(v),
        Err(msg) => fail_result(&msg),
    }
}

async fn call_tool_inner(client: &CmsClient, name: &str, args: &Value) -> Result<Value, String> {
    let resources: Value = serde_json::from_str(RESOURCES_JSON).unwrap_or_else(|_| json!([]));
    let plugins: Value = serde_json::from_str(PLUGIN_TOOLS_JSON).unwrap_or_else(|_| json!([]));

    // 工具参数基础 schema 校验（required + 类型）
    validate_args(name, args)?;

    match name {
        "cms_list_resources" => {
            let scope = if filter_off() {
                crate::client::UserScope { is_super_admin: true, permissions: vec![] }
            } else {
                client.scope(name).await.map_err(|e| e.to_string())?
            };
            let arr = resources.as_array().cloned().unwrap_or_default();
            let mut rows = Vec::new();
            for r in &arr {
                let read_codes = permission_codes_for(r, "query");
                let write_codes = permission_codes_for(r, "import");
                let can_read = can_codes(&scope, &read_codes);
                let can_write = can_codes(&scope, &write_codes);
                rows.push(json!({
                    "key": r.get("key"),
                    "label": r.get("label"),
                    "needsProject": r.get("needsProject"),
                    "canQuery": can_read,
                    "canGet": r.get("detailPath").is_some() && can_read,
                    "canExport": r.get("exportPath").is_some() && can_read,
                    "canDownloadTemplate": r.get("templateUrl").is_some() && can_read,
                    "canImport": r.get("importPath").is_some() && can_write,
                    "requiredQuery": r.get("requiredQuery").cloned().unwrap_or_else(|| json!({})),
                    "requiredPermissions": r.get("permissions"),
                    "note": r.get("note").cloned().unwrap_or(Value::Null),
                }));
            }
            let visible: Vec<Value> = rows.iter().filter(|r| {
                r["canQuery"] == json!(true) || r["canGet"] == json!(true) || r["canExport"] == json!(true)
                    || r["canDownloadTemplate"] == json!(true) || r["canImport"] == json!(true)
            }).cloned().collect();
            let hidden: Vec<Value> = rows.iter().filter(|r| !visible.contains(r)).map(|r| r["key"].clone()).collect();
            Ok(json!({
                "baseUrl": client.config().base_url,
                "defaultProjectId": client.config().project_id,
                "exportDir": client.config().export_dir.to_string_lossy(),
                "permissionFilter": if filter_off() { "off" } else { "on" },
                "hiddenByPermission": hidden,
                "resources": visible,
            }))
        }
        "cms_whoami" => {
            let p = client.profile(name).await.map_err(|e| e.to_string())?;
            Ok(redact_secrets(&p))
        }
        "cms_query" => {
            let key = args.get("resource").and_then(|v| v.as_str()).unwrap_or("");
            let r = get_resource(&resources, key).ok_or_else(|| format!("未知资源 key：{}", key))?;
            assert_allowed(client, r, "query").await?;
            let mut q = args.get("filter").and_then(|v| v.as_object()).cloned().unwrap_or_default();
            for k in ["page", "pageSize"] {
                if let Some(v) = args.get(k) {
                    if !v.is_null() { q.insert(k.into(), v.clone()); }
                }
            }
            if let Some(kw) = args.get("keyword") {
                if !kw.is_null() && !q.contains_key("keyword") {
                    q.insert("keyword".into(), kw.clone());
                }
            }
            assert_required_query(r, "query", &q).map_err(|m| m)?;
            let path = r.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let pid = args.get("projectId").and_then(|v| v.as_str());
            client.request_json(path, "GET", Some(&Value::Object(q)), pid, None, name).await.map_err(|e| e.to_string())
        }
        "cms_get" => {
            let key = args.get("resource").and_then(|v| v.as_str()).unwrap_or("");
            let r = get_resource(&resources, key).ok_or_else(|| format!("未知资源 key：{}", key))?;
            assert_allowed(client, r, "query").await?;
            let Some(detail) = r.get("detailPath").and_then(|v| v.as_str()) else {
                let label = r.get("label").and_then(|v| v.as_str()).unwrap_or("");
                return Err(format!("资源「{}({})」没有单条详情接口，cms_get 不支持；请用 cms_query 按筛选条件检索", label, key));
            };
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let pid = args.get("projectId").and_then(|v| v.as_str());
            client.request_json(&format!("{}/{}", detail, pct_encode(id)), "GET", None, pid, None, name).await.map_err(|e| e.to_string())
        }
        "cms_export" => {
            let key = args.get("resource").and_then(|v| v.as_str()).unwrap_or("");
            let r = get_resource(&resources, key).ok_or_else(|| format!("未知资源 key：{}", key))?;
            assert_allowed(client, r, "export").await?;
            let Some(ep) = r.get("exportPath").and_then(|v| v.as_str()) else {
                let label = r.get("label").and_then(|v| v.as_str()).unwrap_or("");
                return Err(format!("资源「{}({})」不支持 Excel 导出", label, key));
            };
            let q = args.get("query").and_then(|v| v.as_object()).cloned().unwrap_or_default();
            assert_required_query(r, "export", &q)?;
            let pid = args.get("projectId").and_then(|v| v.as_str());
            let hint = format!("{}.xlsx", key);
            let timeout = client.config().timeout_ms.max(60000);
            let res = client.download(ep, Some(&Value::Object(q)), pid, &hint, timeout, name).await.map_err(|e| e.to_string())?;
            let mut m = Map::new();
            m.insert("message".into(), json!(format!("已导出到 {}", res.get("filePath").and_then(|v| v.as_str()).unwrap_or(""))));
            if let Some(obj) = res.as_object() {
                for (k, v) in obj { m.insert(k.clone(), v.clone()); }
            }
            Ok(Value::Object(m))
        }
        "cms_download_template" => {
            let key = args.get("resource").and_then(|v| v.as_str()).unwrap_or("");
            let r = get_resource(&resources, key).ok_or_else(|| format!("未知资源 key：{}", key))?;
            assert_allowed(client, r, "template").await?;
            let Some(tp) = r.get("templateUrl").and_then(|v| v.as_str()) else {
                let label = r.get("label").and_then(|v| v.as_str()).unwrap_or("");
                return Err(format!("资源「{}({})」没有导入模板", label, key));
            };
            let q = args.get("query").and_then(|v| v.as_object()).cloned().unwrap_or_default();
            assert_required_query(r, "template", &q)?;
            let pid = args.get("projectId").and_then(|v| v.as_str());
            let hint = format!("{}-template.xlsx", key);
            let timeout = client.config().timeout_ms.max(60000);
            let res = client.download(tp, Some(&Value::Object(q)), pid, &hint, timeout, name).await.map_err(|e| e.to_string())?;
            let mut m = Map::new();
            m.insert("message".into(), json!(format!("已下载模板到 {}", res.get("filePath").and_then(|v| v.as_str()).unwrap_or(""))));
            if let Some(obj) = res.as_object() {
                for (k, v) in obj { m.insert(k.clone(), v.clone()); }
            }
            Ok(Value::Object(m))
        }
        "cms_export_contract_word" => {
            let r = get_resource(&resources, "contracts").unwrap();
            assert_allowed(client, r, "query").await?;
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let pid = args.get("projectId").and_then(|v| v.as_str());
            let hint = format!("contract-{}.docx", id);
            let timeout = client.config().timeout_ms.max(60000);
            let res = client.download(&format!("contracts/{}/export-word", pct_encode(id)), None, pid, &hint, timeout, name).await.map_err(|e| e.to_string())?;
            let mut m = Map::new();
            m.insert("message".into(), json!(format!("已导出到 {}", res.get("filePath").and_then(|v| v.as_str()).unwrap_or(""))));
            if let Some(obj) = res.as_object() {
                for (k, v) in obj { m.insert(k.clone(), v.clone()); }
            }
            Ok(Value::Object(m))
        }
        "cms_import" => {
            let key = args.get("resource").and_then(|v| v.as_str()).unwrap_or("");
            let r = get_resource(&resources, key).ok_or_else(|| format!("未知资源 key：{}", key))?;
            assert_allowed(client, r, "import").await?;
            let label = r.get("label").and_then(|v| v.as_str()).unwrap_or("");
            let Some(ip) = r.get("importPath").and_then(|v| v.as_str()) else {
                return Err(format!("资源「{}({})」不支持导入", label, key));
            };
            let validate_only = args.get("validateOnly").and_then(|v| v.as_bool()).unwrap_or(false);
            let path = if validate_only {
                r.get("importValidatePath").and_then(|v| v.as_str()).map(|s| s.to_string()).unwrap_or_else(|| format!("{}/validate", ip))
            } else {
                ip.to_string()
            };
            let q = args.get("query").and_then(|v| v.as_object()).cloned().unwrap_or_default();
            assert_required_query(r, "import", &q)?;
            let file_path = args.get("filePath").and_then(|v| v.as_str()).unwrap_or("");
            let pid = args.get("projectId").and_then(|v| v.as_str());
            let timeout = client.config().timeout_ms.max(120000);
            client.upload(&path, Path::new(file_path), Some(&Value::Object(q)), pid, timeout, name).await.map_err(|e| {
                if let Some(msg) = extract_upload_err(&e) { msg } else { format!("{}", e) }
            })
        }
        _ => {
            // 插件工具
            if let Some(pt) = plugins.as_array().and_then(|arr| arr.iter().find(|t| t.get("name").and_then(|n| n.as_str()) == Some(name))) {
                let codes: Vec<String> = pt.get("permissions").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_default();
                if !filter_off() {
                    let scope = client.scope(name).await.map_err(|e| e.to_string())?;
                    if !can_codes(&scope, &codes) {
                        return Err(format!(
                            "当前账号无权调用插件工具「{}」：需 {}。请联系管理员分配后再试（可用 cms_whoami 查看当前权限码）。这不是接口故障，重试同样会失败。",
                            name, codes.join(" 或 ")
                        ));
                    }
                }
                let mut q = Map::new();
                if let Some(params) = pt.get("params").and_then(|v| v.as_array()) {
                    for p in params {
                        if let Some(pn) = p.get("name").and_then(|v| v.as_str()) {
                            if let Some(v) = args.get(pn) {
                                if !v.is_null() && v.as_str() != Some("") {
                                    q.insert(pn.into(), v.clone());
                                }
                            }
                        }
                    }
                }
                let path = pt.get("path").and_then(|v| v.as_str()).unwrap_or("");
                return client.request_json(path, "GET", Some(&Value::Object(q)), None, None, name).await.map_err(|e| e.to_string());
            }
            Err(format!("未知工具：{}", name))
        }
    }
}

fn extract_upload_err(e: &CmsApiError) -> Option<String> {
    // 本地校验错误（code 1500 非后端信封）不拼 `[CMS xxxx]` 前缀，与 TS fail(e) 取 err.message 行为一致
    if e.message.starts_with("文件") || e.message.contains("超过上限") || e.code == 1500 {
        Some(format!("{}", e).replace(&format!("[CMS {}] ", e.code), ""))
    } else {
        None
    }
}

fn pct_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn validate_args(name: &str, args: &Value) -> Result<(), String> {
    let tools = list_tools_value();
    let Some(tool) = tools["tools"].as_array().and_then(|arr| arr.iter().find(|t| t["name"] == json!(name))) else {
        return Err(format!("Tool {} not found", name));
    };
    let schema = &tool["inputSchema"];
    let empty_map = Map::new();
    let obj = args.as_object().unwrap_or(&empty_map);
    if let Some(reqs) = schema.get("required").and_then(|v| v.as_array()) {
        for r in reqs {
            if let Some(k) = r.as_str() {
                if !obj.contains_key(k) || obj[k].is_null() {
                    return Err(format!("MCP error -32602: Invalid arguments for tool {}: Required at {}", name, k));
                }
            }
        }
    }
    if let Some(props) = schema.get("properties").and_then(|v| v.as_object()) {
        for (k, val) in obj {
            if let Some(ps) = props.get(k) {
                if !val.is_null() {
                    if let Some(expected_ty) = ps.get("type").and_then(|t| t.as_str()) {
                        let type_ok = match expected_ty {
                            "string" => val.is_string(),
                            "number" => val.is_number(),
                            "integer" => val.as_i64().is_some() || val.as_u64().is_some(),
                            "boolean" => val.is_boolean(),
                            "object" => val.is_object(),
                            "array" => val.is_array(),
                            _ => true,
                        };
                        if !type_ok {
                            return Err(format!("MCP error -32602: Invalid arguments for tool {}: Expected {} at {}", name, expected_ty, k));
                        }
                    }
                }
                if let Some(enums) = ps.get("enum").and_then(|e| e.as_array()) {
                    if !enums.contains(val) {
                        return Err(format!("MCP error -32602: Invalid arguments for tool {}: Invalid enum value at {}", name, k));
                    }
                }
            }
        }
    }
    Ok(())
}

pub async fn read_resource(client: &CmsClient, uri: &str) -> Result<Value, String> {
    let static_list = list_resources_value();
    if let Some(item) = static_list["resources"].as_array().and_then(|arr| arr.iter().find(|r| r["uri"] == json!(uri))) {
        let name = item["name"].as_str().unwrap_or("");
        let doc = client.context_doc(name, "resources/read").await.map_err(|e| format!("{}", e))?;
        let markdown = doc.get("markdown").and_then(|v| v.as_str()).unwrap_or("").to_string();
        return Ok(json!({
            "contents": [{ "uri": uri, "mimeType": item["mimeType"], "text": markdown }]
        }));
    }
    if let Some(type_code) = uri.strip_prefix("cms://dict/") {
        let items = client.dict_options(type_code, "resources/read").await.map_err(|e| format!("{}", e))?;
        return Ok(json!({
            "contents": [{ "uri": uri, "mimeType": "application/json", "text": serde_json::to_string_pretty(&json!({ "typeCode": type_code, "items": items })).unwrap_or_default() }]
        }));
    }
    Err(format!("Resource {} not found", uri))
}

pub async fn get_prompt(client: &CmsClient, name: &str, args: &Value) -> Result<Value, String> {
    let list = list_prompts_value();
    let exists = list["prompts"].as_array().map(|a| a.iter().any(|p| p["name"] == json!(name))).unwrap_or(false);
    if !exists {
        return Err(format!("Prompt {} not found", name));
    }
    let text = client.prompt_text(name, args, "prompts/get").await.map_err(|e| format!("{}", e))?;
    Ok(json!({
        "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
    }))
}
