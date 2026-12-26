use cms_calc::{calc_mul_decimal, calc_round2};
use cms_domain::entities::AssetLedger;
use cms_domain::ports::AssetRepo;
use cms_domain::{DomainError, DomainResult};
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::HashMap;
use uuid::Uuid;

use super::{db_err, fmt_ms, fmt_opt_ms, now_ms, num_from_val, parse_date_ms, LocalStore};

fn opt_str(v: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(val) = v.get(*k) {
            if val.is_null() {
                return None;
            }
            if let Some(s) = val.as_str() {
                let t = s.trim();
                return if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                };
            }
        }
    }
    None
}

fn mul2_opt(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(x), Some(y)) => calc_mul_decimal(&x.to_string(), &y.to_string(), 2),
        _ => None,
    }
}

pub(crate) fn row_to_asset(r: &sqlx::sqlite::SqliteRow) -> AssetLedger {
    let supplier_name: Option<String> = r.try_get("supplier_name").ok().flatten();
    let supplier = supplier_name.map(|n| json!({ "name": n }));
    AssetLedger {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        date: fmt_opt_ms(r.try_get("date").ok().flatten()),
        source_code: r.try_get("source_code").ok().flatten(),
        category_l1_code: r.try_get("category_l1_code").ok().flatten(),
        category_focus_code: r.try_get("category_focus_code").ok().flatten(),
        name: r.try_get("name").ok().flatten(),
        spec: r.try_get("spec").ok().flatten(),
        unit: r.try_get("unit").ok().flatten(),
        qty: r.try_get("qty").ok().flatten(),
        price: r.try_get("price").ok().flatten(),
        total_amount: r.try_get("total_amount").ok().flatten(),
        supplier_id: r.try_get("supplier_id").ok().flatten(),
        receive_unit: r.try_get("receive_unit").ok().flatten(),
        responsible: r.try_get("responsible").ok().flatten(),
        in_use_qty: r.try_get("in_use_qty").ok().flatten(),
        idle_qty: r.try_get("idle_qty").ok().flatten(),
        scrap_qty: r.try_get("scrap_qty").ok().flatten(),
        lost_qty: r.try_get("lost_qty").ok().flatten(),
        in_use_amount: r.try_get("in_use_amount").ok().flatten(),
        idle_amount: r.try_get("idle_amount").ok().flatten(),
        scrap_amount: r.try_get("scrap_amount").ok().flatten(),
        lost_amount: r.try_get("lost_amount").ok().flatten(),
        remark: r.try_get("remark").ok().flatten(),
        turnover_count: r.try_get("turnover_count").ok().flatten(),
        original_price: r.try_get("original_price").ok().flatten(),
        original_total: r.try_get("original_total").ok().flatten(),
        transfer_out_price: r.try_get("transfer_out_price").ok().flatten(),
        transfer_out_amount: r.try_get("transfer_out_amount").ok().flatten(),
        receipt_order_id: r.try_get("receipt_order_id").ok().flatten(),
        receipt_detail_id: r.try_get("receipt_detail_id").ok().flatten(),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
        supplier,
    }
}

fn validate_asset_quantities(
    source_code: Option<&str>,
    qty: Option<f64>,
    in_use: Option<f64>,
    idle: Option<f64>,
    scrap: Option<f64>,
    lost: Option<f64>,
) -> DomainResult<()> {
    if matches!(source_code, Some("TRANSFER_IN_FEE") | Some("MAINTENANCE")) {
        return Ok(());
    }
    let status_sum =
        in_use.unwrap_or(0.0) + idle.unwrap_or(0.0) + scrap.unwrap_or(0.0) + lost.unwrap_or(0.0);
    let q = qty.unwrap_or(0.0);
    if status_sum > 0.0 && q > 0.0 && (status_sum - q).abs() > 0.0001 {
        return Err(DomainError::BadRequest(format!(
            "在用/闲置/报废/丢失数量合计（{}）应等于进/出场数量（{}）",
            status_sum, q
        )));
    }
    Ok(())
}

