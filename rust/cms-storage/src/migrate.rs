//! Prisma `_prisma_migrations` 桥接迁移器：已执行的 57 个迁移按 `migration.sql` 原始字节 SHA-256
//! 校验 checksum 后跳过（0 重跑），未执行的迁移按字典序执行；CMS 自有增量迁移使用 `cms_` 前缀。

use sha2::{Digest, Sha256};
use sqlx::Row;
use sqlx::postgres::PgPool;

include!(concat!(env!("OUT_DIR"), "/embedded_migrations.rs"));

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateReport {
    pub applied_now: Vec<String>,
    pub skipped_existing: usize,
    pub total_known: usize,
}

pub fn sql_sha256_hex(sql: &str) -> String {
    hex::encode(Sha256::digest(sql.as_bytes()))
}

async fn ensure_migrations_table(pool: &PgPool) -> Result<(), String> {
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS "_prisma_migrations" (
            id varchar(36) NOT NULL PRIMARY KEY,
            checksum varchar(64) NOT NULL,
            finished_at timestamptz,
            migration_name varchar(255) NOT NULL,
            logs text,
            rolled_back_at timestamptz,
            started_at timestamptz NOT NULL DEFAULT now(),
            applied_steps_count integer NOT NULL DEFAULT 0
        )"#,
    )
    .execute(pool)
    .await
    .map_err(|e| format!("创建 _prisma_migrations 表失败: {}", e))?;
    Ok(())
}

/// 按单个 SQL 文件执行（兼容 Prisma 迁移文件内含多条语句、注释与字符串分号）。
/// PostgreSQL simple query 协议支持一次执行多语句字符串。
async fn execute_script(pool: &PgPool, sql: &str) -> Result<(), String> {
    sqlx::raw_sql(sql)
        .execute(pool)
        .await
        .map(|_| ())
        .map_err(|e| format!("SQL 执行失败: {}", e))
}

pub async fn migrate_postgres(pool: &PgPool) -> Result<MigrateReport, String> {
    ensure_migrations_table(pool).await?;

    // 迁移 advisory lock，防并发启动重复执行
    sqlx::query("SELECT pg_advisory_lock(912_202612)")
        .execute(pool)
        .await
        .map_err(|e| format!("获取迁移锁失败: {}", e))?;
    let res = migrate_postgres_inner(pool).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock(912_202612)").execute(pool).await;
    res
}

async fn migrate_postgres_inner(pool: &PgPool) -> Result<MigrateReport, String> {
    let rows = sqlx::query(r#"SELECT migration_name, checksum, finished_at, rolled_back_at FROM "_prisma_migrations""#)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("读取迁移历史失败: {}", e))?;

    let mut finished = std::collections::HashMap::new();
    for r in &rows {
        let name: String = r.get("migration_name");
        let checksum: String = r.get("checksum");
        let finished_at: Option<chrono::DateTime<chrono::Utc>> = r.try_get("finished_at").ok().flatten();
        let rolled_back_at: Option<chrono::DateTime<chrono::Utc>> = r.try_get("rolled_back_at").ok().flatten();
        if finished_at.is_some() && rolled_back_at.is_none() {
            finished.insert(name, checksum);
        }
    }

    let all: Vec<(&str, &str)> = PRISMA_MIGRATIONS.iter().copied().chain(CMS_MIGRATIONS.iter().copied()).collect();
    let total_known = all.len();
    let mut applied_now = Vec::new();
    let mut skipped_existing = 0usize;

    for (name, sql) in all {
        let checksum = sql_sha256_hex(sql);
        if let Some(old_sum) = finished.get(name) {
            if old_sum != &checksum {
                return Err(format!("迁移 checksum 不匹配: {}（数据库 {} vs 文件 {}）。拒绝继续迁移以保护存量数据。", name, old_sum, checksum));
            }
            skipped_existing += 1;
            continue;
        }

        execute_script(pool, sql).await.map_err(|e| format!("迁移 {} 执行失败: {}", name, e))?;
        sqlx::query(
            r#"INSERT INTO "_prisma_migrations" (id, checksum, finished_at, migration_name, started_at, applied_steps_count)
               VALUES ($1, $2, now(), $3, now(), 1)"#,
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&checksum)
        .bind(name)
        .execute(pool)
        .await
        .map_err(|e| format!("写入迁移记录 {} 失败: {}", name, e))?;
        applied_now.push(name.to_string());
    }

    Ok(MigrateReport { applied_now, skipped_existing, total_known })
}
