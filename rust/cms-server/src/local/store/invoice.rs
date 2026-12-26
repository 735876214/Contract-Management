//! 本地发票表存取与业务逻辑。

use super::migrations_batch3::*;
use super::*;
use crate::local::ooxml;
use cms_domain::entities::Invoice;
use cms_domain::ports::InvoiceRepo;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn is_terminal_invoice_status(s: Option<&str>) -> bool {
    matches!(s, Some("CANCELLED") | Some("RED"))
}

fn check_invoice_amount_consistency(
    before_tax: Option<f64>,
    tax_rate_pct: Option<f64>,
    with_tax: Option<f64>,
) -> DomainResult<()> {
    let (Some(before), Some(pct), Some(with_t)) = (before_tax, tax_rate_pct, with_tax) else {
        return Ok(());
    };
    let diff = cms_calc::calc_tax_amount_diff(
        &before.to_string(),
        &pct.to_string(),
        &with_t.to_string(),
        2,
    );
    if let Some(d) = diff {
        if d.abs() > 0.01 {
            let factor = 1.0 + pct / 100.0;
            let expect = cms_calc::calc_calc_amount(&before.to_string(), &factor.to_string(), 2);
            return Err(DomainError::BadRequest(format!(
                "票面金额不自洽：税前 ¥{:.2} × (1 + {}%) = ¥{:.2}，与含税 ¥{:.2} 相差 ¥{:.2}。请核对税前金额、税率、含税金额。",
                before, pct, expect, with_t, d
            )));
        }
    }
    Ok(())
}

