use super::*;

impl LocalStore {

    pub async fn get_procurement_total_list(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        let rows = sqlx::query(
            "SELECT * FROM procurement_total_items WHERE task_id = ? AND deleted = 0 ORDER BY sort_order ASC, created_at ASC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let items: Vec<ProcurementTotalItem> = rows.iter().map(row_to_total_item).collect();
        let mut total_yuan = 0.0_f64;
        for it in &items {
            if let (Some(q), Some(p)) = (it.qty, it.plan_price) {
                total_yuan += calc_mul_decimal(&q.to_string(), &p.to_string(), 2).unwrap_or(0.0);
            }
        }
        let estimated_amount_wan = calc_round2(Some(total_yuan / 10_000.0));
        Ok(json!({
            "items": items,
            "frozen": task.stage > 0,
            "estimatedAmountWan": estimated_amount_wan,
        }))
    }

    pub async fn save_procurement_total_list(
        &self,
        task_id: &str,
        items: &[Value],
    ) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.stage > 0 {
            return Err(DomainError::BadRequest("总采购清单已发布冻结，不可修改".into()));
        }
        if task.status != "NOT_STARTED" {
            return Err(DomainError::BadRequest("任务已进入后续流程，总采购清单不可修改".into()));
        }

        let mb_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM material_bases WHERE deleted = 0")
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0);
        let unit_opts = self.dict_options_json("measurement_unit").await?;
        let mut valid_units = std::collections::HashSet::new();
        for o in &unit_opts {
            if let Some(c) = o.get("itemCode").and_then(|x| x.as_str()) {
                valid_units.insert(c.to_string());
            }
            if let Some(n) = o.get("itemName").and_then(|x| x.as_str()) {
                valid_units.insert(n.to_string());
            }
        }

