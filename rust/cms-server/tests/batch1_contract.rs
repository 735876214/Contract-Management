use axum::body::{Body, Bytes};
use axum::extract::{Path as AxPath, Query as AxQuery, State as AxState};
use axum::http::{header, Request, Response as HttpResponse, StatusCode};
use axum::routing::{get, put};
use axum::Router;
use cms_domain::entities::SyncEntityKind;
use cms_server::build_local_router;
use cms_server::local::ooxml::{read_xlsx_or_csv, write_xlsx};
use cms_server::local::s3::S3Config;
use cms_server::local::store::LocalStore;
use cms_server::local::sync::adapter::SyncRegistry;
use cms_server::local::sync::run_sync;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use uuid::Uuid;

async fn setup_app() -> (Router, LocalStore, std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("cms-b1-test-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open_in_memory(&dir).await.unwrap();
    let app = build_local_router(store.clone());
    let token = login_as(&app, "admin", "admin123").await;
    (app, store, dir, token)
}

async fn login_as(app: &Router, username: &str, password: &str) -> String {
    let req = Request::builder()
        .method("POST")
        .uri("/api/auth/login")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "username": username, "password": password }).to_string(),
        ))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK, "login failed for {}", username);
    let body = body_json(res).await;
    body["data"]["token"].as_str().unwrap().to_string()
}

async fn body_bytes(res: axum::response::Response) -> Vec<u8> {
    res.into_body().collect().await.unwrap().to_bytes().to_vec()
}

async fn body_json(res: axum::response::Response) -> Value {
    let bytes = body_bytes(res).await;
    serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        panic!("invalid json ({}): {}", e, String::from_utf8_lossy(&bytes))
    })
}

