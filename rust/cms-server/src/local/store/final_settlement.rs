//! 本地总结算单存取、附件收口联动与导出。

use super::migrations_batch2::*;
use super::*;
use crate::local::ooxml;
use chrono::Local;
use serde_json::json;
use std::collections::{HashMap, HashSet};

const FINAL_SETTLEMENT_MAX_ITEMS: usize = 36;

pub(crate) fn row_to_final_settlement_item(r: &SqliteRow) -> DomainResult<FinalSettlementItem> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    Ok(FinalSettlementItem {
        id: r.try_get("id").map_err(db_err)?,
        final_settlement_id: r.try_get("final_settlement_id").map_err(db_err)?,
        settle_month: r.try_get("settle_month").map_err(db_err)?,
        amount: r.try_get("amount").ok().flatten(),
        settlement_id: r.try_get("settlement_id").ok().flatten(),
        sort_order: r.try_get("sort_order").unwrap_or(0),
        created_at: fmt_ms(created),
    })
}

pub(crate) fn row_to_final_settlement(r: &SqliteRow) -> DomainResult<FinalSettlement> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(FinalSettlement {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").map_err(db_err)?,
        code: r.try_get("code").ok().flatten(),
        status_code: r
            .try_get("status_code")
            .unwrap_or_else(|_| "PENDING_ATTACHMENT".into()),
        settled_at: r.try_get("settled_at").ok().flatten(),
        total_amount: r.try_get("total_amount").ok().flatten(),
        reduce_amount: r.try_get("reduce_amount").ok().flatten(),
        doc_number: r.try_get("doc_number").ok().flatten(),
        attachment_url: r.try_get("attachment_url").ok().flatten(),
        attachment_name: r.try_get("attachment_name").ok().flatten(),
        remark: r.try_get("remark").ok().flatten(),
        created_by: r.try_get("created_by").ok().flatten(),
        created_at: fmt_ms(created),
        version: r.try_get("version").map_err(db_err)?,
        updated_at: fmt_ms(updated),
        contract: None,
        items: None,
    })
}

fn is_valid_ym(s: &str) -> bool {
    s.len() == 7
        && s.as_bytes()[4] == b'-'
        && s[..4].chars().all(|c| c.is_ascii_digit())
        && s[5..].chars().all(|c| c.is_ascii_digit())
        && (1..=12).contains(&s[5..].parse::<u32>().unwrap_or(0))
}

