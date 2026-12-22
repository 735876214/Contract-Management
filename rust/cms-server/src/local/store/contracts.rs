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

    pub async fn list_contracts(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Contract>, i64)> {
        self.list_contracts_filtered(project_id, keyword, &HashMap::new(), page, page_size)
            .await
    }

    pub async fn list_contracts_filtered(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Contract>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM contracts WHERE deleted = 0");
        push_contract_filters(&mut cq, project_id, keyword);
        push_contract_extra_filters(&mut cq, query);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let sql = format!("SELECT {} FROM contracts WHERE deleted = 0", CONTRACT_SELECT_COLS);
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(sql);
        push_contract_filters(&mut q, project_id, keyword);
        push_contract_extra_filters(&mut q, query);
        q.push(" ORDER BY created_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut list: Vec<Contract> = rows
            .iter()
            .map(row_to_contract)
            .collect::<DomainResult<Vec<_>>>()?;
        for c in &mut list {
            self.hydrate_contract_list_relations(c).await?;
        }
        Ok((list, total))
    }

    async fn hydrate_contract_list_relations(&self, c: &mut Contract) -> DomainResult<()> {
        if let Some(sid) = &c.supplier_id {
            if let Some(sr) = sqlx::query(
                "SELECT id, name, legal_person, contact_name, contact_phone FROM suppliers WHERE id = ? AND deleted = 0",
            )
            .bind(sid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            {
                c.supplier = Some(json!({
                    "id": sr.try_get::<String, _>("id").unwrap_or_default(),
                    "name": sr.try_get::<String, _>("name").unwrap_or_default(),
                    "legalPerson": sr.try_get::<Option<String>, _>("legal_person").ok().flatten(),
                    "contactName": sr.try_get::<Option<String>, _>("contact_name").ok().flatten(),
                    "contactPhone": sr.try_get::<Option<String>, _>("contact_phone").ok().flatten(),
                }));
            }
        }
        if let Some(er) = sqlx::query("SELECT * FROM contract_exts WHERE contract_id = ?")
            .bind(&c.id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            c.ext = Some(row_to_ext(&er)?);
        }
        Ok(())
    }

    pub async fn contract_options(
        &self,
        project_id: &str,
        keyword: Option<&str>,
    ) -> DomainResult<Vec<Value>> {
        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT id, COALESCE(code, contract_code) AS code, name, supplier_id, COALESCE(amount, contract_amount) AS amount, tax_rate_pct, type_code FROM contracts WHERE deleted = 0 AND project_id = ",
        );
        q.push_bind(project_id.to_string());
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push(" AND (COALESCE(code, contract_code, '') LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(" OR name LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(")");
        }
        q.push(" ORDER BY created_at DESC, id DESC LIMIT 500");
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    "supplierId": r.try_get::<Option<String>, _>("supplier_id").ok().flatten(),
                    "amount": r.try_get::<Option<f64>, _>("amount").ok().flatten(),
                    "taxRatePct": r.try_get::<Option<f64>, _>("tax_rate_pct").ok().flatten(),
                    "typeCode": r.try_get::<Option<String>, _>("type_code").ok().flatten(),
                })
            })
            .collect())
    }

    pub async fn check_contract_code(
        &self,
        code: &str,
        exclude_id: Option<&str>,
    ) -> DomainResult<bool> {
        let c = code.trim();
        if c.is_empty() {
            return Ok(false);
        }
        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT id FROM contracts WHERE deleted = 0 AND (code = ",
        );
        q.push_bind(c.to_string());
        q.push(" OR contract_code = ");
        q.push_bind(c.to_string());
        q.push(")");
        if let Some(ex) = exclude_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push(" AND id <> ");
            q.push_bind(ex.to_string());
        }
        q.push(" LIMIT 1");
        let hit: Option<String> = q
            .build_query_scalar()
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(hit.is_some())
    }

    pub async fn next_contract_code(
        &self,
        project_id: &str,
        type_code: Option<&str>,
        sub_type_code: Option<&str>,
        code_abbr: Option<&str>,
    ) -> DomainResult<Value> {
        let prefix = self.b2_get_sys_param("contract.code.fixed_prefix", "CSCEC").await;
        let type_map_str = self.b2_get_sys_param("contract.code.type_mapping", "{}").await;
        let sub_map_str = self.b2_get_sys_param("contract.code.sub_type_mapping", "{}").await;
        let level_map_str = self.b2_get_sys_param("contract.code.level_mapping", "{}").await;
        let seq_digits_str = self.b2_get_sys_param("contract.code.seq_digits", "3").await;
        let year_reset_str = self.b2_get_sys_param("contract.code.year_reset", "true").await;

        let parse_map = |s: &str| -> HashMap<String, String> {
            serde_json::from_str(s).unwrap_or_default()
        };
        let type_map = parse_map(&type_map_str);
        let sub_map = parse_map(&sub_map_str);
        let level_map = parse_map(&level_map_str);
        let seq_digits = seq_digits_str.parse::<usize>().unwrap_or(3).max(1);
        let year_reset = year_reset_str != "false";

        let mut missing: Vec<String> = Vec::new();
        let seg1 = prefix;

        let mut seg2 = String::new();
        let mut type_name_resolved = String::new();
        if let Some(tc) = type_code.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let items = self.b2_dict_options("contract_type", None).await;
            type_name_resolved = items
                .iter()
                .find(|(c, _, _)| c == tc)
                .map(|(_, n, _)| n.clone())
                .unwrap_or_else(|| tc.to_string());
            if let Some(mapped) = type_map.get(&type_name_resolved).or_else(|| type_map.get(tc)) {
                seg2 = mapped.clone();
            }
        }
        if seg2.is_empty() {
            missing.push("合同类型码（检查类型选择或参数 contract.code.type_mapping）".into());
        }

        let mut seg3: String = code_abbr
            .unwrap_or("")
            .to_ascii_uppercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        if let Some(db_abbr) = sqlx::query_scalar::<_, Option<String>>(
            "SELECT code_abbr FROM projects WHERE id = ? AND deleted = 0",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .flatten()
        .filter(|s| !s.trim().is_empty())
        {
            seg3 = db_abbr.trim().to_ascii_uppercase();
        }
        if seg3.is_empty() {
            missing.push("项目字母简称（关联项目或手动输入）".into());
        }

        let mut seg4 = String::new();
        if let Some(mapped) = (!type_name_resolved.is_empty())
            .then(|| level_map.get(&type_name_resolved))
            .flatten()
            .or_else(|| type_code.map(|s| s.trim()).and_then(|tc| level_map.get(tc)))
        {
            seg4 = mapped.clone();
        }
        if seg4.is_empty() {
            if let Some(stc) = sub_type_code.map(|s| s.trim()).filter(|s| !s.is_empty()) {
                let items = self.b2_dict_options("contract_sub_type", None).await;
                let sub_name = items
                    .iter()
                    .find(|(c, _, _)| c == stc)
                    .map(|(_, n, _)| n.as_str())
                    .unwrap_or(stc);
                if let Some(mapped) = sub_map.get(sub_name).or_else(|| sub_map.get(stc)) {
                    seg4 = mapped.clone();
                }
            }
        }
        if seg4.is_empty() {
            missing.push("合同层级码（检查合同类型或参数 contract.code.level_mapping）".into());
        }

        let year = Utc::now().year();
        let year_prefix = year.to_string();
        let year_seqs: Vec<String> = sqlx::query_scalar(
            "SELECT year_seq FROM contracts WHERE deleted = 0 AND year_seq IS NOT NULL AND year_seq <> ''",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut max_seq: u64 = 0;
        for ys in year_seqs {
            if year_reset {
                if let Some(rest) = ys.strip_prefix(&year_prefix) {
                    if let Ok(n) = rest.parse::<u64>() {
                        max_seq = max_seq.max(n);
                    }
                }
            } else if let Ok(n) = ys.parse::<u64>() {
                max_seq = max_seq.max(n);
            }
        }
        let next_seq = max_seq + 1;
        let seq_str = format!("{:0width$}", next_seq, width = seq_digits);
        let year_seq = format!("{}{}", year_prefix, seq_str);

        let parts: Vec<&str> = [
            seg1.as_str(),
            seg2.as_str(),
            seg3.as_str(),
            seg4.as_str(),
            year_seq.as_str(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
        let code = parts.join("-");
        Ok(json!({
            "code": code,
            "segments": {
                "prefix": seg1,
                "typeSeg": seg2,
                "abbr": seg3,
                "subTypeSeg": seg4,
                "levelSeg": seg4,
                "yearSeq": year_seq,
            },
            "missing": missing,
            "nextSeq": next_seq,
        }))
    }

    pub async fn build_contract_name(
        &self,
        type_code: Option<&str>,
        material_description: Option<&str>,
        supplier_id: Option<&str>,
        project_id: Option<&str>,
        supplier_name_in: Option<&str>,
        project_short_in: Option<&str>,
        type_name_in: Option<&str>,
    ) -> DomainResult<Value> {
        let name_map_str = self.b2_get_sys_param("contract.name.type_mapping", "{}").await;
        let type_map: HashMap<String, String> =
            serde_json::from_str(&name_map_str).unwrap_or_default();

        let mut type_name = type_name_in.unwrap_or("").trim().to_string();
        let mut type_abbr = String::new();
        if let Some(tc) = type_code.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let items = self.b2_dict_options("contract_type", None).await;
            let hit = items.iter().find(|(c, _, _)| c == tc);
            if type_name.is_empty() {
                type_name = hit.map(|(_, n, _)| n.clone()).unwrap_or_else(|| tc.to_string());
            }
            type_abbr = type_map
                .get(&type_name)
                .cloned()
                .unwrap_or_else(|| if tc.starts_with("LEASE") { "ZL".into() } else { "CG".into() });
        }

        let mut project_short = project_short_in.unwrap_or("").trim().to_string();
        if project_short.is_empty() {
            if let Some(pid) = project_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
                if let Some(r) = sqlx::query(
                    "SELECT name_abbr, name FROM projects WHERE id = ? AND deleted = 0",
                )
                .bind(pid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
                {
                    let abbr: Option<String> = r.try_get("name_abbr").ok().flatten();
                    let pname: String = r.try_get("name").unwrap_or_default();
                    project_short = abbr.filter(|s| !s.trim().is_empty()).unwrap_or(pname);
                }
            }
        }

        let mut supplier_name = supplier_name_in.unwrap_or("").trim().to_string();
        if supplier_name.is_empty() {
            if let Some(sid) = supplier_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
                supplier_name = sqlx::query_scalar::<_, String>(
                    "SELECT name FROM suppliers WHERE id = ? AND deleted = 0",
                )
                .bind(sid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
                .unwrap_or_default();
            }
        }

        let mat = material_description.unwrap_or("").trim().to_string();
        let parts: Vec<&str> = [
            "TMHB",
            type_abbr.as_str(),
            project_short.as_str(),
            mat.as_str(),
            type_name.as_str(),
            supplier_name.as_str(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
        let name = parts.join("-");

        let mut missing: Vec<&str> = Vec::new();
        if type_abbr.is_empty() {
            missing.push("合同类型代码");
        }
        if project_short.is_empty() {
            missing.push("项目简称");
        }
        if mat.is_empty() {
            missing.push("物资名称");
        }
        if type_name.is_empty() {
            missing.push("合同类型");
        }
        if supplier_name.is_empty() {
            missing.push("供应商名称");
        }

        Ok(json!({
            "name": name,
            "segments": {
                "prefix": "TMHB",
                "typeAbbr": type_abbr,
                "projectShort": project_short,
                "material": mat,
                "typeName": type_name,
                "supplierName": supplier_name,
            },
            "missing": missing,
        }))
    }

    pub async fn find_draft_contracts(
        &self,
        user_id: &str,
        project_id: &str,
        status: Option<&str>,
    ) -> DomainResult<Vec<Contract>> {
        let st = status.unwrap_or("DRAFT");
        let sql = if st == "DRAFT" {
            format!(
                "SELECT {} FROM contracts WHERE deleted = 0 AND project_id = ? AND created_by = ? AND (status = ? OR (status IS NULL AND (exec_status = 'DRAFT' OR exec_status IS NULL))) ORDER BY updated_at DESC",
                CONTRACT_SELECT_COLS
            )
        } else {
            format!(
                "SELECT {} FROM contracts WHERE deleted = 0 AND project_id = ? AND created_by = ? AND (status = ? OR (status IS NULL AND exec_status = 'DRAFT')) ORDER BY updated_at DESC",
                CONTRACT_SELECT_COLS
            )
        };
        let rows = sqlx::query(&sql)
            .bind(project_id)
            .bind(user_id)
            .bind(st)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let mut c = row_to_contract(r)?;
            self.hydrate_contract_list_relations(&mut c).await?;
            out.push(c);
        }
        Ok(out)
    }

    pub async fn find_published_contracts(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Contract>, i64)> {
        let mut cq = QueryBuilder::<Sqlite>::new(
            "SELECT COUNT(*) FROM contracts WHERE deleted = 0 AND project_id = ",
        );
        cq.push_bind(project_id.to_string());
        cq.push(" AND (status IN ('APPROVING', 'SIGNED', 'COMPLETED') OR status IS NULL)");
        push_published_filters(&mut cq, query);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let sql = format!(
            "SELECT {} FROM contracts WHERE deleted = 0 AND project_id = ",
            CONTRACT_SELECT_COLS
        );
        let mut q = QueryBuilder::<Sqlite>::new(sql);
        q.push_bind(project_id.to_string());
        q.push(" AND (status IN ('APPROVING', 'SIGNED', 'COMPLETED') OR status IS NULL)");
        push_published_filters(&mut q, query);
        q.push(" ORDER BY updated_at DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut list = Vec::with_capacity(rows.len());
        for r in &rows {
            let mut c = row_to_contract(r)?;
            self.hydrate_contract_list_relations(&mut c).await?;
            list.push(c);
        }
        Ok((list, total))
    }

    pub async fn get_contract(&self, id: &str) -> DomainResult<Option<Contract>> {
        let sql = format!(
            "SELECT {} FROM contracts WHERE id = ? AND deleted = 0",
            CONTRACT_SELECT_COLS
        );
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        row.as_ref().map(row_to_contract).transpose()
    }

    pub async fn get_contract_detail(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Option<Contract>> {
        let Some(mut c) = self.get_contract(id).await? else {
            return Ok(None);
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Ok(None);
            }
        }
        // supplier
        if let Some(sid) = &c.supplier_id {
            if let Some(sr) = sqlx::query("SELECT * FROM suppliers WHERE id = ? AND deleted = 0")
                .bind(sid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
            {
                c.supplier = Some(json!({
                    "id": sr.try_get::<String, _>("id").unwrap_or_default(),
                    "name": sr.try_get::<String, _>("name").unwrap_or_default(),
                    "legalPerson": sr.try_get::<Option<String>, _>("legal_person").ok().flatten(),
                    "legalPhone": sr.try_get::<Option<String>, _>("legal_phone").ok().flatten(),
                    "contactName": sr.try_get::<Option<String>, _>("contact_name").ok().flatten(),
                    "contactPhone": sr.try_get::<Option<String>, _>("contact_phone").ok().flatten(),
                    "bankName": sr.try_get::<Option<String>, _>("bank_name").ok().flatten(),
                    "bankAccount": sr.try_get::<Option<String>, _>("bank_account").ok().flatten(),
                    "address": sr.try_get::<Option<String>, _>("address").ok().flatten(),
                }));
            }
        }
        // ext
        if let Some(er) = sqlx::query("SELECT * FROM contract_exts WHERE contract_id = ?")
            .bind(&c.id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            c.ext = Some(row_to_ext(&er)?);
        }
        // attachments
        let att_rows = sqlx::query(
            "SELECT id, contract_id, file_name, url, size, created_at FROM contract_attachments WHERE contract_id = ? ORDER BY created_at ASC",
        )
        .bind(&c.id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let atts: Vec<ContractAttachment> = att_rows
            .iter()
            .map(|r| {
                let ca: i64 = r.try_get("created_at").unwrap_or(0);
                ContractAttachment {
                    id: r.try_get("id").unwrap_or_default(),
                    contract_id: r.try_get("contract_id").unwrap_or_default(),
                    file_name: r.try_get("file_name").unwrap_or_default(),
                    url: r.try_get("url").unwrap_or_default(),
                    size: r.try_get("size").ok().flatten(),
                    created_at: fmt_ms(ca),
                }
            })
            .collect();
        c.attachments = Some(atts);

        // project
        if let Some(pr) = sqlx::query(
            "SELECT id, name, code_abbr, industry_type FROM projects WHERE id = ? AND deleted = 0",
        )
        .bind(&c.project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        {
            c.project = Some(json!({
                "id": pr.try_get::<String, _>("id").unwrap_or_default(),
                "name": pr.try_get::<String, _>("name").unwrap_or_default(),
                "codeAbbr": pr.try_get::<Option<String>, _>("code_abbr").ok().flatten(),
                "industryType": pr.try_get::<Option<String>, _>("industry_type").ok().flatten(),
            }));
        }

        // parentContract
        if let Some(pcid) = &c.parent_contract_id {
            if let Some(pcr) = sqlx::query(
                "SELECT id, COALESCE(code, contract_code) AS code, name FROM contracts WHERE id = ? AND deleted = 0",
            )
            .bind(pcid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            {
                c.parent_contract = Some(json!({
                    "id": pcr.try_get::<String, _>("id").unwrap_or_default(),
                    "code": pcr.try_get::<Option<String>, _>("code").ok().flatten(),
                    "name": pcr.try_get::<String, _>("name").unwrap_or_default(),
                }));
            }
        }

        // supplements
        let supp_rows = sqlx::query(
            "SELECT id, COALESCE(code, contract_code) AS code, name FROM contracts WHERE parent_contract_id = ? AND deleted = 0 ORDER BY supplement_seq ASC",
        )
        .bind(&c.id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        c.supplements = Some(
            supp_rows
                .iter()
                .map(|r| {
                    json!({
                        "id": r.try_get::<String, _>("id").unwrap_or_default(),
                        "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                        "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    })
                })
                .collect(),
        );

        // nested clauses
        let load_clause = |cid: Option<&String>| {
            let cid = cid.filter(|s| !s.is_empty()).cloned();
            async move {
                let Some(cid) = cid else {
                    return Ok::<Option<Value>, DomainError>(None);
                };
                let row = sqlx::query(
                    "SELECT id, title, content, category_code, type, sort_order, status FROM clauses WHERE id = ? AND deleted = 0",
                )
                .bind(&cid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                Ok(row.map(|r| {
                    json!({
                        "id": r.try_get::<String, _>("id").unwrap_or_default(),
                        "title": r.try_get::<String, _>("title").unwrap_or_default(),
                        "content": r.try_get::<String, _>("content").unwrap_or_default(),
                        "categoryCode": r.try_get::<Option<String>, _>("category_code").ok().flatten(),
                        "type": r.try_get::<Option<String>, _>("type").ok().flatten(),
                        "sortOrder": r.try_get::<i64, _>("sort_order").unwrap_or(0),
                        "status": r.try_get::<i64, _>("status").unwrap_or(1),
                    })
                }))
            }
        };
        c.clauses = Some(ContractClausesView {
            technical: load_clause(c.technical_clause_id.as_ref()).await?,
            quality: load_clause(c.quality_clause_id.as_ref()).await?,
            payment: load_clause(c.payment_clause_id.as_ref()).await?,
            acceptance: load_clause(c.acceptance_clause_id.as_ref()).await?,
        });

        Ok(Some(c))
    }

    pub async fn create_contract(
        &self,
        input: &Value,
        header_project_id: Option<&str>,
    ) -> DomainResult<Contract> {
        self.create_contract_full(input, header_project_id, None, false)
            .await
    }

    pub async fn create_contract_full(
        &self,
        input: &Value,
        header_project_id: Option<&str>,
        created_by: Option<&str>,
        strict_code: bool,
    ) -> DomainResult<Contract> {
        let project_id = str_field(input, "projectId")
            .or_else(|| {
                header_project_id
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .ok_or_else(|| {
                DomainError::ProjectRequired("缺少项目上下文（projectId / x-project-id）".into())
            })?;

        let mut code = str_field(input, "code").or_else(|| str_field(input, "contractCode"));
        if strict_code && code.is_none() {
            return Err(DomainError::BadRequest("合同编号不能为空".into()));
        }
        if let Some(ref c) = code {
            if self.check_contract_code(c, None).await? {
                return Err(DomainError::BadRequest(
                    "合同编号已存在（合同编号全系统唯一），请换一个编号".into(),
                ));
            }
        }

        let type_code = opt_str(input, "typeCode");
        let sub_type_code = opt_str(input, "subTypeCode");
        let supplier_id = opt_str(input, "supplierId");
        let material_description = opt_str(input, "materialDescription");
        let payment_mode = opt_str(input, "paymentMode");
        check_payment_mode(payment_mode.as_deref())?;

        let amount = json_num(input.get("amount").or_else(|| input.get("contractAmount")));
        let tax_rate_pct = json_num(input.get("taxRatePct"));
        check_contract_amount(amount)?;
        check_tax_rate_pct(tax_rate_pct)?;

        let mut name = str_field(input, "name").unwrap_or_default();
        let auto_name = input.get("autoName").and_then(|v| v.as_bool());
        if auto_name != Some(false) && (name.is_empty() || auto_name == Some(true)) {
            let built = self
                .build_contract_name(
                    type_code.as_deref(),
                    material_description.as_deref(),
                    supplier_id.as_deref(),
                    Some(&project_id),
                    None,
                    None,
                    None,
                )
                .await?;
            if let Some(n) = built.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                name = n.to_string();
            }
        }
        if name.is_empty() {
            return Err(DomainError::BadRequest("合同名称不能为空".into()));
        }

        let form_data = match input.get("formData") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(other) => Some(other.to_string()),
        };

        let mut year_seq = opt_str(input, "yearSeq").or_else(|| code.as_deref().and_then(extract_year_seq));
        let code_abbr_used = match opt_str(input, "codeAbbrUsed") {
            Some(v) => Some(v),
            None => sqlx::query_scalar::<_, Option<String>>(
                "SELECT code_abbr FROM projects WHERE id = ? AND deleted = 0",
            )
            .bind(&project_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .flatten(),
        };

        let is_framework = opt_str(input, "isFramework").or_else(|| {
            input
                .get("isFramework")
                .and_then(|v| v.as_bool())
                .map(|b| if b { "Y".into() } else { "N".into() })
        });
        let is_supplement = opt_str(input, "isSupplement").or_else(|| {
            input
                .get("isSupplement")
                .and_then(|v| v.as_bool())
                .map(|b| if b { "Y".into() } else { "N".into() })
        });
        let parent_contract_id = opt_str(input, "parentContractId");
        let mut supplement_seq = json_i64(input.get("supplementSeq"));
        let supplement_type_code = opt_str(input, "supplementTypeCode");

        if is_supplement.as_deref() == Some("Y") {
            if let Some(ref pid_c) = parent_contract_id {
                let p_row = sqlx::query(
                    "SELECT id, project_id, COALESCE(code, contract_code) AS code, is_supplement, year_seq, archived_at FROM contracts WHERE id = ? AND deleted = 0",
                )
                .bind(pid_c)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
                .ok_or_else(|| DomainError::BadRequest("父合同不存在".into()))?;
                let p_is_supp: Option<String> = p_row.try_get("is_supplement").ok().flatten();
                if p_is_supp.as_deref() == Some("Y") {
                    return Err(DomainError::BadRequest(
                        "补充协议不能再派生补充协议，请选择主合同".into(),
                    ));
                }
                let p_proj: String = p_row.try_get("project_id").unwrap_or_default();
                if p_proj != project_id {
                    return Err(DomainError::BadRequest("父合同与当前项目不一致".into()));
                }
                let p_arch: Option<String> = p_row.try_get("archived_at").ok().flatten();
                if p_arch.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
                    return Err(DomainError::BadRequest(
                        "父合同已归档，不能新增补充协议".into(),
                    ));
                }
                if supplement_seq.is_none() {
                    let cnt: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM contracts WHERE parent_contract_id = ? AND deleted = 0",
                    )
                    .bind(pid_c)
                    .fetch_one(&self.pool)
                    .await
                    .map_err(db_err)?;
                    supplement_seq = Some(cnt + 1);
                }
                if code.is_none() {
                    let pcode: String = p_row
                        .try_get::<Option<String>, _>("code")
                        .ok()
                        .flatten()
                        .unwrap_or_default();
                    let gen_code = format!("{}（{}）", pcode, supplement_seq.unwrap_or(1));
                    if self.check_contract_code(&gen_code, None).await? {
                        return Err(DomainError::BadRequest(
                            "合同编号已存在（合同编号全系统唯一），请换一个编号".into(),
                        ));
                    }
                    code = Some(gen_code);
                }
                if year_seq.is_none() {
                    year_seq = p_row.try_get("year_seq").ok().flatten();
                }
            }
        }

        // Validate attachments URL safety
        let attachments = parse_safe_attachments(input.get("attachments"))?;

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        // When strict_code (HTTP POST /api/contracts), force status = 'DRAFT' matching NestJS.
        // Internal tests passing status directly without strict_code keep status if supplied, else DRAFT.
        let status = if strict_code {
            "DRAFT".to_string()
        } else {
            str_field(input, "status").unwrap_or_else(|| "DRAFT".into())
        };
        let sign_date = normalize_date_str(input.get("signDate"));
        let exec_status = opt_str(input, "execStatus");

        sqlx::query(
            "INSERT INTO contracts (id, project_id, code, contract_code, name, type_code, sub_type_code, supplier_id, sign_date, amount, contract_amount, tax_rate_pct, payment_method_code, is_framework, is_supplement, parent_contract_id, year_seq, code_abbr_used, supplement_seq, supplement_type_code, exec_status, status, template_id, form_data, material_description, technical_clause_id, quality_clause_id, payment_clause_id, acceptance_clause_id, remark, payment_mode, monthly_rate, grace_days, interest_cap_ratio, created_by, task_id, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&project_id)
        .bind(&code)
        .bind(&code)
        .bind(&name)
        .bind(&type_code)
        .bind(&sub_type_code)
        .bind(&supplier_id)
        .bind(&sign_date)
        .bind(amount)
        .bind(amount)
        .bind(tax_rate_pct)
        .bind(opt_str(input, "paymentMethodCode"))
        .bind(&is_framework)
        .bind(&is_supplement)
        .bind(&parent_contract_id)
        .bind(&year_seq)
        .bind(&code_abbr_used)
        .bind(supplement_seq)
        .bind(&supplement_type_code)
        .bind(&exec_status)
        .bind(&status)
        .bind(opt_str(input, "templateId"))
        .bind(&form_data)
        .bind(&material_description)
        .bind(opt_str(input, "technicalClauseId"))
        .bind(opt_str(input, "qualityClauseId"))
        .bind(opt_str(input, "paymentClauseId"))
        .bind(opt_str(input, "acceptanceClauseId"))
        .bind(opt_str(input, "remark"))
        .bind(&payment_mode)
        .bind(json_num(input.get("monthlyRate")))
        .bind(json_i64(input.get("graceDays")))
        .bind(json_num(input.get("interestCapRatio")))
        .bind(created_by.map(|s| s.to_string()).or_else(|| opt_str(input, "createdBy")))
        .bind(opt_str(input, "taskId"))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            let msg = e.to_string();
            if msg.contains("UNIQUE") {
                DomainError::BadRequest("合同编号或补充协议序号重复".into())
            } else {
                db_err(e)
            }
        })?;

        if let Some(ext_val) = input.get("ext").filter(|v| v.is_object()) {
            self.save_contract_ext_internal(&id, ext_val, false).await?;
        }
        self.sync_pay_ratio(&id).await?;

        for (file_name, url, size) in attachments {
            let aid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO contract_attachments (id, contract_id, file_name, url, size, created_at) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(&aid)
            .bind(&id)
            .bind(file_name)
            .bind(url)
            .bind(size)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }

        if let Some(mids) = input.get("materialIds").and_then(|v| v.as_array()) {
            let ids: Vec<String> = mids
                .iter()
                .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect();
            if !ids.is_empty() {
                self.b2_derive_contract_materials(&id, &ids).await?;
            }
        }

        self.get_contract_detail(&id, None)
            .await?
            .ok_or_else(|| DomainError::Internal("创建合同后读取失败".into()))
    }

    pub async fn update_contract(&self, id: &str, input: &Value) -> DomainResult<Contract> {
        self.update_contract_full(id, input, None, None, false).await
    }

    pub async fn update_contract_full(
        &self,
        id: &str,
        input: &Value,
        project_id: Option<&str>,
        user: Option<(&str, &str)>,
        strict: bool,
    ) -> DomainResult<Contract> {
        let Some(before) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if before.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(id), "修改合同").await?;

        if let Some(v) = input.get("version") {
            let provided = v.as_i64().ok_or_else(|| {
                DomainError::Conflict("缺少或非法的 version 字段（乐观锁），请刷新后重试".into())
            })?;
            if provided != before.version {
                return Err(DomainError::Conflict(
                    "数据已被其他用户修改，请刷新后重试".into(),
                ));
            }
        } else if strict {
            return Err(DomainError::Conflict(
                "缺少 version 字段（乐观锁），请刷新后重试".into(),
            ));
        }

        if strict {
            if let Some(p) = input.get("projectId").and_then(|v| v.as_str()) {
                if p != before.project_id {
                    return Err(DomainError::BadRequest("合同不允许跨项目迁移".into()));
                }
            }
            if let Some(st) = input.get("status").and_then(|v| v.as_str()) {
                if before.status.as_deref() != Some(st) {
                    return Err(DomainError::BadRequest(
                        "合同状态请通过发布/签章/驳回流程变更".into(),
                    ));
                }
            }
            if let Some(c) = input.get("code").and_then(|v| v.as_str()) {
                if !c.is_empty() && before.code.as_deref() != Some(c) {
                    return Err(DomainError::BadRequest("合同编号生成后不可变更".into()));
                }
            }
            if let Some(tc) = input.get("typeCode").and_then(|v| v.as_str()) {
                if before.type_code.as_deref() != Some(tc)
                    && before.status.as_deref().unwrap_or("APPROVING") != "DRAFT"
                {
                    return Err(DomainError::BadRequest("合同已发布，合同类型不可修改".into()));
                }
            }
            if let Some(sid) = input.get("supplierId").and_then(|v| v.as_str()) {
                if before.supplier_id.as_deref() != Some(sid) && before.supplier_snapshot.is_some() {
                    return Err(DomainError::BadRequest(
                        "合同已签章，不允许直接更换供应商；请通过合同变更流程处理".into(),
                    ));
                }
            }
        }

        let new_payment_mode = if input.get("paymentMode").is_some() {
            let pm = opt_str(input, "paymentMode");
            check_payment_mode(pm.as_deref())?;
            pm
        } else {
            before.payment_mode.clone()
        };

        let new_amount = if input.get("amount").is_some() || input.get("contractAmount").is_some() {
            let a = json_num(input.get("amount").or_else(|| input.get("contractAmount")));
            check_contract_amount(a)?;
            a
        } else {
            before.amount
        };
        let new_tax_rate = if input.get("taxRatePct").is_some() {
            let t = json_num(input.get("taxRatePct"));
            check_tax_rate_pct(t)?;
            t
        } else {
            before.tax_rate_pct
        };

        let new_type_code = if input.get("typeCode").is_some() {
            opt_str(input, "typeCode")
        } else {
            before.type_code.clone()
        };
        let new_sub_type_code = if input.get("subTypeCode").is_some() {
            opt_str(input, "subTypeCode")
        } else {
            before.sub_type_code.clone()
        };
        let new_supplier_id = if input.get("supplierId").is_some() {
            opt_str(input, "supplierId")
        } else {
            before.supplier_id.clone()
        };
        let new_material_desc = if input.get("materialDescription").is_some() {
            opt_str(input, "materialDescription")
        } else {
            before.material_description.clone()
        };

        let mut new_name = str_field(input, "name").unwrap_or_else(|| before.name.clone());
        if input.get("autoName").and_then(|v| v.as_bool()) == Some(true) {
            let built = self
                .build_contract_name(
                    new_type_code.as_deref(),
                    new_material_desc.as_deref(),
                    new_supplier_id.as_deref(),
                    Some(&before.project_id),
                    None,
                    None,
                    None,
                )
                .await?;
            if let Some(n) = built.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                new_name = n.to_string();
            }
        }

        let new_code = if !strict && (input.get("code").is_some() || input.get("contractCode").is_some()) {
            opt_str(input, "code").or_else(|| opt_str(input, "contractCode"))
        } else {
            before.code.clone()
        };
        let new_status = if !strict && input.get("status").is_some() {
            opt_str(input, "status")
        } else {
            before.status.clone()
        };
        let new_sign_date = if input.get("signDate").is_some() {
            normalize_date_str(input.get("signDate"))
        } else {
            before.sign_date.clone()
        };
        let new_remark = if input.get("remark").is_some() {
            opt_str(input, "remark")
        } else {
            before.remark.clone()
        };
        let new_payment_method = if input.get("paymentMethodCode").is_some() {
            opt_str(input, "paymentMethodCode")
        } else {
            before.payment_method_code.clone()
        };
        let new_is_framework = if input.get("isFramework").is_some() {
            opt_str(input, "isFramework").or_else(|| {
                input
                    .get("isFramework")
                    .and_then(|v| v.as_bool())
                    .map(|b| if b { "Y".into() } else { "N".into() })
            })
        } else {
            before.is_framework.clone()
        };
        let new_is_supplement = if input.get("isSupplement").is_some() {
            opt_str(input, "isSupplement").or_else(|| {
                input
                    .get("isSupplement")
                    .and_then(|v| v.as_bool())
                    .map(|b| if b { "Y".into() } else { "N".into() })
            })
        } else {
            before.is_supplement.clone()
        };
        let new_supp_type = if input.get("supplementTypeCode").is_some() {
            opt_str(input, "supplementTypeCode")
        } else {
            before.supplement_type_code.clone()
        };
        let new_template_id = if input.get("templateId").is_some() {
            opt_str(input, "templateId")
        } else {
            before.template_id.clone()
        };
        let new_form_data = if let Some(fd) = input.get("formData") {
            match fd {
                Value::Null => None,
                Value::String(s) => Some(s.clone()),
                other => Some(other.to_string()),
            }
        } else {
            before.form_data.clone()
        };
        let new_tech = if input.get("technicalClauseId").is_some() {
            opt_str(input, "technicalClauseId")
        } else {
            before.technical_clause_id.clone()
        };
        let new_qual = if input.get("qualityClauseId").is_some() {
            opt_str(input, "qualityClauseId")
        } else {
            before.quality_clause_id.clone()
        };
        let new_pay = if input.get("paymentClauseId").is_some() {
            opt_str(input, "paymentClauseId")
        } else {
            before.payment_clause_id.clone()
        };
        let new_acc = if input.get("acceptanceClauseId").is_some() {
            opt_str(input, "acceptanceClauseId")
        } else {
            before.acceptance_clause_id.clone()
        };
        let new_task_id = if input.get("taskId").is_some() {
            opt_str(input, "taskId")
        } else {
            before.task_id.clone()
        };

        let safe_atts = if input.get("attachments").is_some() {
            Some(parse_safe_attachments(input.get("attachments"))?)
        } else {
            None
        };

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE contracts SET code = ?, contract_code = ?, name = ?, type_code = ?, sub_type_code = ?, supplier_id = ?, sign_date = ?, amount = ?, contract_amount = ?, tax_rate_pct = ?, payment_method_code = ?, is_framework = ?, is_supplement = ?, supplement_type_code = ?, status = ?, template_id = ?, form_data = ?, material_description = ?, technical_clause_id = ?, quality_clause_id = ?, payment_clause_id = ?, acceptance_clause_id = ?, remark = ?, payment_mode = ?, task_id = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ?",
        )
        .bind(&new_code)
        .bind(&new_code)
        .bind(&new_name)
        .bind(&new_type_code)
        .bind(&new_sub_type_code)
        .bind(&new_supplier_id)
        .bind(&new_sign_date)
        .bind(new_amount)
        .bind(new_amount)
        .bind(new_tax_rate)
        .bind(&new_payment_method)
        .bind(&new_is_framework)
        .bind(&new_is_supplement)
        .bind(&new_supp_type)
        .bind(&new_status)
        .bind(&new_template_id)
        .bind(&new_form_data)
        .bind(&new_material_desc)
        .bind(&new_tech)
        .bind(&new_qual)
        .bind(&new_pay)
        .bind(&new_acc)
        .bind(&new_remark)
        .bind(&new_payment_mode)
        .bind(&new_task_id)
        .bind(now)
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

        if let Some(ext_val) = input.get("ext").filter(|v| v.is_object()) {
            self.save_contract_ext_internal(id, ext_val, false).await?;
        }
        self.sync_pay_ratio(id).await?;
        if input.get("taxRatePct").is_some() {
            self.sync_draft_tax_from_contract(id).await?;
        }
        if let Some(atts) = safe_atts {
            sqlx::query("DELETE FROM contract_attachments WHERE contract_id = ?")
                .bind(id)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            for (file_name, url, size) in atts {
                let aid = Uuid::new_v4().simple().to_string();
                sqlx::query(
                    "INSERT INTO contract_attachments (id, contract_id, file_name, url, size, created_at) VALUES (?, ?, ?, ?, ?, ?)",
                )
                .bind(&aid)
                .bind(id)
                .bind(file_name)
                .bind(url)
                .bind(size)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            }
        }

        // Record change logs
        let (op_id, op_name) = user.map(|(a, b)| (Some(a), Some(b))).unwrap_or((None, None));
        let diffs: [(&str, &str, String, String); 8] = [
            ("name", "合同名称", before.name.clone(), new_name),
            ("typeCode", "合同类型", before.type_code.clone().unwrap_or_default(), new_type_code.unwrap_or_default()),
            ("supplierId", "供应商", before.supplier_id.clone().unwrap_or_default(), new_supplier_id.unwrap_or_default()),
            ("signDate", "签订日期", before.sign_date.clone().unwrap_or_default(), new_sign_date.unwrap_or_default()),
            ("amount", "合同额", before.amount.map(|v| v.to_string()).unwrap_or_default(), new_amount.map(|v| v.to_string()).unwrap_or_default()),
            ("taxRatePct", "税率", before.tax_rate_pct.map(|v| v.to_string()).unwrap_or_default(), new_tax_rate.map(|v| v.to_string()).unwrap_or_default()),
            ("paymentMethodCode", "合同约定付款方式", before.payment_method_code.clone().unwrap_or_default(), new_payment_method.unwrap_or_default()),
            ("remark", "备注", before.remark.clone().unwrap_or_default(), new_remark.unwrap_or_default()),
        ];
        for (field, label, bval, aval) in diffs {
            if bval != aval {
                self.insert_contract_change_log(id, field, label, Some(&bval), Some(&aval), op_id, op_name)
                    .await?;
            }
        }

        self.get_contract_detail(id, None)
            .await?
            .ok_or_else(|| DomainError::Internal("更新合同后读取失败".into()))
    }

    async fn insert_contract_change_log(
        &self,
        contract_id: &str,
        field: &str,
        label: &str,
        before_val: Option<&str>,
        after_val: Option<&str>,
        op_id: Option<&str>,
        op_name: Option<&str>,
    ) -> DomainResult<()> {
        let cid = Uuid::new_v4().simple().to_string();
        sqlx::query(
            "INSERT INTO contract_change_logs (id, contract_id, field, field_label, before_value, after_value, operator_id, operator, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&cid)
        .bind(contract_id)
        .bind(field)
        .bind(label)
        .bind(before_val)
        .bind(after_val)
        .bind(op_id)
        .bind(op_name)
        .bind(now_ms())
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn contract_changes(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Vec<ContractChangeLog>> {
        let Some(c) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        let rows = sqlx::query(
            "SELECT id, contract_id, field, field_label, before_value, after_value, operator_id, operator, created_at FROM contract_change_logs WHERE contract_id = ? ORDER BY created_at DESC, id DESC",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                let ca: i64 = r.try_get("created_at").unwrap_or(0);
                ContractChangeLog {
                    id: r.try_get("id").unwrap_or_default(),
                    contract_id: r.try_get("contract_id").unwrap_or_default(),
                    field: r.try_get("field").unwrap_or_default(),
                    field_label: r.try_get("field_label").ok().flatten(),
                    before_value: r.try_get("before_value").ok().flatten(),
                    after_value: r.try_get("after_value").ok().flatten(),
                    operator_id: r.try_get("operator_id").ok().flatten(),
                    operator: r.try_get("operator").ok().flatten(),
                    created_at: fmt_ms(ca),
                }
            })
            .collect())
    }

    pub async fn set_contract_status(
        &self,
        id: &str,
        status: &str,
        project_id: &str,
    ) -> DomainResult<Value> {
        let Some(c) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        self.assert_contract_writable(Some(id), "变更合同状态").await?;
        if !matches!(status, "DRAFT" | "APPROVING" | "SIGNED") {
            return Err(DomainError::BadRequest(
                "状态取值非法（DRAFT / APPROVING / SIGNED）".into(),
            ));
        }
        let cur = c.status.as_deref().unwrap_or("");
        if status == "DRAFT" && cur != "DRAFT" {
            return Err(DomainError::BadRequest(
                "退回「合同起草」请用「驳回」：它还会清空签章文件、回退执行情况并重算付款比例".into(),
            ));
        }
        if status == "SIGNED" && cur != "SIGNED" {
            return Err(DomainError::BadRequest(
                "把合同置为「已签章」请用「签章」功能：它会同时保存签章件、记录签订日期与供应商快照".into(),
            ));
        }
        sqlx::query(
            "UPDATE contracts SET status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(status)
        .bind(now_ms())
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(json!({ "status": status }))
    }

    pub async fn sign_contract(
        &self,
        id: &str,
        project_id: &str,
        file_path: Option<String>,
        file_name: Option<String>,
        sign_date: &str,
        remark: Option<String>,
    ) -> DomainResult<Contract> {
        let Some(existing) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if existing.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        self.assert_contract_writable(Some(id), "签章").await?;
        if file_path.is_none() && existing.signed_file_path.as_deref().unwrap_or("").is_empty() {
            return Err(DomainError::BadRequest("请上传签章合同文件".into()));
        }
        let chosen = normalize_date_str(Some(&Value::String(sign_date.to_string())))
            .ok_or_else(|| DomainError::BadRequest("签订日期格式不正确".into()))?;

        let snapshot_json = if let Some(sid) = &existing.supplier_id {
            if let Some(sr) = sqlx::query("SELECT * FROM suppliers WHERE id = ? AND deleted = 0")
                .bind(sid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
            {
                json!({
                    "id": sr.try_get::<String, _>("id").unwrap_or_default(),
                    "name": sr.try_get::<String, _>("name").unwrap_or_default(),
                    "legalPerson": sr.try_get::<Option<String>, _>("legal_person").ok().flatten(),
                    "legalPhone": sr.try_get::<Option<String>, _>("legal_phone").ok().flatten(),
                    "contractAuthPerson": sr.try_get::<Option<String>, _>("contract_auth_person").ok().flatten(),
                    "contractAuthPhone": sr.try_get::<Option<String>, _>("contract_auth_phone").ok().flatten(),
                    "contractAuthIdNo": sr.try_get::<Option<String>, _>("contract_auth_id_no").ok().flatten(),
                    "contactName": sr.try_get::<Option<String>, _>("contact_name").ok().flatten(),
                    "contactPhone": sr.try_get::<Option<String>, _>("contact_phone").ok().flatten(),
                    "contactEmail": sr.try_get::<Option<String>, _>("contact_email").ok().flatten(),
                    "bankName": sr.try_get::<Option<String>, _>("bank_name").ok().flatten(),
                    "bankAccount": sr.try_get::<Option<String>, _>("bank_account").ok().flatten(),
                    "address": sr.try_get::<Option<String>, _>("address").ok().flatten(),
                })
                .to_string()
            } else {
                "{}".to_string()
            }
        } else {
            "{}".to_string()
        };

        let next_exec = match existing.exec_status.as_deref() {
            Some(es) if !es.is_empty() && es != "DRAFT" => es.to_string(),
            _ => "EXECUTING".to_string(),
        };
        let final_path = file_path.or(existing.signed_file_path);
        let final_name = file_name.or(existing.signed_file_name);
        let now = now_ms();
        let signed_at_str = fmt_ms(now);

        sqlx::query(
            "UPDATE contracts SET supplier_snapshot = ?, signed_file_path = ?, signed_file_name = ?, sign_date = ?, signed_date = ?, signed_at = ?, signed_remark = ?, status = 'SIGNED', exec_status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(&snapshot_json)
        .bind(&final_path)
        .bind(&final_name)
        .bind(&chosen)
        .bind(&chosen)
        .bind(&signed_at_str)
        .bind(&remark)
        .bind(&next_exec)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_contract_detail(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("签章后读取合同失败".into()))
    }

    pub async fn reject_contract_to_draft(
        &self,
        id: &str,
        project_id: &str,
    ) -> DomainResult<Contract> {
        let Some(c) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        self.assert_contract_writable(Some(id), "驳回合同").await?;
        let st = c.status.as_deref().unwrap_or("");
        if st != "APPROVING" && st != "SIGNED" {
            return Err(DomainError::BadRequest(
                "仅「待签章 / 已签章」的合同可驳回回合同起草".into(),
            ));
        }
        sqlx::query(
            "UPDATE contracts SET status = 'DRAFT', signed_file_path = NULL, exec_status = 'DRAFT', version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now_ms())
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.sync_pay_ratio(id).await?;
        self.get_contract_detail(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("驳回后读取合同失败".into()))
    }

    pub async fn remove_draft_contract(
        &self,
        id: &str,
        user_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<bool> {
        let Some(c) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("草稿不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("草稿不存在".into()));
            }
        }
        if c.created_by.as_deref() != Some(user_id) {
            return Err(DomainError::BadRequest("只能删除本人创建的草稿".into()));
        }
        if let Some(es) = c.exec_status.as_deref() {
            if !es.is_empty() && es != "DRAFT" {
                return Err(DomainError::BadRequest(
                    "该合同已提交，不能作为草稿删除".into(),
                ));
            }
        }
        sqlx::query(
            "UPDATE contracts SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now_ms())
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    pub async fn delete_contract(&self, id: &str) -> DomainResult<bool> {
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE contracts SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn delete_contract_strict(&self, id: &str, project_id: &str) -> DomainResult<bool> {
        let Some(c) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        self.assert_contract_writable(Some(id), "删除合同").await?;
        let chain_ids = self.b2_contract_chain_ids(id).await?;
        let mut total_downstream = 0i64;
        for (table, col) in [
            ("receipt_orders", "material_contract_id"),
            ("settlements", "contract_id"),
            ("daily_reports", "contract_id"),
            ("final_settlements", "contract_id"),
            ("invoices", "contract_id"),
            ("payment_records", "contract_id"),
            ("contract_fulfillments", "contract_id"),
            ("factoring_costs", "contract_id"),
            ("overdue_payables", "contract_id"),
            ("overdue_payments", "contract_id"),
        ] {
            total_downstream += self.count_by_contract_ids(table, col, &chain_ids).await?;
        }
        if total_downstream > 0 {
            return Err(DomainError::BadRequest(
                "存在下游单据（收领单/总日报/结算/总结算/发票/付款/履约节点/资金费用/逾期利息），不能删除合同，请改为归档".into(),
            ));
        }
        let supps: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM contracts WHERE project_id = ? AND parent_contract_id = ? AND deleted = 0",
        )
        .bind(project_id)
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        if supps > 0 {
            return Err(DomainError::BadRequest(format!(
                "该合同下存在 {} 份补充协议，不能删除主合同；请先删除补充协议，或改为归档",
                supps
            )));
        }
        self.delete_contract(id).await
    }

    async fn count_by_contract_ids(
        &self,
        table: &str,
        col: &str,
        ids: &[String],
    ) -> DomainResult<i64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut q = QueryBuilder::<Sqlite>::new(format!(
            "SELECT COUNT(*) FROM {} WHERE deleted = 0 AND {} IN (",
            table, col
        ));
        for (i, id) in ids.iter().enumerate() {
            if i > 0 {
                q.push(", ");
            }
            q.push_bind(id.clone());
        }
        q.push(")");
        q.build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn next_supplement_code(
        &self,
        parent_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Value> {
        let Some(parent) = self.get_contract(parent_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if parent.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        if parent.is_supplement.as_deref() == Some("Y") {
            return Err(DomainError::BadRequest(
                "补充协议不能再派生补充协议，请选择主合同".into(),
            ));
        }
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM contracts WHERE parent_contract_id = ? AND deleted = 0",
        )
        .bind(parent_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        let seq = count + 1;
        let parent_code = parent.code.unwrap_or_default();
        Ok(json!({
            "code": format!("{}（{}）", parent_code, seq),
            "seq": seq,
            "parentCode": parent_code,
            "parentName": parent.name,
        }))
    }

    // ==================== Material Pool & Draft Materials ====================

    pub async fn pool_list(&self, contract_id: &str, project_id: Option<&str>) -> DomainResult<Vec<ContractMaterialPool>> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        let rows = sqlx::query(
            "SELECT p.id, p.contract_id, p.material_base_id, p.sort_order, p.created_at, p.updated_at, m.name, m.spec, m.mdm_code, m.dsc_code
             FROM contract_material_pools p
             LEFT JOIN material_bases m ON m.id = p.material_base_id
             WHERE p.contract_id = ?
             ORDER BY p.sort_order ASC",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                let ca: i64 = r.try_get("created_at").unwrap_or(0);
                let ua: i64 = r.try_get("updated_at").unwrap_or(0);
                ContractMaterialPool {
                    id: r.try_get("id").unwrap_or_default(),
                    contract_id: r.try_get("contract_id").unwrap_or_default(),
                    material_base_id: r.try_get("material_base_id").unwrap_or_default(),
                    sort_order: r.try_get("sort_order").unwrap_or(0),
                    created_at: fmt_ms(ca),
                    updated_at: fmt_ms(ua),
                    name: r.try_get("name").ok().flatten(),
                    spec: r.try_get("spec").ok().flatten(),
                    mdm_code: r.try_get("mdm_code").ok().flatten(),
                    dsc_code: r.try_get("dsc_code").ok().flatten(),
                }
            })
            .collect())
    }

    pub async fn pool_add(
        &self,
        contract_id: &str,
        material_ids: &[String],
        project_id: Option<&str>,
    ) -> DomainResult<Value> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "修改合同物资清单")
            .await?;
        if material_ids.is_empty() {
            return Err(DomainError::BadRequest("请选择要导入的物资".into()));
        }
        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT id FROM material_bases WHERE status = 1 AND deleted = 0 AND id IN (",
        );
        for (i, mid) in material_ids.iter().enumerate() {
            if i > 0 {
                q.push(", ");
            }
            q.push_bind(mid.clone());
        }
        q.push(")");
        let base_ids: Vec<String> = q
            .build_query_scalar()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        if base_ids.is_empty() {
            return Err(DomainError::BadRequest("所选物资不存在或已停用".into()));
        }
        let existing: Vec<String> = sqlx::query_scalar(
            "SELECT material_base_id FROM contract_material_pools WHERE contract_id = ?",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let has: HashSet<String> = existing.into_iter().collect();
        let mut max_sort = has.len() as i64;
        let mut added = 0i64;
        let now = now_ms();
        for bid in &base_ids {
            if has.contains(bid) {
                continue;
            }
            max_sort += 1;
            let pid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO contract_material_pools (id, contract_id, material_base_id, sort_order, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(&pid)
            .bind(contract_id)
            .bind(bid)
            .bind(max_sort)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            added += 1;
        }
        Ok(json!({ "added": added, "skipped": (base_ids.len() as i64) - added }))
    }

    pub async fn pool_remove(
        &self,
        contract_id: &str,
        pool_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<bool> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "修改合同物资清单")
            .await?;
        let res = sqlx::query(
            "DELETE FROM contract_material_pools WHERE id = ? AND contract_id = ?",
        )
        .bind(pool_id)
        .bind(contract_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::NotFound("物料不存在".into()));
        }
        Ok(true)
    }

    pub async fn draft_material_list(
        &self,
        contract_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Vec<ContractDraftMaterial>> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        let rows = sqlx::query(
            "SELECT d.id, d.contract_id, d.material_base_id, d.seq_no, d.unit, d.qty, d.price_before_tax, d.tax_rate_pct, d.price_with_tax, d.total_with_tax, d.remark, d.sort_order, d.created_at, d.updated_at, m.name, m.spec
             FROM contract_draft_materials d
             LEFT JOIN material_bases m ON m.id = d.material_base_id
             WHERE d.contract_id = ?
             ORDER BY d.sort_order ASC",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                let ca: i64 = r.try_get("created_at").unwrap_or(0);
                let ua: i64 = r.try_get("updated_at").unwrap_or(0);
                ContractDraftMaterial {
                    id: r.try_get("id").unwrap_or_default(),
                    contract_id: r.try_get("contract_id").unwrap_or_default(),
                    material_base_id: r.try_get("material_base_id").unwrap_or_default(),
                    seq_no: r.try_get("seq_no").ok().flatten(),
                    unit: r.try_get("unit").ok().flatten(),
                    qty: r.try_get("qty").ok().flatten(),
                    price_before_tax: r.try_get("price_before_tax").ok().flatten(),
                    tax_rate_pct: r.try_get("tax_rate_pct").ok().flatten(),
                    price_with_tax: r.try_get("price_with_tax").ok().flatten(),
                    total_with_tax: r.try_get("total_with_tax").ok().flatten(),
                    remark: r.try_get("remark").ok().flatten(),
                    sort_order: r.try_get("sort_order").unwrap_or(0),
                    created_at: fmt_ms(ca),
                    updated_at: fmt_ms(ua),
                    name: r.try_get("name").ok().flatten(),
                    spec: r.try_get("spec").ok().flatten(),
                }
            })
            .collect())
    }

    pub async fn draft_material_derive(
        &self,
        contract_id: &str,
        material_base_ids: &[String],
        project_id: Option<&str>,
    ) -> DomainResult<Value> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "修改合同清单")
            .await?;
        if material_base_ids.is_empty() {
            return Err(DomainError::BadRequest(
                "请先在「物料编码清单」中勾选物资".into(),
            ));
        }
        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT material_base_id FROM contract_material_pools WHERE contract_id = ",
        );
        q.push_bind(contract_id.to_string());
        q.push(" AND material_base_id IN (");
        for (i, mid) in material_base_ids.iter().enumerate() {
            if i > 0 {
                q.push(", ");
            }
            q.push_bind(mid.clone());
        }
        q.push(") ORDER BY sort_order ASC");
        let pool_ids: Vec<String> = q
            .build_query_scalar()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        if pool_ids.is_empty() {
            return Err(DomainError::BadRequest(
                "所选物资不在本合同的物料编码清单中".into(),
            ));
        }
        let existing = sqlx::query(
            "SELECT material_base_id, sort_order FROM contract_draft_materials WHERE contract_id = ?",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let has: HashSet<String> = existing
            .iter()
            .filter_map(|r| r.try_get::<String, _>("material_base_id").ok())
            .collect();
        let mut max_sort = existing
            .iter()
            .filter_map(|r| r.try_get::<i64, _>("sort_order").ok())
            .max()
            .unwrap_or(0);
        let mut added = 0i64;
        let now = now_ms();
        for mid in &pool_ids {
            if has.contains(mid) {
                continue;
            }
            max_sort += 1;
            let did = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO contract_draft_materials (id, contract_id, material_base_id, seq_no, unit, tax_rate_pct, sort_order, remark, created_at, updated_at) VALUES (?, ?, ?, ?, '', ?, ?, '由物料编码清单派生', ?, ?)",
            )
            .bind(&did)
            .bind(contract_id)
            .bind(mid)
            .bind(max_sort)
            .bind(c.tax_rate_pct)
            .bind(max_sort)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            added += 1;
        }
        Ok(json!({ "added": added, "skipped": (pool_ids.len() as i64) - added }))
    }

    pub async fn draft_material_save(
        &self,
        contract_id: &str,
        rows: &[Value],
        project_id: Option<&str>,
    ) -> DomainResult<Value> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "修改合同清单")
            .await?;

        let row_ids: Vec<String> = rows
            .iter()
            .filter_map(|r| str_field(r, "id"))
            .collect();
        if !row_ids.is_empty() {
            let mut q = QueryBuilder::<Sqlite>::new(
                "SELECT COUNT(*) FROM contract_draft_materials WHERE contract_id = ",
            );
            q.push_bind(contract_id.to_string());
            q.push(" AND id IN (");
            for (i, rid) in row_ids.iter().enumerate() {
                if i > 0 {
                    q.push(", ");
                }
                q.push_bind(rid.clone());
            }
            q.push(")");
            let owned_cnt: i64 = q
                .build_query_scalar()
                .fetch_one(&self.pool)
                .await
                .map_err(db_err)?;
            if owned_cnt != row_ids.len() as i64 {
                return Err(DomainError::NotFound("清单行不存在".into()));
            }
        }

        let unit_opts = self.b2_dict_options("measurement_unit", None).await;
        let now = now_ms();
        let mut saved = 0i64;
        for (i, r) in rows.iter().enumerate() {
            let Some(rid) = str_field(r, "id") else {
                continue;
            };
            let raw_unit = opt_str(r, "unit").unwrap_or_default();
            let unit = if raw_unit.is_empty() {
                String::new()
            } else if !unit_opts.is_empty() {
                if let Some((_, uname, _)) = unit_opts
                    .iter()
                    .find(|(uc, un, _)| uc == &raw_unit || un == &raw_unit)
                {
                    uname.clone()
                } else {
                    return Err(DomainError::BadRequest(
                        "计量单位不在字典范围内，请先在字典管理中添加".into(),
                    ));
                }
            } else {
                raw_unit
            };
            let qty = json_num(r.get("qty"));
            let price_before = json_num(r.get("priceBeforeTax"));
            let tax = c.tax_rate_pct;
            let pwt = calc_price_with_tax_opt(price_before, tax.or(Some(0.0)));
            let twt = calc_total_with_tax_opt(pwt, qty, 4);
            let seq_no = json_i64(r.get("seqNo")).unwrap_or((i + 1) as i64);
            let sort_order = json_i64(r.get("sortOrder")).unwrap_or((i + 1) as i64);
            let remark = opt_str(r, "remark");
            sqlx::query(
                "UPDATE contract_draft_materials SET seq_no = ?, unit = ?, qty = ?, price_before_tax = ?, tax_rate_pct = ?, price_with_tax = ?, total_with_tax = ?, remark = ?, sort_order = ?, updated_at = ? WHERE id = ? AND contract_id = ?",
            )
            .bind(seq_no)
            .bind(&unit)
            .bind(qty)
            .bind(price_before)
            .bind(tax)
            .bind(pwt)
            .bind(twt)
            .bind(&remark)
            .bind(sort_order)
            .bind(now)
            .bind(&rid)
            .bind(contract_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            saved += 1;
        }
        Ok(json!({ "saved": saved }))
    }

    pub async fn draft_material_remove(
        &self,
        contract_id: &str,
        row_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<bool> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "修改合同清单")
            .await?;
        let res = sqlx::query(
            "DELETE FROM contract_draft_materials WHERE id = ? AND contract_id = ?",
        )
        .bind(row_id)
        .bind(contract_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::NotFound("清单行不存在".into()));
        }
        Ok(true)
    }

    pub async fn sync_draft_tax_from_contract(&self, contract_id: &str) -> DomainResult<()> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Ok(());
        };
        let pct = c.tax_rate_pct;
        let rows = sqlx::query(
            "SELECT id, price_before_tax, qty FROM contract_draft_materials WHERE contract_id = ?",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let now = now_ms();
        for r in rows {
            let rid: String = r.try_get("id").unwrap_or_default();
            let pb: Option<f64> = r.try_get("price_before_tax").ok().flatten();
            let qty: Option<f64> = r.try_get("qty").ok().flatten();
            let pwt = calc_price_with_tax_opt(pb, pct.or(Some(0.0)));
            let twt = calc_total_with_tax_opt(pwt, qty, 4);
            sqlx::query(
                "UPDATE contract_draft_materials SET tax_rate_pct = ?, price_with_tax = ?, total_with_tax = ?, updated_at = ? WHERE id = ?",
            )
            .bind(pct)
            .bind(pwt)
            .bind(twt)
            .bind(now)
            .bind(&rid)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(())
    }

    async fn b2_derive_contract_materials(
        &self,
        contract_id: &str,
        material_ids: &[String],
    ) -> DomainResult<()> {
        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT id, unit FROM material_bases WHERE status = 1 AND deleted = 0 AND id IN (",
        );
        for (i, mid) in material_ids.iter().enumerate() {
            if i > 0 {
                q.push(", ");
            }
            q.push_bind(mid.clone());
        }
        q.push(")");
        let bases = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        if bases.is_empty() {
            return Ok(());
        }
        let now = now_ms();
        sqlx::query("DELETE FROM contract_materials WHERE contract_id = ?")
            .bind(contract_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        for (i, b) in bases.iter().enumerate() {
            let bid: String = b.try_get("id").unwrap_or_default();
            let unit: String = b.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default();
            let cid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO contract_materials (id, contract_id, material_base_id, unit, sort_order, remark, version, synced, deleted, created_at, updated_at) VALUES (?, ?, ?, ?, ?, '由物资基础库派生', 0, 0, 0, ?, ?)",
            )
            .bind(&cid)
            .bind(contract_id)
            .bind(&bid)
            .bind(&unit)
            .bind((i + 1) as i64)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(())
    }

    pub async fn publish_contract(&self, contract_id: &str, project_id: Option<&str>) -> DomainResult<Value> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "发布合同")
            .await?;
        if c.status.as_deref() == Some("SIGNED") {
            return Err(DomainError::BadRequest(
                "合同已签章，不能重新发布；如需修改请先驳回为「合同起草」".into(),
            ));
        }
        if c.template_id.as_deref().unwrap_or("").is_empty() {
            return Err(DomainError::BadRequest("请先在基础信息中选择合同模板".into()));
        }

        let drafts = self.draft_material_list(contract_id, None).await?;
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM contract_materials WHERE contract_id = ?")
            .bind(contract_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        for (i, d) in drafts.iter().enumerate() {
            let mid = Uuid::new_v4().simple().to_string();
            let sort_order = if d.sort_order > 0 { d.sort_order } else { (i + 1) as i64 };
            sqlx::query(
                "INSERT INTO contract_materials (id, contract_id, material_base_id, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, version, synced, deleted, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
            )
            .bind(&mid)
            .bind(contract_id)
            .bind(&d.material_base_id)
            .bind(d.unit.as_deref().unwrap_or(""))
            .bind(d.qty)
            .bind(d.price_before_tax)
            .bind(d.tax_rate_pct)
            .bind(d.price_with_tax)
            .bind(d.total_with_tax)
            .bind(&d.remark)
            .bind(sort_order)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        sqlx::query(
            "UPDATE contracts SET status = 'APPROVING', version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(contract_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;

        let mut resp = json!({
            "pushed": drafts.len(),
            "status": "APPROVING",
        });

        if c.is_supplement.as_deref() == Some("Y") {
            if let Some(ref pid_c) = c.parent_contract_id {
                let supp_rows = self.load_contract_material_delta_rows(contract_id).await?;
                let parent_rows = self.load_contract_material_delta_rows(pid_c).await?;
                let (chg_amt, chg_qty) =
                    compute_supplement_delta(c.supplement_type_code.as_deref(), &supp_rows, &parent_rows);
                sqlx::query(
                    "UPDATE contracts SET change_amount = ?, change_qty = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(chg_amt)
                .bind(chg_qty)
                .bind(now_ms())
                .bind(contract_id)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
                resp["changeAmount"] = json!(chg_amt);
                resp["changeQty"] = json!(chg_qty);
            }
        }
        Ok(resp)
    }

    async fn load_contract_material_delta_rows(
        &self,
        contract_id: &str,
    ) -> DomainResult<Vec<(String, Option<f64>, Option<f64>, Option<f64>)>> {
        let rows = sqlx::query(
            "SELECT material_base_id, qty, price_with_tax, total_with_tax FROM contract_materials WHERE contract_id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                (
                    r.try_get("material_base_id").unwrap_or_default(),
                    r.try_get("qty").ok().flatten(),
                    r.try_get("price_with_tax").ok().flatten(),
                    r.try_get("total_with_tax").ok().flatten(),
                )
            })
            .collect())
    }

    // ==================== ContractExt ====================

    pub async fn get_contract_ext(
        &self,
        contract_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Option<ContractExt>> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        let row = sqlx::query("SELECT * FROM contract_exts WHERE contract_id = ?")
            .bind(contract_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        row.as_ref().map(row_to_ext).transpose()
    }

    pub async fn save_contract_ext(
        &self,
        contract_id: &str,
        data: &Value,
        project_id: Option<&str>,
    ) -> DomainResult<ContractExt> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "修改合同扩展信息")
            .await?;
        let saved = self.save_contract_ext_internal(contract_id, data, true).await?;
        self.sync_pay_ratio(contract_id).await?;
        self.get_contract_ext(contract_id, None)
            .await?
            .ok_or(DomainError::Internal("保存扩展信息失败".into()))
            .or(Ok(saved))
    }

    async fn save_contract_ext_internal(
        &self,
        contract_id: &str,
        data: &Value,
        _from_api: bool,
    ) -> DomainResult<ContractExt> {
        let now = now_ms();
        let exist = sqlx::query("SELECT id FROM contract_exts WHERE contract_id = ?")
            .bind(contract_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let finance_code = opt_str(data, "financeCode");
        let procurement_src = opt_str(data, "procurementSrc");
        let is_direct = opt_str(data, "isDirectPurchase");
        let bid_name = opt_str(data, "bidName");
        let cur_ratio = json_num(data.get("currentPayRatio"));
        let settle_ratio = json_num(data.get("settlementPayRatio"));
        let sup_cat = opt_str(data, "supplierCategory");
        let bid_start = normalize_date_str(data.get("bidStartDate"));
        let bid_win = normalize_date_str(data.get("bidWinDate"));
        let disclosure = normalize_date_str(data.get("disclosureDate"));
        let complaint = opt_str(data, "complaint");

        if let Some(row) = exist {
            let eid: String = row.try_get("id").map_err(db_err)?;
            sqlx::query(
                "UPDATE contract_exts SET finance_code = ?, procurement_src = ?, is_direct_purchase = ?, bid_name = ?, current_pay_ratio = ?, settlement_pay_ratio = ?, supplier_category = ?, bid_start_date = ?, bid_win_date = ?, disclosure_date = ?, complaint = ?, updated_at = ? WHERE id = ?",
            )
            .bind(&finance_code)
            .bind(&procurement_src)
            .bind(&is_direct)
            .bind(&bid_name)
            .bind(cur_ratio)
            .bind(settle_ratio)
            .bind(&sup_cat)
            .bind(&bid_start)
            .bind(&bid_win)
            .bind(&disclosure)
            .bind(&complaint)
            .bind(now)
            .bind(&eid)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        } else {
            let eid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO contract_exts (id, contract_id, finance_code, procurement_src, is_direct_purchase, bid_name, current_pay_ratio, settlement_pay_ratio, supplier_category, bid_start_date, bid_win_date, disclosure_date, complaint, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&eid)
            .bind(contract_id)
            .bind(&finance_code)
            .bind(&procurement_src)
            .bind(&is_direct)
            .bind(&bid_name)
            .bind(cur_ratio)
            .bind(settle_ratio)
            .bind(&sup_cat)
            .bind(&bid_start)
            .bind(&bid_win)
            .bind(&disclosure)
            .bind(&complaint)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        let r = sqlx::query("SELECT * FROM contract_exts WHERE contract_id = ?")
            .bind(contract_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        row_to_ext(&r)
    }

    pub(crate) async fn sync_pay_ratio(&self, contract_id: &str) -> DomainResult<Option<f64>> {
        let row = sqlx::query(
            "SELECT exec_status, payment_mode FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let exec_status: Option<String> = r.try_get("exec_status").ok().flatten();
        let payment_mode: Option<String> = r.try_get("payment_mode").ok().flatten();
        let ext_row = sqlx::query(
            "SELECT current_pay_ratio, settlement_pay_ratio FROM contract_exts WHERE contract_id = ?",
        )
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(er) = ext_row else {
            return Ok(None);
        };
        let cur_ratio: Option<f64> = er.try_get("current_pay_ratio").ok().flatten();
        let settle_ratio: Option<f64> = er.try_get("settlement_pay_ratio").ok().flatten();
        let Some(next) = resolve_effective_pay_ratio(
            exec_status.as_deref(),
            payment_mode.as_deref(),
            settle_ratio,
        ) else {
            return Ok(None);
        };
        if cur_ratio == Some(next) {
            return Ok(Some(next));
        }
        sqlx::query(
            "UPDATE contract_exts SET current_pay_ratio = ?, updated_at = ? WHERE contract_id = ?",
        )
        .bind(next)
        .bind(now_ms())
        .bind(contract_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(Some(next))
    }

    // ==================== Archive Check & Archive ====================

    pub async fn archive_check(&self, id: &str, project_id: &str) -> DomainResult<(Value, Vec<String>)> {
        let Some(c) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        let chain_ids = self.b2_contract_chain_ids(id).await?;
        let gated = self.require_confirmed_daily().await;
        let start_day = self.b2_project_start_day(project_id).await;

        let settlements = self.query_chain_settlements(project_id, &chain_ids).await?;
        let receipts_total = self
            .count_by_contract_ids("receipt_orders", "material_contract_id", &chain_ids)
            .await?;
        let mut unsettled_q = QueryBuilder::<Sqlite>::new(
            "SELECT COUNT(*) FROM receipt_orders WHERE deleted = 0 AND project_id = ",
        );
        unsettled_q.push_bind(project_id.to_string());
        unsettled_q.push(" AND settlement_id IS NULL AND material_contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                unsettled_q.push(", ");
            }
            unsettled_q.push_bind(cid.clone());
        }
        unsettled_q.push(")");
        let unsettled_receipts: i64 = unsettled_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let finals = self.query_chain_finals(project_id, &chain_ids).await?;
        let invoice_count = self
            .count_by_contract_ids("invoices", "contract_id", &chain_ids)
            .await?;
        let mut pend_inv_q = QueryBuilder::<Sqlite>::new(
            "SELECT COUNT(*) FROM invoices WHERE deleted = 0 AND project_id = ",
        );
        pend_inv_q.push_bind(project_id.to_string());
        pend_inv_q.push(" AND status_code = 'WAIT_VERIFY' AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                pend_inv_q.push(", ");
            }
            pend_inv_q.push_bind(cid.clone());
        }
        pend_inv_q.push(")");
        let pending_invoices: i64 = pend_inv_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let payment_count = self
            .count_by_contract_ids("payment_records", "contract_id", &chain_ids)
            .await?;
        let mut paid_q = QueryBuilder::<Sqlite>::new(
            "SELECT COALESCE(SUM(amount), 0.0) FROM payment_records WHERE deleted = 0 AND project_id = ",
        );
        paid_q.push_bind(project_id.to_string());
        paid_q.push(" AND (status_code IS NULL OR status_code NOT IN ('FAILED', 'REFUNDED')) AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                paid_q.push(", ");
            }
            paid_q.push_bind(cid.clone());
        }
        paid_q.push(")");
        let paid_sum: f64 = paid_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut daily_q = QueryBuilder::<Sqlite>::new(
            "SELECT DISTINCT entry_date FROM daily_reports WHERE deleted = 0 AND project_id = ",
        );
        daily_q.push_bind(project_id.to_string());
        daily_q.push(" AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                daily_q.push(", ");
            }
            daily_q.push_bind(cid.clone());
        }
        daily_q.push(")");
        if gated {
            daily_q.push(" AND confirm_status_code = 'CONFIRMED'");
        }
        let entry_dates: Vec<Option<String>> = daily_q
            .build_query_scalar()
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let settled_periods: HashSet<String> = settlements
            .iter()
            .filter_map(|(_, _, _, sd)| period_key_of(start_day, sd.as_deref()))
            .collect();
        let daily_without_settlement = entry_dates
            .iter()
            .filter(|ed| match period_key_of(start_day, ed.as_deref()) {
                Some(k) => !settled_periods.contains(&k),
                None => true,
            })
            .count();

        let settled_amount = self.b2_chain_settled_total(id, None).await?;
        let unpaid_amount = cms_calc::calc_round2(Some(settled_amount - paid_sum));

        let has_any_downstream = receipts_total
            + settlements.len() as i64
            + finals.len() as i64
            + invoice_count
            + payment_count
            + entry_dates.len() as i64
            > 0;

        let mut blockers: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();

        if c.status.as_deref() != Some("SIGNED") {
            blockers.push("合同尚未签章".into());
        }
        let draft_codes: Vec<String> = settlements
            .iter()
            .filter(|(_, _, st, _)| st.as_deref() == Some("DRAFT"))
            .take(5)
            .map(|(sid, scode, _, _)| scode.clone().unwrap_or_else(|| sid.clone()))
            .collect();
        if !draft_codes.is_empty() {
            blockers.push(format!("存在草稿结算单：{}", draft_codes.join("、")));
        }
        let pending_final_codes: Vec<String> = finals
            .iter()
            .filter(|(_, _, st)| st.as_deref() != Some("SETTLED"))
            .take(5)
            .map(|(fid, fcode, _)| fcode.clone().unwrap_or_else(|| fid.clone()))
            .collect();
        if !pending_final_codes.is_empty() {
            blockers.push(format!("存在未完成的总结算单：{}", pending_final_codes.join("、")));
        }
        if unsettled_receipts > 0 {
            blockers.push(format!("存在 {} 张未挂结算单的收领单", unsettled_receipts));
        }
        if daily_without_settlement > 0 {
            blockers.push(format!(
                "存在未纳入结算的总日报行（涉及 {} 个进场日期）",
                daily_without_settlement
            ));
        }
        if has_any_downstream && c.exec_status.as_deref() != Some("DONE_SETTLED") {
            blockers.push("合同尚未「已完已结」（存在下游单据，需先完成总结算）".into());
        }

        if pending_invoices > 0 {
            warnings.push(format!("有 {} 张发票待查验（归档后仍可补录/查验）", pending_invoices));
        }
        if unpaid_amount > 0.0 {
            warnings.push(format!(
                "尚有未付款金额 {:.2} 元（归档后仍可补录付款）",
                unpaid_amount
            ));
        }

        let check = json!({
            "canArchive": blockers.is_empty(),
            "blockers": blockers,
            "warnings": warnings,
            "archivedAt": c.archived_at,
            "archivedBy": c.archived_by,
            "execStatus": c.exec_status,
        });
        Ok((check, chain_ids))
    }

    async fn query_chain_settlements(
        &self,
        project_id: &str,
        chain_ids: &[String],
    ) -> DomainResult<Vec<(String, Option<String>, Option<String>, Option<String>)>> {
        if chain_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT id, code, status_code, settle_date FROM settlements WHERE deleted = 0 AND project_id = ",
        );
        q.push_bind(project_id.to_string());
        q.push(" AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                q.push(", ");
            }
            q.push_bind(cid.clone());
        }
        q.push(")");
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                (
                    r.try_get("id").unwrap_or_default(),
                    r.try_get("code").ok().flatten(),
                    r.try_get("status_code").ok().flatten(),
                    r.try_get("settle_date").ok().flatten(),
                )
            })
            .collect())
    }

    async fn query_chain_finals(
        &self,
        project_id: &str,
        chain_ids: &[String],
    ) -> DomainResult<Vec<(String, Option<String>, Option<String>)>> {
        if chain_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT id, code, status_code FROM final_settlements WHERE deleted = 0 AND project_id = ",
        );
        q.push_bind(project_id.to_string());
        q.push(" AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                q.push(", ");
            }
            q.push_bind(cid.clone());
        }
        q.push(")");
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                (
                    r.try_get("id").unwrap_or_default(),
                    r.try_get("code").ok().flatten(),
                    r.try_get("status_code").ok().flatten(),
                )
            })
            .collect())
    }

    pub async fn archive_contract(
        &self,
        id: &str,
        project_id: &str,
        operator_id: Option<&str>,
        operator_name: &str,
    ) -> DomainResult<Contract> {
        let Some(c) = self.get_contract(id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        if c.archived_at.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
            return Err(DomainError::BadRequest(
                "合同已归档（单向归档，不提供解除归档）".into(),
            ));
        }
        let (check, chain_ids) = self.archive_check(id, project_id).await?;
        if check.get("canArchive").and_then(|v| v.as_bool()) != Some(true) {
            let blockers = check
                .get("blockers")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join("；")
                })
                .unwrap_or_default();
            return Err(DomainError::BadRequest(format!(
                "合同归档前需先完成以下事项：{}",
                blockers
            )));
        }
        let now = now_ms();
        let archived_at = fmt_ms(now);
        for cid in &chain_ids {
            sqlx::query(
                "UPDATE contracts SET archived_at = ?, archived_by = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
            )
            .bind(&archived_at)
            .bind(operator_name)
            .bind(now)
            .bind(cid)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            self.insert_contract_change_log(
                cid,
                "archivedAt",
                "归档",
                None,
                Some(operator_name),
                operator_id,
                Some(operator_name),
            )
            .await?;
        }
        self.get_contract_detail(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("归档后读取合同失败".into()))
    }

    // ==================== Fulfillment & Milestones ====================

    pub async fn fulfillment_summary(&self, contract_id: &str, project_id: &str) -> DomainResult<Value> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        let chain_ids = self.b2_contract_chain_ids(contract_id).await?;
        let gated = self.require_confirmed_daily().await;
        let current_amount = self.contract_chain_amount(contract_id).await?;

        let mut ord_q = QueryBuilder::<Sqlite>::new(
            "SELECT qty FROM contract_materials WHERE deleted = 0 AND contract_id IN (",
        );
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                ord_q.push(", ");
            }
            ord_q.push_bind(cid.clone());
        }
        ord_q.push(")");
        let ord_rows = ord_q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let ordered_qty: Option<f64> = if ord_rows.is_empty()
            || ord_rows
                .iter()
                .any(|r| r.try_get::<Option<f64>, _>("qty").ok().flatten().is_none())
        {
            None
        } else {
            let sum: f64 = ord_rows
                .iter()
                .filter_map(|r| r.try_get::<Option<f64>, _>("qty").ok().flatten())
                .sum();
            Some(cms_calc::calc_round4(Some(sum)))
        };

        let mut daily_q = QueryBuilder::<Sqlite>::new(
            "SELECT COALESCE(SUM(settle_qty), 0.0) FROM daily_reports WHERE deleted = 0 AND project_id = ",
        );
        daily_q.push_bind(project_id.to_string());
        daily_q.push(" AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                daily_q.push(", ");
            }
            daily_q.push_bind(cid.clone());
        }
        daily_q.push(")");
        if gated {
            daily_q.push(" AND confirm_status_code = 'CONFIRMED'");
        }
        let daily_sum: f64 = daily_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        let received_qty = cms_calc::calc_round4(Some(daily_sum));

        let settled_amount = self.b2_chain_settled_total(contract_id, None).await?;

        let mut pay_q = QueryBuilder::<Sqlite>::new(
            "SELECT COALESCE(SUM(amount), 0.0) FROM payment_records WHERE deleted = 0 AND project_id = ",
        );
        pay_q.push_bind(project_id.to_string());
        pay_q.push(" AND (status_code IS NULL OR status_code NOT IN ('FAILED', 'REFUNDED')) AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                pay_q.push(", ");
            }
            pay_q.push_bind(cid.clone());
        }
        pay_q.push(")");
        let paid_raw: f64 = pay_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        let paid_amount = cms_calc::calc_round2(Some(paid_raw));

        let mut inv_q = QueryBuilder::<Sqlite>::new(
            "SELECT COALESCE(SUM(amount_with_tax), 0.0) FROM invoices WHERE deleted = 0 AND project_id = ",
        );
        inv_q.push_bind(project_id.to_string());
        inv_q.push(" AND (status_code IS NULL OR status_code NOT IN ('CANCELLED', 'RED')) AND contract_id IN (");
        for (i, cid) in chain_ids.iter().enumerate() {
            if i > 0 {
                inv_q.push(", ");
            }
            inv_q.push_bind(cid.clone());
        }
        inv_q.push(")");
        let inv_raw: f64 = inv_q
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        let invoiced_amount = cms_calc::calc_round2(Some(inv_raw));

        let milestones = self.list_milestones(contract_id, project_id).await?;
        let ratio_opt = |num: f64, den: Option<f64>| -> Option<f64> {
            match den {
                Some(d) if d > 0.0 => Some(cms_calc::calc_round4(Some(num / d))),
                _ => None,
            }
        };

        Ok(json!({
            "contractId": contract_id,
            "chainIds": chain_ids,
            "currentAmount": current_amount,
            "orderedQty": ordered_qty,
            "receivedQty": received_qty,
            "dailyQty": received_qty,
            "settledAmount": settled_amount,
            "paidAmount": paid_amount,
            "invoicedAmount": invoiced_amount,
            "receivedRatio": ratio_opt(received_qty, ordered_qty),
            "settledRatio": ratio_opt(settled_amount, current_amount),
            "paidVsSettledRatio": ratio_opt(paid_amount, if settled_amount > 0.0 { Some(settled_amount) } else { None }),
            "paidVsContractRatio": ratio_opt(paid_amount, current_amount),
            "invoiceRatio": ratio_opt(invoiced_amount, current_amount),
            "remainingToReceiveQty": ordered_qty.map(|o| cms_calc::calc_round4(Some(o - received_qty))),
            "remainingToSettleAmount": current_amount.map(|ca| cms_calc::calc_round2(Some(ca - settled_amount))),
            "unpaidAmount": cms_calc::calc_round2(Some(settled_amount - paid_amount)),
            "hasReceiptNoSettlement": received_qty > 0.0 && settled_amount <= 0.0,
            "hasSettlementNoPayment": settled_amount > 0.0 && paid_amount <= 0.0,
            "milestones": milestones,
        }))
    }

    pub async fn list_milestones(
        &self,
        contract_id: &str,
        project_id: &str,
    ) -> DomainResult<Vec<ContractFulfillment>> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        let rows = sqlx::query(
            "SELECT * FROM contract_fulfillments WHERE contract_id = ? AND project_id = ? AND deleted = 0 ORDER BY plan_date ASC, created_at ASC",
        )
        .bind(contract_id)
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let today = Utc::now().date_naive();
        rows.iter().map(|r| row_to_fulfillment(r, today)).collect()
    }

    pub async fn create_milestone(
        &self,
        contract_id: &str,
        data: &Value,
        project_id: &str,
        user_id: Option<&str>,
    ) -> DomainResult<ContractFulfillment> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::NotFound("合同不存在".into()));
        }
        self.assert_contract_writable(Some(contract_id), "新增履约节点")
            .await?;
        let name = str_field(data, "name")
            .ok_or_else(|| DomainError::BadRequest("履约节点名称不能为空".into()))?;
        let status_code = opt_str(data, "statusCode").filter(|s| !s.is_empty());
        if let Some(ref st) = status_code {
            if !matches!(st.as_str(), "PENDING" | "DONE" | "SKIPPED") {
                return Err(DomainError::BadRequest(
                    "履约节点状态取值非法（PENDING / DONE / SKIPPED）".into(),
                ));
            }
        }
        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO contract_fulfillments (id, project_id, contract_id, name, plan_date, actual_date, owner, status_code, remark, created_by, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(project_id)
        .bind(contract_id)
        .bind(&name)
        .bind(normalize_date_str(data.get("planDate")))
        .bind(normalize_date_str(data.get("actualDate")))
        .bind(opt_str(data, "owner"))
        .bind(&status_code)
        .bind(opt_str(data, "remark"))
        .bind(user_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        let r = sqlx::query("SELECT * FROM contract_fulfillments WHERE id = ?")
            .bind(&id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        row_to_fulfillment(&r, Utc::now().date_naive())
    }

    pub async fn update_milestone(
        &self,
        contract_id: &str,
        milestone_id: &str,
        data: &Value,
        project_id: &str,
    ) -> DomainResult<ContractFulfillment> {
        let Some(r) = sqlx::query(
            "SELECT * FROM contract_fulfillments WHERE id = ? AND contract_id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(milestone_id)
        .bind(contract_id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        else {
            return Err(DomainError::NotFound("履约节点不存在".into()));
        };
        let existing = row_to_fulfillment(&r, Utc::now().date_naive())?;
        let provided = data
            .get("version")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| DomainError::Conflict("缺少 version 字段（乐观锁），请刷新后重试".into()))?;
        if provided != existing.version {
            return Err(DomainError::Conflict(
                "数据已被其他用户修改，请刷新后重试".into(),
            ));
        }
        self.assert_contract_writable(Some(contract_id), "修改履约节点")
            .await?;

        let status_code = if data.get("statusCode").is_some() {
            let st = opt_str(data, "statusCode").filter(|s| !s.is_empty());
            if let Some(ref s) = st {
                if !matches!(s.as_str(), "PENDING" | "DONE" | "SKIPPED") {
                    return Err(DomainError::BadRequest(
                        "履约节点状态取值非法（PENDING / DONE / SKIPPED）".into(),
                    ));
                }
            }
            st
        } else {
            existing.status_code
        };
        let name = str_field(data, "name").unwrap_or(existing.name);
        let plan_date = if data.get("planDate").is_some() {
            normalize_date_str(data.get("planDate"))
        } else {
            existing.plan_date
        };
        let actual_date = if data.get("actualDate").is_some() {
            normalize_date_str(data.get("actualDate"))
        } else {
            existing.actual_date
        };
        let owner = if data.get("owner").is_some() {
            opt_str(data, "owner")
        } else {
            existing.owner
        };
        let remark = if data.get("remark").is_some() {
            opt_str(data, "remark")
        } else {
            existing.remark
        };
        let res = sqlx::query(
            "UPDATE contract_fulfillments SET name = ?, plan_date = ?, actual_date = ?, owner = ?, status_code = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ?",
        )
        .bind(&name)
        .bind(&plan_date)
        .bind(&actual_date)
        .bind(&owner)
        .bind(&status_code)
        .bind(&remark)
        .bind(now_ms())
        .bind(milestone_id)
        .bind(existing.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict(
                "数据已被其他用户修改，请刷新后重试".into(),
            ));
        }
        let updated = sqlx::query("SELECT * FROM contract_fulfillments WHERE id = ?")
            .bind(milestone_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        row_to_fulfillment(&updated, Utc::now().date_naive())
    }

    pub async fn delete_milestone(
        &self,
        contract_id: &str,
        milestone_id: &str,
        project_id: &str,
    ) -> DomainResult<bool> {
        let hit: Option<String> = sqlx::query_scalar(
            "SELECT id FROM contract_fulfillments WHERE id = ? AND contract_id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(milestone_id)
        .bind(contract_id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if hit.is_none() {
            return Err(DomainError::NotFound("履约节点不存在".into()));
        }
        self.assert_contract_writable(Some(contract_id), "删除履约节点")
            .await?;
        sqlx::query(
            "UPDATE contract_fulfillments SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now_ms())
        .bind(milestone_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    // ==================== Export Word / Template / Import ====================

    pub async fn export_contract_word(
        &self,
        id: &str,
        project_id: &str,
    ) -> DomainResult<(Vec<u8>, String)> {
        let Some(c) = self.get_contract_detail(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        let is_draft = c.status.as_deref() == Some("DRAFT")
            || (c.status.is_none()
                && matches!(c.exec_status.as_deref(), None | Some("DRAFT") | Some("")));
        if is_draft {
            return Err(DomainError::BadRequest(
                "草稿中的合同不可导出，请先发布后再导出 Word 文件".into(),
            ));
        }
        let tpl_id = c
            .template_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DomainError::BadRequest("该合同未关联合同模板，无法导出".into()))?;

        // Try loading template file_url if a .docx template exists
        let tpl_row = sqlx::query(
            "SELECT name, file_url, content FROM contract_templates WHERE id = ? AND deleted = 0",
        )
        .bind(tpl_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;

        let mut sup_name = String::new();
        if let Some(ref snap) = c.supplier_snapshot {
            if let Ok(v) = serde_json::from_str::<Value>(snap) {
                sup_name = v
                    .get("name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
            }
        }
        if sup_name.is_empty() {
            if let Some(ref s) = c.supplier {
                sup_name = s
                    .get("name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
            }
        }

        let mat_rows = sqlx::query(
            "SELECT cm.unit, cm.qty, cm.price_before_tax, cm.tax_rate_pct, cm.price_with_tax, cm.total_with_tax, mb.name, mb.spec
             FROM contract_materials cm
             LEFT JOIN material_bases mb ON mb.id = cm.material_base_id
             WHERE cm.contract_id = ? AND cm.deleted = 0
             ORDER BY cm.sort_order ASC",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        if let Some(ref tr) = tpl_row {
            if let Some(file_url) = tr.try_get::<Option<String>, _>("file_url").ok().flatten().filter(|s| !s.is_empty()) {
                let key = file_url.trim_start_matches("/api/files/").trim_start_matches('/');
                if let Some(abs) = safe_join(&self.files_dir, key) {
                    if let Ok(tpl_bytes) = tokio::fs::read(&abs).await {
                        let mut repl = HashMap::new();
                        repl.insert("合同编号".into(), c.code.clone().unwrap_or_default());
                        repl.insert("合同名称".into(), c.name.clone());
                        repl.insert(
                            "合同额".into(),
                            c.amount.map(|v| format!("{:.2}", v)).unwrap_or_default(),
                        );
                        repl.insert(
                            "合同额大写".into(),
                            cms_calc::calc_amount_to_chinese_capital(
                                &c.amount.unwrap_or(0.0).to_string(),
                            ),
                        );
                        repl.insert("供应商名称".into(), sup_name.clone());
                        repl.insert("乙方名称".into(), sup_name.clone());
                        repl.insert(
                            "签订日期".into(),
                            c.sign_date.clone().unwrap_or_default(),
                        );
                        if let Ok(rendered) = ooxml::render_docx_template_bytes(&tpl_bytes, &repl) {
                            return Ok((rendered, format!("{}.docx", c.name)));
                        }
                    }
                }
            }
        }

        // Fallback / standalone DOCX generation from contract + supplier snapshot + materials + clauses
        let mut paras = vec![
            format!("合同编号：{}", c.code.as_deref().unwrap_or("")),
            format!("合同名称：{}", c.name),
            format!("供应商：{}", sup_name),
            format!(
                "合同金额：{} 元（大写：{}）",
                c.amount.map(|v| format!("{:.2}", v)).unwrap_or_else(|| "0.00".into()),
                cms_calc::calc_amount_to_chinese_capital(&c.amount.unwrap_or(0.0).to_string())
            ),
            format!("签订日期：{}", c.sign_date.as_deref().unwrap_or("")),
        ];
        if !mat_rows.is_empty() {
            paras.push("【合同物资清单】".into());
            for (i, mr) in mat_rows.iter().enumerate() {
                let mn: String = mr.try_get::<Option<String>, _>("name").ok().flatten().unwrap_or_default();
                let sp: String = mr.try_get::<Option<String>, _>("spec").ok().flatten().unwrap_or_default();
                let un: String = mr.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default();
                let q: Option<f64> = mr.try_get("qty").ok().flatten();
                let tot: Option<f64> = mr.try_get("total_with_tax").ok().flatten();
                paras.push(format!(
                    "{}. {} / {} | 单位: {} | 数量: {} | 含税合价: {}",
                    i + 1,
                    mn,
                    sp,
                    un,
                    q.map(|v| v.to_string()).unwrap_or_default(),
                    tot.map(|v| format!("{:.2}", v)).unwrap_or_default()
                ));
            }
        }
        let bytes = ooxml::write_docx_from_text(&c.name, &paras)
            .map_err(DomainError::Internal)?;
        Ok((bytes, format!("{}.docx", c.name)))
    }

    pub async fn contract_template_xlsx(&self) -> DomainResult<(Vec<u8>, String)> {
        let bytes = ooxml::write_xlsx(
            "数据",
            &[
                "合同编号",
                "合同名称",
                "合同类型",
                "供应商",
                "签订日期",
                "合同额",
                "税率(%)",
                "备注",
            ],
            &[vec![
                "HT-2026-0001".into(),
                "螺纹钢采购合同".into(),
                "采购合同".into(),
                "某某钢铁贸易有限公司".into(),
                "2026-08-20".into(),
                "6900000".into(),
                "13".into(),
                "示例行：导入时自动忽略".into(),
            ]],
        )
        .map_err(DomainError::Internal)?;
        Ok((bytes, "合同台账导入模板.xlsx".into()))
    }

    pub async fn import_contracts(
        &self,
        bytes: &[u8],
        file_name: &str,
        project_id: &str,
        user_id: Option<&str>,
        validate_only: bool,
    ) -> DomainResult<Value> {
        let rows = ooxml::read_xlsx_or_csv(bytes, file_name).map_err(DomainError::BadRequest)?;
        if rows.len() <= 1 {
            return Ok(json!({
                "total": 0,
                "created": 0,
                "updated": 0,
                "errors": [],
                "valid": true,
            }));
        }
        let headers = &rows[0];
        let col_idx = |name: &str| headers.iter().position(|h| h.trim() == name);
        let idx_code = col_idx("合同编号");
        let idx_name = col_idx("合同名称");
        let idx_type = col_idx("合同类型");
        let idx_sup = col_idx("供应商");
        let idx_date = col_idx("签订日期");
        let idx_amt = col_idx("合同额");
        let idx_tax = col_idx("税率(%)");
        let idx_remark = col_idx("备注");

        let type_opts = self.b2_dict_options("contract_type", None).await;
        let mut seen_codes: HashSet<String> = HashSet::new();
        let mut errors: Vec<Value> = Vec::new();
        let mut plans: Vec<Value> = Vec::new();
        let mut total = 0usize;

        for (ri, r) in rows.iter().enumerate().skip(1) {
            // Skip template example row (row 2 when remark starts with 示例行)
            if ri == 1
                && idx_remark
                    .and_then(|i| r.get(i))
                    .map(|s| s.contains("示例行"))
                    .unwrap_or(false)
            {
                continue;
            }
            total += 1;
            let row_no = ri + 1;
            let cell = |idx: Option<usize>| -> String {
                idx.and_then(|i| r.get(i))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default()
            };
            let code = cell(idx_code);
            if code.is_empty() {
                errors.push(json!({ "row": row_no, "field": "合同编号", "message": "合同编号为必填项" }));
                continue;
            }
            if !seen_codes.insert(code.clone()) {
                errors.push(json!({ "row": row_no, "field": "合同编号", "message": format!("批内重复：合同编号 {}", code) }));
                continue;
            }
            if self.check_contract_code(&code, None).await? {
                errors.push(json!({ "row": row_no, "field": "合同编号", "message": format!("合同编号 {} 已存在", code) }));
                continue;
            }
            let sup_name = cell(idx_sup);
            if sup_name.is_empty() {
                errors.push(json!({ "row": row_no, "field": "供应商", "message": "供应商为必填项" }));
                continue;
            }
            let sup_row = sqlx::query(
                "SELECT id, status FROM suppliers WHERE name = ? AND deleted = 0 LIMIT 1",
            )
            .bind(&sup_name)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            let Some(sr) = sup_row else {
                errors.push(json!({ "row": row_no, "field": "供应商", "message": format!("供应商库中不存在「{}」", sup_name) }));
                continue;
            };
            let sup_id: String = sr.try_get("id").unwrap_or_default();
            let amt_str = cell(idx_amt);
            let Some(amt) = cms_calc::calc_num(&amt_str) else {
                errors.push(json!({ "row": row_no, "field": "合同额", "message": "合同额为必填数字" }));
                continue;
            };
            let tax_str = cell(idx_tax);
            let tax = if tax_str.is_empty() {
                None
            } else {
                cms_calc::calc_num(&tax_str)
            };
            let type_raw = cell(idx_type);
            let type_code = if type_raw.is_empty() {
                None
            } else if let Some((tc, _, _)) = type_opts
                .iter()
                .find(|(c, n, _)| c == &type_raw || n == &type_raw)
            {
                Some(tc.clone())
            } else if type_opts.is_empty() {
                Some(type_raw)
            } else {
                errors.push(json!({ "row": row_no, "field": "合同类型", "message": format!("合同类型「{}」在字典里找不到", type_raw) }));
                continue;
            };
            let name = {
                let n = cell(idx_name);
                if n.is_empty() { code.clone() } else { n }
            };
            let sign_date = cell(idx_date);
            let remark = cell(idx_remark);
            plans.push(json!({
                "code": code,
                "name": name,
                "typeCode": type_code,
                "supplierId": sup_id,
                "signDate": if sign_date.is_empty() { Value::Null } else { Value::String(sign_date) },
                "amount": amt,
                "taxRatePct": tax,
                "remark": if remark.is_empty() { Value::Null } else { Value::String(remark) },
                "autoName": false,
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
            self.create_contract_full(p, Some(project_id), user_id, true)
                .await?;
        }
        Ok(json!({
            "created": plans.len(),
            "errors": [],
        }))
    }
}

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
