//! 本地合同表存取与完整履约链业务（39 路由支撑）。

use super::migrations_batch2::*;
use super::*;
use crate::local::ooxml;
use serde_json::json;
use std::collections::{HashMap, HashSet};

pub(crate) const CONTRACT_SELECT_COLS: &str = "id, project_id, code, contract_code, name, type_code, sub_type_code, supplier_id, sign_date, amount, contract_amount, tax_rate_pct, payment_method_code, is_framework, is_supplement, parent_contract_id, year_seq, code_abbr_used, supplement_seq, supplement_type_code, change_amount, change_qty, change_effective_date, exec_status, status, template_id, form_data, material_description, technical_clause_id, quality_clause_id, payment_clause_id, acceptance_clause_id, signed_file_path, signed_file_name, signed_date, signed_remark, signed_at, supplier_snapshot, remark, payment_mode, monthly_rate, grace_days, interest_cap_ratio, created_by, task_id, archived_at, archived_by, version, created_at, updated_at";

pub(crate) fn push_contract_filters(
    q: &mut QueryBuilder<'_, Sqlite>,
    project_id: Option<&str>,
    keyword: Option<&str>,
) {
    if let Some(pid) = project_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND project_id = ");
        q.push_bind(pid.to_string());
    }
    if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR COALESCE(code, contract_code, '') LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
}

pub(crate) fn compute_supplement_delta(
    type_code: Option<&str>,
    supp_rows: &[(String, Option<f64>, Option<f64>, Option<f64>)],
    parent_rows: &[(String, Option<f64>, Option<f64>, Option<f64>)],
) -> (f64, f64) {
    let t = type_code.unwrap_or("").to_ascii_uppercase();
    let parent_map: HashMap<&str, (Option<f64>, Option<f64>, Option<f64>)> = parent_rows
        .iter()
        .map(|(mid, q, p, tot)| (mid.as_str(), (*q, *p, *tot)))
        .collect();
    if t == "PRICE_UP" || t == "PRICE_DOWN" {
        let mut amount = 0.0;
        for (mid, qty, pwt, tot) in supp_rows {
            if let Some((_, p_pwt, _)) = parent_map.get(mid.as_str()) {
                amount += (pwt.unwrap_or(0.0) - p_pwt.unwrap_or(0.0)) * qty.unwrap_or(0.0);
            } else {
                amount += tot.unwrap_or_else(|| pwt.unwrap_or(0.0) * qty.unwrap_or(0.0));
            }
        }
        return (cms_calc::calc_round2(Some(amount)), 0.0);
    }
    if t == "QTY_ADD" {
        let mut amount = 0.0;
        let mut qsum = 0.0;
        for (mid, qty, pwt, _) in supp_rows {
            let unit_price = parent_map
                .get(mid.as_str())
                .and_then(|(_, p_pwt, _)| *p_pwt)
                .unwrap_or_else(|| pwt.unwrap_or(0.0));
            let q = qty.unwrap_or(0.0);
            amount += unit_price * q;
            qsum += q;
        }
        return (
            cms_calc::calc_round2(Some(amount)),
            cms_calc::calc_round2(Some(qsum)),
        );
    }
    if t == "ITEM_ADD" {
        let mut amount = 0.0;
        let mut qsum = 0.0;
        for (_, qty, pwt, tot) in supp_rows {
            let q = qty.unwrap_or(0.0);
            amount += tot.unwrap_or_else(|| pwt.unwrap_or(0.0) * q);
            qsum += q;
        }
        return (
            cms_calc::calc_round2(Some(amount)),
            cms_calc::calc_round2(Some(qsum)),
        );
    }
    (0.0, 0.0)
}

fn resolve_effective_pay_ratio(
    exec_status: Option<&str>,
    payment_mode: Option<&str>,
    custom_ratio: Option<f64>,
) -> Option<f64> {
    if exec_status == Some("DONE_SETTLED") {
        return Some(100.0);
    }
    match payment_mode {
        Some("100") | Some("3382") => Some(100.0),
        Some("M65_1") | Some("M65_3") => Some(65.0),
        _ => custom_ratio.filter(|r| r.is_finite() && *r > 0.0),
    }
}

