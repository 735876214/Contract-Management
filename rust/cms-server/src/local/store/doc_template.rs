use chrono::{TimeZone, Utc};
use cms_calc::{calc_amount_to_chinese_capital, calc_round2};
use cms_domain::entities::ContractTemplate;
use cms_domain::ports::DocTemplateRepo;
use cms_domain::{DomainError, DomainResult};
use serde_json::Value;
use sqlx::Row;
use std::collections::HashMap;
use uuid::Uuid;

use super::template::row_to_contract_template;
use super::{db_err, now_ms, safe_join, LocalStore};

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

fn format_doc_money(val: Option<f64>) -> String {
    let Some(n) = val else {
        return String::new();
    };
    if !n.is_finite() {
        return String::new();
    }
    let rounded = calc_round2(Some(n));
    let neg = rounded < 0.0;
    let abs_str = format!("{:.2}", rounded.abs());
    let parts: Vec<&str> = abs_str.split('.').collect();
    let int_part = parts[0];
    let dec_part = parts.get(1).copied().unwrap_or("00");
    let mut grouped = String::new();
    for (idx, ch) in int_part.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let int_grouped: String = grouped.chars().rev().collect();
    if neg {
        format!("-{}.{}", int_grouped, dec_part)
    } else {
        format!("{}.{}", int_grouped, dec_part)
    }
}

