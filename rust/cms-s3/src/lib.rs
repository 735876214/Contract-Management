//! 轻量 S3 兼容客户端（AWS S3 / MinIO / 阿里云 OSS / 腾讯云 COS · S3 协议）。
//!
//! 仅依赖 `reqwest + hmac + sha2 + hex` 实现 SigV4 签名、对象 PUT/GET/DELETE 与 ListObjectsV2，
//! 避免引入过重的云厂商 SDK。

use chrono::Utc;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;

type HmacSha256 = Hmac<Sha256>;

fn default_prefix() -> String {
    "cms/v1".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct S3Config {
    pub endpoint: String,
    #[serde(default = "default_region")]
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    #[serde(default = "default_prefix")]
    pub prefix: String,
    #[serde(default = "default_true")]
    pub force_path_style: bool,
}

impl std::fmt::Debug for S3Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Config")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("access_key", &self.access_key)
            .field("secret_key", &"[REDACTED]")
            .field("prefix", &self.prefix)
            .field("force_path_style", &self.force_path_style)
            .finish()
    }
}

fn default_region() -> String {
    "us-east-1".to_string()
}

impl S3Config {
    pub fn normalized(mut self) -> Self {
        self.endpoint = self.endpoint.trim().trim_end_matches('/').to_string();
        self.region = if self.region.trim().is_empty() { "us-east-1".into() } else { self.region.trim().to_string() };
        self.bucket = self.bucket.trim().to_string();
        self.access_key = self.access_key.trim().to_string();
        self.secret_key = self.secret_key.trim().to_string();
        self.prefix = self.prefix.trim().trim_matches('/').to_string();
        if self.prefix.is_empty() {
            self.prefix = default_prefix();
        }
        self
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.endpoint.is_empty() {
            return Err("S3 endpoint 不能为空".into());
        }
        if !(self.endpoint.starts_with("http://") || self.endpoint.starts_with("https://")) {
            return Err("S3 endpoint 必须以 http:// 或 https:// 开头".into());
        }
        if self.bucket.is_empty() {
            return Err("S3 bucket 不能为空".into());
        }
        if self.access_key.is_empty() || self.secret_key.is_empty() {
            return Err("S3 accessKey / secretKey 不能为空".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct S3Object {
    pub key: String,
    pub size: i64,
    pub etag: String,
}

#[derive(Clone)]
pub struct S3Client {
    cfg: S3Config,
    http: reqwest::Client,
}

pub fn uri_encode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.as_bytes() {
        let c = *b as char;
        let keep = c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') || (!encode_slash && c == '/');
        if keep {
            out.push(c);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("hmac key");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn signing_key(secret: &str, date: &str, region: &str, service: &str) -> Vec<u8> {
    let k_date = hmac_sha256(format!("AWS4{}", secret).as_bytes(), date.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    hmac_sha256(&k_service, b"aws4_request")
}

fn canonical_query_string(query: &[(&str, &str)]) -> String {
    let mut pairs: Vec<(String, String)> = query
        .iter()
        .map(|(k, v)| (uri_encode(k, true), uri_encode(v, true)))
        .collect();
    pairs.sort();
    pairs
        .into_iter()
        .map(|(k, v)| format!("{}={}", k, v))
        .collect::<Vec<_>>()
        .join("&")
}

fn compute_signature(
    method: &str,
    canonical_uri: &str,
    query: &[(&str, &str)],
    host_header: &str,
    payload: &[u8],
    cfg: &S3Config,
    amz_date: &str,
) -> (String, String) {
    let payload_hash = hex::encode(Sha256::digest(payload));
    compute_signature_with_hash(method, canonical_uri, &canonical_query_string(query), host_header, &payload_hash, cfg, amz_date)
}

fn compute_signature_with_hash(
    method: &str,
    canonical_uri: &str,
    cq: &str,
    host_header: &str,
    payload_hash: &str,
    cfg: &S3Config,
    amz_date: &str,
) -> (String, String) {
    let payload_hash = payload_hash.to_string();
    let date = &amz_date[..8];
    let canonical_headers = format!(
        "host:{}\nx-amz-content-sha256:{}\nx-amz-date:{}\n",
        host_header, payload_hash, amz_date
    );
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        method, canonical_uri, cq, canonical_headers, signed_headers, payload_hash
    );
    let scope = format!("{}/{}/s3/aws4_request", date, cfg.region);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{}\n{}",
        amz_date,
        scope,
        hex::encode(Sha256::digest(canonical_request.as_bytes()))
    );
    let key = signing_key(&cfg.secret_key, date, &cfg.region, "s3");
    let signature = hex::encode(hmac_sha256(&key, string_to_sign.as_bytes()));
    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
        cfg.access_key, scope, signed_headers, signature
    );
    (payload_hash, auth)
}

pub fn xml_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn extract_blocks<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        let Some(end) = after.find(&close) else { break };
        out.push(&after[..end]);
        rest = &after[end + close.len()..];
    }
    out
}

fn xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml_unescape(&xml[start..end]))
}