fn is_safe_file_url(u: &str) -> bool {
    let t = u.trim();
    if t.is_empty() {
        return false;
    }
    if t.starts_with('/') && !t.starts_with("//") {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn check_contract_amount(v: Option<f64>) -> DomainResult<()> {
    if let Some(a) = v {
        if !a.is_finite() {
            return Err(DomainError::BadRequest("合同金额不是有效数字".into()));
        }
        if a < 0.0 {
            return Err(DomainError::BadRequest("合同金额不能为负数".into()));
        }
        if a > 1e15 {
            return Err(DomainError::BadRequest("合同金额超过上限 1e15".into()));
        }
    }
    Ok(())
}

fn check_tax_rate_pct(v: Option<f64>) -> DomainResult<()> {
    if let Some(r) = v {
        if !r.is_finite() || r < 0.0 || r > 100.0 {
            return Err(DomainError::BadRequest(
                "税率请填百分数（13 表示 13%），取值范围 0~100".into(),
            ));
        }
    }
    Ok(())
}

fn check_payment_mode(mode: Option<&str>) -> DomainResult<()> {
    if let Some(m) = mode.filter(|s| !s.trim().is_empty()) {
        if !matches!(m, "100" | "3382" | "M65_1" | "M65_3" | "CUSTOM") {
            return Err(DomainError::BadRequest(format!(
                "付款安排「{}」不在可选范围内（100 / 3382 / M65_1 / M65_3 / CUSTOM）",
                m
            )));
        }
    }
    Ok(())
}

fn extract_year_seq(code: &str) -> Option<String> {
    let trimmed = code.trim();
    let tail_digits: String = trimmed
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if tail_digits.len() >= 6 {
        Some(tail_digits)
    } else {
        None
    }
}

pub(crate) fn row_to_ext(r: &SqliteRow) -> DomainResult<ContractExt> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(ContractExt {
        id: r.try_get("id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").map_err(db_err)?,
        finance_code: r.try_get("finance_code").ok().flatten(),
        procurement_src: r.try_get("procurement_src").ok().flatten(),
        is_direct_purchase: r.try_get("is_direct_purchase").ok().flatten(),
        bid_name: r.try_get("bid_name").ok().flatten(),
        current_pay_ratio: r.try_get("current_pay_ratio").ok().flatten(),
        settlement_pay_ratio: r.try_get("settlement_pay_ratio").ok().flatten(),
        supplier_category: r.try_get("supplier_category").ok().flatten(),
        bid_start_date: r.try_get("bid_start_date").ok().flatten(),
        bid_win_date: r.try_get("bid_win_date").ok().flatten(),
        disclosure_date: r.try_get("disclosure_date").ok().flatten(),
        complaint: r.try_get("complaint").ok().flatten(),
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
    })
}

pub(crate) fn row_to_fulfillment(r: &SqliteRow, today: NaiveDate) -> DomainResult<ContractFulfillment> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    let plan_date: Option<String> = r.try_get("plan_date").ok().flatten();
    let status_code: Option<String> = r.try_get("status_code").ok().flatten();
    let is_done = matches!(status_code.as_deref(), Some("DONE") | Some("SKIPPED"));
    let overdue = if is_done {
        false
    } else if let Some(pd) = plan_date.as_deref().and_then(parse_date_ymd) {
        pd < today
    } else {
        false
    };
    Ok(ContractFulfillment {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").map_err(db_err)?,
        name: r.try_get("name").map_err(db_err)?,
        plan_date,
        actual_date: r.try_get("actual_date").ok().flatten(),
        owner: r.try_get("owner").ok().flatten(),
        status_code,
        remark: r.try_get("remark").ok().flatten(),
        created_by: r.try_get("created_by").ok().flatten(),
        created_at: fmt_ms(created),
        version: r.try_get("version").map_err(db_err)?,
        updated_at: fmt_ms(updated),
        overdue: Some(overdue),
    })
}

impl LocalStore {
    pub(crate) async fn b2_get_sys_param(&self, key: &str, default_val: &str) -> String {
        let v: Option<String> =
            sqlx::query_scalar("SELECT value FROM sys_params WHERE key = ? AND deleted = 0 LIMIT 1")
                .bind(key)
                .fetch_optional(&self.pool)
                .await
                .ok()
                .flatten();
        v.filter(|s| !s.is_empty()).unwrap_or_else(|| default_val.to_string())
    }

