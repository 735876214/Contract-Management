use chrono::{DateTime, Datelike, NaiveDate, Utc};
use cms_calc::{calc_mul_decimal, calc_round, calc_round2, calc_round4};
use cms_domain::entities::{
    LaborReceivingDoc, LaborReceivingSummary, MonthlyProfitLoss, MonthlyProfitLossDetail,
};
use cms_domain::ports::CostRepo;
use cms_domain::{DomainError, DomainResult};
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::HashMap;
use uuid::Uuid;

use super::{db_err, fmt_ms, now_ms, num_from_val, LocalStore};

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

fn is_valid_period(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() == 7
        && b[4] == b'-'
        && b[0..4].iter().all(|c| c.is_ascii_digit())
        && b[5..7].iter().all(|c| c.is_ascii_digit())
}

fn same_opt_num(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => (x - y).abs() < 1e-6,
        _ => false,
    }
}

pub(crate) fn row_to_lrd(r: &sqlx::sqlite::SqliteRow) -> LaborReceivingDoc {
    LaborReceivingDoc {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        doc_no: r.try_get("doc_no").unwrap_or_default(),
        subcontractor_id: r.try_get("subcontractor_id").unwrap_or_default(),
        subcontractor_name: r.try_get("subcontractor_name").unwrap_or_default(),
        period: r.try_get("period").unwrap_or_default(),
        contract_name: r.try_get::<Option<String>, _>("contract_name").ok().flatten().unwrap_or_default(),
        status: r.try_get("status").unwrap_or_else(|_| "DRAFT".into()),
        remark: r.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
        detail_count: r.try_get::<i64, _>("detail_count").ok(),
        created_by: r.try_get("created_by").ok().flatten(),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_lrs(r: &sqlx::sqlite::SqliteRow) -> LaborReceivingSummary {
    LaborReceivingSummary {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        doc_id: r.try_get("doc_id").unwrap_or_default(),
        subcontractor_id: r.try_get("subcontractor_id").unwrap_or_default(),
        subcontractor_name: r.try_get("subcontractor_name").unwrap_or_default(),
        period: r.try_get("period").unwrap_or_default(),
        material_name: r.try_get("material_name").unwrap_or_default(),
        spec: r.try_get::<Option<String>, _>("spec").ok().flatten().unwrap_or_default(),
        unit: r.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default(),
        unit_price: r.try_get("unit_price").ok().flatten(),
        design_qty_cum: r.try_get("design_qty_cum").ok().flatten(),
        loss_rate: r.try_get("loss_rate").ok().flatten(),
        return_qty: r.try_get("return_qty").ok().flatten(),
        stock_take_qty: r.try_get("stock_take_qty").ok().flatten(),
        remark: r.try_get("remark").ok().flatten(),
        created_by: r.try_get("created_by").ok().flatten(),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_mpl(r: &sqlx::sqlite::SqliteRow) -> MonthlyProfitLoss {
    MonthlyProfitLoss {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        period: r.try_get("period").unwrap_or_default(),
        six_savings_amount: r.try_get("six_savings_amount").ok().flatten(),
        total_deduct_amount: r.try_get("total_deduct_amount").ok().flatten(),
        remark: r.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
        detail_count: r.try_get::<i64, _>("detail_count").ok(),
        created_by: r.try_get("created_by").ok().flatten(),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_mpl_detail(r: &sqlx::sqlite::SqliteRow) -> MonthlyProfitLossDetail {
    MonthlyProfitLossDetail {
        id: r.try_get("id").unwrap_or_default(),
        profit_loss_id: r.try_get("profit_loss_id").unwrap_or_default(),
        sort_order: r.try_get("sort_order").unwrap_or(0),
        subcontractor_id: r.try_get("subcontractor_id").ok().flatten(),
        labor_team_name: r.try_get("labor_team_name").unwrap_or_default(),
        owner: r.try_get::<Option<String>, _>("owner").ok().flatten().unwrap_or_default(),
        material_name: r.try_get("material_name").unwrap_or_default(),
        spec: r.try_get::<Option<String>, _>("spec").ok().flatten().unwrap_or_default(),
        unit: r.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default(),
        unit_price: r.try_get("unit_price").ok().flatten(),
        entry_qty: r.try_get("entry_qty").ok().flatten(),
        design_qty: r.try_get("design_qty").ok().flatten(),
        loss_rate: r.try_get("loss_rate").ok().flatten(),
        theory_use_qty: r.try_get("theory_use_qty").ok().flatten(),
        actual_use_qty: r.try_get("actual_use_qty").ok().flatten(),
        stock_qty: r.try_get("stock_qty").ok().flatten(),
        save_over_qty: r.try_get("save_over_qty").ok().flatten(),
        save_over_amount: r.try_get("save_over_amount").ok().flatten(),
        save_rate: r.try_get("save_rate").ok().flatten(),
        deduct_amount: r.try_get("deduct_amount").ok().flatten(),
        remark: r.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
    }
}

#[derive(Default, Clone)]
struct ReceiptAgg {
    received_qty: f64,
    price_qty: f64,
    total_amount: f64,
}

#[derive(Default)]
struct SubcontractorReceipts {
    /// period -> ((material_name, spec, unit) -> ReceiptAgg), where period = "" means undated (order_date IS NULL)
    by_period: HashMap<String, HashMap<(String, String, String), ReceiptAgg>>,
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (ny, nm) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1)
        .unwrap()
        .signed_duration_since(NaiveDate::from_ymd_opt(year, month, 1).unwrap())
        .num_days() as u32
}

fn period_key_of(start_day: u32, order_date_ms: i64) -> Option<String> {
    let dt = DateTime::from_timestamp_millis(order_date_ms)?;
    let d = dt.date_naive();
    let y = d.year();
    let m = d.month();
    let this_start_day = start_day.clamp(1, 31).min(days_in_month(y, m));
    if d.day() >= this_start_day {
        if this_start_day == 1 {
            Some(format!("{:04}-{:02}", y, m))
        } else {
            let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            Some(format!("{:04}-{:02}", ny, nm))
        }
    } else {
        Some(format!("{:04}-{:02}", y, m))
    }
}

fn require_cost_version(input: &Value, expected: i64) -> DomainResult<()> {
    let raw = input
        .get("version")
        .ok_or_else(|| DomainError::Conflict("缺少数据版本号，请刷新后重试".into()))?;
    let v = raw
        .as_i64()
        .ok_or_else(|| DomainError::Conflict("数据版本号无效，请刷新后重试".into()))?;
    if v != expected {
        return Err(DomainError::Conflict(
            "数据已被他人修改，请刷新后重试".into(),
        ));
    }
    Ok(())
}

impl LocalStore {
    async fn cost_project_start_day(&self, project_id: &str) -> u32 {
        let ts: Option<i64> = sqlx::query_scalar(
            "SELECT settlement_start_date FROM projects WHERE id = ? AND deleted = 0",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()
        .flatten();
        ts.and_then(DateTime::from_timestamp_millis)
            .map(|dt| dt.date_naive().day())
            .unwrap_or(1)
    }

    async fn aggregate_receipt_for_subcontractor(
        &self,
        project_id: &str,
        subcontractor_id: &str,
        start_day: u32,
    ) -> DomainResult<SubcontractorReceipts> {
        let rows = sqlx::query(
            r#"SELECT o.order_date,
                      COALESCE(d.material_name,'') AS material_name,
                      COALESCE(d.spec_model,'') AS spec_model,
                      COALESCE(d.unit,'') AS unit,
                      d.received_qty,
                      d.price_before_tax
               FROM receipt_order_details d
               INNER JOIN receipt_orders o ON o.id = d.order_id
               WHERE o.project_id = ?
                 AND o.receiving_unit_type = 'SUBCONTRACTOR'
                 AND o.receiving_unit_id = ?
                 AND o.deleted = 0"#,
        )
        .bind(project_id)
        .bind(subcontractor_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        let mut out = SubcontractorReceipts::default();
        for r in rows {
            let mname = r.try_get::<String, _>("material_name").unwrap_or_default().trim().to_string();
            if mname.is_empty() {
                continue;
            }
            let spec = r.try_get::<String, _>("spec_model").unwrap_or_default().trim().to_string();
            let unit = r.try_get::<String, _>("unit").unwrap_or_default().trim().to_string();
            let Some(qty) = r.try_get::<Option<f64>, _>("received_qty").ok().flatten() else {
                continue;
            };
            let order_date: Option<i64> = r
                .try_get::<Option<i64>, _>("order_date")
                .ok()
                .flatten()
                .or_else(|| {
                    r.try_get::<Option<String>, _>("order_date")
                        .ok()
                        .flatten()
                        .and_then(|s| super::parse_date_ms(Some(&Value::String(s))).ok().flatten())
                });
            let period_key = match order_date {
                Some(ms) => match period_key_of(start_day, ms) {
                    Some(p) => p,
                    None => continue,
                },
                None => String::new(),
            };
            let price_before_tax: Option<f64> = r.try_get("price_before_tax").ok().flatten();

            let bucket = out.by_period.entry(period_key).or_default();
            let e = bucket.entry((mname, spec, unit)).or_default();
            e.received_qty += qty;
            if let Some(p) = price_before_tax {
                e.price_qty += qty;
                e.total_amount += qty * p;
            }
        }
        Ok(out)
    }

    fn avg_price_through(
        agg: &SubcontractorReceipts,
        target_period: &str,
    ) -> HashMap<(String, String, String), f64> {
        let mut totals: HashMap<(String, String, String), (f64, f64)> = HashMap::new();
        for (p, bucket) in &agg.by_period {
            if !p.is_empty() && p.as_str() > target_period {
                continue;
            }
            for (k, rec) in bucket {
                let entry = totals.entry(k.clone()).or_insert((0.0, 0.0));
                entry.0 += rec.total_amount;
                entry.1 += rec.price_qty;
            }
        }
        let mut out = HashMap::new();
        for (k, (tot, qty)) in totals {
            if qty.abs() > 1e-12 {
                out.insert(k, calc_round4(Some(tot / qty)));
            }
        }
        out
    }

    fn period_received_map(
        agg: &SubcontractorReceipts,
        target_period: &str,
    ) -> HashMap<(String, String, String), f64> {
        let mut out = HashMap::new();
        if let Some(bucket) = agg.by_period.get(target_period) {
            for (k, rec) in bucket {
                *out.entry(k.clone()).or_insert(0.0) += rec.received_qty;
            }
        }
        if let Some(undated) = agg.by_period.get("") {
            for (k, rec) in undated {
                *out.entry(k.clone()).or_insert(0.0) += rec.received_qty;
            }
        }
        out
    }

    pub async fn labor_receiving_options(&self, project_id: &str) -> DomainResult<Value> {
        let sub_rows = sqlx::query(
            "SELECT id, name FROM subcontractors WHERE (project_id = ? OR project_id IS NULL) AND deleted = 0 ORDER BY name ASC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let subcontractors: Vec<Value> = sub_rows
            .into_iter()
            .map(|r| {
                json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                })
            })
            .collect();

        let p_rows = sqlx::query(
            "SELECT DISTINCT period FROM labor_receiving_docs WHERE project_id = ? AND deleted = 0 ORDER BY period DESC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let periods: Vec<String> = p_rows
            .into_iter()
            .filter_map(|r| r.try_get::<String, _>("period").ok())
            .filter(|p| !p.is_empty())
            .collect();

        Ok(json!({ "subcontractors": subcontractors, "periods": periods }))
    }

    async fn next_lrd_doc_no(&self, project_id: &str, period: &str) -> String {
        let ym = period.replace('-', "");
        let ym_prefix = if ym.len() >= 6 {
            ym[..6].to_string()
        } else {
            let now = Utc::now();
            format!("{:04}{:02}", now.year(), now.month())
        };
        let prefix = format!("LRD-{}-", ym_prefix);
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT doc_no FROM labor_receiving_docs WHERE project_id = ? AND doc_no LIKE ?",
        )
        .bind(project_id)
        .bind(format!("{}%", prefix))
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let max_seq = rows
            .iter()
            .filter_map(|no| no.strip_prefix(&prefix)?.parse::<i64>().ok())
            .max()
            .unwrap_or(0);
        format!("{}{:04}", prefix, max_seq + 1)
    }

    pub async fn list_receiving_docs(
        &self,
        project_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<LaborReceivingDoc>, i64)> {
        let page = query.get("page").and_then(|v| v.as_i64()).unwrap_or(1).max(1);
        let page_size = query
            .get("pageSize")
            .and_then(|v| v.as_i64())
            .unwrap_or(20)
            .clamp(1, 500);
        let offset = (page - 1) * page_size;
        let period = opt_str(query, &["period"]);
        let status = opt_str(query, &["status"]);
        let subcontractor_id = opt_str(query, &["subcontractorId"]);
        let keyword = opt_str(query, &["keyword", "search"]).map(|s| format!("%{}%", s));

        let mut conds = vec!["d.project_id = ?".to_string(), "d.deleted = 0".to_string()];
        if period.is_some() {
            conds.push("d.period = ?".to_string());
        }
        if status.is_some() {
            conds.push("d.status = ?".to_string());
        }
        if subcontractor_id.is_some() {
            conds.push("d.subcontractor_id = ?".to_string());
        }
        if keyword.is_some() {
            conds.push("(d.doc_no LIKE ? OR d.subcontractor_name LIKE ? OR COALESCE(d.contract_name,'') LIKE ?)".to_string());
        }
        let where_sql = conds.join(" AND ");

        let count_sql = format!(
            "SELECT COUNT(*) FROM labor_receiving_docs d WHERE {}",
            where_sql
        );
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql).bind(project_id);
        if let Some(ref p) = period {
            cq = cq.bind(p);
        }
        if let Some(ref s) = status {
            cq = cq.bind(s);
        }
        if let Some(ref sid) = subcontractor_id {
            cq = cq.bind(sid);
        }
        if let Some(ref k) = keyword {
            cq = cq.bind(k).bind(k).bind(k);
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT d.*, (SELECT COUNT(*) FROM labor_receiving_summaries s WHERE s.doc_id = d.id) AS detail_count FROM labor_receiving_docs d WHERE {} ORDER BY d.updated_at DESC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql).bind(project_id);
        if let Some(ref p) = period {
            lq = lq.bind(p);
        }
        if let Some(ref s) = status {
            lq = lq.bind(s);
        }
        if let Some(ref sid) = subcontractor_id {
            lq = lq.bind(sid);
        }
        if let Some(ref k) = keyword {
            lq = lq.bind(k).bind(k).bind(k);
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok((rows.iter().map(row_to_lrd).collect(), total))
    }

    pub async fn create_receiving_doc(
        &self,
        project_id: &str,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<LaborReceivingDoc> {
        let subcontractor_id = opt_str(input, &["subcontractorId"])
            .ok_or_else(|| DomainError::BadRequest("请选择分包单位".into()))?;
        let period = opt_str(input, &["period"])
            .ok_or_else(|| DomainError::BadRequest("请选择结算期（YYYY-MM）".into()))?;
        if !is_valid_period(&period) {
            return Err(DomainError::BadRequest("结算期格式必须为 YYYY-MM".into()));
        }

        let sub_row = sqlx::query(
            "SELECT id, name, status FROM subcontractors WHERE id = ? AND (project_id = ? OR project_id IS NULL) AND deleted = 0",
        )
        .bind(&subcontractor_id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::BadRequest("所选分包单位不存在".into()))?;
        if sub_row.try_get::<i64, _>("status").unwrap_or(1) != 1 {
            return Err(DomainError::BadRequest("所选分包单位已停用".into()));
        }
        let sub_name: String = sub_row.try_get("name").unwrap_or_default();

        let dup: Option<String> = sqlx::query_scalar(
            "SELECT doc_no FROM labor_receiving_docs WHERE project_id = ? AND subcontractor_id = ? AND period = ? AND deleted = 0",
        )
        .bind(project_id)
        .bind(&subcontractor_id)
        .bind(&period)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if let Some(dno) = dup {
            return Err(DomainError::BadRequest(format!(
                "该分包单位 {} 期已有领用单据（{}）",
                period, dno
            )));
        }

        let id = opt_str(input, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let doc_no = self.next_lrd_doc_no(project_id, &period).await;
        let now = now_ms();

        sqlx::query(
            r#"INSERT INTO labor_receiving_docs (
                id, project_id, doc_no, subcontractor_id, subcontractor_name, period,
                contract_name, status, remark, created_by, version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, 'DRAFT', ?, ?, 0, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(project_id)
        .bind(&doc_no)
        .bind(&subcontractor_id)
        .bind(&sub_name)
        .bind(&period)
        .bind(opt_str(input, &["contractName"]))
        .bind(opt_str(input, &["remark"]))
        .bind(user_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM labor_receiving_docs WHERE id = ?")
            .bind(&id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(row_to_lrd(&row))
    }

    async fn build_prev_cum_map(
        &self,
        project_id: &str,
        subcontractor_id: &str,
        target_period: &str,
        agg: &SubcontractorReceipts,
    ) -> HashMap<(String, String, String), f64> {
        let hist_rows = sqlx::query(
            "SELECT period, material_name, spec, unit, return_qty FROM labor_receiving_summaries WHERE project_id = ? AND subcontractor_id = ? AND period < ? ORDER BY period ASC",
        )
        .bind(project_id)
        .bind(subcontractor_id)
        .bind(target_period)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        let mut periods: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut hist_by_period: HashMap<String, HashMap<(String, String, String), f64>> = HashMap::new();
        for r in hist_rows {
            let p: String = r.try_get("period").unwrap_or_default();
            if p.is_empty() || p.as_str() >= target_period {
                continue;
            }
            periods.insert(p.clone());
            let k = (
                r.try_get::<String, _>("material_name").unwrap_or_default().trim().to_string(),
                r.try_get::<Option<String>, _>("spec").ok().flatten().unwrap_or_default().trim().to_string(),
                r.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default().trim().to_string(),
            );
            let ret = r.try_get::<Option<f64>, _>("return_qty").ok().flatten().unwrap_or(0.0);
            hist_by_period.entry(p).or_default().insert(k, ret);
        }
        for p in agg.by_period.keys() {
            if !p.is_empty() && p.as_str() < target_period {
                periods.insert(p.clone());
            }
        }
        let mut cum: HashMap<(String, String, String), f64> = HashMap::new();
        for p in periods {
            let auto_map = agg.by_period.get(&p);
            let ret_map = hist_by_period.get(&p);
            let mut keys: std::collections::HashSet<(String, String, String)> = std::collections::HashSet::new();
            if let Some(m) = auto_map {
                keys.extend(m.keys().cloned());
            }
            if let Some(m) = ret_map {
                keys.extend(m.keys().cloned());
            }
            for k in keys {
                let rec_qty = auto_map.and_then(|m| m.get(&k)).map(|x| x.received_qty).unwrap_or(0.0);
                let ret_qty = ret_map.and_then(|m| m.get(&k)).copied().unwrap_or(0.0);
                *cum.entry(k).or_insert(0.0) += rec_qty - ret_qty;
            }
        }
        cum
    }

    pub async fn get_receiving_doc_detail(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Option<Value>> {
        let row = sqlx::query(
            "SELECT * FROM labor_receiving_docs WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let doc = row_to_lrd(&r);
        let start_day = self.cost_project_start_day(project_id).await;
        let agg = self
            .aggregate_receipt_for_subcontractor(project_id, &doc.subcontractor_id, start_day)
            .await?;
        let period_rec = Self::period_received_map(&agg, &doc.period);
        let avg_prices = Self::avg_price_through(&agg, &doc.period);
        let prev_cums = self
            .build_prev_cum_map(project_id, &doc.subcontractor_id, &doc.period, &agg)
            .await;

        let sum_rows = sqlx::query(
            "SELECT * FROM labor_receiving_summaries WHERE doc_id = ? ORDER BY material_name ASC, spec ASC",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut saved_map: HashMap<(String, String, String), LaborReceivingSummary> = HashMap::new();
        for sr in sum_rows {
            let s = row_to_lrs(&sr);
            let k = (s.material_name.trim().to_string(), s.spec.trim().to_string(), s.unit.trim().to_string());
            saved_map.insert(k, s);
        }

        let mut all_keys: std::collections::BTreeSet<(String, String, String)> = std::collections::BTreeSet::new();
        all_keys.extend(saved_map.keys().cloned());
        all_keys.extend(period_rec.keys().cloned());

        let mut details = Vec::new();
        for (sort_idx, k) in all_keys.into_iter().enumerate() {
            let saved = saved_map.get(&k);
            let received_qty = period_rec.get(&k).copied().map(|q| calc_round(Some(q), 3).unwrap_or(q));
            let unit_price = avg_prices.get(&k).copied().or_else(|| saved.and_then(|s| s.unit_price));
            let prev_cum = calc_round(Some(prev_cums.get(&k).copied().unwrap_or(0.0)), 3).unwrap_or(0.0);
            let return_qty = saved.and_then(|s| s.return_qty);
            let stock_take_qty = saved.and_then(|s| s.stock_take_qty);
            let design_qty_cum = saved.and_then(|s| s.design_qty_cum);
            let loss_rate = saved.and_then(|s| s.loss_rate);

            let net_qty = received_qty.and_then(|rec| calc_round(Some(rec - return_qty.unwrap_or(0.0)), 3));
            let used_cum = if prev_cum == 0.0 && net_qty.is_none() {
                None
            } else {
                calc_round(Some(prev_cum + net_qty.unwrap_or(0.0)), 3)
            };
            let actual_use = used_cum.and_then(|u| calc_round(Some(u - stock_take_qty.unwrap_or(0.0)), 3));
            let deduct_price = unit_price.map(|p| calc_round4(Some(p * 1.2)));
            let design_subtotal = design_qty_cum
                .and_then(|d| calc_round(Some(d * (1.0 + loss_rate.unwrap_or(0.0) / 100.0)), 3));
            let save_over = if design_subtotal.is_none() && actual_use.is_none() {
                None
            } else {
                calc_round(Some(actual_use.unwrap_or(0.0) - design_subtotal.unwrap_or(0.0)), 3)
            };
            let deduct_amount = match (save_over, deduct_price) {
                (Some(so), Some(dp)) => Some(if so > 0.0 { calc_round2(Some(so * dp)) } else { 0.0 }),
                _ => None,
            };
            let actual_loss_rate = match (actual_use, design_subtotal) {
                (Some(au), Some(ds)) if ds.abs() > 1e-12 => Some(calc_round4(Some((au - ds) / ds))),
                _ => None,
            };

            details.push(json!({
                "key": format!("{}::{}::{}", k.0, k.1, k.2),
                "sort": sort_idx,
                "id": saved.map(|s| json!(s.id)).unwrap_or(Value::Null),
                "version": saved.map(|s| s.version).unwrap_or(0),
                "prevCum": prev_cum,
                "materialName": k.0,
                "spec": k.1,
                "unit": k.2,
                "receivedQty": received_qty,
                "unitPrice": unit_price,
                "designQtyCum": design_qty_cum,
                "lossRate": loss_rate,
                "returnQty": return_qty,
                "stockTakeQty": stock_take_qty,
                "remark": saved.and_then(|s| s.remark.as_deref()).unwrap_or(""),
                "netQty": net_qty,
                "usedCum": used_cum,
                "actualUse": actual_use,
                "deductPrice": deduct_price,
                "designSubtotal": design_subtotal,
                "saveOver": save_over,
                "deductAmount": deduct_amount,
                "actualLossRate": actual_loss_rate,
            }));
        }

        let mut out = serde_json::to_value(doc).map_err(|e| DomainError::Internal(e.to_string()))?;
        if let Some(obj) = out.as_object_mut() {
            obj.insert("details".into(), Value::Array(details));
        }
        Ok(Some(out))
    }

    pub async fn update_receiving_doc(
        &self,
        project_id: &str,
        id: &str,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<Value> {
        let row = sqlx::query(
            "SELECT * FROM labor_receiving_docs WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("领用单据不存在".into()))?;
        let existing = row_to_lrd(&row);
        require_cost_version(input, existing.version)?;

        let now = now_ms();
        let contract_name = if input.get("contractName").is_some() {
            opt_str(input, &["contractName"])
        } else if existing.contract_name.is_empty() {
            None
        } else {
            Some(existing.contract_name.clone())
        };
        let remark = if input.get("remark").is_some() {
            opt_str(input, &["remark"])
        } else if existing.remark.is_empty() {
            None
        } else {
            Some(existing.remark.clone())
        };
        let status = if let Some(s) = opt_str(input, &["status"]) {
            if s != "DRAFT" && s != "COMPLETED" {
                return Err(DomainError::BadRequest(
                    "单据状态不合法（仅支持 DRAFT / COMPLETED）".into(),
                ));
            }
            s
        } else {
            existing.status.clone()
        };

        sqlx::query(
            "UPDATE labor_receiving_docs SET contract_name = ?, status = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(&contract_name)
        .bind(&status)
        .bind(&remark)
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        if let Some(details) = input.get("details").and_then(|v| v.as_array()) {
            for d in details {
                let Some(material_name) = opt_str(d, &["materialName"]) else {
                    continue;
                };
                let spec = opt_str(d, &["spec"]).unwrap_or_default();
                let unit = opt_str(d, &["unit"]).unwrap_or_default();
                let sid = Uuid::new_v4().simple().to_string();
                sqlx::query(
                    r#"INSERT INTO labor_receiving_summaries (
                        id, project_id, doc_id, subcontractor_id, subcontractor_name, period,
                        material_name, spec, unit, unit_price, price_overridden,
                        design_qty_cum, loss_rate, return_qty, stock_take_qty, remark,
                        created_by, version, created_at, updated_at
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, 0, ?, ?, ?, ?, ?, ?, 0, ?, ?)
                    ON CONFLICT(doc_id, material_name, spec, unit) DO UPDATE SET
                        design_qty_cum = excluded.design_qty_cum,
                        loss_rate = excluded.loss_rate,
                        return_qty = excluded.return_qty,
                        stock_take_qty = excluded.stock_take_qty,
                        remark = excluded.remark,
                        version = labor_receiving_summaries.version + 1,
                        updated_at = excluded.updated_at"#,
                )
                .bind(&sid)
                .bind(project_id)
                .bind(id)
                .bind(&existing.subcontractor_id)
                .bind(&existing.subcontractor_name)
                .bind(&existing.period)
                .bind(&material_name)
                .bind(&spec)
                .bind(&unit)
                .bind(num_from_val(d.get("designQtyCum")))
                .bind(num_from_val(d.get("lossRate")))
                .bind(num_from_val(d.get("returnQty")))
                .bind(num_from_val(d.get("stockTakeQty")))
                .bind(opt_str(d, &["remark"]))
                .bind(user_id)
                .bind(now)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            }
        }

        self.get_receiving_doc_detail(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新领用单据失败".into()))
    }

    pub async fn delete_receiving_doc(&self, project_id: &str, id: &str) -> DomainResult<bool> {
        let _ = sqlx::query(
            "SELECT id FROM labor_receiving_docs WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("领用单据不存在".into()))?;
        sqlx::query("DELETE FROM labor_receiving_summaries WHERE doc_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        let now = now_ms();
        sqlx::query(
            "UPDATE labor_receiving_docs SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    pub async fn export_receiving_doc_xlsx(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<(Vec<u8>, String)> {
        let detail = self
            .get_receiving_doc_detail(project_id, id)
            .await?
            .ok_or_else(|| DomainError::NotFound("领用单据不存在".into()))?;
        let doc_no = detail["docNo"].as_str().unwrap_or("LRD");
        let sub_name = detail["subcontractorName"].as_str().unwrap_or("分包单位");
        let period = detail["period"].as_str().unwrap_or("");
        let rows_val = detail["details"].as_array().cloned().unwrap_or_default();

        let rows: Vec<Vec<String>> = rows_val
            .iter()
            .map(|r| {
                vec![
                    r["materialName"].as_str().unwrap_or_default().to_string(),
                    r["spec"].as_str().unwrap_or_default().to_string(),
                    r["unit"].as_str().unwrap_or_default().to_string(),
                    r["receivedQty"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                    r["unitPrice"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                    r["designQtyCum"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                    r["lossRate"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                    r["returnQty"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                    r["stockTakeQty"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                ]
            })
            .collect();

        let xlsx = crate::local::ooxml::write_xlsx_multi(&[
            (
                "盘点表",
                vec!["材料名称", "规格", "单位", "领用数量", "均价", "设计量", "损耗率%", "退库", "盘点"],
                rows.clone(),
            ),
            (
                "月度汇总",
                vec!["材料名称", "规格", "单位", "领用数量", "均价", "设计量", "损耗率%", "退库", "盘点"],
                rows.clone(),
            ),
            (
                "节超分析",
                vec!["材料名称", "规格", "单位", "领用数量", "均价", "设计量", "损耗率%", "退库", "盘点"],
                rows,
            ),
        ])
        .map_err(DomainError::Storage)?;
        let fname = format!("分包领用汇总_{}_{}_{}.xlsx", sub_name, period, doc_no);
        Ok((xlsx, fname))
    }

    // ---------- Monthly Profit & Loss ----------

    pub async fn list_profit_losses(
        &self,
        project_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<MonthlyProfitLoss>, i64)> {
        let page = query.get("page").and_then(|v| v.as_i64()).unwrap_or(1).max(1);
        let page_size = query
            .get("pageSize")
            .and_then(|v| v.as_i64())
            .unwrap_or(20)
            .clamp(1, 500);
        let offset = (page - 1) * page_size;
        let period = opt_str(query, &["period"]);

        let mut conds = vec!["m.project_id = ?".to_string(), "m.deleted = 0".to_string()];
        if period.is_some() {
            conds.push("m.period = ?".to_string());
        }
        let where_sql = conds.join(" AND ");

        let count_sql = format!(
            "SELECT COUNT(*) FROM monthly_profit_losses m WHERE {}",
            where_sql
        );
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql).bind(project_id);
        if let Some(ref p) = period {
            cq = cq.bind(p);
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT m.*, (SELECT COUNT(*) FROM monthly_profit_loss_details d WHERE d.profit_loss_id = m.id) AS detail_count FROM monthly_profit_losses m WHERE {} ORDER BY m.period DESC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql).bind(project_id);
        if let Some(ref p) = period {
            lq = lq.bind(p);
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok((rows.iter().map(row_to_mpl).collect(), total))
    }

    pub async fn get_profit_loss_detail(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Option<Value>> {
        let row = sqlx::query(
            "SELECT * FROM monthly_profit_losses WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let mpl = row_to_mpl(&r);
        let det_rows = sqlx::query(
            "SELECT * FROM monthly_profit_loss_details WHERE profit_loss_id = ? ORDER BY labor_team_name ASC, sort_order ASC",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let details: Vec<MonthlyProfitLossDetail> =
            det_rows.iter().map(row_to_mpl_detail).collect();
        let mut val = serde_json::to_value(mpl).map_err(|e| DomainError::Internal(e.to_string()))?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert(
                "details".into(),
                serde_json::to_value(details).unwrap_or(Value::Array(vec![])),
            );
        }
        Ok(Some(val))
    }

    async fn build_profit_loss_snapshot_rows(
        &self,
        profit_loss_id: &str,
        project_id: &str,
        period: &str,
        prev_manual: &HashMap<(String, String, String, String), (String, Option<f64>, String)>,
    ) -> DomainResult<()> {
        let subs = sqlx::query(
            "SELECT id, name FROM subcontractors WHERE (project_id = ? OR project_id IS NULL) AND deleted = 0 ORDER BY name ASC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        let start_day = self.cost_project_start_day(project_id).await;
        let now = now_ms();
        let mut sort_idx = 0_i64;

        for sub in subs {
            let sub_id: String = sub.try_get("id").unwrap_or_default();
            let sub_name: String = sub.try_get("name").unwrap_or_default();
            let agg = self
                .aggregate_receipt_for_subcontractor(project_id, &sub_id, start_day)
                .await?;
            let period_rec = Self::period_received_map(&agg, period);
            let avg_prices = Self::avg_price_through(&agg, period);
            let prev_cums = self
                .build_prev_cum_map(project_id, &sub_id, period, &agg)
                .await;

            let sum_rows = sqlx::query(
                r#"SELECT s.material_name, s.spec, s.unit,
                          s.design_qty_cum, s.loss_rate, s.return_qty, s.stock_take_qty, s.remark
                   FROM labor_receiving_docs d
                   INNER JOIN labor_receiving_summaries s ON s.doc_id = d.id
                   WHERE d.project_id = ? AND d.subcontractor_id = ? AND d.period = ? AND d.deleted = 0"#,
            )
            .bind(project_id)
            .bind(&sub_id)
            .bind(period)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();

            struct SavedSum {
                design_qty_cum: Option<f64>,
                loss_rate: Option<f64>,
                return_qty: Option<f64>,
                stock_take_qty: Option<f64>,
                remark: String,
            }
            let mut saved_map: HashMap<(String, String, String), SavedSum> = HashMap::new();
            for sr in sum_rows {
                let k = (
                    sr.try_get::<String, _>("material_name").unwrap_or_default().trim().to_string(),
                    sr.try_get::<Option<String>, _>("spec").ok().flatten().unwrap_or_default().trim().to_string(),
                    sr.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default().trim().to_string(),
                );
                saved_map.insert(
                    k,
                    SavedSum {
                        design_qty_cum: sr.try_get("design_qty_cum").ok().flatten(),
                        loss_rate: sr.try_get("loss_rate").ok().flatten(),
                        return_qty: sr.try_get("return_qty").ok().flatten(),
                        stock_take_qty: sr.try_get("stock_take_qty").ok().flatten(),
                        remark: sr.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
                    },
                );
            }

            let mut all_keys: std::collections::BTreeSet<(String, String, String)> =
                std::collections::BTreeSet::new();
            all_keys.extend(saved_map.keys().cloned());
            all_keys.extend(period_rec.keys().cloned());
            all_keys.extend(prev_cums.keys().cloned());

            for (mat, spec, unit) in all_keys {
                if mat.is_empty() {
                    continue;
                }
                let k = (mat.clone(), spec.clone(), unit.clone());
                let saved = saved_map.get(&k);
                let received_qty = period_rec.get(&k).copied();
                let unit_price = avg_prices.get(&k).copied();
                let prev_cum = prev_cums.get(&k).copied().unwrap_or(0.0);
                let return_qty = saved.and_then(|s| s.return_qty);
                let stock_qty = saved.and_then(|s| s.stock_take_qty);
                let design_qty = saved.and_then(|s| s.design_qty_cum);
                let loss_rate = saved.and_then(|s| s.loss_rate);

                let net_qty = received_qty.and_then(|rec| calc_round(Some(rec - return_qty.unwrap_or(0.0)), 3));
                let entry_qty = if prev_cum == 0.0 && net_qty.is_none() {
                    None
                } else {
                    calc_round(Some(prev_cum + net_qty.unwrap_or(0.0)), 3)
                };
                let actual_use_qty = entry_qty.and_then(|e| calc_round(Some(e - stock_qty.unwrap_or(0.0)), 3));
                let theory_use_qty = design_qty
                    .and_then(|dq| calc_round(Some(dq * (1.0 + loss_rate.unwrap_or(0.0) / 100.0)), 3));
                let save_over_qty = if theory_use_qty.is_none() && actual_use_qty.is_none() {
                    None
                } else {
                    calc_round(Some(actual_use_qty.unwrap_or(0.0) - theory_use_qty.unwrap_or(0.0)), 3)
                };
                let save_over_amount = match (save_over_qty, unit_price) {
                    (Some(q), Some(p)) => calc_mul_decimal(&q.to_string(), &p.to_string(), 2),
                    _ => None,
                };
                let save_rate = match (save_over_qty, theory_use_qty) {
                    (Some(q), Some(t)) if t.abs() > 1e-12 => Some(calc_round4(Some(q / t))),
                    _ => None,
                };

                let manual_key = (sub_id.clone(), mat.clone(), spec.clone(), unit.clone());
                let (owner, deduct_amount, remark) = prev_manual
                    .get(&manual_key)
                    .cloned()
                    .unwrap_or_else(|| {
                        (
                            String::new(),
                            None,
                            saved.map(|s| s.remark.clone()).unwrap_or_default(),
                        )
                    });

                let did = Uuid::new_v4().simple().to_string();
                sqlx::query(
                    r#"INSERT INTO monthly_profit_loss_details (
                        id, profit_loss_id, sort_order, subcontractor_id, labor_team_name, owner,
                        material_name, spec, unit, unit_price, entry_qty, design_qty, loss_rate,
                        theory_use_qty, actual_use_qty, stock_qty, save_over_qty, save_over_amount,
                        save_rate, deduct_amount, remark, created_at, updated_at
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
                )
                .bind(&did)
                .bind(profit_loss_id)
                .bind(sort_idx)
                .bind(&sub_id)
                .bind(&sub_name)
                .bind(&owner)
                .bind(&mat)
                .bind(&spec)
                .bind(&unit)
                .bind(unit_price)
                .bind(entry_qty)
                .bind(design_qty)
                .bind(loss_rate)
                .bind(theory_use_qty)
                .bind(actual_use_qty)
                .bind(stock_qty)
                .bind(save_over_qty)
                .bind(save_over_amount)
                .bind(save_rate)
                .bind(deduct_amount)
                .bind(&remark)
                .bind(now)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
                sort_idx += 1;
            }
        }
        Ok(())
    }

    pub async fn create_profit_loss(
        &self,
        project_id: &str,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<Value> {
        let period = opt_str(input, &["period"])
            .ok_or_else(|| DomainError::BadRequest("请选择结算期（YYYY-MM）".into()))?;
        if !is_valid_period(&period) {
            return Err(DomainError::BadRequest("结算期格式必须为 YYYY-MM".into()));
        }
        let dup: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM monthly_profit_losses WHERE project_id = ? AND period = ? AND deleted = 0",
        )
        .bind(project_id)
        .bind(&period)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        if dup > 0 {
            return Err(DomainError::BadRequest(format!(
                "该结算期（{}）已有盈亏分析记录",
                period
            )));
        }

        let id = opt_str(input, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let now = now_ms();
        let six_savings = num_from_val(input.get("sixSavingsAmount")).map(|x| calc_round2(Some(x)));
        let total_deduct = num_from_val(input.get("totalDeductAmount")).map(|x| calc_round2(Some(x)));

        sqlx::query(
            r#"INSERT INTO monthly_profit_losses (
                id, project_id, period, six_savings_amount, total_deduct_amount, remark,
                created_by, version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(project_id)
        .bind(&period)
        .bind(six_savings)
        .bind(total_deduct)
        .bind(opt_str(input, &["remark"]))
        .bind(user_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let empty_manual = HashMap::new();
        self.build_profit_loss_snapshot_rows(&id, project_id, &period, &empty_manual)
            .await?;

        self.get_profit_loss_detail(project_id, &id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建月度盈亏分析失败".into()))
    }

    pub async fn update_profit_loss(
        &self,
        project_id: &str,
        id: &str,
        input: &Value,
    ) -> DomainResult<Value> {
        let row = sqlx::query(
            "SELECT * FROM monthly_profit_losses WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("月度盈亏分析记录不存在".into()))?;
        let current = row_to_mpl(&row);
        require_cost_version(input, current.version)?;

        // Validate detail rows first BEFORE mutating header/version
        let mut detail_patches: Vec<(String, Option<Option<String>>, Option<f64>, Option<Option<String>>)> =
            Vec::new();
        if let Some(details) = input.get("details").and_then(|v| v.as_array()) {
            for d in details {
                let Some(did) = d.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                let existing_row = sqlx::query(
                    "SELECT * FROM monthly_profit_loss_details WHERE id = ? AND profit_loss_id = ?",
                )
                .bind(did)
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                let Some(er) = existing_row else {
                    continue;
                };
                let ed = row_to_mpl_detail(&er);

                let snapshot_checks = [
                    ("unitPrice", ed.unit_price),
                    ("entryQty", ed.entry_qty),
                    ("designQty", ed.design_qty),
                    ("lossRate", ed.loss_rate),
                    ("theoryUseQty", ed.theory_use_qty),
                    ("actualUseQty", ed.actual_use_qty),
                    ("stockQty", ed.stock_qty),
                    ("saveOverQty", ed.save_over_qty),
                    ("saveOverAmount", ed.save_over_amount),
                    ("saveRate", ed.save_rate),
                ];
                for (field, cur_val) in snapshot_checks {
                    if d.get(field).is_some() {
                        let req_val = num_from_val(d.get(field));
                        if !same_opt_num(req_val, cur_val) {
                            return Err(DomainError::BadRequest(
                                "盈亏明细的数量/单价/金额是快照派生物，不允许手改；请修改源单据后重新抓取".into(),
                            ));
                        }
                    }
                }
                let owner = if d.get("owner").is_some() {
                    Some(opt_str(d, &["owner"]))
                } else {
                    None
                };
                let deduct = if d.get("deductAmount").is_some() {
                    num_from_val(d.get("deductAmount")).map(|x| calc_round2(Some(x)))
                } else {
                    ed.deduct_amount
                };
                let remark = if d.get("remark").is_some() {
                    Some(opt_str(d, &["remark"]))
                } else {
                    None
                };
                detail_patches.push((did.to_string(), owner, deduct, remark));
            }
        }

        let six_savings = if input.get("sixSavingsAmount").is_some() {
            num_from_val(input.get("sixSavingsAmount")).map(|x| calc_round2(Some(x)))
        } else {
            current.six_savings_amount
        };
        let total_deduct = if input.get("totalDeductAmount").is_some() {
            num_from_val(input.get("totalDeductAmount")).map(|x| calc_round2(Some(x)))
        } else {
            current.total_deduct_amount
        };
        let remark = if input.get("remark").is_some() {
            opt_str(input, &["remark"])
        } else if current.remark.is_empty() {
            None
        } else {
            Some(current.remark.clone())
        };
        let now = now_ms();

        sqlx::query(
            "UPDATE monthly_profit_losses SET six_savings_amount = ?, total_deduct_amount = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(six_savings)
        .bind(total_deduct)
        .bind(remark)
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        for (did, owner_opt, deduct, dremark_opt) in detail_patches {
            let mut set_parts = vec!["deduct_amount = ?".to_string(), "updated_at = ?".to_string()];
            if owner_opt.is_some() {
                set_parts.push("owner = ?".to_string());
            }
            if dremark_opt.is_some() {
                set_parts.push("remark = ?".to_string());
            }
            let sql = format!(
                "UPDATE monthly_profit_loss_details SET {} WHERE id = ? AND profit_loss_id = ?",
                set_parts.join(", ")
            );
            let mut q = sqlx::query(&sql).bind(deduct).bind(now);
            if let Some(ov) = owner_opt {
                q = q.bind(ov);
            }
            if let Some(rv) = dremark_opt {
                q = q.bind(rv);
            }
            q.bind(&did)
                .bind(id)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
        }

        self.get_profit_loss_detail(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新月度盈亏分析失败".into()))
    }

    pub async fn re_snapshot_profit_loss(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Value> {
        let row = sqlx::query(
            "SELECT * FROM monthly_profit_losses WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("月度盈亏分析记录不存在".into()))?;
        let current = row_to_mpl(&row);

        let old_rows = sqlx::query("SELECT * FROM monthly_profit_loss_details WHERE profit_loss_id = ?")
            .bind(id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        let mut prev_manual = HashMap::new();
        for r in old_rows {
            let d = row_to_mpl_detail(&r);
            let k = (
                d.subcontractor_id.unwrap_or_default(),
                d.material_name,
                d.spec,
                d.unit,
            );
            prev_manual.insert(k, (d.owner, d.deduct_amount, d.remark));
        }

        sqlx::query("DELETE FROM monthly_profit_loss_details WHERE profit_loss_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

        self.build_profit_loss_snapshot_rows(id, project_id, &current.period, &prev_manual)
            .await?;

        sqlx::query(
            "UPDATE monthly_profit_losses SET version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now_ms())
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_profit_loss_detail(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("重新抓取失败".into()))
    }

    pub async fn delete_profit_loss(&self, project_id: &str, id: &str) -> DomainResult<bool> {
        let _ = sqlx::query(
            "SELECT id FROM monthly_profit_losses WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("月度盈亏分析记录不存在".into()))?;
        sqlx::query("DELETE FROM monthly_profit_loss_details WHERE profit_loss_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        let now = now_ms();
        sqlx::query(
            "UPDATE monthly_profit_losses SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    pub async fn export_profit_loss_xlsx(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<(Vec<u8>, String)> {
        let data = self
            .get_profit_loss_detail(project_id, id)
            .await?
            .ok_or_else(|| DomainError::NotFound("月度盈亏分析记录不存在".into()))?;
        let period = data["period"].as_str().unwrap_or("");
        let cover_rows = vec![
            vec!["结算期".into(), period.to_string()],
            vec![
                "六项降本创效金额".into(),
                data["sixSavingsAmount"]
                    .as_f64()
                    .map(|x| x.to_string())
                    .unwrap_or_default(),
            ],
            vec![
                "劳务计价累计扣款".into(),
                data["totalDeductAmount"]
                    .as_f64()
                    .map(|x| x.to_string())
                    .unwrap_or_default(),
            ],
            vec![
                "备注".into(),
                data["remark"].as_str().unwrap_or_default().to_string(),
            ],
        ];
        let details = data["details"].as_array().cloned().unwrap_or_default();
        let detail_rows: Vec<Vec<String>> = details
            .iter()
            .map(|d| {
                vec![
                    d["laborTeamName"].as_str().unwrap_or_default().to_string(),
                    d["owner"].as_str().unwrap_or_default().to_string(),
                    d["materialName"].as_str().unwrap_or_default().to_string(),
                    d["spec"].as_str().unwrap_or_default().to_string(),
                    d["unit"].as_str().unwrap_or_default().to_string(),
                    d["unitPrice"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                    d["entryQty"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                    d["designQty"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                    d["theoryUseQty"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                    d["actualUseQty"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                    d["saveOverQty"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                    d["saveOverAmount"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                    d["deductAmount"].as_f64().map(|x| x.to_string()).unwrap_or_default(),
                ]
            })
            .collect();

        let xlsx = crate::local::ooxml::write_xlsx_multi(&[
            ("封面", vec!["指标", "数值"], cover_rows),
            (
                "明细表",
                vec![
                    "劳务队", "责任人", "材料名称", "规格", "单位", "单价", "进场量", "设计量",
                    "理论消耗", "实际消耗", "节超数量", "节超金额", "扣款金额",
                ],
                detail_rows.clone(),
            ),
            (
                "汇总表",
                vec![
                    "劳务队", "责任人", "材料名称", "规格", "单位", "单价", "进场量", "设计量",
                    "理论消耗", "实际消耗", "节超数量", "节超金额", "扣款金额",
                ],
                detail_rows,
            ),
        ])
        .map_err(DomainError::Storage)?;
        Ok((xlsx, format!("月度盈亏分析_{}.xlsx", period)))
    }
}

impl CostRepo for LocalStore {
    async fn list_receiving_docs(
        &self,
        project_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<LaborReceivingDoc>, i64)> {
        self.list_receiving_docs(project_id, query).await
    }

    async fn list_profit_losses(
        &self,
        project_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<MonthlyProfitLoss>, i64)> {
        self.list_profit_losses(project_id, query).await
    }
}
