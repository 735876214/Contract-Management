use super::*;

impl LocalStore {

    pub(super) async fn load_items_from_linked_receipts(
        &self,
        settlement_id: &str,
    ) -> DomainResult<(Vec<DailyAggSource>, usize, usize, usize, Vec<String>)> {
        let orders = sqlx::query(
            "SELECT id, order_no FROM receipt_orders WHERE settlement_id = ? AND deleted = 0 ORDER BY order_date ASC, order_no ASC",
        )
        .bind(settlement_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let order_count = orders.len();
        let mut all_sources = Vec::new();
        let mut detail_row_count = 0usize;
        let mut daily_fallback_order_count = 0usize;
        let mut orders_without_items = Vec::new();

        for o in &orders {
            let oid: String = o.try_get("id").unwrap_or_default();
            let ono: String = o.try_get("order_no").unwrap_or_default();
            let drows = sqlx::query(
                "SELECT material_id, received_qty, price_before_tax, tax_rate_pct, price_with_tax, total_price
                 FROM receipt_order_details WHERE order_id = ? ORDER BY sort_order ASC, created_at ASC",
            )
            .bind(&oid)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

            let from_details: Vec<DailyAggSource> = drows
                .iter()
                .filter_map(|r| {
                    let mid: Option<String> = r.try_get("material_id").ok().flatten();
                    let mid = mid.filter(|s| !s.trim().is_empty())?;
                    Some(DailyAggSource {
                        material_base_id: Some(mid),
                        material_name: None,
                        receipt_no: Some(ono.clone()),
                        settle_qty: r.try_get("received_qty").ok().flatten(),
                        price_before_tax: r.try_get("price_before_tax").ok().flatten(),
                        tax_rate_pct: r.try_get("tax_rate_pct").ok().flatten(),
                        price_after_tax: r.try_get("price_with_tax").ok().flatten(),
                        amount_before_tax: None,
                        amount_after_tax: r.try_get("total_price").ok().flatten(),
                    })
                })
                .collect();

            if !from_details.is_empty() {
                detail_row_count += from_details.len();
                all_sources.extend(from_details);
                continue;
            }

            let daily_rows = sqlx::query(
                "SELECT material_base_id, material_name, receipt_no, settle_qty, price_before_tax, tax_rate_pct, price_after_tax, amount_before_tax, amount_after_tax
                 FROM daily_reports WHERE receipt_order_id = ? AND deleted = 0",
            )
            .bind(&oid)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
            let from_daily: Vec<DailyAggSource> = daily_rows
                .iter()
                .filter_map(|r| {
                    let mid: Option<String> = r.try_get("material_base_id").ok().flatten();
                    let mid = mid.filter(|s| !s.trim().is_empty())?;
                    Some(DailyAggSource {
                        material_base_id: Some(mid),
                        material_name: r.try_get("material_name").ok().flatten(),
                        receipt_no: r.try_get("receipt_no").ok().flatten(),
                        settle_qty: r.try_get("settle_qty").ok().flatten(),
                        price_before_tax: r.try_get("price_before_tax").ok().flatten(),
                        tax_rate_pct: r.try_get("tax_rate_pct").ok().flatten(),
                        price_after_tax: r.try_get("price_after_tax").ok().flatten(),
                        amount_before_tax: r.try_get("amount_before_tax").ok().flatten(),
                        amount_after_tax: r.try_get("amount_after_tax").ok().flatten(),
                    })
                })
                .collect();
            if !from_daily.is_empty() {
                daily_fallback_order_count += 1;
                all_sources.extend(from_daily);
                continue;
            }
            if orders_without_items.len() < 5 {
                orders_without_items.push(ono);
            }
        }
        Ok((
            all_sources,
            order_count,
            detail_row_count,
            daily_fallback_order_count,
            orders_without_items,
        ))
    }

    pub async fn preview_items_from_receipts(&self, id: &str, project_id: &str) -> DomainResult<Value> {
        let Some(s) = self.get_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算单不存在".into()));
        };
        let (sources, order_count, detail_count, fallback_count, without_items) =
            self.load_items_from_linked_receipts(id).await?;
        let built = build_items_from_daily_rows(&sources, "来自收领单");
        let diff = s
            .actual_amount
            .map(|ha| cms_calc::calc_round2(Some(built.amount - ha)));
        let items_json: Vec<Value> = built
            .items
            .iter()
            .map(|it| {
                json!({
                    "materialBaseId": it.material_base_id,
                    "qty": it.qty,
                    "priceBeforeTax": it.price_before_tax,
                    "taxRatePct": it.tax_rate_pct,
                    "priceWithTax": it.price_with_tax,
                    "totalWithTax": it.total_with_tax,
                    "remark": it.remark,
                    "sortOrder": it.sort_order,
                })
            })
            .collect();
        Ok(json!({
            "settlementId": s.id,
            "code": s.code,
            "contractId": s.contract_id,
            "headerAmount": s.actual_amount,
            "itemsAmount": built.amount,
            "itemsTotal": built.amount,
            "diff": diff,
            "items": items_json,
            "receiptOrderCount": order_count,
            "detailRowCount": detail_count,
            "dailyFallbackOrderCount": fallback_count,
            "ordersWithoutItems": without_items,
            "skippedRowCount": built.skipped_row_count,
            "skippedNames": built.skipped_names,
            "skippedNoQtyRowCount": built.skipped_no_qty_row_count,
            "skippedNetZeroRowCount": built.skipped_net_zero_row_count,
            "skippedInvalidPriceRowCount": built.skipped_invalid_price_row_count,
            "warnings": [],
        }))
    }

