use super::*;
use super::config::register_tx_lock;

impl LocalStore {

    pub async fn register_confirm_tx(
        &self,
        project_id: &str,
        body: &Value,
        can_edit_supplier: bool,
    ) -> DomainResult<Value> {
        let c = body.get("contract").and_then(|v| v.as_object());
        let s = body.get("supplier").and_then(|v| v.as_object());
        let str_of = |obj: Option<&serde_json::Map<String, Value>>, k: &str| -> Option<String> {
            obj.and_then(|m| m.get(k))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let num_of = |obj: Option<&serde_json::Map<String, Value>>, k: &str| -> Option<f64> {
            obj.and_then(|m| m.get(k)).and_then(|v| {
                v.as_f64().or_else(|| {
                    v.as_str().and_then(|s| {
                        let cleaned = s.replace([',', '，', '￥', '¥', '元', ' '], "");
                        cleaned.parse::<f64>().ok()
                    })
                })
            })
        };

        let code = str_of(c, "code")
            .ok_or_else(|| DomainError::BadRequest("合同编号不能为空".into()))?;
        let name = str_of(c, "name")
            .ok_or_else(|| DomainError::BadRequest("合同名称不能为空".into()))?;
        let amount = num_of(c, "amountWithTax")
            .or_else(|| num_of(c, "amount"))
            .filter(|&a| a.is_finite() && a >= 0.0)
            .ok_or_else(|| DomainError::BadRequest("合同金额必须是不小于 0 的数字".into()))?;

        let sign_date = str_of(c, "signDate");
        if let Some(sd) = &sign_date {
            if chrono::NaiveDate::parse_from_str(sd, "%Y-%m-%d").is_err() {
                return Err(DomainError::BadRequest(
                    "签订日期不是有效日期（应为 YYYY-MM-DD，例如 2026-02-28）".into(),
                ));
            }
        }
        let tax_rate_pct = match num_of(c, "taxRatePct") {
            None => None,
            Some(r) => {
                if !r.is_finite() || r < 0.0 {
                    return Err(DomainError::BadRequest("税率不能为负数".into()));
                }
                let norm = if r > 0.0 && r <= 1.0 { r * 100.0 } else { r };
                if norm > 100.0 {
                    return Err(DomainError::BadRequest(
                        "税率超过 100%：这里要填百分数，13 表示 13%".into(),
                    ));
                }
                Some(cms_calc::calc_round4(Some(norm)))
            }
        };

        let mut supplier_id = body
            .get("supplierId")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let skip_supplier = body
            .get("skipSupplier")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let supplier_name = str_of(s, "name");

        if let Some(sid) = &supplier_id {
            if self.get_supplier(sid).await?.is_none() {
                return Err(DomainError::NotFound("供应商不存在".into()));
            }
        }

        let will_create_supplier =
            supplier_id.is_none() && !skip_supplier && supplier_name.is_some();
        if will_create_supplier && !can_edit_supplier {
            return Err(DomainError::Forbidden(
                "新增供应商需要「供应商-编辑」权限：可以改选已有供应商，或请管理员授权后再登记".into(),
            ));
        }

        // Pre-prepare material rows and read table metadata BEFORE opening the SQLite transaction
        // (essential for `:memory:` pools with `max_connections = 1`).
        let write_materials = body
            .get("writeMaterials")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let mut material_skipped = 0usize;
        let mut material_merged = 0usize;
        let mut merged_rows: Vec<(String, String, String, Option<f64>, Option<f64>, Option<f64>)> =
            Vec::new();
        if write_materials {
            if let Some(items) = body.get("items").and_then(|v| v.as_array()) {
                let mut key_idx: HashMap<String, usize> = HashMap::new();
                for raw in items {
                    let mname = raw
                        .get("name")
                        .or_else(|| raw.get("物资名称"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default();
                    if mname.is_empty() {
                        material_skipped += 1;
                        continue;
                    }
                    let spec = raw
                        .get("spec")
                        .or_else(|| raw.get("规格型号"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default();
                    let unit = raw
                        .get("unit")
                        .or_else(|| raw.get("计量单位"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "项".to_string());
                    let qty = raw
                        .get("qty")
                        .or_else(|| raw.get("数量"))
                        .and_then(|v| v.as_f64());
                    let pwt = raw
                        .get("priceWithTax")
                        .or_else(|| raw.get("unitPriceWithTax"))
                        .or_else(|| raw.get("含税单价"))
                        .and_then(|v| v.as_f64());
                    let twt = raw
                        .get("totalWithTax")
                        .or_else(|| raw.get("amountWithTax"))
                        .or_else(|| raw.get("含税合价"))
                        .and_then(|v| v.as_f64())
                        .or_else(|| match (qty, pwt) {
                            (Some(q), Some(p)) => Some(cms_calc::calc_round4(Some(q * p))),
                            _ => None,
                        });
                    let key = format!("{}||{}", mname, spec);
                    if let Some(&idx) = key_idx.get(&key) {
                        material_merged += 1;
                        let r = &mut merged_rows[idx];
                        r.3 = match (r.3, qty) {
                            (Some(a), Some(b)) => Some(cms_calc::calc_round4(Some(a + b))),
                            (a, b) => a.or(b),
                        };
                        r.5 = match (r.5, twt) {
                            (Some(a), Some(b)) => Some(cms_calc::calc_round4(Some(a + b))),
                            (a, b) => a.or(b),
                        };
                    } else {
                        key_idx.insert(key, merged_rows.len());
                        merged_rows.push((mname, spec, unit, qty, pwt, twt));
                    }
                }
            }
        }

        let s_cols = self.ai_table_columns("suppliers").await;
        let c_cols = self.ai_table_columns("contracts").await;
        let has_mb = self.table_exists("material_bases").await;
        let has_cm = self.table_exists("contract_materials").await;

        let _write_guard = register_tx_lock().lock().await;
        let mut conn = self.pool.acquire().await.map_err(db_err)?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
        let now = now_ms();

        let tx_res: DomainResult<Value> = async {
            // 1) 检查或新建供应商（在同一事务内）
            let mut supplier_created = false;
            if will_create_supplier {
                if let Some(sname) = &supplier_name {
                    let existing: Option<String> = sqlx::query_scalar(
                        "SELECT id FROM suppliers WHERE name = ? AND deleted = 0 LIMIT 1",
                    )
                    .bind(sname)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    if let Some(eid) = existing {
                        supplier_id = Some(eid);
                    } else {
                        let any_dup: Option<String> = sqlx::query_scalar(
                            "SELECT id FROM suppliers WHERE name = ? LIMIT 1",
                        )
                        .bind(sname)
                        .fetch_optional(&mut *conn)
                        .await
                        .map_err(db_err)?;
                        if any_dup.is_some() {
                            return Err(DomainError::Conflict("供应商名称已存在".into()));
                        }
                        let sid = Uuid::new_v4().simple().to_string();
                        sqlx::query(
                            "INSERT INTO suppliers (id, name, legal_person, contact_name, contact_phone, status, version, synced, deleted, created_at, updated_at)
                             VALUES (?, ?, ?, ?, ?, 'ACTIVE', 0, 0, 0, ?, ?)",
                        )
                        .bind(&sid)
                        .bind(sname)
                        .bind(str_of(s, "legalPerson"))
                        .bind(str_of(s, "contactName"))
                        .bind(str_of(s, "contactPhone"))
                        .bind(now)
                        .bind(now)
                        .execute(&mut *conn)
                        .await
                        .map_err(db_err)?;
                        for (col, val) in [
                            ("contact_email", str_of(s, "contactEmail")),
                            ("bank_name", str_of(s, "bankName")),
                            ("bank_account", str_of(s, "bankAccount")),
                            ("address", str_of(s, "address")),
                        ] {
                            if s_cols.contains(col) {
                                if let Some(sv) = val {
                                    let q = format!("UPDATE suppliers SET {} = ? WHERE id = ?", col);
                                    sqlx::query(&q)
                                        .bind(sv)
                                        .bind(&sid)
                                        .execute(&mut *conn)
                                        .await
                                        .map_err(db_err)?;
                                }
                            }
                        }
                        supplier_id = Some(sid);
                        supplier_created = true;
                    }
                }
            }

            // 2) 合同编号查重 + 写入合同（在同一事务内）
            let dup_sql = if c_cols.contains("code") {
                "SELECT COUNT(*) FROM contracts WHERE deleted = 0 AND (code = ? OR contract_code = ?)"
            } else {
                "SELECT COUNT(*) FROM contracts WHERE deleted = 0 AND contract_code = ?"
            };
            let dup_count: i64 = if c_cols.contains("code") {
                sqlx::query_scalar(dup_sql)
                    .bind(&code)
                    .bind(&code)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db_err)?
            } else {
                sqlx::query_scalar(dup_sql)
                    .bind(&code)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db_err)?
            };
            if dup_count > 0 {
                return Err(DomainError::BadRequest(format!(
                    "合同编号 {} 已存在",
                    code
                )));
            }

            let contract_id = Uuid::new_v4().to_string();
            let remark = str_of(c, "remark");
            sqlx::query(
                r#"INSERT INTO contracts (
                    id, project_id, contract_code, name, supplier_id, contract_amount, status, sign_date, remark,
                    version, synced, deleted, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, 'DRAFT', ?, ?, 0, 0, 0, ?, ?)"#,
            )
            .bind(&contract_id)
            .bind(project_id)
            .bind(&code)
            .bind(&name)
            .bind(&supplier_id)
            .bind(amount)
            .bind(&sign_date)
            .bind(&remark)
            .bind(now)
            .bind(now)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;

            // 若 Batch 2 扩展列已存在，一并写入
            for (col, val_str, val_num) in [
                ("code", Some(code.clone()), None),
                ("type_code", str_of(c, "typeCode"), None),
                ("payment_mode", str_of(c, "paymentMode"), None),
                ("material_description", str_of(c, "materialDescription"), None),
                ("amount", None, Some(amount)),
                ("tax_rate_pct", None, tax_rate_pct),
            ] {
                if c_cols.contains(col) {
                    if let Some(sv) = val_str {
                        let q = format!("UPDATE contracts SET {} = ? WHERE id = ?", col);
                        sqlx::query(&q)
                            .bind(sv)
                            .bind(&contract_id)
                            .execute(&mut *conn)
                            .await
                            .map_err(db_err)?;
                    } else if let Some(nv) = val_num {
                        let q = format!("UPDATE contracts SET {} = ? WHERE id = ?", col);
                        sqlx::query(&q)
                            .bind(nv)
                            .bind(&contract_id)
                            .execute(&mut *conn)
                            .await
                            .map_err(db_err)?;
                    }
                }
            }

            // 3) 可选写入物资明细（在同一事务内）
            let mut material_count = 0usize;
            let mut material_base_created = 0usize;

            if write_materials && has_mb && has_cm && !merged_rows.is_empty() {
                for (sort_i, (mname, spec, unit, qty, pwt, twt)) in merged_rows.into_iter().enumerate() {
                    let mb_id: Option<String> = sqlx::query_scalar(
                        "SELECT id FROM material_bases WHERE name = ? AND spec = ? AND status = 1 LIMIT 1",
                    )
                    .bind(&mname)
                    .bind(&spec)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    let base_id = if let Some(eid) = mb_id {
                        eid
                    } else {
                        let nid = Uuid::new_v4().to_string();
                        sqlx::query(
                            "INSERT INTO material_bases (id, name, spec, unit, is_asset, is_safety_material, status, remark, version, synced, deleted, created_at, updated_at)
                             VALUES (?, ?, ?, ?, 0, 0, 1, '由 AI 文件登记自动创建', 0, 0, 0, ?, ?)",
                        )
                        .bind(&nid)
                        .bind(&mname)
                        .bind(&spec)
                        .bind(&unit)
                        .bind(now)
                        .bind(now)
                        .execute(&mut *conn)
                        .await
                        .map_err(db_err)?;
                        material_base_created += 1;
                        nid
                    };
                    let cm_id = Uuid::new_v4().to_string();
                    let pbt = match (pwt, tax_rate_pct) {
                        (Some(p), Some(r)) if r > -100.0 => {
                            Some(cms_calc::calc_round4(Some(p / (1.0 + r / 100.0))))
                        }
                        _ => None,
                    };
                    sqlx::query(
                        "INSERT INTO contract_materials (id, contract_id, material_base_id, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, sort_order, version, synced, deleted, created_at, updated_at)
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
                    )
                    .bind(&cm_id)
                    .bind(&contract_id)
                    .bind(&base_id)
                    .bind(&unit)
                    .bind(qty)
                    .bind(pbt)
                    .bind(tax_rate_pct)
                    .bind(pwt)
                    .bind(twt)
                    .bind((sort_i + 1) as i64)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *conn)
                    .await
                    .map_err(db_err)?;
                    material_count += 1;
                }
            }

            Ok(json!({
                "supplierId": supplier_id,
                "supplierCreated": supplier_created,
                "contractId": contract_id,
                "code": code,
                "name": name,
                "materialCount": material_count,
                "materialBaseCreated": material_base_created,
                "materialSkipped": material_skipped,
                "materialMerged": material_merged,
            }))
        }
        .await;

        match tx_res {
            Ok(val) => {
                if let Err(e) = sqlx::query("COMMIT").execute(&mut *conn).await {
                    let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                    return Err(db_err(e));
                }
                Ok(val)
            }
            Err(e) => {
                let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                Err(e)
            }
        }
    }
}