impl LocalStore {
    async fn hydrate_final_settlement(&self, f: &mut FinalSettlement) -> DomainResult<()> {
        if let Some(r) = sqlx::query(
            "SELECT id, COALESCE(code, contract_code) AS code, name, exec_status FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(&f.contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        {
            f.contract = Some(json!({
                "id": r.try_get::<String, _>("id").unwrap_or_default(),
                "code": r.try_get::<Option<String>, _>("code").ok().flatten(),
                "name": r.try_get::<String, _>("name").unwrap_or_default(),
                "execStatus": r.try_get::<Option<String>, _>("exec_status").ok().flatten(),
            }));
        }
        let items = sqlx::query(
            "SELECT * FROM final_settlement_items WHERE final_settlement_id = ? ORDER BY sort_order ASC, created_at ASC",
        )
        .bind(&f.id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        f.items = Some(
            items
                .iter()
                .map(row_to_final_settlement_item)
                .collect::<DomainResult<Vec<_>>>()?,
        );
        Ok(())
    }

    pub async fn list_final_settlements(
        &self,
        project_id: &str,
        query: &HashMap<String, String>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<FinalSettlement>, i64)> {
        let mut cq = QueryBuilder::<Sqlite>::new(
            "SELECT COUNT(*) FROM final_settlements f LEFT JOIN contracts c ON c.id = f.contract_id WHERE f.deleted = 0 AND f.project_id = ",
        );
        cq.push_bind(project_id.to_string());
        push_final_filters(&mut cq, query);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q = QueryBuilder::<Sqlite>::new(
            "SELECT f.* FROM final_settlements f LEFT JOIN contracts c ON c.id = f.contract_id WHERE f.deleted = 0 AND f.project_id = ",
        );
        q.push_bind(project_id.to_string());
        push_final_filters(&mut q, query);
        q.push(" ORDER BY f.created_at DESC, f.id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut list = rows
            .iter()
            .map(row_to_final_settlement)
            .collect::<DomainResult<Vec<_>>>()?;
        for f in &mut list {
            self.hydrate_final_settlement(f).await?;
        }
        Ok((list, total))
    }

    pub async fn get_final_settlement(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Option<FinalSettlement>> {
        let row = sqlx::query("SELECT * FROM final_settlements WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let mut f = row_to_final_settlement(&r)?;
        if let Some(pid) = project_id {
            if f.project_id != pid {
                return Ok(None);
            }
        }
        self.hydrate_final_settlement(&mut f).await?;
        Ok(Some(f))
    }

    async fn next_final_code(&self, project_id: &str, contract_code: &str) -> DomainResult<String> {
        let day = Local::now().format("%Y%m%d").to_string();
        let base = format!("ZJS-{}-{}", contract_code, day);
        for i in 0..20 {
            let code = if i == 0 {
                base.clone()
            } else {
                format!("{}-{}", base, i + 1)
            };
            let dup: Option<String> = sqlx::query_scalar(
                "SELECT id FROM final_settlements WHERE project_id = ? AND code = ? AND deleted = 0 LIMIT 1",
            )
            .bind(project_id)
            .bind(&code)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if dup.is_none() {
                return Ok(code);
            }
        }
        Err(DomainError::BadRequest("总结算单编号生成失败，请重试".into()))
    }

    async fn build_final_doc_number(&self, project_id: &str, include_self: bool) -> DomainResult<String> {
        let now = Local::now();
        let year = now.year();
        let year_start_ms = chrono::NaiveDate::from_ymd_opt(year, 1, 1)
            .and_then(|d| d.and_hms_opt(0, 0, 0))
            .map(|dt| dt.and_utc().timestamp_millis())
            .unwrap_or(0);
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM final_settlements WHERE project_id = ? AND created_at >= ? AND deleted = 0",
        )
        .bind(project_id)
        .bind(year_start_ms)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        let p_row = sqlx::query(
            "SELECT code, code_abbr, branch_company_abbr FROM projects WHERE id = ? AND deleted = 0",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let branch = p_row
            .as_ref()
            .and_then(|r| r.try_get::<Option<String>, _>("branch_company_abbr").ok().flatten())
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "TMHB".into());
        let proj_code = p_row
            .as_ref()
            .and_then(|r| {
                r.try_get::<Option<String>, _>("code_abbr")
                    .ok()
                    .flatten()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| r.try_get::<Option<String>, _>("code").ok().flatten())
            })
            .map(|s| s.trim().to_ascii_uppercase())
            .unwrap_or_default();
        let seq = (count + if include_self { 0 } else { 1 }).max(1);
        Ok(format!("{}-{}-WZZJS-{}-{:02}", branch, proj_code, year, seq))
    }

    pub async fn generate_final_settlement(
        &self,
        contract_id: &str,
        project_id: &str,
        created_by: Option<&str>,
    ) -> DomainResult<FinalSettlement> {
        if contract_id.trim().is_empty() {
            return Err(DomainError::BadRequest("请选择合同".into()));
        }
        self.assert_contract_writable(Some(contract_id), "生成总结算单")
            .await?;
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::BadRequest("合同不存在或不属于当前项目".into()));
        };
        if c.project_id != project_id {
            return Err(DomainError::BadRequest("合同不存在或不属于当前项目".into()));
        }

        let exist = sqlx::query(
            "SELECT id, code FROM final_settlements WHERE project_id = ? AND contract_id = ? AND deleted = 0 LIMIT 1",
        )
        .bind(project_id)
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if let Some(er) = exist {
            let ecode: Option<String> = er.try_get("code").ok().flatten();
            return Err(DomainError::BadRequest(format!(
                "该合同已有总结算单{}：一个合同只允许一张总结算单。",
                ecode.map(|s| format!("（{}）", s)).unwrap_or_default()
            )));
        }

        let settlements = sqlx::query(
            "SELECT id, settle_date, amount, actual_amount FROM settlements WHERE contract_id = ? AND deleted = 0 AND (status_code IS NULL OR status_code <> 'DRAFT') ORDER BY settle_date ASC, created_at ASC",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        if settlements.is_empty() {
            return Err(DomainError::BadRequest(
                "该合同没有（非草稿的）月度结算，无法生成总结算单：请先办理月度结算。".into(),
            ));
        }
        if settlements.len() > FINAL_SETTLEMENT_MAX_ITEMS {
            return Err(DomainError::BadRequest(format!(
                "该合同有 {} 期非草稿月度结算，超过总结算书模板固定槽位（{} 行），无法生成",
                settlements.len(),
                FINAL_SETTLEMENT_MAX_ITEMS
            )));
        }

        let mut items: Vec<(String, f64, String, i64)> = Vec::with_capacity(settlements.len());
        let mut amounts: Vec<f64> = Vec::with_capacity(settlements.len());
        for (i, r) in settlements.iter().enumerate() {
            let sid: String = r.try_get("id").unwrap_or_default();
            let sd: Option<String> = r.try_get("settle_date").ok().flatten();
            let month = sd
                .as_deref()
                .and_then(parse_date_ymd)
                .map(|d| format!("{:04}-{:02}", d.year(), d.month()))
                .or_else(|| sd.as_deref().and_then(|s| s.get(..7).map(|x| x.to_string())))
                .unwrap_or_default();
            let amt = cms_calc::calc_round2(Some(
                r.try_get::<Option<f64>, _>("actual_amount")
                    .ok()
                    .flatten()
                    .or_else(|| r.try_get::<Option<f64>, _>("amount").ok().flatten())
                    .unwrap_or(0.0),
            ));
            amounts.push(amt);
            items.push((month, amt, sid, (i + 1) as i64));
        }
        let total_amount = sum_amounts_2(&amounts);
        let code = self
            .next_final_code(project_id, c.code.as_deref().unwrap_or(""))
            .await?;
        let doc_number = self.build_final_doc_number(project_id, false).await?;
        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO final_settlements (id, project_id, contract_id, code, status_code, total_amount, reduce_amount, doc_number, created_by, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, 'PENDING_ATTACHMENT', ?, 0, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(project_id)
        .bind(contract_id)
        .bind(&code)
        .bind(total_amount)
        .bind(&doc_number)
        .bind(created_by)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            if e.to_string().contains("UNIQUE") {
                DomainError::BadRequest("总结算单已生成（可能并发生成），请刷新后查看".into())
            } else {
                db_err(e)
            }
        })?;

        for (month, amt, sid, sort) in items {
            let iid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO final_settlement_items (id, final_settlement_id, settle_month, amount, settlement_id, sort_order, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&iid)
            .bind(&id)
            .bind(&month)
            .bind(amt)
            .bind(&sid)
            .bind(sort)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;

        self.get_final_settlement(&id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("生成总结算单后读取失败".into()))
    }

    pub async fn update_final_settlement(
        &self,
        id: &str,
        data: &Value,
        project_id: &str,
        strict_version: bool,
    ) -> DomainResult<FinalSettlement> {
        let Some(before) = self.get_final_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("总结算单不存在".into()));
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

        self.assert_contract_writable(Some(&before.contract_id), "修改总结算单")
            .await?;

        let remark = if data.get("remark").is_some() {
            opt_str(data, "remark")
        } else {
            before.remark
        };
        let res = sqlx::query(
            "UPDATE final_settlements SET remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ?",
        )
        .bind(&remark)
        .bind(now_ms())
        .bind(id)
        .bind(before.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }
        self.get_final_settlement(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("更新总结算单后读取失败".into()))
    }