fn format_doc_date(ms: Option<i64>) -> String {
    let Some(ts) = ms else {
        return String::new();
    };
    Utc.timestamp_millis_opt(ts)
        .single()
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn normalize_doc_key(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    while s.starts_with("/api/files/") {
        s = s.trim_start_matches("/api/files/").to_string();
    }
    s.trim_start_matches('/').to_string()
}

fn parse_status_int(v: Option<&Value>, fallback: i64) -> DomainResult<i64> {
    let Some(val) = v else {
        return Ok(fallback);
    };
    if val.is_null() {
        return Ok(fallback);
    }
    if let Some(n) = val.as_i64() {
        if n == 0 || n == 1 {
            return Ok(n);
        }
    }
    if let Some(b) = val.as_bool() {
        return Ok(if b { 1 } else { 0 });
    }
    if let Some(s) = val.as_str() {
        if s == "1" || s.eq_ignore_ascii_case("true") {
            return Ok(1);
        }
        if s == "0" || s.eq_ignore_ascii_case("false") {
            return Ok(0);
        }
    }
    Err(DomainError::BadRequest("状态只能为 0（停用）或 1（启用）".into()))
}

impl LocalStore {
    pub async fn list_doc_templates(
        &self,
        project_id: Option<&str>,
        query: &Value,
    ) -> DomainResult<Vec<ContractTemplate>> {
        let codes = self.doc_template_category_codes().await;
        let category_code = opt_str(query, &["categoryCode", "category"]);
        let keyword = opt_str(query, &["keyword", "search"]).map(|s| format!("%{}%", s));
        let status = if let Some(v) = query.get("status") {
            if v.as_str().map(|s| s.trim().is_empty()).unwrap_or(false) {
                None
            } else {
                Some(parse_status_int(Some(v), 1)?)
            }
        } else {
            None
        };

        let mut conds = vec!["deleted = 0".to_string()];
        if let Some(pid) = project_id {
            if !pid.is_empty() {
                conds.push("(project_id IS NULL OR project_id = ?)".to_string());
            } else {
                conds.push("project_id IS NULL".to_string());
            }
        } else {
            conds.push("project_id IS NULL".to_string());
        }
        if category_code.is_some() {
            conds.push("category_code = ?".to_string());
        } else if !codes.is_empty() {
            let qs = vec!["?"; codes.len()].join(",");
            conds.push(format!("category_code IN ({})", qs));
        }
        if keyword.is_some() {
            conds.push("name LIKE ?".to_string());
        }
        if status.is_some() {
            conds.push("status = ?".to_string());
        }
        let sql = format!(
            "SELECT * FROM contract_templates WHERE {} ORDER BY category_code ASC, created_at DESC",
            conds.join(" AND ")
        );
        let mut q = sqlx::query(&sql);
        if let Some(pid) = project_id {
            if !pid.is_empty() {
                q = q.bind(pid);
            }
        }
        if let Some(ref c) = category_code {
            q = q.bind(c);
        } else {
            for c in &codes {
                q = q.bind(c);
            }
        }
        if let Some(ref k) = keyword {
            q = q.bind(k);
        }
        if let Some(st) = status {
            q = q.bind(st);
        }
        let rows = q.fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let mut t = row_to_contract_template(&r, vec![]);
                if let Some(fu) = t.file_url.as_deref() {
                    t.file_url = Some(normalize_doc_key(fu));
                }
                t
            })
            .collect())
    }

    pub async fn get_doc_template(&self, id: &str) -> DomainResult<Option<ContractTemplate>> {
        let row = sqlx::query("SELECT * FROM contract_templates WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let mut t = row_to_contract_template(&r, vec![]);
        let codes = self.doc_template_category_codes().await;
        if !codes.is_empty()
            && !t
                .category_code
                .as_deref()
                .map(|c| codes.iter().any(|x| x == c))
                .unwrap_or(false)
        {
            return Ok(None);
        }
        if let Some(fu) = t.file_url.as_deref() {
            t.file_url = Some(normalize_doc_key(fu));
        }
        Ok(Some(t))
    }

    async fn validate_xlsx_in_storage(&self, file_url: &str, file_name: Option<&str>) -> DomainResult<String> {
        let key = normalize_doc_key(file_url);
        if key.is_empty() {
            return Err(DomainError::BadRequest("请上传 Excel 模板文件（.xlsx）".into()));
        }
        let check_name = file_name.unwrap_or(&key);
        if !check_name.to_ascii_lowercase().ends_with(".xlsx") {
            return Err(DomainError::BadRequest(
                "单据模板必须上传 Excel 工作簿（.xlsx）".into(),
            ));
        }
        let abs = safe_join(&self.files_dir, &key)
            .ok_or_else(|| DomainError::BadRequest("非法模板文件路径".into()))?;
        let bytes = tokio::fs::read(&abs)
            .await
            .map_err(|_| DomainError::BadRequest("模板文件不存在或已被清理，请重新上传".into()))?;
        let entries = crate::local::ooxml::read_zip_entries(&bytes).map_err(|_| {
            DomainError::BadRequest("模板文件无法解析，请确认是有效的 Excel 工作簿（.xlsx）".into())
        })?;
        if !entries
            .iter()
            .any(|(p, _)| p.to_ascii_lowercase().starts_with("xl/worksheets/"))
        {
            return Err(DomainError::BadRequest(
                "模板文件不包含工作表，请确认是有效的 Excel 工作簿（.xlsx）".into(),
            ));
        }
        Ok(key)
    }

    pub async fn create_doc_template(
        &self,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<ContractTemplate> {
        let name = opt_str(input, &["name"])
            .ok_or_else(|| DomainError::BadRequest("模板名称不能为空".into()))?;
        let category_code = opt_str(input, &["categoryCode", "category"])
            .ok_or_else(|| DomainError::BadRequest("请选择单据模板分类".into()))?;
        if !self
            .dict_validate("doc_template_category", &category_code)
            .await
            .unwrap_or(true)
        {
            return Err(DomainError::BadRequest(format!(
                "无效的单据模板分类: {}",
                category_code
            )));
        }
        let raw_url = opt_str(input, &["fileUrl", "file_url"])
            .ok_or_else(|| DomainError::BadRequest("请上传 Excel 模板文件（.xlsx）".into()))?;
        let file_name_in = opt_str(input, &["fileName", "file_name"]);
        let key = self
            .validate_xlsx_in_storage(&raw_url, file_name_in.as_deref())
            .await?;
        let file_name = file_name_in
            .or_else(|| key.rsplit('/').next().map(str::to_string));
        let status = parse_status_int(input.get("status"), 1)?;
        let id = opt_str(input, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let now = now_ms();

        sqlx::query(
            r#"INSERT INTO contract_templates (
                id, name, category_code, tags, status, version, content, file_url, file_name,
                page_setup, project_id, parent_id, created_by, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, 1, NULL, ?, ?, NULL, NULL, NULL, ?, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(&name)
        .bind(&category_code)
        .bind(opt_str(input, &["tags"]))
        .bind(status)
        .bind(&key)
        .bind(&file_name)
        .bind(user_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_doc_template(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建单据模板失败".into()))
    }

    pub async fn update_doc_template(
        &self,
        id: &str,
        input: &Value,
    ) -> DomainResult<ContractTemplate> {
        let existing = self
            .get_doc_template(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("单据模板不存在".into()))?;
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
        let category_code = if input.get("categoryCode").is_some() {
            let c = opt_str(input, &["categoryCode"])
                .ok_or_else(|| DomainError::BadRequest("请选择单据模板分类".into()))?;
            if !self
                .dict_validate("doc_template_category", &c)
                .await
                .unwrap_or(true)
            {
                return Err(DomainError::BadRequest(format!("无效的单据模板分类: {}", c)));
            }
            Some(c)
        } else {
            existing.category_code
        };
        let (file_url, file_name) = if input.get("fileUrl").is_some() || input.get("fileName").is_some() {
            let raw = opt_str(input, &["fileUrl"]).or(existing.file_url.clone()).unwrap_or_default();
            let fnm = opt_str(input, &["fileName"]).or(existing.file_name.clone());
            let key = self.validate_xlsx_in_storage(&raw, fnm.as_deref()).await?;
            (Some(key), fnm)
        } else {
            (existing.file_url, existing.file_name)
        };
        let status = parse_status_int(input.get("status"), existing.status)?;
        let now = now_ms();

        let res = sqlx::query(
            r#"UPDATE contract_templates SET
                name = ?, category_code = ?, tags = ?, status = ?, file_url = ?, file_name = ?,
                version = version + 1, synced = 0, updated_at = ?
               WHERE id = ? AND version = ? AND deleted = 0"#,
        )
        .bind(opt_str(input, &["name"]).unwrap_or(existing.name))
        .bind(category_code)
        .bind(if input.get("tags").is_some() { opt_str(input, &["tags"]) } else { existing.tags })
        .bind(status)
        .bind(file_url)
        .bind(file_name)
        .bind(now)
        .bind(id)
        .bind(existing.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被他人修改，请刷新后重试".into()));
        }

        self.get_doc_template(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新单据模板失败".into()))
    }

    pub async fn delete_doc_template(&self, id: &str) -> DomainResult<ContractTemplate> {
        let item = self
            .get_doc_template(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("单据模板不存在".into()))?;
        let root_id = item.parent_id.clone().unwrap_or_else(|| item.id.clone());
        let now = now_ms();
        sqlx::query(
            "UPDATE contract_templates SET deleted = 1, synced = 0, updated_at = ? WHERE (id = ? OR parent_id = ?) AND deleted = 0",
        )
        .bind(now)
        .bind(&root_id)
        .bind(&root_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(item)
    }

    pub async fn render_payment_procedure_doc(
        &self,
        project_id: &str,
        procedure_id: &str,
        template_id: Option<&str>,
    ) -> DomainResult<(Vec<u8>, String)> {
        let tpl = if let Some(tid) = template_id.filter(|s| !s.is_empty()) {
            let t = self
                .get_doc_template(tid)
                .await?
                .ok_or_else(|| DomainError::NotFound("单据模板不存在".into()))?;
            if t.project_id
                .as_deref()
                .filter(|p| !p.is_empty())
                .map(|p| p != project_id)
                .unwrap_or(false)
            {
                return Err(DomainError::NotFound("单据模板不存在".into()));
            }
            Some(t)
        } else {
            let row = sqlx::query(
                "SELECT * FROM contract_templates WHERE category_code = 'PAYMENT' AND status = 1 AND deleted = 0 AND (project_id IS NULL OR project_id = ?) ORDER BY created_at DESC LIMIT 1",
            )
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            row.map(|r| row_to_contract_template(&r, vec![]))
        };

        let proc_row = sqlx::query(
            "SELECT * FROM payment_procedures WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(procedure_id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("付款审批手续不存在".into()))?;

        let proc_code = proc_row
            .try_get::<Option<String>, _>("code")
            .ok()
            .flatten()
            .unwrap_or_else(|| procedure_id.to_string());
        let settle_opt = proc_row.try_get::<Option<f64>, _>("settle_cum_amount").ok().flatten();
        let paid_opt = proc_row.try_get::<Option<f64>, _>("paid_cum_amount").ok().flatten();
        let unpaid_opt = proc_row.try_get::<Option<f64>, _>("unpaid_amount").ok().flatten();
        let pay_date_opt = proc_row.try_get::<Option<i64>, _>("pay_date").ok().flatten();
        let proc_remark = proc_row.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default();
        let contract_id: Option<String> = proc_row.try_get("contract_id").ok().flatten();
        let supplier_id: Option<String> = proc_row.try_get("supplier_id").ok().flatten();

        let prow = sqlx::query(
            "SELECT name, name_abbr, code FROM projects WHERE id = ? AND deleted = 0",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let proj_name = prow.as_ref().and_then(|r| r.try_get::<Option<String>, _>("name").ok().flatten()).unwrap_or_default();
        let proj_abbr = prow.as_ref().and_then(|r| r.try_get::<Option<String>, _>("name_abbr").ok().flatten()).unwrap_or_default();
        let proj_code = prow.as_ref().and_then(|r| r.try_get::<Option<String>, _>("code").ok().flatten()).unwrap_or_default();

        let mut contract_name = String::new();
        let mut contract_code = String::new();
        let mut supplier_name = String::new();
        if let Some(ref cid) = contract_id {
            if let Ok(Some(cr)) = sqlx::query(
                "SELECT COALESCE(code, contract_code) AS code, name FROM contracts WHERE id = ?",
            )
            .bind(cid)
            .fetch_optional(&self.pool)
            .await
            {
                contract_code = cr.try_get::<Option<String>, _>("code").ok().flatten().unwrap_or_default();
                contract_name = cr.try_get::<String, _>("name").unwrap_or_default();
            }
        }
        if let Some(ref sid) = supplier_id {
            if let Some(sup) = self.get_supplier(sid).await? {
                supplier_name = sup.name;
            }
        }

        let settle_str = format_doc_money(settle_opt);
        let paid_str = format_doc_money(paid_opt);
        let unpaid_str = format_doc_money(unpaid_opt);
        let pay_date_str = format_doc_date(pay_date_opt);
        let print_date = Utc::now().format("%Y-%m-%d").to_string();

        let mut vars = HashMap::new();
        vars.insert("单据编号".into(), proc_code.clone());
        vars.insert("供应商名称".into(), supplier_name.clone());
        vars.insert("合同编号".into(), contract_code.clone());
        vars.insert("合同名称".into(), contract_name.clone());
        vars.insert("开累结算金额(元)".into(), settle_str.clone());
        vars.insert("开累付款金额(元)".into(), paid_str.clone());
        vars.insert("未付款金额(元)".into(), unpaid_str.clone());
        vars.insert("付款时间".into(), pay_date_str);
        vars.insert("项目名称".into(), proj_name.clone());
        vars.insert("项目简称".into(), proj_abbr);
        vars.insert("项目编码".into(), proj_code);
        vars.insert("备注".into(), proc_remark);
        vars.insert("打印日期".into(), print_date);

        let tpl_name = tpl.as_ref().map(|t| t.name.clone()).unwrap_or_else(|| "付款单".into());
        if let Some(ref t) = tpl {
            if let Some(ref fkey) = t.file_url {
                let clean_key = normalize_doc_key(fkey);
                if let Some(p) = safe_join(&self.files_dir, &clean_key) {
                    if let Ok(bytes) = tokio::fs::read(&p).await {
                        if let Ok((rendered, _)) = crate::local::ooxml::render_xlsx_template(&bytes, &vars) {
                            return Ok((rendered, format!("{}_{}.xlsx", tpl_name, proc_code)));
                        }
                    }
                }
            }
        }

        let unpaid_val = calc_round2(unpaid_opt);
        let rows = vec![
            vec!["单据编号".into(), proc_code.clone()],
            vec!["项目名称".into(), proj_name],
            vec!["供应商名称".into(), supplier_name],
            vec!["合同编号".into(), contract_code],
            vec!["合同名称".into(), contract_name],
            vec!["开累结算金额(元)".into(), settle_str],
            vec!["开累付款金额(元)".into(), paid_str],
            vec!["未付款金额(元)".into(), unpaid_str],
            vec!["大写金额".into(), calc_amount_to_chinese_capital(&format!("{:.2}", unpaid_val))],
        ];
        let xlsx = crate::local::ooxml::write_xlsx(&tpl_name, &["字段", "内容"], &rows)
            .map_err(DomainError::Storage)?;
        Ok((xlsx, format!("{}_{}.xlsx", tpl_name, proc_code)))
    }
}

impl DocTemplateRepo for LocalStore {
    async fn list_doc_templates(
        &self,
        project_id: Option<&str>,
        query: &Value,
    ) -> DomainResult<Vec<ContractTemplate>> {
        self.list_doc_templates(project_id, query).await
    }

    async fn get_doc_template(&self, id: &str) -> DomainResult<Option<ContractTemplate>> {
        self.get_doc_template(id).await
    }
}