impl LocalStore {
    pub async fn list_assets(
        &self,
        project_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<AssetLedger>, i64)> {
        let page = query.get("page").and_then(|v| v.as_i64()).unwrap_or(1).max(1);
        let page_size = query
            .get("pageSize")
            .and_then(|v| v.as_i64())
            .unwrap_or(20)
            .clamp(1, 500);
        let offset = (page - 1) * page_size;
        let keyword = opt_str(query, &["keyword", "search"]).map(|s| format!("%{}%", s));
        let source_code = opt_str(query, &["sourceCode"]);
        let direction = opt_str(query, &["direction"]);
        let cat_l1 = opt_str(query, &["categoryL1Code"]);
        let cat_focus = opt_str(query, &["categoryFocusCode"]);

        let mut conds = vec!["a.project_id = ?".to_string(), "a.deleted = 0".to_string()];
        if keyword.is_some() {
            conds.push(
                "(COALESCE(a.name,'') LIKE ? OR COALESCE(a.spec,'') LIKE ? OR COALESCE(a.receive_unit,'') LIKE ?)".to_string(),
            );
        }
        if source_code.is_some() {
            conds.push("a.source_code = ?".to_string());
        }
        if let Some(ref dir) = direction {
            if dir.eq_ignore_ascii_case("IN") {
                conds.push("a.source_code IN ('PURCHASE','TRANSFER_IN')".to_string());
            } else if dir.eq_ignore_ascii_case("OUT") {
                conds.push("a.source_code IN ('TRANSFER_OUT','DISPOSE_SALE','DISPOSE_RENT')".to_string());
            } else if dir.eq_ignore_ascii_case("FEE") {
                conds.push("a.source_code IN ('TRANSFER_IN_FEE','MAINTENANCE')".to_string());
            }
        }
        if cat_l1.is_some() {
            conds.push("a.category_l1_code = ?".to_string());
        }
        if cat_focus.is_some() {
            conds.push("a.category_focus_code = ?".to_string());
        }
        let where_sql = conds.join(" AND ");

        let count_sql = format!("SELECT COUNT(*) FROM asset_ledgers a WHERE {}", where_sql);
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql).bind(project_id);
        if let Some(ref k) = keyword {
            cq = cq.bind(k).bind(k).bind(k);
        }
        if let Some(ref sc) = source_code {
            cq = cq.bind(sc);
        }
        if let Some(ref c1) = cat_l1 {
            cq = cq.bind(c1);
        }
        if let Some(ref cf) = cat_focus {
            cq = cq.bind(cf);
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT a.*, s.name AS supplier_name FROM asset_ledgers a LEFT JOIN suppliers s ON s.id = a.supplier_id WHERE {} ORDER BY COALESCE(a.date, a.created_at) ASC, a.created_at ASC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql).bind(project_id);
        if let Some(ref k) = keyword {
            lq = lq.bind(k).bind(k).bind(k);
        }
        if let Some(ref sc) = source_code {
            lq = lq.bind(sc);
        }
        if let Some(ref c1) = cat_l1 {
            lq = lq.bind(c1);
        }
        if let Some(ref cf) = cat_focus {
            lq = lq.bind(cf);
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok((rows.iter().map(row_to_asset).collect(), total))
    }

    pub async fn get_asset(&self, project_id: &str, id: &str) -> DomainResult<Option<AssetLedger>> {
        let row = sqlx::query(
            "SELECT a.*, s.name AS supplier_name FROM asset_ledgers a LEFT JOIN suppliers s ON s.id = a.supplier_id WHERE a.id = ? AND a.project_id = ? AND a.deleted = 0",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.as_ref().map(row_to_asset))
    }

    async fn normalize_asset_unit(&self, raw: Option<&str>) -> DomainResult<Option<String>> {
        let Some(v) = raw.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let opts = self.dict_options_json("measurement_unit").await?;
        for item in opts {
            let code = item.get("itemCode").and_then(|x| x.as_str()).unwrap_or("");
            let name = item.get("itemName").and_then(|x| x.as_str()).unwrap_or("");
            if code == v || name == v {
                return Ok(Some(code.to_string()));
            }
        }
        Err(DomainError::BadRequest(
            "计量单位不在字典范围内，请先在字典管理中添加".into(),
        ))
    }

