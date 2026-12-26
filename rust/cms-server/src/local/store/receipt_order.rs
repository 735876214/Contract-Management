//! 本地收领单存取、自动推送总日报、资产台账自动入账与往来方选项。

use super::migrations_batch2::*;
use super::*;
use chrono::Local;
use serde_json::json;
use std::collections::{HashMap, HashSet};

pub(crate) fn row_to_receipt_detail(r: &SqliteRow) -> DomainResult<ReceiptOrderDetail> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(ReceiptOrderDetail {
        id: r.try_get("id").map_err(db_err)?,
        order_id: r.try_get("order_id").map_err(db_err)?,
        material_id: r.try_get("material_id").ok().flatten(),
        category_level1: r.try_get("category_level1").ok().flatten(),
        category_level2: r.try_get("category_level2").ok().flatten(),
        material_name: r.try_get("material_name").ok().flatten(),
        spec_model: r.try_get("spec_model").ok().flatten(),
        unit: r.try_get("unit").ok().flatten(),
        contract_qty: r.try_get("contract_qty").ok().flatten(),
        delivery_qty: r.try_get("delivery_qty").ok().flatten(),
        received_qty: r.try_get("received_qty").ok().flatten(),
        price_before_tax: r.try_get("price_before_tax").ok().flatten(),
        tax_rate_pct: r.try_get("tax_rate_pct").ok().flatten(),
        price_with_tax: r.try_get("price_with_tax").ok().flatten(),
        total_price: r.try_get("total_price").ok().flatten(),
        usage_part: r.try_get("usage_part").ok().flatten(),
        custodian: r.try_get("custodian").ok().flatten(),
        brand: r.try_get("brand").ok().flatten(),
        remark: r.try_get("remark").ok().flatten(),
        is_agent_purchase: r.try_get("is_agent_purchase").ok().flatten(),
        sort_order: r.try_get("sort_order").unwrap_or(0),
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
    })
}

pub(crate) fn row_to_receipt_order(r: &SqliteRow) -> DomainResult<ReceiptOrder> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(ReceiptOrder {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        order_no: r.try_get("order_no").map_err(db_err)?,
        supplier_id: r.try_get("supplier_id").ok().flatten(),
        supplier_name: r.try_get("supplier_name").ok().flatten(),
        supplier_type: r.try_get("supplier_type").ok().flatten(),
        supply_unit_id: r.try_get("supply_unit_id").ok().flatten(),
        receiving_unit_id: r.try_get("receiving_unit_id").ok().flatten(),
        receiving_unit_name: r.try_get("receiving_unit_name").ok().flatten(),
        receiving_unit_type: r.try_get("receiving_unit_type").ok().flatten(),
        subcontract_id: r.try_get("subcontract_id").ok().flatten(),
        subcontract_name: r.try_get("subcontract_name").ok().flatten(),
        supply_subcontract_id: r.try_get("supply_subcontract_id").ok().flatten(),
        supply_subcontract_name: r.try_get("supply_subcontract_name").ok().flatten(),
        subcontractor_id: r.try_get("subcontractor_id").ok().flatten(),
        is_asset_flag: r.try_get("is_asset_flag").ok().flatten(),
        order_date: r.try_get("order_date").ok().flatten(),
        receiver: r.try_get("receiver").ok().flatten(),
        material_contract_id: r.try_get("material_contract_id").ok().flatten(),
        material_contract_no: r.try_get("material_contract_no").ok().flatten(),
        settlement_id: r.try_get("settlement_id").ok().flatten(),
        status: r.try_get("status").unwrap_or_else(|_| "SAVED".into()),
        scan_url: r.try_get("scan_url").ok().flatten(),
        scan_file_name: r.try_get("scan_file_name").ok().flatten(),
        pushed_at: r.try_get("pushed_at").ok().flatten(),
        remark: r.try_get("remark").ok().flatten(),
        created_by: r.try_get("created_by").ok().flatten(),
        created_at: fmt_ms(created),
        version: r.try_get("version").map_err(db_err)?,
        updated_at: fmt_ms(updated),
        supplier: None,
        material_contract: None,
        subcontract: None,
        settlement: None,
        details: None,
    })
}

fn storage_key_from_url(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(rest) = t.strip_prefix("/api/files/") {
        return Some(rest.trim_start_matches('/').to_string());
    }
    Some(t.trim_start_matches('/').to_string())
}

#[derive(Debug, Clone)]
struct NormalizedDetail {
    material_id: Option<String>,
    category_level1: Option<String>,
    category_level2: Option<String>,
    material_name: Option<String>,
    spec_model: Option<String>,
    unit: Option<String>,
    contract_qty: Option<f64>,
    delivery_qty: Option<f64>,
    received_qty: Option<f64>,
    price_before_tax: Option<f64>,
    tax_rate_pct: Option<f64>,
    price_with_tax: Option<f64>,
    total_price: Option<f64>,
    usage_part: Option<String>,
    custodian: Option<String>,
    brand: Option<String>,
    remark: Option<String>,
    is_agent_purchase: Option<String>,
    sort_order: i64,
}

fn normalize_receipt_detail(d: &Value, index: usize) -> NormalizedDetail {
    let contract_qty = json_num(d.get("contractQty"));
    let delivery_qty = json_num(d.get("deliveryQty"));
    let received_qty = json_num(d.get("receivedQty"));
    let price_before = json_num(d.get("priceBeforeTax"));
    let tax_pct = json_num(d.get("taxRatePct"));
    let price_with_tax = calc_price_with_tax_opt(price_before, tax_pct);
    let total_price = calc_total_with_tax_opt(price_with_tax, received_qty, 2);
    NormalizedDetail {
        material_id: opt_str(d, "materialId").filter(|s| !s.is_empty()),
        category_level1: opt_str(d, "categoryLevel1"),
        category_level2: opt_str(d, "categoryLevel2"),
        material_name: opt_str(d, "materialName"),
        spec_model: opt_str(d, "specModel"),
        unit: opt_str(d, "unit"),
        contract_qty,
        delivery_qty,
        received_qty,
        price_before_tax: price_before,
        tax_rate_pct: tax_pct,
        price_with_tax,
        total_price,
        usage_part: opt_str(d, "usagePart"),
        custodian: opt_str(d, "custodian"),
        brand: opt_str(d, "brand"),
        remark: opt_str(d, "remark"),
        is_agent_purchase: opt_str(d, "isAgentPurchase"),
        sort_order: (index + 1) as i64,
    }
}

