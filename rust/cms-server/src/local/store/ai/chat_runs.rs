use super::*;

impl LocalStore {

    // ---------- AiChatRun CRUD ----------

    pub async fn create_chat_run(
        &self,
        project_id: &str,
        created_by: Option<&str>,
        created_by_name: Option<&str>,
        question: &str,
    ) -> DomainResult<AiChatRun> {
        let id = Uuid::new_v4().to_string();
        let now = now_ms();
        sqlx::query(
            r#"INSERT INTO ai_chat_runs (
                id, project_id, created_by, created_by_name, question, status, event_count, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, 'pending', 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(project_id)
        .bind(created_by)
        .bind(created_by_name)
        .bind(question)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_chat_run_raw(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建 ChatRun 失败".into()))
    }

    pub async fn update_chat_run_running(&self, id: &str) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query(
            "UPDATE ai_chat_runs SET status = 'running', started_at = ?, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn update_chat_run_event_count(&self, id: &str, count: i64) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query("UPDATE ai_chat_runs SET event_count = ?, updated_at = ? WHERE id = ?")
            .bind(count)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_chat_run_done(
        &self,
        id: &str,
        answer_text: &str,
        accepted: Option<bool>,
        warnings: &[String],
        tool_trace: &[Value],
        discarded: &[String],
        report_id: Option<&str>,
        event_count: i64,
    ) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query(
            r#"UPDATE ai_chat_runs SET
                status = 'done',
                answer_text = ?,
                accepted = ?,
                warnings_json = ?,
                tool_trace_json = ?,
                discarded_json = ?,
                report_id = ?,
                event_count = ?,
                finished_at = ?,
                updated_at = ?
               WHERE id = ?"#,
        )
        .bind(answer_text)
        .bind(accepted.map(|b| if b { 1i64 } else { 0i64 }))
        .bind(serde_json::to_string(warnings).unwrap_or_else(|_| "[]".into()))
        .bind(serde_json::to_string(tool_trace).unwrap_or_else(|_| "[]".into()))
        .bind(serde_json::to_string(discarded).unwrap_or_else(|_| "[]".into()))
        .bind(report_id)
        .bind(event_count)
        .bind(now)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn update_chat_run_stopped(
        &self,
        id: &str,
        partial_answer: &str,
        event_count: i64,
    ) -> DomainResult<()> {
        let now = now_ms();
        let trimmed: String = partial_answer.chars().take(20_000).collect();
        sqlx::query(
            r#"UPDATE ai_chat_runs SET
                status = 'stopped',
                answer_text = ?,
                accepted = 0,
                event_count = ?,
                finished_at = ?,
                updated_at = ?
               WHERE id = ?"#,
        )
        .bind(trimmed)
        .bind(event_count)
        .bind(now)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn update_chat_run_failed(
        &self,
        id: &str,
        error: &str,
        event_count: i64,
    ) -> DomainResult<()> {
        let now = now_ms();
        sqlx::query(
            r#"UPDATE ai_chat_runs SET
                status = 'failed',
                error = ?,
                event_count = ?,
                finished_at = ?,
                updated_at = ?
               WHERE id = ?"#,
        )
        .bind(error)
        .bind(event_count)
        .bind(now)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn get_chat_run_raw(&self, id: &str) -> DomainResult<Option<AiChatRun>> {
        let row = sqlx::query(
            r#"SELECT id, project_id, created_by, created_by_name, question, status,
               answer_text, accepted, warnings_json, tool_trace_json, discarded_json,
               report_id, error, event_count, started_at, finished_at, created_at, updated_at
               FROM ai_chat_runs WHERE id = ?"#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;

        let Some(r) = row else { return Ok(None) };
        let parse_json = |col: &str| -> Option<Value> {
            r.try_get::<Option<String>, _>(col)
                .ok()
                .flatten()
                .and_then(|s| serde_json::from_str(&s).ok())
        };
        let accepted_i: Option<i64> = r.try_get("accepted").map_err(db_err)?;
        let started: Option<i64> = r.try_get("started_at").map_err(db_err)?;
        let finished: Option<i64> = r.try_get("finished_at").map_err(db_err)?;
        let created: i64 = r.try_get("created_at").map_err(db_err)?;
        let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
        Ok(Some(AiChatRun {
            id: r.try_get("id").map_err(db_err)?,
            project_id: r.try_get("project_id").map_err(db_err)?,
            created_by: r.try_get("created_by").map_err(db_err)?,
            created_by_name: r.try_get("created_by_name").map_err(db_err)?,
            question: r.try_get("question").map_err(db_err)?,
            status: r.try_get("status").map_err(db_err)?,
            answer_text: r.try_get("answer_text").map_err(db_err)?,
            accepted: accepted_i.map(|v| v != 0),
            warnings_json: parse_json("warnings_json"),
            tool_trace_json: parse_json("tool_trace_json"),
            discarded_json: parse_json("discarded_json"),
            report_id: r.try_get("report_id").map_err(db_err)?,
            error: r.try_get("error").map_err(db_err)?,
            event_count: r.try_get("event_count").map_err(db_err)?,
            started_at: started.map(fmt_ms),
            finished_at: finished.map(fmt_ms),
            created_at: fmt_ms(created),
            updated_at: fmt_ms(updated),
        }))
    }

}

impl AiChatRunRepo for LocalStore {
    async fn get_run(&self, id: &str, project_id: &str) -> DomainResult<Option<AiChatRun>> {
        let Some(run) = self.get_chat_run_raw(id).await? else {
            return Ok(None);
        };
        if run.project_id == project_id {
            Ok(Some(run))
        } else {
            Ok(None)
        }
    }
}