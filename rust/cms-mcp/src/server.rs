use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncWriteExt, BufReader};

use crate::client::CmsClient;
use crate::tools;

#[derive(Default)]
struct SessionState {
    last_active_ms: i64,
}

pub struct McpServer {
    pub client: CmsClient,
    sessions: Arc<Mutex<HashMap<String, SessionState>>>,
}

impl McpServer {
    pub fn new(client: CmsClient) -> Self {
        Self {
            client,
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn handle_rpc(&self, req: &Value) -> Option<Value> {
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let id = req.get("id").cloned();

        // 通知（无 id）处理
        if id.is_none() {
            return None;
        }
        let id = id.unwrap();
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("2025-06-18"),
                "capabilities": {
                    "tools": { "listChanged": true },
                    "resources": { "subscribe": false, "listChanged": true },
                    "prompts": { "listChanged": true }
                },
                "serverInfo": { "name": "cms-mcp", "version": "1.0.0" }
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(tools::list_tools_value()),
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                Ok(tools::call_tool(&self.client, name, &args).await)
            }
            "resources/list" => Ok(tools::list_resources_with_dicts(&self.client).await),
            "resources/templates/list" => Ok(tools::list_resource_templates_value()),
            "resources/read" => {
                let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
                tools::read_resource(&self.client, uri).await.map_err(|e| (-32002, e))
            }
            "prompts/list" => Ok(tools::list_prompts_value()),
            "prompts/get" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let empty = json!({});
                let args = params.get("arguments").unwrap_or(&empty);
                tools::get_prompt(&self.client, name, args).await.map_err(|e| (-32602, e))
            }
            "completion/complete" => {
                let argument = params.get("argument").cloned().unwrap_or_else(|| json!({}));
                let arg_name = argument.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if arg_name == "typeCode" {
                    let value = argument.get("value").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                    let codes = self.client.dict_types("completion/complete").await;
                    let filtered: Vec<Value> = codes.into_iter().filter(|c| c.to_lowercase().contains(&value)).map(Value::String).collect();
                    Ok(json!({ "completion": { "values": filtered } }))
                } else {
                    Ok(json!({ "completion": { "values": [] } }))
                }
            }
            _ => Err((-32601, format!("Method not found: {}", method))),
        };

        let response = match result {
            Ok(val) => json!({ "jsonrpc": "2.0", "id": id, "result": val }),
            Err((code, msg)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } }),
        };
        Some(response)
    }

    pub async fn serve_stdio(self: Arc<Self>) -> Result<(), String> {
        eprintln!("[cms-mcp] stdio 就绪，后端={}", self.client.config().base_url);
        let mut stdout = tokio::io::stdout();
        let mut line = String::new();

        let mut reader = BufReader::new(tokio::io::stdin());
        loop {
            line.clear();
            let n = tokio::io::AsyncBufReadExt::read_line(&mut reader, &mut line)
                .await
                .map_err(|e| format!("读取 stdin 失败: {}", e))?;
            if n == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if let Some(resp) = self.handle_rpc(&val).await {
                let mut out = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into());
                out.push('\n');
                stdout.write_all(out.as_bytes()).await.map_err(|e| format!("写入 stdout 失败: {}", e))?;
                stdout.flush().await.map_err(|e| format!("flush stdout 失败: {}", e))?;
            }
        }
        Ok(())
    }

    pub async fn serve_http(self: Arc<Self>, port: u16) -> Result<(), String> {
        let host = std::env::var("CMS_MCP_HTTP_HOST").unwrap_or_else(|_| "127.0.0.1".into());
        let host = host.trim();
        let token = std::env::var("CMS_MCP_HTTP_TOKEN").unwrap_or_default().trim().to_string();
        let is_loopback = matches!(host, "127.0.0.1" | "::1" | "localhost");
        if token.is_empty() && !is_loopback {
            return Err("拒绝启动：CMS_MCP_HTTP_HOST 非回环地址时必须设置 CMS_MCP_HTTP_TOKEN".into());
        }
        if token.is_empty() {
            eprintln!("[cms-mcp] 警告：HTTP 模式未设置 CMS_MCP_HTTP_TOKEN，仅能本机访问（{}），不做鉴权。", host);
        }

        let state = Arc::new(HttpState {
            server: self.clone(),
            expected_token: token,
        });
        let ttl_ms: i64 = (std::env::var("CMS_MCP_SESSION_TTL_MIN").ok().and_then(|s| s.parse::<f64>().ok()).unwrap_or(30.0) * 60_000.0) as i64;
        if ttl_ms > 0 {
            let sessions = self.sessions.clone();
            tokio::spawn(async move {
                let interval_ms = (ttl_ms as u64).min(5 * 60_000).max(200);
                let mut ticker = tokio::time::interval(std::time::Duration::from_millis(interval_ms));
                loop {
                    ticker.tick().await;
                    let cutoff = chrono::Utc::now().timestamp_millis() - ttl_ms;
                    sessions.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, s| s.last_active_ms >= cutoff);
                }
            });
        }
        let app = Router::new()
            .route(
                "/mcp",
                axum::routing::any(|State(st): State<Arc<HttpState>>, req: axum::http::Request<axum::body::Body>| async move {
                    mcp_http_handler(State(st), req).await
                }),
            )
            .fallback(|| async { (StatusCode::NOT_FOUND, axum::Json(json!({ "error": "not found, use /mcp" }))) })
            .with_state(state);

        let bind_host = match host {
            "localhost" => "127.0.0.1",
            "::1" => "[::1]",
            other => other,
        };
        let addr: std::net::SocketAddr = format!("{}:{}", bind_host, port)
            .parse()
            .map_err(|e| format!("非法监听地址: {}", e))?;
        let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| format!("绑定 {} 失败: {}", addr, e))?;
        eprintln!("[cms-mcp] HTTP 就绪：http://{}/mcp", addr);
        axum::serve(listener, app).await.map_err(|e| format!("HTTP 服务异常: {}", e))
    }
}

