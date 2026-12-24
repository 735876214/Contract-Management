//! 云端附件接口集成测试（需隔离 PostgreSQL，通过 `TEST_DATABASE_URL` 指定）。

use axum::body::Body;
use axum::http::{Request, StatusCode};
use cms_server::{build_router, AppState};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

fn multipart_body(boundary: &str, filename: &str, content_type: &str, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(
        format!(
            "--{}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
            boundary, filename, content_type
        )
        .as_bytes(),
    );
    out.extend_from_slice(data);
    out.extend_from_slice(format!("\r\n--{}--\r\n", boundary).as_bytes());
    out
}

async fn to_bytes(resp: axum::response::Response) -> Vec<u8> {
    resp.into_body().collect().await.unwrap().to_bytes().to_vec()
}

#[tokio::test]
async fn cloud_files_upload_download_range_permissions_and_lifecycle() {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
        eprintln!("skip: TEST_DATABASE_URL not set");
        return;
    };
    cms_storage::migrate::migrate_postgres(
        &PgPoolOptions::new().max_connections(2).connect(&url).await.unwrap(),
    )
    .await
    .unwrap();

    let pool = PgPoolOptions::new().max_connections(4).connect(&url).await.unwrap();
    // 固定测试用户、项目与附件元数据表清理
    sqlx::query(r#"TRUNCATE TABLE "ProjectMember", "Project", "User", cms_attachment_blobs RESTART IDENTITY CASCADE"#)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "User" (id, username, password, "realName", status, "isSuperAdmin", "tokenVersion", "updatedAt")
           VALUES ('test-u-admin', 'admin', 'x', 'Admin', 1, true, 0, now())"#,
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "Project" (id, code, name, "updatedAt") VALUES ('test-proj-1', 'TP1', '测试项目1', now()), ('test-proj-2', 'TP2', '测试项目2', now())"#,
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "ProjectMember" (id, "projectId", "userId", "roleCode") VALUES ('pm-1', 'test-proj-1', 'test-u-admin', 'ADMIN')"#,
    )
    .execute(&pool)
    .await
    .unwrap();

    // 非超管用户只属 test-proj-1
    sqlx::query(
        r#"INSERT INTO "User" (id, username, password, "realName", status, "isSuperAdmin", "tokenVersion", "updatedAt")
           VALUES ('test-u-member', 'member', 'x', 'Member', 1, false, 0, now())"#,
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "User" (id, username, password, "realName", status, "isSuperAdmin", "tokenVersion", "updatedAt")
           VALUES ('test-u-member2', 'member2', 'x', 'Member2', 1, false, 0, now())"#,
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "ProjectMember" (id, "projectId", "userId", "roleCode") VALUES ('pm-2', 'test-proj-1', 'test-u-member2', 'MEMBER')"#,
    )
    .execute(&pool)
    .await
    .unwrap();

    let dir = std::env::temp_dir().join(format!("cms-cloud-att-{}", uuid::Uuid::new_v4().simple()));
    std::env::set_var("UPLOAD_DIR", &dir);
    let secret = "test-cloud-secret-0123456789abcdef0123456789abcdef0123456789abcdef";
    let state = AppState::new(Some(pool.clone()), None, Some(secret.into()));
    let app = build_router(state, &[]);

    let token_admin = cms_server::auth::sign_jwt_hs256(
        &cms_server::auth::JwtClaims {
            sub: "test-u-admin".into(),
            username: Some("admin".into()),
            tv: Some(0),
            exp: Some(chrono::Utc::now().timestamp() + 3600),
        },
        secret,
    );
    let token_member = cms_server::auth::sign_jwt_hs256(
        &cms_server::auth::JwtClaims {
            sub: "test-u-member".into(),
            username: Some("member".into()),
            tv: Some(0),
            exp: Some(chrono::Utc::now().timestamp() + 3600),
        },
        secret,
    );
    let token_member2 = cms_server::auth::sign_jwt_hs256(
        &cms_server::auth::JwtClaims {
            sub: "test-u-member2".into(),
            username: Some("member2".into()),
            tv: Some(0),
            exp: Some(chrono::Utc::now().timestamp() + 3600),
        },
        secret,
    );

    // 1. 无 token 上传 -> 401
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/files/upload")
                .header("content-type", "multipart/form-data; boundary=B")
                .body(Body::from(multipart_body("B", "a.txt", "text/plain", b"hello")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // 2. 危险扩展名 -> 400
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/files/upload")
                .header("authorization", format!("Bearer {}", token_admin))
                .header("x-project-id", "test-proj-1")
                .header("content-type", "multipart/form-data; boundary=B")
                .body(Body::from(multipart_body("B", "evil.html", "text/html", b"<script>")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 3. 正常上传 -> 201/200 信封含 key/size/url
    let content = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/files/upload")
                .header("authorization", format!("Bearer {}", token_admin))
                .header("x-project-id", "test-proj-1")
                .header("content-type", "multipart/form-data; boundary=B")
                .body(Body::from(multipart_body("B", "note.txt", "text/plain", content)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(res.status().is_success(), "upload status {}", res.status());
    let b = to_bytes(res).await;
    let v: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["code"], 0);
    let key = v["data"][0]["key"].as_str().unwrap().to_string();
    assert!(key.starts_with("p/test-proj-1/"));
    assert_eq!(v["data"][0]["size"], content.len());

    // 4. 项目成员 Range 下载 -> 206 + 精确字节 + Content-Range
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/files/{}", key))
                .header("authorization", format!("Bearer {}", token_member2))
                .header("range", "bytes=0-9")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(res.headers().get("content-range").unwrap(), &format!("bytes 0-9/{}", content.len()));
    assert_eq!(res.headers().get("x-content-type-options").unwrap(), "nosniff");
    assert_eq!(to_bytes(res).await, b"0123456789");

    // 5. 非项目成员下载 -> 403
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/files/{}", key))
                .header("authorization", format!("Bearer {}", token_member))
                .header("x-other", "1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // 6. 非法 Range -> 416 + Content-Range: bytes */<total>
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/files/{}", key))
                .header("authorization", format!("Bearer {}", token_admin))
                .header("range", "bytes=9999-10000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    let _ = std::fs::remove_dir_all(&dir);

    // --- 通用写操作 CRUD 与乐观锁串行验证（共用上方已建好的 token_admin 与 pool）---
    sqlx::query(r#"DELETE FROM "MaterialBase" WHERE name LIKE '测试物资-generic-%'"#).execute(&pool).await.unwrap();
    let res = app.clone().oneshot(
        Request::builder().method("POST").uri("/api/materials")
            .header("authorization", format!("Bearer {}", token_admin))
            .header("content-type", "application/json")
            .body(Body::from(json!({ "name": "测试物资-generic-A", "spec": "HRB400-25", "unit": "吨", "unknownCol": "DROP TABLE" }).to_string()))
            .unwrap(),
    ).await.unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let created: Value = serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let mid = created["data"]["id"].as_str().unwrap().to_string();
    let ver = created["data"]["version"].as_i64().unwrap();

    let res = app.clone().oneshot(
        Request::builder().method("PUT").uri(format!("/api/materials/{}", mid))
            .header("authorization", format!("Bearer {}", token_admin))
            .header("content-type", "application/json")
            .body(Body::from(json!({ "unit": "公斤", "version": ver }).to_string())).unwrap()
    ).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let updated: Value = serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(updated["data"]["unit"], "公斤");

    let res = app.clone().oneshot(
        Request::builder().method("PUT").uri(format!("/api/materials/{}", mid))
            .header("authorization", format!("Bearer {}", token_admin))
            .header("content-type", "application/json")
            .body(Body::from(json!({ "unit": "箱", "version": ver }).to_string())).unwrap()
    ).await.unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    let res = app.clone().oneshot(
        Request::builder().method("DELETE").uri(format!("/api/materials/{}", mid))
            .header("authorization", format!("Bearer {}", token_admin))
            .body(Body::empty()).unwrap()
    ).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    sqlx::query(r#"DELETE FROM "MaterialBase" WHERE name LIKE '测试物资-generic-%'"#).execute(&pool).await.unwrap();
}
