//! Prisma `_prisma_migrations` 桥接迁移器：已执行的迁移按 `migration.sql` 原始字节 SHA-256
//! 校验 checksum 后跳过（0 重跑），未执行的迁移按字典序在**单事务 + 单专用连接**内执行；CMS 自有增量迁移使用 `cms_` 前缀。

use sha2::{Digest, Sha256};
use sqlx::{Executor, PgConnection, PgPool, Row};

include!(concat!(env!("OUT_DIR"), "/embedded_migrations.rs"));

const LOCK_KEY: i64 = 912_202612;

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

async fn ensure_migrations_table(conn: &mut PgConnection) -> Result<(), String> {
    conn.execute(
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
    .await
    .map(|_| ())
    .map_err(|e| format!("创建 _prisma_migrations 表失败: {}", e))
}

/// 执行单个迁移脚本与迁移历史写入：包在同一显式事务内（ BEGIN ... COMMIT ），任一步失败全部回滚。
/// 前置条件：调用前已检查无 `CONCURRENTLY`（Prisma 与 cms_* 迁移均不使用 CONCURRENTLY）。
async fn execute_script_atomic(conn: &mut PgConnection, name: &str, sql: &str, checksum: &str) -> Result<(), String> {
    if sql.to_uppercase().contains("CONCURRENTLY") {
        return Err(format!("迁移 {} 包含 CONCURRENTLY 语句，不支持事务内自动执行，请人工处理", name));
    }
    sqlx::query("BEGIN")
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("开启迁移事务失败: {}", e))?;
    let script_res = sqlx::raw_sql(sql).execute(&mut *conn).await;
    if let Err(e) = script_res {
        let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
        return Err(format!("SQL 执行失败: {}", e));
    }
    let rec = sqlx::query(
        r#"INSERT INTO "_prisma_migrations" (id, checksum, finished_at, migration_name, started_at, applied_steps_count)
           VALUES ($1, $2, now(), $3, now(), 1)"#,
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(checksum)
    .bind(name)
    .execute(&mut *conn)
    .await;
    if let Err(e) = rec {
        let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
        return Err(format!("写入迁移记录失败: {}", e));
    }
    sqlx::query("COMMIT")
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("提交迁移事务失败: {}", e))?;
    Ok(())
}

pub async fn migrate_postgres(pool: &PgPool) -> Result<MigrateReport, String> {
    // 固定从池中获取一条专用连接：保证 advisory lock、迁移 SQL 与 unlock 都在同一个 session 上执行。
    let mut conn = pool.acquire().await.map_err(|e| format!("获取迁移专用连接失败: {}", e))?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(LOCK_KEY)
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("获取迁移咨询锁失败: {}", e))?;

    let res = migrate_postgres_inner(&mut conn).await;
    let unlock_res = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(LOCK_KEY)
        .execute(&mut *conn)
        .await;
    if let Err(e) = unlock_res {
        eprintln!("[cms-storage] 释放迁移咨询锁失败（连接将被丢弃回收）: {}", e);
        let _ = conn.close().await;
    }
    res
}

async fn migrate_postgres_inner(conn: &mut PgConnection) -> Result<MigrateReport, String> {
    ensure_migrations_table(conn).await?;

    let rows = sqlx::query(r#"SELECT migration_name, checksum, finished_at, rolled_back_at FROM "_prisma_migrations""#)
        .fetch_all(&mut *conn)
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
        } else if finished_at.is_none() && rolled_back_at.is_none() {
            // 与 Prisma migrate deploy 的 P3009 行为一致：检测到未完成迁移绝不盲目重跑
            return Err(format!(
                "检测到未完成的失败迁移记录 `{}`（finished_at IS NULL），已拒绝自动重跑。请先人工核查并标记 rolled_back 或清理后重试。",
                name
            ));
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

        execute_script_atomic(conn, name, sql, &checksum).await.map_err(|e| format!("迁移 {} 执行失败: {}", name, e))?;
        applied_now.push(name.to_string());
    }

    Ok(MigrateReport { applied_now, skipped_existing, total_known })
}