    pub async fn update_final_settlement_items(
        &self,
        id: &str,
        data: &Value,
        project_id: &str,
        strict_version: bool,
    ) -> DomainResult<FinalSettlement> {
        let Some(before) = self.get_final_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("总结算单不存在".into()));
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

        self.assert_contract_writable(Some(&before.contract_id), "编辑总结算单明细")
            .await?;
        if before.status_code != "PENDING_ATTACHMENT" {
            return Err(DomainError::BadRequest(
                "总结算单已上传附件（已结算），明细不可再修改".into(),
            ));
        }

        let incoming = data
            .get("items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if incoming.is_empty() {
            return Err(DomainError::BadRequest("至少保留一条结算明细".into()));
        }
        if incoming.len() > FINAL_SETTLEMENT_MAX_ITEMS {
            return Err(DomainError::BadRequest(format!(
                "结算明细最多 {} 行，当前 {} 行",
                FINAL_SETTLEMENT_MAX_ITEMS,
                incoming.len()
            )));
        }

        let mut normalized: Vec<(Option<String>, String, f64, i64)> = Vec::with_capacity(incoming.len());
        let mut amounts: Vec<f64> = Vec::with_capacity(incoming.len());
        for (i, it) in incoming.iter().enumerate() {
            let month = opt_str(it, "settleMonth").unwrap_or_default();
            if !is_valid_ym(&month) {
                return Err(DomainError::BadRequest(format!(
                    "第 {} 行结算月份格式应为 YYYY-MM",
                    i + 1
                )));
            }
            let amt = json_num(it.get("amount")).ok_or_else(|| {
                DomainError::BadRequest(format!("第 {} 行结算金额无效", i + 1))
            })?;
            let rounded = cms_calc::calc_round2(Some(amt));
            amounts.push(rounded);
            normalized.push((opt_str(it, "id"), month, rounded, (i + 1) as i64));
        }