pub fn parse_list_objects_xml(xml: &str) -> (Vec<S3Object>, Option<String>) {
    let objects = extract_blocks(xml, "Contents")
        .into_iter()
        .filter_map(|block| {
            let key = xml_tag(block, "Key")?;
            let size = xml_tag(block, "Size").and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
            let etag = xml_tag(block, "ETag").unwrap_or_default();
            Some(S3Object { key, size, etag })
        })
        .collect();
    let next = xml_tag(xml, "NextContinuationToken");
    (objects, next)
}

fn is_transient_status(code: u16) -> bool {
    code == 429 || (500..=599).contains(&code)
}

async fn send_with_retry<F, Fut>(mut make_req: F) -> Result<reqwest::Response, reqwest::Error>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<reqwest::Response, reqwest::Error>>,
{
    let delays_ms = [200u64, 500u64];
    for (attempt, delay) in delays_ms.iter().enumerate() {
        match make_req().await {
            Ok(resp) if !is_transient_status(resp.status().as_u16()) => return Ok(resp),
            Ok(_resp) if attempt < delays_ms.len() => {
                tokio::time::sleep(Duration::from_millis(*delay)).await;
            }
            Ok(resp) => return Ok(resp),
            Err(e) if attempt < delays_ms.len() && (e.is_timeout() || e.is_connect()) => {
                tokio::time::sleep(Duration::from_millis(*delay)).await;
            }
            Err(e) => return Err(e),
        }
    }
    make_req().await
}

