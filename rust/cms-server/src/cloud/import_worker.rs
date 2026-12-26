//! DB 队列驱动的异步批量导入执行器（对齐 NestJS `ImportTaskService` 语义）：
//! - `dedupeKey` 活跃状态去重；
//! - `(id, status, lockedAt)` CAS 领取防重复执行；
//! - 心跳刷新 `lockedAt` 与 `processedRows` 进度；
//! - `reapStaleTasks` 僵死任务回收（防误杀刚被接管的活任务）；
//! - 后台 tokio worker 池执行，完成/失败写状态、错误清单与站内通知。

use chrono::Utc;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

use crate::AppState;

pub const STATUS_PENDING: &str = "PENDING";
pub const STATUS_RUNNING: &str = "RUNNING";
pub const STATUS_SUCCESS: &str = "SUCCESS";
pub const STATUS_FAILED: &str = "FAILED";

pub type ImportExecutor = dyn Fn(ImportJobInput) -> futures_util::future::BoxFuture<'static, Result<ImportOutcome, String>> + Send + Sync;

pub struct ImportJobInput {
    pub task_id: String,
    pub rows: Vec<Value>,
    pub project_id: Option<String>,
    pub user_id: Option<String>,
    pub username: Option<String>,
}

pub struct ImportOutcome {
    pub created: usize,
    pub updated: usize,
    pub errors: Vec<Value>,
}

pub fn row_to_task(r: &sqlx::postgres::PgRow) -> Value {
    let fmt_ts = |k: &str| -> Value {
        match r.try_get::<Option<chrono::NaiveDateTime>, _>(k).ok().flatten() {
            Some(dt) => json!(dt.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()),
            None => Value::Null,
        }
    };
    json!({
        "id": r.get::<String, _>("id"),
        "module": r.get::<String, _>("module"),
        "moduleName": r.try_get::<Option<String>, _>("moduleName").unwrap_or(None),
        "fileName": r.try_get::<Option<String>, _>("fileName").unwrap_or(None),
        "totalRows": r.get::<i32, _>("totalRows"),
        "processedRows": r.get::<i32, _>("processedRows"),
        "successCount": r.get::<i32, _>("successCount"),
        "failCount": r.get::<i32, _>("failCount"),
        "status": r.get::<String, _>("status"),
        "errorFileUrl": r.try_get::<Option<String>, _>("errorFileUrl").unwrap_or(None),
        "message": r.try_get::<Option<String>, _>("message").unwrap_or(None),
        "projectId": r.try_get::<Option<String>, _>("projectId").unwrap_or(None),
        "userId": r.try_get::<Option<String>, _>("userId").unwrap_or(None),
        "username": r.try_get::<Option<String>, _>("username").unwrap_or(None),
        "startedAt": fmt_ts("startedAt"),
        "finishedAt": fmt_ts("finishedAt"),
        "createdAt": fmt_ts("createdAt"),
        "updatedAt": fmt_ts("updatedAt"),
        "dedupeKey": r.try_get::<Option<String>, _>("dedupeKey").unwrap_or(None),
        "lockedAt": fmt_ts("lockedAt"),
    })
}

#[derive(Clone)]
pub struct ImportQueue {
    pub pool: PgPool,
    pub executors: Arc<HashMap<String, Arc<ImportExecutor>>>,
    pub stale_timeout_ms: i64,
}