        let total_amount = sum_amounts_2(&amounts);
        let reduce_amount = match data.get("reduceAmount") {
            None | Some(Value::Null) => cms_calc::calc_round2(Some(before.reduce_amount.unwrap_or(0.0))),
            Some(Value::String(s)) if s.trim().is_empty() => {
                cms_calc::calc_round2(Some(before.reduce_amount.unwrap_or(0.0)))
            }
            Some(v) => {
                let r = json_num(Some(v)).ok_or_else(|| DomainError::BadRequest("审减金额无效".into()))?;
                cms_calc::calc_round2(Some(r))
            }
        };
        if total_amount > 0.0 && reduce_amount > total_amount {
            return Err(DomainError::BadRequest(format!(
                "审减金额（{:.2}）不能大于合计金额（{:.2}）",
                reduce_amount, total_amount
            )));
        }

        let existing_items = before.items.unwrap_or_default();
        let existing_ids: HashSet<String> = existing_items.iter().map(|x| x.id.clone()).collect();
        let keep_ids: HashSet<String> = normalized
            .iter()
            .filter_map(|(id_opt, _, _, _)| id_opt.as_ref().filter(|x| existing_ids.contains(*x)).cloned())
            .collect();

        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for eid in &existing_ids {
            if !keep_ids.contains(eid) {
                sqlx::query("DELETE FROM final_settlement_items WHERE id = ? AND final_settlement_id = ?")
                    .bind(eid)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
            }
        }
        for (id_opt, month, amt, sort) in normalized {
            if let Some(eid) = id_opt.filter(|x| existing_ids.contains(x)) {
                sqlx::query(
                    "UPDATE final_settlement_items SET settle_month = ?, amount = ?, sort_order = ? WHERE id = ?",
                )
                .bind(&month)
                .bind(amt)
                .bind(sort)
                .bind(&eid)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            } else {
                let nid = Uuid::new_v4().simple().to_string();
                sqlx::query(
                    "INSERT INTO final_settlement_items (id, final_settlement_id, settle_month, amount, sort_order, created_at) VALUES (?, ?, ?, ?, ?, ?)",
                )
                .bind(&nid)
                .bind(id)
                .bind(&month)
                .bind(amt)
                .bind(sort)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
        }
        let res = sqlx::query(
            "UPDATE final_settlements SET total_amount = ?, reduce_amount = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ?",
        )
        .bind(total_amount)
        .bind(reduce_amount)
        .bind(now)
        .bind(id)
        .bind(before.version)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }
        tx.commit().await.map_err(db_err)?;

