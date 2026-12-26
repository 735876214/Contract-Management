//! 本地总日报表存取与现场确认状态机。

use super::migrations_batch2::*;
use super::*;
use crate::local::ooxml;
use serde_json::json;
use std::collections::{HashMap, HashSet};

pub(crate) fn row_to_daily_report(r: &SqliteRow) -> DomainResult<DailyReport> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(DailyReport {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        material_base_id: r.try_get("material_base_id").ok().flatten(),
        period_year: r.try_get("period_year").ok().flatten(),
        period_month: r.try_get("period_month").ok().flatten(),
        entry_date: r.try_get("entry_date").ok().flatten(),
        exit_date: r.try_get("exit_date").ok().flatten(),
        contract_id: r.try_get("contract_id").ok().flatten(),
        is_asset: r.try_get("is_asset").ok().flatten(),
        is_safety_material: r.try_get("is_safety_material").ok().flatten(),
        asset_supervision: r.try_get("asset_supervision").ok().flatten(),
        department: r.try_get("department").ok().flatten(),
        personnel: r.try_get("personnel").ok().flatten(),
        asset_status: r.try_get("asset_status").ok().flatten(),
        source_code: r.try_get("source_code").ok().flatten(),
        material_category: r.try_get("material_category").ok().flatten(),
        material_type: r.try_get("material_type").ok().flatten(),
        material_name: r.try_get("material_name").ok().flatten(),
        steel_brand: r.try_get("steel_brand").ok().flatten(),
        steel_count: r.try_get("steel_count").ok().flatten(),
        spec: r.try_get("spec").ok().flatten(),
        unit: r.try_get("unit").ok().flatten(),
        weigh_qty: r.try_get("weigh_qty").ok().flatten(),
        deduct_qty: r.try_get("deduct_qty").ok().flatten(),
        settle_qty: r.try_get("settle_qty").ok().flatten(),
        is_weighed: r.try_get("is_weighed").ok().flatten(),
        no_accept_reason: r.try_get("no_accept_reason").ok().flatten(),
        price_before_tax: r.try_get("price_before_tax").ok().flatten(),
        tax_rate_pct: r.try_get("tax_rate_pct").ok().flatten(),
        price_after_tax: r.try_get("price_after_tax").ok().flatten(),
        amount_before_tax: r.try_get("amount_before_tax").ok().flatten(),
        amount_after_tax: r.try_get("amount_after_tax").ok().flatten(),
        supplier_id: r.try_get("supplier_id").ok().flatten(),
        receive_unit: r.try_get("receive_unit").ok().flatten(),
        receiver: r.try_get("receiver").ok().flatten(),
        labor_contract: r.try_get("labor_contract").ok().flatten(),
        use_position: r.try_get("use_position").ok().flatten(),
        is_proxy: r.try_get("is_proxy").ok().flatten(),
        plate_no: r.try_get("plate_no").ok().flatten(),
        receipt_no: r.try_get("receipt_no").ok().flatten(),
        receipt_order_id: r.try_get("receipt_order_id").ok().flatten(),
        remark: r.try_get("remark").ok().flatten(),
        subcontract_period: r.try_get("subcontract_period").ok().flatten(),
        income_price: r.try_get("income_price").ok().flatten(),
        income_amount: r.try_get("income_amount").ok().flatten(),
        std_price: r.try_get("std_price").ok().flatten(),
        std_amount: r.try_get("std_amount").ok().flatten(),
        confirm_status_code: r.try_get("confirm_status_code").ok().flatten(),
        confirmed_by: r.try_get("confirmed_by").ok().flatten(),
        confirmed_at: r.try_get("confirmed_at").ok().flatten(),
        confirm_remark: r.try_get("confirm_remark").ok().flatten(),
        created_at: fmt_ms(created),
        version: r.try_get("version").map_err(db_err)?,
        updated_at: fmt_ms(updated),
        contract: None,
        supplier: None,
    })
}

fn assert_site_confirmable(from: Option<&str>, action: &str) -> DomainResult<&'static str> {
    let target = match action {
        "CONFIRM" => "CONFIRMED",
        "REJECT" => "REJECTED",
        _ => return Err(DomainError::BadRequest("确认动作非法（仅支持 CONFIRM / REJECT）".into())),
    };
    let current = from
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("PENDING");
    if current == target {
        return Err(DomainError::BadRequest(if target == "CONFIRMED" {
            "该现场记录已是「已确认」状态".into()
        } else {
            "该现场记录已是「已驳回」状态".into()
        }));
    }
    let ok = matches!(
        (current, target),
        ("PENDING", "CONFIRMED")
            | ("PENDING", "REJECTED")
            | ("REJECTED", "CONFIRMED")
            | ("CONFIRMED", "REJECTED")
    );
    if !ok {
        return Err(DomainError::BadRequest(format!(
            "现场记录状态「{}」不允许该操作",
            current
        )));
    }
    Ok(target)
}

