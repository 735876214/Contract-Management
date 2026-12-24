use super::*;

impl LocalStore {

    // ---------- AiAnalyticsReport CRUD ----------

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_analytics_report(
        &self,
        report: &AiAnalyticsReport,
        period_from_ms: Option<i64>,
        period_to_ms: Option<i64>,
    ) -> DomainResult<AiAnalyticsReport> {
        let now = now_ms();
        let id = if report.id.is_empty() {
            Uuid::new_v4().to_string()
        } else {
            report.id.clone()
        };
        let dataset_keys_json = serde_json::to_string(&report.dataset_keys).unwrap_or_else(|_| "[]".into());
        let opt_json = |v: &Option<Value>| v.as_ref().map(|x| x.to_string());

        sqlx::query(
            r#"INSERT INTO ai_analytics_reports (
                id, project_id, created_by, created_by_name, title, raw_text,
                intent_json, scope_json, dataset_keys_json, facts_json, warnings_json,
                unknown_numbers_json, discarded_numbers_json, scope_mode, project_count,
                period_from, period_to, period_label, compare_mode, narrative, source,
                answer_mode, markdown, has_report, workbook_key, workbook_name,
                workbook_size, has_workbook, version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(&report.project_id)
        .bind(&report.created_by)
        .bind(&report.created_by_name)
        .bind(&report.title)
        .bind(&report.raw_text)
        .bind(opt_json(&report.intent_json))
        .bind(opt_json(&report.scope_json))
        .bind(&dataset_keys_json)
        .bind(opt_json(&report.facts_json))
        .bind(opt_json(&report.warnings_json))
        .bind(opt_json(&report.unknown_numbers_json))
        .bind(opt_json(&report.discarded_numbers_json))
        .bind(&report.scope_mode)
        .bind(report.project_count)
        .bind(period_from_ms)
        .bind(period_to_ms)
        .bind(&report.period_label)
        .bind(&report.compare_mode)
        .bind(if report.narrative { 1i64 } else { 0i64 })
        .bind(&report.source)
        .bind(&report.answer_mode)
        .bind(&report.markdown)
        .bind(if report.has_report { 1i64 } else { 0i64 })
        .bind(&report.workbook_key)
        .bind(&report.workbook_name)
        .bind(report.workbook_size)
        .bind(if report.has_workbook { 1i64 } else { 0i64 })
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_analytics_report(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建报告后读取失败".into()))
    }

    pub async fn attach_analytics_workbook(
        &self,
        id: &str,
        workbook_key: &str,
        workbook_name: &str,
        workbook_size: i64,
    ) -> DomainResult<AiAnalyticsReport> {
        let now = now_ms();
        let res = sqlx::query(
            r#"UPDATE ai_analytics_reports
               SET workbook_key = ?, workbook_name = ?, workbook_size = ?, has_workbook = 1,
                   version = version + 1, synced = 0, updated_at = ?
               WHERE id = ? AND deleted = 0"#,
        )
        .bind(workbook_key)
        .bind(workbook_name)
        .bind(workbook_size)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::NotFound("记录不存在".into()));
        }
        self.get_analytics_report(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("记录不存在".into()))
    }

    pub async fn get_analytics_report(&self, id: &str) -> DomainResult<Option<AiAnalyticsReport>> {
        let row = sqlx::query(
            r#"SELECT id, project_id, created_by, created_by_name, title, raw_text,
               intent_json, scope_json, dataset_keys_json, facts_json, warnings_json,
               unknown_numbers_json, discarded_numbers_json, scope_mode, project_count,
               period_from, period_to, period_label, compare_mode, narrative, source,
               answer_mode, markdown, has_report, workbook_key, workbook_name,
               workbook_size, has_workbook, version, created_at, updated_at
               FROM ai_analytics_reports WHERE id = ? AND deleted = 0"#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        match row {
            Some(r) => Ok(Some(row_to_analytics_report(&r)?)),
            None => Ok(None),
        }
    }

