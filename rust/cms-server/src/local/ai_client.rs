//! OpenAI 兼容 HTTP LLM 客户端、AI 用途/配置解析、配额管理与 JSON 抽取。

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub struct AiPurposeMeta {
    pub code: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    pub env_key: &'static str,
}

pub const AI_PURPOSES: &[AiPurposeMeta] = &[
    AiPurposeMeta {
        code: "form_inspect",
        name: "表单核验",
        desc: "上传 Excel 表单 → 推荐「单元格 ↔ 字段」映射；短文本、只要结构化 JSON，便宜模型就够",
        env_key: "AI_MODEL_FORM_INSPECT",
    },
    AiPurposeMeta {
        code: "register",
        name: "文件登记",
        desc: "上传合同扫描件 → 抽取登记草案；长正文、要求字段齐全，建议用上下文大的模型",
        env_key: "AI_MODEL_REGISTER",
    },
    AiPurposeMeta {
        code: "report",
        name: "汇报材料",
        desc: "按后端已算出的事实生成月报/周报正文；长输出、重措辞，值得上强模型",
        env_key: "AI_MODEL_REPORT",
    },
    AiPurposeMeta {
        code: "anomaly",
        name: "异常预警",
        desc: "结算/报价/履约三类预警的结论与建议；重推理，且必须能对上后端算出的数字",
        env_key: "AI_MODEL_ANOMALY",
    },
    AiPurposeMeta {
        code: "intent",
        name: "意图解析",
        desc: "经营数据助手：把一段自然语言解析成范围/期间/数据集（只输出枚举，不输出 ID/日期/数字）；短 JSON，便宜模型即可",
        env_key: "AI_MODEL_INTENT",
    },
];

pub fn ai_purpose_meta(code: &str) -> Option<&'static AiPurposeMeta> {
    AI_PURPOSES.iter().find(|p| p.code == code)
}

pub fn ai_purpose_param_key(code: &str) -> String {
    format!("ai.model.{}", code)
}

#[derive(Debug, Clone, Default)]
pub struct AiStoredSettings {
    pub enabled: Option<bool>,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub models: HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct AiConfig {
    pub enabled: bool,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub models: HashMap<String, String>,
    pub model_sources: HashMap<String, String>,
    pub timeout_ms: u64,
    pub max_file_bytes: usize,
    pub max_candidates: usize,
    pub max_fields_in_prompt: usize,
    pub hourly_limit_per_user: usize,
    pub max_tokens: u32,
    pub max_text_chars: usize,
    pub embedding_model: String,
    pub embedding_dim: usize,
}

fn env_str(key: &str) -> String {
    std::env::var(key).unwrap_or_default().trim().to_string()
}

fn env_pos_usize(key: &str, fallback: usize) -> usize {
    env_str(key)
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0)
        .unwrap_or(fallback)
}

pub fn read_ai_config(stored: &AiStoredSettings) -> AiConfig {
    let pick = |db: &str, env_k: &str| -> String {
        let d = db.trim();
        if !d.is_empty() {
            d.to_string()
        } else {
            env_str(env_k)
        }
    };

    let base_url = pick(&stored.base_url, "AI_BASE_URL");
    let api_key = pick(&stored.api_key, "AI_API_KEY");
    let model = pick(&stored.model, "AI_MODEL");

    let mut models = HashMap::new();
    let mut model_sources = HashMap::new();
    for p in AI_PURPOSES {
        let from_db = stored
            .models
            .get(p.code)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let from_env = env_str(p.env_key);
        let chosen = if !from_db.is_empty() {
            model_sources.insert(p.code.to_string(), "db".to_string());
            from_db
        } else if !from_env.is_empty() {
            model_sources.insert(p.code.to_string(), "env".to_string());
            from_env
        } else {
            model_sources.insert(p.code.to_string(), "default".to_string());
            model.clone()
        };
        models.insert(p.code.to_string(), chosen);
    }

    let explicit_off = match stored.enabled {
        Some(b) => !b,
        None => env_str("AI_ENABLED").eq_ignore_ascii_case("false"),
    };
    let configured = !base_url.is_empty() && !api_key.is_empty() && !model.is_empty();

    AiConfig {
        enabled: !explicit_off && configured,
        base_url,
        api_key,
        model,
        models,
        model_sources,
        timeout_ms: env_pos_usize("AI_TIMEOUT_MS", 30_000) as u64,
        max_file_bytes: env_pos_usize("AI_MAX_FILE_BYTES", 5 * 1024 * 1024),
        max_candidates: env_pos_usize("AI_MAX_CANDIDATES", 300),
        max_fields_in_prompt: env_pos_usize("AI_MAX_FIELDS", 120),
        hourly_limit_per_user: env_pos_usize("AI_HOURLY_LIMIT", 60),
        max_tokens: env_pos_usize("AI_MAX_TOKENS", 4000) as u32,
        max_text_chars: env_pos_usize("AI_MAX_TEXT_CHARS", 40_000),
        embedding_model: env_str("AI_EMBEDDING_MODEL"),
        embedding_dim: env_pos_usize("AI_EMBEDDING_DIM", 1024),
    }
}

