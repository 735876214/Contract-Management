use super::*;

impl LocalStore {

    // ---------- EditClaim ----------

    pub(super) fn normalize_ttl_ms(ttl_ms: Option<i64>) -> i64 {
        let raw = ttl_ms.unwrap_or(5 * 60_000);
        raw.clamp(60_000, 60 * 60_000)
    }

    pub async fn acquire_claim(
        &self,
        project_id: &str,
        user_id: &str,
        username: Option<&str>,
        input: &Value,
    ) -> DomainResult<Value> {
        let entity_type = opt_str(input, &["entityType"])
            .ok_or_else(|| DomainError::BadRequest("entityType 不能为空".into()))?;
        let entity_id = opt_str(input, &["entityId"])
            .ok_or_else(|| DomainError::BadRequest("entityId 不能为空".into()))?;
        if !is_offline_entity(&entity_type) {
            return Err(DomainError::BadRequest(format!(
                "entityType「{}」不在离线可写白名单内",
                entity_type
            )));
        }
        let device_id = opt_str(input, &["deviceId"]);
        let ttl_ms = Self::normalize_ttl_ms(input.get("ttlMs").and_then(|v| v.as_i64()));
        let now = now_ms();

        let mut conn = self.pool.acquire().await.map_err(db_err)?;
        sqlx::query("BEGIN IMMEDIATE").execute(&mut *conn).await.map_err(db_err)?;

        let work: DomainResult<Value> = async {
            let existing = sqlx::query(
                "SELECT * FROM edit_claims WHERE entity_type = ? AND entity_id = ?",
            )
            .bind(&entity_type)
            .bind(&entity_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;

            let (holder_uid, expires_ms) = match &existing {
                Some(r) => (
                    r.try_get::<String, _>("holder_user_id").unwrap_or_default(),
                    r.try_get::<i64, _>("expires_at").unwrap_or(0),
                ),
                None => (String::new(), 0),
            };

            let state = off_claim_state(&holder_uid, expires_ms as f64, now as f64, user_id);
            if state == CLAIM_HELD {
                let holder_name = existing
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("holder_username").ok().flatten())
                    .unwrap_or(holder_uid);
                return Err(DomainError::Conflict(format!(
                    "该记录已被 {} 占用（到期 {}）",
                    holder_name,
                    fmt_ms(expires_ms)
                )));
            }

            let new_expires = off_claim_renew_expires_at(now as f64, ttl_ms as f64) as i64;
            let action = if let Some(r) = existing {
                let id: String = r.try_get("id").unwrap_or_default();
                let claimed_at: i64 = if state == CLAIM_OWNED {
                    r.try_get("claimed_at").unwrap_or(now)
                } else {
                    now
                };
                sqlx::query(
                    "UPDATE edit_claims SET project_id = ?, holder_user_id = ?, holder_username = ?, holder_device_id = ?, claimed_at = ?, last_heartbeat_at = ?, expires_at = ?, release_reason = NULL WHERE id = ?",
                )
                .bind(project_id)
                .bind(user_id)
                .bind(username)
                .bind(&device_id)
                .bind(claimed_at)
                .bind(now)
                .bind(new_expires)
                .bind(&id)
                .execute(&mut *conn)
                .await
                .map_err(db_err)?;
                if state == CLAIM_OWNED { "RENEWED" } else { "TAKEN_OVER" }
            } else {
                let id = Uuid::new_v4().simple().to_string();
                sqlx::query(
                    "INSERT INTO edit_claims (id, project_id, entity_type, entity_id, holder_user_id, holder_username, holder_device_id, claimed_at, last_heartbeat_at, expires_at, release_reason) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)",
                )
                .bind(&id)
                .bind(project_id)
                .bind(&entity_type)
                .bind(&entity_id)
                .bind(user_id)
                .bind(username)
                .bind(&device_id)
                .bind(now)
                .bind(now)
                .bind(new_expires)
                .execute(&mut *conn)
                .await
                .map_err(db_err)?;
                "CLAIMED"
            };

            let row = sqlx::query("SELECT * FROM edit_claims WHERE entity_type = ? AND entity_id = ?")
                .bind(&entity_type)
                .bind(&entity_id)
                .fetch_one(&mut *conn)
                .await
                .map_err(db_err)?;
            let claim = row_to_claim(&row);
            let mut val = serde_json::to_value(claim).map_err(|e| DomainError::Internal(e.to_string()))?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert("action".into(), json!(action));
            }
            Ok(val)
        }
        .await;