        self.get_final_settlement(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("更新总结算明细后读取失败".into()))
    }

    pub async fn attach_final_settlement(
        &self,
        id: &str,
        url: &str,
        file_name: &str,
        project_id: &str,
    ) -> DomainResult<FinalSettlement> {
        let Some(before) = self.get_final_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("总结算单不存在".into()));
        };
        self.assert_contract_writable(Some(&before.contract_id), "上传总结算单附件")
            .await?;
        if url.trim().is_empty() {
            return Err(DomainError::BadRequest("缺少附件".into()));
        }
        let now = now_ms();
        let settled_at = before.settled_at.unwrap_or_else(|| fmt_ms(now));

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "UPDATE final_settlements SET attachment_url = ?, attachment_name = ?, status_code = 'SETTLED', settled_at = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(url.trim())
        .bind(file_name.trim())
        .bind(&settled_at)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        sqlx::query(
            "UPDATE contracts SET exec_status = 'DONE_SETTLED', version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(&before.contract_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;

        self.sync_pay_ratio(&before.contract_id).await?;
        self.get_final_settlement(id, Some(project_id))
            .await?
            .ok_or_else(|| DomainError::Internal("上传附件后读取总结算单失败".into()))
    }

    pub async fn delete_final_settlement(&self, id: &str, project_id: &str) -> DomainResult<bool> {
        let Some(before) = self.get_final_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("总结算单不存在".into()));
        };
        self.assert_contract_writable(Some(&before.contract_id), "删除总结算单")
            .await?;
        let now = now_ms();
        let mut rolled_back = false;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "UPDATE final_settlements SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if before.status_code == "SETTLED" {
            let cur_exec: Option<String> = sqlx::query_scalar(
                "SELECT exec_status FROM contracts WHERE id = ? AND deleted = 0",
            )
            .bind(&before.contract_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?
            .flatten();
            if cur_exec.as_deref() == Some("DONE_SETTLED") {
                sqlx::query(
                    "UPDATE contracts SET exec_status = 'DONE_UNSETTLED', version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(now)
                .bind(&before.contract_id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                rolled_back = true;
            }
        }
        tx.commit().await.map_err(db_err)?;
        if rolled_back {
            self.sync_pay_ratio(&before.contract_id).await?;
        }
        Ok(true)
    }

    pub async fn export_final_settlement_xlsx(
        &self,
        id: &str,
        project_id: &str,
    ) -> DomainResult<(Vec<u8>, String)> {
        let Some(doc) = self.get_final_settlement(id, Some(project_id)).await? else {
            return Err(DomainError::NotFound("总结算单不存在".into()));
        };
        let contract = self.get_contract_detail(&doc.contract_id, None).await?;
        let proj_name = contract
            .as_ref()
            .and_then(|c| c.project.as_ref())
            .and_then(|p| p.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let sup_name = contract
            .as_ref()
            .and_then(|c| c.supplier.as_ref())
            .and_then(|s| s.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let c_code = contract
            .as_ref()
            .and_then(|c| c.code.clone())
            .unwrap_or_default();
        let c_name = contract.as_ref().map(|c| c.name.clone()).unwrap_or_default();
        let c_amount = contract
            .as_ref()
            .and_then(|c| c.amount)
            .map(|v| format!("{:.2}", v))
            .unwrap_or_default();
        let doc_number = match doc.doc_number.clone().filter(|s| !s.is_empty()) {
            Some(dn) => dn,
            None => self.build_final_doc_number(&doc.project_id, true).await?,
        };
        let total_amt = doc.total_amount.unwrap_or(0.0);
        let reduce_amt = doc.reduce_amount.unwrap_or(0.0);
        let approved_amt = cms_calc::calc_round2(Some(total_amt - reduce_amt));
        let approved_cap = cms_calc::calc_amount_to_chinese_capital(&approved_amt.to_string());

        let summary_rows = vec![
            vec!["结算书编号".into(), doc_number.clone()],
            vec!["单据编号".into(), doc.code.clone().unwrap_or_default()],
            vec!["项目名称".into(), proj_name],
            vec!["合同编号".into(), c_code],
            vec!["合同名称".into(), c_name.clone()],
            vec!["供方名称".into(), sup_name],
            vec!["合同金额".into(), c_amount],
            vec!["结算合计".into(), format!("{:.2}", total_amt)],
            vec!["审减金额".into(), format!("{:.2}", reduce_amt)],
            vec!["审定金额".into(), format!("{:.2}", approved_amt)],
            vec!["审定金额大写".into(), approved_cap],
        ];
        let item_rows: Vec<Vec<String>> = doc
            .items
            .unwrap_or_default()
            .into_iter()
            .map(|it| {
                vec![
                    it.sort_order.to_string(),
                    it.settle_month,
                    it.amount.map(|v| format!("{:.2}", v)).unwrap_or_default(),
                ]
            })
            .collect();

        let bytes = ooxml::write_xlsx_multi(&[
            ("物资结算书", vec!["项目", "内容"], summary_rows),
            ("月度结算明细", vec!["序号", "结算月份", "结算金额"], item_rows),
        ])
        .map_err(DomainError::Internal)?;

        let filename = format!(
            "物资结算书-{}.xlsx",
            doc.code.unwrap_or_else(|| doc_number)
        );
        Ok((bytes, filename))
    }
}

fn push_final_filters(q: &mut QueryBuilder<'_, Sqlite>, query: &HashMap<String, String>) {
    if let Some(v) = query.get("contractId").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND f.contract_id = ");
        q.push_bind(v.to_string());
    }
    if let Some(v) = query.get("statusCode").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND f.status_code = ");
        q.push_bind(v.to_string());
    }
    if let Some(kw) = query.get("keyword").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (f.code LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR c.name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
}

impl FinalSettlementRepo for LocalStore {
    async fn list(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<FinalSettlement>, i64)> {
        let mut q = HashMap::new();
        if let Some(c) = contract_id {
            q.insert("contractId".into(), c.to_string());
        }
        if let Some(k) = keyword {
            q.insert("keyword".into(), k.to_string());
        }
        self.list_final_settlements(project_id, &q, page, page_size).await
    }

    async fn get(&self, project_id: &str, id: &str) -> DomainResult<Option<FinalSettlement>> {
        self.get_final_settlement(id, Some(project_id)).await
    }
}