pub fn ai_model_for(cfg: &AiConfig, purpose: &str) -> String {
    cfg.models
        .get(purpose)
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| cfg.model.clone())
}

pub fn ai_embedding_enabled(cfg: &AiConfig) -> bool {
    cfg.enabled && !cfg.embedding_model.trim().is_empty()
}

pub fn ai_public_models(cfg: &AiConfig) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for p in AI_PURPOSES {
        let v = if cfg.enabled {
            cfg.models.get(p.code).cloned().unwrap_or_default()
        } else {
            String::new()
        };
        map.insert(p.code.to_string(), v);
    }
    map
}

// ---------- 每用户每小时滑动窗口配额 ----------

fn quota_store() -> &'static Mutex<HashMap<String, Vec<i64>>> {
    static QUOTA: OnceLock<Mutex<HashMap<String, Vec<i64>>>> = OnceLock::new();
    QUOTA.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn quota_consume(user_id: &str, hourly_limit: usize) -> Result<(), String> {
    let now = chrono::Utc::now().timestamp_millis();
    let cutoff = now - 3_600_000;
    let mut guard = quota_store().lock().unwrap_or_else(|e| e.into_inner());
    let list = guard.entry(user_id.to_string()).or_default();
    list.retain(|&ts| ts > cutoff);
    if list.len() >= hourly_limit {
        return Err(format!("本小时 AI 调用次数已达上限（{} 次），请稍后再试", hourly_limit));
    }
    list.push(now);
    Ok(())
}

pub fn quota_refund(user_id: &str) {
    let mut guard = quota_store().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(list) = guard.get_mut(user_id) {
        let _ = list.pop();
    }
}

// ---------- OpenAI 兼容 HTTP 客户端 ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmToolCallPayload {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub function: LlmToolCallFunction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmToolCallFunction {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmMessage {
    pub role: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<LlmToolCallPayload>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl LlmMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".into(),
            content: content.into(),
            tool_calls: None,
            tool_call_id: None,
        }
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".into(),
            content: content.into(),
            tool_calls: None,
            tool_call_id: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LlmOptions {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub timeout_ms: u64,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LlmUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
}

#[derive(Debug, Clone)]
pub enum LlmErrorKind {
    NotConfigured,
    Timeout,
    Http,
    Empty,
}

#[derive(Debug, Clone)]
pub struct LlmError {
    pub kind: LlmErrorKind,
    pub status: Option<u16>,
    pub message: String,
}

