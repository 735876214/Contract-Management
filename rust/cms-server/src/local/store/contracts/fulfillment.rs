use super::*;

impl LocalStore {

    pub async fn fulfillment_summary(&self, contract_id: &str, project_id: &str) -> DomainResult<Value> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        let chain_ids = self.b2_contract_chain_ids(contract_id).await?;
        let gated = self.require_confirmed_daily().await;
        let current_amount = self.contract_chain_amount(contract_id).await?;

        let mut ord_q = QueryBuilder::<Sqlite>::new(
            "SELECT qty FROM contract_materials WHERE deleted = 0 AND contract_id IN (",
        );
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                ord_q.push(", ");
            }
            ord_q.push_bind(cid.clone());
        }
        ord_q.push(")");
        let ord_rows = ord_q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let ordered_qty: Option<f64> = if ord_rows.is_empty()
            || ord_rows
                .iter()
                .any(|r| r.try_get::<Option<f64>, _>("qty").ok().flatten().is_none())
        {
            None
        } else {
            let sum: f64 = ord_rows
                .iter()
                .filter_map(|r| r.try_get::<Option<f64>, _>("qty").ok().flatten())
                .sum();
            Some(cms_calc::calc_round4(Some(sum)))
        };

        let mut daily_q = QueryBuilder::<Sqlite>::new(
            "SELECT COALESCE(SUM(settle_qty), 0.0) FROM daily_reports WHERE deleted = 0 AND project_id = ",
        );
        daily_q.push_bind(project_id.to_string());
        daily_q.push(" AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                daily_q.push(", ");
            }
            daily_q.push_bind(cid.clone());
        }
        daily_q.push(")");
        if gated {
            daily_q.push(" AND confirm_status_code = 'CONFIRMED'");
        }
        let daily_sum: f64 = daily_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        let received_qty = cms_calc::calc_round4(Some(daily_sum));

        let settled_amount = self.b2_chain_settled_total(contract_id, None).await?;

        let mut pay_q = QueryBuilder::<Sqlite>::new(
            "SELECT COALESCE(SUM(amount), 0.0) FROM payment_records WHERE deleted = 0 AND project_id = ",
        );
        pay_q.push_bind(project_id.to_string());
        pay_q.push(" AND (status_code IS NULL OR status_code NOT IN ('FAILED', 'REFUNDED')) AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                pay_q.push(", ");
            }
            pay_q.push_bind(cid.clone());
        }
        pay_q.push(")");
        let paid_raw: f64 = pay_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        let paid_amount = cms_calc::calc_round2(Some(paid_raw));

        let mut inv_q = QueryBuilder::<Sqlite>::new(
            "SELECT COALESCE(SUM(amount_with_tax), 0.0) FROM invoices WHERE deleted = 0 AND project_id = ",
        );
        inv_q.push_bind(project_id.to_string());
        inv_q.push(" AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED')) AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                inv_q.push(", ");
            }
            inv_q.push_bind(cid.clone());
        }
        inv_q.push(")");
        let inv_raw: f64 = inv_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        let invoiced_amount = cms_calc::calc_round2(Some(inv_raw));

        let milestones = self.list_milestones(contract_id, project_id).await?;
        let ratio_opt = |num: f64, den: Option<f64>| -> Option<f64> {
            match den {
                Some(d) if d > 0.0 => Some(cms_calc::calc_round4(Some(num / d))),
                _ => None,
            }
        };

        Ok(json!({
            "contractId": contract_id,
            "chainIds": chain_ids,
            "currentAmount": current_amount,
            "orderedQty": ordered_qty,
            "receivedQty": received_qty,
            "dailyQty": received_qty,
            "settledAmount": settled_amount,
            "paidAmount": paid_amount,
            "invoicedAmount": invoiced_amount,
            "receivedRatio": ratio_opt(received_qty, ordered_qty),
            "settledRatio": ratio_opt(settled_amount, current_amount),
            "paidVsSettledRatio": ratio_opt(paid_amount, if settled_amount > 0.0 { Some(settled_amount) } else { None }),
            "paidVsContractRatio": ratio_opt(paid_amount, current_amount),
            "invoiceRatio": ratio_opt(invoiced_amount, current_amount),
            "remainingToReceiveQty": ordered_qty.map(|o| cms_calc::calc_round4(Some(o - received_qty))),
            "remainingToSettleAmount": current_amount.map(|ca| cms_calc::calc_round2(Some(ca - settled_amount))),
            "unpaidAmount": cms_calc::calc_round2(Some(settled_amount - paid_amount)),
            "hasReceiptNoSettlement": received_qty > 0.0 && settled_amount <= 0.0,
            "hasSettlementNoPayment": settled_amount > 0.0 && paid_amount <= 0.0,
            "milestones": milestones,
        }))
    }

    pub async fn list_milestones(
        &self,
        contract_id: &str,
        project_id: &str,
    ) -> DomainResult<Vec<ContractFulfillment>> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        let rows = sqlx::query(
            "SELECT * FROM contract_fulfillments WHERE contract_id = ? AND project_id = ? AND deleted = 0 ORDER BY plan_date ASC, created_at ASC",
        )
        .bind(contract_id)
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let today = Utc::now().date_naive();
        rows.iter().map(|r| row_to_fulfillment(r, today)).collect()
    }

    pub async fn create_milestone(
        &self,
        contract_id: &str,
        data: &Value,
        project_id: &str,
        user_id: Option<&str>,
    ) -> DomainResult<ContractFulfillment> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        self.assert_contract_writable(Some(contract_id), "新增履约节点")
            .await?;
        let name = str_field(data, "name")
            .ok_or_else(|| DomainError::BadRequest("履约节点名称不能为空".into()))?;
        let status_code = opt_str(data, "statusCode").filter(|s| !s.is_empty());
        if let Some(ref st) = status_code {
            if !matches!(st.as_str(), "PENDING" | "DONE" | "SKIPPED") {
                return Err(DomainError::BadRequest(
                    "履约节点状态取值非法（PENDING / DONE / SKIPPED）".into(),
                ));
            }
        }
        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO contract_fulfillments (id, project_id, contract_id, name, plan_date, actual_date, owner, status_code, remark, created_by, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(project_id)
        .bind(contract_id)
        .bind(&name)
        .bind(normalize_date_str(data.get("planDate")))
        .bind(normalize_date_str(data.get("actualDate")))
        .bind(opt_str(data, "owner"))
        .bind(&status_code)
        .bind(opt_str(data, "remark"))
        .bind(user_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        let r = sqlx::query("SELECT * FROM contract_fulfillments WHERE id = ?")
            .bind(&id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        row_to_fulfillment(&r, Utc::now().date_naive())
    }

    pub async fn update_milestone(
        &self,
        contract_id: &str,
        milestone_id: &str,
        data: &Value,
        project_id: &str,
    ) -> DomainResult<ContractFulfillment> {
        let Some(r) = sqlx::query(
            "SELECT * FROM contract_fulfillments WHERE id = ? AND contract_id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(milestone_id)
        .bind(contract_id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        else {
            return Err(DomainError::NotFound("履约节点不存在".into()));
        };
        let existing = row_to_fulfillment(&r, Utc::now().date_naive())?;
        let provided = data
            .get("version")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| DomainError::Conflict("缺少 version 字段（乐观锁），请刷新后重试".into()))?;
        if provided != existing.version {
            return Err(DomainError::Conflict(
                "数据已被其他用户修改，请刷新后重试".into(),
            ));
        }
        self.assert_contract_writable(Some(contract_id), "修改履约节点")
            .await?;

        let status_code = if data.get("statusCode").is_some() {
            let st = opt_str(data, "statusCode").filter(|s| !s.is_empty());
            if let Some(ref s) = st {
                if !matches!(s.as_str(), "PENDING" | "DONE" | "SKIPPED") {
                    return Err(DomainError::BadRequest(
                        "履约节点状态取值非法（PENDING / DONE / SKIPPED）".into(),
                    ));
                }
            }
            st
        } else {
            existing.status_code
        };
        let name = str_field(data, "name").unwrap_or(existing.name);
        let plan_date = if data.get("planDate").is_some() {
            normalize_date_str(data.get("planDate"))
        } else {
            existing.plan_date
        };
        let actual_date = if data.get("actualDate").is_some() {
            normalize_date_str(data.get("actualDate"))
        } else {
            existing.actual_date
        };
        let owner = if data.get("owner").is_some() {
            opt_str(data, "owner")
        } else {
            existing.owner
        };
        let remark = if data.get("remark").is_some() {
            opt_str(data, "remark")
        } else {
            existing.remark
        };
        let res = sqlx::query(
            "UPDATE contract_fulfillments SET name = ?, plan_date = ?, actual_date = ?, owner = ?, status_code = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ?",
        )
        .bind(&name)
        .bind(&plan_date)
        .bind(&actual_date)
        .bind(&owner)
        .bind(&status_code)
        .bind(&remark)
        .bind(now_ms())
        .bind(milestone_id)
        .bind(existing.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict(
                "数据已被其他用户修改，请刷新后重试".into(),
            ));
        }
        let updated = sqlx::query("SELECT * FROM contract_fulfillments WHERE id = ?")
            .bind(milestone_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        row_to_fulfillment(&updated, Utc::now().date_naive())
    }

    pub async fn delete_milestone(
        &self,
        contract_id: &str,
        milestone_id: &str,
        project_id: &str,
    ) -> DomainResult<bool> {
        let hit: Option<String> = sqlx::query_scalar(
            "SELECT id FROM contract_fulfillments WHERE id = ? AND contract_id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(milestone_id)
        .bind(contract_id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if hit.is_none() {
            return Err(DomainError::NotFound("履约节点不存在".into()));
        }
        self.assert_contract_writable(Some(contract_id), "删除履约节点")
            .await?;
        sqlx::query(
            "UPDATE contract_fulfillments SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now_ms())
        .bind(milestone_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    // ==================== Export Word / Template / Import ====================

    pub async fn export_contract_word(
        &self,
        id: &str,
        project_id: &str,
    ) -> DomainResult<(Vec<u8>, String)> {
        let Some(c) = self.get_contract_detail(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        let is_draft = c.status.as_deref() == Some("DRAFT")
            || (c.status.is_none()
                && matches!(c.exec_status.as_deref(), None | Some("DRAFT") | Some("")));
        if is_draft {
            return Err(DomainError::BadRequest(
                "草稿中的合同不可导出，请先发布后再导出 Word 文件".into(),
            ));
        }
        let tpl_id = c
            .template_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DomainError::BadRequest("该合同未关联合同模板，无法导出".into()))?;

        // Try loading template file_url if a .docx template exists
        let tpl_row = sqlx::query(
            "SELECT name, file_url, content FROM contract_templates WHERE id = ? AND deleted = 0",
        )
        .bind(tpl_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;

        let mut sup_name = String::new();
        if let Some(ref snap) = c.supplier_snapshot {
            if let Ok(v) = serde_json::from_str::<Value>(snap) {
                sup_name = v
                    .get("name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
            }
        }
        if sup_name.is_empty() {
            if let Some(ref s) = c.supplier {
                sup_name = s
                    .get("name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
            }
        }

        let mat_rows = sqlx::query(
            "SELECT cm.unit, cm.qty, cm.price_before_tax, cm.tax_rate_pct, cm.price_with_tax, cm.total_with_tax, mb.name, mb.spec
             FROM contract_materials cm
             LEFT JOIN material_bases mb ON mb.id = cm.material_base_id
             WHERE cm.contract_id = ? AND cm.deleted = 0
             ORDER BY cm.sort_order ASC",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        if let Some(ref tr) = tpl_row {
            if let Some(file_url) = tr.try_get::<Option<String>, _>("file_url").ok().flatten().filter(|s| !s.is_empty()) {
                let key = file_url.trim_start_matches("/api/files/").trim_start_matches('/');
                if let Some(abs) = safe_join(&self.files_dir, key) {
                    if let Ok(tpl_bytes) = tokio::fs::read(&abs).await {
                        let mut repl = HashMap::new();
                        repl.insert("合同编号".into(), c.code.clone().unwrap_or_default());
                        repl.insert("合同名称".into(), c.name.clone());
                        repl.insert(
                            "合同额".into(),
                            c.amount.map(|v| format!("{:.2}", v)).unwrap_or_default(),
                        );
                        repl.insert(
                            "合同额大写".into(),
                            cms_calc::calc_amount_to_chinese_capital(
                                &c.amount.unwrap_or(0.0).to_string(),
                            ),
                        );
                        repl.insert("供应商名称".into(), sup_name.clone());
                        repl.insert("乙方名称".into(), sup_name.clone());
                        repl.insert(
                            "签订日期".into(),
                            c.sign_date.clone().unwrap_or_default(),
                        );
                        if let Ok(rendered) = ooxml::render_docx_template_bytes(&tpl_bytes, &repl) {
                            return Ok((rendered, format!("{}.docx", c.name)));
                        }
                    }
                }
            }
        }

        // Fallback / standalone DOCX generation from contract + supplier snapshot + materials + clauses
        let mut paras = vec![
            format!("合同编号：{}", c.code.as_deref().unwrap_or("")),
            format!("合同名称：{}", c.name),
            format!("供应商：{}", sup_name),
            format!(
                "合同金额：{} 元（大写：{}）",
                c.amount.map(|v| format!("{:.2}", v)).unwrap_or_else(|| "0.00".into()),
                cms_calc::calc_amount_to_chinese_capital(&c.amount.unwrap_or(0.0).to_string())
            ),
            format!("签订日期：{}", c.sign_date.as_deref().unwrap_or("")),
        ];
        if !mat_rows.is_empty() {
            paras.push("【合同物资清单】".into());
            for (i, mr) in mat_rows.iter().enumerate() {
                let mn: String = mr.try_get::<Option<String>, _>("name").ok().flatten().unwrap_or_default();
                let sp: String = mr.try_get::<Option<String>, _>("spec").ok().flatten().unwrap_or_default();
                let un: String = mr.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default();
                let q: Option<f64> = mr.try_get("qty").ok().flatten();
                let tot: Option<f64> = mr.try_get("total_with_tax").ok().flatten();
                paras.push(format!(
                    "{}. {} / {} | 单位: {} | 数量: {} | 含税合价: {}",
                    i + 1,
                    mn,
                    sp,
                    un,
                    q.map(|v| v.to_string()).unwrap_or_default(),
                    tot.map(|v| format!("{:.2}", v)).unwrap_or_default()
                ));
            }
        }
        let bytes = ooxml::write_docx_from_text(&c.name, &paras)
            .map_err(DomainError::Internal)?;
        Ok((bytes, format!("{}.docx", c.name)))
    }

    pub async fn contract_template_xlsx(&self) -> DomainResult<(Vec<u8>, String)> {
        let bytes = ooxml::write_xlsx(
            "数据",
            &[
                "合同编号",
                "合同名称",
                "合同类型",
                "供应商",
                "签订日期",
                "合同额",
                "税率(%)",
                "备注",
            ],
            &[vec![
                "HT-2026-0001".into(),
                "螺纹钢采购合同".into(),
                "采购合同".into(),
                "某某钢铁贸易有限公司".into(),
                "2026-08-20".into(),
                "6900000".into(),
                "13".into(),
                "示例行：导入时自动忽略".into(),
            ]],
        )
        .map_err(DomainError::Internal)?;
        Ok((bytes, "合同台账导入模板.xlsx".into()))
    }

    pub async fn import_contracts(
        &self,
        bytes: &[u8],
        file_name: &str,
        project_id: &str,
        user_id: Option<&str>,
        validate_only: bool,
    ) -> DomainResult<Value> {
        let rows = ooxml::read_xlsx_or_csv(bytes, file_name).map_err(DomainError::BadRequest)?;
        if rows.len() <= 1 {
            return Ok(json!({
                "total": 0,
                "created": 0,
                "updated": 0,
                "errors": [],
                "valid": true,
            }));
        }
        let headers = &rows[0];
        let col_idx = |name: &str| headers.iter().position(|h| h.trim() == name);
        let idx_code = col_idx("合同编号");
        let idx_name = col_idx("合同名称");
        let idx_type = col_idx("合同类型");
        let idx_sup = col_idx("供应商");
        let idx_date = col_idx("签订日期");
        let idx_amt = col_idx("合同额");
        let idx_tax = col_idx("税率(%)");
        let idx_remark = col_idx("备注");

        let type_opts = self.b2_dict_options("contract_type", None).await;
        let mut seen_codes: HashSet<String> = HashSet::new();
        let mut errors: Vec<Value> = Vec::new();
        let mut plans: Vec<Value> = Vec::new();
        let mut total = 0usize;

        for (ri, r) in rows.iter().enumerate().skip(1) {
            // Skip template example row (row 2 when remark starts with 示例行)
            if ri == 1
                && idx_remark
                    .and_then(|i| r.get(i))
                    .map(|s| s.contains("示例行"))
                    .unwrap_or(false)
            {
                continue;
            }
            total += 1;
            let row_no = ri + 1;
            let cell = |idx: Option<usize>| -> String {
                idx.and_then(|i| r.get(i))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default()
            };
            let code = cell(idx_code);
            if code.is_empty() {
                errors.push(json!({ "row": row_no, "field": "合同编号", "message": "合同编号为必填项" }));
                continue;
            }
            if !seen_codes.insert(code.clone()) {
                errors.push(json!({ "row": row_no, "field": "合同编号", "message": format!("批内重复：合同编号 {}", code) }));
                continue;
            }
            if self.check_contract_code(&code, None).await? {
                errors.push(json!({ "row": row_no, "field": "合同编号", "message": format!("合同编号 {} 已存在", code) }));
                continue;
            }
            let sup_name = cell(idx_sup);
            if sup_name.is_empty() {
                errors.push(json!({ "row": row_no, "field": "供应商", "message": "供应商为必填项" }));
                continue;
            }
            let sup_row = sqlx::query(
                "SELECT id, status FROM suppliers WHERE name = ? AND deleted = 0 LIMIT 1",
            )
            .bind(&sup_name)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            let Some(sr) = sup_row else {
                errors.push(json!({ "row": row_no, "field": "供应商", "message": format!("供应商库中不存在「{}」", sup_name) }));
                continue;
            };
            let sup_status: i64 = sr.try_get("status").unwrap_or(1);
            if sup_status == 0 {
                errors.push(json!({ "row": row_no, "field": "供应商", "message": format!("供应商「{}」已停用，不可导入合同", sup_name) }));
                continue;
            }
            let sup_id: String = sr.try_get("id").unwrap_or_default();
            let amt_str = cell(idx_amt);
            let Some(amt) = cms_calc::calc_num(&amt_str) else {
                errors.push(json!({ "row": row_no, "field": "合同额", "message": "合同额为必填数字" }));
                continue;
            };
            let tax_str = cell(idx_tax);
            let tax = if tax_str.is_empty() {
                None
            } else {
                cms_calc::calc_num(&tax_str)
            };
            let type_raw = cell(idx_type);
            let type_code = if type_raw.is_empty() {
                None
            } else if let Some((tc, _, _)) = type_opts
                .iter()
                .find(|(c, n, _)| c == &type_raw || n == &type_raw)
            {
                Some(tc.clone())
            } else if type_opts.is_empty() {
                Some(type_raw)
            } else {
                errors.push(json!({ "row": row_no, "field": "合同类型", "message": format!("合同类型「{}」在字典里找不到", type_raw) }));
                continue;
            };
            let name = {
                let n = cell(idx_name);
                if n.is_empty() { code.clone() } else { n }
            };
            let sign_date = cell(idx_date);
            let remark = cell(idx_remark);
            plans.push(json!({
                "code": code,
                "name": name,
                "typeCode": type_code,
                "supplierId": sup_id,
                "signDate": if sign_date.is_empty() { Value::Null } else { Value::String(sign_date) },
                "amount": amt,
                "taxRatePct": tax,
                "remark": if remark.is_empty() { Value::Null } else { Value::String(remark) },
                "autoName": false,
            }));
        }

        if validate_only {
            return Ok(json!({
                "total": total,
                "created": if errors.is_empty() { plans.len() } else { 0 },
                "updated": 0,
                "errors": errors,
                "valid": errors.is_empty(),
            }));
        }
        if !errors.is_empty() {
            return Err(DomainError::BadRequest(
                errors
                    .iter()
                    .filter_map(|e| e.get("message").and_then(|v| v.as_str()))
                    .collect::<Vec<_>>()
                    .join("；"),
            ));
        }
        for p in &plans {
            self.create_contract_full(p, Some(project_id), user_id, true)
                .await?;
        }
        Ok(json!({
            "created": plans.len(),
            "errors": [],
        }))
    }
}
