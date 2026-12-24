use super::*;

impl LocalStore {

    pub(super) async fn hydrate_settlement_list_relations(&self, s: &mut Settlement) -> DomainResult<()> {
        if let Some(cid) = &s.contract_id {
            if let Some(r) = sqlx::query(
                "SELECT c.id, COALESCE(c.code, c.contract_code) AS code, c.name, c.supplier_id, sup.name AS sup_name
                 FROM contracts c
                 LEFT JOIN suppliers sup ON sup.id = c.supplier_id AND sup.deleted = 0
                 WHERE c.id = ? AND c.deleted = 0",
            )
            .bind(cid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            {
                let sup_id: Option<String> = r.try_get("supplier_id").ok().flatten();
                let sup_name: Option<String> = r.try_get("sup_name").ok().flatten();
                let supplier = sup_id.map(|sid| {
                    json!({
                        "id": sid,
                        "name": sup_name.unwrap_or_default(),
                    })
                });
                s.contract = Some(json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    "supplierId": r.try_get::<Option<String>, _>("supplier_id").ok().flatten(),
                    "supplier": supplier,
                }));
            }
        }
        if let Some(lr) = sqlx::query("SELECT * FROM settlement_ledgers WHERE settlement_id = ? AND deleted = 0 LIMIT 1")
            .bind(&s.id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            s.ledger_entry = Some(serde_json::to_value(row_to_settlement_ledger(&lr)?).unwrap_or(Value::Null));
        }
        Ok(())
    }

    pub(super) async fn hydrate_settlement_detail(&self, s: &mut Settlement) -> DomainResult<()> {
        if let Some(cid) = &s.contract_id {
            if let Some(c) = self.get_contract_detail(cid, None).await? {
                s.contract = Some(serde_json::to_value(&c).unwrap_or(Value::Null));
            }
        }
        let item_rows = sqlx::query(
            "SELECT i.*, mb.name AS mb_name, mb.spec AS mb_spec, mb.unit AS mb_unit
             FROM settlement_items i
             LEFT JOIN material_bases mb ON mb.id = i.material_base_id
             WHERE i.settlement_id = ?
             ORDER BY i.sort_order ASC, i.created_at ASC",
        )
        .bind(&s.id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut items = Vec::with_capacity(item_rows.len());
        for r in &item_rows {
            let mut it = row_to_settlement_item(r)?;
            if let Ok(Some(name)) = r.try_get::<Option<String>, _>("mb_name") {
                it.material_base = Some(json!({
                    "id": it.material_base_id,
                    "name": name,
                    "spec": r.try_get::<Option<String>, _>("mb_spec").ok().flatten(),
                    "unit": r.try_get::<Option<String>, _>("mb_unit").ok().flatten(),
                }));
            }
            items.push(it);
        }
        s.items = Some(items);

        if let Some(lr) = sqlx::query("SELECT * FROM settlement_ledgers WHERE settlement_id = ? AND deleted = 0 LIMIT 1")
            .bind(&s.id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            s.ledger_entry = Some(serde_json::to_value(row_to_settlement_ledger(&lr)?).unwrap_or(Value::Null));
        }
        let ro_rows = sqlx::query(
            "SELECT id, order_no, order_date, status FROM receipt_orders WHERE settlement_id = ? AND deleted = 0 ORDER BY order_date ASC",
        )
        .bind(&s.id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        s.receipt_orders = Some(
            ro_rows
                .iter()
                .map(|r| {
                    json!({
                        "id": r.try_get::<String, _>("id").unwrap_or_default(),
                        "orderNo": r.try_get::<String, _>("order_no").unwrap_or_default(),
                        "orderDate": r.try_get::<Option<String>, _>("order_date").ok().flatten(),
                        "status": r.try_get::<String, _>("status").unwrap_or_default(),
                    })
                })
                .collect(),
        );
        let inv_rows = sqlx::query(
            "SELECT id, invoice_no, invoice_date, amount_with_tax, status_code FROM invoices WHERE settlement_id = ? AND deleted = 0 ORDER BY invoice_date ASC",
        )
        .bind(&s.id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        s.invoices = Some(
            inv_rows
                .iter()
                .map(|r| {
                    json!({
                        "id": r.try_get::<String, _>("id").unwrap_or_default(),
                        "invoiceNo": r.try_get::<Option<String>, _>("invoice_no").ok().flatten(),
                        "invoiceDate": r.try_get::<Option<String>, _>("invoice_date").ok().flatten(),
                        "amountWithTax": r.try_get::<Option<f64>, _>("amount_with_tax").ok().flatten(),
                        "statusCode": r.try_get::<Option<String>, _>("status_code").ok().flatten(),
                    })
                })
                .collect(),
        );
        Ok(())
    }

    pub async fn list_settlements(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Settlement>, i64)> {
        let mut cq = QueryBuilder::<Sqlite>::new(
            "SELECT COUNT(*) FROM settlements s LEFT JOIN contracts c ON c.id = s.contract_id WHERE s.deleted = 0 AND s.project_id = ",
        );
        cq.push_bind(project_id.to_string());
        push_settlement_filters(&mut cq, query);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT s.* FROM settlements s LEFT JOIN contracts c ON c.id = s.contract_id WHERE s.deleted = 0 AND s.project_id = ",
        );
        q.push_bind(project_id.to_string());
        push_settlement_filters(&mut q, query);
        q.push(" ORDER BY s.created_at DESC, s.id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut list = rows
            .iter()
            .map(row_to_settlement)
            .collect::<DomainResult<Vec<_>>>()?;
        for s in &mut list {
            self.hydrate_settlement_list_relations(s).await?;
        }
        Ok((list, total))
    }

    pub async fn get_settlement(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Option<Settlement>> {
        let row = sqlx::query("SELECT * FROM settlements WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let mut s = row_to_settlement(&r)?;
        if let Some(pid) = project_id {
            if s.project_id != pid {
                return Ok(None);
            }
        }
        self.hydrate_settlement_detail(&mut s).await?;
        Ok(Some(s))
    }

    pub(super) async fn assert_month_unique_for_contract(
        &self,
        contract_id: Option<&str>,
        settle_date: Option<&str>,
        exclude_id: Option<&str>,
    ) -> DomainResult<()> {
        let (Some(cid), Some(sd)) = (
            contract_id.map(|s| s.trim()).filter(|s| !s.is_empty()),
            settle_date.map(|s| s.trim()).filter(|s| !s.is_empty()),
        ) else {
            return Ok(());
        };
        let proj_id: Option<String> = sqlx::query_scalar(
            "SELECT project_id FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(cid)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let start_day = match proj_id {
            Some(ref pid) => self.b2_project_start_day(pid).await,
            None => 1,
        };
        let Some(period) = period_key_of(start_day, Some(sd)) else {
            return Ok(());
        };
        let rows = sqlx::query(
            "SELECT id, code, settle_date FROM settlements WHERE contract_id = ? AND deleted = 0",
        )
        .bind(cid)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for r in rows {
            let rid: String = r.try_get("id").unwrap_or_default();
            if exclude_id == Some(rid.as_str()) {
                continue;
            }
            let r_date: Option<String> = r.try_get("settle_date").ok().flatten();
            if period_key_of(start_day, r_date.as_deref()).as_deref() == Some(period.as_str()) {
                let r_code: Option<String> = r.try_get("code").ok().flatten();
                return Err(DomainError::BadRequest(format!(
                    "该合同本期（账期 {}）已有结算单{}：同一合同同一结算期只允许一张结算单。",
                    period,
                    r_code.map(|c| format!("（{}）", c)).unwrap_or_default()
                )));
            }
        }
        Ok(())
    }

    pub(super) async fn check_over_settlement(
        &self,
        contract_id: Option<&str>,
        current_amount: f64,
        exclude_id: Option<&str>,
    ) -> DomainResult<Option<String>> {
        let Some(cid) = contract_id.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let policy = self
            .b2_get_sys_param("settlement.over_amount_policy", "WARN")
            .await
            .to_ascii_uppercase();
        if policy == "OFF" {
            return Ok(None);
        }
        let Some(limit) = self.contract_chain_amount(cid).await? else {
            return Ok(None);
        };
        let used = self.b2_chain_settled_total(cid, exclude_id).await?;
        let next_total = cms_calc::calc_round2(Some(used + current_amount));
        if next_total <= limit {
            return Ok(None);
        }
        let msg = format!(
            "累计结算金额（已结 {:.2} + 本次 {:.2} = {:.2}）超过合同当前金额（{:.2}）",
            used, current_amount, next_total, limit
        );
        if policy == "BLOCK" {
            return Err(DomainError::BadRequest(msg));
        }
        Ok(Some(msg))
    }

    pub(super) async fn check_over_settlement_qty(
        &self,
        contract_id: Option<&str>,
        items: &[(String, Option<f64>)],
        exclude_id: Option<&str>,
    ) -> DomainResult<Option<String>> {
        let Some(cid) = contract_id.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        if items.is_empty() {
            return Ok(None);
        }
        let policy = self
            .b2_get_sys_param("settlement.over_amount_policy", "WARN")
            .await
            .to_ascii_uppercase();
        if policy == "OFF" {
            return Ok(None);
        }
        let chain_ids = self.b2_contract_chain_ids(cid).await?;
        if chain_ids.is_empty() {
            return Ok(None);
        }
        // Baseline qty per materialBaseId on contract chain
        let mut bq = QueryBuilder::<Sqlite>::new(
            "SELECT material_base_id, qty FROM contract_materials WHERE deleted = 0 AND contract_id IN (",
        );
        for (i, id) in chain_ids.iter().enumerate() {
            if i > 0 {
                bq.push(", ");
            }
            bq.push_bind(id.clone());
        }
        bq.push(")");
        let brows = bq.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut baselines: HashMap<String, f64> = HashMap::new();
        for r in brows {
            let mid: String = r.try_get("material_base_id").unwrap_or_default();
            if let Some(q) = r.try_get::<Option<f64>, _>("qty").ok().flatten() {
                *baselines.entry(mid).or_insert(0.0) += q;
            }
        }
        if baselines.is_empty() {
            return Ok(None);
        }
        // Settled qty per materialBaseId on non-draft settlements excluding exclude_id
        let mut uq = QueryBuilder::<Sqlite>::new(
            "SELECT si.material_base_id, si.qty FROM settlement_items si JOIN settlements s ON s.id = si.settlement_id WHERE s.deleted = 0 AND (s.status_code IS NULL OR s.status_code <> 'DRAFT') AND s.contract_id IN (",
        );
        for (i, id) in chain_ids.iter().enumerate() {
            if i > 0 {
                uq.push(", ");
            }
            uq.push_bind(id.clone());
        }
        uq.push(")");
        if let Some(ex) = exclude_id {
            uq.push(" AND s.id <> ");
            uq.push_bind(ex.to_string());
        }
        let urows = uq.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut used: HashMap<String, f64> = HashMap::new();
        for r in urows {
            let mid: String = r.try_get("material_base_id").unwrap_or_default();
            let q = r.try_get::<Option<f64>, _>("qty").ok().flatten().unwrap_or(0.0);
            *used.entry(mid).or_insert(0.0) += q;
        }
        let mut incoming: HashMap<String, f64> = HashMap::new();
        for (mid, q) in items {
            *incoming.entry(mid.clone()).or_insert(0.0) += q.unwrap_or(0.0);
        }
        let mut overs = Vec::new();
        for (mid, q) in incoming {
            let Some(base) = baselines.get(&mid) else {
                continue;
            };
            let already = used.get(&mid).copied().unwrap_or(0.0);
            if already + q > *base {
                overs.push(format!("{}（已结 {} + 本单 {} ＞ 清单 {}）", mid, already, q, base));
            }
        }
        if overs.is_empty() {
            return Ok(None);
        }
        let msg = format!("结算量超过合同清单量：{}", overs.join("；"));
        if policy == "BLOCK" {
            return Err(DomainError::BadRequest(msg));
        }
        Ok(Some(msg))
    }

    pub async fn create_settlement(&self, data: &Value, project_id: &str) -> DomainResult<Settlement> {
        let status_code = opt_str(data, "statusCode")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "DRAFT".into());
        let contract_id = opt_str(data, "contractId").filter(|s| !s.is_empty());
        self.assert_contract_writable(contract_id.as_deref(), "新增结算单")
            .await?;
        if let Some(ref cid) = contract_id {
            let exists: Option<String> = sqlx::query_scalar(
                "SELECT id FROM contracts WHERE id = ? AND project_id = ? AND deleted = 0",
            )
            .bind(cid)
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if exists.is_none() {
                return Err(DomainError::BadRequest("合同不存在或不属于当前项目".into()));
            }
        }
        let settle_date = normalize_date_str(data.get("settleDate"));
        self.assert_month_unique_for_contract(contract_id.as_deref(), settle_date.as_deref(), None)
            .await?;

        let raw_items = data
            .get("items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut norm_items = Vec::with_capacity(raw_items.len());
        for (i, d) in raw_items.iter().enumerate() {
            norm_items.push(normalize_settlement_item(d, i)?);
        }

        let amount = json_num(data.get("amount"));
        let deduct_amount = json_num(data.get("deductAmount"));
        let actual_amount = json_num(data.get("actualAmount")).or_else(|| {
            if amount.is_some() || deduct_amount.is_some() {
                Some(cms_calc::calc_round2(Some(
                    amount.unwrap_or(0.0) - deduct_amount.unwrap_or(0.0),
                )))
            } else {
                None
            }
        });

        let is_draft = status_code == "DRAFT";
        let over_amount_warning = if !is_draft {
            self.check_over_settlement(contract_id.as_deref(), actual_amount.unwrap_or(0.0), None)
                .await?
        } else {
            None
        };
        let over_qty_warning = if !is_draft {
            let pairs: Vec<(String, Option<f64>)> = norm_items
                .iter()
                .map(|it| (it.material_base_id.clone(), it.qty))
                .collect();
            self.check_over_settlement_qty(contract_id.as_deref(), &pairs, None)
                .await?
        } else {
            None
        };

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO settlements (id, project_id, contract_id, code, type_code, amount, deduct_amount, actual_amount, settle_date, status_code, remark, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(project_id)
        .bind(&contract_id)
        .bind(opt_str(data, "code"))
        .bind(opt_str(data, "typeCode"))
        .bind(amount)
        .bind(deduct_amount)
        .bind(actual_amount)
        .bind(&settle_date)
        .bind(&status_code)
        .bind(opt_str(data, "remark"))
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        for it in &norm_items {
            let iid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO settlement_items (id, settlement_id, material_base_id, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, version, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?)",
            )
            .bind(&iid)
            .bind(&id)
            .bind(&it.material_base_id)
            .bind(it.qty)
            .bind(it.price_before_tax)
            .bind(it.tax_rate_pct)
            .bind(it.price_with_tax)
            .bind(it.total_with_tax)
            .bind(&it.remark)
            .bind(it.sort_order)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;

        if let Some(ref cid) = contract_id {
            let _ = self.b2_link_orphans_for_contract(cid).await;
            let _ = self.b2_sync_ledger_by_contract(cid).await;
        }

        let mut out = self
            .get_settlement(&id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("创建结算单后读取失败".into()))?;
        out.over_amount_warning = over_amount_warning;
        out.over_qty_warning = over_qty_warning;
        Ok(out)
    }

    pub async fn update_settlement(
        &self,
        id: &str,
        data: &Value,
        project_id: &str,
        strict_version: bool,
    ) -> DomainResult<Settlement> {
        let Some(before) = self.get_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算单不存在".into()));
        };
        if let Some(v) = data.get("version") {
            let provided = v.as_i64().ok_or_else(|| {
                DomainError::Conflict("缺少或非法的 version 字段（乐观锁），请刷新后重试".into())
            })?;
            if provided != before.version {
                return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
            }
        } else if strict_version {
            return Err(DomainError::Conflict("缺少 version 字段（乐观锁），请刷新后重试".into()));
        }

        self.assert_contract_writable(before.contract_id.as_deref(), "修改结算单")
            .await?;

        let new_contract_id = if data.get("contractId").is_some() {
            let cid = opt_str(data, "contractId").filter(|s| !s.is_empty());
            if let Some(ref c) = cid {
                let exists: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM contracts WHERE id = ? AND project_id = ? AND deleted = 0",
                )
                .bind(c)
                .bind(project_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                if exists.is_none() {
                    return Err(DomainError::BadRequest("合同不存在或不属于当前项目".into()));
                }
                self.assert_contract_writable(Some(c), "修改结算单").await?;
            }
            cid
        } else {
            before.contract_id.clone()
        };

        let new_status = if let Some(st) = opt_str(data, "statusCode").filter(|s| !s.is_empty()) {
            assert_settlement_progress(before.status_code.as_deref(), &st)?;
            st
        } else {
            before.status_code.clone().unwrap_or_else(|| "DRAFT".into())
        };

        let new_settle_date = if data.get("settleDate").is_some() {
            normalize_date_str(data.get("settleDate"))
        } else {
            before.settle_date.clone()
        };

        self.assert_month_unique_for_contract(
            new_contract_id.as_deref(),
            new_settle_date.as_deref(),
            Some(id),
        )
        .await?;

        let new_amount = if data.get("amount").is_some() {
            json_num(data.get("amount"))
        } else {
            before.amount
        };
        let new_deduct = if data.get("deductAmount").is_some() {
            json_num(data.get("deductAmount"))
        } else {
            before.deduct_amount
        };
        let new_actual = if data.get("actualAmount").is_some() {
            json_num(data.get("actualAmount"))
        } else if data.get("amount").is_some() || data.get("deductAmount").is_some() {
            Some(cms_calc::calc_round2(Some(
                new_amount.unwrap_or(0.0) - new_deduct.unwrap_or(0.0),
            )))
        } else {
            before.actual_amount
        };

        let before_is_draft = before.status_code.as_deref().unwrap_or("DRAFT") == "DRAFT";
        let result_is_draft = new_status == "DRAFT";
        if !result_is_draft && before_is_draft {
            if let Some(ref cid) = new_contract_id {
                let settled: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM final_settlements WHERE contract_id = ? AND status_code = 'SETTLED' AND deleted = 0 LIMIT 1",
                )
                .bind(cid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                if settled.is_some() {
                    return Err(DomainError::BadRequest(
                        "合同已完成总结算，月度结算不可再提交；如需调整请先作废总结算单".into(),
                    ));
                }
            }
        }

        let norm_items = if let Some(arr) = data.get("items").and_then(|v| v.as_array()) {
            let mut out = Vec::with_capacity(arr.len());
            for (i, d) in arr.iter().enumerate() {
                out.push(normalize_settlement_item(d, i)?);
            }
            Some(out)
        } else {
            None
        };

        let over_amount_warning = if !result_is_draft {
            self.check_over_settlement(new_contract_id.as_deref(), new_actual.unwrap_or(0.0), Some(id))
                .await?
        } else {
            None
        };
        let over_qty_warning = if !result_is_draft {
            let pairs: Vec<(String, Option<f64>)> = match &norm_items {
                Some(its) => its.iter().map(|it| (it.material_base_id.clone(), it.qty)).collect(),
                None => before
                    .items
                    .as_ref()
                    .map(|its| its.iter().map(|it| (it.material_base_id.clone(), it.qty)).collect())
                    .unwrap_or_default(),
            };
            self.check_over_settlement_qty(new_contract_id.as_deref(), &pairs, Some(id))
                .await?
        } else {
            None
        };

        let new_code = if data.get("code").is_some() {
            opt_str(data, "code")
        } else {
            before.code.clone()
        };
        let new_type = if data.get("typeCode").is_some() {
            opt_str(data, "typeCode")
        } else {
            before.type_code.clone()
        };
        let new_remark = if data.get("remark").is_some() {
            opt_str(data, "remark")
        } else {
            before.remark.clone()
        };

        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        if new_contract_id != before.contract_id {
            sqlx::query("UPDATE invoices SET settlement_id = NULL, version = version + 1, synced = 0, updated_at = ? WHERE settlement_id = ?")
                .bind(now)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            sqlx::query("UPDATE receipt_orders SET settlement_id = NULL, version = version + 1, synced = 0, updated_at = ? WHERE settlement_id = ?")
                .bind(now)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        let res = sqlx::query(
            "UPDATE settlements SET contract_id = ?, code = ?, type_code = ?, amount = ?, deduct_amount = ?, actual_amount = ?, settle_date = ?, status_code = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ?",
        )
        .bind(&new_contract_id)
        .bind(&new_code)
        .bind(&new_type)
        .bind(new_amount)
        .bind(new_deduct)
        .bind(new_actual)
        .bind(&new_settle_date)
        .bind(&new_status)
        .bind(&new_remark)
        .bind(now)
        .bind(id)
        .bind(before.version)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }

        if let Some(its) = &norm_items {
            sqlx::query("DELETE FROM settlement_items WHERE settlement_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            for it in its {
                let iid = Uuid::new_v4().simple().to_string();
                sqlx::query(
                    "INSERT INTO settlement_items (id, settlement_id, material_base_id, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, version, created_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?)",
                )
                .bind(&iid)
                .bind(id)
                .bind(&it.material_base_id)
                .bind(it.qty)
                .bind(it.price_before_tax)
                .bind(it.tax_rate_pct)
                .bind(it.price_with_tax)
                .bind(it.total_with_tax)
                .bind(&it.remark)
                .bind(it.sort_order)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
        }
        tx.commit().await.map_err(db_err)?;

        let mut affected = HashSet::new();
        if let Some(c) = before.contract_id {
            affected.insert(c);
        }
        if let Some(c) = new_contract_id {
            affected.insert(c);
        }
        for cid in affected {
            let _ = self.b2_link_orphans_for_contract(&cid).await;
            let _ = self.b2_sync_ledger_by_contract(&cid).await;
        }

        let mut out = self
            .get_settlement(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("更新结算单后读取失败".into()))?;
        out.over_amount_warning = over_amount_warning;
        out.over_qty_warning = over_qty_warning;
        Ok(out)
    }

    pub async fn reject_settlement(
        &self,
        id: &str,
        project_id: &str,
        version: Option<i64>,
    ) -> DomainResult<Settlement> {
        let Some(before) = self.get_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算单不存在".into()));
        };
        if let Some(v) = version {
            if v != before.version {
                return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
            }
        }
        self.assert_contract_writable(before.contract_id.as_deref(), "驳回结算单")
            .await?;
        assert_settlement_rejectable(before.status_code.as_deref())?;
        if let Some(ref cid) = before.contract_id {
            let settled: Option<String> = sqlx::query_scalar(
                "SELECT id FROM final_settlements WHERE contract_id = ? AND status_code = 'SETTLED' AND deleted = 0 LIMIT 1",
            )
            .bind(cid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if settled.is_some() {
                return Err(DomainError::BadRequest(
                    "合同已完成总结算，月度结算不可驳回；请先在总结算单上作废并回退已结算状态".into(),
                ));
            }
        }
        sqlx::query(
            "UPDATE settlements SET status_code = 'DRAFT', version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now_ms())
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if let Some(ref cid) = before.contract_id {
            let _ = self.b2_link_orphans_for_contract(cid).await;
            let _ = self.b2_sync_ledger_by_contract(cid).await;
        }
        self.get_settlement(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("驳回结算单后读取失败".into()))
    }

    pub async fn delete_settlement(&self, id: &str, project_id: &str) -> DomainResult<bool> {
        let Some(before) = self.get_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算单不存在".into()));
        };
        self.assert_contract_writable(before.contract_id.as_deref(), "删除结算单")
            .await?;
        if let Some(ref cid) = before.contract_id {
            let settled: Option<String> = sqlx::query_scalar(
                "SELECT id FROM final_settlements WHERE contract_id = ? AND status_code = 'SETTLED' AND deleted = 0 LIMIT 1",
            )
            .bind(cid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if settled.is_some() {
                return Err(DomainError::BadRequest(
                    "合同已完成总结算，月度结算不可删除；请先在总结算单上作废并回退已结算状态".into(),
                ));
            }
        }
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("UPDATE invoices SET settlement_id = NULL, version = version + 1, synced = 0, updated_at = ? WHERE settlement_id = ?")
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query("UPDATE receipt_orders SET settlement_id = NULL, version = version + 1, synced = 0, updated_at = ? WHERE settlement_id = ?")
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query("UPDATE settlement_ledgers SET settlement_id = NULL, version = version + 1, synced = 0, updated_at = ? WHERE settlement_id = ?")
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query(
            "UPDATE settlements SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;

        if let Some(ref cid) = before.contract_id {
            let _ = self.b2_sync_ledger_by_contract(cid).await;
        }
        Ok(true)
    }
}
