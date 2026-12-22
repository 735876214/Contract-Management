//! Batch 2（履约链：contract / daily-report / receipt-order / settlement / final-settlement）契约测试。

use axum::body::{Body, Bytes};
use axum::extract::{Path as AxPath, Query as AxQuery, State as AxState};
use axum::http::{header, Request, Response as HttpResponse, StatusCode};
use axum::routing::{get, put};
use axum::Router;
use cms_domain::entities::SyncEntityKind;
use cms_domain::ports::{
    ContractRepo, DailyReportRepo, FinalSettlementRepo, ReceiptOrderRepo, SettlementRepo,
};
use cms_server::build_local_router;
use cms_server::local::ooxml;
use cms_server::local::s3::S3Config;
use cms_server::local::store::{now_ms, LocalStore};
use cms_server::local::sync::adapter::SyncRegistry;
use cms_server::local::sync::run_sync;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use uuid::Uuid;

async fn setup_app() -> (Router, LocalStore, String, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("cms-b2-test-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open_in_memory(&dir).await.unwrap();
    let app = build_local_router(store.clone());

    let login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"username":"admin","password":"admin123"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login_res.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(
        &login_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    let token = body["data"]["token"].as_str().unwrap().to_string();
    (app, store, token, dir)
}

async fn api_call(
    app: &Router,
    method: &str,
    uri: &str,
    token: &str,
    project_id: Option<&str>,
    json_body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {}", token));
    if let Some(pid) = project_id {
        builder = builder.header("x-project-id", pid);
    }
    let body = if let Some(v) = json_body {
        builder = builder.header("content-type", "application/json");
        Body::from(v.to_string())
    } else {
        Body::empty()
    };
    let res = app.clone().oneshot(builder.body(body).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let val: Value = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        panic!("invalid JSON ({}): {} — raw={}", status, e, String::from_utf8_lossy(&bytes))
    });
    (status, val)
}

async fn api_bytes(
    app: &Router,
    method: &str,
    uri: &str,
    token: &str,
    project_id: Option<&str>,
) -> (StatusCode, Vec<u8>) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {}", token));
    if let Some(pid) = project_id {
        builder = builder.header("x-project-id", pid);
    }
    let res = app
        .clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, bytes)
}

fn build_multipart_body(
    boundary: &str,
    fields: &[(&str, &str)],
    file: Option<(&str, &str, &str, &[u8])>,
) -> Vec<u8> {
    let mut body = Vec::new();
    for (k, v) in fields {
        body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{}\"\r\n\r\n{}\r\n", k, v).as_bytes(),
        );
    }
    if let Some((field_name, filename, ct, bytes)) = file {
        body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
                field_name, filename, ct
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());
    body
}