    pub async fn rebuild_items_from_receipts(&self, id: &str, project_id: &str) -> DomainResult<Value> {
        let Some(s) = self.get_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("结算单不存在".into()));
        };
        self.assert_contract_writable(s.contract_id.as_deref(), "按收领单带出结算明细")
            .await?;
        let (sources, order_count, detail_count, fallback_count, without_items) =
            self.load_items_from_linked_receipts(id).await?;
        if order_count == 0 {
            return Err(DomainError::BadRequest(
                "该结算单还没有挂接收领单，无法带出明细；请先在收领单上选择结算单".into(),
            ));
        }
        let built = build_items_from_daily_rows(&sources, "来自收领单");
        if built.items.is_empty() {
            return Err(DomainError::BadRequest(
                "已挂收领单带不出可用明细，请先在收领单上补全物资与实收数量".into(),
            ));
        }
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM settlement_items WHERE settlement_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        for it in &built.items {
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
        tx.commit().await.map_err(db_err)?;

        let updated = self
            .get_settlement(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("重建明细后读取失败".into()))?;
        let diff = s
            .actual_amount
            .map(|ha| cms_calc::calc_round2(Some(built.amount - ha)));
        Ok(json!({
            "settlementId": s.id,
            "code": s.code,
            "contractId": s.contract_id,
            "headerAmount": s.actual_amount,
            "itemsAmount": built.amount,
            "itemsTotal": built.amount,
            "diff": diff,
            "items": updated.items.unwrap_or_default(),
            "receiptOrderCount": order_count,
            "detailRowCount": detail_count,
            "dailyFallbackOrderCount": fallback_count,
            "ordersWithoutItems": without_items,
            "saved": true,
        }))
    }

    pub async fn preview_previous_period(&self, project_id: &str, ref_date: Option<&str>) -> DomainResult<Value> {
        let start_day = self.b2_project_start_day(project_id).await;
        let ref_d = ref_date
            .and_then(parse_date_ymd)
            .unwrap_or_else(|| Utc::now().date_naive());
        let period = previous_settlement_period(start_day, ref_d);
        let gated = self.require_confirmed_daily().await;
        let s_str = format_ymd(period.start);
        let e_str = format_ymd(period.end_exclusive);

        let sql = if gated {
            "SELECT id, contract_id FROM daily_reports WHERE deleted = 0 AND project_id = ? AND contract_id IS NOT NULL AND substr(entry_date, 1, 10) >= ? AND substr(entry_date, 1, 10) < ? AND confirm_status_code = 'CONFIRMED'"
        } else {
            "SELECT id, contract_id FROM daily_reports WHERE deleted = 0 AND project_id = ? AND contract_id IS NOT NULL AND substr(entry_date, 1, 10) >= ? AND substr(entry_date, 1, 10) < ?"
        };
        let rows = sqlx::query(sql)
            .bind(project_id)
            .bind(&s_str)
            .bind(&e_str)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let contract_ids: Vec<String> = {
            let mut seen = HashSet::new();
            rows.iter()
                .filter_map(|r| r.try_get::<Option<String>, _>("contract_id").ok().flatten())
                .filter(|c| seen.insert(c.clone()))
                .collect()
        };
        let mut done = HashSet::new();
        if !contract_ids.is_empty() {
            let existing = sqlx::query(
                "SELECT contract_id FROM settlements WHERE deleted = 0 AND project_id = ? AND contract_id IS NOT NULL AND substr(settle_date, 1, 10) >= ? AND substr(settle_date, 1, 10) < ?",
            )
            .bind(project_id)
            .bind(&s_str)
            .bind(&e_str)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
            for r in existing {
                if let Ok(Some(cid)) = r.try_get::<Option<String>, _>("contract_id") {
                    done.insert(cid);
                }
            }
        }
        let pending: Vec<String> = contract_ids.into_iter().filter(|c| !done.contains(c)).collect();
        let unlinked_receipts: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM receipt_orders WHERE deleted = 0 AND project_id = ? AND settlement_id IS NULL AND substr(order_date, 1, 10) >= ? AND substr(order_date, 1, 10) < ?",
        )
        .bind(project_id)
        .bind(&s_str)
        .bind(&e_str)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        Ok(json!({
            "period": period.month,
            "month": period.month,
            "startDate": format_ymd(period.start),
            "endDate": format_ymd(period.end),
            "startDay": start_day,
            "dailyRowCount": rows.len(),
            "orderCount": rows.len(),
            "unlinkedReceiptCount": unlinked_receipts,
            "contractsPending": pending.len(),
            "pendingContracts": pending.len(),
            "contracts": pending,
            "empty": rows.is_empty(),
        }))
    }

    pub async fn generate_for_period(
        &self,
        project_id: &str,
        ref_date: Option<&str>,
        contract_id_filter: Option<&str>,
    ) -> DomainResult<Value> {
        let start_day = self.b2_project_start_day(project_id).await;
        let ref_d = ref_date
            .and_then(parse_date_ymd)
            .unwrap_or_else(|| Utc::now().date_naive());
        let period = previous_settlement_period(start_day, ref_d);
        let gated = self.require_confirmed_daily().await;
        let s_str = format_ymd(period.start);
        let e_str = format_ymd(period.end_exclusive);

        let mut dq = QueryBuilder::<Sqlite>::new(
            "SELECT contract_id, material_base_id, material_name, receipt_no, settle_qty, price_before_tax, tax_rate_pct, price_after_tax, amount_before_tax, amount_after_tax FROM daily_reports WHERE deleted = 0 AND project_id = ",
        );
        dq.push_bind(project_id.to_string());
        dq.push(" AND contract_id IS NOT NULL AND substr(entry_date, 1, 10) >= ");
        dq.push_bind(s_str.clone());
        dq.push(" AND substr(entry_date, 1, 10) < ");
        dq.push_bind(e_str.clone());
        if let Some(cid) = contract_id_filter.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            dq.push(" AND contract_id = ");
            dq.push_bind(cid.to_string());
        }
        if gated {
            dq.push(" AND confirm_status_code = 'CONFIRMED'");
        }
        let daily_rows = dq.build().fetch_all(&self.pool).await.map_err(db_err)?;

        let mut rq = QueryBuilder::<Sqlite>::new(
            "SELECT id, material_contract_id FROM receipt_orders WHERE deleted = 0 AND project_id = ",
        );
        rq.push_bind(project_id.to_string());
        rq.push(" AND settlement_id IS NULL AND material_contract_id IS NOT NULL AND substr(order_date, 1, 10) >= ");
        rq.push_bind(s_str);
        rq.push(" AND substr(order_date, 1, 10) < ");
        rq.push_bind(e_str);
        if let Some(cid) = contract_id_filter.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            rq.push(" AND material_contract_id = ");
            rq.push_bind(cid.to_string());
        }
        let receipts = rq.build().fetch_all(&self.pool).await.map_err(db_err)?;

        let mut rows_by_contract: HashMap<String, Vec<DailyAggSource>> = HashMap::new();
        for r in &daily_rows {
            let Some(cid) = r.try_get::<Option<String>, _>("contract_id").ok().flatten() else {
                continue;
            };
            rows_by_contract.entry(cid).or_default().push(DailyAggSource {
                material_base_id: r.try_get("material_base_id").ok().flatten(),
                material_name: r.try_get("material_name").ok().flatten(),
                receipt_no: r.try_get("receipt_no").ok().flatten(),
                settle_qty: r.try_get("settle_qty").ok().flatten(),
                price_before_tax: r.try_get("price_before_tax").ok().flatten(),
                tax_rate_pct: r.try_get("tax_rate_pct").ok().flatten(),
                price_after_tax: r.try_get("price_after_tax").ok().flatten(),
                amount_before_tax: r.try_get("amount_before_tax").ok().flatten(),
                amount_after_tax: r.try_get("amount_after_tax").ok().flatten(),
            });
        }
        let mut receipts_by_contract: HashMap<String, Vec<String>> = HashMap::new();
        for r in &receipts {
            if let (Ok(rid), Ok(Some(mcid))) = (
                r.try_get::<String, _>("id"),
                r.try_get::<Option<String>, _>("material_contract_id"),
            ) {
                receipts_by_contract.entry(mcid).or_default().push(rid);
            }
        }

        let mut sorted_cids: Vec<String> = rows_by_contract.keys().cloned().collect();
        sorted_cids.sort();

        let mut created = 0usize;
        let mut skipped = 0usize;
        let mut skipped_archived = 0usize;
        let mut skipped_no_items = 0usize;
        let mut warnings: Vec<String> = Vec::new();
        let mut created_items: Vec<Value> = Vec::new();

        let end_date_iso = format!("{}T00:00:00.000Z", format_ymd(period.end));
        for cid in sorted_cids {
            if self.is_contract_archived(&cid).await {
                skipped_archived += 1;
                continue;
            }
            let contract_receipts = receipts_by_contract.get(&cid).cloned().unwrap_or_default();
            if let Some(existing_id) = self.b2_find_settlement_id_for(Some(&cid), Some(&end_date_iso)).await? {
                if !contract_receipts.is_empty() {
                    let now = now_ms();
                    for rid in &contract_receipts {
                        sqlx::query("UPDATE receipt_orders SET settlement_id = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
                            .bind(&existing_id)
                            .bind(now)
                            .bind(rid)
                            .execute(&self.pool)
                            .await
                            .map_err(db_err)?;
                    }
                    skipped += 1;
                } else {
                    skipped += 1;
                }
                continue;
            }

            let list = &rows_by_contract[&cid];
            let built = build_items_from_daily_rows(list, "来自总日报");
            let code = sqlx::query_scalar::<_, Option<String>>(
                "SELECT COALESCE(code, contract_code) FROM contracts WHERE id = ? AND deleted = 0",
            )
            .bind(&cid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .flatten()
            .unwrap_or_else(|| cid.clone());
            if built.skipped_row_count > 0 {
                warnings.push(format!("{}：{} 条总日报行缺少物资主数据，未带出明细", code, built.skipped_row_count));
            }
            if built.items.is_empty() {
                skipped_no_items += 1;
                continue;
            }
            let items_json: Vec<Value> = built
                .items
                .iter()
                .map(|it| {
                    json!({
                        "materialBaseId": it.material_base_id,
                        "qty": it.qty,
                        "priceBeforeTax": it.price_before_tax,
                        "taxRatePct": it.tax_rate_pct,
                        "remark": it.remark,
                        "sortOrder": it.sort_order,
                    })
                })
                .collect();
            let s_code = format!("JS{}-{}", period.month.replace('-', ""), code);
            let remark = format!(
                "按月度结算期自动生成（{} ~ {}，含 {} 条总日报行）",
                format_ymd(period.start),
                format_ymd(period.end),
                list.len()
            );
            let settlement = self
                .create_settlement(
                    &json!({
                        "contractId": cid,
                        "code": s_code,
                        "typeCode": "PROGRESS",
                        "statusCode": "DRAFT",
                        "amount": built.amount,
                        "actualAmount": built.amount,
                        "settleDate": end_date_iso,
                        "items": items_json,
                        "remark": remark,
                    }),
                    project_id,
                )
                .await?;
            if !contract_receipts.is_empty() {
                let now = now_ms();
                for rid in &contract_receipts {
                    sqlx::query("UPDATE receipt_orders SET settlement_id = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
                        .bind(&settlement.id)
                        .bind(now)
                        .bind(rid)
                        .execute(&self.pool)
                        .await
                        .map_err(db_err)?;
                }
                let _ = self.b2_sync_ledger_by_contract(&cid).await;
            }
            created += 1;
            created_items.push(json!({
                "id": settlement.id,
                "code": settlement.code,
                "contractId": cid,
                "amount": built.amount,
                "items": built.items.len(),
                "dailyRows": list.len(),
                "receiptOrders": contract_receipts.len(),
            }));
        }

        Ok(json!({
            "month": period.month,
            "startDate": format_ymd(period.start),
            "endDate": format_ymd(period.end),
            "startDay": start_day,
            "dailyRows": daily_rows.len(),
            "receiptOrders": receipts.len(),
            "created": created,
            "skipped": skipped,
            "skippedArchived": skipped_archived,
            "skippedNoItems": skipped_no_items,
            "warnings": warnings,
            "createdItems": created_items,
            "contracts": created_items,
        }))
    }
}