impl S3Client {
    pub fn new(cfg: S3Config) -> Result<Self, String> {
        let cfg = cfg.normalized();
        cfg.validate()?;
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| format!("初始化 HTTP 客户端失败: {}", e))?;
        Ok(Self { cfg, http })
    }

    fn endpoint_parts(&self) -> Result<(String, String, Option<u16>, String), String> {
        let url = reqwest::Url::parse(&self.cfg.endpoint).map_err(|e| format!("非法 endpoint: {}", e))?;
        let scheme = url.scheme().to_string();
        if scheme != "http" && scheme != "https" {
            return Err("S3 endpoint 仅支持 http/https".into());
        }
        let host = url.host_str().ok_or_else(|| "S3 endpoint 缺少主机名".to_string())?.to_string();
        let base_path = url.path().trim_end_matches('/').to_string();
        Ok((scheme, host, url.port(), base_path))
    }

    fn build_target(&self, key: Option<&str>, query: &[(&str, &str)]) -> Result<(String, String, String), String> {
        let (scheme, host, port, base_path) = self.endpoint_parts()?;
        let port_suffix = port.map(|p| format!(":{}", p)).unwrap_or_default();
        let encoded_key = key.map(|k| uri_encode(k, false)).unwrap_or_default();
        let (host_header, canonical_uri) = if self.cfg.force_path_style {
            let host_header = format!("{}{}", host, port_suffix);
            let bucket_uri = format!("{}/{}", base_path, self.cfg.bucket);
            let canonical_uri = if encoded_key.is_empty() {
                if bucket_uri.is_empty() { "/".into() } else { bucket_uri }
            } else {
                format!("{}/{}", bucket_uri, encoded_key)
            };
            (host_header, canonical_uri)
        } else {
            let host_header = format!("{}.{}{}", self.cfg.bucket, host, port_suffix);
            let canonical_uri = if encoded_key.is_empty() {
                if base_path.is_empty() { "/".into() } else { base_path.clone() }
            } else {
                format!("{}/{}", base_path, encoded_key)
            };
            (host_header, canonical_uri)
        };
        let cq = canonical_query_string(query);
        let url = if cq.is_empty() {
            format!("{}://{}{}", scheme, host_header, canonical_uri)
        } else {
            format!("{}://{}{}?{}", scheme, host_header, canonical_uri, cq)
        };
        Ok((url, canonical_uri, host_header))
    }

    fn signed_headers(
        &self,
        method: &str,
        canonical_uri: &str,
        query: &[(&str, &str)],
        host_header: &str,
        payload: &[u8],
    ) -> (String, String, String) {
        let amz_date = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let (payload_hash, auth) = compute_signature(method, canonical_uri, query, host_header, payload, &self.cfg, &amz_date);
        (payload_hash, auth, amz_date)
    }

    pub async fn put_object(&self, key: &str, bytes: Vec<u8>, content_type: Option<&str>) -> Result<String, String> {
        let (url, canonical_uri, host_header) = self.build_target(Some(key), &[])?;
        let (payload_hash, auth, amz_date) = self.signed_headers("PUT", &canonical_uri, &[], &host_header, &bytes);
        let mut req = self
            .http
            .put(&url)
            .header("x-amz-date", &amz_date)
            .header("x-amz-content-sha256", &payload_hash)
            .header("authorization", &auth)
            .header("content-length", bytes.len().to_string());
        if let Some(ct) = content_type {
            req = req.header("content-type", ct);
        }
        let resp = req.body(bytes).send().await.map_err(|e| format!("S3 PUT {} 失败: {}", key, e))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("S3 PUT {} 失败: HTTP {} {}", key, status.as_u16(), text.chars().take(200).collect::<String>()));
        }
        let etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim_matches('"').to_string());
        Ok(etag.unwrap_or(payload_hash))
    }

    pub async fn get_object(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
        let (url, canonical_uri, host_header) = self.build_target(Some(key), &[])?;
        let (payload_hash, auth, amz_date) = self.signed_headers("GET", &canonical_uri, &[], &host_header, b"");
        let resp = self
            .http
            .get(&url)
            .header("x-amz-date", &amz_date)
            .header("x-amz-content-sha256", &payload_hash)
            .header("authorization", &auth)
            .send()
            .await
            .map_err(|e| format!("S3 GET {} 失败: {}", key, e))?;
        let status = resp.status();
        if status.as_u16() == 404 {
            return Ok(None);
        }
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("S3 GET {} 失败: HTTP {} {}", key, status.as_u16(), text.chars().take(200).collect::<String>()));
        }
        let bytes = resp.bytes().await.map_err(|e| format!("读取 S3 对象 {} 失败: {}", key, e))?;
        Ok(Some(bytes.to_vec()))
    }

    pub async fn head_object(&self, key: &str) -> Result<Option<u64>, String> {
        let (url, canonical_uri, host_header) = self.build_target(Some(key), &[])?;
        let resp = send_with_retry(|| {
            let (payload_hash, auth, amz_date) = self.signed_headers("HEAD", &canonical_uri, &[], &host_header, b"");
            self.http
                .head(&url)
                .header("x-amz-date", amz_date)
                .header("x-amz-content-sha256", payload_hash)
                .header("authorization", auth)
                .send()
        })
        .await
        .map_err(|e| format!("S3 HEAD {} 失败: {}", key, e))?;
        if resp.status().as_u16() == 404 {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(format!("S3 HEAD {} 失败: HTTP {}", key, resp.status().as_u16()));
        }
        let len = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        Ok(Some(len))
    }

    /// 流式下载对象（可选字节范围 `(start, end)` 均为闭区间），返回 `None` 表示对象不存在。
    pub async fn get_object_stream(
        &self,
        key: &str,
        range: Option<(u64, u64)>,
    ) -> Result<Option<(Option<u64>, reqwest::Response)>, String> {
        let (url, canonical_uri, host_header) = self.build_target(Some(key), &[])?;
        let resp = send_with_retry(|| {
            let (payload_hash, auth, amz_date) = self.signed_headers("GET", &canonical_uri, &[], &host_header, b"");
            let mut req = self
                .http
                .get(&url)
                .header("x-amz-date", amz_date)
                .header("x-amz-content-sha256", payload_hash)
                .header("authorization", auth);
            if let Some((start, end)) = range {
                req = req.header("range", format!("bytes={}-{}", start, end));
            }
            req.send()
        })
        .await
        .map_err(|e| format!("S3 GET {} 失败: {}", key, e))?;
        if resp.status().as_u16() == 404 {
            return Ok(None);
        }
        if !resp.status().is_success() && resp.status().as_u16() != 206 {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!(
                "S3 GET {} 失败: HTTP {} {}",
                key,
                status,
                text.chars().take(200).collect::<String>()
            ));
        }
        let total = if range.is_some() && resp.status().as_u16() == 206 {
            resp.headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.rsplit('/').next())
                .and_then(|s| s.parse::<u64>().ok())
        } else {
            None
        };
        Ok(Some((total.or_else(|| resp.content_length()), resp)))
    }

    pub async fn delete_object(&self, key: &str) -> Result<(), String> {
        let (url, canonical_uri, host_header) = self.build_target(Some(key), &[])?;
        let resp = send_with_retry(|| {
            let (payload_hash, auth, amz_date) = self.signed_headers("DELETE", &canonical_uri, &[], &host_header, b"");
            self.http
                .delete(&url)
                .header("x-amz-date", amz_date)
                .header("x-amz-content-sha256", payload_hash)
                .header("authorization", auth)
                .send()
        })
        .await
        .map_err(|e| format!("S3 DELETE {} 失败: {}", key, e))?;
        if !resp.status().is_success() && resp.status().as_u16() != 404 {
            return Err(format!("S3 DELETE {} 失败: HTTP {}", key, resp.status().as_u16()));
        }
        Ok(())
    }

    pub async fn copy_object(&self, from_key: &str, to_key: &str) -> Result<(), String> {
        let (url, canonical_uri, host_header) = self.build_target(Some(to_key), &[])?;
        let source = format!(
            "/{}/{}",
            self.cfg.bucket,
            uri_encode(from_key, false)
        );
        let resp = send_with_retry(|| {
            let (payload_hash, auth, amz_date) = self.signed_headers("PUT", &canonical_uri, &[], &host_header, b"");
            self.http
                .put(&url)
                .header("x-amz-date", amz_date)
                .header("x-amz-content-sha256", payload_hash)
                .header("x-amz-copy-source", &source)
                .header("authorization", auth)
                .body("")
                .send()
        })
        .await
        .map_err(|e| format!("S3 COPY {} -> {} 失败: {}", from_key, to_key, e))?;
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!(
                "S3 COPY {} -> {} 失败: HTTP {} {}",
                from_key,
                to_key,
                status,
                text.chars().take(200).collect::<String>()
            ));
        }
        Ok(())
    }

    pub async fn ensure_bucket(&self) -> Result<(), String> {
        let (url, canonical_uri, host_header) = self.build_target(None, &[])?;
        let (payload_hash, auth, amz_date) = self.signed_headers("HEAD", &canonical_uri, &[], &host_header, b"");
        let resp = self
            .http
            .head(&url)
            .header("x-amz-date", &amz_date)
            .header("x-amz-content-sha256", &payload_hash)
            .header("authorization", &auth)
            .send()
            .await
            .map_err(|e| format!("S3 HEAD bucket 失败: {}", e))?;
        if resp.status().is_success() {
            return Ok(());
        }
        let (payload_hash, auth, amz_date) = self.signed_headers("PUT", &canonical_uri, &[], &host_header, b"");
        let create = self
            .http
            .put(&url)
            .header("x-amz-date", &amz_date)
            .header("x-amz-content-sha256", &payload_hash)
            .header("authorization", &auth)
            .body("")
            .send()
            .await
            .map_err(|e| format!("S3 创建桶 {} 失败: {}", self.cfg.bucket, e))?;
        if create.status().is_success() || create.status().as_u16() == 409 {
            Ok(())
        } else {
            Err(format!("S3 创建桶 {} 失败: HTTP {}", self.cfg.bucket, create.status().as_u16()))
        }
    }

    pub async fn put_object_stream(
        &self,
        key: &str,
        file_path: &std::path::Path,
        content_type: Option<&str>,
    ) -> Result<String, String> {
        let file = tokio::fs::File::open(file_path)
            .await
            .map_err(|e| format!("打开待上传文件失败: {}", e))?;
        let len = file
            .metadata()
            .await
            .map_err(|e| format!("读取文件大小失败: {}", e))?
            .len();
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let mut hasher = Sha256::new();
        let mut reader = file;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = reader
                .read(&mut buf)
                .await
                .map_err(|e| format!("读取文件计算哈希失败: {}", e))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        let payload_hash = hex::encode(hasher.finalize());
        reader
            .rewind()
            .await
            .map_err(|e| format!("重置待上传文件游标失败: {}", e))?;
        let stream = futures_util::stream::try_unfold(reader, |mut f| async move {
            use tokio::io::AsyncReadExt;
            let mut buf = vec![0u8; 64 * 1024];
            match f.read(&mut buf).await {
                Ok(0) => Ok(None),
                Ok(n) => {
                    buf.truncate(n);
                    Ok(Some((bytes::Bytes::from(buf), f)))
                }
                Err(e) => Err(std::io::Error::new(std::io::ErrorKind::Other, e)),
            }
        });
        let body = reqwest::Body::wrap_stream(stream);
        let (url, canonical_uri, host_header) = self.build_target(Some(key), &[])?;
        let amz_date = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let query: Vec<(&str, &str)> = Vec::new();
        let cq = canonical_query_string(&query);
        let (_, auth) = compute_signature_with_hash("PUT", &canonical_uri, &cq, &host_header, &payload_hash, &self.cfg, &amz_date);
        let mut req = self
            .http
            .put(&url)
            .header("x-amz-date", &amz_date)
            .header("x-amz-content-sha256", &payload_hash)
            .header("authorization", &auth)
            .header("content-length", len.to_string());
        if let Some(ct) = content_type {
            req = req.header("content-type", ct);
        }
        let resp = req.body(body).send().await.map_err(|e| format!("S3 流式 PUT {} 失败: {}", key, e))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(format!(
                "S3 流式 PUT {} 失败: HTTP {} {}",
                key,
                status.as_u16(),
                text.chars().take(200).collect::<String>()
            ));
        }
        Ok(resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim_matches('"').to_string())
            .unwrap_or(payload_hash))
    }

    pub async fn list_objects(&self, prefix: &str) -> Result<Vec<S3Object>, String> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        for _ in 0..100 {
            let mut query: Vec<(String, String)> = vec![
                ("list-type".into(), "2".into()),
                ("prefix".into(), prefix.to_string()),
            ];
            if let Some(t) = &token {
                query.push(("continuation-token".into(), t.clone()));
            }
            let query_ref: Vec<(&str, &str)> = query.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let (url, canonical_uri, host_header) = self.build_target(None, &query_ref)?;
            let (payload_hash, auth, amz_date) = self.signed_headers("GET", &canonical_uri, &query_ref, &host_header, b"");
            let resp = self
                .http
                .get(&url)
                .header("x-amz-date", &amz_date)
                .header("x-amz-content-sha256", &payload_hash)
                .header("authorization", &auth)
                .send()
                .await
                .map_err(|e| format!("S3 LIST {} 失败: {}", prefix, e))?;
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(format!(
                    "S3 LIST {} 失败: HTTP {} {}",
                    prefix,
                    status.as_u16(),
                    text.chars().take(200).collect::<String>()
                ));
            }
            let (objs, next) = parse_list_objects_xml(&text);
            out.extend(objs);
            if let Some(n) = next.filter(|s| !s.is_empty()) {
                token = Some(n);
            } else {
                break;
            }
        }
        Ok(out)
    }

    pub async fn test_connection(&self) -> Result<usize, String> {
        let prefix = format!("{}/", self.cfg.prefix);
        let objs = self.list_objects(&prefix).await?;
        Ok(objs.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_encode_matches_s3_rules() {
        assert_eq!(uri_encode("p/proj 1/a.pdf", false), "p/proj%201/a.pdf");
        assert_eq!(uri_encode("p/proj 1/a.pdf", true), "p%2Fproj%201%2Fa.pdf");
        assert_eq!(uri_encode("a~b-c_d.e", true), "a~b-c_d.e");
    }

    #[test]
    fn canonical_query_is_sorted_and_encoded() {
        let cq = canonical_query_string(&[("prefix", "cms/v1/objects/"), ("list-type", "2")]);
        assert_eq!(cq, "list-type=2&prefix=cms%2Fv1%2Fobjects%2F");
    }

    #[test]
    fn parse_list_objects_xml_reads_keys_and_token() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <ListBucketResult>
          <IsTruncated>true</IsTruncated>
          <NextContinuationToken>tok1</NextContinuationToken>
          <Contents><Key>cms/v1/objects/project/a&amp;b.json</Key><Size>12</Size><ETag>"abc"</ETag></Contents>
          <Contents><Key>cms/v1/files/x.pdf</Key><Size>2048</Size><ETag>"def"</ETag></Contents>
        </ListBucketResult>"#;
        let (objs, next) = parse_list_objects_xml(xml);
        assert_eq!(objs.len(), 2);
        assert_eq!(objs[0].key, "cms/v1/objects/project/a&b.json");
        assert_eq!(objs[1].size, 2048);
        assert_eq!(next.as_deref(), Some("tok1"));
    }

    #[test]
    fn sigv4_signature_is_deterministic_and_uses_empty_payload_hash() {
        let cfg = S3Config {
            endpoint: "http://127.0.0.1:9000".into(),
            region: "us-east-1".into(),
            bucket: "cms-bucket".into(),
            access_key: "minioadmin".into(),
            secret_key: "minioadmin".into(),
            prefix: "cms/v1".into(),
            force_path_style: true,
        };
        let (hash, auth1) =
            compute_signature("GET", "/cms-bucket", &[("list-type", "2")], "127.0.0.1:9000", b"", &cfg, "20261221T000000Z");
        assert_eq!(hash, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert!(auth1.starts_with("AWS4-HMAC-SHA256 Credential=minioadmin/20261221/us-east-1/s3/aws4_request"));
        let (_, auth2) =
            compute_signature("GET", "/cms-bucket", &[("list-type", "2")], "127.0.0.1:9000", b"", &cfg, "20261221T000000Z");
        assert_eq!(auth1, auth2);
    }
}
