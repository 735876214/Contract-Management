use bytes::Bytes;
use cms_storage::{
    hash_local_file, parse_range, seed_postgres, AttachmentStorage, LocalFsStorage, MetaDb,
    ParsedRange,
};
use futures_util::stream;
use sqlx::sqlite::SqlitePoolOptions;

#[test]
fn range_parser_matches_nestjs_semantics() {
    match parse_range(Some("bytes=0-9"), 52) {
        ParsedRange::Range(s, e) => assert_eq!((s, e), (0, 9)),
        _ => panic!("expected 0-9"),
    }
    match parse_range(Some("bytes=-10"), 52) {
        ParsedRange::Range(s, e) => assert_eq!((s, e), (42, 51)),
        _ => panic!("expected 42-51"),
    }
    match parse_range(Some("bytes=40-999"), 52) {
        ParsedRange::Range(s, e) => assert_eq!((s, e), (40, 51)),
        _ => panic!("expected 40-51"),
    }
    assert!(matches!(parse_range(Some("bytes=9999-10000"), 52), ParsedRange::Invalid));
    assert!(matches!(parse_range(Some("bytes=-0"), 52), ParsedRange::Invalid));
    assert!(matches!(parse_range(Some("bytes=-"), 52), ParsedRange::Invalid));
    assert!(matches!(parse_range(Some("items=0-1"), 52), ParsedRange::Invalid));
    assert!(matches!(parse_range(None, 52), ParsedRange::Full));
}

#[tokio::test]
async fn local_storage_two_phase_commit_and_idempotency_and_verify() {
    let dir = std::env::temp_dir().join(format!("cms-att-test-{}", uuid::Uuid::new_v4().simple()));
    let storage = LocalFsStorage::new(&dir);
    storage.ensure_ready().await.unwrap();

    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    let meta = MetaDb::Sqlite(pool);
    meta.init_sqlite_meta().await.unwrap();

    let src = dir.join("upload-src.bin");
    tokio::fs::create_dir_all(&dir).await.unwrap();
    tokio::fs::write(&src, b"hello-attachment-1234567890").await.unwrap();

    let staging_key = ".staging/test-1.bin";
    let staged = storage.stage_from_file(staging_key, &src).await.unwrap();
    assert_eq!(staged.size, b"hello-attachment-1234567890".len() as u64);

    // 暂存区里文件不可通过正式键读到
    assert!(storage.size("p/proj1/2026-12/a.bin").await.unwrap().is_none());

    let final_key = "p/proj1/2026-12/a.bin";
    let committed = meta
        .commit_staged_file(
            &storage,
            staging_key,
            final_key,
            staged.size,
            &staged.sha256,
            Some("proj1"),
            Some("u1"),
            Some("idem-key-1"),
            Some("a.bin"),
            Some("application/octet-stream"),
        )
        .await
        .unwrap();
    assert!(!committed.deduplicated);
    assert!(storage.size(staging_key).await.unwrap().is_none(), "暂存键应已原子移走");
    assert_eq!(storage.size(final_key).await.unwrap(), Some(b"hello-attachment-1234567890".len() as u64));

    // 幂等重试：相同 idempotency_key 不重复落文件
    storage.stage_from_file(staging_key, &src).await.unwrap();
    let again = meta
        .commit_staged_file(
            &storage,
            staging_key,
            "p/proj1/2026-12/other.bin",
            staged.size,
            &staged.sha256,
            Some("proj1"),
            Some("u1"),
            Some("idem-key-1"),
            Some("a.bin"),
            None,
        )
        .await
        .unwrap();
    assert!(again.deduplicated);
    assert_eq!(again.key, final_key);
    assert!(storage.size("p/proj1/2026-12/other.bin").await.unwrap().is_none());
    assert!(storage.size(staging_key).await.unwrap().is_none(), "幂等命中后新暂存文件应被清理");

    // Range 读取
    let (_tot, stream) = storage.open_stream(final_key, Some((0, 4))).await.unwrap().unwrap();
    let mut s = stream;
    let mut collected = Vec::new();
    while let Some(c) = futures_util::StreamExt::next(&mut s).await {
        collected.extend_from_slice(&c.unwrap());
    }
    assert_eq!(&collected, b"hello");

    // 一致性校验（深度 sha256）
    let rep = meta.verify(&storage, true).await.unwrap();
    assert!(rep.ok, "verify should pass: {:?}", rep);
    assert_eq!(rep.checked, 1);

    // 注入孤儿文件应被检出
    tokio::fs::create_dir_all(dir.join("p/proj1/2026-12")).await.unwrap();
    tokio::fs::write(dir.join("p/proj1/2026-12/orphan.bin"), b"orphan").await.unwrap();
    let rep2 = meta.verify(&storage, false).await.unwrap();
    assert!(!rep2.orphan_objects.is_empty());

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn spool_stream_enforces_limit_and_cleans_temp_file() {
    let dir = std::env::temp_dir().join(format!("cms-spool-test-{}", uuid::Uuid::new_v4().simple()));
    tokio::fs::create_dir_all(&dir).await.unwrap();
    let chunks: Vec<Result<Bytes, String>> = vec![Ok(Bytes::from(vec![b'a'; 1024])), Ok(Bytes::from(vec![b'b'; 1024]))];
    let s = stream::iter(chunks);
    let res = cms_storage::spool_stream_to_staging(&dir, "big.xlsx", s, 1500).await;
    assert!(res.is_err());
    assert!(res.unwrap_err().starts_with("__LIMIT_EXCEEDED__:"));
    // .staging 下应无残留
    let mut entries = tokio::fs::read_dir(dir.join(".staging")).await.unwrap();
    assert!(entries.next_entry().await.unwrap().is_none());
    let _ = tokio::fs::remove_dir_all(&dir).await;
    let _ = hash_local_file;
}

#[tokio::test]
async fn pg_prisma_migration_bridge_and_seed_if_env_set() {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
        return; // 未提供隔离 PG 时跳过（CI server job 会设置）
    };
    let pool = sqlx::postgres::PgPool::connect(&url).await.unwrap();
    cms_storage::migrate::migrate_postgres(&pool).await.unwrap();
    // 再跑一次：applied_now 必须为 0（0 重跑）
    let report = cms_storage::migrate::migrate_postgres(&pool).await.unwrap();
    assert_eq!(report.applied_now.len(), 0, "第二次 migrate 不应重跑任何迁移");
    assert_eq!(report.skipped_existing, report.total_known);

    seed_postgres(&pool).await.unwrap();
    let dt: i64 = sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "DictType""#).fetch_one(&pool).await.unwrap();
    assert!(dt >= 36);
    // 幂等 Seed
    seed_postgres(&pool).await.unwrap();
}

