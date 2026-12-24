use super::*;

impl LocalStore {

    pub async fn load_scoped_projects(
        &self,
        user_id: Option<&str>,
        is_super_admin: bool,
        wanted_ids: Option<&[String]>,
    ) -> DomainResult<Vec<ScopedProjectRow>> {
        let cols = self.ai_table_columns("projects").await;
        let has_members = self.table_exists("project_members").await;
        let select_cols = [
            "id",
            "code",
            "name",
            "name_abbr",
            "self_contract_amount",
        ];
        let opt_cols = [
            "code_abbr",
            "undertaker",
            "package_leader",
            "project_manager",
            "province_city",
            "site_location",
            "project_address",
            "material_origin",
            "start_date",
            "end_date",
            "settlement_start_date",
        ];
        let mut exprs: Vec<String> = select_cols.iter().map(|c| c.to_string()).collect();
        for c in opt_cols {
            if cols.contains(c) {
                exprs.push(c.to_string());
            } else {
                exprs.push(format!("NULL AS {}", c));
            }
        }
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT {} FROM projects WHERE deleted = 0",
            exprs.join(", ")
        ));
        if !is_super_admin && has_members {
            if let Some(uid) = user_id {
                qb.push(" AND id IN (SELECT project_id FROM project_members WHERE user_id = ");
                qb.push_bind(uid.to_string());
                qb.push(")");
            }
        }
        qb.push(" ORDER BY code ASC");
        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let mut out = Vec::new();
        for r in rows {
            let id: String = r.try_get("id").map_err(db_err)?;
            if let Some(ids) = wanted_ids {
                if !ids.is_empty() && !ids.contains(&id) {
                    continue;
                }
            }
            out.push(ScopedProjectRow {
                id,
                code: r.try_get("code").map_err(db_err)?,
                name: r.try_get("name").map_err(db_err)?,
                name_abbr: row_str(&r, "name_abbr"),
                code_abbr: row_str(&r, "code_abbr"),
                undertaker: row_str(&r, "undertaker"),
                package_leader: row_str(&r, "package_leader"),
                project_manager: row_str(&r, "project_manager"),
                province_city: row_str(&r, "province_city"),
                site_location: row_str(&r, "site_location"),
                project_address: row_str(&r, "project_address"),
                material_origin: row_str(&r, "material_origin"),
                self_contract_amount: row_f64(&r, "self_contract_amount"),
                start_date: row_date_str(&r, "start_date"),
                end_date: row_date_str(&r, "end_date"),
                settlement_start_date: row_date_str(&r, "settlement_start_date"),
            });
        }
        Ok(out)
    }

    pub async fn load_contracts_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<ContractFactRow>> {
        if project_ids.is_empty() || !self.table_exists("contracts").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("contracts").await;
        let has_ext = self.table_exists("contract_exts").await;
        let code_expr = if cols.contains("code") {
            "COALESCE(c.code, c.contract_code) AS code"
        } else {
            "c.contract_code AS code"
        };
        let amount_expr = if cols.contains("amount") {
            "COALESCE(c.amount, c.contract_amount) AS amount"
        } else {
            "c.contract_amount AS amount"
        };
        let opt = |col: &str| -> String {
            if cols.contains(col) {
                format!("c.{}", col)
            } else {
                format!("NULL AS {}", col)
            }
        };
        let pay_ratio_expr = if has_ext {
            "ext.current_pay_ratio AS current_pay_ratio"
        } else {
            "NULL AS current_pay_ratio"
        };
        let join_ext = if has_ext {
            "LEFT JOIN contract_exts ext ON ext.contract_id = c.id"
        } else {
            ""
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT c.id, c.project_id, {code_expr}, c.name, c.supplier_id, c.status, c.sign_date, c.remark, {amount_expr}, {type_code}, {exec_status}, {signed_date}, {change_amount}, {parent_contract_id}, {tax_rate_pct}, {payment_mode}, {pay_ratio_expr}
             FROM contracts c {join_ext}
             WHERE c.deleted = 0 AND c.project_id IN (",
            type_code = opt("type_code"),
            exec_status = opt("exec_status"),
            signed_date = opt("signed_date"),
            change_amount = opt("change_amount"),
            parent_contract_id = opt("parent_contract_id"),
            tax_rate_pct = opt("tax_rate_pct"),
            payment_mode = opt("payment_mode"),
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(") ORDER BY c.created_at DESC");

        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(ContractFactRow {
                id: r.try_get("id").map_err(db_err)?,
                project_id: r.try_get("project_id").map_err(db_err)?,
                code: row_str(&r, "code"),
                name: r.try_get("name").map_err(db_err)?,
                supplier_id: row_str(&r, "supplier_id"),
                type_code: row_str(&r, "type_code"),
                status: row_str(&r, "status"),
                exec_status: row_str(&r, "exec_status"),
                sign_date: row_date_str(&r, "sign_date"),
                signed_date: row_date_str(&r, "signed_date"),
                amount: row_f64(&r, "amount"),
                change_amount: row_f64(&r, "change_amount"),
                parent_contract_id: row_str(&r, "parent_contract_id"),
                tax_rate_pct: row_f64(&r, "tax_rate_pct"),
                payment_mode: row_str(&r, "payment_mode"),
                current_pay_ratio: row_f64(&r, "current_pay_ratio"),
                remark: row_str(&r, "remark"),
            });
        }
        Ok(out)
    }

    pub async fn load_settlements_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<SettlementFactRow>> {
        if project_ids.is_empty() || !self.table_exists("settlements").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("settlements").await;
        let del = if cols.contains("deleted") {
            " AND deleted = 0"
        } else {
            ""
        };
        let actual_expr = if cols.contains("actual_amount") {
            "actual_amount"
        } else {
            "NULL AS actual_amount"
        };
        let code_expr = if cols.contains("code") {
            "code"
        } else {
            "NULL AS code"
        };
        let sc_expr = if cols.contains("status_code") {
            "status_code"
        } else {
            "NULL AS status_code"
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT id, project_id, contract_id, {code_expr}, {sc_expr}, settle_date, amount, {actual_expr}
             FROM settlements WHERE project_id IN ("
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if !del.is_empty() {
            qb.push(del);
        }
        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| SettlementFactRow {
                id: r.try_get("id").unwrap_or_default(),
                project_id: r.try_get("project_id").unwrap_or_default(),
                contract_id: row_str(&r, "contract_id"),
                code: row_str(&r, "code"),
                status_code: row_str(&r, "status_code"),
                settle_date: row_date_str(&r, "settle_date"),
                amount: row_f64(&r, "amount"),
                actual_amount: row_f64(&r, "actual_amount"),
            })
            .collect())
    }

    pub async fn load_payments_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<PaymentFactRow>> {
        if project_ids.is_empty() || !self.table_exists("payment_records").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("payment_records").await;
        let del = if cols.contains("deleted") {
            " AND deleted = 0"
        } else {
            ""
        };
        let sc_expr = if cols.contains("status_code") {
            "status_code"
        } else {
            "NULL AS status_code"
        };
        let pm_expr = if cols.contains("pay_month") {
            "pay_month"
        } else {
            "NULL AS pay_month"
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT id, project_id, contract_id, {sc_expr}, pay_date, {pm_expr}, amount
             FROM payment_records WHERE project_id IN ("
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if !del.is_empty() {
            qb.push(del);
        }
        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| PaymentFactRow {
                id: r.try_get("id").unwrap_or_default(),
                project_id: r.try_get("project_id").unwrap_or_default(),
                contract_id: row_str(&r, "contract_id"),
                status_code: row_str(&r, "status_code"),
                pay_date: row_date_str(&r, "pay_date"),
                pay_month: row_str(&r, "pay_month"),
                amount: row_f64(&r, "amount"),
            })
            .collect())
    }

    pub async fn load_invoices_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<InvoiceFactRow>> {
        if project_ids.is_empty() || !self.table_exists("invoices").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("invoices").await;
        let del = if cols.contains("deleted") {
            " AND deleted = 0"
        } else {
            ""
        };
        let sc_expr = if cols.contains("status_code") {
            "status_code"
        } else {
            "NULL AS status_code"
        };
        let sid_expr = if cols.contains("settlement_id") {
            "settlement_id"
        } else {
            "NULL AS settlement_id"
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT id, project_id, contract_id, {sid_expr}, {sc_expr}, invoice_date, amount_with_tax
             FROM invoices WHERE project_id IN ("
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if !del.is_empty() {
            qb.push(del);
        }
        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| InvoiceFactRow {
                id: r.try_get("id").unwrap_or_default(),
                project_id: r.try_get("project_id").unwrap_or_default(),
                contract_id: row_str(&r, "contract_id"),
                settlement_id: row_str(&r, "settlement_id"),
                status_code: row_str(&r, "status_code"),
                invoice_date: row_date_str(&r, "invoice_date"),
                amount_with_tax: row_f64(&r, "amount_with_tax"),
            })
            .collect())
    }

    pub async fn count_daily_reports_for_projects(&self, project_ids: &[String]) -> i64 {
        if project_ids.is_empty() || !self.table_exists("daily_reports").await {
            return 0;
        }
        let cols = self.ai_table_columns("daily_reports").await;
        let del = if cols.contains("deleted") {
            " AND deleted = 0"
        } else {
            ""
        };
        let mut qb = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM daily_reports WHERE project_id IN (");
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if !del.is_empty() {
            qb.push(del);
        }
        qb.build_query_scalar::<i64>()
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0)
    }

    pub async fn load_supplier_profile_facts(
        &self,
        project_id: &str,
    ) -> DomainResult<Vec<SupplierProfileFact>> {
        let contracts = self
            .load_contracts_for_projects(&[project_id.to_string()])
            .await?;
        let sups = self.load_suppliers_full(Some(project_id)).await?;
        let name_map: HashMap<String, String> =
            sups.into_iter().map(|s| (s.id, s.name)).collect();

        let mut facts = Vec::new();
        for c in contracts {
            if let Some(sid) = c.supplier_id {
                let label = name_map
                    .get(&sid)
                    .cloned()
                    .unwrap_or_else(|| sid.chars().take(8).collect());
                facts.push(SupplierProfileFact {
                    key: sid,
                    label,
                    amount: c.amount,
                    date: c.sign_date.or(c.signed_date),
                });
            }
        }
        Ok(facts)
    }

    pub async fn load_suppliers_full(
        &self,
        project_id: Option<&str>,
    ) -> DomainResult<Vec<SupplierFullRow>> {
        if !self.table_exists("suppliers").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("suppliers").await;
        let opt = |c: &str| {
            if cols.contains(c) {
                c.to_string()
            } else {
                format!("NULL AS {}", c)
            }
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT id, name, status, legal_person, contact_name, contact_phone, {}, {}, {}, {}, {} FROM suppliers WHERE deleted = 0",
            opt("contact_email"),
            opt("bank_name"),
            opt("bank_account"),
            opt("address"),
            opt("project_id"),
        ));
        if let Some(pid) = project_id {
            if cols.contains("project_id") {
                qb.push(" AND (project_id IS NULL OR project_id = ");
                qb.push_bind(pid.to_string());
                qb.push(")");
            }
        }
        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let mut live_counts: HashMap<String, i64> = HashMap::new();
        if let Some(pid) = project_id {
            for c in self.load_contracts_for_projects(&[pid.to_string()]).await? {
                if let Some(sid) = c.supplier_id {
                    if c.exec_status.as_deref() != Some("DONE_SETTLED") {
                        *live_counts.entry(sid).or_insert(0) += 1;
                    }
                }
            }
        }

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let id: String = r.try_get("id").map_err(db_err)?;
            let status_int: i64 = match r.try_get::<i64, _>("status") {
                Ok(n) => n,
                Err(_) => {
                    let s = row_str(&r, "status").unwrap_or_else(|| "ACTIVE".into());
                    if s == "0" || s.eq_ignore_ascii_case("INACTIVE") || s.eq_ignore_ascii_case("DISABLED") {
                        0
                    } else {
                        1
                    }
                }
            };
            let live_contract_count = live_counts.get(&id).copied().unwrap_or(0);
            out.push(SupplierFullRow {
                id,
                name: r.try_get("name").map_err(db_err)?,
                status: status_int,
                legal_person: row_str(&r, "legal_person"),
                contact_name: row_str(&r, "contact_name"),
                contact_phone: row_str(&r, "contact_phone"),
                contact_email: row_str(&r, "contact_email"),
                bank_name: row_str(&r, "bank_name"),
                bank_account: row_str(&r, "bank_account"),
                address: row_str(&r, "address"),
                project_id: row_str(&r, "project_id"),
                live_contract_count,
            });
        }
        Ok(out)
    }

    pub async fn agent_create_supplier(&self, args: &Value) -> DomainResult<Supplier> {
        self.create_supplier(args).await
    }
}
