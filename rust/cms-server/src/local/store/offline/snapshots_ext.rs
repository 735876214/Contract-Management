use super::*;

fn bool_int(v: Option<&Value>) -> Option<i64> {
    let val = v?;
    if val.is_null() {
        return None;
    }
    if let Some(b) = val.as_bool() {
        return Some(if b { 1 } else { 0 });
    }
    if let Some(n) = val.as_i64() {
        return Some(if n != 0 { 1 } else { 0 });
    }
    val.as_str().map(|s| {
        if matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "y" | "yes" | "是") {
            1
        } else {
            0
        }
    })
}

fn int_val(v: Option<&Value>) -> Option<i64> {
    let val = v?;
    val.as_i64()
        .or_else(|| val.as_f64().map(|f| f.trunc() as i64))
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
}

fn json_str_val(v: Option<&Value>) -> Option<String> {
    let val = v?;
    if val.is_null() {
        return None;
    }
    if let Some(s) = val.as_str() {
        return Some(s.to_string());
    }
    serde_json::to_string(val).ok()
}

fn check_rows_affected(res: sqlx::sqlite::SqliteQueryResult) -> DomainResult<()> {
    if res.rows_affected() == 0 {
        return Err(DomainError::NotFound("目标记录不存在或无权操作".into()));
    }
    Ok(())
}

async fn assert_contract_in_project(
    conn: &mut SqliteConnection,
    contract_id: &str,
    project_id: &str,
) -> DomainResult<()> {
    let exists: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM contracts WHERE id = ? AND project_id = ? AND deleted = 0 LIMIT 1",
    )
    .bind(contract_id)
    .bind(project_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    if exists.is_none() {
        return Err(DomainError::Forbidden("关联合同不存在或不属于当前项目".into()));
    }
    Ok(())
}

async fn assert_settlement_in_project(
    conn: &mut SqliteConnection,
    settlement_id: &str,
    project_id: &str,
) -> DomainResult<()> {
    let exists: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM settlements WHERE id = ? AND project_id = ? AND deleted = 0 LIMIT 1",
    )
    .bind(settlement_id)
    .bind(project_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    if exists.is_none() {
        return Err(DomainError::Forbidden("关联结算单不存在或不属于当前项目".into()));
    }
    Ok(())
}

async fn assert_procurement_task_in_project(
    conn: &mut SqliteConnection,
    task_id: &str,
    project_id: &str,
) -> DomainResult<()> {
    let exists: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM procurement_tasks WHERE id = ? AND project_id = ? AND deleted = 0 LIMIT 1",
    )
    .bind(task_id)
    .bind(project_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    if exists.is_none() {
        return Err(DomainError::Forbidden("关联采购任务不存在或不属于当前项目".into()));
    }
    Ok(())
}

async fn assert_procurement_bidder_in_task(
    conn: &mut SqliteConnection,
    bidder_id: &str,
    task_id: &str,
    project_id: &str,
) -> DomainResult<()> {
    let exists: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM procurement_bidders WHERE id = ? AND task_id = ? AND project_id = ? AND deleted = 0 LIMIT 1",
    )
    .bind(bidder_id)
    .bind(task_id)
    .bind(project_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    if exists.is_none() {
        return Err(DomainError::Forbidden("关联投标单位不存在或不属于当前采购任务".into()));
    }
    Ok(())
}

