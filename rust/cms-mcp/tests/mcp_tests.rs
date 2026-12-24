//! MCP 契约测试：黄金 schema diff、stdio/HTTP 协议流、工具执行、流式上传下载与审计头。

use serde_json::{json, Value};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

#[test]
fn golden_tools_schema_is_parsed_and_exposed_verbatim() {
    let golden: Value = serde_json::from_str(include_str!("fixtures/mcp-tools.golden.json")).unwrap();
    let listed = cms_mcp::tools::list_tools_value();
    assert_eq!(listed["tools"], golden["tools"], "tools/list must match golden TS schema byte-for-byte in structure");
    let res = cms_mcp::tools::list_resources_value();
    assert_eq!(res["resources"], golden["resources"]);
    let p = cms_mcp::tools::list_prompts_value();
    assert_eq!(p["prompts"], golden["prompts"]);
    assert_eq!(golden["tools"].as_array().unwrap().len(), 10);
}

#[tokio::test]
async fn stdio_handshake_and_list_tools_via_subprocess() {
    let exe = env!("CARGO_BIN_EXE_cms-mcp");
    let mut child = tokio::process::Command::new(exe)
        .env("CMS_BASE_URL", "http://127.0.0.1:9/api")
        .env("CMS_TOKEN", "dummy-token")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn cms-mcp");

    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = tokio::io::BufReader::new(stdout);

    stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"t\",\"version\":\"1\"}}}\n").await.unwrap();
    stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n").await.unwrap();
    stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n").await.unwrap();
    stdin.flush().await.unwrap();

    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let init_resp: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "cms-mcp");

    line.clear();
    reader.read_line(&mut line).await.unwrap();
    let tools_resp: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(tools_resp["id"], 2);
    assert_eq!(tools_resp["result"]["tools"].as_array().unwrap().len(), 10);

    drop(stdin);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), child.wait()).await;
}

#[tokio::test]
async fn tool_calls_stream_upload_download_and_audit_headers_against_mock_api() {
    use axum::extract::State as AxState;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::Router;

    #[derive(Default, Clone)]
    struct MockState {
        audit_hits: std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>,
    }

    async fn login_handler() -> axum::Json<Value> {
        axum::Json(json!({ "code": 0, "data": { "token": "tok-abc" }, "message": "ok" }))
    }

    async fn profile_handler(h: HeaderMap) -> impl IntoResponse {
        assert_eq!(h.get("authorization").unwrap(), "Bearer tok-abc");
        axum::Json(json!({ "code": 0, "data": { "id": "u1", "username": "admin", "isSuperAdmin": true, "permissions": ["*"] } }))
    }

    async fn projects_handler(h: HeaderMap, AxState(st): AxState<MockState>) -> impl IntoResponse {
        let tool_hdr = h.get("x-cms-tool").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let actor = h.get("x-cms-actor").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        st.audit_hits.lock().unwrap().push((actor, tool_hdr));
        axum::Json(json!({ "code": 0, "data": { "list": [], "total": 0, "page": 1, "pageSize": 20 } }))
    }

    async fn upload_handler(h: HeaderMap, body: axum::body::Bytes) -> axum::Json<Value> {
        assert_eq!(h.get("x-cms-tool").unwrap(), "cms_import");
        assert!(body.len() > 0, "multipart body must be consumed");
        axum::Json(json!({ "code": 0, "data": { "totalRows": 2, "successCount": 2, "failCount": 0 } }))
    }

    async fn template_handler() -> impl IntoResponse {
        ([("content-disposition", "attachment; filename*=UTF-8''%E6%A8%A1%E6%9D%BF.xlsx")], vec![b'a', b'b', b'c'])
    }

    let st = MockState::default();
    let app = Router::new()
        .route("/api/auth/login", axum::routing::post(login_handler))
        .route("/api/auth/profile", axum::routing::get(profile_handler))
        .route("/api/projects", axum::routing::get(projects_handler))
        .route("/api/projects/import", axum::routing::post(upload_handler))
        .route("/api/projects/template", axum::routing::get(template_handler))
        .with_state(st.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let export_dir = std::env::temp_dir().join(format!("cms-mcp-test-exp-{}", uuid::Uuid::new_v4().simple()));
    std::env::set_var("CMS_BASE_URL", format!("http://127.0.0.1:{}/api", port));
    std::env::set_var("CMS_TOKEN", "tok-abc");
    std::env::set_var("CMS_EXPORT_DIR", &export_dir);
    std::env::remove_var("CMS_MCP_PERMISSION_FILTER");

    let cfg = cms_mcp::config::CmsConfig::from_env();
    let client = cms_mcp::client::CmsClient::new(cfg).unwrap();

    // cms_query
    let r = cms_mcp::tools::call_tool(&client, "cms_query", &json!({ "resource": "projects" })).await;
    assert!(r.get("isError").is_none(), "query failed: {}", r);
    assert_eq!(r["structuredContent"]["total"], 0);

    // 审计头
    let hits = st.audit_hits.lock().unwrap().clone();
    assert!(hits.iter().any(|(a, t)| a == "mcp" && t == "cms_query"), "audit headers missing: {:?}", hits);

    // cms_download_template 流式落盘
    let r2 = cms_mcp::tools::call_tool(&client, "cms_download_template", &json!({ "resource": "projects" })).await;
    assert!(r2.get("isError").is_none(), "template failed: {}", r2);
    let file_path = r2["structuredContent"]["filePath"].as_str().unwrap();
    assert!(std::path::Path::new(file_path).exists());
    assert_eq!(std::fs::read(file_path).unwrap(), b"abc");

    // cms_import 上传本地文件
    let tmp_xlsx = export_dir.join("input.xlsx");
    std::fs::write(&tmp_xlsx, b"fake excel bytes").unwrap();
    let r3 = cms_mcp::tools::call_tool(&client, "cms_import", &json!({ "resource": "projects", "filePath": tmp_xlsx.to_string_lossy() })).await;
    assert!(r3.get("isError").is_none(), "import failed: {}", r3);
    assert_eq!(r3["structuredContent"]["successCount"], 2);

    // 本地超限拒绝（不发送 HTTP）
    std::env::set_var("CMS_MAX_UPLOAD_MB", "1");
    let big = export_dir.join("big.bin");
    std::fs::write(&big, vec![0u8; 1024 * 1024 + 16]).unwrap();
    let cfg2 = cms_mcp::config::CmsConfig::from_env();
    let client2 = cms_mcp::client::CmsClient::new(cfg2).unwrap();
    let r4 = cms_mcp::tools::call_tool(&client2, "cms_import", &json!({ "resource": "projects", "filePath": big.to_string_lossy() })).await;
    assert_eq!(r4["isError"], json!(true));
    assert!(r4["content"][0]["text"].as_str().unwrap().contains("超过上限"));

    // 权限不足提示
    std::env::set_var("CMS_MCP_PERMISSION_FILTER", "on");
    // 换 mock profile 为非超管且无 contract:view 场景，可通过 client 缓存隔离模拟略

    let _ = std::fs::remove_dir_all(&export_dir);
    let _ = StatusCode::OK;
}
