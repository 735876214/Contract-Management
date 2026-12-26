use super::*;

impl LocalStore {

    pub async fn get_task_contract_template(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let is_lease = task.procurement_category.as_deref() == Some("租赁");
        let cat = match task.task_type.as_str() {
            "EMERGENCY" => "EMERGENCY",
            "FRAMEWORK" => if is_lease { "LEASE_EXEC" } else { "PURCHASE_EXEC" },
            _ => if is_lease { "LEASE" } else { "PURCHASE" },
        };
        let row = sqlx::query(
            "SELECT * FROM contract_templates WHERE category_code = ? AND status = 1 AND deleted = 0 ORDER BY version DESC LIMIT 1",
        )
        .bind(cat)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(json!({
            "categoryCode": cat,
            "template": row.map(|r| crate::local::store::template::row_to_contract_template(&r, vec![])),
        }))
    }

    pub async fn get_result_report(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用成交报告模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let doc_idx = chain.iter().position(|(k, _, _)| *k == "DOCUMENT").unwrap_or(2) as i64;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "RESULT_REPORT").unwrap_or(3) as i64;
        let reached = task.stage >= stage_idx;
        let published = task.stage > stage_idx;
        let (status, status_label) = stage_status_fields(published);
        let row = sqlx::query(
            "SELECT * FROM procurement_result_reports WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let doc_val = sqlx::query("SELECT * FROM procurement_documents WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
            .map(|r| serde_json::to_value(row_to_document(&r)).unwrap_or(Value::Null));
        let notice_content: Option<String> = sqlx::query_scalar(
            "SELECT content FROM procurement_notices WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let estimated_yuan = self.stage_estimated_amount_yuan(task_id).await;
        let (suppliers, candidates, data) = if let Some(r) = row {
            let rr = row_to_result_report(&r);
            let s = rr.suppliers.clone();
            let c = rr.candidates.clone();
            (s, c, serde_json::to_value(rr).unwrap_or(Value::Null))
        } else {
            (json!([]), json!([]), Value::Null)
        };
        let content = notice_content.unwrap_or_else(|| task.content.clone());
        let doc_completed = task.stage > doc_idx;
        let task_val = self.decorate_task(task).await?;
        Ok(json!({
            "task": task_val,
            "stageIndex": stage_idx,
            "documentStageIndex": doc_idx,
            "documentCompleted": doc_completed,
            "reached": reached,
            "editable": reached && !published,
            "published": published,
            "status": status,
            "statusLabel": status_label,
            "content": content,
            "estimatedAmount": calc_round2(Some(estimated_yuan)),
            "document": doc_val,
            "suppliers": suppliers,
            "candidates": candidates,
            "data": data,
        }))
    }

    pub async fn save_result_report(&self, task_id: &str, input: &Value) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用成交报告模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "RESULT_REPORT").unwrap_or(3) as i64;
        if task.stage < stage_idx {
            return Err(DomainError::BadRequest("请先发布采购文件（采购文件已完成）后再编制成交报告".into()));
        }
        if let Some(ex_row) = sqlx::query("SELECT version FROM procurement_result_reports WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            check_opt_version(input, ex_row.try_get("version").unwrap_or(0))?;
        }
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        let open_time = parse_date_ms(input.get("openTime"))?;
        let dump = |k: &str| input.get(k).and_then(|v| serde_json::to_string(v).ok());

