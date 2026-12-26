use super::*;

impl LocalStore {

    pub(super) async fn decorate_task(&self, task: ProcurementTask) -> DomainResult<Value> {
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage = task.stage;
        let stage_chain_json: Vec<Value> = chain
            .iter()
            .map(|(k, l, s)| json!({ "key": k, "label": l, "status": s }))
            .collect();
        let stage_view: Vec<&str> = chain
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let idx = i as i64;
                if idx < stage {
                    "done"
                } else if idx == stage {
                    "editing"
                } else {
                    "locked"
                }
            })
            .collect();
        let contract_stage_state = if task.status == "COMPLETED" {
            "done"
        } else if stage < chain.len() as i64 {
            "locked"
        } else {
            "editing"
        };

        let contract_rows = sqlx::query(
            "SELECT id, COALESCE(code, contract_code, '') AS code, name, status FROM contracts WHERE task_id = ? AND deleted = 0 ORDER BY created_at ASC",
        )
        .bind(&task.id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let contracts: Vec<Value> = contract_rows
            .into_iter()
            .map(|r| {
                json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "code": r.try_get::<String, _>("code").unwrap_or_default(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    "status": r.try_get::<Option<String>, _>("status").ok().flatten(),
                })
            })
            .collect();

        let mut val = serde_json::to_value(task).map_err(|e| DomainError::Internal(e.to_string()))?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert("stageChain".into(), Value::Array(stage_chain_json));
            obj.insert("stageView".into(), json!(stage_view));
            obj.insert("contractStageState".into(), json!(contract_stage_state));
            obj.insert("contracts".into(), Value::Array(contracts));
        }
        Ok(val)
    }

    pub async fn list_procurement_tasks(
        &self,
        project_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<Value>, i64)> {
        let page = query.get("page").and_then(|v| v.as_i64()).unwrap_or(1).max(1);
        let page_size = query
            .get("pageSize")
            .and_then(|v| v.as_i64())
            .unwrap_or(20)
            .clamp(1, 500);
        let offset = (page - 1) * page_size;
        let status = opt_str(query, &["status"]);
        let task_type = opt_str(query, &["type"]);
        let keyword = opt_str(query, &["keyword", "search"]).map(|s| format!("%{}%", s));
        let task_no = opt_str(query, &["taskNo"]).map(|s| format!("%{}%", s));
        let content = opt_str(query, &["content"]).map(|s| format!("%{}%", s));
        let pre_req = query
            .get("preMeetingRequired")
            .and_then(|v| v.as_str())
            .map(|s| s == "true");
        let module = opt_str(query, &["module"]);
        let module_status = opt_str(query, &["moduleStatus"]);
        let pub_from = parse_date_ms(query.get("publishedFrom"))?;
        let pub_to = parse_date_ms(query.get("publishedTo"))?;
        let meeting_from = parse_date_ms(query.get("meetingFrom"))?;
        let meeting_to = parse_date_ms(query.get("meetingTo"))?;
        let host = opt_str(query, &["host"]).map(|s| format!("%{}%", s));
        let proc_from = parse_date_ms(query.get("procTimeFrom"))?;
        let proc_to = parse_date_ms(query.get("procTimeTo"))?;
        let contact = opt_str(query, &["contact"]).map(|s| format!("%{}%", s));
        let open_from = parse_date_ms(query.get("openFrom"))?;
        let open_to = parse_date_ms(query.get("openTo"))?;
        let pricing_method = opt_str(query, &["pricingMethod"]);

        let mut conds = vec![
            "t.project_id = ?".to_string(),
            "t.deleted = 0".to_string(),
        ];
        // We'll build SQL with `sqlx::query` using dynamic typed bind queue:
        enum BindVal {
            Str(String),
            Int(i64),
        }
        let mut qbinds: Vec<BindVal> = vec![BindVal::Str(project_id.to_string())];

        if let Some(ref s) = status {
            conds.push("t.status = ?".to_string());
            qbinds.push(BindVal::Str(s.clone()));
        }
        if let Some(ref t) = task_type {
            conds.push("t.type = ?".to_string());
            qbinds.push(BindVal::Str(t.clone()));
        }
        if let Some(ref k) = keyword {
            conds.push("(t.task_no LIKE ? OR t.content LIKE ?)".to_string());
            qbinds.push(BindVal::Str(k.clone()));
            qbinds.push(BindVal::Str(k.clone()));
        }
        if let Some(ref tn) = task_no {
            conds.push("t.task_no LIKE ?".to_string());
            qbinds.push(BindVal::Str(tn.clone()));
        }
        if let Some(ref c) = content {
            conds.push("t.content LIKE ?".to_string());
            qbinds.push(BindVal::Str(c.clone()));
        }
        if pre_req == Some(true) {
            conds.push("t.pre_meeting_required = 1".to_string());
        }

        let mod_table: Option<&str> = match module.as_deref() {
            Some("FRAMEWORK_EXPLANATION") => {
                conds.push("(t.type = 'FRAMEWORK' AND t.stage >= 2)".to_string());
                Some("framework_explanations")
            }
            Some("PRE_MEETING") => {
                conds.push("(t.type = 'SINGLE' AND t.pre_meeting_required = 1 AND t.stage >= 1)".to_string());
                Some("pre_meeting_minutes")
            }
            Some("NOTICE") => {
                conds.push("(t.type = 'SINGLE' AND ((t.pre_meeting_required = 0 AND t.stage >= 1) OR (t.pre_meeting_required = 1 AND t.stage >= 2)))".to_string());
                Some("procurement_notices")
            }
            Some("DOCUMENT") => {
                conds.push("(t.type = 'SINGLE' AND ((t.pre_meeting_required = 0 AND t.stage >= 2) OR (t.pre_meeting_required = 1 AND t.stage >= 3)))".to_string());
                Some("procurement_documents")
            }
            Some("RESULT_REPORT") => {
                conds.push("(t.type = 'SINGLE' AND ((t.pre_meeting_required = 0 AND t.stage >= 3) OR (t.pre_meeting_required = 1 AND t.stage >= 4)))".to_string());
                Some("procurement_result_reports")
            }
            Some("PRICE_COMPARE") => {
                conds.push("((t.type = 'FRAMEWORK' AND t.stage >= 1) OR (t.type = 'SINGLE' AND ((t.pre_meeting_required = 0 AND t.stage >= 4) OR (t.pre_meeting_required = 1 AND t.stage >= 5))))".to_string());
                Some("procurement_price_compares")
            }
            _ => None,
        };

        if let Some(tbl) = mod_table {
            let mut sub_conds = vec!["m.task_id = t.id".to_string(), "m.deleted = 0".to_string()];
            let mut has_rec_filter = false;
            if let Some(pf) = pub_from {
                sub_conds.push("m.published_at >= ?".to_string());
                qbinds.push(BindVal::Int(pf));
                has_rec_filter = true;
            }
            if let Some(pt) = pub_to {
                sub_conds.push("m.published_at <= ?".to_string());
                qbinds.push(BindVal::Int(pt));
                has_rec_filter = true;
            }
            match module_status.as_deref() {
                Some("PUBLISHED") => {
                    sub_conds.push("m.published_at IS NOT NULL".to_string());
                    has_rec_filter = true;
                }
                Some("EDITING") => {
                    sub_conds.push("m.published_at IS NULL".to_string());
                    has_rec_filter = true;
                }
                _ => {}
            }
            match module.as_deref() {
                Some("PRE_MEETING") => {
                    if let Some(mf) = meeting_from {
                        sub_conds.push("m.meeting_time >= ?".to_string());
                        qbinds.push(BindVal::Int(mf));
                        has_rec_filter = true;
                    }
                    if let Some(mt) = meeting_to {
                        sub_conds.push("m.meeting_time <= ?".to_string());
                        qbinds.push(BindVal::Int(mt));
                        has_rec_filter = true;
                    }
                    if let Some(ref h) = host {
                        sub_conds.push("m.host LIKE ?".to_string());
                        qbinds.push(BindVal::Str(h.clone()));
                        has_rec_filter = true;
                    }
                }
                Some("NOTICE") => {
                    if let Some(pf) = proc_from {
                        sub_conds.push("m.procurement_time >= ?".to_string());
                        qbinds.push(BindVal::Int(pf));
                        has_rec_filter = true;
                    }
                    if let Some(pt) = proc_to {
                        sub_conds.push("m.procurement_time <= ?".to_string());
                        qbinds.push(BindVal::Int(pt));
                        has_rec_filter = true;
                    }
                    if let Some(ref ct) = contact {
                        sub_conds.push("m.contacts LIKE ?".to_string());
                        qbinds.push(BindVal::Str(ct.clone()));
                        has_rec_filter = true;
                    }
                }
                Some("DOCUMENT") => {
                    if let Some(pf) = proc_from {
                        sub_conds.push("m.procurement_time >= ?".to_string());
                        qbinds.push(BindVal::Int(pf));
                        has_rec_filter = true;
                    }
                    if let Some(pt) = proc_to {
                        sub_conds.push("m.procurement_time <= ?".to_string());
                        qbinds.push(BindVal::Int(pt));
                        has_rec_filter = true;
                    }
                }
                Some("RESULT_REPORT") => {
                    if let Some(of) = open_from {
                        sub_conds.push("m.open_time >= ?".to_string());
                        qbinds.push(BindVal::Int(of));
                        has_rec_filter = true;
                    }
                    if let Some(ot) = open_to {
                        sub_conds.push("m.open_time <= ?".to_string());
                        qbinds.push(BindVal::Int(ot));
                        has_rec_filter = true;
                    }
                }
                Some("PRICE_COMPARE") => {
                    if let Some(ref pm) = pricing_method {
                        sub_conds.push("m.pricing_method = ?".to_string());
                        qbinds.push(BindVal::Str(pm.clone()));
                        has_rec_filter = true;
                    }
                }
                _ => {}
            }
            if module_status.as_deref() == Some("UNFILLED") {
                conds.push(format!(
                    "NOT EXISTS (SELECT 1 FROM {} m WHERE m.task_id = t.id AND m.deleted = 0)",
                    tbl
                ));
                // Pop any non-UNFILLED binds pushed above if any — none should coexist with UNFILLED,
                // unless caller combined UNFILLED with record filters, which means empty:
                if has_rec_filter {
                    conds.push("1 = 0".to_string());
                }
            } else if has_rec_filter {
                conds.push(format!(
                    "EXISTS (SELECT 1 FROM {} m WHERE {})",
                    tbl,
                    sub_conds.join(" AND ")
                ));
            }
        }

        let where_sql = conds.join(" AND ");
        let count_sql = format!("SELECT COUNT(*) FROM procurement_tasks t WHERE {}", where_sql);
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql);
        for b in &qbinds {
            cq = match b {
                BindVal::Str(s) => cq.bind(s),
                BindVal::Int(i) => cq.bind(*i),
            };
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT t.* FROM procurement_tasks t WHERE {} ORDER BY t.created_at DESC, t.id DESC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql);
        for b in &qbinds {
            lq = match b {
                BindVal::Str(s) => lq.bind(s),
                BindVal::Int(i) => lq.bind(*i),
            };
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let tasks: Vec<_> = rows.iter().map(row_to_proc_task).collect();
        let mut total_yuan_by_task: std::collections::HashMap<String, f64> =
            std::collections::HashMap::new();
        let task_ids: Vec<String> = tasks.iter().map(|t| t.id.clone()).collect();
        for chunk in task_ids.chunks(500) {
            let mut qb = sqlx::QueryBuilder::new(
                "SELECT task_id, qty, plan_price FROM procurement_total_items WHERE deleted = 0 AND task_id IN (",
            );
            let mut sep = qb.separated(", ");
            for tid in chunk {
                sep.push_bind(tid);
            }
            sep.push_unseparated(")");
            let item_rows = qb.build().fetch_all(&self.pool).await.unwrap_or_default();
            for ir in item_rows {
                let tid: String = ir.try_get("task_id").unwrap_or_default();
                let q: Option<f64> = ir.try_get("qty").ok().flatten();
                let p: Option<f64> = ir.try_get("plan_price").ok().flatten();
                if let (Some(qv), Some(pv)) = (q, p) {
                    let add = calc_mul_decimal(&qv.to_string(), &pv.to_string(), 2).unwrap_or(0.0);
                    *total_yuan_by_task.entry(tid).or_insert(0.0) += add;
                }
            }
        }

        let mut list = Vec::with_capacity(tasks.len());
        for task in tasks {
            let tid = task.id.clone();
            let total_yuan = total_yuan_by_task.get(&tid).copied().unwrap_or(0.0);
            let est_wan = calc_round2(Some(total_yuan / 10_000.0));
            let mod_val = match module.as_deref() {
                Some("FRAMEWORK_EXPLANATION") => {
                    sqlx::query("SELECT published_at, reference_suppliers FROM framework_explanations WHERE task_id = ? AND deleted = 0")
                        .bind(&tid).fetch_optional(&self.pool).await.ok().flatten().map(|mr| json!({
                            "publishedAt": fmt_opt_ms(mr.try_get("published_at").ok().flatten()),
                            "referenceSuppliers": parse_json_or_empty(mr.try_get("reference_suppliers").ok().flatten(), json!([])),
                        }))
                }
                Some("PRE_MEETING") => {
                    sqlx::query("SELECT meeting_time, host, writer, published_at FROM pre_meeting_minutes WHERE task_id = ? AND deleted = 0")
                        .bind(&tid).fetch_optional(&self.pool).await.ok().flatten().map(|mr| json!({
                            "meetingTime": fmt_opt_ms(mr.try_get("meeting_time").ok().flatten()),
                            "host": mr.try_get::<Option<String>, _>("host").ok().flatten(),
                            "writer": mr.try_get::<Option<String>, _>("writer").ok().flatten(),
                            "publishedAt": fmt_opt_ms(mr.try_get("published_at").ok().flatten()),
                        }))
                }
                Some("NOTICE") => {
                    sqlx::query("SELECT procurement_no, procurement_time, contacts, contact_phones, published_at FROM procurement_notices WHERE task_id = ? AND deleted = 0")
                        .bind(&tid).fetch_optional(&self.pool).await.ok().flatten().map(|mr| json!({
                            "procurementNo": mr.try_get::<Option<String>, _>("procurement_no").ok().flatten(),
                            "procurementTime": fmt_opt_ms(mr.try_get("procurement_time").ok().flatten()),
                            "contacts": parse_json_or_empty(mr.try_get("contacts").ok().flatten(), json!([])),
                            "contactPhones": parse_json_or_empty(mr.try_get("contact_phones").ok().flatten(), json!([])),
                            "publishedAt": fmt_opt_ms(mr.try_get("published_at").ok().flatten()),
                        }))
                }
                Some("DOCUMENT") => {
                    sqlx::query("SELECT procurement_time, response_deposit, published_at FROM procurement_documents WHERE task_id = ? AND deleted = 0")
                        .bind(&tid).fetch_optional(&self.pool).await.ok().flatten().map(|mr| json!({
                            "procurementTime": fmt_opt_ms(mr.try_get("procurement_time").ok().flatten()),
                            "responseDeposit": mr.try_get::<Option<f64>, _>("response_deposit").ok().flatten(),
                            "publishedAt": fmt_opt_ms(mr.try_get("published_at").ok().flatten()),
                        }))
                }
                Some("RESULT_REPORT") => {
                    sqlx::query("SELECT open_time, unit_count, approved_count, candidates, published_at FROM procurement_result_reports WHERE task_id = ? AND deleted = 0")
                        .bind(&tid).fetch_optional(&self.pool).await.ok().flatten().map(|mr| json!({
                            "openTime": fmt_opt_ms(mr.try_get("open_time").ok().flatten()),
                            "unitCount": mr.try_get::<Option<i64>, _>("unit_count").ok().flatten(),
                            "approvedCount": mr.try_get::<Option<i64>, _>("approved_count").ok().flatten(),
                            "candidates": parse_json_or_empty(mr.try_get("candidates").ok().flatten(), json!([])),
                            "publishedAt": fmt_opt_ms(mr.try_get("published_at").ok().flatten()),
                        }))
                }
                Some("PRICE_COMPARE") => {
                    sqlx::query("SELECT pricing_method, published_at FROM procurement_price_compares WHERE task_id = ? AND deleted = 0")
                        .bind(&tid).fetch_optional(&self.pool).await.ok().flatten().map(|mr| json!({
                            "pricingMethod": mr.try_get::<Option<String>, _>("pricing_method").ok().flatten(),
                            "publishedAt": fmt_opt_ms(mr.try_get("published_at").ok().flatten()),
                        }))
                }
                _ => None,
            };

            let mut val = self.decorate_task(task).await?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert("estimatedAmountWan".into(), json!(est_wan));
                obj.insert("module".into(), mod_val.unwrap_or(Value::Null));
            }
            list.push(val);
        }
        Ok((list, total))
    }

    pub async fn get_procurement_task(&self, id: &str) -> DomainResult<Option<ProcurementTask>> {
        let row = sqlx::query("SELECT * FROM procurement_tasks WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(row.as_ref().map(row_to_proc_task))
    }

    pub async fn get_procurement_task_detail(&self, id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let mut val = self.decorate_task(task).await?;
        let total_list = self.get_procurement_total_list(id).await?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert("totalList".into(), total_list);
        }
        Ok(val)
    }

    pub(super) async fn fetch_validated_clause_content(
        &self,
        id: &str,
        expected_type: &str,
        slot_label: &str,
    ) -> DomainResult<String> {
        let row = sqlx::query("SELECT type, content FROM clauses WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::BadRequest("所选条款不存在，请刷新后重试".into()))?;
        let actual_type: String = row.try_get("type").unwrap_or_default();
        if !actual_type.eq_ignore_ascii_case(expected_type) {
            return Err(DomainError::BadRequest(format!(
                "条款类型与所选槽位不匹配（{} 需要 {}，实际为 {}）",
                slot_label, expected_type, actual_type
            )));
        }
        Ok(row.try_get("content").unwrap_or_default())
    }

    pub(super) async fn resolve_clause_snapshots(
        &self,
        input: &Value,
        existing: Option<&ProcurementTask>,
    ) -> DomainResult<(Option<String>, Option<String>, Option<String>)> {
        let tech_in = input.get("technicalClauseId").is_some();
        let qual_in = input.get("qualityClauseId").is_some();
        let pay_in = input.get("paymentClauseId").is_some();
        let acc_in = input.get("acceptanceClauseId").is_some();

        let tech_id = if tech_in {
            opt_str(input, &["technicalClauseId"])
        } else {
            existing.and_then(|e| e.technical_clause_id.clone())
        };
        let qual_id = if qual_in {
            opt_str(input, &["qualityClauseId"])
        } else {
            existing.and_then(|e| e.quality_clause_id.clone())
        };
        let pay_id = if pay_in {
            opt_str(input, &["paymentClauseId"])
        } else {
            existing.and_then(|e| e.payment_clause_id.clone())
        };
        let acc_id = if acc_in {
            opt_str(input, &["acceptanceClauseId"])
        } else {
            existing.and_then(|e| e.acceptance_clause_id.clone())
        };

        let tech = if let Some(ref id) = tech_id {
            if tech_in || qual_in {
                Some(self.fetch_validated_clause_content(id, "TECHNICAL", "技术条款").await?)
            } else {
                None
            }
        } else {
            None
        };
        let qual = if let Some(ref id) = qual_id {
            if tech_in || qual_in {
                Some(self.fetch_validated_clause_content(id, "QUALITY", "质量条款").await?)
            } else {
                None
            }
        } else {
            None
        };
        let pay = if pay_in {
            if let Some(ref id) = pay_id {
                Some(self.fetch_validated_clause_content(id, "PAYMENT", "付款条件").await?)
            } else {
                Some(String::new())
            }
        } else {
            None
        };
        let acc = if acc_in {
            if let Some(ref id) = acc_id {
                Some(self.fetch_validated_clause_content(id, "ACCEPTANCE", "验收方式").await?)
            } else {
                Some(String::new())
            }
        } else {
            None
        };

        let tech_quality = if tech_in || qual_in {
            let parts: Vec<String> = [tech, qual].into_iter().flatten().filter(|s| !s.is_empty()).collect();
            Some(parts.join("\n"))
        } else if input.get("techQuality").is_some() {
            Some(opt_str(input, &["techQuality"]).unwrap_or_default())
        } else {
            None
        };
        let payment_method = if pay_in {
            pay
        } else if input.get("paymentMethod").is_some() {
            Some(opt_str(input, &["paymentMethod"]).unwrap_or_default())
        } else {
            None
        };
        let acceptance_method = if acc_in {
            acc
        } else if input.get("acceptanceMethod").is_some() {
            Some(opt_str(input, &["acceptanceMethod"]).unwrap_or_default())
        } else {
            None
        };
        Ok((tech_quality, acceptance_method, payment_method))
    }

    pub(super) async fn next_task_no(&self, project_id: &str) -> String {
        let day = Utc::now().format("%Y%m%d").to_string();
        let prefix = format!("PROC-{}-", day);
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT task_no FROM procurement_tasks WHERE project_id = ? AND task_no LIKE ?",
        )
        .bind(project_id)
        .bind(format!("{}%", prefix))
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let max_seq = rows
            .iter()
            .filter_map(|no| no.strip_prefix(&prefix)?.parse::<i64>().ok())
            .max()
            .unwrap_or(0);
        format!("{}{:03}", prefix, max_seq + 1)
    }

    pub async fn create_procurement_task(
        &self,
        project_id: &str,
        input: &Value,
    ) -> DomainResult<Value> {
        let task_type = opt_str(input, &["type"])
            .ok_or_else(|| DomainError::BadRequest("无效的采购类型".into()))?;
        let _ = stage_chain(&task_type, false)?;
        let content = opt_str(input, &["content"])
            .ok_or_else(|| DomainError::BadRequest("采购内容不能为空".into()))?;
        let id = opt_str(input, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let task_no = opt_str(input, &["taskNo"]).unwrap_or(self.next_task_no(project_id).await);
        let (tech_quality, acceptance_method, payment_method) =
            self.resolve_clause_snapshots(input, None).await?;
        let pre_meeting = if task_type == "SINGLE"
            && input.get("preMeetingRequired").and_then(|v| v.as_bool()) == Some(true)
        {
            1_i64
        } else {
            0_i64
        };
        let now = now_ms();

        sqlx::query(
            r#"INSERT INTO procurement_tasks (
                id, project_id, task_no, type, content, purpose, status, stage, pre_meeting_required,
                total_list_id, procurement_category, tech_quality, acceptance_method, payment_method,
                technical_clause_id, quality_clause_id, payment_clause_id, acceptance_clause_id,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, 'NOT_STARTED', 0, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(project_id)
        .bind(&task_no)
        .bind(&task_type)
        .bind(&content)
        .bind(opt_str(input, &["purpose"]))
        .bind(pre_meeting)
        .bind(opt_str(input, &["totalListId"]))
        .bind(opt_str(input, &["procurementCategory"]))
        .bind(&tech_quality)
        .bind(&acceptance_method)
        .bind(&payment_method)
        .bind(opt_str(input, &["technicalClauseId"]))
        .bind(opt_str(input, &["qualityClauseId"]))
        .bind(opt_str(input, &["paymentClauseId"]))
        .bind(opt_str(input, &["acceptanceClauseId"]))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_procurement_task_detail(&id).await
    }

    pub async fn update_procurement_task(
        &self,
        id: &str,
        input: &Value,
    ) -> DomainResult<Value> {
        let existing = self
            .get_procurement_task(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if existing.status != "NOT_STARTED" && existing.status != "LIST_EDITING" {
            return Err(DomainError::BadRequest(
                "仅未发起或清单编制中的任务可修改基本信息".into(),
            ));
        }
        require_version(input, existing.version)?;
        let mut pre_meeting = if existing.pre_meeting_required { 1_i64 } else { 0_i64 };
        if let Some(pm_val) = input.get("preMeetingRequired").and_then(|v| v.as_bool()) {
            if existing.task_type != "SINGLE" {
                return Err(DomainError::BadRequest("仅单项采购可设置采前会要求".into()));
            }
            if existing.stage >= 1 {
                return Err(DomainError::BadRequest("总采购清单已发布，不可调整采前会要求".into()));
            }
            pre_meeting = if pm_val { 1 } else { 0 };
        }
        let (tq, am, pm) = self.resolve_clause_snapshots(input, Some(&existing)).await?;
        let now = now_ms();
        let res = sqlx::query(
            r#"UPDATE procurement_tasks SET
                content = ?, purpose = ?, procurement_category = ?, pre_meeting_required = ?,
                tech_quality = ?, acceptance_method = ?, payment_method = ?,
                technical_clause_id = ?, quality_clause_id = ?, payment_clause_id = ?, acceptance_clause_id = ?,
                version = version + 1, synced = 0, updated_at = ?
               WHERE id = ? AND version = ? AND deleted = 0"#,
        )
        .bind(opt_str(input, &["content"]).unwrap_or(existing.content))
        .bind(if input.get("purpose").is_some() { opt_str(input, &["purpose"]) } else { Some(existing.purpose) })
        .bind(if input.get("procurementCategory").is_some() { opt_str(input, &["procurementCategory"]) } else { existing.procurement_category })
        .bind(pre_meeting)
        .bind(tq.unwrap_or(existing.tech_quality))
        .bind(am.unwrap_or(existing.acceptance_method))
        .bind(pm.unwrap_or(existing.payment_method))
        .bind(if input.get("technicalClauseId").is_some() { opt_str(input, &["technicalClauseId"]) } else { existing.technical_clause_id })
        .bind(if input.get("qualityClauseId").is_some() { opt_str(input, &["qualityClauseId"]) } else { existing.quality_clause_id })
        .bind(if input.get("paymentClauseId").is_some() { opt_str(input, &["paymentClauseId"]) } else { existing.payment_clause_id })
        .bind(if input.get("acceptanceClauseId").is_some() { opt_str(input, &["acceptanceClauseId"]) } else { existing.acceptance_clause_id })
        .bind(now)
        .bind(id)
        .bind(existing.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被他人修改，请刷新后重试".into()));
        }

        self.get_procurement_task_detail(id).await
    }

}