#[tokio::test]
async fn reconcile_pending_deletes_staging_file_in_sqlite() {
    let dir = std::env::temp_dir().join(format!("cms-reconcile-{}", uuid::Uuid::new_v4()));
    let storage = LocalFsStorage::new(&dir);
    storage.ensure_ready().await.unwrap();

    let src = dir.join("src.bin");
    tokio::fs::write(&src, b"pending-data").await.unwrap();
    let staged = storage.stage_from_file(".staging/old-1.bin", &src).await.unwrap();
    assert!(storage.size(&staged.staging_key).await.unwrap().is_some());

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlx::query(
        r#"CREATE TABLE cms_attachment_blobs (
            id TEXT PRIMARY KEY,
            storage_key TEXT UNIQUE NOT NULL,
            staging_key TEXT,
            driver TEXT NOT NULL,
            size_bytes INTEGER NOT NULL,
            sha256 TEXT NOT NULL,
            status TEXT NOT NULL,
            project_id TEXT,
            uploader_id TEXT,
            idempotency_key TEXT,
            original_name TEXT,
            mime_declared TEXT,
            committed_at INTEGER,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        )"#,
    )
    .execute(&pool)
    .await
    .unwrap();

    let meta = MetaDb::Sqlite(pool.clone());
    meta.insert_pending(
        "id-1",
        "files/final-1.bin",
        &staged.staging_key,
        "local",
        staged.size,
        &staged.sha256,
        None,
        None,
        None,
        Some("src.bin"),
        None,
    )
    .await
    .unwrap();
    // 使记录过期（updated_at = 0）
    sqlx::query("UPDATE cms_attachment_blobs SET updated_at = 0 WHERE id = 'id-1'")
        .execute(&pool)
        .await
        .unwrap();

    let fixed = meta.reconcile_pending(&storage, 60).await.unwrap();
    assert_eq!(fixed, 0);
    // DB 记录和暂存文件都必须被清理
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cms_attachment_blobs WHERE id = 'id-1'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
    assert!(storage.size(&staged.staging_key).await.unwrap().is_none());

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn mark_restored_committed_updates_size_and_sha_on_existing_committed_row() {
    let dir = std::env::temp_dir().join(format!("cms-restore-upd-{}", uuid::Uuid::new_v4()));
    let storage = LocalFsStorage::new(&dir);
    storage.ensure_ready().await.unwrap();

    let src = dir.join("new.bin");
    tokio::fs::write(&src, b"new-content-12345").await.unwrap();
    let staged = storage.stage_from_file(".staging/r1.bin", &src).await.unwrap();
    storage.promote(&staged.staging_key, "p/1/a.bin").await.unwrap();

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlx::query(
        r#"CREATE TABLE cms_attachment_blobs (
            id TEXT PRIMARY KEY,
            storage_key TEXT UNIQUE NOT NULL,
            staging_key TEXT,
            driver TEXT NOT NULL,
            size_bytes INTEGER NOT NULL,
            sha256 TEXT NOT NULL,
            status TEXT NOT NULL,
            project_id TEXT,
            uploader_id TEXT,
            idempotency_key TEXT,
            original_name TEXT,
            mime_declared TEXT,
            committed_at INTEGER,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        )"#,
    )
    .execute(&pool)
    .await
    .unwrap();

    let meta = MetaDb::Sqlite(pool);
    meta.insert_pending("old-id", "p/1/a.bin", ".staging/old.bin", "local", 3, "oldsha", None, None, None, None, None)
        .await
        .unwrap();
    meta.mark_committed("old-id").await.unwrap();
    meta.mark_restored_committed("p/1/a.bin", staged.size, &staged.sha256)
        .await
        .unwrap();

    let report = meta.verify(&storage, true).await.unwrap();
    assert!(report.missing.is_empty());
    assert!(report.size_mismatch.is_empty());
    assert!(report.checksum_mismatch.is_empty());

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn restore_attachments_rolls_back_on_partial_failure() {
    use sha2::{Digest, Sha256};

    let dir = std::env::temp_dir().join(format!("cms-restore-rb-{}", uuid::Uuid::new_v4()));
    let backup_dir = dir.join("backup");
    let att_dir = backup_dir.join("attachments/p/1");
    tokio::fs::create_dir_all(&att_dir).await.unwrap();
    let payload = b"first-attachment-bytes";
    tokio::fs::write(att_dir.join("ok.bin"), payload).await.unwrap();
    let sha1 = hex::encode(Sha256::digest(payload));

    let entries = vec![
        cms_storage::backup::BackupFileEntry {
            storage_key: "p/1/ok.bin".into(),
            size_bytes: payload.len() as u64,
            sha256: sha1,
        },
        cms_storage::backup::BackupFileEntry {
            storage_key: "p/1/missing.bin".into(),
            size_bytes: 10,
            sha256: "deadbeef".into(),
        },
    ];
    let list_sha = hex::encode(Sha256::digest(serde_json::to_vec(&entries).unwrap()));
    let manifest = cms_storage::backup::BackupManifest {
        version: 1,
        created_at: "2026-12-26T00:00:00Z".into(),
        db_file: "db-snapshot.json".into(),
        db_sha256: "00".into(),
        driver: "local".into(),
        attachments_manifest_sha256: list_sha,
        attachments_count: 2,
        attachments: entries,
    };
    tokio::fs::write(
        backup_dir.join("backup-manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .await
    .unwrap();

    let storage_root = dir.join("storage");
    let storage = LocalFsStorage::new(&storage_root);
    storage.ensure_ready().await.unwrap();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::query(
        r#"CREATE TABLE cms_attachment_blobs (
            id TEXT PRIMARY KEY,
            storage_key TEXT UNIQUE NOT NULL,
            staging_key TEXT,
            driver TEXT NOT NULL,
            size_bytes INTEGER NOT NULL,
            sha256 TEXT NOT NULL,
            status TEXT NOT NULL,
            project_id TEXT,
            uploader_id TEXT,
            idempotency_key TEXT,
            original_name TEXT,
            mime_declared TEXT,
            committed_at INTEGER,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        )"#,
    )
    .execute(&pool)
    .await
    .unwrap();

    let meta = MetaDb::Sqlite(pool.clone());
    let err = cms_storage::backup::restore_attachments(&backup_dir, &storage, &meta)
        .await
        .unwrap_err();
    assert!(err.contains("缺失附件文件"), "unexpected err: {}", err);

    // First attachment must have been rolled back from storage and metadata
    assert!(!storage_root.join("p/1/ok.bin").exists());
    let cnt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cms_attachment_blobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(cnt, 0);

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn restore_attachments_rejects_existing_committed_key_without_deleting_it() {
    use sha2::{Digest, Sha256};

    let dir = std::env::temp_dir().join(format!("cms_restore_existing_{}", uuid::Uuid::new_v4()));
    let backup_dir = dir.join("backup");
    let storage_root = dir.join("storage");
    tokio::fs::create_dir_all(backup_dir.join("attachments/p/1"))
        .await
        .unwrap();

    let payload = b"new backup bytes";
    let sha = hex::encode(Sha256::digest(payload));
    tokio::fs::write(backup_dir.join("attachments/p/1/exist.bin"), payload)
        .await
        .unwrap();

    let entries = vec![cms_storage::backup::BackupFileEntry {
        storage_key: "p/1/exist.bin".into(),
        size_bytes: payload.len() as u64,
        sha256: sha,
    }];
    let list_sha = hex::encode(Sha256::digest(serde_json::to_vec(&entries).unwrap()));
    let manifest = cms_storage::backup::BackupManifest {
        version: 1,
        created_at: "2026-12-26T00:00:00Z".into(),
        db_file: "db-snapshot.json".into(),
        db_sha256: "00".into(),
        driver: "local".into(),
        attachments_manifest_sha256: list_sha,
        attachments_count: 1,
        attachments: entries,
    };
    tokio::fs::write(
        backup_dir.join("backup-manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .await
    .unwrap();

    let storage = LocalFsStorage::new(&storage_root);
    storage.ensure_ready().await.unwrap();
    tokio::fs::create_dir_all(storage_root.join("p/1")).await.unwrap();
    tokio::fs::write(storage_root.join("p/1/exist.bin"), b"existing committed bytes")
        .await
        .unwrap();

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::query(
        r#"CREATE TABLE cms_attachment_blobs (
            id TEXT PRIMARY KEY,
            storage_key TEXT UNIQUE NOT NULL,
            staging_key TEXT,
            driver TEXT NOT NULL,
            size_bytes INTEGER NOT NULL,
            sha256 TEXT NOT NULL,
            status TEXT NOT NULL,
            project_id TEXT,
            uploader_id TEXT,
            idempotency_key TEXT,
            original_name TEXT,
            mime_declared TEXT,
            committed_at INTEGER,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        )"#,
    )
    .execute(&pool)
    .await
    .unwrap();

    let meta = MetaDb::Sqlite(pool);
    meta.insert_pending(
        "existing-row",
        "p/1/exist.bin",
        ".staging/existing",
        "local",
        24,
        "deadbeef",
        None,
        None,
        None,
        None,
        None,
    )
    .await
    .unwrap();
    meta.mark_committed("existing-row").await.unwrap();

    let err = cms_storage::backup::restore_attachments(&backup_dir, &storage, &meta)
        .await
        .unwrap_err();
    assert!(err.contains("拒绝覆盖"), "unexpected err: {}", err);
    assert!(storage_root.join("p/1/exist.bin").exists());
    assert_eq!(
        tokio::fs::read(storage_root.join("p/1/exist.bin"))
            .await
            .unwrap(),
        b"existing committed bytes"
    );

    let _ = tokio::fs::remove_dir_all(&dir).await;
}
