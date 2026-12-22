//! Batch 3（资金链路）HTTP 契约与 S3 同步端到端测试。
//!
//! 覆盖：
//! 1. Invoice CRUD + 税额自洽 + verify/cancel/red 终态与红冲作废 + excludeTerminal + batch + recognize + export/import
//! 2. PaymentRecord CRUD + payMonth 推导 + FAILED/REFUNDED 排除 + 超付 WARN/BLOCK + export/import
//! 3. PaymentProcedure CRUD + 服务端开累快照（忽略前端直传）+ 自动编号 + 409 乐观锁
//! 4. RepaymentAgreement CRUD + suggest-code + check-code + details replace-all + export
//! 5. Ledger /contracts（含 compliance 筛选与合同链 currentAmount）+ /summary（链去重）+ /columns + /export
//! 6. Finance contract-params（归档锁）+ factoring-costs + overdue-interests（preview/generate/DAYS360 FIFO/waived/cap/SettlementLedger同步）+ overdue-payments
//! 7. 项目隔离（1412/1410/1411）+ RBAC（40300）+ Batch 3 全部 7 个 SyncEntityKind S3 双向同步闭环

use axum::body::{Body, Bytes};
use axum::extract::{Path as AxPath, Query as AxQuery, State as AxState};
use axum::http::{header, Request, Response as HttpResponse, StatusCode};
use axum::routing::{get, put};
use axum::Router;
use cms_domain::entities::SyncEntityKind;
use cms_server::build_local_router;
use cms_server::local::ooxml;
use cms_server::local::s3::S3Config;
use cms_server::local::store::LocalStore;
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

async fn body_bytes(res: axum::response::Response) -> Vec<u8> {
    res.into_body().collect().await.unwrap().to_bytes().to_vec()
}

async fn body_json(res: axum::response::Response) -> Value {
    let bytes = body_bytes(res).await;
    serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        panic!(
            "invalid JSON response ({}): {}",
            e,
            String::from_utf8_lossy(&bytes)
        )
    })
}

async fn login_admin(app: &Router) -> String {
    let req = Request::builder()
        .method("POST")
        .uri("/api/auth/login")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"username":"admin","password":"admin123"}"#))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = body_json(res).await;
    assert_eq!(body["code"], 0);
    body["data"]["token"].as_str().unwrap().to_string()
}

fn multipart_body(boundary: &str, parts: &[(&str, &str, &str, &[u8])]) -> Vec<u8> {
    let mut buf = Vec::new();
    for (field_name, file_name, content_type, data) in parts {
        buf.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        buf.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\n",
                field_name, file_name
            )
            .as_bytes(),
        );
        buf.extend_from_slice(format!("Content-Type: {}\r\n\r\n", content_type).as_bytes());
        buf.extend_from_slice(data);
        buf.extend_from_slice(b"\r\n");
    }
    buf.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());
    buf
}

async fn seed_test_fixtures(store: &LocalStore) -> (String, String, String, String) {
    let pid = "proj-b3".to_string();
    let sup_id = "sup-b3".to_string();
    let main_cid = "con-b3-main".to_string();
    let supp_cid = "con-b3-supp".to_string();
    let now = 1_770_000_000_000i64;

    sqlx::query(
        "INSERT INTO projects (id, code, name, status, settlement_start_date, version, synced, deleted, created_at, updated_at)
         VALUES (?, 'P-B3', '资金链测试项目', 'IN_PROGRESS', '2026-01-01', 0, 0, 0, ?, ?)",
    )
    .bind(&pid)
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO suppliers (id, name, legal_person, contact_name, contact_phone, bank_name, bank_account, version, synced, deleted, created_at, updated_at)
         VALUES (?, '华建钢贸', '张三', '李四', '13800001111', '工行营业部', '622200001111', 0, 0, 0, ?, ?)",
    )
    .bind(&sup_id)
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    // 主合同（100 万，M65_1 付款模式）
    sqlx::query(
        "INSERT INTO contracts (id, project_id, contract_code, code, name, type_code, supplier_id, contract_amount, amount, tax_rate_pct, sign_date, payment_mode, monthly_rate, grace_days, interest_cap_ratio, exec_status, version, synced, deleted, created_at, updated_at)
         VALUES (?, ?, 'HT-B3-001', 'HT-B3-001', '钢材主合同', 'PURCHASE', ?, 1000000, 1000000, 13, '2026-01-10T00:00:00.000Z', '100', 0.006, 7, 0.05, 'IN_PROGRESS', 0, 0, 0, ?, ?)",
    )
    .bind(&main_cid)
    .bind(&pid)
    .bind(&sup_id)
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    // 补充协议（change_amount = +200000, amount = 999999 应被链口径忽略）
    sqlx::query(
        "INSERT INTO contracts (id, project_id, contract_code, code, name, type_code, supplier_id, contract_amount, amount, change_amount, is_supplement, parent_contract_id, sign_date, version, synced, deleted, created_at, updated_at)
         VALUES (?, ?, 'HT-B3-001-BC1', 'HT-B3-001-BC1', '钢材补充协议', 'PURCHASE', ?, 999999, 999999, 200000, 'Y', ?, '2026-02-01T00:00:00.000Z', 0, 0, 0, ?, ?)",
    )
    .bind(&supp_cid)
    .bind(&pid)
    .bind(&sup_id)
    .bind(&main_cid)
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO contract_exts (id, contract_id, finance_code, current_pay_ratio, supplier_category, bid_start_date, bid_win_date, created_at, updated_at)
         VALUES ('ext-b3-1', ?, 'FIN-001', 0.8, 'A类', '2026-01-01T00:00:00.000Z', '2026-01-05T00:00:00.000Z', ?, ?)",
    )
    .bind(&main_cid)
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    // 日报进场日期（2026-01-15 >= sign_date 2026-01-10 -> 合规: 无问题）
    sqlx::query(
        "INSERT INTO daily_reports (id, project_id, contract_id, entry_date, version, synced, deleted, created_at, updated_at)
         VALUES ('dr-b3-1', ?, ?, '2026-01-15T00:00:00.000Z', 0, 0, 0, ?, ?)",
    )
    .bind(&pid)
    .bind(&main_cid)
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    // 有效结算单（2026-01，金额 500000）+ 一条草稿结算单（100000 应被排除）
    sqlx::query(
        "INSERT INTO settlements (id, project_id, contract_id, code, amount, actual_amount, settle_date, status_code, version, synced, deleted, created_at, updated_at)
         VALUES ('stl-b3-1', ?, ?, 'JS-2026-01', 520000, 500000, '2026-01-20T00:00:00.000Z', 'CONFIRMED', 0, 0, 0, ?, ?)",
    )
    .bind(&pid)
    .bind(&main_cid)
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO settlements (id, project_id, contract_id, code, amount, actual_amount, settle_date, status_code, version, synced, deleted, created_at, updated_at)
         VALUES ('stl-b3-draft', ?, ?, 'JS-2026-02', 100000, 100000, '2026-02-20T00:00:00.000Z', 'DRAFT', 0, 0, 0, ?, ?)",
    )
    .bind(&pid)
    .bind(&main_cid)
    .bind(now)
    .bind(now)
    .execute(&store.pool)
    .await
    .unwrap();

    (pid, sup_id, main_cid, supp_cid)
}