impl LlmError {
    pub fn explain(&self) -> String {
        match self.kind {
            LlmErrorKind::Timeout => "连接超时：检查接口地址是否可达（公司网络/代理）、是否正确".into(),
            LlmErrorKind::NotConfigured => "配置不完整，请补全地址、密钥与模型名".into(),
            _ => {
                if matches!(self.status, Some(401 | 403)) {
                    return "密钥无效或没有该模型的权限（401/403）".into();
                }
                if self.status == Some(404) {
                    return "接口地址不对（404）：确认是否填了 /v1 所在的主机根地址".into();
                }
                if self.status == Some(429) {
                    return "上游限流或额度不足（429）".into();
                }
                if let Some(s) = self.status {
                    if s >= 500 {
                        return format!("上游服务异常（{}），稍后重试", s);
                    }
                }
                let lower = self.message.to_ascii_lowercase();
                if self.status.is_none() && (lower.contains("url") || lower.contains("builder error")) {
                    return "接口地址格式不对：要填 http(s):// 开头的完整地址，例：https://api.deepseek.com".into();
                }
                if self.status.is_none()
                    && (lower.contains("connect")
                        || lower.contains("dns")
                        || lower.contains("refused")
                        || lower.contains("network"))
                {
                    return "连不上接口地址：确认主机名/端口正确、服务端能出网".into();
                }
                self.message.chars().take(200).collect()
            }
        }
    }
}

pub fn chat_completions_url(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return String::new();
    }
    if base.to_ascii_lowercase().ends_with("/v1") {
        format!("{}/chat/completions", base)
    } else {
        format!("{}/v1/chat/completions", base)
    }
}

pub fn embeddings_url(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return String::new();
    }
    if base.to_ascii_lowercase().ends_with("/v1") {
        format!("{}/embeddings", base)
    } else {
        format!("{}/v1/embeddings", base)
    }
}

fn allow_private_endpoints() -> bool {
    matches!(
        std::env::var("AI_ALLOW_PRIVATE_ENDPOINTS")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn is_disallowed_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_disallowed_ip(IpAddr::V4(v4));
            }
            let seg = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80
                || (seg[0] == 0x2001 && seg[1] == 0x0db8)
        }
    }
}

/// 校验 AI 接口地址（保存配置与发起请求共用）：
/// - 只允许 http/https，禁止 URL 内嵌凭据；
/// - 默认禁止本机 / 内网 / 链路本地 / 组播等非公网地址（SSRF 防护）；
/// - 本地调试或 CI mock 服务可设置环境变量 `AI_ALLOW_PRIVATE_ENDPOINTS=1` 放开私网限制。
pub async fn validate_ai_base_url(base_url: &str) -> Result<(), String> {
    let raw = base_url.trim();
    if raw.is_empty() {
        return Ok(());
    }
    let parsed = reqwest::Url::parse(raw).map_err(|_| {
        "接口地址格式不对：要填 http(s):// 开头的完整地址，例：https://api.deepseek.com".to_string()
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(
            "接口地址格式不对：只支持 http:// 或 https:// 开头的完整地址".to_string(),
        );
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("接口地址不能包含用户名或密码".to_string());
    }
    let Some(host) = parsed.host() else {
        return Err("接口地址缺少主机名".to_string());
    };
    if allow_private_endpoints() {
        return Ok(());
    }
    let blocked_msg = || {
        "出于安全考虑，AI 接口地址不能指向本机、内网或链路本地地址（如确需本地调试，请设置环境变量 AI_ALLOW_PRIVATE_ENDPOINTS=1）".to_string()
    };
    match host {
        url::Host::Ipv4(v4) => {
            if is_disallowed_ip(std::net::IpAddr::V4(v4)) {
                return Err(blocked_msg());
            }
        }
        url::Host::Ipv6(v6) => {
            if is_disallowed_ip(std::net::IpAddr::V6(v6)) {
                return Err(blocked_msg());
            }
        }
        url::Host::Domain(domain) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            if lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
                || lower == "metadata.google.internal"
            {
                return Err(blocked_msg());
            }
            let port = parsed.port_or_known_default().unwrap_or(443);
            let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((domain, port))
                .await
                .map_err(|e| format!("无法解析 AI 接口地址的域名 {}：{}", domain, e))?
                .collect();
            if addrs.is_empty() {
                return Err(format!("无法解析 AI 接口地址的域名 {}", domain));
            }
            if addrs.iter().any(|a| is_disallowed_ip(a.ip())) {
                return Err(blocked_msg());
            }
        }
    }
    Ok(())
}

fn validate_outbound_err(msg: String) -> LlmError {
    LlmError {
        kind: LlmErrorKind::Http,
        status: None,
        message: msg,
    }
}

#[cfg(test)]
mod ssrf_tests {
    use super::*;

