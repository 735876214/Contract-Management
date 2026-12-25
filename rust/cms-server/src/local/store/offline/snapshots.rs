use super::*;

impl LocalStore {

    pub(super) async fn fetch_offline_entity_snapshot_conn(
        conn: &mut SqliteConnection,
        entity_type: &str,
        entity_id: &str,
        project_id: &str,
    ) -> Option<(Value, i64, i64, bool)> {
        let tbl = norm_table(entity_type)?;
        let lower = entity_type.trim().to_ascii_lowercase();
        match lower.as_str() {
            "contract" | "contracts" => {
                let row = sqlx::query(
                    "SELECT id, project_id, COALESCE(code, contract_code) AS code, name, status, version, updated_at, (archived_at IS NOT NULL AND TRIM(CAST(archived_at AS TEXT)) <> '') AS is_archived FROM contracts WHERE id = ? AND project_id = ? AND deleted = 0",
                )
                .bind(entity_id)
                .bind(project_id)
                .fetch_optional(&mut *conn)
                .await
                .ok()
                .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("updated_at").unwrap_or(0);
                let archived = row.try_get::<i64, _>("is_archived").unwrap_or(0) != 0;
                let val = json!({
                    "id": entity_id,
                    "projectId": row.try_get::<String, _>("project_id").unwrap_or_default(),
                    "code": row.try_get::<Option<String>, _>("code").ok().flatten(),
                    "name": row.try_get::<String, _>("name").unwrap_or_default(),
                    "status": row.try_get::<Option<String>, _>("status").ok().flatten(),
                    "version": ver,
                    "updatedAt": fmt_ms(upd),
                });
                Some((val, ver, upd, archived))
            }
            "receiptorder" | "receipt_order" | "receipt_orders" => {
                let row = sqlx::query(
                    "SELECT id, project_id, material_contract_id, status, version, updated_at FROM receipt_orders WHERE id = ? AND project_id = ? AND deleted = 0",
                )
                .bind(entity_id)
                .bind(project_id)
                .fetch_optional(&mut *conn)
                .await
                .ok()
                .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("updated_at").unwrap_or(0);
                let cid: Option<String> = row.try_get("material_contract_id").ok().flatten();
                let archived = Self::is_contract_archived_conn(conn, cid.as_deref()).await;
                Some((
                    json!({
                        "id": entity_id,
                        "projectId": row.try_get::<String, _>("project_id").unwrap_or_default(),
                        "materialContractId": cid,
                        "status": row.try_get::<Option<String>, _>("status").ok().flatten(),
                        "version": ver,
                        "updatedAt": fmt_ms(upd),
                    }),
                    ver,
                    upd,
                    archived,
                ))
            }
            "settlement" | "settlements" | "finalsettlement" | "final_settlement" | "final_settlements"
            | "invoice" | "invoices" | "paymentrecord" | "payment_record" | "payment_records"
            | "paymentprocedure" | "payment_procedure" | "payment_procedures"
            | "repaymentagreement" | "repayment_agreement" | "repayment_agreements"
            | "dailyreport" | "daily_report" | "daily_reports" => {
                let sql = format!(
                    "SELECT id, project_id, contract_id, version, updated_at FROM {} WHERE id = ? AND project_id = ? AND deleted = 0",
                    tbl
                );
                let row = sqlx::query(&sql)
                    .bind(entity_id)
                    .bind(project_id)
                    .fetch_optional(&mut *conn)
                    .await
                    .ok()
                    .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("updated_at").unwrap_or(0);
                let cid: Option<String> = row.try_get("contract_id").ok().flatten();
                let archived = Self::is_contract_archived_conn(conn, cid.as_deref()).await;
                Some((
                    json!({
                        "id": entity_id,
                        "projectId": row.try_get::<String, _>("project_id").unwrap_or_default(),
                        "contractId": cid,
                        "version": ver,
                        "updatedAt": fmt_ms(upd),
                    }),
                    ver,
                    upd,
                    archived,
                ))
            }
            "project" | "projects" => {
                if entity_id != project_id {
                    return None;
                }
                let row = sqlx::query(
                    "SELECT id, version, updated_at FROM projects WHERE id = ? AND deleted = 0",
                )
                .bind(entity_id)
                .fetch_optional(&mut *conn)
                .await
                .ok()
                .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("updated_at").unwrap_or(0);
                Some((
                    json!({ "id": entity_id, "version": ver, "updatedAt": fmt_ms(upd) }),
                    ver,
                    upd,
                    false,
                ))
            }
            "supplier" | "suppliers" | "subcontractor" | "subcontractors"
            | "otherproject" | "other_project" | "other_projects"
            | "contracttemplate" | "contract_template" | "contract_templates" => {
                let sql = format!(
                    "SELECT id, version, updated_at FROM {} WHERE id = ? AND (project_id IS NULL OR project_id = ?) AND deleted = 0",
                    tbl
                );
                let row = sqlx::query(&sql)
                    .bind(entity_id)
                    .bind(project_id)
                    .fetch_optional(&mut *conn)
                    .await
                    .ok()
                    .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("updated_at").unwrap_or(0);
                Some((
                    json!({ "id": entity_id, "version": ver, "updatedAt": fmt_ms(upd) }),
                    ver,
                    upd,
                    false,
                ))
            }
            "materialbase" | "material_base" | "material_bases"
            | "procurementtemplate" | "procurement_template" | "procurement_templates" => {
                let sql = format!(
                    "SELECT id, version, updated_at FROM {} WHERE id = ? AND deleted = 0",
                    tbl
                );
                let row = sqlx::query(&sql)
                    .bind(entity_id)
                    .fetch_optional(&mut *conn)
                    .await
                    .ok()
                    .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("updated_at").unwrap_or(0);
                Some((
                    json!({ "id": entity_id, "version": ver, "updatedAt": fmt_ms(upd) }),
                    ver,
                    upd,
                    false,
                ))
            }
            "procurementtemplateversion" | "procurement_template_version" | "procurement_template_versions" => {
                let row = sqlx::query(
                    "SELECT id, version, created_at FROM procurement_template_versions WHERE id = ?",
                )
                .bind(entity_id)
                .fetch_optional(&mut *conn)
                .await
                .ok()
                .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("created_at").unwrap_or(0);
                Some((
                    json!({ "id": entity_id, "version": ver, "updatedAt": fmt_ms(upd) }),
                    ver,
                    upd,
                    false,
                ))
            }
            "settlementitem" | "settlement_item" | "settlement_items" => {
                let row = sqlx::query(
                    "SELECT si.id, si.version, si.created_at, s.contract_id FROM settlement_items si JOIN settlements s ON s.id = si.settlement_id WHERE si.id = ? AND s.project_id = ? AND s.deleted = 0",
                )
                .bind(entity_id)
                .bind(project_id)
                .fetch_optional(&mut *conn)
                .await
                .ok()
                .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("created_at").unwrap_or(0);
                let cid: Option<String> = row.try_get("contract_id").ok().flatten();
                let archived = Self::is_contract_archived_conn(conn, cid.as_deref()).await;
                Some((
                    json!({ "id": entity_id, "contractId": cid, "version": ver, "updatedAt": fmt_ms(upd) }),
                    ver,
                    upd,
                    archived,
                ))
            }
            "contractfulfillment" | "contract_fulfillment" | "contract_fulfillments"
            | "contractmaterial" | "contract_material" | "contract_materials"
            | "factoringcost" | "factoring_cost" | "factoring_costs"
            | "overduepayable" | "overdue_payable" | "overdue_payables"
            | "overduepayment" | "overdue_payment" | "overdue_payments" => {
                let sql = format!(
                    "SELECT t.id, t.contract_id, t.version, t.updated_at FROM {} t JOIN contracts c ON c.id = t.contract_id WHERE t.id = ? AND c.project_id = ? AND t.deleted = 0 AND c.deleted = 0",
                    tbl
                );
                let row = sqlx::query(&sql)
                    .bind(entity_id)
                    .bind(project_id)
                    .fetch_optional(&mut *conn)
                    .await
                    .ok()
                    .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("updated_at").unwrap_or(0);
                let cid: Option<String> = row.try_get("contract_id").ok().flatten();
                let archived = Self::is_contract_archived_conn(conn, cid.as_deref()).await;
                Some((
                    json!({ "id": entity_id, "contractId": cid, "version": ver, "updatedAt": fmt_ms(upd) }),
                    ver,
                    upd,
                    archived,
                ))
            }
            _ => {
                let sql = format!(
                    "SELECT id, version, updated_at FROM {} WHERE id = ? AND project_id = ? AND deleted = 0",
                    tbl
                );
                let row = sqlx::query(&sql)
                    .bind(entity_id)
                    .bind(project_id)
                    .fetch_optional(&mut *conn)
                    .await
                    .ok()
                    .flatten()?;
                let ver: i64 = row.try_get("version").unwrap_or(0);
                let upd: i64 = row.try_get("updated_at").unwrap_or(0);
                Some((
                    json!({ "id": entity_id, "version": ver, "updatedAt": fmt_ms(upd) }),
                    ver,
                    upd,
                    false,
                ))
            }
        }
    }

