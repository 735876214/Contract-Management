//! Phase 3 Batch 4 (Docs & Ops) HTTP & Sync Contract Tests.
//!
//! 覆盖 auth/project/supplier/file/procurement/template/doc-template/
//! dashboard/notification/archive/asset/labor/cost/offline/ops/S3 sync 全链路契约。

use axum::{
    body::Body,
    extract::{Path as AxumPath, Query as AxumQuery, State as AxumState},
    http::{header, HeaderMap, Method, Request, StatusCode},
    routing::{get, put},
    Router,
};
use cms_domain::entities::SyncEntityKind;
use cms_server::local::{
    ooxml::{read_xlsx_or_csv, read_zip_entries, write_xlsx},
    s3::S3Config,
    store::LocalStore,
    sync::{adapter::SyncRegistry, run_sync},
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::{net::TcpListener, sync::RwLock};
use tower::ServiceExt;
use uuid::Uuid;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct TestApp {
    store: LocalStore,
    router: Router,
    dir: PathBuf,
}

impl Drop for TestApp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl TestApp {
    async fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("cms-b4-contract-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = LocalStore::open_in_memory(&dir).await.unwrap();
        let router = cms_server::build_local_router(store.clone());
        Self { store, router, dir }
    }

    async fn call_raw(
        &self,
        method: Method,
        uri: &str,
        token: Option<&str>,
        project_id: Option<&str>,
        extra_headers: &[(&str, &str)],
        body: Body,
    ) -> (StatusCode, HeaderMap, Vec<u8>) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {}", t));
        }
        if let Some(pid) = project_id {
            builder = builder.header("x-project-id", pid);
        }
        for (k, v) in extra_headers {
            builder = builder.header(*k, *v);
        }
        let req = builder.body(body).unwrap();
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
        (status, headers, bytes)
    }

    async fn json_req(
        &self,
        method: Method,
        uri: &str,
        token: Option<&str>,
        project_id: Option<&str>,
        payload: Option<Value>,
    ) -> (StatusCode, Value) {
        let (headers, body) = match payload {
            Some(v) => (
                vec![("content-type", "application/json")],
                Body::from(serde_json::to_vec(&v).unwrap()),
            ),
            None => (vec![], Body::empty()),
        };
        let (status, _, bytes) = self
            .call_raw(method, uri, token, project_id, &headers, body)
            .await;
        let val: Value = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            panic!(
                "invalid json on {} {} (status {}): {} | raw={}",
                status,
                uri,
                status,
                e,
                String::from_utf8_lossy(&bytes)
            )
        });
        (status, val)
    }

    async fn multipart_req(
        &self,
        uri: &str,
        token: Option<&str>,
        project_id: Option<&str>,
        field_name: &str,
        file_name: &str,
        content_type: &str,
        file_bytes: &[u8],
    ) -> (StatusCode, Value) {
        let boundary = format!("----CMSBoundary{}", Uuid::new_v4().simple());
        let mut body = Vec::new();
        body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\n",
                field_name, file_name
            )
            .as_bytes(),
        );
        body.extend_from_slice(format!("Content-Type: {}\r\n\r\n", content_type).as_bytes());
        body.extend_from_slice(file_bytes);
        body.extend_from_slice(format!("\r\n--{}--\r\n", boundary).as_bytes());

        let ct = format!("multipart/form-data; boundary={}", boundary);
        let (status, _, bytes) = self
            .call_raw(
                Method::POST,
                uri,
                token,
                project_id,
                &[("content-type", ct.as_str())],
                Body::from(body),
            )
            .await;
        let val: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            json!({ "raw": String::from_utf8_lossy(&bytes).to_string() })
        });
        (status, val)
    }

    async fn login(&self, username: &str, password: &str) -> String {
        let (status, val) = self
            .json_req(
                Method::POST,
                "/api/auth/login",
                None,
                None,
                Some(json!({ "username": username, "password": password })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "login failed: {:?}", val);
        let data = assert_ok_envelope(&val);
        data["token"]
            .as_str()
            .or_else(|| data["accessToken"].as_str())
            .unwrap_or_else(|| panic!("missing token in login data: {:?}", data))
            .to_string()
    }

    async fn seed_user_with_project(
        &self,
        username: &str,
        password: &str,
        project_id: &str,
        role_id: &str,
        perms: &[&str],
    ) {
        let uid = format!("u-{}", username);
        let hash = bcrypt::hash(password, 4).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        sqlx::query(
            "INSERT OR IGNORE INTO users (id, username, password_hash, real_name, status, is_super_admin, created_at, updated_at)
             VALUES (?, ?, ?, ?, 1, 0, ?, ?)",
        )
        .bind(&uid)
        .bind(username)
        .bind(hash)
        .bind(username)
        .bind(now)
        .bind(now)
        .execute(&self.store.pool)
        .await
        .unwrap();

        sqlx::query("INSERT OR IGNORE INTO roles (id, code, name, status, version, synced, deleted, created_at, updated_at) VALUES (?, ?, ?, 1, 0, 0, 0, ?, ?)")
            .bind(role_id)
            .bind(role_id)
            .bind(role_id)
            .bind(now)
            .bind(now)
            .execute(&self.store.pool)
            .await
            .unwrap();

        sqlx::query("INSERT OR IGNORE INTO user_roles (id, user_id, role_id) VALUES (?, ?, ?)")
            .bind(format!("ur-{}-{}", uid, role_id))
            .bind(&uid)
            .bind(role_id)
            .execute(&self.store.pool)
            .await
            .unwrap();

        for code in perms {
            let pid_row: Option<(String,)> =
                sqlx::query_as("SELECT id FROM permissions WHERE code = ?")
                    .bind(*code)
                    .fetch_optional(&self.store.pool)
                    .await
                    .unwrap();
            let perm_id = if let Some((id,)) = pid_row {
                id
            } else {
                let id = format!("perm-{}", Uuid::new_v4().simple());
                sqlx::query("INSERT INTO permissions (id, code, name, module, created_at) VALUES (?, ?, ?, ?, ?)")
                    .bind(&id)
                    .bind(*code)
                    .bind(*code)
                    .bind("test")
                    .bind(now)
                    .execute(&self.store.pool)
                    .await
                    .unwrap();
                id
            };
            sqlx::query(
                "INSERT OR IGNORE INTO role_permissions (id, role_id, permission_id) VALUES (?, ?, ?)",
            )
            .bind(format!("rp-{}-{}", role_id, perm_id))
            .bind(role_id)
            .bind(perm_id)
            .execute(&self.store.pool)
            .await
            .unwrap();
        }

        sqlx::query(
            "INSERT OR IGNORE INTO project_members (id, project_id, user_id, role_code, created_at) VALUES (?, ?, ?, 'MEMBER', ?)",
        )
        .bind(format!("pm-{}-{}", project_id, uid))
        .bind(project_id)
        .bind(&uid)
        .bind(now)
        .execute(&self.store.pool)
        .await
        .unwrap();
    }
}

fn assert_ok_envelope<'a>(val: &'a Value) -> &'a Value {
    assert_eq!(val["code"].as_i64(), Some(0), "expected code=0, got: {:?}", val);
    assert!(val.get("message").is_some(), "missing message: {:?}", val);
    assert!(val.get("timestamp").is_some(), "missing timestamp: {:?}", val);
    assert!(
        val.get("requestId").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false),
        "missing requestId: {:?}",
        val
    );
    &val["data"]
}

fn assert_is_xlsx(bytes: &[u8]) {
    assert!(bytes.len() > 100 && &bytes[0..2] == b"PK", "not an xlsx/zip payload");
    let entries = read_zip_entries(bytes).expect("valid zip");
    assert!(
        entries.iter().any(|(n, _)| n == "[Content_Types].xml"),
        "missing [Content_Types].xml"
    );
}

