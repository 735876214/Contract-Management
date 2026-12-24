//! 异步导入队列测试（需 `TEST_DATABASE_URL` 指向隔离 PG）。

use cms_server::cloud::import_worker::{ImportOutcome, ImportQueue};
use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;

#[tokio::test]
async fn import_queue_dedupe_cas_claim_and_stale_reap() {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else { return };
    let pool = PgPoolOptions::new().max_connections(4).connect(&url).await.unwrap();
    cms_storage::migrate::migrate_postgres(&pool).await.unwrap();
    let dir = std::env::temp_dir().join(format!("cms-import-test-{}", uuid::Uuid::new_v4().simple()));
    std::env::set_var("UPLOAD_DIR", &dir);

    sqlx::query(r#"DELETE FROM "ImportTask" WHERE "dedupeKey" LIKE 'dedupe-test-%'"#).execute(&pool).await.unwrap();

    let mut queue = ImportQueue::new(pool.clone());
    queue.register_executor("projects", |_job| {
        Box::pin(async move {
            Ok(ImportOutcome { created: 3, updated: 0, errors: vec![] })
        })
    });
    let queue = Arc::new(queue);

    let t1 = queue.submit("projects", Some("项目"), Some("a.xlsx"), None, Some("u1"), Some("admin"), 3, Some("dedupe-test-1"), serde_json::json!([{"a":1}])).await.unwrap();
    let t2 = queue.submit("projects", Some("项目"), Some("b.xlsx"), None, Some("u1"), Some("admin"), 3, Some("dedupe-test-1"), serde_json::json!([{"a":2}])).await.unwrap();
    assert_eq!(t1["id"], t2["id"], "相同 dedupeKey 在活跃期必须复用同一任务");

    let tid = t1["id"].as_str().unwrap().to_string();
    assert!(queue.claim(&tid).await.unwrap(), "首次 CAS 领取应成功");
    assert!(!queue.claim(&tid).await.unwrap(), "第二次 CAS 领取必须失败（不重复执行）");

    queue.run_one(&tid, "projects").await.unwrap(); // 已是 RUNNING 故直接返回
    queue.finish(&tid, cms_server::cloud::import_worker::STATUS_SUCCESS, 3, 0, "ok").await.unwrap();

    // 僵死回收：把 lockedAt 改为 10 分钟前，触发 reap
    sqlx::query(r#"UPDATE "ImportTask" SET status='RUNNING', "lockedAt" = now() - interval '20 minutes' WHERE id=$1"#)
        .bind(&tid)
        .execute(&pool)
        .await
        .unwrap();
    let reaped = queue.reap_stale_tasks().await.unwrap();
    assert!(reaped >= 1, "应至少回收 1 个超时任务");
    let status: String = sqlx::query_scalar(r#"SELECT status FROM "ImportTask" WHERE id=$1"#).bind(&tid).fetch_one(&pool).await.unwrap();
    assert_eq!(status, "FAILED");

    let _ = tokio::fs::remove_dir_all(&dir).await;
}