impl LocalStore {
    async fn hydrate_receipt_relations(&self, o: &mut ReceiptOrder, with_details: bool) -> DomainResult<()> {
        if let Some(sid) = &o.supplier_id {
            if let Some(r) = sqlx::query("SELECT id, name FROM suppliers WHERE id = ? AND deleted = 0")
                .bind(sid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
            {
                o.supplier = Some(json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                }));
            }
        }
        if let Some(mcid) = &o.material_contract_id {
            if let Some(r) = sqlx::query(
                "SELECT id, COALESCE(code, contract_code) AS code, name FROM contracts WHERE id = ? AND deleted = 0",
            )
            .bind(mcid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            {
                o.material_contract = Some(json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                }));
            }
        }
        if with_details {
            if let Some(scid) = &o.subcontract_id {
                if let Some(r) = sqlx::query(
                    "SELECT id, COALESCE(code, contract_code) AS code, name FROM contracts WHERE id = ? AND deleted = 0",
                )
                .bind(scid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
                {
                    o.subcontract = Some(json!({
                        "id": r.try_get::<String, _>("id").unwrap_or_default(),
                        "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                        "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    }));
                }
            }
        }
        if let Some(stid) = &o.settlement_id {
            if let Some(r) = sqlx::query(
                "SELECT id, code, settle_date FROM settlements WHERE id = ? AND deleted = 0",
            )
            .bind(stid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            {
                o.settlement = Some(json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                    "settleDate": r.try_get::<Option<String>, _>("settle_date").ok().flatten(),
                }));
            }
        }
        if with_details {
            let drows = sqlx::query(
                "SELECT * FROM receipt_order_details WHERE order_id = ? ORDER BY sort_order ASC, created_at ASC",
            )
            .bind(&o.id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
            let details = drows
                .iter()
                .map(row_to_receipt_detail)
                .collect::<DomainResult<Vec<_>>>()?;
            o.details = Some(details);
        }
        Ok(())
    }

    pub async fn list_receipt_orders(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<ReceiptOrder>, i64)> {
        let mut cq = QueryBuilder::<Sqlite>::new(
            "SELECT COUNT(*) FROM receipt_orders WHERE deleted = 0 AND project_id = ",
        );
        cq.push_bind(project_id.to_string());
        push_receipt_filters(&mut cq, query);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT * FROM receipt_orders WHERE deleted = 0 AND project_id = ",
        );
        q.push_bind(project_id.to_string());
        push_receipt_filters(&mut q, query);
        q.push(" ORDER BY order_date DESC, created_at DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut list = rows
            .iter()
            .map(row_to_receipt_order)
            .collect::<DomainResult<Vec<_>>>()?;
        for o in &mut list {
            self.hydrate_receipt_relations(o, false).await?;
        }
        Ok((list, total))
    }

    pub async fn get_receipt_order(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Option<ReceiptOrder>> {
        let row = sqlx::query("SELECT * FROM receipt_orders WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let mut o = row_to_receipt_order(&r)?;
        if let Some(pid) = project_id {
            if o.project_id != pid {
                return Ok(None);
            }
        }
        self.hydrate_receipt_relations(&mut o, true).await?;
        Ok(Some(o))
    }

    pub async fn next_receipt_order_no(&self, project_id: &str) -> DomainResult<Value> {
        let now = Local::now();
        let stamp = format!(
            "{:02}{:02}{:02}",
            now.year() % 100,
            now.month(),
            now.day()
        );
        let seq = if project_id.len() >= 2 {
            &project_id[project_id.len() - 2..]
        } else {
            "00"
        };
        for _ in 0..20 {
            let rnd = &Uuid::new_v4().simple().to_string()[..6];
            let order_no = format!("SO{}{}{}", stamp, seq, rnd);
            let dup: Option<String> = sqlx::query_scalar(
                "SELECT id FROM receipt_orders WHERE project_id = ? AND order_no = ? AND deleted = 0 LIMIT 1",
            )
            .bind(project_id)
            .bind(&order_no)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if dup.is_none() {
                return Ok(json!({ "orderNo": order_no }));
            }
        }
        Err(DomainError::BadRequest("收领单编号生成失败，请重试".into()))
    }

    pub async fn load_receipt_contract_materials(
        &self,
        contract_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Value> {
        if contract_id.trim().is_empty() {
            return Err(DomainError::BadRequest("缺少物资合同 ID".into()));
        }
        let Some(c) = self.get_contract_detail(contract_id, project_id).await? else {
            return Err(DomainError::NotFound("物资合同不存在".into()));
        };
        let rows = sqlx::query(
            "SELECT cm.id, cm.material_base_id, cm.unit, cm.qty, cm.price_before_tax, cm.tax_rate_pct,
                    mb.category_level1, mb.category_level2, mb.name AS mb_name, mb.spec AS mb_spec, mb.unit AS mb_unit
             FROM contract_materials cm
             LEFT JOIN material_bases mb ON mb.id = cm.material_base_id
             WHERE cm.contract_id = ? AND cm.deleted = 0
             ORDER BY cm.sort_order ASC, cm.created_at ASC",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let contract_pct = c.tax_rate_pct;
        let list: Vec<Value> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let pb: Option<f64> = r.try_get("price_before_tax").ok().flatten();
                let tr: Option<f64> = r.try_get::<Option<f64>, _>("tax_rate_pct").ok().flatten().or(contract_pct);
                let pwt = calc_price_with_tax_opt(pb, tr);
                let unit: String = r
                    .try_get::<Option<String>, _>("unit")
                    .ok()
                    .flatten()
                    .filter(|s| !s.is_empty())
                    .or_else(|| r.try_get::<Option<String>, _>("mb_unit").ok().flatten())
                    .unwrap_or_default();
                json!({
                    "key": r.try_get::<String, _>("id").unwrap_or_default(),
                    "materialId": r.try_get::<String, _>("material_base_id").unwrap_or_default(),
                    "categoryLevel1": r.try_get::<Option<String>, _>("category_level1").ok().flatten(),
                    "categoryLevel2": r.try_get::<Option<String>, _>("category_level2").ok().flatten(),
                    "materialName": r.try_get::<Option<String>, _>("mb_name").ok().flatten().unwrap_or_default(),
                    "specModel": r.try_get::<Option<String>, _>("mb_spec").ok().flatten().unwrap_or_default(),
                    "unit": unit,
                    "contractQty": r.try_get::<Option<f64>, _>("qty").ok().flatten(),
                    "deliveryQty": Value::Null,
                    "receivedQty": Value::Null,
                    "priceBeforeTax": pb,
                    "taxRatePct": tr,
                    "priceWithTax": pwt,
                    "totalPrice": Value::Null,
                    "usagePart": Value::Null,
                    "brand": Value::Null,
                    "remark": Value::Null,
                    "isAgentPurchase": Value::Null,
                    "sortOrder": i + 1,
                })
            })
            .collect();

        let sup_id = c
            .supplier
            .as_ref()
            .and_then(|s| s.get("id"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or(c.supplier_id.clone());
        let sup_name = c
            .supplier
            .as_ref()
            .and_then(|s| s.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        Ok(json!({
            "contract": {
                "id": c.id,
                "code": c.code,
                "name": c.name,
                "supplierId": sup_id,
                "supplierName": sup_name,
                "taxRatePct": contract_pct,
            },
            "list": list,
        }))
    }

    async fn contract_supplier_options(&self, project_id: &str, keyword: Option<&str>) -> DomainResult<Vec<Value>> {
        let rows = sqlx::query(
            "SELECT DISTINCT s.id, s.name, s.legal_person, s.contact_name, s.contact_phone
             FROM contracts c
             JOIN suppliers s ON s.id = c.supplier_id AND s.deleted = 0
             WHERE c.deleted = 0 AND c.project_id = ?
               AND (c.status IN ('APPROVING', 'SIGNED', 'COMPLETED') OR (c.signed_file_path IS NOT NULL AND c.signed_file_path <> ''))",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let kw = keyword.map(|s| s.trim()).filter(|s| !s.is_empty());
        let mut out = Vec::new();
        for r in rows {
            let name: String = r.try_get("name").unwrap_or_default();
            if let Some(k) = kw {
                if !name.contains(k) {
                    continue;
                }
            }
            out.push(json!({
                "id": r.try_get::<String, _>("id").unwrap_or_default(),
                "name": name,
                "legalPerson": r.try_get::<Option<String>, _>("legal_person").ok().flatten(),
                "contactName": r.try_get::<Option<String>, _>("contact_name").ok().flatten(),
                "contactPhone": r.try_get::<Option<String>, _>("contact_phone").ok().flatten(),
                "_type": "SUPPLIER",
                "_label": name,
            }));
        }
        Ok(out)
    }

    async fn receipt_subcontractor_options(&self, project_id: &str, keyword: Option<&str>) -> DomainResult<Vec<Value>> {
        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT id, name, credit_code, legal_person, contact_name, contact_phone, status FROM subcontractors WHERE deleted = 0 AND status = 1 AND (project_id IS NULL OR project_id = ",
        );
        q.push_bind(project_id.to_string());
        q.push(")");
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push(" AND (name LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(" OR legal_person LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(" OR contact_name LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(")");
        }
        q.push(" ORDER BY name ASC LIMIT 500");
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                let name: String = r.try_get("name").unwrap_or_default();
                json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "name": name,
                    "creditCode": r.try_get::<Option<String>, _>("credit_code").ok().flatten(),
                    "contactName": r.try_get::<Option<String>, _>("contact_name").ok().flatten(),
                    "contactPhone": r.try_get::<Option<String>, _>("contact_phone").ok().flatten(),
                    "legalPerson": r.try_get::<Option<String>, _>("legal_person").ok().flatten(),
                    "status": r.try_get::<i64, _>("status").unwrap_or(1),
                    "_type": "SUBCONTRACTOR",
                    "_label": name,
                })
            })
            .collect())
    }

    async fn receipt_other_project_options(&self, project_id: &str, keyword: Option<&str>) -> DomainResult<Vec<Value>> {
        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT id, code, name FROM other_projects WHERE deleted = 0 AND status = 1 AND (project_id IS NULL OR project_id = ",
        );
        q.push_bind(project_id.to_string());
        q.push(")");
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push(" AND (name LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(" OR code LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(")");
        }
        q.push(" ORDER BY name ASC LIMIT 500");
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                let name: String = r.try_get("name").unwrap_or_default();
                let code: Option<String> = r.try_get("code").ok().flatten();
                let label = match &code {
                    Some(c) if !c.is_empty() => format!("{}（{}）", name, c),
                    _ => name.clone(),
                };
                json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "name": name,
                    "code": code,
                    "creditCode": Value::Null,
                    "contactName": Value::Null,
                    "contactPhone": Value::Null,
                    "_type": "OTHER_PROJECT",
                    "_label": label,
                })
            })
            .collect())
    }

    async fn self_project_options(&self, project_id: &str, keyword: Option<&str>) -> DomainResult<Vec<Value>> {
        let dict = self.b2_dict_options("self_project", None).await;
        let mut list: Vec<Value> = dict
            .into_iter()
            .map(|(code, name, _)| {
                json!({
                    "id": code,
                    "name": name,
                    "creditCode": Value::Null,
                    "contactName": Value::Null,
                    "contactPhone": Value::Null,
                    "_type": "SELF_PROJECT",
                    "_label": name,
                })
            })
            .collect();
        if list.is_empty() {
            if let Some(p) = self.get_project(project_id).await? {
                list.push(json!({
                    "id": p.id,
                    "name": p.name,
                    "creditCode": Value::Null,
                    "contactName": Value::Null,
                    "contactPhone": Value::Null,
                    "_type": "SELF_PROJECT",
                    "_label": p.name,
                }));
            }
        }
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            list.retain(|v| v.get("name").and_then(|x| x.as_str()).unwrap_or("").contains(kw));
        }
        Ok(list)
    }

    pub async fn receipt_party_options(&self, project_id: &str, keyword: Option<&str>) -> DomainResult<Value> {
        let (suppliers, subcontractors, other_projects, self_project) = tokio::try_join!(
            self.contract_supplier_options(project_id, keyword),
            self.receipt_subcontractor_options(project_id, keyword),
            self.receipt_other_project_options(project_id, keyword),
            self.self_project_options(project_id, keyword),
        )?;
        Ok(json!({
            "SUPPLIER": suppliers,
            "OTHER_PROJECT": other_projects,
            "SUBCONTRACTOR": subcontractors,
            "SELF_PROJECT": self_project,
        }))
    }

    pub async fn receipt_receiving_unit_options(&self, project_id: &str, keyword: Option<&str>) -> DomainResult<Value> {
        let (subcontractors, self_project, other_projects) = tokio::try_join!(
            self.receipt_subcontractor_options(project_id, keyword),
            self.self_project_options(project_id, keyword),
            self.receipt_other_project_options(project_id, keyword),
        )?;
        Ok(json!({
            "SUBCONTRACTOR": subcontractors,
            "SELF_PROJECT": self_project,
            "OTHER_PROJECT": other_projects,
        }))
    }

    pub async fn subcontractor_contracts(&self, subcontractor_id: &str, project_id: &str) -> DomainResult<Vec<Value>> {
        let sub: Option<String> = sqlx::query_scalar(
            "SELECT id FROM subcontractors WHERE id = ? AND deleted = 0 AND (project_id IS NULL OR project_id = ?) LIMIT 1",
        )
        .bind(subcontractor_id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if sub.is_none() {
            return Err(DomainError::NotFound("分包商不存在".into()));
        }
        let ledger_ids: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT subcontract_id FROM labor_auth_ledgers WHERE subcontractor_id = ? AND project_id = ? AND subcontract_id IS NOT NULL AND deleted = 0",
        )
        .bind(subcontractor_id)
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let rows = if !ledger_ids.is_empty() {
            let mut out = Vec::new();
            for chunk in ledger_ids.chunks(500) {
                let mut q = QueryBuilder::<Sqlite>::new(
                    "SELECT id, COALESCE(code, contract_code) AS code, name, type_code, supplier_id FROM contracts WHERE deleted = 0 AND project_id = ",
                );
                q.push_bind(project_id.to_string());
                q.push(" AND id IN (");
                for (i, cid) in chunk.iter().enumerate() {
                    if i > 0 {
                        q.push(", ");
                    }
                    q.push_bind(cid.clone());
                }
                q.push(") ORDER BY created_at DESC, id DESC");
                out.extend(q.build().fetch_all(&self.pool).await.map_err(db_err)?);
            }
            out
        } else {
            sqlx::query(
                "SELECT id, COALESCE(code, contract_code) AS code, name, type_code, supplier_id FROM contracts WHERE deleted = 0 AND project_id = ? AND type_code IN ('LEASE_EXEC', 'LEASE') ORDER BY created_at DESC, id DESC",
            )
            .bind(project_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
        };
        Ok(rows
            .iter()
            .map(|r| {
                json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    "typeCode": r.try_get::<Option<String>, _>("type_code").ok().flatten(),
                    "supplierId": r.try_get::<Option<String>, _>("supplier_id").ok().flatten(),
                })
            })
            .collect())
    }

    pub async fn supplier_contracts(&self, supplier_id: &str, project_id: &str) -> DomainResult<Vec<Value>> {
        if supplier_id.trim().is_empty() {
            return Err(DomainError::BadRequest("缺少供应商 ID".into()));
        }
        let rows = sqlx::query(
            "SELECT id, COALESCE(code, contract_code) AS code, name, type_code, supplier_id FROM contracts WHERE deleted = 0 AND project_id = ? AND supplier_id = ? ORDER BY created_at DESC, id DESC",
        )
        .bind(project_id)
        .bind(supplier_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    "typeCode": r.try_get::<Option<String>, _>("type_code").ok().flatten(),
                    "supplierId": r.try_get::<Option<String>, _>("supplier_id").ok().flatten(),
                })
            })
            .collect())
    }

    pub async fn subcontractor_materials(&self, subcontractor_id: &str, project_id: &str) -> DomainResult<Value> {
        if subcontractor_id.trim().is_empty() {
            return Err(DomainError::BadRequest("缺少分包商 ID".into()));
        }
        let rows = sqlx::query(
            "SELECT d.material_id, d.category_level1, d.category_level2, d.material_name, d.spec_model, d.unit, d.price_before_tax, d.tax_rate_pct
             FROM receipt_order_details d
             JOIN receipt_orders o ON o.id = d.order_id
             WHERE o.deleted = 0 AND o.project_id = ?
               AND ((o.receiving_unit_type = 'SUBCONTRACTOR' AND o.receiving_unit_id = ?)
                 OR (o.receiving_unit_type IS NULL AND o.subcontractor_id = ?))
             ORDER BY o.order_date DESC, d.sort_order ASC",
        )
        .bind(project_id)
        .bind(subcontractor_id)
        .bind(subcontractor_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut seen = HashSet::new();
        let mut list = Vec::new();
        let mut sort = 0usize;
        for r in rows {
            let name: String = r
                .try_get::<Option<String>, _>("material_name")
                .ok()
                .flatten()
                .unwrap_or_default()
                .trim()
                .to_string();
            if name.is_empty() {
                continue;
            }
            let spec: String = r
                .try_get::<Option<String>, _>("spec_model")
                .ok()
                .flatten()
                .unwrap_or_default()
                .trim()
                .to_string();
            let unit: String = r
                .try_get::<Option<String>, _>("unit")
                .ok()
                .flatten()
                .unwrap_or_default()
                .trim()
                .to_string();
            let key = format!("{}|{}|{}", name, spec, unit);
            if !seen.insert(key.clone()) {
                continue;
            }
            let pb: Option<f64> = r.try_get("price_before_tax").ok().flatten();
            let tr: Option<f64> = r.try_get("tax_rate_pct").ok().flatten();
            let pwt = calc_price_with_tax_opt(pb, tr);
            list.push(json!({
                "key": key,
                "materialId": r.try_get::<Option<String>, _>("material_id").ok().flatten(),
                "categoryLevel1": r.try_get::<Option<String>, _>("category_level1").ok().flatten(),
                "categoryLevel2": r.try_get::<Option<String>, _>("category_level2").ok().flatten(),
                "materialName": name,
                "specModel": spec,
                "unit": unit,
                "contractQty": Value::Null,
                "deliveryQty": Value::Null,
                "receivedQty": Value::Null,
                "priceBeforeTax": pb,
                "taxRatePct": tr,
                "priceWithTax": pwt,
                "totalPrice": Value::Null,
                "usagePart": Value::Null,
                "custodian": Value::Null,
                "brand": Value::Null,
                "remark": Value::Null,
                "isAgentPurchase": Value::Null,
                "sortOrder": sort,
            }));
            sort += 1;
        }
        Ok(json!({ "list": list }))
    }

    async fn assert_contract_signed(&self, contract_id: Option<&str>) -> DomainResult<()> {
        let Some(cid) = contract_id.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        let row = sqlx::query(
            "SELECT COALESCE(code, contract_code) AS code, status, signed_file_path FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(cid)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(());
        };
        let status: Option<String> = r.try_get("status").ok().flatten();
        let signed_path: Option<String> = r.try_get("signed_file_path").ok().flatten();
        let signed = matches!(status.as_deref(), Some("APPROVING") | Some("SIGNED") | Some("COMPLETED"))
            || signed_path.as_deref().map(|s| !s.is_empty()).unwrap_or(false);
        if !signed {
            let code = r.try_get::<Option<String>, _>("code").ok().flatten().unwrap_or_default();
            return Err(DomainError::BadRequest(format!(
                "合同「{}」尚未签章，收领单必须挂在已签订的合同上",
                code
            )));
        }
        Ok(())
    }

    async fn assert_receipt_contract_in_project(&self, contract_id: Option<&str>, project_id: &str, label: &str) -> DomainResult<()> {
        let Some(cid) = contract_id.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        let hit: Option<String> = sqlx::query_scalar(
            "SELECT id FROM contracts WHERE id = ? AND project_id = ? AND deleted = 0 LIMIT 1",
        )
        .bind(cid)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if hit.is_none() {
            return Err(DomainError::BadRequest(format!("{}不存在或不属于当前项目", label)));
        }
        Ok(())
    }

    fn validate_receipt_dynamic(data: &Value) -> DomainResult<()> {
        let st = opt_str(data, "supplierType");
        let rt = opt_str(data, "receivingUnitType");
        if st.as_deref() == Some("SUBCONTRACTOR") {
            if opt_str(data, "supplySubcontractId").filter(|s| !s.is_empty()).is_none() {
                return Err(DomainError::BadRequest("供应单位为分包商时，请选择供应分包合同".into()));
            }
        } else if st.as_deref() == Some("SUPPLIER") {
            if opt_str(data, "materialContractId").filter(|s| !s.is_empty()).is_none() {
                return Err(DomainError::BadRequest("供应单位为供应商时，请选择物资合同".into()));
            }
        }
        if rt.as_deref() == Some("SUBCONTRACTOR") {
            if opt_str(data, "subcontractId").filter(|s| !s.is_empty()).is_none() {
                return Err(DomainError::BadRequest("领用单位为分包商时，请选择分包合同".into()));
            }
        }
        Ok(())
    }

    async fn assert_receipt_parties_in_project(
        &self,
        supply_type: &str,
        supply_unit_id: Option<&str>,
        receiving_unit_type: Option<&str>,
        receiving_unit_id: Option<&str>,
        project_id: &str,
    ) -> DomainResult<()> {
        let scope = self.supplier_share_scope().await;
        for (party_type, party_id, label) in [
            (Some(supply_type), supply_unit_id, "供应单位"),
            (receiving_unit_type, receiving_unit_id, "领用单位"),
        ] {
            let Some(pid_val) = party_id.map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            match party_type {
                Some("SUBCONTRACTOR") => {
                    let row: Option<Option<String>> = sqlx::query_scalar(
                        "SELECT project_id FROM subcontractors WHERE id = ? AND deleted = 0",
                    )
                    .bind(pid_val)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(db_err)?;
                    let Some(owner) = row else {
                        return Err(DomainError::BadRequest(format!("{}不存在", label)));
                    };
                    let ok = if scope == "PROJECT" {
                        owner.as_deref() == Some(project_id)
                    } else {
                        owner.is_none() || owner.as_deref() == Some(project_id)
                    };
                    if !ok {
                        return Err(DomainError::Forbidden(format!("{}不属于当前项目", label)));
                    }
                }
                Some("OTHER_PROJECT") => {
                    let row: Option<Option<String>> = sqlx::query_scalar(
                        "SELECT project_id FROM other_projects WHERE id = ? AND deleted = 0",
                    )
                    .bind(pid_val)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(db_err)?;
                    let Some(owner) = row else {
                        return Err(DomainError::BadRequest(format!("{}不存在", label)));
                    };
                    let ok = if scope == "PROJECT" {
                        owner.as_deref() == Some(project_id)
                    } else {
                        owner.is_none() || owner.as_deref() == Some(project_id)
                    };
                    if !ok {
                        return Err(DomainError::Forbidden(format!("{}不属于当前项目", label)));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub async fn create_receipt_order(
        &self,
        data: &Value,
        project_id: &str,
        created_by: Option<&str>,
    ) -> DomainResult<ReceiptOrder> {
        let supply_type = opt_str(data, "supplierType").unwrap_or_else(|| "SUPPLIER".into());
        let supply_unit_id = opt_str(data, "supplyUnitId")
            .or_else(|| opt_str(data, "supplierId"))
            .filter(|s| !s.is_empty());
        if supply_unit_id.is_none() {
            return Err(DomainError::BadRequest("请选择供应单位".into()));
        }
        let receiving_unit_id = opt_str(data, "receivingUnitId").filter(|s| !s.is_empty());
        if receiving_unit_id.is_none() {
            return Err(DomainError::BadRequest("请选择领用单位".into()));
        }
        let order_date = normalize_date_str(data.get("orderDate"));
        if order_date.is_none() {
            return Err(DomainError::BadRequest("请选择日期".into()));
        }

        let material_contract_id = opt_str(data, "materialContractId").filter(|s| !s.is_empty());
        let subcontract_id = opt_str(data, "subcontractId").filter(|s| !s.is_empty());
        let supply_subcontract_id = opt_str(data, "supplySubcontractId").filter(|s| !s.is_empty());

        self.assert_contract_signed(material_contract_id.as_deref()).await?;
        self.assert_contract_writable(material_contract_id.as_deref(), "新增收领单").await?;
        self.assert_receipt_contract_in_project(material_contract_id.as_deref(), project_id, "物资合同").await?;
        self.assert_receipt_contract_in_project(subcontract_id.as_deref(), project_id, "分包合同").await?;
        self.assert_receipt_contract_in_project(supply_subcontract_id.as_deref(), project_id, "供应分包合同").await?;
        self.assert_receipt_parties_in_project(
            &supply_type,
            supply_unit_id.as_deref(),
            opt_str(data, "receivingUnitType").as_deref(),
            receiving_unit_id.as_deref(),
            project_id,
        )
        .await?;
        Self::validate_receipt_dynamic(data)?;

        let order_no = match opt_str(data, "orderNo").filter(|s| !s.is_empty()) {
            Some(n) => n,
            None => self
                .next_receipt_order_no(project_id)
                .await?
                .get("orderNo")
                .and_then(|v| v.as_str())
                .unwrap_or("SO000001")
                .to_string(),
        };

        let settlement_id = if data.get("settlementId").is_some() {
            let sid = opt_str(data, "settlementId").filter(|s| !s.is_empty());
            if let Some(ref s) = sid {
                self.b2_assert_settlement_linkable(s, project_id, material_contract_id.as_deref(), order_date.as_deref(), "收领单")
                    .await?;
            }
            sid
        } else {
            self.b2_find_settlement_id_for(material_contract_id.as_deref(), order_date.as_deref())
                .await?
        };

        let details: Vec<NormalizedDetail> = data
            .get("details")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().enumerate().map(|(i, d)| normalize_receipt_detail(d, i)).collect())
            .unwrap_or_default();

        let supplier_id = if supply_type == "SUPPLIER" {
            opt_str(data, "supplierId").or_else(|| supply_unit_id.clone())
        } else {
            None
        };
        let receiving_unit_type = opt_str(data, "receivingUnitType");
        let subcontractor_id = opt_str(data, "subcontractorId")
            .filter(|s| !s.is_empty())
            .or_else(|| if supply_type == "SUBCONTRACTOR" { supply_unit_id.clone() } else { None })
            .or_else(|| if receiving_unit_type.as_deref() == Some("SUBCONTRACTOR") { receiving_unit_id.clone() } else { None });
        let scan_url = opt_str(data, "scanUrl").and_then(|s| storage_key_from_url(&s));
        let scan_file_name = if scan_url.is_some() { opt_str(data, "scanFileName") } else { None };

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let pushed_at = fmt_ms(now);

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO receipt_orders (
                id, project_id, order_no, supplier_id, supplier_name, supplier_type, supply_unit_id,
                receiving_unit_id, receiving_unit_name, receiving_unit_type, subcontract_id, subcontract_name,
                supply_subcontract_id, supply_subcontract_name, subcontractor_id, is_asset_flag, order_date,
                receiver, material_contract_id, material_contract_no, settlement_id, status, scan_url,
                scan_file_name, pushed_at, remark, created_by, version, synced, deleted, created_at, updated_at
             ) VALUES (
                ?, ?, ?, ?, ?, ?, ?,
                ?, ?, ?, ?, ?,
                ?, ?, ?, ?, ?,
                ?, ?, ?, ?, 'SAVED', ?,
                ?, ?, ?, ?, 0, 0, 0, ?, ?
             )",
        )
        .bind(&id)
        .bind(project_id)
        .bind(&order_no)
        .bind(&supplier_id)
        .bind(opt_str(data, "supplierName"))
        .bind(opt_str(data, "supplierType"))
        .bind(&supply_unit_id)
        .bind(&receiving_unit_id)
        .bind(opt_str(data, "receivingUnitName"))
        .bind(&receiving_unit_type)
        .bind(&subcontract_id)
        .bind(opt_str(data, "subcontractName"))
        .bind(&supply_subcontract_id)
        .bind(opt_str(data, "supplySubcontractName"))
        .bind(&subcontractor_id)
        .bind(opt_str(data, "isAssetFlag"))
        .bind(&order_date)
        .bind(opt_str(data, "receiver"))
        .bind(&material_contract_id)
        .bind(opt_str(data, "materialContractNo"))
        .bind(&settlement_id)
        .bind(&scan_url)
        .bind(&scan_file_name)
        .bind(&pushed_at)
        .bind(opt_str(data, "remark"))
        .bind(created_by)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        for d in &details {
            let did = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO receipt_order_details (
                    id, order_id, material_id, category_level1, category_level2, material_name, spec_model, unit,
                    contract_qty, delivery_qty, received_qty, price_before_tax, tax_rate_pct, price_with_tax, total_price,
                    usage_part, custodian, brand, remark, is_agent_purchase, sort_order, created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&did)
            .bind(&id)
            .bind(&d.material_id)
            .bind(&d.category_level1)
            .bind(&d.category_level2)
            .bind(&d.material_name)
            .bind(&d.spec_model)
            .bind(&d.unit)
            .bind(d.contract_qty)
            .bind(d.delivery_qty)
            .bind(d.received_qty)
            .bind(d.price_before_tax)
            .bind(d.tax_rate_pct)
            .bind(d.price_with_tax)
            .bind(d.total_price)
            .bind(&d.usage_part)
            .bind(&d.custodian)
            .bind(&d.brand)
            .bind(&d.remark)
            .bind(&d.is_agent_purchase)
            .bind(d.sort_order)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;

        self.sync_asset_ledger_for_receipt(&id).await?;
        let _ = self.push_receipt_to_daily_report(&id).await;

        self.get_receipt_order(&id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("创建收领单后读取失败".into()))
    }

    pub async fn update_receipt_order(
        &self,
        id: &str,
        data: &Value,
        project_id: &str,
        strict_version: bool,
    ) -> DomainResult<ReceiptOrder> {
        let Some(before) = self.get_receipt_order(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("收领单不存在".into()));
        };
        if let Some(v) = data.get("version") {
            let provided = v.as_i64().ok_or_else(|| {
                DomainError::Conflict("缺少或非法的 version 字段（乐观锁），请刷新后重试".into())
            })?;
            if provided != before.version {
                return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
            }
        } else if strict_version {
            return Err(DomainError::Conflict("缺少 version 字段（乐观锁），请刷新后重试".into()));
        }

        self.assert_contract_writable(before.material_contract_id.as_deref(), "修改收领单")
            .await?;

        let material_contract_id = if data.get("materialContractId").is_some() {
            let mcid = opt_str(data, "materialContractId").filter(|s| !s.is_empty());
            if mcid.as_deref() != before.material_contract_id.as_deref() {
                self.assert_contract_writable(mcid.as_deref(), "修改收领单").await?;
                self.assert_contract_signed(mcid.as_deref()).await?;
            }
            self.assert_receipt_contract_in_project(mcid.as_deref(), project_id, "物资合同").await?;
            mcid
        } else {
            before.material_contract_id.clone()
        };
        let subcontract_id = if data.get("subcontractId").is_some() {
            let s = opt_str(data, "subcontractId").filter(|s| !s.is_empty());
            self.assert_receipt_contract_in_project(s.as_deref(), project_id, "分包合同").await?;
            s
        } else {
            before.subcontract_id.clone()
        };
        let supply_subcontract_id = if data.get("supplySubcontractId").is_some() {
            let s = opt_str(data, "supplySubcontractId").filter(|s| !s.is_empty());
            self.assert_receipt_contract_in_project(s.as_deref(), project_id, "供应分包合同").await?;
            s
        } else {
            before.supply_subcontract_id.clone()
        };
        let check_supply_type = opt_str(data, "supplierType")
            .or_else(|| before.supplier_type.clone())
            .unwrap_or_else(|| "SUPPLIER".into());
        let check_supply_id = if data.get("supplyUnitId").is_some() || data.get("supplierId").is_some() {
            opt_str(data, "supplyUnitId").or_else(|| opt_str(data, "supplierId")).filter(|s| !s.is_empty())
        } else {
            before.supply_unit_id.clone()
        };
        let check_recv_type = if data.get("receivingUnitType").is_some() {
            opt_str(data, "receivingUnitType")
        } else {
            before.receiving_unit_type.clone()
        };
        let check_recv_id = if data.get("receivingUnitId").is_some() {
            opt_str(data, "receivingUnitId").filter(|s| !s.is_empty())
        } else {
            before.receiving_unit_id.clone()
        };
        self.assert_receipt_parties_in_project(
            &check_supply_type,
            check_supply_id.as_deref(),
            check_recv_type.as_deref(),
            check_recv_id.as_deref(),
            project_id,
        )
        .await?;

        let order_date = if data.get("orderDate").is_some() {
            normalize_date_str(data.get("orderDate"))
        } else {
            before.order_date.clone()
        };

        let contract_changed = material_contract_id != before.material_contract_id;
        let date_changed = order_date != before.order_date;
        let settlement_id = if data.get("settlementId").is_some() {
            let sid = opt_str(data, "settlementId").filter(|s| !s.is_empty());
            match sid {
                None => None,
                Some(ref s) if before.settlement_id.as_deref() == Some(s.as_str()) && !contract_changed && !date_changed => {
                    before.settlement_id.clone()
                }
                Some(ref s) => {
                    self.b2_assert_settlement_linkable(s, project_id, material_contract_id.as_deref(), order_date.as_deref(), "收领单")
                        .await?;
                    Some(s.clone())
                }
            }
        } else if before.settlement_id.is_some() && !contract_changed && !date_changed {
            before.settlement_id.clone()
        } else {
            self.b2_find_settlement_id_for(material_contract_id.as_deref(), order_date.as_deref())
                .await?
        };

        let supply_type = if data.get("supplierType").is_some() {
            opt_str(data, "supplierType")
        } else {
            before.supplier_type.clone()
        };
        let eff_supply_type = supply_type.clone().unwrap_or_else(|| "SUPPLIER".into());
        let supply_unit_id = if data.get("supplyUnitId").is_some() || data.get("supplierId").is_some() {
            opt_str(data, "supplyUnitId")
                .or_else(|| opt_str(data, "supplierId"))
                .filter(|s| !s.is_empty())
        } else {
            before.supply_unit_id.clone()
        };
        let supplier_id = if eff_supply_type == "SUPPLIER" {
            if data.get("supplierId").is_some() || data.get("supplyUnitId").is_some() {
                opt_str(data, "supplierId").or_else(|| supply_unit_id.clone())
            } else {
                before.supplier_id.clone()
            }
        } else {
            None
        };
        let receiving_unit_id = if data.get("receivingUnitId").is_some() {
            opt_str(data, "receivingUnitId").filter(|s| !s.is_empty())
        } else {
            before.receiving_unit_id.clone()
        };
        let receiving_unit_type = if data.get("receivingUnitType").is_some() {
            opt_str(data, "receivingUnitType")
        } else {
            before.receiving_unit_type.clone()
        };
        let scan_url = if data.get("scanUrl").is_some() {
            opt_str(data, "scanUrl").and_then(|s| storage_key_from_url(&s))
        } else {
            before.scan_url.clone()
        };
        let scan_file_name = if data.get("scanUrl").is_some() {
            if scan_url.is_some() { opt_str(data, "scanFileName") } else { None }
        } else {
            before.scan_file_name.clone()
        };

        let pick = |k: &str, old: Option<String>| -> Option<String> {
            if data.get(k).is_some() { opt_str(data, k) } else { old }
        };

        if supply_unit_id.is_none() {
            return Err(DomainError::BadRequest("请选择供应单位".into()));
        }
        if receiving_unit_id.is_none() {
            return Err(DomainError::BadRequest("请选择领用单位".into()));
        }
        if eff_supply_type == "SUPPLIER"
            && supplier_id
                .as_deref()
                .map(|s| s.trim().is_empty())
                .unwrap_or(true)
        {
            return Err(DomainError::BadRequest("供应单位为供应商时，请选择供应商".into()));
        }
        Self::validate_receipt_dynamic(&json!({
            "supplierType": supply_type,
            "receivingUnitType": receiving_unit_type,
            "supplySubcontractId": supply_subcontract_id,
            "materialContractId": material_contract_id,
            "subcontractId": subcontract_id,
        }))?;

        let now = now_ms();
        let pushed_at = fmt_ms(now);
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let res = sqlx::query(
            "UPDATE receipt_orders SET
                supplier_id = ?, supplier_name = ?, supplier_type = ?, supply_unit_id = ?,
                receiving_unit_id = ?, receiving_unit_name = ?, receiving_unit_type = ?,
                subcontract_id = ?, subcontract_name = ?, supply_subcontract_id = ?, supply_subcontract_name = ?,
                subcontractor_id = ?, is_asset_flag = ?, order_date = ?, receiver = ?,
                material_contract_id = ?, material_contract_no = ?, settlement_id = ?,
                status = 'SAVED', scan_url = ?, scan_file_name = ?, pushed_at = ?, remark = ?,
                version = version + 1, synced = 0, updated_at = ?
             WHERE id = ? AND version = ?",
        )
        .bind(&supplier_id)
        .bind(pick("supplierName", before.supplier_name))
        .bind(&supply_type)
        .bind(&supply_unit_id)
        .bind(&receiving_unit_id)
        .bind(pick("receivingUnitName", before.receiving_unit_name))
        .bind(&receiving_unit_type)
        .bind(&subcontract_id)
        .bind(pick("subcontractName", before.subcontract_name))
        .bind(&supply_subcontract_id)
        .bind(pick("supplySubcontractName", before.supply_subcontract_name))
        .bind(pick("subcontractorId", before.subcontractor_id))
        .bind(pick("isAssetFlag", before.is_asset_flag))
        .bind(&order_date)
        .bind(pick("receiver", before.receiver))
        .bind(&material_contract_id)
        .bind(pick("materialContractNo", before.material_contract_no))
        .bind(&settlement_id)
        .bind(&scan_url)
        .bind(&scan_file_name)
        .bind(&pushed_at)
        .bind(pick("remark", before.remark))
        .bind(now)
        .bind(id)
        .bind(before.version)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }

        if let Some(arr) = data.get("details").and_then(|v| v.as_array()) {
            sqlx::query("DELETE FROM receipt_order_details WHERE order_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            let details: Vec<NormalizedDetail> = arr
                .iter()
                .enumerate()
                .map(|(i, d)| normalize_receipt_detail(d, i))
                .collect();
            for d in &details {
                let did = Uuid::new_v4().simple().to_string();
                sqlx::query(
                    "INSERT INTO receipt_order_details (
                        id, order_id, material_id, category_level1, category_level2, material_name, spec_model, unit,
                        contract_qty, delivery_qty, received_qty, price_before_tax, tax_rate_pct, price_with_tax, total_price,
                        usage_part, custodian, brand, remark, is_agent_purchase, sort_order, created_at, updated_at
                     ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(&did)
                .bind(id)
                .bind(&d.material_id)
                .bind(&d.category_level1)
                .bind(&d.category_level2)
                .bind(&d.material_name)
                .bind(&d.spec_model)
                .bind(&d.unit)
                .bind(d.contract_qty)
                .bind(d.delivery_qty)
                .bind(d.received_qty)
                .bind(d.price_before_tax)
                .bind(d.tax_rate_pct)
                .bind(d.price_with_tax)
                .bind(d.total_price)
                .bind(&d.usage_part)
                .bind(&d.custodian)
                .bind(&d.brand)
                .bind(&d.remark)
                .bind(&d.is_agent_purchase)
                .bind(d.sort_order)
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
        }
        tx.commit().await.map_err(db_err)?;

        self.sync_asset_ledger_for_receipt(id).await?;
        let _ = self.push_receipt_to_daily_report(id).await;
        if let Some(ref cid) = before.material_contract_id {
            let _ = self.b2_sync_ledger_by_contract(cid).await;
        }
        if let Some(ref cid) = material_contract_id {
            if before.material_contract_id.as_deref() != Some(cid.as_str()) {
                let _ = self.b2_sync_ledger_by_contract(cid).await;
            }
        }

        self.get_receipt_order(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("更新收领单后读取失败".into()))
    }

    pub async fn repush_receipt_order(&self, id: &str, project_id: &str) -> DomainResult<Value> {
        let Some(order) = self.get_receipt_order(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("收领单不存在".into()));
        };
        self.assert_contract_writable(order.material_contract_id.as_deref(), "重新推送总日报")
            .await?;
        self.push_receipt_to_daily_report(id).await
    }

    pub async fn delete_receipt_order(&self, id: &str, project_id: &str) -> DomainResult<bool> {
        let Some(order) = self.get_receipt_order(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("收领单不存在".into()));
        };
        self.assert_contract_writable(order.material_contract_id.as_deref(), "删除收领单")
            .await?;
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        // Delete auto-pushed daily rows of this receipt order (manual daily rows have receipt_order_id IS NULL)
        sqlx::query(
            "UPDATE daily_reports SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE receipt_order_id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        // Cascade delete asset_ledgers linked to this receipt order
        sqlx::query(
            "UPDATE asset_ledgers SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE receipt_order_id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "UPDATE receipt_orders SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    async fn sync_asset_ledger_for_receipt(&self, order_id: &str) -> DomainResult<()> {
        let Some(order) = self.get_receipt_order(order_id, None).await? else {
            return Ok(());
        };
        let now = now_ms();
        if order.is_asset_flag.as_deref() == Some("N") {
            sqlx::query(
                "UPDATE asset_ledgers SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE receipt_order_id = ? AND deleted = 0",
            )
            .bind(now)
            .bind(order_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            return Ok(());
        }
        let details = order.details.unwrap_or_default();
        let mut keep_ids = Vec::new();
        for d in &details {
            let Some(ref mid) = d.material_id else { continue };
            let mb = sqlx::query(
                "SELECT name, spec, unit, category_level1, category_level2, is_asset FROM material_bases WHERE id = ? AND deleted = 0",
            )
            .bind(mid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            let Some(mb) = mb else { continue };
            let is_asset: i64 = mb.try_get("is_asset").unwrap_or(0);
            if is_asset == 0 {
                continue;
            }
            keep_ids.push(d.id.clone());
            let qty = d.received_qty;
            let price = d.price_with_tax;
            let total = calc_total_with_tax_opt(price, qty, 2).or(d.total_price);
            let name = d
                .material_name
                .clone()
                .or_else(|| mb.try_get("name").ok().flatten());
            let spec = d
                .spec_model
                .clone()
                .or_else(|| mb.try_get("spec").ok().flatten());
            let unit = d
                .unit
                .clone()
                .or_else(|| mb.try_get("unit").ok().flatten());
            let cat_l1: Option<String> = mb.try_get("category_level1").ok().flatten();
            let cat_focus: Option<String> = mb.try_get("category_level2").ok().flatten();
            let remark = [
                order.remark.clone(),
                d.custodian.as_ref().map(|c| format!("保管：{}", c)),
            ]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("；");
            let remark_opt = if remark.is_empty() { None } else { Some(remark) };
            let aid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO asset_ledgers (
                    id, project_id, date, source_code, category_l1_code, category_focus_code,
                    name, spec, unit, qty, price, total_amount, supplier_id, receive_unit, responsible,
                    in_use_qty, in_use_amount, original_price, original_total, remark,
                    receipt_order_id, receipt_detail_id, version, synced, deleted, created_at, updated_at
                 ) VALUES (
                    ?, ?, ?, 'PURCHASE', ?, ?,
                    ?, ?, ?, ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    ?, ?, 0, 0, 0, ?, ?
                 ) ON CONFLICT(receipt_detail_id) DO UPDATE SET
                    date = excluded.date,
                    name = excluded.name,
                    spec = excluded.spec,
                    unit = excluded.unit,
                    qty = excluded.qty,
                    price = excluded.price,
                    total_amount = excluded.total_amount,
                    supplier_id = excluded.supplier_id,
                    receive_unit = excluded.receive_unit,
                    responsible = excluded.responsible,
                    in_use_qty = excluded.in_use_qty,
                    in_use_amount = excluded.in_use_amount,
                    original_price = excluded.original_price,
                    original_total = excluded.original_total,
                    remark = excluded.remark,
                    receipt_order_id = excluded.receipt_order_id,
                    deleted = 0,
                    version = asset_ledgers.version + 1,
                    synced = 0,
                    updated_at = excluded.updated_at",
            )
            .bind(&aid)
            .bind(&order.project_id)
            .bind(&order.order_date)
            .bind(&cat_l1)
            .bind(&cat_focus)
            .bind(&name)
            .bind(&spec)
            .bind(&unit)
            .bind(qty)
            .bind(price)
            .bind(total)
            .bind(&order.supplier_id)
            .bind(&order.receiving_unit_name)
            .bind(&order.receiver)
            .bind(qty)
            .bind(total)
            .bind(price)
            .bind(total)
            .bind(&remark_opt)
            .bind(order_id)
            .bind(&d.id)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }

        if keep_ids.is_empty() {
            sqlx::query(
                "UPDATE asset_ledgers SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE receipt_order_id = ? AND deleted = 0",
            )
            .bind(now)
            .bind(order_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        } else {
            let keep_set: HashSet<&str> = keep_ids.iter().map(|s| s.as_str()).collect();
            let existing: Vec<(String, Option<String>)> = sqlx::query_as(
                "SELECT id, receipt_detail_id FROM asset_ledgers WHERE receipt_order_id = ? AND deleted = 0",
            )
            .bind(order_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
            let to_delete: Vec<String> = existing
                .into_iter()
                .filter(|(_, rd)| !rd.as_deref().is_some_and(|id| keep_set.contains(id)))
                .map(|(id, _)| id)
                .collect();
            for chunk in to_delete.chunks(500) {
                let mut q = QueryBuilder::<Sqlite>::new(
                    "UPDATE asset_ledgers SET deleted = 1, version = version + 1, synced = 0, updated_at = ",
                );
                q.push_bind(now);
                q.push(" WHERE id IN (");
                for (i, lid) in chunk.iter().enumerate() {
                    if i > 0 {
                        q.push(", ");
                    }
                    q.push_bind(lid.clone());
                }
                q.push(")");
                q.build().execute(&self.pool).await.map_err(db_err)?;
            }
        }
        Ok(())
    }

    pub async fn push_receipt_to_daily_report(&self, order_id: &str) -> DomainResult<Value> {
        let Some(order) = self.get_receipt_order(order_id, None).await? else {
            return Err(DomainError::NotFound("收领单不存在".into()));
        };
        let details = order.details.unwrap_or_default();
        if details.is_empty() {
            return Ok(json!({ "pushed": 0 }));
        }
        let now = now_ms();
        let now_str = fmt_ms(now);
        let entry_date_parsed = order.order_date.as_deref().and_then(parse_date_ymd);
        let period_year = entry_date_parsed.map(|d| d.year() as i64);
        let period_month = entry_date_parsed.map(|d| d.month() as i64);
        let confirmed_by = order.receiver.clone().or(order.created_by.clone());

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "UPDATE daily_reports SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE receipt_order_id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(order_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        for d in &details {
            let mut is_asset: Option<String> = None;
            let mut is_safety: Option<String> = None;
            let mut unit = d.unit.clone();
            if let Some(ref mid) = d.material_id {
                if let Some(mb) = sqlx::query(
                    "SELECT unit, is_asset, is_safety_material FROM material_bases WHERE id = ? AND deleted = 0",
                )
                .bind(mid)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?
                {
                    let ia: i64 = mb.try_get("is_asset").unwrap_or(0);
                    let isf: i64 = mb.try_get("is_safety_material").unwrap_or(0);
                    is_asset = Some(if ia != 0 { "Y".into() } else { "N".into() });
                    is_safety = Some(if isf != 0 { "Y".into() } else { "N".into() });
                    if unit.as_deref().unwrap_or("").is_empty() {
                        unit = mb.try_get("unit").ok().flatten();
                    }
                }
            }
            let amount_before = calc_total_with_tax_opt(d.price_before_tax, d.received_qty, 2);
            let did = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO daily_reports (
                    id, project_id, material_base_id, period_year, period_month, entry_date,
                    contract_id, is_asset, is_safety_material, material_category, material_type,
                    material_name, spec, unit, settle_qty, price_before_tax, tax_rate_pct,
                    price_after_tax, amount_before_tax, amount_after_tax, supplier_id, receive_unit,
                    receiver, use_position, is_proxy, receipt_no, receipt_order_id,
                    confirm_status_code, confirmed_by, confirmed_at, confirm_remark,
                    remark, subcontract_period, version, synced, deleted, created_at, updated_at
                 ) VALUES (
                    ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    'CONFIRMED', ?, ?, '收领单自动确认',
                    ?, ?, 0, 0, 0, ?, ?
                 )",
            )
            .bind(&did)
            .bind(&order.project_id)
            .bind(&d.material_id)
            .bind(period_year)
            .bind(period_month)
            .bind(&order.order_date)
            .bind(&order.material_contract_id)
            .bind(&is_asset)
            .bind(&is_safety)
            .bind(&d.category_level1)
            .bind(&d.category_level2)
            .bind(&d.material_name)
            .bind(&d.spec_model)
            .bind(&unit)
            .bind(d.received_qty)
            .bind(d.price_before_tax)
            .bind(d.tax_rate_pct)
            .bind(d.price_with_tax)
            .bind(amount_before)
            .bind(d.total_price)
            .bind(&order.supplier_id)
            .bind(&order.receiving_unit_name)
            .bind(&order.receiver)
            .bind(&d.usage_part)
            .bind(&d.is_agent_purchase)
            .bind(&order.order_no)
            .bind(order_id)
            .bind(&confirmed_by)
            .bind(&now_str)
            .bind(&d.remark)
            .bind(&order.subcontract_name)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }

        sqlx::query("UPDATE receipt_orders SET pushed_at = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
            .bind(&now_str)
            .bind(now)
            .bind(order_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(json!({ "pushed": details.len() }))
    }
}

fn push_receipt_filters(q: &mut QueryBuilder<'_, Sqlite>, query: &HashMap<String, String>) {
    if let Some(v) = query.get("supplierId").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND supplier_id = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("materialContractId").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND material_contract_id = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("status").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND status = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("receiver").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND receiver LIKE ");
        q.push_bind(format!("%{}%", v));
    }
    if let Some(kw) = query.get("keyword").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (order_no LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR supplier_name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR receiving_unit_name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR material_contract_no LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR receiver LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
    if let Some(sd) = query.get("startDate").and_then(|s| parse_date_ymd(s)) {
        q.push(" AND substr(order_date, 1, 10) >= ");
        q.push_bind(format_ymd(sd));
    }
    if let Some(ed) = query.get("endDate").and_then(|s| parse_date_ymd(s)) {
        q.push(" AND substr(order_date, 1, 10) <= ");
        q.push_bind(format_ymd(ed));
    }
}

impl ReceiptOrderRepo for LocalStore {
    async fn list(
        &self,
        project_id: &str,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<ReceiptOrder>, i64)> {
        let mut q = HashMap::new();
        if let Some(k) = keyword {
            q.insert("keyword".into(), k.to_string());
        }
        self.list_receipt_orders(project_id, &q, page, page_size).await
    }

    async fn get(&self, project_id: &str, id: &str) -> DomainResult<Option<ReceiptOrder>> {
        self.get_receipt_order(id, Some(project_id)).await
    }
}
