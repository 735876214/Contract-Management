//! Batch 5 (AI 家族) S3 同步适配器：`AiAnalyticsReportSyncAdapter`。

use crate::local::store::{fmt_ms, LocalStore};
use crate::local::sync::adapter::{BoxFuture, SyncEntityAdapter};
use cms_domain::entities::{AiAnalyticsReport, SyncEntityKind};
use cms_domain::{DomainError, DomainResult};
use cms_sync_core::{LocalSyncRecord, LocalSyncState, RemoteEntity};
use serde_json::Value;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

fn parse_opt_json(raw: Option<String>) -> Option<Value> {
    raw.and_then(|s| serde_json::from_str(&s).ok())
}

fn parse_vec_str(raw: Option<String>) -> Vec<String> {
    raw.and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub(crate) fn row_to_analytics_report(r: &SqliteRow) -> DomainResult<AiAnalyticsReport> {
    let db_err = |e: sqlx::Error| DomainError::Storage(e.to_string());
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    let period_from: Option<i64> = r.try_get("period_from").map_err(db_err)?;
    let period_to: Option<i64> = r.try_get("period_to").map_err(db_err)?;
    Ok(AiAnalyticsReport {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        created_by: r.try_get("created_by").map_err(db_err)?,
        created_by_name: r.try_get("created_by_name").map_err(db_err)?,
        title: r.try_get("title").map_err(db_err)?,
        raw_text: r.try_get("raw_text").map_err(db_err)?,
        intent_json: parse_opt_json(r.try_get("intent_json").map_err(db_err)?),
        scope_json: parse_opt_json(r.try_get("scope_json").map_err(db_err)?),
        dataset_keys: parse_vec_str(r.try_get("dataset_keys_json").map_err(db_err)?),
        facts_json: parse_opt_json(r.try_get("facts_json").map_err(db_err)?),
        warnings_json: parse_opt_json(r.try_get("warnings_json").map_err(db_err)?),
        unknown_numbers_json: parse_opt_json(r.try_get("unknown_numbers_json").map_err(db_err)?),
        discarded_numbers_json: parse_opt_json(r.try_get("discarded_numbers_json").map_err(db_err)?),
        scope_mode: r.try_get("scope_mode").map_err(db_err)?,
        project_count: r.try_get("project_count").map_err(db_err)?,
        period_from: period_from.map(fmt_ms),
        period_to: period_to.map(fmt_ms),
        period_label: r.try_get("period_label").map_err(db_err)?,
        compare_mode: r.try_get("compare_mode").map_err(db_err)?,
        narrative: r.try_get::<i64, _>("narrative").map_err(db_err)? != 0,
        source: r.try_get("source").map_err(db_err)?,
        answer_mode: r.try_get("answer_mode").map_err(db_err)?,
        markdown: r.try_get("markdown").map_err(db_err)?,
        has_report: r.try_get::<i64, _>("has_report").map_err(db_err)? != 0,
        workbook_key: r.try_get("workbook_key").map_err(db_err)?,
        workbook_name: r.try_get("workbook_name").map_err(db_err)?,
        workbook_size: r.try_get("workbook_size").map_err(db_err)?,
        has_workbook: r.try_get::<i64, _>("has_workbook").map_err(db_err)? != 0,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
    })
}

fn parse_ms_opt(v: Option<&Value>) -> Option<i64> {
    let s = v.and_then(|x| x.as_str())?;
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp_millis())
}

fn opt_json_str(v: Option<&Value>) -> Option<String> {
    v.filter(|x| !x.is_null()).map(|x| x.to_string())
}

pub struct AiAnalyticsReportSyncAdapter;

