use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use serde_json::{json, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use crate::config::CmsConfig;

pub const MCP_ACTOR_HEADER: &str = "x-cms-actor";
pub const MCP_TOOL_HEADER: &str = "x-cms-tool";
pub const MCP_ACTOR: &str = "mcp";

#[derive(Debug)]
pub struct CmsApiError {
    pub code: i32,
    pub message: String,
}

impl std::fmt::Display for CmsApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[CMS {}] {}", self.code, self.message)
    }
}

#[derive(Clone)]
pub struct CmsClient {
    inner: Arc<ClientInner>,
}

struct ClientInner {
    pub config: CmsConfig,
    pub http: reqwest::Client,
    pub token: Mutex<Option<String>>,
    pub scope_cache: Mutex<Option<(String, UserScope, std::time::Instant)>>,
}

#[derive(Clone, Debug)]
pub struct UserScope {
    pub is_super_admin: bool,
    pub permissions: Vec<String>,
}

impl CmsClient {
    pub fn new(config: CmsConfig) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("初始化 HTTP 客户端失败: {}", e))?;
        Ok(Self {
            inner: Arc::new(ClientInner {
                token: Mutex::new(config.token.clone()),
                config,
                http,
                scope_cache: Mutex::new(None),
            }),
        })
    }

    pub fn config(&self) -> &CmsConfig {
        &self.inner.config
    }

    fn build_url(&self, path: &str, query: Option<&Value>) -> Result<reqwest::Url, String> {
        let clean = path.trim_start_matches('/');
        let base = format!("{}/{}", self.inner.config.base_url, clean);
        let mut url = reqwest::Url::parse(&base).map_err(|e| format!("非法 URL {}: {}", base, e))?;
        if let Some(Value::Object(map)) = query {
            let has_non_empty = map.values().any(|v| !v.is_null() && v.as_str() != Some(""));
            if has_non_empty {
                let mut pairs = url.query_pairs_mut();
                for (k, v) in map {
                    if v.is_null() {
                        continue;
                    }
                    let s = match v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    if s.is_empty() {
                        continue;
                    }
                    if let Value::Array(arr) = v {
                        for item in arr {
                            let is = item.as_str().map(|x| x.to_string()).unwrap_or_else(|| item.to_string());
                            pairs.append_pair(k, &is);
                        }
                    } else {
                        pairs.append_pair(k, &s);
                    }
                }
            }
        }
        Ok(url)
    }

    fn base_headers(&self, token: &str, tool: &str, project_id: Option<&str>, json_body: bool) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(ACCEPT, HeaderValue::from_static("application/json"));
        h.insert("x-cms-actor", HeaderValue::from_static(MCP_ACTOR));
        if let Ok(hv) = HeaderValue::from_str(tool) {
            h.insert(MCP_TOOL_HEADER, hv);
        }
        if let Ok(hv) = HeaderValue::from_str(&format!("Bearer {}", token)) {
            h.insert(AUTHORIZATION, hv);
        }
        if let Some(pid) = project_id.or(self.inner.config.project_id.as_deref()) {
            if !pid.is_empty() {
                if let Ok(hv) = HeaderValue::from_str(pid) {
                    h.insert("x-project-id", hv);
                }
            }
        }
        if json_body {
            h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        }
        h
    }

    async fn login(&self, tool: &str) -> Result<String, CmsApiError> {
        let mut guard = self.inner.token.lock().await;
        if let Some(t) = guard.as_ref() {
            return Ok(t.clone());
        }
        let (Some(u), Some(p)) = (&self.inner.config.username, &self.inner.config.password) else {
            return Err(CmsApiError { code: 1401, message: "未登录且未配置 CMS_USERNAME/CMS_PASSWORD 或 CMS_TOKEN (/auth/login)".into() });
        };
        let url = self.build_url("/auth/login", None).map_err(|message| CmsApiError { code: 1500, message })?;
        let mut h = HeaderMap::new();
        h.insert(ACCEPT, HeaderValue::from_static("application/json"));
        h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        h.insert("x-cms-actor", HeaderValue::from_static(MCP_ACTOR));
        if let Ok(hv) = HeaderValue::from_str(tool) {
            h.insert(MCP_TOOL_HEADER, hv);
        }
        let res = self.inner.http
            .post(url)
            .headers(h)
            .json(&json!({ "username": u, "password": p }))
            .timeout(self.inner.config.timeout())
            .send()
            .await
            .map_err(|e| CmsApiError { code: 1500, message: format!("请求后端失败：{}", e) })?;
        let val: Value = res.json().await.map_err(|_| CmsApiError { code: 1500, message: "登录响应格式异常（缺少 code）".into() })?;
        let code = val.get("code").and_then(|c| c.as_i64()).unwrap_or(-1);
        let token = val.get("data").and_then(|d| d.get("token")).and_then(|t| t.as_str()).unwrap_or("");
        if code != 0 || token.is_empty() {
            let msg = val.get("message").and_then(|m| m.as_str()).unwrap_or("登录失败").to_string();
            return Err(CmsApiError { code: if code != -1 { code as i32 } else { 1401 }, message: msg });
        }
        *guard = Some(token.to_string());
        Ok(token.to_string())
    }

    async fn ensure_token(&self, tool: &str) -> Result<String, CmsApiError> {
        let cur = self.inner.token.lock().await.clone();
        match cur {
            Some(t) => Ok(t),
            None => self.login(tool).await,
        }
    }

    pub async fn request_json(&self, path: &str, method: &str, query: Option<&Value>, project_id: Option<&str>, body: Option<&Value>, tool: &str) -> Result<Value, CmsApiError> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let token = self.ensure_token(tool).await?;
            let url = self.build_url(path, query).map_err(|message| CmsApiError { code: 1500, message })?;
            let mut req = self.inner.http.request(method.parse().unwrap_or(reqwest::Method::GET), url)
                .headers(self.base_headers(&token, tool, project_id, body.is_some()))
                .timeout(self.inner.config.timeout());
            if let Some(b) = body {
                req = req.json(b);
            }
            let res = req.send().await.map_err(|e| CmsApiError { code: 1500, message: format!("请求后端失败：{}", e) })?;
            if res.status().as_u16() == 401 && attempt == 1 {
                let mut g = self.inner.token.lock().await;
                *g = None;
                drop(g);
                continue;
            }
            let st = res.status().as_u16() as i64;
            let text = res.text().await.map_err(|e| CmsApiError { code: 1500, message: e.to_string() })?;
            let env: Value = serde_json::from_str(&text).map_err(|_| CmsApiError { code: st as i32, message: format!("非 JSON 响应：{}", text.chars().take(200).collect::<String>()) })?;
            let code = env.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
            if code == 1401 && attempt == 1 {
                let mut g = self.inner.token.lock().await;
                *g = None;
                drop(g);
                continue;
            }
            if code != 0 {
                let msg = env.get("message").and_then(|m| m.as_str()).unwrap_or("请求失败").to_string();
                return Err(CmsApiError { code: code as i32, message: msg });
            }
            return Ok(env.get("data").cloned().unwrap_or(Value::Null));
        }
    }

    pub async fn profile(&self, tool: &str) -> Result<Value, CmsApiError> {
        self.request_json("/auth/profile", "GET", None, None, None, tool).await
    }

    pub async fn scope(&self, tool: &str) -> Result<UserScope, CmsApiError> {
        const SCOPE_CACHE_TTL: Duration = Duration::from_secs(60);
        let token = self.ensure_token(tool).await?;
        if let Some((cached_tok, scope, fetched_at)) = self.inner.scope_cache.lock().await.as_ref() {
            if cached_tok == &token && fetched_at.elapsed() < SCOPE_CACHE_TTL {
                return Ok(scope.clone());
            }
        }
        let raw = self.profile(tool).await?;
        let scope = UserScope {
            is_super_admin: raw.get("isSuperAdmin").and_then(|v| v.as_bool()).unwrap_or(false),
            permissions: raw.get("permissions").and_then(|v| v.as_array()).map(|arr| {
                arr.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()
            }).unwrap_or_default(),
        };
        *self.inner.scope_cache.lock().await = Some((token, scope.clone(), std::time::Instant::now()));
        Ok(scope)
    }

    pub async fn dict_options(&self, type_code: &str, tool: &str) -> Result<Value, CmsApiError> {
        let data = self.request_json(&format!("/dict/options/{}", urlencoding(type_code)), "GET", None, None, None, tool).await?;
        Ok(if data.is_array() { data } else { json!([]) })
    }

    pub async fn dict_types(&self, tool: &str) -> Vec<String> {
        let Ok(data) = self.request_json("/dict/types", "GET", None, None, None, tool).await else { return Vec::new() };
        let rows = if let Some(a) = data.as_array() { a.clone() } else {
            data.get("list").or_else(|| data.get("rows")).and_then(|v| v.as_array()).cloned().unwrap_or_default()
        };
        rows.iter().filter_map(|r| {
            r.as_str().map(|s| s.to_string()).or_else(|| {
                r.get("typeCode").or_else(|| r.get("code")).or_else(|| r.get("value")).and_then(|v| v.as_str()).map(|s| s.to_string())
            })
        }).filter(|s| !s.is_empty()).collect()
    }

    pub async fn context_doc(&self, key: &str, tool: &str) -> Result<Value, CmsApiError> {
        self.request_json(&format!("/ai/context/{}", urlencoding(key)), "GET", None, None, None, tool).await
    }

    pub async fn prompt_text(&self, key: &str, args: &Value, tool: &str) -> Result<String, CmsApiError> {
        let mut q = serde_json::Map::new();
        if let Some(obj) = args.as_object() {
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    if !s.is_empty() { q.insert(k.clone(), json!(s)); }
                }
            }
        }
        let data = self.request_json(&format!("/ai/prompts/{}", urlencoding(key)), "GET", Some(&Value::Object(q)), None, None, tool).await?;
        Ok(data.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string())
    }

    /// 流式下载二进制到 `exportDir`（先写 `.part` 临时文件再落位），返回 `{ filePath, bytes, filename }`。
    pub async fn download(&self, path: &str, query: Option<&Value>, project_id: Option<&str>, filename_hint: &str, timeout_ms: u64, tool: &str) -> Result<Value, CmsApiError> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let token = self.ensure_token(tool).await?;
            let url = self.build_url(path, query).map_err(|message| CmsApiError { code: 1500, message })?;
            let timeout = Duration::from_millis(timeout_ms.max(1));
            let res = self.inner.http.get(url)
                .headers(self.base_headers(&token, tool, project_id, false))
                .timeout(timeout)
                .send()
                .await
                .map_err(|e| CmsApiError { code: 1500, message: format!("下载失败：{}", e) })?;
            if res.status().as_u16() == 401 && attempt == 1 {
                *self.inner.token.lock().await = None;
                continue;
            }
            if !res.status().is_success() {
                let st = res.status().as_u16();
                let text = res.text().await.unwrap_or_default();
                return Err(CmsApiError { code: st as i32, message: format!("下载失败：{}", text.chars().take(200).collect::<String>()) });
            }
            let header_filename = res.headers().get("content-disposition")
                .and_then(|v| v.to_str().ok())
                .and_then(pick_filename_from_disposition);
            let filename = header_filename.unwrap_or_else(|| filename_hint.to_string());
            tokio::fs::create_dir_all(&self.inner.config.export_dir).await.map_err(|e| CmsApiError { code: 1500, message: format!("创建导出目录失败：{}", e) })?;
            let target = unique_path(&self.inner.config.export_dir, &filename).await;
            let tmp_target = std::path::PathBuf::from(format!("{}.part", target.to_string_lossy()));

            let mut file = tokio::fs::File::create(&tmp_target).await.map_err(|e| CmsApiError { code: 1500, message: format!("写入临时文件失败：{}", e) })?;
            let mut stream = res.bytes_stream();
            let mut total = 0u64;
            use futures_util::StreamExt;
            let write_res: Result<(), CmsApiError> = async {
                while let Some(chunk) = stream.next().await {
                    let c = chunk.map_err(|e| CmsApiError { code: 1500, message: format!("读取下载流失败：{}", e) })?;
                    file.write_all(&c).await.map_err(|e| CmsApiError { code: 1500, message: format!("写盘失败：{}", e) })?;
                    total += c.len() as u64;
                }
                file.flush().await.map_err(|e| CmsApiError { code: 1500, message: format!("flush 失败：{}", e) })?;
                Ok(())
            }.await;
            drop(file);
            if let Err(e) = write_res {
                let _ = tokio::fs::remove_file(&tmp_target).await;
                return Err(e);
            }
            let _ = tokio::fs::remove_file(&target).await;
            if let Err(e) = tokio::fs::rename(&tmp_target, &target).await {
                let _ = tokio::fs::remove_file(&tmp_target).await;
                return Err(CmsApiError { code: 1500, message: format!("落盘改名失败：{}", e) });
            }
            return Ok(json!({
                "filePath": target.to_string_lossy(),
                "bytes": total,
                "filename": target.file_name().map(|s| s.to_string_lossy()).unwrap_or_default(),
            }));
        }
    }

    /// 流式 multipart 上传：先 stat 检查大小上限 `CMS_MAX_UPLOAD_MB`，超限本地拒绝（错误文案与 TS 版一致），再流式发送。
    pub async fn upload(&self, path: &str, file_path: &Path, query: Option<&Value>, project_id: Option<&str>, timeout_ms: u64, tool: &str) -> Result<Value, CmsApiError> {
        let abs = if file_path.is_absolute() { file_path.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(file_path) };
        if !abs.exists() {
            return Err(CmsApiError { code: 1500, message: format!("文件不存在：{}", abs.display()) });
        }
        let meta = tokio::fs::metadata(&abs).await.map_err(|e| CmsApiError { code: 1500, message: format!("读取文件信息失败：{}", e) })?;
        let limit = self.inner.config.max_upload_bytes;
        if meta.len() > limit {
            let mb = meta.len() as f64 / 1024.0 / 1024.0;
            let limit_mb = limit as f64 / 1024.0 / 1024.0;
            return Err(CmsApiError {
                code: 1500,
                message: format!("文件过大：{:.1}MB 超过上限 {:.0}MB（可用 CMS_MAX_UPLOAD_MB 调整）", mb, limit_mb),
            });
        }
        let filename = abs.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "file.xlsx".into());
        let timeout = Duration::from_millis(timeout_ms.max(1));

        for attempt in 1..=2 {
            let token = self.ensure_token(tool).await?;
            let url = self.build_url(path, query).map_err(|message| CmsApiError { code: 1500, message })?;
            let cur_file = tokio::fs::File::open(&abs).await.map_err(|e| CmsApiError { code: 1500, message: format!("打开文件失败：{}", e) })?;
            let part = reqwest::multipart::Part::stream_with_length(reqwest::Body::from(cur_file), meta.len()).file_name(filename.clone());
            let form = reqwest::multipart::Form::new().part("file", part);
            let res = self.inner.http.post(url)
                .headers(self.base_headers(&token, tool, project_id, false))
                .multipart(form)
                .timeout(timeout)
                .send()
                .await
                .map_err(|e| CmsApiError { code: 1500, message: format!("上传请求失败：{}", e) })?;
            if res.status().as_u16() == 401 && attempt == 1 {
                *self.inner.token.lock().await = None;
                continue;
            }
            let st = res.status().as_u16() as i64;
            let text = res.text().await.map_err(|e| CmsApiError { code: 1500, message: e.to_string() })?;
            let env: Value = serde_json::from_str(&text).map_err(|_| CmsApiError {
                code: st as i32,
                message: format!("非 JSON 响应：{}", text.chars().take(200).collect::<String>()),
            })?;
            if env.get("code").and_then(|c| c.as_i64()).unwrap_or(-1) != 0 {
                let code = env.get("code").and_then(|c| c.as_i64()).unwrap_or(st) as i32;
                let msg = env.get("message").and_then(|m| m.as_str()).unwrap_or("导入失败").to_string();
                return Err(CmsApiError { code, message: msg });
            }
            return Ok(env.get("data").cloned().unwrap_or(Value::Null));
        }
        Err(CmsApiError { code: 1401, message: "登录失效，请重新登录".into() })
    }
}

