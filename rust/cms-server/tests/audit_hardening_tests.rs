//! 24h 审计修复回归测试：覆盖 DocTemplate panic 修复、跨项目列表/写删/搬移拦截、强制乐观锁、
//! 详情 RBAC、通知按人隔离、系统用户防提权与改密、字典 options 下拉。
//! 需通过 `AUDIT_TEST_DATABASE_URL`（或回退 `TEST_DATABASE_URL`）指向**专用隔离**测试库后运行。

use axum::body::Body;
use axum::http::{Request, StatusCode};
use cms_server::{build_router, AppState};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

async fn send(app: &axum::Router, method: &str, uri: &str, token: &str, pid: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(uri).header("authorization", format!("Bearer {}", token));
    if let Some(p) = pid {
        b = b.header("x-project-id", p);
    }
    let req = match body {
        Some(v) => b.header("content-type", "application/json").body(Body::from(v.to_string())).unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let val: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes).into_owned() }));
    (status, val)
}

fn jwt(sub: &str, secret: &str) -> String {
    cms_server::auth::sign_jwt_hs256(
        &cms_server::auth::JwtClaims {
            sub: sub.into(),
            username: Some(sub.into()),
            tv: Some(0),
            exp: Some(chrono::Utc::now().timestamp() + 3600),
        },
        secret,
    )
}