struct HttpState {
    server: Arc<McpServer>,
    expected_token: String,
}

fn is_initialize(val: &Value) -> bool {
    val.get("method").and_then(|m| m.as_str()) == Some("initialize")
}

fn is_allowed_loopback_origin(origin: &str) -> bool {
    let Ok(parsed) = url::Url::parse(origin.trim()) else {
        return false;
    };
    match parsed.scheme() {
        "http" | "https" => matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")),
        "app" => matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "tauri.localhost") | None),
        _ => false,
    }
}

async fn mcp_http_handler(
    State(st): State<Arc<HttpState>>,
    req: Request,
) -> Response {
    let headers: HeaderMap = req.headers().clone();

    // 防浏览器 CSRF / DNS Rebinding：若请求携带 Origin（浏览器跨站简单请求），必须是本机回环来源；
    // 非浏览器 MCP 客户端（curl / Claude Desktop / stdio bridge）默认不带 Origin，不受影响。
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if !is_allowed_loopback_origin(origin) {
            return (
                StatusCode::FORBIDDEN,
                axum::Json(json!({ "error": "forbidden: 拒绝非本机来源 Origin 的跨站 MCP 请求" })),
            )
                .into_response();
        }
    }
    // POST 请求若带 body 必须是 application/json（或缺省）；拒绝 text/plain 简单跨站请求走私
    if req.method() == axum::http::Method::POST {
        if let Some(ct) = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) {
            if !ct.to_lowercase().contains("application/json") {
                return (
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    axum::Json(json!({ "error": "content-type must be application/json" })),
                )
                    .into_response();
            }
        }
    }
    if !st.expected_token.is_empty() {
        let bearer_ok = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .map(|t| t.trim() == st.expected_token)
            .unwrap_or(false);
        let x_mcp_ok = headers
            .get("x-mcp-token")
            .and_then(|v| v.to_str().ok())
            .map(|t| t.trim() == st.expected_token)
            .unwrap_or(false);
        if !bearer_ok && !x_mcp_ok {
            return (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, "Bearer")],
                axum::Json(json!({ "error": "unauthorized: 需要 Bearer Token（CMS_MCP_HTTP_TOKEN）" })),
            )
                .into_response();
        }
    }

    let method = req.method().clone();
    let sid = headers.get("mcp-session-id").and_then(|v| v.to_str().ok()).map(|s| s.to_string());

    if method == axum::http::Method::GET || method == axum::http::Method::DELETE {
        if let Some(id) = sid {
            if st.server.sessions.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&id) {
                if method == axum::http::Method::DELETE {
                    st.server.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                }
                return (StatusCode::OK, axum::Json(json!({}))).into_response();
            }
            return (StatusCode::NOT_FOUND, axum::Json(json!({ "error": "session not found（会话已过期，请重新 initialize）" }))).into_response();
        }
        return (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": "bad request: 缺少 Mcp-Session-Id（先发送 initialize 请求）" }))).into_response();
    }

    let bytes: Bytes = match axum::body::to_bytes(req.into_body(), 4 * 1024 * 1024).await {
        Ok(b) => b,
        Err(e) => return (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": e.to_string() }))).into_response(),
    };
    let body: Value = if bytes.is_empty() { json!({}) } else {
        match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(e) => return (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": e.to_string() }))).into_response(),
        }
    };

    // 处理批量 JSON-RPC 数组：必须先有合法会话（防无会话绕过）
    if let Some(arr) = body.as_array() {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let has_valid_session = sid
            .as_ref()
            .map(|id| {
                let mut sessions = st.server.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = sessions.get_mut(id) {
                    s.last_active_ms = now_ms;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if !has_valid_session {
            return (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": "batch 请求需要有效的 Mcp-Session-Id（请先 initialize）" }))).into_response();
        }
        let mut out = Vec::new();
        for item in arr {
            if let Some(r) = st.server.handle_rpc(item).await {
                out.push(r);
            }
        }
        return (StatusCode::OK, axum::Json(Value::Array(out))).into_response();
    }

    if let Some(existing_sid) = sid.as_ref() {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let exists = {
            let mut sessions = st.server.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(s) = sessions.get_mut(existing_sid) {
                s.last_active_ms = now_ms;
                true
            } else {
                false
            }
        };
        if !exists {
            return (StatusCode::NOT_FOUND, axum::Json(json!({ "error": "session not found（会话已过期，请重新 initialize）" }))).into_response();
        }
        if body.get("id").is_none() {
            return StatusCode::ACCEPTED.into_response();
        }
        if let Some(resp) = st.server.handle_rpc(&body).await {
            let mut r = (StatusCode::OK, axum::Json(resp)).into_response();
            if let Ok(hv) = HeaderValue::from_str(existing_sid) {
                r.headers_mut().insert("mcp-session-id", hv);
            }
            return r;
        }
        return StatusCode::ACCEPTED.into_response();
    }

    if method == axum::http::Method::POST && is_initialize(&body) {
        const MAX_MCP_SESSIONS: usize = 256;
        const SESSION_TTL_MS: i64 = 30 * 60 * 1000;
        let now_ms = chrono::Utc::now().timestamp_millis();
        let new_sid = uuid::Uuid::new_v4().to_string();
        {
            let mut sessions = st.server.sessions.lock().unwrap_or_else(|e| e.into_inner());
            sessions.retain(|_, s| now_ms - s.last_active_ms < SESSION_TTL_MS);
            if sessions.len() >= MAX_MCP_SESSIONS {
                if let Some(oldest_key) = sessions
                    .iter()
                    .min_by_key(|(_, s)| s.last_active_ms)
                    .map(|(k, _)| k.clone())
                {
                    sessions.remove(&oldest_key);
                }
            }
            sessions.insert(new_sid.clone(), SessionState { last_active_ms: now_ms });
        }
        let resp = st.server.handle_rpc(&body).await.unwrap_or_else(|| json!({}));
        let mut r = (StatusCode::OK, axum::Json(resp)).into_response();
        if let Ok(hv) = HeaderValue::from_str(&new_sid) {
            r.headers_mut().insert("mcp-session-id", hv);
        }
        r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        return r;
    }

    (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": "bad request: 缺少 Mcp-Session-Id（先发送 initialize 请求）" }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::is_allowed_loopback_origin;

    #[test]
    fn loopback_origin_rejects_prefix_spoofing() {
        assert!(is_allowed_loopback_origin("http://localhost:5173"));
        assert!(is_allowed_loopback_origin("https://127.0.0.1:8080"));
        assert!(is_allowed_loopback_origin("http://[::1]:3000"));
        assert!(is_allowed_loopback_origin("app://localhost"));
        assert!(!is_allowed_loopback_origin("app://evil.com"));
        assert!(!is_allowed_loopback_origin("http://localhost.evil.com"));
        assert!(!is_allowed_loopback_origin("http://127.0.0.1.evil.com"));
        assert!(!is_allowed_loopback_origin("https://evil.com"));
    }
}