    pub(super) async fn is_contract_archived_conn(
        conn: &mut SqliteConnection,
        contract_id: Option<&str>,
    ) -> bool {
        let Some(cid) = contract_id.filter(|s| !s.trim().is_empty()) else {
            return false;
        };
        let archived: Option<i64> = sqlx::query_scalar(
            "SELECT CASE WHEN archived_at IS NOT NULL AND TRIM(CAST(archived_at AS TEXT)) <> '' THEN 1 ELSE 0 END FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(cid)
        .fetch_optional(&mut *conn)
        .await
        .ok()
        .flatten();
        archived.unwrap_or(0) != 0
    }

    pub(super) async fn apply_offline_entity_mutation_conn(
        &self,
        conn: &mut SqliteConnection,
        project_id: &str,
        user_id: &str,
        entity_type: &str,
        entity_id: &str,
        op: &str,
        payload: &Value,
    ) -> DomainResult<i64> {
        let tbl = norm_table(entity_type).ok_or_else(|| {
            DomainError::BadRequest(format!("暂不支持的离线实体类型: {}", entity_type))
        })?;
        let now = now_ms();

        if op == "DELETE" {
            if tbl == "settlement_items" {
                let res = sqlx::query(
                    "DELETE FROM settlement_items WHERE id = ? AND settlement_id IN (SELECT id FROM settlements WHERE project_id = ? AND deleted = 0)",
                )
                .bind(entity_id)
                .bind(project_id)
                .execute(&mut *conn)
                .await
                .map_err(db_err)?;
                if res.rows_affected() == 0 {
                    return Err(DomainError::NotFound("目标记录不存在".into()));
                }
                return Ok(0);
            }
            if tbl == "procurement_template_versions" {
                let res = sqlx::query("DELETE FROM procurement_template_versions WHERE id = ?")
                    .bind(entity_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                if res.rows_affected() == 0 {
                    return Err(DomainError::NotFound("目标记录不存在".into()));
                }
                return Ok(0);
            }
            let by_contract = matches!(
                tbl,
                "contract_fulfillments"
                    | "contract_materials"
                    | "factoring_costs"
                    | "overdue_payables"
                    | "overdue_payments"
            );
            let no_proj = matches!(
                tbl,
                "projects"
                    | "suppliers"
                    | "material_bases"
                    | "contract_templates"
                    | "procurement_templates"
                    | "subcontractors"
                    | "other_projects"
            );
            let res = if by_contract {
                let sql = format!(
                    "UPDATE {} SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND contract_id IN (SELECT id FROM contracts WHERE project_id = ? AND deleted = 0) AND deleted = 0",
                    tbl
                );
                sqlx::query(&sql).bind(now).bind(entity_id).bind(project_id).execute(&mut *conn).await.map_err(db_err)?
            } else if !no_proj {
                let sql = format!(
                    "UPDATE {} SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ? AND deleted = 0",
                    tbl
                );
                sqlx::query(&sql).bind(now).bind(entity_id).bind(project_id).execute(&mut *conn).await.map_err(db_err)?
            } else {
                let sql = format!(
                    "UPDATE {} SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
                    tbl
                );
                sqlx::query(&sql).bind(now).bind(entity_id).execute(&mut *conn).await.map_err(db_err)?
            };
            if res.rows_affected() == 0 {
                return Err(DomainError::NotFound("目标记录不存在".into()));
            }
            return Ok(0);
        }

        let lower = entity_type.trim().to_ascii_lowercase();
        match lower.as_str() {
            "project" | "projects" => match op {
                "CREATE" => {
                    let code = opt_str(payload, &["code"])
                        .ok_or_else(|| DomainError::BadRequest("项目编号不能为空".into()))?;
                    let name = opt_str(payload, &["name"])
                        .ok_or_else(|| DomainError::BadRequest("项目名称不能为空".into()))?;
                    sqlx::query(
                        r#"INSERT INTO projects (
                            id, code, name, name_abbr, status, description, self_contract_amount,
                            undertaker, package_leader, project_manager, material_origin,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, COALESCE(?, 'IN_PROGRESS'), ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(&code)
                    .bind(&name)
                    .bind(opt_str(payload, &["nameAbbr"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["description"]))
                    .bind(num_from_val(payload.get("selfContractAmount")))
                    .bind(opt_str(payload, &["undertaker"]))
                    .bind(opt_str(payload, &["packageLeader"]))
                    .bind(opt_str(payload, &["projectManager"]))
                    .bind(opt_str(payload, &["materialOrigin"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE projects SET
                            code = COALESCE(?, code),
                            name = COALESCE(?, name),
                            name_abbr = COALESCE(?, name_abbr),
                            status = COALESCE(?, status),
                            description = COALESCE(?, description),
                            self_contract_amount = COALESCE(?, self_contract_amount),
                            undertaker = COALESCE(?, undertaker),
                            package_leader = COALESCE(?, package_leader),
                            project_manager = COALESCE(?, project_manager),
                            material_origin = COALESCE(?, material_origin),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["code"]))
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["nameAbbr"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["description"]))
                    .bind(num_from_val(payload.get("selfContractAmount")))
                    .bind(opt_str(payload, &["undertaker"]))
                    .bind(opt_str(payload, &["packageLeader"]))
                    .bind(opt_str(payload, &["projectManager"]))
                    .bind(opt_str(payload, &["materialOrigin"]))
                    .bind(now)
                    .bind(entity_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM projects WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "supplier" | "suppliers" => match op {
                "CREATE" => {
                    let name = opt_str(payload, &["name"])
                        .ok_or_else(|| DomainError::BadRequest("供应商名称不能为空".into()))?;
                    let scope_pid = if self.supplier_share_scope().await == "PROJECT" {
                        Some(project_id)
                    } else {
                        None
                    };
                    sqlx::query(
                        r#"INSERT INTO suppliers (
                            id, project_id, name, legal_person, contact_name, contact_phone, contact_email,
                            address, bank_name, bank_account, contract_auth_person, contract_auth_phone,
                            contract_auth_id_no, status, remark, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'ACTIVE'), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(scope_pid)
                    .bind(&name)
                    .bind(opt_str(payload, &["legalPerson"]))
                    .bind(opt_str(payload, &["contactName"]))
                    .bind(opt_str(payload, &["contactPhone"]))
                    .bind(opt_str(payload, &["contactEmail"]))
                    .bind(opt_str(payload, &["address"]))
                    .bind(opt_str(payload, &["bankName"]))
                    .bind(opt_str(payload, &["bankAccount"]))
                    .bind(opt_str(payload, &["contractAuthPerson"]))
                    .bind(opt_str(payload, &["contractAuthPhone"]))
                    .bind(opt_str(payload, &["contractAuthIdNo"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE suppliers SET
                            name = COALESCE(?, name),
                            legal_person = COALESCE(?, legal_person),
                            contact_name = COALESCE(?, contact_name),
                            contact_phone = COALESCE(?, contact_phone),
                            contact_email = COALESCE(?, contact_email),
                            address = COALESCE(?, address),
                            bank_name = COALESCE(?, bank_name),
                            bank_account = COALESCE(?, bank_account),
                            status = COALESCE(?, status),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["legalPerson"]))
                    .bind(opt_str(payload, &["contactName"]))
                    .bind(opt_str(payload, &["contactPhone"]))
                    .bind(opt_str(payload, &["contactEmail"]))
                    .bind(opt_str(payload, &["address"]))
                    .bind(opt_str(payload, &["bankName"]))
                    .bind(opt_str(payload, &["bankAccount"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM suppliers WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "contract" | "contracts" => match op {
                "CREATE" => {
                    let name = opt_str(payload, &["name"])
                        .ok_or_else(|| DomainError::BadRequest("合同名称不能为空".into()))?;
                    let code = opt_str(payload, &["contractCode", "code"]);
                    let amt = num_from_val(payload.get("contractAmount").or_else(|| payload.get("amount")));
                    let status = opt_str(payload, &["status"]).unwrap_or_else(|| "DRAFT".into());
                    let sign_date = opt_str(payload, &["signDate"]);
                    sqlx::query(
                        r#"INSERT INTO contracts (
                            id, project_id, contract_code, code, name, type_code, supplier_id,
                            contract_amount, amount, status, sign_date, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&code)
                    .bind(&code)
                    .bind(&name)
                    .bind(opt_str(payload, &["typeCode"]))
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(amt)
                    .bind(amt)
                    .bind(&status)
                    .bind(&sign_date)
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let code = opt_str(payload, &["contractCode", "code"]);
                    let amt = num_from_val(payload.get("contractAmount").or_else(|| payload.get("amount")));
                    let res = sqlx::query(
                        r#"UPDATE contracts SET
                            contract_code = COALESCE(?, contract_code),
                            code = COALESCE(?, code),
                            name = COALESCE(?, name),
                            type_code = COALESCE(?, type_code),
                            supplier_id = COALESCE(?, supplier_id),
                            contract_amount = COALESCE(?, contract_amount),
                            amount = COALESCE(?, amount),
                            status = COALESCE(?, status),
                            sign_date = COALESCE(?, sign_date),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(&code)
                    .bind(&code)
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["typeCode"]))
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(amt)
                    .bind(amt)
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["signDate"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    if res.rows_affected() == 0 {
                        return Err(DomainError::NotFound("合同不存在".into()));
                    }
                    let v: i64 = sqlx::query_scalar("SELECT version FROM contracts WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "assetledger" | "asset_ledger" | "asset_ledgers" | "asset" => match op {
                "CREATE" => {
                    let source_code = opt_str(payload, &["sourceCode"]);
                    let qty = num_from_val(payload.get("qty"));
                    let price = num_from_val(payload.get("price"));
                    let in_use_qty = num_from_val(payload.get("inUseQty"));
                    let idle_qty = num_from_val(payload.get("idleQty"));
                    let scrap_qty = num_from_val(payload.get("scrapQty"));
                    let lost_qty = num_from_val(payload.get("lostQty"));
                    validate_offline_asset_qty(
                        source_code.as_deref(),
                        qty,
                        in_use_qty,
                        idle_qty,
                        scrap_qty,
                        lost_qty,
                    )?;
                    let total_amount = mul2_opt(qty, price)
                        .or_else(|| num_from_val(payload.get("totalAmount")).map(|x| calc_round2(Some(x))));
                    let date = parse_date_ms(payload.get("date"))?;
                    sqlx::query(
                        r#"INSERT INTO asset_ledgers (
                            id, project_id, date, source_code, category_l1_code, category_focus_code,
                            name, spec, unit, qty, price, total_amount, supplier_id, receive_unit,
                            responsible, in_use_qty, idle_qty, scrap_qty, lost_qty,
                            in_use_amount, idle_amount, scrap_amount, lost_amount, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(date)
                    .bind(&source_code)
                    .bind(opt_str(payload, &["categoryL1Code"]))
                    .bind(opt_str(payload, &["categoryFocusCode"]))
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["spec"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(qty)
                    .bind(price)
                    .bind(total_amount)
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(opt_str(payload, &["receiveUnit"]))
                    .bind(opt_str(payload, &["responsible"]))
                    .bind(in_use_qty)
                    .bind(idle_qty)
                    .bind(scrap_qty)
                    .bind(lost_qty)
                    .bind(mul2_opt(in_use_qty, price))
                    .bind(mul2_opt(idle_qty, price))
                    .bind(mul2_opt(scrap_qty, price))
                    .bind(mul2_opt(lost_qty, price))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    let row = sqlx::query(
                        "SELECT source_code, qty, price, in_use_qty, idle_qty, scrap_qty, lost_qty FROM asset_ledgers WHERE id = ? AND project_id = ? AND deleted = 0",
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db_err)?
                    .ok_or_else(|| DomainError::NotFound("资产台账记录不存在".into()))?;
                    let source_code = if payload.get("sourceCode").is_some() {
                        opt_str(payload, &["sourceCode"])
                    } else {
                        row.try_get("source_code").ok().flatten()
                    };
                    let qty = if payload.get("qty").is_some() {
                        num_from_val(payload.get("qty"))
                    } else {
                        row.try_get("qty").ok().flatten()
                    };
                    let price = if payload.get("price").is_some() {
                        num_from_val(payload.get("price"))
                    } else {
                        row.try_get("price").ok().flatten()
                    };
                    let in_use_qty = if payload.get("inUseQty").is_some() {
                        num_from_val(payload.get("inUseQty"))
                    } else {
                        row.try_get("in_use_qty").ok().flatten()
                    };
                    let idle_qty = if payload.get("idleQty").is_some() {
                        num_from_val(payload.get("idleQty"))
                    } else {
                        row.try_get("idle_qty").ok().flatten()
                    };
                    let scrap_qty = if payload.get("scrapQty").is_some() {
                        num_from_val(payload.get("scrapQty"))
                    } else {
                        row.try_get("scrap_qty").ok().flatten()
                    };
                    let lost_qty = if payload.get("lostQty").is_some() {
                        num_from_val(payload.get("lostQty"))
                    } else {
                        row.try_get("lost_qty").ok().flatten()
                    };
                    validate_offline_asset_qty(
                        source_code.as_deref(),
                        qty,
                        in_use_qty,
                        idle_qty,
                        scrap_qty,
                        lost_qty,
                    )?;
                    let total_amount = mul2_opt(qty, price);
                    sqlx::query(
                        r#"UPDATE asset_ledgers SET
                            source_code = ?, category_l1_code = COALESCE(?, category_l1_code),
                            category_focus_code = COALESCE(?, category_focus_code),
                            name = COALESCE(?, name), spec = COALESCE(?, spec), unit = COALESCE(?, unit),
                            qty = ?, price = ?, total_amount = COALESCE(?, total_amount),
                            receive_unit = COALESCE(?, receive_unit), responsible = COALESCE(?, responsible),
                            in_use_qty = ?, idle_qty = ?, scrap_qty = ?, lost_qty = ?,
                            in_use_amount = ?, idle_amount = ?, scrap_amount = ?, lost_amount = ?,
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(&source_code)
                    .bind(opt_str(payload, &["categoryL1Code"]))
                    .bind(opt_str(payload, &["categoryFocusCode"]))
                    .bind(opt_str(payload, &["name"]))
                    .bind(opt_str(payload, &["spec"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(qty)
                    .bind(price)
                    .bind(total_amount)
                    .bind(opt_str(payload, &["receiveUnit"]))
                    .bind(opt_str(payload, &["responsible"]))
                    .bind(in_use_qty)
                    .bind(idle_qty)
                    .bind(scrap_qty)
                    .bind(lost_qty)
                    .bind(mul2_opt(in_use_qty, price))
                    .bind(mul2_opt(idle_qty, price))
                    .bind(mul2_opt(scrap_qty, price))
                    .bind(mul2_opt(lost_qty, price))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM asset_ledgers WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "laborauthledger" | "labor_auth_ledger" | "labor_auth_ledgers" | "labor" => match op {
                "CREATE" => {
                    let sub_name = opt_str(payload, &["subcontractorName"])
                        .ok_or_else(|| DomainError::BadRequest("分包商名称不能为空".into()))?;
                    sqlx::query(
                        r#"INSERT INTO labor_auth_ledgers (
                            id, project_id, subcontractor_id, subcontractor_name, subcontract_content,
                            legal_person, authorized_person, authorized_person_id_no, project_name,
                            status, remark, created_by, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'EDITING', ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(opt_str(payload, &["subcontractorId"]))
                    .bind(&sub_name)
                    .bind(opt_str(payload, &["subcontractContent"]))
                    .bind(opt_str(payload, &["legalPerson"]))
                    .bind(opt_str(payload, &["authorizedPerson"]))
                    .bind(opt_str(payload, &["authorizedPersonIdNo"]))
                    .bind(opt_str(payload, &["projectName"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(user_id)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE labor_auth_ledgers SET
                            subcontractor_name = COALESCE(?, subcontractor_name),
                            subcontract_content = COALESCE(?, subcontract_content),
                            legal_person = COALESCE(?, legal_person),
                            authorized_person = COALESCE(?, authorized_person),
                            authorized_person_id_no = COALESCE(?, authorized_person_id_no),
                            project_name = COALESCE(?, project_name),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["subcontractorName"]))
                    .bind(opt_str(payload, &["subcontractContent"]))
                    .bind(opt_str(payload, &["legalPerson"]))
                    .bind(opt_str(payload, &["authorizedPerson"]))
                    .bind(opt_str(payload, &["authorizedPersonIdNo"]))
                    .bind(opt_str(payload, &["projectName"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM labor_auth_ledgers WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "procurementtask" | "procurement_task" | "procurement_tasks" => match op {
                "CREATE" => {
                    let task_type = opt_str(payload, &["type"]).unwrap_or_else(|| "SINGLE".into());
                    let content = opt_str(payload, &["content"])
                        .ok_or_else(|| DomainError::BadRequest("采购内容不能为空".into()))?;
                    let task_no = opt_str(payload, &["taskNo"])
                        .unwrap_or_else(|| format!("PROC-OFF-{}", &entity_id[..entity_id.len().min(8)]));
                    sqlx::query(
                        r#"INSERT INTO procurement_tasks (
                            id, project_id, task_no, type, content, purpose, status, stage, pre_meeting_required,
                            procurement_category, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, 'NOT_STARTED', 0, 0, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&task_no)
                    .bind(&task_type)
                    .bind(&content)
                    .bind(opt_str(payload, &["purpose"]))
                    .bind(opt_str(payload, &["procurementCategory"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE procurement_tasks SET
                            content = COALESCE(?, content),
                            purpose = COALESCE(?, purpose),
                            procurement_category = COALESCE(?, procurement_category),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["content"]))
                    .bind(opt_str(payload, &["purpose"]))
                    .bind(opt_str(payload, &["procurementCategory"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM procurement_tasks WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "laborreceivingdoc" | "labor_receiving_doc" | "labor_receiving_docs" => match op {
                "CREATE" => {
                    let sub_id = opt_str(payload, &["subcontractorId"])
                        .ok_or_else(|| DomainError::BadRequest("请选择分包单位".into()))?;
                    let sub_name = opt_str(payload, &["subcontractorName"]).unwrap_or_else(|| sub_id.clone());
                    let period = opt_str(payload, &["period"])
                        .ok_or_else(|| DomainError::BadRequest("请选择结算期".into()))?;
                    let doc_no = opt_str(payload, &["docNo"])
                        .unwrap_or_else(|| format!("LRD-OFF-{}", &entity_id[..entity_id.len().min(6)]));
                    sqlx::query(
                        r#"INSERT INTO labor_receiving_docs (
                            id, project_id, doc_no, subcontractor_id, subcontractor_name, period,
                            contract_name, status, remark, created_by, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'DRAFT'), ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&doc_no)
                    .bind(&sub_id)
                    .bind(&sub_name)
                    .bind(&period)
                    .bind(opt_str(payload, &["contractName"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(user_id)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE labor_receiving_docs SET
                            contract_name = COALESCE(?, contract_name),
                            status = COALESCE(?, status),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["contractName"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM labor_receiving_docs WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "monthlyprofitloss" | "monthly_profit_loss" | "monthly_profit_losses" => match op {
                "CREATE" => {
                    let period = opt_str(payload, &["period"])
                        .ok_or_else(|| DomainError::BadRequest("请选择结算期".into()))?;
                    sqlx::query(
                        r#"INSERT INTO monthly_profit_losses (
                            id, project_id, period, six_savings_amount, total_deduct_amount, remark,
                            created_by, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&period)
                    .bind(num_from_val(payload.get("sixSavingsAmount")))
                    .bind(num_from_val(payload.get("totalDeductAmount")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(user_id)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE monthly_profit_losses SET
                            six_savings_amount = COALESCE(?, six_savings_amount),
                            total_deduct_amount = COALESCE(?, total_deduct_amount),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("sixSavingsAmount")))
                    .bind(num_from_val(payload.get("totalDeductAmount")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM monthly_profit_losses WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "dailyreport" | "daily_report" | "daily_reports" => match op {
                "CREATE" => {
                    sqlx::query(
                        r#"INSERT INTO daily_reports (
                            id, project_id, material_base_id, contract_id, supplier_id,
                            material_name, spec, unit, settle_qty, amount_after_tax, entry_date,
                            confirm_status_code, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'PENDING'), 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(opt_str(payload, &["materialBaseId"]))
                    .bind(opt_str(payload, &["contractId"]))
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(opt_str(payload, &["materialName"]))
                    .bind(opt_str(payload, &["spec"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(num_from_val(payload.get("settleQty")))
                    .bind(num_from_val(payload.get("amountAfterTax")))
                    .bind(parse_date_ms(payload.get("entryDate"))?)
                    .bind(opt_str(payload, &["confirmStatusCode"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE daily_reports SET
                            material_name = COALESCE(?, material_name),
                            spec = COALESCE(?, spec),
                            unit = COALESCE(?, unit),
                            settle_qty = COALESCE(?, settle_qty),
                            amount_after_tax = COALESCE(?, amount_after_tax),
                            confirm_status_code = COALESCE(?, confirm_status_code),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["materialName"]))
                    .bind(opt_str(payload, &["spec"]))
                    .bind(opt_str(payload, &["unit"]))
                    .bind(num_from_val(payload.get("settleQty")))
                    .bind(num_from_val(payload.get("amountAfterTax")))
                    .bind(opt_str(payload, &["confirmStatusCode"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM daily_reports WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "receiptorder" | "receipt_order" | "receipt_orders" => match op {
                "CREATE" => {
                    let order_no = opt_str(payload, &["orderNo"])
                        .unwrap_or_else(|| format!("RO-OFF-{}", &entity_id[..entity_id.len().min(6)]));
                    sqlx::query(
                        r#"INSERT INTO receipt_orders (
                            id, project_id, order_no, supplier_id, supplier_name, receiving_unit_id,
                            receiving_unit_name, receiving_unit_type, order_date, status, remark,
                            created_by, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'DRAFT'), ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&order_no)
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(opt_str(payload, &["supplierName"]))
                    .bind(opt_str(payload, &["receivingUnitId"]))
                    .bind(opt_str(payload, &["receivingUnitName"]))
                    .bind(opt_str(payload, &["receivingUnitType"]))
                    .bind(parse_date_ms(payload.get("orderDate"))?)
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(user_id)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE receipt_orders SET
                            order_no = COALESCE(?, order_no),
                            status = COALESCE(?, status),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["orderNo"]))
                    .bind(opt_str(payload, &["status"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM receipt_orders WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "settlement" | "settlements" => match op {
                "CREATE" => {
                    sqlx::query(
                        r#"INSERT INTO settlements (
                            id, project_id, contract_id, code, type_code, amount, deduct_amount,
                            actual_amount, settle_date, status_code, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'DRAFT'), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(opt_str(payload, &["contractId"]))
                    .bind(opt_str(payload, &["code"]))
                    .bind(opt_str(payload, &["typeCode"]))
                    .bind(num_from_val(payload.get("amount")))
                    .bind(num_from_val(payload.get("deductAmount")))
                    .bind(num_from_val(payload.get("actualAmount")))
                    .bind(parse_date_ms(payload.get("settleDate"))?)
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE settlements SET
                            amount = COALESCE(?, amount),
                            deduct_amount = COALESCE(?, deduct_amount),
                            actual_amount = COALESCE(?, actual_amount),
                            status_code = COALESCE(?, status_code),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("amount")))
                    .bind(num_from_val(payload.get("deductAmount")))
                    .bind(num_from_val(payload.get("actualAmount")))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM settlements WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "finalsettlement" | "final_settlement" | "final_settlements" => match op {
                "CREATE" => {
                    let cid = opt_str(payload, &["contractId"])
                        .ok_or_else(|| DomainError::BadRequest("contractId 不能为空".into()))?;
                    sqlx::query(
                        r#"INSERT INTO final_settlements (
                            id, project_id, contract_id, code, status_code, settled_at,
                            total_amount, reduce_amount, doc_number, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, COALESCE(?, 'PENDING_ATTACHMENT'), ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&cid)
                    .bind(opt_str(payload, &["code"]))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(parse_date_ms(payload.get("settledAt"))?)
                    .bind(num_from_val(payload.get("totalAmount")))
                    .bind(num_from_val(payload.get("reduceAmount")))
                    .bind(opt_str(payload, &["docNumber"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE final_settlements SET
                            status_code = COALESCE(?, status_code),
                            total_amount = COALESCE(?, total_amount),
                            reduce_amount = COALESCE(?, reduce_amount),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(num_from_val(payload.get("totalAmount")))
                    .bind(num_from_val(payload.get("reduceAmount")))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM final_settlements WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "invoice" | "invoices" => match op {
                "CREATE" => {
                    sqlx::query(
                        r#"INSERT INTO invoices (
                            id, project_id, contract_id, settlement_id, goods_category, settle_period,
                            invoice_code, invoice_no, type_code, invoice_date, issuer, receiver,
                            amount_with_tax, status_code, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'WAIT_VERIFY'), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(opt_str(payload, &["contractId"]))
                    .bind(opt_str(payload, &["settlementId"]))
                    .bind(opt_str(payload, &["goodsCategory"]))
                    .bind(opt_str(payload, &["settlePeriod"]))
                    .bind(opt_str(payload, &["invoiceCode"]))
                    .bind(opt_str(payload, &["invoiceNo"]))
                    .bind(opt_str(payload, &["typeCode"]))
                    .bind(parse_date_ms(payload.get("invoiceDate"))?)
                    .bind(opt_str(payload, &["issuer"]))
                    .bind(opt_str(payload, &["receiver"]))
                    .bind(num_from_val(payload.get("amountWithTax")))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE invoices SET
                            invoice_no = COALESCE(?, invoice_no),
                            amount_with_tax = COALESCE(?, amount_with_tax),
                            status_code = COALESCE(?, status_code),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(opt_str(payload, &["invoiceNo"]))
                    .bind(num_from_val(payload.get("amountWithTax")))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM invoices WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "paymentrecord" | "payment_record" | "payment_records" => match op {
                "CREATE" => {
                    sqlx::query(
                        r#"INSERT INTO payment_records (
                            id, project_id, contract_id, pay_month, amount, method_code, pay_date,
                            status_code, remark, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'PAID'), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(opt_str(payload, &["contractId"]))
                    .bind(opt_str(payload, &["payMonth"]))
                    .bind(num_from_val(payload.get("amount")))
                    .bind(opt_str(payload, &["methodCode"]))
                    .bind(parse_date_ms(payload.get("payDate"))?)
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE payment_records SET
                            amount = COALESCE(?, amount),
                            pay_month = COALESCE(?, pay_month),
                            status_code = COALESCE(?, status_code),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("amount")))
                    .bind(opt_str(payload, &["payMonth"]))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM payment_records WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "paymentprocedure" | "payment_procedure" | "payment_procedures" => match op {
                "CREATE" => {
                    sqlx::query(
                        r#"INSERT INTO payment_procedures (
                            id, project_id, supplier_id, contract_id, code, settle_cum_amount,
                            paid_cum_amount, unpaid_amount, pay_date, status_code, remark,
                            created_by, version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'DRAFT'), ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(opt_str(payload, &["contractId"]))
                    .bind(opt_str(payload, &["code"]))
                    .bind(num_from_val(payload.get("settleCumAmount")))
                    .bind(num_from_val(payload.get("paidCumAmount")))
                    .bind(num_from_val(payload.get("unpaidAmount")))
                    .bind(parse_date_ms(payload.get("payDate"))?)
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(user_id)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE payment_procedures SET
                            settle_cum_amount = COALESCE(?, settle_cum_amount),
                            paid_cum_amount = COALESCE(?, paid_cum_amount),
                            unpaid_amount = COALESCE(?, unpaid_amount),
                            status_code = COALESCE(?, status_code),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("settleCumAmount")))
                    .bind(num_from_val(payload.get("paidCumAmount")))
                    .bind(num_from_val(payload.get("unpaidAmount")))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM payment_procedures WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            "repaymentagreement" | "repayment_agreement" | "repayment_agreements" => match op {
                "CREATE" => {
                    let code = opt_str(payload, &["code"])
                        .unwrap_or_else(|| format!("RA-OFF-{}", &entity_id[..entity_id.len().min(6)]));
                    sqlx::query(
                        r#"INSERT INTO repayment_agreements (
                            id, project_id, code, supplier_id, contract_id, material, sign_date,
                            settle_amount, agreed_debt_amount, paid_before_sign, paid_after_sign,
                            overdue_unpaid, status_code, remark,
                            version, synced, deleted, created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, 'ACTIVE'), ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(entity_id)
                    .bind(project_id)
                    .bind(&code)
                    .bind(opt_str(payload, &["supplierId"]))
                    .bind(opt_str(payload, &["contractId"]))
                    .bind(opt_str(payload, &["material"]))
                    .bind(parse_date_ms(payload.get("signDate"))?)
                    .bind(num_from_val(payload.get("settleAmount")))
                    .bind(num_from_val(payload.get("agreedDebtAmount")))
                    .bind(num_from_val(payload.get("paidBeforeSign")))
                    .bind(num_from_val(payload.get("paidAfterSign")))
                    .bind(num_from_val(payload.get("overdueUnpaid")))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    Ok(0)
                }
                "UPDATE" => {
                    sqlx::query(
                        r#"UPDATE repayment_agreements SET
                            settle_amount = COALESCE(?, settle_amount),
                            agreed_debt_amount = COALESCE(?, agreed_debt_amount),
                            overdue_unpaid = COALESCE(?, overdue_unpaid),
                            status_code = COALESCE(?, status_code),
                            remark = COALESCE(?, remark),
                            version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ? AND project_id = ? AND deleted = 0"#,
                    )
                    .bind(num_from_val(payload.get("settleAmount")))
                    .bind(num_from_val(payload.get("agreedDebtAmount")))
                    .bind(num_from_val(payload.get("overdueUnpaid")))
                    .bind(opt_str(payload, &["statusCode"]))
                    .bind(opt_str(payload, &["remark"]))
                    .bind(now)
                    .bind(entity_id)
                    .bind(project_id)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let v: i64 = sqlx::query_scalar("SELECT version FROM repayment_agreements WHERE id = ?")
                        .bind(entity_id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db_err)?;
                    Ok(v)
                }
                _ => Err(DomainError::BadRequest(format!("不支持的操作: {}", op))),
            },
            _ => {
                self.apply_offline_ext_mutation_conn(
                    conn,
                    project_id,
                    user_id,
                    entity_type,
                    entity_id,
                    op,
                    payload,
                    now,
                )
                .await
            }
        }
    }

}
