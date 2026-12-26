//! 本地付款记录表存取与业务逻辑。

use super::migrations_batch3::*;
use super::*;
use crate::local::ooxml;
use chrono::Datelike;
use cms_domain::entities::PaymentRecord;
use cms_domain::ports::PaymentRepo;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn is_non_paying_status(status: Option<&str>) -> bool {
    matches!(status, Some("FAILED") | Some("REFUNDED"))
}

fn resolve_pay_month(pay_month: Option<&str>, pay_date: Option<&str>) -> DomainResult<String> {
    if let Some(m) = pay_month.map(str::trim).filter(|s| !s.is_empty()) {
        return assert_year_month(m, "付款月份");
    }
    if let Some(d_str) = pay_date {
        if let Some(d) = parse_date_naive(d_str) {
            return Ok(format!("{:04}-{:02}", d.year(), d.month()));
        }
    }
    Err(DomainError::BadRequest(
        "付款月份为必填项（YYYY-MM，如 2026-09）；或不填月份、改填付款日期，由系统按日期归档".into(),
    ))
}

impl LocalStore {
    async fn enrich_payment_records(&self, mut list: Vec<PaymentRecord>) -> DomainResult<Vec<PaymentRecord>> {
        if list.is_empty() {
            return Ok(list);
        }
        let contract_ids: Vec<String> = list
            .iter()
            .filter_map(|r| r.contract_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let mut cmap: HashMap<String, Value> = HashMap::new();
        for chunk in contract_ids.chunks(500) {
            let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                "SELECT c.id, COALESCE(c.code, c.contract_code) AS code, c.name, s.id AS sup_id, s.name AS sup_name, s.bank_name, s.bank_account
                 FROM contracts c LEFT JOIN suppliers s ON s.id = c.supplier_id WHERE c.id IN (",
            );
            let mut sep = q.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
            sep.push_unseparated(")");
            let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
            for r in rows {
                let cid: String = r.try_get("id").map_err(db_err)?;
                let sup_id: Option<String> = r.try_get("sup_id").unwrap_or(None);
                let supplier = sup_id.map(|id| {
                    json!({
                        "id": id,
                        "name": r.try_get::<Option<String>, _>("sup_name").unwrap_or(None),
                        "bankName": r.try_get::<Option<String>, _>("bank_name").unwrap_or(None),
                        "bankAccount": r.try_get::<Option<String>, _>("bank_account").unwrap_or(None),
                    })
                });
                cmap.insert(
                    cid.clone(),
                    json!({
                        "id": cid,
                        "code": r.try_get::<Option<String>, _>("code").unwrap_or(None),
                        "name": r.try_get::<String, _>("name").unwrap_or_default(),
                        "supplier": supplier,
                    }),
                );
            }
        }
        for rec in &mut list {
            rec.contract = rec.contract_id.as_ref().and_then(|id| cmap.get(id).cloned());
        }
        Ok(list)
    }

    pub async fn list_payment_records_page(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<PaymentRecord>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM payment_records WHERE deleted = 0 AND project_id = ");
        cq.push_bind(project_id);
        push_payment_filters(&mut cq, query);
        let total: i64 = cq.build_query_scalar().fetch_one(&self.pool).await.map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT * FROM payment_records WHERE deleted = 0 AND project_id = ");
        q.push_bind(project_id);
        push_payment_filters(&mut q, query);
        q.push(" ORDER BY pay_month DESC, created_at DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let list: Vec<PaymentRecord> = rows
            .iter()
            .map(row_to_payment_record)
            .collect::<DomainResult<Vec<_>>>()?;
        let enriched = self.enrich_payment_records(list).await?;
        Ok((enriched, total))
    }

    pub async fn get_payment_record_detail(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Option<PaymentRecord>> {
        let row = sqlx::query(
            "SELECT * FROM payment_records WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_payment_record).transpose()
    }

    async fn check_over_payment(
        &self,
        contract_id: Option<&str>,
        current_amount: Option<f64>,
        status_code: Option<&str>,
        exclude_id: Option<&str>,
    ) -> DomainResult<Option<String>> {
        let Some(cid) = contract_id.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let Some(curr) = current_amount else {
            return Ok(None);
        };
        if is_non_paying_status(status_code) {
            return Ok(None);
        }
        let policy_raw = self.get_sys_param("payment.over_amount_policy", "WARN").await?;
        let policy = normalize_over_policy(&policy_raw);
        if policy == "OFF" {
            return Ok(None);
        }
        let limit = self.chain_settled_total(cid, None).await?;
        let used = self.chain_paid_total(cid, exclude_id).await?;
        let warning = check_over_amount(Some(limit), used, curr, "付款");
        if let Some(msg) = warning {
            if policy == "BLOCK" {
                return Err(DomainError::BadRequest(msg));
            }
            return Ok(Some(msg));
        }
        Ok(None)
    }

    pub async fn create_payment_record(&self, project_id: &str, data: &Value) -> DomainResult<PaymentRecord> {
        let contract_id = opt_str(data, "contractId").filter(|s| !s.is_empty());
        self.assert_contract_in_project_opt(contract_id.as_deref(), project_id, "关联合同")
            .await?;
        let method_code = opt_str(data, "methodCode").filter(|s| !s.is_empty());
        let status_code = opt_str(data, "statusCode").filter(|s| !s.is_empty());
        self.validate_dict_code("payment_method", method_code.as_deref())
            .await?;
        self.validate_dict_code("payment_status", status_code.as_deref())
            .await?;

        let pay_date = normalize_date_str(data.get("payDate"))?;
        let pay_month = resolve_pay_month(
            opt_str(data, "payMonth").as_deref(),
            pay_date.as_deref(),
        )?;
        let amount = strict_finite_num(data.get("amount"), "付款金额")?;
        let warn = self
            .check_over_payment(contract_id.as_deref(), amount, status_code.as_deref(), None)
            .await?;

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO payment_records (
                id, project_id, contract_id, pay_month, amount, method_code, pay_date,
                receipt_url, status_code, remark, version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(project_id)
        .bind(&contract_id)
        .bind(&pay_month)
        .bind(amount)
        .bind(&method_code)
        .bind(&pay_date)
        .bind(opt_str(data, "receiptUrl").filter(|s| !s.is_empty()))
        .bind(&status_code)
        .bind(opt_str(data, "remark").filter(|s| !s.is_empty()))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let mut rec = self
            .get_payment_record_detail(project_id, &id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建付款记录后读取失败".into()))?;
        rec.over_amount_warning = warn;
        Ok(rec)
    }

    pub async fn update_payment_record(
        &self,
        project_id: &str,
        id: &str,
        data: &Value,
    ) -> DomainResult<PaymentRecord> {
        let Some(before) = self.get_payment_record_detail(project_id, id).await? else {
            return Err(DomainError::NotFound("付款记录不存在".into()));
        };
        let req_ver = data.get("version").and_then(|v| v.as_i64());
        match req_ver {
            Some(v) if v == before.version => {}
            _ => {
                return Err(DomainError::Conflict(
                    "数据已被他人修改，请刷新后重试".into(),
                ));
            }
        }

        let method_code = if data.get("methodCode").is_some() {
            opt_str(data, "methodCode").filter(|s| !s.is_empty())
        } else {
            before.method_code.clone()
        };
        let status_code = if data.get("statusCode").is_some() {
            opt_str(data, "statusCode").filter(|s| !s.is_empty())
        } else {
            before.status_code.clone()
        };
        self.validate_dict_code("payment_method", method_code.as_deref())
            .await?;
        self.validate_dict_code("payment_status", status_code.as_deref())
            .await?;

        let next_contract_id = if data.get("contractId").is_some() {
            opt_str(data, "contractId").filter(|s| !s.is_empty())
        } else {
            before.contract_id.clone()
        };
        if data.get("contractId").is_some() {
            self.assert_contract_in_project_opt(next_contract_id.as_deref(), project_id, "关联合同")
                .await?;
        }

        let next_pay_date = if data.get("payDate").is_some() {
            normalize_date_str(data.get("payDate"))?
        } else {
            before.pay_date.clone()
        };
        let next_pay_month = if data.get("payMonth").is_some() || data.get("payDate").is_some() {
            let pm_arg = if data.get("payMonth").is_some() {
                opt_str(data, "payMonth")
            } else {
                None
            };
            resolve_pay_month(pm_arg.as_deref(), next_pay_date.as_deref())?
        } else {
            before.pay_month.clone().unwrap_or_default()
        };

        let next_amount = if data.get("amount").is_some() {
            strict_finite_num(data.get("amount"), "付款金额")?
        } else {
            before.amount
        };

        let warn = self
            .check_over_payment(
                next_contract_id.as_deref(),
                next_amount,
                status_code.as_deref(),
                Some(id),
            )
            .await?;

        let next_receipt_url = if data.get("receiptUrl").is_some() {
            opt_str(data, "receiptUrl").filter(|s| !s.is_empty())
        } else {
            before.receipt_url.clone()
        };
        let next_remark = if data.get("remark").is_some() {
            opt_str(data, "remark").filter(|s| !s.is_empty())
        } else {
            before.remark.clone()
        };

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE payment_records SET
                contract_id = ?, pay_month = ?, amount = ?, method_code = ?,
                pay_date = ?, receipt_url = ?, status_code = ?, remark = ?,
                version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND project_id = ? AND version = ? AND deleted = 0",
        )
        .bind(&next_contract_id)
        .bind(&next_pay_month)
        .bind(next_amount)
        .bind(&method_code)
        .bind(&next_pay_date)
        .bind(&next_receipt_url)
        .bind(&status_code)
        .bind(&next_remark)
        .bind(now)
        .bind(id)
        .bind(project_id)
        .bind(before.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict(
                "数据已被他人修改，请刷新后重试".into(),
            ));
        }

        let mut rec = self
            .get_payment_record_detail(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新付款记录后读取失败".into()))?;
        rec.over_amount_warning = warn;
        Ok(rec)
    }

    pub async fn delete_payment_record(&self, project_id: &str, id: &str) -> DomainResult<bool> {
        let Some(_) = self.get_payment_record_detail(project_id, id).await? else {
            return Err(DomainError::NotFound("付款记录不存在不存在".trim_end_matches("不存在").into()));
        };
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE payment_records SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn export_payment_records_xlsx(&self, project_id: &str) -> DomainResult<Vec<u8>> {
        let (list, _) = self
            .list_payment_records_page(project_id, &HashMap::new(), 1, 10_000)
            .await?;
        let project_name: String = sqlx::query_scalar("SELECT name FROM projects WHERE id = ? LIMIT 1")
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .unwrap_or_default();

        let headers = [
            "项目",
            "供应商名称",
            "合同名称",
            "合同编号",
            "付款月份",
            "本月付款额",
        ];
        let mut rows = Vec::with_capacity(list.len());
        for r in &list {
            let sup_name = r
                .contract
                .as_ref()
                .and_then(|c| c.get("supplier"))
                .and_then(|s| s.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let con_name = r
                .contract
                .as_ref()
                .and_then(|c| c.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let con_code = r
                .contract
                .as_ref()
                .and_then(|c| c.get("code"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            rows.push(vec![
                project_name.clone(),
                sup_name,
                con_name,
                con_code,
                r.pay_month.clone().unwrap_or_default(),
                r.amount.map(|v| format!("{:.2}", v)).unwrap_or_default(),
            ]);
        }
        ooxml::write_xlsx("付款台账", &headers, &rows)
            .map_err(|e| DomainError::Internal(format!("生成付款导出失败: {}", e)))
    }

    pub async fn template_payment_records_xlsx(&self) -> DomainResult<Vec<u8>> {
        let headers = [
            "合同编号",
            "付款月份",
            "付款金额",
            "付款方式",
            "付款日期",
            "状态",
            "备注",
        ];
        let example = vec![
            "HT-2026-0001".into(),
            "2026-09".into(),
            "1234567.89".into(),
            "银行转账".into(),
            "2026-09-15".into(),
            "已付款".into(),
            "示例行：导入时自动忽略".into(),
        ];
        ooxml::write_xlsx("数据", &headers, &[example])
            .map_err(|e| DomainError::Internal(format!("生成付款模板失败: {}", e)))
    }

    pub async fn import_payment_records(
        &self,
        project_id: &str,
        bytes: &[u8],
        file_name: &str,
        validate_only: bool,
    ) -> DomainResult<Value> {
        let raw_rows = ooxml::read_xlsx_or_csv(bytes, file_name)
            .map_err(|e| DomainError::BadRequest(format!("解析导入文件失败: {}", e)))?;
        if raw_rows.is_empty() {
            return Ok(json!({ "total": 0, "created": 0, "updated": 0, "errors": [], "valid": true }));
        }
        let header: Vec<String> = raw_rows[0].iter().map(|s| s.trim().to_string()).collect();
        let col_idx = |name: &str| header.iter().position(|h| h == name);

        let method_opts = self.dict_option_pairs("payment_method").await?;
        let status_opts = self.dict_option_pairs("payment_status").await?;
        let over_policy = normalize_over_policy(
            &self.get_sys_param("payment.over_amount_policy", "WARN").await?,
        );

        let resolve_opt = |opts: &[(String, String)], val: &str| -> Result<Option<String>, ()> {
            let t = val.trim();
            if t.is_empty() {
                return Ok(None);
            }
            if opts.is_empty() {
                return Ok(Some(t.to_string()));
            }
            opts.iter()
                .find(|(c, n)| c == t || n == t)
                .map(|(c, _)| Some(c.clone()))
                .ok_or(())
        };

        let mut limit_map: HashMap<String, f64> = HashMap::new();
        let mut paid_map: HashMap<String, f64> = HashMap::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut planned: Vec<Value> = Vec::new();
        let mut errors: Vec<Value> = Vec::new();
        let mut total_rows = 0usize;

        for (r_idx, row) in raw_rows.iter().enumerate().skip(1) {
            let get = |name: &str| -> String {
                col_idx(name)
                    .and_then(|i| row.get(i))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default()
            };
            if r_idx == 1 && get("备注").contains("示例行") {
                continue;
            }
            total_rows += 1;
            let row_num = r_idx + 1;
            let contract_code = get("合同编号");
            if contract_code.is_empty() {
                errors.push(json!({ "row": row_num, "field": "合同编号", "message": "合同编号为必填项" }));
                continue;
            }
            let cid: Option<String> = sqlx::query_scalar(
                "SELECT id FROM contracts WHERE project_id = ? AND (code = ? OR contract_code = ?) AND deleted = 0 LIMIT 1",
            )
            .bind(project_id)
            .bind(&contract_code)
            .bind(&contract_code)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            let Some(cid) = cid else {
                errors.push(json!({ "row": row_num, "field": "合同编号", "message": format!("合同编号「{}」不存在", contract_code) }));
                continue;
            };
            let pay_month = get("付款月份");
            if parse_year_month_strict(&pay_month).is_none() {
                errors.push(json!({ "row": row_num, "field": "付款月份", "message": "付款月份为必填项，格式 YYYY-MM" }));
                continue;
            }
            let amt = match get("付款金额").parse::<f64>() {
                Ok(v) if v.is_finite() => v,
                _ => {
                    errors.push(json!({ "row": row_num, "field": "付款金额", "message": "付款金额为必填数字" }));
                    continue;
                }
            };
            let method_code = match resolve_opt(&method_opts, &get("付款方式")) {
                Ok(v) => v,
                Err(_) => {
                    errors.push(json!({ "row": row_num, "field": "付款方式", "message": "付款方式不在选项范围内" }));
                    continue;
                }
            };
            let status_code = match resolve_opt(&status_opts, &get("状态")) {
                Ok(v) => v,
                Err(_) => {
                    errors.push(json!({ "row": row_num, "field": "状态", "message": "状态不在选项范围内" }));
                    continue;
                }
            };
            let pay_date_raw = get("付款日期");
            let pay_date_norm = if pay_date_raw.is_empty() {
                None
            } else {
                normalize_date_str(Some(&Value::String(pay_date_raw.clone())))?
            };

            if over_policy != "OFF" && !is_non_paying_status(status_code.as_deref()) {
                if !limit_map.contains_key(&cid) {
                    limit_map.insert(cid.clone(), self.chain_settled_total(&cid, None).await?);
                    paid_map.insert(cid.clone(), self.chain_paid_total(&cid, None).await?);
                }
                let limit = limit_map.get(&cid).copied().unwrap_or(0.0);
                let used = paid_map.get(&cid).copied().unwrap_or(0.0);
                if let Some(msg) = check_over_amount(Some(limit), used, amt, "付款") {
                    if over_policy == "BLOCK" {
                        errors.push(json!({ "row": row_num, "field": "付款金额", "message": msg }));
                        continue;
                    }
                }
                paid_map.insert(cid.clone(), used + amt);
            }

            let dkey = format!(
                "{}|{}|{:.2}|{}",
                cid,
                pay_month,
                amt,
                day_key_opt(pay_date_norm.as_deref())
            );
            if !seen.insert(dkey) {
                errors.push(json!({ "row": row_num, "field": "付款金额", "message": "重复行" }));
                continue;
            }
            let dup: Option<String> = sqlx::query_scalar(
                "SELECT id FROM payment_records WHERE deleted = 0 AND project_id = ? AND contract_id = ? AND pay_month = ? AND ABS(amount - ?) < 0.001 AND COALESCE(pay_date, '') = ? LIMIT 1",
            )
            .bind(project_id)
            .bind(&cid)
            .bind(&pay_month)
            .bind(amt)
            .bind(pay_date_norm.as_deref().unwrap_or(""))
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if dup.is_some() {
                errors.push(json!({ "row": row_num, "field": "付款金额", "message": "已存在同金额同日期的付款记录，请勿重复导入" }));
                continue;
            }

            planned.push(json!({
                "contractId": cid,
                "payMonth": pay_month,
                "amount": amt,
                "methodCode": method_code,
                "payDate": pay_date_norm,
                "statusCode": status_code,
                "remark": get("备注"),
            }));
        }

        if validate_only {
            return Ok(json!({
                "total": total_rows,
                "created": if errors.is_empty() { planned.len() } else { 0 },
                "updated": 0,
                "errors": errors,
                "valid": errors.is_empty(),
            }));
        }

        if !errors.is_empty() {
            return Ok(json!({ "total": total_rows, "created": 0, "errors": errors }));
        }

        let mut created = 0usize;
        for item in planned {
            self.create_payment_record(project_id, &item).await?;
            created += 1;
        }
        Ok(json!({ "total": total_rows, "created": created, "errors": [] }))
    }
}

fn push_payment_filters(q: &mut QueryBuilder<'_, Sqlite>, query: &HashMap<String, String>) {
    if let Some(cid) = query.get("contractId").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND contract_id = ");
        q.push_bind(cid.to_string());
    }
    if let Some(pm) = query.get("payMonth").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND pay_month = ");
        q.push_bind(pm.to_string());
    }
    if let Some(sc) = query.get("statusCode").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND status_code = ");
        q.push_bind(sc.to_string());
    }
}

impl PaymentRepo for LocalStore {
    async fn list_payment_records(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<PaymentRecord>, i64)> {
        self.list_payment_records_page(project_id, query, page, page_size)
            .await
    }

    async fn get_payment_record(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Option<PaymentRecord>> {
        self.get_payment_record_detail(project_id, id).await
    }
}