impl ImportQueue {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            executors: Arc::new(HashMap::new()),
            stale_timeout_ms: 5 * 60 * 1000,
        }
    }

    pub fn register_executor<F>(&mut self, module: &str, f: F)
    where
        F: Fn(ImportJobInput) -> futures_util::future::BoxFuture<'static, Result<ImportOutcome, String>> + Send + Sync + 'static,
    {
        Arc::get_mut(&mut self.executors).map(|m| m.insert(module.to_string(), Arc::new(f)));
    }

    /// 提交任务：若同一 `dedupeKey` 存在活跃任务（PENDING/RUNNING），直接复用原任务不重复排队。
    pub async fn submit(
        &self,
        module: &str,
        module_name: Option<&str>,
        file_name: Option<&str>,
        project_id: Option<&str>,
        user_id: Option<&str>,
        username: Option<&str>,
        total_rows: usize,
        dedupe_key: Option<&str>,
        rows_payload: Value,
    ) -> Result<Value, String> {
        let mut tx = self.pool.begin().await.map_err(|e| e.to_string())?;
        if let Some(dk) = dedupe_key {
            sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
                .bind(dk)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            let existing = sqlx::query(
                r#"SELECT * FROM "ImportTask" WHERE "dedupeKey" = $1 AND status IN ('PENDING', 'RUNNING') ORDER BY "createdAt" DESC LIMIT 1 FOR UPDATE"#,
            )
            .bind(dk)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
            if let Some(r) = existing {
                tx.commit().await.map_err(|e| e.to_string())?;
                return Ok(row_to_task(&r));
            }
        }

        let id = Uuid::new_v4().to_string();
        let now = Utc::now().naive_utc();
        // 暂存待处理行数据到 `cms_attachment_blobs` 之外的独立 staging 文件/表：这里将 payload 写入 UPLOAD_DIR/.staging/import-<id>.json
        let stage_dir = std::env::var("UPLOAD_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| std::path::PathBuf::from("./uploads")).join(".staging");
        tokio::fs::create_dir_all(&stage_dir).await.map_err(|e| e.to_string())?;
        let payload_file = stage_dir.join(format!("import-{}.json", id));
        tokio::fs::write(&payload_file, serde_json::to_vec(&rows_payload).unwrap_or_default()).await.map_err(|e| e.to_string())?;

        let insert_res = sqlx::query(
            r#"INSERT INTO "ImportTask" (id, module, "moduleName", "fileName", "totalRows", status, "projectId", "userId", username, "dedupeKey", "createdAt", "updatedAt")
               VALUES ($1,$2,$3,$4,$5,'PENDING',$6,$7,$8,$9,$10,$10) RETURNING *"#,
        )
        .bind(&id)
        .bind(module)
        .bind(module_name)
        .bind(file_name)
        .bind(total_rows as i32)
        .bind(project_id)
        .bind(user_id)
        .bind(username)
        .bind(dedupe_key)
        .bind(now)
        .fetch_one(&mut *tx)
        .await;
        let r = match insert_res {
            Ok(r) => r,
            Err(e) => {
                let _ = tokio::fs::remove_file(&payload_file).await;
                return Err(e.to_string());
            }
        };
        if let Err(e) = tx.commit().await {
            let _ = tokio::fs::remove_file(&payload_file).await;
            return Err(e.to_string());
        }
        Ok(row_to_task(&r))
    }

    /// CAS 领取任务：带 `(id, status='PENDING', lockedAt IS NULL)` 条件，只有更新成功的 worker 获得执行权。
    pub async fn claim(&self, task_id: &str) -> Result<bool, String> {
        let now = Utc::now().naive_utc();
        let res = sqlx::query(
            r#"UPDATE "ImportTask"
               SET status='RUNNING', "startedAt"=$2, "lockedAt"=$2, "updatedAt"=$2
               WHERE id=$1 AND status='PENDING' AND "lockedAt" IS NULL"#,
        )
        .bind(task_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        Ok(res.rows_affected() == 1)
    }

    pub async fn heartbeat(&self, task_id: &str, processed: i32) -> Result<(), String> {
        let now = Utc::now().naive_utc();
        sqlx::query(r#"UPDATE "ImportTask" SET "lockedAt"=$2, "processedRows"=$3, "updatedAt"=$2 WHERE id=$1 AND status='RUNNING'"#)
            .bind(task_id)
            .bind(now)
            .bind(processed)
            .execute(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn finish(&self, task_id: &str, status: &str, success: i32, fail: i32, message: &str) -> Result<(), String> {
        let now = Utc::now().naive_utc();
        sqlx::query(
            r#"UPDATE "ImportTask" SET status=$2, "successCount"=$3, "failCount"=$4, message=$5, "processedRows"=$3+$4, "finishedAt"=$6, "updatedAt"=$6 WHERE id=$1"#,
        )
        .bind(task_id)
        .bind(status)
        .bind(success)
        .bind(fail)
        .bind(message)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// 僵死回收：超过 `stale_timeout_ms` 未刷新 `lockedAt` 的任务标记 FAILED（带 `lockedAt` 快照条件防误杀活任务）。
    pub async fn reap_stale_tasks(&self) -> Result<u64, String> {
        let cutoff = Utc::now().naive_utc() - chrono::Duration::milliseconds(self.stale_timeout_ms);
        let now = Utc::now().naive_utc();
        let rows = sqlx::query(r#"SELECT id, status, "lockedAt" FROM "ImportTask" WHERE status IN ('PENDING','RUNNING') AND ("lockedAt" < $1 OR ("lockedAt" IS NULL AND "createdAt" < $1))"#)
            .bind(cutoff)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        let mut reaped = 0u64;
        for r in rows {
            let id: String = r.get("id");
            let old_status: String = r.get("status");
            let locked_at: Option<chrono::NaiveDateTime> = r.try_get("lockedAt").ok().flatten();
            let res = sqlx::query(
                r#"UPDATE "ImportTask" SET status='FAILED', message='任务执行超时或进程中断，已自动回收', "finishedAt"=$4, "updatedAt"=$4
                   WHERE id=$1 AND status=$2 AND ("lockedAt" IS NOT DISTINCT FROM $3)"#,
            )
            .bind(&id)
            .bind(&old_status)
            .bind(locked_at)
            .bind(now)
            .execute(&self.pool)
            .await;
            if let Ok(r) = res {
                reaped += r.rows_affected();
                if r.rows_affected() > 0 {
                    let stage_file = std::env::var("UPLOAD_DIR")
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(|_| std::path::PathBuf::from("./uploads"))
                        .join(".staging")
                        .join(format!("import-{}.json", id));
                    let _ = tokio::fs::remove_file(&stage_file).await;
                }
            }
        }
        Ok(reaped)
    }

    /// 领取并执行一个任务（后台 worker 调用）。payload 来自 `.staging/import-<id>.json`。
    pub async fn run_one(&self, task_id: &str, module: &str) -> Result<(), String> {
        if !self.claim(task_id).await? {
            return Ok(()); // 已被其他 worker 领取
        }
        let stage_dir = std::env::var("UPLOAD_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| std::path::PathBuf::from("./uploads")).join(".staging");
        let payload_file = stage_dir.join(format!("import-{}.json", task_id));
        let rows: Vec<Value> = match tokio::fs::read(&payload_file).await {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default(),
            Err(_) => Vec::new(),
        };

        let exec = self.executors.get(module).cloned();
        let total = rows.len() as i32;
        // 从 ImportTask 行恢复原任务的项目与用户归属上下文，防止执行器拿到 None 后跨项目写入
        let meta_row = sqlx::query(r#"SELECT "projectId", "userId", "username" FROM "ImportTask" WHERE id=$1"#)
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten();
        let ctx_pid: Option<String> = meta_row.as_ref().and_then(|r| r.try_get("projectId").ok().flatten());
        let ctx_uid: Option<String> = meta_row.as_ref().and_then(|r| r.try_get("userId").ok().flatten());
        let ctx_uname: Option<String> = meta_row.as_ref().and_then(|r| r.try_get("username").ok().flatten());

        let result = if let Some(exec) = exec {
            let job = ImportJobInput {
                task_id: task_id.into(),
                rows,
                project_id: ctx_pid,
                user_id: ctx_uid,
                username: ctx_uname,
            };
            exec(job).await
        } else {
            Err(format!("模块 {} 未注册异步导入执行器", module))
        };

        let _ = tokio::fs::remove_file(&payload_file).await;
        match result {
            Ok(out) => {
                let failed = out.errors.len() as i32;
                let status = if failed > 0 { STATUS_FAILED } else { STATUS_SUCCESS };
                let msg = if failed > 0 {
                    format!("导入完成：成功 {}，失败 {}", out.created + out.updated, failed)
                } else {
                    format!("导入完成：成功 {}", out.created + out.updated)
                };
                self.finish(task_id, status, (out.created + out.updated) as i32, failed, &msg).await?;
            }
            Err(e) => {
                self.finish(task_id, STATUS_FAILED, 0, total, &e).await?;
            }
        }
        Ok(())
    }

    pub fn spawn_background_dispatcher(self: Arc<Self>) {
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
            loop {
                interval.tick().await;
                let _ = self.reap_stale_tasks().await;
                // 领取并派发已注册执行器模块的 PENDING 任务（每次最多并发处理少量任务，防洪峰）
                let modules: Vec<String> = self.executors.keys().cloned().collect();
                if modules.is_empty() {
                    continue;
                }
                if let Ok(rows) = sqlx::query(r#"SELECT id, module FROM "ImportTask" WHERE status='PENDING' AND module = ANY($1) ORDER BY "createdAt" ASC LIMIT 4"#)
                    .bind(&modules)
                    .fetch_all(&self.pool)
                    .await
                {
                    for r in rows {
                        let id: String = r.get("id");
                        let module: String = r.get("module");
                        let me = Arc::clone(&self);
                        tokio::spawn(async move {
                            let _ = me.run_one(&id, &module).await;
                        });
                    }
                }
            }
        });
    }
}

pub fn router_pool(state: &AppState) -> Option<PgPool> {
    state.pool.clone()
}