impl LocalStore {
    pub(super) async fn apply_offline_ext_mutation_conn(
        &self,
        conn: &mut SqliteConnection,
        project_id: &str,
        user_id: &str,
        entity_type: &str,
        entity_id: &str,
        op: &str,
        payload: &Value,
        now: i64,
    ) -> DomainResult<i64> {
        let lower = entity_type.trim().to_ascii_lowercase();
        match lower.as_str() {
            "settlementitem" | "settlement_item" | "settlement_items" => match op {
                "CREATE" => {
                    let sid = opt_str(payload, &["settlementId"])
                        .ok_or_else(|| DomainError::BadRequest("settlementId 不能为空".into()))?;
                    assert_settlement_in_project(&mut *conn, &sid, project_id).await?;
                    let mid = opt_str(payload, &["materialBaseId"])
                        .ok_or_else(|| DomainError::BadRequest("materialBaseId 不能为空".into()))?;
                    sqlx::query(
                        r#"INSERT INTO settlement_items (
                            id, settlement_id, material_base_id, qty, price_before_tax, tax_rate_pct,
                            price_with_tax, total_with_tax, remark, sort_order, version, created_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 0), 0, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(&sid)
                    .bind(&mid)
                    .bind(num_from_val(payload.get("qty")))
                    .bind(num_from_val(payload.get("priceBeforeTax")))
                    .bind(num_from_val(payload.get("taxRatePct")))
                    .bind(num_from_val(payload.get("priceWithTax")))
                    .bind(num_from_val(payload.get("totalWithTax")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(int_val(payload.get("sortOrder")))
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE settlement_items SET
                            qty = COALESCE(?, qty),
                            price_before_tax = COALESCE(?, price_before_tax),
                            tax_rate_pct = COALESCE(?, tax_rate_pct),
                            price_with_tax = COALESCE(?, price_with_tax),
                            total_with_tax = COALESCE(?, total_with_tax),
                            remark = COALESCE(?, remark),
                            sort_order = COALESCE(?, sort_order),
                            version = version + 1
                           WHERE id = ? AND settlement_id IN (SELECT id FROM settlements WHERE project_id = ? AND deleted = 0)"#,
                    )
                    .bind(num_from_val(payload.get("qty")))
                    .bind(num_from_val(payload.get("priceBeforeTax")))
                    .bind(num_from_val(payload.get("taxRatePct")))
                    .bind(num_from_val(payload.get("priceWithTax")))
                    .bind(num_from_val(payload.get("totalWithTax")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(int_val(payload.get("sortOrder")))
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM settlement_items WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "settlementledger" | "settlement_ledger" | "settlement_ledgers" => match op {
                "CREATE" => {
                    let cid = opt_str(payload, &["contractId"]);
                    if let Some(ref c) = cid {
                        assert_contract_in_project(conn, c, project_id).await?;
                    }
                    let sid = opt_str(payload, &["settlementId"]);
                    if let Some(ref s) = sid {
                        assert_settlement_in_project(conn, s, project_id).await?;
                    }
                    sqlx::query(
                        r#"INSERT INTO settlement_ledgers (
                            id, project_id, contract_id, settlement_id, settle_month,
                            year_settle_income, cum_settle_income, is_on_account, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(cid)
                    .bind(sid)
                    .bind(opt_str(payload, &["settleMonth"]))
                    .bind(num_from_val(payload.get("yearSettleIncome")))
                    .bind(num_from_val(payload.get("cumSettleIncome")))
                    .bind(opt_str(payload, &["isOnAccount"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE settlement_ledgers SET
                            year_settle_income = COALESCE(?, year_settle_income),
                            cum_settle_income = COALESCE(?, cum_settle_income),
                            is_on_account = COALESCE(?, is_on_account),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("yearSettleIncome")))
                    .bind(num_from_val(payload.get("cumSettleIncome")))
                    .bind(opt_str(payload, &["isOnAccount"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM settlement_ledgers WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "factoringcost" | "factoring_cost" | "factoring_costs" => match op {
                "CREATE" => {
                    let cid = opt_str(payload, &["contractId"])
                        .ok_or_else(|| DomainError::BadRequest("contractId 不能为空".into()))?;
                    assert_contract_in_project(&mut *conn, &cid, project_id).await?;
                    sqlx::query(
                        r#"INSERT INTO factoring_costs (
                            id, contract_id, seq_no, financing_date, financing_amount, actual_receipt,
                            financing_interest, handling_fee, total_cost, settlement_month, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, COALESCE(?, 0), ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(&cid)
                    .bind(int_val(payload.get("seqNo")))
                    .bind(parse_date_ms(payload.get("financingDate"))?)
                    .bind(num_from_val(payload.get("financingAmount")))
                    .bind(num_from_val(payload.get("actualReceipt")))
                    .bind(num_from_val(payload.get("financingInterest")))
                    .bind(num_from_val(payload.get("handlingFee")))
                    .bind(num_from_val(payload.get("totalCost")))
                    .bind(opt_str(payload, &["settlementMonth"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE factoring_costs SET
                            financing_date = COALESCE(?, financing_date),
                            financing_amount = COALESCE(?, financing_amount),
                            actual_receipt = COALESCE(?, actual_receipt),
                            financing_interest = COALESCE(?, financing_interest),
                            handling_fee = COALESCE(?, handling_fee),
                            total_cost = COALESCE(?, total_cost),
                            settlement_month = COALESCE(?, settlement_month),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND contract_id IN (SELECT id FROM contracts WHERE project_id = ? AND deleted = 0) AND deleted = 0"#,
                    )
                    .bind(parse_date_ms(payload.get("financingDate"))?)
                    .bind(num_from_val(payload.get("financingAmount")))
                    .bind(num_from_val(payload.get("actualReceipt")))
                    .bind(num_from_val(payload.get("financingInterest")))
                    .bind(num_from_val(payload.get("handlingFee")))
                    .bind(num_from_val(payload.get("totalCost")))
                    .bind(opt_str(payload, &["settlementMonth"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM factoring_costs WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "overduepayable" | "overdue_payable" | "overdue_payables" => match op {
                "CREATE" => {
                    let cid = opt_str(payload, &["contractId"])
                        .ok_or_else(|| DomainError::BadRequest("contractId 不能为空".into()))?;
                    assert_contract_in_project(&mut *conn, &cid, project_id).await?;
                    let sm = opt_str(payload, &["settlementMonth"]).unwrap_or_default();
                    sqlx::query(
                        r#"INSERT INTO overdue_payables (
                            id, contract_id, settlement_month, period_seq, material_amount,
                            payment_ratio, payable_amount, waived, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, COALESCE(?, 1), ?, ?, ?, COALESCE(?, 0), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(&cid)
                    .bind(&sm)
                    .bind(int_val(payload.get("periodSeq")))
                    .bind(num_from_val(payload.get("materialAmount")))
                    .bind(num_from_val(payload.get("paymentRatio")))
                    .bind(num_from_val(payload.get("payableAmount")))
                    .bind(bool_int(payload.get("waived")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE overdue_payables SET
                            material_amount = COALESCE(?, material_amount),
                            payment_ratio = COALESCE(?, payment_ratio),
                            payable_amount = COALESCE(?, payable_amount),
                            waived = COALESCE(?, waived),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND contract_id IN (SELECT id FROM contracts WHERE project_id = ? AND deleted = 0) AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("materialAmount")))
                    .bind(num_from_val(payload.get("paymentRatio")))
                    .bind(num_from_val(payload.get("payableAmount")))
                    .bind(bool_int(payload.get("waived")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM overdue_payables WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "overduepayment" | "overdue_payment" | "overdue_payments" => match op {
                "CREATE" => {
                    let cid = opt_str(payload, &["contractId"])
                        .ok_or_else(|| DomainError::BadRequest("contractId 不能为空".into()))?;
                    assert_contract_in_project(&mut *conn, &cid, project_id).await?;
                    let pay_date = parse_date_ms(payload.get("payDate"))?.unwrap_or(now);
                    let amt = num_from_val(payload.get("amount")).unwrap_or(0.0);
                    sqlx::query(
                        r#"INSERT INTO overdue_payments (
                            id, contract_id, pay_date, amount, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(&cid)
                    .bind(pay_date)
                    .bind(amt)
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE overdue_payments SET
                            pay_date = COALESCE(?, pay_date),
                            amount = COALESCE(?, amount),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND contract_id IN (SELECT id FROM contracts WHERE project_id = ? AND deleted = 0) AND deleted = 0"#,
                    )
                    .bind(parse_date_ms(payload.get("payDate"))?)
                    .bind(num_from_val(payload.get("amount")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM overdue_payments WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "contractfulfillment" | "contract_fulfillment" | "contract_fulfillments" => match op {
                "CREATE" => {
                    let cid = opt_str(payload, &["contractId"])
                        .ok_or_else(|| DomainError::BadRequest("contractId 不能为空".into()))?;
                    assert_contract_in_project(&mut *conn, &cid, project_id).await?;
                    let title = opt_str(payload, &["title"]).unwrap_or_else(|| "履约节点".into());
                    sqlx::query(
                        r#"INSERT INTO contract_fulfillments (
                            id, contract_id, title, plan_date, actual_date, status, remark,
                            sort_order, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, COALESCE(?, 'PENDING'), ?, COALESCE(?, 0), 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(&cid)
                    .bind(&title)
                    .bind(parse_date_ms(payload.get("planDate"))?)
                    .bind(parse_date_ms(payload.get("actualDate"))?)
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(int_val(payload.get("sortOrder")))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE contract_fulfillments SET
                            title = COALESCE(?, title),
                            plan_date = COALESCE(?, plan_date),
                            actual_date = COALESCE(?, actual_date),
                            status = COALESCE(?, status),
                            remark = COALESCE(?, remark),
                            sort_order = COALESCE(?, sort_order),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND contract_id IN (SELECT id FROM contracts WHERE project_id = ? AND deleted = 0) AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["title"]))
                    .bind(parse_date_ms(payload.get("planDate"))?)
                    .bind(parse_date_ms(payload.get("actualDate"))?)
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(int_val(payload.get("sortOrder")))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM contract_fulfillments WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "contractmaterial" | "contract_material" | "contract_materials" => match op {
                "CREATE" => {
                    let cid = opt_str(payload, &["contractId"])
                        .ok_or_else(|| DomainError::BadRequest("contractId 不能为空".into()))?;
                    assert_contract_in_project(&mut *conn, &cid, project_id).await?;
                    let mbid = opt_str(payload, &["materialBaseId"])
                        .ok_or_else(|| DomainError::BadRequest("materialBaseId 不能为空".into()))?;
                    let unit = opt_str(payload, &["unit"]).unwrap_or_default();
                    sqlx::query(
                        r#"INSERT INTO contract_materials (
                            id, contract_id, material_base_id, unit, qty, price_before_tax,
                            tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 0), 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(&cid)
                    .bind(&mbid)
                    .bind(&unit)
                    .bind(num_from_val(payload.get("qty")))
                    .bind(num_from_val(payload.get("priceBeforeTax")))
                    .bind(num_from_val(payload.get("taxRatePct")))
                    .bind(num_from_val(payload.get("priceWithTax")))
                    .bind(num_from_val(payload.get("totalWithTax")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(int_val(payload.get("sortOrder")))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE contract_materials SET
                            unit = COALESCE(?, unit),
                            qty = COALESCE(?, qty),
                            price_before_tax = COALESCE(?, price_before_tax),
                            tax_rate_pct = COALESCE(?, tax_rate_pct),
                            price_with_tax = COALESCE(?, price_with_tax),
                            total_with_tax = COALESCE(?, total_with_tax),
                            remark = COALESCE(?, remark),
                            sort_order = COALESCE(?, sort_order),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND contract_id IN (SELECT id FROM contracts WHERE project_id = ? AND deleted = 0) AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["unit"]))
                    .bind(num_from_val(payload.get("qty")))
                    .bind(num_from_val(payload.get("priceBeforeTax")))
                    .bind(num_from_val(payload.get("taxRatePct")))
                    .bind(num_from_val(payload.get("priceWithTax")))
                    .bind(num_from_val(payload.get("totalWithTax")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(int_val(payload.get("sortOrder")))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM contract_materials WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "subcontractor" | "subcontractors" => match op {
                "CREATE" => {
                    let name = opt_str(payload, &["name"])
                        .ok_or_else(|| DomainError::BadRequest("分包商名称不能为空".into()))?;
                    sqlx::query(
                        r#"INSERT INTO subcontractors (
                            id, project_id, name, credit_code, legal_person, contact_name,
                            contact_phone, status, remark, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, COALESCE(?, 1), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&name)
                    .bind(opt_str(payload, &["creditCode"]))
                    .bind(opt_str(payload, &["legalPerson"]))
                    .bind(opt_str(payload, &["contactName"]))
                    .bind(opt_str(payload, &["contactPhone"]))
                    .bind(int_val(payload.get("status")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE subcontractors SET
                            name = COALESCE(?, name),
                            credit_code = COALESCE(?, credit_code),
                            legal_person = COALESCE(?, legal_person),
                            contact_name = COALESCE(?, contact_name),
                            contact_phone = COALESCE(?, contact_phone),
                            status = COALESCE(?, status),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["creditCode"]))
                    .bind(opt_str(payload, &["legalPerson"]))
                    .bind(opt_str(payload, &["contactName"]))
                    .bind(opt_str(payload, &["contactPhone"]))
                    .bind(int_val(payload.get("status")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM subcontractors WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "otherproject" | "other_project" | "other_projects" => match op {
                "CREATE" => {
                    let name = opt_str(payload, &["name"])
                        .ok_or_else(|| DomainError::BadRequest("其他项目名称不能为空".into()))?;
                    sqlx::query(
                        r#"INSERT INTO other_projects (
                            id, project_id, name, contact_name, contact_phone, status, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, COALESCE(?, 1), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&name)
                    .bind(opt_str(payload, &["contactName"]))
                    .bind(opt_str(payload, &["contactPhone"]))
                    .bind(int_val(payload.get("status")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE other_projects SET
                            name = COALESCE(?, name),
                            contact_name = COALESCE(?, contact_name),
                            contact_phone = COALESCE(?, contact_phone),
                            status = COALESCE(?, status),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["contactName"]))
                    .bind(opt_str(payload, &["contactPhone"]))
                    .bind(int_val(payload.get("status")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM other_projects WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "materialbase" | "material_base" | "material_bases" => match op {
                "CREATE" => {
                    let name = opt_str(payload, &["name"])
                        .ok_or_else(|| DomainError::BadRequest("物资名称不能为空".into()))?;
                    let spec = opt_str(payload, &["spec"]).unwrap_or_default();
                    sqlx::query(
                        r#"INSERT INTO material_bases (
                            id, name, spec, category_level1, category_level2, mdm_code, dsc_code,
                            unit, is_asset, is_safety_material, status, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 0), COALESCE(?, 0), COALESCE(?, 1), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(&name)
                    .bind(&spec)
                    .bind(opt_str(payload, &["categoryLevel1"]))
                    .bind(opt_str(payload, &["categoryLevel2"]))
                    .bind(opt_str(payload, &["mdmCode"]))
                    .bind(opt_str(payload, &["dscCode"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(bool_int(payload.get("isAsset")))
                    .bind(bool_int(payload.get("isSafetyMaterial")))
                    .bind(int_val(payload.get("status")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE material_bases SET
                            name = COALESCE(?, name),
                            spec = COALESCE(?, spec),
                            category_level1 = COALESCE(?, category_level1),
                            category_level2 = COALESCE(?, category_level2),
                            mdm_code = COALESCE(?, mdm_code),
                            dsc_code = COALESCE(?, dsc_code),
                            unit = COALESCE(?, unit),
                            is_asset = COALESCE(?, is_asset),
                            is_safety_material = COALESCE(?, is_safety_material),
                            status = COALESCE(?, status),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["spec"]))
                    .bind(opt_str(payload, &["categoryLevel1"]))
                    .bind(opt_str(payload, &["categoryLevel2"]))
                    .bind(opt_str(payload, &["mdmCode"]))
                    .bind(opt_str(payload, &["dscCode"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(bool_int(payload.get("isAsset")))
                    .bind(bool_int(payload.get("isSafetyMaterial")))
                    .bind(int_val(payload.get("status")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM material_bases WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "contracttemplate" | "contract_template" | "contract_templates" => match op {
                "CREATE" => {
                    if let Some(req_pid) = opt_str(payload, &["projectId"]) {
                        if req_pid != project_id {
                            return Err(DomainError::Forbidden("无权跨项目创建合同模板".into()));
                        }
                    }
                    let name = opt_str(payload, &["name"])
                        .ok_or_else(|| DomainError::BadRequest("模板名称不能为空".into()))?;
                    sqlx::query(
                        r#"INSERT INTO contract_templates (
                            id, name, category_code, tags, status, version, content,
                            project_id, created_by, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, COALESCE(?, 1), 1, ?, ?, ?, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(&name)
                    .bind(opt_str(payload, &["categoryCode"]))
                    .bind(json_str_val(payload.get("tags")))
                    .bind(int_val(payload.get("status")))
                    .bind(opt_str(payload, &["content"]))
                    .bind(project_id)
                    .bind(user_id)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(1)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE contract_templates SET
                            name = COALESCE(?, name),
                            category_code = COALESCE(?, category_code),
                            tags = COALESCE(?, tags),
                            status = COALESCE(?, status),
                            content = COALESCE(?, content),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["categoryCode"]))
                    .bind(json_str_val(payload.get("tags")))
                    .bind(int_val(payload.get("status")))
                    .bind(opt_str(payload, &["content"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM contract_templates WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "procurementtemplate" | "procurement_template" | "procurement_templates" => match op {
                "CREATE" => {
                    let name = opt_str(payload, &["templateName", "name"])
                        .ok_or_else(|| DomainError::BadRequest("模板名称不能为空".into()))?;
                    let mt = opt_str(payload, &["moduleType"]).unwrap_or_else(|| "NOTICE".into());
                    sqlx::query(
                        r#"INSERT INTO procurement_templates (
                            id, module_type, template_name, content, tags, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, 1, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(&mt)
                    .bind(&name)
                    .bind(opt_str(payload, &["content"]))
                    .bind(json_str_val(payload.get("tags")))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(1)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE procurement_templates SET
                            template_name = COALESCE(?, template_name),
                            content = COALESCE(?, content),
                            tags = COALESCE(?, tags),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["templateName", "name"]))
                    .bind(opt_str(payload, &["content"]))
                    .bind(json_str_val(payload.get("tags")))
                    .bind(now)
                    .bind(entity_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM procurement_templates WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "procurementtemplateversion" | "procurement_template_version" | "procurement_template_versions" => match op {
                "CREATE" => {
                    let tid = opt_str(payload, &["templateId"])
                        .ok_or_else(|| DomainError::BadRequest("templateId 不能为空".into()))?;
                    let name = opt_str(payload, &["templateName"]).unwrap_or_default();
                    let ver = int_val(payload.get("version")).unwrap_or(1);
                    sqlx::query(
                        r#"INSERT INTO procurement_template_versions (
                            id, template_id, version, template_name, content, tags, operator, created_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(&tid)
                    .bind(ver)
                    .bind(&name)
                    .bind(opt_str(payload, &["content"]))
                    .bind(json_str_val(payload.get("tags")))
                    .bind(opt_str(payload, &["operator"]))
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(ver)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        "UPDATE procurement_template_versions SET template_name = COALESCE(?, template_name), content = COALESCE(?, content), tags = COALESCE(?, tags) WHERE id = ?",
                    )
                    .bind(opt_str(payload, &["templateName"]))
                    .bind(opt_str(payload, &["content"]))
                    .bind(json_str_val(payload.get("tags")))
                    .bind(entity_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM procurement_template_versions WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "procurementtotalitem" | "procurement_total_item" | "procurement_total_items" => match op {
                "CREATE" => {
                    let tid = opt_str(payload, &["taskId"])
                        .ok_or_else(|| DomainError::BadRequest("taskId 不能为空".into()))?;
                    assert_procurement_task_in_project(conn, &tid, project_id).await?;
                    let name = opt_str(payload, &["materialName"]).unwrap_or_default();
                    sqlx::query(
                        r#"INSERT INTO procurement_total_items (
                            id, project_id, task_id, material_base_id, material_name, spec, unit,
                            qty, plan_price, remark, sort_order, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 0), 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&tid)
                    .bind(opt_str(payload, &["materialBaseId"]))
                    .bind(&name)
                    .bind(opt_str(payload, &["spec"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(num_from_val(payload.get("qty")))
                    .bind(num_from_val(payload.get("planPrice")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(int_val(payload.get("sortOrder")))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE procurement_total_items SET
                            material_name = COALESCE(?, material_name),
                            spec = COALESCE(?, spec),
                            unit = COALESCE(?, unit),
                            qty = COALESCE(?, qty),
                            plan_price = COALESCE(?, plan_price),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["materialName"]))
                    .bind(opt_str(payload, &["spec"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(num_from_val(payload.get("qty")))
                    .bind(num_from_val(payload.get("planPrice")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM procurement_total_items WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "procurementbidder" | "procurement_bidder" | "procurement_bidders" => match op {
                "CREATE" => {
                    let tid = opt_str(payload, &["taskId"])
                        .ok_or_else(|| DomainError::BadRequest("taskId 不能为空".into()))?;
                    assert_procurement_task_in_project(conn, &tid, project_id).await?;
                    let bname = opt_str(payload, &["bidderName"]).unwrap_or_default();
                    sqlx::query(
                        r#"INSERT INTO procurement_bidders (
                            id, project_id, task_id, supplier_id, bidder_name, seq, status,
                            final_pre_tax_total, remark, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&tid)
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(&bname)
                    .bind(int_val(payload.get("seq")))
                    .bind(opt_str(payload, &["status"]))
                    .bind(num_from_val(payload.get("finalPreTaxTotal")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE procurement_bidders SET
                            bidder_name = COALESCE(?, bidder_name),
                            status = COALESCE(?, status),
                            final_pre_tax_total = COALESCE(?, final_pre_tax_total),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["bidderName"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(num_from_val(payload.get("finalPreTaxTotal")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM procurement_bidders WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "procurementevaluation" | "procurement_evaluation" | "procurement_evaluations" => match op {
                "CREATE" => {
                    let tid = opt_str(payload, &["taskId"])
                        .ok_or_else(|| DomainError::BadRequest("taskId 不能为空".into()))?;
                    assert_procurement_task_in_project(conn, &tid, project_id).await?;
                    let bid = opt_str(payload, &["bidderId"])
                        .ok_or_else(|| DomainError::BadRequest("bidderId 不能为空".into()))?;
                    assert_procurement_bidder_in_task(conn, &bid, &tid, project_id).await?;
                    sqlx::query(
                        r#"INSERT INTO procurement_evaluations (
                            id, project_id, task_id, bidder_id, score, conclusion, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&tid)
                    .bind(&bid)
                    .bind(num_from_val(payload.get("score")))
                    .bind(opt_str(payload, &["conclusion"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE procurement_evaluations SET
                            score = COALESCE(?, score),
                            conclusion = COALESCE(?, conclusion),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("score")))
                    .bind(opt_str(payload, &["conclusion"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM procurement_evaluations WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "procurementnotice" | "procurement_notice" | "procurement_notices"
            | "procurementresultreport" | "procurement_result_report" | "procurement_result_reports"
            | "procurementpricecompare" | "procurement_price_compare" | "procurement_price_compares"
            | "procurementdocument" | "procurement_document" | "procurement_documents"
            | "frameworkexplanation" | "framework_explanation" | "framework_explanations"
            | "premeetingminutes" | "pre_meeting_minutes" => {
                let tbl = norm_table(entity_type).ok_or_else(|| {
                    DomainError::BadRequest(format!("暂不支持的离线实体类型: {}", entity_type))
                })?;
                match op {
                    "CREATE" => {
                        let tid = opt_str(payload, &["taskId"])
                            .ok_or_else(|| DomainError::BadRequest("taskId 不能为空".into()))?;
                        assert_procurement_task_in_project(conn, &tid, project_id).await?;
                        let sql = format!(
                            "INSERT INTO {} (id, project_id, task_id, version, synced, deleted, created_at, updated_at) VALUES (?, ?, ?, 0, 0, 0, ?, ?)",
                            tbl
                        );
                        sqlx::query(&sql)
                            .bind(entity_id)
                            .bind(project_id)
                            .bind(&tid)
                            .bind(now)
                            .bind(now)
                            .execute(&mut *conn)
                            .await
                            .map_err(db_err)?;
                        Ok(0)
                    }
                    "UPDATE" => {
                        let sql = format!(
                            "UPDATE {} SET version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ? AND deleted = 0",
                            tbl
                        );
                        let res = sqlx::query(&sql)
                            .bind(now)
                            .bind(entity_id)
                            .bind(project_id)
                            .execute(&mut *conn)
                            .await
                            .map_err(db_err)?;
                        check_rows_affected(res)?;
                        let v_sql = format!("SELECT version FROM {} WHERE id = ?", tbl);
                        let v: i64 = sqlx::query_scalar(&v_sql)
                            .bind(entity_id)
                            .fetch_one(&mut *conn)
                            .await
                            .map_err(db_err)?;
                        Ok(v)
                    }
                    _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
                }
            }
            "inspectionreport" | "inspection_report" | "inspection_reports" => match op {
                "CREATE" => {
                    let uname = opt_str(payload, &["unitName"]).unwrap_or_default();
                    sqlx::query(
                        r#"INSERT INTO inspection_reports (
                            id, project_id, unit_name, inspection_place, inspectors, content, conclusion,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&uname)
                    .bind(opt_str(payload, &["inspectionPlace"]))
                    .bind(opt_str(payload, &["inspectors"]))
                    .bind(opt_str(payload, &["content"]))
                    .bind(opt_str(payload, &["conclusion"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE inspection_reports SET
                            unit_name = COALESCE(?, unit_name),
                            inspection_place = COALESCE(?, inspection_place),
                            inspectors = COALESCE(?, inspectors),
                            content = COALESCE(?, content),
                            conclusion = COALESCE(?, conclusion),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["unitName"]))
                    .bind(opt_str(payload, &["inspectionPlace"]))
                    .bind(opt_str(payload, &["inspectors"]))
                    .bind(opt_str(payload, &["content"]))
                    .bind(opt_str(payload, &["conclusion"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM inspection_reports WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "laborreceivingsummary" | "labor_receiving_summary" | "labor_receiving_summaries" => match op {
                "CREATE" => {
                    let sid = opt_str(payload, &["subcontractorId"])
                        .ok_or_else(|| DomainError::BadRequest("subcontractorId 不能为空".into()))?;
                    let period = opt_str(payload, &["period"]).unwrap_or_default();
                    let mname = opt_str(payload, &["materialName"]).unwrap_or_default();
                    sqlx::query(
                        r#"INSERT INTO labor_receiving_summaries (
                            id, project_id, subcontractor_id, period, material_name, spec, unit,
                            remark, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&sid)
                    .bind(&period)
                    .bind(&mname)
                    .bind(opt_str(payload, &["spec"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let res = sqlx::query(
                        r#"UPDATE labor_receiving_summaries SET
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    check_rows_affected(res)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM labor_receiving_summaries WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            _ => Err(DomainError::BadRequest(format!(
                "暂不支持的离线实体类型: {}",
                entity_type
            ))),
        }
    }
}