#[tokio::test]
async fn batch3_invoice_contract_parity() {
    let dir = std::env::temp_dir().join(format!("cms-b3-inv-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open_in_memory(&dir).await.unwrap();
    let (pid, _sup_id, main_cid, _supp_cid) = seed_test_fixtures(&store).await;
    let app = build_local_router(store.clone());
    let token = login_admin(&app).await;

    // 1. 税额不自洽被拒绝 400
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "invoiceNo": "INV-BAD-01",
                        "amountBeforeTax": 1000.0,
                        "taxRatePct": 13.0,
                        "amountWithTax": 1200.0,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 2. 创建合法发票（自动关联 2026-01 结算单 + 刷结算台账 monthInvoiceAmount）
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "invoiceCode": "5110231140",
                        "invoiceNo": "26358871",
                        "typeCode": "VAT_SPECIAL",
                        "settlePeriod": "2026-01",
                        "invoiceDate": "2026-01-22",
                        "amountBeforeTax": 10000.0,
                        "taxRatePct": 13.0,
                        "amountWithTax": 11300.0,
                        "statusCode": "WAIT_VERIFY"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let created = body_json(res).await;
    assert_eq!(created["code"], 0);
    let inv_id = created["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["data"]["settlementId"], "stl-b3-1");
    assert_eq!(created["data"]["amountWithTax"], 11300.0);

    // 验证 SettlementLedger.month_invoice_amount 已刷为 11300.0
    let ledger_inv_amt: f64 = sqlx::query_scalar(
        "SELECT month_invoice_amount FROM settlement_ledgers WHERE contract_id = ? AND settle_month = '2026-01'",
    )
    .bind(&main_cid)
    .fetch_one(&store.pool)
    .await
    .unwrap();
    assert_eq!(ledger_inv_amt, 11300.0);

    // 3. check-no 查重
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/invoices/check-no?no=26358871"))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let chk = body_json(res).await;
    assert_eq!(chk["data"]["exists"], true);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/invoices/check-no?no=26358871&excludeId={}", inv_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let chk2 = body_json(res).await;
    assert_eq!(chk2["data"]["exists"], false);

    // 4. verify 查验 -> statusCode = VERIFIED
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/invoices/{}/verify", inv_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let verified = body_json(res).await;
    assert_eq!(verified["data"]["statusCode"], "VERIFIED");

    // 5. 红冲创建新票 -> 原票自动置为 CANCELLED，台账归零
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "invoiceNo": "26358871-RED",
                        "statusCode": "RED",
                        "redOfInvoiceId": inv_id,
                        "settlePeriod": "2026-01",
                        "amountBeforeTax": 10000.0,
                        "taxRatePct": 13.0,
                        "amountWithTax": 11300.0,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let red_inv = body_json(res).await;
    assert_eq!(red_inv["data"]["statusCode"], "RED");
    let red_id = red_inv["data"]["id"].as_str().unwrap().to_string();

    // 原票已是 CANCELLED，通用 PUT 尝试改状态应被 400 拒绝（先读取最新 version）
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/invoices/{}", inv_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let inv_latest = body_json(res).await;
    assert_eq!(inv_latest["data"]["statusCode"], "CANCELLED");
    let inv_ver = inv_latest["data"]["version"].as_i64().unwrap();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/invoices/{}", inv_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "version": inv_ver, "statusCode": "VERIFIED" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 独立发票通过 POST /:id/cancel 和 POST /:id/red 置终态
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "contractId": main_cid, "invoiceNo": "INV-CANCEL-1", "amountBeforeTax": 100.0, "taxRatePct": 13.0, "amountWithTax": 113.0 }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let c_id = body_json(res).await["data"]["id"].as_str().unwrap().to_string();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/invoices/{}/cancel", c_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(body_json(res).await["data"]["statusCode"], "CANCELLED");

    // /template + /import/validate + /import (CSV)
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/invoices/template")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let tpl_bytes = body_bytes(res).await;
    assert!(ooxml::read_xlsx_or_csv(&tpl_bytes, "template.xlsx").unwrap().len() >= 1);

    let csv_data = "合同编号,发票号码,税前金额,税率(%),含税金额,开票日期\nHT-B3-001,INV-IMP-1,1000,13,1130,2026-01-19\n";
    let mp_val = multipart_body("B3IMP", &[("file", "inv.csv", "text/csv", csv_data.as_bytes())]);
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices/import/validate")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "multipart/form-data; boundary=B3IMP")
                .body(Body::from(mp_val))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let val_res = body_json(res).await;
    assert_eq!(val_res["data"]["valid"], true);
    assert_eq!(val_res["data"]["created"], 1);

    let mp_imp = multipart_body("B3IMP2", &[("file", "inv.csv", "text/csv", csv_data.as_bytes())]);
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices/import")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "multipart/form-data; boundary=B3IMP2")
                .body(Body::from(mp_imp))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(body_json(res).await["data"]["created"], 1);

    // 6. excludeTerminal=true 过滤终态票
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/invoices?excludeTerminal=true")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let active_list = body_json(res).await;
    assert_eq!(active_list["data"]["total"], 1);
    assert_eq!(active_list["data"]["list"][0]["invoiceNo"], "INV-IMP-1");

    // 7. recognize + batch + export/template
    let boundary = "B3TESTBOUNDARY";
    let mp = multipart_body(
        boundary,
        &[
            (
                "files",
                "qr_inv.txt",
                "text/plain",
                b"01,10,5110231140,88887777,2000.00,20260901,abc",
            ),
            (
                "files",
                "INV_99990000_500.00.pdf",
                "application/pdf",
                b"%PDF-1.4 dummy",
            ),
        ],
    );
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices/recognize")
                .header("authorization", format!("Bearer {}", token))
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={}", boundary),
                )
                .body(Body::from(mp))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let rec_json = body_json(res).await;
    let rec_arr = rec_json["data"].as_array().unwrap();
    assert_eq!(rec_arr.len(), 2);
    assert_eq!(rec_arr[0]["recognized"], true);
    assert_eq!(rec_arr[0]["invoiceNo"], "88887777");
    assert_eq!(rec_arr[1]["recognized"], true);
    assert_eq!(rec_arr[1]["invoiceNo"], "99990000");

    // 即使合同已归档，发票仍允许新增（SPEC §5.3）
    sqlx::query("UPDATE contracts SET archived_at = '2026-03-01T00:00:00.000Z' WHERE id = ?")
        .bind(&main_cid)
        .execute(&store.pool)
        .await
        .unwrap();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices/batch")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "items": [
                            { "contractId": main_cid, "invoiceNo": "88887777", "amountBeforeTax": 2000.0, "taxRatePct": 13.0, "invoiceDate": "2026-01-18" },
                            { "contractId": main_cid, "invoiceNo": "", "amountBeforeTax": 100.0 }
                        ]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let batch_res = body_json(res).await;
    assert_eq!(batch_res["data"]["created"], 1);
    assert_eq!(batch_res["data"]["skipped"], 1);

    // export .xlsx
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/invoices/export")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let xlsx_bytes = body_bytes(res).await;
    let parsed = ooxml::read_xlsx_or_csv(&xlsx_bytes, "invoices.xlsx").unwrap();
    assert!(parsed.len() >= 2);
    assert_eq!(parsed[0][0], "序号");

    // cleanup red invoice then original invoice
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/invoices/{}", red_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn batch3_payment_procedure_repayment_and_ledger_parity() {
    let dir = std::env::temp_dir().join(format!("cms-b3-pay-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open_in_memory(&dir).await.unwrap();
    let (pid, sup_id, main_cid, _supp_cid) = seed_test_fixtures(&store).await;
    let app = build_local_router(store.clone());
    let token = login_admin(&app).await;

    // 1. PaymentRecord: 从 payDate 推导 payMonth，且 FAILED 不计入已付总额
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/payments/records")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "payDate": "2026-01-25",
                        "amount": 200000.0,
                        "statusCode": "PAID"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let pay1 = body_json(res).await;
    assert_eq!(pay1["data"]["payMonth"], "2026-01");
    assert!(pay1["data"].get("overAmountWarning").is_none());

    // FAILED 状态付款（即使超额也不计入、不拦）
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/payments/records")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "payMonth": "2026-01",
                        "amount": 900000.0,
                        "statusCode": "FAILED"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // 超额付款：默认 WARN 策略返回 overAmountWarning；切换 BLOCK 策略返回 400
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/payments/records")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "payMonth": "2026-02",
                        "amount": 350000.0,
                        "statusCode": "PAID"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let pay_warn = body_json(res).await;
    assert!(pay_warn["data"]["overAmountWarning"]
        .as_str()
        .unwrap()
        .contains("超过上限"));

    // 切换成 BLOCK
    sqlx::query(
        "UPDATE sys_params SET value = 'BLOCK' WHERE key = 'payment.over_amount_policy'",
    )
    .execute(&store.pool)
    .await
    .unwrap();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/payments/records")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "payMonth": "2026-03",
                        "amount": 100.0,
                        "statusCode": "PAID"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 2. PaymentProcedure: 忽略客户端直传的开累金额，使用服务端链快照 (settled=500000, paid=550000, unpaid=-50000)
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/payment-procedures")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "payDate": "2026-02-15",
                        "settleCumAmount": 1.0,
                        "paidCumAmount": 1.0,
                        "unpaidAmount": 1.0,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let proc_json = body_json(res).await;
    assert_eq!(proc_json["data"]["supplierId"], sup_id);
    assert_eq!(proc_json["data"]["settleCumAmount"], 500000.0);
    assert_eq!(proc_json["data"]["paidCumAmount"], 550000.0);
    assert_eq!(proc_json["data"]["unpaidAmount"], -50000.0);
    assert!(proc_json["data"]["code"]
        .as_str()
        .unwrap()
        .starts_with("FK-HT-B3-001-"));
    let proc_id = proc_json["data"]["id"].as_str().unwrap().to_string();

    // 乐观锁 409
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/payment-procedures/{}", proc_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "version": 99, "remark": "bad" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    // 3. RepaymentAgreement: suggest-code + create + check-code + PUT replace-all details + export
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/repayments/suggest-code")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let sug = body_json(res).await;
    let rep_code = sug["data"]["code"].as_str().unwrap().to_string();
    assert!(rep_code.starts_with("HK-"));

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/repayments")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "code": rep_code,
                        "supplierId": sup_id,
                        "contractId": main_cid,
                        "material": "螺纹钢",
                        "signDate": "2026-02-01",
                        "agreedDebtAmount": 300000.0,
                        "details": [
                            { "period": 1, "amount": 150000.0, "dueDate": "2026-03-01" },
                            { "period": 2, "amount": 150000.0, "dueDate": "2026-04-01" }
                        ]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let rep_created = body_json(res).await;
    let rep_id = rep_created["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(rep_created["data"]["details"].as_array().unwrap().len(), 2);

    // PUT replace-all details
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/repayments/{}", rep_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "version": 0,
                        "details": [{ "period": 1, "amount": 300000.0, "dueDate": "2026-05-01" }]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let rep_updated = body_json(res).await;
    assert_eq!(rep_updated["data"]["details"].as_array().unwrap().len(), 1);
    assert_eq!(rep_updated["data"]["details"][0]["amount"], 300000.0);

    // export repayments
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/repayments/export")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let rep_xlsx = body_bytes(res).await;
    assert!(ooxml::read_xlsx_or_csv(&rep_xlsx, "repayments.xlsx").unwrap().len() >= 2);

    // 4. Ledger: /contracts + /summary（链去重）+ /columns + /export
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ledger/contracts?compliance=无问题")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let ledger_res = body_json(res).await;
    assert_eq!(ledger_res["data"]["total"], 1);
    assert!(ledger_res["data"]["columns"].as_array().unwrap().len() >= 30);
    let row = &ledger_res["data"]["list"][0];
    // 链当前金额 = 主合同 1000000 + 补充协议 changeAmount 200000 = 1200000
    assert_eq!(row["currentAmount"], 1200000.0);
    assert_eq!(row["auditedSettleAmount"], 500000.0);
    assert_eq!(row["cumPaidAmount"], 550000.0);
    // payableAmount = 500000 * 0.8 = 400000
    assert_eq!(row["payableAmount"], 400000.0);

    // summary 链去重（主合同+补充协议同链，只计一次 1200000）
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ledger/summary")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let summary = body_json(res).await;
    assert_eq!(summary["data"]["contractCount"], 2);
    assert_eq!(summary["data"]["contractAmount"], 1200000.0);

    // columns GET / PUT
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/ledger/columns")
                .header("authorization", format!("Bearer {}", token))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "yearSettle": true }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let cols = body_json(res).await;
    let ys_col = cols["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["key"] == "yearSettle")
        .unwrap();
    assert_eq!(ys_col["visible"], true);

    // export ledger
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ledger/export")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let l_xlsx = body_bytes(res).await;
    assert!(ooxml::read_xlsx_or_csv(&l_xlsx, "contract-ledger.xlsx").unwrap().len() >= 3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn batch3_finance_and_rbac_isolation_parity() {
    let dir = std::env::temp_dir().join(format!("cms-b3-fin-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open_in_memory(&dir).await.unwrap();
    let (pid, _sup_id, main_cid, _supp_cid) = seed_test_fixtures(&store).await;
    let app = build_local_router(store.clone());
    let token = login_admin(&app).await;

    // 1. 缺少 x-project-id -> 400 code: 1412
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let err1412 = body_json(res).await;
    assert_eq!(err1412["code"], 1412);

    // 2. 不存在的项目 -> 404 code: 1410
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", "non-existent-proj")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_json(res).await["code"], 1410);

    // 3. 普通用户无权限 -> 403 code: 40300；有权限但非项目成员 -> 403 code: 1411
    sqlx::query(
        "INSERT INTO users (id, username, password_hash, real_name, is_super_admin, status, token_version, created_at, updated_at)
         VALUES ('u-staff', 'staff', 'h', '普通用户', 0, 1, 0, 1, 1)",
    )
    .execute(&store.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO roles (id, code, name, status, version, synced, deleted, created_at, updated_at)
         VALUES ('r-1', 'VIEWER', '只读', 1, 0, 0, 0, 1, 1);
         INSERT OR IGNORE INTO permissions (id, code, name, module, created_at)
         VALUES ('p-1', 'finance:view', '查看资金', '资金费用台账', 1);
         INSERT OR IGNORE INTO user_roles (id, user_id, role_id)
         VALUES ('ur-1', 'u-staff', 'r-1');
         INSERT OR IGNORE INTO role_permissions (id, role_id, permission_id)
         SELECT 'rp-1', 'r-1', id FROM permissions WHERE code = 'finance:view' LIMIT 1;",
    )
    .execute(&store.pool)
    .await
    .unwrap();
    let staff_token = cms_server::auth::sign_jwt_hs256(
        &cms_server::auth::JwtClaims {
            sub: "u-staff".into(),
            username: Some("staff".into()),
            tv: Some(0),
            exp: None,
        },
        &store.jwt_secret,
    );

    // 无 invoice:view 权限 -> 40300
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", staff_token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert_eq!(body_json(res).await["code"], 40300);

    // 有 finance:view 但不是项目成员 -> 1411
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/finance/factoring-costs")
                .header("authorization", format!("Bearer {}", staff_token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert_eq!(body_json(res).await["code"], 1411);

    // 4. Finance contract-params + 归档锁
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/finance/contract-params/{}", main_cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "paymentMode": "3382", "monthlyRate": 0.01, "graceDays": 5, "interestCapRatio": 0.05 }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let cp = body_json(res).await;
    assert_eq!(cp["data"]["paymentMode"], "3382");
    assert_eq!(cp["data"]["monthlyRate"], 0.01);

    // 5. FactoringCost: totalCost = financingInterest + handlingFee + SettlementLedger.factoringDiscount
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/finance/factoring-costs")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "financingDate": "2026-01-20",
                        "financingAmount": 100000.0,
                        "actualReceipt": 98000.0,
                        "financingInterest": 1500.25,
                        "handlingFee": 499.75,
                        "settlementMonth": "2026-01",
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let fc = body_json(res).await;
    assert_eq!(fc["data"]["totalCost"], 2000.0);

    let fac_disc: f64 = sqlx::query_scalar(
        "SELECT factoring_discount FROM settlement_ledgers WHERE contract_id = ? AND settle_month = '2026-01'",
    )
    .bind(&main_cid)
    .fetch_one(&store.pool)
    .await
    .unwrap();
    assert_eq!(fac_disc, 2000.0);

    // 6. Overdue: generate (3382 -> 2期 80%/20%) + overdue-payment FIFO + DAYS360 + waived + preview + export
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/finance/overdue-interests/generate")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "settlementMonth": "2026-01",
                        "materialAmount": 100000.0,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let gen = body_json(res).await;
    let gen_arr = gen["data"].as_array().unwrap();
    assert_eq!(gen_arr.len(), 2);
    assert_eq!(gen_arr[0]["materialAmount"], 80000.0);
    assert_eq!(gen_arr[1]["materialAmount"], 20000.0);
    let p1_id = gen_arr[0]["id"].as_str().unwrap().to_string();
    let p2_id = gen_arr[1]["id"].as_str().unwrap().to_string();

    // 录入付款流水（在 2026-05-11 付款 80000，恰好结清第 1 期）
    // 第1期 payableDate = 2026-04-25 + 5(grace) + 1 = 2026-05-01；DAYS360(2026-05-01, 2026-05-11) = 10 天
    // 利息 = ROUND(80000 * 10 * 0.01 / 30, 2) = 266.67
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/finance/overdue-payments")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "paymentDate": "2026-05-11",
                        "paymentAmount": 80000.0,
                        "remark": "第一期付清"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/finance/overdue-payments?contractId={}", main_cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let op_list = body_json(res).await;
    let allocs = op_list["data"]["list"][0]["allocations"].as_array().unwrap();
    assert_eq!(allocs.len(), 1);
    assert_eq!(allocs[0]["payableId"], p1_id);
    assert_eq!(allocs[0]["overdueDays"], 10);
    assert_eq!(allocs[0]["interest"], 266.67);

    // 读取第 2 期最新 version 后标记为 waived，验证 stats 仅计第 1 期 266.67
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/finance/overdue-interests?contractId={}", main_cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let od_pre = body_json(res).await;
    let p2_ver = od_pre["data"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == p2_id)
        .unwrap()["version"]
        .as_i64()
        .unwrap();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/finance/overdue-interests/{}", p2_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "version": p2_ver, "waived": true }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/finance/overdue-interests?contractId={}", main_cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let od_list = body_json(res).await;
    assert_eq!(od_list["data"]["stats"]["currentCumulative"], 266.67);

    // preview + export + payment-modes
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/finance/overdue-interests/preview")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "drafts": [{ "settlementMonth": "2026-02", "periodSeq": 1, "materialAmount": 50000.0, "payableDate": "2026-03-25" }]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let prev_json = body_json(res).await;
    assert_eq!(prev_json["data"]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(prev_json["data"]["rows"][0]["overdueStartDate"], "2026-03-31T00:00:00.000Z");

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/finance/payment-modes")
                .header("authorization", format!("Bearer {}", token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(body_json(res).await["data"].as_array().unwrap().len(), 4);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/finance/overdue-interests/export?contractId={}", main_cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let od_xlsx = body_bytes(res).await;
    assert!(ooxml::read_xlsx_or_csv(&od_xlsx, "overdue.xlsx").unwrap().len() >= 3);

    // 归档合同后，PUT contract-params 必须被 400 拒绝
    sqlx::query("UPDATE contracts SET archived_at = '2026-06-01T00:00:00.000Z' WHERE id = ?")
        .bind(&main_cid)
        .execute(&store.pool)
        .await
        .unwrap();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/finance/contract-params/{}", main_cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "monthlyRate": 0.02 }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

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
async fn batch3_s3_sync_roundtrip_all_entities() {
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

    let dir_a = std::env::temp_dir().join(format!("cms-b3-s3-a-{}", Uuid::new_v4().simple()));
    let dir_b = std::env::temp_dir().join(format!("cms-b3-s3-b-{}", Uuid::new_v4().simple()));
    let a = LocalStore::open(Path::new(":memory:"), &dir_a, Some("dev-a".into()))
        .await
        .unwrap();
    let b = LocalStore::open(Path::new(":memory:"), &dir_b, Some("dev-b".into()))
        .await
        .unwrap();
    let cfg = S3Config {
        endpoint: format!("http://{}", addr),
        region: "us-east-1".into(),
        bucket: "cms-b3".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        prefix: "cms/v1".into(),
        force_path_style: true,
    };
    a.save_s3_config(&cfg).await.unwrap();
    b.save_s3_config(&cfg).await.unwrap();

    let (pid, sup_id, main_cid, _) = seed_test_fixtures(&a).await;

    let inv = a
        .create_invoice(
            &pid,
            &json!({ "contractId": main_cid, "invoiceNo": "S3-INV-1", "amountBeforeTax": 1000.0, "taxRatePct": 13.0, "amountWithTax": 1130.0 }),
        )
        .await
        .unwrap();
    let pay = a
        .create_payment_record(
            &pid,
            &json!({ "contractId": main_cid, "payMonth": "2026-01", "amount": 500.0 }),
        )
        .await
        .unwrap();
    let proc = a
        .create_payment_procedure(&pid, Some("local-admin"), &json!({ "contractId": main_cid }))
        .await
        .unwrap();
    let rep = a
        .create_repayment(
            &pid,
            &json!({
                "code": "HK-S3-001",
                "supplierId": sup_id,
                "contractId": main_cid,
                "details": [{ "period": 1, "amount": 500.0, "dueDate": "2026-06-01" }]
            }),
        )
        .await
        .unwrap();
    let fac = a
        .create_factoring_cost(
            &pid,
            &json!({ "contractId": main_cid, "financingInterest": 100.0, "handlingFee": 50.0, "settlementMonth": "2026-01" }),
        )
        .await
        .unwrap();
    let ov = a
        .create_overdue(
            &pid,
            &json!({ "contractId": main_cid, "settlementMonth": "2026-01", "materialAmount": 5000.0, "tranches": [{ "ratio": 1.0, "payableDate": "2026-02-25" }] }),
        )
        .await
        .unwrap();
    let op = a
        .create_overdue_payment(
            &pid,
            &json!({ "contractId": main_cid, "paymentDate": "2026-03-01", "paymentAmount": 2000.0 }),
        )
        .await
        .unwrap();

    let ra = run_sync(&a).await.unwrap();
    assert!(ra.errors.is_empty(), "push errors: {:?}", ra.errors);
    assert!(ra.pushed >= 10, "pushed={}", ra.pushed);

    let rb = run_sync(&b).await.unwrap();
    assert!(rb.errors.is_empty(), "pull errors: {:?}", rb.errors);
    assert!(rb.pulled >= 10, "pulled={}", rb.pulled);

    // 验证 B 端 7 类 Batch 3 实体完整落地（含还款明细）
    assert!(b.get_invoice_detail(&pid, &inv.id).await.unwrap().is_some());
    assert!(b.get_payment_record_detail(&pid, &pay.id).await.unwrap().is_some());
    assert!(b.get_payment_procedure_detail(&pid, &proc.id).await.unwrap().is_some());
    let rep_b = b.get_repayment_detail(&pid, &rep.id).await.unwrap().unwrap();
    assert_eq!(rep_b.details.len(), 1);
    let (_, fac_b, _, _) = b
        .list_factoring_costs_full(&pid, Some(&main_cid), &HashMap::new())
        .await
        .unwrap();
    assert_eq!(fac_b.len(), 1);
    assert_eq!(fac_b[0].id, fac.id);
    let (_, ov_b, _, _) = b
        .list_overdue_payables_full(&pid, Some(&main_cid), &HashMap::new())
        .await
        .unwrap();
    assert_eq!(ov_b.len(), 1);
    assert_eq!(ov_b[0].id, ov[0].id);
    let (_, op_b) = b.list_overdue_payments_full(&pid, &main_cid).await.unwrap();
    assert_eq!(op_b.len(), 1);
    assert_eq!(op_b[0].id, op.id);

    server_task.abort();
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[tokio::test]
async fn batch3_days360_and_finance_edge_cases() {
    let dir = std::env::temp_dir().join(format!("cms-b3-d360-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open_in_memory(&dir).await.unwrap();
    let (pid, _sup_id, main_cid, _supp_cid) = seed_test_fixtures(&store).await;
    let app = build_local_router(store.clone());
    let token = login_admin(&app).await;

    // 1. contract-params 参数校验与 graceDays=0
    for bad_body in [
        json!({ "paymentMode": "BAD_MODE" }),
        json!({ "monthlyRate": 0.0 }),
        json!({ "monthlyRate": -0.01 }),
        json!({ "graceDays": -1 }),
        json!({ "graceDays": 1.5 }),
        json!({ "interestCapRatio": -0.05 }),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/finance/contract-params/{}", main_cid))
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", "application/json")
                    .body(Body::from(bad_body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "body={}", bad_body);
    }

    // 设 graceDays = 0, monthlyRate = 0.03（便于精确验证 DAYS360: amount * days * 0.03 / 30 = amount * days * 0.001）
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/finance/contract-params/{}", main_cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "paymentMode": "M65_1", "monthlyRate": 0.03, "graceDays": 0, "interestCapRatio": 0.05 }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // M65_1 2026-01 -> payableDate = 2026-03-02 (2月第30天顺延)
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/finance/overdue-interests/generate")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "contractId": main_cid, "settlementMonth": "2026-01", "materialAmount": 10000.0 }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let m65_rows = body_json(res).await;
    assert_eq!(m65_rows["data"][0]["materialAmount"], 6500.0);
    assert_eq!(m65_rows["data"][0]["payableDate"], "2026-03-02T00:00:00.000Z");
    let m65_id = m65_rows["data"][0]["id"].as_str().unwrap().to_string();

    // 清理该行后专门验证 DAYS360 边界日期
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/finance/overdue-interests/{}", m65_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // CUSTOM 模式不能自动 generate -> 400
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/finance/contract-params/{}", main_cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "paymentMode": "CUSTOM" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/finance/overdue-interests/generate")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "contractId": main_cid, "settlementMonth": "2026-01", "materialAmount": 10000.0 }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 构造 6 个 DAYS360 边界期次 (graceDays=0 => overdueStartDate = payableDate + 1):
    // 1) 非闰年2月最后一天: payable=2025-02-27 -> start=2025-02-28; 付款 2025-03-31 -> DAYS360=30
    // 2) 闰年2月28日(非末日): payable=2024-02-27 -> start=2024-02-28; 付款 2024-03-31 -> DAYS360=33
    // 3) 闰年2月29日(末日):   payable=2024-02-28 -> start=2024-02-29; 付款 2024-03-31 -> DAYS360=30
    // 4) 跨年31日->31日:      payable=2025-12-30 -> start=2025-12-31; 付款 2026-01-31 -> DAYS360=30
    // 5) 月末31日->31日:      payable=2026-01-30 -> start=2026-01-31; 付款 2026-03-31 -> DAYS360=60
    // 6) 早于起息日付款:      payable=2026-06-10 -> start=2026-06-11; 付款 2026-06-05 -> DAYS360=0
    let cases = [
        ("2025-02", "2025-02-27", "2025-03-31", 30i64),
        ("2024-02", "2024-02-27", "2024-03-31", 33i64),
        ("2024-02", "2024-02-28", "2024-03-31", 30i64),
        ("2025-12", "2025-12-30", "2026-01-31", 30i64),
        ("2026-01", "2026-01-30", "2026-03-31", 60i64),
        ("2026-06", "2026-06-10", "2026-06-05", 0i64),
    ];

    for (idx, (sm, pdate, pay_date, expected_days)) in cases.iter().enumerate() {
        let cid_case = format!("con-d360-{}", idx);
        sqlx::query(
            "INSERT INTO contracts (id, project_id, contract_code, code, name, type_code, payment_mode, monthly_rate, grace_days, interest_cap_ratio, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, 'DAYS360测试', 'PURCHASE', '100', 0.03, 0, 0.05, 0, 0, 0, 1, 1)",
        )
        .bind(&cid_case)
        .bind(&pid)
        .bind(format!("D360-{}", idx))
        .bind(format!("D360-{}", idx))
        .execute(&store.pool)
        .await
        .unwrap();

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/finance/overdue-interests")
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "contractId": cid_case,
                            "settlementMonth": sm,
                            "materialAmount": 10000.0,
                            "tranches": [{ "ratio": 1.0, "payableDate": pdate }]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/finance/overdue-payments")
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "contractId": cid_case,
                            "paymentDate": pay_date,
                            "paymentAmount": 10000.0
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/finance/overdue-payments?contractId={}", cid_case))
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        let alloc = &body["data"]["list"][0]["allocations"][0];
        assert_eq!(
            alloc["overdueDays"].as_i64().unwrap(),
            *expected_days,
            "DAYS360 failed for {} -> {}",
            pdate,
            pay_date
        );
        let expected_intr = ((*expected_days as f64) * 10.0 * 100.0).round() / 100.0;
        assert_eq!(alloc["interest"].as_f64().unwrap(), expected_intr);
    }

    // 2. FIFO 跨期分配：已逾期优先于未到期
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/finance/overdue-interests")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "settlementMonth": "2026-01",
                        "materialAmount": 10000.0,
                        "tranches": [
                            { "ratio": 0.6, "payableDate": "2026-02-09" },
                            { "ratio": 0.4, "payableDate": "2026-05-09" }
                        ]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let created_od = body_json(res).await;
    let od1_id = created_od["data"][0]["id"].as_str().unwrap().to_string();
    let od2_id = created_od["data"][1]["id"].as_str().unwrap().to_string();

    // 2026-03-10 付款 7500：第1期(起息2026-02-10, 已逾期30天)分走6000，第2期(起息2026-05-10, 未到期0天)分走1500
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/finance/overdue-payments")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "contractId": main_cid, "paymentDate": "2026-03-10", "paymentAmount": 7500.0 }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let op_created = body_json(res).await;
    let op_id = op_created["data"]["id"].as_str().unwrap().to_string();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/finance/overdue-payments?contractId={}", main_cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let op_body = body_json(res).await;
    let allocs = op_body["data"]["list"][0]["allocations"].as_array().unwrap();
    assert_eq!(allocs.len(), 2);
    assert_eq!(allocs[0]["payableId"], od1_id);
    assert_eq!(allocs[0]["amount"], 6000.0);
    assert_eq!(allocs[0]["overdueDays"], 30);
    assert_eq!(allocs[1]["payableId"], od2_id);
    assert_eq!(allocs[1]["amount"], 1500.0);
    assert_eq!(allocs[1]["overdueDays"], 0);

    // 3. 归档锁与解除：合同归档后 contract-params PUT -> 400，但保理/逾期/逾期付款仍可写
    sqlx::query("UPDATE contracts SET archived_at = '2026-06-01T00:00:00.000Z' WHERE id = ?")
        .bind(&main_cid)
        .execute(&store.pool)
        .await
        .unwrap();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/finance/contract-params/{}", main_cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "monthlyRate": 0.01 }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/finance/factoring-costs")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "contractId": main_cid, "financingInterest": 100.0, "handlingFee": 25.0, "settlementMonth": "2026-01" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let fac_id = body_json(res).await["data"]["id"].as_str().unwrap().to_string();

    // 4. export 边界：overdue-interests/export 缺 contractId -> 400；factoring-costs/export 缺 contractId -> 200 全项目导出
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/finance/overdue-interests/export")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/finance/factoring-costs/export")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let fac_xlsx = body_bytes(res).await;
    assert!(ooxml::read_xlsx_or_csv(&fac_xlsx, "factoring.xlsx").unwrap().len() >= 2);

    // 5. 409 乐观锁覆盖（factoring-costs, overdue-interests, overdue-payments）
    for (uri, payload) in [
        (format!("/api/finance/factoring-costs/{}", fac_id), json!({ "version": 99, "remark": "stale" })),
        (format!("/api/finance/overdue-interests/{}", od1_id), json!({ "version": 99, "remark": "stale" })),
        (format!("/api/finance/overdue-payments/{}", op_id), json!({ "version": 99, "remark": "stale" })),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(&uri)
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CONFLICT, "uri={}", uri);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn batch3_invoice_payment_and_ledger_edge_cases() {
    let dir = std::env::temp_dir().join(format!("cms-b3-edge-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open_in_memory(&dir).await.unwrap();
    let (pid, sup_id, main_cid, supp_cid) = seed_test_fixtures(&store).await;
    let app = build_local_router(store.clone());
    let token = login_admin(&app).await;

    // 1. Invoice 终态守卫 + 409 乐观锁 + 红冲约束 + 删后重建同号
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "invoiceNo": "INV-EDGE-1",
                        "amountBeforeTax": 1000.0,
                        "taxRatePct": 13.0,
                        "amountWithTax": 1130.0,
                        "statusCode": "WAIT_VERIFY"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let inv1_id = body_json(res).await["data"]["id"].as_str().unwrap().to_string();

    // 通用 PUT 尝试直入 CANCELLED / RED -> 400
    for term in ["CANCELLED", "RED"] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/invoices/{}", inv1_id))
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", "application/json")
                    .body(Body::from(json!({ "version": 0, "statusCode": term }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    // 409 乐观锁（错 version 与缺失 version）
    for body_val in [json!({ "version": 99, "remark": "stale" }), json!({ "remark": "no-ver" })] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/invoices/{}", inv1_id))
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", "application/json")
                    .body(Body::from(body_val.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CONFLICT);
    }

    // 红冲票指向不同合同 -> 400
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": supp_cid,
                        "invoiceNo": "INV-RED-XCON",
                        "statusCode": "RED",
                        "redOfInvoiceId": inv1_id,
                        "amountBeforeTax": 1000.0,
                        "taxRatePct": 13.0,
                        "amountWithTax": 1130.0
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 正常红冲原票 -> inv1 自动 CANCELLED
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "invoiceNo": "INV-EDGE-1-RED",
                        "statusCode": "RED",
                        "redOfInvoiceId": inv1_id,
                        "amountBeforeTax": 1000.0,
                        "taxRatePct": 13.0,
                        "amountWithTax": 1130.0
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let red1_id = body_json(res).await["data"]["id"].as_str().unwrap().to_string();

    // 终态后：verify / cancel / red / 二次红冲全部 -> 400
    for uri in [
        format!("/api/invoices/{}/verify", inv1_id),
        format!("/api/invoices/{}/cancel", inv1_id),
        format!("/api/invoices/{}/red", inv1_id),
        format!("/api/invoices/{}/verify", red1_id),
        format!("/api/invoices/{}/cancel", red1_id),
        format!("/api/invoices/{}/red", red1_id),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(&uri)
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "uri={}", uri);
    }

    // CANCELLED 发票保持同 statusCode 更新 remark -> 200
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/invoices/{}", inv1_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "version": 1, "statusCode": "CANCELLED", "remark": "已归档备注" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // 已有红冲票的原票禁止直接删除 -> 400；先删红冲票再删原票 -> 200；删后可重建同号
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/invoices/{}", inv1_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    for del_id in [&red1_id, &inv1_id] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/invoices/{}", del_id))
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "invoiceNo": "INV-EDGE-1",
                        "amountBeforeTax": 2000.0,
                        "taxRatePct": 13.0,
                        "amountWithTax": 2260.0,
                        "statusCode": "VERIFIED"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // 再建一张 RED 独立发票 + 一张 CANCELLED 独立发票，测试台账排除
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "contractId": main_cid,
                        "invoiceNo": "INV-EXCL-CANCEL",
                        "amountBeforeTax": 5000.0,
                        "taxRatePct": 13.0,
                        "amountWithTax": 5650.0,
                        "statusCode": "CANCELLED"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // 2. PaymentRecord: 边界 500000 刚好等于 chainSettledTotal (不超) + REFUNDED/FAILED 排除 + BLOCK 校验 + PUT 409
    sqlx::query(
        "UPDATE sys_params SET value = 'BLOCK' WHERE key = 'payment.over_amount_policy'",
    )
    .execute(&store.pool)
    .await
    .unwrap();

    // 缺 payMonth 且缺 payDate -> 400
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/payments/records")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "contractId": main_cid, "amount": 100.0 }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 恰好等于上限 500000 -> 200
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/payments/records")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "contractId": main_cid, "payMonth": "2026-01", "amount": 500000.0, "statusCode": "PAID" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let pay_ok_id = body_json(res).await["data"]["id"].as_str().unwrap().to_string();

    // 再付 0.01 元在 BLOCK 下 -> 400
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/payments/records")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "contractId": main_cid, "payMonth": "2026-02", "amount": 0.01, "statusCode": "PAID" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // REFUNDED & FAILED 即使大额在 BLOCK 下也不拦且不计入已付
    for st in ["REFUNDED", "FAILED"] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/payments/records")
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({ "contractId": main_cid, "payMonth": "2026-02", "amount": 999999.0, "statusCode": st }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        if st == "REFUNDED" {
            let ref_id = body_json(res).await["data"]["id"].as_str().unwrap().to_string();
            // 把 REFUNDED 改为 PAID -> 触发 BLOCK 400
            let res2 = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("PUT")
                        .uri(format!("/api/payments/records/{}", ref_id))
                        .header("authorization", format!("Bearer {}", token))
                        .header("x-project-id", &pid)
                        .header("content-type", "application/json")
                        .body(Body::from(json!({ "version": 0, "statusCode": "PAID" }).to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res2.status(), StatusCode::BAD_REQUEST);
        }
    }

    // PaymentRecord 409 乐观锁
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/payments/records/{}", pay_ok_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "version": 99, "remark": "stale" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    // 3. Repayment suggest-code 删除中间号后不回退 + 空明细拒 + 409 乐观锁
    for code in ["HK-202612-0001", "HK-202612-0002"] {
        sqlx::query(
            "INSERT INTO repayment_agreements (id, project_id, code, supplier_id, contract_id, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, 0, 0, 0, 1, 1)",
        )
        .bind(format!("rep-{}", code))
        .bind(&pid)
        .bind(code)
        .bind(&sup_id)
        .bind(&main_cid)
        .execute(&store.pool)
        .await
        .unwrap();
    }
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/repayments/rep-HK-202612-0001")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    // 重置 HK-当前年月 建议号检查：新建 0001/0002 后删 0001，suggest-code 应返回 0003
    let r1 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/repayments/suggest-code")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let code1 = body_json(r1).await["data"]["code"].as_str().unwrap().to_string();
    let c_res1 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/repayments")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "code": code1, "supplierId": sup_id, "contractId": main_cid, "details": [{ "period": 1, "amount": 100.0 }] }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let id1 = body_json(c_res1).await["data"]["id"].as_str().unwrap().to_string();
    let r2 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/repayments/suggest-code")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let code2 = body_json(r2).await["data"]["code"].as_str().unwrap().to_string();
    let c_res2 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/repayments")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "code": code2, "supplierId": sup_id, "contractId": main_cid, "details": [{ "period": 1, "amount": 100.0 }] }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let id2 = body_json(c_res2).await["data"]["id"].as_str().unwrap().to_string();

    // 删除第一条再建议，必须给出 0003 而非 0001/0002
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/repayments/{}", id1))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let r3 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/repayments/suggest-code")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let code3 = body_json(r3).await["data"]["code"].as_str().unwrap().to_string();
    assert_ne!(code3, code1);
    assert_ne!(code3, code2);
    assert!(code3 > code2, "expected suggest-code > {}, got {}", code2, code3);

    // 409 乐观锁 on repayment
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/repayments/{}", id2))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "version": 99, "remark": "stale" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    // 4. Ledger 专项：未填金额合同 + 总结算 debt100 + 执行类合同合规性 + 排除 DRAFT/CANCELLED/FAILED/REFUNDED
    sqlx::query(
        "INSERT INTO contracts (id, project_id, contract_code, code, name, type_code, exec_status, sign_date, version, synced, deleted, created_at, updated_at)
         VALUES ('con-noamt', ?, 'HT-NOAMT', 'HT-NOAMT', '未填金额执行合同', 'PURCHASE_EXEC', 'IN_PROGRESS', '2026-02-01T00:00:00.000Z', 0, 0, 0, 1, 1)",
    )
    .bind(&pid)
    .execute(&store.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO daily_reports (id, project_id, contract_id, entry_date, version, synced, deleted, created_at, updated_at)
         VALUES ('dr-early', ?, 'con-noamt', '2026-01-10T00:00:00.000Z', 0, 0, 0, 1, 1)",
    )
    .bind(&pid)
    .execute(&store.pool)
    .await
    .unwrap();

    // 总结算单（SETTLED, totalAmount=480000）覆盖 main_cid 的 debt100 基数
    sqlx::query(
        "INSERT INTO final_settlements (id, project_id, contract_id, code, status_code, total_amount, version, synced, deleted, created_at, updated_at)
         VALUES ('fs-b3-1', ?, ?, 'ZJS-1', 'SETTLED', 480000.0, 0, 0, 0, 1, 1)",
    )
    .bind(&pid)
    .bind(&main_cid)
    .execute(&store.pool)
    .await
    .unwrap();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ledger/contracts?compliance=未签合同先进场")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let comp_res = body_json(res).await;
    assert_eq!(comp_res["data"]["total"], 1);
    let noamt_row = &comp_res["data"]["list"][0];
    assert_eq!(noamt_row["id"], "con-noamt");
    assert!(noamt_row["currentAmount"].is_null());
    assert!(noamt_row["settleRatio"].is_null());
    assert_eq!(noamt_row["amountFilled"], false);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ledger/contracts?contractCode=HT-B3-001")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let ledger_main = body_json(res).await;
    let main_row = ledger_main["data"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == main_cid)
        .unwrap();
    // 排除 CANCELLED(5650) 后仅剩 2260；排除 FAILED/REFUNDED 后已付 500000；debt100 = 480000 - 500000 = -20000
    assert_eq!(main_row["cumInvoiceAmount"], 2260.0);
    assert_eq!(main_row["cumSettleBeforeTax"], 2000.0);
    assert_eq!(main_row["cumInputTax"], 260.0);
    assert_eq!(main_row["cumPaidAmount"], 500000.0);
    assert_eq!(main_row["debt100"], -20000.0);
    assert_eq!(main_row["settleReduceAmount"], 20000.0);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ledger/summary")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let sum_json = body_json(res).await;
    assert_eq!(sum_json["data"]["contractCount"], 3);
    assert_eq!(sum_json["data"]["amountMissingCount"], 1);
    assert_eq!(sum_json["data"]["contractAmount"], 1200000.0);
    assert_eq!(sum_json["data"]["complianceIssues"], 2);

    // 5. PaymentProcedure: PUT 不换合同保持原快照；换合同重算新合同快照
    let proc_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/payment-procedures")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "contractId": main_cid, "payDate": "2026-02-01" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(proc_res.status(), StatusCode::OK);
    let proc_created = body_json(proc_res).await;
    let proc_id = proc_created["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(proc_created["data"]["settleCumAmount"], 500000.0);
    assert_eq!(proc_created["data"]["paidCumAmount"], 500000.0);

    sqlx::query("UPDATE sys_params SET value = 'OFF' WHERE key = 'payment.over_amount_policy'")
        .execute(&store.pool)
        .await
        .unwrap();
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/payments/records")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "contractId": main_cid, "payMonth": "2026-03", "amount": 10000.0, "statusCode": "PAID" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let proc_upd = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/payment-procedures/{}", proc_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "version": 0, "remark": "快照不变" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(proc_upd.status(), StatusCode::OK);
    assert_eq!(body_json(proc_upd).await["data"]["paidCumAmount"], 500000.0);

    // 换合同 -> 重算为 con-noamt 的 0.0
    let proc_swap = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/payment-procedures/{}", proc_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "version": 1, "contractId": "con-noamt" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(proc_swap.status(), StatusCode::OK);
    let swapped = body_json(proc_swap).await;
    assert_eq!(swapped["data"]["settleCumAmount"], 0.0);
    assert_eq!(swapped["data"]["paidCumAmount"], 0.0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn batch3_isolation_xlsx_roundtrip_and_sync_lifecycle() {
    let dir = std::env::temp_dir().join(format!("cms-b3-iso-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open_in_memory(&dir).await.unwrap();
    let (pid, _sup_id, main_cid, _supp_cid) = seed_test_fixtures(&store).await;
    let app = build_local_router(store.clone());
    let token = login_admin(&app).await;

    // 1. 隔离边界：body 带 projectId 但无 x-project-id header/query -> 400 code 1412
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "projectId": pid,
                        "contractId": main_cid,
                        "invoiceNo": "NO-HEADER-1",
                        "amountBeforeTax": 100.0
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(body_json(res).await["code"], 1412);

    // ?projectId= query fallback 用于 GET 导出
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/invoices/export?projectId={}", pid))
                .header("authorization", format!("Bearer {}", token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // 跨项目隔离：B 项目不能访问 A 项目的发票/付款/资金参数
    sqlx::query(
        "INSERT INTO projects (id, code, name, status, version, synced, deleted, created_at, updated_at)
         VALUES ('proj-other', 'P-OTH', '其他项目', 'IN_PROGRESS', 0, 0, 0, 1, 1)",
    )
    .execute(&store.pool)
    .await
    .unwrap();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "contractId": main_cid, "invoiceNo": "INV-A-ONLY", "amountBeforeTax": 100.0 }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let inv_a_id = body_json(res).await["data"]["id"].as_str().unwrap().to_string();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/invoices/{}", inv_a_id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", "proj-other")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/finance/contract-params/{}", main_cid))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", "proj-other")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // 2. 真实 XLSX 往返导入导出（Invoice + PaymentRecord）
    let inv_xlsx = ooxml::write_xlsx(
        "数据",
        &["合同编号", "发票号码", "税前金额", "税率(%)", "含税金额", "开票日期", "备注"],
        &[
            vec!["HT-B3-001".into(), "EX".into(), "1".into(), "13".into(), "1.13".into(), "2026-01-01".into(), "示例行：跳过".into()],
            vec!["HT-B3-001".into(), "XLSX-INV-01".into(), "5000".into(), "13".into(), "5650".into(), "2026-01-20".into(), "正式XLSX行".into()],
        ],
    )
    .unwrap();
    let mp_inv_val = multipart_body(
        "XLSXINV1",
        &[(
            "file",
            "invoices.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &inv_xlsx,
        )],
    );
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices/import/validate")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "multipart/form-data; boundary=XLSXINV1")
                .body(Body::from(mp_inv_val))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let v_json = body_json(res).await;
    assert_eq!(v_json["data"]["valid"], true);
    assert_eq!(v_json["data"]["created"], 1);

    let mp_inv_imp = multipart_body(
        "XLSXINV2",
        &[(
            "file",
            "invoices.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &inv_xlsx,
        )],
    );
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices/import")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "multipart/form-data; boundary=XLSXINV2")
                .body(Body::from(mp_inv_imp))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(body_json(res).await["data"]["created"], 1);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/invoices/export")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let exported_inv = ooxml::read_xlsx_or_csv(&body_bytes(res).await, "invoices.xlsx").unwrap();
    assert!(exported_inv.iter().any(|r| r.iter().any(|c| c == "XLSX-INV-01")));

    // PaymentRecord XLSX 模板 -> 导入 -> 导出往返
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/payments/records/template")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(ooxml::read_xlsx_or_csv(&body_bytes(res).await, "tpl.xlsx").unwrap().len() >= 1);

    let pay_xlsx = ooxml::write_xlsx(
        "数据",
        &["合同编号", "付款月份", "付款金额", "付款日期", "备注"],
        &[
            vec!["HT-B3-001".into(), "2026-09".into(), "1".into(), "2026-09-01".into(), "示例行：忽略".into()],
            vec!["HT-B3-001".into(), "2026-02".into(), "12000".into(), "2026-02-18".into(), "XLSX付款行".into()],
        ],
    )
    .unwrap();
    let mp_pay = multipart_body(
        "XLSXPAY1",
        &[(
            "file",
            "payments.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &pay_xlsx,
        )],
    );
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/payments/records/import")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "multipart/form-data; boundary=XLSXPAY1")
                .body(Body::from(mp_pay))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(body_json(res).await["data"]["created"], 1);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/payments/records/export")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let exported_pay = ooxml::read_xlsx_or_csv(&body_bytes(res).await, "payment-records.xlsx").unwrap();
    assert!(exported_pay.iter().any(|r| r.iter().any(|c| c == "12000.00")));

    // 危险扩展名上传拦截
    let mp_bad = multipart_body("BADEXT", &[("file", "payload.exe", "application/octet-stream", b"MZ")]);
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices/import")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "multipart/form-data; boundary=BADEXT")
                .body(Body::from(mp_bad))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 3. S3 双向同步：更新与软删传播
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
    let dir_a = std::env::temp_dir().join(format!("cms-b3-s3up-a-{}", Uuid::new_v4().simple()));
    let dir_b = std::env::temp_dir().join(format!("cms-b3-s3up-b-{}", Uuid::new_v4().simple()));
    let a = LocalStore::open(Path::new(":memory:"), &dir_a, Some("dev-a".into()))
        .await
        .unwrap();
    let b = LocalStore::open(Path::new(":memory:"), &dir_b, Some("dev-b".into()))
        .await
        .unwrap();
    let cfg = S3Config {
        endpoint: format!("http://{}", addr),
        region: "us-east-1".into(),
        bucket: "cms-b3-upd".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        prefix: "cms/v1".into(),
        force_path_style: true,
    };
    a.save_s3_config(&cfg).await.unwrap();
    b.save_s3_config(&cfg).await.unwrap();
    let (pid_s, sup_s, cid_s, _) = seed_test_fixtures(&a).await;

    let inv_s = a
        .create_invoice(&pid_s, &json!({ "contractId": cid_s, "invoiceNo": "S3-UPD-1", "amountBeforeTax": 100.0 }))
        .await
        .unwrap();
    let rep_s = a
        .create_repayment(
            &pid_s,
            &json!({ "code": "HK-S3-UPD", "supplierId": sup_s, "contractId": cid_s, "details": [{ "period": 1, "amount": 100.0 }] }),
        )
        .await
        .unwrap();
    let _ = run_sync(&a).await.unwrap();
    let _ = run_sync(&b).await.unwrap();

    // A 端：读取同步后的最新 version，更新还款明细并软删发票 -> 同步到 B 端
    let rep_a_latest = a.get_repayment_detail(&pid_s, &rep_s.id).await.unwrap().unwrap();
    a.update_repayment(
        &pid_s,
        &rep_s.id,
        &json!({ "version": rep_a_latest.version, "details": [{ "period": 1, "amount": 250.0 }, { "period": 2, "amount": 350.0 }] }),
    )
    .await
    .unwrap();
    a.delete_invoice(&pid_s, &inv_s.id).await.unwrap();
    let _ = run_sync(&a).await.unwrap();
    let _ = run_sync(&b).await.unwrap();

    assert!(b.get_invoice_detail(&pid_s, &inv_s.id).await.unwrap().is_none());
    let rep_b = b.get_repayment_detail(&pid_s, &rep_s.id).await.unwrap().unwrap();
    assert_eq!(rep_b.details.len(), 2);
    assert_eq!(rep_b.details[1].amount, Some(350.0));

    server_task.abort();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[tokio::test]
async fn batch3_invoice_import_strict_dict_and_date_parity() {
    let dir = std::env::temp_dir().join(format!("cms-b3-strict-imp-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open_in_memory(&dir).await.unwrap();
    let (pid, _sup_id, _main_cid, _supp_cid) = seed_test_fixtures(&store).await;
    let app = build_local_router(store.clone());
    let token = login_admin(&app).await;

    sqlx::query(
        "INSERT OR IGNORE INTO dict_items (id, type_code, item_code, item_name, sort_order, status, version, synced, deleted, created_at, updated_at)
         VALUES ('di-inv-st', 'invoice_status', 'WAIT_VERIFY', '待查验', 1, 1, 0, 0, 0, 1, 1)",
    )
    .execute(&store.pool)
    .await
    .unwrap();

    // NestJS strictRowParsers 对不存在的字典项和非法日期必须报错（valid: false）
    let bad_csv = "合同编号,发票号码,税前金额,开票日期,状态\nHT-B3-001,INV-BAD-IMP,1000,not-a-date,不存在的状态\n";
    let mp = multipart_body("BADIMP", &[("file", "bad.csv", "text/csv", bad_csv.as_bytes())]);
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices/import/validate")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "multipart/form-data; boundary=BADIMP")
                .body(Body::from(mp))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = body_json(res).await;
    assert_eq!(body["data"]["valid"], false, "expected invalid import to be rejected, got: {}", body);
    assert!(!body["data"]["errors"].as_array().unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn batch3_gate2_status_null_exclusions_and_archived_writes() {
    let dir = std::env::temp_dir().join(format!("cms-b3-g2-null-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open_in_memory(&dir).await.unwrap();
    let (pid, sup_id, main_cid, _supp_cid) = seed_test_fixtures(&store).await;
    let app = build_local_router(store.clone());
    let token = login_admin(&app).await;

    // 1. 结算单：status_code=NULL 应计入 auditedSettleAmount（仅排除 DRAFT），PENDING_ATTACHMENT 总结算不覆盖 debt100
    sqlx::query(
        "INSERT INTO settlements (id, project_id, contract_id, code, amount, actual_amount, settle_date, status_code, version, synced, deleted, created_at, updated_at)
         VALUES ('stl-null-st', ?, ?, 'JS-2026-03', 30000.0, 25000.0, '2026-03-20T00:00:00.000Z', NULL, 0, 0, 0, 1, 1)",
    )
    .bind(&pid)
    .bind(&main_cid)
    .execute(&store.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO final_settlements (id, project_id, contract_id, code, status_code, total_amount, version, synced, deleted, created_at, updated_at)
         VALUES ('fs-pending', ?, ?, 'ZJS-PEND', 'PENDING_ATTACHMENT', 123456.0, 0, 0, 0, 1, 1)",
    )
    .bind(&pid)
    .bind(&main_cid)
    .execute(&store.pool)
    .await
    .unwrap();

    // 2. 发票：status_code=NULL 应计入；独立 RED 与独立 CANCELLED 均不计入（含 SettlementLedger.month_invoice_amount）
    for (no, status, bt, wt) in [
        ("INV-NULL-1", None, 1000.0, 1130.0),
        ("INV-IND-RED", Some("RED"), 2000.0, 2260.0),
        ("INV-IND-CAN", Some("CANCELLED"), 3000.0, 3390.0),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/invoices")
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "contractId": main_cid,
                            "invoiceNo": no,
                            "settlePeriod": "2026-01",
                            "amountBeforeTax": bt,
                            "taxRatePct": 13.0,
                            "amountWithTax": wt,
                            "statusCode": status,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    let month_inv_amt: f64 = sqlx::query_scalar(
        "SELECT month_invoice_amount FROM settlement_ledgers WHERE contract_id = ? AND settle_month = '2026-01'",
    )
    .bind(&main_cid)
    .fetch_one(&store.pool)
    .await
    .unwrap();
    assert_eq!(month_inv_amt, 1130.0);

    // 3. 付款：status_code=NULL 计入，FAILED / REFUNDED 不计入
    for (amt, status) in [(50000.0, None), (88888.0, Some("FAILED")), (77777.0, Some("REFUNDED"))] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/payments/records")
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "contractId": main_cid,
                            "payMonth": "2026-01",
                            "amount": amt,
                            "statusCode": status,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    // 验证 ledger/contracts 口径（audited = 500000 + 25000 = 525000，excl DRAFT 100000）
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ledger/contracts?contractCode=HT-B3-001")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let ledger_json = body_json(res).await;
    let main_row = ledger_json["data"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == main_cid)
        .unwrap();
    assert_eq!(main_row["auditedSettleAmount"], 525000.0);
    assert_eq!(main_row["cumInvoiceAmount"], 1130.0);
    assert_eq!(main_row["cumSettleBeforeTax"], 1000.0);
    assert_eq!(main_row["cumInputTax"], 130.0);
    assert_eq!(main_row["cumPaidAmount"], 50000.0);
    // PENDING_ATTACHMENT 总结算不覆盖 debt100（退回 settlement_ledgers.monthSettleAmount 之和 625000 - 50000 = 575000）
    assert_eq!(main_row["cumSettleAmount"], 625000.0);
    assert_eq!(main_row["debt100"], 575000.0);

    // 4. 归档合同后仍允许发票、付款记录、付款手续、还款协议、保理费用、逾期利息、逾期付款写入
    sqlx::query("UPDATE contracts SET archived_at = '2026-06-01T00:00:00.000Z' WHERE id = ?")
        .bind(&main_cid)
        .execute(&store.pool)
        .await
        .unwrap();

    for (uri, payload) in [
        (
            "/api/invoices",
            json!({ "contractId": main_cid, "invoiceNo": "INV-ARCH-1", "amountBeforeTax": 100.0, "taxRatePct": 13.0, "amountWithTax": 113.0 }),
        ),
        (
            "/api/payments/records",
            json!({ "contractId": main_cid, "payDate": "2026-06-05", "amount": 1000.0, "statusCode": "PAID" }),
        ),
        (
            "/api/payment-procedures",
            json!({ "contractId": main_cid, "payDate": "2026-06-05" }),
        ),
        (
            "/api/repayments",
            json!({ "code": "HK-ARCH-1", "supplierId": sup_id, "contractId": main_cid, "details": [{ "period": 1, "amount": 1000.0 }] }),
        ),
        (
            "/api/finance/factoring-costs",
            json!({ "contractId": main_cid, "financingInterest": 10.0, "handlingFee": 5.0, "settlementMonth": "2026-06" }),
        ),
        (
            "/api/finance/overdue-interests",
            json!({ "contractId": main_cid, "settlementMonth": "2026-06", "materialAmount": 5000.0, "tranches": [{ "ratio": 1.0, "payableDate": "2026-07-25" }] }),
        ),
        (
            "/api/finance/overdue-payments",
            json!({ "contractId": main_cid, "paymentDate": "2026-07-26", "paymentAmount": 500.0 }),
        ),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "archived write failed on {}", uri);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn batch3_gate2_cross_project_missing_context_and_finance_edges() {
    let dir = std::env::temp_dir().join(format!("cms-b3-g2-xproj-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open_in_memory(&dir).await.unwrap();
    let (pid, sup_id, main_cid, _supp_cid) = seed_test_fixtures(&store).await;
    let app = build_local_router(store.clone());
    let token = login_admin(&app).await;

    sqlx::query(
        "INSERT INTO projects (id, code, name, status, version, synced, deleted, created_at, updated_at)
         VALUES ('proj-b3-b', 'P-B3-B', '隔离项目B', 'IN_PROGRESS', 0, 0, 0, 1, 1)",
    )
    .execute(&store.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO contracts (id, project_id, contract_code, code, name, type_code, supplier_id, contract_amount, amount, payment_mode, version, synced, deleted, created_at, updated_at)
         VALUES ('con-b3-b', 'proj-b3-b', 'HT-B-001', 'HT-B-001', 'B项目合同', 'PURCHASE', ?, 50000, 50000, 'M65_3', 0, 0, 0, 1, 1)",
    )
    .bind(&sup_id)
    .execute(&store.pool)
    .await
    .unwrap();

    // 1. 所有项目隔离端点缺少 x-project-id -> 400 code: 1412
    for (method, uri) in [
        ("GET", "/api/payments/records"),
        ("GET", "/api/payment-procedures"),
        ("GET", "/api/repayments"),
        ("GET", "/api/ledger/contracts"),
        ("GET", "/api/ledger/summary"),
        ("GET", "/api/finance/factoring-costs"),
        ("GET", "/api/finance/overdue-interests"),
        ("GET", "/api/finance/overdue-payments?contractId=con-b3-main"),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "missing pid {}", uri);
        assert_eq!(body_json(res).await["code"], 1412, "missing pid code {}", uri);
    }

    // 2. 在 A 项目中用 B 项目的 contractId 创建各单据 -> 400/404 隔离拒绝
    for (uri, payload, expected_status) in [
        ("/api/payments/records", json!({ "contractId": "con-b3-b", "payMonth": "2026-01", "amount": 100.0 }), StatusCode::BAD_REQUEST),
        ("/api/payment-procedures", json!({ "contractId": "con-b3-b", "payDate": "2026-01-10" }), StatusCode::BAD_REQUEST),
        ("/api/repayments", json!({ "code": "HK-X-1", "supplierId": sup_id, "contractId": "con-b3-b", "details": [{ "period": 1, "amount": 100.0 }] }), StatusCode::BAD_REQUEST),
        ("/api/finance/factoring-costs", json!({ "contractId": "con-b3-b", "financingInterest": 10.0, "settlementMonth": "2026-01" }), StatusCode::NOT_FOUND),
        ("/api/finance/overdue-interests", json!({ "contractId": "con-b3-b", "settlementMonth": "2026-01", "materialAmount": 1000.0, "tranches": [{ "ratio": 1.0, "payableDate": "2026-02-25" }] }), StatusCode::NOT_FOUND),
        ("/api/finance/overdue-payments", json!({ "contractId": "con-b3-b", "paymentDate": "2026-03-01", "paymentAmount": 100.0 }), StatusCode::NOT_FOUND),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), expected_status, "cross-project post {}", uri);
    }

    // 3. 在 B 项目创建保理/逾期/付款流水，验证 A 项目按记录 id 读写删全部 404
    let fac_b = store
        .create_factoring_cost(
            "proj-b3-b",
            &json!({ "contractId": "con-b3-b", "financingInterest": 200.0, "handlingFee": 50.0, "settlementMonth": "2026-02" }),
        )
        .await
        .unwrap();
    let ov_b = store
        .create_overdue(
            "proj-b3-b",
            &json!({ "contractId": "con-b3-b", "settlementMonth": "2026-02", "materialAmount": 10000.0, "tranches": [{ "ratio": 1.0, "payableDate": "2026-03-25" }] }),
        )
        .await
        .unwrap();
    let op_b = store
        .create_overdue_payment(
            "proj-b3-b",
            &json!({ "contractId": "con-b3-b", "paymentDate": "2026-04-01", "paymentAmount": 1000.0 }),
        )
        .await
        .unwrap();

    for (method, uri, body_val) in [
        ("GET", "/api/finance/factoring-costs?contractId=con-b3-b".to_string(), None),
        ("PUT", format!("/api/finance/factoring-costs/{}", fac_b.id), Some(json!({ "version": 0, "remark": "x" }))),
        ("DELETE", format!("/api/finance/factoring-costs/{}", fac_b.id), None),
        ("GET", "/api/finance/overdue-interests?contractId=con-b3-b".to_string(), None),
        ("PUT", format!("/api/finance/overdue-interests/{}", ov_b[0].id), Some(json!({ "version": ov_b[0].version, "remark": "x" }))),
        ("DELETE", format!("/api/finance/overdue-interests/{}", ov_b[0].id), None),
        ("GET", "/api/finance/overdue-payments?contractId=con-b3-b".to_string(), None),
        ("PUT", format!("/api/finance/overdue-payments/{}", op_b.id), Some(json!({ "version": 0, "remark": "x" }))),
        ("DELETE", format!("/api/finance/overdue-payments/{}", op_b.id), None),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(&uri)
            .header("authorization", format!("Bearer {}", token))
            .header("x-project-id", &pid)
            .header("content-type", "application/json")
            .body(match body_val {
                Some(v) => Body::from(v.to_string()),
                None => Body::empty(),
            })
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "cross-proj {} {}", method, uri);
    }

    // 4. M65_3 generate（3期：20% / 20% / 25%）+ 删除保理刷新台账归零 + 删除逾期付款重算
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/finance/overdue-interests/generate")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", "proj-b3-b")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "contractId": "con-b3-b", "settlementMonth": "2026-01", "materialAmount": 10000.0 }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let m65_3 = body_json(res).await;
    let m_arr = m65_3["data"].as_array().unwrap();
    assert_eq!(m_arr.len(), 3);
    assert_eq!(m_arr[0]["materialAmount"], 2000.0);
    assert_eq!(m_arr[1]["materialAmount"], 2000.0);
    assert_eq!(m_arr[2]["materialAmount"], 2500.0);

    // 删除 B 项目保理费用后，SettlementLedger.factoring_discount 刷新并剪除纯自动空行
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/finance/factoring-costs/{}", fac_b.id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", "proj-b3-b")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let fac_left: Option<f64> = sqlx::query_scalar(
        "SELECT factoring_discount FROM settlement_ledgers WHERE contract_id = 'con-b3-b' AND settle_month = '2026-02'",
    )
    .fetch_optional(&store.pool)
    .await
    .unwrap()
    .flatten();
    assert!(fac_left.is_none() || fac_left == Some(0.0));

    // 删除 B 项目逾期付款后，第1期 paidAmount 回到 0
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/finance/overdue-payments/{}", op_b.id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", "proj-b3-b")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/finance/overdue-interests?contractId=con-b3-b&settlementMonth=2026-02")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", "proj-b3-b")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let od_after_del = body_json(res).await;
    assert_eq!(od_after_del["data"]["list"][0]["paidAmount"], 0.0);
    assert_eq!(od_after_del["data"]["list"][0]["remaining"], 10000.0);

    // 5. Repayment 空明细拒、omit details 保留原明细、同 code 跨项目允许
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/repayments")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "code": "HK-SHARED-1", "supplierId": sup_id, "contractId": main_cid, "details": [] }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    for (p, cid) in [(pid.as_str(), main_cid.as_str()), ("proj-b3-b", "con-b3-b")] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/repayments")
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", p)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({ "code": "HK-SHARED-1", "supplierId": sup_id, "contractId": cid, "details": [{ "period": 1, "amount": 500.0 }] }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn batch3_gate2_concurrency_and_stress_parity() {
    let dir = std::env::temp_dir().join(format!("cms-b3-g2-conc-{}", Uuid::new_v4().simple()));
    let store = LocalStore::open_in_memory(&dir).await.unwrap();
    let (pid, _sup_id, main_cid, _supp_cid) = seed_test_fixtures(&store).await;
    let app = build_local_router(store.clone());
    let token = login_admin(&app).await;

    // 1. 并发 cancel vs red 竞态：只允许一方成功（200），另一方必须 400
    let inv = store
        .create_invoice(
            &pid,
            &json!({ "contractId": main_cid, "invoiceNo": "INV-RACE-1", "amountBeforeTax": 1000.0, "taxRatePct": 13.0, "amountWithTax": 1130.0 }),
        )
        .await
        .unwrap();

    let (r1, r2) = tokio::join!(
        app.clone().oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/invoices/{}/cancel", inv.id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap()
        ),
        app.clone().oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/invoices/{}/red", inv.id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap()
        )
    );
    let s1 = r1.unwrap().status();
    let s2 = r2.unwrap().status();
    assert!(
        (s1 == StatusCode::OK && s2 == StatusCode::BAD_REQUEST)
            || (s2 == StatusCode::OK && s1 == StatusCode::BAD_REQUEST),
        "expected one 200 and one 400, got ({}, {})",
        s1,
        s2
    );

    // 2. 并发 PUT 乐观锁（同 version=0）：恰好 1 个 200、1 个 409
    let inv2 = store
        .create_invoice(
            &pid,
            &json!({ "contractId": main_cid, "invoiceNo": "INV-RACE-2", "amountBeforeTax": 500.0, "taxRatePct": 13.0, "amountWithTax": 565.0 }),
        )
        .await
        .unwrap();
    let (u1, u2) = tokio::join!(
        app.clone().oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/invoices/{}", inv2.id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "version": 0, "remark": "A" }).to_string()))
                .unwrap()
        ),
        app.clone().oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/invoices/{}", inv2.id))
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "version": 0, "remark": "B" }).to_string()))
                .unwrap()
        )
    );
    let us1 = u1.unwrap().status();
    let us2 = u2.unwrap().status();
    assert!(
        (us1 == StatusCode::OK && us2 == StatusCode::CONFLICT)
            || (us2 == StatusCode::OK && us1 == StatusCode::CONFLICT),
        "expected one 200 and one 409, got ({}, {})",
        us1,
        us2
    );

    // 3. 并发自动生成付款手续编号（无 500）
    let mut futs = Vec::new();
    for _ in 0..8 {
        futs.push(
            app.clone().oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/payment-procedures")
                    .header("authorization", format!("Bearer {}", token))
                    .header("x-project-id", &pid)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({ "contractId": main_cid, "payDate": "2026-04-01" }).to_string(),
                    ))
                    .unwrap(),
            ),
        );
    }
    let proc_results = futures_util::future::join_all(futs).await;
    for res in proc_results {
        let st = res.unwrap().status();
        assert!(
            st == StatusCode::OK || st == StatusCode::BAD_REQUEST,
            "unexpected status {} (must never 500)",
            st
        );
    }

    // 4. 压力/批量口径：50 张发票 + 50 笔付款 + 台账分页汇总一致性
    let batch_items: Vec<Value> = (0..50)
        .map(|i| {
            json!({
                "contractId": main_cid,
                "invoiceNo": format!("STRESS-INV-{:03}", i),
                "amountBeforeTax": 100.0,
                "taxRatePct": 13.0,
                "invoiceDate": "2026-01-15"
            })
        })
        .collect();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/invoices/batch")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .header("content-type", "application/json")
                .body(Body::from(json!({ "items": batch_items }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(body_json(res).await["data"]["created"], 50);

    for i in 0..50 {
        store
            .create_payment_record(
                &pid,
                &json!({ "contractId": main_cid, "payMonth": "2026-05", "amount": 200.0, "statusCode": if i % 10 == 0 { "FAILED" } else { "PAID" } }),
            )
            .await
            .unwrap();
    }
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/ledger/contracts?contractCode=HT-B3-001")
                .header("authorization", format!("Bearer {}", token))
                .header("x-project-id", &pid)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let l_row = body_json(res).await["data"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == main_cid)
        .unwrap()
        .clone();
    // 50 * 113 + 565 = 6215; 45 * 200 = 9000 (5 FAILED excluded)
    assert_eq!(l_row["cumInvoiceAmount"], 6215.0);
    assert_eq!(l_row["cumPaidAmount"], 9000.0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn batch3_gate2_s3_sync_soft_delete_all_entities() {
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

    let dir_a = std::env::temp_dir().join(format!("cms-b3-g2-s3a-{}", Uuid::new_v4().simple()));
    let dir_b = std::env::temp_dir().join(format!("cms-b3-g2-s3b-{}", Uuid::new_v4().simple()));
    let a = LocalStore::open(Path::new(":memory:"), &dir_a, Some("dev-a".into()))
        .await
        .unwrap();
    let b = LocalStore::open(Path::new(":memory:"), &dir_b, Some("dev-b".into()))
        .await
        .unwrap();
    let cfg = S3Config {
        endpoint: format!("http://{}", addr),
        region: "us-east-1".into(),
        bucket: "cms-b3-del".into(),
        access_key: "ak".into(),
        secret_key: "sk".into(),
        prefix: "cms/v1".into(),
        force_path_style: true,
    };
    a.save_s3_config(&cfg).await.unwrap();
    b.save_s3_config(&cfg).await.unwrap();

    let (pid, sup_id, cid, _) = seed_test_fixtures(&a).await;
    let pay = a
        .create_payment_record(&pid, &json!({ "contractId": cid, "payMonth": "2026-01", "amount": 100.0 }))
        .await
        .unwrap();
    let proc = a
        .create_payment_procedure(&pid, Some("local-admin"), &json!({ "contractId": cid }))
        .await
        .unwrap();
    let rep = a
        .create_repayment(&pid, &json!({ "code": "HK-DEL-1", "supplierId": sup_id, "contractId": cid, "details": [{ "period": 1, "amount": 100.0 }] }))
        .await
        .unwrap();
    let fac = a
        .create_factoring_cost(&pid, &json!({ "contractId": cid, "financingInterest": 10.0, "settlementMonth": "2026-01" }))
        .await
        .unwrap();
    let ov = a
        .create_overdue(&pid, &json!({ "contractId": cid, "settlementMonth": "2026-01", "materialAmount": 1000.0, "tranches": [{ "ratio": 1.0, "payableDate": "2026-02-25" }] }))
        .await
        .unwrap();
    let op = a
        .create_overdue_payment(&pid, &json!({ "contractId": cid, "paymentDate": "2026-03-01", "paymentAmount": 100.0 }))
        .await
        .unwrap();

    let _ = run_sync(&a).await.unwrap();
    let _ = run_sync(&b).await.unwrap();

    a.delete_payment_record(&pid, &pay.id).await.unwrap();
    a.delete_payment_procedure(&pid, &proc.id).await.unwrap();
    a.delete_repayment(&pid, &rep.id).await.unwrap();
    a.delete_factoring_cost(&pid, &fac.id).await.unwrap();
    a.delete_overdue(&pid, &ov[0].id).await.unwrap();
    a.delete_overdue_payment(&pid, &op.id).await.unwrap();

    let _ = run_sync(&a).await.unwrap();
    let _ = run_sync(&b).await.unwrap();

    assert!(b.get_payment_record_detail(&pid, &pay.id).await.unwrap().is_none());
    assert!(b.get_payment_procedure_detail(&pid, &proc.id).await.unwrap().is_none());
    assert!(b.get_repayment_detail(&pid, &rep.id).await.unwrap().is_none());
    assert_eq!(b.list_factoring_costs_full(&pid, Some(&cid), &HashMap::new()).await.unwrap().1.len(), 0);
    assert_eq!(b.list_overdue_payables_full(&pid, Some(&cid), &HashMap::new()).await.unwrap().1.len(), 0);
    assert_eq!(b.list_overdue_payments_full(&pid, &cid).await.unwrap().1.len(), 0);

    server_task.abort();
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}
