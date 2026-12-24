use super::*;

impl LocalStore {

    pub(super) async fn contract_scope_params(
        &self,
        contract_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<ContractFinanceParams> {
        let cid = contract_id.trim();
        if cid.is_empty() {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        let row = sqlx::query(
            "SELECT c.id, c.project_id, COALESCE(c.code, c.contract_code) AS code, c.name,
                    c.payment_mode, c.monthly_rate, c.grace_days, c.interest_cap_ratio, c.archived_at,
                    s.name AS supplier_name, p.name AS project_name
             FROM contracts c
             LEFT JOIN suppliers s ON s.id = c.supplier_id
             LEFT JOIN projects p ON p.id = c.project_id
             WHERE c.id = ? AND c.deleted = 0 LIMIT 1",
        )
        .bind(cid)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("合同不存在".into()))?;

        let c_pid: String = row.try_get("project_id").unwrap_or_default();
        if let Some(pid) = project_id {
            if c_pid != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }

        let def_rate_s = self
            .get_sys_param("finance.overdue.default_monthly_rate", "0.006")
            .await?;
        let def_grace_s = self
            .get_sys_param("finance.overdue.default_grace_days", "7")
            .await?;
        let def_cap_s = self
            .get_sys_param("finance.overdue.interest_cap_ratio", "0.05")
            .await?;
        let mode100 = self
            .get_sys_param("finance.payment.mode_100_description", "")
            .await?;
        let mode3382 = self
            .get_sys_param("finance.payment.mode_3382_description", "")
            .await?;

        let def_rate = cms_calc::calc_finite_or(&def_rate_s, 0.006);
        let def_grace = cms_calc::calc_finite_or(&def_grace_s, 7.0) as i64;
        let def_cap = cms_calc::calc_finite_or(&def_cap_s, 0.05);

        let raw_pm: Option<String> = row
            .try_get::<Option<String>, _>("payment_mode")
            .unwrap_or(None)
            .filter(|s| !s.is_empty());
        let raw_rate: Option<f64> = row
            .try_get::<Option<f64>, _>("monthly_rate")
            .unwrap_or(None)
            .filter(|v| v.is_finite());
        let raw_grace: Option<i64> = row.try_get("grace_days").unwrap_or(None);
        let raw_cap: Option<f64> = row
            .try_get::<Option<f64>, _>("interest_cap_ratio")
            .unwrap_or(None)
            .filter(|v| v.is_finite());

        Ok(ContractFinanceParams {
            contract_id: cid.to_string(),
            contract_code: row
                .try_get::<Option<String>, _>("code")
                .unwrap_or(None)
                .unwrap_or_default(),
            contract_name: row.try_get("name").unwrap_or_default(),
            supplier_name: row
                .try_get::<Option<String>, _>("supplier_name")
                .unwrap_or(None)
                .unwrap_or_default(),
            project_name: row
                .try_get::<Option<String>, _>("project_name")
                .unwrap_or(None)
                .unwrap_or_default(),
            archived_at: row.try_get("archived_at").unwrap_or(None),
            payment_mode: raw_pm.clone().unwrap_or_else(|| "100".to_string()),
            monthly_rate: raw_rate.unwrap_or(def_rate),
            grace_days: raw_grace.unwrap_or(def_grace),
            interest_cap_ratio: raw_cap.unwrap_or(def_cap),
            mode_100_description: mode100,
            mode_3382_description: mode3382,
            raw_monthly_rate: raw_rate,
            raw_grace_days: raw_grace,
            raw_interest_cap_ratio: raw_cap,
            raw_payment_mode: raw_pm,
        })
    }

    pub async fn get_contract_params(
        &self,
        project_id: &str,
        contract_id: &str,
    ) -> DomainResult<Value> {
        let p = self
            .contract_scope_params(contract_id, Some(project_id))
            .await?;
        Ok(p.to_json())
    }

    pub(super) async fn sync_contract_pay_ratio(&self, contract_id: &str) -> DomainResult<()> {
        let row = sqlx::query(
            "SELECT c.exec_status, c.payment_mode, e.settlement_pay_ratio
             FROM contracts c
             LEFT JOIN contract_exts e ON e.contract_id = c.id
             WHERE c.id = ? AND c.deleted = 0 LIMIT 1",
        )
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(());
        };
        let exec_status: Option<String> = r.try_get("exec_status").unwrap_or(None);
        let payment_mode: Option<String> = r.try_get("payment_mode").unwrap_or(None);
        let custom_ratio: Option<f64> = r.try_get("settlement_pay_ratio").unwrap_or(None);

        let ratio = if exec_status.as_deref() == Some("DONE_SETTLED") {
            Some(1.0)
        } else if let Some(tranches) = mode_tranches(payment_mode.as_deref()) {
            let vals: Vec<f64> = tranches.iter().map(|t| t.ratio).collect();
            Some(cms_calc::calc_sum_rounded(&vals, 4))
        } else {
            custom_ratio.filter(|v| v.is_finite() && *v > 0.0)
        };

        if let Some(val) = ratio {
            let now = now_ms();
            let eid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO contract_exts (id, contract_id, current_pay_ratio, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(contract_id) DO UPDATE SET current_pay_ratio = excluded.current_pay_ratio, updated_at = excluded.updated_at",
            )
            .bind(&eid)
            .bind(contract_id)
            .bind(val)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(())
    }

    pub async fn update_contract_params(
        &self,
        project_id: &str,
        contract_id: &str,
        data: &Value,
    ) -> DomainResult<Value> {
        let before = self
            .contract_scope_params(contract_id, Some(project_id))
            .await?;
        if before.archived_at.is_some() {
            return Err(DomainError::BadRequest(
                "合同已归档，禁止修改资金参数".into(),
            ));
        }

        let pm_supplied = data.get("paymentMode").is_some();
        let next_pm = if pm_supplied {
            let s = opt_str(data, "paymentMode").filter(|x| !x.is_empty());
            if let Some(msg) = payment_mode_violation(s.as_deref()) {
                return Err(DomainError::BadRequest(msg));
            }
            s
        } else {
            before.raw_payment_mode.clone()
        };

        let mr_supplied = data.get("monthlyRate").is_some();
        let next_mr = if mr_supplied {
            let v = strict_finite_num(data.get("monthlyRate"), "月利率")?;
            if let Some(n) = v {
                if n <= 0.0 {
                    return Err(DomainError::BadRequest("月利率必须为正数".into()));
                }
            }
            v
        } else {
            before.raw_monthly_rate
        };

        let gd_supplied = data.get("graceDays").is_some();
        let next_gd = if gd_supplied {
            let v = strict_finite_num(data.get("graceDays"), "宽限期")?;
            match v {
                None => None,
                Some(n) if n.fract() == 0.0 && n >= 0.0 => Some(n as i64),
                _ => {
                    return Err(DomainError::BadRequest(
                        "宽限期必须为非负整数".into(),
                    ))
                }
            }
        } else {
            before.raw_grace_days
        };

        let cap_supplied = data.get("interestCapRatio").is_some();
        let next_cap = if cap_supplied {
            let v = strict_finite_num(data.get("interestCapRatio"), "利息上限比例")?;
            if let Some(n) = v {
                if n < 0.0 {
                    return Err(DomainError::BadRequest(
                        "利息上限比例必须为非负数".into(),
                    ));
                }
            }
            v
        } else {
            before.raw_interest_cap_ratio
        };

        let now = now_ms();
        sqlx::query(
            "UPDATE contracts SET payment_mode = ?, monthly_rate = ?, grace_days = ?, interest_cap_ratio = ?,
             version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(&next_pm)
        .bind(next_mr)
        .bind(next_gd)
        .bind(next_cap)
        .bind(now)
        .bind(contract_id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        if mr_supplied || gd_supplied || pm_supplied {
            self.recalc_overdue(contract_id).await?;
            self.sync_ledger_by_contract(contract_id).await?;
        }
        if pm_supplied {
            self.sync_contract_pay_ratio(contract_id).await?;
        }

        self.get_contract_params(project_id, contract_id).await
    }

}