fn derive_daily_amounts(
    weigh_qty: Option<f64>,
    deduct_qty: Option<f64>,
    settle_qty_in: Option<f64>,
    price_before: Option<f64>,
    tax_pct: Option<f64>,
    price_after_in: Option<f64>,
    amount_before_in: Option<f64>,
    amount_after_in: Option<f64>,
) -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>) {
    let settle_raw = match settle_qty_in {
        Some(q) => Some(q),
        None => weigh_qty.map(|w| w - deduct_qty.unwrap_or(0.0)),
    };
    let settle_qty = round4_opt(settle_raw);
    let derived_after = calc_price_with_tax_opt(price_before, tax_pct);
    let price_after = derived_after.or(price_after_in);
    let amount_after = match (price_after, settle_qty) {
        (Some(pa), Some(q)) => calc_total_with_tax_opt(Some(pa), Some(q), 2),
        _ => amount_after_in,
    };
    let amount_before = match (price_before, settle_qty) {
        (Some(pb), Some(q)) => calc_total_with_tax_opt(Some(pb), Some(q), 2),
        _ => amount_before_in,
    };
    (settle_qty, price_after, amount_before, amount_after)
}

impl LocalStore {
    async fn hydrate_daily_relations(&self, d: &mut DailyReport) -> DomainResult<()> {
        if let Some(cid) = &d.contract_id {
            if let Some(r) = sqlx::query(
                "SELECT id, COALESCE(code, contract_code) AS code, name FROM contracts WHERE id = ? AND deleted = 0",
            )
            .bind(cid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            {
                d.contract = Some(json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                }));
            }
        }
        if let Some(sid) = &d.supplier_id {
            if let Some(r) = sqlx::query("SELECT id, name FROM suppliers WHERE id = ? AND deleted = 0")
                .bind(sid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
            {
                d.supplier = Some(json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                }));
            }
        }
        Ok(())
    }

    async fn hydrate_daily_relations_batch(&self, list: &mut [DailyReport]) -> DomainResult<()> {
        if list.is_empty() {
            return Ok(());
        }
        let mut cids: Vec<String> = Vec::new();
        let mut sids: Vec<String> = Vec::new();
        for d in list.iter() {
            if let Some(cid) = &d.contract_id {
                if !cids.contains(cid) {
                    cids.push(cid.clone());
                }
            }
            if let Some(sid) = &d.supplier_id {
                if !sids.contains(sid) {
                    sids.push(sid.clone());
                }
            }
        }
        let mut contracts: HashMap<String, Value> = HashMap::new();
        for chunk in cids.chunks(500) {
            let mut qb = QueryBuilder::<Sqlite>::new(
                "SELECT id, COALESCE(code, contract_code) AS code, name FROM contracts WHERE deleted = 0 AND id IN (",
            );
            let mut sep = qb.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
            sep.push_unseparated(")");
            let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
            for r in rows {
                let id: String = r.try_get("id").unwrap_or_default();
                contracts.insert(
                    id.clone(),
                    json!({
                        "id": id,
                        "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                        "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    }),
                );
            }
        }
        let mut suppliers: HashMap<String, Value> = HashMap::new();
        for chunk in sids.chunks(500) {
            let mut qb = QueryBuilder::<Sqlite>::new(
                "SELECT id, name FROM suppliers WHERE deleted = 0 AND id IN (",
            );
            let mut sep = qb.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
            sep.push_unseparated(")");
            let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
            for r in rows {
                let id: String = r.try_get("id").unwrap_or_default();
                suppliers.insert(
                    id.clone(),
                    json!({
                        "id": id,
                        "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    }),
                );
            }
        }
        for d in list.iter_mut() {
            if let Some(cid) = &d.contract_id {
                if let Some(c) = contracts.get(cid) {
                    d.contract = Some(c.clone());
                }
            }
            if let Some(sid) = &d.supplier_id {
                if let Some(s) = suppliers.get(sid) {
                    d.supplier = Some(s.clone());
                }
            }
        }
        Ok(())
    }

    pub async fn list_daily_reports(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<DailyReport>, i64)> {
        let page = page.max(1);
        let page_size = page_size.clamp(1, 5000);
        let mut cq = QueryBuilder::<Sqlite>::new(
            "SELECT COUNT(*) FROM daily_reports WHERE deleted = 0 AND project_id = ",
        );
        cq.push_bind(project_id.to_string());
        push_daily_filters(&mut cq, query);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT * FROM daily_reports WHERE deleted = 0 AND project_id = ",
        );
        q.push_bind(project_id.to_string());
        push_daily_filters(&mut q, query);
        q.push(" ORDER BY period_year DESC, period_month DESC, created_at DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut list: Vec<DailyReport> = rows
            .iter()
            .map(row_to_daily_report)
            .collect::<DomainResult<Vec<_>>>()?;
        self.hydrate_daily_relations_batch(&mut list).await?;
        Ok((list, total))
    }

    pub async fn get_daily_report(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Option<DailyReport>> {
        let row = sqlx::query("SELECT * FROM daily_reports WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let mut d = row_to_daily_report(&r)?;
        if let Some(pid) = project_id {
            if d.project_id != pid {
                return Ok(None);
            }
        }
        self.hydrate_daily_relations(&mut d).await?;
        Ok(Some(d))
    }

    pub async fn daily_material_types(&self, category: Option<&str>) -> Vec<Value> {
        self.b2_dict_options("material_type", category)
            .await
            .into_iter()
            .map(|(code, name, ext1)| {
                json!({
                    "value": code,
                    "label": name,
                    "extField1": ext1,
                })
            })
            .collect()
    }

    pub async fn contract_settled_qty(
        &self,
        contract_id: &str,
        project_id: &str,
    ) -> DomainResult<Vec<Value>> {
        if contract_id.trim().is_empty() {
            return Ok(Vec::new());
        }
        let gated = self.require_confirmed_daily().await;
        let sql = if gated {
            "SELECT material_base_id, SUM(settle_qty) AS total_qty FROM daily_reports WHERE deleted = 0 AND project_id = ? AND contract_id = ? AND material_base_id IS NOT NULL AND confirm_status_code = 'CONFIRMED' GROUP BY material_base_id"
        } else {
            "SELECT material_base_id, SUM(settle_qty) AS total_qty FROM daily_reports WHERE deleted = 0 AND project_id = ? AND contract_id = ? AND material_base_id IS NOT NULL GROUP BY material_base_id"
        };
        let rows = sqlx::query(sql)
            .bind(project_id)
            .bind(contract_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                json!({
                    "materialBaseId": r.try_get::<String, _>("material_base_id").unwrap_or_default(),
                    "settleQty": r.try_get::<Option<f64>, _>("total_qty").ok().flatten(),
                })
            })
            .collect())
    }

    pub async fn unconfirmed_summary(
        &self,
        contract_id: &str,
        project_id: &str,
    ) -> DomainResult<Value> {
        if contract_id.trim().is_empty() {
            return Ok(json!({
                "pending": 0,
                "rejected": 0,
                "pendingQty": 0.0,
                "rejectedQty": 0.0,
                "pendingCount": 0,
                "rejectedCount": 0,
                "rows": [],
            }));
        }
        let rows = sqlx::query(
            "SELECT * FROM daily_reports WHERE deleted = 0 AND project_id = ? AND contract_id = ? AND (confirm_status_code IN ('PENDING', 'REJECTED') OR confirm_status_code IS NULL) ORDER BY created_at DESC",
        )
        .bind(project_id)
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let list: Vec<DailyReport> = rows
            .iter()
            .map(row_to_daily_report)
            .collect::<DomainResult<Vec<_>>>()?;
        let mut pending = 0i64;
        let mut rejected = 0i64;
        let mut pending_qty = 0.0f64;
        let mut rejected_qty = 0.0f64;
        for d in &list {
            let st = d.confirm_status_code.as_deref().unwrap_or("PENDING");
            if st == "REJECTED" {
                rejected += 1;
                rejected_qty += d.settle_qty.unwrap_or(0.0);
            } else {
                pending += 1;
                pending_qty += d.settle_qty.unwrap_or(0.0);
            }
        }
        Ok(json!({
            "pending": pending,
            "rejected": rejected,
            "pendingQty": cms_calc::calc_round4(Some(pending_qty)),
            "rejectedQty": cms_calc::calc_round4(Some(rejected_qty)),
            "pendingCount": pending,
            "rejectedCount": rejected,
            "rows": list,
        }))
    }

    pub async fn create_daily_report(
        &self,
        data: &Value,
        project_id: &str,
    ) -> DomainResult<DailyReport> {
        let contract_id = opt_str(data, "contractId").filter(|s| !s.is_empty());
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
                return Err(DomainError::BadRequest("关联的合同不存在或不属于当前项目".into()));
            }
        }
        self.assert_contract_writable(contract_id.as_deref(), "新增日报")
            .await?;

        let material_base_id = opt_str(data, "materialBaseId").filter(|s| !s.is_empty());
        let mut is_asset = opt_str(data, "isAsset");
        let mut is_safety = opt_str(data, "isSafetyMaterial");
        let mut material_name = opt_str(data, "materialName");
        let mut spec = opt_str(data, "spec");
        let mut unit = opt_str(data, "unit");

        if let Some(ref mbid) = material_base_id {
            if let Some(mb) = sqlx::query(
                "SELECT name, spec, unit, is_asset, is_safety_material FROM material_bases WHERE id = ? AND deleted = 0",
            )
            .bind(mbid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            {
                let ia: i64 = mb.try_get("is_asset").unwrap_or(0);
                let isf: i64 = mb.try_get("is_safety_material").unwrap_or(0);
                is_asset = Some(if ia != 0 { "Y".into() } else { "N".into() });
                is_safety = Some(if isf != 0 { "Y".into() } else { "N".into() });
                if material_name.is_none() {
                    material_name = mb.try_get("name").ok().flatten();
                }
                if spec.is_none() {
                    spec = mb.try_get("spec").ok().flatten();
                }
                if unit.is_none() {
                    unit = mb.try_get("unit").ok().flatten();
                }
            }
        }

        let weigh_qty = json_num(data.get("weighQty"));
        let deduct_qty = json_num(data.get("deductQty"));
        let settle_qty_in = json_num(data.get("settleQty"));
        let price_before = json_num(data.get("priceBeforeTax"));
        let tax_pct = json_num(data.get("taxRatePct"));
        let price_after_in = json_num(data.get("priceAfterTax"));
        let amount_before_in = json_num(data.get("amountBeforeTax"));
        let amount_after_in = json_num(data.get("amountAfterTax"));

        let (settle_qty, price_after, amount_before, amount_after) = derive_daily_amounts(
            weigh_qty,
            deduct_qty,
            settle_qty_in,
            price_before,
            tax_pct,
            price_after_in,
            amount_before_in,
            amount_after_in,
        );

        let entry_date = normalize_date_str(data.get("entryDate"));
        let exit_date = normalize_date_str(data.get("exitDate"));
        let mut period_year = json_i64(data.get("periodYear"));
        let mut period_month = json_i64(data.get("periodMonth"));
        if period_year.is_none() || period_month.is_none() {
            if let Some(d) = entry_date.as_deref().and_then(parse_date_ymd) {
                period_year.get_or_insert(d.year() as i64);
                period_month.get_or_insert(d.month() as i64);
            }
        }

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO daily_reports (
                id, project_id, material_base_id, period_year, period_month, entry_date, exit_date,
                contract_id, is_asset, is_safety_material, asset_supervision, department, personnel,
                asset_status, source_code, material_category, material_type, material_name, steel_brand,
                steel_count, spec, unit, weigh_qty, deduct_qty, settle_qty, is_weighed, no_accept_reason,
                price_before_tax, tax_rate_pct, price_after_tax, amount_before_tax, amount_after_tax,
                supplier_id, receive_unit, receiver, labor_contract, use_position, is_proxy, plate_no,
                receipt_no, receipt_order_id, remark, subcontract_period, income_price, income_amount,
                std_price, std_amount, confirm_status_code, version, synced, deleted, created_at, updated_at
             ) VALUES (
                ?, ?, ?, ?, ?, ?, ?,
                ?, ?, ?, ?, ?, ?,
                ?, ?, ?, ?, ?, ?,
                ?, ?, ?, ?, ?, ?, ?, ?,
                ?, ?, ?, ?, ?,
                ?, ?, ?, ?, ?, ?, ?,
                ?, ?, ?, ?, ?, ?,
                ?, ?, 'PENDING', 0, 0, 0, ?, ?
             )",
        )
        .bind(&id)
        .bind(project_id)
        .bind(&material_base_id)
        .bind(period_year)
        .bind(period_month)
        .bind(&entry_date)
        .bind(&exit_date)
        .bind(&contract_id)
        .bind(&is_asset)
        .bind(&is_safety)
        .bind(opt_str(data, "assetSupervision"))
        .bind(opt_str(data, "department"))
        .bind(opt_str(data, "personnel"))
        .bind(opt_str(data, "assetStatus"))
        .bind(opt_str(data, "sourceCode"))
        .bind(opt_str(data, "materialCategory"))
        .bind(opt_str(data, "materialType"))
        .bind(&material_name)
        .bind(opt_str(data, "steelBrand"))
        .bind(json_i64(data.get("steelCount")))
        .bind(&spec)
        .bind(&unit)
        .bind(weigh_qty)
        .bind(deduct_qty)
        .bind(settle_qty)
        .bind(opt_str(data, "isWeighed"))
        .bind(opt_str(data, "noAcceptReason"))
        .bind(price_before)
        .bind(tax_pct)
        .bind(price_after)
        .bind(amount_before)
        .bind(amount_after)
        .bind(opt_str(data, "supplierId"))
        .bind(opt_str(data, "receiveUnit"))
        .bind(opt_str(data, "receiver"))
        .bind(opt_str(data, "laborContract"))
        .bind(opt_str(data, "usePosition"))
        .bind(opt_str(data, "isProxy"))
        .bind(opt_str(data, "plateNo"))
        .bind(opt_str(data, "receiptNo"))
        .bind(opt_str(data, "receiptOrderId"))
        .bind(opt_str(data, "remark"))
        .bind(opt_str(data, "subcontractPeriod"))
        .bind(json_num(data.get("incomePrice")))
        .bind(json_num(data.get("incomeAmount")))
        .bind(json_num(data.get("stdPrice")))
        .bind(json_num(data.get("stdAmount")))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_daily_report(&id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("创建日报后读取失败".into()))
    }

    pub async fn update_daily_report(
        &self,
        id: &str,
        data: &Value,
        project_id: &str,
        strict_version: bool,
    ) -> DomainResult<DailyReport> {
        let Some(before) = self.get_daily_report(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("日报不存在".into()));
        };
        self.assert_contract_writable(before.contract_id.as_deref(), "修改日报")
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
                    return Err(DomainError::BadRequest("关联的合同不存在或不属于当前项目".into()));
                }
                self.assert_contract_writable(Some(c), "修改日报").await?;
            }
            cid
        } else {
            before.contract_id.clone()
        };

        if let Some(v) = data.get("version") {
            let provided = v.as_i64().ok_or_else(|| {
                DomainError::Conflict("缺少或非法的 version 字段（乐观锁），请刷新后重试".into())
            })?;
            if provided != before.version {
                return Err(DomainError::Conflict(
                    "数据已被其他用户修改，请刷新后重试".into(),
                ));
            }
        } else if strict_version {
            return Err(DomainError::Conflict(
                "缺少 version 字段（乐观锁），请刷新后重试".into(),
            ));
        }

        let weigh_qty = if data.get("weighQty").is_some() {
            json_num(data.get("weighQty"))
        } else {
            before.weigh_qty
        };
        let deduct_qty = if data.get("deductQty").is_some() {
            json_num(data.get("deductQty"))
        } else {
            before.deduct_qty
        };
        let settle_qty_in = if data.get("settleQty").is_some() {
            json_num(data.get("settleQty"))
        } else if data.get("weighQty").is_some() || data.get("deductQty").is_some() {
            None
        } else {
            before.settle_qty
        };
        let price_before = if data.get("priceBeforeTax").is_some() {
            json_num(data.get("priceBeforeTax"))
        } else {
            before.price_before_tax
        };
        let tax_pct = if data.get("taxRatePct").is_some() {
            json_num(data.get("taxRatePct"))
        } else {
            before.tax_rate_pct
        };
        let price_after_in = if data.get("priceAfterTax").is_some() {
            json_num(data.get("priceAfterTax"))
        } else {
            before.price_after_tax
        };

        let (settle_qty, price_after, amount_before, amount_after) = derive_daily_amounts(
            weigh_qty,
            deduct_qty,
            settle_qty_in,
            price_before,
            tax_pct,
            price_after_in,
            before.amount_before_tax,
            before.amount_after_tax,
        );

        let entry_date = if data.get("entryDate").is_some() {
            normalize_date_str(data.get("entryDate"))
        } else {
            before.entry_date
        };
        let exit_date = if data.get("exitDate").is_some() {
            normalize_date_str(data.get("exitDate"))
        } else {
            before.exit_date
        };
        let pick_str = |key: &str, old: Option<String>| -> Option<String> {
            if data.get(key).is_some() {
                opt_str(data, key)
            } else {
                old
            }
        };

        let res = sqlx::query(
            "UPDATE daily_reports SET
                material_base_id = ?, period_year = ?, period_month = ?, entry_date = ?, exit_date = ?,
                contract_id = ?, is_asset = ?, is_safety_material = ?, asset_supervision = ?,
                department = ?, personnel = ?, asset_status = ?, source_code = ?,
                material_category = ?, material_type = ?, material_name = ?,
                steel_brand = ?, steel_count = ?, spec = ?, unit = ?,
                weigh_qty = ?, deduct_qty = ?, settle_qty = ?, is_weighed = ?, no_accept_reason = ?,
                price_before_tax = ?, tax_rate_pct = ?, price_after_tax = ?, amount_before_tax = ?, amount_after_tax = ?,
                supplier_id = ?, receive_unit = ?, receiver = ?, labor_contract = ?, use_position = ?,
                is_proxy = ?, plate_no = ?, receipt_no = ?, remark = ?, subcontract_period = ?,
                income_price = ?, income_amount = ?, std_price = ?, std_amount = ?,
                version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND version = ?",
        )
        .bind(pick_str("materialBaseId", before.material_base_id))
        .bind(if data.get("periodYear").is_some() { json_i64(data.get("periodYear")) } else { before.period_year })
        .bind(if data.get("periodMonth").is_some() { json_i64(data.get("periodMonth")) } else { before.period_month })
        .bind(&entry_date)
        .bind(&exit_date)
        .bind(&new_contract_id)
        .bind(pick_str("isAsset", before.is_asset))
        .bind(pick_str("isSafetyMaterial", before.is_safety_material))
        .bind(pick_str("assetSupervision", before.asset_supervision))
        .bind(pick_str("department", before.department))
        .bind(pick_str("personnel", before.personnel))
        .bind(pick_str("assetStatus", before.asset_status))
        .bind(pick_str("sourceCode", before.source_code))
        .bind(pick_str("materialCategory", before.material_category))
        .bind(pick_str("materialType", before.material_type))
        .bind(pick_str("materialName", before.material_name))
        .bind(pick_str("steelBrand", before.steel_brand))
        .bind(if data.get("steelCount").is_some() { json_i64(data.get("steelCount")) } else { before.steel_count })
        .bind(pick_str("spec", before.spec))
        .bind(pick_str("unit", before.unit))
        .bind(weigh_qty)
        .bind(deduct_qty)
        .bind(settle_qty)
        .bind(pick_str("isWeighed", before.is_weighed))
        .bind(pick_str("noAcceptReason", before.no_accept_reason))
        .bind(price_before)
        .bind(tax_pct)
        .bind(price_after)
        .bind(amount_before)
        .bind(amount_after)
        .bind(pick_str("supplierId", before.supplier_id))
        .bind(pick_str("receiveUnit", before.receive_unit))
        .bind(pick_str("receiver", before.receiver))
        .bind(pick_str("laborContract", before.labor_contract))
        .bind(pick_str("usePosition", before.use_position))
        .bind(pick_str("isProxy", before.is_proxy))
        .bind(pick_str("plateNo", before.plate_no))
        .bind(pick_str("receiptNo", before.receipt_no))
        .bind(pick_str("remark", before.remark))
        .bind(pick_str("subcontractPeriod", before.subcontract_period))
        .bind(if data.get("incomePrice").is_some() { json_num(data.get("incomePrice")) } else { before.income_price })
        .bind(if data.get("incomeAmount").is_some() { json_num(data.get("incomeAmount")) } else { before.income_amount })
        .bind(if data.get("stdPrice").is_some() { json_num(data.get("stdPrice")) } else { before.std_price })
        .bind(if data.get("stdAmount").is_some() { json_num(data.get("stdAmount")) } else { before.std_amount })
        .bind(now_ms())
        .bind(id)
        .bind(before.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict(
                "数据已被其他用户修改，请刷新后重试".into(),
            ));
        }
        self.get_daily_report(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("更新日报后读取失败".into()))
    }

    pub async fn confirm_daily_reports(
        &self,
        single_id: Option<&str>,
        ids: &[String],
        action: &str,
        project_id: &str,
        operator_name: Option<&str>,
        remark: Option<&str>,
    ) -> DomainResult<Value> {
        if let Some(id) = single_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let Some(row) = self.get_daily_report(id, Some(project_id)).await? else {
                return Err(DomainError::NotFound("日报不存在".into()));
            };
            self.assert_contract_writable(row.contract_id.as_deref(), "确认/驳回现场记录")
                .await?;
            let target = assert_site_confirmable(row.confirm_status_code.as_deref(), action)?;
            let now = now_ms();
            let now_str = fmt_ms(now);
            let final_remark = remark.map(|s| s.to_string()).or(row.confirm_remark);
            sqlx::query(
                "UPDATE daily_reports SET confirm_status_code = ?, confirmed_by = ?, confirmed_at = ?, confirm_remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
            )
            .bind(target)
            .bind(operator_name)
            .bind(&now_str)
            .bind(&final_remark)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            let updated = self.get_daily_report(id, Some(project_id)).await?;
            return Ok(serde_json::to_value(updated).map_err(|e| DomainError::Internal(e.to_string()))?);
        }

        let unique_ids: Vec<String> = {
            let mut seen = HashSet::new();
            ids.iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && seen.insert(s.clone()))
                .collect()
        };
        if unique_ids.is_empty() {
            return Err(DomainError::BadRequest("请先选择要操作的现场记录".into()));
        }

        let mut rows = Vec::with_capacity(unique_ids.len());
        for id in &unique_ids {
            let Some(r) = self.get_daily_report(id, Some(project_id)).await? else {
                return Err(DomainError::BadRequest("部分现场记录不存在或不属于当前项目".into()));
            };
            rows.push(r);
        }
        let mut checked_contracts = HashSet::new();
        for r in &rows {
            if let Some(ref cid) = r.contract_id {
                if checked_contracts.insert(cid.clone()) {
                    self.assert_contract_writable(Some(cid), "确认/驳回现场记录")
                        .await?;
                }
            }
        }
        let mut targets = Vec::with_capacity(rows.len());
        for r in &rows {
            targets.push(assert_site_confirmable(r.confirm_status_code.as_deref(), action)?);
        }
        let now = now_ms();
        let now_str = fmt_ms(now);
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for (r, target) in rows.iter().zip(targets.iter()) {
            let final_remark = remark.map(|s| s.to_string()).or_else(|| r.confirm_remark.clone());
            sqlx::query(
                "UPDATE daily_reports SET confirm_status_code = ?, confirmed_by = ?, confirmed_at = ?, confirm_remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
            )
            .bind(*target)
            .bind(operator_name)
            .bind(&now_str)
            .bind(&final_remark)
            .bind(now)
            .bind(&r.id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(json!({
            "updated": rows.len(),
            "count": rows.len(),
            "statusCode": targets[0],
        }))
    }

    pub async fn delete_daily_report(&self, id: &str, project_id: &str) -> DomainResult<bool> {
        let Some(row) = self.get_daily_report(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("日报不存在".into()));
        };
        self.assert_contract_writable(row.contract_id.as_deref(), "删除日报")
            .await?;
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE daily_reports SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn export_daily_reports_xlsx(&self, project_id: &str) -> DomainResult<Vec<u8>> {
        let (list, _) = self
            .list_daily_reports(project_id, &HashMap::new(), 1, 5000)
            .await?;
        let headers = [
            "账期/年",
            "账期/月",
            "进场日期",
            "出场日期",
            "物资名称",
            "规格型号",
            "计量单位",
            "过磅数量/t",
            "扣重/t",
            "结算数量",
            "单价/元（税前）",
            "税率",
            "单价/元（税后）",
            "金额/元（税前）",
            "金额/元（税后）",
            "供应单位",
            "领用单位",
            "领料人",
            "收领单编号",
            "现场确认状态",
        ];
        let mut rows = Vec::with_capacity(list.len());
        let opt_f = |v: Option<f64>| v.map(|n| n.to_string()).unwrap_or_default();
        let opt_s = |v: &Option<String>| v.clone().unwrap_or_default();
        for d in &list {
            let sup_name = d
                .supplier
                .as_ref()
                .and_then(|s| s.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            rows.push(vec![
                d.period_year.map(|v| v.to_string()).unwrap_or_default(),
                d.period_month.map(|v| v.to_string()).unwrap_or_default(),
                d.entry_date.as_deref().and_then(parse_date_ymd).map(format_ymd).unwrap_or_default(),
                d.exit_date.as_deref().and_then(parse_date_ymd).map(format_ymd).unwrap_or_default(),
                opt_s(&d.material_name),
                opt_s(&d.spec),
                opt_s(&d.unit),
                opt_f(d.weigh_qty),
                opt_f(d.deduct_qty),
                opt_f(d.settle_qty),
                opt_f(d.price_before_tax),
                opt_f(d.tax_rate_pct),
                opt_f(d.price_after_tax),
                opt_f(d.amount_before_tax),
                opt_f(d.amount_after_tax),
                sup_name,
                opt_s(&d.receive_unit),
                opt_s(&d.receiver),
                opt_s(&d.receipt_no),
                opt_s(&d.confirm_status_code),
            ]);
        }
        ooxml::write_xlsx("物资进出场台账", &headers, &rows).map_err(DomainError::Internal)
    }

    pub async fn import_daily_reports(
        &self,
        bytes: &[u8],
        file_name: &str,
        project_id: &str,
        validate_only: bool,
    ) -> DomainResult<Value> {
        let rows = ooxml::read_xlsx_or_csv(bytes, file_name).map_err(DomainError::BadRequest)?;
        if rows.is_empty() {
            return Ok(json!({ "total": 0, "created": 0, "updated": 0, "errors": [], "valid": true }));
        }
        // Detect header row (may be row 0 or row 2 in exported files)
        let header_idx = rows
            .iter()
            .position(|r| r.iter().any(|c| c.trim() == "物资名称" || c.trim() == "进场日期"))
            .unwrap_or(0);
        let headers = &rows[header_idx];
        let col_idx = |names: &[&str]| {
            names
                .iter()
                .find_map(|n| headers.iter().position(|h| h.trim() == *n))
        };
        let idx_year = col_idx(&["账期/年"]);
        let idx_month = col_idx(&["账期/月"]);
        let idx_entry = col_idx(&["进场日期"]);
        let idx_exit = col_idx(&["出场日期"]);
        let idx_contract = col_idx(&["合同编号"]);
        let idx_sup = col_idx(&["供应单位"]);
        let idx_mname = col_idx(&["物资名称"]);
        let idx_spec = col_idx(&["规格型号"]);
        let idx_unit = col_idx(&["计量单位"]);
        let idx_weigh = col_idx(&["过磅数量/t"]);
        let idx_deduct = col_idx(&["扣重/t"]);
        let idx_settle = col_idx(&["结算数量"]);
        let idx_pb = col_idx(&["单价/元(税前)", "单价/元（税前）"]);
        let idx_tax = col_idx(&["税率"]);
        let idx_pa = col_idx(&["单价/元(税后)", "单价/元（税后）"]);
        let idx_recv_unit = col_idx(&["领用单位"]);
        let idx_receiver = col_idx(&["领料人"]);
        let idx_receipt_no = col_idx(&["收领单编号"]);
        let idx_remark = col_idx(&["备注"]);

        let mut plans = Vec::new();
        let mut errors = Vec::new();
        let mut total = 0usize;

        for (ri, r) in rows.iter().enumerate().skip(header_idx + 1) {
            // Skip totals row
            if r.first().map(|s| s.trim()) == Some("汇总") {
                continue;
            }
            total += 1;
            let row_no = ri + 1;
            let cell = |idx: Option<usize>| -> String {
                idx.and_then(|i| r.get(i))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default()
            };
            let contract_code = cell(idx_contract);
            let mut contract_id: Option<String> = None;
            if !contract_code.is_empty() {
                let cr = sqlx::query(
                    "SELECT id, archived_at FROM contracts WHERE project_id = ? AND COALESCE(code, contract_code) = ? AND deleted = 0 LIMIT 1",
                )
                .bind(project_id)
                .bind(&contract_code)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let Some(c) = cr else {
                    errors.push(json!({ "row": row_no, "field": "合同编号", "message": format!("合同台账中不存在合同编号「{}」", contract_code) }));
                    continue;
                };
                if c.try_get::<Option<String>, _>("archived_at")
                    .ok()
                    .flatten()
                    .as_deref()
                    .map(|s| !s.is_empty())
                    .unwrap_or(false)
                {
                    errors.push(json!({ "row": row_no, "field": "合同编号", "message": "该合同已归档，不能导入日报行" }));
                    continue;
                }
                contract_id = Some(c.try_get("id").unwrap_or_default());
            }

            let sup_name = cell(idx_sup);
            let mut supplier_id: Option<String> = None;
            if !sup_name.is_empty() {
                let sr = sqlx::query("SELECT id FROM suppliers WHERE name = ? AND deleted = 0 LIMIT 1")
                    .bind(&sup_name)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(db_err)?;
                let Some(s) = sr else {
                    errors.push(json!({ "row": row_no, "field": "供应单位", "message": format!("供应商库中不存在「{}」", sup_name) }));
                    continue;
                };
                supplier_id = Some(s.try_get("id").unwrap_or_default());
            }

            let mname = cell(idx_mname);
            let mspec = cell(idx_spec);
            let mut mb_id: Option<String> = None;
            if !mname.is_empty() && !mspec.is_empty() {
                let mbr: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM material_bases WHERE name = ? AND spec = ? AND deleted = 0 LIMIT 1",
                )
                .bind(&mname)
                .bind(&mspec)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                if mbr.is_none() {
                    errors.push(json!({ "row": row_no, "field": "物资名称", "message": format!("物资基础库中不存在「{} / {}」", mname, mspec) }));
                    continue;
                }
                mb_id = mbr;
            }

            let entry_s = cell(idx_entry);
            let exit_s = cell(idx_exit);
            let unit_s = cell(idx_unit);
            let recv_unit_s = cell(idx_recv_unit);
            let receiver_s = cell(idx_receiver);
            let receipt_no_s = cell(idx_receipt_no);
            let remark_s = cell(idx_remark);
            let opt_val = |s: String| if s.is_empty() { Value::Null } else { Value::String(s) };
            plans.push(json!({
                "periodYear": cell(idx_year).parse::<i64>().ok(),
                "periodMonth": cell(idx_month).parse::<i64>().ok(),
                "entryDate": opt_val(entry_s),
                "exitDate": opt_val(exit_s),
                "contractId": contract_id,
                "supplierId": supplier_id,
                "materialBaseId": mb_id,
                "materialName": opt_val(mname),
                "spec": opt_val(mspec),
                "unit": opt_val(unit_s),
                "weighQty": cms_calc::calc_num(&cell(idx_weigh)),
                "deductQty": cms_calc::calc_num(&cell(idx_deduct)),
                "settleQty": cms_calc::calc_num(&cell(idx_settle)),
                "priceBeforeTax": cms_calc::calc_num(&cell(idx_pb)),
                "taxRatePct": cms_calc::calc_num(&cell(idx_tax)),
                "priceAfterTax": cms_calc::calc_num(&cell(idx_pa)),
                "receiveUnit": opt_val(recv_unit_s),
                "receiver": opt_val(receiver_s),
                "receiptNo": opt_val(receipt_no_s),
                "remark": opt_val(remark_s),
            }));
        }

        if validate_only {
            return Ok(json!({
                "total": total,
                "created": if errors.is_empty() { plans.len() } else { 0 },
                "updated": 0,
                "errors": errors,
                "valid": errors.is_empty(),
            }));
        }
        if !errors.is_empty() {
            return Err(DomainError::BadRequest(
                errors
                    .iter()
                    .filter_map(|e| e.get("message").and_then(|v| v.as_str()))
                    .collect::<Vec<_>>()
                    .join("；"),
            ));
        }
        for p in &plans {
            self.create_daily_report(p, project_id).await?;
        }
        Ok(json!({
            "created": plans.len(),
            "errors": [],
        }))
    }
}