    pub(crate) async fn b2_dict_options(&self, type_code: &str, ext_field1: Option<&str>) -> Vec<(String, String, Option<String>)> {
        let rows = if let Some(ef) = ext_field1.filter(|s| !s.trim().is_empty()) {
            sqlx::query(
                "SELECT item_code, item_name, ext_field1 FROM dict_items WHERE type_code = ? AND ext_field1 = ? AND status = 1 AND deleted = 0 ORDER BY sort_order ASC",
            )
            .bind(type_code)
            .bind(ef)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default()
        } else {
            sqlx::query(
                "SELECT item_code, item_name, ext_field1 FROM dict_items WHERE type_code = ? AND status = 1 AND deleted = 0 ORDER BY sort_order ASC",
            )
            .bind(type_code)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default()
        };
        rows.into_iter()
            .map(|r| {
                (
                    r.try_get::<String, _>("item_code").unwrap_or_default(),
                    r.try_get::<String, _>("item_name").unwrap_or_default(),
                    r.try_get::<Option<String>, _>("ext_field1").ok().flatten(),
                )
            })
            .collect()
    }

    pub(crate) async fn b2_project_start_day(&self, project_id: &str) -> u32 {
        let s: Option<String> = sqlx::query_scalar(
            "SELECT settlement_start_date FROM projects WHERE id = ? AND deleted = 0 LIMIT 1",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        start_day_of_date(s.as_deref())
    }

    pub(crate) async fn require_confirmed_daily(&self) -> bool {
        let v = self.b2_get_sys_param("settlement.require_confirmed", "true").await;
        v.to_ascii_lowercase() != "false"
    }

    pub(crate) async fn b2_contract_chain_ids(&self, contract_id: &str) -> DomainResult<Vec<String>> {
        let mut cur = contract_id.to_string();
        let mut root_id = cur.clone();
        for _ in 0..8 {
            let row = sqlx::query(
                "SELECT id, parent_contract_id FROM contracts WHERE id = ? AND deleted = 0",
            )
            .bind(&cur)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            let Some(r) = row else { break };
            let id: String = r.try_get("id").map_err(db_err)?;
            let parent: Option<String> = r.try_get("parent_contract_id").ok().flatten();
            root_id = id;
            match parent.filter(|s| !s.is_empty()) {
                Some(p) => cur = p,
                None => break,
            }
        }
        let children: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM contracts WHERE parent_contract_id = ? AND deleted = 0",
        )
        .bind(&root_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut ids = vec![root_id];
        for c in children {
            if !ids.contains(&c) {
                ids.push(c);
            }
        }
        Ok(ids)
    }

    pub(crate) async fn contract_chain_amount(&self, contract_id: &str) -> DomainResult<Option<f64>> {
        let ids = self.b2_contract_chain_ids(contract_id).await?;
        if ids.is_empty() {
            return Ok(None);
        }
        let root_id = &ids[0];
        let root_amt: Option<f64> = sqlx::query_scalar(
            "SELECT COALESCE(amount, contract_amount) FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(root_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .flatten();
        let Some(main_amt) = root_amt else {
            return Ok(None);
        };
        let mut supp_total = 0.0;
        for sid in ids.iter().skip(1) {
            let ca: Option<f64> = sqlx::query_scalar(
                "SELECT change_amount FROM contracts WHERE id = ? AND deleted = 0",
            )
            .bind(sid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .flatten();
            if let Some(v) = ca {
                supp_total += v;
            }
        }
        Ok(Some(cms_calc::calc_round2(Some(main_amt + supp_total))))
    }

    pub(crate) async fn b2_chain_settled_total(
        &self,
        contract_id: &str,
        exclude_id: Option<&str>,
    ) -> DomainResult<f64> {
        let ids = self.b2_contract_chain_ids(contract_id).await?;
        if ids.is_empty() {
            return Ok(0.0);
        }
        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT COALESCE(actual_amount, amount) AS amt FROM settlements WHERE deleted = 0 AND (status_code IS NULL OR status_code <> 'DRAFT') AND contract_id IN (",
        );
        for (i, id) in ids.iter().enumerate() {
            if i > 0 {
                q.push(", ");
            }
            q.push_bind(id.clone());
        }
        q.push(")");
        if let Some(ex) = exclude_id {
            q.push(" AND id <> ");
            q.push_bind(ex.to_string());
        }
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let vals: Vec<f64> = rows
            .iter()
            .filter_map(|r| r.try_get::<Option<f64>, _>("amt").ok().flatten())
            .collect();
        Ok(sum_amounts_2(&vals))
    }

    pub(crate) async fn assert_contract_writable(
        &self,
        contract_id: Option<&str>,
        action: &str,
    ) -> DomainResult<()> {
        let Some(cid) = contract_id.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        let row = sqlx::query(
            "SELECT archived_at, parent_contract_id FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(cid)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(());
        };
        let archived_at: Option<String> = r.try_get("archived_at").ok().flatten();
        if archived_at.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
            return Err(DomainError::BadRequest(format!(
                "合同已归档，不允许{}（单向归档已锁定写操作）",
                action
            )));
        }
        if let Some(pid) = r
            .try_get::<Option<String>, _>("parent_contract_id")
            .ok()
            .flatten()
            .filter(|s| !s.is_empty())
        {
            let p_arch: Option<String> = sqlx::query_scalar(
                "SELECT archived_at FROM contracts WHERE id = ? AND deleted = 0",
            )
            .bind(&pid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .flatten();
            if p_arch.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
                return Err(DomainError::BadRequest(format!(
                    "主合同已归档，不允许{}",
                    action
                )));
            }
        }
        Ok(())
    }

    pub(crate) async fn is_contract_archived(&self, contract_id: &str) -> bool {
        self.assert_contract_writable(Some(contract_id), "操作")
            .await
            .is_err()
    }

}

mod query;
mod mutate;
mod materials;
mod archive_ext;
mod fulfillment;

fn push_contract_extra_filters(q: &mut QueryBuilder<'_, Sqlite>, query: &HashMap<String, String>) {
    if let Some(v) = query.get("code").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND COALESCE(code, contract_code, '') LIKE ");
        q.push_bind(format!("%{}%", v));
    }
    if let Some(v) = query.get("name").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND name LIKE ");
        q.push_bind(format!("%{}%", v));
    }
    if let Some(v) = query.get("typeCode").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND type_code = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("supplierId").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND supplier_id = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("execStatus").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND exec_status = ");
        q.push_bind(v.to_string());
    }
    if let Some(sd) = query.get("startDate").and_then(|s| parse_date_ymd(s)) {
        q.push(" AND substr(sign_date, 1, 10) >= ");
        q.push_bind(format_ymd(sd));
    }
    if let Some(ed) = query.get("endDate").and_then(|s| parse_date_ymd(s)) {
        q.push(" AND substr(sign_date, 1, 10) <= ");
        q.push_bind(format_ymd(ed));
    }
}

