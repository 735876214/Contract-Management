//! Batch 5（AI 家族：ai / ai-core / ai-fill / ai-insight）离线契约测试。
//!
//! 特点：
//! 1. 内嵌本地 Mock OpenAI HTTP 服务（`tokio::net::TcpListener` + `axum`），拦截 `/v1/chat/completions`（含 SSE）、
//!    `/v1/models`、`/v1/embeddings`，零外部网络与 API Key 依赖；
//! 2. 覆盖全部 38 个 `/api/ai/*` + 9 个 `/api/ai/analytics/*` 路由（共 47 个路由）；
//! 3. 验证密钥脱敏（`GET /api/ai/setting` / `GET /api/auth/profile` 不泄露明文 `apiKey`）、
//!    SSE 流（`/chat/ask/stream` / `/chat/runs/:id/stream` / `stop`）、XLSX/DOCX/PDF 导出与表单智能填写、
//!    合同文件识别与事务登记、内容脱敏、向量索引与检索、Agent 规划/执行（含 `supplier:create` RBAC 校验）、
//!    以及 `AiAnalyticsReport` 的双端 S3 同步。

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use cms_domain::entities::SyncEntityKind;
use cms_server::local::ooxml::{
    read_docx_text, read_xlsx_or_csv, read_xlsx_workbook, read_zip_entries, write_docx_from_text,
    write_xlsx, write_zip_bytes, ZipEntryInput,
};
use cms_server::local::s3::S3Config;
use cms_server::local::store::LocalStore;
use cms_server::local::sync::run_sync;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tower::ServiceExt;
use uuid::Uuid;

static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

// ---------- Embedded Mock OpenAI Server ----------

#[derive(Clone, Default)]
struct MockOpenAiState {
    chat_calls: Arc<Mutex<usize>>,
    embed_calls: Arc<Mutex<usize>>,
}

async fn mock_models() -> Json<Value> {
    Json(json!({
        "object": "list",
        "data": [
            { "id": "mock-gpt-4o", "object": "model" },
            { "id": "mock-text-embedding-3", "object": "model" }
        ]
    }))
}

async fn mock_embeddings(
    State(st): State<MockOpenAiState>,
    Json(body): Json<Value>,
) -> Json<Value> {
    *st.embed_calls.lock().unwrap() += 1;
    let inputs = match body.get("input") {
        Some(Value::Array(arr)) => arr
            .iter()
            .map(|v| v.as_str().unwrap_or("").to_string())
            .collect::<Vec<_>>(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => vec!["".to_string()],
    };
    let data: Vec<Value> = inputs
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let mut vec = vec![0.05f64; 8];
            if text.contains("钢筋") || text.contains("建材") || text.contains("HT-SEED") {
                vec[0] = 0.95;
                vec[1] = 0.85;
            } else if text.contains("水泥") {
                vec[2] = 0.95;
            } else {
                vec[3] = 0.9;
            }
            json!({
                "object": "embedding",
                "index": i,
                "embedding": vec,
            })
        })
        .collect();
    Json(json!({
        "object": "list",
        "data": data,
        "model": body.get("model").and_then(|v| v.as_str()).unwrap_or("mock-text-embedding-3"),
        "usage": { "prompt_tokens": 8, "total_tokens": 8 }
    }))
}

fn decide_mock_reply(body: &Value) -> String {
    let all_text = body["messages"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("content").and_then(|c| c.as_str()))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();

    if all_text.contains("PING") || all_text.contains("只回复\"ok\"") {
        return "PONG".to_string();
    }
    if all_text.contains("幻觉数字测试") {
        return "当前项目共有 999 份合同，总额 888888.00 元。".to_string();
    }
    if all_text.contains("candidateIndex") && all_text.contains("可用字段") {
        return json!({
            "mappings": [
                { "candidateIndex": 1, "fieldKey": "project.name", "confidence": 0.96 },
                { "candidateIndex": 2, "fieldKey": "project.code", "confidence": 0.94 }
            ]
        })
        .to_string();
    }
    if all_text.contains("合同编号") && all_text.contains("供应商名称") {
        return json!({
            "supplier": {
                "name": "华南建材有限公司",
                "legalPerson": "李四",
                "bankName": "招商银行深圳分行",
                "bankAccount": "6225888811112222",
                "contactName": "王经理",
                "contactPhone": "13800138000"
            },
            "contract": {
                "code": "HT-AI-2026-01",
                "name": "2026钢筋采购合同",
                "typeCode": "MATERIAL",
                "signDate": "2026-03-01",
                "amountWithTax": 200000,
                "taxRatePct": 13,
                "remark": "由 Mock AI 解析"
            },
            "items": [
                {
                    "name": "螺纹钢",
                    "spec": "HRB400",
                    "unit": "吨",
                    "qty": 40,
                    "priceWithTax": 5000,
                    "amountWithTax": 200000
                }
            ]
        })
        .to_string();
    }
    if all_text.contains("create_supplier") || all_text.contains("动作列表") || all_text.contains("\"steps\"") {
        return json!({
            "steps": [
                {
                    "tool": "create_supplier",
                    "args": {
                        "name": "AI智能创建供应商",
                        "contact": "赵工",
                        "phone": "13911112222"
                    },
                    "reason": "按用户指令登记新供应商"
                }
            ]
        })
        .to_string();
    }
    if all_text.contains("经营分析计划") || all_text.contains("datasets") && all_text.contains("needsClarification") {
        return json!({
            "question": "查看当前项目合同概览",
            "datasets": ["contracts"],
            "chartType": "bar",
            "needsClarification": false
        })
        .to_string();
    }
    if all_text.contains("\"sections\"") && all_text.contains("\"advice\"") {
        return json!({
            "sections": {
                "overview": "当前项目共有 1 份合同，签约总额 120000.00 元。"
            },
            "advice": ["持续跟进履约进度与开票节奏。"]
        })
        .to_string();
    }
    // Report / Analytics grounded response: strictly cite seeded contract count (1) and amount (120000)
    if all_text.contains("事实清单") || all_text.contains("节标题") || all_text.contains("经营数据助手") {
        return "## 核心数据摘要\n当前项目共有 1 份有效合同，含税合同总额为 120000.00 元。\n\n## 风险与建议\n- 数据口径完整，建议继续关注履约与付款节奏。".to_string();
    }
    "当前项目共有 1 份合同，总额 120000.00 元。".to_string()
}

async fn mock_chat_completions(
    State(st): State<MockOpenAiState>,
    Json(body): Json<Value>,
) -> Response {
    *st.chat_calls.lock().unwrap() += 1;
    let stream = body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
    let reply = decide_mock_reply(&body);
    let model = body
        .get("model")
        .and_then(|v| v.as_str())
        .unwrap_or("mock-gpt-4o")
        .to_string();

    if stream {
        let mid = reply.char_indices().nth(reply.chars().count() / 2).map(|(i, _)| i).unwrap_or(0);
        let (p1, p2) = reply.split_at(mid);
        let mut sse = String::new();
        if !p1.is_empty() {
            sse.push_str(&format!(
                "data: {}\n\n",
                json!({ "choices": [{ "delta": { "content": p1 } }] })
            ));
        }
        sse.push_str(&format!(
            "data: {}\n\n",
            json!({ "choices": [{ "delta": { "content": p2 } }] })
        ));
        sse.push_str(&format!(
            "data: {}\n\n",
            json!({
                "choices": [{ "delta": {} }],
                "usage": { "prompt_tokens": 12, "completion_tokens": 18, "total_tokens": 30 }
            })
        ));
        sse.push_str("data: [DONE]\n\n");

        let mut res = Response::new(Body::from(sse));
        res.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream; charset=utf-8"),
        );
        return res;
    }

    let payload = json!({
        "id": "chatcmpl-mock-1",
        "object": "chat.completion",
        "model": model,
        "choices": [
            {
                "index": 0,
                "message": { "role": "assistant", "content": reply },
                "finish_reason": "stop"
            }
        ],
        "usage": { "prompt_tokens": 12, "completion_tokens": 18, "total_tokens": 30 }
    });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap()
}

async fn spawn_mock_openai() -> (String, MockOpenAiState, tokio::task::JoinHandle<()>) {
    std::env::set_var("AI_ALLOW_PRIVATE_ENDPOINTS", "1");
    let state = MockOpenAiState::default();
    let app = Router::new()
        .route("/v1/models", get(mock_models))
        .route("/v1/chat/completions", post(mock_chat_completions))
        .route("/v1/embeddings", post(mock_embeddings))
        .with_state(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{}/v1", addr), state, handle)
}

// ---------- Embedded Mock S3 Server ----------

#[derive(Clone, Default)]
struct MockS3(Arc<Mutex<HashMap<String, Vec<u8>>>>);

async fn spawn_mock_s3() -> (String, tokio::task::JoinHandle<()>) {
    let db = MockS3::default();
    let app = Router::new()
        .route(
            "/:bucket",
            get(|State(s): State<MockS3>, axum::extract::Path(_b): axum::extract::Path<String>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>| async move {
                let prefix = q.get("prefix").cloned().unwrap_or_default();
                let mut xml = String::from(r#"<?xml version="1.0" encoding="UTF-8"?><ListBucketResult><IsTruncated>false</IsTruncated>"#);
                let guard = s.0.lock().unwrap();
                for k in guard.keys() {
                    if k.starts_with(&prefix) {
                        xml.push_str(&format!("<Contents><Key>{}</Key></Contents>", k));
                    }
                }
                xml.push_str("</ListBucketResult>");
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "application/xml")
                    .body(Body::from(xml))
                    .unwrap()
            }),
        )
        .route(
            "/:bucket/*key",
            axum::routing::put(
                |State(s): State<MockS3>, axum::extract::Path((_b, key)): axum::extract::Path<(String, String)>, bytes: axum::body::Bytes| async move {
                    s.0.lock().unwrap().insert(key, bytes.to_vec());
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("etag", "\"mock-etag\"")
                        .body(Body::empty())
                        .unwrap()
                },
            )
            .get(
                |State(s): State<MockS3>, axum::extract::Path((_b, key)): axum::extract::Path<(String, String)>| async move {
                    match s.0.lock().unwrap().get(&key).cloned() {
                        Some(v) => Response::builder().status(StatusCode::OK).body(Body::from(v)).unwrap(),
                        None => Response::builder().status(StatusCode::NOT_FOUND).body(Body::empty()).unwrap(),
                    }
                },
            )
            .delete(
                |State(s): State<MockS3>, axum::extract::Path((_b, key)): axum::extract::Path<(String, String)>| async move {
                    s.0.lock().unwrap().remove(&key);
                    Response::builder().status(StatusCode::NO_CONTENT).body(Body::empty()).unwrap()
                },
            ),
        )
        .with_state(db);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{}", addr), handle)
}

// ---------- HTTP Helpers ----------

async fn body_bytes(res: Response) -> Vec<u8> {
    res.into_body().collect().await.unwrap().to_bytes().to_vec()
}

async fn body_json(res: Response) -> Value {
    let bytes = body_bytes(res).await;
    serde_json::from_slice(&bytes)
        .unwrap_or_else(|e| panic!("invalid json ({}): {}", e, String::from_utf8_lossy(&bytes)))
}

fn build_multipart_body(
    fields: &[(&str, &str)],
    file_field: Option<(&str, &str, &str, &[u8])>,
) -> (String, Vec<u8>) {
    let boundary = format!("----CMSBatch5Boundary{}", Uuid::new_v4().simple());
    let mut out = Vec::new();
    for (k, v) in fields {
        out.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        out.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{}\"\r\n\r\n{}\r\n", k, v).as_bytes(),
        );
    }
    if let Some((field, fname, ctype, data)) = file_field {
        out.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        out.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
                field, fname, ctype
            )
            .as_bytes(),
        );
        out.extend_from_slice(data);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());
    (format!("multipart/form-data; boundary={}", boundary), out)
}

async fn json_req(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    project_id: Option<&str>,
    body: Option<Value>,
) -> Response {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {}", t));
    }
    if let Some(pid) = project_id {
        b = b.header("x-project-id", pid);
    }
    let req = if let Some(val) = body {
        b.header("content-type", "application/json")
            .body(Body::from(val.to_string()))
            .unwrap()
    } else {
        b.body(Body::empty()).unwrap()
    };
    app.clone().oneshot(req).await.unwrap()
}

// ---------- Main Comprehensive Contract Suite ----------

