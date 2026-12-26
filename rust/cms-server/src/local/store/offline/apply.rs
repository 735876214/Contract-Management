use super::*;

impl LocalStore {

    pub(super) async fn upsert_conflict_chain_conn(
        conn: &mut SqliteConnection,
        project_id: &str,
        entity_type: &str,
        entity_id: &str,
        conflict_type: &str,
        intent_id: &str,
        mine: &Value,
        mine_user_id: &str,
        mine_username: Option<&str>,
        mine_client_at: i64,
        server_snapshot: &Value,
        server_version: Option<i64>,
        default_pick: i32,
    ) -> DomainResult<String> {
        let now = now_ms();
        let existing = sqlx::query(
            "SELECT id, current_round FROM conflict_chains WHERE project_id = ? AND entity_type = ? AND entity_id = ? AND status = 'OPEN'",
        )
        .bind(project_id)
        .bind(entity_type)
        .bind(entity_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)?;

        let snap_str = serde_json::to_string(server_snapshot).unwrap_or_else(|_| "{}".into());
        let (chain_id, round) = if let Some(ch) = existing {
            let cid: String = ch.try_get("id").unwrap_or_default();
            let cur: i64 = ch.try_get("current_round").unwrap_or(1);
            let next_round = off_next_round(cur as i32) as i64;
            sqlx::query(
                "UPDATE conflict_chains SET conflict_type = ?, current_round = ?, server_snapshot = ?, server_version = ?, default_pick = ?, updated_at = ? WHERE id = ?",
            )
            .bind(conflict_type)
            .bind(next_round)
            .bind(&snap_str)
            .bind(server_version)
            .bind(default_pick as i64)
            .bind(now)
            .bind(&cid)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
            (cid, next_round)
        } else {
            let cid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                r#"INSERT INTO conflict_chains (
                    id, project_id, entity_type, entity_id, status, conflict_type, current_round,
                    server_snapshot, server_version, default_pick, created_at, updated_at
                ) VALUES (?, ?, ?, ?, 'OPEN', ?, 1, ?, ?, ?, ?, ?)"#,
            )
            .bind(&cid)
            .bind(project_id)
            .bind(entity_type)
            .bind(entity_id)
            .bind(conflict_type)
            .bind(&snap_str)
            .bind(server_version)
            .bind(default_pick as i64)
            .bind(now)
            .bind(now)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
            (cid, 1_i64)
        };

        let eid = Uuid::new_v4().simple().to_string();
        let mine_str = serde_json::to_string(mine).unwrap_or_else(|_| "{}".into());
        sqlx::query(
            r#"INSERT INTO conflict_entries (
                id, chain_id, round, intent_id, mine, mine_user_id, mine_username,
                mine_client_at, theirs, created_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        )
        .bind(&eid)
        .bind(&chain_id)
        .bind(round)
        .bind(intent_id)
        .bind(&mine_str)
        .bind(mine_user_id)
        .bind(mine_username)
        .bind(mine_client_at)
        .bind(&snap_str)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;

        Ok(chain_id)
    }

    pub async fn apply_offline_intents(
        &self,
        project_id: &str,
        user_id: &str,
        username: Option<&str>,
        intents: &[Value],
    ) -> DomainResult<Value> {
        let mut results = Vec::new();
        let mut order = Vec::new();
        let mut groups: HashMap<String, Vec<Value>> = HashMap::new();

        for intent in intents {
            let gid = opt_str(intent, &["groupId"]).unwrap_or_default();
            if gid.is_empty() {
                results.push(
                    self.apply_single_intent(project_id, user_id, username, intent)
                        .await?,
                );
            } else {
                if !groups.contains_key(&gid) {
                    order.push(gid.clone());
                }
                groups.entry(gid).or_default().push(intent.clone());
            }
        }

        for gid in order {
            let items = groups.remove(&gid).unwrap_or_default();
            let mut group_res = self
                .apply_group_intents(project_id, user_id, username, &gid, &items)
                .await?;
            results.append(&mut group_res);
        }

        Ok(json!({ "results": results }))
    }

    pub(super) async fn apply_group_intents(
        &self,
        project_id: &str,
        user_id: &str,
        username: Option<&str>,
        group_id: &str,
        items: &[Value],
    ) -> DomainResult<Vec<Value>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let mut partial = Vec::with_capacity(items.len());
        let mut bad_idx: Option<usize> = None;

        for (i, item) in items.iter().enumerate() {
            match self
                .apply_single_intent_on_conn(&mut tx, project_id, user_id, username, item)
                .await
            {
                Ok(r) => {
                    let is_applied = r.get("status").and_then(|v| v.as_str()) == Some("APPLIED");
                    partial.push(r);
                    if !is_applied {
                        bad_idx = Some(i);
                        break;
                    }
                }
                Err(e) => {
                    partial.push(json!({
                        "idempotencyKey": opt_str(item, &["idempotencyKey"]).unwrap_or_default(),
                        "status": "REJECTED",
                        "errorCode": "APPLY_ERROR",
                        "message": e.to_string(),
                    }));
                    bad_idx = Some(i);
                    break;
                }
            }
        }

        let Some(bad) = bad_idx else {
            tx.commit().await.map_err(db_err)?;
            return Ok(partial
                .into_iter()
                .map(|mut r| {
                    if let Some(obj) = r.as_object_mut() {
                        obj.insert("groupId".into(), json!(group_id));
                        obj.insert("groupStatus".into(), json!("APPLIED"));
                    }
                    r
                })
                .collect());
        };

        // Genuine SQLite transaction rollback: undoes ALL earlier APPLIED writes & conflict/intent rows!
        tx.rollback().await.map_err(db_err)?;

        // Re-record the offending intent outside the rolled-back tx (e.g. creates ConflictChain)
        let bad_result = self
            .apply_single_intent(project_id, user_id, username, &items[bad])
            .await;

        let mut out = Vec::with_capacity(items.len());
        let now = now_ms();
        for (i, item) in items.iter().enumerate() {
            if i == bad {
                let mut r = match bad_result {
                    Ok(ref val) => val.clone(),
                    Err(ref e) => json!({
                        "idempotencyKey": opt_str(item, &["idempotencyKey"]).unwrap_or_default(),
                        "status": "REJECTED",
                        "errorCode": "APPLY_ERROR",
                        "message": e.to_string(),
                    }),
                };
                if let Some(obj) = r.as_object_mut() {
                    obj.insert("groupId".into(), json!(group_id));
                    obj.insert("groupStatus".into(), json!("ROLLED_BACK"));
                }
                out.push(r);
            } else {
                let idem = opt_str(item, &["idempotencyKey"]).unwrap_or_default();
                if !idem.is_empty() {
                    let cid = Uuid::new_v4().simple().to_string();
                    let client_at = parse_date_ms(item.get("clientAt"))
                        .ok()
                        .flatten()
                        .unwrap_or(now);
                    let _ = sqlx::query(
                        r#"INSERT OR IGNORE INTO change_intents (
                            id, device_id, user_id, username, project_id, entity_type, entity_id,
                            op, base_version, payload, client_at, clock_offset_ms, clock_skew_known,
                            received_at, idempotency_key, status, group_id, depends_on,
                            clock_suspicious, error_code, message, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, ?, ?, 'SUPERSEDED', ?, ?, 0, 'GROUP_ROLLED_BACK', '同组其它 intent 未通过，整组回滚', ?, ?)"#,
                    )
                    .bind(&cid)
                    .bind(opt_str(item, &["deviceId"]).unwrap_or_else(|| "desktop".into()))
                    .bind(user_id)
                    .bind(username)
                    .bind(project_id)
                    .bind(opt_str(item, &["entityType"]).unwrap_or_default())
                    .bind(opt_str(item, &["entityId"]).unwrap_or_default())
                    .bind(opt_str(item, &["op"]).unwrap_or_else(|| "UPDATE".into()))
                    .bind(item.get("baseVersion").and_then(|v| v.as_i64()))
                    .bind(serde_json::to_string(item.get("payload").unwrap_or(&json!({}))).unwrap_or_else(|_| "{}".into()))
                    .bind(client_at)
                    .bind(now)
                    .bind(&idem)
                    .bind(group_id)
                    .bind(opt_str(item, &["dependsOn"]))
                    .bind(now)
                    .bind(now)
                    .execute(&self.pool)
                    .await;
                }
                out.push(json!({
                    "idempotencyKey": idem,
                    "status": "SUPERSEDED",
                    "errorCode": "GROUP_ROLLED_BACK",
                    "groupId": group_id,
                    "groupStatus": "ROLLED_BACK",
                }));
            }
        }
        Ok(out)
    }

    pub(super) async fn apply_single_intent(
        &self,
        project_id: &str,
        user_id: &str,
        username: Option<&str>,
        intent: &Value,
    ) -> DomainResult<Value> {
        let idem = opt_str(intent, &["idempotencyKey"])
            .ok_or_else(|| DomainError::BadRequest("idempotencyKey 不能为空".into()))?;
        if let Some(prev) = sqlx::query(
            "SELECT id, status, conflict_id, result_version FROM change_intents WHERE idempotency_key = ?",
        )
        .bind(&idem)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        {
            let st: String = prev.try_get("status").unwrap_or_default();
            if st != "PENDING" {
                return Ok(json!({
                    "id": prev.try_get::<String, _>("id").unwrap_or_default(),
                    "idempotencyKey": idem,
                    "status": st,
                    "idempotent": true,
                    "resultVersion": prev.try_get::<Option<i64>, _>("result_version").ok().flatten(),
                    "conflictId": prev.try_get::<Option<String>, _>("conflict_id").ok().flatten(),
                }));
            }
        }

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let res = self
            .apply_single_intent_on_conn(&mut tx, project_id, user_id, username, intent)
            .await;
        match res {
            Ok(val) => {
                tx.commit().await.map_err(db_err)?;
                Ok(val)
            }
            Err(DomainError::Conflict(ref msg)) if msg == "__IDEM_CONTENTION__" => {
                let _ = tx.rollback().await;
                for _ in 0..25 {
                    if let Some(prev) = sqlx::query(
                        "SELECT id, status, conflict_id, result_version FROM change_intents WHERE idempotency_key = ?",
                    )
                    .bind(&idem)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(db_err)?
                    {
                        let st: String = prev.try_get("status").unwrap_or_default();
                        if st != "PENDING" {
                            return Ok(json!({
                                "id": prev.try_get::<String, _>("id").unwrap_or_default(),
                                "idempotencyKey": idem,
                                "status": st,
                                "idempotent": true,
                                "resultVersion": prev.try_get::<Option<i64>, _>("result_version").ok().flatten(),
                                "conflictId": prev.try_get::<Option<String>, _>("conflict_id").ok().flatten(),
                            }));
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(15)).await;
                }
                Err(DomainError::Conflict("并发幂等请求处理中，请稍后重试".into()))
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }

    pub(super) async fn apply_single_intent_on_conn(
        &self,
        conn: &mut SqliteConnection,
        project_id: &str,
        user_id: &str,
        username: Option<&str>,
        intent: &Value,
    ) -> DomainResult<Value> {
        let now = now_ms();
        let idem = opt_str(intent, &["idempotencyKey"])
            .ok_or_else(|| DomainError::BadRequest("idempotencyKey 不能为空".into()))?;
        let device_id = opt_str(intent, &["deviceId"]).unwrap_or_else(|| "desktop".into());
        let entity_type = opt_str(intent, &["entityType"])
            .ok_or_else(|| DomainError::BadRequest("entityType 不能为空".into()))?;
        let entity_id = opt_str(intent, &["entityId"])
            .ok_or_else(|| DomainError::BadRequest("entityId 不能为空".into()))?;
        let op = opt_str(intent, &["op"])
            .unwrap_or_else(|| "UPDATE".into())
            .to_ascii_uppercase();
        let base_version = intent.get("baseVersion").and_then(|v| v.as_i64());
        let payload = intent.get("payload").cloned().unwrap_or_else(|| json!({}));
        let client_at = parse_date_ms(intent.get("clientAt"))?.unwrap_or(now);
        let clock_offset_ms = intent
            .get("clockOffsetMs")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let clock_skew_known = intent
            .get("clockSkewKnown")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let group_id = opt_str(intent, &["groupId"]);
        let depends_on = opt_str(intent, &["dependsOn"]);

        if !is_offline_entity(&entity_type) {
            return Err(DomainError::BadRequest(format!(
                "entityType「{}」不在离线可写白名单内",
                entity_type
            )));
        }

        let intent_id = opt_str(intent, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        // First write in tx: reserve idempotencyKey atomically (acquires SQLite RESERVED lock cleanly)
        let reserve = sqlx::query(
            r#"INSERT OR IGNORE INTO change_intents (
                id, device_id, user_id, username, project_id, entity_type, entity_id,
                op, base_version, payload, client_at, clock_offset_ms, clock_skew_known,
                received_at, idempotency_key, status, group_id, depends_on,
                clock_suspicious, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'PENDING', ?, ?, 0, ?, ?)"#,
        )
        .bind(&intent_id)
        .bind(&device_id)
        .bind(user_id)
        .bind(username)
        .bind(project_id)
        .bind(&entity_type)
        .bind(&entity_id)
        .bind(&op)
        .bind(base_version)
        .bind(serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into()))
        .bind(client_at)
        .bind(clock_offset_ms)
        .bind(if clock_skew_known { 1_i64 } else { 0_i64 })
        .bind(now)
        .bind(&idem)
        .bind(&group_id)
        .bind(&depends_on)
        .bind(now)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;

        if reserve.rows_affected() == 0 {
            if let Some(prev) = sqlx::query(
                "SELECT id, status, conflict_id, result_version FROM change_intents WHERE idempotency_key = ?",
            )
            .bind(&idem)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?
            {
                let st: String = prev.try_get("status").unwrap_or_default();
                if st != "PENDING" {
                    return Ok(json!({
                        "id": prev.try_get::<String, _>("id").unwrap_or_default(),
                        "idempotencyKey": idem,
                        "status": st,
                        "idempotent": true,
                        "resultVersion": prev.try_get::<Option<i64>, _>("result_version").ok().flatten(),
                        "conflictId": prev.try_get::<Option<String>, _>("conflict_id").ok().flatten(),
                    }));
                }
            }
            return Err(DomainError::Conflict("__IDEM_CONTENTION__".into()));
        }

        // 2. dependsOn check
        if let Some(ref dep) = depends_on {
            let dep_st: Option<String> = sqlx::query_scalar(
                "SELECT status FROM change_intents WHERE id = ? OR idempotency_key = ?",
            )
            .bind(dep)
            .bind(dep)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
            if dep_st.as_deref() != Some("APPLIED") {
                sqlx::query(
                    "UPDATE change_intents SET status = 'SUPERSEDED', error_code = 'DEPENDENCY_FAILED', message = '前置变更未成功应用', updated_at = ? WHERE id = ?",
                )
                .bind(now)
                .bind(&intent_id)
                .execute(&mut *conn)
                .await
                .map_err(db_err)?;
                return Ok(json!({
                    "id": intent_id,
                    "idempotencyKey": idem,
                    "status": "SUPERSEDED",
                    "errorCode": "DEPENDENCY_FAILED",
                    "message": "前置变更未成功应用",
                }));
            }
        }

        // 3. Clock skew & monotonicity check
        let prev_client_at: Option<i64> = sqlx::query_scalar(
            "SELECT MAX(client_at) FROM change_intents WHERE device_id = ? AND id <> ?",
        )
        .bind(&device_id)
        .bind(&intent_id)
        .fetch_one(&mut *conn)
        .await
        .ok()
        .flatten();
        let monotonic_ok = prev_client_at
            .map(|p| off_clock_monotonic(p as f64, client_at as f64))
            .unwrap_or(true);
        let clock_suspicious = !clock_skew_known
            || !monotonic_ok
            || off_clock_suspicious(client_at as f64, clock_offset_ms as f64, now as f64, 0.0);

        // 4. Judge state vs server
        let snap = Self::fetch_offline_entity_snapshot_conn(conn, &entity_type, &entity_id, project_id).await;
        let mut is_archived = snap.as_ref().map(|(_, _, _, arch)| *arch).unwrap_or(false);
        let linked_cid = opt_str(&payload, &["contractId", "materialContractId", "nextContractId"]);
        if !is_archived && linked_cid.is_some() {
            if Self::is_contract_archived_conn(conn, linked_cid.as_deref()).await {
                is_archived = true;
            }
        }
        let judge = if is_archived {
            -99
        } else if op == "CREATE" {
            off_judge_create(snap.is_some())
        } else {
            let server_ver = snap.as_ref().map(|(_, v, _, _)| *v as f64);
            let base_ver = base_version.map(|v| v as f64);
            off_judge(server_ver, base_ver, snap.is_some())
        };

        if judge != JUDGE_OK {
            let conflict_type = if is_archived {
                "ARCHIVED"
            } else if snap.is_none() && op != "CREATE" {
                "CONCURRENT_DELETE"
            } else {
                "VERSION_MISMATCH"
            };
            let (server_snap, server_ver, server_upd) = match snap {
                Some((s, v, u, _)) => (s, Some(v), u),
                None => (json!({}), None, now),
            };
            let default_pick = if is_archived || clock_suspicious {
                PICK_MANUAL
            } else {
                off_pick_default(client_at as f64, server_upd as f64)
            };
            let chain_id = Self::upsert_conflict_chain_conn(
                conn,
                project_id,
                &entity_type,
                &entity_id,
                conflict_type,
                &intent_id,
                &payload,
                user_id,
                username,
                client_at,
                &server_snap,
                server_ver,
                default_pick,
            )
            .await?;

            sqlx::query(
                "UPDATE change_intents SET status = 'CONFLICT', conflict_id = ?, clock_suspicious = ?, error_code = ?, message = ?, updated_at = ? WHERE id = ?",
            )
            .bind(&chain_id)
            .bind(if clock_suspicious { 1_i64 } else { 0_i64 })
            .bind(conflict_type)
            .bind(format!("离线冲突: {}", conflict_type))
            .bind(now)
            .bind(&intent_id)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;

            return Ok(json!({
                "id": intent_id,
                "idempotencyKey": idem,
                "status": "CONFLICT",
                "conflictType": conflict_type,
                "conflictId": chain_id,
                "clockSuspicious": clock_suspicious,
                "defaultPick": default_pick,
            }));
        }

        match self
            .apply_offline_entity_mutation_conn(
                conn,
                project_id,
                user_id,
                &entity_type,
                &entity_id,
                &op,
                &payload,
            )
            .await
        {
            Ok(new_ver) => {
                sqlx::query(
                    "UPDATE change_intents SET status = 'APPLIED', result_version = ?, clock_suspicious = ?, updated_at = ? WHERE id = ?",
                )
                .bind(new_ver)
                .bind(if clock_suspicious { 1_i64 } else { 0_i64 })
                .bind(now)
                .bind(&intent_id)
                .execute(&mut *conn)
                .await
                .map_err(db_err)?;

                Ok(json!({
                    "id": intent_id,
                    "idempotencyKey": idem,
                    "status": "APPLIED",
                    "resultVersion": new_ver,
                    "clockSuspicious": clock_suspicious,
                }))
            }
            Err(e) => {
                let err_msg = e.to_string();
                sqlx::query(
                    "UPDATE change_intents SET status = 'REJECTED', clock_suspicious = ?, error_code = 'APPLY_ERROR', message = ?, updated_at = ? WHERE id = ?",
                )
                .bind(if clock_suspicious { 1_i64 } else { 0_i64 })
                .bind(&err_msg)
                .bind(now)
                .bind(&intent_id)
                .execute(&mut *conn)
                .await
                .map_err(db_err)?;
                Ok(json!({
                    "id": intent_id,
                    "idempotencyKey": idem,
                    "status": "REJECTED",
                    "errorCode": "APPLY_ERROR",
                    "message": err_msg,
                }))
            }
        }
    }

    pub(super) async fn load_conflict_entries(&self, chain_id: &str) -> DomainResult<Vec<ConflictEntry>> {
        let entry_rows = sqlx::query(
            r#"SELECT ce.*, ci.clock_suspicious, ci.clock_offset_ms, ci.clock_skew_known
               FROM conflict_entries ce
               LEFT JOIN change_intents ci ON ci.id = ce.intent_id
               WHERE ce.chain_id = ?
               ORDER BY ce.round ASC, ce.created_at ASC"#,
        )
        .bind(chain_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(entry_rows.iter().map(row_to_conflict_entry).collect())
    }

    pub async fn list_conflicts(
        &self,
        project_id: &str,
        status: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<ConflictChain>, i64)> {
        let page = page.max(1) as i64;
        let page_size = page_size.clamp(1, 200) as i64;
        let offset = (page - 1) * page_size;
        let mut conds = vec!["project_id = ?".to_string()];
        if status.is_some() {
            conds.push("status = ?".to_string());
        }
        let where_sql = conds.join(" AND ");

        let count_sql = format!("SELECT COUNT(*) FROM conflict_chains WHERE {}", where_sql);
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql).bind(project_id);
        if let Some(st) = status {
            cq = cq.bind(st);
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT * FROM conflict_chains WHERE {} ORDER BY updated_at DESC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql).bind(project_id);
        if let Some(st) = status {
            lq = lq.bind(st);
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let mut list = Vec::with_capacity(rows.len());
        for r in rows {
            let cid: String = r.try_get("id").unwrap_or_default();
            let entries = self.load_conflict_entries(&cid).await?;
            list.push(row_to_conflict_chain(&r, entries));
        }
        Ok((list, total))
    }

    pub async fn get_conflict(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Option<ConflictChain>> {
        let row = sqlx::query("SELECT * FROM conflict_chains WHERE id = ? AND project_id = ?")
            .bind(id)
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let entries = self.load_conflict_entries(id).await?;
        Ok(Some(row_to_conflict_chain(&r, entries)))
    }

    pub async fn resolve_conflict(
        &self,
        project_id: &str,
        id: &str,
        user_id: &str,
        decision: &str,
    ) -> DomainResult<ConflictChain> {
        let chain = self
            .get_conflict(project_id, id)
            .await?
            .ok_or_else(|| DomainError::NotFound("冲突记录不存在".into()))?;
        if chain.status != "OPEN" {
            return Err(DomainError::BadRequest("该冲突已解决，不可重复裁决".into()));
        }
        let res_upper = decision.trim().to_ascii_uppercase();
        if res_upper != "TAKE_MINE" && res_upper != "TAKE_THEIRS" {
            return Err(DomainError::BadRequest(
                "decision 仅支持 TAKE_MINE / TAKE_THEIRS".into(),
            ));
        }

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let now = now_ms();
        let upd = sqlx::query(
            "UPDATE conflict_chains SET status = 'RESOLVED', resolved_by = ?, resolved_at = ?, resolution = ?, updated_at = ? WHERE id = ? AND project_id = ? AND status = 'OPEN'",
        )
        .bind(user_id)
        .bind(now)
        .bind(&res_upper)
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if upd.rows_affected() == 0 {
            return Err(DomainError::BadRequest("该冲突已解决，不可重复裁决".into()));
        }

        if res_upper == "TAKE_MINE" {
            if let Some(latest_entry) = chain.entries.last() {
                let snap = Self::fetch_offline_entity_snapshot_conn(
                    &mut tx,
                    &chain.entity_type,
                    &chain.entity_id,
                    project_id,
                )
                .await;
                if let Some((_, cur_ver, _, is_arch)) = snap {
                    if is_arch {
                        return Err(DomainError::Conflict("关联合同已归档，无法采纳本地版本".into()));
                    }
                    if chain.server_version != Some(cur_ver) {
                        return Err(DomainError::Conflict(
                            "服务端数据在冲突期间已再次变更，请刷新后重新裁决".into(),
                        ));
                    }
                } else if chain.server_version.is_some() {
                    return Err(DomainError::Conflict(
                        "服务端数据已被删除，请刷新后重新裁决".into(),
                    ));
                }
                let op = if snap.is_some() { "UPDATE" } else { "CREATE" };
                self.apply_offline_entity_mutation_conn(
                    &mut tx,
                    project_id,
                    user_id,
                    &chain.entity_type,
                    &chain.entity_id,
                    op,
                    &latest_entry.mine,
                )
                .await?;
            }
        }

        tx.commit().await.map_err(db_err)?;

        self.get_conflict(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("读取冲突链失败".into()))
    }
}