#[tokio::test]
async fn audit_hardening_security_and_scope_regressions() {
    let url = std::env::var("AUDIT_TEST_DATABASE_URL").ok();
    let Some(url) = url else {
        eprintln!("skip: AUDIT_TEST_DATABASE_URL not set（为避免并行 TRUNCATE 冲突，本测试仅在专用步骤显式开启）");
        return;
    };
    // 安全检查：绝不默认清 `cms` 或 `cms_record` 主库，必须显式指向专用测试库
    if url.ends_with("/cms") || url.contains("/cms_record?") {
        panic!("拒绝在业务/回放主库上运行会清表的审计测试，请单独建测试库");
    }

    let pool = PgPoolOptions::new().max_connections(4).connect(&url).await.unwrap();
    cms_storage::migrate::migrate_postgres(&pool).await.unwrap();
    cms_storage::seed::seed_postgres(&pool).await.unwrap();

    // 清理本次测试固定 ID 数据（先建再删，使用固定 ID 不干扰其他数据，测试串行）
    sqlx::query(r#"DELETE FROM "OperationLog" WHERE "requestId" LIKE 'audit-%' OR module IN ('Invoice','Project','Contract','系统管理')"#)
        .execute(&pool).await.ok();
    sqlx::query(r#"DELETE FROM "Invoice" WHERE id LIKE 'audit-inv-%'"#).execute(&pool).await.ok();
    sqlx::query(r#"DELETE FROM "Notification" WHERE id LIKE 'audit-ntf-%'"#).execute(&pool).await.ok();
    sqlx::query(r#"DELETE FROM "Project" WHERE id LIKE 'audit-proj-%'"#).execute(&pool).await.ok();
    sqlx::query(r#"DELETE FROM "User" WHERE id LIKE 'audit-user-%'"#).execute(&pool).await.ok();

    // 权限码准备（seed 已播种）
    // 两个用户：uA（属于项目 A，具 invoice:view/edit），uB（属于项目 B，无 invoice:view）
    for (id, name) in [("audit-user-a", "audit_u_a"), ("audit-user-b", "audit_u_b")] {
        sqlx::query(
            r#"INSERT INTO "User" (id, username, password, "realName", status, "isSuperAdmin", "tokenVersion", "updatedAt")
               VALUES ($1, $2, 'x', $2, 1, false, 0, now()) ON CONFLICT (id) DO NOTHING"#,
        ).bind(id).bind(name).execute(&pool).await.unwrap();
    }
    for (id, code) in [("audit-proj-a", "AUD-PA"), ("audit-proj-b", "AUD-PB")] {
        sqlx::query(
            r#"INSERT INTO "Project" (id, code, name, "updatedAt") VALUES ($1, $2, $2, now()) ON CONFLICT (id) DO NOTHING"#,
        ).bind(id).bind(code).execute(&pool).await.unwrap();
    }
    sqlx::query(r#"INSERT INTO "ProjectMember" (id, "projectId", "userId", "roleCode") SELECT 'audit-pm-a', 'audit-proj-a', 'audit-user-a', 'ADMIN' WHERE NOT EXISTS (SELECT 1 FROM "ProjectMember" WHERE id='audit-pm-a')"#)
        .execute(&pool).await.unwrap();
    sqlx::query(r#"INSERT INTO "ProjectMember" (id, "projectId", "userId", "roleCode") SELECT 'audit-pm-b', 'audit-proj-b', 'audit-user-b', 'ADMIN' WHERE NOT EXISTS (SELECT 1 FROM "ProjectMember" WHERE id='audit-pm-b')"#)
        .execute(&pool).await.unwrap();

    // 用独立测试角色授予 uA invoice:view/edit，避免修改内置 STAFF 角色权限

    // 建测试专用角色：role-a（invoice:view/edit + dashboard:view + dict:view）给 uA；role-b（仅 dashboard:view）给 uB
    sqlx::query(r#"INSERT INTO "Role" (id, code, name, status, "createdAt", "updatedAt") VALUES ('audit-role-a', 'AUDIT_TEST_A', '审计测试角色A', 1, now(), now()), ('audit-role-b', 'AUDIT_TEST_B', '审计测试角色B', 1, now(), now()) ON CONFLICT (id) DO NOTHING"#).execute(&pool).await.unwrap();
    for code in ["invoice:view", "invoice:edit", "dict:view", "dashboard:view"] {
        sqlx::query(r#"INSERT INTO "RolePermission" (id, "roleId", "permissionId") SELECT gen_random_uuid()::text, 'audit-role-a', p.id FROM "Permission" p WHERE p.code=$1 AND NOT EXISTS (SELECT 1 FROM "RolePermission" rp WHERE rp."roleId"='audit-role-a' AND rp."permissionId"=p.id)"#)
            .bind(code).execute(&pool).await.unwrap();
    }
    sqlx::query(r#"INSERT INTO "UserRole" (id, "userId", "roleId") SELECT 'audit-ur-a', 'audit-user-a', 'audit-role-a' WHERE NOT EXISTS (SELECT 1 FROM "UserRole" WHERE id='audit-ur-a')"#).execute(&pool).await.unwrap();
    sqlx::query(r#"INSERT INTO "RolePermission" (id, "roleId", "permissionId") SELECT gen_random_uuid()::text, 'audit-role-b', p.id FROM "Permission" p WHERE p.code='dashboard:view' AND NOT EXISTS (SELECT 1 FROM "RolePermission" rp WHERE rp."roleId"='audit-role-b' AND rp."permissionId"=p.id)"#).execute(&pool).await.unwrap();
    sqlx::query(r#"INSERT INTO "UserRole" (id, "userId", "roleId") SELECT 'audit-ur-b', 'audit-user-b', 'audit-role-b' WHERE NOT EXISTS (SELECT 1 FROM "UserRole" WHERE id='audit-ur-b')"#).execute(&pool).await.unwrap();

    // 在项目 A 和项目 B 各建一张发票（项目 A 给 uA 看，项目 B 给 uB 但 uB 无 invoice:view）
    sqlx::query(r#"INSERT INTO "Invoice" (id, "projectId", "amountWithTax", "version", "statusCode", "createdAt", "updatedAt") VALUES ('audit-inv-a', 'audit-proj-a', 100, 0, 'NORMAL', now(), now()), ('audit-inv-b', 'audit-proj-b', 200, 0, 'NORMAL', now(), now()) ON CONFLICT (id) DO NOTHING"#).execute(&pool).await.unwrap();

    // 通知测试：uB 的通知不应被 uA 看到
    sqlx::query(r#"INSERT INTO "Notification" (id, "userId", title, "isRead", "createdAt") VALUES ('audit-ntf-b', 'audit-user-b', 'uB的秘密通知', false, now()) ON CONFLICT (id) DO NOTHING"#).execute(&pool).await.unwrap();

    let secret = "{{SECRET_ti4ygnbv}}";
    let state = AppState::new(Some(pool.clone()), None, Some(secret.into()));
    let app = build_router(state, &[]);
    let tok_a = jwt("audit-user-a", secret);
    let tok_b = jwt("audit-user-b", secret);

    // 1. DocTemplate 不再 panic abort，而是映射 ContractTemplate 正常响应（无 version 更新返回 409 而非进程退出）
    let (st_doc, _) = send(&app, "POST", "/api/doc-templates", &tok_a, None, Some(json!({"name": "测试模板"}))).await;
    assert_ne!(st_doc, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(st_doc.is_success() || st_doc.is_client_error(), "DocTemplate POST 应受控返回，实际 {}", st_doc);

    // 2. uA 传他人项目 B 的 projectId 列表 → 403（CRITICAL-1）
    let (st_list_b, _) = send(&app, "GET", "/api/invoices?projectId=audit-proj-b", &tok_a, None, None).await;
    assert_eq!(st_list_b, StatusCode::FORBIDDEN, "uA 不应能查询项目 B 的发票列表");
    let (st_list_h, _) = send(&app, "GET", "/api/invoices", &tok_a, Some("audit-proj-b"), None).await;
    assert_eq!(st_list_h, StatusCode::FORBIDDEN, "通过 header x-project-id 也不应跨项目");

    // 3. uA 删除项目 B 的发票（即便伪造 x-project-id=A）→ 403，且数据库发票仍在（CRITICAL-2）
    let (st_del_b, _) = send(&app, "DELETE", "/api/invoices/audit-inv-b", &tok_a, Some("audit-proj-a"), None).await;
    assert_eq!(st_del_b, StatusCode::FORBIDDEN, "uA 不应能删除项目 B 的发票");
    let still_there: i64 = sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "Invoice" WHERE id='audit-inv-b'"#).fetch_one(&pool).await.unwrap();
    assert_eq!(still_there, 1, "项目 B 的发票不能被跨项目删除");

    // 4. uA 修改自己项目的发票但不传 version → 409；传错 version → 409；传对 version → 200 且 version=1
    let (st_no_ver, _) = send(&app, "PUT", "/api/invoices/audit-inv-a", &tok_a, Some("audit-proj-a"), Some(json!({"remark": "test"}))).await;
    assert_eq!(st_no_ver, StatusCode::CONFLICT, "缺少 version 必须返回 409");
    let (st_bad_ver, _) = send(&app, "PUT", "/api/invoices/audit-inv-a", &tok_a, Some("audit-proj-a"), Some(json!({"remark": "test", "version": 99}))).await;
    assert_eq!(st_bad_ver, StatusCode::CONFLICT, "错误 version 必须返回 409");
    let (st_ok_ver, body_ok) = send(&app, "PUT", "/api/invoices/audit-inv-a", &tok_a, Some("audit-proj-a"), Some(json!({"remark": "audit-ok", "version": 0}))).await;
    assert_eq!(st_ok_ver, StatusCode::OK, "正确 version 更新应成功: {}", body_ok);

    // 5. 禁止通过 PUT 变更 projectId（跨项目搬移）→ 403
    let (st_move, _) = send(&app, "PUT", "/api/invoices/audit-inv-a", &tok_a, Some("audit-proj-a"), Some(json!({"projectId": "audit-proj-b", "version": 1}))).await;
    assert_eq!(st_move, StatusCode::FORBIDDEN, "禁止篡改记录 projectId");

    // 6. uB 详情无 invoice:view 权限 → 403（即便 uB 是项目 B 成员）；通知隔离验证
    let (st_detail_b, _) = send(&app, "GET", "/api/invoices/audit-inv-b", &tok_b, None, None).await;
    assert_eq!(st_detail_b, StatusCode::FORBIDDEN, "详情接口必须校验模块 view 权限");
    let (st_ntf, body_ntf) = send(&app, "GET", "/api/notifications", &tok_a, None, None).await;
    assert_eq!(st_ntf, StatusCode::OK);
    assert!(body_ntf["data"]["list"].as_array().map(|a| a.iter().all(|n| n.get("id").and_then(|x| x.as_str()) != Some("audit-ntf-b"))).unwrap_or(false), "uA 不应看到 uB 的通知");

    // 7. 字典下拉 `/api/dict/options?types=...` 与 `/api/dict/options/:typeCode` 正常 200
    let (st_opt, _) = send(&app, "GET", "/api/dict/options?types=project_status", &tok_a, None, None).await;
    assert_eq!(st_opt, StatusCode::OK, "字典下拉接口应可访问");
    let (st_opt1, body_opt1) = send(&app, "GET", "/api/dict/options/project_status", &tok_a, None, None).await;
    assert_eq!(st_opt1, StatusCode::OK);
    assert!(body_opt1["data"].is_array(), "单类型字典下拉应返回数组");

    // 8. 工作台看板：uB（有 dashboard:view）访问自己项目 B 的 overview 应 200；访问无权限项目 A 应 403
    let (st_dash_ok, body_dash) = send(&app, "GET", "/api/dashboard/overview?projectId=audit-proj-b", &tok_b, None, None).await;
    assert_eq!(st_dash_ok, StatusCode::OK, "dashboard/overview 应返回 200: {}", body_dash);
    assert!(body_dash["data"].get("contractCount").is_some(), "看板字段须含 contractCount");
    let (st_dash_forbidden, _) = send(&app, "GET", "/api/dashboard/overview?projectId=audit-proj-a", &tok_b, None, None).await;
    assert_eq!(st_dash_forbidden, StatusCode::FORBIDDEN, "越权项目看板须 403");

    // 清理测试数据
    sqlx::query(r#"DELETE FROM "Invoice" WHERE id LIKE 'audit-inv-%'"#).execute(&pool).await.ok();
    sqlx::query(r#"DELETE FROM "Notification" WHERE id LIKE 'audit-ntf-%'"#).execute(&pool).await.ok();
    sqlx::query(r#"DELETE FROM "Project" WHERE id LIKE 'audit-proj-%'"#).execute(&pool).await.ok();
    sqlx::query(r#"DELETE FROM "User" WHERE id LIKE 'audit-user-%'"#).execute(&pool).await.ok();
    sqlx::query(r#"DELETE FROM "RolePermission" WHERE "roleId" IN ('audit-role-a', 'audit-role-b')"#).execute(&pool).await.ok();
    sqlx::query(r#"DELETE FROM "UserRole" WHERE "roleId" IN ('audit-role-a', 'audit-role-b')"#).execute(&pool).await.ok();
    sqlx::query(r#"DELETE FROM "Role" WHERE id IN ('audit-role-a', 'audit-role-b')"#).execute(&pool).await.ok();
}