    pub async fn create_asset(&self, project_id: &str, input: &Value) -> DomainResult<AssetLedger> {
        let source_code = opt_str(input, &["sourceCode"]);
        let qty = num_from_val(input.get("qty"));
        let price = num_from_val(input.get("price"));
        let in_use_qty = num_from_val(input.get("inUseQty"));
        let idle_qty = num_from_val(input.get("idleQty"));
        let scrap_qty = num_from_val(input.get("scrapQty"));
        let lost_qty = num_from_val(input.get("lostQty"));
        let original_price = num_from_val(input.get("originalPrice"));
        let transfer_out_price = num_from_val(input.get("transferOutPrice"));

        validate_asset_quantities(
            source_code.as_deref(),
            qty,
            in_use_qty,
            idle_qty,
            scrap_qty,
            lost_qty,
        )?;

        let total_amount = mul2_opt(qty, price).or_else(|| num_from_val(input.get("totalAmount")).map(|x| calc_round2(Some(x))));
        let in_use_amount = mul2_opt(in_use_qty, price);
        let idle_amount = mul2_opt(idle_qty, price);
        let scrap_amount = mul2_opt(scrap_qty, price);
        let lost_amount = mul2_opt(lost_qty, price);
        let original_total = mul2_opt(qty, original_price);
        let transfer_out_amount = mul2_opt(qty, transfer_out_price);

        let unit = self
            .normalize_asset_unit(opt_str(input, &["unit"]).as_deref())
            .await?;
        let date = parse_date_ms(input.get("date"))?;
        let turnover_count = input.get("turnoverCount").and_then(|v| {
            if v.is_null() {
                None
            } else {
                v.as_i64()
            }
        });
        let id = opt_str(input, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let now = now_ms();

        sqlx::query(
            r#"INSERT INTO asset_ledgers (
                id, project_id, date, source_code, category_l1_code, category_focus_code,
                name, spec, unit, qty, price, total_amount, supplier_id, receive_unit,
                responsible, in_use_qty, idle_qty, scrap_qty, lost_qty,
                in_use_amount, idle_amount, scrap_amount, lost_amount, remark,
                turnover_count, original_price, original_total, transfer_out_price, transfer_out_amount,
                receipt_order_id, receipt_detail_id, version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(project_id)
        .bind(date)
        .bind(&source_code)
        .bind(opt_str(input, &["categoryL1Code"]))
        .bind(opt_str(input, &["categoryFocusCode"]))
        .bind(opt_str(input, &["name"]))
        .bind(opt_str(input, &["spec"]))
        .bind(&unit)
        .bind(qty)
        .bind(price)
        .bind(total_amount)
        .bind(opt_str(input, &["supplierId"]))
        .bind(opt_str(input, &["receiveUnit"]))
        .bind(opt_str(input, &["responsible"]))
        .bind(in_use_qty)
        .bind(idle_qty)
        .bind(scrap_qty)
        .bind(lost_qty)
        .bind(in_use_amount)
        .bind(idle_amount)
        .bind(scrap_amount)
        .bind(lost_amount)
        .bind(opt_str(input, &["remark"]))
        .bind(turnover_count)
        .bind(original_price)
        .bind(original_total)
        .bind(transfer_out_price)
        .bind(transfer_out_amount)
        .bind(opt_str(input, &["receiptOrderId"]))
        .bind(opt_str(input, &["receiptDetailId"]))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_asset(project_id, &id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建资产台账失败".into()))
    }

    pub async fn update_asset(
        &self,
        project_id: &str,
        id: &str,
        input: &Value,
    ) -> DomainResult<AssetLedger> {
        let existing = self
            .get_asset(project_id, id)
            .await?
            .ok_or_else(|| DomainError::NotFound("资产台账记录不存在".into()))?;
        let ver_raw = input
            .get("version")
            .ok_or_else(|| DomainError::Conflict("缺少数据版本号 version，请刷新后重试".into()))?;
        let ver = ver_raw
            .as_i64()
            .ok_or_else(|| DomainError::Conflict("数据版本号无效，请刷新后重试".into()))?;
        if ver != existing.version {
            return Err(DomainError::Conflict(
                "数据已被他人修改，请刷新后重试".into(),
            ));
        }

        let pick_s = |k: &str, prev: Option<String>| {
            if input.get(k).is_some() {
                opt_str(input, &[k])
            } else {
                prev
            }
        };
        let pick_f = |k: &str, prev: Option<f64>| {
            if input.get(k).is_some() {
                num_from_val(input.get(k))
            } else {
                prev
            }
        };

        let source_code = pick_s("sourceCode", existing.source_code);
        let qty = pick_f("qty", existing.qty);
        let price = pick_f("price", existing.price);
        let in_use_qty = pick_f("inUseQty", existing.in_use_qty);
        let idle_qty = pick_f("idleQty", existing.idle_qty);
        let scrap_qty = pick_f("scrapQty", existing.scrap_qty);
        let lost_qty = pick_f("lostQty", existing.lost_qty);
        let original_price = pick_f("originalPrice", existing.original_price);
        let transfer_out_price = pick_f("transferOutPrice", existing.transfer_out_price);

        validate_asset_quantities(
            source_code.as_deref(),
            qty,
            in_use_qty,
            idle_qty,
            scrap_qty,
            lost_qty,
        )?;

        let total_amount = mul2_opt(qty, price).or(existing.total_amount);
        let in_use_amount = mul2_opt(in_use_qty, price);
        let idle_amount = mul2_opt(idle_qty, price);
        let scrap_amount = mul2_opt(scrap_qty, price);
        let lost_amount = mul2_opt(lost_qty, price);
        let original_total = mul2_opt(qty, original_price);
        let transfer_out_amount = mul2_opt(qty, transfer_out_price);
        let unit = if input.get("unit").is_some() {
            self.normalize_asset_unit(opt_str(input, &["unit"]).as_deref())
                .await?
        } else {
            existing.unit
        };
        let date = if input.get("date").is_some() {
            parse_date_ms(input.get("date"))?
        } else {
            existing
                .date
                .as_deref()
                .and_then(|s| parse_date_ms(Some(&json!(s))).ok().flatten())
        };
        let turnover_count = if input.get("turnoverCount").is_some() {
            input.get("turnoverCount").and_then(|v| v.as_i64())
        } else {
            existing.turnover_count
        };
        let now = now_ms();

        let res = sqlx::query(
            r#"UPDATE asset_ledgers SET
                date = ?, source_code = ?, category_l1_code = ?, category_focus_code = ?,
                name = ?, spec = ?, unit = ?, qty = ?, price = ?, total_amount = ?,
                supplier_id = ?, receive_unit = ?, responsible = ?,
                in_use_qty = ?, idle_qty = ?, scrap_qty = ?, lost_qty = ?,
                in_use_amount = ?, idle_amount = ?, scrap_amount = ?, lost_amount = ?,
                remark = ?, turnover_count = ?, original_price = ?, original_total = ?,
                transfer_out_price = ?, transfer_out_amount = ?,
                version = version + 1, synced = 0, updated_at = ?
               WHERE id = ? AND project_id = ? AND version = ? AND deleted = 0"#,
        )
        .bind(date)
        .bind(source_code)
        .bind(pick_s("categoryL1Code", existing.category_l1_code))
        .bind(pick_s("categoryFocusCode", existing.category_focus_code))
        .bind(pick_s("name", existing.name))
        .bind(pick_s("spec", existing.spec))
        .bind(unit)
        .bind(qty)
        .bind(price)
        .bind(total_amount)
        .bind(pick_s("supplierId", existing.supplier_id))
        .bind(pick_s("receiveUnit", existing.receive_unit))
        .bind(pick_s("responsible", existing.responsible))
        .bind(in_use_qty)
        .bind(idle_qty)
        .bind(scrap_qty)
        .bind(lost_qty)
        .bind(in_use_amount)
        .bind(idle_amount)
        .bind(scrap_amount)
        .bind(lost_amount)
        .bind(pick_s("remark", existing.remark))
        .bind(turnover_count)
        .bind(original_price)
        .bind(original_total)
        .bind(transfer_out_price)
        .bind(transfer_out_amount)
        .bind(now)
        .bind(id)
        .bind(project_id)
        .bind(existing.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被他人修改，请刷新后重试".into()));
        }

        self.get_asset(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新资产台账失败".into()))
    }

    pub async fn delete_asset(&self, project_id: &str, id: &str) -> DomainResult<AssetLedger> {
        let item = self
            .get_asset(project_id, id)
            .await?
            .ok_or_else(|| DomainError::NotFound("资产台账记录不存在".into()))?;
        let now = now_ms();
        sqlx::query(
            "UPDATE asset_ledgers SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(item)
    }

    pub async fn asset_flow_summary(
        &self,
        project_id: &str,
        start_date: Option<&str>,
        end_date: Option<&str>,
    ) -> DomainResult<Value> {
        let start_ms = start_date
            .and_then(|s| parse_date_ms(Some(&json!(s))).ok().flatten());
        let end_ms = end_date
            .and_then(|s| parse_date_ms(Some(&json!(s))).ok().flatten())
            .map(|ms| if ms % 86_400_000 == 0 { ms + 86_399_999 } else { ms });

        let rows = sqlx::query(
            "SELECT source_code, qty, total_amount, date, created_at FROM asset_ledgers WHERE project_id = ? AND deleted = 0",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut in_qty = 0.0_f64;
        let mut in_amount = 0.0_f64;
        let mut out_qty = 0.0_f64;
        let mut out_amount = 0.0_f64;
        let mut fee_amount = 0.0_f64;
        let mut unknown_qty = 0.0_f64;
        let mut unknown_amount = 0.0_f64;
        let mut by_source: HashMap<String, (f64, f64)> = HashMap::new();

        for r in rows {
            let dt = r
                .try_get::<Option<i64>, _>("date")
                .ok()
                .flatten()
                .unwrap_or_else(|| r.try_get::<i64, _>("created_at").unwrap_or(0));
            if let Some(sm) = start_ms {
                if dt < sm {
                    continue;
                }
            }
            if let Some(em) = end_ms {
                if dt > em {
                    continue;
                }
            }
            let src = r
                .try_get::<Option<String>, _>("source_code")
                .ok()
                .flatten()
                .unwrap_or_else(|| "PURCHASE".into());
            let qty = r.try_get::<Option<f64>, _>("qty").ok().flatten().unwrap_or(0.0);
            let amt = r
                .try_get::<Option<f64>, _>("total_amount")
                .ok()
                .flatten()
                .unwrap_or(0.0);
            let entry = by_source.entry(src.clone()).or_default();
            entry.0 += qty;
            entry.1 += amt;

            match src.as_str() {
                "PURCHASE" | "TRANSFER_IN" => {
                    in_qty += qty;
                    in_amount += amt;
                }
                "TRANSFER_OUT" | "DISPOSE_SALE" | "DISPOSE_RENT" => {
                    out_qty += qty;
                    out_amount += amt;
                }
                "TRANSFER_IN_FEE" | "MAINTENANCE" => {
                    fee_amount += amt;
                }
                _ => {
                    unknown_qty += qty;
                    unknown_amount += amt;
                }
            }
        }

        let sources: Vec<Value> = by_source
            .into_iter()
            .map(|(k, (q, a))| {
                let dir = match k.as_str() {
                    "PURCHASE" | "TRANSFER_IN" => "IN",
                    "TRANSFER_OUT" | "DISPOSE_SALE" | "DISPOSE_RENT" => "OUT",
                    "TRANSFER_IN_FEE" | "MAINTENANCE" => "FEE",
                    _ => "UNKNOWN",
                };
                json!({
                    "sourceCode": k,
                    "direction": dir,
                    "qty": calc_round2(Some(q)),
                    "totalAmount": calc_round2(Some(a)),
                })
            })
            .collect();

        Ok(json!({
            "projectId": project_id,
            "inQty": calc_round2(Some(in_qty)),
            "inAmount": calc_round2(Some(in_amount)),
            "outQty": calc_round2(Some(out_qty)),
            "outAmount": calc_round2(Some(out_amount)),
            "netQty": calc_round2(Some(in_qty - out_qty)),
            "feeAmount": calc_round2(Some(fee_amount)),
            "unknownQty": calc_round2(Some(unknown_qty)),
            "unknownAmount": calc_round2(Some(unknown_amount)),
            "bySource": sources,
            "startDate": start_date,
            "endDate": end_date,
        }))
    }

    pub async fn export_assets_xlsx(&self, project_id: &str) -> DomainResult<Vec<u8>> {
        let (items, _) = self
            .list_assets(project_id, &json!({ "page": 1, "pageSize": 5000 }))
            .await?;
        let headers = [
            "日期",
            "来源",
            "一级分类",
            "重点类别",
            "资产名称",
            "规格型号",
            "单位",
            "数量",
            "单价",
            "总额",
            "领用单位",
            "责任人",
            "在用数量",
            "闲置数量",
            "报废数量",
            "丢失数量",
            "备注",
        ];
        let rows: Vec<Vec<String>> = items
            .into_iter()
            .map(|a| {
                vec![
                    a.date.unwrap_or_default(),
                    a.source_code.unwrap_or_default(),
                    a.category_l1_code.unwrap_or_default(),
                    a.category_focus_code.unwrap_or_default(),
                    a.name.unwrap_or_default(),
                    a.spec.unwrap_or_default(),
                    a.unit.unwrap_or_default(),
                    a.qty.map(|x| x.to_string()).unwrap_or_default(),
                    a.price.map(|x| x.to_string()).unwrap_or_default(),
                    a.total_amount.map(|x| x.to_string()).unwrap_or_default(),
                    a.receive_unit.unwrap_or_default(),
                    a.responsible.unwrap_or_default(),
                    a.in_use_qty.map(|x| x.to_string()).unwrap_or_default(),
                    a.idle_qty.map(|x| x.to_string()).unwrap_or_default(),
                    a.scrap_qty.map(|x| x.to_string()).unwrap_or_default(),
                    a.lost_qty.map(|x| x.to_string()).unwrap_or_default(),
                    a.remark.unwrap_or_default(),
                ]
            })
            .collect();
        crate::local::ooxml::write_xlsx("资产管理台账", &headers, &rows)
            .map_err(DomainError::Storage)
    }

    pub fn asset_template_xlsx(&self) -> DomainResult<Vec<u8>> {
        let headers = [
            "日期",
            "来源",
            "资产类别（一级）",
            "资产类别（重点关注）",
            "资产名称",
            "规格型号",
            "单位",
            "进/出场数量",
            "进/出场单价（金额）",
            "领用单位/部门",
            "责任人",
            "在用数量",
            "闲置数量",
            "报废数量",
            "丢失数量",
            "周转次数（含本次）",
            "原值单价",
            "调出物资本项目进场时单价",
            "备注",
        ];
        let sample = [
            "2026-09-01",
            "采购",
            "大型设备",
            "",
            "塔式起重机",
            "QTZ80",
            "台",
            "2",
            "5000.5",
            "一标段",
            "王强",
            "1",
            "1",
            "0",
            "0",
            "1",
            "6000",
            "0",
            "示例行：导入时自动忽略",
        ];
        crate::local::ooxml::write_xlsx(
            "数据",
            &headers,
            &[sample.iter().map(|s| s.to_string()).collect()],
        )
        .map_err(DomainError::Storage)
    }

    pub async fn validate_or_import_assets(
        &self,
        project_id: &str,
        bytes: &[u8],
        file_name: &str,
        dry_run: bool,
        user_id: &str,
        username: Option<&str>,
    ) -> DomainResult<Value> {
        let rows = crate::local::ooxml::read_xlsx_or_csv(bytes, file_name)
            .map_err(DomainError::BadRequest)?;
        if rows.is_empty() {
            return Err(DomainError::BadRequest("导入文件为空".into()));
        }
        let header_row = &rows[0];
        let col_idx = |names: &[&str], fallback: usize| -> Option<usize> {
            header_row
                .iter()
                .position(|h| names.iter().any(|n| h.trim() == *n))
                .or(if fallback < header_row.len() { Some(fallback) } else { None })
        };
        let mut data_rows = if rows.len() > 1 { &rows[1..] } else { &rows[..0] };
        if let Some(first) = data_rows.first() {
            let is_sample = first
                .iter()
                .any(|c| c.contains("示例行"))
                || (first.get(4).map(|s| s.trim()) == Some("塔式起重机")
                    && first.get(5).map(|s| s.trim()) == Some("QTZ80"));
            if is_sample {
                data_rows = &data_rows[1..];
            }
        }
        let is_19_col = header_row.iter().any(|h| h.contains("资产类别（一级）") || h.contains("进/出场数量"));
        let mut errors = Vec::new();
        let mut valid_items = Vec::new();
        for (idx, r) in data_rows.iter().enumerate() {
            let row_no = idx + 2;
            let opt_at = |i_opt: Option<usize>| {
                i_opt
                    .and_then(|i| r.get(i))
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
            };
            let name = if is_19_col {
                opt_at(col_idx(&["资产名称"], 4))
            } else {
                opt_at(col_idx(&["资产名称"], 3))
            }
            .unwrap_or("");
            if name.is_empty() {
                errors.push(json!({ "row": row_no, "message": "资产名称不能为空" }));
                continue;
            }
            let item = if is_19_col {
                json!({
                    "date": opt_at(col_idx(&["日期"], 0)),
                    "sourceCode": opt_at(col_idx(&["来源"], 1)).unwrap_or("PURCHASE"),
                    "categoryL1Code": opt_at(col_idx(&["资产类别（一级）"], 2)),
                    "categoryFocusCode": opt_at(col_idx(&["资产类别（重点关注）"], 3)),
                    "name": name,
                    "spec": opt_at(col_idx(&["规格型号"], 5)),
                    "unit": opt_at(col_idx(&["单位"], 6)),
                    "qty": opt_at(col_idx(&["进/出场数量"], 7)).and_then(|s| s.parse::<f64>().ok()),
                    "price": opt_at(col_idx(&["进/出场单价（金额）"], 8)).and_then(|s| s.parse::<f64>().ok()),
                    "receiveUnit": opt_at(col_idx(&["领用单位/部门"], 9)),
                    "responsible": opt_at(col_idx(&["责任人"], 10)),
                    "inUseQty": opt_at(col_idx(&["在用数量"], 11)).and_then(|s| s.parse::<f64>().ok()),
                    "idleQty": opt_at(col_idx(&["闲置数量"], 12)).and_then(|s| s.parse::<f64>().ok()),
                    "scrapQty": opt_at(col_idx(&["报废数量"], 13)).and_then(|s| s.parse::<f64>().ok()),
                    "lostQty": opt_at(col_idx(&["丢失数量"], 14)).and_then(|s| s.parse::<f64>().ok()),
                    "turnoverCount": opt_at(col_idx(&["周转次数（含本次）"], 15)).and_then(|s| s.parse::<i64>().ok()),
                    "originalPrice": opt_at(col_idx(&["原值单价"], 16)).and_then(|s| s.parse::<f64>().ok()),
                    "transferOutPrice": opt_at(col_idx(&["调出物资本项目进场时单价"], 17)).and_then(|s| s.parse::<f64>().ok()),
                    "remark": opt_at(col_idx(&["备注"], 18)),
                })
            } else {
                json!({
                    "date": opt_at(Some(0)),
                    "sourceCode": opt_at(Some(1)).unwrap_or("PURCHASE"),
                    "categoryL1Code": opt_at(Some(2)),
                    "name": name,
                    "spec": opt_at(Some(4)),
                    "unit": opt_at(Some(5)),
                    "qty": opt_at(Some(6)).and_then(|s| s.parse::<f64>().ok()),
                    "price": opt_at(Some(7)).and_then(|s| s.parse::<f64>().ok()),
                    "receiveUnit": opt_at(Some(8)),
                    "responsible": opt_at(Some(9)),
                    "inUseQty": opt_at(Some(10)).and_then(|s| s.parse::<f64>().ok()),
                    "idleQty": opt_at(Some(11)).and_then(|s| s.parse::<f64>().ok()),
                    "scrapQty": opt_at(Some(12)).and_then(|s| s.parse::<f64>().ok()),
                    "lostQty": opt_at(Some(13)).and_then(|s| s.parse::<f64>().ok()),
                    "remark": opt_at(Some(14)),
                })
            };
            valid_items.push((row_no, item));
        }

        if dry_run {
            let preview: Vec<Value> = valid_items.into_iter().map(|(_, v)| v).collect();
            return Ok(json!({
                "validateOnly": true,
                "total": data_rows.len(),
                "validCount": preview.len(),
                "errorCount": errors.len(),
                "errors": errors,
                "preview": preview,
            }));
        }

        let mut success_count = 0usize;
        for (row_no, item) in valid_items {
            match self.create_asset(project_id, &item).await {
                Ok(_) => success_count += 1,
                Err(e) => errors.push(json!({ "row": row_no, "message": e.to_string() })),
            }
        }
        let fail_count = errors.len();
        let _ = self
            .record_import_task(
                Some(project_id),
                user_id,
                username,
                "asset",
                Some("资产台账"),
                file_name,
                data_rows.len() as i64,
                success_count as i64,
                fail_count as i64,
                if fail_count == 0 {
                    "SUCCESS"
                } else {
                    "PARTIAL"
                },
                &errors,
            )
            .await;

        Ok(json!({
            "total": data_rows.len(),
            "created": success_count,
            "successCount": success_count,
            "failCount": fail_count,
            "errors": errors,
        }))
    }
}

impl AssetRepo for LocalStore {
    async fn list_assets(
        &self,
        project_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<AssetLedger>, i64)> {
        self.list_assets(project_id, query).await
    }

    async fn flow_summary(
        &self,
        project_id: &str,
        start_date: Option<&str>,
        end_date: Option<&str>,
    ) -> DomainResult<Value> {
        self.asset_flow_summary(project_id, start_date, end_date).await
    }
}