impl LocalStore {
    async fn enrich_invoices(&self, mut list: Vec<Invoice>, full_contract: bool) -> DomainResult<Vec<Invoice>> {
        if list.is_empty() {
            return Ok(list);
        }
        let contract_ids: Vec<String> = list
            .iter()
            .filter_map(|i| i.contract_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let settlement_ids: Vec<String> = list
            .iter()
            .filter_map(|i| i.settlement_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let red_of_ids: Vec<String> = list
            .iter()
            .filter_map(|i| i.red_of_invoice_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let self_ids: Vec<String> = list.iter().map(|i| i.id.clone()).collect();

        let mut contract_map: HashMap<String, Value> = HashMap::new();
        for chunk in contract_ids.chunks(500) {
            let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                "SELECT c.id, COALESCE(c.code, c.contract_code) AS code, c.name, c.supplier_id, c.project_id, s.name AS supplier_name FROM contracts c LEFT JOIN suppliers s ON s.id = c.supplier_id WHERE c.id IN (",
            );
            let mut sep = q.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
            sep.push_unseparated(")");
            let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
            for r in rows {
                let cid: String = r.try_get("id").map_err(db_err)?;
                let sid: Option<String> = r.try_get("supplier_id").unwrap_or(None);
                let sname: Option<String> = r.try_get("supplier_name").unwrap_or(None);
                let supplier = sid.as_ref().map(|id| json!({ "id": id, "name": sname }));
                let val = if full_contract {
                    json!({
                        "id": cid,
                        "code": r.try_get::<Option<String>, _>("code").unwrap_or(None),
                        "name": r.try_get::<String, _>("name").unwrap_or_default(),
                        "supplierId": sid,
                        "projectId": r.try_get::<String, _>("project_id").unwrap_or_default(),
                        "supplier": supplier,
                    })
                } else {
                    json!({
                        "id": cid,
                        "code": r.try_get::<Option<String>, _>("code").unwrap_or(None),
                        "name": r.try_get::<String, _>("name").unwrap_or_default(),
                        "supplierId": sid,
                        "supplier": supplier,
                    })
                };
                contract_map.insert(cid, val);
            }
        }

        let mut settle_map: HashMap<String, Value> = HashMap::new();
        for chunk in settlement_ids.chunks(500) {
            let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                "SELECT id, code, settle_date FROM settlements WHERE deleted = 0 AND id IN (",
            );
            let mut sep = q.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
            sep.push_unseparated(")");
            let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
            for r in rows {
                let sid: String = r.try_get("id").map_err(db_err)?;
                settle_map.insert(
                    sid.clone(),
                    json!({
                        "id": sid,
                        "code": r.try_get::<Option<String>, _>("code").unwrap_or(None),
                        "settleDate": r.try_get::<Option<String>, _>("settle_date").unwrap_or(None),
                    }),
                );
            }
        }

        let mut red_of_map: HashMap<String, Value> = HashMap::new();
        for chunk in red_of_ids.chunks(500) {
            let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                "SELECT id, invoice_no, status_code FROM invoices WHERE deleted = 0 AND id IN (",
            );
            let mut sep = q.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
            sep.push_unseparated(")");
            let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
            for r in rows {
                let rid: String = r.try_get("id").map_err(db_err)?;
                red_of_map.insert(
                    rid.clone(),
                    json!({
                        "id": rid,
                        "invoiceNo": r.try_get::<Option<String>, _>("invoice_no").unwrap_or(None),
                        "statusCode": r.try_get::<Option<String>, _>("status_code").unwrap_or(None),
                    }),
                );
            }
        }

        let mut red_children_map: HashMap<String, Vec<Value>> = HashMap::new();
        for chunk in self_ids.chunks(500) {
            let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                "SELECT id, invoice_no, status_code, red_of_invoice_id FROM invoices WHERE deleted = 0 AND red_of_invoice_id IN (",
            );
            let mut sep = q.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
            sep.push_unseparated(")");
            let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
            for r in rows {
                let parent_id: String = r.try_get("red_of_invoice_id").unwrap_or_default();
                red_children_map.entry(parent_id).or_default().push(json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "invoiceNo": r.try_get::<Option<String>, _>("invoice_no").unwrap_or(None),
                    "statusCode": r.try_get::<Option<String>, _>("status_code").unwrap_or(None),
                }));
            }
        }

        for inv in &mut list {
            inv.contract = inv.contract_id.as_ref().and_then(|id| contract_map.get(id).cloned());
            inv.settlement = inv.settlement_id.as_ref().and_then(|id| settle_map.get(id).cloned());
            inv.red_of = inv.red_of_invoice_id.as_ref().and_then(|id| red_of_map.get(id).cloned());
            inv.red_invoices = Some(red_children_map.remove(&inv.id).unwrap_or_default());
        }
        Ok(list)
    }

    pub async fn list_invoices_page(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Invoice>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM invoices WHERE deleted = 0 AND project_id = ");
        cq.push_bind(project_id);
        push_invoice_filters(&mut cq, query);
        let total: i64 = cq.build_query_scalar().fetch_one(&self.pool).await.map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT * FROM invoices WHERE deleted = 0 AND project_id = ");
        q.push_bind(project_id);
        push_invoice_filters(&mut q, query);
        q.push(" ORDER BY created_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let list: Vec<Invoice> = rows.iter().map(row_to_invoice).collect::<DomainResult<Vec<_>>>()?;
        let enriched = self.enrich_invoices(list, false).await?;
        Ok((enriched, total))
    }

    pub async fn get_invoice_detail(&self, project_id: &str, id: &str) -> DomainResult<Option<Invoice>> {
        let row = sqlx::query("SELECT * FROM invoices WHERE id = ? AND project_id = ? AND deleted = 0")
            .bind(id)
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(inv) = row.as_ref().map(row_to_invoice).transpose()? else {
            return Ok(None);
        };
        let mut enriched = self.enrich_invoices(vec![inv], true).await?;
        Ok(enriched.pop())
    }

    pub async fn check_invoice_no(
        &self,
        project_id: &str,
        invoice_no: &str,
        exclude_id: Option<&str>,
    ) -> DomainResult<bool> {
        let no = invoice_no.trim();
        if no.is_empty() {
            return Ok(false);
        }
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id FROM invoices WHERE deleted = 0 AND project_id = ",
        );
        q.push_bind(project_id);
        q.push(" AND invoice_no = ");
        q.push_bind(no);
        if let Some(ex) = exclude_id.map(str::trim).filter(|s| !s.is_empty()) {
            q.push(" AND id <> ");
            q.push_bind(ex);
        }
        q.push(" LIMIT 1");
        let exist: Option<String> = q.build_query_scalar().fetch_optional(&self.pool).await.map_err(db_err)?;
        Ok(exist.is_some())
    }

    async fn resolve_invoice_settlement_id(
        &self,
        project_id: &str,
        payload_settlement: Option<Option<&str>>,
        contract_id: Option<&str>,
        settle_period: Option<&str>,
        invoice_date: Option<&str>,
        before: Option<&Invoice>,
    ) -> DomainResult<Option<Option<String>>> {
        let key = period_month_key(settle_period);
        let date_str = key
            .map(|k| format!("{}-01", k))
            .or_else(|| invoice_date.map(|s| s.to_string()));
        let contract_changed = before
            .map(|b| contract_id != b.contract_id.as_deref())
            .unwrap_or(false);
        let period_changed = before
            .map(|b| settle_period != b.settle_period.as_deref() || invoice_date != b.invoice_date.as_deref())
            .unwrap_or(false);

        if let Some(explicit_sid) = payload_settlement {
            match explicit_sid.map(str::trim).filter(|s| !s.is_empty()) {
                None => return Ok(Some(None)),
                Some(sid) => {
                    if let Some(b) = before {
                        if b.settlement_id.as_deref() == Some(sid) && !contract_changed && !period_changed {
                            return Ok(None);
                        }
                    }
                    self.assert_settlement_linkable(sid, project_id, contract_id, date_str.as_deref(), "发票")
                        .await?;
                    return Ok(Some(Some(sid.to_string())));
                }
            }
        }
        if let Some(b) = before {
            if b.settlement_id.is_some() && !contract_changed && !period_changed {
                return Ok(None);
            }
        }
        let found = self.find_settlement_id_for(contract_id, date_str.as_deref()).await?;
        Ok(Some(found))
    }

    pub async fn create_invoice(&self, project_id: &str, data: &Value) -> DomainResult<Invoice> {
        let type_code = opt_str(data, "typeCode").filter(|s| !s.is_empty());
        let status_code = opt_str(data, "statusCode").filter(|s| !s.is_empty());
        let review_status = opt_str(data, "reviewStatus").filter(|s| !s.is_empty());
        let finance_transfer = opt_str(data, "financeTransferStatus").filter(|s| !s.is_empty());
        let goods_category = opt_str(data, "goodsCategory").filter(|s| !s.is_empty());

        self.validate_dict_code("invoice_type", type_code.as_deref()).await?;
        self.validate_dict_code("invoice_status", status_code.as_deref()).await?;
        self.validate_dict_code("invoice_review_status", review_status.as_deref()).await?;
        self.validate_dict_code("finance_transfer_status", finance_transfer.as_deref()).await?;
        self.validate_dict_code("goods_category", goods_category.as_deref()).await?;

        let contract_id = opt_str(data, "contractId").filter(|s| !s.is_empty());
        self.assert_contract_in_project_opt(contract_id.as_deref(), project_id, "关联合同").await?;

        let invoice_no = opt_str(data, "invoiceNo").filter(|s| !s.is_empty());
        if let Some(ref no) = invoice_no {
            if self.check_invoice_no(project_id, no, None).await? {
                return Err(DomainError::BadRequest(format!(
                    "发票号码 {} 在当前项目中已存在",
                    no
                )));
            }
        }

        let amount_before_tax = strict_finite_num(data.get("amountBeforeTax"), "税前金额")?;
        let tax_rate_pct = strict_finite_num(data.get("taxRatePct"), "税率")?;
        let amount_with_tax = strict_finite_num(data.get("amountWithTax"), "含税金额")?;

        if let Some(v) = amount_before_tax {
            if v < 0.0 {
                return Err(DomainError::BadRequest("税前金额不能为负数".into()));
            }
        }
        if let Some(v) = amount_with_tax {
            if v < 0.0 {
                return Err(DomainError::BadRequest("含税金额不能为负数".into()));
            }
        }
        if amount_before_tax.is_none() {
            return Err(DomainError::BadRequest("税前金额为必填项，不能为空".into()));
        }
        check_invoice_amount_consistency(amount_before_tax, tax_rate_pct, amount_with_tax)?;

        let invoice_date = normalize_date_str(data.get("invoiceDate"))?;
        let receive_date = normalize_date_str(data.get("receiveDate"))?;
        let settle_period = opt_str(data, "settlePeriod").filter(|s| !s.is_empty());

        let mut issuer = opt_str(data, "issuer").filter(|s| !s.is_empty());
        if issuer.is_none() {
            if let Some(ref cid) = contract_id {
                issuer = sqlx::query_scalar(
                    "SELECT s.name FROM contracts c LEFT JOIN suppliers s ON s.id = c.supplier_id WHERE c.id = ? LIMIT 1",
                )
                .bind(cid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
                .flatten();
            }
        }

        let explicit_sid = data.get("settlementId").map(|v| v.as_str());
        let settlement_id = self
            .resolve_invoice_settlement_id(
                project_id,
                explicit_sid,
                contract_id.as_deref(),
                settle_period.as_deref(),
                invoice_date.as_deref(),
                None,
            )
            .await?
            .flatten();

        let red_of_id = opt_str(data, "redOfInvoiceId").filter(|s| !s.is_empty());
        let mut red_orig_contract_id: Option<String> = None;
        if let Some(ref orig_id) = red_of_id {
            if status_code.as_deref() != Some("RED") {
                return Err(DomainError::BadRequest(
                    "只有红冲票（状态为红冲）才能关联原发票".into(),
                ));
            }
            let orig = sqlx::query(
                "SELECT id, contract_id, status_code FROM invoices WHERE id = ? AND project_id = ? AND deleted = 0",
            )
            .bind(orig_id)
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("原发票不存在".into()))?;
            let orig_status: Option<String> = orig.try_get("status_code").unwrap_or(None);
            if is_terminal_invoice_status(orig_status.as_deref()) {
                return Err(DomainError::BadRequest(
                    "原发票已作废/红冲，不能再作为红冲对象".into(),
                ));
            }
            let orig_cid: Option<String> = orig.try_get("contract_id").unwrap_or(None);
            if let (Some(oc), Some(nc)) = (orig_cid.as_deref(), contract_id.as_deref()) {
                if oc != nc {
                    return Err(DomainError::BadRequest(
                        "红冲票与原发票必须属于同一合同".into(),
                    ));
                }
            }
            red_orig_contract_id = orig_cid;
        }

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;

        sqlx::query(
            "INSERT INTO invoices (
                id, project_id, contract_id, settlement_id, goods_category, settle_period,
                invoice_code, invoice_no, type_code, invoice_date, issuer, receiver,
                amount_before_tax, tax_rate_pct, amount_with_tax, receive_date, review_status,
                responsible_person, finance_transfer_status, image_url, status_code, red_of_invoice_id,
                remark, version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(project_id)
        .bind(&contract_id)
        .bind(&settlement_id)
        .bind(&goods_category)
        .bind(&settle_period)
        .bind(opt_str(data, "invoiceCode").filter(|s| !s.is_empty()))
        .bind(&invoice_no)
        .bind(&type_code)
        .bind(&invoice_date)
        .bind(&issuer)
        .bind(opt_str(data, "receiver").filter(|s| !s.is_empty()))
        .bind(amount_before_tax)
        .bind(tax_rate_pct)
        .bind(amount_with_tax)
        .bind(&receive_date)
        .bind(&review_status)
        .bind(opt_str(data, "responsiblePerson").filter(|s| !s.is_empty()))
        .bind(&finance_transfer)
        .bind(opt_str(data, "imageUrl").filter(|s| !s.is_empty()))
        .bind(&status_code)
        .bind(&red_of_id)
        .bind(opt_str(data, "remark").filter(|s| !s.is_empty()))
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        if let Some(ref orig_id) = red_of_id {
            let res = sqlx::query(
                "UPDATE invoices SET status_code = 'CANCELLED', version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED'))",
            )
            .bind(now)
            .bind(orig_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            if res.rows_affected() != 1 {
                return Err(DomainError::BadRequest(
                    "原发票已作废/红冲，不能再作为红冲对象".into(),
                ));
            }
        }

        tx.commit().await.map_err(db_err)?;

        let mut affected: HashSet<String> = HashSet::new();
        if let Some(ref c) = contract_id {
            affected.insert(c.clone());
        }
        if let Some(ref c) = red_orig_contract_id {
            affected.insert(c.clone());
        }
        for cid in affected {
            self.link_orphans_for_contract(&cid).await?;
            self.sync_ledger_by_contract(&cid).await?;
        }

        self.get_invoice_detail(project_id, &id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建发票后读取失败".into()))
    }

    pub async fn update_invoice(&self, project_id: &str, id: &str, data: &Value) -> DomainResult<Invoice> {
        let Some(before) = self.get_invoice_detail(project_id, id).await? else {
            return Err(DomainError::NotFound("发票不存在".into()));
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

        let has_red_children = before
            .red_invoices
            .as_ref()
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let next_contract_id = if data.get("contractId").is_some() {
            opt_str(data, "contractId").filter(|s| !s.is_empty())
        } else {
            before.contract_id.clone()
        };
        if has_red_children && next_contract_id != before.contract_id {
            return Err(DomainError::BadRequest(
                "该发票已被红冲，不能更换合同（红冲票与原发票必须同合同）".into(),
            ));
        }

        let next_status = if data.get("statusCode").is_some() {
            opt_str(data, "statusCode").filter(|s| !s.is_empty())
        } else {
            before.status_code.clone()
        };
        if next_status != before.status_code {
            if is_terminal_invoice_status(before.status_code.as_deref()) {
                return Err(DomainError::BadRequest(
                    "该发票已处于终态（作废/红冲），不能通过编辑修改状态".into(),
                ));
            }
            if is_terminal_invoice_status(next_status.as_deref()) {
                return Err(DomainError::BadRequest(
                    "作废/红冲请使用发票列表行上的专用操作".into(),
                ));
            }
        }

        let next_red_of = if data.get("redOfInvoiceId").is_some() {
            opt_str(data, "redOfInvoiceId").filter(|s| !s.is_empty())
        } else {
            before.red_of_invoice_id.clone()
        };
        if next_red_of != before.red_of_invoice_id {
            return Err(DomainError::BadRequest(
                "红冲关联只能在新建红冲票时建立，创建后不可修改".into(),
            ));
        }
        if let Some(ref orig_id) = before.red_of_invoice_id {
            let orig_cid: Option<String> = sqlx::query_scalar(
                "SELECT contract_id FROM invoices WHERE id = ? AND project_id = ? AND deleted = 0",
            )
            .bind(orig_id)
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .flatten();
            if let (Some(oc), Some(nc)) = (orig_cid.as_deref(), next_contract_id.as_deref()) {
                if oc != nc {
                    return Err(DomainError::BadRequest(
                        "红冲票与原发票必须属于同一合同".into(),
                    ));
                }
            }
        }

        let type_code = if data.get("typeCode").is_some() {
            opt_str(data, "typeCode").filter(|s| !s.is_empty())
        } else {
            before.type_code.clone()
        };
        let review_status = if data.get("reviewStatus").is_some() {
            opt_str(data, "reviewStatus").filter(|s| !s.is_empty())
        } else {
            before.review_status.clone()
        };
        let finance_transfer = if data.get("financeTransferStatus").is_some() {
            opt_str(data, "financeTransferStatus").filter(|s| !s.is_empty())
        } else {
            before.finance_transfer_status.clone()
        };
        let goods_category = if data.get("goodsCategory").is_some() {
            opt_str(data, "goodsCategory").filter(|s| !s.is_empty())
        } else {
            before.goods_category.clone()
        };

        self.validate_dict_code("invoice_type", type_code.as_deref()).await?;
        self.validate_dict_code("invoice_status", next_status.as_deref()).await?;
        self.validate_dict_code("invoice_review_status", review_status.as_deref()).await?;
        self.validate_dict_code("finance_transfer_status", finance_transfer.as_deref()).await?;
        self.validate_dict_code("goods_category", goods_category.as_deref()).await?;

        if data.get("contractId").is_some() {
            self.assert_contract_in_project_opt(next_contract_id.as_deref(), project_id, "关联合同").await?;
        }

        let next_invoice_no = if data.get("invoiceNo").is_some() {
            opt_str(data, "invoiceNo").filter(|s| !s.is_empty())
        } else {
            before.invoice_no.clone()
        };
        if let Some(ref no) = next_invoice_no {
            if before.invoice_no.as_deref() != Some(no.as_str())
                && self.check_invoice_no(project_id, no, Some(id)).await?
            {
                return Err(DomainError::BadRequest(format!(
                    "发票号码 {} 在当前项目中已存在",
                    no
                )));
            }
        }

        let touched_amounts = data.get("amountBeforeTax").is_some()
            || data.get("taxRatePct").is_some()
            || data.get("amountWithTax").is_some();
        let next_before = if data.get("amountBeforeTax").is_some() {
            strict_finite_num(data.get("amountBeforeTax"), "税前金额")?
        } else {
            before.amount_before_tax
        };
        let next_rate = if data.get("taxRatePct").is_some() {
            strict_finite_num(data.get("taxRatePct"), "税率")?
        } else {
            before.tax_rate_pct
        };
        let next_with = if data.get("amountWithTax").is_some() {
            strict_finite_num(data.get("amountWithTax"), "含税金额")?
        } else {
            before.amount_with_tax
        };

        if let Some(v) = next_before {
            if v < 0.0 {
                return Err(DomainError::BadRequest("税前金额不能为负数".into()));
            }
        }
        if let Some(v) = next_with {
            if v < 0.0 {
                return Err(DomainError::BadRequest("含税金额不能为负数".into()));
            }
        }
        if data.get("amountBeforeTax").is_some() && before.amount_before_tax.is_some() && next_before.is_none() {
            return Err(DomainError::BadRequest("税前金额为必填项，不能为空".into()));
        }
        if touched_amounts {
            check_invoice_amount_consistency(next_before, next_rate, next_with)?;
        }

        let next_settle_period = if data.get("settlePeriod").is_some() {
            opt_str(data, "settlePeriod").filter(|s| !s.is_empty())
        } else {
            before.settle_period.clone()
        };
        let next_invoice_date = if data.get("invoiceDate").is_some() {
            normalize_date_str(data.get("invoiceDate"))?
        } else {
            before.invoice_date.clone()
        };
        let next_receive_date = if data.get("receiveDate").is_some() {
            normalize_date_str(data.get("receiveDate"))?
        } else {
            before.receive_date.clone()
        };

        let explicit_sid = data.get("settlementId").map(|v| v.as_str());
        let next_settlement_id = match self
            .resolve_invoice_settlement_id(
                project_id,
                explicit_sid,
                next_contract_id.as_deref(),
                next_settle_period.as_deref(),
                next_invoice_date.as_deref(),
                Some(&before),
            )
            .await?
        {
            Some(s) => s,
            None => before.settlement_id.clone(),
        };

        let pick_opt_text = |key: &str, old: &Option<String>| -> Option<String> {
            if data.get(key).is_some() {
                opt_str(data, key).filter(|s| !s.is_empty())
            } else {
                old.clone()
            }
        };

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE invoices SET
                contract_id = ?, settlement_id = ?, goods_category = ?, settle_period = ?,
                invoice_code = ?, invoice_no = ?, type_code = ?, invoice_date = ?,
                issuer = ?, receiver = ?, amount_before_tax = ?, tax_rate_pct = ?,
                amount_with_tax = ?, receive_date = ?, review_status = ?, responsible_person = ?,
                finance_transfer_status = ?, image_url = ?, status_code = ?, remark = ?,
                version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND project_id = ? AND version = ? AND deleted = 0",
        )
        .bind(&next_contract_id)
        .bind(&next_settlement_id)
        .bind(&goods_category)
        .bind(&next_settle_period)
        .bind(pick_opt_text("invoiceCode", &before.invoice_code))
        .bind(&next_invoice_no)
        .bind(&type_code)
        .bind(&next_invoice_date)
        .bind(pick_opt_text("issuer", &before.issuer))
        .bind(pick_opt_text("receiver", &before.receiver))
        .bind(next_before)
        .bind(next_rate)
        .bind(next_with)
        .bind(&next_receive_date)
        .bind(&review_status)
        .bind(pick_opt_text("responsiblePerson", &before.responsible_person))
        .bind(&finance_transfer)
        .bind(pick_opt_text("imageUrl", &before.image_url))
        .bind(&next_status)
        .bind(pick_opt_text("remark", &before.remark))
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

        let mut affected = HashSet::new();
        if let Some(c) = before.contract_id {
            affected.insert(c);
        }
        if let Some(c) = next_contract_id {
            affected.insert(c);
        }
        for cid in affected {
            self.link_orphans_for_contract(&cid).await?;
            self.sync_ledger_by_contract(&cid).await?;
        }

        self.get_invoice_detail(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新发票后读取失败".into()))
    }

    pub async fn delete_invoice(&self, project_id: &str, id: &str) -> DomainResult<bool> {
        let Some(before) = self.get_invoice_detail(project_id, id).await? else {
            return Err(DomainError::NotFound("发票不存在".into()));
        };
        if before
            .red_invoices
            .as_ref()
            .map(|v| !v.is_empty())
            .unwrap_or(false)
        {
            return Err(DomainError::BadRequest(
                "该发票已有红冲票，不能删除原发票".into(),
            ));
        }
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE invoices SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if let Some(ref cid) = before.contract_id {
            self.sync_ledger_by_contract(cid).await?;
        }
        Ok(res.rows_affected() > 0)
    }

    pub async fn verify_invoice(&self, project_id: &str, id: &str) -> DomainResult<Invoice> {
        let Some(inv) = self.get_invoice_detail(project_id, id).await? else {
            return Err(DomainError::NotFound("发票不存在".into()));
        };
        if is_terminal_invoice_status(inv.status_code.as_deref()) {
            return Err(DomainError::BadRequest(
                "已作废/红冲的发票不能查验".into(),
            ));
        }
        let next_status = match inv.status_code.as_deref() {
            Some("WAIT_VERIFY") => "VERIFIED",
            Some(other) => other,
            None => {
                return Err(DomainError::BadRequest(
                    "当前发票缺少状态，无法执行查验".into(),
                ));
            }
        };
        if inv.status_code.as_deref() != Some(next_status) {
            let now = now_ms();
            sqlx::query(
                "UPDATE invoices SET status_code = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ? AND deleted = 0",
            )
            .bind(next_status)
            .bind(now)
            .bind(id)
            .bind(project_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        self.get_invoice_detail(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("查验发票后读取失败".into()))
    }

    pub async fn mark_invoice_terminal(
        &self,
        project_id: &str,
        id: &str,
        target: &str,
    ) -> DomainResult<Invoice> {
        let Some(inv) = self.get_invoice_detail(project_id, id).await? else {
            return Err(DomainError::NotFound("发票不存在".into()));
        };
        if is_terminal_invoice_status(inv.status_code.as_deref()) {
            if inv.status_code.as_deref() == Some(target) {
                let msg = if target == "CANCELLED" {
                    "该发票已作废，不能重复作废"
                } else {
                    "该发票已红冲，不能重复红冲"
                };
                return Err(DomainError::BadRequest(msg.into()));
            }
            return Err(DomainError::BadRequest(
                "该发票已处于终态（作废/红冲），不能再变更状态".into(),
            ));
        }
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE invoices SET status_code = ?, version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND project_id = ? AND deleted = 0 AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED'))",
        )
        .bind(target)
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() != 1 {
            return Err(DomainError::BadRequest(
                "该发票已处于终态（作废/红冲），不能再变更状态".into(),
            ));
        }
        if let Some(ref cid) = inv.contract_id {
            self.sync_ledger_by_contract(cid).await?;
        }
        self.get_invoice_detail(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新终态后读取失败".into()))
    }

    pub async fn batch_create_invoices(
        &self,
        project_id: &str,
        items: &[Value],
    ) -> DomainResult<Value> {
        let mut created = 0usize;
        let mut skipped = 0usize;
        let mut created_items: Vec<Invoice> = Vec::new();
        let mut errors: Vec<String> = Vec::new();

        for (i, it) in items.iter().enumerate() {
            let no = opt_str(it, "invoiceNo").unwrap_or_default();
            if no.is_empty() {
                errors.push(format!("第 {} 条：发票号码为空", i + 1));
                skipped += 1;
                continue;
            }
            if self.check_invoice_no(project_id, &no, None).await? {
                errors.push(format!("第 {} 条：发票号码 {} 已存在", i + 1, no));
                skipped += 1;
                continue;
            }
            let cid = opt_str(it, "contractId").filter(|s| !s.is_empty());
            if let Some(ref c) = cid {
                if self.assert_contract_in_project_opt(Some(c), project_id, "关联合同").await.is_err() {
                    errors.push(format!("第 {} 条：关联合同不存在或不属于当前项目", i + 1));
                    skipped += 1;
                    continue;
                }
            }
            let before_tax = lenient_num(it.get("amountBeforeTax"));
            let Some(bt) = before_tax else {
                errors.push(format!("第 {} 条：税前金额为空（必填）", i + 1));
                skipped += 1;
                continue;
            };
            let rate_pct = lenient_num(it.get("taxRatePct"));
            let with_tax = match rate_pct {
                Some(pct) => {
                    let factor = 1.0 + pct / 100.0;
                    Some(cms_calc::calc_calc_amount(&bt.to_string(), &factor.to_string(), 2))
                }
                None => lenient_num(it.get("amountWithTax")),
            };
            let inv_date = normalize_date_str(it.get("invoiceDate"))?;
            let settle_period = inv_date.as_deref().and_then(|d| d.get(..7).map(|s| s.to_string()));
            let payload = json!({
                "contractId": cid,
                "goodsCategory": it.get("goodsCategory"),
                "settlePeriod": settle_period,
                "invoiceCode": it.get("invoiceCode"),
                "invoiceNo": no,
                "typeCode": opt_str(it, "typeCode").filter(|s| !s.is_empty()).unwrap_or_else(|| "VAT_SPECIAL".into()),
                "invoiceDate": inv_date,
                "issuer": it.get("issuer"),
                "amountBeforeTax": bt,
                "taxRatePct": rate_pct,
                "amountWithTax": with_tax,
                "receiveDate": today_utc_rfc3339(),
                "reviewStatus": "PENDING",
                "financeTransferStatus": "NOT_TRANSFERRED",
                "statusCode": "WAIT_VERIFY",
                "remark": opt_str(it, "remark").filter(|s| !s.is_empty()).unwrap_or_else(|| "批量识别导入".into()),
            });
            match self.create_invoice(project_id, &payload).await {
                Ok(inv) => {
                    created += 1;
                    created_items.push(inv);
                }
                Err(e) => {
                    skipped += 1;
                    errors.push(format!("第 {} 条：{}", i + 1, e.message()));
                }
            }
        }
        Ok(json!({
            "created": created,
            "skipped": skipped,
            "items": created_items,
            "errors": errors,
        }))
    }

    pub async fn export_invoices_xlsx(&self, project_id: &str) -> DomainResult<Vec<u8>> {
        let (list, _) = self
            .list_invoices_page(project_id, &HashMap::new(), 1, 10_000)
            .await?;
        let goods = self.dict_name_map("goods_category").await?;
        let review = self.dict_name_map("invoice_review_status").await?;
        let finance = self.dict_name_map("finance_transfer_status").await?;

        let headers = [
            "序号",
            "商品类别",
            "结算账期",
            "开票单位",
            "开票日期",
            "发票代码",
            "发票号码",
            "红冲原发票",
            "税前金额",
            "税率",
            "含税金额",
            "发票收取时间",
            "发票信息审核",
            "责任人",
            "财务移交情况",
            "备注",
        ];
        let mut rows = Vec::with_capacity(list.len());
        for (idx, inv) in list.iter().enumerate() {
            let red_no = inv
                .red_of
                .as_ref()
                .and_then(|v| v.get("invoiceNo"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let goods_name = inv
                .goods_category
                .as_deref()
                .and_then(|c| goods.get(c))
                .cloned()
                .unwrap_or_else(|| inv.goods_category.clone().unwrap_or_default());
            let review_name = inv
                .review_status
                .as_deref()
                .and_then(|c| review.get(c))
                .cloned()
                .unwrap_or_else(|| inv.review_status.clone().unwrap_or_default());
            let finance_name = inv
                .finance_transfer_status
                .as_deref()
                .and_then(|c| finance.get(c))
                .cloned()
                .unwrap_or_else(|| inv.finance_transfer_status.clone().unwrap_or_default());

            rows.push(vec![
                (idx + 1).to_string(),
                goods_name,
                inv.settle_period.clone().unwrap_or_default(),
                inv.issuer.clone().unwrap_or_default(),
                day_key_opt(inv.invoice_date.as_deref()),
                inv.invoice_code.clone().unwrap_or_default(),
                inv.invoice_no.clone().unwrap_or_default(),
                red_no,
                inv.amount_before_tax.map(|v| format!("{:.2}", v)).unwrap_or_default(),
                inv.tax_rate_pct.map(|v| format!("{}%", v)).unwrap_or_default(),
                inv.amount_with_tax.map(|v| format!("{:.2}", v)).unwrap_or_default(),
                day_key_opt(inv.receive_date.as_deref()),
                review_name,
                inv.responsible_person.clone().unwrap_or_default(),
                finance_name,
                inv.remark.clone().unwrap_or_default(),
            ]);
        }
        ooxml::write_xlsx("发票台账", &headers, &rows)
            .map_err(|e| DomainError::Internal(format!("生成发票导出失败: {}", e)))
    }

    pub async fn template_invoices_xlsx(&self) -> DomainResult<Vec<u8>> {
        let headers = [
            "合同编号",
            "发票类型",
            "商品类别",
            "结算账期",
            "开票单位",
            "开票日期",
            "发票代码",
            "发票号码",
            "税前金额",
            "税率(%)",
            "含税金额",
            "发票收取时间",
            "发票信息审核",
            "责任人",
            "财务移交情况",
            "状态",
            "备注",
        ];
        let example = vec![
            "HT-2026-0001".into(),
            "增值税专用发票".into(),
            "工程物资".into(),
            "2026-09".into(),
            "某某钢铁贸易有限公司".into(),
            "2026-09-01".into(),
            "5110231140".into(),
            "26358871".into(),
            "12345.67".into(),
            "13".into(),
            "13950.61".into(),
            "2026-09-05".into(),
            "待审核".into(),
            "王强".into(),
            "未移交".into(),
            "待查验".into(),
            "示例行：导入时自动忽略".into(),
        ];
        ooxml::write_xlsx("数据", &headers, &[example])
            .map_err(|e| DomainError::Internal(format!("生成发票模板失败: {}", e)))
    }

    pub async fn import_invoices(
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

        let goods_opts = self.dict_option_pairs("goods_category").await?;
        let review_opts = self.dict_option_pairs("invoice_review_status").await?;
        let finance_opts = self.dict_option_pairs("finance_transfer_status").await?;
        let status_opts = self.dict_option_pairs("invoice_status").await?;
        let type_opts = self.dict_option_pairs("invoice_type").await?;

        let resolve_opt = |opts: &[(String, String)], val: &str, field: &str| -> Result<Option<String>, String> {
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
                .ok_or_else(|| {
                    format!(
                        "「{}」填的「{}」在字典里找不到（可能写错或已停用），请从下拉选项里选",
                        field, t
                    )
                })
        };

        let mut planned: Vec<Value> = Vec::new();
        let mut errors: Vec<Value> = Vec::new();
        let mut seen_nos: HashSet<String> = HashSet::new();
        let mut total_rows = 0usize;

        for (r_idx, row) in raw_rows.iter().enumerate().skip(1) {
            // 第2行（idx == 1）若是示例行则跳过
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
            let c_row = sqlx::query(
                "SELECT id, tax_rate_pct FROM contracts WHERE project_id = ? AND (code = ? OR contract_code = ?) AND deleted = 0 LIMIT 1",
            )
            .bind(project_id)
            .bind(&contract_code)
            .bind(&contract_code)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            let Some(c_row) = c_row else {
                errors.push(json!({ "row": row_num, "field": "合同编号", "message": format!("合同编号「{}」不存在", contract_code) }));
                continue;
            };
            let contract_id: String = c_row.try_get("id").map_err(db_err)?;
            let contract_tax: Option<f64> = c_row.try_get("tax_rate_pct").unwrap_or(None);

            let invoice_no = get("发票号码");
            if invoice_no.is_empty() {
                errors.push(json!({ "row": row_num, "field": "发票号码", "message": "发票号码为必填项" }));
                continue;
            }
            if !seen_nos.insert(invoice_no.clone()) {
                errors.push(json!({ "row": row_num, "field": "发票号码", "message": format!("发票号码「{}」在本次导入中重复", invoice_no) }));
                continue;
            }
            if self.check_invoice_no(project_id, &invoice_no, None).await? {
                errors.push(json!({ "row": row_num, "field": "发票号码", "message": format!("发票号码「{}」在当前项目中已存在", invoice_no) }));
                continue;
            }

            let amt_before_str = get("税前金额");
            let amt_before = match amt_before_str.parse::<f64>() {
                Ok(v) if v.is_finite() => Some(v),
                _ => None,
            };
            let Some(bt) = amt_before else {
                errors.push(json!({ "row": row_num, "field": "税前金额", "message": "税前金额为必填项" }));
                continue;
            };
            if bt < 0.0 {
                errors.push(json!({ "row": row_num, "field": "税前金额", "message": "税前金额不能为负数" }));
                continue;
            }
            let rate_pct = {
                let s = get("税率(%)");
                if s.is_empty() {
                    contract_tax
                } else {
                    match s.parse::<f64>() {
                        Ok(v) if v.is_finite() => Some(v),
                        _ => {
                            errors.push(json!({ "row": row_num, "field": "税率(%)", "message": "税率(%)必须是有效数字" }));
                            continue;
                        }
                    }
                }
            };
            let amt_with = {
                let s = get("含税金额");
                if s.is_empty() {
                    None
                } else {
                    match s.parse::<f64>() {
                        Ok(v) if v.is_finite() && v >= 0.0 => Some(v),
                        _ => {
                            errors.push(json!({ "row": row_num, "field": "含税金额", "message": "含税金额无效" }));
                            continue;
                        }
                    }
                }
            };
            if let Err(e) = check_invoice_amount_consistency(Some(bt), rate_pct, amt_with) {
                errors.push(json!({ "row": row_num, "field": "含税金额", "message": e.message() }));
                continue;
            }

            let invoice_date = {
                let raw = get("开票日期");
                if raw.is_empty() {
                    None
                } else {
                    match normalize_date_strict(Some(&Value::String(raw)), "开票日期") {
                        Ok(d) => d,
                        Err(e) => {
                            errors.push(json!({ "row": row_num, "field": "开票日期", "message": e.message() }));
                            continue;
                        }
                    }
                }
            };
            let receive_date = {
                let raw = get("发票收取时间");
                if raw.is_empty() {
                    None
                } else {
                    match normalize_date_strict(Some(&Value::String(raw)), "发票收取时间") {
                        Ok(d) => d,
                        Err(e) => {
                            errors.push(json!({ "row": row_num, "field": "发票收取时间", "message": e.message() }));
                            continue;
                        }
                    }
                }
            };

            let goods_category = match resolve_opt(&goods_opts, &get("商品类别"), "商品类别") {
                Ok(v) => v,
                Err(msg) => {
                    errors.push(json!({ "row": row_num, "field": "商品类别", "message": msg }));
                    continue;
                }
            };
            let review_status = match resolve_opt(&review_opts, &get("发票信息审核"), "发票信息审核") {
                Ok(v) => v,
                Err(msg) => {
                    errors.push(json!({ "row": row_num, "field": "发票信息审核", "message": msg }));
                    continue;
                }
            };
            let finance_transfer = match resolve_opt(&finance_opts, &get("财务移交情况"), "财务移交情况") {
                Ok(v) => v,
                Err(msg) => {
                    errors.push(json!({ "row": row_num, "field": "财务移交情况", "message": msg }));
                    continue;
                }
            };
            let type_code = match resolve_opt(&type_opts, &get("发票类型"), "发票类型") {
                Ok(v) => v,
                Err(msg) => {
                    errors.push(json!({ "row": row_num, "field": "发票类型", "message": msg }));
                    continue;
                }
            };
            let status_code = match resolve_opt(&status_opts, &get("状态"), "状态") {
                Ok(v) => v,
                Err(msg) => {
                    errors.push(json!({ "row": row_num, "field": "状态", "message": msg }));
                    continue;
                }
            };

            planned.push(json!({
                "contractId": contract_id,
                "goodsCategory": goods_category,
                "settlePeriod": get("结算账期"),
                "issuer": get("开票单位"),
                "invoiceDate": invoice_date,
                "invoiceCode": get("发票代码"),
                "invoiceNo": invoice_no,
                "amountBeforeTax": bt,
                "taxRatePct": rate_pct,
                "amountWithTax": amt_with,
                "receiveDate": receive_date,
                "reviewStatus": review_status,
                "responsiblePerson": get("责任人"),
                "financeTransferStatus": finance_transfer,
                "typeCode": type_code,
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
            return Ok(json!({
                "total": total_rows,
                "created": 0,
                "errors": errors,
            }));
        }

        let mut created = 0usize;
        for item in planned {
            self.create_invoice(project_id, &item).await?;
            created += 1;
        }
        Ok(json!({
            "total": total_rows,
            "created": created,
            "errors": [],
        }))
    }
}

fn parse_vat_qr_payload(text: &str) -> Option<(Option<String>, String, Option<f64>, Option<String>)> {
    for candidate in text.split(|c: char| c == '\n' || c == '\r' || c == '\0') {
        if let Some(pos) = candidate.find("01,10,") {
            let sub = &candidate[pos..];
            let parts: Vec<&str> = sub.split(',').map(str::trim).collect();
            if parts.len() >= 6 {
                let code = if !parts[2].is_empty()
                    && (10..=12).contains(&parts[2].len())
                    && parts[2].chars().all(|c| c.is_ascii_digit())
                {
                    Some(parts[2].to_string())
                } else {
                    None
                };
                let no_raw = parts[3];
                if (8..=20).contains(&no_raw.len()) && no_raw.chars().all(|c| c.is_ascii_digit()) {
                    let amt = parts[4].parse::<f64>().ok().filter(|v| v.is_finite());
                    let d_raw = parts[5];
                    let date = if d_raw.len() == 8 && d_raw.chars().all(|c| c.is_ascii_digit()) {
                        Some(format!("{}-{}-{}", &d_raw[0..4], &d_raw[4..6], &d_raw[6..8]))
                    } else {
                        None
                    };
                    return Some((code, no_raw.to_string(), amt, date));
                }
            }
        }
    }
    None
}

fn scan_qr_from_image_bytes(bytes: &[u8]) -> Option<String> {
    let img = image::load_from_memory(bytes).ok()?;
    let luma = img.to_luma8();
    let try_decode = |gray: &image::GrayImage| -> Option<String> {
        let mut prepared = rqrr::PreparedImage::prepare(gray.clone());
        let grids = prepared.detect_grids();
        for grid in grids {
            if let Ok((_meta, content)) = grid.decode() {
                if !content.trim().is_empty() {
                    return Some(content);
                }
            }
        }
        None
    };
    if let Some(c) = try_decode(&luma) {
        return Some(c);
    }
    // 小图/模糊图尝试 2 倍放大后二次识别（对齐 TS 1.5x/2x 重试）
    let (w, h) = (luma.width(), luma.height());
    if w > 0 && h > 0 && w <= 2000 && h <= 2000 {
        let scaled = image::imageops::resize(&luma, w * 2, h * 2, image::imageops::FilterType::Triangle);
        if let Some(c) = try_decode(&scaled) {
            return Some(c);
        }
    }
    None
}

pub fn recognize_invoice_bytes(file_name: &str, bytes: &[u8]) -> Value {
    // 1. 优先尝试图片（PNG/JPEG）像素解码 + 二维码识别；否则回退扫描原始文本字节中的 VAT 二维码载荷
    let mut parsed: Option<(Option<String>, String, Option<f64>, Option<String>)> = None;
    if let Some(qr_text) = scan_qr_from_image_bytes(bytes) {
        parsed = parse_vat_qr_payload(&qr_text);
    }
    if parsed.is_none() {
        let text = String::from_utf8_lossy(bytes);
        parsed = parse_vat_qr_payload(&text);
    }

    // 2. 确定性文件名兜底解析：例如 "INV_26358871_1000.00.pdf" 或 "12345678.jpg"
    if parsed.is_none() {
        let stem = file_name
            .rsplit_once('.')
            .map(|(s, _)| s)
            .unwrap_or(file_name);
        let tokens: Vec<&str> = stem
            .split(|c: char| c == '_' || c == '-' || c == ' ')
            .filter(|s| !s.is_empty())
            .collect();
        let mut found_no: Option<String> = None;
        let mut found_amt: Option<f64> = None;
        for t in tokens {
            if found_no.is_none()
                && (8..=20).contains(&t.len())
                && t.chars().all(|c| c.is_ascii_digit())
            {
                found_no = Some(t.to_string());
            } else if found_amt.is_none() {
                if let Ok(v) = t.parse::<f64>() {
                    if v.is_finite() && v > 0.0 && v < 1e12 {
                        found_amt = Some(round2(v));
                    }
                }
            }
        }
        if let Some(no) = found_no {
            parsed = Some((None, no, found_amt, None));
        }
    }

    if let Some((code, no, amt, date)) = parsed {
        json!({
            "fileName": file_name,
            "filename": file_name,
            "ok": true,
            "recognized": true,
            "invoiceCode": code,
            "invoiceNo": no,
            "invoiceDate": date,
            "amountBeforeTax": amt,
            "taxRatePct": Value::Null,
            "amountWithTax": Value::Null,
            "issuer": Value::Null,
            "data": {
                "invoiceCode": code,
                "invoiceNo": no,
                "invoiceDate": date,
                "amountBeforeTax": amt,
            }
        })
    } else {
        json!({
            "fileName": file_name,
            "filename": file_name,
            "ok": false,
            "recognized": false,
            "invoiceCode": Value::Null,
            "invoiceNo": Value::Null,
            "invoiceDate": Value::Null,
            "amountBeforeTax": Value::Null,
            "taxRatePct": Value::Null,
            "amountWithTax": Value::Null,
            "issuer": Value::Null,
            "error": "未识别到发票二维码，请拍摄包含发票左上角二维码的清晰照片"
        })
    }
}

fn push_invoice_filters(q: &mut QueryBuilder<'_, Sqlite>, query: &HashMap<String, String>) {
    if let Some(cid) = query.get("contractId").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND contract_id = ");
        q.push_bind(cid.to_string());
    }
    if let Some(tc) = query.get("typeCode").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND type_code = ");
        q.push_bind(tc.to_string());
    }
    if let Some(sc) = query.get("statusCode").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND status_code = ");
        q.push_bind(sc.to_string());
    }
    if let Some(rs) = query.get("reviewStatus").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND review_status = ");
        q.push_bind(rs.to_string());
    }
    if let Some(gc) = query.get("goodsCategory").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND goods_category = ");
        q.push_bind(gc.to_string());
    }
    if let Some(no) = query.get("invoiceNo").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND invoice_no LIKE ");
        q.push_bind(format!("%{}%", no));
    }
    if let Some(kw) = query.get("keyword").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        q.push(" AND (invoice_no LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR issuer LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
    if let Some(ex) = query.get("excludeTerminal").map(String::as_str).map(str::trim) {
        if ex == "true" || ex == "1" {
            q.push(" AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED'))");
        }
    }
}

impl InvoiceRepo for LocalStore {
    async fn list_invoices(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Invoice>, i64)> {
        self.list_invoices_page(project_id, query, page, page_size).await
    }

    async fn get_invoice(&self, project_id: &str, id: &str) -> DomainResult<Option<Invoice>> {
        self.get_invoice_detail(project_id, id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    async fn setup_invoice_import_store() -> (LocalStore, String, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("cms-inv-imp-test-{}", Uuid::new_v4().simple()));
        let store = LocalStore::open(Path::new(":memory:"), &dir, Some("test-dev".into()))
            .await
            .unwrap();
        let now = now_ms();
        let pid = "proj-inv-t".to_string();
        sqlx::query(
            "INSERT INTO projects (id, code, name, status, version, synced, deleted, created_at, updated_at)
             VALUES (?, 'P-INV', '发票导入测试', 'IN_PROGRESS', 0, 0, 0, ?, ?)",
        )
        .bind(&pid)
        .bind(now)
        .bind(now)
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO contracts (id, project_id, contract_code, code, name, type_code, contract_amount, amount, tax_rate_pct, version, synced, deleted, created_at, updated_at)
             VALUES ('con-inv-t', ?, 'HT-INV-1', 'HT-INV-1', '测试合同', 'PURCHASE', 100000, 100000, 13, 0, 0, 0, ?, ?)",
        )
        .bind(&pid)
        .bind(now)
        .bind(now)
        .execute(&store.pool)
        .await
        .unwrap();
        for (id, tc, code, name) in [
            ("d-goods", "goods_category", "MATERIAL", "材料"),
            ("d-rev", "invoice_review_status", "PASSED", "审核通过"),
            ("d-fin", "finance_transfer_status", "TRANSFERRED", "已移交"),
            ("d-type", "invoice_type", "VAT_SPECIAL", "增值税专用发票"),
            ("d-st", "invoice_status", "WAIT_VERIFY", "待查验"),
        ] {
            sqlx::query(
                "INSERT OR IGNORE INTO dict_items (id, type_code, item_code, item_name, sort_order, status, version, synced, deleted, created_at, updated_at)
                 VALUES (?, ?, ?, ?, 1, 1, 0, 0, 0, ?, ?)",
            )
            .bind(id)
            .bind(tc)
            .bind(code)
            .bind(name)
            .bind(now)
            .bind(now)
            .execute(&store.pool)
            .await
            .unwrap();
        }
        (store, pid, dir)
    }

    #[tokio::test]
    async fn import_invoices_rejects_bad_dicts_dates_and_tax_rate() {
        let (store, pid, dir) = setup_invoice_import_store().await;

        // 1. All 5 dictionary columns reject unknown values
        for (col, bad_val) in [
            ("商品类别", "未知类别"),
            ("发票信息审核", "未知审核"),
            ("财务移交情况", "未知移交"),
            ("发票类型", "未知票种"),
            ("状态", "未知状态"),
        ] {
            let csv = format!(
                "合同编号,发票号码,税前金额,{}\nHT-INV-1,INV-DICT-1,100,{}\n",
                col, bad_val
            );
            let res = store
                .import_invoices(&pid, csv.as_bytes(), "bad_dict.csv", true)
                .await
                .unwrap();
            assert_eq!(res["valid"], false, "expected invalid for {}", col);
            assert_eq!(res["errors"][0]["field"], col);
            assert_eq!(res["errors"][0]["row"], 2);
        }

        // 2. Both date columns reject invalid dates
        for col in ["开票日期", "发票收取时间"] {
            let csv = format!(
                "合同编号,发票号码,税前金额,{}\nHT-INV-1,INV-DATE-1,100,not-a-date\n",
                col
            );
            let res = store
                .import_invoices(&pid, csv.as_bytes(), "bad_date.csv", true)
                .await
                .unwrap();
            assert_eq!(res["valid"], false, "expected invalid date for {}", col);
            assert_eq!(res["errors"][0]["field"], col);
            assert_eq!(res["errors"][0]["row"], 2);
        }

        // 3. Invalid or non-finite 税率(%) produces row error instead of silently inheriting
        for bad_rate in ["abc", "NaN", "inf"] {
            let csv = format!(
                "合同编号,发票号码,税前金额,税率(%)\nHT-INV-1,INV-RATE-1,100,{}\n",
                bad_rate
            );
            let res = store
                .import_invoices(&pid, csv.as_bytes(), "bad_rate.csv", true)
                .await
                .unwrap();
            assert_eq!(res["valid"], false, "expected invalid tax rate for {}", bad_rate);
            assert_eq!(res["errors"][0]["field"], "税率(%)");
            assert_eq!(res["errors"][0]["row"], 2);
        }

        // 4. Valid row normalizes dates to RFC3339 and resolves dict names to codes
        let good_csv = "合同编号,发票号码,税前金额,税率(%),含税金额,开票日期,发票收取时间,商品类别,发票信息审核,财务移交情况,发票类型,状态\n\
                        HT-INV-1,INV-OK-1,1000,13,1130,2026-01-15,2026/01/16,材料,审核通过,已移交,增值税专用发票,待查验\n";
        let res = store
            .import_invoices(&pid, good_csv.as_bytes(), "good.csv", false)
            .await
            .unwrap();
        assert_eq!(res["created"], 1);
        assert_eq!(res["errors"].as_array().unwrap().len(), 0);
        let (list, _) = store
            .list_invoices_page(&pid, &HashMap::new(), 1, 10)
            .await
            .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].invoice_date.as_deref(), Some("2026-01-15T00:00:00.000Z"));
        assert_eq!(list[0].receive_date.as_deref(), Some("2026-01-16T00:00:00.000Z"));
        assert_eq!(list[0].goods_category.as_deref(), Some("MATERIAL"));
        assert_eq!(list[0].review_status.as_deref(), Some("PASSED"));
        assert_eq!(list[0].finance_transfer_status.as_deref(), Some("TRANSFERRED"));
        assert_eq!(list[0].type_code.as_deref(), Some("VAT_SPECIAL"));
        assert_eq!(list[0].status_code.as_deref(), Some("WAIT_VERIFY"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