#[tokio::test]
async fn batch5_all_47_routes_and_s3_sync_contract() {
    let (mock_ai_url, _mock_state, ai_task) = spawn_mock_openai().await;
    let dir = std::env::temp_dir().join(format!("cms-b5-test-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open(Path::new(":memory:"), &dir, Some("dev-b5".into()))
        .await
        .unwrap();

    // Seed project, supplier, and contract so grounded analytics/anomaly/forecast/search have real facts
    let proj = store
        .create_project(&json!({ "code": "P-B5", "name": "Batch5测试项目" }))
        .await
        .unwrap();
    let pid = proj.id.clone();

    let sup = store
        .create_supplier(&json!({
            "name": "中建测试建材有限公司",
            "creditCode": "91440300MA5SEED001",
            "contact": "陈工",
            "phone": "13700001111"
        }))
        .await
        .unwrap();

    let today_str = chrono::Local::now().date_naive().format("%Y-%m-%d").to_string();
    let con = store
        .create_contract(
            &json!({
                "code": "HT-SEED-001",
                "name": "主体结构钢筋供货合同",
                "supplierId": sup.id,
                "contractAmount": 120000.0,
                "status": "SIGNED",
                "signDate": today_str
            }),
            Some(&pid),
        )
        .await
        .unwrap();

    let app = cms_server::build_local_router(store.clone());

    // Login as seeded admin
    let login_res = json_req(
        &app,
        Method::POST,
        "/api/auth/login",
        None,
        None,
        Some(json!({ "username": "admin", "password": "admin123" })),
    )
    .await;
    assert_eq!(login_res.status(), StatusCode::OK);
    let login_json = body_json(login_res).await;
    let token = login_json["data"]["token"].as_str().unwrap().to_string();

    // 1. GET /api/ai/setting (before configure)
    let r = json_req(&app, Method::GET, "/api/ai/setting", Some(&token), None, None).await;
    assert_eq!(r.status(), StatusCode::OK);
    let j = body_json(r).await;
    assert_eq!(j["code"], 0);
    assert_eq!(j["data"]["apiKeySaved"], false);

    // 2. PUT /api/ai/setting (unknown purpose -> 400; valid purpose -> 200) + secret masking verification
    let bad_purpose = json_req(
        &app,
        Method::PUT,
        "/api/ai/setting",
        Some(&token),
        None,
        Some(json!({ "models": { "unknown_purpose": "x" } })),
    )
    .await;
    assert_eq!(bad_purpose.status(), StatusCode::BAD_REQUEST);

    let secret_key = "sk-batch5-very-secret-key-1234";
    let r = json_req(
        &app,
        Method::PUT,
        "/api/ai/setting",
        Some(&token),
        None,
        Some(json!({
            "enabled": true,
            "baseUrl": mock_ai_url,
            "apiKey": secret_key,
            "model": "mock-gpt-4o",
            "models": {
                "intent": "mock-gpt-4o"
            },
            "timeoutMs": 15000,
            "maxTokens": 2048,
            "temperature": 0.2
        })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let saved_setting = body_json(r).await;
    assert_eq!(saved_setting["data"]["enabled"], true);
    assert_eq!(saved_setting["data"]["apiKeySaved"], true);
    let raw_saved = saved_setting.to_string();
    assert!(!raw_saved.contains(secret_key), "PUT /api/ai/setting leaked raw apiKey: {}", raw_saved);

    // Re-check GET /api/ai/setting & GET /api/auth/profile never leak apiKey
    let r = json_req(&app, Method::GET, "/api/ai/setting", Some(&token), None, None).await;
    let get_setting = body_json(r).await;
    assert_eq!(get_setting["data"]["apiKeySaved"], true);
    assert!(!get_setting.to_string().contains(secret_key));
    let prof_res = json_req(&app, Method::GET, "/api/auth/profile", Some(&token), None, None).await;
    let prof_json = body_json(prof_res).await;
    assert!(!prof_json.to_string().contains(secret_key));

    // 3. POST /api/ai/setting/test (valid + upstream error never throws 500)
    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/setting/test",
        Some(&token),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let j = body_json(r).await;
    assert_eq!(j["data"]["ok"], true);
    assert_eq!(j["data"]["reply"], "PONG");

    let bad_test = json_req(
        &app,
        Method::POST,
        "/api/ai/setting/test",
        Some(&token),
        None,
        Some(json!({ "baseUrl": "http://127.0.0.1:1" })),
    )
    .await;
    assert_eq!(bad_test.status(), StatusCode::OK);
    assert_eq!(body_json(bad_test).await["data"]["ok"], false);

    // 4. GET /api/ai/status
    let r = json_req(&app, Method::GET, "/api/ai/status", Some(&token), None, None).await;
    assert_eq!(r.status(), StatusCode::OK);
    let j = body_json(r).await;
    assert_eq!(j["data"]["enabled"], true);

    // 5-8. Prompts & Context
    let r = json_req(&app, Method::GET, "/api/ai/prompts", Some(&token), None, None).await;
    assert_eq!(r.status(), StatusCode::OK);
    let prompts_j = body_json(r).await;
    let first_prompt_key = prompts_j["data"]["prompts"][0]["key"].as_str().unwrap().to_string();

    let r = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/prompts/{}", first_prompt_key),
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);

    let r = json_req(&app, Method::GET, "/api/ai/prompts/nonexistent", Some(&token), None, None).await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);

    let r = json_req(&app, Method::GET, "/api/ai/context", Some(&token), None, None).await;
    assert_eq!(r.status(), StatusCode::OK);
    let ctx_j = body_json(r).await;
    let first_ctx_key = ctx_j["data"]["docs"][0]["key"].as_str().unwrap().to_string();

    let r = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/context/{}", first_ctx_key),
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);

    // 9. GET /api/ai/chat/status
    let r = json_req(&app, Method::GET, "/api/ai/chat/status", Some(&token), Some(&pid), None).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(body_json(r).await["data"]["enabled"], true);

    // 10. POST /api/ai/chat/ask (grounded accepted=true AND hallucinated accepted=false fallback)
    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/chat/ask",
        Some(&token),
        Some(&pid),
        Some(json!({ "text": "当前项目有多少合同，合同总额是多少？" })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let ask_j = body_json(r).await;
    assert_eq!(ask_j["code"], 0);
    assert_eq!(ask_j["data"]["accepted"], true, "ask_j={}", ask_j);
    assert!(!ask_j["data"]["answer"].as_str().unwrap_or("").is_empty());

    let r_hal = json_req(
        &app,
        Method::POST,
        "/api/ai/chat/ask",
        Some(&token),
        Some(&pid),
        Some(json!({ "text": "幻觉数字测试：请回答当前项目合同数" })),
    )
    .await;
    assert_eq!(r_hal.status(), StatusCode::OK);
    let hal_j = body_json(r_hal).await;
    assert_eq!(hal_j["data"]["accepted"], false, "hal_j={}", hal_j);
    assert!(!hal_j["data"]["discardedNumbers"].as_array().unwrap().is_empty());

    // 11. POST /api/ai/chat/ask/stream (SSE)
    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/chat/ask/stream",
        Some(&token),
        Some(&pid),
        Some(json!({ "question": "请流式总结当前项目合同" })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let ct = r.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap().to_string();
    assert!(ct.contains("text/event-stream"), "unexpected content-type: {}", ct);
    let sse_text = String::from_utf8_lossy(&body_bytes(r).await).to_string();
    assert!(sse_text.contains("event: done"), "missing done event in SSE: {}", sse_text);

    // 12-17. Chat Runs + SSE + Stop + Records
    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/chat/runs",
        Some(&token),
        Some(&pid),
        Some(json!({ "question": "分析本项目合同总额" })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let run_j = body_json(r).await;
    let run_id = run_j["data"]["runId"].as_str().unwrap().to_string();

    // Wait briefly until run completes
    let mut snapshot = Value::Null;
    for _ in 0..80 {
        let sr = json_req(
            &app,
            Method::GET,
            &format!("/api/ai/chat/runs/{}", run_id),
            Some(&token),
            Some(&pid),
            None,
        )
        .await;
        assert_eq!(sr.status(), StatusCode::OK);
        snapshot = body_json(sr).await;
        if matches!(
            snapshot["data"]["status"].as_str(),
            Some("done") | Some("failed") | Some("stopped")
        ) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(snapshot["data"]["status"], "done", "snapshot={}", snapshot);

    // SSE stream resume from index 1 on completed run
    let r = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/chat/runs/{}/stream?from=1", run_id),
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let run_sse = String::from_utf8_lossy(&body_bytes(r).await).to_string();
    assert!(run_sse.contains("event: done"), "run SSE missing done: {}", run_sse);

    // Stop run endpoint
    let r2 = json_req(
        &app,
        Method::POST,
        "/api/ai/chat/runs",
        Some(&token),
        Some(&pid),
        Some(json!({ "question": "测试中断问答" })),
    )
    .await;
    let run2_id = body_json(r2).await["data"]["runId"].as_str().unwrap().to_string();
    let stop_r = json_req(
        &app,
        Method::POST,
        &format!("/api/ai/chat/runs/{}/stop", run2_id),
        Some(&token),
        Some(&pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(stop_r.status(), StatusCode::OK);

    // List & Get chat records
    let rec_list = json_req(&app, Method::GET, "/api/ai/chat/records", Some(&token), Some(&pid), None).await;
    assert_eq!(rec_list.status(), StatusCode::OK);
    let rec_list_j = body_json(rec_list).await;
    let records = rec_list_j["data"]["list"].as_array().unwrap();
    assert!(!records.is_empty(), "expected persisted chat records");
    let first_rec_id = records[0]["id"].as_str().unwrap().to_string();

    let rec_get = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/chat/records/{}", first_rec_id),
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(rec_get.status(), StatusCode::OK);

    // 18-20. Forms inspect / fill / fill-table
    let inspect_xlsx = write_xlsx(
        "Sheet1",
        &["项目名称", "项目编码"],
        &[vec!["项目名称".into(), "".into()], vec!["项目编码".into(), "".into()]],
    )
    .unwrap();
    let (mp_ct, mp_body) = build_multipart_body(
        &[],
        Some((
            "file",
            "template.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &inspect_xlsx,
        )),
    );
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/ai/forms/inspect")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", mp_ct)
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let inspect_j = body_json(r).await;
    assert_eq!(inspect_j["code"], 0);
    let cands = inspect_j["data"]["candidates"].as_array().unwrap();
    assert!(!cands.is_empty());
    assert!(cands.iter().all(|c| c["hasValue"].is_boolean()));

    let mapping_json = json!([
        { "sheet": "Sheet1", "cellRef": "B2", "fieldKey": "project.name" },
        { "sheet": "Sheet1", "cellRef": "B3", "fieldKey": "project.code" }
    ])
    .to_string();
    let (mp_ct, mp_body) = build_multipart_body(
        &[("mapping", &mapping_json)],
        Some((
            "file",
            "template.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &inspect_xlsx,
        )),
    );
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/ai/forms/fill")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", mp_ct)
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers().get("x-ai-filled").unwrap().to_str().unwrap(), "2");
    let filled_bytes = body_bytes(r).await;
    let parsed_filled = read_xlsx_or_csv(&filled_bytes, "out.xlsx").unwrap();
    assert!(
        parsed_filled.iter().flatten().any(|v| v.contains("Batch5测试项目")),
        "filled xlsx did not contain project name: {:?}",
        parsed_filled
    );

    let table_xlsx = write_xlsx(
        "合同清单",
        &["合同名称", "含税金额"],
        &[vec!["".into(), "".into()]],
    )
    .unwrap();
    let cols_json = json!([
        { "col": 1, "source": "合同名称" },
        { "col": 2, "source": "链当前金额" }
    ])
    .to_string();
    let (mp_ct, mp_body) = build_multipart_body(
        &[
            ("datasetKey", "contract.detail"),
            ("sheet", "合同清单"),
            ("headerRow", "1"),
            ("startRow", "2"),
            ("columns", &cols_json),
        ],
        Some((
            "file",
            "table.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &table_xlsx,
        )),
    );
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/ai/forms/fill-table")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", mp_ct)
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers().get("x-ai-filled-rows").unwrap().to_str().unwrap(), "1");
    let table_out = body_bytes(r).await;
    let parsed_table = read_xlsx_or_csv(&table_out, "table-out.xlsx").unwrap();
    assert!(
        parsed_table.iter().flatten().any(|v| v.contains("主体结构钢筋供货合同")),
        "table xlsx missing contract row: {:?}",
        parsed_table
    );

    // 21-22. Register parse (no DB write) & confirm (transactional write)
    let docx_bytes = write_docx_from_text(
        "采购合同文本",
        &[
            "合同编号：HT-AI-2026-01".into(),
            "合同名称：2026钢筋采购合同".into(),
            "供应商名称：华南建材有限公司".into(),
            "含税金额：200000".into(),
        ],
    )
    .unwrap();
    let (mp_ct, mp_body) = build_multipart_body(
        &[],
        Some((
            "file",
            "contract.docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            &docx_bytes,
        )),
    );
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/ai/register/parse")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", mp_ct)
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let parse_j = body_json(r).await;
    assert_eq!(parse_j["data"]["aiEnabled"], true);
    // Parse must NOT write to DB yet
    assert!(store.list_contracts(Some(&pid), None, 1, 20).await.unwrap().0.len() == 1);

    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/register/confirm",
        Some(&token),
        Some(&pid),
        Some(json!({
            "supplier": {
                "name": "华南建材有限公司",
                "contactName": "王经理",
                "contactPhone": "13800138000"
            },
            "contract": {
                "code": "HT-AI-2026-01",
                "name": "2026钢筋采购合同",
                "amountWithTax": 200000.0,
                "taxRatePct": 13.0
            }
        })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let confirm_j = body_json(r).await;
    assert_eq!(confirm_j["code"], 0);
    assert_eq!(confirm_j["data"]["supplierCreated"], true);
    assert_eq!(store.list_contracts(Some(&pid), None, 1, 20).await.unwrap().0.len(), 2);

    // 23-24. Report generate & export (docx + pdf)
    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/report/generate",
        Some(&token),
        Some(&pid),
        Some(json!({ "kind": "monthly", "extra": "强调合同与履约" })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let rep_j = body_json(r).await;
    let md_content = rep_j["data"]["markdown"].as_str().unwrap_or("报告内容").to_string();
    assert!(!md_content.is_empty());

    for fmt in ["docx", "pdf"] {
        let er = json_req(
            &app,
            Method::POST,
            "/api/ai/report/export",
            Some(&token),
            Some(&pid),
            Some(json!({ "title": "测试月报", "markdown": md_content, "format": fmt })),
        )
        .await;
        assert_eq!(er.status(), StatusCode::OK);
        let eb = body_bytes(er).await;
        if fmt == "pdf" {
            assert!(eb.starts_with(b"%PDF-"), "expected PDF header");
        } else {
            let entries = read_zip_entries(&eb).unwrap();
            assert!(entries.iter().any(|(n, _)| n == "word/document.xml"));
        }
    }

    // 25-29. Anomalies + Supplier Alerts
    for path in [
        "/api/ai/anomaly/window",
        "/api/ai/anomaly/payment",
        "/api/ai/anomaly/quote",
        "/api/ai/anomaly/fulfillment",
        "/api/ai/alerts/supplier",
    ] {
        let ar = json_req(&app, Method::GET, path, Some(&token), Some(&pid), None).await;
        assert_eq!(ar.status(), StatusCode::OK, "failed route {}", path);
        let aj = body_json(ar).await;
        assert_eq!(aj["code"], 0, "bad envelope on {}: {}", path, aj);
    }

    // 30-31. Search reindex & semantic search (vector+RRF enabled, plus keyword fallback when disabled)
    {
        let _env_guard = ENV_LOCK.lock().await;
        std::env::set_var("AI_EMBEDDING_MODEL", "mock-text-embedding-3");
        std::env::set_var("AI_EMBEDDING_DIM", "8");
        let r = json_req(
            &app,
            Method::POST,
            "/api/ai/search/reindex",
            Some(&token),
            Some(&pid),
            Some(json!({ "source": "supplier" })),
        )
        .await;
        assert_eq!(r.status(), StatusCode::OK);
        let reidx_j = body_json(r).await;
        assert_eq!(reidx_j["data"]["written"], true, "reidx_j={}", reidx_j);
        assert!(reidx_j["data"]["count"].as_i64().unwrap_or(0) >= 2);

        let r = json_req(
            &app,
            Method::GET,
            "/api/ai/search?source=supplier&q=%E5%BB%BA%E6%9D%90",
            Some(&token),
            Some(&pid),
            None,
        )
        .await;
        assert_eq!(r.status(), StatusCode::OK);
        let srch_j = body_json(r).await;
        assert_eq!(srch_j["data"]["vectorUsed"], true, "srch_j={}", srch_j);
        assert!(!srch_j["data"]["hits"].as_array().unwrap().is_empty());

        std::env::remove_var("AI_EMBEDDING_MODEL");
        std::env::remove_var("AI_EMBEDDING_DIM");
        let r_kw = json_req(
            &app,
            Method::GET,
            "/api/ai/search?source=supplier&q=%E5%BB%BA%E6%9D%90",
            Some(&token),
            Some(&pid),
            None,
        )
        .await;
        assert_eq!(r_kw.status(), StatusCode::OK);
        let kw_j = body_json(r_kw).await;
        assert_eq!(kw_j["data"]["vectorUsed"], false);
        assert!(!kw_j["data"]["hits"].as_array().unwrap().is_empty());
    }

    // 32-35. Profile, Forecast, Content Redact, Recommend
    let r = json_req(&app, Method::GET, "/api/ai/profile/supplier", Some(&token), Some(&pid), None).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(body_json(r).await["code"], 0);

    let r = json_req(&app, Method::GET, "/api/ai/forecast/settlement", Some(&token), Some(&pid), None).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(body_json(r).await["code"], 0);

    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/content/redact",
        Some(&token),
        Some(&pid),
        Some(json!({
            "text": "联系人张三，电话13812345678，身份证440301199001011234，银行卡6222021234567890123，邮箱alice@example.com。"
        })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let red_j = body_json(r).await;
    let red_text = red_j["data"]["redacted"].as_str().unwrap();
    assert!(!red_text.contains("13812345678"));
    assert!(!red_text.contains("440301199001011234"));
    assert!(!red_text.contains("6222021234567890123"));
    assert!(!red_text.contains("alice@example.com"));
    assert!(red_j["data"]["total"].as_u64().unwrap() >= 4);

    let r = json_req(&app, Method::GET, "/api/ai/recommend/supplier", Some(&token), Some(&pid), None).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(body_json(r).await["code"], 0);

    // 36-37. Agent Plan & Execute (including RBAC permission check for non-super-admin)
    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/agent/plan",
        Some(&token),
        Some(&pid),
        Some(json!({
            "steps": [
                {
                    "tool": "supplier.create",
                    "args": {
                        "name": "AI智能创建供应商",
                        "contactName": "赵工",
                        "contactPhone": "13911112222"
                    }
                }
            ]
        })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let plan_j = body_json(r).await;
    assert_eq!(plan_j["data"]["ok"], true);
    assert_eq!(plan_j["data"]["needsConfirm"], true);
    let confirm_token = plan_j["data"]["confirmToken"].as_str().unwrap().to_string();
    let steps = plan_j["data"]["steps"].clone();

    // Execute as super-admin -> creates supplier
    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/agent/execute",
        Some(&token),
        Some(&pid),
        Some(json!({ "steps": steps, "confirmToken": confirm_token })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let exec_j = body_json(r).await;
    assert_eq!(exec_j["data"]["executed"], true, "exec_j={}", exec_j);

    // Non-super-admin without `supplier:create` MUST be rejected on step execution (or `ai:use`)
    let limited_id = Uuid::new_v4().to_string();
    let pwd_hash = bcrypt::hash("pass123", 4).unwrap();
    sqlx::query(
        "INSERT INTO users (id, username, password_hash, real_name, is_super_admin, status, token_version, created_at, updated_at) VALUES (?, 'viewer', ?, '只读用户', 0, 1, 0, 1, 1)",
    )
    .bind(&limited_id)
    .bind(&pwd_hash)
    .execute(&store.pool)
    .await
    .unwrap();
    // Grant `ai:use` only (NO `supplier:create`) via existing Batch 1 RBAC tables
    sqlx::query(
        "INSERT OR IGNORE INTO roles (id, code, name, created_at, updated_at) VALUES ('r1', 'VIEWER', '观察者', 1, 1);
         INSERT OR IGNORE INTO permissions (id, code, name, module, created_at) VALUES ('p1', 'ai:use', '使用AI', 'ai', 1);
         INSERT OR IGNORE INTO user_roles (id, user_id, role_id) VALUES (?, ?, 'r1');
         INSERT OR IGNORE INTO role_permissions (id, role_id, permission_id)
         SELECT 'rp-r1-ai-use', 'r1', id FROM permissions WHERE code = 'ai:use';",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&limited_id)
    .execute(&store.pool)
    .await
    .unwrap();
    add_project_member(&store, &pid, &limited_id).await;
    let viewer_login = json_req(
        &app,
        Method::POST,
        "/api/auth/login",
        None,
        None,
        Some(json!({ "username": "viewer", "password": "pass123" })),
    )
    .await;
    let viewer_tok = body_json(viewer_login).await["data"]["token"].as_str().unwrap().to_string();
    let deny_r = json_req(
        &app,
        Method::POST,
        "/api/ai/agent/execute",
        Some(&viewer_tok),
        Some(&pid),
        Some(json!({ "steps": steps, "confirmToken": confirm_token })),
    )
    .await;
    assert_eq!(deny_r.status(), StatusCode::FORBIDDEN);

    // 38. GET /api/ai/analysis/supply-chain
    let r = json_req(&app, Method::GET, "/api/ai/analysis/supply-chain", Some(&token), Some(&pid), None).await;
    assert_eq!(r.status(), StatusCode::OK);
    let scm_j = body_json(r).await;
    assert_eq!(scm_j["code"], 0);
    assert!(scm_j["data"]["facts"]["totals"]["contractCount"].as_i64().unwrap() >= 1);
    assert!(!scm_j["data"]["facts"]["suppliers"].as_array().unwrap().is_empty());

    // 39-47. All 9 Analytics routes (/api/ai/analytics/*)
    let bad_ds = json_req(&app, Method::GET, "/api/ai/analytics/datasets?scope=invalid", Some(&token), Some(&pid), None).await;
    assert_eq!(bad_ds.status(), StatusCode::BAD_REQUEST);

    let r = json_req(&app, Method::GET, "/api/ai/analytics/datasets", Some(&token), Some(&pid), None).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(!body_json(r).await["data"]["datasets"].as_array().unwrap().is_empty());

    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/analytics/plan",
        Some(&token),
        Some(&pid),
        Some(json!({ "text": "查看当前项目合同概览" })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let aplan_j = body_json(r).await;
    assert_eq!(aplan_j["code"], 0);

    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/analytics/report",
        Some(&token),
        Some(&pid),
        Some(json!({
            "text": "汇总当前项目合同情况",
            "datasets": ["contract.summary", "contract.detail"],
            "title": "AI经营分析月报"
        })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let arep_j = body_json(r).await;
    let report_id = arep_j["data"]["id"].as_str().unwrap().to_string();

    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/analytics/workbook",
        Some(&token),
        Some(&pid),
        Some(json!({
            "reportId": report_id,
            "datasets": ["contract.detail"]
        })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let wb_j = body_json(r).await;
    assert!(!wb_j["data"]["fileName"].as_str().unwrap().is_empty());
    assert!(wb_j["data"]["sheets"].as_array().unwrap().len() >= 1);

    let r = json_req(&app, Method::GET, "/api/ai/analytics", Some(&token), Some(&pid), None).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(body_json(r).await["data"]["total"].as_i64().unwrap() >= 1);

    let r = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/analytics/{}", report_id),
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(body_json(r).await["data"]["id"], report_id);

    for fmt in ["docx", "pdf"] {
        let er = json_req(
            &app,
            Method::GET,
            &format!("/api/ai/analytics/{}/export?format={}", report_id, fmt),
            Some(&token),
            Some(&pid),
            None,
        )
        .await;
        assert_eq!(er.status(), StatusCode::OK, "analytics export fmt={}", fmt);
        let eb = body_bytes(er).await;
        match fmt {
            "docx" => {
                let entries = read_zip_entries(&eb).unwrap();
                assert!(entries.iter().any(|(n, _)| n == "word/document.xml"));
            }
            "pdf" => assert!(eb.starts_with(b"%PDF-")),
            _ => unreachable!(),
        }
    }

    let r = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/analytics/{}/workbook", report_id),
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let wb_bytes = body_bytes(r).await;
    assert!(!read_xlsx_or_csv(&wb_bytes, "wb.xlsx").unwrap().is_empty());

    // Delete report (keep a second report for S3 sync test below)
    let r2 = json_req(
        &app,
        Method::POST,
        "/api/ai/analytics/report",
        Some(&token),
        Some(&pid),
        Some(json!({ "text": "待同步分析报告", "datasets": ["contract.summary"], "title": "S3同步AI报告" })),
    )
    .await;
    let sync_report_id = body_json(r2).await["data"]["id"].as_str().unwrap().to_string();

    let del_r = json_req(
        &app,
        Method::DELETE,
        &format!("/api/ai/analytics/{}", report_id),
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(del_r.status(), StatusCode::OK);
    let del_j = body_json(del_r).await;
    assert_eq!(del_j["data"]["id"], report_id);
    assert_eq!(del_j["data"]["deleted"], true);

    // 48. AiAnalyticsReport S3 Sync Roundtrip
    assert!(SyncEntityKind::ALL.contains(&SyncEntityKind::AiAnalyticsReport));
    let (s3_url, s3_task) = spawn_mock_s3().await;
    let dir_b = std::env::temp_dir().join(format!("cms-b5-sync-b-{}", Uuid::new_v4().simple()));
    let store_b = LocalStore::open(Path::new(":memory:"), &dir_b, Some("dev-b".into()))
        .await
        .unwrap();
    let s3_cfg = S3Config {
        endpoint: s3_url,
        region: "us-east-1".into(),
        bucket: "cms-b5".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        prefix: "cms/v1".into(),
        force_path_style: true,
    };
    store.save_s3_config(&s3_cfg).await.unwrap();
    store_b.save_s3_config(&s3_cfg).await.unwrap();

    let push_res = run_sync(&store).await.unwrap();
    assert!(push_res.errors.is_empty(), "push errors: {:?}", push_res.errors);
    assert!(push_res.pushed >= 1);

    let pull_res = run_sync(&store_b).await.unwrap();
    assert!(pull_res.errors.is_empty(), "pull errors: {:?}", pull_res.errors);
    assert!(pull_res.pulled >= 1);

    let synced_rep: Option<String> = sqlx::query_scalar(
        "SELECT title FROM ai_analytics_reports WHERE id = ? AND deleted = 0",
    )
    .bind(&sync_report_id)
    .fetch_optional(&store_b.pool)
    .await
    .unwrap();
    assert_eq!(synced_rep.as_deref(), Some("S3同步AI报告"));

    // Keep con referenced cleanly
    assert!(!con.id.is_empty());

    s3_task.abort();
    ai_task.abort();
    let _ = tokio::fs::remove_dir_all(&dir).await;
    let _ = tokio::fs::remove_dir_all(&dir_b).await;
}

// ---------- Gate 2 Challenger Regression Tests ----------

fn parse_sse_frames(raw: &str) -> Vec<(String, Value)> {
    let mut frames = Vec::new();
    for block in raw.split("\n\n") {
        let block = block.trim();
        if block.is_empty() || block.starts_with(':') {
            continue;
        }
        let mut ev = String::new();
        let mut data_lines = Vec::new();
        for line in block.lines() {
            if let Some(rest) = line.strip_prefix("event:") {
                ev = rest.trim().to_string();
            } else if let Some(rest) = line.strip_prefix("data:") {
                data_lines.push(rest.trim());
            }
        }
        if !ev.is_empty() && !data_lines.is_empty() {
            let joined = data_lines.join("\n");
            let val: Value = serde_json::from_str(&joined)
                .unwrap_or_else(|e| panic!("SSE frame {} has invalid JSON ({}): {}", ev, e, joined));
            frames.push((ev, val));
        }
    }
    frames
}

/// Build a ZIP archive where each entry is Deflate-compressed (compression method 8)
/// to mimic real Excel / Word OOXML exports.
fn write_deflated_zip_bytes(entries: &[ZipEntryInput]) -> Vec<u8> {
    const CRC32: crc::Crc<u32> = crc::Crc::<u32>::new(&crc::CRC_32_ISO_HDLC);
    fn put_u16(b: &mut Vec<u8>, v: u16) {
        b.extend_from_slice(&v.to_le_bytes());
    }
    fn put_u32(b: &mut Vec<u8>, v: u32) {
        b.extend_from_slice(&v.to_le_bytes());
    }

    let mut out = Vec::new();
    struct CdRec {
        path: Vec<u8>,
        crc: u32,
        comp_size: u32,
        uncomp_size: u32,
        offset: u32,
    }
    let mut cds = Vec::new();
    for e in entries {
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&e.data).unwrap();
        let comp = enc.finish().unwrap();
        let crc = CRC32.checksum(&e.data);
        let path = e.path.as_bytes().to_vec();
        let offset = out.len() as u32;

        put_u32(&mut out, 0x0403_4b50);
        put_u16(&mut out, 20);
        put_u16(&mut out, 0x0800);
        put_u16(&mut out, 8); // Deflate
        put_u16(&mut out, 0);
        put_u16(&mut out, 0x5421);
        put_u32(&mut out, crc);
        put_u32(&mut out, comp.len() as u32);
        put_u32(&mut out, e.data.len() as u32);
        put_u16(&mut out, path.len() as u16);
        put_u16(&mut out, 0);
        out.extend_from_slice(&path);
        out.extend_from_slice(&comp);

        cds.push(CdRec {
            path,
            crc,
            comp_size: comp.len() as u32,
            uncomp_size: e.data.len() as u32,
            offset,
        });
    }
    let cd_off = out.len() as u32;
    for r in &cds {
        put_u32(&mut out, 0x0201_4b50);
        put_u16(&mut out, 20);
        put_u16(&mut out, 20);
        put_u16(&mut out, 0x0800);
        put_u16(&mut out, 8);
        put_u16(&mut out, 0);
        put_u16(&mut out, 0x5421);
        put_u32(&mut out, r.crc);
        put_u32(&mut out, r.comp_size);
        put_u32(&mut out, r.uncomp_size);
        put_u16(&mut out, r.path.len() as u16);
        put_u16(&mut out, 0);
        put_u16(&mut out, 0);
        put_u16(&mut out, 0);
        put_u16(&mut out, 0);
        put_u32(&mut out, 0);
        put_u32(&mut out, r.offset);
        out.extend_from_slice(&r.path);
    }
    let cd_sz = (out.len() as u32) - cd_off;
    put_u32(&mut out, 0x0605_4b50);
    put_u16(&mut out, 0);
    put_u16(&mut out, 0);
    put_u16(&mut out, cds.len() as u16);
    put_u16(&mut out, cds.len() as u16);
    put_u32(&mut out, cd_sz);
    put_u32(&mut out, cd_off);
    put_u16(&mut out, 0);
    out
}

async fn setup_seeded_app_with_mock(
    mock_url: &str,
) -> (
    axum::Router,
    LocalStore,
    std::path::PathBuf,
    String,
    String,
) {
    let dir = std::env::temp_dir().join(format!("cms-b5-reg-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open(Path::new(":memory:"), &dir, Some("dev-reg".into()))
        .await
        .unwrap();
    let proj = store
        .create_project(&json!({ "code": "P-REG", "name": "回归测试项目" }))
        .await
        .unwrap();
    let sup = store
        .create_supplier(&json!({
            "name": "中建回归建材有限公司",
            "contact": "李工",
            "phone": "13800009999"
        }))
        .await
        .unwrap();
    let today_str = chrono::Local::now().date_naive().format("%Y-%m-%d").to_string();
    let _con = store
        .create_contract(
            &json!({
                "contractCode": "HT-SEED-001",
                "name": "主体钢筋合同",
                "supplierId": sup.id,
                "contractAmount": 120000.0,
                "status": "SIGNED",
                "signDate": today_str
            }),
            Some(&proj.id),
        )
        .await
        .unwrap();

    let app = cms_server::build_local_router(store.clone());
    let login_res = json_req(
        &app,
        Method::POST,
        "/api/auth/login",
        None,
        None,
        Some(json!({ "username": "admin", "password": "admin123" })),
    )
    .await;
    let token = body_json(login_res).await["data"]["token"]
        .as_str()
        .unwrap()
        .to_string();

    if !mock_url.is_empty() {
        let r = json_req(
            &app,
            Method::PUT,
            "/api/ai/setting",
            Some(&token),
            None,
            Some(json!({
                "enabled": true,
                "baseUrl": mock_url,
                "apiKey": "sk-reg-secret-9999",
                "model": "mock-gpt-4o"
            })),
        )
        .await;
        assert_eq!(r.status(), StatusCode::OK);
    }

    (app, store, dir, token, proj.id)
}

async fn create_rbac_user_and_login(
    app: &axum::Router,
    store: &LocalStore,
    username: &str,
    perms: &[&str],
) -> (String, String) {
    let uid = Uuid::new_v4().to_string();
    let rid = Uuid::new_v4().to_string();
    let hash = bcrypt::hash("pass123", 4).unwrap();
    sqlx::query(
        "INSERT INTO users (id, username, password_hash, real_name, is_super_admin, status, token_version, created_at, updated_at)
         VALUES (?, ?, ?, ?, 0, 1, 0, 1, 1)",
    )
    .bind(&uid)
    .bind(username)
    .bind(&hash)
    .bind(username)
    .execute(&store.pool)
    .await
    .unwrap();

    sqlx::query("INSERT INTO roles (id, code, name, created_at, updated_at) VALUES (?, ?, ?, 1, 1)")
        .bind(&rid)
        .bind(format!("ROLE_{}", username))
        .bind(username)
        .execute(&store.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_roles (id, user_id, role_id) VALUES (?, ?, ?)")
        .bind(Uuid::new_v4().to_string())
        .bind(&uid)
        .bind(&rid)
        .execute(&store.pool)
        .await
        .unwrap();

    for p in perms {
        let fallback_pid = Uuid::new_v4().to_string();
        sqlx::query("INSERT OR IGNORE INTO permissions (id, code, name, module, created_at) VALUES (?, ?, ?, 'ai', 1)")
            .bind(&fallback_pid)
            .bind(p)
            .bind(p)
            .execute(&store.pool)
            .await
            .unwrap();
        let pid: String = sqlx::query_scalar("SELECT id FROM permissions WHERE code = ?")
            .bind(p)
            .fetch_one(&store.pool)
            .await
            .unwrap();
        sqlx::query("INSERT OR IGNORE INTO role_permissions (id, role_id, permission_id) VALUES (?, ?, ?)")
            .bind(Uuid::new_v4().to_string())
            .bind(&rid)
            .bind(&pid)
            .execute(&store.pool)
            .await
            .unwrap();
    }

    let login = json_req(
        app,
        Method::POST,
        "/api/auth/login",
        None,
        None,
        Some(json!({ "username": username, "password": "pass123" })),
    )
    .await;
    assert_eq!(login.status(), StatusCode::OK);
    let tok = body_json(login).await["data"]["token"]
        .as_str()
        .unwrap()
        .to_string();
    (uid, tok)
}

async fn add_project_member(store: &LocalStore, project_id: &str, user_id: &str) {
    sqlx::query("INSERT OR IGNORE INTO project_members (id, project_id, user_id, role_code, created_at) VALUES (?, ?, ?, 'MEMBER', 1)")
        .bind(Uuid::new_v4().to_string())
        .bind(project_id)
        .bind(user_id)
        .execute(&store.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn batch5_sse_stream_resume_stop_and_isolation() {
    // Custom mock OpenAI with controllable slow delay for stop testing
    let app_mock = Router::new().route(
        "/v1/chat/completions",
        post(|Json(body): Json<Value>| async move {
            let txt = body["messages"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|m| m["content"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            if txt.contains("慢速中断测试") {
                tokio::time::sleep(std::time::Duration::from_millis(350)).await;
            }
            let reply = "当前项目共有 1 份合同，总额 120000.00 元。";
            if body["stream"].as_bool().unwrap_or(false) {
                let sse = format!(
                    "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                    json!({ "choices": [{ "delta": { "content": "当前项目共有 1 份合同，" } }] }),
                    json!({ "choices": [{ "delta": { "content": "总额 120000.00 元。" } }] }),
                );
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
                    .body(Body::from(sse))
                    .unwrap()
            } else {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "choices": [{ "message": { "content": reply } }]
                        })
                        .to_string(),
                    ))
                    .unwrap()
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let ai_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app_mock).await;
    });

    let (app, store, dir, token, pid) = setup_seeded_app_with_mock(&mock_url).await;

    // 1. Direct SSE ask/stream framing & headers
    let r = json_req(
        &app,
        Method::POST,
        "/api/ai/chat/ask/stream",
        Some(&token),
        Some(&pid),
        Some(json!({ "text": "合同情况汇总" })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(r
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .contains("text/event-stream"));
    assert_eq!(
        r.headers()
            .get("x-accel-buffering")
            .and_then(|v| v.to_str().ok()),
        Some("no")
    );
    let raw_sse = String::from_utf8(body_bytes(r).await).unwrap();
    let frames = parse_sse_frames(&raw_sse);
    assert!(frames.iter().any(|(e, _)| e == "phase"));
    assert!(frames.iter().any(|(e, _)| e == "delta"));
    assert!(frames.iter().any(|(e, _)| e == "final"));
    assert_eq!(frames.last().map(|(e, _)| e.as_str()), Some("done"));

    // 2. Empty question -> SSE error frame
    let r_err = json_req(
        &app,
        Method::POST,
        "/api/ai/chat/ask/stream",
        Some(&token),
        Some(&pid),
        Some(json!({ "text": "   " })),
    )
    .await;
    assert_eq!(r_err.status(), StatusCode::OK);
    let err_frames = parse_sse_frames(&String::from_utf8(body_bytes(r_err).await).unwrap());
    assert_eq!(err_frames.first().map(|(e, _)| e.as_str()), Some("error"));

    // 3. Background run + concurrent runs ordering + from= resume edge cases
    let mut run_ids = Vec::new();
    for idx in 0..4 {
        let rr = json_req(
            &app,
            Method::POST,
            "/api/ai/chat/runs",
            Some(&token),
            Some(&pid),
            Some(json!({ "question": format!("并发问数 {}", idx) })),
        )
        .await;
        assert_eq!(rr.status(), StatusCode::OK);
        run_ids.push(
            body_json(rr).await["data"]["runId"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }

    for run_id in &run_ids {
        let mut status = String::new();
        for _ in 0..100 {
            let sr = json_req(
                &app,
                Method::GET,
                &format!("/api/ai/chat/runs/{}", run_id),
                Some(&token),
                Some(&pid),
                None,
            )
            .await;
            status = body_json(sr).await["data"]["status"]
                .as_str()
                .unwrap_or("")
                .to_string();
            if matches!(status.as_str(), "done" | "failed" | "stopped") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(status, "done");

        // from=0 returns full stream ending with final -> done
        let s0 = json_req(
            &app,
            Method::GET,
            &format!("/api/ai/chat/runs/{}/stream?from=0", run_id),
            Some(&token),
            Some(&pid),
            None,
        )
        .await;
        let f0 = parse_sse_frames(&String::from_utf8(body_bytes(s0).await).unwrap());
        let final_pos = f0.iter().position(|(e, _)| e == "final").expect("missing final");
        let done_pos = f0.iter().position(|(e, _)| e == "done").expect("missing done");
        assert!(final_pos < done_pos, "final must precede done: {:?}", f0);
        assert_eq!(done_pos, f0.len() - 1, "done must be last frame: {:?}", f0);

        // from=2 skips first 2 frames
        let s2 = json_req(
            &app,
            Method::GET,
            &format!("/api/ai/chat/runs/{}/stream?from=2", run_id),
            Some(&token),
            Some(&pid),
            None,
        )
        .await;
        let f2 = parse_sse_frames(&String::from_utf8(body_bytes(s2).await).unwrap());
        assert_eq!(f2.len(), f0.len() - 2);

        // from=999 (beyond buffer) emits done cleanly without duplicating deltas
        let s999 = json_req(
            &app,
            Method::GET,
            &format!("/api/ai/chat/runs/{}/stream?from=999", run_id),
            Some(&token),
            Some(&pid),
            None,
        )
        .await;
        let f999 = parse_sse_frames(&String::from_utf8(body_bytes(s999).await).unwrap());
        assert_eq!(f999.len(), 1);
        assert_eq!(f999[0].0, "done");

        // negative from=-5 clamped to 0
        let sneg = json_req(
            &app,
            Method::GET,
            &format!("/api/ai/chat/runs/{}/stream?from=-5", run_id),
            Some(&token),
            Some(&pid),
            None,
        )
        .await;
        let fneg = parse_sse_frames(&String::from_utf8(body_bytes(sneg).await).unwrap());
        assert_eq!(fneg.len(), f0.len());
    }

    // 4. Snapshot replay when in-memory buffer is absent (simulating restart)
    let cold_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO ai_chat_runs (id, project_id, created_by, created_by_name, question, status, answer_text, accepted, event_count, created_at, updated_at)
         VALUES (?, ?, 'local-admin', 'admin', '冷启动测试', 'done', '快照答案 120000.00', 1, 3, 1, 1)",
    )
    .bind(&cold_id)
    .bind(&pid)
    .execute(&store.pool)
    .await
    .unwrap();
    let scold = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/chat/runs/{}/stream?from=0", cold_id),
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    let fcold = parse_sse_frames(&String::from_utf8(body_bytes(scold).await).unwrap());
    assert_eq!(fcold.len(), 2);
    assert_eq!(fcold[0].0, "final");
    assert_eq!(fcold[0].1["replayedFromSnapshot"], true);
    assert_eq!(fcold[1].0, "done");
    assert_eq!(fcold[1].1["replayedFromSnapshot"], true);

    // 5. Stop run against slow LLM -> must transition to stopped and NOT persist chat report
    let before_reports: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ai_analytics_reports WHERE answer_mode = 'chat' AND deleted = 0",
    )
    .fetch_one(&store.pool)
    .await
    .unwrap();

    let slow_run = json_req(
        &app,
        Method::POST,
        "/api/ai/chat/runs",
        Some(&token),
        Some(&pid),
        Some(json!({ "question": "慢速中断测试" })),
    )
    .await;
    let slow_id = body_json(slow_run).await["data"]["runId"]
        .as_str()
        .unwrap()
        .to_string();
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    let stop_r = json_req(
        &app,
        Method::POST,
        &format!("/api/ai/chat/runs/{}/stop", slow_id),
        Some(&token),
        Some(&pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(stop_r.status(), StatusCode::OK);
    assert_eq!(body_json(stop_r).await["data"]["status"], "stopping");

    let mut slow_status = String::new();
    for _ in 0..80 {
        let sr = json_req(
            &app,
            Method::GET,
            &format!("/api/ai/chat/runs/{}", slow_id),
            Some(&token),
            Some(&pid),
            None,
        )
        .await;
        slow_status = body_json(sr).await["data"]["status"]
            .as_str()
            .unwrap_or("")
            .to_string();
        if matches!(slow_status.as_str(), "done" | "failed" | "stopped") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(slow_status, "stopped");

    let after_reports: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ai_analytics_reports WHERE answer_mode = 'chat' AND deleted = 0",
    )
    .fetch_one(&store.pool)
    .await
    .unwrap();
    assert_eq!(after_reports, before_reports, "stopped run must not persist AiAnalyticsReport");

    // 6. Non-owner isolation: another user with ai:view + ai:use gets 404 on admin's run & record
    let (u2_id, u2_tok) = create_rbac_user_and_login(&app, &store, "other_ai_user", &["ai:view", "ai:use"]).await;
    add_project_member(&store, &pid, &u2_id).await;
    let r_other_snap = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/chat/runs/{}", run_ids[0]),
        Some(&u2_tok),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(r_other_snap.status(), StatusCode::NOT_FOUND);
    let r_other_stream = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/chat/runs/{}/stream", run_ids[0]),
        Some(&u2_tok),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(r_other_stream.status(), StatusCode::NOT_FOUND);
    let r_other_stop = json_req(
        &app,
        Method::POST,
        &format!("/api/ai/chat/runs/{}/stop", run_ids[0]),
        Some(&u2_tok),
        Some(&pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(r_other_stop.status(), StatusCode::NOT_FOUND);

    ai_task.abort();
    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn batch5_number_reconciliation_dates_vs_decimals() {
    let app_mock = Router::new().route(
        "/v1/chat/completions",
        post(|Json(body): Json<Value>| async move {
            let txt = body["messages"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|m| m["content"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            let reply = if txt.contains("CASE_GROUNDED_DATES_DECIMALS") {
                "1. 截至 2026-03-01（2026/03/01、2026.03.01、2026年03月01日），单据 XM-2026-003 统计。\n2. 共有 1 份合同，含税总额 120000.00 元（即 120,000.00 元，12万元）。"
            } else if txt.contains("CASE_HALLUCINATED_DECIMAL") {
                "当前合同含税总额为 120000.55 元。"
            } else if txt.contains("CASE_HALLUCINATED_PCT") {
                "当前项目合同同比增长 25%。"
            } else {
                "当前项目共有 1 份合同，总额 120000.00 元。"
            };
            let sse = format!(
                "data: {}\n\ndata: [DONE]\n\n",
                json!({ "choices": [{ "delta": { "content": reply } }] })
            );
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
                .body(Body::from(sse))
                .unwrap()
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let ai_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app_mock).await;
    });

    let (app, _store, dir, token, pid) = setup_seeded_app_with_mock(&mock_url).await;

    // Grounded: dates (ISO/slash/dot/Chinese), doc code, list ordinal, 120000.00, 120,000.00, 12万
    let r_ok = json_req(
        &app,
        Method::POST,
        "/api/ai/chat/ask",
        Some(&token),
        Some(&pid),
        Some(json!({ "text": "CASE_GROUNDED_DATES_DECIMALS" })),
    )
    .await;
    assert_eq!(r_ok.status(), StatusCode::OK);
    let j_ok = body_json(r_ok).await;
    assert_eq!(j_ok["data"]["accepted"], true, "j_ok={}", j_ok);
    assert_eq!(j_ok["data"]["source"], "llm");
    assert!(j_ok["data"]["discardedNumbers"].as_array().unwrap().is_empty());

    // Hallucinated decimal (120000.55)
    let r_dec = json_req(
        &app,
        Method::POST,
        "/api/ai/chat/ask",
        Some(&token),
        Some(&pid),
        Some(json!({ "text": "CASE_HALLUCINATED_DECIMAL" })),
    )
    .await;
    let j_dec = body_json(r_dec).await;
    assert_eq!(j_dec["data"]["accepted"], false, "j_dec={}", j_dec);
    assert_eq!(j_dec["data"]["source"], "template");
    assert!(j_dec["data"]["discardedNumbers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "120000.55"));

    // Hallucinated percentage (25%)
    let r_pct = json_req(
        &app,
        Method::POST,
        "/api/ai/chat/ask",
        Some(&token),
        Some(&pid),
        Some(json!({ "text": "CASE_HALLUCINATED_PCT" })),
    )
    .await;
    let j_pct = body_json(r_pct).await;
    assert_eq!(j_pct["data"]["accepted"], false, "j_pct={}", j_pct);
    assert!(j_pct["data"]["discardedNumbers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "25"));

    ai_task.abort();
    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn batch5_settings_masking_rbac_and_project_context() {
    let _env_guard = ENV_LOCK.lock().await;
    let (mock_url, _st, ai_task) = spawn_mock_openai().await;
    let (app, store, dir, token, pid) = setup_seeded_app_with_mock(&mock_url).await;

    // 1. Secret masking in DB (protect_secret) and updates without wiping apiKey
    let stored_raw: String = sqlx::query_scalar("SELECT value FROM sys_params WHERE key = 'ai.apiKey'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert!(!stored_raw.contains("sk-reg-secret-9999"), "sys_params must encrypt apiKey");

    let r_upd = json_req(
        &app,
        Method::PUT,
        "/api/ai/setting",
        Some(&token),
        None,
        Some(json!({ "model": "mock-gpt-4o-mini", "models": { "intent": "intent-m" } })),
    )
    .await;
    assert_eq!(r_upd.status(), StatusCode::OK);
    let j_upd = body_json(r_upd).await;
    assert_eq!(j_upd["data"]["apiKeySaved"], true);
    assert_eq!(j_upd["data"]["model"], "mock-gpt-4o-mini");

    // Clear purpose override -> falls back to global model
    let r_clr = json_req(
        &app,
        Method::PUT,
        "/api/ai/setting",
        Some(&token),
        None,
        Some(json!({ "models": { "intent": "" } })),
    )
    .await;
    assert_eq!(r_clr.status(), StatusCode::OK);
    let j_clr = body_json(r_clr).await;
    let intent_p = j_clr["data"]["purposes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "intent")
        .unwrap();
    assert_eq!(intent_p["model"], "mock-gpt-4o-mini");
    assert_eq!(intent_p["source"], "default");

    // Empty body -> 400; unknown purpose -> 400; test unknown purpose -> ok=false
    assert_eq!(
        json_req(&app, Method::PUT, "/api/ai/setting", Some(&token), None, Some(json!({}))).await.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        json_req(
            &app,
            Method::PUT,
            "/api/ai/setting",
            Some(&token),
            None,
            Some(json!({ "models": { "bad_purpose": "x" } }))
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let r_test_bad = json_req(
        &app,
        Method::POST,
        "/api/ai/setting/test",
        Some(&token),
        None,
        Some(json!({ "purpose": "bad_purpose" })),
    )
    .await;
    assert_eq!(r_test_bad.status(), StatusCode::OK);
    assert_eq!(body_json(r_test_bad).await["data"]["ok"], false);

    // Clear apiKey with empty string -> apiKeySaved becomes false
    let r_clear_key = json_req(
        &app,
        Method::PUT,
        "/api/ai/setting",
        Some(&token),
        None,
        Some(json!({ "apiKey": "" })),
    )
    .await;
    assert_eq!(r_clear_key.status(), StatusCode::OK);
    assert_eq!(body_json(r_clear_key).await["data"]["apiKeySaved"], false);

    // 2. Non-super-admin RBAC checks
    let (u_no_cfg, tok_ai_only) =
        create_rbac_user_and_login(&app, &store, "ai_user_no_cfg", &["ai:view", "ai:use"]).await;
    add_project_member(&store, &pid, &u_no_cfg).await;
    assert_eq!(
        json_req(&app, Method::GET, "/api/ai/setting", Some(&tok_ai_only), None, None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        json_req(
            &app,
            Method::POST,
            "/api/ai/search/reindex",
            Some(&tok_ai_only),
            Some(&pid),
            Some(json!({ "source": "supplier" }))
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    // Agent plan + execute RBAC & confirmToken tampering
    let plan_r = json_req(
        &app,
        Method::POST,
        "/api/ai/agent/plan",
        Some(&tok_ai_only),
        Some(&pid),
        Some(json!({
            "steps": [{ "tool": "supplier.create", "args": { "name": "RBAC供应商", "contactName": "周工" } }]
        })),
    )
    .await;
    let plan_j = body_json(plan_r).await;
    let confirm_tok = plan_j["data"]["confirmToken"].as_str().unwrap().to_string();
    let steps = plan_j["data"]["steps"].clone();

    // Without supplier:create -> 403
    assert_eq!(
        json_req(
            &app,
            Method::POST,
            "/api/ai/agent/execute",
            Some(&tok_ai_only),
            Some(&pid),
            Some(json!({ "steps": steps, "confirmToken": confirm_tok }))
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    // With ai:use + supplier:create: wrong token -> 400; valid token -> 200
    let (u_sup, tok_with_sup) = create_rbac_user_and_login(
        &app,
        &store,
        "ai_user_sup_create",
        &["ai:view", "ai:use", "supplier:create"],
    )
    .await;
    add_project_member(&store, &pid, &u_sup).await;
    assert_eq!(
        json_req(
            &app,
            Method::POST,
            "/api/ai/agent/execute",
            Some(&tok_with_sup),
            Some(&pid),
            Some(json!({ "steps": steps, "confirmToken": "00000000" }))
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let ok_exec = json_req(
        &app,
        Method::POST,
        "/api/ai/agent/execute",
        Some(&tok_with_sup),
        Some(&pid),
        Some(json!({ "steps": steps, "confirmToken": confirm_tok })),
    )
    .await;
    assert_eq!(ok_exec.status(), StatusCode::OK);
    assert_eq!(body_json(ok_exec).await["data"]["executed"], true);

    // 3. Missing x-project-id -> 400 code 1412 on all @ProjectId() routes; unknown project -> 404 code 1410
    for (method, path, payload) in [
        (Method::POST, "/api/ai/chat/ask", Some(json!({ "text": "hi" }))),
        (Method::POST, "/api/ai/chat/ask/stream", Some(json!({ "text": "hi" }))),
        (Method::POST, "/api/ai/chat/runs", Some(json!({ "question": "hi" }))),
        (Method::POST, "/api/ai/register/confirm", Some(json!({}))),
        (Method::POST, "/api/ai/report/generate", Some(json!({}))),
        (Method::GET, "/api/ai/anomaly/payment", None),
        (Method::GET, "/api/ai/anomaly/quote", None),
        (Method::GET, "/api/ai/anomaly/fulfillment", None),
        (Method::GET, "/api/ai/alerts/supplier", None),
        (Method::GET, "/api/ai/search?source=supplier&q=a", None),
        (Method::POST, "/api/ai/search/reindex", Some(json!({}))),
        (Method::GET, "/api/ai/profile/supplier", None),
        (Method::GET, "/api/ai/forecast/settlement", None),
        (Method::GET, "/api/ai/recommend/supplier", None),
        (Method::POST, "/api/ai/agent/execute", Some(json!({ "steps": [] }))),
        (Method::POST, "/api/ai/analytics/plan", Some(json!({ "text": "hi" }))),
        (Method::POST, "/api/ai/analytics/report", Some(json!({ "text": "hi" }))),
        (Method::POST, "/api/ai/analytics/workbook", Some(json!({ "text": "hi" }))),
    ] {
        let res = json_req(&app, method.clone(), path, Some(&token), None, payload.clone()).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "expected 400 on {}", path);
        let j = body_json(res).await;
        assert_eq!(j["code"], 1412, "expected code 1412 on {}: {}", path, j);
    }

    let missing_proj = json_req(
        &app,
        Method::GET,
        "/api/ai/profile/supplier",
        Some(&token),
        Some("non-existent-proj-id"),
        None,
    )
    .await;
    assert_eq!(missing_proj.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_json(missing_proj).await["code"], 1410);

    // Query param ?projectId= fallback works when header x-project-id is absent
    let q_fallback = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/profile/supplier?projectId={}", pid),
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(q_fallback.status(), StatusCode::OK);

    ai_task.abort();
    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn batch5_ooxml_deflate_shared_strings_merged_formula_and_docx_roundtrip() {
    let (mock_url, _st, ai_task) = spawn_mock_openai().await;
    let (app, store, dir, token, pid) = setup_seeded_app_with_mock(&mock_url).await;

    // Build a Deflate-compressed (method 8) .xlsx with sharedStrings.xml, merged slave C2, and formula B4
    let xlsx_entries = vec![
        ZipEntryInput {
            path: "[Content_Types].xml".into(),
            data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#.to_vec(),
        },
        ZipEntryInput {
            path: "_rels/.rels".into(),
            data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec(),
        },
        ZipEntryInput {
            path: "xl/workbook.xml".into(),
            data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec(),
        },
        ZipEntryInput {
            path: "xl/_rels/workbook.xml.rels".into(),
            data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#.to_vec(),
        },
        ZipEntryInput {
            path: "xl/sharedStrings.xml".into(),
            data: r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="2" uniqueCount="2"><si><t xml:space="preserve">项目名称：</t></si><si><t>已有秘密内容</t></si></sst>"#.as_bytes().to_vec(),
        },
        ZipEntryInput {
            path: "xl/worksheets/sheet1.xml".into(),
            data: r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="2"><c r="A2" t="s"><v>0</v></c><c r="B2" t="s"><v>1</v></c></row><row r="4"><c r="A4" t="inlineStr"><is><t>公式格</t></is></c><c r="B4"><f>1+1</f><v>2</v></c></row></sheetData><mergeCells count="1"><mergeCell ref="B2:C2"/></mergeCells></worksheet>"#.as_bytes().to_vec(),
        },
    ];
    let deflated_xlsx = write_deflated_zip_bytes(&xlsx_entries);

    // Inspect: sharedStrings label recognized, existing cell value NOT leaked in JSON
    let (mp_ct, mp_body) = build_multipart_body(
        &[],
        Some((
            "file",
            "deflate.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &deflated_xlsx,
        )),
    );
    let r_insp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/ai/forms/inspect")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", mp_ct)
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_insp.status(), StatusCode::OK);
    let j_insp = body_json(r_insp).await;
    assert!(j_insp["data"]["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["cellRef"] == "B2" && c["hasValue"] == true));

    // Fill: B2 succeeds, C2 (merged slave) & B4 (formula) must be skipped
    let mapping = json!([
        { "sheet": "Sheet1", "cellRef": "B2", "fieldKey": "project.name" },
        { "sheet": "Sheet1", "cellRef": "C2", "fieldKey": "project.code" },
        { "sheet": "Sheet1", "cellRef": "B4", "fieldKey": "stats.contractCount" }
    ])
    .to_string();
    let (mp_ct, mp_body) = build_multipart_body(
        &[("mapping", &mapping)],
        Some((
            "file",
            "deflate.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &deflated_xlsx,
        )),
    );
    let r_fill = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/ai/forms/fill")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", mp_ct)
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_fill.status(), StatusCode::OK);
    assert_eq!(r_fill.headers().get("x-ai-filled").unwrap().to_str().unwrap(), "1");
    assert_eq!(r_fill.headers().get("x-ai-skipped").unwrap().to_str().unwrap(), "2");
    let filled_bytes = body_bytes(r_fill).await;
    let (_, filled_cells) = read_xlsx_workbook(&filled_bytes).unwrap();
    assert!(filled_cells.iter().any(|c| c.cell_ref == "B2" && c.text == "回归测试项目"));
    assert!(filled_cells.iter().any(|c| c.cell_ref == "B4" && c.text == "2"));

    // Deflate-compressed .docx with XML special chars round-trip via register/parse & report/export
    let docx_stored = write_docx_from_text(
        "采购合同 & 补充 <2026>",
        &[
            "合同编号：HT-AI-2026-01".into(),
            "供应商名称：A & B 建材有限公司".into(),
            "含税金额：200000".into(),
        ],
    )
    .unwrap();
    let docx_entries: Vec<ZipEntryInput> = read_zip_entries(&docx_stored)
        .unwrap()
        .into_iter()
        .map(|(path, data)| ZipEntryInput { path, data })
        .collect();
    let docx_deflated = write_deflated_zip_bytes(&docx_entries);
    assert_eq!(
        read_docx_text(&docx_deflated).unwrap().contains("A & B 建材有限公司"),
        true
    );

    let (mp_ct, mp_body) = build_multipart_body(
        &[],
        Some((
            "file",
            "contract.docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            &docx_deflated,
        )),
    );
    let r_parse = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/ai/register/parse")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", mp_ct)
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_parse.status(), StatusCode::OK);
    assert_eq!(store.list_contracts(Some(&pid), None, 1, 20).await.unwrap().0.len(), 1);

    let r_exp = json_req(
        &app,
        Method::POST,
        "/api/ai/report/export",
        Some(&token),
        None,
        Some(json!({ "title": "特殊字符 & <测试>", "markdown": "# 标题\n供应商 A & B < 100", "format": "docx" })),
    )
    .await;
    assert_eq!(r_exp.status(), StatusCode::OK);
    let doc_out = read_docx_text(&body_bytes(r_exp).await).unwrap();
    assert!(doc_out.contains("A & B < 100"), "doc_out={}", doc_out);

    ai_task.abort();
    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn batch5_forms_inspect_leaks_claimed_cell_value_bug() {
    let (app, _store, dir, token, pid) = setup_seeded_app_with_mock("").await;
    let xlsx = write_xlsx(
        "Sheet1",
        &["项目名称：", "已有秘密内容"],
        &[vec!["供应商名称：".into(), "保密甲公司".into()]],
    )
    .unwrap();
    let (mp_ct, mp_body) = build_multipart_body(
        &[],
        Some((
            "file",
            "secret.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &xlsx,
        )),
    );
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/ai/forms/inspect")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", mp_ct)
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let j = body_json(r).await;
    let raw = j.to_string();
    assert!(
        !raw.contains("已有秘密内容") && !raw.contains("保密甲公司"),
        "forms/inspect must not leak claimed right-hand cell values in candidates[*].label: {}",
        raw
    );
    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn batch5_patch_sheet_xml_self_closing_sheet_data_bug() {
    let (app, _store, dir, token, pid) = setup_seeded_app_with_mock("").await;
    let empty_sheet_xlsx = write_zip_bytes(&[
        ZipEntryInput {
            path: "[Content_Types].xml".into(),
            data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#.to_vec(),
        },
        ZipEntryInput {
            path: "_rels/.rels".into(),
            data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec(),
        },
        ZipEntryInput {
            path: "xl/workbook.xml".into(),
            data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec(),
        },
        ZipEntryInput {
            path: "xl/_rels/workbook.xml.rels".into(),
            data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_vec(),
        },
        ZipEntryInput {
            path: "xl/worksheets/sheet1.xml".into(),
            data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData /></worksheet>"#.to_vec(),
        },
    ])
    .unwrap();

    let mapping = json!([{ "sheet": "Sheet1", "cellRef": "B2", "fieldKey": "project.name" }]).to_string();
    let (mp_ct, mp_body) = build_multipart_body(
        &[("mapping", &mapping)],
        Some((
            "file",
            "empty.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &empty_sheet_xlsx,
        )),
    );
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/ai/forms/fill")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", mp_ct)
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let out = body_bytes(r).await;
    let (_, cells) = read_xlsx_workbook(&out).unwrap();
    assert!(
        cells.iter().any(|c| c.cell_ref == "B2" && c.text == "回归测试项目"),
        "patch_sheet_xml dropped cell updates on <sheetData />: cells={:?}",
        cells
    );
    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn batch5_register_confirm_transactional_on_duplicate_code_bug() {
    let (app, store, dir, token, pid) = setup_seeded_app_with_mock("").await;

    let res = json_req(
        &app,
        Method::POST,
        "/api/ai/register/confirm",
        Some(&token),
        Some(&pid),
        Some(json!({
            "supplier": { "name": "不应残留的孤儿供应商" },
            "contract": {
                "code": "HT-SEED-001",
                "name": "重复编号合同",
                "amountWithTax": 50000.0
            }
        })),
    )
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let orphan_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM suppliers WHERE name = '不应残留的孤儿供应商' AND deleted = 0",
    )
    .fetch_one(&store.pool)
    .await
    .unwrap();
    assert_eq!(
        orphan_count, 0,
        "register_confirm_tx leaked orphan supplier when contract code duplicated!"
    );

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn batch5_embedding_fallback_on_disabled_and_upstream_error() {
    let _env_guard = ENV_LOCK.lock().await;
    let fail_app = Router::new().route(
        "/v1/embeddings",
        post(|| async {
            Response::builder()
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .body(Body::from("embedding backend exploded"))
                .unwrap()
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, fail_app).await;
    });

    let (app, _store, dir, token, pid) = setup_seeded_app_with_mock(&mock_url).await;

    // 1. Embeddings disabled -> reindex skipped, search falls back to keyword
    std::env::remove_var("AI_EMBEDDING_MODEL");
    let r_reidx_off = json_req(
        &app,
        Method::POST,
        "/api/ai/search/reindex",
        Some(&token),
        Some(&pid),
        Some(json!({ "source": "supplier" })),
    )
    .await;
    assert_eq!(r_reidx_off.status(), StatusCode::OK);
    let j_reidx_off = body_json(r_reidx_off).await;
    assert_eq!(j_reidx_off["data"]["written"], false);

    let r_kw = json_req(
        &app,
        Method::GET,
        "/api/ai/search?source=supplier&q=%E5%BB%BA%E6%9D%90",
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(r_kw.status(), StatusCode::OK);
    let j_kw = body_json(r_kw).await;
    assert_eq!(j_kw["data"]["vectorUsed"], false);
    assert!(!j_kw["data"]["hits"].as_array().unwrap().is_empty());

    // 2. Embeddings enabled but upstream /v1/embeddings returns 500 -> graceful keyword fallback
    std::env::set_var("AI_EMBEDDING_MODEL", "mock-embed");
    std::env::set_var("AI_EMBEDDING_DIM", "8");
    let r_err_search = json_req(
        &app,
        Method::GET,
        "/api/ai/search?source=supplier&q=%E5%BB%BA%E6%9D%90",
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(r_err_search.status(), StatusCode::OK);
    let j_err = body_json(r_err_search).await;
    assert_eq!(j_err["data"]["vectorUsed"], false);
    assert!(!j_err["data"]["hits"].as_array().unwrap().is_empty());
    assert!(j_err["data"]["note"]
        .as_str()
        .unwrap_or("")
        .contains("降级为关键词"));

    std::env::remove_var("AI_EMBEDDING_MODEL");
    std::env::remove_var("AI_EMBEDDING_DIM");
    task.abort();
    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn batch5_analytics_export_and_s3_sync_update_delete_roundtrip() {
    let (app, store, dir, token, pid) = setup_seeded_app_with_mock("").await;

    // Create report + attach workbook
    let rep_r = json_req(
        &app,
        Method::POST,
        "/api/ai/analytics/report",
        Some(&token),
        Some(&pid),
        Some(json!({ "text": "合同情况汇总", "datasets": ["contract.summary", "contract.detail"], "title": "同步分析报告" })),
    )
    .await;
    assert_eq!(rep_r.status(), StatusCode::OK);
    let rep_id = body_json(rep_r).await["data"]["id"].as_str().unwrap().to_string();

    let wb_r = json_req(
        &app,
        Method::POST,
        "/api/ai/analytics/workbook",
        Some(&token),
        Some(&pid),
        Some(json!({ "reportId": rep_id })),
    )
    .await;
    assert_eq!(wb_r.status(), StatusCode::OK);

    // Export docx / pdf / xlsx workbook
    let docx_r = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/analytics/{}/export?format=docx", rep_id),
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(docx_r.status(), StatusCode::OK);
    let doc_txt = read_docx_text(&body_bytes(docx_r).await).unwrap();
    assert!(doc_txt.contains("经营总览"));

    let pdf_r = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/analytics/{}/export?format=pdf", rep_id),
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(pdf_r.status(), StatusCode::OK);
    assert!(body_bytes(pdf_r).await.starts_with(b"%PDF-"));

    let xlsx_r = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/analytics/{}/workbook", rep_id),
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(xlsx_r.status(), StatusCode::OK);
    assert!(!read_xlsx_or_csv(&body_bytes(xlsx_r).await, "out.xlsx").unwrap().is_empty());

    // Non-owner gets 404 on detail, export, workbook, delete
    let (_u2, u2_tok) = create_rbac_user_and_login(&app, &store, "other_rep_user", &["ai:view", "ai:use"]).await;
    assert_eq!(
        json_req(&app, Method::GET, &format!("/api/ai/analytics/{}", rep_id), Some(&u2_tok), None, None).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        json_req(&app, Method::GET, &format!("/api/ai/analytics/{}/export?format=docx", rep_id), Some(&u2_tok), None, None).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        json_req(&app, Method::GET, &format!("/api/ai/analytics/{}/workbook", rep_id), Some(&u2_tok), None, None).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        json_req(&app, Method::DELETE, &format!("/api/ai/analytics/{}", rep_id), Some(&u2_tok), None, None).await.status(),
        StatusCode::NOT_FOUND
    );

    // S3 Sync: push report with attached workbook -> pull on device B -> delete on device A -> sync delete to device B
    let (s3_url, s3_task) = spawn_mock_s3().await;
    let dir_b = std::env::temp_dir().join(format!("cms-b5-sync2-{}", Uuid::new_v4().simple()));
    let store_b = LocalStore::open(Path::new(":memory:"), &dir_b, Some("dev-b2".into()))
        .await
        .unwrap();
    let s3_cfg = S3Config {
        endpoint: s3_url,
        region: "us-east-1".into(),
        bucket: "cms-b5-reg".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        prefix: "cms/v1".into(),
        force_path_style: true,
    };
    store.save_s3_config(&s3_cfg).await.unwrap();
    store_b.save_s3_config(&s3_cfg).await.unwrap();

    let push1 = run_sync(&store).await.unwrap();
    assert!(push1.errors.is_empty(), "{:?}", push1.errors);
    let pull1 = run_sync(&store_b).await.unwrap();
    assert!(pull1.errors.is_empty(), "{:?}", pull1.errors);

    let pulled = store_b.get_analytics_report(&rep_id).await.unwrap().expect("synced report missing on B");
    assert!(pulled.has_workbook);
    assert!(pulled.workbook_key.is_some());

    // Delete on A -> sync tombstone to B
    let del_r = json_req(
        &app,
        Method::DELETE,
        &format!("/api/ai/analytics/{}", rep_id),
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    assert_eq!(del_r.status(), StatusCode::OK);
    assert_eq!(
        json_req(&app, Method::GET, &format!("/api/ai/analytics/{}", rep_id), Some(&token), Some(&pid), None).await.status(),
        StatusCode::NOT_FOUND
    );

    let push2 = run_sync(&store).await.unwrap();
    assert!(push2.errors.is_empty(), "{:?}", push2.errors);
    let pull2 = run_sync(&store_b).await.unwrap();
    assert!(pull2.errors.is_empty(), "{:?}", pull2.errors);
    assert!(store_b.get_analytics_report(&rep_id).await.unwrap().is_none(), "delete tombstone must sync to B");

    s3_task.abort();
    let _ = tokio::fs::remove_dir_all(&dir).await;
    let _ = tokio::fs::remove_dir_all(&dir_b).await;
}

#[tokio::test]
async fn batch5_gate2_fixes_form_scan_perm_utf8_sse_and_analytics_accuracy() {
    use axum::body::Bytes;
    use axum::response::IntoResponse;

    // Mock SSE server that splits a multi-byte UTF-8 Chinese char ("中") across two TCP chunks
    let sse_app = Router::new().route(
        "/v1/chat/completions",
        post(|Json(body): Json<Value>| async move {
            let is_stream = body.get("stream").and_then(|v| v.as_bool()) == Some(true);
            if !is_stream {
                return axum::Json(json!({
                    "choices": [{ "message": { "content": "{\"scope\":{\"mode\":\"current\"},\"period\":{\"preset\":\"all\"},\"datasets\":[\"contract.summary\"]}" } }],
                    "usage": { "prompt_tokens": 5, "completion_tokens": 5 }
                }))
                .into_response();
            }
            let part1 = b"data: {\"choices\":[{\"delta\":{\"content\":\"\xe4\xb8";
            let part2 = b"\xad\xe6\x96\x87\xe6\xb5\x8b\xe8\xaf\x95\"}}]}\n\ndata: [DONE]\n\n";
            let s = futures_util::stream::iter(vec![
                Ok::<Bytes, std::io::Error>(Bytes::from_static(part1)),
                Ok::<Bytes, std::io::Error>(Bytes::from_static(part2)),
            ]);
            Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "text/event-stream; charset=utf-8")
                .body(Body::from_stream(s))
                .unwrap()
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let sse_task = tokio::spawn(async move {
        let _ = axum::serve(listener, sse_app).await;
    });

    let (app, store, dir, token, pid) = setup_seeded_app_with_mock(&mock_url).await;

    // 1. SSE multi-byte UTF-8 split chunk must decode cleanly ("中文测试", no U+FFFD replacement char)
    let r_ask = json_req(
        &app,
        Method::POST,
        "/api/ai/chat/ask",
        Some(&token),
        Some(&pid),
        Some(json!({ "text": "合同情况" })),
    )
    .await;
    assert_eq!(r_ask.status(), StatusCode::OK);
    let j_ask = body_json(r_ask).await;
    let ans = j_ask["data"]["answer"].as_str().unwrap();
    assert!(ans.contains("中文测试"), "split UTF-8 char corrupted: {}", ans);
    assert!(!ans.contains('\u{FFFD}'), "replacement char found: {}", ans);

    // 2. Request-ID propagated in ApiError from execute_analytics_ask & run_analytics_plan
    let r_err = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/ai/chat/ask")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("x-request-id", "req-gate2-rid-check")
                .header("content-type", "application/json")
                .body(Body::from(json!({ "text": "" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_err.status(), StatusCode::BAD_REQUEST);
    let j_err = body_json(r_err).await;
    assert_eq!(j_err["requestId"], "req-gate2-rid-check");

    // 3. forms/inspect: 3-cell header exclusion, tables detection, empty scopeMode="" -> current
    let form_xlsx = write_xlsx(
        "Sheet1",
        &["项目名称：", ""],
        &[
            vec!["序号".into(), "物资名称".into(), "采购数量".into()],
            vec![],
            vec![],
        ],
    )
    .unwrap();
    let (mp_ct, mp_body) = build_multipart_body(
        &[("scopeMode", "")],
        Some((
            "file",
            "tbl.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &form_xlsx,
        )),
    );
    let r_insp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/ai/forms/inspect")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", mp_ct)
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_insp.status(), StatusCode::OK);
    let j_insp = body_json(r_insp).await;
    let cands = j_insp["data"]["candidates"].as_array().unwrap();
    assert!(
        cands.iter().all(|c| !matches!(c["label"].as_str(), Some("序号") | Some("物资名称") | Some("采购数量"))),
        "3-cell table header leaked into candidates: {:?}",
        cands
    );
    let tables = j_insp["data"]["tables"].as_array().unwrap();
    assert!(!tables.is_empty(), "detect_table_regions must detect table region: {:?}", j_insp);
    assert_eq!(tables[0]["headerRow"], 2);
    assert_eq!(tables[0]["startRow"], 3);
    // scopeMode="" treated as current -> project.name available, no cross-only failure
    let avail = j_insp["data"]["availableFields"].as_array().unwrap();
    assert!(avail.iter().any(|f| f["key"] == "project.name"));

    // 4. forms/fill: user with ai:use only (no contract:view) must get 403 even when project has resolved values
    let (u_no_perm, tok_no_perm) = create_rbac_user_and_login(&app, &store, "ai_only_fill", &["ai:use"]).await;
    add_project_member(&store, &pid, &u_no_perm).await;
    let mapping = json!([{ "sheet": "Sheet1", "cellRef": "B1", "fieldKey": "contract.name" }]).to_string();
    let (mp_ct, mp_body) = build_multipart_body(
        &[("mapping", &mapping)],
        Some((
            "file",
            "tbl.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &form_xlsx,
        )),
    );
    let r_fill_403 = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/ai/forms/fill")
                .header("authorization", format!("Bearer {}", tok_no_perm))
                .header("x-project-id", &pid)
                .header("content-type", mp_ct)
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_fill_403.status(), StatusCode::FORBIDDEN);

    // 5. Analytics: per-project dailyReports/procurementTasks + supplement chainAmount & executing count
    let _ = store.ensure_column("daily_reports", "settle_qty", "REAL").await;
    let _ = store.ensure_column("daily_reports", "amount_after_tax", "REAL").await;
    let _ = store.ensure_column("daily_reports", "confirm_status_code", "TEXT").await;
    let _ = sqlx::query(
        "CREATE TABLE IF NOT EXISTS procurement_tasks (id TEXT PRIMARY KEY, project_id TEXT NOT NULL, task_no TEXT NOT NULL, type TEXT NOT NULL, status TEXT NOT NULL, created_at INTEGER NOT NULL, deleted INTEGER NOT NULL DEFAULT 0)",
    )
    .execute(&store.pool)
    .await;
    let today_s = chrono::Local::now().date_naive().format("%Y-%m-%d").to_string();
    let now_ms = chrono::Utc::now().timestamp_millis();
    sqlx::query("INSERT INTO daily_reports (id, project_id, entry_date, settle_qty, amount_after_tax, confirm_status_code, deleted, created_at, updated_at) VALUES ('dr-1', ?, ?, 10.0, 1000.0, 'CONFIRMED', 0, ?, ?)")
        .bind(&pid)
        .bind(&today_s)
        .bind(now_ms)
        .bind(now_ms)
        .execute(&store.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO procurement_tasks (id, project_id, task_no, type, status, created_at, deleted) VALUES ('pt-1', ?, 'PROC-1', 'SINGLE', 'IN_PROGRESS', ?, 0)")
        .bind(&pid)
        .bind(now_ms)
        .execute(&store.pool)
        .await
        .unwrap();
    // Create a second project with 0 daily reports / 0 procurement tasks to verify per-project isolation
    let p2 = store
        .create_project(&json!({ "code": "P-EMPTY2", "name": "空项目二" }))
        .await
        .unwrap();

    // Ensure contracts table has exec_status, parent_contract_id, change_amount columns and insert supplement
    let _ = store.ensure_column("contracts", "exec_status", "TEXT").await;
    let _ = store.ensure_column("contracts", "parent_contract_id", "TEXT").await;
    let _ = store.ensure_column("contracts", "change_amount", "REAL").await;
    let root_cid: String = sqlx::query_scalar("SELECT id FROM contracts WHERE project_id = ? LIMIT 1")
        .bind(&pid)
        .fetch_one(&store.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE contracts SET exec_status = 'EXECUTING' WHERE id = ?")
        .bind(&root_cid)
        .execute(&store.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO contracts (id, project_id, contract_code, name, contract_amount, status, sign_date, exec_status, parent_contract_id, change_amount, version, synced, deleted, created_at, updated_at)
         VALUES ('sup-con-1', ?, 'HT-SEED-001-S1', '补充协议一', 999999.0, 'SIGNED', ?, 'DONE_SETTLED', ?, 30000.0, 0, 0, 0, ?, ?)",
    )
    .bind(&pid)
    .bind(&today_s)
    .bind(&root_cid)
    .bind(now_ms)
    .bind(now_ms)
    .execute(&store.pool)
    .await
    .unwrap();

    let r_rep = json_req(
        &app,
        Method::POST,
        "/api/ai/analytics/report",
        Some(&token),
        Some(&pid),
        Some(json!({
            "text": "跨项目合同汇总",
            "scope": { "mode": "selected", "projectIds": [pid, p2.id] },
            "period": { "preset": "all" },
            "datasets": ["contract.summary", "contract.detail", "daily.report", "procurement.task"],
            "narrative": false
        })),
    )
    .await;
    assert_eq!(r_rep.status(), StatusCode::OK);
    let j_rep = body_json(r_rep).await;
    let by_proj = j_rep["data"]["facts"]["byProject"].as_array().unwrap();
    let bp1 = by_proj.iter().find(|x| x["projectId"] == pid).unwrap();
    let bp2 = by_proj.iter().find(|x| x["projectId"] == p2.id).unwrap();
    assert_eq!(bp1["dailyReports"], 1);
    assert_eq!(bp1["procurementTasks"], 1);
    assert_eq!(bp2["dailyReports"], 0);
    assert_eq!(bp2["procurementTasks"], 0);

    let ds_list = j_rep["data"]["facts"]["datasets"].as_array().unwrap();
    let c_sum = ds_list.iter().find(|d| d["key"] == "contract.summary").unwrap();
    let c_sum_p1 = c_sum["rows"].as_array().unwrap().iter().find(|r| r["项目"].as_str().unwrap().contains("P-REG")).unwrap();
    assert_eq!(c_sum_p1["执行中合同"], 1, "only root EXECUTING contract should count, not supplement DONE_SETTLED");
    assert_eq!(c_sum_p1["链金额合计"], 150000.0, "120000 root + 30000 supplement changeAmount");

    let c_det = ds_list.iter().find(|d| d["key"] == "contract.detail").unwrap();
    let root_row = c_det["rows"].as_array().unwrap().iter().find(|r| r["合同编号"] == "HT-SEED-001").unwrap();
    assert_eq!(root_row["链当前金额"], 150000.0);
    assert_eq!(root_row["执行状态"], "EXECUTING");

    let d_rep = ds_list.iter().find(|d| d["key"] == "daily.report").unwrap();
    assert_eq!(d_rep["rows"].as_array().unwrap().len(), 1);
    let p_tsk = ds_list.iter().find(|d| d["key"] == "procurement.task").unwrap();
    assert_eq!(p_tsk["rows"].as_array().unwrap().len(), 1);

    sse_task.abort();
    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn batch5_gate2_cross_project_isolation_and_register_confirm_rbac() {
    let (app, store, dir, _admin_tok, pid_a) = setup_seeded_app_with_mock("").await;

    let proj_b = store
        .create_project(&json!({ "code": "P-B-ISO", "name": "隔离项目B" }))
        .await
        .unwrap();
    let pid_b = proj_b.id.clone();

    // Seed a non-super-admin user belonging ONLY to project A
    let (uid_a, tok_a) = create_rbac_user_and_login(
        &app,
        &store,
        "member_a_only",
        &["ai:view", "ai:use", "contract:view", "contract:edit", "project:view"],
    )
    .await;
    sqlx::query("INSERT INTO project_members (id, project_id, user_id, role_code, created_at) VALUES (?, ?, ?, 'MEMBER', 1)")
        .bind(Uuid::new_v4().to_string())
        .bind(&pid_a)
        .bind(&uid_a)
        .execute(&store.pool)
        .await
        .unwrap();

    // 1. Accessing Project B via x-project-id or ?projectId= must return 403 (code 1411)
    let r_hdr = json_req(&app, Method::GET, "/api/ai/profile/supplier", Some(&tok_a), Some(&pid_b), None).await;
    assert_eq!(r_hdr.status(), StatusCode::FORBIDDEN);
    assert_eq!(body_json(r_hdr).await["code"], 1411);

    let r_qry = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/alerts/supplier?projectId={}", pid_b),
        Some(&tok_a),
        None,
        None,
    )
    .await;
    assert_eq!(r_qry.status(), StatusCode::FORBIDDEN);
    assert_eq!(body_json(r_qry).await["code"], 1411);

    // 2. Analytics plan/report selecting Project B (unauthorized) must be rejected (400)
    let r_sel_b = json_req(
        &app,
        Method::POST,
        "/api/ai/analytics/report",
        Some(&tok_a),
        Some(&pid_a),
        Some(json!({
            "text": "跨项目越权测试",
            "scope": { "mode": "selected", "projectIds": [pid_b] },
            "datasets": ["contract.summary"],
            "narrative": false
        })),
    )
    .await;
    assert_eq!(r_sel_b.status(), StatusCode::BAD_REQUEST);

    // 3. Cross-project SCM without dashboard:view must be 403; single-project (A) succeeds
    let r_scm_all = json_req(&app, Method::GET, "/api/ai/analysis/supply-chain", Some(&tok_a), None, None).await;
    assert_eq!(r_scm_all.status(), StatusCode::FORBIDDEN);
    let r_scm_a = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/analysis/supply-chain?projectIds={}", pid_a),
        Some(&tok_a),
        None,
        None,
    )
    .await;
    assert_eq!(r_scm_a.status(), StatusCode::OK);

    // 4. register/confirm without supplier:edit must reject creating new supplier (403),
    //    but allow skipSupplier: true (200)
    let r_reg_deny = json_req(
        &app,
        Method::POST,
        "/api/ai/register/confirm",
        Some(&tok_a),
        Some(&pid_a),
        Some(json!({
            "supplier": { "name": "无权新建供应商" },
            "contract": { "code": "HT-NO-SUP-1", "name": "合同1", "amountWithTax": 1000.0 }
        })),
    )
    .await;
    assert_eq!(r_reg_deny.status(), StatusCode::FORBIDDEN);

    let r_reg_skip = json_req(
        &app,
        Method::POST,
        "/api/ai/register/confirm",
        Some(&tok_a),
        Some(&pid_a),
        Some(json!({
            "skipSupplier": true,
            "contract": { "code": "HT-SKIP-SUP-1", "name": "免供应商合同", "amountWithTax": 5000.0 }
        })),
    )
    .await;
    assert_eq!(r_reg_skip.status(), StatusCode::OK);

    // 5. search in Project B (as admin) must NOT see Project A's supplier embeddings
    let (mock_url, _st, ai_task) = spawn_mock_openai().await;
    let (_app2, store2, dir2, tok2, pid2_a) = setup_seeded_app_with_mock(&mock_url).await;
    let proj2_b = store2
        .create_project(&json!({ "code": "P2-B", "name": "项目二" }))
        .await
        .unwrap();
    let _ = json_req(
        &_app2,
        Method::GET,
        "/api/ai/search?source=supplier&q=%E5%BB%BA%E6%9D%90",
        Some(&tok2),
        Some(&proj2_b.id),
        None,
    )
    .await;
    // Empty project B has 0 contracts -> 0 supplier profile facts -> 0 hits even though project A has "中建回归建材有限公司"
    let r_b_search = json_req(
        &_app2,
        Method::GET,
        "/api/ai/search?source=supplier&q=%E5%BB%BA%E6%9D%90",
        Some(&tok2),
        Some(&proj2_b.id),
        None,
    )
    .await;
    assert_eq!(r_b_search.status(), StatusCode::OK);
    assert!(
        body_json(r_b_search).await["data"]["hits"].as_array().unwrap().is_empty(),
        "project B search leaked project A suppliers (pid2_a={})",
        pid2_a
    );

    ai_task.abort();
    let _ = tokio::fs::remove_dir_all(&dir).await;
    let _ = tokio::fs::remove_dir_all(&dir2).await;
}

#[tokio::test]
async fn batch5_gate2_chat_run_buffer_eviction_and_concurrent_runs() {
    let (mock_url, _st, ai_task) = spawn_mock_openai().await;
    let (app, store, dir, token, pid) = setup_seeded_app_with_mock(&mock_url).await;

    // 1. Concurrent chat/runs (8 concurrent requests) -> all complete cleanly with ordered SSE frames
    let mut handles = Vec::new();
    for i in 0..8 {
        let app_c = app.clone();
        let tok_c = token.clone();
        let pid_c = pid.clone();
        handles.push(tokio::spawn(async move {
            let r = json_req(
                &app_c,
                Method::POST,
                "/api/ai/chat/runs",
                Some(&tok_c),
                Some(&pid_c),
                Some(json!({ "question": format!("高并发问数#{}", i) })),
            )
            .await;
            assert_eq!(r.status(), StatusCode::OK);
            body_json(r).await["data"]["runId"]
                .as_str()
                .unwrap()
                .to_string()
        }));
    }
    let mut run_ids = Vec::new();
    for h in handles {
        run_ids.push(h.await.unwrap());
    }

    for run_id in &run_ids {
        let mut status = String::new();
        for _ in 0..120 {
            let sr = json_req(
                &app,
                Method::GET,
                &format!("/api/ai/chat/runs/{}", run_id),
                Some(&token),
                Some(&pid),
                None,
            )
            .await;
            status = body_json(sr).await["data"]["status"]
                .as_str()
                .unwrap_or("")
                .to_string();
            if matches!(status.as_str(), "done" | "failed" | "stopped") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(status, "done", "run {} did not complete", run_id);

        let stream_r = json_req(
            &app,
            Method::GET,
            &format!("/api/ai/chat/runs/{}/stream?from=0", run_id),
            Some(&token),
            Some(&pid),
            None,
        )
        .await;
        let frames = parse_sse_frames(&String::from_utf8(body_bytes(stream_r).await).unwrap());
        let phase_idx = frames.iter().position(|(e, _)| e == "phase").unwrap();
        let final_idx = frames.iter().position(|(e, _)| e == "final").unwrap();
        let done_idx = frames.iter().position(|(e, _)| e == "done").unwrap();
        assert!(phase_idx < final_idx && final_idx < done_idx, "bad SSE order: {:?}", frames);
    }

    // 2. Eviction stress: push > 260 finished buffers; oldest run's in-memory buffer is evicted
    //    yet SQLite snapshot replay (from=0) still works!
    let target_run = &run_ids[0];
    for i in 0..270 {
        let dummy_id = format!("evict-probe-{}", i);
        cms_server::local::store::push_run_event(&dummy_id, "phase", json!({"phase":"planning"})).await;
        cms_server::local::store::mark_run_finished(&dummy_id).await;
    }
    assert_eq!(
        cms_server::local::store::get_run_buffered_count(target_run).await,
        0,
        "oldest finished run buffer should have been evicted past CHAT_RUN_BUFFER_MAX=256"
    );
    let replay_r = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/chat/runs/{}/stream?from=0", target_run),
        Some(&token),
        Some(&pid),
        None,
    )
    .await;
    let replay_frames = parse_sse_frames(&String::from_utf8(body_bytes(replay_r).await).unwrap());
    assert_eq!(replay_frames.len(), 2);
    assert_eq!(replay_frames[0].0, "final");
    assert_eq!(replay_frames[0].1["replayedFromSnapshot"], true);
    assert_eq!(replay_frames[1].0, "done");
    assert_eq!(replay_frames[1].1["replayedFromSnapshot"], true);

    let _ = store;
    ai_task.abort();
    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn batch5_gate2_ooxml_self_closing_sheetdata_no_space_and_concurrent_analytics() {
    let (app, _store, dir, token, pid) = setup_seeded_app_with_mock("").await;

    // 1. <sheetData/> (no space before />) and <sheetData xr:uid="1"/>
    for tag in ["<sheetData/>", r#"<sheetData xr:uid="1"/>"#] {
        let sheet_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{}</worksheet>"#,
            tag
        );
        let xlsx = write_zip_bytes(&[
            ZipEntryInput {
                path: "[Content_Types].xml".into(),
                data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#.to_vec(),
            },
            ZipEntryInput {
                path: "_rels/.rels".into(),
                data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec(),
            },
            ZipEntryInput {
                path: "xl/workbook.xml".into(),
                data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec(),
            },
            ZipEntryInput {
                path: "xl/_rels/workbook.xml.rels".into(),
                data: br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_vec(),
            },
            ZipEntryInput {
                path: "xl/worksheets/sheet1.xml".into(),
                data: sheet_xml.into_bytes(),
            },
        ])
        .unwrap();
        let mapping = json!([{ "sheet": "Sheet1", "cellRef": "A1", "fieldKey": "project.code" }]).to_string();
        let (mp_ct, mp_body) = build_multipart_body(
            &[("mapping", &mapping)],
            Some((
                "file",
                "sc.xlsx",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                &xlsx,
            )),
        );
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/ai/forms/fill")
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", mp_ct)
                    .body(Body::from(mp_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let (_, cells) = read_xlsx_workbook(&body_bytes(r).await).unwrap();
        assert!(
            cells.iter().any(|c| c.cell_ref == "A1" && c.text == "P-REG"),
            "failed on {}: {:?}",
            tag,
            cells
        );
    }

    // 2. Concurrent analytics report creation + workbook attach
    let mut rep_handles = Vec::new();
    for i in 0..6 {
        let app_c = app.clone();
        let tok_c = token.clone();
        let pid_c = pid.clone();
        rep_handles.push(tokio::spawn(async move {
            let r = json_req(
                &app_c,
                Method::POST,
                "/api/ai/analytics/report",
                Some(&tok_c),
                Some(&pid_c),
                Some(json!({
                    "text": format!("并发报告 {}", i),
                    "datasets": ["contract.summary"],
                    "narrative": false
                })),
            )
            .await;
            assert_eq!(r.status(), StatusCode::OK);
            let id = body_json(r).await["data"]["id"].as_str().unwrap().to_string();
            let wb = json_req(
                &app_c,
                Method::POST,
                "/api/ai/analytics/workbook",
                Some(&tok_c),
                Some(&pid_c),
                Some(json!({ "reportId": id })),
            )
            .await;
            assert_eq!(wb.status(), StatusCode::OK);
            id
        }));
    }
    for h in rep_handles {
        let id = h.await.unwrap();
        let g = json_req(&app, Method::GET, &format!("/api/ai/analytics/{}", id), Some(&token), Some(&pid), None).await;
        assert_eq!(g.status(), StatusCode::OK);
        assert_eq!(body_json(g).await["data"]["hasWorkbook"], true);
    }

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn batch5_gate2_scm_supplement_contract_chain_bug() {
    // Probe 1: SCM panorama with supplement contract (must use changeAmount=30000, not supplement.amount=999999)
    let (app, store, dir, token, pid) = setup_seeded_app_with_mock("").await;
    let _ = store.ensure_column("contracts", "parent_contract_id", "TEXT").await;
    let _ = store.ensure_column("contracts", "change_amount", "REAL").await;
    let root_cid: String = sqlx::query_scalar("SELECT id FROM contracts WHERE project_id = ? LIMIT 1")
        .bind(&pid)
        .fetch_one(&store.pool)
        .await
        .unwrap();
    let sup_id: String = sqlx::query_scalar("SELECT supplier_id FROM contracts WHERE id = ?")
        .bind(&root_cid)
        .fetch_one(&store.pool)
        .await
        .unwrap();
    let now_ms = chrono::Utc::now().timestamp_millis();
    let today_s = chrono::Local::now().date_naive().format("%Y-%m-%d").to_string();
    sqlx::query(
        "INSERT INTO contracts (id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, parent_contract_id, change_amount, version, synced, deleted, created_at, updated_at)
         VALUES ('scm-supp-1', ?, 'HT-SEED-001-S1', '补充协议一', ?, 999999.0, 'SIGNED', ?, ?, 30000.0, 0, 0, 0, ?, ?)",
    )
    .bind(&pid)
    .bind(&sup_id)
    .bind(&today_s)
    .bind(&root_cid)
    .bind(now_ms)
    .bind(now_ms)
    .execute(&store.pool)
    .await
    .unwrap();

    let r_scm = json_req(
        &app,
        Method::GET,
        &format!("/api/ai/analysis/supply-chain?projectIds={}&narrative=0", pid),
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(r_scm.status(), StatusCode::OK);
    let j_scm = body_json(r_scm).await;
    assert_eq!(j_scm["data"]["facts"]["totals"]["signedYuan"], 150000.0);
    let sup_row = &j_scm["data"]["facts"]["suppliers"][0];
    assert_eq!(
        sup_row["signedYuan"], 150000.0,
        "SCM supplier signedYuan must use supplement changeAmount (30000), not supplement.amount (999999): {}",
        j_scm
    );
    assert_eq!(sup_row["sharePct"], 100.0, "sharePct must not exceed 100%: {}", j_scm);

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn batch5_gate2_concurrent_register_confirm_duplicate_code_bug() {
    // Probe 2: Concurrent register/confirm with identical contract.code on file-backed SQLite (max_connections=5)
    let file_dir = std::env::temp_dir().join(format!("cms-b5-race-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&file_dir).unwrap();
    let db_file = file_dir.join("race.db");
    let file_store = LocalStore::open(&db_file, &file_dir.join("files"), Some("dev-race".into()))
        .await
        .unwrap();
    let p_race = file_store
        .create_project(&json!({ "code": "P-RACE", "name": "并发登记项目" }))
        .await
        .unwrap();
    let file_app = cms_server::build_local_router(file_store.clone());
    let login_r = json_req(
        &file_app,
        Method::POST,
        "/api/auth/login",
        None,
        None,
        Some(json!({ "username": "admin", "password": "admin123" })),
    )
    .await;
    let tok_race = body_json(login_r).await["data"]["token"].as_str().unwrap().to_string();

    let mut race_handles = Vec::new();
    for _ in 0..4 {
        let a = file_app.clone();
        let t = tok_race.clone();
        let p = p_race.id.clone();
        race_handles.push(tokio::spawn(async move {
            json_req(
                &a,
                Method::POST,
                "/api/ai/register/confirm",
                Some(&t),
                Some(&p),
                Some(json!({
                    "skipSupplier": true,
                    "contract": {
                        "code": "HT-RACE-DUP-001",
                        "name": "并发重复合同",
                        "amountWithTax": 88000.0
                    }
                })),
            )
            .await
        }));
    }
    let mut ok_count = 0usize;
    let mut err_500_count = 0usize;
    for h in race_handles {
        let res = h.await.unwrap();
        if res.status() == StatusCode::OK {
            ok_count += 1;
        } else if res.status() == StatusCode::INTERNAL_SERVER_ERROR {
            err_500_count += 1;
        }
    }
    let db_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM contracts WHERE contract_code = 'HT-RACE-DUP-001' AND deleted = 0",
    )
    .fetch_one(&file_store.pool)
    .await
    .unwrap();
    assert_eq!(err_500_count, 0, "concurrent register/confirm hit 500 SQLITE_BUSY");
    assert_eq!(ok_count, 1, "expected exactly 1 success for duplicate code, got ok_count={}", ok_count);
    assert_eq!(db_count, 1, "expected exactly 1 contract row in DB, got {}", db_count);

    drop(file_store);
    let _ = tokio::fs::remove_dir_all(&file_dir).await;
}