fn push_published_filters(q: &mut QueryBuilder<'_, Sqlite>, query: &HashMap<String, String>) {
    if let Some(kw) = query.get("keyword").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR COALESCE(code, contract_code, '') LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
    if let Some(v) = query.get("supplierId").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND supplier_id = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("typeCode").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND type_code = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("execStatus").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND exec_status = ");
        q.push_bind(v.to_string());
    }
    if let Some(sd) = query.get("signDateStart").and_then(|s| parse_date_ymd(s)) {
        q.push(" AND substr(sign_date, 1, 10) >= ");
        q.push_bind(format_ymd(sd));
    }
    if let Some(ed) = query.get("signDateEnd").and_then(|s| parse_date_ymd(s)) {
        q.push(" AND substr(sign_date, 1, 10) <= ");
        q.push_bind(format_ymd(ed));
    }
}

fn parse_safe_attachments(val: Option<&Value>) -> DomainResult<Vec<(String, String, Option<i64>)>> {
    let Some(arr) = val.and_then(|v| v.as_array()) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for (i, a) in arr.iter().enumerate() {
        let url = a
            .get("url")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if url.is_empty() {
            return Err(DomainError::BadRequest(format!(
                "第 {} 个附件缺少文件地址",
                i + 1
            )));
        }
        if !is_safe_file_url(&url) {
            return Err(DomainError::BadRequest(format!(
                "第 {} 个附件的地址只能填站内路径（以 / 开头）或 http(s) 链接",
                i + 1
            )));
        }
        let file_name = a
            .get("fileName")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| "attachment".into());
        let size = json_i64(a.get("size"));
        out.push((file_name, url, size));
    }
    Ok(out)
}

impl ContractRepo for LocalStore {
    async fn list(
        &self,
        project_id: &str,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Contract>, i64)> {
        self.list_contracts(Some(project_id), keyword, page, page_size)
            .await
    }

    async fn get(&self, project_id: &str, id: &str) -> DomainResult<Option<Contract>> {
        let Some(c) = self.get_contract(id).await? else {
            return Ok(None);
        };
        if c.project_id == project_id {
            Ok(Some(c))
        } else {
            Ok(None)
        }
    }
}