        sqlx::query(
            r#"INSERT INTO procurement_result_reports (
                id, project_id, task_id, unit_count, open_time, open_place, review_members,
                approved_count, participant_count, abstain_count, valid_file_count,
                suppliers, candidates, version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)
            ON CONFLICT(task_id) DO UPDATE SET
                unit_count = COALESCE(excluded.unit_count, procurement_result_reports.unit_count),
                open_time = COALESCE(excluded.open_time, procurement_result_reports.open_time),
                open_place = COALESCE(excluded.open_place, procurement_result_reports.open_place),
                review_members = COALESCE(excluded.review_members, procurement_result_reports.review_members),
                approved_count = COALESCE(excluded.approved_count, procurement_result_reports.approved_count),
                participant_count = COALESCE(excluded.participant_count, procurement_result_reports.participant_count),
                abstain_count = COALESCE(excluded.abstain_count, procurement_result_reports.abstain_count),
                valid_file_count = COALESCE(excluded.valid_file_count, procurement_result_reports.valid_file_count),
                suppliers = COALESCE(excluded.suppliers, procurement_result_reports.suppliers),
                candidates = COALESCE(excluded.candidates, procurement_result_reports.candidates),
                version = procurement_result_reports.version + 1,
                synced = 0,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&task.project_id)
        .bind(task_id)
        .bind(input.get("unitCount").and_then(|v| v.as_i64()))
        .bind(open_time)
        .bind(opt_str(input, &["openPlace"]))
        .bind(opt_str(input, &["reviewMembers"]))
        .bind(input.get("approvedCount").and_then(|v| v.as_i64()))
        .bind(input.get("participantCount").and_then(|v| v.as_i64()))
        .bind(input.get("abstainCount").and_then(|v| v.as_i64()))
        .bind(input.get("validFileCount").and_then(|v| v.as_i64()))
        .bind(dump("suppliers"))
        .bind(dump("candidates"))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        // Sync suppliers JSON into procurement_bidders if provided
        if let Some(sups) = input.get("suppliers").and_then(|v| v.as_array()) {
            self.sync_bidders_from_suppliers(&task.project_id, task_id, sups)
                .await?;
        }
        // Sync candidates (WON + finalPreTaxTotal) into procurement_bidders
        if let Some(cands) = input.get("candidates").and_then(|v| v.as_array()) {
            let mut won_names: std::collections::HashMap<String, Option<f64>> = std::collections::HashMap::new();
            for c in cands {
                if let Some(cname) = opt_str(c, &["name", "bidderName", "unitName"]) {
                    let price = c.get("finalPreTaxPrice")
                        .or_else(|| c.get("finalPreTaxTotal"))
                        .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| cms_calc::calc_num(s))));
                    won_names.insert(cname, price);
                }
            }
            let bidders = sqlx::query("SELECT id, bidder_name, status, passed_first FROM procurement_bidders WHERE task_id = ? AND deleted = 0")
                .bind(task_id)
                .fetch_all(&self.pool)
                .await
                .map_err(db_err)?;
            for b in bidders {
                let bid: String = b.try_get("id").unwrap_or_default();
                let bname: String = b.try_get("bidder_name").unwrap_or_default();
                let cur_st: Option<String> = b.try_get("status").ok().flatten();
                let passed_first: Option<String> = b.try_get("passed_first").ok().flatten();
                if let Some(price_opt) = won_names.get(&bname) {
                    sqlx::query("UPDATE procurement_bidders SET status = 'WON', final_pre_tax_total = COALESCE(?, final_pre_tax_total), version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
                        .bind(*price_opt)
                        .bind(now)
                        .bind(&bid)
                        .execute(&self.pool)
                        .await
                        .map_err(db_err)?;
                } else if cur_st.as_deref() == Some("WON") {
                    let not_won = bidder_status_when_not_won(passed_first.as_deref());
                    sqlx::query("UPDATE procurement_bidders SET status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
                        .bind(not_won)
                        .bind(now)
                        .bind(&bid)
                        .execute(&self.pool)
                        .await
                        .map_err(db_err)?;
                }
            }
        }

        let row = sqlx::query("SELECT * FROM procurement_result_reports WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::Internal("保存成交报告失败".into()))?;
        Ok(serde_json::to_value(row_to_result_report(&row)).unwrap_or(Value::Null))
    }

    pub(super) async fn sync_bidders_from_suppliers(
        &self,
        project_id: &str,
        task_id: &str,
        sups: &[Value],
    ) -> DomainResult<()> {
        let now = now_ms();
        for (idx, s) in sups.iter().enumerate() {
            let Some(name) = opt_str(s, &["bidderName", "name", "unitName"]) else {
                continue;
            };
            let sup_id: Option<String> = sqlx::query_scalar(
                "SELECT id FROM suppliers WHERE name = ? AND deleted = 0 LIMIT 1",
            )
            .bind(&name)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten();
            let bid = Uuid::new_v4().simple().to_string();
            let passed_first = opt_str(s, &["passedFirst"]);
            let status = bidder_status_when_not_won(passed_first.as_deref());
            sqlx::query(
                r#"INSERT INTO procurement_bidders (
                    id, project_id, task_id, supplier_id, bidder_name, seq,
                    deposit_paid, sealed, passed_first, first_pre_tax_total, first_tax,
                    second_pre_tax_total, second_tax, final_pre_tax_total, status,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?, 0, 0, 0, ?, ?)
                ON CONFLICT(task_id, bidder_name) DO UPDATE SET
                    supplier_id = COALESCE(excluded.supplier_id, procurement_bidders.supplier_id),
                    seq = excluded.seq,
                    deposit_paid = COALESCE(excluded.deposit_paid, procurement_bidders.deposit_paid),
                    sealed = COALESCE(excluded.sealed, procurement_bidders.sealed),
                    passed_first = COALESCE(excluded.passed_first, procurement_bidders.passed_first),
                    first_pre_tax_total = COALESCE(excluded.first_pre_tax_total, procurement_bidders.first_pre_tax_total),
                    first_tax = COALESCE(excluded.first_tax, procurement_bidders.first_tax),
                    second_pre_tax_total = COALESCE(excluded.second_pre_tax_total, procurement_bidders.second_pre_tax_total),
                    second_tax = COALESCE(excluded.second_tax, procurement_bidders.second_tax),
                    updated_at = excluded.updated_at"#,
            )
            .bind(&bid)
            .bind(project_id)
            .bind(task_id)
            .bind(sup_id)
            .bind(&name)
            .bind((idx + 1) as i64)
            .bind(opt_str(s, &["depositPaid"]))
            .bind(opt_str(s, &["sealed"]))
            .bind(&passed_first)
            .bind(num_from_val(s.get("firstPreTaxTotal")))
            .bind(num_from_val(s.get("firstTax")))
            .bind(num_from_val(s.get("secondPreTaxTotal")))
            .bind(num_from_val(s.get("secondTax")))
            .bind(status)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(())
    }

    pub fn result_report_template_xlsx(&self) -> DomainResult<Vec<u8>> {
        let headers = [
            "序号",
            "响应单位名称",
            "保证金是否缴纳",
            "密封是否完整",
            "是否通过第一轮",
            "第一轮不含税总额",
            "第一轮税金",
            "第二轮不含税总额",
            "第二轮税金",
        ];
        let sample = ["1", "某某供应商有限公司", "是", "是", "是", "100000", "13000", "98000", "12740"];
        crate::local::ooxml::write_xlsx(
            "响应单位情况汇总表",
            &headers,
            &[sample.iter().map(|s| s.to_string()).collect()],
        )
        .map_err(DomainError::Storage)
    }

    pub async fn import_result_report(
        &self,
        task_id: &str,
        bytes: &[u8],
        file_name: &str,
    ) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用成交报告模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "RESULT_REPORT").unwrap_or(3) as i64;
        if task.stage < stage_idx {
            return Err(DomainError::BadRequest("请先发布采购文件（采购文件已完成）后再导入响应单位情况汇总表".into()));
        }
        let rows = crate::local::ooxml::read_xlsx_or_csv(bytes, file_name)
            .map_err(DomainError::BadRequest)?;
        if rows.len() <= 1 {
            return Err(DomainError::BadRequest("响应单位汇总表数据为空".into()));
        }
        let mut suppliers = Vec::new();
        for (idx, r) in rows[1..].iter().enumerate() {
            let name = r.get(1).map(|s| s.trim()).unwrap_or("");
            if name.is_empty() {
                continue;
            }
            let pf = r.get(4).map(|s| s.trim()).unwrap_or("");
            suppliers.push(json!({
                "seq": idx + 1,
                "name": name,
                "bidderName": name,
                "depositPaid": r.get(2).map(|s| s.trim()).unwrap_or("是"),
                "sealed": r.get(3).map(|s| s.trim()).unwrap_or("是"),
                "passedFirst": pf,
                "firstPreTaxTotal": r.get(5).and_then(|s| s.trim().parse::<f64>().ok()),
                "firstTax": r.get(6).and_then(|s| s.trim().parse::<f64>().ok()),
                "secondPreTaxTotal": r.get(7).and_then(|s| s.trim().parse::<f64>().ok()),
                "secondTax": r.get(8).and_then(|s| s.trim().parse::<f64>().ok()),
            }));
        }
        self.save_result_report(
            task_id,
            &json!({
                "unitCount": suppliers.len(),
                "participantCount": suppliers.len(),
                "suppliers": suppliers,
            }),
        )
        .await
    }

    pub async fn reject_result_report(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅单项采购任务支持退回成交报告".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let report_idx = chain
            .iter()
            .position(|(k, _, _)| *k == "RESULT_REPORT")
            .ok_or_else(|| DomainError::BadRequest("当前任务不包含成交报告阶段".into()))?
            as i64;
        if task.stage <= report_idx {
            return Err(DomainError::BadRequest("成交报告尚未发布，无需退回".into()));
        }
        let non_draft: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM contracts WHERE task_id = ? AND deleted = 0 AND COALESCE(status,'DRAFT') <> 'DRAFT'",
        )
        .bind(task_id)
        .fetch_one(&self.pool)
        .await
        .unwrap_or(0);
        if non_draft > 0 {
            return Err(DomainError::BadRequest(
                "已存在非草稿状态的关联合同，不可退回成交报告".into(),
            ));
        }

        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let draft_ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM contracts WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        for cid in draft_ids {
            sqlx::query("DELETE FROM contract_draft_materials WHERE contract_id = ?")
                .bind(&cid)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        sqlx::query(
            "UPDATE contracts SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE task_id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(task_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "UPDATE procurement_result_reports SET published_at = NULL, updated_at = ? WHERE task_id = ?",
        )
        .bind(now)
        .bind(task_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "UPDATE procurement_tasks SET stage = ?, status = 'RESULT_EDITING', version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(report_idx)
        .bind(now)
        .bind(task_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;

        self.get_procurement_task_detail(task_id).await
    }

    pub async fn get_bidders(&self, task_id: &str) -> DomainResult<Value> {
        let _ = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let bidder_rows = sqlx::query(
            "SELECT * FROM procurement_bidders WHERE task_id = ? AND deleted = 0 ORDER BY seq ASC, created_at ASC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let eval_rows = sqlx::query(
            "SELECT * FROM procurement_evaluations WHERE task_id = ? AND deleted = 0 ORDER BY rank ASC, created_at ASC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let bidders: Vec<ProcurementBidder> = bidder_rows.iter().map(row_to_bidder).collect();
        let evaluations: Vec<ProcurementEvaluation> = eval_rows.iter().map(row_to_evaluation).collect();
        Ok(json!({ "bidders": bidders, "evaluations": evaluations }))
    }

    pub async fn save_bidders(&self, task_id: &str, bidders_input: &[Value]) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let now = now_ms();
        for b in bidders_input {
            let id = opt_str(b, &["id"]);
            let bidder_name = opt_str(b, &["bidderName"]);
            let existing_row = if let Some(ref bid) = id {
                sqlx::query("SELECT * FROM procurement_bidders WHERE id = ? AND task_id = ? AND deleted = 0")
                    .bind(bid)
                    .bind(task_id)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(db_err)?
            } else if let Some(ref bn) = bidder_name {
                sqlx::query("SELECT * FROM procurement_bidders WHERE bidder_name = ? AND task_id = ? AND deleted = 0")
                    .bind(bn)
                    .bind(task_id)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(db_err)?
            } else {
                None
            };

            if let Some(er) = existing_row {
                let ex = row_to_bidder(&er);
                let req_status = opt_str(b, &["status"]).unwrap_or_else(|| ex.status.clone());
                let status = if req_status == "WON" {
                    "WON".to_string()
                } else if ex.status == "WON" && req_status != "WON" {
                    bidder_status_when_not_won(Some(&ex.passed_first)).to_string()
                } else {
                    req_status
                };
                let final_price = if b.get("finalPreTaxTotal").is_some() {
                    num_from_val(b.get("finalPreTaxTotal"))
                } else {
                    ex.final_pre_tax_total
                };
                sqlx::query(
                    "UPDATE procurement_bidders SET status = ?, bid_file_url = ?, final_pre_tax_total = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(&status)
                .bind(if b.get("bidFileUrl").is_some() { opt_str(b, &["bidFileUrl"]) } else { Some(ex.bid_file_url) })
                .bind(final_price)
                .bind(if b.get("remark").is_some() { opt_str(b, &["remark"]) } else { Some(ex.remark) })
                .bind(now)
                .bind(&ex.id)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            } else if let Some(bn) = bidder_name {
                let nid = id.unwrap_or_else(|| Uuid::new_v4().simple().to_string());
                let passed_first = opt_str(b, &["passedFirst"]);
                let status = opt_str(b, &["status"]).unwrap_or_else(|| {
                    bidder_status_when_not_won(passed_first.as_deref()).to_string()
                });
                sqlx::query(
                    r#"INSERT INTO procurement_bidders (
                        id, project_id, task_id, supplier_id, bidder_name, seq, deposit_paid,
                        sealed, passed_first, first_pre_tax_total, first_tax,
                        second_pre_tax_total, second_tax, final_pre_tax_total, status,
                        bid_file_url, remark, version, synced, deleted, created_at, updated_at
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                )
                .bind(&nid)
                .bind(&task.project_id)
                .bind(task_id)
                .bind(opt_str(b, &["supplierId"]))
                .bind(&bn)
                .bind(b.get("seq").and_then(|v| v.as_i64()))
                .bind(opt_str(b, &["depositPaid"]))
                .bind(opt_str(b, &["sealed"]))
                .bind(passed_first)
                .bind(num_from_val(b.get("firstPreTaxTotal")))
                .bind(num_from_val(b.get("firstTax")))
                .bind(num_from_val(b.get("secondPreTaxTotal")))
                .bind(num_from_val(b.get("secondTax")))
                .bind(num_from_val(b.get("finalPreTaxTotal")))
                .bind(&status)
                .bind(opt_str(b, &["bidFileUrl"]))
                .bind(opt_str(b, &["remark"]))
                .bind(now)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            }
        }
        self.get_bidders(task_id).await
    }

    pub async fn save_evaluations(
        &self,
        task_id: &str,
        evaluations: &[Value],
    ) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let now = now_ms();
        sqlx::query("DELETE FROM procurement_evaluations WHERE task_id = ?")
            .bind(task_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        for e in evaluations {
            let bidder_id = opt_str(e, &["bidderId"])
                .ok_or_else(|| DomainError::BadRequest("bidderId 不能为空".into()))?;
            let evaluator = opt_str(e, &["evaluator"])
                .ok_or_else(|| DomainError::BadRequest("evaluator 不能为空".into()))?;
            let eid = Uuid::new_v4().simple().to_string();
            let eval_at = parse_date_ms(e.get("evaluatedAt"))?;
            sqlx::query(
                r#"INSERT INTO procurement_evaluations (
                    id, project_id, task_id, bidder_id, evaluator, score, rank,
                    conclusion, comment, evaluated_at, version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
            )
            .bind(&eid)
            .bind(&task.project_id)
            .bind(task_id)
            .bind(&bidder_id)
            .bind(&evaluator)
            .bind(num_from_val(e.get("score")))
            .bind(e.get("rank").and_then(|v| v.as_i64()))
            .bind(opt_str(e, &["conclusion"]))
            .bind(opt_str(e, &["comment"]))
            .bind(eval_at)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        self.get_bidders(task_id).await
    }

    pub async fn get_price_compare(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" && task.task_type != "FRAMEWORK" {
            return Err(DomainError::BadRequest("仅「单项采购 / 引用框架协议」类型的采购任务可使用采购价格对比表模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let report_idx = chain.iter().position(|(k, _, _)| *k == "RESULT_REPORT").map(|i| i as i64).unwrap_or(-1);
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "PRICE_COMPARE").unwrap_or(1) as i64;
        let reached = task.stage >= stage_idx;
        let published = task.stage > stage_idx;
        let (status, status_label) = stage_status_fields(published);

        let row = sqlx::query(
            "SELECT * FROM procurement_price_compares WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let notice_content: Option<String> = sqlx::query_scalar(
            "SELECT content FROM procurement_notices WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let total_rows = sqlx::query(
            "SELECT * FROM procurement_total_items WHERE task_id = ? AND deleted = 0 ORDER BY sort_order ASC, created_at ASC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let totals: Vec<ProcurementTotalItem> = total_rows.iter().map(row_to_total_item).collect();

        let saved_rows: Vec<Value> = row
            .as_ref()
            .and_then(|r| r.try_get::<Option<String>, _>("items").ok().flatten())
            .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
            .unwrap_or_default();
        let mut saved_map: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
        for (i, sr) in saved_rows.iter().enumerate() {
            if let Some(k) = sr.get("materialBaseId").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                saved_map.insert(k.to_string(), sr.clone());
            } else if let Some(t) = totals.get(i) {
                saved_map.insert(t.id.clone(), sr.clone());
            }
        }
        let items: Vec<Value> = if totals.is_empty() && !saved_rows.is_empty() {
            saved_rows
        } else {
            totals
                .iter()
                .map(|t| {
                    let s = saved_map.get(&t.id);
                    json!({
                        "materialBaseId": t.id,
                        "materialName": t.material_name,
                        "spec": t.spec,
                        "unit": t.unit,
                        "qty": t.qty,
                        "incomePrice": t.income_price,
                        "stdCost": t.std_cost,
                        "planPrice": t.plan_price,
                        "infoPrice": t.info_price,
                        "dealPrice": s.and_then(|x| x.get("dealPrice")).cloned().unwrap_or(Value::Null),
                        "remark": s.and_then(|x| x.get("remark")).and_then(|v| v.as_str()).unwrap_or(""),
                    })
                })
                .collect()
        };

        let data = if let Some(r) = row {
            let mut pc_val = serde_json::to_value(row_to_price_compare(&r)).unwrap_or(Value::Null);
            if let Some(obj) = pc_val.as_object_mut() {
                obj.insert("items".into(), Value::Array(items.clone()));
            }
            pc_val
        } else {
            Value::Null
        };
        let content = notice_content.unwrap_or_else(|| task.content.clone());
        let report_completed = report_idx < 0 || task.stage > report_idx;
        let task_val = self.decorate_task(task).await?;
        Ok(json!({
            "task": task_val,
            "stageIndex": stage_idx,
            "resultReportStageIndex": report_idx,
            "resultReportCompleted": report_completed,
            "reached": reached,
            "editable": reached && !published,
            "published": published,
            "status": status,
            "statusLabel": status_label,
            "content": content,
            "items": items,
            "data": data,
        }))
    }

    pub async fn save_price_compare(&self, task_id: &str, input: &Value) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" && task.task_type != "FRAMEWORK" {
            return Err(DomainError::BadRequest("仅「单项采购 / 引用框架协议」类型的采购任务可使用采购价格对比表模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "PRICE_COMPARE").unwrap_or(1) as i64;
        if task.stage < stage_idx {
            return Err(DomainError::BadRequest("请先发布前置阶段后再编制采购价格对比表".into()));
        }
        if let Some(pm) = opt_str(input, &["pricingMethod"]) {
            if pm != "FIXED" && pm != "FLOATING" {
                return Err(DomainError::BadRequest("无效的计价方式，只允许 FIXED 或 FLOATING".into()));
            }
        }
        if let Some(ex_row) = sqlx::query("SELECT version FROM procurement_price_compares WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            check_opt_version(input, ex_row.try_get("version").unwrap_or(0))?;
        }
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        let items_str = input.get("items").and_then(|v| {
            if v.is_string() {
                v.as_str().map(str::to_string)
            } else {
                serde_json::to_string(v).ok()
            }
        });
        sqlx::query(
            r#"INSERT INTO procurement_price_compares (
                id, project_id, task_id, pricing_method, benefit_analysis, items,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)
            ON CONFLICT(task_id) DO UPDATE SET
                pricing_method = COALESCE(excluded.pricing_method, procurement_price_compares.pricing_method),
                benefit_analysis = COALESCE(excluded.benefit_analysis, procurement_price_compares.benefit_analysis),
                items = COALESCE(excluded.items, procurement_price_compares.items),
                version = procurement_price_compares.version + 1,
                synced = 0,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&task.project_id)
        .bind(task_id)
        .bind(opt_str(input, &["pricingMethod"]))
        .bind(opt_str(input, &["benefitAnalysis"]))
        .bind(items_str)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM procurement_price_compares WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::Internal("保存采购价格对比表失败".into()))?;
        Ok(serde_json::to_value(row_to_price_compare(&row)).unwrap_or(Value::Null))
    }

}