    #[test]
    fn blocks_private_and_reserved_ips() {
        use std::net::IpAddr;
        for raw in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fc00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            let ip: IpAddr = raw.parse().unwrap();
            assert!(is_disallowed_ip(ip), "{raw} should be blocked");
        }
        for raw in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111"] {
            let ip: IpAddr = raw.parse().unwrap();
            assert!(!is_disallowed_ip(ip), "{raw} should be allowed");
        }
    }

    #[tokio::test]
    async fn rejects_bad_scheme_userinfo_and_private_hosts() {
        std::env::remove_var("AI_ALLOW_PRIVATE_ENDPOINTS");
        assert!(validate_ai_base_url("ftp://example.com").await.is_err());
        assert!(validate_ai_base_url("https://user:x@example.com").await.is_err());
        assert!(validate_ai_base_url("http://127.0.0.1:8080/v1").await.is_err());
        assert!(validate_ai_base_url("http://localhost:8080/v1").await.is_err());
        assert!(validate_ai_base_url("http://[::1]:8080/v1").await.is_err());
    }
}

pub fn strip_fence(text: &str) -> String {
    let raw = text.trim();
    if let Some(rest) = raw.strip_prefix("```") {
        let after_lang = rest
            .strip_prefix("markdown")
            .or_else(|| rest.strip_prefix("md"))
            .or_else(|| rest.strip_prefix("json"))
            .unwrap_or(rest);
        if let Some(end) = after_lang.rfind("```") {
            return after_lang[..end].trim().to_string();
        }
    }
    raw.to_string()
}