fn push_daily_filters(q: &mut QueryBuilder<'_, Sqlite>, query: &HashMap<String, String>) {
    if let Some(y) = query.get("periodYear").and_then(|s| s.trim().parse::<i64>().ok()) {
        q.push(" AND period_year = ");
        q.push_bind(y);
    }
    if let Some(m) = query.get("periodMonth").and_then(|s| s.trim().parse::<i64>().ok()) {
        q.push(" AND period_month = ");
        q.push_bind(m);
    }
    if let Some(v) = query.get("contractId").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND contract_id = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("supplierId").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND supplier_id = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("materialCategory").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND material_category = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("materialType").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND material_type = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("assetStatus").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND asset_status = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("sourceCode").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND source_code = ");
        q.push_bind(v.to_string());
    }
    if let Some(st) = query.get("confirmStatusCode").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if st == "PENDING" {
            q.push(" AND (confirm_status_code IS NULL OR confirm_status_code = 'PENDING')");
        } else {
            q.push(" AND confirm_status_code = ");
            q.push_bind(st.to_string());
        }
    }
    if let Some(kw) = query.get("keyword").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (material_name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR receipt_no LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR plate_no LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
    if let Some(sd) = query.get("startDate").and_then(|s| parse_date_ymd(s)) {
        q.push(" AND substr(entry_date, 1, 10) >= ");
        q.push_bind(format_ymd(sd));
    }
    if let Some(ed) = query.get("endDate").and_then(|s| parse_date_ymd(s)) {
        q.push(" AND substr(entry_date, 1, 10) <= ");
        q.push_bind(format_ymd(ed));
    }
}

impl DailyReportRepo for LocalStore {
    async fn list(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<DailyReport>, i64)> {
        let mut q = HashMap::new();
        if let Some(c) = contract_id {
            q.insert("contractId".into(), c.to_string());
        }
        if let Some(k) = keyword {
            q.insert("keyword".into(), k.to_string());
        }
        self.list_daily_reports(project_id, &q, page, page_size).await
    }

    async fn get(&self, project_id: &str, id: &str) -> DomainResult<Option<DailyReport>> {
        self.get_daily_report(id, Some(project_id)).await
    }
}