impl SyncEntityAdapter for AiAnalyticsReportSyncAdapter {
    fn entity_type(&self) -> &'static str {
        SyncEntityKind::AiAnalyticsReport.as_str()
    }

    fn manifest_count_key(&self) -> &'static str {
        "aiAnalyticsReports"
    }

    fn list_local<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<Vec<LocalSyncRecord>>> {
        Box::pin(async move {
            let rows = sqlx::query(
                r#"SELECT id, project_id, created_by, created_by_name, title, raw_text,
                   intent_json, scope_json, dataset_keys_json, facts_json, warnings_json,
                   unknown_numbers_json, discarded_numbers_json, scope_mode, project_count,
                   period_from, period_to, period_label, compare_mode, narrative, source,
                   answer_mode, markdown, has_report, workbook_key, workbook_name,
                   workbook_size, has_workbook, version, synced, deleted, created_at, updated_at
                   FROM ai_analytics_reports"#,
            )
            .fetch_all(&store.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;

            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let entity = row_to_analytics_report(&r)?;
                let id = entity.id.clone();
                let version = entity.version;
                let updated_at: i64 = r.try_get("updated_at").unwrap_or(0);
                let synced = r.try_get::<i64, _>("synced").unwrap_or(0) != 0;
                let deleted = r.try_get::<i64, _>("deleted").unwrap_or(0) != 0;
                let payload = serde_json::to_value(entity)
                    .map_err(|e| DomainError::Internal(e.to_string()))?;
                out.push(LocalSyncRecord {
                    entity_type: self.entity_type().into(),
                    id,
                    version,
                    updated_at,
                    synced,
                    deleted,
                    payload,
                });
            }
            Ok(out)
        })
    }

    fn local_state<'a>(
        &'a self,
        store: &'a LocalStore,
        id: &'a str,
    ) -> BoxFuture<'a, DomainResult<Option<LocalSyncState>>> {
        Box::pin(async move {
            let row = sqlx::query(
                "SELECT version, updated_at, synced FROM ai_analytics_reports WHERE id = ?",
            )
            .bind(id)
            .fetch_optional(&store.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
            Ok(row.map(|r| LocalSyncState {
                version: r.try_get("version").unwrap_or(0),
                updated_at: r.try_get("updated_at").unwrap_or(0),
                synced: r.try_get::<i64, _>("synced").unwrap_or(0) != 0,
            }))
        })
    }

    fn apply_remote<'a>(
        &'a self,
        store: &'a LocalStore,
        remote: &'a RemoteEntity,
    ) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            let p = &remote.payload;
            let deleted: i64 = if remote.deleted { 1 } else { 0 };
            let dataset_keys_json = p
                .get("datasetKeys")
                .map(|v| v.to_string())
                .unwrap_or_else(|| "[]".to_string());
            let created_ms = parse_ms_opt(p.get("createdAt")).unwrap_or(remote.updated_at);
            sqlx::query(
                r#"INSERT INTO ai_analytics_reports (
                    id, project_id, created_by, created_by_name, title, raw_text,
                    intent_json, scope_json, dataset_keys_json, facts_json, warnings_json,
                    unknown_numbers_json, discarded_numbers_json, scope_mode, project_count,
                    period_from, period_to, period_label, compare_mode, narrative, source,
                    answer_mode, markdown, has_report, workbook_key, workbook_name,
                    workbook_size, has_workbook, version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    project_id = excluded.project_id,
                    created_by = excluded.created_by,
                    created_by_name = excluded.created_by_name,
                    title = excluded.title,
                    raw_text = excluded.raw_text,
                    intent_json = excluded.intent_json,
                    scope_json = excluded.scope_json,
                    dataset_keys_json = excluded.dataset_keys_json,
                    facts_json = excluded.facts_json,
                    warnings_json = excluded.warnings_json,
                    unknown_numbers_json = excluded.unknown_numbers_json,
                    discarded_numbers_json = excluded.discarded_numbers_json,
                    scope_mode = excluded.scope_mode,
                    project_count = excluded.project_count,
                    period_from = excluded.period_from,
                    period_to = excluded.period_to,
                    period_label = excluded.period_label,
                    compare_mode = excluded.compare_mode,
                    narrative = excluded.narrative,
                    source = excluded.source,
                    answer_mode = excluded.answer_mode,
                    markdown = excluded.markdown,
                    has_report = excluded.has_report,
                    workbook_key = excluded.workbook_key,
                    workbook_name = excluded.workbook_name,
                    workbook_size = excluded.workbook_size,
                    has_workbook = excluded.has_workbook,
                    version = excluded.version,
                    synced = 1,
                    deleted = excluded.deleted,
                    updated_at = excluded.updated_at"#,
            )
            .bind(&remote.entity_id)
            .bind(
                p.get("projectId")
                    .and_then(|v| v.as_str())
                    .unwrap_or("local-default-project"),
            )
            .bind(p.get("createdBy").and_then(|v| v.as_str()))
            .bind(p.get("createdByName").and_then(|v| v.as_str()))
            .bind(
                p.get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("经营数据报告"),
            )
            .bind(p.get("rawText").and_then(|v| v.as_str()))
            .bind(opt_json_str(p.get("intentJson")))
            .bind(opt_json_str(p.get("scopeJson")))
            .bind(dataset_keys_json)
            .bind(opt_json_str(p.get("factsJson")))
            .bind(opt_json_str(p.get("warningsJson")))
            .bind(opt_json_str(p.get("unknownNumbersJson")))
            .bind(opt_json_str(p.get("discardedNumbersJson")))
            .bind(p.get("scopeMode").and_then(|v| v.as_str()))
            .bind(p.get("projectCount").and_then(|v| v.as_i64()).unwrap_or(0))
            .bind(parse_ms_opt(p.get("periodFrom")))
            .bind(parse_ms_opt(p.get("periodTo")))
            .bind(p.get("periodLabel").and_then(|v| v.as_str()))
            .bind(p.get("compareMode").and_then(|v| v.as_str()))
            .bind(if p.get("narrative").and_then(|v| v.as_bool()).unwrap_or(false) {
                1i64
            } else {
                0i64
            })
            .bind(p.get("source").and_then(|v| v.as_str()))
            .bind(
                p.get("answerMode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("report"),
            )
            .bind(p.get("markdown").and_then(|v| v.as_str()))
            .bind(if p.get("hasReport").and_then(|v| v.as_bool()).unwrap_or(false) {
                1i64
            } else {
                0i64
            })
            .bind(p.get("workbookKey").and_then(|v| v.as_str()))
            .bind(p.get("workbookName").and_then(|v| v.as_str()))
            .bind(p.get("workbookSize").and_then(|v| v.as_i64()))
            .bind(if p.get("hasWorkbook").and_then(|v| v.as_bool()).unwrap_or(false) {
                1i64
            } else {
                0i64
            })
            .bind(remote.version)
            .bind(deleted)
            .bind(created_ms)
            .bind(remote.updated_at)
            .execute(&store.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))?;
            Ok(())
        })
    }

    fn mark_synced<'a>(
        &'a self,
        store: &'a LocalStore,
        id: &'a str,
        new_version: i64,
    ) -> BoxFuture<'a, DomainResult<()>> {
        Box::pin(async move {
            sqlx::query("UPDATE ai_analytics_reports SET version = ?, synced = 1 WHERE id = ?")
                .bind(new_version)
                .bind(id)
                .execute(&store.pool)
                .await
                .map_err(|e| DomainError::Storage(e.to_string()))?;
            Ok(())
        })
    }

    fn count_active<'a>(&'a self, store: &'a LocalStore) -> BoxFuture<'a, DomainResult<i64>> {
        Box::pin(async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM ai_analytics_reports WHERE deleted = 0",
            )
            .fetch_one(&store.pool)
            .await
            .map_err(|e| DomainError::Storage(e.to_string()))
        })
    }
}