#[tokio::test]
async fn test_1_auth_throttle_profile_project_rbac_and_idor() {
    let app = TestApp::new().await;
    let admin_token = app.login("admin", "admin123").await;

    // 验证 login_logs 已写入真实记录
    let log_cnt: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM login_logs WHERE username = 'admin'")
        .fetch_one(&app.store.pool)
        .await
        .unwrap();
    assert!(log_cnt.0 >= 1, "login_logs should record admin login");

    // 写入敏感参数 ai.apiKey 到 sys_params，验证 profile 过滤敏感 key 且不泄露 password
    let now = chrono::Utc::now().timestamp_millis();
    sqlx::query(
        "INSERT OR REPLACE INTO sys_params (id, key, value, version, synced, deleted, created_at, updated_at) VALUES ('sp-ai-key', 'ai.apiKey', 'sk-secret-123456', 0, 0, 0, ?, ?)",
    )
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    let (st, prof) = app
        .json_req(Method::GET, "/api/auth/profile", Some(&admin_token), None, None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let prof_data = assert_ok_envelope(&prof);
    assert!(prof_data.get("password").is_none());
    assert!(prof_data.get("passwordHash").is_none());
    let serialized = serde_json::to_string(prof_data).unwrap();
    assert!(
        !serialized.contains("sk-secret-123456"),
        "profile leaked raw ai.apiKey: {}",
        serialized
    );
    assert!(prof_data["projects"].is_array());

    // 校验 profile 返回 roles / permissions / projects，并已过滤敏感参数
    assert!(prof_data["permissions"].as_array().map(|a| !a.is_empty()).unwrap_or(false));
    assert!(prof_data["roles"].is_array());
    assert!(prof_data.get("params").is_some());

    // 登录节流测试（独立用户名与 IP，避免污染其它测试）
    for _ in 0..5 {
        let (st, _, _) = app
            .call_raw(
                Method::POST,
                "/api/auth/login",
                None,
                None,
                &[
                    ("content-type", "application/json"),
                    ("x-forwarded-for", "10.99.88.77"),
                ],
                Body::from(
                    serde_json::to_vec(&json!({ "username": "throttle_only_user", "password": "bad" }))
                        .unwrap(),
                ),
            )
            .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }
    let (st_429, _, _) = app
        .call_raw(
            Method::POST,
            "/api/auth/login",
            None,
            None,
            &[
                ("content-type", "application/json"),
                ("x-forwarded-for", "10.99.88.77"),
            ],
            Body::from(
                serde_json::to_vec(&json!({ "username": "throttle_only_user", "password": "bad" }))
                    .unwrap(),
            ),
        )
        .await;
    assert_eq!(st_429, StatusCode::TOO_MANY_REQUESTS);

    // Project CRUD + Members + Import Template / Validate / Import
    let (st, p_a) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&admin_token),
            None,
            Some(json!({ "code": "PA-01", "name": "项目A", "contractAmount": 1200000 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create PA failed: {:?}", p_a);
    let pid_a = assert_ok_envelope(&p_a)["id"].as_str().unwrap().to_string();

    let (st, p_b) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&admin_token),
            None,
            Some(json!({ "code": "PB-01", "name": "项目B" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let pid_b = assert_ok_envelope(&p_b)["id"].as_str().unwrap().to_string();

    let (st, patch_a) = app
        .json_req(
            Method::PUT,
            &format!("/api/projects/{}", pid_a),
            Some(&admin_token),
            None,
            Some(json!({ "name": "项目A-已更新" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&patch_a)["name"], "项目A-已更新");

    let (st, list_p) = app
        .json_req(Method::GET, "/api/projects", Some(&admin_token), None, None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(assert_ok_envelope(&list_p)["list"].as_array().unwrap().len() >= 2);

    // 创建非超管用户，仅加入 Project A，不加入 Project B
    app.seed_user_with_project(
        "alice",
        "pass1234",
        &pid_a,
        "role-alice",
        &["project:view", "contract:view", "contract:create"],
    )
    .await;
    let alice_token = app.login("alice", "pass1234").await;

    // Alice 访问 Project A 正常
    let (st, _) = app
        .json_req(
            Method::GET,
            &format!("/api/projects/{}", pid_a),
            Some(&alice_token),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    // IDOR: Alice 访问 Project B 返回 403
    let (st, idor_res) = app
        .json_req(
            Method::GET,
            &format!("/api/projects/{}", pid_b),
            Some(&alice_token),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "expected 403 on project B: {:?}", idor_res);

    // IDOR: Alice 用 x-project-id = pid_b 访问业务接口也应被拦截 403
    let (st, _) = app
        .json_req(Method::GET, "/api/contracts", Some(&alice_token), Some(&pid_b), None)
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Admin 添加并移除成员、下载项目导入模板、删除项目 B
    let (st, members) = app
        .json_req(
            Method::GET,
            &format!("/api/projects/{}/members", pid_a),
            Some(&admin_token),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!assert_ok_envelope(&members).as_array().unwrap().is_empty());

    let (st, _, tpl_bytes) = app
        .call_raw(
            Method::GET,
            "/api/projects/template",
            Some(&admin_token),
            None,
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_is_xlsx(&tpl_bytes);

    let (st, _) = app
        .json_req(
            Method::DELETE,
            &format!("/api/projects/{}/members/u-alice", pid_a),
            Some(&admin_token),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = app
        .json_req(
            Method::DELETE,
            &format!("/api/projects/{}", pid_b),
            Some(&admin_token),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
}

#[tokio::test]
async fn test_2_supplier_crud_options_toggle_and_export() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";

    let (st, created) = app
        .json_req(
            Method::POST,
            "/api/suppliers",
            Some(&token),
            Some(pid),
            Some(json!({
                "name": "华建建材有限公司",
                "creditCode": "91110000MA01234567",
                "contactName": "张工",
                "contactPhone": "13800001111"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create supplier failed: {:?}", created);
    let sid = assert_ok_envelope(&created)["id"].as_str().unwrap().to_string();

    let (st, got) = app
        .json_req(
            Method::GET,
            &format!("/api/suppliers/{}", sid),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&got)["name"], "华建建材有限公司");

    let (st, opts) = app
        .json_req(
            Method::GET,
            "/api/suppliers/options",
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let opts_arr = assert_ok_envelope(&opts).as_array().unwrap();
    assert!(opts_arr.iter().any(|x| x["id"] == sid));

    // Toggle 停用 -> options 不再返回 -> Toggle 恢复
    let (st, tog) = app
        .json_req(
            Method::POST,
            &format!("/api/suppliers/{}/toggle", sid),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "toggle failed: {:?}", tog);
    let (st, opts2) = app
        .json_req(
            Method::GET,
            "/api/suppliers/options",
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!assert_ok_envelope(&opts2).as_array().unwrap().iter().any(|x| x["id"] == sid));

    let (st, _) = app
        .json_req(
            Method::POST,
            &format!("/api/suppliers/{}/toggle", sid),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    // 导出 Excel 与读取导入模板
    let (st, _, xlsx) = app
        .call_raw(
            Method::GET,
            "/api/suppliers/export",
            Some(&token),
            Some(pid),
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_is_xlsx(&xlsx);
    let parsed = read_xlsx_or_csv(&xlsx, "suppliers.xlsx").unwrap();
    assert!(parsed.len() >= 2 && parsed.iter().any(|r| r.iter().any(|c| c.contains("华建建材"))));

    let (st, _, tpl) = app
        .call_raw(
            Method::GET,
            "/api/suppliers/template",
            Some(&token),
            Some(pid),
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_is_xlsx(&tpl);

    let (st, _) = app
        .json_req(
            Method::DELETE,
            &format!("/api/suppliers/{}", sid),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
}

#[tokio::test]
async fn test_3_file_upload_security_range_and_headers() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";

    // 1) 拦截高危扩展名 .exe -> 400
    let (st, bad_ext) = app
        .multipart_req(
            "/api/files/upload",
            Some(&token),
            Some(pid),
            "files",
            "evil.exe",
            "application/octet-stream",
            b"MZ...",
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "should reject .exe: {:?}", bad_ext);

    // 2) 超限 >50MB 拒绝
    let too_big = vec![b'A'; 51 * 1024 * 1024];
    let (st_big, _) = app
        .multipart_req(
            "/api/files/upload",
            Some(&token),
            Some(pid),
            "files",
            "huge.txt",
            "text/plain",
            &too_big,
        )
        .await;
    assert!(
        st_big == StatusCode::BAD_REQUEST || st_big == StatusCode::PAYLOAD_TOO_LARGE,
        "expected 400/413 for >50MB, got {}",
        st_big
    );

    // 3) 合法文件上传，检查 key 前缀为 p/<pid>/
    let payload = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let (st, up) = app
        .multipart_req(
            "/api/files/upload",
            Some(&token),
            Some(pid),
            "files",
            "sample.txt",
            "text/plain",
            payload,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "upload failed: {:?}", up);
    let data = assert_ok_envelope(&up);
    let files = data.as_array().unwrap();
    let file_key = files[0]["key"].as_str().unwrap().to_string();
    assert!(
        file_key.starts_with(&format!("p/{}/", pid)),
        "file key missing project prefix: {}",
        file_key
    );

    // 4) 全量下载 + 安全响应头
    let (st, hdrs, dl) = app
        .call_raw(
            Method::GET,
            &format!("/api/files/{}", file_key),
            Some(&token),
            Some(pid),
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(dl, payload);
    assert_eq!(
        hdrs.get("x-content-type-options").and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert!(hdrs.get("content-security-policy").is_some());

    // 5) Range 206 + 无效 Range 416
    let (st_r, hdrs_r, part) = app
        .call_raw(
            Method::GET,
            &format!("/api/files/{}", file_key),
            Some(&token),
            Some(pid),
            &[("range", "bytes=0-4")],
            Body::empty(),
        )
        .await;
    assert_eq!(st_r, StatusCode::PARTIAL_CONTENT);
    assert_eq!(part, b"01234");
    assert!(hdrs_r
        .get(header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .starts_with("bytes 0-4/"));

    let (st_416, _, _) = app
        .call_raw(
            Method::GET,
            &format!("/api/files/{}", file_key),
            Some(&token),
            Some(pid),
            &[("range", "bytes=9999-10000")],
            Body::empty(),
        )
        .await;
    assert_eq!(st_416, StatusCode::RANGE_NOT_SATISFIABLE);
}

#[tokio::test]
async fn test_4_procurement_templates_and_full_task_workflow() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";

    // 1) ProcurementTemplate CRUD
    let (st, ptpl) = app
        .json_req(
            Method::POST,
            "/api/procurement-templates",
            Some(&token),
            Some(pid),
            Some(json!({
                "moduleType": "NOTICE",
                "templateName": "标准招标公告模板",
                "content": "公告正文：{{projectName}}"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create proc template: {:?}", ptpl);
    let ptpl_id = assert_ok_envelope(&ptpl)["id"].as_str().unwrap().to_string();

    let (st, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-templates/{}", ptpl_id),
            Some(&token),
            Some(pid),
            Some(json!({ "templateName": "标准招标公告模板v2", "version": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    // 2) 创建 ProcurementTask + 总清单（>=20万触发 preMeetingRequired）
    let (st, task_res) = app
        .json_req(
            Method::POST,
            "/api/procurement-tasks",
            Some(&token),
            Some(pid),
            Some(json!({
                "type": "SINGLE",
                "content": "基坑支护钢支撑采购",
                "purpose": "一期基坑安全施工"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create task: {:?}", task_res);
    let tid = assert_ok_envelope(&task_res)["id"].as_str().unwrap().to_string();

    let (st, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/total-list", tid),
            Some(&token),
            Some(pid),
            Some(json!({
                "items": [
                    { "materialBaseId": "mb-1", "materialName": "φ609钢管", "spec": "t=16mm", "unit": "吨", "qty": 250.0, "planPrice": 4800.0 }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, task_detail) = app
        .json_req(
            Method::GET,
            &format!("/api/procurement-tasks/{}", tid),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&task_detail)["id"], tid);

    let (st, list_pre) = app
        .json_req(
            Method::GET,
            "/api/procurement-tasks?preMeetingRequired=true",
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(assert_ok_envelope(&list_pre)["list"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["id"] == tid));

    // 发布 TOTAL_LIST -> 推进到 PRE_MEETING
    let (st, _) = app
        .json_req(
            Method::POST,
            &format!("/api/procurement-tasks/{}/publish", tid),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    // 采前会纪要 -> 发布推进到 NOTICE
    let (st, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/pre-meeting-minutes", tid),
            Some(&token),
            Some(pid),
            Some(json!({ "meetingTime": "2026-04-01", "host": "项目经理", "content": "采前会决议" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = app
        .json_req(
            Method::POST,
            &format!("/api/procurement-tasks/{}/publish", tid),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    // 4) 公告 -> 发布推进到 DOCUMENT
    let (st, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/notice", tid),
            Some(&token),
            Some(pid),
            Some(json!({ "procurementNo": "NOTICE-001", "procurementTime": "2026-04-02", "content": "钢支撑招标公告" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = app
        .json_req(
            Method::POST,
            &format!("/api/procurement-tasks/{}/publish", tid),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    // 文件 -> 发布推进到 RESULT_REPORT
    let (st, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/document", tid),
            Some(&token),
            Some(pid),
            Some(json!({ "procurementTime": "2026-04-05", "responseDeposit": 10000.0, "quoteDescription": "采购文件技术要求" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = app
        .json_req(
            Method::POST,
            &format!("/api/procurement-tasks/{}/publish", tid),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, bidder_res) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/bidders", tid),
            Some(&token),
            Some(pid),
            Some(json!({
                "bidders": [{ "bidderName": "中建钢构", "status": "WON", "finalPreTaxTotal": 720000.0 }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "save bidders: {:?}", bidder_res);
    let bidder_arr = assert_ok_envelope(&bidder_res)["bidders"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let bidder_id = bidder_arr
        .first()
        .and_then(|b| b["id"].as_str())
        .unwrap()
        .to_string();

    let (st, eval_res) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/evaluations", tid),
            Some(&token),
            Some(pid),
            Some(json!({
                "evaluations": [{ "bidderId": bidder_id, "evaluator": "评标人A", "score": 95.5, "conclusion": "推荐第一中标人" }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "evaluation failed: {:?}", eval_res);

    let (st, rr_res) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/result-report", tid),
            Some(&token),
            Some(pid),
            Some(json!({
                "openTime": "2026-04-10",
                "unitCount": 1,
                "suppliers": [{ "bidderName": "中建钢构", "status": "WON", "finalPreTaxTotal": 720000.0 }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "result-report upsert: {:?}", rr_res);
    // 发布 RESULT_REPORT -> 推进到 PRICE_COMPARE
    let (st, _) = app
        .json_req(
            Method::POST,
            &format!("/api/procurement-tasks/{}/publish", tid),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, pc_res) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/price-compare", tid),
            Some(&token),
            Some(pid),
            Some(json!({ "pricingMethod": "FIXED", "benefitAnalysis": "性价比最优", "items": [{"bidder":"中建钢构","price":720000}] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "price-compare failed: {:?}", pc_res);

    // 发布终局阶段 PRICE_COMPARE -> 自动生成草稿合同
    let (st, rr_pub) = app
        .json_req(
            Method::POST,
            &format!("/api/procurement-tasks/{}/publish", tid),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "task publish: {:?}", rr_pub);
    let _pub_data = assert_ok_envelope(&rr_pub);

    // 验证合同列表中已自动生成草稿合同（或返回 generatedContractId）
    let (st, contracts_res) = app
        .json_req(Method::GET, "/api/contracts", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let clist = assert_ok_envelope(&contracts_res)["list"].as_array().unwrap().clone();
    assert!(!clist.is_empty(), "expected generated draft contract after task publish");

    // 驳回结果报告 + 删除模块
    let (st, rej) = app
        .json_req(
            Method::POST,
            &format!("/api/procurement-tasks/{}/reject-result-report", tid),
            Some(&token),
            Some(pid),
            Some(json!({ "reason": "需补充报价明细" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "reject result-report: {:?}", rej);

    let (st, del_mod) = app
        .json_req(
            Method::DELETE,
            &format!("/api/procurement-tasks/{}/modules/DOCUMENT", tid),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "deleteModule DOCUMENT: {:?}", del_mod);

    let (st, _) = app
        .json_req(
            Method::DELETE,
            &format!("/api/procurement-templates/{}", ptpl_id),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
}

#[tokio::test]
async fn test_5_template_clause_and_doc_template_workflow() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";

    // 1) Clause CRUD
    let (st, cl_res) = app
        .json_req(
            Method::POST,
            "/api/templates/clauses",
            Some(&token),
            Some(pid),
            Some(json!({
                "title": "质量保证标准条款",
                "category": "QUALITY",
                "content": "须符合GB50300验收标准"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create clause: {:?}", cl_res);
    let cid = assert_ok_envelope(&cl_res)["id"].as_str().unwrap().to_string();

    let (st, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/templates/clauses/{}", cid),
            Some(&token),
            Some(pid),
            Some(json!({ "title": "质量保证标准条款(修订)" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    // 2) ContractTemplate CRUD + Versioning + Rollback + Guide Generate
    let (st, tpl_res) = app
        .json_req(
            Method::POST,
            "/api/templates",
            Some(&token),
            Some(pid),
            Some(json!({
                "name": "材料采购通用模板",
                "categoryCode": "PURCHASE",
                "content": "<p>甲方：{{甲方名称}}，合同名称：{{合同名称}}，金额：{{合同额}}</p>"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create template: {:?}", tpl_res);
    let tid = assert_ok_envelope(&tpl_res)["id"].as_str().unwrap().to_string();

    // 更新生成新版本 v2
    let (st, v2_res) = app
        .json_req(
            Method::PUT,
            &format!("/api/templates/{}", tid),
            Some(&token),
            Some(pid),
            Some(json!({ "content": "<p>v2 甲方：{{甲方名称}}，合同：{{合同名称}}，金额：{{合同额}}</p>", "version": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "update version: {:?}", v2_res);
    let v2_id = assert_ok_envelope(&v2_res)["id"].as_str().unwrap().to_string();

    let (st, vers_res) = app
        .json_req(
            Method::GET,
            &format!("/api/templates/{}/versions", v2_id),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "list versions: {:?}", vers_res);

    let (st, hist_list) = app
        .json_req(
            Method::GET,
            "/api/templates?includeHistory=true",
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!assert_ok_envelope(&hist_list)["list"].as_array().unwrap().is_empty());

    // 回滚到 v1 (`tid`)
    let (st, rb_res) = app
        .json_req(
            Method::POST,
            &format!("/api/templates/{}/rollback", v2_id),
            Some(&token),
            Some(pid),
            Some(json!({ "targetId": tid })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "rollback failed: {:?}", rb_res);

    // 创建一个合同用于 guide/generate + payment-procedure 渲染
    let (st, c_res) = app
        .json_req(
            Method::POST,
            "/api/contracts",
            Some(&token),
            Some(pid),
            Some(json!({
                "contractCode": "HT-PAY-001",
                "name": "付款渲染测试合同",
                "contractAmount": 500000.0
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let contract_id = assert_ok_envelope(&c_res)["id"].as_str().unwrap().to_string();

    let (st, guide_res) = app
        .json_req(
            Method::POST,
            "/api/templates/guide/generate",
            Some(&token),
            Some(pid),
            Some(json!({ "templateId": tid, "contractId": contract_id, "manual": { "undeclaredKey": "drop" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "guide/generate failed: {:?}", guide_res);
    let g_data = assert_ok_envelope(&guide_res);
    assert!(g_data["html"].as_str().unwrap_or("").contains("付款渲染测试合同"));
    assert_eq!(g_data["values"]["合同编号"], "HT-PAY-001");

    // 3) DocTemplate + render/payment-procedure/:id (.xlsx)
    let xlsx_tpl = write_xlsx(
        "付款审批单",
        &["合同编号", "未付金额"],
        &[vec!["{{合同编号}}".into(), "{{未付款金额(元)}}".into()]],
    )
    .unwrap();
    let (st, dt_up) = app
        .multipart_req(
            "/api/files/upload",
            Some(&token),
            Some(pid),
            "files",
            "payment_tpl.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &xlsx_tpl,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let dt_key = assert_ok_envelope(&dt_up)[0]["key"].as_str().unwrap().to_string();

    let (st, dt_res) = app
        .json_req(
            Method::POST,
            "/api/doc-templates",
            Some(&token),
            Some(pid),
            Some(json!({
                "name": "付款审批xlsx模板",
                "categoryCode": "PAYMENT",
                "fileUrl": dt_key,
                "fileName": "payment_tpl.xlsx"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create doc-template: {:?}", dt_res);
    let dt_id = assert_ok_envelope(&dt_res)["id"].as_str().unwrap().to_string();

    let pp_id = "pp-render-001";
    let now = chrono::Utc::now().timestamp_millis();
    sqlx::query(
        "INSERT INTO payment_procedures (id, project_id, contract_id, code, settle_cum_amount, paid_cum_amount, unpaid_amount, status_code, version, synced, deleted, created_at, updated_at)
         VALUES (?, ?, ?, 'PP-001', 120000.0, 60000.0, 60000.0, 'APPROVED', 0, 0, 0, ?, ?)",
    )
    .bind(pp_id)
    .bind(pid)
    .bind(&contract_id)
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    let (st, _, rendered_xlsx) = app
        .call_raw(
            Method::GET,
            &format!("/api/doc-templates/render/payment-procedure/{}?templateId={}", pp_id, dt_id),
            Some(&token),
            Some(pid),
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_is_xlsx(&rendered_xlsx);
    let xlsx_entries = cms_server::local::ooxml::read_zip_entries(&rendered_xlsx).unwrap();
    let all_xml: String = xlsx_entries
        .into_iter()
        .filter(|(p, _)| p.ends_with(".xml"))
        .map(|(_, d)| String::from_utf8_lossy(&d).to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all_xml.contains("HT-PAY-001"), "rendered xlsx missing HT-PAY-001");
    assert!(all_xml.contains("60,000.00"), "rendered xlsx missing 60,000.00");

    let (st, _) = app
        .json_req(
            Method::DELETE,
            &format!("/api/templates/clauses/{}", cid),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
}

#[tokio::test]
async fn test_6_dashboard_notification_and_archive_zip() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";

    // Dashboard 6个视图接口
    for ep in [
        "/api/dashboard/overview",
        "/api/dashboard/trend",
        "/api/dashboard/contract-type",
        "/api/dashboard/invoice-stats",
        "/api/dashboard/reminders",
        "/api/dashboard/todos",
    ] {
        let (st, v) = app.json_req(Method::GET, ep, Some(&token), Some(pid), None).await;
        assert_eq!(st, StatusCode::OK, "dashboard {} failed: {:?}", ep, v);
        assert_ok_envelope(&v);
    }

    // Notifications: 插入两条通知 -> unread-count == 2 -> 单条已读 -> 全部已读 -> unread-count == 0
    let now = chrono::Utc::now().timestamp_millis();
    for nid in ["n-1", "n-2"] {
        sqlx::query(
            "INSERT INTO notifications (id, user_id, title, content, type, project_id, is_read, version, synced, deleted, created_at, updated_at)
             VALUES (?, 'local-admin', '测试提醒', '请处理合同审批', 'SYSTEM', ?, 0, 1, 0, 0, ?, ?)",
        )
        .bind(nid)
        .bind(pid)
        .bind(now)
        .bind(now)
        .execute(&app.store.pool)
        .await
        .unwrap();
    }

    let (st, uc) = app
        .json_req(Method::GET, "/api/notifications/unread-count", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&uc)["count"].as_i64(), Some(2));

    let (st, _) = app
        .json_req(Method::POST, "/api/notifications/n-1/read", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = app
        .json_req(Method::POST, "/api/notifications/read-all", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, uc2) = app
        .json_req(Method::GET, "/api/notifications/unread-count", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&uc2)["count"].as_i64(), Some(0));

    // Archive: 上传归档文本 -> 挂载合同 signed_file_path -> entries / map / file / download ZIP
    let content = b"Signed contract pdf/text content";
    let (st, up) = app
        .multipart_req(
            "/api/files/upload",
            Some(&token),
            Some(pid),
            "files",
            "signed_contract.txt",
            "text/plain",
            content,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let fkey = assert_ok_envelope(&up)[0]["key"].as_str().unwrap().to_string();

    let (st, c_res) = app
        .json_req(
            Method::POST,
            "/api/contracts",
            Some(&token),
            Some(pid),
            Some(json!({ "contractCode": "HT-ARC-01", "name": "归档测试合同", "contractAmount": 100000 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let cid = assert_ok_envelope(&c_res)["id"].as_str().unwrap().to_string();
    sqlx::query("UPDATE contracts SET signed_file_path = ?, archived_at = ? WHERE id = ?")
        .bind(&fkey)
        .bind(now)
        .bind(&cid)
        .execute(&app.store.pool)
        .await
        .unwrap();

    let (st, entries) = app
        .json_req(Method::GET, "/api/archive/entries", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let entries_data = assert_ok_envelope(&entries);
    let archive_path = entries_data["entries"]
        .as_array()
        .and_then(|arr| arr.iter().find(|e| e["fileName"] == "signed_contract.txt"))
        .and_then(|e| e["zipPath"].as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "signed_contract.txt".to_string());

    let (st, map) = app
        .json_req(Method::GET, "/api/archive/map", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_ok_envelope(&map);

    // 验证 GET /api/archive/file 的 Content-Type 与 Content-Disposition 未颠倒
    let (st, hdrs, fbytes) = app
        .call_raw(
            Method::GET,
            &format!("/api/archive/file?path={}", archive_path),
            Some(&token),
            Some(pid),
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(fbytes, content);
    let ct = hdrs.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let cd = hdrs.get(header::CONTENT_DISPOSITION).and_then(|v| v.to_str().ok()).unwrap_or("");
    assert!(ct.contains("text/plain") || ct.contains("octet-stream"), "unexpected ct: {}", ct);
    assert!(cd.contains("signed_contract"), "unexpected cd: {}", cd);

    // 验证 GET /api/archive/download 返回合法 ZIP
    let (st, _, zip_bytes) = app
        .call_raw(
            Method::GET,
            "/api/archive/download",
            Some(&token),
            Some(pid),
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(zip_bytes.len() > 20 && &zip_bytes[0..2] == b"PK");
    let zentries = read_zip_entries(&zip_bytes).expect("archive zip should parse");
    assert!(!zentries.is_empty(), "archive zip should contain files");
}

#[tokio::test]
async fn test_7_asset_labor_and_cost_snapshots() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";

    // 1) Asset CRUD + flow-summary + export
    let (st, a_res) = app
        .json_req(
            Method::POST,
            "/api/assets",
            Some(&token),
            Some(pid),
            Some(json!({
                "assetCode": "ZC-001",
                "name": "塔吊TC7013",
                "category": "大型设备",
                "originalValue": 850000.0
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create asset: {:?}", a_res);

    let (st, fs_res) = app
        .json_req(Method::GET, "/api/assets/flow-summary", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_ok_envelope(&fs_res);

    let (st, _, axlsx) = app
        .call_raw(Method::GET, "/api/assets/export", Some(&token), Some(pid), &[], Body::empty())
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_is_xlsx(&axlsx);

    // 2) Labor CRUD + letter HTML + complete + export
    let (st, l_res) = app
        .json_req(
            Method::POST,
            "/api/labor/auth-ledger",
            Some(&token),
            Some(pid),
            Some(json!({
                "subcontractorName": "宏远劳务分包队",
                "contractAmount": 360000.0,
                "period": "2026-04"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create labor: {:?}", l_res);
    let lid = assert_ok_envelope(&l_res)["id"].as_str().unwrap().to_string();

    let (st, hdrs, letter_html) = app
        .call_raw(
            Method::GET,
            &format!("/api/labor/auth-ledger/{}/letter", lid),
            Some(&token),
            Some(pid),
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let ct = hdrs.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    assert!(ct.contains("text/html"), "letter should be text/html, got {}", ct);
    let html_str = String::from_utf8_lossy(&letter_html);
    assert!(html_str.contains("宏远劳务分包队"));

    let (st, comp_res) = app
        .json_req(
            Method::POST,
            &format!("/api/labor/auth-ledger/{}/complete", lid),
            Some(&token),
            Some(pid),
            Some(json!({
                "signedAuthFile": "/api/files/signed-auth.pdf",
                "signatureScreenshot": "/api/files/sig-shot.png"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "labor complete: {:?}", comp_res);

    let (st, _, lxlsx) = app
        .call_raw(Method::GET, "/api/labor/auth-ledger/export", Some(&token), Some(pid), &[], Body::empty())
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_is_xlsx(&lxlsx);

    // 3) Cost: labor-receiving/docs + monthly-profit-loss snapshot & re-snapshot & immutable check
    let now = chrono::Utc::now().timestamp_millis();
    sqlx::query(
        "INSERT OR IGNORE INTO subcontractors (id, project_id, name, status, version, synced, deleted, created_at, updated_at)
         VALUES ('sub-1', ?, '宏远劳务', 1, 0, 0, 0, ?, ?)",
    )
    .bind(pid)
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    let (st, lrd_res) = app
        .json_req(
            Method::POST,
            "/api/cost/labor-receiving/docs",
            Some(&token),
            Some(pid),
            Some(json!({
                "subcontractorId": "sub-1",
                "subcontractorName": "宏远劳务",
                "period": "2026-04",
                "summaries": [{ "itemName": "钢筋制安", "unit": "吨", "quantity": 50.0, "unitPrice": 600.0 }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create lrd: {:?}", lrd_res);

    let (st, snap) = app
        .json_req(
            Method::POST,
            "/api/cost/monthly-profit-loss",
            Some(&token),
            Some(pid),
            Some(json!({ "period": "2026-04", "sixSavingsAmount": 12000.0, "remark": "四月核算" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create mpl snapshot: {:?}", snap);
    let mpl_id = assert_ok_envelope(&snap)["id"].as_str().unwrap().to_string();

    // 重复同月 snapshot 应拒绝 400（提示使用 re-snapshot）
    let (st_dup, _) = app
        .json_req(
            Method::POST,
            "/api/cost/monthly-profit-loss",
            Some(&token),
            Some(pid),
            Some(json!({ "period": "2026-04" })),
        )
        .await;
    assert_eq!(st_dup, StatusCode::BAD_REQUEST);

    // 插入一条快照明细用于验证不可手改派生字段（unitPrice）
    sqlx::query(
        "INSERT INTO monthly_profit_loss_details (id, profit_loss_id, sort_order, labor_team_name, material_name, unit_price, entry_qty, created_at, updated_at)
         VALUES ('mpl-det-1', ?, 1, '宏远劳务', '钢筋', 600.0, 50.0, ?, ?)",
    )
    .bind(&mpl_id)
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    // 缺少 version 或版本号过期应返回 409
    let (st_no_ver, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/cost/monthly-profit-loss/{}", mpl_id),
            Some(&token),
            Some(pid),
            Some(json!({
                "details": [{ "id": "mpl-det-1", "owner": "王工" }]
            })),
        )
        .await;
    assert_eq!(st_no_ver, StatusCode::CONFLICT, "missing version on MPL update must return 409");

    // 修改不可变快照衍生字段应返回 400
    let (st_imm, imm_res) = app
        .json_req(
            Method::PUT,
            &format!("/api/cost/monthly-profit-loss/{}", mpl_id),
            Some(&token),
            Some(pid),
            Some(json!({
                "version": 0,
                "details": [{ "id": "mpl-det-1", "unitPrice": 999.0 }]
            })),
        )
        .await;
    assert_eq!(st_imm, StatusCode::BAD_REQUEST, "expected 400 for mutating snapshot field: {:?}", imm_res);

    // re-snapshot 成功
    let (st_re, re_res) = app
        .json_req(
            Method::POST,
            &format!("/api/cost/monthly-profit-loss/{}/re-snapshot", mpl_id),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_re, StatusCode::OK, "re-snapshot: {:?}", re_res);
}

#[tokio::test]
async fn test_8_offline_intents_conflicts_rollback_and_claims() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";

    // 1) CREATE Contract 保留指定 entityId + 幂等重放
    let custom_id = "offline-contract-1001";
    let intent_create = json!({
        "intents": [{
            "idempotencyKey": "idem-create-1001",
            "entityType": "Contract",
            "entityId": custom_id,
            "op": "CREATE",
            "payload": { "name": "离线新建合同", "contractAmount": 250000.0 }
        }]
    });
    let (st, r1) = app
        .json_req(Method::POST, "/api/offline/intents", Some(&token), Some(pid), Some(intent_create.clone()))
        .await;
    assert_eq!(st, StatusCode::OK, "intent create: {:?}", r1);
    assert_eq!(assert_ok_envelope(&r1)["results"][0]["status"], "APPLIED");

    // 确认该 entityId 在 contracts 中真实存在
    let (st, c_get) = app
        .json_req(
            Method::GET,
            &format!("/api/contracts/{}", custom_id),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&c_get)["id"], custom_id);

    // 幂等重放同一 idempotencyKey
    let (st, r1_dup) = app
        .json_req(Method::POST, "/api/offline/intents", Some(&token), Some(pid), Some(intent_create))
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&r1_dup)["results"][0]["status"], "APPLIED");

    // 2) groupId 原子回滚：第1条更新成功，第2条基于过时 baseVersion 冲突 -> 整组回滚并恢复原 version/name
    let ver_before: (i64, String) =
        sqlx::query_as("SELECT version, name FROM contracts WHERE id = ?")
            .bind(custom_id)
            .fetch_one(&app.store.pool)
            .await
            .unwrap();
    // 先通过普通 PUT 将版本推进到 version+1，制造 stale baseVersion
    let (st, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/contracts/{}", custom_id),
            Some(&token),
            Some(pid),
            Some(json!({ "name": "线上新版合同", "version": ver_before.0 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let ver_after_patch: (i64, String) =
        sqlx::query_as("SELECT version, name FROM contracts WHERE id = ?")
            .bind(custom_id)
            .fetch_one(&app.store.pool)
            .await
            .unwrap();

    // 先创建一个无冲突的合同用于组内第一条修改
    let (st, c2) = app
        .json_req(
            Method::POST,
            "/api/contracts",
            Some(&token),
            Some(pid),
            Some(json!({ "code": "HT-GRP-C2", "name": "组内同伴合同" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let c2_id = assert_ok_envelope(&c2)["id"].as_str().unwrap().to_string();
    let c2_orig: (i64, String) =
        sqlx::query_as("SELECT version, name FROM contracts WHERE id = ?")
            .bind(&c2_id)
            .fetch_one(&app.store.pool)
            .await
            .unwrap();

    let grp = json!({
        "groupId": "grp-atomic-01",
        "intents": [
            {
                "idempotencyKey": "idem-grp-1",
                "groupId": "grp-atomic-01",
                "entityType": "Contract",
                "entityId": c2_id,
                "op": "UPDATE",
                "baseVersion": c2_orig.0,
                "payload": { "name": "临时改名-应被回滚" }
            },
            {
                "idempotencyKey": "idem-grp-2",
                "groupId": "grp-atomic-01",
                "entityType": "Contract",
                "entityId": custom_id,
                "op": "UPDATE",
                "baseVersion": ver_before.0, // stale!
                "payload": { "name": "离线冲突改名" }
            }
        ]
    });
    let (st, grp_res) = app
        .json_req(Method::POST, "/api/offline/intents", Some(&token), Some(pid), Some(grp))
        .await;
    assert_eq!(st, StatusCode::OK, "group intent res: {:?}", grp_res);
    let res_arr = assert_ok_envelope(&grp_res)["results"].as_array().unwrap();
    assert_eq!(res_arr[1]["status"], "CONFLICT");

    // 同伴合同 name 与 version 必须被准确回滚到 c2_orig
    let c2_after: (i64, String) =
        sqlx::query_as("SELECT version, name FROM contracts WHERE id = ?")
            .bind(&c2_id)
            .fetch_one(&app.store.pool)
            .await
            .unwrap();
    assert_eq!(c2_after, c2_orig, "group rollback did not restore name & version");
    assert_eq!(ver_after_patch.1, "线上新版合同");

    // 3) ConflictChain 列表 & TAKE_MINE / TAKE_THEIRS 解决
    let (st, clist) = app
        .json_req(Method::GET, "/api/offline/conflicts", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let chains = assert_ok_envelope(&clist)["list"].as_array().unwrap();
    assert!(!chains.is_empty(), "conflict chain should exist");
    let chain_id = chains[0]["id"].as_str().unwrap().to_string();

    let (st, resolved) = app
        .json_req(
            Method::POST,
            &format!("/api/offline/conflicts/{}/resolve", chain_id),
            Some(&token),
            Some(pid),
            Some(json!({ "decision": "TAKE_THEIRS" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "resolve TAKE_THEIRS: {:?}", resolved);

    // 再次制造冲突并用 TAKE_MINE 解决
    let (st, c_res2) = app
        .json_req(
            Method::POST,
            "/api/offline/intents",
            Some(&token),
            Some(pid),
            Some(json!({
                "intents": [{
                    "idempotencyKey": "idem-take-mine-1",
                    "entityType": "Contract",
                    "entityId": custom_id,
                    "op": "UPDATE",
                    "baseVersion": ver_before.0,
                    "payload": { "name": "我方胜出版本" }
                }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&c_res2)["results"][0]["status"], "CONFLICT");

    let (st, clist2) = app
        .json_req(Method::GET, "/api/offline/conflicts", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let chain2_id = assert_ok_envelope(&clist2)["list"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["status"] == "OPEN")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (st, res_mine) = app
        .json_req(
            Method::POST,
            &format!("/api/offline/conflicts/{}/resolve", chain2_id),
            Some(&token),
            Some(pid),
            Some(json!({ "decision": "TAKE_MINE" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "resolve TAKE_MINE: {:?}", res_mine);
    let cur_name: (String,) = sqlx::query_as("SELECT name FROM contracts WHERE id = ?")
        .bind(custom_id)
        .fetch_one(&app.store.pool)
        .await
        .unwrap();
    assert_eq!(cur_name.0, "我方胜出版本");

    // 4) EditClaim 认领 / 409 冲突 / 心跳 / 释放
    app.seed_user_with_project("bob", "pass1234", pid, "role-bob", &["contract:read", "contract:update"])
        .await;
    let bob_token = app.login("bob", "pass1234").await;

    let (st, claim1) = app
        .json_req(
            Method::POST,
            "/api/claims",
            Some(&token),
            Some(pid),
            Some(json!({ "entityType": "Contract", "entityId": custom_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "claim1 failed: {:?}", claim1);
    let claim_id = assert_ok_envelope(&claim1)["id"].as_str().unwrap().to_string();

    let (st_409, _) = app
        .json_req(
            Method::POST,
            "/api/claims",
            Some(&bob_token),
            Some(pid),
            Some(json!({ "entityType": "Contract", "entityId": custom_id })),
        )
        .await;
    assert_eq!(st_409, StatusCode::CONFLICT);

    let (st, _) = app
        .json_req(
            Method::POST,
            "/api/claims/heartbeat",
            Some(&token),
            Some(pid),
            Some(json!({ "id": claim_id, "entityType": "Contract", "entityId": custom_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = app
        .json_req(
            Method::POST,
            "/api/claims/release",
            Some(&token),
            Some(pid),
            Some(json!({ "id": claim_id, "entityType": "Contract", "entityId": custom_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
}

#[derive(Clone, Default)]
struct MockS3 {
    objects: Arc<RwLock<HashMap<String, Vec<u8>>>>,
}

async fn spawn_mock_s3() -> (SocketAddr, MockS3) {
    let state = MockS3::default();
    let app = Router::new()
        .route(
            "/:bucket",
            get(|AxumState(s): AxumState<MockS3>, AxumPath(b): AxumPath<String>, AxumQuery(q): AxumQuery<HashMap<String, String>>| async move {
                let prefix = q.get("prefix").cloned().unwrap_or_default();
                let bprefix = format!("{}/", b);
                let map = s.objects.read().await;
                let mut xml = String::from(r#"<?xml version="1.0" encoding="UTF-8"?><ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><IsTruncated>false</IsTruncated>"#);
                for (full_key, bytes) in map.iter() {
                    if let Some(key) = full_key.strip_prefix(&bprefix) {
                        if key.starts_with(&prefix) {
                            xml.push_str(&format!("<Contents><Key>{}</Key><Size>{}</Size></Contents>", key, bytes.len()));
                        }
                    }
                }
                xml.push_str("</ListBucketResult>");
                ([(header::CONTENT_TYPE, "application/xml")], xml)
            }),
        )
        .route(
            "/:bucket/*key",
            put(|AxumState(s): AxumState<MockS3>, AxumPath((b, k)): AxumPath<(String, String)>, body: axum::body::Bytes| async move {
                s.objects.write().await.insert(format!("{}/{}", b, k), body.to_vec());
                StatusCode::OK
            })
            .get(|AxumState(s): AxumState<MockS3>, AxumPath((b, k)): AxumPath<(String, String)>| async move {
                match s.objects.read().await.get(&format!("{}/{}", b, k)) {
                    Some(bytes) => (StatusCode::OK, bytes.clone()),
                    None => (StatusCode::NOT_FOUND, Vec::new()),
                }
            }),
        )
        .with_state(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, state)
}

#[tokio::test]
async fn test_9_s3_sync_batch4_roundtrip_and_ops_endpoints() {
    // 1) /api/time, /api/import-tasks, /api/plugin/dev-example/*
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";

    let (st, tv) = app.json_req(Method::GET, "/api/time", None, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(assert_ok_envelope(&tv)["serverNow"].is_i64());

    let (st, it_res) = app
        .json_req(Method::GET, "/api/import-tasks", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st, StatusCode::OK, "import-tasks failed: {:?}", it_res);

    {
        let _g = ENV_LOCK.lock().unwrap();
        std::env::remove_var("CMS_PLUGINS_DISABLED");
        let (st, sum_res) = app
            .json_req(Method::GET, "/api/plugin/dev-example/summary", Some(&token), Some(pid), None)
            .await;
        assert_eq!(st, StatusCode::OK, "dev-example summary failed: {:?}", sum_res);
    }

    // 2) SyncRegistry 校验所有 Batch 4 SyncEntityKind 已注册
    let reg = SyncRegistry::default_registry();
    let batch4_kinds = [
        SyncEntityKind::ProcurementTemplate,
        SyncEntityKind::ProcurementTask,
        SyncEntityKind::FrameworkExplanation,
        SyncEntityKind::ProcurementNotice,
        SyncEntityKind::ProcurementDocument,
        SyncEntityKind::ProcurementResultReport,
        SyncEntityKind::ProcurementBidder,
        SyncEntityKind::ProcurementEvaluation,
        SyncEntityKind::ProcurementPriceCompare,
        SyncEntityKind::PreMeetingMinutes,
        SyncEntityKind::InspectionReport,
        SyncEntityKind::ContractTemplate,
        SyncEntityKind::Clause,
        SyncEntityKind::AssetLedger,
        SyncEntityKind::LaborAuthLedger,
        SyncEntityKind::LaborReceivingDoc,
        SyncEntityKind::MonthlyProfitLoss,
        SyncEntityKind::Notification,
    ];
    for kind in &batch4_kinds {
        assert!(
            reg.get(kind.as_str()).is_some(),
            "SyncRegistry missing adapter for {}",
            kind.as_str()
        );
    }

    // 3) 端到端 Mock S3 双向同步 round-trip（Store A 写入 18 类实体 -> 推送 S3 -> Store B 拉取并校验全部落库）
    let (addr, _s3) = spawn_mock_s3().await;
    let s3_cfg = S3Config {
        endpoint: format!("http://{}", addr),
        region: "us-east-1".into(),
        bucket: "cms-b4-sync".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        force_path_style: true,
        prefix: "sync-test".into(),
    };

    let app_a = TestApp::new().await;
    let tok_a = app_a.login("admin", "admin123").await;
    let dir_b = std::env::temp_dir().join(format!("cms-s3-b-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir_b).unwrap();

    let store_a = app_a.store.clone();
    let store_b = LocalStore::open_in_memory(&dir_b).await.unwrap();
    store_a.save_s3_config(&s3_cfg).await.unwrap();
    store_b.save_s3_config(&s3_cfg).await.unwrap();

    let now = chrono::Utc::now().timestamp_millis();
    // 通过真实接口写入 Store A 的 18 类 Batch 4 实体（含子表与阶段流转）
    let (st, r) = app_a
        .json_req(
            Method::POST,
            "/api/procurement-templates",
            Some(&tok_a),
            Some(pid),
            Some(json!({ "moduleType": "NOTICE", "templateName": "SyncTpl", "content": "Body" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed proc-tpl: {:?}", r);
    let ptpl_sync_id = assert_ok_envelope(&r)["id"].as_str().unwrap().to_string();
    let (st, r) = app_a
        .json_req(
            Method::PUT,
            &format!("/api/procurement-templates/{}", ptpl_sync_id),
            Some(&tok_a),
            Some(pid),
            Some(json!({ "templateName": "SyncTplV2", "version": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync update proc-tpl: {:?}", r);

    let (st, task_v) = app_a
        .json_req(
            Method::POST,
            "/api/procurement-tasks",
            Some(&tok_a),
            Some(pid),
            Some(json!({ "type": "SINGLE", "content": "SyncTask" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed proc-task: {:?}", task_v);
    let tid = assert_ok_envelope(&task_v)["id"].as_str().unwrap().to_string();
    let (st, _) = app_a
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/total-list", tid),
            Some(&tok_a),
            Some(pid),
            Some(json!({
                "items": [{ "materialBaseId": "mb-sync-1", "materialName": "钢支撑", "unit": "吨", "qty": 250.0, "planPrice": 4800.0 }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = app_a.json_req(Method::POST, &format!("/api/procurement-tasks/{}/publish", tid), Some(&tok_a), Some(pid), Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);

    let (st, fw_task_v) = app_a
        .json_req(
            Method::POST,
            "/api/procurement-tasks",
            Some(&tok_a),
            Some(pid),
            Some(json!({ "type": "FRAMEWORK", "content": "SyncFrameworkTask" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed fw-task: {:?}", fw_task_v);
    let tid_fw = assert_ok_envelope(&fw_task_v)["id"].as_str().unwrap().to_string();
    let (st, _) = app_a
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/total-list", tid_fw),
            Some(&tok_a),
            Some(pid),
            Some(json!({
                "items": [{ "materialBaseId": "mb-sync-2", "materialName": "水泥", "unit": "吨", "qty": 10.0, "planPrice": 100.0 }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = app_a.json_req(Method::POST, &format!("/api/procurement-tasks/{}/publish", tid_fw), Some(&tok_a), Some(pid), Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);

    let (st, r) = app_a
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/framework-explanation", tid_fw),
            Some(&tok_a),
            Some(pid),
            Some(json!({ "frameworkIntro": "SyncIntro", "referenceSuppliers": [{ "supplier": "SyncSup", "amount": 1000.0 }] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed framework-explanation: {:?}", r);
    let (st, r) = app_a
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/pre-meeting-minutes", tid),
            Some(&tok_a),
            Some(pid),
            Some(json!({ "meetingTime": "2026-04-01", "host": "Host", "content": "Minutes" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed pre-meeting: {:?}", r);
    let (st, _) = app_a.json_req(Method::POST, &format!("/api/procurement-tasks/{}/publish", tid), Some(&tok_a), Some(pid), Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    let (st, r) = app_a
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/notice", tid),
            Some(&tok_a),
            Some(pid),
            Some(json!({ "procurementNo": "SYNC-N-1", "procurementTime": "2026-04-02", "content": "NoticeSync" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed notice: {:?}", r);
    let (st, _) = app_a.json_req(Method::POST, &format!("/api/procurement-tasks/{}/publish", tid), Some(&tok_a), Some(pid), Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    let (st, r) = app_a
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/document", tid),
            Some(&tok_a),
            Some(pid),
            Some(json!({ "procurementTime": "2026-04-03", "responseDeposit": 1000.0, "quoteDescription": "DocSync" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed document: {:?}", r);
    let (st, _) = app_a.json_req(Method::POST, &format!("/api/procurement-tasks/{}/publish", tid), Some(&tok_a), Some(pid), Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    let (st, b_v) = app_a
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/bidders", tid),
            Some(&tok_a),
            Some(pid),
            Some(json!({ "bidders": [{ "bidderName": "BidderSync", "finalPreTaxTotal": 1000.0 }] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed bidders: {:?}", b_v);
    let bid_id = assert_ok_envelope(&b_v)["bidders"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|x| x["id"].as_str())
        .unwrap()
        .to_string();
    let (st, r) = app_a
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/evaluations", tid),
            Some(&tok_a),
            Some(pid),
            Some(json!({ "evaluations": [{ "bidderId": bid_id, "evaluator": "评标人A", "score": 90.0 }] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed evaluations: {:?}", r);
    let (st, r) = app_a
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/result-report", tid),
            Some(&tok_a),
            Some(pid),
            Some(json!({ "openTime": "2026-04-05", "unitCount": 1, "suppliers": [{ "bidderName": "BidderSync", "status": "WON", "finalPreTaxTotal": 1000.0 }] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed result-report: {:?}", r);
    let (st, _) = app_a.json_req(Method::POST, &format!("/api/procurement-tasks/{}/publish", tid), Some(&tok_a), Some(pid), Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    let (st, r) = app_a
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/price-compare", tid),
            Some(&tok_a),
            Some(pid),
            Some(json!({ "pricingMethod": "FIXED", "benefitAnalysis": "SyncBenefit", "items": [] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed price-compare: {:?}", r);
    let (st, r) = app_a
        .json_req(
            Method::POST,
            "/api/templates",
            Some(&tok_a),
            Some(pid),
            Some(json!({
                "name": "CTplSync",
                "categoryCode": "PURCHASE",
                "content": "<p>Sync</p>",
                "variables": [{ "varKey": "customKey", "varLabel": "自定义", "sourceType": "MANUAL", "defaultValue": "默认" }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed template: {:?}", r);
    let (st, r) = app_a
        .json_req(
            Method::POST,
            "/api/templates/clauses",
            Some(&tok_a),
            Some(pid),
            Some(json!({ "title": "ClauseSync", "category": "QUALITY", "content": "Text" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed clause: {:?}", r);
    let (st, r) = app_a
        .json_req(
            Method::POST,
            "/api/assets",
            Some(&tok_a),
            Some(pid),
            Some(json!({ "assetCode": "FA-SYNC", "name": "CraneSync", "originalValue": 50000.0 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed asset: {:?}", r);
    let (st, r) = app_a
        .json_req(
            Method::POST,
            "/api/labor/auth-ledger",
            Some(&tok_a),
            Some(pid),
            Some(json!({ "subcontractorName": "LaborSync", "contractAmount": 30000.0 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed labor: {:?}", r);
    sqlx::query(
        "INSERT OR IGNORE INTO subcontractors (id, project_id, name, status, version, synced, deleted, created_at, updated_at)
         VALUES ('sub-sync', ?, 'LaborSyncCost', 1, 0, 0, 0, ?, ?)",
    )
    .bind(pid)
    .bind(now)
    .bind(now)
    .execute(&store_a.pool)
    .await
    .unwrap();
    let (st, r) = app_a
        .json_req(
            Method::POST,
            "/api/cost/labor-receiving/docs",
            Some(&tok_a),
            Some(pid),
            Some(json!({ "subcontractorId": "sub-sync", "period": "2026-04" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed lrd: {:?}", r);
    let lrd_sync_id = assert_ok_envelope(&r)["id"].as_str().unwrap().to_string();
    let (st, r) = app_a
        .json_req(
            Method::PUT,
            &format!("/api/cost/labor-receiving/docs/{}", lrd_sync_id),
            Some(&tok_a),
            Some(pid),
            Some(json!({
                "version": 0,
                "details": [{ "materialName": "SyncMat", "spec": "S1", "unit": "吨", "designQtyCum": 10.0 }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed lrd details: {:?}", r);

    let (st, r) = app_a
        .json_req(
            Method::POST,
            "/api/cost/monthly-profit-loss",
            Some(&tok_a),
            Some(pid),
            Some(json!({ "period": "2026-04", "sixSavingsAmount": 888.0 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "sync seed mpl: {:?}", r);
    sqlx::query(
        "INSERT INTO inspection_reports (id, project_id, unit_name, content, version, synced, deleted, created_at, updated_at)
         VALUES ('ir-sync-1', ?, 'InspUnit', 'OK', 1, 0, 0, ?, ?)",
    )
    .bind(pid)
    .bind(now)
    .bind(now)
    .execute(&store_a.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO notifications (id, user_id, title, content, type, project_id, is_read, version, synced, deleted, created_at, updated_at)
         VALUES ('ntf-s1', 'local-admin', 'SyncNtf', 'Body', 'SYSTEM', ?, 0, 1, 0, 0, ?, ?)",
    )
    .bind(pid)
    .bind(now)
    .bind(now)
    .execute(&store_a.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO project_members (id, project_id, user_id, created_at) VALUES ('pm-prune-1', ?, 'local-admin', ?)",
    )
    .bind(pid)
    .bind(now)
    .execute(&store_a.pool)
    .await
    .unwrap();
    sqlx::query("UPDATE projects SET synced = 0, updated_at = ? WHERE id = ?")
        .bind(now)
        .bind(pid)
        .execute(&store_a.pool)
        .await
        .unwrap();

    let push_report = run_sync(&store_a).await.unwrap();
    assert!(push_report.pushed >= 18, "expected >=18 pushed, got {:?}", push_report);

    let synced_flag: (i64,) = sqlx::query_as("SELECT synced FROM procurement_tasks WHERE id = ?")
        .bind(&tid)
        .fetch_one(&store_a.pool)
        .await
        .unwrap();
    assert_eq!(synced_flag.0, 1, "Store A pushed entity must have synced = 1");

    let pull_report = run_sync(&store_b).await.unwrap();
    assert!(pull_report.pulled >= 18, "expected >=18 pulled, got {:?}", pull_report);

    for kind in &batch4_kinds {
        let adapter = reg.get(kind.as_str()).unwrap();
        let cnt = adapter.count_active(&store_b).await.unwrap();
        assert!(cnt >= 1, "Store B missing synced {} (count={})", kind.as_str(), cnt);
    }

    // Verify all 5 parent-child tables & ProjectMember synced to Store B
    for (tbl, min_cnt) in [
        ("procurement_template_versions", 1i64),
        ("procurement_total_items", 2i64),
        ("template_variables", 1i64),
        ("labor_receiving_summaries", 1i64),
        ("monthly_profit_loss_details", 1i64),
        ("project_members", 1i64),
    ] {
        let cnt: (i64,) = sqlx::query_as(&format!("SELECT COUNT(*) FROM {}", tbl))
            .fetch_one(&store_b.pool)
            .await
            .unwrap();
        assert!(cnt.0 >= min_cnt, "Store B missing child rows in {} (got {})", tbl, cnt.0);
    }

    // Verify ProjectMember pruning on Store B when removed on Store A
    sqlx::query("DELETE FROM project_members WHERE id = 'pm-prune-1'")
        .execute(&store_a.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE projects SET version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
        .bind(now + 100)
        .bind(pid)
        .execute(&store_a.pool)
        .await
        .unwrap();
    run_sync(&store_a).await.unwrap();
    run_sync(&store_b).await.unwrap();
    let pm_cnt: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM project_members WHERE id = 'pm-prune-1'")
        .fetch_one(&store_b.pool)
        .await
        .unwrap();
    assert_eq!(pm_cnt.0, 0, "ProjectMember pm-prune-1 should have been pruned on Store B");

    let _ = std::fs::remove_dir_all(&dir_b);
}

#[tokio::test]
async fn test_10a_project_isolation_headers_and_query() {
    let app = TestApp::new().await;
    let admin_token = app.login("admin", "admin123").await;

    let (st, pa) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&admin_token),
            None,
            Some(json!({ "code": "ISO-A", "name": "隔离项目A" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let pid_a = assert_ok_envelope(&pa)["id"].as_str().unwrap().to_string();

    let (st, pb) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&admin_token),
            None,
            Some(json!({ "code": "ISO-B", "name": "隔离项目B" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let pid_b = assert_ok_envelope(&pb)["id"].as_str().unwrap().to_string();

    let full_perms = [
        "procurement:view",
        "procurement:edit",
        "archive:view",
        "dashboard:view",
        "asset:view",
        "labor:view",
        "cost:view",
        "offline:view",
        "template:view",
    ];
    app.seed_user_with_project("u_only_a", "pass1234", &pid_a, "role-iso-a", &full_perms)
        .await;
    let tok_a = app.login("u_only_a", "pass1234").await;

    // 1) 缺少 x-project-id 与 ?projectId= -> 400 + code 1412
    for ep in [
        "/api/procurement-tasks",
        "/api/archive/entries",
        "/api/dashboard/overview",
        "/api/assets",
        "/api/labor/auth-ledger",
        "/api/cost/labor-receiving/docs",
        "/api/cost/monthly-profit-loss",
        "/api/offline/conflicts",
        "/api/claims/mine",
        "/api/templates",
        "/api/doc-templates",
    ] {
        let (st, v) = app.json_req(Method::GET, ep, Some(&tok_a), None, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "missing projectId on {} -> {:?}", ep, v);
        assert_eq!(v["code"].as_i64(), Some(1412), "expected code 1412 on {}: {:?}", ep, v);
    }

    // 2) 不存在项目 -> 404 + code 1410
    for ep in [
        "/api/procurement-tasks",
        "/api/archive/entries",
        "/api/assets",
        "/api/cost/monthly-profit-loss",
    ] {
        let (st, v) = app
            .json_req(Method::GET, ep, Some(&tok_a), Some("non-existent-proj-id"), None)
            .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "missing project on {} -> {:?}", ep, v);
        assert_eq!(v["code"].as_i64(), Some(1410), "expected code 1410 on {}: {:?}", ep, v);
    }

    // 3) 非成员访问项目 B -> 403 + code 1411
    for ep in [
        "/api/procurement-tasks",
        "/api/archive/entries",
        "/api/dashboard/overview",
        "/api/dashboard/todos",
        "/api/assets",
        "/api/labor/auth-ledger",
        "/api/cost/labor-receiving/docs",
        "/api/offline/conflicts",
        "/api/claims/mine",
        "/api/templates",
        "/api/doc-templates",
    ] {
        let (st, v) = app.json_req(Method::GET, ep, Some(&tok_a), Some(&pid_b), None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "non-member on {} -> {:?}", ep, v);
        assert_eq!(v["code"].as_i64(), Some(1411), "expected code 1411 on {}: {:?}", ep, v);
    }

    // 4) ?projectId= query fallback（用于 window.open 下载）
    let (st, v) = app
        .json_req(
            Method::GET,
            &format!("/api/archive/entries?projectId={}", pid_a),
            Some(&tok_a),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "query projectId fallback failed: {:?}", v);

    let (st, _, xlsx) = app
        .call_raw(
            Method::GET,
            &format!("/api/assets/export?projectId={}", pid_a),
            Some(&tok_a),
            None,
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_is_xlsx(&xlsx);
}

#[tokio::test]
async fn test_10b_project_isolation_cross_project_task_idor() {
    let app = TestApp::new().await;
    let admin_token = app.login("admin", "admin123").await;

    let (_, pa) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&admin_token),
            None,
            Some(json!({ "code": "IDOR-A", "name": "项目A" })),
        )
        .await;
    let pid_a = assert_ok_envelope(&pa)["id"].as_str().unwrap().to_string();

    let (_, pb) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&admin_token),
            None,
            Some(json!({ "code": "IDOR-B", "name": "项目B" })),
        )
        .await;
    let pid_b = assert_ok_envelope(&pb)["id"].as_str().unwrap().to_string();

    app.seed_user_with_project(
        "u_both",
        "pass1234",
        &pid_a,
        "role-idor-both",
        &["procurement:view", "procurement:edit"],
    )
    .await;
    let (st, _) = app
        .json_req(
            Method::POST,
            &format!("/api/projects/{}/members", pid_b),
            Some(&admin_token),
            None,
            Some(json!({ "userId": "u-u_both", "roleCode": "MEMBER" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let tok_both = app.login("u_both", "pass1234").await;

    let (st, t_a) = app
        .json_req(
            Method::POST,
            "/api/procurement-tasks",
            Some(&tok_both),
            Some(&pid_a),
            Some(json!({ "type": "SINGLE", "content": "项目A机密采购" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let tid_a = assert_ok_envelope(&t_a)["id"].as_str().unwrap().to_string();

    // 跨项目 IDOR（同用户是 A 和 B 的成员，带 x-project-id=B 访问 A 的采购任务应返回 404/403，且漏传 x-project-id 应返回 400 1412）
    let (st_no_hdr, no_hdr_res) = app
        .json_req(
            Method::GET,
            &format!("/api/procurement-tasks/{}", tid_a),
            Some(&tok_both),
            None,
            None,
        )
        .await;
    assert_eq!(
        st_no_hdr,
        StatusCode::BAD_REQUEST,
        "GET /api/procurement-tasks/:id without x-project-id must fail-closed 400 (1412): {:?}",
        no_hdr_res
    );

    let (st_cross, cross_res) = app
        .json_req(
            Method::GET,
            &format!("/api/procurement-tasks/{}", tid_a),
            Some(&tok_both),
            Some(&pid_b),
            None,
        )
        .await;
    assert!(
        st_cross == StatusCode::NOT_FOUND || st_cross == StatusCode::FORBIDDEN,
        "cross-project task leak! expected 404/403 when x-project-id=B reads task in A, got {}: {:?}",
        st_cross,
        cross_res
    );
}

#[tokio::test]
async fn test_11_file_security_traversal_dangerous_ext_and_ranges() {
    let app = TestApp::new().await;
    let admin_token = app.login("admin", "admin123").await;
    let pid = "local-default-project";

    let (st, pb) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&admin_token),
            None,
            Some(json!({ "code": "FILE-B", "name": "文件隔离项目B" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let pid_b = assert_ok_envelope(&pb)["id"].as_str().unwrap().to_string();
    app.seed_user_with_project("bob_file", "pass1234", &pid_b, "role-file-b", &[])
        .await;
    let bob_token = app.login("bob_file", "pass1234").await;

    // 1) 拦截高危扩展名（含大小写变体）
    for bad_name in [
        "xss.svg",
        "XSS.SVG",
        "page.html",
        "page.htm",
        "script.js",
        "mod.mjs",
        "bin.exe",
        "run.bat",
        "run.sh",
        "shell.php",
        "app.jar",
    ] {
        let (st, resp) = app
            .multipart_req(
                "/api/files/upload",
                Some(&admin_token),
                Some(pid),
                "files",
                bad_name,
                "application/octet-stream",
                b"payload",
            )
            .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "should reject dangerous extension {}: {:?}",
            bad_name,
            resp
        );
    }

    // 2) 空文件 -> 400
    let (st_empty, _) = app
        .multipart_req(
            "/api/files/upload",
            Some(&admin_token),
            Some(pid),
            "files",
            "empty.txt",
            "text/plain",
            b"",
        )
        .await;
    assert_eq!(st_empty, StatusCode::BAD_REQUEST);

    // 3) 11 个文件一次上传 -> 400；总大小 >50MB（2 个 26MB 文件 = 52MB > 50MB）拒绝
    let boundary = format!("----CMSMulti{}", Uuid::new_v4().simple());
    let mut multi_11 = Vec::new();
    for i in 0..11 {
        multi_11.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        multi_11.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"files\"; filename=\"f{}.txt\"\r\nContent-Type: text/plain\r\n\r\nhi\r\n",
                i
            )
            .as_bytes(),
        );
    }
    multi_11.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());
    let (st_11, _, _) = app
        .call_raw(
            Method::POST,
            "/api/files/upload",
            Some(&admin_token),
            Some(pid),
            &[("content-type", &format!("multipart/form-data; boundary={}", boundary))],
            Body::from(multi_11),
        )
        .await;
    assert_eq!(st_11, StatusCode::BAD_REQUEST, "expected 400 for 11 files");

    let boundary_big = format!("----CMSBig{}", Uuid::new_v4().simple());
    let mut multi_big = Vec::new();
    let chunk26 = vec![b'X'; 26 * 1024 * 1024];
    for i in 0..2 {
        multi_big.extend_from_slice(format!("--{}\r\n", boundary_big).as_bytes());
        multi_big.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"files\"; filename=\"part{}.bin\"\r\nContent-Type: application/octet-stream\r\n\r\n",
                i
            )
            .as_bytes(),
        );
        multi_big.extend_from_slice(&chunk26);
        multi_big.extend_from_slice(b"\r\n");
    }
    multi_big.extend_from_slice(format!("--{}--\r\n", boundary_big).as_bytes());
    let (st_big2, _, _) = app
        .call_raw(
            Method::POST,
            "/api/files/upload",
            Some(&admin_token),
            Some(pid),
            &[("content-type", &format!("multipart/form-data; boundary={}", boundary_big))],
            Body::from(multi_big),
        )
        .await;
    assert!(
        st_big2 == StatusCode::BAD_REQUEST || st_big2 == StatusCode::PAYLOAD_TOO_LARGE,
        "expected 400/413 for >50MB multi-file total, got {}",
        st_big2
    );

    // 4) 上传合法文件用于 Range / 缺失 / IDOR / 路径穿越测试
    let payload = b"0123456789abcdefghijklmnopqrstuvwxyz"; // 36 bytes
    let (st, up) = app
        .multipart_req(
            "/api/files/upload",
            Some(&admin_token),
            Some(pid),
            "files",
            "range_test.txt",
            "text/plain",
            payload,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let key = assert_ok_envelope(&up)[0]["key"].as_str().unwrap().to_string();

    // 路径穿越探测 -> 400 / 403 / 404（绝不能 200）
    for trav in [
        "/api/files/../../Cargo.toml",
        "/api/files/p/local-default-project/../../Cargo.toml",
        "/api/files/..%2F..%2FCargo.toml",
        "/api/files/a\\..\\b",
    ] {
        let (st_t, _, _) = app
            .call_raw(Method::GET, trav, Some(&admin_token), None, &[], Body::empty())
            .await;
        assert!(
            st_t == StatusCode::BAD_REQUEST || st_t == StatusCode::FORBIDDEN || st_t == StatusCode::NOT_FOUND,
            "traversal {} returned unexpected {}",
            trav,
            st_t
        );
    }

    // 未登录访问 -> 401；非本项目成员访问 -> 403；不存在键 -> 404（超管）/403（普通用户无归属）
    let (st_unauth, _, _) = app
        .call_raw(Method::GET, &format!("/api/files/{}", key), None, None, &[], Body::empty())
        .await;
    assert_eq!(st_unauth, StatusCode::UNAUTHORIZED);

    let (st_idor, _, _) = app
        .call_raw(
            Method::GET,
            &format!("/api/files/{}", key),
            Some(&bob_token),
            None,
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st_idor, StatusCode::FORBIDDEN);

    let (st_missing, _, _) = app
        .call_raw(
            Method::GET,
            &format!("/api/files/p/{}/2026-04/not-exist.txt", pid),
            Some(&admin_token),
            None,
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st_missing, StatusCode::NOT_FOUND);

    let (st_unowned, _, _) = app
        .call_raw(
            Method::GET,
            "/api/files/orphan/secret.txt",
            Some(&bob_token),
            None,
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st_unowned, StatusCode::FORBIDDEN);

    // 5) Range 边界：后缀 bytes=-5、开放结束 bytes=30-、超尾端夹断 bytes=30-9999、非法多段/倒序/0后缀 -> 416
    let (st_suf, hdrs_suf, b_suf) = app
        .call_raw(
            Method::GET,
            &format!("/api/files/{}", key),
            Some(&admin_token),
            None,
            &[("range", "bytes=-5")],
            Body::empty(),
        )
        .await;
    assert_eq!(st_suf, StatusCode::PARTIAL_CONTENT);
    assert_eq!(b_suf, b"vwxyz");
    assert_eq!(
        hdrs_suf.get(header::CONTENT_RANGE).and_then(|v| v.to_str().ok()),
        Some("bytes 31-35/36")
    );

    let (st_open, hdrs_open, b_open) = app
        .call_raw(
            Method::GET,
            &format!("/api/files/{}", key),
            Some(&admin_token),
            None,
            &[("range", "bytes=30-")],
            Body::empty(),
        )
        .await;
    assert_eq!(st_open, StatusCode::PARTIAL_CONTENT);
    assert_eq!(b_open, b"uvwxyz");
    assert_eq!(
        hdrs_open.get(header::CONTENT_RANGE).and_then(|v| v.to_str().ok()),
        Some("bytes 30-35/36")
    );

    let (st_clamp, hdrs_clamp, b_clamp) = app
        .call_raw(
            Method::GET,
            &format!("/api/files/{}", key),
            Some(&admin_token),
            None,
            &[("range", "bytes=32-9999")],
            Body::empty(),
        )
        .await;
    assert_eq!(st_clamp, StatusCode::PARTIAL_CONTENT);
    assert_eq!(b_clamp, b"wxyz");
    assert_eq!(
        hdrs_clamp.get(header::CONTENT_RANGE).and_then(|v| v.to_str().ok()),
        Some("bytes 32-35/36")
    );

    for bad_range in ["bytes=5-2", "bytes=0-1,2-3", "bytes=-0", "items=0-5"] {
        let (st_416, _, _) = app
            .call_raw(
                Method::GET,
                &format!("/api/files/{}", key),
                Some(&admin_token),
                None,
                &[("range", bad_range)],
                Body::empty(),
            )
            .await;
        assert_eq!(
            st_416,
            StatusCode::RANGE_NOT_SATISFIABLE,
            "expected 416 for range {}",
            bad_range
        );
    }
}

#[tokio::test]
async fn test_12_supplier_share_scope_and_auth_secrets_password() {
    let app = TestApp::new().await;
    let admin_token = app.login("admin", "admin123").await;

    let (st, pa) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&admin_token),
            None,
            Some(json!({ "code": "SUP-A", "name": "供应商隔离项目A" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let pid_a = assert_ok_envelope(&pa)["id"].as_str().unwrap().to_string();

    let (st, pb) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&admin_token),
            None,
            Some(json!({ "code": "SUP-B", "name": "供应商隔离项目B" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let pid_b = assert_ok_envelope(&pb)["id"].as_str().unwrap().to_string();

    app.seed_user_with_project(
        "sup_user_b",
        "pass1234",
        &pid_b,
        "role-sup-b",
        &["supplier:view", "supplier:edit"],
    )
    .await;
    let tok_b = app.login("sup_user_b", "pass1234").await;

    // 1) Auth: profile 排除全部敏感 sys_params，保留公开参数；multi.project.enabled=false 截断项目；改密使旧 token 立即失效
    let now = chrono::Utc::now().timestamp_millis();
    for (id, k, v) in [
        ("sp-1", "ai.apiKey", "sk-hidden-ai"),
        ("sp-2", "s3_secret", "s3-hidden-secret"),
        ("sp-3", "custom.secret", "custom-hidden"),
        ("sp-4", "db.password", "db-hidden-pwd"),
        ("sp-5", "multi.project.enabled", "false"),
    ] {
        sqlx::query(
            "INSERT OR REPLACE INTO sys_params (id, key, value, version, synced, deleted, created_at, updated_at) VALUES (?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(id)
        .bind(k)
        .bind(v)
        .bind(now)
        .bind(now)
        .execute(&app.store.pool)
        .await
        .unwrap();
    }

    // 多项目用户检查 multi.project.enabled=false
    app.seed_user_with_project("multi_u", "InitPass1", &pid_a, "role-multi", &["project:view"])
        .await;
    app.json_req(
        Method::POST,
        &format!("/api/projects/{}/members", pid_b),
        Some(&admin_token),
        None,
        Some(json!({ "userId": "u-multi_u", "roleCode": "MEMBER" })),
    )
    .await;
    let multi_tok_v1 = app.login("multi_u", "InitPass1").await;
    let (st, prof_m) = app
        .json_req(Method::GET, "/api/auth/profile", Some(&multi_tok_v1), None, None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let pd = assert_ok_envelope(&prof_m);
    let prof_str = serde_json::to_string(pd).unwrap();
    for secret_val in ["sk-hidden-ai", "s3-hidden-secret", "custom-hidden", "db-hidden-pwd"] {
        assert!(!prof_str.contains(secret_val), "profile leaked secret: {}", secret_val);
    }
    assert_eq!(pd["params"]["multi.project.enabled"], "false");
    assert_eq!(
        pd["projects"].as_array().unwrap().len(),
        1,
        "multi.project.enabled=false should slice non-super-admin projects to 1"
    );

    // 修改密码校验：错误旧密码 -> 403；弱密码 -> 400；成功改密 -> 旧 token 立即 401，新密码可登录
    let (st_bad_old, _) = app
        .json_req(
            Method::POST,
            "/api/auth/password",
            Some(&multi_tok_v1),
            None,
            Some(json!({ "oldPassword": "WrongOld1", "newPassword": "NewPass22" })),
        )
        .await;
    assert_eq!(st_bad_old, StatusCode::FORBIDDEN);

    for weak in ["short1", "onlyletters", "12345678"] {
        let (st_weak, _) = app
            .json_req(
                Method::POST,
                "/api/auth/password",
                Some(&multi_tok_v1),
                None,
                Some(json!({ "oldPassword": "InitPass1", "newPassword": weak })),
            )
            .await;
        assert_eq!(st_weak, StatusCode::BAD_REQUEST, "weak password {} should be rejected", weak);
    }

    let (st_ok_pwd, _) = app
        .json_req(
            Method::POST,
            "/api/auth/password",
            Some(&multi_tok_v1),
            None,
            Some(json!({ "oldPassword": "InitPass1", "newPassword": "NewPass22" })),
        )
        .await;
    assert_eq!(st_ok_pwd, StatusCode::OK);

    // 旧 token 因 tokenVersion 自增必须立即失效 -> 401
    let (st_stale_tok, _) = app
        .json_req(Method::GET, "/api/auth/profile", Some(&multi_tok_v1), None, None)
        .await;
    assert_eq!(
        st_stale_tok,
        StatusCode::UNAUTHORIZED,
        "old JWT must be invalidated after password change"
    );

    // 旧密码登录失败，新密码登录成功
    let (st_old_login, _) = app
        .json_req(
            Method::POST,
            "/api/auth/login",
            None,
            None,
            Some(json!({ "username": "multi_u", "password": "InitPass1" })),
        )
        .await;
    assert_eq!(st_old_login, StatusCode::UNAUTHORIZED);
    let multi_tok_v2 = app.login("multi_u", "NewPass22").await;
    let (st_v2, _) = app
        .json_req(Method::GET, "/api/auth/profile", Some(&multi_tok_v2), None, None)
        .await;
    assert_eq!(st_v2, StatusCode::OK);

    // 停用用户口令顺序防枚举：错密码报"用户名或密码错误"，对密码报"账号已停用"
    sqlx::query("UPDATE users SET status = 0 WHERE username = 'multi_u'")
        .execute(&app.store.pool)
        .await
        .unwrap();
    let (st_dis_bad, r_dis_bad) = app
        .json_req(
            Method::POST,
            "/api/auth/login",
            None,
            None,
            Some(json!({ "username": "multi_u", "password": "WrongPassword99" })),
        )
        .await;
    assert_eq!(st_dis_bad, StatusCode::UNAUTHORIZED);
    assert_eq!(r_dis_bad["message"], "用户名或密码错误");
    let (st_dis_ok, r_dis_ok) = app
        .json_req(
            Method::POST,
            "/api/auth/login",
            None,
            None,
            Some(json!({ "username": "multi_u", "password": "NewPass22" })),
        )
        .await;
    assert_eq!(st_dis_ok, StatusCode::UNAUTHORIZED);
    assert_eq!(r_dis_ok["message"], "账号已停用");

    // 2) supplier.share.scope: GLOBAL vs PROJECT
    // GLOBAL 下创建供应商（project_id = null），PROJECT A & B 均可见
    let (st, sg) = app
        .json_req(
            Method::POST,
            "/api/suppliers",
            Some(&admin_token),
            Some(&pid_a),
            Some(json!({ "name": "全局共享供应商" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let sg_id = assert_ok_envelope(&sg)["id"].as_str().unwrap().to_string();
    assert!(assert_ok_envelope(&sg)["projectId"].is_null());

    // 切换为 PROJECT 隔离模式
    sqlx::query(
        "INSERT OR REPLACE INTO sys_params (id, key, value, version, synced, deleted, created_at, updated_at) VALUES ('sp-sup-scope', 'supplier.share.scope', 'PROJECT', 0, 0, 0, ?, ?)",
    )
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    let (st, sa) = app
        .json_req(
            Method::POST,
            "/api/suppliers",
            Some(&admin_token),
            Some(&pid_a),
            Some(json!({ "name": "项目A私有供应商" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let sa_id = assert_ok_envelope(&sa)["id"].as_str().unwrap().to_string();
    assert_eq!(assert_ok_envelope(&sa)["projectId"], pid_a);

    // PROJECT 模式下：项目 B 用户看不到项目 A 私有供应商（GET detail -> 404）
    let (st_get_b, _) = app
        .json_req(
            Method::GET,
            &format!("/api/suppliers/{}", sa_id),
            Some(&tok_b),
            Some(&pid_b),
            None,
        )
        .await;
    assert_eq!(st_get_b, StatusCode::NOT_FOUND);

    // PROJECT 模式下：项目 B 列表 / options 均不应包含项目 A 私有供应商
    let (st_list_b, list_b) = app
        .json_req(Method::GET, "/api/suppliers", Some(&tok_b), Some(&pid_b), None)
        .await;
    assert_eq!(st_list_b, StatusCode::OK);
    assert!(
        !assert_ok_envelope(&list_b)["list"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == sa_id),
        "PROJECT scope leaked project A supplier in list"
    );

    // PROJECT 模式下：未传 projectId 必须 fail-closed 返回 400 (1412)（对齐 NestJS sharedScopeWhere）
    let (st_no_pid, no_pid_res) = app
        .json_req(Method::GET, "/api/suppliers", Some(&tok_b), None, None)
        .await;
    assert_eq!(
        st_no_pid,
        StatusCode::BAD_REQUEST,
        "PROJECT scope without projectId must fail-closed 400, got {}: {:?}",
        st_no_pid,
        no_pid_res
    );

    // PROJECT 模式下：项目 B 用户绝不能修改 / 启停 / 删除项目 A 的私有供应商
    let (st_put_idor, put_idor_res) = app
        .json_req(
            Method::PUT,
            &format!("/api/suppliers/{}", sa_id),
            Some(&tok_b),
            Some(&pid_b),
            Some(json!({ "name": "被B篡改的A供应商" })),
        )
        .await;
    assert_eq!(
        st_put_idor,
        StatusCode::NOT_FOUND,
        "PROJECT scope IDOR: project B updated project A supplier! {:?}",
        put_idor_res
    );

    let (st_del_idor, _) = app
        .json_req(
            Method::DELETE,
            &format!("/api/suppliers/{}", sa_id),
            Some(&tok_b),
            Some(&pid_b),
            None,
        )
        .await;
    assert_eq!(
        st_del_idor,
        StatusCode::NOT_FOUND,
        "PROJECT scope IDOR: project B deleted project A supplier!"
    );

    // PROJECT 模式下严格按 project_id 隔离，不包含 project_id IS NULL 的全局供应商（GET -> 404）
    let (st_sg_proj, _) = app
        .json_req(
            Method::GET,
            &format!("/api/suppliers/{}", sg_id),
            Some(&admin_token),
            Some(&pid_a),
            None,
        )
        .await;
    assert_eq!(st_sg_proj, StatusCode::NOT_FOUND);

    // 验证恢复 GLOBAL 后全局共享供应商仍存在且可见
    sqlx::query(
        "INSERT OR REPLACE INTO sys_params (id, key, value, version, synced, deleted, created_at, updated_at) VALUES ('sp-sup-scope', 'supplier.share.scope', 'GLOBAL', 1, 0, 0, ?, ?)",
    )
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();
    let (st_sg, _) = app
        .json_req(
            Method::GET,
            &format!("/api/suppliers/{}", sg_id),
            Some(&admin_token),
            Some(&pid_a),
            None,
        )
        .await;
    assert_eq!(st_sg, StatusCode::OK);
}

#[tokio::test]
async fn test_13_procurement_stage_gating_and_100w_threshold() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";

    // 1) preMeetingRequired 100 万（1,000,000 元）精确边界
    // 999,999.99 -> false
    let (st, t_under) = app
        .json_req(
            Method::POST,
            "/api/procurement-tasks",
            Some(&token),
            Some(pid),
            Some(json!({ "type": "SINGLE", "content": "低于100万测试" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let tid_under = assert_ok_envelope(&t_under)["id"].as_str().unwrap().to_string();

    let (st, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/total-list", tid_under),
            Some(&token),
            Some(pid),
            Some(json!({
                "items": [{ "materialBaseId": "mb-u", "materialName": "钢材", "unit": "吨", "qty": 1.0, "planPrice": 999999.99 }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (_, d_under) = app
        .json_req(
            Method::GET,
            &format!("/api/procurement-tasks/{}", tid_under),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(
        assert_ok_envelope(&d_under)["preMeetingRequired"],
        false,
        "999999.99 must NOT require pre-meeting"
    );

    // 1,000,000.00 -> true
    let (st, t_exact) = app
        .json_req(
            Method::POST,
            "/api/procurement-tasks",
            Some(&token),
            Some(pid),
            Some(json!({ "type": "SINGLE", "content": "恰好100万测试" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let tid_exact = assert_ok_envelope(&t_exact)["id"].as_str().unwrap().to_string();

    let (st, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/total-list", tid_exact),
            Some(&token),
            Some(pid),
            Some(json!({
                "items": [{ "materialBaseId": "mb-e", "materialName": "钢材", "unit": "吨", "qty": 100.0, "planPrice": 10000.0 }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (_, d_exact) = app
        .json_req(
            Method::GET,
            &format!("/api/procurement-tasks/{}", tid_exact),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(
        assert_ok_envelope(&d_exact)["preMeetingRequired"],
        true,
        "1,000,000.00 MUST require pre-meeting"
    );

    // FRAMEWORK 即使 >= 100 万也不触发采前会
    let (st, t_fw) = app
        .json_req(
            Method::POST,
            "/api/procurement-tasks",
            Some(&token),
            Some(pid),
            Some(json!({ "type": "FRAMEWORK", "content": "框架协议超100万" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let tid_fw = assert_ok_envelope(&t_fw)["id"].as_str().unwrap().to_string();
    let (st, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/total-list", tid_fw),
            Some(&token),
            Some(pid),
            Some(json!({
                "items": [{ "materialBaseId": "mb-f", "materialName": "水泥", "unit": "吨", "qty": 1000.0, "planPrice": 1500.0 }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (_, d_fw) = app
        .json_req(
            Method::GET,
            &format!("/api/procurement-tasks/{}", tid_fw),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(assert_ok_envelope(&d_fw)["preMeetingRequired"], false);

    // 2) total-list 校验：planPrice > marketPrice -> 400；qty < 0 -> 400
    let (st_bad_price, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/total-list", tid_under),
            Some(&token),
            Some(pid),
            Some(json!({
                "items": [{ "materialBaseId": "mb-p", "materialName": "水泥", "unit": "吨", "qty": 10.0, "marketPrice": 400.0, "planPrice": 450.0 }]
            })),
        )
        .await;
    assert_eq!(st_bad_price, StatusCode::BAD_REQUEST);

    let (st_neg_qty, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/total-list", tid_under),
            Some(&token),
            Some(pid),
            Some(json!({
                "items": [{ "materialBaseId": "mb-q", "materialName": "水泥", "unit": "吨", "qty": -1.0, "planPrice": 100.0 }]
            })),
        )
        .await;
    assert_eq!(st_neg_qty, StatusCode::BAD_REQUEST);

    // 3) 阶段门禁（Stage Gating）：未编清单不允许发布；未到达阶段不允许跨阶段保存；缺必填字段不允许发布
    let (st, t_empty) = app
        .json_req(
            Method::POST,
            "/api/procurement-tasks",
            Some(&token),
            Some(pid),
            Some(json!({ "type": "SINGLE", "content": "空清单门禁测试" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let tid_empty = assert_ok_envelope(&t_empty)["id"].as_str().unwrap().to_string();

    // 空总清单 publish 必须 400（NestJS assertPublishable）
    let (st_pub_empty, pub_empty_res) = app
        .json_req(
            Method::POST,
            &format!("/api/procurement-tasks/{}/publish", tid_empty),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        st_pub_empty,
        StatusCode::BAD_REQUEST,
        "publishing empty stage-0 task must fail 400, got {}: {:?}",
        st_pub_empty,
        pub_empty_res
    );

    // stage=0 时越级保存 notice / document / result-report 必须 400
    let (st_skip_notice, skip_notice_res) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/notice", tid_under),
            Some(&token),
            Some(pid),
            Some(json!({ "procurementNo": "N-1", "content": "越级保存公告" })),
        )
        .await;
    assert_eq!(
        st_skip_notice,
        StatusCode::BAD_REQUEST,
        "saving notice at stage 0 must fail 400, got {}: {:?}",
        st_skip_notice,
        skip_notice_res
    );

    // 发布 tid_under stage 0（总清单）后进入 NOTICE (stage=1)
    let (st, _) = app
        .json_req(
            Method::POST,
            &format!("/api/procurement-tasks/{}/publish", tid_under),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    // 总清单已冻结，再次修改 total-list -> 400
    let (st_frozen, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}/total-list", tid_under),
            Some(&token),
            Some(pid),
            Some(json!({ "items": [{ "materialBaseId": "mb-u", "qty": 2.0, "planPrice": 100.0 }] })),
        )
        .await;
    assert_eq!(st_frozen, StatusCode::BAD_REQUEST);

    // 已进入 NOTICE 后，PUT 基本信息必须被拒绝 400
    let (st_upd_after, upd_after_res) = app
        .json_req(
            Method::PUT,
            &format!("/api/procurement-tasks/{}", tid_under),
            Some(&token),
            Some(pid),
            Some(json!({ "content": "流程中改名" })),
        )
        .await;
    assert_eq!(
        st_upd_after,
        StatusCode::BAD_REQUEST,
        "updating basic info after stage 0 must fail 400, got {}: {:?}",
        st_upd_after,
        upd_after_res
    );

    // NOTICE 未保存必填项（procurementNo/procurementTime/content）直接 publish 必须 400
    let (st_pub_notice_empty, pub_notice_res) = app
        .json_req(
            Method::POST,
            &format!("/api/procurement-tasks/{}/publish", tid_under),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        st_pub_notice_empty,
        StatusCode::BAD_REQUEST,
        "publishing incomplete notice must fail 400, got {}: {:?}",
        st_pub_notice_empty,
        pub_notice_res
    );

    // 非末端模块删除回退 -> 400
    let (st_del_non_term, _) = app
        .json_req(
            Method::DELETE,
            &format!("/api/procurement-tasks/{}/modules/DOCUMENT", tid_under),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st_del_non_term, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_14_archive_zip_integrity_and_labor_xss_and_cost_rounding() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";

    // 1) Archive: 路径穿越拒绝 + scope 过滤 + 重复文件名不损坏 ZIP
    let signed_bytes = b"Signed-PDF-Bytes-123456";
    let (st, up1) = app
        .multipart_req(
            "/api/files/upload",
            Some(&token),
            Some(pid),
            "files",
            "dup.txt",
            "text/plain",
            signed_bytes,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let fkey1 = assert_ok_envelope(&up1)[0]["key"].as_str().unwrap().to_string();

    let (st, up2) = app
        .multipart_req(
            "/api/files/upload",
            Some(&token),
            Some(pid),
            "files",
            "dup.txt",
            "text/plain",
            b"second-file-bytes",
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let _fkey2 = assert_ok_envelope(&up2)[0]["key"].as_str().unwrap().to_string();

    let (st, c_res) = app
        .json_req(
            Method::POST,
            "/api/contracts",
            Some(&token),
            Some(pid),
            Some(json!({ "contractCode": "ARC-SCOPE-1", "name": "归档范围测试合同", "contractAmount": 50000 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let cid = assert_ok_envelope(&c_res)["id"].as_str().unwrap().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    sqlx::query("UPDATE contracts SET signed_file_path = ?, signed_file_name = 'signed.txt', archived_at = ? WHERE id = ?")
        .bind(&fkey1)
        .bind(now)
        .bind(&cid)
        .execute(&app.store.pool)
        .await
        .unwrap();

    // 路径穿越请求不得返回 200
    for bad in ["../../Cargo.toml", "../secret", "nonexistent.txt"] {
        let (st_f, _, _) = app
            .call_raw(
                Method::GET,
                &format!("/api/archive/file?path={}", bad),
                Some(&token),
                Some(pid),
                &[],
                Body::empty(),
            )
            .await;
        assert!(
            st_f == StatusCode::NOT_FOUND || st_f == StatusCode::BAD_REQUEST,
            "archive/file {} should fail, got {}",
            bad,
            st_f
        );
    }

    // scope=CONTRACT 仅打包合同相关文件 + 归档清单.xlsx
    let (st, _, scoped_zip) = app
        .call_raw(
            Method::GET,
            "/api/archive/download?scope=CONTRACT",
            Some(&token),
            Some(pid),
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let entries = read_zip_entries(&scoped_zip).expect("scoped archive ZIP must parse");
    assert!(entries.iter().any(|(n, _)| n.ends_with("归档清单.xlsx")));
    assert!(entries.iter().any(|(n, d)| n.ends_with("signed.txt") && d == signed_bytes));
    assert!(!entries.iter().any(|(n, _)| n.contains("12.项目附件")));

    // 全量 ZIP（含重复文件名）仍可合法解析
    let (st, _, full_zip) = app
        .call_raw(
            Method::GET,
            "/api/archive/download",
            Some(&token),
            Some(pid),
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let full_entries = read_zip_entries(&full_zip).expect("full archive ZIP must parse");
    assert!(full_entries.len() >= 5);

    // 2) Labor: HTML 原始响应绕过 JSON 信封 + XSS 转义 + letter-filename 安全清洗
    let xss_sub = "<script>alert('xss')</script>/\\:*?\"<>|分包";
    let (st, l_xss) = app
        .json_req(
            Method::POST,
            "/api/labor/auth-ledger",
            Some(&token),
            Some(pid),
            Some(json!({
                "subcontractorName": xss_sub,
                "legalPerson": "\"><img src=x onerror=alert(1)>",
                "authorizedPerson": "李四<svg onload=alert(2)>",
                "authorizedPersonIdNo": "310101199001010011",
                "projectName": "<b>测试项目</b>",
                "subcontractContent": "钢筋<script>x</script>"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let lid_xss = assert_ok_envelope(&l_xss)["id"].as_str().unwrap().to_string();

    let (st, hdrs, raw_html) = app
        .call_raw(
            Method::GET,
            &format!("/api/labor/auth-ledger/{}/letter", lid_xss),
            Some(&token),
            Some(pid),
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(hdrs
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .contains("text/html"));
    let html_s = String::from_utf8_lossy(&raw_html);
    assert!(html_s.starts_with("<!DOCTYPE html>"), "letter must bypass JSON envelope");
    assert!(!html_s.contains("<script>"), "XSS <script> was not escaped in letter HTML");
    assert!(!html_s.contains("<img src=x"), "XSS <img> was not escaped in letter HTML");
    assert!(!html_s.contains("<svg onload"), "XSS <svg> was not escaped in letter HTML");
    assert!(html_s.contains("&lt;script&gt;"));

    // POST /preview 也必须返回原始 HTML 且转义 XSS
    let (st_p, hdrs_p, prev_html) = app
        .call_raw(
            Method::POST,
            "/api/labor/auth-ledger/preview",
            Some(&token),
            Some(pid),
            &[("content-type", "application/json")],
            Body::from(
                serde_json::to_vec(&json!({
                    "subcontractorName": "<script>alert(9)</script>",
                    "authorizedPerson": "王五"
                }))
                .unwrap(),
            ),
        )
        .await;
    assert_eq!(st_p, StatusCode::OK);
    assert!(hdrs_p
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .contains("text/html"));
    let prev_s = String::from_utf8_lossy(&prev_html);
    assert!(prev_s.starts_with("<!DOCTYPE html>"));
    assert!(!prev_s.contains("<script>alert(9)</script>"));

    // letter-filename 不得保留路径分隔符 / \ : * ? " < > |
    let (st_fn, fn_res) = app
        .json_req(
            Method::GET,
            &format!("/api/labor/auth-ledger/{}/letter-filename", lid_xss),
            Some(&token),
            Some(pid),
            None,
        )
        .await;
    assert_eq!(st_fn, StatusCode::OK);
    let fname = assert_ok_envelope(&fn_res)["fileName"].as_str().unwrap();
    assert!(
        !fname.contains('/') && !fname.contains('\\') && !fname.contains('<') && !fname.contains('>'),
        "letter-filename contains unsafe filename chars: {}",
        fname
    );

    // 3) Cost: 月度盈亏快照精度（saveRate 为比率 round4(q/t) 而非 *100、actualUseQty 扣减 returnQty、不可变列 400、手填字段保留）
    sqlx::query(
        "INSERT OR IGNORE INTO subcontractors (id, project_id, name, status, version, synced, deleted, created_at, updated_at)
         VALUES ('sub-cost-1', ?, '精度核算劳务队', 1, 0, 0, 0, ?, ?)",
    )
    .bind(pid)
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    // 插入收领单与明细：receivedQty=100, price_before_tax=100 (total=10000)
    sqlx::query(
        "INSERT INTO receipt_orders (id, project_id, order_no, subcontractor_id, receiving_unit_type, receiving_unit_id, status, version, synced, deleted, created_at, updated_at)
         VALUES ('ro-cost-1', ?, 'RO-COST-1', 'sub-cost-1', 'SUBCONTRACTOR', 'sub-cost-1', 'CONFIRMED', 0, 0, 0, ?, ?)",
    )
    .bind(pid)
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO receipt_order_details (id, order_id, material_name, spec_model, unit, received_qty, price_before_tax, price_with_tax, total_price, created_at, updated_at)
         VALUES ('rod-cost-1', 'ro-cost-1', '盘扣架', 'Φ48', '吨', 100.0, 100.0, 113.0, 11300.0, ?, ?)",
    )
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    // 负向用例：供货方虽为 sub-cost-1，但收货方为 PROJECT（非 SUBCONTRACTOR），必须排除出劳务领用统计
    sqlx::query(
        "INSERT INTO receipt_orders (id, project_id, order_no, subcontractor_id, receiving_unit_type, receiving_unit_id, status, version, synced, deleted, created_at, updated_at)
         VALUES ('ro-supply-excluded', ?, 'RO-SUP-EXCL', 'sub-cost-1', 'PROJECT', ?, 'CONFIRMED', 0, 0, 0, ?, ?)",
    )
    .bind(pid)
    .bind(pid)
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO receipt_order_details (id, order_id, material_name, spec_model, unit, received_qty, price_before_tax, price_with_tax, total_price, created_at, updated_at)
         VALUES ('rod-supply-excluded', 'ro-supply-excluded', '盘扣架', 'Φ48', '吨', 999.0, 100.0, 113.0, 112887.0, ?, ?)",
    )
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    let (st, lrd) = app
        .json_req(
            Method::POST,
            "/api/cost/labor-receiving/docs",
            Some(&token),
            Some(pid),
            Some(json!({ "subcontractorId": "sub-cost-1", "period": "2026-05" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create lrd: {:?}", lrd);
    let lrd_id = assert_ok_envelope(&lrd)["id"].as_str().unwrap().to_string();

    // 缺少 version 更新 LRD 必须返回 409
    let (st_lrd_nover, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/cost/labor-receiving/docs/{}", lrd_id),
            Some(&token),
            Some(pid),
            Some(json!({ "remark": "missing version" })),
        )
        .await;
    assert_eq!(st_lrd_nover, StatusCode::CONFLICT, "missing version on LRD update must return 409");

    // 更新明细：designQtyCum=80, lossRate=5 (theoryUse = 80*1.05 = 84), returnQty=10, stockTakeQty=5
    // 按 NestJS 口径: netQty = 100 - 10 = 90; actualUse = 90 - 5 = 85; saveOver = 85 - 84 = 1; saveRate = round4(1/84) = 0.0119
    let (st, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/cost/labor-receiving/docs/{}", lrd_id),
            Some(&token),
            Some(pid),
            Some(json!({
                "version": 0,
                "details": [{
                    "materialName": "盘扣架",
                    "spec": "Φ48",
                    "unit": "吨",
                    "designQtyCum": 80.0,
                    "lossRate": 5.0,
                    "returnQty": 10.0,
                    "stockTakeQty": 5.0
                }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, mpl_res) = app
        .json_req(
            Method::POST,
            "/api/cost/monthly-profit-loss",
            Some(&token),
            Some(pid),
            Some(json!({ "period": "2026-05" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create mpl: {:?}", mpl_res);
    let mpl_data = assert_ok_envelope(&mpl_res);
    let mpl_id = mpl_data["id"].as_str().unwrap().to_string();
    let det = &mpl_data["details"].as_array().unwrap()[0];
    let det_id = det["id"].as_str().unwrap().to_string();
    assert_eq!(det["entryQty"].as_f64(), Some(90.0), "supply-side receipt (999) must be excluded: {:?}", det);
    assert_eq!(det["unitPrice"].as_f64(), Some(100.0), "unitPrice must use price_before_tax (100.0), not price_with_tax (113.0): {:?}", det);
    assert_eq!(det["theoryUseQty"].as_f64(), Some(84.0));
    assert_eq!(det["actualUseQty"].as_f64(), Some(85.0), "actualUseQty must subtract returnQty (10) & stockQty (5): {:?}", det);
    assert_eq!(det["saveOverQty"].as_f64(), Some(1.0));
    assert_eq!(det["saveOverAmount"].as_f64(), Some(100.0));
    assert_eq!(
        det["saveRate"].as_f64(),
        Some(0.0119),
        "saveRate must match NestJS round4(saveOverQty / theoryUseQty) = 0.0119, got {:?}",
        det["saveRate"]
    );

    // 校验 10 个快照列全部不可手改（均返回 400）
    for field in [
        "unitPrice",
        "entryQty",
        "designQty",
        "lossRate",
        "theoryUseQty",
        "actualUseQty",
        "stockQty",
        "saveOverQty",
        "saveOverAmount",
        "saveRate",
    ] {
        let (st_imm, _) = app
            .json_req(
                Method::PUT,
                &format!("/api/cost/monthly-profit-loss/{}", mpl_id),
                Some(&token),
                Some(pid),
                Some(json!({ "version": 0, "details": [{ "id": det_id, field: 123.45 }] })),
            )
            .await;
        assert_eq!(st_imm, StatusCode::BAD_REQUEST, "field {} must be immutable", field);
    }

    // 过期 version 更新 MPL 必须返回 409
    let (st_stale, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/cost/monthly-profit-loss/{}", mpl_id),
            Some(&token),
            Some(pid),
            Some(json!({ "version": 999, "remark": "stale" })),
        )
        .await;
    assert_eq!(st_stale, StatusCode::CONFLICT);

    // 仅改手填列 owner / deductAmount / remark -> 成功，且 re-snapshot 保留手填值
    let (st_manual, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/cost/monthly-profit-loss/{}", mpl_id),
            Some(&token),
            Some(pid),
            Some(json!({
                "version": 0,
                "details": [{ "id": det_id, "owner": "张经理", "deductAmount": 120.567, "remark": "超耗扣款" }]
            })),
        )
        .await;
    assert_eq!(st_manual, StatusCode::OK);

    let (st_re, re_data) = app
        .json_req(
            Method::POST,
            &format!("/api/cost/monthly-profit-loss/{}/re-snapshot", mpl_id),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_re, StatusCode::OK);
    let re_det = &assert_ok_envelope(&re_data)["details"].as_array().unwrap()[0];
    assert_eq!(re_det["owner"], "张经理");
    assert_eq!(re_det["deductAmount"].as_f64(), Some(120.57));
    assert_eq!(re_det["remark"], "超耗扣款");
}

#[tokio::test]
async fn test_15_offline_concurrency_claims_ttl_and_s3_soft_delete() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";

    // 1) 并发同 idempotencyKey 重放 -> 不得 500，不重复写
    let cid_con = "offline-con-1";
    let body_con = json!({
        "intents": [{
            "idempotencyKey": "idem-concurrent-same-key",
            "entityType": "Contract",
            "entityId": cid_con,
            "op": "CREATE",
            "payload": { "name": "并发幂等合同", "contractAmount": 10000.0 }
        }]
    });
    let (r1, r2) = tokio::join!(
        app.json_req(Method::POST, "/api/offline/intents", Some(&token), Some(pid), Some(body_con.clone())),
        app.json_req(Method::POST, "/api/offline/intents", Some(&token), Some(pid), Some(body_con))
    );
    assert_eq!(r1.0, StatusCode::OK, "concurrent replay 1 failed: {:?}", r1.1);
    assert_eq!(r2.0, StatusCode::OK, "concurrent replay 2 failed: {:?}", r2.1);
    assert_eq!(assert_ok_envelope(&r1.1)["results"][0]["status"], "APPLIED");
    assert_eq!(assert_ok_envelope(&r2.1)["results"][0]["status"], "APPLIED");

    // 2) dependsOn 未满足 -> SUPERSEDED；已归档合同离线改写 -> CONFLICT(ARCHIVED) + defaultPick=0(PICK_MANUAL)
    let (st, dep_res) = app
        .json_req(
            Method::POST,
            "/api/offline/intents",
            Some(&token),
            Some(pid),
            Some(json!({
                "intents": [{
                    "idempotencyKey": "idem-dep-missing",
                    "entityType": "Contract",
                    "entityId": cid_con,
                    "op": "UPDATE",
                    "baseVersion": 0,
                    "dependsOn": "non-existent-dep-key",
                    "payload": { "name": "依赖失败改名" }
                }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&dep_res)["results"][0]["status"], "SUPERSEDED");

    let now = chrono::Utc::now().timestamp_millis();
    sqlx::query("UPDATE contracts SET archived_at = ? WHERE id = ?")
        .bind(now)
        .bind(cid_con)
        .execute(&app.store.pool)
        .await
        .unwrap();
    let (st, arch_res) = app
        .json_req(
            Method::POST,
            "/api/offline/intents",
            Some(&token),
            Some(pid),
            Some(json!({
                "intents": [{
                    "idempotencyKey": "idem-archived-conflict",
                    "entityType": "Contract",
                    "entityId": cid_con,
                    "op": "UPDATE",
                    "baseVersion": 0,
                    "clockSkewKnown": true,
                    "clientAt": now,
                    "payload": { "name": "归档后离线修改" }
                }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let r0 = &assert_ok_envelope(&arch_res)["results"][0];
    assert_eq!(r0["status"], "CONFLICT");
    assert_eq!(r0["conflictType"], "ARCHIVED");
    assert_eq!(r0["defaultPick"].as_i64(), Some(cms_offline::PICK_MANUAL as i64));

    // 3) EditClaim 过期接管 + 他人续期/释放 409 + purge-expired
    app.seed_user_with_project("bob_claim", "pass1234", pid, "role-claim-b", &[])
        .await;
    let bob_tok = app.login("bob_claim", "pass1234").await;

    let (st, cl1) = app
        .json_req(
            Method::POST,
            "/api/claims",
            Some(&token),
            Some(pid),
            Some(json!({ "entityType": "Contract", "entityId": "claim-ttl-target" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let cl1_id = assert_ok_envelope(&cl1)["id"].as_str().unwrap().to_string();

    // 他人心跳续期 & 释放均应返回 409
    let (st_hb_409, _) = app
        .json_req(
            Method::POST,
            "/api/claims/heartbeat",
            Some(&bob_tok),
            Some(pid),
            Some(json!({ "entityType": "Contract", "entityId": "claim-ttl-target" })),
        )
        .await;
    assert_eq!(st_hb_409, StatusCode::CONFLICT);
    let (st_rel_409, _) = app
        .json_req(
            Method::POST,
            "/api/claims/release",
            Some(&bob_tok),
            Some(pid),
            Some(json!({ "entityType": "Contract", "entityId": "claim-ttl-target" })),
        )
        .await;
    assert_eq!(st_rel_409, StatusCode::CONFLICT);

    // 模拟租约过期 -> Bob 可直接接管（TAKEN_OVER）；另一条过期锁可被 purge-expired 清理且保留活跃锁
    sqlx::query("UPDATE edit_claims SET expires_at = ? WHERE id = ?")
        .bind(now - 10_000)
        .bind(&cl1_id)
        .execute(&app.store.pool)
        .await
        .unwrap();
    let (st_take, take_res) = app
        .json_req(
            Method::POST,
            "/api/claims",
            Some(&bob_tok),
            Some(pid),
            Some(json!({ "entityType": "Contract", "entityId": "claim-ttl-target" })),
        )
        .await;
    assert_eq!(st_take, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&take_res)["action"], "TAKEN_OVER");

    // 制造一条已过期锁用于验证 purge-expired
    sqlx::query(
        "INSERT INTO edit_claims (id, project_id, entity_type, entity_id, holder_user_id, claimed_at, last_heartbeat_at, expires_at)
         VALUES ('expired-claim-1', ?, 'Contract', 'expired-target', 'local-admin', ?, ?, ?)",
    )
    .bind(pid)
    .bind(now - 60_000)
    .bind(now - 60_000)
    .bind(now - 1_000)
    .execute(&app.store.pool)
    .await
    .unwrap();
    let (st_purge, purge_res) = app
        .json_req(Method::POST, "/api/claims/purge-expired", Some(&token), Some(pid), Some(json!({})))
        .await;
    assert_eq!(st_purge, StatusCode::OK);
    assert!(assert_ok_envelope(&purge_res)["purged"].as_i64().unwrap() >= 1);
    let bob_still_alive: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM edit_claims WHERE entity_id = 'claim-ttl-target'")
        .fetch_one(&app.store.pool)
        .await
        .unwrap();
    assert_eq!(bob_still_alive.0, 1);

    // 4) S3 同步软删除跨端传播（Store A 创建 -> sync -> Store B 激活数>=1 -> Store A 删除 -> sync -> Store B 激活数归零）
    let (addr, _s3) = spawn_mock_s3().await;
    let s3_cfg = S3Config {
        endpoint: format!("http://{}", addr),
        region: "us-east-1".into(),
        bucket: "cms-b4-softdel".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        force_path_style: true,
        prefix: "softdel-test".into(),
    };
    let app_a = TestApp::new().await;
    let tok_a = app_a.login("admin", "admin123").await;
    let dir_b = std::env::temp_dir().join(format!("cms-s3-softdel-b-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir_b).unwrap();
    let store_a = app_a.store.clone();
    let store_b = LocalStore::open_in_memory(&dir_b).await.unwrap();
    store_a.save_s3_config(&s3_cfg).await.unwrap();
    store_b.save_s3_config(&s3_cfg).await.unwrap();

    // 在 Store A 创建代表性 Batch 4 实体
    let (_, ptpl) = app_a
        .json_req(Method::POST, "/api/procurement-templates", Some(&tok_a), Some(pid), Some(json!({ "moduleType": "NOTICE", "templateName": "DelTpl", "content": "C" })))
        .await;
    let ptpl_id = assert_ok_envelope(&ptpl)["id"].as_str().unwrap().to_string();

    let (_, ptask) = app_a
        .json_req(Method::POST, "/api/procurement-tasks", Some(&tok_a), Some(pid), Some(json!({ "type": "SINGLE", "content": "DelTask" })))
        .await;
    let ptask_id = assert_ok_envelope(&ptask)["id"].as_str().unwrap().to_string();

    let (_, ctpl) = app_a
        .json_req(Method::POST, "/api/templates", Some(&tok_a), Some(pid), Some(json!({ "name": "DelCTpl", "categoryCode": "PURCHASE", "content": "x" })))
        .await;
    let ctpl_id = assert_ok_envelope(&ctpl)["id"].as_str().unwrap().to_string();

    let (_, clause) = app_a
        .json_req(Method::POST, "/api/templates/clauses", Some(&tok_a), Some(pid), Some(json!({ "title": "DelClause", "content": "y" })))
        .await;
    let clause_id = assert_ok_envelope(&clause)["id"].as_str().unwrap().to_string();

    let (_, asset) = app_a
        .json_req(Method::POST, "/api/assets", Some(&tok_a), Some(pid), Some(json!({ "name": "DelAsset", "originalValue": 100.0 })))
        .await;
    let asset_id = assert_ok_envelope(&asset)["id"].as_str().unwrap().to_string();

    let (_, labor) = app_a
        .json_req(Method::POST, "/api/labor/auth-ledger", Some(&tok_a), Some(pid), Some(json!({ "subcontractorName": "DelLabor" })))
        .await;
    let labor_id = assert_ok_envelope(&labor)["id"].as_str().unwrap().to_string();

    let (_, sup) = app_a
        .json_req(Method::POST, "/api/suppliers", Some(&tok_a), Some(pid), Some(json!({ "name": "DelSupplier" })))
        .await;
    let sup_id = assert_ok_envelope(&sup)["id"].as_str().unwrap().to_string();

    run_sync(&store_a).await.unwrap();
    run_sync(&store_b).await.unwrap();

    // 在 Store A 全部删除
    for ep in [
        format!("/api/procurement-templates/{}", ptpl_id),
        format!("/api/procurement-tasks/{}", ptask_id),
        format!("/api/templates/{}", ctpl_id),
        format!("/api/templates/clauses/{}", clause_id),
        format!("/api/assets/{}", asset_id),
        format!("/api/labor/auth-ledger/{}", labor_id),
        format!("/api/suppliers/{}", sup_id),
    ] {
        let (st, _) = app_a.json_req(Method::DELETE, &ep, Some(&tok_a), Some(pid), None).await;
        assert_eq!(st, StatusCode::OK, "delete {} failed", ep);
    }

    run_sync(&store_a).await.unwrap();
    run_sync(&store_b).await.unwrap();

    let reg = SyncRegistry::default_registry();
    for kind in [
        SyncEntityKind::ProcurementTemplate,
        SyncEntityKind::ProcurementTask,
        SyncEntityKind::ContractTemplate,
        SyncEntityKind::Clause,
        SyncEntityKind::AssetLedger,
        SyncEntityKind::LaborAuthLedger,
        SyncEntityKind::Supplier,
    ] {
        let cnt = reg.get(kind.as_str()).unwrap().count_active(&store_b).await.unwrap();
        assert_eq!(cnt, 0, "Store B did not propagate soft-delete for {}", kind.as_str());
    }

    let _ = std::fs::remove_dir_all(&dir_b);
}

#[tokio::test]
async fn test_16_auth_cookie_secure_and_password_throttle() {
    let app = TestApp::new().await;

    // 1) CMS_COOKIE_SECURE = true / false / auto
    {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = std::env::var("CMS_COOKIE_SECURE").ok();

        std::env::set_var("CMS_COOKIE_SECURE", "true");
        let (st, hdrs, _) = app
            .call_raw(
                Method::POST,
                "/api/auth/login",
                None,
                None,
                &[("content-type", "application/json")],
                Body::from(serde_json::to_vec(&json!({ "username": "admin", "password": "admin123" })).unwrap()),
            )
            .await;
        assert_eq!(st, StatusCode::OK);
        let sc = hdrs.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        assert!(sc.contains("; Secure"), "CMS_COOKIE_SECURE=true must set Secure: {}", sc);

        std::env::set_var("CMS_COOKIE_SECURE", "false");
        let (st, hdrs, _) = app
            .call_raw(
                Method::POST,
                "/api/auth/login",
                None,
                None,
                &[
                    ("content-type", "application/json"),
                    ("x-forwarded-proto", "https"),
                ],
                Body::from(serde_json::to_vec(&json!({ "username": "admin", "password": "admin123" })).unwrap()),
            )
            .await;
        assert_eq!(st, StatusCode::OK);
        let sc = hdrs.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        assert!(!sc.contains("; Secure"), "CMS_COOKIE_SECURE=false must omit Secure: {}", sc);

        std::env::set_var("CMS_COOKIE_SECURE", "auto");
        let (st, hdrs_http, _) = app
            .call_raw(
                Method::POST,
                "/api/auth/login",
                None,
                None,
                &[("content-type", "application/json")],
                Body::from(serde_json::to_vec(&json!({ "username": "admin", "password": "admin123" })).unwrap()),
            )
            .await;
        assert_eq!(st, StatusCode::OK);
        let sc_http = hdrs_http.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        assert!(!sc_http.contains("; Secure"), "auto over HTTP must omit Secure: {}", sc_http);

        let (st, hdrs_https, _) = app
            .call_raw(
                Method::POST,
                "/api/auth/login",
                None,
                None,
                &[
                    ("content-type", "application/json"),
                    ("x-forwarded-proto", "https"),
                ],
                Body::from(serde_json::to_vec(&json!({ "username": "admin", "password": "admin123" })).unwrap()),
            )
            .await;
        assert_eq!(st, StatusCode::OK);
        let sc_https = hdrs_https.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        assert!(sc_https.contains("; Secure"), "auto over XFP=https must set Secure: {}", sc_https);

        match prev {
            Some(v) => std::env::set_var("CMS_COOKIE_SECURE", v),
            None => std::env::remove_var("CMS_COOKIE_SECURE"),
        }
    }

    let token = app.login("admin", "admin123").await;
    // 2) file-session sets HttpOnly cms_token cookie; logout clears it
    let (st_fs, hdrs_fs, _) = app
        .call_raw(Method::GET, "/api/auth/file-session", Some(&token), None, &[], Body::empty())
        .await;
    assert_eq!(st_fs, StatusCode::OK);
    let sc_fs = hdrs_fs.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(sc_fs.contains("cms_token=") && sc_fs.contains("HttpOnly"), "{}", sc_fs);

    let (st_lo, hdrs_lo, _) = app
        .call_raw(Method::POST, "/api/auth/logout", Some(&token), None, &[], Body::empty())
        .await;
    assert_eq!(st_lo, StatusCode::OK);
    let sc_lo = hdrs_lo.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(sc_lo.contains("Max-Age=0"), "logout must clear cookie: {}", sc_lo);

    // 3) change_password throttle after 5 wrong old passwords -> 429
    app.seed_user_with_project("pwd_thr_u", "InitPass1", "local-default-project", "role-pwd-thr", &[])
        .await;
    let tok_pwd = app.login("pwd_thr_u", "InitPass1").await;
    for _ in 0..5 {
        let (st, _) = app
            .json_req(
                Method::POST,
                "/api/auth/password",
                Some(&tok_pwd),
                None,
                Some(json!({ "oldPassword": "WrongOldPassword1", "newPassword": "NewPass99" })),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
    }
    let (st_429, _) = app
        .json_req(
            Method::POST,
            "/api/auth/password",
            Some(&tok_pwd),
            None,
            Some(json!({ "oldPassword": "WrongOldPassword1", "newPassword": "NewPass99" })),
        )
        .await;
    assert_eq!(st_429, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn test_17_project_delete_guards_and_supplier_fk_and_legacy_status() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let now = chrono::Utc::now().timestamp_millis();

    // 1) Project codeAbbr / branchCompanyAbbr validation
    let (st_bad_abbr, _) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&token),
            None,
            Some(json!({ "code": "P-BAD-1", "name": "BadAbbr", "codeAbbr": "lower1" })),
        )
        .await;
    assert_eq!(st_bad_abbr, StatusCode::BAD_REQUEST);

    let (st_bad_branch, _) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&token),
            None,
            Some(json!({ "code": "P-BAD-2", "name": "BadBranch", "branchCompanyAbbr": "TOO_LONG_123456789012345" })),
        )
        .await;
    assert_eq!(st_bad_branch, StatusCode::BAD_REQUEST);

    // Create project, attach dependent contract -> DELETE blocked 400 -> delete contract -> DELETE returns deleted JSON
    let (st, p_res) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&token),
            None,
            Some(json!({ "code": "P-DEL-1", "name": "待删项目", "codeAbbr": "PDEL1", "branchCompanyAbbr": "tmhb" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let p_data = assert_ok_envelope(&p_res);
    assert_eq!(p_data["branchCompanyAbbr"], "TMHB");
    let pid = p_data["id"].as_str().unwrap().to_string();

    let (st, c_res) = app
        .json_req(
            Method::POST,
            "/api/contracts",
            Some(&token),
            Some(&pid),
            Some(json!({ "contractCode": "C-BLOCK-1", "name": "阻塞删除合同", "contractAmount": 1000.0 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let cid = assert_ok_envelope(&c_res)["id"].as_str().unwrap().to_string();

    let (st_blk, _) = app
        .json_req(Method::DELETE, &format!("/api/projects/{}", pid), Some(&token), None, None)
        .await;
    assert_eq!(st_blk, StatusCode::BAD_REQUEST, "Project delete must be blocked when contracts exist");

    let (st, _) = app
        .json_req(Method::DELETE, &format!("/api/contracts/{}", cid), Some(&token), Some(&pid), None)
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st_del_p, del_p_res) = app
        .json_req(Method::DELETE, &format!("/api/projects/{}", pid), Some(&token), None, None)
        .await;
    assert_eq!(st_del_p, StatusCode::OK);
    let del_p_data = assert_ok_envelope(&del_p_res);
    assert_eq!(del_p_data["id"], pid);
    assert_eq!(del_p_data["code"], "P-DEL-1");

    // 2) Supplier delete blocked by ALL 4 referencing tables: contracts, repayment_agreements, receipt_orders, asset_ledgers
    let default_pid = "local-default-project";
    for (idx, table_sql) in [
        "INSERT INTO contracts (id, project_id, name, supplier_id, version, synced, deleted, created_at, updated_at) VALUES ('ref-c', ?, 'RefC', ?, 0, 0, 0, ?, ?)",
        "INSERT INTO repayment_agreements (id, project_id, code, supplier_id, version, synced, deleted, created_at, updated_at) VALUES ('ref-r', ?, 'RA-1', ?, 0, 0, 0, ?, ?)",
        "INSERT INTO receipt_orders (id, project_id, order_no, supplier_id, version, synced, deleted, created_at, updated_at) VALUES ('ref-ro', ?, 'RO-1', ?, 0, 0, 0, ?, ?)",
        "INSERT INTO asset_ledgers (id, project_id, name, supplier_id, version, synced, deleted, created_at, updated_at) VALUES ('ref-al', ?, 'AssetRef', ?, 0, 0, 0, ?, ?)",
    ]
    .iter()
    .enumerate()
    {
        let (st, s_res) = app
            .json_req(
                Method::POST,
                "/api/suppliers",
                Some(&token),
                Some(default_pid),
                Some(json!({ "name": format!("FK阻塞供应商-{}", idx) })),
            )
            .await;
        assert_eq!(st, StatusCode::OK);
        let sid = assert_ok_envelope(&s_res)["id"].as_str().unwrap().to_string();

        sqlx::query(table_sql)
            .bind(default_pid)
            .bind(&sid)
            .bind(now)
            .bind(now)
            .execute(&app.store.pool)
            .await
            .unwrap();

        let (st_sup_blk, _) = app
            .json_req(Method::DELETE, &format!("/api/suppliers/{}", sid), Some(&token), Some(default_pid), None)
            .await;
        assert_eq!(
            st_sup_blk,
            StatusCode::BAD_REQUEST,
            "Supplier delete must be blocked by FK ref #{}",
            idx
        );
    }

    // Supplier delete returns deleted Supplier JSON on success
    let (st, s_ok) = app
        .json_req(
            Method::POST,
            "/api/suppliers",
            Some(&token),
            Some(default_pid),
            Some(json!({ "name": "可删除供应商" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let sid_ok = assert_ok_envelope(&s_ok)["id"].as_str().unwrap().to_string();
    let (st_del_s, del_s_res) = app
        .json_req(Method::DELETE, &format!("/api/suppliers/{}", sid_ok), Some(&token), Some(default_pid), None)
        .await;
    assert_eq!(st_del_s, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&del_s_res)["id"], sid_ok);
    assert_eq!(assert_ok_envelope(&del_s_res)["name"], "可删除供应商");

    // 3) Legacy SQLite text status ("ACTIVE" / "DISABLED") migration & S3 remote decode
    sqlx::query(
        "INSERT INTO suppliers (id, name, status, version, synced, deleted, created_at, updated_at)
         VALUES ('sup-leg-act', 'LegacyActive', 'ACTIVE', 0, 0, 0, ?, ?),
                ('sup-leg-dis', 'LegacyDisabled', 'DISABLED', 0, 0, 0, ?, ?)",
    )
    .bind(now)
    .bind(now)
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();
    app.store.migrate_batch4().await.unwrap();
    let act = app.store.get_supplier("sup-leg-act").await.unwrap().unwrap();
    let dis = app.store.get_supplier("sup-leg-dis").await.unwrap().unwrap();
    assert_eq!(act.status, 1, "ACTIVE must migrate to 1");
    assert_eq!(dis.status, 0, "DISABLED must migrate to 0");

    let reg = SyncRegistry::default_registry();
    let sup_adapter = reg.get(SyncEntityKind::Supplier.as_str()).unwrap();
    sup_adapter
        .apply_remote(
            &app.store,
            &cms_sync_core::RemoteEntity {
                schema_version: 1,
                entity_type: "supplier".into(),
                entity_id: "sup-remote-legacy".into(),
                version: 3,
                updated_at: now,
                device_id: "remote-device".into(),
                deleted: false,
                payload: json!({ "id": "sup-remote-legacy", "name": "RemoteLegacyDisabled", "status": "DISABLED" }),
            },
        )
        .await
        .unwrap();
    let rem = app.store.get_supplier("sup-remote-legacy").await.unwrap().unwrap();
    assert_eq!(rem.status, 0, "SupplierSyncAdapter must decode DISABLED -> 0");
}

#[tokio::test]
async fn test_18_template_cross_project_idor_and_version_chain_delete() {
    let app = TestApp::new().await;
    let admin_token = app.login("admin", "admin123").await;

    let (_, pa) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&admin_token),
            None,
            Some(json!({ "code": "TPL-A", "name": "模板隔离A" })),
        )
        .await;
    let pid_a = assert_ok_envelope(&pa)["id"].as_str().unwrap().to_string();

    let (_, pb) = app
        .json_req(
            Method::POST,
            "/api/projects",
            Some(&admin_token),
            None,
            Some(json!({ "code": "TPL-B", "name": "模板隔离B" })),
        )
        .await;
    let pid_b = assert_ok_envelope(&pb)["id"].as_str().unwrap().to_string();

    app.seed_user_with_project(
        "tpl_user_b",
        "pass1234",
        &pid_b,
        "role-tpl-b",
        &["template:view", "template:edit"],
    )
    .await;
    let tok_b = app.login("tpl_user_b", "pass1234").await;

    // Project A creates private template v1 -> updates to v2
    let (st, t1) = app
        .json_req(
            Method::POST,
            "/api/templates",
            Some(&admin_token),
            Some(&pid_a),
            Some(json!({ "name": "项目A私有模板", "categoryCode": "PURCHASE", "content": "<p>A-v1</p>" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let tid_v1 = assert_ok_envelope(&t1)["id"].as_str().unwrap().to_string();
    assert_eq!(assert_ok_envelope(&t1)["projectId"], pid_a);

    let (st, t2) = app
        .json_req(
            Method::PUT,
            &format!("/api/templates/{}", tid_v1),
            Some(&admin_token),
            Some(&pid_a),
            Some(json!({ "name": "项目A私有模板v2", "version": 1, "content": "<p>A-v2</p>" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let tid_v2 = assert_ok_envelope(&t2)["id"].as_str().unwrap().to_string();

    // Project B must NOT be able to GET / PUT / DELETE / toggle Project A's private template
    let (st_get_idor, _) = app
        .json_req(
            Method::GET,
            &format!("/api/templates/{}", tid_v2),
            Some(&tok_b),
            Some(&pid_b),
            None,
        )
        .await;
    assert!(
        st_get_idor == StatusCode::NOT_FOUND || st_get_idor == StatusCode::FORBIDDEN,
        "Template cross-project GET IDOR: got {}",
        st_get_idor
    );

    let (st_put_idor, _) = app
        .json_req(
            Method::PUT,
            &format!("/api/templates/{}", tid_v2),
            Some(&tok_b),
            Some(&pid_b),
            Some(json!({ "name": "被B篡改", "version": 2 })),
        )
        .await;
    assert!(
        st_put_idor == StatusCode::NOT_FOUND || st_put_idor == StatusCode::FORBIDDEN,
        "Template cross-project PUT IDOR: got {}",
        st_put_idor
    );

    let (st_del_idor, _) = app
        .json_req(
            Method::DELETE,
            &format!("/api/templates/{}", tid_v2),
            Some(&tok_b),
            Some(&pid_b),
            None,
        )
        .await;
    assert!(
        st_del_idor == StatusCode::NOT_FOUND || st_del_idor == StatusCode::FORBIDDEN,
        "Template cross-project DELETE IDOR: got {}",
        st_del_idor
    );

    // Deleting v2 as Project A must delete the entire version chain (so v1 does not remain)
    let (st_del, _) = app
        .json_req(
            Method::DELETE,
            &format!("/api/templates/{}", tid_v2),
            Some(&admin_token),
            Some(&pid_a),
            None,
        )
        .await;
    assert_eq!(st_del, StatusCode::OK);

    let (st_hist, hist_res) = app
        .json_req(
            Method::GET,
            "/api/templates?includeHistory=true",
            Some(&admin_token),
            Some(&pid_a),
            None,
        )
        .await;
    assert_eq!(st_hist, StatusCode::OK);
    let hist_list = assert_ok_envelope(&hist_res)["list"].as_array().unwrap();
    assert!(
        !hist_list.iter().any(|x| x["id"] == tid_v1 || x["id"] == tid_v2),
        "Deleting template v2 must delete entire version chain including v1: {:?}",
        hist_list
    );
}

#[tokio::test]
async fn test_19_offline_groupid_update_rollback_and_procurement_reject_and_asset_qty() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";
    let now = chrono::Utc::now().timestamp_millis();

    // 1) Asset quantity validation (inUse + idle + scrap + lost != qty -> 400)
    let (st_bad_qty, _) = app
        .json_req(
            Method::POST,
            "/api/assets",
            Some(&token),
            Some(pid),
            Some(json!({ "name": "盘扣", "qty": 10.0, "price": 100.0, "inUseQty": 4.0, "idleQty": 2.0 })),
        )
        .await;
    assert_eq!(st_bad_qty, StatusCode::BAD_REQUEST);

    // 2) groupId rollback when Intent 0 UPDATES an existing AssetLedger & Contract and Intent 1 conflicts
    let (st, a_res) = app
        .json_req(
            Method::POST,
            "/api/assets",
            Some(&token),
            Some(pid),
            Some(json!({ "name": "原资产名", "qty": 5.0, "price": 200.0, "inUseQty": 5.0 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let aid = assert_ok_envelope(&a_res)["id"].as_str().unwrap().to_string();

    let (st, c_res) = app
        .json_req(
            Method::POST,
            "/api/contracts",
            Some(&token),
            Some(pid),
            Some(json!({ "contractCode": "GRP-UPD-1", "name": "原合同名", "contractAmount": 12345.0 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let cid = assert_ok_envelope(&c_res)["id"].as_str().unwrap().to_string();

    let (st_grp, grp_res) = app
        .json_req(
            Method::POST,
            "/api/offline/intents",
            Some(&token),
            Some(pid),
            Some(json!({
                "intents": [
                    {
                        "idempotencyKey": "grp-upd-asset-0",
                        "groupId": "grp-upd-atomic",
                        "entityType": "AssetLedger",
                        "entityId": aid,
                        "op": "UPDATE",
                        "baseVersion": 0,
                        "clockSkewKnown": true,
                        "clientAt": now,
                        "payload": { "name": "已改资产名", "qty": 8.0, "inUseQty": 8.0 }
                    },
                    {
                        "idempotencyKey": "grp-upd-contract-1",
                        "groupId": "grp-upd-atomic",
                        "entityType": "Contract",
                        "entityId": cid,
                        "op": "UPDATE",
                        "baseVersion": 99,
                        "clockSkewKnown": true,
                        "clientAt": now,
                        "payload": { "name": "冲突合同名" }
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st_grp, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&grp_res)["results"][0]["groupStatus"], "ROLLED_BACK");

    let (_, assets_after) = app
        .json_req(Method::GET, "/api/assets", Some(&token), Some(pid), None)
        .await;
    let a_row = assert_ok_envelope(&assets_after)["list"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == aid)
        .unwrap();
    assert_eq!(a_row["name"], "原资产名", "AssetLedger UPDATE was NOT rolled back on group failure!");
    assert_eq!(a_row["qty"].as_f64(), Some(5.0), "AssetLedger qty was NOT rolled back on group failure!");

    // 3) Procurement reject-result-report constraints: FRAMEWORK -> 400; non-DRAFT linked contract -> 400
    let (st, fw) = app
        .json_req(
            Method::POST,
            "/api/procurement-tasks",
            Some(&token),
            Some(pid),
            Some(json!({ "type": "FRAMEWORK", "content": "框架不可退回成交报告" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let fw_id = assert_ok_envelope(&fw)["id"].as_str().unwrap().to_string();
    let (st_fw_rej, _) = app
        .json_req(
            Method::POST,
            &format!("/api/procurement-tasks/{}/reject-result-report", fw_id),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_fw_rej, StatusCode::BAD_REQUEST);

    // SINGLE task with APPROVING linked contract -> reject-result-report must fail 400
    let (st, sg) = app
        .json_req(
            Method::POST,
            "/api/procurement-tasks",
            Some(&token),
            Some(pid),
            Some(json!({ "type": "SINGLE", "content": "非草稿合同不可退回" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let sg_id = assert_ok_envelope(&sg)["id"].as_str().unwrap().to_string();
    sqlx::query("UPDATE procurement_tasks SET stage = 4 WHERE id = ?")
        .bind(&sg_id)
        .execute(&app.store.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO contracts (id, project_id, name, status, task_id, version, synced, deleted, created_at, updated_at)
         VALUES ('c-non-draft', ?, '已提交合同', 'APPROVING', ?, 0, 0, 0, ?, ?)",
    )
    .bind(pid)
    .bind(&sg_id)
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();
    let (st_nd_rej, _) = app
        .json_req(
            Method::POST,
            &format!("/api/procurement-tasks/{}/reject-result-report", sg_id),
            Some(&token),
            Some(pid),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_nd_rej, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_20_archive_13_categories_scope_all_404_dedupe_and_dashboard_todos_reminders() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";
    let now = chrono::Utc::now().timestamp_millis();

    // 上传两个同名附件以测试 ZIP 去重，并上传收领单/发票/委托书扫描件
    let upload_one = |name: &'static str, ct: &'static str, bytes: Vec<u8>| {
        let app_ref = &app;
        let tok_ref = token.as_str();
        async move {
            let (st, res) = app_ref
                .multipart_req("/api/files/upload", Some(tok_ref), Some(pid), "files", name, ct, &bytes)
                .await;
            assert_eq!(st, StatusCode::OK, "upload {} failed: {:?}", name, res);
            assert_ok_envelope(&res).as_array().unwrap()[0].clone()
        }
    };
    let file_a = upload_one("dup.pdf", "application/pdf", b"%PDF-1.4 dupA".to_vec()).await;
    let file_b = upload_one("dup.pdf", "application/pdf", b"%PDF-1.4 dupB".to_vec()).await;
    let scan_ro = upload_one("ro.pdf", "application/pdf", b"%PDF-1.4 ro".to_vec()).await;
    let img_inv = upload_one("inv.pdf", "application/pdf", b"%PDF-1.4 inv".to_vec()).await;
    let signed_labor = upload_one("auth.pdf", "application/pdf", b"%PDF-1.4 auth".to_vec()).await;
    let sig_shot = upload_one("sig.png", "image/png", b"\x89PNG\r\n\x1a\nPNGDATA".to_vec()).await;
    let key_a = file_a["key"].as_str().unwrap().to_string();
    let key_b = file_b["key"].as_str().unwrap().to_string();
    let key_ro = scan_ro["key"].as_str().unwrap().to_string();
    let key_inv = img_inv["key"].as_str().unwrap().to_string();
    let key_labor = signed_labor["key"].as_str().unwrap().to_string();
    let url_sig = sig_shot["url"].as_str().unwrap().to_string();

    // 1) Seed 13 类归档数据 + 待办/提醒触发数据
    let (_, sup) = app
        .json_req(Method::POST, "/api/suppliers", Some(&token), Some(pid), Some(json!({ "name": "归档测试供应商" })))
        .await;
    let sid = assert_ok_envelope(&sup)["id"].as_str().unwrap().to_string();

    // 主合同（100万，APPROVING -> CONTRACT_SIGN；另有 3 小时前 DRAFT -> CONTRACT_DRAFT；另有归档/执行中）
    sqlx::query(
        "INSERT INTO contracts (id, project_id, code, contract_code, name, type_code, supplier_id, amount, contract_amount, status, exec_status, signed_file_path, signed_file_name, version, synced, deleted, created_at, updated_at)
         VALUES ('c-arc-main', ?, 'HT-ARC-1', 'HT-ARC-1', '归档主合同', 'PURCHASE', ?, 1000000.0, 1000000.0, 'APPROVING', 'EXECUTING', ?, 'dup.pdf', 0, 0, 0, ?, ?),
                ('c-todo-draft', ?, 'HT-DRF-1', 'HT-DRF-1', '超2小时草稿合同', 'PURCHASE', ?, 100000.0, 100000.0, 'DRAFT', NULL, NULL, NULL, 0, 0, 0, ?, ?),
                ('c-no-ratio-alert', ?, 'HT-ZERO-0', 'HT-ZERO-0', '零比例不误报合同', 'PURCHASE', ?, 500000.0, 500000.0, 'APPROVING', 'EXECUTING', NULL, NULL, 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(&sid).bind(&key_a).bind(now).bind(now)
    .bind(pid).bind(&sid).bind(now - 3 * 3600 * 1000).bind(now)
    .bind(pid).bind(&sid).bind(now).bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    // 同合同下再加同名附件 dup.pdf -> 触发 ZIP 路径去重 (_1)
    sqlx::query(
        "INSERT INTO contract_attachments (id, contract_id, file_name, url, created_at) VALUES ('att-dup-1', 'c-arc-main', 'dup.pdf', ?, ?)",
    )
    .bind(&key_b)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    // 补充协议累计 140万（占主合同 100万 的 140% > 130% 触发 RED supplementRatio alert）
    sqlx::query(
        "INSERT INTO contracts (id, project_id, code, name, type_code, parent_contract_id, change_amount, status, version, synced, deleted, created_at, updated_at)
         VALUES ('c-supp-red', ?, 'HT-ARC-1-B1', '补充协议RED', 'PURCHASE', 'c-arc-main', 1400000.0, 'APPROVED', 0, 0, 0, ?, ?)",
    )
    .bind(pid)
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    // contract_exts: c-arc-main pay_ratio=0.5 (settled 100_000 -> limit 50_000, paid 60_000 -> 报警), c-no-ratio-alert pay_ratio=0 (settled 100_000, paid 50_000 -> 绝不误报)
    sqlx::query(
        "INSERT INTO contract_exts (id, contract_id, current_pay_ratio, created_at, updated_at) VALUES ('ce-1', 'c-arc-main', 0.5, ?, ?), ('ce-2', 'c-no-ratio-alert', 0.0, ?, ?)",
    )
    .bind(now).bind(now).bind(now).bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    // settle-ledger + settle-monthly + settle-final
    sqlx::query(
        "INSERT INTO settlement_ledgers (id, project_id, contract_id, settle_month, month_settle_amount, month_invoice_amount, version, synced, deleted, created_at, updated_at)
         VALUES ('sl-arc-1', ?, 'c-arc-main', '2026-06', 100000.0, 90000.0, 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(now).bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO settlements (id, project_id, contract_id, code, status_code, actual_amount, amount, settle_date, version, synced, deleted, created_at, updated_at)
         VALUES ('st-arc-1', ?, 'c-arc-main', 'JS-ARC-1', 'CONFIRMED', 100000.0, 100000.0, ?, 0, 0, 0, ?, ?),
                ('st-zero-1', ?, 'c-no-ratio-alert', 'JS-ZERO-1', 'CONFIRMED', 100000.0, 100000.0, ?, 0, 0, 0, ?, ?),
                ('st-draft-1', ?, 'c-arc-main', 'JS-DRF-1', 'DRAFT', 10000.0, 10000.0, ?, 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(now).bind(now).bind(now)
    .bind(pid).bind(now).bind(now).bind(now)
    .bind(pid).bind(now).bind(now).bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO final_settlements (id, project_id, contract_id, code, status_code, total_amount, version, synced, deleted, created_at, updated_at)
         VALUES ('fs-arc-1', ?, 'c-arc-main', 'ZJS-ARC-1', 'EDITING', 100000.0, 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(now).bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    // daily-asset (daily_reports + asset_ledgers)
    sqlx::query(
        "INSERT INTO daily_reports (id, project_id, contract_id, material_name, settle_qty, amount_after_tax, version, synced, deleted, created_at, updated_at)
         VALUES ('dr-arc-1', ?, 'c-arc-main', '钢筋', 10.0, 35000.0, 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(now).bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();
    let _ = app
        .json_req(Method::POST, "/api/assets", Some(&token), Some(pid), Some(json!({ "name": "塔吊配件", "qty": 2.0, "price": 500.0, "inUseQty": 2.0 })))
        .await;

    // receipt-scan
    sqlx::query(
        "INSERT INTO receipt_orders (id, project_id, order_no, material_contract_id, scan_url, scan_file_name, version, synced, deleted, created_at, updated_at)
         VALUES ('ro-arc-1', ?, 'SLD-ARC-1', 'c-arc-main', ?, 'ro.pdf', 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(&key_ro).bind(now).bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    // sub-receiving + profit-loss
    sqlx::query("INSERT OR IGNORE INTO subcontractors (id, project_id, name, status, version, synced, deleted, created_at, updated_at) VALUES ('sub-arc-1', ?, '归档劳务队', 1, 0, 0, 0, ?, ?)")
        .bind(pid).bind(now).bind(now).execute(&app.store.pool).await.unwrap();
    let _ = app
        .json_req(Method::POST, "/api/cost/labor-receiving/docs", Some(&token), Some(pid), Some(json!({ "subcontractorId": "sub-arc-1", "period": "2026-06" })))
        .await;
    let _ = app
        .json_req(Method::POST, "/api/cost/monthly-profit-loss", Some(&token), Some(pid), Some(json!({ "period": "2026-06" })))
        .await;

    // payment + payment_procedures
    sqlx::query(
        "INSERT INTO payment_records (id, project_id, contract_id, pay_month, amount, status_code, version, synced, deleted, created_at, updated_at)
         VALUES ('pr-arc-1', ?, 'c-arc-main', '2026-06', 60000.0, 'PAID', 0, 0, 0, ?, ?),
                ('pr-zero-1', ?, 'c-no-ratio-alert', '2026-06', 50000.0, 'PAID', 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(now).bind(now)
    .bind(pid).bind(now).bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO payment_procedures (id, project_id, contract_id, code, pay_date, version, synced, deleted, created_at, updated_at)
         VALUES ('pp-todo-1', ?, 'c-arc-main', 'FK-TODO-1', NULL, 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(now).bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    // invoice (WAIT_VERIFY + image_url)
    sqlx::query(
        "INSERT INTO invoices (id, project_id, contract_id, invoice_no, issuer, amount_with_tax, status_code, image_url, version, synced, deleted, created_at, updated_at)
         VALUES ('inv-arc-1', ?, 'c-arc-main', 'INV-WAIT-1', '待验开票方', 20000.0, 'WAIT_VERIFY', ?, 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(&key_inv).bind(now).bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    // finance-fund (factoring_costs + overdue_payables)
    sqlx::query(
        "INSERT INTO factoring_costs (id, contract_id, seq_no, settlement_month, financing_amount, total_cost, version, synced, deleted, created_at, updated_at)
         VALUES ('fc-arc-1', 'c-arc-main', 1, '2026-06', 50000.0, 1200.0, 0, 0, 0, ?, ?)",
    )
    .bind(now).bind(now).execute(&app.store.pool).await.unwrap();
    sqlx::query(
        "INSERT INTO overdue_payables (id, contract_id, settlement_month, period_seq, payable_amount, overdue_interest, waived, version, synced, deleted, created_at, updated_at)
         VALUES ('op-arc-1', 'c-arc-main', '2026-06', 1, 30000.0, 500.0, 0, 0, 0, 0, ?, ?)",
    )
    .bind(now).bind(now).execute(&app.store.pool).await.unwrap();

    // labor-auth (with signedAuthFile)
    sqlx::query(
        "INSERT INTO labor_auth_ledgers (id, project_id, subcontractor_name, signed_auth_file, signature_screenshot, status, version, synced, deleted, created_at, updated_at)
         VALUES ('la-arc-1', ?, '归档劳务队', ?, ?, 'COMPLETED', 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(&key_labor).bind(&url_sig).bind(now).bind(now)
    .execute(&app.store.pool).await.unwrap();

    // repayment
    sqlx::query(
        "INSERT INTO repayment_agreements (id, project_id, code, supplier_id, settle_amount, agreed_debt_amount, version, synced, deleted, created_at, updated_at)
         VALUES ('ra-arc-1', ?, 'RA-ARC-1', ?, 10000.0, 8000.0, 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(&sid).bind(now).bind(now)
    .execute(&app.store.pool).await.unwrap();

    // procurement TODO + overdue milestone
    let _ = app
        .json_req(Method::POST, "/api/procurement-tasks", Some(&token), Some(pid), Some(json!({ "type": "SINGLE", "content": "待办采购任务" })))
        .await;
    sqlx::query(
        "INSERT INTO contract_fulfillments (id, project_id, contract_id, name, status_code, plan_date, version, synced, deleted, created_at, updated_at)
         VALUES ('cf-ov-1', ?, 'c-arc-main', '逾期供货节点', 'PENDING', ?, 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(now - 3 * 86_400_000).bind(now).bind(now)
    .execute(&app.store.pool).await.unwrap();

    // Check /api/archive/entries covers all 13 categories with count >= 1
    let (st_ent, ent_res) = app
        .json_req(Method::GET, "/api/archive/entries", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st_ent, StatusCode::OK);
    let groups = assert_ok_envelope(&ent_res)["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 13, "Expected 13 archive categories");
    for g in groups {
        assert!(g["count"].as_i64().unwrap_or(0) >= 1, "Category {} had count 0", g["key"]);
    }

    // Download scope=all -> valid ZIP containing _归档清单.xlsx + deduplicated dup.pdf & dup_1.pdf
    let (st_zip, hdrs_zip, zip_bytes) = app
        .call_raw(Method::GET, "/api/archive/download?scope=all", Some(&token), Some(pid), &[], Body::empty())
        .await;
    assert_eq!(st_zip, StatusCode::OK);
    assert!(hdrs_zip.get(header::CONTENT_TYPE).unwrap().to_str().unwrap().contains("zip"));
    let zip_entries = read_zip_entries(&zip_bytes).expect("scope=all must return valid ZIP");
    assert!(zip_entries.iter().any(|(p, _)| p.ends_with("/_归档清单.xlsx")));
    assert!(zip_entries.iter().any(|(p, _)| p.ends_with("/dup.pdf")));
    assert!(zip_entries.iter().any(|(p, _)| p.ends_with("/dup_1.pdf")), "Duplicate filenames must be deduped: {:?}", zip_entries.iter().map(|(p, _)| p).collect::<Vec<_>>());

    // Unknown scope -> 404
    let (st_unk, _, _) = app
        .call_raw(Method::GET, "/api/archive/download?scope=unknown_cat", Some(&token), Some(pid), &[], Body::empty())
        .await;
    assert_eq!(st_unk, StatusCode::NOT_FOUND);

    // Dashboard todos: all 9 categories non-empty
    let (st_td, td_res) = app
        .json_req(Method::GET, "/api/dashboard/todos", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st_td, StatusCode::OK);
    let td_groups = assert_ok_envelope(&td_res)["groups"].as_array().unwrap();
    assert_eq!(td_groups.len(), 9);
    for g in td_groups {
        assert!(!g["items"].as_array().unwrap().is_empty(), "Todo group {} had empty items", g["key"]);
    }

    // Dashboard reminders: WAIT_VERIFY invoice + RED supplement ratio alert + pay_ratio > 0 alert + NO false positive for pay_ratio == 0
    let (st_rem, rem_res) = app
        .json_req(Method::GET, "/api/dashboard/reminders", Some(&token), Some(pid), None)
        .await;
    assert_eq!(st_rem, StatusCode::OK);
    let rem = assert_ok_envelope(&rem_res);
    assert!(rem["pendingInvoices"].as_array().unwrap().iter().any(|i| i["invoiceNo"] == "INV-WAIT-1"));
    let amt_alerts = rem["amountAlerts"].as_array().unwrap();
    assert!(amt_alerts.iter().any(|a| a["contractId"] == "c-arc-main" && a["level"] == "RED"));
    let pay_alerts = rem["paymentRatioAlerts"].as_array().unwrap();
    assert!(pay_alerts.iter().any(|a| a["contractId"] == "c-arc-main"));
    assert!(!pay_alerts.iter().any(|a| a["contractId"] == "c-no-ratio-alert"), "pay_ratio == 0 must not false positive");
}

#[tokio::test]
async fn test_21_offline_idempotency_conflict_rejected_and_multientity_group_rollback() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";
    let now = chrono::Utc::now().timestamp_millis();

    // Seed entities for group rollback + single retry probes
    let (_, sup_r) = app.json_req(Method::POST, "/api/suppliers", Some(&token), Some(pid), Some(json!({ "name": "原供应商" }))).await;
    let sid = assert_ok_envelope(&sup_r)["id"].as_str().unwrap().to_string();
    let (_, pt_r) = app.json_req(Method::POST, "/api/procurement-tasks", Some(&token), Some(pid), Some(json!({ "type": "SINGLE", "content": "原采购内容" }))).await;
    let pt_id = assert_ok_envelope(&pt_r)["id"].as_str().unwrap().to_string();
    let (_, lb_r) = app.json_req(Method::POST, "/api/labor/auth-ledger", Some(&token), Some(pid), Some(json!({ "subcontractorName": "原劳务分包" }))).await;
    let lb_id = assert_ok_envelope(&lb_r)["id"].as_str().unwrap().to_string();
    let (_, c_r) = app.json_req(Method::POST, "/api/contracts", Some(&token), Some(pid), Some(json!({ "contractCode": "OFF-MULTI-1", "name": "原合同", "contractAmount": 100.0 }))).await;
    let cid = assert_ok_envelope(&c_r)["id"].as_str().unwrap().to_string();

    // 1) Retry idempotencyKey after CONFLICT (version mismatch) -> 200 idempotent, no duplicate conflict entry
    let conflict_body = json!({
        "intents": [{
            "idempotencyKey": "idem-retry-conflict",
            "entityType": "Contract",
            "entityId": cid,
            "op": "UPDATE",
            "baseVersion": 88,
            "clockSkewKnown": true,
            "clientAt": now,
            "payload": { "name": "冲突改名" }
        }]
    });
    let (st1, r1) = app.json_req(Method::POST, "/api/offline/intents", Some(&token), Some(pid), Some(conflict_body.clone())).await;
    assert_eq!(st1, StatusCode::OK);
    let res1 = &assert_ok_envelope(&r1)["results"][0];
    assert_eq!(res1["status"], "CONFLICT");
    let conflict_id = res1["conflictId"].as_str().unwrap().to_string();

    let (st2, r2) = app.json_req(Method::POST, "/api/offline/intents", Some(&token), Some(pid), Some(conflict_body)).await;
    assert_eq!(st2, StatusCode::OK);
    let res2 = &assert_ok_envelope(&r2)["results"][0];
    assert_eq!(res2["status"], "CONFLICT");
    assert_eq!(res2["conflictId"].as_str(), Some(conflict_id.as_str()));
    let entry_cnt: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM conflict_entries WHERE chain_id = ?")
        .bind(&conflict_id).fetch_one(&app.store.pool).await.unwrap();
    assert_eq!(entry_cnt.0, 1, "CONFLICT retry must not create duplicate ConflictEntry");

    // 2) Retry idempotencyKey after REJECTED (APPLY_ERROR: AssetLedger qty != sum)
    let (_, asset_r) = app.json_req(Method::POST, "/api/assets", Some(&token), Some(pid), Some(json!({ "name": "校验资产", "qty": 4.0, "price": 10.0, "inUseQty": 4.0 }))).await;
    let aid = assert_ok_envelope(&asset_r)["id"].as_str().unwrap().to_string();
    let rejected_body = json!({
        "intents": [{
            "idempotencyKey": "idem-retry-rejected",
            "entityType": "AssetLedger",
            "entityId": aid,
            "op": "UPDATE",
            "baseVersion": 0,
            "clockSkewKnown": true,
            "clientAt": now,
            "payload": { "qty": 10.0, "inUseQty": 2.0 }
        }]
    });
    let (st_rj1, rj1) = app.json_req(Method::POST, "/api/offline/intents", Some(&token), Some(pid), Some(rejected_body.clone())).await;
    assert_eq!(st_rj1, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&rj1)["results"][0]["status"], "REJECTED");

    let (st_rj2, rj2) = app.json_req(Method::POST, "/api/offline/intents", Some(&token), Some(pid), Some(rejected_body)).await;
    assert_eq!(st_rj2, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&rj2)["results"][0]["status"], "REJECTED");

    // 3) Multi-entity groupId rollback (Supplier + ProcurementTask + LaborAuthLedger + trailing bad Contract)
    let grp_body = json!({
        "intents": [
            { "idempotencyKey": "grp-m-sup", "groupId": "grp-multi-rb", "entityType": "Supplier", "entityId": sid, "op": "UPDATE", "baseVersion": 0, "clockSkewKnown": true, "clientAt": now, "payload": { "name": "篡改供应商" } },
            { "idempotencyKey": "grp-m-pt", "groupId": "grp-multi-rb", "entityType": "ProcurementTask", "entityId": pt_id, "op": "UPDATE", "baseVersion": 0, "clockSkewKnown": true, "clientAt": now, "payload": { "content": "篡改采购" } },
            { "idempotencyKey": "grp-m-lb", "groupId": "grp-multi-rb", "entityType": "LaborAuthLedger", "entityId": lb_id, "op": "UPDATE", "baseVersion": 0, "clockSkewKnown": true, "clientAt": now, "payload": { "subcontractorName": "篡改劳务" } },
            { "idempotencyKey": "grp-m-bad", "groupId": "grp-multi-rb", "entityType": "Contract", "entityId": cid, "op": "UPDATE", "baseVersion": 999, "clockSkewKnown": true, "clientAt": now, "payload": { "name": "冲突触发" } }
        ]
    });
    let (st_g, g_res) = app.json_req(Method::POST, "/api/offline/intents", Some(&token), Some(pid), Some(grp_body.clone())).await;
    assert_eq!(st_g, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&g_res)["results"][0]["groupStatus"], "ROLLED_BACK");

    assert_eq!(app.store.get_supplier(&sid).await.unwrap().unwrap().name, "原供应商");
    assert_eq!(app.store.get_procurement_task(&pt_id).await.unwrap().unwrap().content, "原采购内容");
    assert_eq!(app.store.get_labor_ledger(pid, &lb_id).await.unwrap().unwrap().subcontractor_name, "原劳务分包");

    // Replaying the rolled-back groupId batch must not leak internal __IDEM_CONTENTION__ sentinel
    let (st_g2, g_res2) = app.json_req(Method::POST, "/api/offline/intents", Some(&token), Some(pid), Some(grp_body)).await;
    assert_eq!(st_g2, StatusCode::OK);
    assert!(!g_res2.to_string().contains("__IDEM_CONTENTION__"), "Internal sentinel leaked on group retry: {:?}", g_res2);
}

#[tokio::test]
async fn test_22_doc_template_xlsx_guide_chinese_labor_complete_and_s3_child_sync() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";
    let now = chrono::Utc::now().timestamp_millis();

    // 1) doc-templates/render/payment-procedure/:id -> substituted Chinese values in .xlsx XML
    let tpl_xlsx = write_xlsx(
        "付款审批",
        &["字段", "值"],
        &[
            vec!["供应商".into(), "{{供应商名称}}".into()],
            vec!["合同".into(), "{{合同名称}}".into()],
            vec!["开累结算".into(), "{{开累结算金额(元)}}".into()],
            vec!["项目".into(), "{{项目名称}}".into()],
        ],
    )
    .unwrap();
    let (st_up, up_res) = app
        .multipart_req(
            "/api/files/upload",
            Some(&token),
            Some(pid),
            "files",
            "pay_tpl.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &tpl_xlsx,
        )
        .await;
    assert_eq!(st_up, StatusCode::OK, "upload pay_tpl failed: {:?}", up_res);
    let up_tpl = &assert_ok_envelope(&up_res).as_array().unwrap()[0];
    let (st_dt, dt_res) = app
        .json_req(
            Method::POST,
            "/api/doc-templates",
            Some(&token),
            Some(pid),
            Some(json!({
                "name": "标准付款单模板",
                "categoryCode": "PAYMENT",
                "fileUrl": up_tpl["url"],
                "fileName": "pay_tpl.xlsx"
            })),
        )
        .await;
    assert_eq!(st_dt, StatusCode::OK, "create doc template: {:?}", dt_res);
    let dt_id = assert_ok_envelope(&dt_res)["id"].as_str().unwrap().to_string();

    let (_, sup_r) = app.json_req(Method::POST, "/api/suppliers", Some(&token), Some(pid), Some(json!({ "name": "中建测试供应商" }))).await;
    let sid = assert_ok_envelope(&sup_r)["id"].as_str().unwrap().to_string();
    let (_, c_r) = app.json_req(Method::POST, "/api/contracts", Some(&token), Some(pid), Some(json!({ "contractCode": "PAY-HT-1", "name": "付款审批关联合同", "supplierId": sid, "contractAmount": 50000.0 }))).await;
    let cid = assert_ok_envelope(&c_r)["id"].as_str().unwrap().to_string();
    sqlx::query(
        "INSERT INTO payment_procedures (id, project_id, supplier_id, contract_id, code, settle_cum_amount, paid_cum_amount, unpaid_amount, version, synced, deleted, created_at, updated_at)
         VALUES ('pp-render-1', ?, ?, ?, 'FK-2026-001', 12345.67, 2345.67, 10000.0, 0, 0, 0, ?, ?)",
    )
    .bind(pid).bind(&sid).bind(&cid).bind(now).bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    let (st_rnd, _, rnd_bytes) = app
        .call_raw(
            Method::GET,
            &format!("/api/doc-templates/render/payment-procedure/pp-render-1?templateId={}", dt_id),
            Some(&token),
            Some(pid),
            &[],
            Body::empty(),
        )
        .await;
    assert_eq!(st_rnd, StatusCode::OK);
    let rnd_entries = read_zip_entries(&rnd_bytes).expect("rendered doc-template must be valid xlsx");
    let xml_blob = rnd_entries
        .iter()
        .filter(|(p, _)| p.to_ascii_lowercase().ends_with(".xml"))
        .map(|(_, d)| String::from_utf8_lossy(d).to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(xml_blob.contains("中建测试供应商"));
    assert!(xml_blob.contains("付款审批关联合同"));
    assert!(xml_blob.contains("12,345.67"));
    assert!(!xml_blob.contains("{{供应商名称}}"));

    // 2) template guide/generate Chinese placeholders
    let (st_ct, ct_res) = app
        .json_req(
            Method::POST,
            "/api/templates",
            Some(&token),
            Some(pid),
            Some(json!({
                "name": "向导中文占位符模板",
                "categoryCode": "PURCHASE",
                "content": "<p>甲方：{{甲方名称}}，乙方：{{供应商名称}}，合同：{{合同名称}}，大写：{{合同额大写}}</p>{{合同清单}}"
            })),
        )
        .await;
    assert_eq!(st_ct, StatusCode::OK);
    let ct_id = assert_ok_envelope(&ct_res)["id"].as_str().unwrap().to_string();
    let (st_gg, gg_res) = app
        .json_req(
            Method::POST,
            "/api/templates/guide/generate",
            Some(&token),
            Some(pid),
            Some(json!({ "templateId": ct_id, "contractId": cid })),
        )
        .await;
    assert_eq!(st_gg, StatusCode::OK);
    let html = assert_ok_envelope(&gg_res)["html"].as_str().unwrap();
    assert!(html.contains("中建测试供应商"));
    assert!(html.contains("付款审批关联合同"));
    assert!(html.contains("伍万元整"), "Expected Chinese capital amount, got: {}", html);
    assert!(!html.contains("{{供应商名称}}") && !html.contains("{{合同清单}}"));

    // 3) labor complete requires signedAuthFile & signatureScreenshot
    let (_, lb_r) = app
        .json_req(Method::POST, "/api/labor/auth-ledger", Some(&token), Some(pid), Some(json!({ "subcontractorName": "完整度分包" })))
        .await;
    let lb_id = assert_ok_envelope(&lb_r)["id"].as_str().unwrap().to_string();
    let (st_no_both, _) = app
        .json_req(Method::POST, &format!("/api/labor/auth-ledger/{}/complete", lb_id), Some(&token), Some(pid), Some(json!({})))
        .await;
    assert_eq!(st_no_both, StatusCode::BAD_REQUEST);
    let (st_no_sig, _) = app
        .json_req(Method::POST, &format!("/api/labor/auth-ledger/{}/complete", lb_id), Some(&token), Some(pid), Some(json!({ "signedAuthFile": "/api/files/ok.pdf" })))
        .await;
    assert_eq!(st_no_sig, StatusCode::BAD_REQUEST);
    let (st_ok_lb, ok_lb) = app
        .json_req(Method::POST, &format!("/api/labor/auth-ledger/{}/complete", lb_id), Some(&token), Some(pid), Some(json!({ "signedAuthFile": "/api/files/ok.pdf", "signatureScreenshot": "/api/files/sig.png" })))
        .await;
    assert_eq!(st_ok_lb, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&ok_lb)["status"], "COMPLETED");

    // 4) S3 sync child restoration + ProjectMember pruning
    let (addr, _s3) = spawn_mock_s3().await;
    let s3_cfg = S3Config {
        endpoint: format!("http://{}", addr),
        region: "us-east-1".into(),
        bucket: "cms-b4-children".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        force_path_style: true,
        prefix: "child-sync".into(),
    };
    let app_a = TestApp::new().await;
    let tok_a = app_a.login("admin", "admin123").await;
    let dir_b = std::env::temp_dir().join(format!("cms-s3-child-b-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir_b).unwrap();
    let store_a = app_a.store.clone();
    let store_b = LocalStore::open_in_memory(&dir_b).await.unwrap();
    store_a.save_s3_config(&s3_cfg).await.unwrap();
    store_b.save_s3_config(&s3_cfg).await.unwrap();

    // Seed parent+child entities on Store A
    let (_, pt_a) = app_a
        .json_req(Method::POST, "/api/procurement-templates", Some(&tok_a), Some(pid), Some(json!({ "moduleType": "NOTICE", "templateName": "ChildPtV1", "content": "v1" })))
        .await;
    let pt_id = assert_ok_envelope(&pt_a)["id"].as_str().unwrap().to_string();
    let _ = app_a
        .json_req(Method::PUT, &format!("/api/procurement-templates/{}", pt_id), Some(&tok_a), Some(pid), Some(json!({ "templateName": "ChildPtV2", "content": "v2", "version": 1 })))
        .await;

    let (_, task_a) = app_a
        .json_req(Method::POST, "/api/procurement-tasks", Some(&tok_a), Some(pid), Some(json!({ "type": "SINGLE", "content": "ChildTask" })))
        .await;
    let task_id = assert_ok_envelope(&task_a)["id"].as_str().unwrap().to_string();
    let (st_tl, tl_res) = app_a
        .json_req(Method::PUT, &format!("/api/procurement-tasks/{}/total-list", task_id), Some(&tok_a), Some(pid), Some(json!({ "items": [{ "materialBaseId": "mb-sync-1", "materialName": "同步水泥", "spec": "42.5", "unit": "吨", "qty": 10.0, "planPrice": 500.0 }] })))
        .await;
    assert_eq!(st_tl, StatusCode::OK, "save total-list failed: {:?}", tl_res);

    let (_, ct_a) = app_a
        .json_req(Method::POST, "/api/templates", Some(&tok_a), Some(pid), Some(json!({ "name": "ChildTpl", "categoryCode": "PURCHASE", "content": "c", "variables": [{ "varKey": "同步变量", "varLabel": "标签", "sourceType": "MANUAL", "defaultValue": "默认" }] })))
        .await;
    let ct_a_id = assert_ok_envelope(&ct_a)["id"].as_str().unwrap().to_string();

    sqlx::query("INSERT OR IGNORE INTO subcontractors (id, project_id, name, status, version, synced, deleted, created_at, updated_at) VALUES ('sub-sync-1', ?, '同步劳务', 1, 0, 0, 0, ?, ?)")
        .bind(pid).bind(now).bind(now).execute(&store_a.pool).await.unwrap();
    let (_, lrd_a) = app_a
        .json_req(Method::POST, "/api/cost/labor-receiving/docs", Some(&tok_a), Some(pid), Some(json!({ "subcontractorId": "sub-sync-1", "period": "2026-07" })))
        .await;
    let lrd_a_id = assert_ok_envelope(&lrd_a)["id"].as_str().unwrap().to_string();
    let (st_lrd_upd, _) = app_a
        .json_req(Method::PUT, &format!("/api/cost/labor-receiving/docs/{}", lrd_a_id), Some(&tok_a), Some(pid), Some(json!({ "version": 0, "details": [{ "materialName": "同步盘扣", "spec": "Φ48", "unit": "吨", "designQtyCum": 50.0, "lossRate": 2.0 }] })))
        .await;
    assert_eq!(st_lrd_upd, StatusCode::OK);

    let (_, mpl_a) = app_a
        .json_req(Method::POST, "/api/cost/monthly-profit-loss", Some(&tok_a), Some(pid), Some(json!({ "period": "2026-07" })))
        .await;
    let mpl_a_id = assert_ok_envelope(&mpl_a)["id"].as_str().unwrap().to_string();

    // Project + 2 members -> sync -> remove 1 member on Store A -> re-sync -> Store B pruned
    let (_, proj_a) = app_a
        .json_req(Method::POST, "/api/projects", Some(&tok_a), None, Some(json!({ "code": "PM-SYNC", "name": "成员裁剪项目" })))
        .await;
    let pm_pid = assert_ok_envelope(&proj_a)["id"].as_str().unwrap().to_string();
    app_a.seed_user_with_project("mem1", "pass1234", &pm_pid, "r-mem1", &[]).await;
    app_a.seed_user_with_project("mem2", "pass1234", &pm_pid, "r-mem2", &[]).await;
    let uid2: String = sqlx::query_scalar("SELECT id FROM users WHERE username = 'mem2'").fetch_one(&store_a.pool).await.unwrap();

    run_sync(&store_a).await.unwrap();
    run_sync(&store_b).await.unwrap();

    let pt_v_cnt: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM procurement_template_versions WHERE template_id = ?").bind(&pt_id).fetch_one(&store_b.pool).await.unwrap();
    let item_cnt: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM procurement_total_items WHERE task_id = ?").bind(&task_id).fetch_one(&store_b.pool).await.unwrap();
    let var_cnt: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM template_variables WHERE template_id = ?").bind(&ct_a_id).fetch_one(&store_b.pool).await.unwrap();
    let lrs_cnt: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM labor_receiving_summaries WHERE doc_id = ?").bind(&lrd_a_id).fetch_one(&store_b.pool).await.unwrap();
    let mpl_cnt: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM monthly_profit_loss_details WHERE profit_loss_id = ?").bind(&mpl_a_id).fetch_one(&store_b.pool).await.unwrap();
    let mem_cnt_1: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM project_members WHERE project_id = ?").bind(&pm_pid).fetch_one(&store_b.pool).await.unwrap();

    assert!(pt_v_cnt.0 >= 1, "ProcurementTemplateVersion not synced");
    assert_eq!(item_cnt.0, 1, "ProcurementTotalItem not synced");
    assert_eq!(var_cnt.0, 1, "TemplateVariable not synced");
    assert_eq!(lrs_cnt.0, 1, "LaborReceivingSummary not synced");
    assert_eq!(mpl_cnt.0, 1, "MonthlyProfitLossDetail not synced");
    assert!(mem_cnt_1.0 >= 2, "ProjectMembers not synced");

    // Remove mem2 on Store A and bump project version -> sync -> verify Store B pruned mem2
    sqlx::query("DELETE FROM project_members WHERE project_id = ? AND user_id = ?")
        .bind(&pm_pid).bind(&uid2).execute(&store_a.pool).await.unwrap();
    sqlx::query("UPDATE projects SET version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
        .bind(now + 5000).bind(&pm_pid).execute(&store_a.pool).await.unwrap();

    run_sync(&store_a).await.unwrap();
    run_sync(&store_b).await.unwrap();

    let mem2_b: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM project_members WHERE project_id = ? AND user_id = ?")
        .bind(&pm_pid).bind(&uid2).fetch_one(&store_b.pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir_b);
    assert_eq!(mem2_b.0, 0, "Removed ProjectMember must be pruned on remote sync");
}

#[tokio::test]
async fn test_23_offline_conflict_and_rejected_idempotent_replay_in_group() {
    let app = TestApp::new().await;
    let token = app.login("admin", "admin123").await;
    let pid = "local-default-project";
    let now = chrono::Utc::now().timestamp_millis();

    sqlx::query(
        "INSERT INTO contracts (id, project_id, code, name, version, synced, deleted, created_at, updated_at)
         VALUES ('c-idem-replay', ?, 'C-IDEM-1', '幂等冲突测试合同', 2, 0, 0, ?, ?),
                ('c-idem-sib', ?, 'C-IDEM-2', '初始兄弟合同', 1, 0, 0, ?, ?)",
    )
    .bind(pid)
    .bind(now)
    .bind(now)
    .bind(pid)
    .bind(now)
    .bind(now)
    .execute(&app.store.pool)
    .await
    .unwrap();

    // 1) Standalone CONFLICT -> replay returns same CONFLICT with idempotent=true
    let (st_c1, r_c1) = app
        .json_req(
            Method::POST,
            "/api/offline/intents",
            Some(&token),
            Some(pid),
            Some(json!({
                "intents": [{
                    "idempotencyKey": "k-replay-conflict",
                    "entityType": "Contract",
                    "entityId": "c-idem-replay",
                    "op": "UPDATE",
                    "baseVersion": 1,
                    "payload": { "name": "过期版本修改" }
                }]
            })),
        )
        .await;
    assert_eq!(st_c1, StatusCode::OK);
    let res_c1 = &assert_ok_envelope(&r_c1)["results"][0];
    assert_eq!(res_c1["status"], "CONFLICT");
    let conflict_id = res_c1["conflictId"].as_str().unwrap().to_string();

    let (st_c2, r_c2) = app
        .json_req(
            Method::POST,
            "/api/offline/intents",
            Some(&token),
            Some(pid),
            Some(json!({
                "intents": [{
                    "idempotencyKey": "k-replay-conflict",
                    "entityType": "Contract",
                    "entityId": "c-idem-replay",
                    "op": "UPDATE",
                    "baseVersion": 1,
                    "payload": { "name": "过期版本修改" }
                }]
            })),
        )
        .await;
    assert_eq!(st_c2, StatusCode::OK);
    let res_c2 = &assert_ok_envelope(&r_c2)["results"][0];
    assert_eq!(res_c2["status"], "CONFLICT");
    assert_eq!(res_c2["idempotent"], true);
    assert_eq!(res_c2["conflictId"].as_str(), Some(conflict_id.as_str()));

    // 2) Standalone REJECTED -> replay returns same REJECTED with idempotent=true
    let (st_j1, r_j1) = app
        .json_req(
            Method::POST,
            "/api/offline/intents",
            Some(&token),
            Some(pid),
            Some(json!({
                "intents": [{
                    "idempotencyKey": "k-replay-rejected",
                    "entityType": "Contract",
                    "entityId": "c-missing-create",
                    "op": "CREATE",
                    "payload": {}
                }]
            })),
        )
        .await;
    assert_eq!(st_j1, StatusCode::OK);
    assert_eq!(assert_ok_envelope(&r_j1)["results"][0]["status"], "REJECTED");

    let (st_j2, r_j2) = app
        .json_req(
            Method::POST,
            "/api/offline/intents",
            Some(&token),
            Some(pid),
            Some(json!({
                "intents": [{
                    "idempotencyKey": "k-replay-rejected",
                    "entityType": "Contract",
                    "entityId": "c-missing-create",
                    "op": "CREATE",
                    "payload": {}
                }]
            })),
        )
        .await;
    assert_eq!(st_j2, StatusCode::OK);
    let res_j2 = &assert_ok_envelope(&r_j2)["results"][0];
    assert_eq!(res_j2["status"], "REJECTED");
    assert_eq!(res_j2["idempotent"], true);

    // 3) Replay CONFLICT inside a groupId batch -> must return prior CONFLICT (not APPLY_ERROR: __IDEM_CONTENTION__) and roll back sibling
    let (st_gc, r_gc) = app
        .json_req(
            Method::POST,
            "/api/offline/intents",
            Some(&token),
            Some(pid),
            Some(json!({
                "intents": [
                    {
                        "groupId": "grp-replay-c",
                        "idempotencyKey": "k-sib-for-c",
                        "entityType": "Contract",
                        "entityId": "c-idem-sib",
                        "op": "UPDATE",
                        "baseVersion": 1,
                        "payload": { "name": "不应保留的兄弟更新1" }
                    },
                    {
                        "groupId": "grp-replay-c",
                        "idempotencyKey": "k-replay-conflict",
                        "entityType": "Contract",
                        "entityId": "c-idem-replay",
                        "op": "UPDATE",
                        "baseVersion": 1,
                        "payload": { "name": "过期版本修改" }
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st_gc, StatusCode::OK);
    let gc_results = assert_ok_envelope(&r_gc)["results"].as_array().unwrap().clone();
    assert_eq!(gc_results[0]["status"], "SUPERSEDED");
    assert_eq!(gc_results[0]["groupStatus"], "ROLLED_BACK");
    assert_eq!(gc_results[1]["status"], "CONFLICT", "grouped replay must preserve CONFLICT: {:?}", gc_results[1]);
    assert_eq!(gc_results[1]["idempotent"], true);
    assert_eq!(gc_results[1]["conflictId"].as_str(), Some(conflict_id.as_str()));
    assert_eq!(gc_results[1]["groupStatus"], "ROLLED_BACK");

    // 4) Replay REJECTED inside a groupId batch -> must return prior REJECTED (not __IDEM_CONTENTION__) and roll back sibling
    let (st_gj, r_gj) = app
        .json_req(
            Method::POST,
            "/api/offline/intents",
            Some(&token),
            Some(pid),
            Some(json!({
                "intents": [
                    {
                        "groupId": "grp-replay-j",
                        "idempotencyKey": "k-sib-for-j",
                        "entityType": "Contract",
                        "entityId": "c-idem-sib",
                        "op": "UPDATE",
                        "baseVersion": 1,
                        "payload": { "name": "不应保留的兄弟更新2" }
                    },
                    {
                        "groupId": "grp-replay-j",
                        "idempotencyKey": "k-replay-rejected",
                        "entityType": "Contract",
                        "entityId": "c-missing-create",
                        "op": "CREATE",
                        "payload": {}
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st_gj, StatusCode::OK);
    let gj_results = assert_ok_envelope(&r_gj)["results"].as_array().unwrap().clone();
    assert_eq!(gj_results[1]["status"], "REJECTED", "grouped replay must preserve REJECTED: {:?}", gj_results[1]);
    assert_eq!(gj_results[1]["idempotent"], true);
    assert_eq!(gj_results[1]["groupStatus"], "ROLLED_BACK");

    let sib_name: String = sqlx::query_scalar("SELECT name FROM contracts WHERE id = 'c-idem-sib'")
        .fetch_one(&app.store.pool)
        .await
        .unwrap();
    assert_eq!(sib_name, "初始兄弟合同");
}