        match work {
            Ok(val) => {
                sqlx::query("COMMIT").execute(&mut *conn).await.map_err(db_err)?;
                Ok(val)
            }
            Err(e) => {
                let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                Err(e)
            }
        }
    }

    pub async fn heartbeat_claim(
        &self,
        user_id: &str,
        entity_type: &str,
        entity_id: &str,
        ttl_ms: Option<i64>,
    ) -> DomainResult<Value> {
        let now = now_ms();
        let mut conn = self.pool.acquire().await.map_err(db_err)?;
        sqlx::query("BEGIN IMMEDIATE").execute(&mut *conn).await.map_err(db_err)?;

        let work: DomainResult<Value> = async {
            let row = sqlx::query("SELECT * FROM edit_claims WHERE entity_type = ? AND entity_id = ?")
                .bind(entity_type)
                .bind(entity_id)
                .fetch_optional(&mut *conn)
                .await
                .map_err(db_err)?;
            let (holder_uid, expires_ms, id) = match row {
                Some(r) => (
                    r.try_get::<String, _>("holder_user_id").unwrap_or_default(),
                    r.try_get::<i64, _>("expires_at").unwrap_or(0),
                    r.try_get::<String, _>("id").unwrap_or_default(),
                ),
                None => return Err(DomainError::NotFound("占位锁不存在或已过期".into())),
            };
            let state = off_claim_state(&holder_uid, expires_ms as f64, now as f64, user_id);
            if state == CLAIM_FREE {
                return Err(DomainError::NotFound("占位锁不存在或已过期".into()));
            }
            if state == CLAIM_HELD {
                return Err(DomainError::Conflict("该记录被他人占用，不能续期".into()));
            }
            let ttl = Self::normalize_ttl_ms(ttl_ms);
            let new_expires = off_claim_renew_expires_at(now as f64, ttl as f64) as i64;
            let res = sqlx::query(
                "UPDATE edit_claims SET last_heartbeat_at = ?, expires_at = ? WHERE id = ? AND holder_user_id = ?",
            )
            .bind(now)
            .bind(new_expires)
            .bind(&id)
            .bind(user_id)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
            if res.rows_affected() == 0 {
                return Err(DomainError::Conflict("该记录已被他人接管，不能续期".into()));
            }
            let updated = sqlx::query("SELECT * FROM edit_claims WHERE id = ?")
                .bind(&id)
                .fetch_one(&mut *conn)
                .await
                .map_err(db_err)?;
            let mut val = serde_json::to_value(row_to_claim(&updated))
                .map_err(|e| DomainError::Internal(e.to_string()))?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert("action".into(), json!("RENEWED"));
            }
            Ok(val)
        }
        .await;

        match work {
            Ok(val) => {
                sqlx::query("COMMIT").execute(&mut *conn).await.map_err(db_err)?;
                Ok(val)
            }
            Err(e) => {
                let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                Err(e)
            }
        }
    }

    pub async fn release_claim(
        &self,
        user_id: &str,
        entity_type: &str,
        entity_id: &str,
        reason: Option<&str>,
    ) -> DomainResult<Value> {
        let now = now_ms();
        let mut conn = self.pool.acquire().await.map_err(db_err)?;
        sqlx::query("BEGIN IMMEDIATE").execute(&mut *conn).await.map_err(db_err)?;

        let work: DomainResult<Value> = async {
            let row = sqlx::query("SELECT * FROM edit_claims WHERE entity_type = ? AND entity_id = ?")
                .bind(entity_type)
                .bind(entity_id)
                .fetch_optional(&mut *conn)
                .await
                .map_err(db_err)?;
            let (holder_uid, expires_ms, id) = match row {
                Some(r) => (
                    r.try_get::<String, _>("holder_user_id").unwrap_or_default(),
                    r.try_get::<i64, _>("expires_at").unwrap_or(0),
                    r.try_get::<String, _>("id").unwrap_or_default(),
                ),
                None => return Err(DomainError::NotFound("占位锁不存在或已过期".into())),
            };
            let state = off_claim_state(&holder_uid, expires_ms as f64, now as f64, user_id);
            if state == CLAIM_FREE {
                return Err(DomainError::NotFound("占位锁不存在或已过期".into()));
            }
            if state == CLAIM_HELD {
                return Err(DomainError::Conflict("该记录被他人占用，不能释放".into()));
            }
            let r = match reason {
                Some("SAVED") => "SAVED",
                Some("KICKED") => "KICKED",
                _ => "CANCELLED",
            };
            let res = sqlx::query(
                "UPDATE edit_claims SET release_reason = ?, expires_at = 0 WHERE id = ? AND holder_user_id = ?",
            )
            .bind(r)
            .bind(&id)
            .bind(user_id)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
            if res.rows_affected() == 0 {
                return Err(DomainError::Conflict("该记录已被他人接管，不能释放".into()));
            }
            Ok(json!({ "id": id, "released": true, "releaseReason": r }))
        }
        .await;

        match work {
            Ok(val) => {
                sqlx::query("COMMIT").execute(&mut *conn).await.map_err(db_err)?;
                Ok(val)
            }
            Err(e) => {
                let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                Err(e)
            }
        }
    }

    pub async fn get_claim_state(
        &self,
        entity_type: &str,
        entity_id: &str,
    ) -> DomainResult<Option<EditClaim>> {
        let row = sqlx::query("SELECT * FROM edit_claims WHERE entity_type = ? AND entity_id = ?")
            .bind(entity_type)
            .bind(entity_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(row.as_ref().map(row_to_claim))
    }

    pub async fn list_my_claims(
        &self,
        project_id: &str,
        user_id: &str,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<EditClaim>, i64)> {
        let now = now_ms();
        let page = page.max(1) as i64;
        let page_size = page_size.clamp(1, 200) as i64;
        let offset = (page - 1) * page_size;
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM edit_claims WHERE project_id = ? AND holder_user_id = ? AND expires_at > ?",
        )
        .bind(project_id)
        .bind(user_id)
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        let rows = sqlx::query(
            "SELECT * FROM edit_claims WHERE project_id = ? AND holder_user_id = ? AND expires_at > ? ORDER BY last_heartbeat_at DESC LIMIT ? OFFSET ?",
        )
        .bind(project_id)
        .bind(user_id)
        .bind(now)
        .bind(page_size)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok((rows.iter().map(row_to_claim).collect(), total))
    }

    pub async fn purge_expired_claims(&self) -> DomainResult<Value> {
        let now = now_ms();
        let res = sqlx::query("DELETE FROM edit_claims WHERE expires_at <= ?")
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(json!({ "purged": res.rows_affected() }))
    }
}