fn urlencoding(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::urlencoding;

    #[test]
    fn urlencoding_handles_reserved_and_utf8_safely() {
        assert_eq!(urlencoding("a/b?c=1#frag"), "a%2Fb%3Fc%3D1%23frag");
        assert_eq!(urlencoding("项目 类型"), "%E9%A1%B9%E7%9B%AE%20%E7%B1%BB%E5%9E%8B");
    }
}

fn pick_filename_from_disposition(cd: &str) -> Option<String> {
    for part in cd.split(';') {
        let p = part.trim();
        if let Some(rest) = p.strip_prefix("filename*=UTF-8''").or_else(|| p.strip_prefix("filename*=utf-8''")) {
            if let Ok(decoded) = urlencoding_decode(rest) {
                return Some(sanitize_filename(&decoded));
            }
            return Some(sanitize_filename(rest));
        }
    }
    for part in cd.split(';') {
        let p = part.trim();
        if let Some(rest) = p.strip_prefix("filename=") {
            let v = rest.trim_matches('"');
            return Some(sanitize_filename(v));
        }
    }
    None
}

fn urlencoding_decode(s: &str) -> Result<String, ()> {
    percent_decode_str(s)
}

fn percent_decode_str(s: &str) -> Result<String, ()> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).map_err(|_| ())?;
            let v = u8::from_str_radix(hex, 16).map_err(|_| ())?;
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ())
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name.chars().filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control()).collect();
    if cleaned.trim().is_empty() { "download".into() } else { cleaned.trim().to_string() }
}

async fn unique_path(dir: &Path, filename: &str) -> PathBuf {
    let clean = sanitize_filename(filename);
    let p = dir.join(&clean);
    if !p.exists() {
        return p;
    }
    let stem = Path::new(&clean).file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
    let ext = Path::new(&clean).extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
    for i in 1..10_000 {
        let cand = dir.join(format!("{}-{}{}", stem, i, ext));
        if !cand.exists() {
            return cand;
        }
    }
    dir.join(format!("{}-{}{}", stem, uuid::Uuid::new_v4().simple(), ext))
}

pub fn io_err_to_string(e: io::Error) -> String {
    e.to_string()
}