        let now = now_ms();
        let mut total_yuan = 0.0_f64;
        let mut parsed = Vec::with_capacity(items.len());
        for (idx, it) in items.iter().enumerate() {
            let mb_id = opt_str(it, &["materialBaseId"])
                .ok_or_else(|| DomainError::BadRequest("物资名称/规格型号必须从物资基础库选择".into()))?;
            let mb_row = sqlx::query(
                "SELECT id, name, spec, unit FROM material_bases WHERE id = ? AND deleted = 0",
            )
            .bind(&mb_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            let (mat_name, spec, default_unit) = match mb_row {
                Some(r) => (
                    r.try_get::<String, _>("name").unwrap_or_default(),
                    r.try_get::<String, _>("spec").unwrap_or_default(),
                    r.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default(),
                ),
                None => {
                    if mb_count > 0 {
                        return Err(DomainError::BadRequest("所选物资不存在于物资基础库，请重新选择".into()));
                    }
                    (
                        opt_str(it, &["materialName"]).unwrap_or_else(|| mb_id.clone()),
                        opt_str(it, &["spec"]).unwrap_or_default(),
                        opt_str(it, &["unit"]).unwrap_or_default(),
                    )
                }
            };
            let unit = opt_str(it, &["unit"]).unwrap_or(default_unit);
            if unit.is_empty() {
                return Err(DomainError::BadRequest("计量单位不能为空".into()));
            }
            if !valid_units.is_empty() && !valid_units.contains(&unit) {
                return Err(DomainError::BadRequest(format!(
                    "计量单位「{}」不在字典范围内，请先在字典管理中添加",
                    unit
                )));
            }
            let qty = num_from_val(it.get("qty"));
            if let Some(q) = qty {
                if q < 0.0 {
                    return Err(DomainError::BadRequest("暂定数量不能为负数".into()));
                }
            }
            let market_price = num_from_val(it.get("marketPrice"));
            let plan_price = num_from_val(it.get("planPrice"));
            if let (Some(pp), Some(mp)) = (plan_price, market_price) {
                if pp > mp {
                    return Err(DomainError::BadRequest(format!(
                        "物资「{}」预计采购单价({})不能大于市场单价({})",
                        mat_name, pp, mp
                    )));
                }
            }
            if let (Some(q), Some(pp)) = (qty, plan_price) {
                total_yuan += calc_mul_decimal(&q.to_string(), &pp.to_string(), 2).unwrap_or(0.0);
            }
            parsed.push((
                mb_id,
                mat_name,
                spec,
                unit,
                qty,
                num_from_val(it.get("incomePrice")),
                num_from_val(it.get("stdCost")),
                market_price,
                num_from_val(it.get("infoPrice")),
                plan_price,
                it.get("sortOrder").and_then(|v| v.as_i64()).unwrap_or(idx as i64),
            ));
        }

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM procurement_total_items WHERE task_id = ?")
            .bind(task_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;

        for (mb_id, mat_name, spec, unit, qty, inc, std_c, mkt, info, plan, sort_order) in parsed {
            let iid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                r#"INSERT INTO procurement_total_items (
                    id, project_id, task_id, material_base_id, material_name, spec, unit,
                    qty, income_price, std_cost, market_price, info_price, plan_price, sort_order,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
            )
            .bind(&iid)
            .bind(&task.project_id)
            .bind(task_id)
            .bind(&mb_id)
            .bind(&mat_name)
            .bind(&spec)
            .bind(&unit)
            .bind(qty)
            .bind(inc)
            .bind(std_c)
            .bind(mkt)
            .bind(info)
            .bind(plan)
            .bind(sort_order)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;

            if !unit.is_empty() {
                sqlx::query(
                    "UPDATE material_bases SET unit = ?, updated_at = ? WHERE id = ?",
                )
                .bind(&unit)
                .bind(now)
                .bind(&mb_id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
        }

        let pre_meeting = if task.task_type == "SINGLE" && total_yuan >= 1_000_000.0 {
            1_i64
        } else {
            0_i64
        };
        if (pre_meeting != 0) != task.pre_meeting_required {
            sqlx::query(
                "UPDATE procurement_tasks SET pre_meeting_required = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
            )
            .bind(pre_meeting)
            .bind(now)
            .bind(task_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;

        let mut list = self.get_procurement_total_list(task_id).await?;
        if let Some(obj) = list.as_object_mut() {
            obj.insert("preMeetingRequired".into(), json!(pre_meeting != 0));
            obj.insert("estimatedAmountYuan".into(), json!(calc_round2(Some(total_yuan))));
        }
        Ok(list)
    }

    // ---------- Stage Forms ----------

    pub(super) async fn stage_estimated_amount_yuan(&self, task_id: &str) -> f64 {
        let rows = sqlx::query(
            "SELECT qty, plan_price FROM procurement_total_items WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let mut total = 0.0_f64;
        for r in rows {
            let q: Option<f64> = r.try_get("qty").ok().flatten();
            let p: Option<f64> = r.try_get("plan_price").ok().flatten();
            if let (Some(qv), Some(pv)) = (q, p) {
                total += calc_mul_decimal(&qv.to_string(), &pv.to_string(), 2).unwrap_or(0.0);
            }
        }
        total
    }

    pub async fn get_framework_explanation(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "FRAMEWORK" {
            return Err(DomainError::BadRequest("仅引用框架协议任务支持事前说明".into()));
        }
        let stage_idx = 2_i64;
        let reached = task.stage >= 1;
        let published = task.stage >= 2;
        let (status, status_label) = stage_status_fields(published);
        let row = sqlx::query(
            "SELECT * FROM framework_explanations WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let data = row
            .map(|r| serde_json::to_value(row_to_framework_explanation(&r)).unwrap_or(Value::Null))
            .unwrap_or(Value::Null);
        let task_val = self.decorate_task(task).await?;
        Ok(json!({
            "task": task_val,
            "stageIndex": stage_idx,
            "reached": reached,
            "editable": reached && !published,
            "published": published,
            "status": status,
            "statusLabel": status_label,
            "data": data,
        }))
    }

    pub async fn save_framework_explanation(
        &self,
        task_id: &str,
        input: &Value,
    ) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "FRAMEWORK" {
            return Err(DomainError::BadRequest("仅引用框架协议任务支持事前说明".into()));
        }
        if task.stage < 1 {
            return Err(DomainError::BadRequest("总采购清单发布后才能编辑框架协议事前说明".into()));
        }
        if let Some(ex_row) = sqlx::query("SELECT version FROM framework_explanations WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            check_opt_version(input, ex_row.try_get("version").unwrap_or(0))?;
        }
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        let dump = |k: &str| input.get(k).and_then(|v| serde_json::to_string(v).ok());
        sqlx::query(
            r#"INSERT INTO framework_explanations (
                id, project_id, task_id, framework_intro, negotiation, inquiry_rows,
                price_compare_rows, execution, cost_rows, attachments, reference_suppliers,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)
            ON CONFLICT(task_id) DO UPDATE SET
                framework_intro = CASE WHEN ? THEN excluded.framework_intro ELSE framework_explanations.framework_intro END,
                negotiation = CASE WHEN ? THEN excluded.negotiation ELSE framework_explanations.negotiation END,
                inquiry_rows = CASE WHEN ? THEN excluded.inquiry_rows ELSE framework_explanations.inquiry_rows END,
                price_compare_rows = CASE WHEN ? THEN excluded.price_compare_rows ELSE framework_explanations.price_compare_rows END,
                execution = CASE WHEN ? THEN excluded.execution ELSE framework_explanations.execution END,
                cost_rows = CASE WHEN ? THEN excluded.cost_rows ELSE framework_explanations.cost_rows END,
                attachments = CASE WHEN ? THEN excluded.attachments ELSE framework_explanations.attachments END,
                reference_suppliers = CASE WHEN ? THEN excluded.reference_suppliers ELSE framework_explanations.reference_suppliers END,
                version = framework_explanations.version + 1,
                synced = 0,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&task.project_id)
        .bind(task_id)
        .bind(opt_str(input, &["frameworkIntro"]))
        .bind(opt_str(input, &["negotiation"]))
        .bind(dump("inquiryRows"))
        .bind(dump("priceCompareRows"))
        .bind(opt_str(input, &["execution"]))
        .bind(dump("costRows"))
        .bind(dump("attachments"))
        .bind(dump("referenceSuppliers"))
        .bind(now)
        .bind(now)
        .bind(input.get("frameworkIntro").is_some())
        .bind(input.get("negotiation").is_some())
        .bind(input.get("inquiryRows").is_some())
        .bind(input.get("priceCompareRows").is_some())
        .bind(input.get("execution").is_some())
        .bind(input.get("costRows").is_some())
        .bind(input.get("attachments").is_some())
        .bind(input.get("referenceSuppliers").is_some())
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM framework_explanations WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::Internal("保存框架协议事前说明失败".into()))?;
        Ok(serde_json::to_value(row_to_framework_explanation(&row)).unwrap_or(Value::Null))
    }

    pub async fn import_price_compare_to_framework(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "FRAMEWORK" {
            return Err(DomainError::BadRequest("仅「引用框架协议」类型的采购任务可导入价格对比表".into()));
        }
        let pc_row = sqlx::query("SELECT items FROM procurement_price_compares WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let saved_items: Vec<Value> = pc_row
            .and_then(|r| r.try_get::<Option<String>, _>("items").ok().flatten())
            .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
            .unwrap_or_default();
        if saved_items.is_empty() {
            return Err(DomainError::BadRequest(
                "采购价格对比表暂无明细，无法导入（请先在「采购价格对比表」录入成交价）".into(),
            ));
        }
        let pc = self.get_price_compare(task_id).await?;
        let merged_items = pc.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let rows: Vec<Value> = merged_items
            .iter()
            .map(|it| {
                let name = it.get("materialName").and_then(|v| v.as_str()).unwrap_or("");
                let spec = it.get("spec").and_then(|v| v.as_str()).unwrap_or("");
                let content = if spec.is_empty() {
                    name.to_string()
                } else {
                    format!("{}（{}）", name, spec)
                };
                json!({
                    "unit": "",
                    "content": content,
                    "execPrice": it.get("dealPrice").cloned().unwrap_or(Value::Null),
                    "note": it.get("remark").and_then(|v| v.as_str()).unwrap_or(""),
                })
            })
            .collect();
        self.save_framework_explanation(task_id, &json!({ "priceCompareRows": rows }))
            .await
    }

    pub async fn get_pre_meeting_minutes(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用采前会会议纪要模块".into()));
        }
        let amount_yuan = self.stage_estimated_amount_yuan(task_id).await;
        let generated = task.pre_meeting_required || amount_yuan >= 1_000_000.0;
        let stage_idx = 1_i64;
        let reached = task.stage >= stage_idx;
        let published = task.stage >= 2;
        let (status, status_label) = stage_status_fields(published);
        let row = sqlx::query(
            "SELECT * FROM pre_meeting_minutes WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let mut data = row
            .map(|r| serde_json::to_value(row_to_pre_meeting(&r)).unwrap_or(Value::Null))
            .unwrap_or(Value::Null);
        if let Some(obj) = data.as_object_mut() {
            if obj.get("techQuality").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
                obj.insert("techQuality".into(), json!(task.tech_quality));
            }
            if obj.get("acceptance").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
                obj.insert("acceptance".into(), json!(task.acceptance_method));
            }
            if obj.get("paymentTerms").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
                obj.insert("paymentTerms".into(), json!(task.payment_method));
            }
        }
        let task_val = self.decorate_task(task).await?;
        Ok(json!({
            "task": task_val,
            "stageIndex": stage_idx,
            "generated": generated,
            "thresholdWan": 100.0,
            "estimatedAmountWan": calc_round2(Some(amount_yuan / 10_000.0)),
            "reached": reached,
            "editable": reached && !published,
            "published": published,
            "status": status,
            "statusLabel": status_label,
            "data": data,
        }))
    }

    pub async fn save_pre_meeting_minutes(&self, task_id: &str, input: &Value) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用采前会会议纪要模块".into()));
        }
        if task.stage < 1 {
            return Err(DomainError::BadRequest("总采购清单发布后才能编辑采前会会议纪要".into()));
        }
        let amount_yuan = self.stage_estimated_amount_yuan(task_id).await;
        if !task.pre_meeting_required && amount_yuan < 1_000_000.0 {
            return Err(DomainError::BadRequest("预计采购金额不足 100 万元，无需编制采前会会议纪要".into()));
        }
        if let Some(ex_row) = sqlx::query("SELECT version FROM pre_meeting_minutes WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            check_opt_version(input, ex_row.try_get("version").unwrap_or(0))?;
        }
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        let dump = |k: &str| input.get(k).and_then(|v| serde_json::to_string(v).ok());
        let meeting_time = parse_date_ms(input.get("meetingTime"))?;
        sqlx::query(
            r#"INSERT INTO pre_meeting_minutes (
                id, project_id, task_id, meeting_time, content, host, attendees, writer, reviewer,
                purchase_items, tech_quality, acceptance, payment_terms, cost_rows, inquiry_sheets,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)
            ON CONFLICT(task_id) DO UPDATE SET
                meeting_time = CASE WHEN ? THEN excluded.meeting_time ELSE pre_meeting_minutes.meeting_time END,
                content = CASE WHEN ? THEN excluded.content ELSE pre_meeting_minutes.content END,
                host = CASE WHEN ? THEN excluded.host ELSE pre_meeting_minutes.host END,
                attendees = CASE WHEN ? THEN excluded.attendees ELSE pre_meeting_minutes.attendees END,
                writer = CASE WHEN ? THEN excluded.writer ELSE pre_meeting_minutes.writer END,
                reviewer = CASE WHEN ? THEN excluded.reviewer ELSE pre_meeting_minutes.reviewer END,
                purchase_items = CASE WHEN ? THEN excluded.purchase_items ELSE pre_meeting_minutes.purchase_items END,
                tech_quality = CASE WHEN ? THEN excluded.tech_quality ELSE pre_meeting_minutes.tech_quality END,
                acceptance = CASE WHEN ? THEN excluded.acceptance ELSE pre_meeting_minutes.acceptance END,
                payment_terms = CASE WHEN ? THEN excluded.payment_terms ELSE pre_meeting_minutes.payment_terms END,
                cost_rows = CASE WHEN ? THEN excluded.cost_rows ELSE pre_meeting_minutes.cost_rows END,
                inquiry_sheets = CASE WHEN ? THEN excluded.inquiry_sheets ELSE pre_meeting_minutes.inquiry_sheets END,
                version = pre_meeting_minutes.version + 1,
                synced = 0,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&task.project_id)
        .bind(task_id)
        .bind(meeting_time)
        .bind(opt_str(input, &["content"]))
        .bind(opt_str(input, &["host"]))
        .bind(opt_str(input, &["attendees"]))
        .bind(opt_str(input, &["writer"]))
        .bind(opt_str(input, &["reviewer"]))
        .bind(dump("purchaseItems"))
        .bind(opt_str(input, &["techQuality"]))
        .bind(opt_str(input, &["acceptance"]))
        .bind(opt_str(input, &["paymentTerms"]))
        .bind(dump("costRows"))
        .bind(dump("inquirySheets"))
        .bind(now)
        .bind(now)
        .bind(input.get("meetingTime").is_some())
        .bind(input.get("content").is_some())
        .bind(input.get("host").is_some())
        .bind(input.get("attendees").is_some())
        .bind(input.get("writer").is_some())
        .bind(input.get("reviewer").is_some())
        .bind(input.get("purchaseItems").is_some())
        .bind(input.get("techQuality").is_some())
        .bind(input.get("acceptance").is_some())
        .bind(input.get("paymentTerms").is_some())
        .bind(input.get("costRows").is_some())
        .bind(input.get("inquirySheets").is_some())
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM pre_meeting_minutes WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::Internal("保存采前会会议纪要失败".into()))?;
        Ok(serde_json::to_value(row_to_pre_meeting(&row)).unwrap_or(Value::Null))
    }

    pub async fn get_notice(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用采购公告模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "NOTICE").unwrap_or(1) as i64;
        let reached = task.stage >= stage_idx;
        let published = task.stage > stage_idx;
        let (status, status_label) = stage_status_fields(published);
        let row = sqlx::query(
            "SELECT * FROM procurement_notices WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let total_rows = sqlx::query(
            "SELECT material_name, spec, unit, qty FROM procurement_total_items WHERE task_id = ? AND deleted = 0 ORDER BY sort_order ASC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let purchase_items: Vec<Value> = total_rows
            .into_iter()
            .map(|ir| json!({
                "materialName": ir.try_get::<String, _>("material_name").unwrap_or_default(),
                "spec": ir.try_get::<Option<String>, _>("spec").ok().flatten().unwrap_or_default(),
                "unit": ir.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default(),
                "qty": ir.try_get::<Option<f64>, _>("qty").ok().flatten(),
                "remark": "",
            }))
            .collect();
        let data = row
            .map(|r| serde_json::to_value(row_to_notice(&r)).unwrap_or(Value::Null))
            .unwrap_or(Value::Null);
        let task_val = self.decorate_task(task).await?;
        Ok(json!({
            "task": task_val,
            "stageIndex": stage_idx,
            "reached": reached,
            "editable": reached && !published,
            "published": published,
            "status": status,
            "statusLabel": status_label,
            "purchaseItems": purchase_items,
            "data": data,
        }))
    }

    pub async fn save_notice(&self, task_id: &str, input: &Value) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用采购公告模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "NOTICE").unwrap_or(1) as i64;
        if task.stage < stage_idx {
            return Err(DomainError::BadRequest("请先发布前置阶段后再编制采购公告".into()));
        }
        if let Some(ex_row) = sqlx::query("SELECT version FROM procurement_notices WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            check_opt_version(input, ex_row.try_get("version").unwrap_or(0))?;
        }
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        let proc_time = parse_date_ms(input.get("procurementTime"))?;
        let contacts = input.get("contacts").and_then(|v| serde_json::to_string(v).ok());
        let phones = input
            .get("contactPhones")
            .and_then(|v| serde_json::to_string(v).ok());

        sqlx::query(
            r#"INSERT INTO procurement_notices (
                id, project_id, task_id, procurement_no, procurement_time, content,
                tech_quality, acceptance_method, payment_method, contacts, contact_phones,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)
            ON CONFLICT(task_id) DO UPDATE SET
                procurement_no = COALESCE(excluded.procurement_no, procurement_notices.procurement_no),
                procurement_time = COALESCE(excluded.procurement_time, procurement_notices.procurement_time),
                content = COALESCE(excluded.content, procurement_notices.content),
                tech_quality = COALESCE(excluded.tech_quality, procurement_notices.tech_quality),
                acceptance_method = COALESCE(excluded.acceptance_method, procurement_notices.acceptance_method),
                payment_method = COALESCE(excluded.payment_method, procurement_notices.payment_method),
                contacts = COALESCE(excluded.contacts, procurement_notices.contacts),
                contact_phones = COALESCE(excluded.contact_phones, procurement_notices.contact_phones),
                version = procurement_notices.version + 1,
                synced = 0,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&task.project_id)
        .bind(task_id)
        .bind(opt_str(input, &["procurementNo"]))
        .bind(proc_time)
        .bind(opt_str(input, &["content"]))
        .bind(opt_str(input, &["techQuality"]))
        .bind(opt_str(input, &["acceptanceMethod"]))
        .bind(opt_str(input, &["paymentMethod"]))
        .bind(contacts)
        .bind(phones)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM procurement_notices WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::Internal("保存采购公告失败".into()))?;
        Ok(serde_json::to_value(row_to_notice(&row)).unwrap_or(Value::Null))
    }

    pub async fn get_document(&self, task_id: &str) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用采购文件模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let notice_idx = chain.iter().position(|(k, _, _)| *k == "NOTICE").unwrap_or(1) as i64;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "DOCUMENT").unwrap_or(2) as i64;
        let reached = task.stage >= stage_idx;
        let published = task.stage > stage_idx;
        let (status, status_label) = stage_status_fields(published);
        let row = sqlx::query(
            "SELECT * FROM procurement_documents WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let notice_row = sqlx::query(
            "SELECT procurement_no, content FROM procurement_notices WHERE task_id = ? AND deleted = 0",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let notice_val = notice_row.map(|nr| json!({
            "procurementNo": nr.try_get::<Option<String>, _>("procurement_no").ok().flatten().unwrap_or_default(),
            "content": nr.try_get::<Option<String>, _>("content").ok().flatten().unwrap_or_default(),
            "techQuality": task.tech_quality,
            "acceptanceMethod": task.acceptance_method,
            "paymentMethod": task.payment_method,
        }));
        let total_rows = sqlx::query(
            "SELECT material_name, spec, unit, qty FROM procurement_total_items WHERE task_id = ? AND deleted = 0 ORDER BY sort_order ASC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let purchase_items: Vec<Value> = total_rows
            .into_iter()
            .map(|ir| json!({
                "materialName": ir.try_get::<String, _>("material_name").unwrap_or_default(),
                "spec": ir.try_get::<Option<String>, _>("spec").ok().flatten().unwrap_or_default(),
                "unit": ir.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default(),
                "qty": ir.try_get::<Option<f64>, _>("qty").ok().flatten(),
                "preTaxPrice": Value::Null,
                "taxRate": Value::Null,
                "unitPrice": Value::Null,
                "amount": Value::Null,
                "remark": "",
            }))
            .collect();
        let data = row
            .map(|r| serde_json::to_value(row_to_document(&r)).unwrap_or(Value::Null))
            .unwrap_or(Value::Null);
        let notice_completed = task.stage > notice_idx;
        let task_val = self.decorate_task(task).await?;
        Ok(json!({
            "task": task_val,
            "stageIndex": stage_idx,
            "noticeStageIndex": notice_idx,
            "noticeCompleted": notice_completed,
            "reached": reached,
            "editable": reached && !published,
            "published": published,
            "status": status,
            "statusLabel": status_label,
            "notice": notice_val,
            "purchaseItems": purchase_items,
            "data": data,
        }))
    }

    pub async fn save_document(&self, task_id: &str, input: &Value) -> DomainResult<Value> {
        let task = self
            .get_procurement_task(task_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购任务不存在".into()))?;
        if task.task_type != "SINGLE" {
            return Err(DomainError::BadRequest("仅「单项采购」类型的采购任务可使用采购文件模块".into()));
        }
        let chain = stage_chain(&task.task_type, task.pre_meeting_required)?;
        let stage_idx = chain.iter().position(|(k, _, _)| *k == "DOCUMENT").unwrap_or(2) as i64;
        if task.stage < stage_idx {
            return Err(DomainError::BadRequest("请先发布采购公告（采购公告已完成）后再编制采购文件".into()));
        }
        if let Some(ex_row) = sqlx::query("SELECT version FROM procurement_documents WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            check_opt_version(input, ex_row.try_get("version").unwrap_or(0))?;
        }
        let now = now_ms();
        let id = Uuid::new_v4().simple().to_string();
        let proc_time = parse_date_ms(input.get("procurementTime"))?;
        let deposit = num_from_val(input.get("responseDeposit"));
        sqlx::query(
            r#"INSERT INTO procurement_documents (
                id, project_id, task_id, procurement_time, response_deposit, quote_description,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)
            ON CONFLICT(task_id) DO UPDATE SET
                procurement_time = COALESCE(excluded.procurement_time, procurement_documents.procurement_time),
                response_deposit = COALESCE(excluded.response_deposit, procurement_documents.response_deposit),
                quote_description = COALESCE(excluded.quote_description, procurement_documents.quote_description),
                version = procurement_documents.version + 1,
                synced = 0,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&task.project_id)
        .bind(task_id)
        .bind(proc_time)
        .bind(deposit)
        .bind(opt_str(input, &["quoteDescription"]))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM procurement_documents WHERE task_id = ? AND deleted = 0")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::Internal("保存采购文件失败".into()))?;
        Ok(serde_json::to_value(row_to_document(&row)).unwrap_or(Value::Null))
    }

}