pub fn extract_json_block(text: &str) -> Option<Value> {
    let raw = text.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(v) = serde_json::from_str::<Value>(raw) {
        return Some(v);
    }
    let unfenced = strip_fence(raw);
    if let Ok(v) = serde_json::from_str::<Value>(&unfenced) {
        return Some(v);
    }
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let (Some(s), Some(e)) = (raw.find(open), raw.rfind(close)) {
            if e > s {
                if let Ok(v) = serde_json::from_str::<Value>(&raw[s..=e]) {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn http_client(timeout_ms: u64) -> Result<reqwest::Client, LlmError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_millis(timeout_ms.min(10_000).max(1000)))
        .timeout(Duration::from_millis(timeout_ms.max(1000)))
        .build()
        .map_err(|e| LlmError {
            kind: LlmErrorKind::Http,
            status: None,
            message: format!("创建 HTTP 客户端失败: {}", e),
        })
}

async fn chat_once(
    url: &str,
    opts: &LlmOptions,
    messages: &[LlmMessage],
    json_mode: bool,
    max_tokens: Option<u32>,
    timeout_ms: u64,
) -> Result<(String, String, Option<String>, LlmUsage), LlmError> {
    let client = http_client(timeout_ms)?;
    let mut body = json!({
        "model": opts.model,
        "messages": messages,
        "temperature": opts.temperature.unwrap_or(0.0),
        "stream": false,
    });
    if let Some(mt) = max_tokens.filter(|&v| v > 0) {
        body["max_tokens"] = json!(mt);
    }
    if json_mode {
        body["response_format"] = json!({ "type": "json_object" });
    }

    let res = client
        .post(url)
        .header("Content-Type", "application/json")
        .bearer_auth(&opts.api_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                LlmError {
                    kind: LlmErrorKind::Timeout,
                    status: None,
                    message: format!("AI 调用超时（>{}s）", (timeout_ms.max(1000) / 1000)),
                }
            } else {
                LlmError {
                    kind: LlmErrorKind::Http,
                    status: None,
                    message: format!("AI 调用失败：{}", e),
                }
            }
        })?;

    let status = res.status();
    if !status.is_success() {
        let detail = res.text().await.unwrap_or_default();
        let snippet: String = detail.chars().take(300).collect();
        return Err(LlmError {
            kind: LlmErrorKind::Http,
            status: Some(status.as_u16()),
            message: format!("AI 上游返回 {}：{}", status.as_u16(), snippet),
        });
    }

    let parsed: Value = res.json().await.unwrap_or(Value::Null);
    let choice = &parsed["choices"][0];
    let raw = choice["message"]["content"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let reasoning = choice["message"]["reasoning_content"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let finish = choice["finish_reason"].as_str().map(|s| s.to_string());
    let usage = LlmUsage {
        prompt_tokens: parsed["usage"]["prompt_tokens"].as_u64(),
        completion_tokens: parsed["usage"]["completion_tokens"].as_u64(),
    };
    Ok((raw, reasoning, finish, usage))
}

pub async fn call_chat(
    opts: &LlmOptions,
    messages: &[LlmMessage],
    json_mode: bool,
) -> Result<(String, LlmUsage), LlmError> {
    let url = chat_completions_url(&opts.base_url);
    if url.is_empty() || opts.api_key.is_empty() || opts.model.is_empty() {
        return Err(LlmError {
            kind: LlmErrorKind::NotConfigured,
            status: None,
            message: "AI 未配置（缺少接口地址 / API Key / 模型名，请到「系统管理 → AI 信息登记」填写）".into(),
        });
    }

    let started = std::time::Instant::now();
    validate_ai_base_url(&url)
        .await
        .map_err(validate_outbound_err)?;
    let total_budget = opts.timeout_ms.max(1000);
    let (raw, reasoning, finish, usage) =
        chat_once(&url, opts, messages, json_mode, opts.max_tokens, total_budget).await?;
    if !raw.is_empty() {
        return Ok((raw, usage));
    }

    let budget_starved = !reasoning.is_empty() || finish.as_deref() == Some("length");
    if budget_starved {
        let retry_tokens = opts.max_tokens.unwrap_or(2048).saturating_mul(2).clamp(4096, 32000);
        let elapsed = started.elapsed().as_millis() as u64;
        let rem = total_budget.saturating_sub(elapsed).max(1000);
        let (raw2, _, _, usage2) =
            chat_once(&url, opts, messages, json_mode, Some(retry_tokens), rem).await?;
        if !raw2.is_empty() {
            return Ok((raw2, usage2));
        }
        return Err(LlmError {
            kind: LlmErrorKind::Empty,
            status: None,
            message: format!(
                "AI 上游只输出了思考内容、没有正文（模型 {} 思考已占满 max_tokens={}）",
                opts.model, retry_tokens
            ),
        });
    }

    Err(LlmError {
        kind: LlmErrorKind::Empty,
        status: None,
        message: "AI 上游返回空内容".into(),
    })
}

pub async fn chat_json(
    opts: &LlmOptions,
    messages: &[LlmMessage],
    json_mode: bool,
) -> Result<(Option<Value>, String, LlmUsage), LlmError> {
    let (raw, usage) = call_chat(opts, messages, json_mode).await?;
    let data = extract_json_block(&raw);
    Ok((data, raw, usage))
}

pub async fn chat_text(
    opts: &LlmOptions,
    messages: &[LlmMessage],
) -> Result<(String, LlmUsage), LlmError> {
    let (raw, usage) = call_chat(opts, messages, false).await?;
    Ok((strip_fence(&raw), usage))
}

pub async fn embed_text(
    base_url: &str,
    api_key: &str,
    model: &str,
    timeout_ms: u64,
    expected_dim: Option<usize>,
    texts: &[String],
) -> Result<Vec<Vec<f64>>, LlmError> {
    let url = embeddings_url(base_url);
    if url.is_empty() || api_key.is_empty() || model.is_empty() {
        return Err(LlmError {
            kind: LlmErrorKind::NotConfigured,
            status: None,
            message: "向量化未配置（缺少接口地址 / API Key / 模型名）".into(),
        });
    }
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    validate_ai_base_url(&url)
        .await
        .map_err(validate_outbound_err)?;
    let client = http_client(timeout_ms)?;
    let res = client
        .post(&url)
        .header("Content-Type", "application/json")
        .bearer_auth(api_key)
        .json(&json!({
            "model": model,
            "input": texts,
            "encoding_format": "float"
        }))
        .send()
        .await
        .map_err(|e| LlmError {
            kind: if e.is_timeout() {
                LlmErrorKind::Timeout
            } else {
                LlmErrorKind::Http
            },
            status: None,
            message: format!("向量化失败：{}", e),
        })?;
    let status = res.status();
    if !status.is_success() {
        let detail = res.text().await.unwrap_or_default();
        return Err(LlmError {
            kind: LlmErrorKind::Http,
            status: Some(status.as_u16()),
            message: format!(
                "向量化上游返回 {}：{}",
                status.as_u16(),
                detail.chars().take(300).collect::<String>()
            ),
        });
    }
    let parsed: Value = res.json().await.unwrap_or(Value::Null);
    let arr = parsed["data"].as_array().ok_or_else(|| LlmError {
        kind: LlmErrorKind::Empty,
        status: None,
        message: "向量化上游返回的条数与输入不一致".into(),
    })?;
    if arr.len() != texts.len() {
        return Err(LlmError {
            kind: LlmErrorKind::Empty,
            status: None,
            message: "向量化上游返回的条数与输入不一致".into(),
        });
    }
    let mut vecs = Vec::with_capacity(arr.len());
    for item in arr {
        let v: Vec<f64> = item["embedding"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_f64()).collect())
            .unwrap_or_default();
        if v.is_empty() {
            return Err(LlmError {
                kind: LlmErrorKind::Empty,
                status: None,
                message: "向量化上游返回空向量".into(),
            });
        }
        if let Some(dim) = expected_dim {
            if v.len() != dim {
                return Err(LlmError {
                    kind: LlmErrorKind::Empty,
                    status: None,
                    message: format!("向量维度不符：期望 {}，实际 {}", dim, v.len()),
                });
            }
        }
        vecs.push(v);
    }
    Ok(vecs)
}

#[derive(Debug, Clone)]
pub struct StreamChatOutput {
    pub text: String,
    pub tool_calls: Vec<(String, String, String)>,
    pub usage: Option<LlmUsage>,
}

fn find_sse_delimiter(buf: &[u8]) -> Option<(usize, usize)> {
    let n = buf.len();
    let mut i = 0;
    while i + 1 < n {
        if buf[i] == b'\n' && buf[i + 1] == b'\n' {
            return Some((i, 2));
        }
        if i + 3 < n
            && buf[i] == b'\r'
            && buf[i + 1] == b'\n'
            && buf[i + 2] == b'\r'
            && buf[i + 3] == b'\n'
        {
            return Some((i, 4));
        }
        i += 1;
    }
    None
}

pub async fn stream_chat<F>(
    opts: &LlmOptions,
    messages: &[LlmMessage],
    tools: Option<&Value>,
    mut on_delta: F,
) -> Result<StreamChatOutput, LlmError>
where
    F: FnMut(&str),
{
    let url = chat_completions_url(&opts.base_url);
    if url.is_empty() || opts.api_key.is_empty() || opts.model.is_empty() {
        return Err(LlmError {
            kind: LlmErrorKind::NotConfigured,
            status: None,
            message: "AI 未配置（缺少接口地址 / API Key / 模型名，请到「系统管理 → AI 信息登记」填写）".into(),
        });
    }
    let client = http_client(opts.timeout_ms)?;
    validate_ai_base_url(&url)
        .await
        .map_err(validate_outbound_err)?;
    let mut body = json!({
        "model": opts.model,
        "messages": messages,
        "temperature": opts.temperature.unwrap_or(0.0),
        "stream": true,
    });
    if let Some(mt) = opts.max_tokens.filter(|&v| v > 0) {
        body["max_tokens"] = json!(mt);
    }
    if let Some(t) = tools {
        body["tools"] = t.clone();
    }

    let res = client
        .post(&url)
        .header("Content-Type", "application/json")
        .bearer_auth(&opts.api_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| LlmError {
            kind: if e.is_timeout() {
                LlmErrorKind::Timeout
            } else {
                LlmErrorKind::Http
            },
            status: None,
            message: format!("AI 流式调用失败：{}", e),
        })?;
    let status = res.status();
    if !status.is_success() {
        let detail = res.text().await.unwrap_or_default();
        return Err(LlmError {
            kind: LlmErrorKind::Http,
            status: Some(status.as_u16()),
            message: format!(
                "AI 上游返回 {}：{}",
                status.as_u16(),
                detail.chars().take(300).collect::<String>()
            ),
        });
    }

    let content_type = res
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    if !content_type.is_empty() && !content_type.contains("event-stream") {
        let raw = res.text().await.unwrap_or_default();
        let (text, usage) = match serde_json::from_str::<Value>(&raw) {
            Ok(parsed) => {
                let c = parsed["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                let u = Some(LlmUsage {
                    prompt_tokens: parsed["usage"]["prompt_tokens"].as_u64(),
                    completion_tokens: parsed["usage"]["completion_tokens"].as_u64(),
                });
                (c, u)
            }
            Err(_) => (raw, None),
        };
        if !text.is_empty() {
            on_delta(&text);
        }
        return Ok(StreamChatOutput {
            text,
            tool_calls: Vec::new(),
            usage,
        });
    }

    let mut stream = res.bytes_stream();
    let mut raw_buf: Vec<u8> = Vec::new();
    let mut text = String::new();
    let mut usage: Option<LlmUsage> = None;
    let mut tool_acc: HashMap<usize, (String, String, String)> = HashMap::new();

    let process_frame = |frame: &str,
                         text: &mut String,
                         usage: &mut Option<LlmUsage>,
                         tool_acc: &mut HashMap<usize, (String, String, String)>,
                         on_delta: &mut F| {
        for line in frame.lines() {
            let Some(payload) = line.strip_prefix("data:") else { continue };
            let payload = payload.trim();
            if payload.is_empty() || payload == "[DONE]" {
                continue;
            }
            let Ok(parsed) = serde_json::from_str::<Value>(payload) else { continue };
            let delta = &parsed["choices"][0]["delta"];
            if let Some(piece) = delta["content"].as_str() {
                if !piece.is_empty() {
                    text.push_str(piece);
                    on_delta(piece);
                }
            }
            if let Some(tcs) = delta["tool_calls"].as_array() {
                for tc in tcs {
                    let i = tc["index"].as_u64().unwrap_or(0) as usize;
                    let entry = tool_acc.entry(i).or_default();
                    if let Some(id) = tc["id"].as_str() {
                        entry.0 = id.to_string();
                    }
                    if let Some(name) = tc["function"]["name"].as_str() {
                        entry.1.push_str(name);
                    }
                    if let Some(args) = tc["function"]["arguments"].as_str() {
                        entry.2.push_str(args);
                    }
                }
            }
            if parsed["usage"].is_object() {
                *usage = Some(LlmUsage {
                    prompt_tokens: parsed["usage"]["prompt_tokens"].as_u64(),
                    completion_tokens: parsed["usage"]["completion_tokens"].as_u64(),
                });
            }
        }
    };

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| LlmError {
            kind: LlmErrorKind::Http,
            status: None,
            message: format!("AI 流式读取失败：{}", e),
        })?;
        raw_buf.extend_from_slice(&chunk);
        while let Some((idx, delim_len)) = find_sse_delimiter(&raw_buf) {
            let frame_bytes: Vec<u8> = raw_buf.drain(..idx + delim_len).collect();
            let frame = String::from_utf8_lossy(&frame_bytes[..idx]).replace("\r\n", "\n");
            process_frame(&frame, &mut text, &mut usage, &mut tool_acc, &mut on_delta);
        }
    }
    if !raw_buf.is_empty() {
        let frame = String::from_utf8_lossy(&raw_buf).replace("\r\n", "\n");
        process_frame(&frame, &mut text, &mut usage, &mut tool_acc, &mut on_delta);
    }

    let mut pairs: Vec<(usize, (String, String, String))> = tool_acc.into_iter().collect();
    pairs.sort_by_key(|(i, _)| *i);
    let tool_calls = pairs
        .into_iter()
        .filter_map(|(_, (id, name, args))| {
            if name.is_empty() {
                None
            } else {
                let final_id = if id.is_empty() {
                    format!("call_{}", &uuid::Uuid::new_v4().simple().to_string()[..8])
                } else {
                    id
                };
                let final_args = if args.is_empty() { "{}".into() } else { args };
                Some((final_id, name, final_args))
            }
        })
        .collect();

    Ok(StreamChatOutput {
        text,
        tool_calls,
        usage,
    })
}