    pub async fn list_analytics_reports(
        &self,
        filter: &AiAnalyticsListFilter,
    ) -> DomainResult<(Vec<AiAnalyticsReportSummary>, i64)> {
        let mut count_qb =
            QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM ai_analytics_reports WHERE deleted = 0");
        let mut list_qb = QueryBuilder::<Sqlite>::new(
            r#"SELECT id, title, project_id, created_by, created_by_name, scope_mode,
               project_count, period_label, compare_mode, dataset_keys_json, has_report,
               has_workbook, narrative, source, answer_mode, created_at
               FROM ai_analytics_reports WHERE deleted = 0"#,
        );

        let apply_where = |qb: &mut QueryBuilder<Sqlite>| {
            if !filter.see_all {
                let uid = filter.created_by.as_deref().unwrap_or("");
                qb.push(" AND created_by = ");
                qb.push_bind(uid.to_string());
            }
            if let Some(pid) = filter.project_id.as_deref().filter(|s| !s.is_empty()) {
                qb.push(" AND project_id = ");
                qb.push_bind(pid.to_string());
            }
            if let Some(has) = filter.has.as_deref() {
                if has.eq_ignore_ascii_case("report") {
                    qb.push(" AND has_report = 1");
                } else if has.eq_ignore_ascii_case("workbook") {
                    qb.push(" AND has_workbook = 1");
                }
            }
            if let Some(am) = filter.answer_mode.as_deref() {
                if am.eq_ignore_ascii_case("report") || am.eq_ignore_ascii_case("chat") {
                    qb.push(" AND answer_mode = ");
                    qb.push_bind(am.to_ascii_lowercase());
                }
            }
            if let Some(kw) = filter.keyword.as_deref().filter(|s| !s.trim().is_empty()) {
                let pat = format!("%{}%", kw.trim());
                qb.push(" AND LOWER(title) LIKE LOWER(");
                qb.push_bind(pat);
                qb.push(")");
            }
            if let Some(from_ms) = filter.from_ms {
                qb.push(" AND created_at >= ");
                qb.push_bind(from_ms);
            }
            if let Some(to_ms) = filter.to_ms {
                qb.push(" AND created_at <= ");
                qb.push_bind(to_ms);
            }
        };

        apply_where(&mut count_qb);
        apply_where(&mut list_qb);

        let page = filter.page.max(1);
        let page_size = filter.page_size.clamp(1, 100);
        let offset = ((page - 1) * page_size) as i64;
        list_qb.push(" ORDER BY created_at DESC LIMIT ");
        list_qb.push_bind(page_size as i64);
        list_qb.push(" OFFSET ");
        list_qb.push_bind(offset);

        let total: i64 = count_qb
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let rows = list_qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut list = Vec::with_capacity(rows.len());
        for r in rows {
            let dk_raw: Option<String> = r.try_get("dataset_keys_json").map_err(db_err)?;
            let dataset_keys: Vec<String> = dk_raw
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            let created: i64 = r.try_get("created_at").map_err(db_err)?;
            list.push(AiAnalyticsReportSummary {
                id: r.try_get("id").map_err(db_err)?,
                title: r.try_get("title").map_err(db_err)?,
                project_id: r.try_get("project_id").map_err(db_err)?,
                created_by: r.try_get("created_by").map_err(db_err)?,
                created_by_name: r.try_get("created_by_name").map_err(db_err)?,
                scope_mode: r.try_get("scope_mode").map_err(db_err)?,
                project_count: r.try_get("project_count").map_err(db_err)?,
                period_label: r.try_get("period_label").map_err(db_err)?,
                compare_mode: r.try_get("compare_mode").map_err(db_err)?,
                dataset_keys,
                has_report: r.try_get::<i64, _>("has_report").map_err(db_err)? != 0,
                has_workbook: r.try_get::<i64, _>("has_workbook").map_err(db_err)? != 0,
                narrative: r.try_get::<i64, _>("narrative").map_err(db_err)? != 0,
                source: r.try_get("source").map_err(db_err)?,
                answer_mode: r.try_get("answer_mode").map_err(db_err)?,
                created_at: fmt_ms(created),
            });
        }
        Ok((list, total))
    }

    pub async fn delete_analytics_report(&self, id: &str) -> DomainResult<bool> {
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE ai_analytics_reports SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() > 0)
    }

}

impl AiAnalyticsRepo for LocalStore {
    async fn list_reports(
        &self,
        filter: &AiAnalyticsListFilter,
    ) -> DomainResult<(Vec<AiAnalyticsReportSummary>, i64)> {
        self.list_analytics_reports(filter).await
    }

    async fn get_report(&self, id: &str) -> DomainResult<Option<AiAnalyticsReport>> {
        self.get_analytics_report(id).await
    }

    async fn create_report(&self, report: &AiAnalyticsReport) -> DomainResult<AiAnalyticsReport> {
        self.insert_analytics_report(report, None, None).await
    }

    async fn delete_report(&self, id: &str) -> DomainResult<bool> {
        self.delete_analytics_report(id).await
    }
}