async fn json_req(
    app: &Router,
    method: &str,
    uri: &str,
    token: &str,
    project_id: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {}", token));
    if let Some(pid) = project_id {
        builder = builder.header("x-project-id", pid);
    }
    let req = if let Some(b) = body {
        builder
            .header("content-type", "application/json")
            .body(Body::from(b.to_string()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let val = body_json(res).await;
    (status, val)
}

fn multipart_file_body(boundary: &str, file_name: &str, content: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\n",
            file_name
        )
        .as_bytes(),
    );
    body.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
    body.extend_from_slice(content);
    body.extend_from_slice(format!("\r\n--{}--\r\n", boundary).as_bytes());
    body
}

#[tokio::test]
async fn dict_full_crud_options_sort_toggle_usage_export_import() {
    let (app, _store, dir, token) = setup_app().await;

    // 1. Create type + list types (global, no x-project-id needed)
    let (st, res) = json_req(
        &app,
        "POST",
        "/api/dict/types",
        &token,
        None,
        Some(json!({ "code": "test_badge", "name": "测试徽章", "isSystem": true, "sort": 10 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["code"], 0);
    assert_eq!(res["data"]["code"], "test_badge");
    assert_eq!(res["data"]["isSystem"], false, "isSystem from request must be ignored");
    let type_id = res["data"]["id"].as_str().unwrap().to_string();

    // Duplicate code -> 400
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/dict/types",
        &token,
        None,
        Some(json!({ "code": "test_badge", "name": "重复" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // List types includes itemCount
    let (st, res) = json_req(&app, "GET", "/api/dict/types?keyword=test_badge", &token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["data"]["total"], 1);
    assert_eq!(res["data"]["list"][0]["itemCount"], 0);

    // 2. Create items & test array return on /api/dict/items
    let (st, i1) = json_req(
        &app,
        "POST",
        "/api/dict/items",
        &token,
        None,
        Some(json!({ "typeCode": "test_badge", "itemCode": "GOLD", "itemName": "金牌", "sortOrder": 1, "color": "gold", "extField1": "G1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let id1 = i1["data"]["id"].as_str().unwrap().to_string();

    let (st, i2) = json_req(
        &app,
        "POST",
        "/api/dict/items",
        &token,
        None,
        Some(json!({ "typeCode": "test_badge", "itemCode": "SILVER", "itemName": "银牌", "sortOrder": 2, "extField1": "G2" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let id2 = i2["data"]["id"].as_str().unwrap().to_string();

    // /api/dict/items returns Vec<DictItem> directly in data
    let (st, items_res) = json_req(&app, "GET", "/api/dict/items?typeCode=test_badge", &token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(items_res["data"].is_array());
    assert_eq!(items_res["data"].as_array().unwrap().len(), 2);

    // /api/dict/options/:typeCode with extValue filter
    let (st, opts) = json_req(&app, "GET", "/api/dict/options/test_badge?extValue=G1", &token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    let arr = opts["data"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["value"], "GOLD");
    assert_eq!(arr[0]["label"], "金牌");

    // Batch options
    let (st, bopts) = json_req(&app, "GET", "/api/dict/options?types=test_badge,yes_no", &token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bopts["data"]["test_badge"].as_array().unwrap().len(), 2);
    assert_eq!(bopts["data"]["yes_no"].as_array().unwrap().len(), 2);

    // Sort items
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/dict/items/sort",
        &token,
        None,
        Some(json!({ "typeCode": "test_badge", "ids": [id2, id1] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (_, items_after) = json_req(&app, "GET", "/api/dict/items?typeCode=test_badge", &token, None, None).await;
    assert_eq!(items_after["data"][0]["itemCode"], "SILVER");

    // Toggle item
    let (st, toggled) = json_req(&app, "POST", &format!("/api/dict/items/{}/toggle", id2), &token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(toggled["data"]["status"], 0);

    // Usage check
    let (st, usage) = json_req(&app, "GET", &format!("/api/dict/items/usage/{}", id1), &token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(usage["data"]["count"], 0);

    // Export raw xlsx
    let export_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/dict/export?typeCode=test_badge")
                .header("authorization", format!("Bearer {}", token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(export_res.status(), StatusCode::OK);
    let xlsx_bytes = body_bytes(export_res).await;
    assert_eq!(&xlsx_bytes[0..2], b"PK");
    let parsed = read_xlsx_or_csv(&xlsx_bytes, "dict-test_badge.xlsx").unwrap();
    assert_eq!(parsed.len(), 3);

    // Import validate + import CSV
    let csv = "字典项编码,字典项名称,排序号,状态\r\nBRONZE,铜牌,3,启用\r\n";
    let boundary = "b1dictboundary";
    let mp_body = multipart_file_body(boundary, "dict.csv", csv.as_bytes());
    let val_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/dict/import/validate?typeCode=test_badge")
                .header("authorization", format!("Bearer {}", token))
                .header("content-type", format!("multipart/form-data; boundary={}", boundary))
                .body(Body::from(mp_body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(val_res.status(), StatusCode::OK);
    let val_json = body_json(val_res).await;
    assert_eq!(val_json["data"]["valid"], true);

    let imp_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/dict/import?typeCode=test_badge")
                .header("authorization", format!("Bearer {}", token))
                .header("content-type", format!("multipart/form-data; boundary={}", boundary))
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(imp_res.status(), StatusCode::OK);
    let imp_json = body_json(imp_res).await;
    assert_eq!(imp_json["data"]["created"], 1);

    // Rename type code updates items atomically
    let (st, renamed) = json_req(
        &app,
        "PUT",
        &format!("/api/dict/types/{}", type_id),
        &token,
        None,
        Some(json!({ "code": "test_badge_v2" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(renamed["data"]["code"], "test_badge_v2");

    // Delete type
    let (st, del_res) = json_req(&app, "DELETE", &format!("/api/dict/types/{}", type_id), &token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(del_res["data"], true);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn material_base_and_contract_materials_calc_and_refs() {
    let (app, store, dir, token) = setup_app().await;

    // Create MaterialBase
    let (st, mb_res) = json_req(
        &app,
        "POST",
        "/api/materials",
        &token,
        None,
        Some(json!({
            "name": "螺纹钢",
            "spec": "HRB400E Φ20",
            "categoryLevel1": "工程材料",
            "categoryLevel2": "钢材",
            "unit": "吨(t)",
            "isAsset": false,
            "isSafetyMaterial": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let mb_id = mb_res["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(mb_res["data"]["version"], 0);

    // Duplicate (name, spec) -> 400
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/materials",
        &token,
        None,
        Some(json!({ "name": "螺纹钢", "spec": "HRB400E Φ20", "unit": "吨(t)" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Wrong version -> 409 Conflict
    let (st, _) = json_req(
        &app,
        "PUT",
        &format!("/api/materials/{}", mb_id),
        &token,
        None,
        Some(json!({ "remark": "conflict", "version": 99 })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // Immutable unit -> 400
    let (st, _) = json_req(
        &app,
        "PUT",
        &format!("/api/materials/{}", mb_id),
        &token,
        None,
        Some(json!({ "unit": "千克(kg)", "version": 0 })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Valid update bumps version
    let (st, upd) = json_req(
        &app,
        "PUT",
        &format!("/api/materials/{}", mb_id),
        &token,
        None,
        Some(json!({ "remark": "主材", "version": 0 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(upd["data"]["version"], 1);

    // Create a contract in local-default-project
    let contract = store
        .create_contract(
            &json!({ "name": "钢材采购合同", "contractCode": "HT-001" }),
            Some("local-default-project"),
        )
        .await
        .unwrap();

    // Missing x-project-id -> 400 code 1412
    let (st, err_res) = json_req(
        &app,
        "GET",
        &format!("/api/contract-materials?contractId={}", contract.id),
        &token,
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err_res["code"], 1412);

    // Create contract material row -> server computes priceWithTax and totalWithTax via cms_calc
    let (st, cm_res) = json_req(
        &app,
        "POST",
        "/api/contract-materials",
        &token,
        Some("local-default-project"),
        Some(json!({
            "contractId": contract.id,
            "materialBaseId": mb_id,
            "unit": "吨(t)",
            "qty": 10,
            "priceBeforeTax": 3000,
            "taxRatePct": 13
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let cm_id = cm_res["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(cm_res["data"]["priceWithTax"], 3390.0);
    assert_eq!(cm_res["data"]["totalWithTax"], 33900.0);

    // Delete MaterialBase blocked while referenced by ContractMaterial
    let (st, _) = json_req(&app, "DELETE", &format!("/api/materials/{}", mb_id), &token, None, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Export CSV & XLSX
    let csv_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/contract-materials/export?contractId={}&format=csv", contract.id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", "local-default-project")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(csv_res.status(), StatusCode::OK);
    let csv_bytes = body_bytes(csv_res).await;
    let csv_text = String::from_utf8_lossy(&csv_bytes);
    assert!(csv_text.contains("钢材采购合同"));
    assert!(csv_text.contains("螺纹钢"));

    // Derive contract materials
    let (st, der_res) = json_req(
        &app,
        "POST",
        "/api/contract-materials/derive",
        &token,
        Some("local-default-project"),
        Some(json!({ "contractId": contract.id, "materialIds": [mb_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(der_res["data"]["created"], 1);

    // Sort & list all
    let (st, all_res) = json_req(
        &app,
        "GET",
        "/api/contract-materials/all",
        &token,
        Some("local-default-project"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(all_res["data"]["total"], 1);
    let derived_id = all_res["data"]["list"][0]["id"].as_str().unwrap().to_string();
    assert_ne!(derived_id, cm_id);

    let (st, _) = json_req(
        &app,
        "PUT",
        "/api/contract-materials/sort",
        &token,
        Some("local-default-project"),
        Some(json!({ "items": [{ "id": derived_id, "sortOrder": 5 }] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Remove row then delete MaterialBase succeeds
    let (st, _) = json_req(
        &app,
        "DELETE",
        &format!("/api/contract-materials/{}", derived_id),
        &token,
        Some("local-default-project"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = json_req(&app, "DELETE", &format!("/api/materials/{}", mb_id), &token, None, None).await;
    assert_eq!(st, StatusCode::OK);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn subcontractor_and_other_project_crud_and_scope() {
    let (app, store, dir, token) = setup_app().await;
    let p2 = store
        .create_project(&json!({ "code": "P-SCOPE-2", "name": "二号项目" }))
        .await
        .unwrap();

    // Global scope CRUD for Subcontractor
    let (st, sub_res) = json_req(
        &app,
        "POST",
        "/api/subcontractors",
        &token,
        Some("local-default-project"),
        Some(json!({ "name": "一建劳务", "contactName": "王五" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sub_id = sub_res["data"]["id"].as_str().unwrap().to_string();
    assert!(sub_res["data"]["projectId"].is_null());

    // Switch sys param to PROJECT scope
    let (st, _) = json_req(
        &app,
        "PUT",
        "/api/system/params",
        &token,
        None,
        Some(json!([{ "key": "supplier.share.scope", "value": "PROJECT" }])),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Create project-scoped OtherProject in p2
    let (st, op_res) = json_req(
        &app,
        "POST",
        "/api/other-projects",
        &token,
        Some(&p2.id),
        Some(json!({ "code": "OP-2", "name": "二号关联项目" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let op_id = op_res["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(op_res["data"]["projectId"], p2.id);

    // Not visible from local-default-project
    let (st, list_p1) = json_req(
        &app,
        "GET",
        "/api/other-projects",
        &token,
        Some("local-default-project"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list_p1["data"]["total"], 0);

    // Visible from p2, options/toggle/update/export/template work
    let (st, opts_p2) = json_req(&app, "GET", "/api/other-projects/options", &token, Some(&p2.id), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(opts_p2["data"].as_array().unwrap().len(), 1);

    let (st, tog) = json_req(&app, "POST", &format!("/api/other-projects/{}/toggle", op_id), &token, Some(&p2.id), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(tog["data"]["status"], 0);

    let (st, upd) = json_req(
        &app,
        "PUT",
        &format!("/api/other-projects/{}", op_id),
        &token,
        Some(&p2.id),
        Some(json!({ "name": "二号关联项目改", "version": 1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(upd["data"]["name"], "二号关联项目改");

    // XLSX import validate on subcontractors
    let xlsx = write_xlsx(
        "数据",
        &["分包商名称", "联系人", "状态"],
        &[vec!["新分包商".into(), "赵六".into(), "启用".into()]],
    )
    .unwrap();
    let boundary = "b1subboundary";
    let mp = multipart_file_body(boundary, "subs.xlsx", &xlsx);
    let val_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/subcontractors/import/validate")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", p2.id.as_str())
                .header("content-type", format!("multipart/form-data; boundary={}", boundary))
                .body(Body::from(mp))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(val_res.status(), StatusCode::OK);
    assert_eq!(body_json(val_res).await["data"]["valid"], true);

    // Toggle & delete global subcontractor (switch back to GLOBAL first)
    let _ = json_req(
        &app,
        "PUT",
        "/api/system/params",
        &token,
        None,
        Some(json!([{ "key": "supplier.share.scope", "value": "GLOBAL" }])),
    )
    .await;
    let (st, _) = json_req(&app, "POST", &format!("/api/subcontractors/{}/toggle", sub_id), &token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = json_req(&app, "DELETE", &format!("/api/subcontractors/{}", sub_id), &token, None, None).await;
    assert_eq!(st, StatusCode::OK);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn system_rbac_security_menu_plugins_and_mcp_audit() {
    let (app, store, dir, admin_token) = setup_app().await;

    // 1. Weak password rejected (400)
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/system/users",
        &admin_token,
        None,
        Some(json!({ "username": "u_weak", "password": "123" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 2. Granting SUPER_ADMIN via API blocked (403)
    let (_, roles_res) = json_req(&app, "GET", "/api/system/roles", &admin_token, None, None).await;
    let roles = roles_res["data"].as_array().unwrap();
    let sa_role_id = roles
        .iter()
        .find(|r| r["code"] == "SUPER_ADMIN")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/system/users",
        &admin_token,
        None,
        Some(json!({ "username": "u_sa_try", "password": "StrongPass99", "roleIds": [sa_role_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 3. Create custom role with only system:user + dict:view and assign to user
    let (_, perms_res) = json_req(&app, "GET", "/api/system/permissions", &admin_token, None, None).await;
    let mut picked_perm_ids = Vec::new();
    for grp in perms_res["data"].as_array().unwrap() {
        for item in grp["items"].as_array().unwrap() {
            let code = item["code"].as_str().unwrap();
            if code == "system:user" || code == "dict:view" {
                picked_perm_ids.push(item["id"].as_str().unwrap().to_string());
            }
        }
    }
    assert_eq!(picked_perm_ids.len(), 2);

    let (st, role_res) = json_req(
        &app,
        "POST",
        "/api/system/roles",
        &admin_token,
        None,
        Some(json!({ "code": "USER_ADMIN", "name": "用户管理员", "permissionIds": picked_perm_ids })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let custom_role_id = role_res["data"]["id"].as_str().unwrap().to_string();

    let (st, user_res) = json_req(
        &app,
        "POST",
        "/api/system/users",
        &admin_token,
        None,
        Some(json!({
            "username": "operator1",
            "realName": "操作员",
            "password": "Operator#2026",
            "isSuperAdmin": true,
            "roleIds": [custom_role_id]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(user_res["data"]["isSuperAdmin"], false, "isSuperAdmin must be stripped");
    assert!(user_res["data"].get("password").is_none());
    assert!(user_res["data"].get("passwordHash").is_none());

    // Login as non-super-admin operator1
    let op_token = login_as(&app, "operator1", "Operator#2026").await;

    // Non-super-admin cannot operate on local-admin (403)
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/system/users/local-admin/reset-password",
        &op_token,
        None,
        Some(json!({ "password": "NewStrongPass99" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Non-super-admin cannot access material:view -> 403
    let (st, _) = json_req(&app, "GET", "/api/materials", &op_token, None, None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Non-super-admin accessing project without membership -> 403 code 1411
    let (st, proj_err) = json_req(
        &app,
        "GET",
        "/api/dict/types",
        &op_token,
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "dict:view should allow /api/dict/types");
    let _ = proj_err;

    let p2 = store
        .create_project(&json!({ "code": "P-MEM", "name": "成员隔离项目" }))
        .await
        .unwrap();
    // Add material:view role temporarily? Check /api/subcontractors/options? Let's test via require_project_id on /api/subcontractors with a user lacking project membership -> 403 on perm or let's grant subcontractor:view
    // First test /api/menu RBAC filtering for operator1
    let (st, menu_res) = json_req(&app, "GET", "/api/menu", &op_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    let menu_arr = menu_res["data"].as_array().unwrap();
    assert!(menu_arr.iter().any(|n| n["key"] == "message"), "permissionless message leaf visible");
    assert!(!menu_arr.iter().any(|n| n["key"] == "procurement"), "procurement group dropped when no children permitted");
    let sys_node = menu_arr.iter().find(|n| n["key"] == "system").expect("system group visible");
    let sys_keys: Vec<&str> = sys_node["children"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["key"].as_str())
        .collect();
    assert!(sys_keys.contains(&"system-user"));
    assert!(sys_keys.contains(&"system-dict"));
    assert!(!sys_keys.contains(&"system-params"));

    // 4. SysParams hides ai.apiKey and ignores writes to it
    sqlx::query(
        "INSERT INTO sys_params (id, key, value, remark, version, synced, deleted, created_at, updated_at)
         VALUES ('param-ai-key', 'ai.apiKey', 'sk-secret-123', 'secret', 0, 0, 0, 1, 1)",
    )
    .execute(&store.pool)
    .await
    .unwrap();
    let (st, params_res) = json_req(&app, "GET", "/api/system/params", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    let params_arr = params_res["data"].as_array().unwrap();
    assert!(!params_arr.iter().any(|p| p["key"] == "ai.apiKey"));

    let (st, _) = json_req(
        &app,
        "PUT",
        "/api/system/params",
        &admin_token,
        None,
        Some(json!([{ "key": "ai.apiKey", "value": "overwritten" }])),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let saved_secret: String = sqlx::query_scalar("SELECT value FROM sys_params WHERE key = 'ai.apiKey'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(saved_secret, "sk-secret-123");

    // 5. Plugins endpoint
    let (st, plugins_res) = json_req(&app, "GET", "/api/system/plugins", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(plugins_res["data"]["coreVersion"], "1.1.0");
    assert_eq!(plugins_res["data"]["plugins"][0]["key"], "dev-example");

    // 6. MCP Audit middleware + overview/calls + operation/login logs
    let mcp_req = Request::builder()
        .method("GET")
        .uri("/api/dict/types")
        .header("authorization", format!("Bearer {}", admin_token))
        .header("x-cms-actor", "mcp")
        .header("x-cms-tool", "cms_query")
        .body(Body::empty())
        .unwrap();
    let mcp_res = app.clone().oneshot(mcp_req).await.unwrap();
    assert_eq!(mcp_res.status(), StatusCode::OK);

    let (st, mcp_ov) = json_req(&app, "GET", "/api/system/mcp/overview", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(mcp_ov["data"]["totals"]["calls"].as_i64().unwrap() >= 1);
    assert_eq!(mcp_ov["data"]["tools"][0]["tool"], "cms_query");

    let (st, mcp_calls) = json_req(&app, "GET", "/api/system/mcp/calls?tool=cms_query", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(mcp_calls["data"]["total"].as_i64().unwrap() >= 1);

    let (st, op_logs) = json_req(&app, "GET", "/api/system/logs/operations?actor=mcp", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(op_logs["data"]["total"].as_i64().unwrap() >= 1);

    let (st, login_logs) = json_req(&app, "GET", "/api/system/logs/logins", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(login_logs["data"]["total"].as_i64().unwrap() >= 2);

    // Verify 403/404 project context codes on non-super-admin with subcontractor:view
    let (st, r2) = json_req(
        &app,
        "POST",
        "/api/system/roles",
        &admin_token,
        None,
        Some(json!({ "code": "SUB_VIEW", "name": "分包查看", "permissionIds": ["perm-subcontractor-view"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sub_role_id = r2["data"]["id"].as_str().unwrap().to_string();
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/system/users",
        &admin_token,
        None,
        Some(json!({ "username": "subviewer", "password": "SubViewer99", "roleIds": [sub_role_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sv_token = login_as(&app, "subviewer", "SubViewer99").await;

    let (st, nf_err) = json_req(&app, "GET", "/api/subcontractors", &sv_token, Some("no-such-proj"), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(nf_err["code"], 1410);

    let (st, nm_err) = json_req(&app, "GET", "/api/subcontractors", &sv_token, Some(&p2.id), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(nm_err["code"], 1411);

    let _ = std::fs::remove_dir_all(&dir);
}

#[derive(Clone, Default)]
struct MockS3 {
    objects: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

fn etag_of(bytes: &[u8]) -> String {
    format!("\"{}\"", hex::encode(Sha256::digest(bytes)))
}

async fn mock_put(
    AxState(s3): AxState<MockS3>,
    AxPath((bucket, key)): AxPath<(String, String)>,
    body: Bytes,
) -> HttpResponse<Body> {
    let etag = etag_of(&body);
    s3.objects
        .lock()
        .unwrap()
        .insert(format!("{}/{}", bucket, key), body.to_vec());
    HttpResponse::builder()
        .status(StatusCode::OK)
        .header("etag", etag)
        .body(Body::empty())
        .unwrap()
}

async fn mock_get(
    AxState(s3): AxState<MockS3>,
    AxPath((bucket, key)): AxPath<(String, String)>,
) -> HttpResponse<Body> {
    match s3
        .objects
        .lock()
        .unwrap()
        .get(&format!("{}/{}", bucket, key))
        .cloned()
    {
        Some(bytes) => HttpResponse::builder()
            .status(StatusCode::OK)
            .body(Body::from(bytes))
            .unwrap(),
        None => HttpResponse::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::empty())
            .unwrap(),
    }
}

async fn mock_list(
    AxState(s3): AxState<MockS3>,
    AxPath(bucket): AxPath<String>,
    AxQuery(q): AxQuery<HashMap<String, String>>,
) -> HttpResponse<String> {
    let prefix = q.get("prefix").cloned().unwrap_or_default();
    let full_prefix = format!("{}/{}", bucket, prefix);
    let mut contents = String::new();
    for (full_key, bytes) in s3.objects.lock().unwrap().iter() {
        if full_key.starts_with(&full_prefix) {
            let key = &full_key[bucket.len() + 1..];
            contents.push_str(&format!(
                "<Contents><Key>{}</Key><Size>{}</Size><ETag>{}</ETag></Contents>",
                key,
                bytes.len(),
                etag_of(bytes)
            ));
        }
    }
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult><IsTruncated>false</IsTruncated>{}</ListBucketResult>",
        contents
    );
    HttpResponse::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/xml")
        .body(xml)
        .unwrap()
}

#[tokio::test]
async fn s3_sync_covers_all_batch1_entities_roundtrip() {
    let reg = SyncRegistry::default_registry();
    for kind in SyncEntityKind::ALL {
        assert!(
            reg.get(kind.as_str()).is_some(),
            "missing SyncEntityAdapter for {}",
            kind.as_str()
        );
    }

    let s3_state = MockS3::default();
    let mock = Router::new()
        .route("/:bucket", get(mock_list))
        .route("/:bucket/*key", put(mock_put).get(mock_get))
        .with_state(s3_state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_task = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });

    let dir_a = std::env::temp_dir().join(format!("cms-b1-s3a-{}", Uuid::new_v4().simple()));
    let dir_b = std::env::temp_dir().join(format!("cms-b1-s3b-{}", Uuid::new_v4().simple()));
    let a = LocalStore::open_in_memory(&dir_a).await.unwrap();
    let b = LocalStore::open_in_memory(&dir_b).await.unwrap();
    let cfg = S3Config {
        endpoint: format!("http://{}", addr),
        region: "us-east-1".into(),
        bucket: "cms-b1".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        prefix: "cms/v1".into(),
        force_path_style: true,
    };
    a.save_s3_config(&cfg).await.unwrap();
    b.save_s3_config(&cfg).await.unwrap();

    // Create Batch 1 records on device A
    a.create_dict_type(&json!({ "code": "s3_dt", "name": "同步字典" }))
        .await
        .unwrap();
    a.create_dict_item(&json!({ "typeCode": "s3_dt", "itemCode": "X1", "itemName": "项1" }))
        .await
        .unwrap();
    let mb = a
        .create_material_base(&json!({ "name": "同步钢筋", "spec": "Φ18", "unit": "吨(t)" }))
        .await
        .unwrap();
    let sub = a
        .create_subcontractor(&json!({ "name": "同步分包商" }), None)
        .await
        .unwrap();
    let op = a
        .create_other_project(&json!({ "code": "S3OP", "name": "同步他项" }), None)
        .await
        .unwrap();
    let role = a
        .create_role(&json!({ "code": "S3_ROLE", "name": "同步角色" }))
        .await
        .unwrap();
    let u = a
        .create_user(&json!({ "username": "s3user", "password": "SyncUser99", "roleIds": [role.id] }), true)
        .await
        .unwrap();
    a.save_sys_params(&[json!({ "key": "s3.custom.flag", "value": "yes" })])
        .await
        .unwrap();

    let ra = run_sync(&a).await.unwrap();
    assert!(ra.errors.is_empty(), "push errors: {:?}", ra.errors);
    assert!(ra.pushed >= 8, "pushed={}", ra.pushed);

    let rb = run_sync(&b).await.unwrap();
    assert!(rb.errors.is_empty(), "pull errors: {:?}", rb.errors);
    assert!(rb.pulled >= 8, "pulled={}", rb.pulled);

    assert!(b.get_dict_type_by_code("s3_dt").await.unwrap().is_some());
    assert_eq!(b.list_dict_items(Some("s3_dt"), None, None).await.unwrap().len(), 1);
    assert!(b.get_material_base(&mb.id).await.unwrap().is_some());
    assert!(b.get_subcontractor(&sub.id, None).await.unwrap().is_some());
    assert!(b.get_other_project(&op.id, None).await.unwrap().is_some());
    assert!(b.get_role(&role.id).await.unwrap().is_some());
    assert!(b.find_user_by_id(&u.id).await.unwrap().is_some());
    assert!(b
        .list_sys_params()
        .await
        .unwrap()
        .iter()
        .any(|p| p.key == "s3.custom.flag" && p.value.as_deref() == Some("yes")));

    server_task.abort();
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[tokio::test]
async fn batch1_project_isolation_and_rbac_boundaries() {
    let (app, store, dir, admin_token) = setup_app().await;

    // Create two projects and a contract in local-default-project
    let p2 = store
        .create_project(&json!({ "code": "P-ISO-2", "name": "隔离测试项目2" }))
        .await
        .unwrap();
    let contract = store
        .create_contract(
            &json!({ "name": "隔离测试合同", "contractCode": "HT-ISO-1" }),
            Some("local-default-project"),
        )
        .await
        .unwrap();
    let mb = store
        .create_material_base(&json!({ "name": "隔离钢材", "spec": "Q235", "unit": "吨(t)" }))
        .await
        .unwrap();
    let cm = store
        .create_contract_material(
            &json!({
                "contractId": contract.id,
                "materialBaseId": mb.id,
                "unit": "吨(t)",
                "qty": 5,
                "priceBeforeTax": 1000,
                "taxRatePct": 13
            }),
            Some("local-default-project"),
        )
        .await
        .unwrap();

    // 1. Missing x-project-id -> HTTP 400 with code 1412 across all @ProjectId routes
    let missing_pid_routes = [
        ("GET", format!("/api/contract-materials?contractId={}", contract.id), None),
        ("GET", "/api/contract-materials/all".to_string(), None),
        (
            "POST",
            "/api/contract-materials".to_string(),
            Some(json!({
                "contractId": contract.id,
                "materialBaseId": mb.id,
                "unit": "吨(t)",
                "projectId": "local-default-project"
            })),
        ),
        (
            "POST",
            "/api/contract-materials/derive".to_string(),
            Some(json!({
                "contractId": contract.id,
                "materialIds": [mb.id],
                "projectId": "local-default-project"
            })),
        ),
        ("GET", format!("/api/contract-materials/export?contractId={}", contract.id), None),
        (
            "PUT",
            "/api/contract-materials/sort".to_string(),
            Some(json!({ "items": [{ "id": cm.id, "sortOrder": 1 }] })),
        ),
        (
            "PUT",
            format!("/api/contract-materials/{}", cm.id),
            Some(json!({ "qty": 6, "version": 0 })),
        ),
        ("DELETE", format!("/api/contract-materials/{}", cm.id), None),
    ];
    for (method, uri, body) in missing_pid_routes {
        let (st, res) = json_req(&app, method, &uri, &admin_token, None, body).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{} {} should be 400", method, uri);
        assert_eq!(res["code"], 1412, "{} {} should return code 1412", method, uri);
    }

    // 1b. GLOBAL 模式下 subcontractors / other-projects 无需 x-project-id；PROJECT 模式下强校验 400
    let (st_global_sub, _) = json_req(&app, "GET", "/api/subcontractors", &admin_token, None, None).await;
    assert_eq!(st_global_sub, StatusCode::OK, "GLOBAL scope should allow GET /api/subcontractors without x-project-id");
    let (st_set_proj, _) = json_req(
        &app,
        "PUT",
        "/api/system/params",
        &admin_token,
        None,
        Some(json!([{ "key": "supplier.share.scope", "value": "PROJECT" }])),
    )
    .await;
    assert_eq!(st_set_proj, StatusCode::OK);
    for (method, uri, body) in [
        ("GET", "/api/subcontractors", None),
        ("GET", "/api/subcontractors/options", None),
        ("GET", "/api/subcontractors/export", None),
        ("POST", "/api/subcontractors", Some(json!({ "name": "无头分包商", "projectId": "local-default-project" }))),
        ("GET", "/api/other-projects", None),
        ("GET", "/api/other-projects/options", None),
        ("GET", "/api/other-projects/export", None),
        ("POST", "/api/other-projects", Some(json!({ "name": "无头他项", "projectId": "local-default-project" }))),
    ] {
        let (st, res) = json_req(&app, method, uri, &admin_token, None, body).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "PROJECT scope {} {} should be 400", method, uri);
        assert_eq!(res["code"], 1412, "PROJECT scope {} {} should return code 1412", method, uri);
    }
    let _ = json_req(
        &app,
        "PUT",
        "/api/system/params",
        &admin_token,
        None,
        Some(json!([{ "key": "supplier.share.scope", "value": "GLOBAL" }])),
    )
    .await;

    // 2. ?projectId= query fallback works for window.open GET downloads & lists
    let exp_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/contract-materials/export?contractId={}&projectId=local-default-project",
                    contract.id
                ))
                .header("authorization", format!("Bearer {}", admin_token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(exp_res.status(), StatusCode::OK);

    // 3. Cross-project IDOR on contract-materials returns 404 when accessed with p2
    let (st, _) = json_req(
        &app,
        "GET",
        &format!("/api/contract-materials?contractId={}", contract.id),
        &admin_token,
        Some(&p2.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _) = json_req(
        &app,
        "PUT",
        "/api/contract-materials/sort",
        &admin_token,
        Some(&p2.id),
        Some(json!({ "items": [{ "id": cm.id, "sortOrder": 2 }] })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _) = json_req(
        &app,
        "DELETE",
        &format!("/api/contract-materials/{}", cm.id),
        &admin_token,
        Some(&p2.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // 4. Non-member 403 (code 1411) & permission denied 403 (code 40300) & disabled role
    let (st, r_mat) = json_req(
        &app,
        "POST",
        "/api/system/roles",
        &admin_token,
        None,
        Some(json!({ "code": "MAT_ONLY", "name": "仅物资查看", "permissionIds": ["perm-material-view"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let mat_role_id = r_mat["data"]["id"].as_str().unwrap().to_string();

    let (st, _) = json_req(
        &app,
        "POST",
        "/api/system/users",
        &admin_token,
        None,
        Some(json!({ "username": "mat_viewer", "password": "MatViewer99", "roleIds": [mat_role_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let mv_token = login_as(&app, "mat_viewer", "MatViewer99").await;

    // Non-member accessing local-default-project -> 403 code 1411
    let (st, nm_res) = json_req(
        &app,
        "GET",
        "/api/contract-materials/all",
        &mv_token,
        Some("local-default-project"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(nm_res["code"], 1411);

    // Lacking permission -> 403 code 40300 across Batch 1 endpoints
    for (method, uri) in [
        ("GET", "/api/dict/types"),
        ("POST", "/api/materials"),
        ("GET", "/api/subcontractors"),
        ("GET", "/api/other-projects"),
        ("GET", "/api/system/users"),
        ("GET", "/api/system/roles"),
        ("GET", "/api/system/params"),
        ("GET", "/api/system/logs/operations"),
        ("GET", "/api/system/plugins"),
        ("GET", "/api/system/mcp/overview"),
    ] {
        let (st, perm_res) = json_req(&app, method, uri, &mv_token, Some("local-default-project"), Some(json!({}))).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{} {} should be 403", method, uri);
        assert_eq!(perm_res["code"], 40300, "{} {} should return 40300", method, uri);
    }

    // Disabling role revokes its permissions immediately
    let (st, _) = json_req(
        &app,
        "PUT",
        &format!("/api/system/roles/{}", mat_role_id),
        &admin_token,
        None,
        Some(json!({ "status": 0 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, dis_res) = json_req(&app, "GET", "/api/materials", &mv_token, None, None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(dis_res["code"], 40300);

    // 5. PROJECT-scoped Subcontractor fail-closed without x-project-id on :id routes
    let _ = json_req(
        &app,
        "PUT",
        "/api/system/params",
        &admin_token,
        None,
        Some(json!([{ "key": "supplier.share.scope", "value": "PROJECT" }])),
    )
    .await;
    let (st, sc_p2) = json_req(
        &app,
        "POST",
        "/api/subcontractors",
        &admin_token,
        Some(&p2.id),
        Some(json!({ "name": "二号分包" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sc_p2_id = sc_p2["data"]["id"].as_str().unwrap().to_string();

    let (st, fc_res) = json_req(
        &app,
        "GET",
        &format!("/api/subcontractors/{}", sc_p2_id),
        &admin_token,
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(fc_res["code"], 1412);

    let (st, _) = json_req(
        &app,
        "GET",
        &format!("/api/subcontractors/{}", sc_p2_id),
        &admin_token,
        Some("local-default-project"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn batch1_optimistic_lock_409_and_token_revocation() {
    let (app, store, dir, admin_token) = setup_app().await;

    let mb = store
        .create_material_base(&json!({ "name": "锁测试材料", "spec": "S1", "unit": "件" }))
        .await
        .unwrap();
    let contract = store
        .create_contract(&json!({ "name": "锁测试合同" }), Some("local-default-project"))
        .await
        .unwrap();
    let cm = store
        .create_contract_material(
            &json!({ "contractId": contract.id, "materialBaseId": mb.id, "unit": "件", "qty": 1, "priceBeforeTax": 10 }),
            Some("local-default-project"),
        )
        .await
        .unwrap();
    let sub = store
        .create_subcontractor(&json!({ "name": "锁测试分包商" }), None)
        .await
        .unwrap();
    let op = store
        .create_other_project(&json!({ "name": "锁测试他项" }), None)
        .await
        .unwrap();

    // Missing version and stale version -> 409 code 40900 across all 4 versioned resources
    for (uri, pid) in [
        (format!("/api/materials/{}", mb.id), None),
        (format!("/api/contract-materials/{}", cm.id), Some("local-default-project")),
        (format!("/api/subcontractors/{}", sub.id), None),
        (format!("/api/other-projects/{}", op.id), None),
    ] {
        let (st_missing, r_missing) = json_req(&app, "PUT", &uri, &admin_token, pid, Some(json!({ "remark": "no-ver" }))).await;
        assert_eq!(st_missing, StatusCode::CONFLICT, "{} missing version", uri);
        assert_eq!(r_missing["code"], 40900);

        let (st_stale, r_stale) = json_req(
            &app,
            "PUT",
            &uri,
            &admin_token,
            pid,
            Some(json!({ "remark": "bad-ver", "version": 42 })),
        )
        .await;
        assert_eq!(st_stale, StatusCode::CONFLICT, "{} stale version", uri);
        assert_eq!(r_stale["code"], 40900);
    }

    // Token revocation on password reset and disable
    let (st, u_res) = json_req(
        &app,
        "POST",
        "/api/system/users",
        &admin_token,
        None,
        Some(json!({ "username": "tok_user", "password": "TokUser#2026" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let uid = u_res["data"]["id"].as_str().unwrap().to_string();
    let tok1 = login_as(&app, "tok_user", "TokUser#2026").await;

    let (st, _) = json_req(&app, "GET", "/api/menu", &tok1, None, None).await;
    assert_eq!(st, StatusCode::OK);

    // Reset password increments tokenVersion -> tok1 becomes 401
    let (st, _) = json_req(
        &app,
        "POST",
        &format!("/api/system/users/{}/reset-password", uid),
        &admin_token,
        None,
        Some(json!({ "password": "TokUser#2027" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = json_req(&app, "GET", "/api/menu", &tok1, None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Login with new password succeeds, then disabling user revokes tok2
    let tok2 = login_as(&app, "tok_user", "TokUser#2027").await;
    let (st, _) = json_req(
        &app,
        "PUT",
        &format!("/api/system/users/{}", uid),
        &admin_token,
        None,
        Some(json!({ "status": 0 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = json_req(&app, "GET", "/api/menu", &tok2, None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn batch1_pagination_sql_injection_and_secret_masking() {
    let (app, store, dir, admin_token) = setup_app().await;

    // 1. Pagination bounds
    let (st, p_bad) = json_req(&app, "GET", "/api/dict/types?page=0&pageSize=9999", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(p_bad["data"]["page"], 1);
    assert_eq!(p_bad["data"]["pageSize"], 500);

    let (st, _) = json_req(&app, "GET", "/api/dict/types?page=10001", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, mcp_cap) = json_req(&app, "GET", "/api/system/mcp/calls?page=-3&pageSize=999", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mcp_cap["data"]["page"], 1);
    assert_eq!(mcp_cap["data"]["pageSize"], 100);

    // 2. SQL injection payloads in keyword filters
    let sqli = "' OR 1=1 -- '; DROP TABLE dict_types; --";
    let encoded_sqli = "keyword=%27%20OR%201%3D1%20--%20%3B%20DROP%20TABLE%20dict_types%3B%20--";
    for uri in [
        format!("/api/dict/types?{}", encoded_sqli),
        format!("/api/dict/items?{}", encoded_sqli),
        format!("/api/materials?{}", encoded_sqli),
        format!("/api/subcontractors?{}", encoded_sqli),
        format!("/api/other-projects?{}", encoded_sqli),
        format!("/api/system/users?{}", encoded_sqli),
        format!("/api/system/logs/operations?{}", encoded_sqli),
        format!("/api/system/logs/logins?{}", encoded_sqli),
    ] {
        let (st, res) = json_req(&app, "GET", &uri, &admin_token, Some("local-default-project"), None).await;
        assert_eq!(st, StatusCode::OK, "SQLi probe failed on {} ({})", uri, sqli);
        assert_eq!(res["code"], 0);
    }
    // Verify dict_types still intact
    let (st, dt_check) = json_req(&app, "GET", "/api/dict/types", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(dt_check["data"]["total"].as_i64().unwrap() > 10);

    // 3. Secret masking on sys_params (both ai.apiKey and s3_secret), auth/profile, and user endpoints
    sqlx::query(
        "INSERT INTO sys_params (id, key, value, remark, version, synced, deleted, created_at, updated_at)
         VALUES ('p-s3-sec', 's3_secret', 'super-s3-secret-val', 's3', 0, 0, 0, 1, 1)",
    )
    .execute(&store.pool)
    .await
    .unwrap();
    let (st, params_res) = json_req(&app, "GET", "/api/system/params", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    let params_str = params_res.to_string();
    assert!(!params_str.contains("super-s3-secret-val"));
    assert!(!params_str.contains("s3_secret"));

    let (st, _) = json_req(
        &app,
        "PUT",
        "/api/system/params",
        &admin_token,
        None,
        Some(json!([{ "key": "s3_secret", "value": "tampered" }])),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let s3_val: String = sqlx::query_scalar("SELECT value FROM sys_params WHERE key = 's3_secret'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(s3_val, "super-s3-secret-val");

    let (st, prof_res) = json_req(&app, "GET", "/api/auth/profile", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(prof_res["data"].get("password").is_none());
    assert!(prof_res["data"].get("passwordHash").is_none());
    assert!(!prof_res.to_string().contains("super-s3-secret-val"));

    let (st, users_res) = json_req(&app, "GET", "/api/system/users", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    let users_str = users_res.to_string();
    assert!(!users_str.contains("passwordHash"));
    assert!(!users_str.contains("password_hash"));
    assert!(!users_str.contains("$2b$"));

    // Operation logs mask passwords on user creation
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/system/users",
        &admin_token,
        None,
        Some(json!({ "username": "log_mask_u", "password": "MyVerySecretPw99" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, logs_res) = json_req(&app, "GET", "/api/system/logs/operations?keyword=system/users", &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(!logs_res.to_string().contains("MyVerySecretPw99"));

    let _ = std::fs::remove_dir_all(&dir);
}

fn build_deflate_xlsx_with_shared_strings(shared: &[&str], rows: &[Vec<(usize, &str, bool)>]) -> Vec<u8> {
    use crc::{Crc, CRC_32_ISO_HDLC};
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    let mut sst = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#);
    for s in shared {
        sst.push_str(&format!("<si><t>{}</t></si>", s));
    }
    sst.push_str("</sst>");

    let mut sheet = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#);
    for (r_idx, row) in rows.iter().enumerate() {
        let r_num = r_idx + 1;
        sheet.push_str(&format!("<row r=\"{}\">", r_num));
        for (c_idx, val, is_shared) in row {
            let col = (b'A' + (*c_idx as u8)) as char;
            if *is_shared {
                sheet.push_str(&format!("<c r=\"{}{}\" t=\"s\"><v>{}</v></c>", col, r_num, val));
            } else {
                sheet.push_str(&format!("<c r=\"{}{}\"><v>{}</v></c>", col, r_num, val));
            }
        }
        sheet.push_str("</row>");
    }
    sheet.push_str("</sheetData></worksheet>");

    let raw_files: Vec<(&str, Vec<u8>)> = vec![
        (
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#.to_vec(),
        ),
        ("xl/sharedStrings.xml", sst.into_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.into_bytes()),
    ];

    let crc32 = Crc::<u32>::new(&CRC_32_ISO_HDLC);
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in &raw_files {
        let crc = crc32.checksum(data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).unwrap();
        let comp = enc.finish().unwrap();
        let off = out.len() as u32;
        let nb = name.as_bytes();

        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes()); // Deflate method 8
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0x5421u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nb);
        out.extend_from_slice(&comp);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&8u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0x5421u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&off.to_le_bytes());
        central.extend_from_slice(nb);
    }
    let cd_off = out.len() as u32;
    let cd_len = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(raw_files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(raw_files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[tokio::test]
async fn batch1_xlsx_deflate_shared_strings_and_roundtrips() {
    let (app, store, dir, token) = setup_app().await;

    // 1. Deflate-compressed XLSX with sharedStrings (t="s") + numeric cell
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/dict/types",
        &token,
        None,
        Some(json!({ "code": "deflate_dt", "name": "压缩导入测试" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let deflate_xlsx = build_deflate_xlsx_with_shared_strings(
        &["字典项编码", "字典项名称", "排序号", "状态", "DF_1", "压缩项一", "启用"],
        &[
            vec![(0, "0", true), (1, "1", true), (2, "2", true), (3, "3", true)],
            vec![(0, "4", true), (1, "5", true), (2, "7", false), (3, "6", true)],
        ],
    );
    let boundary = "b1deflate";
    let mp = multipart_file_body(boundary, "deflate.xlsx", &deflate_xlsx);
    let imp_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/dict/import?typeCode=deflate_dt")
                .header("authorization", format!("Bearer {}", token))
                .header("content-type", format!("multipart/form-data; boundary={}", boundary))
                .body(Body::from(mp))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(imp_res.status(), StatusCode::OK);
    let imp_json = body_json(imp_res).await;
    assert_eq!(imp_json["data"]["created"], 1);
    let (_, items_res) = json_req(&app, "GET", "/api/dict/items?typeCode=deflate_dt", &token, None, None).await;
    assert_eq!(items_res["data"][0]["itemCode"], "DF_1");
    assert_eq!(items_res["data"][0]["sortOrder"], 7);

    // 2. Dangerous extension blocked on import
    let bad_mp = multipart_file_body("b1badext", "evil.html", b"<script>alert(1)</script>");
    let bad_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/materials/import")
                .header("authorization", format!("Bearer {}", token))
                .header("content-type", "multipart/form-data; boundary=b1badext")
                .body(Body::from(bad_mp))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_res.status(), StatusCode::BAD_REQUEST);

    // 3. MaterialBase export formula-injection sanitization & export -> import roundtrip
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/materials",
        &token,
        None,
        Some(json!({
            "name": "=CMD|'/c calc'!A0",
            "spec": "RT-FORMULA",
            "unit": "吨(t)",
            "isAsset": false,
            "isSafetyMaterial": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/materials",
        &token,
        None,
        Some(json!({
            "name": "RT-Material",
            "spec": "RT-1",
            "unit": "吨(t)",
            "isAsset": false,
            "isSafetyMaterial": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let mb_exp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/materials/export")
                .header("authorization", format!("Bearer {}", token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(mb_exp.status(), StatusCode::OK);
    let mb_xlsx = body_bytes(mb_exp).await;
    let parsed_rows = cms_server::local::ooxml::read_xlsx_or_csv(&mb_xlsx, "export.xlsx").unwrap();
    assert!(
        parsed_rows.iter().any(|r| r.iter().any(|c| c == "'=CMD|'/c calc'!A0")),
        "expected formula cell to be sanitized in xlsx export: {:?}",
        parsed_rows
    );
    let mb_imp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/materials/import")
                .header("authorization", format!("Bearer {}", token))
                .header("content-type", "multipart/form-data; boundary=b1mbexp")
                .body(Body::from(multipart_file_body("b1mbexp", "export.xlsx", &mb_xlsx)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(mb_imp.status(), StatusCode::OK);
    let mb_imp_json = body_json(mb_imp).await;
    assert_eq!(mb_imp_json["data"]["updated"], 1);

    // 4. ContractMaterials CSV formula neutralization & import validation
    let contract = store
        .create_contract(&json!({ "name": "CSV导入合同", "contractCode": "HT-CSV-1" }), Some("local-default-project"))
        .await
        .unwrap();
    let mb_list = store.material_base_options(None).await.unwrap();
    let mb_id = mb_list[0].id.clone();
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/contract-materials",
        &token,
        Some("local-default-project"),
        Some(json!({
            "contractId": contract.id,
            "materialBaseId": mb_id,
            "unit": "吨(t)",
            "qty": 2,
            "priceBeforeTax": 100,
            "taxRatePct": 13,
            "remark": "=1+1"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let csv_exp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/contract-materials/export?contractId={}&format=csv", contract.id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", "local-default-project")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(csv_exp.status(), StatusCode::OK);
    let csv_str = String::from_utf8_lossy(&body_bytes(csv_exp).await).to_string();
    assert!(csv_str.contains("'=1+1"), "CSV formula injection must be neutralized");

    // 5. Dict item delete/disable blocked when referenced by MaterialBase
    let (_, unit_items) = json_req(&app, "GET", "/api/dict/items?typeCode=measurement_unit", &token, None, None).await;
    let ton_id = unit_items["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["itemCode"] == "T")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, usage) = json_req(&app, "GET", &format!("/api/dict/items/usage/{}", ton_id), &token, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(usage["data"]["count"].as_i64().unwrap() >= 1);
    let (st, _) = json_req(&app, "POST", &format!("/api/dict/items/{}/toggle", ton_id), &token, None, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = json_req(&app, "DELETE", &format!("/api/dict/items/{}", ton_id), &token, None, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn batch1_s3_sync_soft_delete_and_secret_exclusion() {
    let s3_state = MockS3::default();
    let mock = Router::new()
        .route("/:bucket", get(mock_list))
        .route("/:bucket/*key", put(mock_put).get(mock_get))
        .with_state(s3_state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_task = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });

    let dir_a = std::env::temp_dir().join(format!("cms-b1-s3sec-a-{}", Uuid::new_v4().simple()));
    let dir_b = std::env::temp_dir().join(format!("cms-b1-s3sec-b-{}", Uuid::new_v4().simple()));
    let a = LocalStore::open_in_memory(&dir_a).await.unwrap();
    let b = LocalStore::open_in_memory(&dir_b).await.unwrap();
    let cfg = S3Config {
        endpoint: format!("http://{}", addr),
        region: "us-east-1".into(),
        bucket: "cms-sec".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        prefix: "cms/v1".into(),
        force_path_style: true,
    };
    a.save_s3_config(&cfg).await.unwrap();
    b.save_s3_config(&cfg).await.unwrap();

    // Insert secret params on A and a material
    sqlx::query(
        "INSERT INTO sys_params (id, key, value, remark, version, synced, deleted, created_at, updated_at)
         VALUES ('sec-1', 'ai.apiKey', 'sk-never-sync', 'secret', 0, 0, 0, 1, 1),
                ('sec-2', 's3_secret', 's3-never-sync', 'secret', 0, 0, 0, 1, 1)",
    )
    .execute(&a.pool)
    .await
    .unwrap();
    let mb = a
        .create_material_base(&json!({ "name": "可删同步材料", "spec": "D1", "unit": "件" }))
        .await
        .unwrap();

    let ra = run_sync(&a).await.unwrap();
    assert!(ra.errors.is_empty());
    let rb = run_sync(&b).await.unwrap();
    assert!(rb.errors.is_empty());

    // Secrets must NEVER appear in S3 objects or on device B
    for (_k, bytes) in s3_state.objects.lock().unwrap().iter() {
        let s = String::from_utf8_lossy(bytes);
        assert!(!s.contains("sk-never-sync"), "ai.apiKey leaked to S3");
        assert!(!s.contains("s3-never-sync"), "s3_secret leaked to S3");
        assert!(!s.contains("$2b$"), "password hash leaked to S3");
    }
    let b_sec_cnt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sys_params WHERE key IN ('ai.apiKey', 's3_secret')")
        .fetch_one(&b.pool)
        .await
        .unwrap();
    assert_eq!(b_sec_cnt, 0);
    assert!(b.get_material_base(&mb.id).await.unwrap().is_some());

    // Soft delete on A propagates to B
    a.remove_material_base(&mb.id).await.unwrap();
    run_sync(&a).await.unwrap();
    run_sync(&b).await.unwrap();
    assert!(b.get_material_base(&mb.id).await.unwrap().is_none(), "soft delete must propagate via S3");

    server_task.abort();
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[tokio::test]
async fn bug_deleted_user_cannot_login_or_reuse_username() {
    let (app, _store, dir, admin_token) = setup_app().await;

    let (st, created) = json_req(
        &app,
        "POST",
        "/api/system/users",
        &admin_token,
        None,
        Some(json!({ "username": "temp_alice", "password": "TempAlice#99" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let alice_id = created["data"]["id"].as_str().unwrap().to_string();
    let alice_tok = login_as(&app, "temp_alice", "TempAlice#99").await;

    // Delete user
    let (st, _) = json_req(&app, "DELETE", &format!("/api/system/users/{}", alice_id), &admin_token, None, None).await;
    assert_eq!(st, StatusCode::OK);

    // 1. Deleted user's existing JWT must be rejected (401)
    let (st, _) = json_req(&app, "GET", "/api/menu", &alice_tok, None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "deleted user JWT must be rejected");

    // 2. Deleted user must NOT be able to log in again (401)
    let login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "username": "temp_alice", "password": "TempAlice#99" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        login_res.status(),
        StatusCode::UNAUTHORIZED,
        "deleted user must NOT be able to login"
    );

    // 3. Re-creating user with the same username must succeed (matching NestJS hard-delete)
    let (st, _) = json_req(
        &app,
        "POST",
        "/api/system/users",
        &admin_token,
        None,
        Some(json!({ "username": "temp_alice", "password": "TempAlice#100" })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "re-creating user with previously deleted username should succeed"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn bug_operation_log_middleware_preserves_json_body_over_64kb() {
    let (app, _store, dir, admin_token) = setup_app().await;

    let big_remark = "x".repeat(70 * 1024);
    let req = Request::builder()
        .method("POST")
        .uri("/api/dict/types")
        .header("authorization", format!("Bearer {}", admin_token))
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "code": "big_remark_dt", "name": "大备注测试", "remark": big_remark }).to_string(),
        ))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let st = res.status();
    let raw = body_bytes(res).await;
    assert_eq!(
        st,
        StatusCode::OK,
        "JSON payload >64KB must not be dropped by operation_log_middleware: {}",
        String::from_utf8_lossy(&raw)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn bug_derive_contract_materials_deduplicates_material_ids() {
    let (app, store, dir, admin_token) = setup_app().await;

    let mb = store
        .create_material_base(&json!({ "name": "重复派生测试", "spec": "DD1", "unit": "件" }))
        .await
        .unwrap();
    let contract = store
        .create_contract(&json!({ "name": "重复派生合同" }), Some("local-default-project"))
        .await
        .unwrap();

    let (st, res) = json_req(
        &app,
        "POST",
        "/api/contract-materials/derive",
        &admin_token,
        Some("local-default-project"),
        Some(json!({ "contractId": contract.id, "materialIds": [mb.id, mb.id] })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "duplicate materialIds in derive must be deduplicated like Prisma IN (...): {:?}",
        res
    );
    assert_eq!(res["data"]["created"], 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn audit6_offline_create_child_entity_rejects_cross_project_parent() {
    let (_app, store, dir, _admin_token) = setup_app().await;

    let other_proj = store
        .create_project(&json!({ "name": "Other Project", "code": "PRJ-OTHER" }))
        .await
        .unwrap();
    let other_contract = store
        .create_contract(&json!({ "name": "Other Contract" }), Some(&other_proj.id))
        .await
        .unwrap();
    let mb = store
        .create_material_base(&json!({ "name": "跨项目物资", "spec": "X1", "unit": "吨" }))
        .await
        .unwrap();

    let res = store
        .apply_offline_intents(
            "local-default-project",
            "local-admin",
            None,
            &[json!({
                "id": "intent-idor-cm-1",
                "deviceId": "dev-idor",
                "idempotencyKey": "idem-idor-cm-1",
                "entityType": "contractMaterial",
                "entityId": "cm-idor-1",
                "op": "CREATE",
                "clientAt": 1_700_000_000_000i64,
                "payload": {
                    "contractId": other_contract.id,
                    "materialBaseId": mb.id,
                    "unit": "吨",
                    "qty": 5
                }
            })],
        )
        .await
        .unwrap();
    assert_eq!(res["results"][0]["status"], "REJECTED");
    assert_eq!(res["results"][0]["errorCode"], "APPLY_ERROR");

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM contract_materials WHERE id = 'cm-idor-1'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn audit6_resolve_conflict_take_mine_applies_latest_round() {
    let (_app, store, dir, _admin_token) = setup_app().await;

    let contract = store
        .create_contract(&json!({ "name": "Initial Name" }), Some("local-default-project"))
        .await
        .unwrap();
    // Server advances to version 1
    store
        .update_contract(&contract.id, &json!({ "name": "Server V1", "version": 0 }))
        .await
        .unwrap();

    // Round 1 offline edit with stale baseVersion=0 -> CONFLICT
    let r1 = store
        .apply_offline_intents(
            "local-default-project",
            "local-admin",
            None,
            &[json!({
                "id": "intent-round-1",
                "deviceId": "dev-round-1",
                "idempotencyKey": "idem-round-1",
                "entityType": "Contract",
                "entityId": contract.id,
                "op": "UPDATE",
                "baseVersion": 0,
                "clientAt": 1_700_000_001_000i64,
                "payload": { "name": "Round 1 Name" }
            })],
        )
        .await
        .unwrap();
    assert_eq!(r1["results"][0]["status"], "CONFLICT");
    let conflict_id = r1["results"][0]["conflictId"].as_str().unwrap().to_string();

    // Round 2 offline edit on the same entity -> appends round 2 to the open conflict chain
    let r2 = store
        .apply_offline_intents(
            "local-default-project",
            "local-admin",
            None,
            &[json!({
                "id": "intent-round-2",
                "deviceId": "dev-round-2",
                "idempotencyKey": "idem-round-2",
                "entityType": "Contract",
                "entityId": contract.id,
                "op": "UPDATE",
                "baseVersion": 0,
                "clientAt": 1_700_000_002_000i64,
                "payload": { "name": "Round 2 Latest Name" }
            })],
        )
        .await
        .unwrap();
    assert_eq!(r2["results"][0]["status"], "CONFLICT");

    let resolved = store
        .resolve_conflict("local-default-project", &conflict_id, "local-admin", "TAKE_MINE")
        .await
        .unwrap();
    assert_eq!(resolved.status, "RESOLVED");

    let updated = store
        .get_contract(&contract.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.name, "Round 2 Latest Name");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn audit6_offline_create_all_child_entities_reject_cross_project_parent() {
    let (_app, store, dir, _admin_token) = setup_app().await;
    let other_proj = store
        .create_project(&json!({ "name": "Other Proj 2", "code": "PRJ-O2" }))
        .await
        .unwrap();
    let other_contract = store
        .create_contract(&json!({ "name": "Other C2" }), Some(&other_proj.id))
        .await
        .unwrap();
    let other_settlement = store
        .create_settlement(&json!({ "contractId": other_contract.id, "settleDate": "2026-12-01" }), &other_proj.id)
        .await
        .unwrap();
    let mb = store
        .create_material_base(&json!({ "name": "跨项目物资2", "spec": "X2", "unit": "件" }))
        .await
        .unwrap();

    let intents = vec![
        json!({
            "id": "i-si", "deviceId": "d1", "idempotencyKey": "k-si",
            "entityType": "settlementItem", "entityId": "si-1", "op": "CREATE", "clientAt": 1_700_000_010_000i64,
            "payload": { "settlementId": other_settlement.id, "materialBaseId": mb.id, "qty": 1 }
        }),
        json!({
            "id": "i-fc", "deviceId": "d1", "idempotencyKey": "k-fc",
            "entityType": "factoringCost", "entityId": "fc-1", "op": "CREATE", "clientAt": 1_700_000_010_001i64,
            "payload": { "contractId": other_contract.id, "financingAmount": 100 }
        }),
        json!({
            "id": "i-opay", "deviceId": "d1", "idempotencyKey": "k-opay",
            "entityType": "overduePayable", "entityId": "opay-1", "op": "CREATE", "clientAt": 1_700_000_010_002i64,
            "payload": { "contractId": other_contract.id, "settlementMonth": "2026-12" }
        }),
        json!({
            "id": "i-opmt", "deviceId": "d1", "idempotencyKey": "k-opmt",
            "entityType": "overduePayment", "entityId": "opmt-1", "op": "CREATE", "clientAt": 1_700_000_010_003i64,
            "payload": { "contractId": other_contract.id, "amount": 50 }
        }),
        json!({
            "id": "i-cf", "deviceId": "d1", "idempotencyKey": "k-cf",
            "entityType": "contractFulfillment", "entityId": "cf-1", "op": "CREATE", "clientAt": 1_700_000_010_004i64,
            "payload": { "contractId": other_contract.id, "title": "跨项目履约" }
        }),
    ];

    let res = store
        .apply_offline_intents("local-default-project", "local-admin", None, &intents)
        .await
        .unwrap();
    let results = res["results"].as_array().unwrap();
    assert_eq!(results.len(), 5);
    for r in results {
        assert_eq!(r["status"], "REJECTED", "expected REJECTED for {:?}", r);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn audit6_archive_file_includes_csp_sandbox_header() {
    let (app, store, dir, admin_token) = setup_app().await;
    let contract = store
        .create_contract(&json!({ "name": "归档测试合同", "contractCode": "HT-ARC-1" }), Some("local-default-project"))
        .await
        .unwrap();
    let up_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/files/upload")
                .header("authorization", format!("Bearer {}", admin_token))
                .header("x-project-id", "local-default-project")
                .header("content-type", "multipart/form-data; boundary=b1arc")
                .body(Body::from(multipart_file_body("b1arc", "test-arc.txt", b"Signed contract content")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(up_resp.status(), StatusCode::OK);
    let up_json = body_json(up_resp).await;
    let rel_key = up_json["data"][0]["key"].as_str().unwrap().to_string();

    sqlx::query("UPDATE contracts SET signed_file_path = ?, archived_at = 1700000000000, status = 'ACTIVE' WHERE id = ?")
        .bind(&rel_key)
        .bind(&contract.id)
        .execute(&store.pool)
        .await
        .unwrap();

    let (tst, tree) = json_req(&app, "GET", "/api/archive/entries", &admin_token, Some("local-default-project"), None).await;
    assert_eq!(tst, StatusCode::OK);
    let file_path = tree["data"]["groups"]
        .as_array()
        .and_then(|groups| {
            groups.iter().find_map(|g| {
                g["items"].as_array().and_then(|items| {
                    items.iter().find_map(|it| {
                        if it.get("fileName").and_then(|v| v.as_str()) == Some("test-arc.txt") {
                            it.get("zipPath").and_then(|v| v.as_str()).map(|s| s.to_string())
                        } else {
                            None
                        }
                    })
                })
            })
        })
        .unwrap_or_else(|| panic!("archive groups missing test-arc.txt: {:?}", tree));
    let enc_path: String = file_path
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{:02X}", b),
        })
        .collect();
    let resp = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/archive/file?projectId=local-default-project&path={}", enc_path))
                .header("authorization", format!("Bearer {}", admin_token))
                .header("x-project-id", "local-default-project")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok()),
        Some("default-src 'none'; sandbox")
    );
    assert_eq!(
        resp.headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn audit7_offline_create_contract_template_rejects_cross_project() {
    let (app, store, dir, admin_token) = setup_app().await;

    sqlx::query(
        r#"INSERT INTO projects (id, code, name, version, synced, deleted, created_at, updated_at)
           VALUES ('proj-b', 'PRJ-B', 'Project B', 1, 0, 0, 1000, 1000)"#,
    )
    .execute(&store.pool)
    .await
    .unwrap();

    let body = json!({
        "entityType": "contractTemplate",
        "entityId": "tpl-cross-1",
        "op": "CREATE",
        "idempotencyKey": "dev-1:contractTemplate:tpl-cross-1:1",
        "clientAt": 1700000000000_i64,
        "payload": {
            "name": "Cross Template",
            "projectId": "proj-b"
        }
    });
    let (st, resp) = json_req(
        &app,
        "POST",
        "/api/offline/intents?projectId=local-default-project",
        &admin_token,
        Some("local-default-project"),
        Some(body),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let results = resp["data"]["results"].as_array().unwrap();
    assert_eq!(results[0]["status"], "REJECTED");
    assert_eq!(results[0]["errorCode"], "APPLY_ERROR");

    let cnt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM contract_templates WHERE id = 'tpl-cross-1'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(cnt, 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn audit7_resolve_conflict_concurrent_only_one_succeeds() {
    let (_app, store, dir, _admin_token) = setup_app().await;
    let contract = store
        .create_contract(
            &json!({ "name": "Conc C1", "contractCode": "HT-CONC-1" }),
            Some("local-default-project"),
        )
        .await
        .unwrap();
    store
        .update_contract(
            &contract.id,
            &json!({ "name": "Conc C2", "version": contract.version }),
        )
        .await
        .unwrap();

    let conflict_intent = json!({
        "id": "intent-conc-1",
        "deviceId": "dev-1",
        "entityType": "Contract",
        "entityId": contract.id,
        "op": "UPDATE",
        "baseVersion": 0,
        "idempotencyKey": "dev-1:Contract:conc:1",
        "clientAt": 1700000001000_i64,
        "payload": { "name": "Contract Mine" }
    });
    let apply_res = store
        .apply_offline_intents("local-default-project", "local-admin", Some("dev-1"), &[conflict_intent])
        .await
        .unwrap();
    assert_eq!(apply_res["results"][0]["status"], "CONFLICT");
    let chain_id = apply_res["results"][0]["conflictId"].as_str().unwrap().to_string();

    let (r1, r2) = tokio::join!(
        store.resolve_conflict("local-default-project", &chain_id, "local-admin", "TAKE_MINE"),
        store.resolve_conflict("local-default-project", &chain_id, "local-admin", "TAKE_MINE"),
    );
    let ok_count = [r1.is_ok(), r2.is_ok()].into_iter().filter(|b| *b).count();
    assert_eq!(ok_count, 1, "exactly one concurrent resolve_conflict must succeed");

    let updated = store.get_contract(&contract.id).await.unwrap().unwrap();
    assert_eq!(updated.version, 2);
    assert_eq!(updated.name, "Contract Mine");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn audit8_ooxml_large_merge_cell_does_not_oom() {
    let sheet_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <mergeCells count="1"><mergeCell ref="A1:XFD1048576"/></mergeCells>
  <sheetData>
    <row r="1"><c r="A1" t="inlineStr"><is><t>Master</t></is></c><c r="B1" t="inlineStr"><is><t>Slave</t></is></c></row>
  </sheetData>
</worksheet>"#;
    let wb_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#;
    let rels_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#;
    let zip = cms_server::local::ooxml::write_zip_bytes(&[
        cms_server::local::ooxml::ZipEntryInput {
            path: "xl/workbook.xml".into(),
            data: wb_xml.as_bytes().to_vec(),
        },
        cms_server::local::ooxml::ZipEntryInput {
            path: "xl/_rels/workbook.xml.rels".into(),
            data: rels_xml.as_bytes().to_vec(),
        },
        cms_server::local::ooxml::ZipEntryInput {
            path: "xl/worksheets/sheet1.xml".into(),
            data: sheet_xml.as_bytes().to_vec(),
        },
    ])
    .unwrap();
    let rows = cms_server::local::ooxml::read_xlsx_or_csv(&zip, "merge.xlsx").unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][0], "Master");
}

#[tokio::test]
async fn audit8_offline_cross_project_procurement_and_global_template_rejected() {
    let (_app, store, dir, _admin_token) = setup_app().await;
    let other_proj = store
        .create_project(&json!({ "name": "Other Proj 8", "code": "PRJ-O8" }))
        .await
        .unwrap();

    sqlx::query(
        r#"INSERT INTO procurement_tasks (id, project_id, task_no, type, stage, status, version, synced, deleted, created_at, updated_at)
           VALUES ('pt-other-1', ?, 'PT-1', 'SINGLE', 1, 'NOT_STARTED', 0, 0, 0, 1000, 1000)"#,
    )
    .bind(&other_proj.id)
    .execute(&store.pool)
    .await
    .unwrap();

    sqlx::query(
        r#"INSERT INTO contract_templates (id, name, status, version, project_id, synced, deleted, created_at, updated_at)
           VALUES ('tpl-global-1', 'Global Tpl', 1, 1, NULL, 0, 0, 1000, 1000)"#,
    )
    .execute(&store.pool)
    .await
    .unwrap();

    let intents = vec![
        json!({
            "id": "i-pt-item", "deviceId": "d1", "idempotencyKey": "k-pt-item-8",
            "entityType": "procurementTotalItem", "entityId": "pti-8", "op": "CREATE", "clientAt": 1700000020000_i64,
            "payload": { "taskId": "pt-other-1", "materialName": "Cross Item" }
        }),
        json!({
            "id": "i-tpl-global", "deviceId": "d1", "idempotencyKey": "k-tpl-glob-8",
            "entityType": "contractTemplate", "entityId": "tpl-global-1", "op": "UPDATE", "baseVersion": 1, "clientAt": 1700000020001_i64,
            "payload": { "name": "Hijacked Global" }
        }),
    ];
    let res = store
        .apply_offline_intents("local-default-project", "local-admin", None, &intents)
        .await
        .unwrap();
    let results = res["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    for r in results {
        assert_eq!(r["status"], "REJECTED", "expected REJECTED for {:?}", r);
    }

    let tpl_name: String = sqlx::query_scalar("SELECT name FROM contract_templates WHERE id = 'tpl-global-1'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(tpl_name, "Global Tpl");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn audit9_local_archived_contract_blocks_settlement_ledger_reassign() {
    let (_app, store, dir, _admin_token) = setup_app().await;
    let contract_active = store
        .create_contract(
            &json!({ "name": "Active C", "contractCode": "HT-ACT-9" }),
            Some("local-default-project"),
        )
        .await
        .unwrap();
    let contract_arch = store
        .create_contract(
            &json!({ "name": "Arch C", "contractCode": "HT-ARCH-9" }),
            Some("local-default-project"),
        )
        .await
        .unwrap();

    let ledger = store
        .create_settlement_ledger(
            &json!({
                "contractId": contract_active.id,
                "settleMonth": "2026-12",
                "yearSettleIncome": 100.0
            }),
            "local-default-project",
            true,
        )
        .await
        .unwrap();

    sqlx::query("UPDATE contracts SET archived_at = 1000, status = 'ARCHIVED' WHERE id = ?")
        .bind(&contract_arch.id)
        .execute(&store.pool)
        .await
        .unwrap();

    let err = store
        .update_settlement_ledger(
            &ledger.id,
            &json!({
                "contractId": contract_arch.id,
                "version": ledger.version
            }),
            "local-default-project",
            true,
        )
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("归档"),
        "expected archive error for ledger reassign, got: {}",
        err
    );

    let _ = std::fs::remove_dir_all(&dir);
}