async fn seed_master_data(store: &LocalStore, project_id: &str) -> (String, String, String) {
    let now = now_ms();
    // Seed project code_abbr & branch_company_abbr
    sqlx::query("UPDATE projects SET code_abbr = 'TESTP', branch_company_abbr = 'TMHB' WHERE id = ?")
        .bind(project_id)
        .execute(&store.pool)
        .await
        .unwrap();

    // Seed supplier
    let sup = store
        .create_supplier(&json!({ "name": "宝钢贸易有限公司", "contactPhone": "13900001111" }))
        .await
        .unwrap();

    // Seed material_bases (normal & asset)
    let mat_normal_id = Uuid::new_v4().simple().to_string();
    sqlx::query(
        "INSERT INTO material_bases (id, name, spec, category_level1, category_level2, unit, is_asset, is_safety_material, status, version, synced, deleted, created_at, updated_at)
         VALUES (?, '螺纹钢', 'HRB400E-20', 'STEEL', 'REBAR', '吨', 0, 0, 1, 0, 0, 0, ?, ?)",
    )
    .bind(&mat_normal_id)
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    let mat_asset_id = Uuid::new_v4().simple().to_string();
    sqlx::query(
        "INSERT INTO material_bases (id, name, spec, category_level1, category_level2, unit, is_asset, is_safety_material, status, version, synced, deleted, created_at, updated_at)
         VALUES (?, '塔吊标准节', 'QTZ80', 'EQUIP', 'CRANE', '台', 1, 1, 1, 0, 0, 0, ?, ?)",
    )
    .bind(&mat_asset_id)
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    // Seed contract_templates + sys_params for contract code generation
    sqlx::query(
        "INSERT INTO contract_templates (id, name, category_code, status, version, created_at, updated_at)
         VALUES ('tpl-1', '标准采购合同模板', 'PURCHASE', 1, 1, ?, ?)",
    )
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    for (k, v) in [
        ("contract.code.type_mapping", r#"{"PURCHASE":"CG"}"#),
        ("contract.code.level_mapping", r#"{"PURCHASE":"A"}"#),
        ("contract.name.type_mapping", r#"{"PURCHASE":"CG"}"#),
    ] {
        sqlx::query(
            "INSERT INTO sys_params (id, key, value, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, 0, 0, 0, ?, ?)
             ON CONFLICT(key) WHERE deleted = 0 DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(Uuid::new_v4().simple().to_string())
        .bind(k)
        .bind(v)
        .bind(now)
        .bind(now)
        .execute(&store.pool)
        .await
        .unwrap();
    }

    (sup.id, mat_normal_id, mat_asset_id)
}

#[tokio::test]
async fn contract_full_lifecycle_and_archive_lock() {
    let (app, store, token, dir) = setup_app().await;
    let pid = "local-default-project";
    let (sup_id, mat_id, _) = seed_master_data(&store, pid).await;

    // 1. next-code requires x-project-id header and ignores query.projectId
    let (st, v) = api_call(
        &app,
        "GET",
        &format!("/api/contracts/next-code?projectId={}&typeCode=PURCHASE", pid),
        &token,
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(v["code"], 1412);

    let (st, v) = api_call(
        &app,
        "GET",
        "/api/contracts/next-code?typeCode=PURCHASE",
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["code"], 0);
    assert!(v["data"]["code"].as_str().unwrap().contains("CSCEC-CG-TESTP-A-"));

    // 2. check-code & name-preview
    let (st, v) = api_call(
        &app,
        "GET",
        "/api/contracts/check-code?code=HT-2026-001",
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["data"]["exists"], false);

    let (st, v) = api_call(
        &app,
        "GET",
        &format!(
            "/api/contracts/name-preview?projectId={}&supplierId={}&materialDescription=螺纹钢&typeCode=PURCHASE",
            pid, sup_id
        ),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(v["data"]["name"].as_str().unwrap().contains("螺纹钢"));

    // 3. create -> drafts
    let (st, created) = api_call(
        &app,
        "POST",
        "/api/contracts",
        &token,
        Some(pid),
        Some(json!({
            "code": "HT-2026-001",
            "name": "螺纹钢采购合同",
            "typeCode": "PURCHASE",
            "supplierId": sup_id,
            "amount": 11300.0,
            "taxRatePct": 13.0,
            "templateId": "tpl-1",
            "paymentMode": "100",
            "ext": { "bidName": "一期钢材招标" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(created["code"], 0);
    let cid = created["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["data"]["code"], "HT-2026-001");
    assert_eq!(created["data"]["status"], "DRAFT");
    assert_eq!(created["data"]["amount"], 11300.0);
    assert_eq!(created["data"]["ext"]["bidName"], "一期钢材招标");

    let (st, drafts) = api_call(&app, "GET", "/api/contracts/drafts", &token, Some(pid), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(drafts["data"].as_array().unwrap().len(), 1);

    // 4. material-pool -> draft-materials -> publish -> published
    let (st, _) = api_call(
        &app,
        "POST",
        &format!("/api/contracts/{}/material-pool", cid),
        &token,
        Some(pid),
        Some(json!({ "materialIds": [mat_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = api_call(
        &app,
        "POST",
        &format!("/api/contracts/{}/draft-materials", cid),
        &token,
        Some(pid),
        Some(json!({ "materialBaseIds": [mat_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, dm_list) = api_call(
        &app,
        "GET",
        &format!("/api/contracts/{}/draft-materials", cid),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let dm_id = dm_list["data"][0]["id"].as_str().unwrap().to_string();

    let (st, _) = api_call(
        &app,
        "PUT",
        &format!("/api/contracts/{}/draft-materials", cid),
        &token,
        Some(pid),
        Some(json!({
            "rows": [{ "id": dm_id, "unit": "吨(t)", "qty": 10.0, "priceBeforeTax": 1000.0 }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, dm_list2) = api_call(
        &app,
        "GET",
        &format!("/api/contracts/{}/draft-materials", cid),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(dm_list2["data"][0]["priceWithTax"], 1130.0);
    assert_eq!(dm_list2["data"][0]["totalWithTax"], 11300.0);

    let (st, pub_res) = api_call(
        &app,
        "POST",
        &format!("/api/contracts/{}/publish", cid),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pub_res["data"]["status"], "APPROVING");
    assert_eq!(pub_res["data"]["pushed"], 1);

    let (st, pub_list) =
        api_call(&app, "GET", "/api/contracts/published", &token, Some(pid), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pub_list["data"]["total"], 1);

    // 5. export-word raw DOCX
    let (st, docx_bytes) = api_bytes(
        &app,
        "GET",
        &format!("/api/contracts/{}/export-word", cid),
        &token,
        Some(pid),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(&docx_bytes[..4], b"PK\x03\x04");
    let docx_entries = ooxml::read_zip_entries(&docx_bytes).unwrap();
    assert!(docx_entries.iter().any(|(p, _)| p == "word/document.xml"));

    // 6. sign (multipart) -> signed-file
    let boundary = "----cmsSignBoundary123";
    let mp_body = build_multipart_body(
        boundary,
        &[("signDate", "2026-08-20"), ("remark", "双方盖章")],
        Some(("file", "signed.pdf", "application/pdf", b"%PDF-1.4 signed content")),
    );
    let sign_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/contracts/{}/sign", cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", pid)
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={}", boundary),
                )
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sign_res.status(), StatusCode::OK);
    let sign_json: Value =
        serde_json::from_slice(&sign_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(sign_json["data"]["status"], "SIGNED");
    assert!(sign_json["data"]["supplierSnapshot"]
        .as_str()
        .unwrap()
        .contains("宝钢贸易有限公司"));

    let (st, sf_bytes) = api_bytes(
        &app,
        "GET",
        &format!("/api/contracts/{}/signed-file", cid),
        &token,
        Some(pid),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sf_bytes, b"%PDF-1.4 signed content");

    // 7. reject -> DRAFT, duplicate reject -> 400, re-publish + re-sign
    let (st, rej) = api_call(
        &app,
        "POST",
        &format!("/api/contracts/{}/reject", cid),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rej["data"]["status"], "DRAFT");

    let (st, _) = api_call(
        &app,
        "POST",
        &format!("/api/contracts/{}/reject", cid),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _) = api_call(
        &app,
        "POST",
        &format!("/api/contracts/{}/publish", cid),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let mp_body2 = build_multipart_body(
        boundary,
        &[("signDate", "2026-08-21")],
        Some(("file", "signed2.pdf", "application/pdf", b"%PDF-1.4 re-signed")),
    );
    let sign2 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/contracts/{}/sign", cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", pid)
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={}", boundary),
                )
                .body(Body::from(mp_body2))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sign2.status(), StatusCode::OK);

    // 8. milestones & fulfillment
    let (st, ms) = api_call(
        &app,
        "POST",
        &format!("/api/contracts/{}/milestones", cid),
        &token,
        Some(pid),
        Some(json!({ "name": "首批交货", "planDate": "2020-01-01", "statusCode": "PENDING" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ms_id = ms["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(ms["data"]["overdue"], true);

    // Optimistic lock mismatch -> 409
    let (st, _) = api_call(
        &app,
        "PUT",
        &format!("/api/contracts/{}/milestones/{}", cid, ms_id),
        &token,
        Some(pid),
        Some(json!({ "version": 99, "statusCode": "DONE" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    let (st, ful) = api_call(
        &app,
        "GET",
        &format!("/api/contracts/{}/fulfillment", cid),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "ful={:?}", ful);
    assert_eq!(ful["data"]["currentAmount"], 11300.0);
    assert_eq!(ful["data"]["milestones"].as_array().unwrap().len(), 1);

    // 9. archive-check & archive (locks contract/receipt/settlement writes with 400)
    let (st, ac) = api_call(
        &app,
        "GET",
        &format!("/api/contracts/{}/archive-check", cid),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ac["data"]["canArchive"], true);

    let (st, arch) = api_call(
        &app,
        "POST",
        &format!("/api/contracts/{}/archive", cid),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(arch["data"]["archivedAt"].as_str().is_some());

    // Archived contract locks writes on contract, daily-report, receipt-order, settlement
    let (st, _) = api_call(
        &app,
        "PUT",
        &format!("/api/contracts/{}", cid),
        &token,
        Some(pid),
        Some(json!({ "version": arch["data"]["version"], "remark": "blocked" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _) = api_call(
        &app,
        "POST",
        "/api/settlements",
        &token,
        Some(pid),
        Some(json!({ "contractId": cid, "amount": 100.0 })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn daily_report_calc_confirm_state_machine_and_export() {
    let (app, store, token, dir) = setup_app().await;
    let pid = "local-default-project";
    let (sup_id, mat_id, _) = seed_master_data(&store, pid).await;
    let con = store
        .create_contract(
            &json!({ "code": "HT-DR-1", "name": "日报合同", "supplierId": sup_id, "status": "SIGNED" }),
            Some(pid),
        )
        .await
        .unwrap();

    // Create daily report -> cms_calc derives settleQty, priceAfterTax, amountBeforeTax, amountAfterTax
    let (st, dr) = api_call(
        &app,
        "POST",
        "/api/daily-reports",
        &token,
        Some(pid),
        Some(json!({
            "contractId": con.id,
            "supplierId": sup_id,
            "materialBaseId": mat_id,
            "entryDate": "2026-08-10",
            "weighQty": 10.5,
            "deductQty": 0.5,
            "priceBeforeTax": 1000.0,
            "taxRatePct": 13.0
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let dr_id = dr["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(dr["data"]["confirmStatusCode"], "PENDING");
    assert_eq!(dr["data"]["settleQty"], 10.0);
    assert_eq!(dr["data"]["priceAfterTax"], 1130.0);
    assert_eq!(dr["data"]["amountBeforeTax"], 10000.0);
    assert_eq!(dr["data"]["amountAfterTax"], 11300.0);

    // Unconfirmed summary before confirm
    let (st, sum) = api_call(
        &app,
        "GET",
        &format!("/api/daily-reports/unconfirmed-summary?contractId={}", con.id),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sum["data"]["pendingCount"], 1);
    assert_eq!(sum["data"]["rejectedCount"], 0);

    // PENDING -> CONFIRMED -> REJECTED -> CONFIRMED; duplicate CONFIRMED -> 400
    let (st, c1) = api_call(
        &app,
        "POST",
        "/api/daily-reports/confirm",
        &token,
        Some(pid),
        Some(json!({ "id": dr_id, "action": "CONFIRM" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(c1["data"]["confirmStatusCode"], "CONFIRMED");

    let (st, _) = api_call(
        &app,
        "POST",
        "/api/daily-reports/confirm",
        &token,
        Some(pid),
        Some(json!({ "id": dr_id, "action": "CONFIRM" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, c2) = api_call(
        &app,
        "POST",
        "/api/daily-reports/confirm",
        &token,
        Some(pid),
        Some(json!({ "id": dr_id, "action": "REJECT", "remark": "重核" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(c2["data"]["confirmStatusCode"], "REJECTED");

    let (st, c3) = api_call(
        &app,
        "POST",
        "/api/daily-reports/confirm",
        &token,
        Some(pid),
        Some(json!({ "ids": [dr_id], "action": "CONFIRM" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(c3["data"]["updated"], 1);

    // Export .xlsx
    let (st, xlsx_bytes) =
        api_bytes(&app, "GET", "/api/daily-reports/export", &token, Some(pid)).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(&xlsx_bytes[..4], b"PK\x03\x04");
    let rows = ooxml::read_xlsx_or_csv(&xlsx_bytes, "daily-reports.xlsx").unwrap();
    assert!(rows.len() >= 2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn receipt_order_push_daily_and_asset_ledger() {
    let (app, store, token, dir) = setup_app().await;
    let pid = "local-default-project";
    let (sup_id, _mat_normal_id, mat_asset_id) = seed_master_data(&store, pid).await;
    let con = store
        .create_contract(
            &json!({ "code": "HT-RO-1", "name": "资产采购合同", "supplierId": sup_id, "status": "SIGNED" }),
            Some(pid),
        )
        .await
        .unwrap();

    // next-no
    let (st, nn) =
        api_call(&app, "GET", "/api/receipt-orders/next-no", &token, Some(pid), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(nn["data"]["orderNo"].as_str().unwrap().starts_with("SO"));

    // party-options & receiving-unit-options
    let (st, po) =
        api_call(&app, "GET", "/api/receipt-orders/party-options", &token, Some(pid), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(po["data"]["SUPPLIER"].as_array().is_some());
    assert!(po["data"]["SELF_PROJECT"].as_array().is_some());

    let (st, ruo) = api_call(
        &app,
        "GET",
        "/api/receipt-orders/receiving-unit-options",
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(ruo["data"]["SUBCONTRACTOR"].as_array().is_some());

    // Create receipt order with an asset material -> auto-creates confirmed DailyReport + AssetLedger
    let (st, ro) = api_call(
        &app,
        "POST",
        "/api/receipt-orders",
        &token,
        Some(pid),
        Some(json!({
            "supplierType": "SUPPLIER",
            "supplyUnitId": sup_id,
            "supplierId": sup_id,
            "supplierName": "宝钢贸易有限公司",
            "receivingUnitType": "SELF_PROJECT",
            "receivingUnitId": pid,
            "receivingUnitName": "本地默认项目",
            "orderDate": "2026-08-15",
            "receiver": "张三",
            "materialContractId": con.id,
            "materialContractNo": "HT-RO-1",
            "details": [{
                "materialId": mat_asset_id,
                "materialName": "塔吊标准节",
                "specModel": "QTZ80",
                "unit": "台",
                "receivedQty": 2.0,
                "priceBeforeTax": 10000.0,
                "taxRatePct": 13.0
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ro_id = ro["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(ro["data"]["details"][0]["priceWithTax"], 11300.0);
    assert_eq!(ro["data"]["details"][0]["totalPrice"], 22600.0);

    // Confirmed DailyReport row pushed automatically
    let dr_cnt: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM daily_reports WHERE receipt_order_id = ? AND confirm_status_code = 'CONFIRMED' AND deleted = 0",
    )
    .bind(&ro_id)
    .fetch_one(&store.pool)
    .await
    .unwrap();
    assert_eq!(dr_cnt, 1);

    // AssetLedger auto-entry created
    let al_cnt: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM asset_ledgers WHERE receipt_order_id = ? AND deleted = 0",
    )
    .bind(&ro_id)
    .fetch_one(&store.pool)
    .await
    .unwrap();
    assert_eq!(al_cnt, 1);

    // Re-push idempotent
    let (st, push_res) = api_call(
        &app,
        "POST",
        &format!("/api/receipt-orders/{}/push", ro_id),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(push_res["data"]["pushed"], 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn settlement_and_final_settlement_chain() {
    let (app, store, token, dir) = setup_app().await;
    let pid = "local-default-project";
    let (sup_id, mat_id, _) = seed_master_data(&store, pid).await;
    let con = store
        .create_contract(
            &json!({ "code": "HT-JS-1", "name": "结算链合同", "supplierId": sup_id, "amount": 50000.0, "status": "SIGNED", "paymentMode": "M65_1", "ext": {} }),
            Some(pid),
        )
        .await
        .unwrap();

    // Seed confirmed daily report + unlinked receipt order in 2026-08
    let (st, ro) = api_call(
        &app,
        "POST",
        "/api/receipt-orders",
        &token,
        Some(pid),
        Some(json!({
            "supplierType": "SUPPLIER",
            "supplyUnitId": sup_id,
            "supplierId": sup_id,
            "receivingUnitType": "SELF_PROJECT",
            "receivingUnitId": pid,
            "orderDate": "2026-08-18",
            "materialContractId": con.id,
            "details": [{
                "materialId": mat_id,
                "materialName": "螺纹钢",
                "specModel": "HRB400E-20",
                "unit": "吨",
                "receivedQty": 10.0,
                "priceBeforeTax": 1000.0,
                "taxRatePct": 13.0
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ro_id = ro["data"]["id"].as_str().unwrap().to_string();

    // Preview & Generate for previous period (refDate = 2026-09-10 -> previous period 2026-08)
    let (st, prev) = api_call(
        &app,
        "GET",
        "/api/settlements/generate/preview?refDate=2026-09-10",
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(prev["data"]["period"], "2026-08");
    assert_eq!(prev["data"]["contractsPending"], 1);

    let (st, gen1) = api_call(
        &app,
        "POST",
        "/api/settlements/generate",
        &token,
        Some(pid),
        Some(json!({ "refDate": "2026-09-10" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(gen1["data"]["created"], 1);
    let sid = gen1["data"]["createdItems"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Idempotent second run skips
    let (st, gen2) = api_call(
        &app,
        "POST",
        "/api/settlements/generate",
        &token,
        Some(pid),
        Some(json!({ "refDate": "2026-09-10" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(gen2["data"]["created"], 0);

    // items/from-receipts preview & rebuild
    let (st, ifr) = api_call(
        &app,
        "GET",
        &format!("/api/settlements/{}/items/from-receipts", sid),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ifr["data"]["itemsAmount"], 11300.0);

    let (st, _) = api_call(
        &app,
        "POST",
        &format!("/api/settlements/{}/items/from-receipts", sid),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Status progression guard: DRAFT -> CONFIRMED ok; CONFIRMED -> PENDING rejected 400; -> DRAFT rejected 400
    let (st, s_detail) = api_call(
        &app,
        "GET",
        &format!("/api/settlements/{}", sid),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let s_ver = s_detail["data"]["version"].as_i64().unwrap();

    let (st, s_upd) = api_call(
        &app,
        "PUT",
        &format!("/api/settlements/{}", sid),
        &token,
        Some(pid),
        Some(json!({ "version": s_ver, "statusCode": "CONFIRMED" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(s_upd["data"]["statusCode"], "CONFIRMED");
    let s_ver2 = s_upd["data"]["version"].as_i64().unwrap();

    let (st, _) = api_call(
        &app,
        "PUT",
        &format!("/api/settlements/{}", sid),
        &token,
        Some(pid),
        Some(json!({ "version": s_ver2, "statusCode": "PENDING" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Reject & re-confirm
    let (st, s_rej) = api_call(
        &app,
        "POST",
        &format!("/api/settlements/{}/reject", sid),
        &token,
        Some(pid),
        Some(json!({ "version": s_ver2 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(s_rej["data"]["statusCode"], "DRAFT");

    let (st, s_conf) = api_call(
        &app,
        "PUT",
        &format!("/api/settlements/{}", sid),
        &token,
        Some(pid),
        Some(json!({ "version": s_rej["data"]["version"], "statusCode": "CONFIRMED" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(s_conf["data"]["statusCode"], "CONFIRMED");

    // Ledger read-only guard + refresh + compliance-sheet
    let (st, _) = api_call(
        &app,
        "POST",
        "/api/settlements/ledger",
        &token,
        Some(pid),
        Some(json!({ "contractId": con.id, "settleMonth": "2026-09", "factoringDiscount": 100.0 })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, ref_res) = api_call(
        &app,
        "POST",
        "/api/settlements/ledger/refresh",
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(ref_res["data"]["created"].as_u64().unwrap() + ref_res["data"]["updated"].as_u64().unwrap() >= 1);

    let (st, comp_xlsx) = api_bytes(
        &app,
        "GET",
        &format!("/api/settlements/compliance-sheet?contractId={}&year=2026&month=8", con.id),
        &token,
        Some(pid),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(&comp_xlsx[..4], b"PK\x03\x04");

    // FinalSettlement generate -> items update -> attach -> export
    let (st, fs) = api_call(
        &app,
        "POST",
        "/api/final-settlements/generate",
        &token,
        Some(pid),
        Some(json!({ "contractId": con.id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let fid = fs["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(fs["data"]["statusCode"], "PENDING_ATTACHMENT");
    assert_eq!(fs["data"]["totalAmount"], 11300.0);
    assert!(fs["data"]["docNumber"].as_str().unwrap().contains("-WZZJS-"));

    // Duplicate generate rejected 400
    let (st, _) = api_call(
        &app,
        "POST",
        "/api/final-settlements/generate",
        &token,
        Some(pid),
        Some(json!({ "contractId": con.id })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let f_ver = fs["data"]["version"].as_i64().unwrap();
    let item_id = fs["data"]["items"][0]["id"].as_str().unwrap().to_string();
    let (st, fs_upd) = api_call(
        &app,
        "PUT",
        &format!("/api/final-settlements/{}/items", fid),
        &token,
        Some(pid),
        Some(json!({
            "version": f_ver,
            "items": [{ "id": item_id, "settleMonth": "2026-08", "amount": 12000.0 }],
            "reduceAmount": 500.0
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(fs_upd["data"]["totalAmount"], 12000.0);
    assert_eq!(fs_upd["data"]["reduceAmount"], 500.0);

    let (st, fs_att) = api_call(
        &app,
        "POST",
        &format!("/api/final-settlements/{}/attach", fid),
        &token,
        Some(pid),
        Some(json!({ "url": "/api/files/p/test/final.pdf", "fileName": "final.pdf" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(fs_att["data"]["statusCode"], "SETTLED");

    // Contract execStatus == DONE_SETTLED and currentPayRatio == 100
    let (st, con_after) = api_call(
        &app,
        "GET",
        &format!("/api/contracts/{}", con.id),
        &token,
        Some(pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(con_after["data"]["execStatus"], "DONE_SETTLED");
    assert_eq!(con_after["data"]["ext"]["currentPayRatio"], 100.0);

    let (st, fs_xlsx) = api_bytes(
        &app,
        "GET",
        &format!("/api/final-settlements/{}/export", fid),
        &token,
        Some(pid),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(&fs_xlsx[..4], b"PK\x03\x04");
    let parsed = ooxml::read_xlsx_or_csv(&fs_xlsx, "final.xlsx").unwrap();
    assert!(parsed.iter().any(|r| r.iter().any(|c| c.contains("壹万壹仟伍佰"))));

    let _ = ro_id;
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
async fn batch2_sync_registry_and_s3_roundtrip() {
    let reg = SyncRegistry::default_registry();
    for kind in SyncEntityKind::ALL {
        assert!(reg.get(kind.as_str()).is_some(), "missing {}", kind.as_str());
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

    let dir_a = std::env::temp_dir().join(format!("cms-b2-s3-a-{}", Uuid::new_v4().simple()));
    let dir_b = std::env::temp_dir().join(format!("cms-b2-s3-b-{}", Uuid::new_v4().simple()));
    let a = LocalStore::open(Path::new(":memory:"), &dir_a, Some("dev-a".into()))
        .await
        .unwrap();
    let b = LocalStore::open(Path::new(":memory:"), &dir_b, Some("dev-b".into()))
        .await
        .unwrap();
    let cfg = S3Config {
        endpoint: format!("http://{}", addr),
        region: "us-east-1".into(),
        bucket: "cms-b2".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        prefix: "cms/b2".into(),
        force_path_style: true,
    };
    a.save_s3_config(&cfg).await.unwrap();
    b.save_s3_config(&cfg).await.unwrap();

    let pid = "local-default-project";
    let (sup_id, mat_id, _) = seed_master_data(&a, pid).await;
    let con = a
        .create_contract_full(
            &json!({
                "code": "HT-S3-01",
                "name": "S3履约链合同",
                "supplierId": sup_id,
                "amount": 11300.0,
                "taxRatePct": 13.0,
                "status": "SIGNED",
                "ext": { "bidName": "S3招标" }
            }),
            Some(pid),
            Some("local-admin"),
            false,
        )
        .await
        .unwrap();
    a.create_milestone(
        &con.id,
        &json!({ "name": "S3节点", "planDate": "2026-09-01" }),
        pid,
        Some("local-admin"),
    )
    .await
    .unwrap();
    let ro = a
        .create_receipt_order(
            &json!({
                "supplierType": "SUPPLIER",
                "supplyUnitId": sup_id,
                "supplierId": sup_id,
                "receivingUnitType": "SELF_PROJECT",
                "receivingUnitId": pid,
                "orderDate": "2026-08-18",
                "materialContractId": con.id,
                "details": [{
                    "materialId": mat_id,
                    "materialName": "螺纹钢",
                    "specModel": "HRB400E-20",
                    "unit": "吨",
                    "receivedQty": 5.0,
                    "priceBeforeTax": 1000.0,
                    "taxRatePct": 13.0
                }]
            }),
            pid,
            Some("local-admin"),
        )
        .await
        .unwrap();
    let st = a
        .create_settlement(
            &json!({
                "contractId": con.id,
                "code": "JS-S3-01",
                "amount": 5650.0,
                "actualAmount": 5650.0,
                "settleDate": "2026-08-31",
                "statusCode": "CONFIRMED",
                "items": [{
                    "materialBaseId": mat_id,
                    "qty": 5.0,
                    "priceBeforeTax": 1000.0,
                    "taxRatePct": 13.0
                }]
            }),
            pid,
        )
        .await
        .unwrap();
    let fs = a
        .generate_final_settlement(&con.id, pid, Some("local-admin"))
        .await
        .unwrap();

    let ra = run_sync(&a).await.unwrap();
    assert!(ra.errors.is_empty(), "push errors: {:?}", ra.errors);
    assert!(ra.pushed >= 7, "pushed={}", ra.pushed);

    let rb = run_sync(&b).await.unwrap();
    assert!(rb.errors.is_empty(), "pull errors: {:?}", rb.errors);
    assert!(rb.pulled >= 7, "pulled={}", rb.pulled);

    let b_con = b.get_contract_detail(&con.id, Some(pid)).await.unwrap().unwrap();
    assert_eq!(b_con.code.as_deref(), Some("HT-S3-01"));
    assert_eq!(b_con.ext.as_ref().and_then(|e| e.bid_name.as_deref()), Some("S3招标"));
    assert!(b.get_receipt_order(&ro.id, Some(pid)).await.unwrap().is_some());
    let b_st = b.get_settlement(&st.id, Some(pid)).await.unwrap().unwrap();
    assert_eq!(b_st.items.unwrap().len(), 1);
    let b_fs = b.get_final_settlement(&fs.id, Some(pid)).await.unwrap().unwrap();
    assert_eq!(b_fs.items.unwrap().len(), 1);

    // Verify Domain Repo traits work for LocalStore
    assert_eq!(ContractRepo::list(&a, pid, None, 1, 10).await.unwrap().1, 1);
    assert_eq!(DailyReportRepo::list(&a, pid, None, None, 1, 10).await.unwrap().1, 1);
    assert_eq!(ReceiptOrderRepo::list(&a, pid, None, 1, 10).await.unwrap().1, 1);
    assert_eq!(SettlementRepo::list(&a, pid, None, None, 1, 10).await.unwrap().1, 1);
    assert_eq!(FinalSettlementRepo::list(&a, pid, None, None, 1, 10).await.unwrap().1, 1);

    server_task.abort();
    let _ = tokio::fs::remove_dir_all(&dir_a).await;
    let _ = tokio::fs::remove_dir_all(&dir_b).await;
}

// ============================================================================
// Gate 2 Empirical Challenge & Regression Tests
// ============================================================================

async fn setup_member_user(
    store: &LocalStore,
    username: &str,
    member_projects: &[&str],
) -> (String, String) {
    let now = now_ms();
    let uid = Uuid::new_v4().simple().to_string();
    let role_id = Uuid::new_v4().simple().to_string();
    let pw_hash = bcrypt::hash("member123", bcrypt::DEFAULT_COST).unwrap();
    sqlx::query(
        "INSERT INTO users (id, username, password_hash, real_name, is_super_admin, status, token_version, created_at, updated_at)
         VALUES (?, ?, ?, 'Project Member', 0, 1, 0, ?, ?)",
    )
    .bind(&uid)
    .bind(username)
    .bind(&pw_hash)
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO roles (id, code, name, status, created_at, updated_at) VALUES (?, ?, 'Batch2Tester', 1, ?, ?)",
    )
    .bind(&role_id)
    .bind(format!("ROLE_{}", &role_id[..8]))
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    sqlx::query("INSERT INTO user_roles (id, user_id, role_id) VALUES (?, ?, ?)")
        .bind(Uuid::new_v4().simple().to_string())
        .bind(&uid)
        .bind(&role_id)
        .execute(&store.pool)
        .await
        .unwrap();

    for perm in [
        "contract:view",
        "contract:edit",
        "daily:view",
        "daily:edit",
        "receipt:view",
        "receipt:edit",
        "settlement:view",
        "settlement:edit",
    ] {
        let perm_id = Uuid::new_v4().simple().to_string();
        sqlx::query(
            "INSERT OR IGNORE INTO permissions (id, code, name, module, created_at) VALUES (?, ?, ?, 'batch2', ?)",
        )
        .bind(&perm_id)
        .bind(perm)
        .bind(perm)
        .bind(now)
        .execute(&store.pool)
        .await
        .unwrap();
        let actual_pid: String = sqlx::query_scalar("SELECT id FROM permissions WHERE code = ?")
            .bind(perm)
            .fetch_one(&store.pool)
            .await
            .unwrap();
        sqlx::query("INSERT OR IGNORE INTO role_permissions (id, role_id, permission_id) VALUES (?, ?, ?)")
            .bind(Uuid::new_v4().simple().to_string())
            .bind(&role_id)
            .bind(&actual_pid)
            .execute(&store.pool)
            .await
            .unwrap();
    }

    for pid in member_projects {
        sqlx::query(
            "INSERT INTO project_members (id, project_id, user_id, role_code, created_at) VALUES (?, ?, ?, 'MEMBER', ?)",
        )
        .bind(Uuid::new_v4().simple().to_string())
        .bind(pid)
        .bind(&uid)
        .bind(now)
        .execute(&store.pool)
        .await
        .unwrap();
    }

    let claims = cms_server::auth::JwtClaims {
        sub: uid.clone(),
        username: Some(username.to_string()),
        tv: Some(0),
        exp: Some(chrono::Utc::now().timestamp() + 3600),
    };
    let tok = cms_server::auth::sign_jwt_hs256(&claims, &store.jwt_secret);
    (uid, tok)
}

async fn upload_multipart(
    app: &Router,
    uri: &str,
    token: &str,
    project_id: Option<&str>,
    fields: &[(&str, &str)],
    file: Option<(&str, &str, &str, &[u8])>,
) -> (StatusCode, Value) {
    let boundary = "----cmsEdgeBoundary789";
    let mp_body = build_multipart_body(boundary, fields, file);
    let mut builder = Request::builder()
        .method("POST")
        .uri(uri)
        .header("authorization", format!("Bearer {}", token))
        .header("content-type", format!("multipart/form-data; boundary={}", boundary));
    if let Some(pid) = project_id {
        builder = builder.header("x-project-id", pid);
    }
    let res = app.clone().oneshot(builder.body(Body::from(mp_body)).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let val: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        json!({ "_raw": String::from_utf8_lossy(&bytes).to_string() })
    });
    (status, val)
}

#[tokio::test]
async fn reg_project_isolation_query_fallback_and_cross_project_boundaries() {
    let (app, store, admin_tok, dir) = setup_app().await;
    let pid_a = "local-default-project";
    let (sup_id, mat_id, _) = seed_master_data(&store, pid_a).await;
    let proj_b = store
        .create_project(&json!({ "code": "PROJ-B", "name": "隔离项目B", "status": "IN_PROGRESS" }))
        .await
        .unwrap();
    let pid_b = proj_b.id.as_str();
    sqlx::query("UPDATE projects SET code_abbr = 'PRJB', branch_company_abbr = 'BRB' WHERE id = ?")
        .bind(pid_b)
        .execute(&store.pool)
        .await
        .unwrap();

    // Member only belongs to pid_a; second member belongs to both pid_a and pid_b.
    let (_uid_a, tok_a_only) = setup_member_user(&store, "member_a", &[pid_a]).await;
    let (_uid_ab, tok_both) = setup_member_user(&store, "member_ab", &[pid_a, pid_b]).await;

    // 1. Missing x-project-id returns 400 + code 1412 on scoped endpoints
    for (method, uri) in [
        ("GET", "/api/contracts"),
        ("GET", "/api/daily-reports"),
        ("GET", "/api/receipt-orders"),
        ("GET", "/api/settlements"),
        ("GET", "/api/final-settlements"),
        ("POST", "/api/contracts"),
        ("POST", "/api/settlements"),
    ] {
        let (st, v) = api_call(&app, method, uri, &admin_tok, None, Some(json!({}))).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{} {} => {:?}", method, uri, v);
        assert_eq!(v["code"], 1412, "{} {} => {:?}", method, uri, v);
    }

    // 2. Nonexistent projectId returns 404 + code 1410
    let (st, v) = api_call(&app, "GET", "/api/contracts", &admin_tok, Some("no-such-proj"), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(v["code"], 1410);

    // 3. Non-member non-super-admin returns 403 + code 1411
    for (method, uri) in [
        ("GET", "/api/contracts"),
        ("GET", "/api/daily-reports"),
        ("GET", "/api/receipt-orders"),
        ("GET", "/api/settlements"),
        ("GET", "/api/final-settlements"),
    ] {
        let (st, v) = api_call(&app, method, uri, &tok_a_only, Some(pid_b), None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{} {} => {:?}", method, uri, v);
        assert_eq!(v["code"], 1411, "{} {} => {:?}", method, uri, v);
    }

    // Create resources in Project A
    let con_a = store
        .create_contract_full(
            &json!({ "code": "HT-ISO-A", "name": "A合同", "typeCode": "PURCHASE", "templateId": "tpl-1", "supplierId": sup_id, "amount": 11300.0, "taxRatePct": 13.0, "status": "SIGNED" }),
            Some(pid_a),
            Some("local-admin"),
            false,
        )
        .await
        .unwrap();
    let (st, dr_a) = api_call(
        &app,
        "POST",
        "/api/daily-reports",
        &admin_tok,
        Some(pid_a),
        Some(json!({
            "contractId": con_a.id, "materialBaseId": mat_id, "reportDate": "2026-08-10",
            "weighQty": 5.0, "priceBeforeTax": 1000.0, "taxRatePct": 13.0
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let dr_a_id = dr_a["data"]["id"].as_str().unwrap().to_string();

    let (st, ro_a) = api_call(
        &app,
        "POST",
        "/api/receipt-orders",
        &admin_tok,
        Some(pid_a),
        Some(json!({
            "supplierType": "SUPPLIER", "supplyUnitId": sup_id, "supplierId": sup_id,
            "receivingUnitType": "SELF_PROJECT", "receivingUnitId": pid_a,
            "orderDate": "2026-08-11", "materialContractId": con_a.id,
            "details": [{ "materialId": mat_id, "materialName": "螺纹钢", "unit": "吨", "receivedQty": 5.0, "priceBeforeTax": 1000.0, "taxRatePct": 13.0 }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ro_a_id = ro_a["data"]["id"].as_str().unwrap().to_string();

    let (st, st_a) = api_call(
        &app,
        "POST",
        "/api/settlements",
        &admin_tok,
        Some(pid_a),
        Some(json!({
            "contractId": con_a.id, "code": "JS-ISO-A", "amount": 5650.0, "settleDate": "2026-08-31", "statusCode": "CONFIRMED"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let st_a_id = st_a["data"]["id"].as_str().unwrap().to_string();

    let (st, fs_a) = api_call(
        &app,
        "POST",
        "/api/final-settlements/generate",
        &admin_tok,
        Some(pid_a),
        Some(json!({ "contractId": con_a.id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let fs_a_id = fs_a["data"]["id"].as_str().unwrap().to_string();

    // 4. GET export/download routes support ?projectId= fallback
    for uri in [
        format!("/api/daily-reports/export?projectId={}", pid_a),
        format!("/api/contracts/{}/export-word?projectId={}", con_a.id, pid_a),
        format!("/api/settlements/compliance-sheet?projectId={}&contractId={}&year=2026&month=8", pid_a, con_a.id),
        format!("/api/final-settlements/{}/export?projectId={}", fs_a_id, pid_a),
    ] {
        let (st, bytes) = api_bytes(&app, "GET", &uri, &tok_a_only, None).await;
        assert_eq!(st, StatusCode::OK, "GET {} failed", uri);
        assert_eq!(&bytes[..4], b"PK\x03\x04", "GET {} not zip/ooxml", uri);
    }

    // 5. Cross-project writes/reads blocked when member of both projects sends x-project-id = pid_b
    for (method, uri, body) in [
        ("PUT", format!("/api/contracts/{}", con_a.id), Some(json!({ "version": con_a.version, "name": "跨项目改" }))),
        ("DELETE", format!("/api/contracts/{}", con_a.id), None),
        ("GET", format!("/api/daily-reports/{}", dr_a_id), None),
        ("PUT", format!("/api/daily-reports/{}", dr_a_id), Some(json!({ "version": 1, "remark": "跨项目改" }))),
        ("DELETE", format!("/api/daily-reports/{}", dr_a_id), None),
        ("GET", format!("/api/receipt-orders/{}", ro_a_id), None),
        ("PUT", format!("/api/receipt-orders/{}", ro_a_id), Some(json!({ "version": 0, "remark": "跨项目改" }))),
        ("DELETE", format!("/api/receipt-orders/{}", ro_a_id), None),
        ("GET", format!("/api/settlements/{}", st_a_id), None),
        ("PUT", format!("/api/settlements/{}", st_a_id), Some(json!({ "version": 1, "remark": "跨项目改" }))),
        ("DELETE", format!("/api/settlements/{}", st_a_id), None),
        ("GET", format!("/api/final-settlements/{}", fs_a_id), None),
        ("PUT", format!("/api/final-settlements/{}", fs_a_id), Some(json!({ "version": 1, "remark": "跨项目改" }))),
        ("DELETE", format!("/api/final-settlements/{}", fs_a_id), None),
    ] {
        let (st, v) = api_call(&app, method, &uri, &tok_both, Some(pid_b), body).await;
        assert!(
            st == StatusCode::NOT_FOUND || st == StatusCode::FORBIDDEN || st == StatusCode::BAD_REQUEST,
            "cross-project {} {} succeeded unexpectedly: {} {:?}",
            method,
            uri,
            st,
            v
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn reg_archive_lock_blocks_writes_and_keeps_reads_unlocked() {
    let (app, store, token, dir) = setup_app().await;
    let pid = "local-default-project";
    let (sup_id, mat_id, _) = seed_master_data(&store, pid).await;

    let (st, c_res) = api_call(
        &app,
        "POST",
        "/api/contracts",
        &token,
        Some(pid),
        Some(json!({
            "code": "HT-ARCH-1", "name": "归档锁全链测试", "typeCode": "PURCHASE",
            "templateId": "tpl-1",
            "supplierId": sup_id, "amount": 22600.0, "taxRatePct": 13.0, "paymentMode": "100"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let cid = c_res["data"]["id"].as_str().unwrap().to_string();

    assert_eq!(
        api_call(&app, "POST", &format!("/api/contracts/{}/publish", cid), &token, Some(pid), None).await.0,
        StatusCode::OK
    );
    let (st, _) = upload_multipart(
        &app,
        &format!("/api/contracts/{}/sign", cid),
        &token,
        Some(pid),
        &[("signDate", "2026-08-20")],
        Some(("file", "signed.pdf", "application/pdf", b"%PDF-1.4 archive test")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Pre-create settlement, final settlement, and ledger before archiving
    let (st, st_res) = api_call(
        &app,
        "POST",
        "/api/settlements",
        &token,
        Some(pid),
        Some(json!({ "contractId": cid, "code": "JS-ARCH-1", "amount": 11300.0, "settleDate": "2026-08-31", "statusCode": "CONFIRMED" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sid = st_res["data"]["id"].as_str().unwrap().to_string();
    let s_ver = st_res["data"]["version"].as_i64().unwrap();

    let (st, fs_res) = api_call(
        &app,
        "POST",
        "/api/final-settlements/generate",
        &token,
        Some(pid),
        Some(json!({ "contractId": cid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let fid = fs_res["data"]["id"].as_str().unwrap().to_string();
    let f_item_id = fs_res["data"]["items"][0]["id"].as_str().unwrap().to_string();
    let (st, fs_att) = api_call(
        &app,
        "POST",
        &format!("/api/final-settlements/{}/attach", fid),
        &token,
        Some(pid),
        Some(json!({ "url": "/api/files/p/a/final.pdf", "fileName": "final.pdf" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "attach final settlement: {:?}", fs_att);
    let f_ver = fs_att["data"]["version"].as_i64().unwrap();

    // Refresh ledger so there is an active ledger row
    assert_eq!(
        api_call(&app, "POST", "/api/settlements/ledger/refresh", &token, Some(pid), None).await.0,
        StatusCode::OK
    );
    let (st, ledgers) = api_call(&app, "GET", "/api/settlements/ledger", &token, Some(pid), None).await;
    assert_eq!(st, StatusCode::OK);
    let ledger_id = ledgers["data"]["list"][0]["id"].as_str().unwrap().to_string();
    let ledger_ver = ledgers["data"]["list"][0]["version"].as_i64().unwrap();

    // Archive contract
    let (st, arch) = api_call(&app, "POST", &format!("/api/contracts/{}/archive", cid), &token, Some(pid), None).await;
    assert_eq!(st, StatusCode::OK);
    let c_ver = arch["data"]["version"].as_i64().unwrap();

    // All writes on archived contract chain must reject with 400
    let write_checks = [
        ("PUT", format!("/api/contracts/{}", cid), Some(json!({ "version": c_ver, "remark": "blocked" }))),
        ("POST", format!("/api/contracts/{}/reject", cid), None),
        ("POST", format!("/api/contracts/{}/milestones", cid), Some(json!({ "name": "M1", "planDate": "2026-09-01" }))),
        ("PUT", format!("/api/contracts/{}/ext", cid), Some(json!({ "bidName": "blocked" }))),
        ("POST", format!("/api/contracts/{}/material-pool", cid), Some(json!({ "materialIds": [mat_id] }))),
        ("POST", format!("/api/contracts/{}/draft-materials", cid), Some(json!({ "materialBaseIds": [mat_id] }))),
        ("POST", "/api/daily-reports".into(), Some(json!({ "contractId": cid, "materialBaseId": mat_id, "reportDate": "2026-08-22", "weighQty": 1.0 }))),
        ("POST", "/api/receipt-orders".into(), Some(json!({
            "supplierType": "SUPPLIER", "supplyUnitId": sup_id, "supplierId": sup_id,
            "receivingUnitType": "SELF_PROJECT", "receivingUnitId": pid,
            "orderDate": "2026-08-22", "materialContractId": cid,
            "details": [{ "materialId": mat_id, "receivedQty": 1.0, "priceBeforeTax": 100.0 }]
        }))),
        ("PUT", format!("/api/settlements/{}", sid), Some(json!({ "version": s_ver, "remark": "blocked" }))),
        ("DELETE", format!("/api/settlements/{}", sid), None),
        ("PUT", format!("/api/settlements/ledger/{}", ledger_id), Some(json!({ "version": ledger_ver, "remark": "blocked" }))),
        ("PUT", format!("/api/final-settlements/{}/items", fid), Some(json!({ "version": f_ver, "items": [{ "id": f_item_id, "settleMonth": "2026-08", "amount": 100.0 }] }))),
        ("POST", format!("/api/final-settlements/{}/attach", fid), Some(json!({ "url": "/api/files/p/a/b.pdf", "fileName": "b.pdf" }))),
        ("DELETE", format!("/api/final-settlements/{}", fid), None),
    ];
    for (method, uri, body) in write_checks {
        let (st, v) = api_call(&app, method, &uri, &token, Some(pid), body).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "archive lock missed {} {} => {:?}", method, uri, v);
    }

    // Reads & Exports remain unlocked
    assert_eq!(api_call(&app, "GET", &format!("/api/contracts/{}", cid), &token, Some(pid), None).await.0, StatusCode::OK);
    assert_eq!(api_call(&app, "GET", &format!("/api/contracts/{}/archive-check", cid), &token, Some(pid), None).await.0, StatusCode::OK);
    assert_eq!(api_bytes(&app, "GET", &format!("/api/contracts/{}/export-word", cid), &token, Some(pid)).await.0, StatusCode::OK);
    assert_eq!(api_bytes(&app, "GET", "/api/daily-reports/export", &token, Some(pid)).await.0, StatusCode::OK);
    assert_eq!(api_bytes(&app, "GET", &format!("/api/settlements/compliance-sheet?contractId={}&year=2026&month=8", cid), &token, Some(pid)).await.0, StatusCode::OK);
    assert_eq!(api_bytes(&app, "GET", &format!("/api/final-settlements/{}/export", fid), &token, Some(pid)).await.0, StatusCode::OK);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn reg_optimistic_locking_and_immutable_contract_fields() {
    let (app, store, token, dir) = setup_app().await;
    let pid = "local-default-project";
    let (sup_id, mat_id, _) = seed_master_data(&store, pid).await;

    let (st, c_res) = api_call(
        &app,
        "POST",
        "/api/contracts",
        &token,
        Some(pid),
        Some(json!({ "code": "HT-OL-1", "name": "乐观锁合同", "typeCode": "PURCHASE", "templateId": "tpl-1", "supplierId": sup_id, "amount": 10000.0 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let cid = c_res["data"]["id"].as_str().unwrap().to_string();
    let c_ver = c_res["data"]["version"].as_i64().unwrap();

    // Immutable fields check on PUT /api/contracts/:id
    for bad in [
        json!({ "version": c_ver, "code": "HT-CHANGED" }),
        json!({ "version": c_ver, "projectId": "other-proj" }),
        json!({ "version": c_ver, "status": "SIGNED" }),
    ] {
        let (st, _) = api_call(&app, "PUT", &format!("/api/contracts/{}", cid), &token, Some(pid), Some(bad)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
    }

    // Missing or stale version -> 409 on contract
    assert_eq!(
        api_call(&app, "PUT", &format!("/api/contracts/{}", cid), &token, Some(pid), Some(json!({ "remark": "no ver" }))).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api_call(&app, "PUT", &format!("/api/contracts/{}", cid), &token, Some(pid), Some(json!({ "version": c_ver + 99, "remark": "stale" }))).await.0,
        StatusCode::CONFLICT
    );

    // Publish + sign contract so settlement_ledgers refresh generates a ledger row
    assert_eq!(
        api_call(&app, "POST", &format!("/api/contracts/{}/publish", cid), &token, Some(pid), None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        upload_multipart(
            &app,
            &format!("/api/contracts/{}/sign", cid),
            &token,
            Some(pid),
            &[("signDate", "2026-08-10")],
            Some(("file", "ol.pdf", "application/pdf", b"%PDF-1.4 ol")),
        )
        .await
        .0,
        StatusCode::OK
    );

    // Daily report 409
    let (_, dr) = api_call(
        &app,
        "POST",
        "/api/daily-reports",
        &token,
        Some(pid),
        Some(json!({ "contractId": cid, "materialBaseId": mat_id, "reportDate": "2026-08-12", "weighQty": 3.0 })),
    )
    .await;
    let dr_id = dr["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        api_call(&app, "PUT", &format!("/api/daily-reports/{}", dr_id), &token, Some(pid), Some(json!({ "remark": "no ver" }))).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api_call(&app, "PUT", &format!("/api/daily-reports/{}", dr_id), &token, Some(pid), Some(json!({ "version": 999, "remark": "stale" }))).await.0,
        StatusCode::CONFLICT
    );

    // Receipt order 409
    let (_, ro) = api_call(
        &app,
        "POST",
        "/api/receipt-orders",
        &token,
        Some(pid),
        Some(json!({
            "supplierType": "SUPPLIER", "supplyUnitId": sup_id, "supplierId": sup_id,
            "receivingUnitType": "SELF_PROJECT", "receivingUnitId": pid,
            "orderDate": "2026-08-12", "materialContractId": cid,
            "details": [{ "materialId": mat_id, "receivedQty": 3.0, "priceBeforeTax": 100.0 }]
        })),
    )
    .await;
    let ro_id = ro["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        api_call(&app, "PUT", &format!("/api/receipt-orders/{}", ro_id), &token, Some(pid), Some(json!({ "remark": "no ver" }))).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api_call(&app, "PUT", &format!("/api/receipt-orders/{}", ro_id), &token, Some(pid), Some(json!({ "version": 999, "remark": "stale" }))).await.0,
        StatusCode::CONFLICT
    );

    // Settlement + reject 409
    let (_, st_res) = api_call(
        &app,
        "POST",
        "/api/settlements",
        &token,
        Some(pid),
        Some(json!({ "contractId": cid, "code": "JS-OL-1", "amount": 5000.0, "settleDate": "2026-08-31", "statusCode": "CONFIRMED" })),
    )
    .await;
    let sid = st_res["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        api_call(&app, "PUT", &format!("/api/settlements/{}", sid), &token, Some(pid), Some(json!({ "remark": "no ver" }))).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api_call(&app, "PUT", &format!("/api/settlements/{}", sid), &token, Some(pid), Some(json!({ "version": 999, "remark": "stale" }))).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api_call(&app, "POST", &format!("/api/settlements/{}/reject", sid), &token, Some(pid), Some(json!({ "version": 999 }))).await.0,
        StatusCode::CONFLICT
    );

    // Ledger 409
    assert_eq!(api_call(&app, "POST", "/api/settlements/ledger/refresh", &token, Some(pid), None).await.0, StatusCode::OK);
    let (_, ledgers) = api_call(&app, "GET", "/api/settlements/ledger", &token, Some(pid), None).await;
    let lid = ledgers["data"]["list"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        api_call(&app, "PUT", &format!("/api/settlements/ledger/{}", lid), &token, Some(pid), Some(json!({ "remark": "no ver" }))).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api_call(&app, "PUT", &format!("/api/settlements/ledger/{}", lid), &token, Some(pid), Some(json!({ "version": 999, "remark": "stale" }))).await.0,
        StatusCode::CONFLICT
    );

    // Final settlement + items 409
    let (_, fs_res) = api_call(&app, "POST", "/api/final-settlements/generate", &token, Some(pid), Some(json!({ "contractId": cid }))).await;
    let fid = fs_res["data"]["id"].as_str().unwrap().to_string();
    let f_item_id = fs_res["data"]["items"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        api_call(&app, "PUT", &format!("/api/final-settlements/{}", fid), &token, Some(pid), Some(json!({ "remark": "no ver" }))).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api_call(&app, "PUT", &format!("/api/final-settlements/{}", fid), &token, Some(pid), Some(json!({ "version": 999, "remark": "stale" }))).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api_call(
            &app,
            "PUT",
            &format!("/api/final-settlements/{}/items", fid),
            &token,
            Some(pid),
            Some(json!({ "version": 999, "items": [{ "id": f_item_id, "settleMonth": "2026-08", "amount": 5000.0 }] })),
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn reg_supplement_chain_draft_exclusion_and_over_amount_block() {
    let (app, store, token, dir) = setup_app().await;
    let pid = "local-default-project";
    let (sup_id, mat_id, _) = seed_master_data(&store, pid).await;

    // Enable strict over-amount BLOCK policy
    let now = now_ms();
    sqlx::query(
        "INSERT INTO sys_params (id, key, value, version, synced, deleted, created_at, updated_at)
         VALUES (?, 'settlement.over_amount_policy', 'BLOCK', 0, 0, 0, ?, ?)
         ON CONFLICT(key) WHERE deleted = 0 DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(Uuid::new_v4().simple().to_string())
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    // Main contract: 10 tons * 1000 * 1.13 = 11300
    let (st, main_res) = api_call(
        &app,
        "POST",
        "/api/contracts",
        &token,
        Some(pid),
        Some(json!({
            "code": "HT-CHAIN-MAIN", "name": "主合同", "typeCode": "PURCHASE",
            "templateId": "tpl-1",
            "supplierId": sup_id, "amount": 11300.0, "taxRatePct": 13.0
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "main create: {:?}", main_res);
    let main_id = main_res["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        api_call(&app, "POST", &format!("/api/contracts/{}/material-pool", main_id), &token, Some(pid), Some(json!({ "materialIds": [mat_id] }))).await.0,
        StatusCode::OK
    );
    assert_eq!(
        api_call(&app, "POST", &format!("/api/contracts/{}/draft-materials", main_id), &token, Some(pid), Some(json!({ "materialBaseIds": [mat_id] }))).await.0,
        StatusCode::OK
    );
    let (_, main_dm) = api_call(&app, "GET", &format!("/api/contracts/{}/draft-materials", main_id), &token, Some(pid), None).await;
    let main_dm_id = main_dm["data"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        api_call(
            &app,
            "PUT",
            &format!("/api/contracts/{}/draft-materials", main_id),
            &token,
            Some(pid),
            Some(json!({ "rows": [{ "id": main_dm_id, "unit": "吨(t)", "qty": 10.0, "priceBeforeTax": 1000.0, "taxRatePct": 13.0 }] })),
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        api_call(&app, "POST", &format!("/api/contracts/{}/publish", main_id), &token, Some(pid), None).await.0,
        StatusCode::OK
    );
    let (st, _) = upload_multipart(
        &app,
        &format!("/api/contracts/{}/sign", main_id),
        &token,
        Some(pid),
        &[("signDate", "2026-08-20")],
        Some(("file", "main.pdf", "application/pdf", b"%PDF-1.4 main")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Supplement: PRICE_DOWN drops price_before_tax from 1000 -> 800 on 10 tons => changeAmount = -2260, amount = 9040
    let (st, supp) = api_call(
        &app,
        "POST",
        "/api/contracts",
        &token,
        Some(pid),
        Some(json!({
            "code": "HT-CHAIN-MAIN-BC1",
            "isSupplement": "Y",
            "parentContractId": main_id,
            "supplementTypeCode": "PRICE_DOWN",
            "templateId": "tpl-1",
            "name": "降价补充协议",
            "supplierId": sup_id,
            "taxRatePct": 13.0
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "supp create: {:?}", supp);
    let supp_id = supp["data"]["id"].as_str().unwrap().to_string();

    assert_eq!(
        api_call(&app, "POST", &format!("/api/contracts/{}/material-pool", supp_id), &token, Some(pid), Some(json!({ "materialIds": [mat_id] }))).await.0,
        StatusCode::OK
    );
    assert_eq!(
        api_call(&app, "POST", &format!("/api/contracts/{}/draft-materials", supp_id), &token, Some(pid), Some(json!({ "materialBaseIds": [mat_id] }))).await.0,
        StatusCode::OK
    );
    let (_, dm) = api_call(&app, "GET", &format!("/api/contracts/{}/draft-materials", supp_id), &token, Some(pid), None).await;
    let dm_id = dm["data"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        api_call(
            &app,
            "PUT",
            &format!("/api/contracts/{}/draft-materials", supp_id),
            &token,
            Some(pid),
            Some(json!({ "rows": [{ "id": dm_id, "unit": "吨(t)", "qty": 10.0, "priceBeforeTax": 800.0, "taxRatePct": 13.0 }] })),
        )
        .await
        .0,
        StatusCode::OK
    );

    let (st, pub_s) = api_call(&app, "POST", &format!("/api/contracts/{}/publish", supp_id), &token, Some(pid), None).await;
    assert_eq!(st, StatusCode::OK);
    // Verify supplement delta: changeAmount == -2260, NOT +9040!
    assert_eq!(pub_s["data"]["changeAmount"], -2260.0);

    // Contract chain effective total must be 11300 + (-2260) = 9040 (never 11300 + 9040)
    let (st, ful) = api_call(&app, "GET", &format!("/api/contracts/{}/fulfillment", main_id), &token, Some(pid), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ful["data"]["currentAmount"], 9040.0);

    // DRAFT settlement above cap (9500 > 9040) is ALLOWED while DRAFT and excluded from settled totals
    let (st, draft_st) = api_call(
        &app,
        "POST",
        "/api/settlements",
        &token,
        Some(pid),
        Some(json!({
            "contractId": main_id, "code": "JS-DRAFT-CAP", "amount": 9500.0,
            "settleDate": "2026-07-30", "statusCode": "DRAFT"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let draft_sid = draft_st["data"]["id"].as_str().unwrap().to_string();
    let draft_ver = draft_st["data"]["version"].as_i64().unwrap();

    // Confirmed settlement within chain cap (9000 <= 9040)
    let (st, ok_st) = api_call(
        &app,
        "POST",
        "/api/settlements",
        &token,
        Some(pid),
        Some(json!({
            "contractId": main_id, "code": "JS-CONF-1", "amount": 9000.0,
            "settleDate": "2026-08-31", "statusCode": "CONFIRMED"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "confirmed within 9040 failed: {:?}", ok_st);

    // Confirmed settlement exceeding cap (9000 + 100 > 9040) -> BLOCKED 400
    let (st, blk) = api_call(
        &app,
        "POST",
        "/api/settlements",
        &token,
        Some(pid),
        Some(json!({
            "contractId": main_id, "code": "JS-OVER-BLK", "amount": 100.0,
            "settleDate": "2026-09-30", "statusCode": "CONFIRMED"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "expected BLOCK 400, got {:?}", blk);

    // Transitioning oversized DRAFT -> CONFIRMED also BLOCKED 400
    let (st, _) = api_call(
        &app,
        "PUT",
        &format!("/api/settlements/{}", draft_sid),
        &token,
        Some(pid),
        Some(json!({ "version": draft_ver, "statusCode": "CONFIRMED" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // FinalSettlement generate excludes the DRAFT settlement (only 9000, not 9000 + 9500)
    let (st, fs) = api_call(
        &app,
        "POST",
        "/api/final-settlements/generate",
        &token,
        Some(pid),
        Some(json!({ "contractId": main_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(fs["data"]["totalAmount"], 9000.0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn reg_calc_precision_receipt_derivation_and_duplicate_code() {
    // 1. cms-calc precision boundaries
    assert_eq!(cms_calc::calc_round2(Some(10.125)), 10.13);
    assert_eq!(cms_calc::calc_round2(Some(0.1 + 0.2)), 0.3);
    assert_eq!(cms_calc::calc_round4(Some(10.12345)), 10.1235);
    assert_eq!(cms_calc::calc_calc_price_with_tax("1000", "13", 4), Some(1130.0));
    assert_eq!(cms_calc::calc_calc_total_with_tax("1130", "3.33", 2), Some(3762.9));

    let (app, store, token, dir) = setup_app().await;
    let pid_a = "local-default-project";
    let (sup_id, mat_id, _) = seed_master_data(&store, pid_a).await;
    let proj_b = store.create_project(&json!({ "code": "P-DUP", "name": "查重项目B" })).await.unwrap();

    // 2. Global duplicate contract code rejected across projects, reusable after soft delete
    let (st, c1) = api_call(
        &app,
        "POST",
        "/api/contracts",
        &token,
        Some(pid_a),
        Some(json!({ "code": "HT-UNIQ-99", "name": "合同A", "supplierId": sup_id, "amount": 5000.0 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let c1_id = c1["data"]["id"].as_str().unwrap().to_string();

    let (st, dup_res) = api_call(
        &app,
        "POST",
        "/api/contracts",
        &token,
        Some(&proj_b.id),
        Some(json!({ "code": "HT-UNIQ-99", "name": "跨项目重号", "amount": 1000.0 })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "duplicate code allowed: {:?}", dup_res);

    // Soft-delete contract A -> code becomes reusable
    assert_eq!(
        api_call(&app, "DELETE", &format!("/api/contracts/{}", c1_id), &token, Some(pid_a), None).await.0,
        StatusCode::OK
    );
    let (st, c2) = api_call(
        &app,
        "POST",
        "/api/contracts",
        &token,
        Some(&proj_b.id),
        Some(json!({ "code": "HT-UNIQ-99", "name": "软删后复用", "amount": 1000.0, "status": "SIGNED" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "reuse after soft-delete failed: {:?}", c2);

    // 3. ReceiptOrder -> Settlement items derivation & fallback + preserve existing items on 0 receipts
    let con = store
        .create_contract_full(
            &json!({ "code": "HT-DRV-1", "name": "派生合同", "supplierId": sup_id, "amount": 50000.0, "status": "SIGNED" }),
            Some(pid_a),
            Some("local-admin"),
            false,
        )
        .await
        .unwrap();

    // Create settlement with an existing manual item
    let (st, st_res) = api_call(
        &app,
        "POST",
        "/api/settlements",
        &token,
        Some(pid_a),
        Some(json!({
            "contractId": con.id, "code": "JS-DRV-1", "amount": 100.0, "settleDate": "2026-08-31",
            "statusCode": "DRAFT", "settlePeriod": "2026-08",
            "items": [{ "materialBaseId": mat_id, "qty": 1.0, "priceBeforeTax": 100.0, "taxRatePct": 0.0 }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sid = st_res["data"]["id"].as_str().unwrap().to_string();

    // Rebuild when 0 matching receipts -> 400 and preserves existing item
    let (st, _) = api_call(&app, "POST", &format!("/api/settlements/{}/items/from-receipts", sid), &token, Some(pid_a), None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (_, st_after) = api_call(&app, "GET", &format!("/api/settlements/{}", sid), &token, Some(pid_a), None).await;
    assert_eq!(st_after["data"]["items"].as_array().unwrap().len(), 1);

    // Create ReceiptOrder in period 2026-08 with empty details + matching confirmed DailyReport fallback
    let (st, ro) = api_call(
        &app,
        "POST",
        "/api/receipt-orders",
        &token,
        Some(pid_a),
        Some(json!({
            "supplierType": "SUPPLIER", "supplyUnitId": sup_id, "supplierId": sup_id,
            "receivingUnitType": "SELF_PROJECT", "receivingUnitId": pid_a,
            "orderDate": "2026-08-18", "materialContractId": con.id, "details": []
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ro_id = ro["data"]["id"].as_str().unwrap().to_string();

    assert_eq!(
        api_call(
            &app,
            "POST",
            "/api/daily-reports",
            &token,
            Some(pid_a),
            Some(json!({
                "contractId": con.id, "receiptOrderId": ro_id, "materialBaseId": mat_id,
                "reportDate": "2026-08-18", "weighQty": 4.0, "priceBeforeTax": 1000.0,
                "taxRatePct": 13.0, "confirmStatusCode": "CONFIRMED"
            })),
        )
        .await
        .0,
        StatusCode::OK
    );

    let (st, reb) = api_call(&app, "POST", &format!("/api/settlements/{}/items/from-receipts", sid), &token, Some(pid_a), None).await;
    assert_eq!(st, StatusCode::OK, "rebuild from fallback daily_report failed: {:?}", reb);
    assert_eq!(reb["data"]["itemsAmount"], 4520.0);

    let _ = std::fs::remove_dir_all(&dir);
}

fn build_deflate_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    let mut out = Vec::new();
    let mut cd = Vec::new();
    let crc32 = crc::Crc::<u32>::new(&crc::CRC_32_ISO_HDLC);

    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let sum = crc32.checksum(data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).unwrap();
        let comp = enc.finish().unwrap();

        let local_offset = out.len() as u32;
        out.extend_from_slice(&0x04034b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes()); // Deflate method 8
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&sum.to_le_bytes());
        out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&comp);

        cd.extend_from_slice(&0x02014b50u32.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&8u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&sum.to_le_bytes());
        cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&local_offset.to_le_bytes());
        cd.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = cd.len() as u32;
    out.extend_from_slice(&cd);
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[tokio::test]
async fn reg_xlsx_deflate_csv_bom_and_s3_soft_delete() {
    let (app, store, token, dir) = setup_app().await;
    let pid = "local-default-project";
    let (sup_id, mat_id, _) = seed_master_data(&store, pid).await;

    // 1. Download template xlsx (Stored ZIP), re-pack every entry with Deflate (method 8), append one contract row
    let (st, tpl_bytes) = api_bytes(&app, "GET", "/api/contracts/template", &token, Some(pid)).await;
    assert_eq!(st, StatusCode::OK);
    let orig_entries = ooxml::read_zip_entries(&tpl_bytes).unwrap();
    let sheet = orig_entries
        .iter()
        .find(|(p, _)| p == "xl/worksheets/sheet1.xml")
        .map(|(_, b)| String::from_utf8_lossy(b).to_string())
        .unwrap();
    let new_sheet = sheet.replace(
        "</sheetData>",
        "<row r=\"3\">\
            <c r=\"A3\" t=\"inlineStr\"><is><t>HT-DEF-01</t></is></c>\
            <c r=\"B3\" t=\"inlineStr\"><is><t>Deflate压缩导入合同</t></is></c>\
            <c r=\"C3\" t=\"inlineStr\"><is><t>PURCHASE</t></is></c>\
            <c r=\"D3\" t=\"inlineStr\"><is><t>宝钢贸易有限公司</t></is></c>\
            <c r=\"E3\" t=\"inlineStr\"><is><t>2026-08-20</t></is></c>\
            <c r=\"F3\"><v>8800</v></c>\
            <c r=\"G3\"><v>13</v></c>\
        </row></sheetData>",
    );
    let mut patched: Vec<(String, Vec<u8>)> = orig_entries
        .into_iter()
        .map(|(p, b)| if p == "xl/worksheets/sheet1.xml" { (p, new_sheet.as_bytes().to_vec()) } else { (p, b) })
        .collect();
    let entry_refs: Vec<(&str, &[u8])> = patched.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
    let deflate_xlsx = build_deflate_zip(&entry_refs);
    patched.clear();

    let (st, val_res) = upload_multipart(
        &app,
        "/api/contracts/import/validate",
        &token,
        Some(pid),
        &[],
        Some(("file", "deflate.xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", &deflate_xlsx)),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(val_res["data"]["valid"], true, "deflate xlsx validate failed: {:?}", val_res);

    let (st, imp_res) = upload_multipart(
        &app,
        "/api/contracts/import",
        &token,
        Some(pid),
        &[],
        Some(("file", "deflate.xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", &deflate_xlsx)),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(imp_res["data"]["created"].as_u64().unwrap() >= 1);

    // 2. DailyReport CSV with UTF-8 BOM
    let _con = store
        .create_contract_full(
            &json!({ "code": "HT-BOM-1", "name": "BOM合同", "supplierId": sup_id, "amount": 5000.0, "status": "SIGNED" }),
            Some(pid),
            Some("local-admin"),
            false,
        )
        .await
        .unwrap();
    let mut csv_bom = b"\xEF\xBB\xBF\xE6\x8A\xA5\xE8\xA1\xA8\xE6\x97\xA5\xE6\x9C\x9F,\xE5\x90\x88\xE5\x90\x8C\xE7\xBC\x96\xE5\x8F\xB7,\xE7\x89\xA9\xE8\xB5\x84\xE5\x90\x8D\xE7\xA7\xB0,\xE8\xA7\x84\xE6\xA0\xBC\xE5\x9E\x8B\xE5\x8F\xB7,\xE8\xBF\x87\xE7\xA3\x85\xE6\x95\xB0\xE9\x87\x8F,\xE4\xB8\x8D\xE5\x90\xAB\xE7\xA8\x8E\xE5\x8D\x95\xE4\xBB\xB7,\xE7\xA8\x8E\xE7\x8E\x87(%)\n".to_vec();
    csv_bom.extend_from_slice("2026-08-25,HT-BOM-1,螺纹钢,HRB400E-20,6,1000,13\n".as_bytes());
    let (st, dr_imp) = upload_multipart(
        &app,
        "/api/daily-reports/import",
        &token,
        Some(pid),
        &[],
        Some(("file", "bom.csv", "text/csv", &csv_bom)),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "BOM CSV import failed: {:?}", dr_imp);
    assert_eq!(dr_imp["data"]["created"], 1);
    let _ = mat_id;
    let _ = std::fs::remove_dir_all(&dir);

    // 3. S3 soft-delete propagation Device A -> Device B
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

    let dir_a = std::env::temp_dir().join(format!("cms-b2-sd-a-{}", Uuid::new_v4().simple()));
    let dir_b = std::env::temp_dir().join(format!("cms-b2-sd-b-{}", Uuid::new_v4().simple()));
    let a = LocalStore::open(Path::new(":memory:"), &dir_a, Some("dev-a".into())).await.unwrap();
    let b = LocalStore::open(Path::new(":memory:"), &dir_b, Some("dev-b".into())).await.unwrap();
    let cfg = S3Config {
        endpoint: format!("http://{}", addr),
        region: "us-east-1".into(),
        bucket: "cms-sd".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        prefix: "cms/sd".into(),
        force_path_style: true,
    };
    a.save_s3_config(&cfg).await.unwrap();
    b.save_s3_config(&cfg).await.unwrap();

    let (sup_a, _, _) = seed_master_data(&a, pid).await;
    let con_s3 = a
        .create_contract_full(
            &json!({ "code": "HT-DEL-S3", "name": "软删同步", "supplierId": sup_a, "amount": 1000.0, "status": "SIGNED" }),
            Some(pid),
            Some("local-admin"),
            false,
        )
        .await
        .unwrap();
    assert!(run_sync(&a).await.unwrap().errors.is_empty());
    assert!(run_sync(&b).await.unwrap().errors.is_empty());
    assert!(b.get_contract_detail(&con_s3.id, Some(pid)).await.unwrap().is_some());

    // Soft-delete on Device A, push, pull on Device B -> disappears from Device B
    a.delete_contract(&con_s3.id).await.unwrap();
    assert!(run_sync(&a).await.unwrap().errors.is_empty());
    assert!(run_sync(&b).await.unwrap().errors.is_empty());
    assert!(b.get_contract_detail(&con_s3.id, Some(pid)).await.unwrap().is_none());

    server_task.abort();
    let _ = tokio::fs::remove_dir_all(&dir_a).await;
    let _ = tokio::fs::remove_dir_all(&dir_b).await;
}

// ============================================================================
// Gate 2 Empirical Bug Probes (Reproducible SPEC / NestJS Parity Violations)
// ============================================================================

#[tokio::test]
async fn probe_bug_contracts_missing_x_project_id_and_cross_project_idor() {
    let (app, store, admin_tok, dir) = setup_app().await;
    let pid_a = "local-default-project";
    let (sup_id, _mat_id, _) = seed_master_data(&store, pid_a).await;
    let proj_b = store.create_project(&json!({ "code": "P-IDOR", "name": "越权项目B" })).await.unwrap();
    let pid_b = proj_b.id.as_str();

    let (_uid_b, tok_b_only) = setup_member_user(&store, "only_b", &[pid_b]).await;
    let (_uid_ab, tok_ab) = setup_member_user(&store, "both_ab", &[pid_a, pid_b]).await;

    let (_, created) = api_call(
        &app,
        "POST",
        "/api/contracts",
        &admin_tok,
        Some(pid_a),
        Some(json!({ "code": "HT-IDOR-1", "name": "敏感合同", "supplierId": sup_id, "amount": 5000.0 })),
    )
    .await;
    let cid = created["data"]["id"].as_str().unwrap().to_string();

    let (st, _) = upload_multipart(
        &app,
        &format!("/api/contracts/{}/sign", cid),
        &admin_tok,
        Some(pid_a),
        &[("signDate", "2026-08-20")],
        Some(("file", "secret.pdf", "application/pdf", b"%PDF-1.4 secret-signed")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 1. Missing x-project-id MUST return 400 (code 1412) per SPEC.md §1.5
    let mut violations = Vec::new();
    for (method, uri) in [
        ("GET", format!("/api/contracts/{}", cid)),
        ("GET", format!("/api/contracts/{}/ext", cid)),
        ("GET", format!("/api/contracts/{}/material-pool", cid)),
        ("GET", format!("/api/contracts/{}/draft-materials", cid)),
        ("GET", format!("/api/contracts/{}/changes", cid)),
        ("GET", format!("/api/contracts/{}/next-supplement-code", cid)),
        ("GET", format!("/api/contracts/{}/signed-file", cid)),
        ("GET", format!("/api/receipt-orders/contract-materials?contractId={}", cid)),
    ] {
        let (st, _) = api_call_or_bytes_status(&app, method, &uri, &admin_tok, None).await;
        if st != StatusCode::BAD_REQUEST {
            violations.push(format!("missing x-project-id: {} {} returned {} (expected 400/1412)", method, uri, st));
        }
    }

    // 2. Non-member of Project A MUST NOT read Project A contract/materials even without header or with x-project-id = pid_a
    let (st, _) = api_call(&app, "GET", &format!("/api/contracts/{}", cid), &tok_b_only, Some(pid_a), None).await;
    if st != StatusCode::FORBIDDEN {
        violations.push(format!("non-member cross-project GET /api/contracts/:id returned {} (expected 403)", st));
    }
    let (st, _) = api_call(&app, "GET", &format!("/api/receipt-orders/contract-materials?contractId={}", cid), &tok_b_only, Some(pid_a), None).await;
    if st != StatusCode::FORBIDDEN {
        violations.push(format!("non-member cross-project GET /api/receipt-orders/contract-materials returned {} (expected 403)", st));
    }

    // 3. Multi-project member passing x-project-id = pid_b MUST NOT read Project A signed-file or contract
    let (st, _) = api_bytes(&app, "GET", &format!("/api/contracts/{}/signed-file", cid), &tok_ab, Some(pid_b)).await;
    if st == StatusCode::OK {
        violations.push(format!("cross-project signed-file returned 200 when x-project-id={}", pid_b));
    }
    let (st, _) = api_call(&app, "GET", &format!("/api/contracts/{}", cid), &tok_ab, Some(pid_b), None).await;
    if st == StatusCode::OK {
        violations.push(format!("cross-project GET /api/contracts/:id returned 200 when x-project-id={}", pid_b));
    }

    // 4. POST /api/contracts?projectId=... without x-project-id MUST return 400 + code 1412 (not accept query fallback on POST)
    let (st, post_q) = api_call(
        &app,
        "POST",
        &format!("/api/contracts?projectId={}", pid_a),
        &admin_tok,
        None,
        Some(json!({ "name": "不应绕过header校验" })),
    )
    .await;
    if post_q["code"] != 1412 {
        violations.push(format!(
            "POST /api/contracts?projectId=... without x-project-id accepted query fallback: {} {:?}",
            st, post_q
        ));
    }

    let _ = std::fs::remove_dir_all(&dir);
    assert!(violations.is_empty(), "Project isolation violations:\n{}", violations.join("\n"));
}

async fn api_call_or_bytes_status(
    app: &Router,
    method: &str,
    uri: &str,
    token: &str,
    project_id: Option<&str>,
) -> (StatusCode, Vec<u8>) {
    api_bytes(app, method, uri, token, project_id).await
}

#[tokio::test]
async fn probe_bug_daily_report_s3_sync_update_drops_fields() {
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

    let dir_a = std::env::temp_dir().join(format!("cms-b2-dr-a-{}", Uuid::new_v4().simple()));
    let dir_b = std::env::temp_dir().join(format!("cms-b2-dr-b-{}", Uuid::new_v4().simple()));
    let a = LocalStore::open(Path::new(":memory:"), &dir_a, Some("dev-a".into())).await.unwrap();
    let b = LocalStore::open(Path::new(":memory:"), &dir_b, Some("dev-b".into())).await.unwrap();
    let cfg = S3Config {
        endpoint: format!("http://{}", addr),
        region: "us-east-1".into(),
        bucket: "cms-dr-sync".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        prefix: "cms/dr".into(),
        force_path_style: true,
    };
    a.save_s3_config(&cfg).await.unwrap();
    b.save_s3_config(&cfg).await.unwrap();

    let pid = "local-default-project";
    let (sup_id, mat_id, _) = seed_master_data(&a, pid).await;
    let con = a
        .create_contract_full(
            &json!({ "code": "HT-DR-S3", "name": "日报同步合同", "supplierId": sup_id, "status": "SIGNED" }),
            Some(pid),
            Some("local-admin"),
            false,
        )
        .await
        .unwrap();
    let dr = a
        .create_daily_report(
            &json!({
                "contractId": con.id, "materialBaseId": mat_id, "reportDate": "2026-08-18",
                "weighQty": 5.0, "plateNo": "沪A11111", "steelBrand": "宝钢", "usePosition": "1号楼",
                "stdPrice": 900.0, "incomePrice": 1100.0
            }),
            pid,
        )
        .await
        .unwrap();

    assert!(run_sync(&a).await.unwrap().errors.is_empty());
    assert!(run_sync(&b).await.unwrap().errors.is_empty());

    // Update extended columns on Device A, then re-sync to Device B
    let cur_dr = a.get_daily_report(&dr.id, Some(pid)).await.unwrap().unwrap();
    a.update_daily_report(
        &dr.id,
        &json!({
            "version": cur_dr.version,
            "plateNo": "沪B22222",
            "steelBrand": "沙钢",
            "usePosition": "2号楼",
            "stdPrice": 950.0,
            "incomePrice": 1200.0
        }),
        pid,
        true,
    )
    .await
    .unwrap();
    assert!(run_sync(&a).await.unwrap().errors.is_empty());
    assert!(run_sync(&b).await.unwrap().errors.is_empty());

    let b_dr = b.get_daily_report(&dr.id, Some(pid)).await.unwrap().unwrap();
    server_task.abort();
    let _ = tokio::fs::remove_dir_all(&dir_a).await;
    let _ = tokio::fs::remove_dir_all(&dir_b).await;

    assert_eq!(b_dr.plate_no.as_deref(), Some("沪B22222"));
    assert_eq!(b_dr.steel_brand.as_deref(), Some("沙钢"));
    assert_eq!(b_dr.use_position.as_deref(), Some("2号楼"));
    assert_eq!(b_dr.std_price, Some(950.0));
    assert_eq!(b_dr.income_price, Some(1200.0));
}

#[tokio::test]
async fn probe_bug_ledger_import_upsert_bypasses_archive_lock() {
    let (app, store, token, dir) = setup_app().await;
    let pid = "local-default-project";
    let (sup_id, _, _) = seed_master_data(&store, pid).await;

    let con = store
        .create_contract_full(
            &json!({ "code": "HT-LIMP-1", "name": "台账导入锁", "supplierId": sup_id, "amount": 10000.0, "status": "SIGNED" }),
            Some(pid),
            Some("local-admin"),
            false,
        )
        .await
        .unwrap();
    assert_eq!(
        api_call(
            &app,
            "POST",
            "/api/settlements",
            &token,
            Some(pid),
            Some(json!({ "contractId": con.id, "code": "JS-LIMP-1", "amount": 10000.0, "settleDate": "2026-08-31", "statusCode": "CONFIRMED" })),
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(api_call(&app, "POST", "/api/settlements/ledger/refresh", &token, Some(pid), None).await.0, StatusCode::OK);
    let (st, fs_res) = api_call(&app, "POST", "/api/final-settlements/generate", &token, Some(pid), Some(json!({ "contractId": con.id }))).await;
    assert_eq!(st, StatusCode::OK, "generate fs: {:?}", fs_res);
    let fid = fs_res["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        api_call(
            &app,
            "POST",
            &format!("/api/final-settlements/{}/attach", fid),
            &token,
            Some(pid),
            Some(json!({ "url": "/api/files/p/a/final.pdf", "fileName": "final.pdf" })),
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(api_call(&app, "POST", &format!("/api/contracts/{}/archive", con.id), &token, Some(pid), None).await.0, StatusCode::OK);

    let csv = "\u{FEFF}合同编号,结算月份,本月开票额,本年结算收入,开累结算收入,是否挂账,备注\nHT-LIMP-1,2026-08,10000,9999,9999,Y,绕过归档锁\n";
    let (st, res) = upload_multipart(
        &app,
        "/api/settlements/ledger/import?mode=upsert",
        &token,
        Some(pid),
        &[],
        Some(("file", "ledger.csv", "text/csv", csv.as_bytes())),
    )
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(st, StatusCode::BAD_REQUEST, "archived contract allowed ledger upsert import: {:?}", res);
}

#[tokio::test]
async fn probe_bug_corrupt_xlsx_silently_accepted_as_csv() {
    let (app, store, token, dir) = setup_app().await;
    let pid = "local-default-project";
    seed_master_data(&store, pid).await;

    let (st, res) = upload_multipart(
        &app,
        "/api/contracts/import/validate",
        &token,
        Some(pid),
        &[],
        Some(("file", "corrupt.xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", b"NOT-A-VALID-ZIP-XLSX")),
    )
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(st, StatusCode::BAD_REQUEST, "corrupt .xlsx should fail validation, got: {:?}", res);
}

#[tokio::test]
async fn probe_bug_sign_contract_extension_and_receipt_update_validation() {
    let (app, store, token, dir) = setup_app().await;
    let pid = "local-default-project";
    let (sup_id, mat_id, _) = seed_master_data(&store, pid).await;

    let (_, c) = api_call(
        &app,
        "POST",
        "/api/contracts",
        &token,
        Some(pid),
        Some(json!({ "code": "HT-SIGN-EXT", "name": "签章格式测试", "templateId": "tpl-1", "supplierId": sup_id, "amount": 5000.0 })),
    )
    .await;
    let cid = c["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(api_call(&app, "POST", &format!("/api/contracts/{}/publish", cid), &token, Some(pid), None).await.0, StatusCode::OK);

    // 1. NestJS allows only .pdf/.jpg/.jpeg/.png/.docx for sign
    let (st_sign, sign_res) = upload_multipart(
        &app,
        &format!("/api/contracts/{}/sign", cid),
        &token,
        Some(pid),
        &[("signDate", "2026-08-20")],
        Some(("file", "payload.txt", "text/plain", b"plain text should not pass")),
    )
    .await;

    // 2. PUT /api/receipt-orders/:id changing supplierType -> SUPPLIER without supplierId must reject 400 per validateDynamic
    let con = store
        .create_contract_full(
            &json!({ "code": "HT-RO-UPD", "name": "收料校验", "supplierId": sup_id, "status": "SIGNED" }),
            Some(pid),
            Some("local-admin"),
            false,
        )
        .await
        .unwrap();
    let (_, ro) = api_call(
        &app,
        "POST",
        "/api/receipt-orders",
        &token,
        Some(pid),
        Some(json!({
            "supplierType": "SELF_PROJECT", "supplyUnitId": pid,
            "receivingUnitType": "SELF_PROJECT", "receivingUnitId": pid,
            "orderDate": "2026-08-18",
            "details": [{ "materialId": mat_id, "receivedQty": 2.0 }]
        })),
    )
    .await;
    let ro_id = ro["data"]["id"].as_str().unwrap().to_string();
    let ro_ver = ro["data"]["version"].as_i64().unwrap();

    let (st_ro, ro_upd) = api_call(
        &app,
        "PUT",
        &format!("/api/receipt-orders/{}", ro_id),
        &token,
        Some(pid),
        Some(json!({ "version": ro_ver, "supplierType": "SUPPLIER", "materialContractId": con.id })),
    )
    .await;

    let _ = std::fs::remove_dir_all(&dir);
    let mut violations = Vec::new();
    if st_sign != StatusCode::BAD_REQUEST {
        violations.push(format!("POST /api/contracts/:id/sign accepted .txt: {} {:?}", st_sign, sign_res));
    }
    if st_ro != StatusCode::BAD_REQUEST {
        violations.push(format!("PUT /api/receipt-orders/:id skipped validateDynamic (SUPPLIER without supplierId): {} {:?}", st_ro, ro_upd));
    }
    assert!(violations.is_empty(), "Validation gaps:\n{}", violations.join("\n"));
}

