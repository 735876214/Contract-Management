use super::*;

impl LocalStore {

    // ---------- 自适应跨批次数据集采集（表存在才查询） ----------

    pub async fn load_daily_reports_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<DailyReportFactRow>> {
        if project_ids.is_empty() || !self.table_exists("daily_reports").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("daily_reports").await;
        let opt = |c: &str| -> String {
            if cols.contains(c) {
                c.to_string()
            } else {
                format!("NULL AS {}", c)
            }
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT project_id, {}, {}, {}, {} FROM daily_reports WHERE project_id IN (",
            opt("entry_date"),
            opt("settle_qty"),
            opt("amount_after_tax"),
            opt("confirm_status_code"),
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| DailyReportFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                entry_date: row_date_str(&r, "entry_date"),
                settle_qty: row_f64(&r, "settle_qty"),
                amount_after_tax: row_f64(&r, "amount_after_tax"),
                confirm_status_code: row_str(&r, "confirm_status_code"),
            })
            .collect())
    }

    pub async fn load_procurement_tasks_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<ProcurementTaskFactRow>> {
        if project_ids.is_empty() || !self.table_exists("procurement_tasks").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("procurement_tasks").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT id, project_id, task_no, type, status, created_at FROM procurement_tasks WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| ProcurementTaskFactRow {
                id: r.try_get("id").unwrap_or_default(),
                project_id: r.try_get("project_id").unwrap_or_default(),
                task_no: row_str(&r, "task_no").unwrap_or_default(),
                task_type: row_str(&r, "type").unwrap_or_default(),
                status: row_str(&r, "status").unwrap_or_default(),
                created_at: row_date_str(&r, "created_at"),
            })
            .collect())
    }

    pub async fn load_procurement_bidders_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<ProcurementBidderFactRow>> {
        if project_ids.is_empty() || !self.table_exists("procurement_bidders").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("procurement_bidders").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, task_id, bidder_name, status, final_pre_tax_total, created_at FROM procurement_bidders WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| ProcurementBidderFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                task_id: r.try_get("task_id").unwrap_or_default(),
                bidder_name: row_str(&r, "bidder_name").unwrap_or_default(),
                status: row_str(&r, "status").unwrap_or_default(),
                final_pre_tax_total: row_f64(&r, "final_pre_tax_total"),
                created_at: row_date_str(&r, "created_at"),
            })
            .collect())
    }

    pub async fn load_settlement_ledgers_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<SettlementLedgerFactRow>> {
        if project_ids.is_empty() || !self.table_exists("settlement_ledgers").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("settlement_ledgers").await;
        let opt = |c: &str| {
            if cols.contains(c) {
                c.to_string()
            } else {
                format!("NULL AS {}", c)
            }
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT project_id, {}, {}, {}, {}, {}, {} FROM settlement_ledgers WHERE project_id IN (",
            opt("contract_id"),
            opt("settle_month"),
            opt("month_settle_amount"),
            opt("month_invoice_amount"),
            opt("factoring_discount"),
            opt("overdue_interest"),
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| SettlementLedgerFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                contract_id: row_str(&r, "contract_id"),
                settle_month: row_str(&r, "settle_month"),
                month_settle_amount: row_f64(&r, "month_settle_amount"),
                month_invoice_amount: row_f64(&r, "month_invoice_amount"),
                factoring_discount: row_f64(&r, "factoring_discount"),
                overdue_interest: row_f64(&r, "overdue_interest"),
            })
            .collect())
    }

    pub async fn load_profit_losses_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<ProfitLossFactRow>> {
        if project_ids.is_empty() || !self.table_exists("monthly_profit_losses").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("monthly_profit_losses").await;
        let has_det = self.table_exists("monthly_profit_loss_details").await;
        let det_expr = if has_det {
            "(SELECT COUNT(*) FROM monthly_profit_loss_details d WHERE d.profit_loss_id = m.id) AS detail_count"
        } else {
            "0 AS detail_count"
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT m.project_id, m.period, m.six_savings_amount, m.total_deduct_amount, {} FROM monthly_profit_losses m WHERE m.project_id IN (",
            det_expr
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND m.deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| ProfitLossFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                period: row_str(&r, "period").unwrap_or_default(),
                six_savings_amount: row_f64(&r, "six_savings_amount"),
                total_deduct_amount: row_f64(&r, "total_deduct_amount"),
                detail_count: r.try_get::<i64, _>("detail_count").unwrap_or(0),
            })
            .collect())
    }

    pub async fn load_labor_receiving_summaries_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<LaborSummaryFactRow>> {
        if project_ids.is_empty() || !self.table_exists("labor_receiving_summaries").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("labor_receiving_summaries").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, subcontractor_name, period, material_name, spec, unit, unit_price, return_qty, stock_take_qty, design_qty_cum, loss_rate FROM labor_receiving_summaries WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| LaborSummaryFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                subcontractor_name: row_str(&r, "subcontractor_name").unwrap_or_default(),
                period: row_str(&r, "period").unwrap_or_default(),
                material_name: row_str(&r, "material_name").unwrap_or_default(),
                spec: row_str(&r, "spec").unwrap_or_default(),
                unit: row_str(&r, "unit"),
                unit_price: row_f64(&r, "unit_price"),
                return_qty: row_f64(&r, "return_qty"),
                stock_take_qty: row_f64(&r, "stock_take_qty"),
                design_qty_cum: row_f64(&r, "design_qty_cum"),
                loss_rate: row_f64(&r, "loss_rate"),
            })
            .collect())
    }

    pub async fn load_receipt_orders_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<ReceiptOrderFactRow>> {
        if project_ids.is_empty() || !self.table_exists("receipt_orders").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("receipt_orders").await;
        let has_det = self.table_exists("receipt_order_details").await;
        let det_expr = if has_det {
            "(SELECT COUNT(*) FROM receipt_order_details d WHERE d.order_id = r.id) AS detail_count"
        } else {
            "0 AS detail_count"
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT r.project_id, r.order_no, r.order_date, r.supplier_name, r.status, {} FROM receipt_orders r WHERE r.project_id IN (",
            det_expr
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND r.deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| ReceiptOrderFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                order_no: row_str(&r, "order_no").unwrap_or_default(),
                order_date: row_date_str(&r, "order_date"),
                supplier_name: row_str(&r, "supplier_name"),
                status: row_str(&r, "status").unwrap_or_default(),
                detail_count: r.try_get::<i64, _>("detail_count").unwrap_or(0),
            })
            .collect())
    }

    pub async fn load_factoring_costs_for_contracts(
        &self,
        contract_ids: &[String],
    ) -> DomainResult<Vec<FactoringCostFactRow>> {
        if contract_ids.is_empty() || !self.table_exists("factoring_costs").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("factoring_costs").await;
        let mut out = Vec::new();
        for chunk in contract_ids.chunks(500) {
            let mut qb = QueryBuilder::<Sqlite>::new(
                "SELECT contract_id, financing_date, settlement_month, total_cost FROM factoring_costs WHERE contract_id IN (",
            );
            push_in_binds(&mut qb, chunk);
            qb.push(")");
            if cols.contains("deleted") {
                qb.push(" AND deleted = 0");
            }
            let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
            out.extend(rows.into_iter().map(|r| FactoringCostFactRow {
                contract_id: r.try_get("contract_id").unwrap_or_default(),
                financing_date: row_date_str(&r, "financing_date"),
                settlement_month: row_str(&r, "settlement_month"),
                total_cost: row_f64(&r, "total_cost"),
            }));
        }
        Ok(out)
    }

    pub async fn load_overdue_payables_for_contracts(
        &self,
        contract_ids: &[String],
    ) -> DomainResult<Vec<OverduePayableFactRow>> {
        if contract_ids.is_empty() || !self.table_exists("overdue_payables").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("overdue_payables").await;
        let mut out = Vec::new();
        for chunk in contract_ids.chunks(500) {
            let mut qb = QueryBuilder::<Sqlite>::new(
                "SELECT contract_id, settlement_month, overdue_interest FROM overdue_payables WHERE contract_id IN (",
            );
            push_in_binds(&mut qb, chunk);
            qb.push(")");
            if cols.contains("deleted") {
                qb.push(" AND deleted = 0");
            }
            let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
            out.extend(rows.into_iter().map(|r| OverduePayableFactRow {
                contract_id: r.try_get("contract_id").unwrap_or_default(),
                settlement_month: row_str(&r, "settlement_month").unwrap_or_default(),
                overdue_interest: row_f64(&r, "overdue_interest"),
            }));
        }
        Ok(out)
    }

    pub async fn load_asset_ledgers_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<AssetLedgerFactRow>> {
        if project_ids.is_empty() || !self.table_exists("asset_ledgers").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("asset_ledgers").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, date, source_code, qty, total_amount FROM asset_ledgers WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| AssetLedgerFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                date: row_date_str(&r, "date"),
                source_code: row_str(&r, "source_code"),
                qty: row_f64(&r, "qty"),
                total_amount: row_f64(&r, "total_amount"),
            })
            .collect())
    }

    pub async fn load_repayment_agreements_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<RepaymentFactRow>> {
        if project_ids.is_empty() || !self.table_exists("repayment_agreements").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("repayment_agreements").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, code, supplier_id, material, sign_date, settle_amount, agreed_debt_amount, paid_before_sign, paid_after_sign, overdue_unpaid FROM repayment_agreements WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| RepaymentFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                code: row_str(&r, "code").unwrap_or_default(),
                supplier_id: row_str(&r, "supplier_id"),
                material: row_str(&r, "material"),
                sign_date: row_date_str(&r, "sign_date"),
                settle_amount: row_f64(&r, "settle_amount"),
                agreed_debt_amount: row_f64(&r, "agreed_debt_amount"),
                paid_before_sign: row_f64(&r, "paid_before_sign"),
                paid_after_sign: row_f64(&r, "paid_after_sign"),
                overdue_unpaid: row_f64(&r, "overdue_unpaid"),
            })
            .collect())
    }

    pub async fn load_final_settlements_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<FinalSettlementFactRow>> {
        if project_ids.is_empty() || !self.table_exists("final_settlements").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("final_settlements").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, contract_id, code, status_code, total_amount, settled_at FROM final_settlements WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| FinalSettlementFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                contract_id: row_str(&r, "contract_id"),
                code: row_str(&r, "code"),
                status_code: row_str(&r, "status_code"),
                total_amount: row_f64(&r, "total_amount"),
                settled_at: row_date_str(&r, "settled_at"),
            })
            .collect())
    }

    pub async fn load_payment_procedures_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<PaymentProcedureFactRow>> {
        if project_ids.is_empty() || !self.table_exists("payment_procedures").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("payment_procedures").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, code, contract_id, settle_cum_amount, paid_cum_amount, unpaid_amount, pay_date, status_code, created_at FROM payment_procedures WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| PaymentProcedureFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                code: row_str(&r, "code"),
                contract_id: row_str(&r, "contract_id"),
                settle_cum_amount: row_f64(&r, "settle_cum_amount"),
                paid_cum_amount: row_f64(&r, "paid_cum_amount"),
                unpaid_amount: row_f64(&r, "unpaid_amount"),
                pay_date: row_date_str(&r, "pay_date"),
                status_code: row_str(&r, "status_code"),
                created_at: row_date_str(&r, "created_at"),
            })
            .collect())
    }

    pub async fn load_contract_change_logs_for_contracts(
        &self,
        contract_ids: &[String],
    ) -> DomainResult<Vec<ContractChangeLogFactRow>> {
        if contract_ids.is_empty() || !self.table_exists("contract_change_logs").await {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for chunk in contract_ids.chunks(500) {
            let mut qb = QueryBuilder::<Sqlite>::new(
                "SELECT contract_id, field, field_label, before_value, after_value, operator, created_at FROM contract_change_logs WHERE contract_id IN (",
            );
            push_in_binds(&mut qb, chunk);
            qb.push(") ORDER BY created_at DESC");
            let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
            out.extend(rows.into_iter().map(|r| ContractChangeLogFactRow {
                contract_id: r.try_get("contract_id").unwrap_or_default(),
                field: row_str(&r, "field").unwrap_or_default(),
                field_label: row_str(&r, "field_label"),
                before_value: row_str(&r, "before_value"),
                after_value: row_str(&r, "after_value"),
                operator: row_str(&r, "operator"),
                created_at: row_date_str(&r, "created_at"),
            }));
        }
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(out)
    }

    pub async fn load_material_bases_all(&self) -> DomainResult<Vec<MaterialBaseFactRow>> {
        if !self.table_exists("material_bases").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("material_bases").await;
        let opt = |c: &str| {
            if cols.contains(c) {
                c.to_string()
            } else {
                format!("NULL AS {}", c)
            }
        };
        let del = if cols.contains("deleted") {
            " WHERE deleted = 0"
        } else {
            ""
        };
        let sql = format!(
            "SELECT name, spec, {}, {}, {}, is_asset, status FROM material_bases{}",
            opt("category_level1"),
            opt("category_level2"),
            opt("unit"),
            del
        );
        let rows = sqlx::query(&sql).fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| MaterialBaseFactRow {
                name: row_str(&r, "name").unwrap_or_default(),
                spec: row_str(&r, "spec").unwrap_or_default(),
                category_level1: row_str(&r, "category_level1"),
                category_level2: row_str(&r, "category_level2"),
                unit: row_str(&r, "unit"),
                is_asset: r.try_get::<i64, _>("is_asset").unwrap_or(0) != 0,
                status: r.try_get::<i64, _>("status").unwrap_or(1),
            })
            .collect())
    }

    pub async fn load_contract_materials_for_contracts(
        &self,
        contract_ids: &[String],
    ) -> DomainResult<Vec<ContractMaterialFactRow>> {
        if contract_ids.is_empty()
            || !self.table_exists("contract_materials").await
            || !self.table_exists("material_bases").await
        {
            return Ok(Vec::new());
        }
        let cm_cols = self.ai_table_columns("contract_materials").await;
        let opt = |c: &str| {
            if cm_cols.contains(c) {
                format!("cm.{}", c)
            } else {
                format!("NULL AS {}", c)
            }
        };
        let mut out = Vec::new();
        for chunk in contract_ids.chunks(500) {
            let mut qb = QueryBuilder::<Sqlite>::new(format!(
                "SELECT cm.contract_id, mb.name AS material_name, mb.spec AS spec, {}, {}, {}, {}, {}, {}
                 FROM contract_materials cm
                 LEFT JOIN material_bases mb ON mb.id = cm.material_base_id
                 WHERE cm.contract_id IN (",
                opt("qty"),
                opt("price_before_tax"),
                opt("price_with_tax"),
                opt("total_with_tax"),
                opt("income_price"),
                opt("std_price"),
            ));
            push_in_binds(&mut qb, chunk);
            qb.push(")");
            if cm_cols.contains("deleted") {
                qb.push(" AND cm.deleted = 0");
            }
            let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
            out.extend(rows.into_iter().map(|r| ContractMaterialFactRow {
                contract_id: r.try_get("contract_id").unwrap_or_default(),
                material_name: row_str(&r, "material_name").unwrap_or_default(),
                spec: row_str(&r, "spec").unwrap_or_default(),
                qty: row_f64(&r, "qty"),
                price_before_tax: row_f64(&r, "price_before_tax"),
                price_with_tax: row_f64(&r, "price_with_tax"),
                total_with_tax: row_f64(&r, "total_with_tax"),
                income_price: row_f64(&r, "income_price"),
                std_price: row_f64(&r, "std_price"),
            }));
        }
        Ok(out)
    }

    pub async fn load_labor_auths_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<LaborAuthFactRow>> {
        if project_ids.is_empty() || !self.table_exists("labor_auth_ledgers").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("labor_auth_ledgers").await;
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT project_id, subcontractor_name, legal_person, authorized_person, auth_start_date, auth_end_date, status FROM labor_auth_ledgers WHERE project_id IN (",
        );
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| LaborAuthFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                subcontractor_name: row_str(&r, "subcontractor_name").unwrap_or_default(),
                legal_person: row_str(&r, "legal_person"),
                authorized_person: row_str(&r, "authorized_person"),
                auth_start_date: row_date_str(&r, "auth_start_date"),
                auth_end_date: row_date_str(&r, "auth_end_date"),
                status: row_str(&r, "status"),
            })
            .collect())
    }

    pub async fn load_labor_receiving_docs_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<LaborDocFactRow>> {
        if project_ids.is_empty() || !self.table_exists("labor_receiving_docs").await {
            return Ok(Vec::new());
        }
        let cols = self.ai_table_columns("labor_receiving_docs").await;
        let has_det = self.table_exists("labor_receiving_summaries").await;
        let det_expr = if has_det {
            "(SELECT COUNT(*) FROM labor_receiving_summaries s WHERE s.doc_id = d.id) AS detail_count"
        } else {
            "0 AS detail_count"
        };
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT d.project_id, d.doc_no, d.subcontractor_name, d.period, d.status, {} FROM labor_receiving_docs d WHERE d.project_id IN (",
            det_expr
        ));
        push_in_binds(&mut qb, project_ids);
        qb.push(")");
        if cols.contains("deleted") {
            qb.push(" AND d.deleted = 0");
        }
        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| LaborDocFactRow {
                project_id: r.try_get("project_id").unwrap_or_default(),
                doc_no: row_str(&r, "doc_no").unwrap_or_default(),
                subcontractor_name: row_str(&r, "subcontractor_name").unwrap_or_default(),
                period: row_str(&r, "period").unwrap_or_default(),
                status: row_str(&r, "status"),
                detail_count: r.try_get::<i64, _>("detail_count").unwrap_or(0),
            })
            .collect())
    }

    pub async fn load_procurement_documents_for_projects(
        &self,
        project_ids: &[String],
    ) -> DomainResult<Vec<ProcurementDocFactRow>> {
        if project_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let tasks = self.load_procurement_tasks_for_projects(project_ids).await?;
        let task_map: HashMap<String, (String, String)> = tasks
            .into_iter()
            .map(|t| (t.id, (t.project_id, t.task_no)))
            .collect();

        for (tbl, doc_type, date_col) in [
            ("procurement_notices", "采购公告", "procurement_time"),
            ("procurement_documents", "采购文件", "procurement_time"),
            ("procurement_price_compares", "价格对比", "published_at"),
            ("pre_meeting_minutes", "采前会纪要", "meeting_time"),
            ("framework_explanations", "框架协议事前说明", "published_at"),
            ("procurement_result_reports", "成交报告", "open_time"),
        ] {
            if !self.table_exists(tbl).await {
                continue;
            }
            let cols = self.ai_table_columns(tbl).await;
            let dc = if cols.contains(date_col) {
                format!("COALESCE({}, created_at) AS doc_date", date_col)
            } else {
                "created_at AS doc_date".to_string()
            };
            let mut qb = QueryBuilder::<Sqlite>::new(format!(
                "SELECT project_id, task_id, {} FROM {} WHERE project_id IN (",
                dc, tbl
            ));
            push_in_binds(&mut qb, project_ids);
            qb.push(")");
            if let Ok(rows) = qb.build().fetch_all(&self.pool).await {
                for r in rows {
                    let pid: String = r.try_get("project_id").unwrap_or_default();
                    let tid: String = r.try_get("task_id").unwrap_or_default();
                    let tno = task_map
                        .get(&tid)
                        .map(|(_, no)| no.clone())
                        .unwrap_or_default();
                    out.push(ProcurementDocFactRow {
                        project_id: pid,
                        task_no: tno,
                        doc_type: doc_type.to_string(),
                        date: row_date_str(&r, "doc_date"),
                        note: String::new(),
                    });
                }
            }
        }

        if self.table_exists("procurement_evaluations").await {
            let mut qb = QueryBuilder::<Sqlite>::new(
                "SELECT project_id, task_id, evaluator, conclusion, evaluated_at, created_at FROM procurement_evaluations WHERE project_id IN (",
            );
            push_in_binds(&mut qb, project_ids);
            qb.push(")");
            if let Ok(rows) = qb.build().fetch_all(&self.pool).await {
                for r in rows {
                    let pid: String = r.try_get("project_id").unwrap_or_default();
                    let tid: String = r.try_get("task_id").unwrap_or_default();
                    let tno = task_map
                        .get(&tid)
                        .map(|(_, no)| no.clone())
                        .unwrap_or_default();
                    let ev = row_str(&r, "evaluator").unwrap_or_default();
                    let conc = row_str(&r, "conclusion").unwrap_or_default();
                    let note = format!("{} {}", ev, conc).trim().to_string();
                    let dt = row_date_str(&r, "evaluated_at")
                        .or_else(|| row_date_str(&r, "created_at"));
                    out.push(ProcurementDocFactRow {
                        project_id: pid,
                        task_no: tno,
                        doc_type: "评标记录".into(),
                        date: dt,
                        note,
                    });
                }
            }
        }

        if self.table_exists("inspection_reports").await {
            let mut qb = QueryBuilder::<Sqlite>::new(
                "SELECT project_id, unit_name, inspection_time, published_at, created_at FROM inspection_reports WHERE project_id IN (",
            );
            push_in_binds(&mut qb, project_ids);
            qb.push(")");
            if let Ok(rows) = qb.build().fetch_all(&self.pool).await {
                for r in rows {
                    let pid: String = r.try_get("project_id").unwrap_or_default();
                    let unit = row_str(&r, "unit_name").unwrap_or_default();
                    let dt = row_date_str(&r, "inspection_time")
                        .or_else(|| row_date_str(&r, "published_at"))
                        .or_else(|| row_date_str(&r, "created_at"));
                    out.push(ProcurementDocFactRow {
                        project_id: pid,
                        task_no: String::new(),
                        doc_type: "考察报告".into(),
                        date: dt,
                        note: unit,
                    });
                }
            }
        }

        Ok(out)
    }
}
