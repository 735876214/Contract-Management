use super::*;

impl LocalStore {

    pub async fn publish_procurement_task(&self, task_id: &str) -> DomainResult<Value> {
        let mut task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;

        let mut pre_meeting_required = task.pre_meeting_required;
        if task.stage == 0 && task.task_type == "SINGLE" {
            let amount_yuan = self.stage_estimated_amount_yuan(task_id).await;
            pre_meeting_required = amount_yuan >= 1_000_000.0;
        }
        let chain = stage_chain(&task.task_type, pre_meeting_required)?;
        let cur_idx = task.stage as usize;
        if cur_idx >= chain.len() {
            return Err(DomainError::BadRequest("采购任务全部阶段已发布".into()));
        }

        let (stage_key, _, _) = chain[cur_idx];
        match stage_key {
            "TOTAL_LIST" => {
                let cnt: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM procurement_total_items WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_one(&self.pool)
                .await
                .unwrap_or(0);
                if cnt == 0 {
                    return Err(DomainError::BadRequest(
                        "请先编制总采购清单（至少一条明细）后再发布".into(),
                    ));
                }
            }
            "FRAMEWORK_EXPLAIN" => {
                let row = sqlx::query(
                    "SELECT framework_intro, reference_suppliers FROM framework_explanations WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let intro_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("framework_intro").ok().flatten())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if !intro_ok {
                    return Err(DomainError::BadRequest(
                        "请先编辑并保存框架协议事前说明（至少填写框架简介）后再发布".into(),
                    ));
                }
                let ref_sups: Vec<Value> = row
                    .and_then(|r| r.try_get::<Option<String>, _>("reference_suppliers").ok().flatten())
                    .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
                    .unwrap_or_default();
                let has_sup = ref_sups.iter().any(|r| {
                    r.get("supplier")
                        .and_then(|v| v.as_str())
                        .map(|s| !s.trim().is_empty())
                        .unwrap_or(false)
                });
                if !has_sup {
                    return Err(DomainError::BadRequest(
                        "请先在「引用供应商及金额」中勾选至少一家单位后再发布框架协议事前说明".into(),
                    ));
                }
            }
            "PRE_MEETING" => {
                let row = sqlx::query(
                    "SELECT meeting_time, content FROM pre_meeting_minutes WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let mt_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<i64>, _>("meeting_time").ok().flatten())
                    .is_some();
                let content_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("content").ok().flatten())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if !mt_ok || !content_ok {
                    return Err(DomainError::BadRequest(
                        "请先编辑并保存采前会会议纪要（至少填写会议时间与采购内容）后再发布".into(),
                    ));
                }
            }
            "NOTICE" => {
                let row = sqlx::query(
                    "SELECT procurement_no, procurement_time, content FROM procurement_notices WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let no_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("procurement_no").ok().flatten())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                let pt_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<i64>, _>("procurement_time").ok().flatten())
                    .is_some();
                let content_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("content").ok().flatten())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if !no_ok || !pt_ok || !content_ok {
                    return Err(DomainError::BadRequest(
                        "请先编辑并保存采购公告（至少填写采购编号、采购时间与采购内容）后再发布".into(),
                    ));
                }
            }
            "DOCUMENT" => {
                let row = sqlx::query(
                    "SELECT procurement_time, response_deposit FROM procurement_documents WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let pt_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<i64>, _>("procurement_time").ok().flatten())
                    .is_some();
                let dep_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<f64>, _>("response_deposit").ok().flatten())
                    .is_some();
                if !pt_ok || !dep_ok {
                    return Err(DomainError::BadRequest(
                        "请先编辑并保存采购文件（至少填写采购时间与响应保证金）后再发布".into(),
                    ));
                }
            }
            "RESULT_REPORT" => {
                let row = sqlx::query(
                    "SELECT open_time, suppliers FROM procurement_result_reports WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let ot_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<i64>, _>("open_time").ok().flatten())
                    .is_some();
                if !ot_ok {
                    return Err(DomainError::BadRequest(
                        "请先编辑并保存成交报告（至少填写采购开启时间）后再发布".into(),
                    ));
                }
                let sup_cnt = row
                    .and_then(|r| r.try_get::<Option<String>, _>("suppliers").ok().flatten())
                    .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
                    .map(|v| v.len())
                    .unwrap_or(0);
                if sup_cnt == 0 {
                    return Err(DomainError::BadRequest(
                        "请先导入「响应单位情况汇总表」（至少一条响应单位）后再发布".into(),
                    ));
                }
            }
            "PRICE_COMPARE" => {
                let row = sqlx::query(
                    "SELECT pricing_method, benefit_analysis FROM procurement_price_compares WHERE task_id = ? AND deleted = 0",
                )
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let pm_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("pricing_method").ok().flatten())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                let ba_ok = row
                    .as_ref()
                    .and_then(|r| r.try_get::<Option<String>, _>("benefit_analysis").ok().flatten())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if !pm_ok || !ba_ok {
                    return Err(DomainError::BadRequest(
                        "请先编辑并保存采购价格对比表（至少填写计价方式与采购效益分析说明）后再发布".into(),
                    ));
                }
            }
            _ => {}
        }

        let now = now_ms();
        task.pre_meeting_required = pre_meeting_required;
        let next_stage = (cur_idx + 1) as i64;
        let is_final_stage = next_stage >= chain.len() as i64;
        let next_status = if is_final_stage {
            "CONTRACT_EDITING"
        } else {
            chain[next_stage as usize].2
        };

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        match stage_key {
            "FRAMEWORK_EXPLAIN" => {
                sqlx::query("UPDATE framework_explanations SET published_at = COALESCE(published_at, ?), updated_at = ? WHERE task_id = ?")
                    .bind(now).bind(now).bind(task_id).execute(&mut *tx).await.map_err(db_err)?;
            }
            "PRE_MEETING" => {
                sqlx::query("UPDATE pre_meeting_minutes SET published_at = COALESCE(published_at, ?), updated_at = ? WHERE task_id = ?")
                    .bind(now).bind(now).bind(task_id).execute(&mut *tx).await.map_err(db_err)?;
            }
            "NOTICE" => {
                sqlx::query("UPDATE procurement_notices SET published_at = COALESCE(published_at, ?), updated_at = ? WHERE task_id = ?")
                    .bind(now).bind(now).bind(task_id).execute(&mut *tx).await.map_err(db_err)?;
            }
            "DOCUMENT" => {
                sqlx::query("UPDATE procurement_documents SET published_at = COALESCE(published_at, ?), updated_at = ? WHERE task_id = ?")
                    .bind(now).bind(now).bind(task_id).execute(&mut *tx).await.map_err(db_err)?;
            }
            "RESULT_REPORT" => {
                sqlx::query("UPDATE procurement_result_reports SET published_at = COALESCE(published_at, ?), updated_at = ? WHERE task_id = ?")
                    .bind(now).bind(now).bind(task_id).execute(&mut *tx).await.map_err(db_err)?;
            }
            "PRICE_COMPARE" => {
                sqlx::query("UPDATE procurement_price_compares SET published_at = COALESCE(published_at, ?), updated_at = ? WHERE task_id = ?")
                    .bind(now).bind(now).bind(task_id).execute(&mut *tx).await.map_err(db_err)?;
            }
            _ => {}
        }

        let res = sqlx::query(
            "UPDATE procurement_tasks SET stage = ?, status = ?, pre_meeting_required = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ? AND deleted = 0",
        )
        .bind(next_stage)
        .bind(next_status)
        .bind(if pre_meeting_required { 1_i64 } else { 0_i64 })
        .bind(now)
        .bind(task_id)
        .bind(task.version)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("采购任务状态已被他人修改，请刷新后重试".into()));
        }
        tx.commit().await.map_err(db_err)?;

        if is_final_stage {
            let existing_cnt: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM contracts WHERE task_id = ? AND deleted = 0",
            )
            .bind(task_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
            if existing_cnt == 0 {
                self.auto_create_draft_contracts_for_task(&task).await?;
            }
        }

        if task.task_type == "FRAMEWORK" && stage_key == "PRICE_COMPARE" {
            let fe_rows: Option<String> = sqlx::query_scalar(
                "SELECT price_compare_rows FROM framework_explanations WHERE task_id = ? AND deleted = 0",
            )
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
            .flatten();
            if fe_rows.map(|s| s.trim().is_empty()).unwrap_or(true) {
                let _ = self.import_price_compare_to_framework(task_id).await;
            }
        }

        self.get_procurement_task_detail(task_id).await
    }

    pub(super) async fn auto_create_draft_contracts_for_task(&self, task: &ProcurementTask) -> DomainResult<()> {
        let mut units: Vec<(Option<String>, Option<String>, Option<f64>)> = Vec::new();
        if task.task_type == "SINGLE" {
            let rows = sqlx::query(
                "SELECT * FROM procurement_bidders WHERE task_id = ? AND status = 'WON' AND deleted = 0 ORDER BY seq ASC",
            )
            .bind(&task.id)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();
            for r in rows {
                let b = row_to_bidder(&r);
                let amt = b.final_pre_tax_total.or_else(|| {
                    if b.passed_first.trim() == "是" {
                        b.second_pre_tax_total.or(b.first_pre_tax_total)
                    } else {
                        b.first_pre_tax_total
                    }
                });
                units.push((Some(b.bidder_name), b.supplier_id, amt));
            }
        } else if task.task_type == "FRAMEWORK" {
            let fe = self.get_framework_explanation(&task.id).await?;
            let fe_data = fe.get("data").unwrap_or(&fe);
            if let Some(arr) = fe_data.get("referenceSuppliers").and_then(|v| v.as_array()) {
                for item in arr {
                    let sname = opt_str(item, &["supplier", "name"]);
                    let amt = num_from_val(item.get("amount"));
                    if sname.is_some() {
                        units.push((sname, None, amt));
                    }
                }
            }
        }
        if units.is_empty() {
            units.push((None, None, None));
        }

        let now = now_ms();
        let is_lease = task.procurement_category.as_deref() == Some("租赁");
        let type_code = match task.task_type.as_str() {
            "EMERGENCY" => "EMERGENCY",
            "FRAMEWORK" => if is_lease { "LEASE_EXEC" } else { "PURCHASE_EXEC" },
            _ => if is_lease { "LEASE" } else { "PURCHASE" },
        };
        let type_name = match type_code {
            "PURCHASE" => "采购合同",
            "LEASE" => "租赁合同",
            "PURCHASE_EXEC" => "采购执行合同",
            "LEASE_EXEC" => "租赁执行合同",
            _ => "紧急采购合同",
        };
        let tpl_rows = sqlx::query(
            "SELECT id, name FROM contract_templates WHERE status = 1 AND deleted = 0 AND name LIKE ? ORDER BY created_at ASC",
        )
        .bind(format!("%{}%", type_name))
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let want_exec = type_code.ends_with("_EXEC");
        let mut template_id: Option<String> = tpl_rows
            .iter()
            .find(|r| {
                let n: String = r.try_get("name").unwrap_or_default();
                if want_exec { n.contains("执行") } else { !n.contains("执行") }
            })
            .or_else(|| tpl_rows.first())
            .and_then(|r| r.try_get::<String, _>("id").ok());
        if template_id.is_none() {
            template_id = sqlx::query_scalar(
                "SELECT id FROM contract_templates WHERE category_code = ? AND status = 1 AND deleted = 0 ORDER BY version DESC LIMIT 1",
            )
            .bind(type_code)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten();
        }
        let is_framework = if task.task_type == "FRAMEWORK" { "Y" } else { "N" };
        let form_data = serde_json::to_string(&json!({
            "技术质量标准": task.tech_quality,
            "验收方式": task.acceptance_method,
            "付款方式": task.payment_method,
        }))
        .ok();
        let total_items = sqlx::query(
            "SELECT material_base_id, unit, qty, plan_price, sort_order FROM procurement_total_items WHERE task_id = ? AND deleted = 0 ORDER BY sort_order ASC",
        )
        .bind(&task.id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        for (idx, (unit_name, sup_id, amt)) in units.into_iter().enumerate() {
            let cid = Uuid::new_v4().simple().to_string();
            let cname = match unit_name {
                Some(ref u) => format!("{}（{}）", task.content, u),
                None => task.content.clone(),
            };
            let code = format!("{}-HT-{:02}", task.task_no, idx + 1);
            sqlx::query(
                r#"INSERT INTO contracts (
                    id, project_id, contract_code, code, name, type_code, supplier_id,
                    contract_amount, amount, status, task_id, is_framework, template_id, form_data,
                    technical_clause_id, quality_clause_id, payment_clause_id, acceptance_clause_id,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'DRAFT', ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
            )
            .bind(&cid)
            .bind(&task.project_id)
            .bind(&code)
            .bind(&code)
            .bind(&cname)
            .bind(type_code)
            .bind(sup_id)
            .bind(amt)
            .bind(amt)
            .bind(&task.id)
            .bind(is_framework)
            .bind(&template_id)
            .bind(&form_data)
            .bind(&task.technical_clause_id)
            .bind(&task.quality_clause_id)
            .bind(&task.payment_clause_id)
            .bind(&task.acceptance_clause_id)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

            for (m_idx, ti) in total_items.iter().enumerate() {
                let dmid = Uuid::new_v4().simple().to_string();
                let mb_id: String = ti.try_get("material_base_id").unwrap_or_default();
                let unit: Option<String> = ti.try_get("unit").ok().flatten();
                let qty: Option<f64> = ti.try_get("qty").ok().flatten();
                let plan_price: Option<f64> = ti.try_get("plan_price").ok().flatten();
                let sort_order: i64 = ti.try_get("sort_order").unwrap_or(m_idx as i64);
                sqlx::query(
                    r#"INSERT INTO contract_draft_materials (
                        id, contract_id, material_base_id, seq_no, unit, qty, price_before_tax, sort_order, created_at, updated_at
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
                )
                .bind(&dmid)
                .bind(&cid)
                .bind(&mb_id)
                .bind((m_idx + 1) as i64)
                .bind(&unit)
                .bind(qty)
                .bind(plan_price)
                .bind(sort_order)
                .bind(now)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            }
        }
        Ok(())
    }

    pub async fn sync_contract_status(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        if task.stage < chain.len() as i64 {
            return self.get_procurement_task_detail(task_id).await;
        }
        let contract_status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM contracts WHERE task_id = ? AND deleted = 0 ORDER BY created_at ASC LIMIT 1",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()
        .flatten();
        let next_status = match contract_status.as_deref() {
            Some("SIGNED") => "COMPLETED",
            Some("APPROVING") => "CONTRACT_APPROVING",
            _ => "CONTRACT_EDITING",
        };
        sqlx::query(
            "UPDATE procurement_tasks SET status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(next_status)
        .bind(now_ms())
        .bind(task_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_procurement_task_detail(task_id).await
    }

    pub async fn delete_procurement_task(&self, id: &str) -> DomainResult<bool> {
        let task = self
            .get_procurement_task(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        if task.stage >= chain.len() as i64 {
            return Err(DomainError::BadRequest("任务已进入合同阶段，不可删除".into()));
        }
        let now = now_ms();
        sqlx::query(
            "UPDATE procurement_tasks SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    pub async fn delete_procurement_module(
        &self,
        task_id: &str,
        module_key: &str,
    ) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        if task.stage >= chain.len() as i64 {
            return Err(DomainError::BadRequest("任务已进入合同阶段，不可删除模块".into()));
        }
        let norm_key = match module_key {
            "FRAMEWORK_EXPLANATION" => "FRAMEWORK_EXPLAIN",
            other => other,
        };
        let pos = chain
            .iter()
            .position(|(k, _, _)| *k == norm_key)
            .ok_or_else(|| DomainError::BadRequest("无效的采购子模块".into()))?;
        if (pos as i64) > task.stage || task.stage > (pos as i64) + 1 {
            return Err(DomainError::BadRequest("后续阶段已编制/发布，请先删除后面的阶段模块".into()));
        }

        let table = match norm_key {
            "PRE_MEETING" => Some("pre_meeting_minutes"),
            "NOTICE" => Some("procurement_notices"),
            "DOCUMENT" => Some("procurement_documents"),
            "RESULT_REPORT" => Some("procurement_result_reports"),
            "PRICE_COMPARE" => Some("procurement_price_compares"),
            "FRAMEWORK_EXPLAIN" => Some("framework_explanations"),
            _ => None,
        };
        if let Some(tbl) = table {
            let exists: i64 = sqlx::query_scalar(&format!(
                "SELECT COUNT(*) FROM {} WHERE task_id = ? AND deleted = 0",
                tbl
            ))
            .bind(task_id)
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0);
            if exists == 0 {
                return Err(DomainError::NotFound("该模块尚未填写内容".into()));
            }
            sqlx::query(&format!("DELETE FROM {} WHERE task_id = ?", tbl))
                .bind(task_id)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
        }
        let next_stage = pos as i64;
        let next_status = chain[pos].2;
        sqlx::query(
            "UPDATE procurement_tasks SET stage = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(next_stage)
        .bind(next_status)
        .bind(now_ms())
        .bind(task_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_procurement_task_detail(task_id).await
    }
}
