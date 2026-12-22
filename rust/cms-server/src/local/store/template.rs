use chrono::{TimeZone, Utc};
use cms_calc::{calc_amount_to_chinese_capital, calc_round2};
use cms_domain::entities::{Clause, ContractTemplate, TemplateVariable};
use cms_domain::ports::TemplateRepo;
use cms_domain::{DomainError, DomainResult};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use super::{db_err, fmt_ms, now_ms, LocalStore};

fn esc_html_val(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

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

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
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
        let up = s.trim().to_ascii_uppercase();
        if up == "1" || up == "Y" || up == "TRUE" {
            return Ok(1);
        }
        if up == "0" || up == "N" || up == "FALSE" {
            return Ok(0);
        }
    }
    Err(DomainError::BadRequest(
        "状态只能为 0（停用）或 1（启用）".into(),
    ))
}

pub(crate) fn row_to_template_variable(r: &sqlx::sqlite::SqliteRow) -> TemplateVariable {
    TemplateVariable {
        id: r.try_get("id").unwrap_or_default(),
        template_id: r.try_get("template_id").unwrap_or_default(),
        var_key: r.try_get("var_key").unwrap_or_default(),
        var_label: r.try_get("var_label").ok().flatten(),
        source_type: r
            .try_get("source_type")
            .unwrap_or_else(|_| "MANUAL".into()),
        default_value: r.try_get("default_value").ok().flatten(),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
    }
}

pub(crate) fn row_to_contract_template(
    r: &sqlx::sqlite::SqliteRow,
    variables: Vec<TemplateVariable>,
) -> ContractTemplate {
    ContractTemplate {
        id: r.try_get("id").unwrap_or_default(),
        name: r.try_get("name").unwrap_or_default(),
        category_code: r.try_get("category_code").ok().flatten(),
        tags: r.try_get("tags").ok().flatten(),
        status: r.try_get("status").unwrap_or(1),
        version: r.try_get("version").unwrap_or(1),
        content: r.try_get("content").ok().flatten(),
        file_url: r.try_get("file_url").ok().flatten(),
        file_name: r.try_get("file_name").ok().flatten(),
        page_setup: r.try_get("page_setup").ok().flatten(),
        project_id: r.try_get("project_id").ok().flatten(),
        parent_id: r.try_get("parent_id").ok().flatten(),
        created_by: r.try_get("created_by").ok().flatten(),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
        variables,
    }
}

pub(crate) fn row_to_clause(r: &sqlx::sqlite::SqliteRow) -> Clause {
    Clause {
        id: r.try_get("id").unwrap_or_default(),
        title: r.try_get("title").unwrap_or_default(),
        content: r.try_get("content").unwrap_or_default(),
        category_code: r.try_get("category_code").ok().flatten(),
        clause_type: r.try_get("type").ok().flatten(),
        sort_order: r.try_get("sort_order").unwrap_or(0),
        status: r.try_get("status").unwrap_or(1),
        created_by: r.try_get("created_by").ok().flatten(),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

fn highlight_and_collect_placeholders(rendered: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(rendered.len());
    let mut pending = Vec::new();
    let mut rest = rendered;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 2..];
        if let Some(close) = after_open.find("}}") {
            let raw_key = &after_open[..close];
            let key = raw_key.trim().to_string();
            if !key.is_empty() && !pending.contains(&key) {
                pending.push(key.clone());
            }
            out.push_str("<span class=\"pending-placeholder\" style=\"background:#fff3cd;color:#856404;padding:1px 4px;border-radius:3px;\">{{");
            out.push_str(raw_key);
            out.push_str("}}</span>");
            rest = &after_open[close + 2..];
        } else {
            out.push_str("{{");
            rest = after_open;
        }
    }
    out.push_str(rest);
    (out, pending)
}

impl LocalStore {
    async fn load_template_variables(&self, template_id: &str) -> DomainResult<Vec<TemplateVariable>> {
        let rows = sqlx::query(
            "SELECT * FROM template_variables WHERE template_id = ? ORDER BY created_at ASC",
        )
        .bind(template_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.iter().map(row_to_template_variable).collect())
    }

    async fn insert_template_variables(
        &self,
        template_id: &str,
        variables: &[Value],
    ) -> DomainResult<()> {
        let now = now_ms();
        for v in variables {
            let Some(var_key) = opt_str(v, &["varKey", "var_key"]) else {
                continue;
            };
            let vid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO template_variables (id, template_id, var_key, var_label, source_type, default_value, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&vid)
            .bind(template_id)
            .bind(&var_key)
            .bind(opt_str(v, &["varLabel", "var_label"]))
            .bind(opt_str(v, &["sourceType", "source_type"]).unwrap_or_else(|| "MANUAL".into()))
            .bind(opt_str(v, &["defaultValue", "default_value"]))
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(())
    }

    pub async fn doc_template_category_codes(&self) -> Vec<String> {
        self.dict_options_json("doc_template_category")
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|x| x.get("itemCode").and_then(|v| v.as_str()).map(str::to_string))
            .collect()
    }

    pub async fn list_contract_templates(
        &self,
        project_id: Option<&str>,
        query: &Value,
    ) -> DomainResult<(Vec<ContractTemplate>, i64)> {
        let page = query.get("page").and_then(|v| v.as_i64()).unwrap_or(1).max(1);
        let page_size = query
            .get("pageSize")
            .and_then(|v| v.as_i64())
            .unwrap_or(20)
            .clamp(1, 500);
        let offset = (page - 1) * page_size;
        let keyword = opt_str(query, &["keyword", "search"]).map(|s| format!("%{}%", s));
        let category_code = opt_str(query, &["categoryCode"]);
        let include_history = query
            .get("includeHistory")
            .and_then(|v| {
                v.as_bool()
                    .or_else(|| v.as_str().map(|s| s == "true" || s == "1"))
            })
            .unwrap_or(false);
        let status_filter = if include_history {
            None
        } else if let Some(v) = query.get("status") {
            if v.as_str().map(|s| s.trim().is_empty()).unwrap_or(false) {
                Some(1_i64)
            } else {
                Some(parse_status_int(Some(v), 1)?)
            }
        } else {
            Some(1_i64)
        };

        let doc_cats = self.doc_template_category_codes().await;
        let mut conds = vec!["deleted = 0".to_string()];
        if !doc_cats.is_empty() {
            let qs = vec!["?"; doc_cats.len()].join(",");
            conds.push(format!(
                "(category_code IS NULL OR category_code NOT IN ({}))",
                qs
            ));
        }
        if let Some(pid) = project_id {
            if !pid.is_empty() {
                conds.push("(project_id IS NULL OR project_id = ?)".to_string());
            }
        }
        if status_filter.is_some() {
            conds.push("status = ?".to_string());
        }
        if category_code.is_some() {
            conds.push("category_code = ?".to_string());
        }
        if keyword.is_some() {
            conds.push("(name LIKE ? OR COALESCE(tags,'') LIKE ?)".to_string());
        }
        let where_sql = conds.join(" AND ");

        let count_sql = format!("SELECT COUNT(*) FROM contract_templates WHERE {}", where_sql);
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql);
        for c in &doc_cats {
            cq = cq.bind(c);
        }
        if let Some(pid) = project_id {
            if !pid.is_empty() {
                cq = cq.bind(pid);
            }
        }
        if let Some(st) = status_filter {
            cq = cq.bind(st);
        }
        if let Some(ref cc) = category_code {
            cq = cq.bind(cc);
        }
        if let Some(ref k) = keyword {
            cq = cq.bind(k).bind(k);
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT * FROM contract_templates WHERE {} ORDER BY version DESC, created_at DESC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql);
        for c in &doc_cats {
            lq = lq.bind(c);
        }
        if let Some(pid) = project_id {
            if !pid.is_empty() {
                lq = lq.bind(pid);
            }
        }
        if let Some(st) = status_filter {
            lq = lq.bind(st);
        }
        if let Some(ref cc) = category_code {
            lq = lq.bind(cc);
        }
        if let Some(ref k) = keyword {
            lq = lq.bind(k).bind(k);
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let mut list = Vec::with_capacity(rows.len());
        for r in rows {
            let tid: String = r.try_get("id").unwrap_or_default();
            let vars = self.load_template_variables(&tid).await.unwrap_or_default();
            list.push(row_to_contract_template(&r, vars));
        }
        Ok((list, total))
    }

    pub async fn get_contract_template(&self, id: &str) -> DomainResult<Option<ContractTemplate>> {
        let row = sqlx::query("SELECT * FROM contract_templates WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let vars = self.load_template_variables(id).await.unwrap_or_default();
        Ok(Some(row_to_contract_template(&r, vars)))
    }

    pub async fn create_contract_template(
        &self,
        project_id: Option<&str>,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<ContractTemplate> {
        let name = opt_str(input, &["name"])
            .ok_or_else(|| DomainError::BadRequest("模板名称不能为空".into()))?;
        let cat = opt_str(input, &["categoryCode"]);
        if let Some(ref c) = cat {
            if !self
                .dict_validate("contract_template_category", c)
                .await
                .unwrap_or(true)
            {
                return Err(DomainError::BadRequest(format!(
                    "无效的合同模板分类字典值: {}",
                    c
                )));
            }
        }
        let status = parse_status_int(input.get("status"), 1)?;
        let id = opt_str(input, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let now = now_ms();
        let pid = project_id.filter(|s| !s.is_empty()).map(str::to_string);

        sqlx::query(
            r#"INSERT INTO contract_templates (
                id, name, category_code, tags, status, version, content, file_url, file_name,
                page_setup, project_id, parent_id, created_by, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, 1, ?, ?, ?, ?, ?, NULL, ?, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(&name)
        .bind(&cat)
        .bind(opt_str(input, &["tags"]))
        .bind(status)
        .bind(opt_str(input, &["content"]))
        .bind(opt_str(input, &["fileUrl"]))
        .bind(opt_str(input, &["fileName"]))
        .bind(opt_str(input, &["pageSetup"]))
        .bind(&pid)
        .bind(user_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        if let Some(vars) = input.get("variables").and_then(|v| v.as_array()) {
            self.insert_template_variables(&id, vars).await?;
        }

        self.get_contract_template(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建合同模板失败".into()))
    }

    pub async fn update_contract_template(
        &self,
        id: &str,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<ContractTemplate> {
        let existing = self
            .get_contract_template(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("模板不存在".into()))?;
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

        let root_id = existing.parent_id.clone().unwrap_or_else(|| existing.id.clone());
        let max_ver: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(version), 1) FROM contract_templates WHERE (id = ? OR parent_id = ?) AND deleted = 0",
        )
        .bind(&root_id)
        .bind(&root_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        let new_id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let name = opt_str(input, &["name"]).unwrap_or(existing.name);
        let cat = if input.get("categoryCode").is_some() {
            opt_str(input, &["categoryCode"])
        } else {
            existing.category_code
        };
        let status = parse_status_int(input.get("status"), existing.status)?;
        let content = if input.get("content").is_some() {
            opt_str(input, &["content"])
        } else {
            existing.content
        };
        let tags = if input.get("tags").is_some() {
            opt_str(input, &["tags"])
        } else {
            existing.tags
        };
        let file_url = if input.get("fileUrl").is_some() {
            opt_str(input, &["fileUrl"])
        } else {
            existing.file_url
        };
        let file_name = if input.get("fileName").is_some() {
            opt_str(input, &["fileName"])
        } else {
            existing.file_name
        };
        let page_setup = if input.get("pageSetup").is_some() {
            opt_str(input, &["pageSetup"])
        } else {
            existing.page_setup
        };

        sqlx::query(
            r#"INSERT INTO contract_templates (
                id, name, category_code, tags, status, version, content, file_url, file_name,
                page_setup, project_id, parent_id, created_by, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, ?, ?)"#,
        )
        .bind(&new_id)
        .bind(&name)
        .bind(&cat)
        .bind(&tags)
        .bind(status)
        .bind(max_ver + 1)
        .bind(&content)
        .bind(&file_url)
        .bind(&file_name)
        .bind(&page_setup)
        .bind(&existing.project_id)
        .bind(&root_id)
        .bind(user_id.or(existing.created_by.as_deref()))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        if let Some(vars) = input.get("variables").and_then(|v| v.as_array()) {
            self.insert_template_variables(&new_id, vars).await?;
        }
        sqlx::query("UPDATE contract_templates SET status = 0, synced = 0, updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(&existing.id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

        self.get_contract_template(&new_id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建新版本模板失败".into()))
    }

    pub async fn list_contract_template_versions(
        &self,
        id: &str,
    ) -> DomainResult<Vec<ContractTemplate>> {
        let tpl = self
            .get_contract_template(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("模板不存在".into()))?;
        let root_id = tpl.parent_id.unwrap_or(tpl.id);
        let rows = sqlx::query(
            "SELECT * FROM contract_templates WHERE (id = ? OR parent_id = ?) AND deleted = 0 ORDER BY version DESC, created_at DESC",
        )
        .bind(&root_id)
        .bind(&root_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut list = Vec::with_capacity(rows.len());
        for r in rows {
            let tid: String = r.try_get("id").unwrap_or_default();
            let vars = self.load_template_variables(&tid).await.unwrap_or_default();
            list.push(row_to_contract_template(&r, vars));
        }
        Ok(list)
    }

    pub async fn toggle_contract_template(&self, id: &str) -> DomainResult<ContractTemplate> {
        let tpl = self
            .get_contract_template(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("模板不存在".into()))?;
        let next = if tpl.status == 1 { 0_i64 } else { 1_i64 };
        let now = now_ms();
        sqlx::query("UPDATE contract_templates SET status = ?, synced = 0, updated_at = ? WHERE id = ?")
            .bind(next)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        self.get_contract_template(id)
            .await?
            .ok_or_else(|| DomainError::Internal("切换状态后读取失败".into()))
    }

    pub async fn rollback_contract_template(
        &self,
        id: &str,
        target_id: &str,
        user_id: Option<&str>,
    ) -> DomainResult<ContractTemplate> {
        let current = self
            .get_contract_template(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("模板不存在".into()))?;
        let target = self
            .get_contract_template(target_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("目标版本模板不存在".into()))?;
        let root_id = current.parent_id.clone().unwrap_or_else(|| current.id.clone());
        let max_ver: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(version), 1) FROM contract_templates WHERE (id = ? OR parent_id = ?) AND deleted = 0",
        )
        .bind(&root_id)
        .bind(&root_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        let new_id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        sqlx::query(
            r#"INSERT INTO contract_templates (
                id, name, category_code, tags, status, version, content, file_url, file_name,
                page_setup, project_id, parent_id, created_by, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, 1, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, ?, ?)"#,
        )
        .bind(&new_id)
        .bind(&target.name)
        .bind(&target.category_code)
        .bind(&target.tags)
        .bind(max_ver + 1)
        .bind(&target.content)
        .bind(&target.file_url)
        .bind(&target.file_name)
        .bind(&target.page_setup)
        .bind(&current.project_id)
        .bind(&root_id)
        .bind(user_id.or(current.created_by.as_deref()))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        for v in &target.variables {
            let vid = Uuid::new_v4().simple().to_string();
            let _ = sqlx::query(
                "INSERT INTO template_variables (id, template_id, var_key, var_label, source_type, default_value, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&vid)
            .bind(&new_id)
            .bind(&v.var_key)
            .bind(&v.var_label)
            .bind(&v.source_type)
            .bind(&v.default_value)
            .bind(now)
            .execute(&self.pool)
            .await;
        }
        sqlx::query("UPDATE contract_templates SET status = 0, synced = 0, updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(&current.id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

        self.get_contract_template(&new_id)
            .await?
            .ok_or_else(|| DomainError::Internal("回滚模板失败".into()))
    }

    pub async fn attach_word_template(
        &self,
        id: &str,
        user_id: Option<&str>,
        file_url: &str,
        file_name: &str,
    ) -> DomainResult<ContractTemplate> {
        let existing = self
            .get_contract_template(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("模板不存在".into()))?;
        let root_id = existing.parent_id.clone().unwrap_or_else(|| existing.id.clone());
        let max_ver: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(version), 1) FROM contract_templates WHERE (id = ? OR parent_id = ?) AND deleted = 0",
        )
        .bind(&root_id)
        .bind(&root_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        let new_id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        sqlx::query(
            r#"INSERT INTO contract_templates (
                id, name, category_code, tags, status, version, content, file_url, file_name,
                page_setup, project_id, parent_id, created_by, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, ?, ?)"#,
        )
        .bind(&new_id)
        .bind(&existing.name)
        .bind(&existing.category_code)
        .bind(&existing.tags)
        .bind(existing.status)
        .bind(max_ver + 1)
        .bind(&existing.content)
        .bind(file_url)
        .bind(file_name)
        .bind(&existing.page_setup)
        .bind(&existing.project_id)
        .bind(&root_id)
        .bind(user_id.or(existing.created_by.as_deref()))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        for v in &existing.variables {
            let vid = Uuid::new_v4().simple().to_string();
            let _ = sqlx::query(
                "INSERT INTO template_variables (id, template_id, var_key, var_label, source_type, default_value, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&vid)
            .bind(&new_id)
            .bind(&v.var_key)
            .bind(&v.var_label)
            .bind(&v.source_type)
            .bind(&v.default_value)
            .bind(now)
            .execute(&self.pool)
            .await;
        }
        sqlx::query("UPDATE contract_templates SET status = 0, synced = 0, updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(&existing.id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

        self.get_contract_template(&new_id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建新版本 Word 模板失败".into()))
    }

    pub async fn delete_contract_template(&self, id: &str) -> DomainResult<ContractTemplate> {
        let item = self
            .get_contract_template(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("模板不存在".into()))?;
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

    // ---------- Clauses ----------

    pub async fn list_clauses(&self, query: &Value) -> DomainResult<Vec<Clause>> {
        let category_code = opt_str(query, &["categoryCode"]);
        let clause_type = opt_str(query, &["type"]);
        let keyword = opt_str(query, &["keyword", "search"]).map(|s| format!("%{}%", s));

        let mut conds = vec!["deleted = 0".to_string()];
        if category_code.is_some() {
            conds.push("category_code = ?".to_string());
        }
        if clause_type.is_some() {
            conds.push("type = ?".to_string());
        }
        if keyword.is_some() {
            conds.push("(title LIKE ? OR content LIKE ?)".to_string());
        }
        let sql = format!(
            "SELECT * FROM clauses WHERE {} ORDER BY sort_order ASC, created_at DESC",
            conds.join(" AND ")
        );
        let mut q = sqlx::query(&sql);
        if let Some(ref c) = category_code {
            q = q.bind(c);
        }
        if let Some(ref t) = clause_type {
            q = q.bind(t);
        }
        if let Some(ref k) = keyword {
            q = q.bind(k).bind(k);
        }
        let rows = q.fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows.iter().map(row_to_clause).collect())
    }

    pub async fn create_clause(
        &self,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<Clause> {
        let title = opt_str(input, &["title"])
            .ok_or_else(|| DomainError::BadRequest("条款标题不能为空".into()))?;
        let content = opt_str(input, &["content"])
            .ok_or_else(|| DomainError::BadRequest("条款内容不能为空".into()))?;
        let status = parse_status_int(input.get("status"), 1)?;
        let id = opt_str(input, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let now = now_ms();

        sqlx::query(
            r#"INSERT INTO clauses (
                id, title, content, category_code, type, sort_order, status, created_by,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(&title)
        .bind(&content)
        .bind(opt_str(input, &["categoryCode"]))
        .bind(opt_str(input, &["type"]))
        .bind(input.get("sortOrder").and_then(|v| v.as_i64()).unwrap_or(0))
        .bind(status)
        .bind(user_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let row = sqlx::query("SELECT * FROM clauses WHERE id = ?")
            .bind(&id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(row_to_clause(&row))
    }

    pub async fn update_clause(&self, id: &str, input: &Value) -> DomainResult<Clause> {
        let row = sqlx::query("SELECT * FROM clauses WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("条款不存在".into()))?;
        let existing = row_to_clause(&row);
        let status = parse_status_int(input.get("status"), existing.status)?;
        let now = now_ms();
        sqlx::query(
            r#"UPDATE clauses SET title = ?, content = ?, category_code = ?, type = ?, sort_order = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?"#,
        )
        .bind(opt_str(input, &["title"]).unwrap_or(existing.title))
        .bind(opt_str(input, &["content"]).unwrap_or(existing.content))
        .bind(if input.get("categoryCode").is_some() { opt_str(input, &["categoryCode"]) } else { existing.category_code })
        .bind(if input.get("type").is_some() { opt_str(input, &["type"]) } else { existing.clause_type })
        .bind(input.get("sortOrder").and_then(|v| v.as_i64()).unwrap_or(existing.sort_order))
        .bind(status)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        let updated = sqlx::query("SELECT * FROM clauses WHERE id = ?")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(row_to_clause(&updated))
    }

    pub async fn delete_clause(&self, id: &str) -> DomainResult<Clause> {
        let row = sqlx::query("SELECT * FROM clauses WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("条款不存在".into()))?;
        let item = row_to_clause(&row);
        let now = now_ms();
        sqlx::query("UPDATE clauses SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(item)
    }

    pub async fn guide_categories(&self, query: &Value) -> DomainResult<Vec<Value>> {
        let all = self.dict_options_json("contract_template_category").await?;
        let is_fw = opt_str(query, &["isFramework"]).as_deref() == Some("Y");
        let is_supp = opt_str(query, &["isSupplement"]).as_deref() == Some("Y");
        let contract_type = opt_str(query, &["contractType"]).unwrap_or_default();

        fn code_of(v: &Value) -> &str {
            v.get("itemCode")
                .or_else(|| v.get("code"))
                .and_then(|x| x.as_str())
                .unwrap_or("")
        }
        if is_fw {
            return Ok(all.into_iter().filter(|i| code_of(i) == "FRAMEWORK").collect());
        }
        if is_supp {
            let allowed = ["PRICE_UP", "PRICE_DOWN", "ITEM_ADD", "QTY_ADD", "OTHER_SUPP"];
            return Ok(all
                .into_iter()
                .filter(|i| allowed.contains(&code_of(i)))
                .collect());
        }
        let target: Option<&str> = match contract_type.as_str() {
            "FRAMEWORK" => Some("FRAMEWORK"),
            "PURCHASE" => Some("PURCHASE"),
            "PURCHASE_EXEC" => Some("PURCHASE_EXEC"),
            "LEASE" => Some("LEASE"),
            "LEASE_EXEC" => Some("LEASE_EXEC"),
            "EMERGENCY" => Some("EMERGENCY"),
            _ => None,
        };
        Ok(match target {
            Some(c) => all.into_iter().filter(|i| code_of(i) == c).collect(),
            None => Vec::new(),
        })
    }

    pub async fn guide_generate(&self, project_id: &str, input: &Value) -> DomainResult<Value> {
        let tpl_id = opt_str(input, &["templateId"])
            .ok_or_else(|| DomainError::BadRequest("templateId 不能为空".into()))?;
        let contract_id = opt_str(input, &["contractId"])
            .ok_or_else(|| DomainError::BadRequest("contractId 不能为空".into()))?;

        let base_tpl = self
            .get_contract_template(&tpl_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("模板不存在".into()))?;
        if base_tpl
            .project_id
            .as_deref()
            .filter(|p| !p.is_empty())
            .map(|p| p != project_id)
            .unwrap_or(false)
        {
            return Err(DomainError::NotFound("模板不存在".into()));
        }
        let root_id = base_tpl.parent_id.clone().unwrap_or_else(|| base_tpl.id.clone());
        let latest_id: Option<String> = sqlx::query_scalar(
            "SELECT id FROM contract_templates WHERE (id = ? OR parent_id = ?) AND deleted = 0 ORDER BY version DESC, created_at DESC LIMIT 1",
        )
        .bind(&root_id)
        .bind(&root_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let tpl = if let Some(lid) = latest_id {
            self.get_contract_template(&lid).await?.unwrap_or(base_tpl)
        } else {
            base_tpl
        };

        let crow = sqlx::query(
            "SELECT project_id, name, COALESCE(code, contract_code) AS code, type_code, sub_type_code, tax_rate_pct, sign_date, payment_method_code, COALESCE(amount, contract_amount) AS amount, supplier_id, supplier_snapshot, form_data FROM contracts WHERE id = ? AND deleted = 0",
        )
        .bind(&contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("合同不存在".into()))?;

        let c_pid: String = crow.try_get("project_id").unwrap_or_default();
        if c_pid != project_id {
            return Err(DomainError::BadRequest("合同不属于当前项目".into()));
        }

        let cname: String = crow.try_get("name").unwrap_or_default();
        let ccode: String = crow.try_get::<Option<String>, _>("code").ok().flatten().unwrap_or_default();
        let c_type: String = crow.try_get::<Option<String>, _>("type_code").ok().flatten().unwrap_or_default();
        let c_sub_type: String = crow.try_get::<Option<String>, _>("sub_type_code").ok().flatten().unwrap_or_default();
        let c_tax_rate: Option<f64> = crow.try_get("tax_rate_pct").ok().flatten();
        let c_sign_date: Option<String> = crow.try_get::<Option<String>, _>("sign_date").ok().flatten().or_else(|| {
            crow.try_get::<Option<i64>, _>("sign_date").ok().flatten().and_then(|ms| {
                Utc.timestamp_millis_opt(ms).single().map(|dt| dt.format("%Y-%m-%d").to_string())
            })
        });
        let c_pay_method: String = crow.try_get::<Option<String>, _>("payment_method_code").ok().flatten().unwrap_or_default();
        let c_amount: Option<f64> = crow.try_get("amount").ok().flatten();
        let c_sup_id: Option<String> = crow.try_get("supplier_id").ok().flatten();
        let c_sup_snap: Option<String> = crow.try_get("supplier_snapshot").ok().flatten();
        let c_form_data: Option<String> = crow.try_get("form_data").ok().flatten();

        // Dict name lookup maps
        let mut type_name = c_type.clone();
        for o in self.dict_options_json("contract_type").await.unwrap_or_default() {
            if o.get("itemCode").and_then(|x| x.as_str()) == Some(c_type.as_str()) {
                if let Some(n) = o.get("itemName").and_then(|x| x.as_str()) {
                    type_name = n.to_string();
                }
                break;
            }
        }
        let mut pay_name = c_pay_method.clone();
        for o in self.dict_options_json("payment_method").await.unwrap_or_default() {
            if o.get("itemCode").and_then(|x| x.as_str()) == Some(c_pay_method.as_str()) {
                if let Some(n) = o.get("itemName").and_then(|x| x.as_str()) {
                    pay_name = n.to_string();
                }
                break;
            }
        }

        // Material tables
        let mat_rows = sqlx::query(
            r#"SELECT m.unit, m.qty, m.price_before_tax, m.tax_rate_pct, m.price_with_tax, m.total_with_tax, m.remark,
                      b.name AS mat_name, b.spec AS mat_spec, b.mdm_code, b.dsc_code
               FROM contract_materials m
               LEFT JOIN material_bases b ON b.id = m.material_base_id
               WHERE m.contract_id = ?
               ORDER BY m.sort_order ASC, m.created_at ASC"#,
        )
        .bind(&contract_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        let build_tbl = |headers: &[&str], rows: Vec<Vec<String>>| -> String {
            let thead = format!(
                "<thead><tr>{}</tr></thead>",
                headers
                    .iter()
                    .map(|h| format!("<th style=\"border:1px solid #000;padding:4px 6px;background:#f5f5f5;\">{}</th>", esc_html_val(h)))
                    .collect::<Vec<_>>()
                    .join("")
            );
            let tbody = if rows.is_empty() {
                format!(
                    "<tbody><tr><td style=\"border:1px solid #000;padding:4px 6px;text-align:center;\" colspan=\"{}\">暂无数据</td></tr></tbody>",
                    headers.len()
                )
            } else {
                let trs: String = rows
                    .into_iter()
                    .map(|r| {
                        format!(
                            "<tr>{}</tr>",
                            r.into_iter()
                                .map(|c| format!("<td style=\"border:1px solid #000;padding:4px 6px;text-align:center;\">{}</td>", esc_html_val(&c)))
                                .collect::<Vec<_>>()
                                .join("")
                        )
                    })
                    .collect();
                format!("<tbody>{}</tbody>", trs)
            };
            format!("<table style=\"border-collapse:collapse;width:100%;\">{}{}</table>", thead, tbody)
        };

        let mut code_tbl_rows = Vec::with_capacity(mat_rows.len());
        let mut item_tbl_rows = Vec::with_capacity(mat_rows.len());
        let mut material_total = 0.0_f64;
        for (i, r) in mat_rows.iter().enumerate() {
            let mname: String = r.try_get::<Option<String>, _>("mat_name").ok().flatten().unwrap_or_default();
            let mspec: String = r.try_get::<Option<String>, _>("mat_spec").ok().flatten().unwrap_or_default();
            let mdm: String = r.try_get::<Option<String>, _>("mdm_code").ok().flatten().unwrap_or_default();
            let dsc: String = r.try_get::<Option<String>, _>("dsc_code").ok().flatten().unwrap_or_default();
            let unit: String = r.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default();
            let fmt_opt = |col: &str| -> String {
                r.try_get::<Option<f64>, _>(col)
                    .ok()
                    .flatten()
                    .map(|v| format!("{}", calc_round2(Some(v))))
                    .unwrap_or_default()
            };
            let tot_with_tax = r.try_get::<Option<f64>, _>("total_with_tax").ok().flatten().unwrap_or(0.0);
            material_total += tot_with_tax;
            code_tbl_rows.push(vec![(i + 1).to_string(), mname.clone(), mspec.clone(), mdm, dsc]);
            item_tbl_rows.push(vec![
                (i + 1).to_string(),
                mname,
                mspec,
                unit,
                fmt_opt("qty"),
                fmt_opt("price_before_tax"),
                fmt_opt("tax_rate_pct"),
                fmt_opt("price_with_tax"),
                fmt_opt("total_with_tax"),
                r.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
            ]);
        }
        let code_table = build_tbl(&["序号", "物资名称", "规格型号", "MDM编码", "DSC编码"], code_tbl_rows);
        let item_table = build_tbl(
            &["序号", "物资名称", "规格型号", "计量单位", "暂定数量", "税前单价", "增值税(%)", "含税单价", "暂定含税合价", "备注"],
            item_tbl_rows,
        );
        let material_total_r = calc_round2(Some(material_total));
        let capital_base = if material_total_r > 0.0 {
            material_total_r
        } else {
            c_amount.unwrap_or(0.0)
        };

        // Project fields
        let prow = sqlx::query(
            "SELECT name, undertaker, package_leader, project_manager, material_origin FROM projects WHERE id = ? AND deleted = 0",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let proj_name = prow.as_ref().and_then(|r| r.try_get::<Option<String>, _>("name").ok().flatten()).unwrap_or_default();
        let undertaker = prow.as_ref().and_then(|r| r.try_get::<Option<String>, _>("undertaker").ok().flatten()).unwrap_or_default();
        let pkg_leader = prow.as_ref().and_then(|r| r.try_get::<Option<String>, _>("package_leader").ok().flatten()).unwrap_or_default();
        let proj_mgr = prow.as_ref().and_then(|r| r.try_get::<Option<String>, _>("project_manager").ok().flatten()).unwrap_or_default();
        let mat_origin = prow.as_ref().and_then(|r| r.try_get::<Option<String>, _>("material_origin").ok().flatten()).unwrap_or_default();

        // Supplier fields (snapshot priority under KEEP mode, live fallback)
        let mut sup_vals: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        if let Some(ref sid) = c_sup_id {
            if let Some(sup) = self.get_supplier(sid).await? {
                sup_vals.insert("name".into(), sup.name);
                if let Some(v) = sup.address { sup_vals.insert("address".into(), v); }
                if let Some(v) = sup.bank_name { sup_vals.insert("bankName".into(), v); }
                if let Some(v) = sup.bank_account { sup_vals.insert("bankAccount".into(), v); }
                if let Some(v) = sup.legal_person { sup_vals.insert("legalPerson".into(), v); }
                if let Some(v) = sup.legal_phone { sup_vals.insert("legalPhone".into(), v); }
                if let Some(v) = sup.contract_auth_person { sup_vals.insert("contractAuthPerson".into(), v); }
                if let Some(v) = sup.contract_auth_phone { sup_vals.insert("contractAuthPhone".into(), v); }
                if let Some(v) = sup.contract_auth_id_no { sup_vals.insert("contractAuthIdNo".into(), v); }
                if let Some(v) = sup.contact_name { sup_vals.insert("contactName".into(), v); }
                if let Some(v) = sup.contact_phone { sup_vals.insert("contactPhone".into(), v); }
                if let Some(v) = sup.contact_email { sup_vals.insert("contactEmail".into(), v); }
            }
        }
        let sync_mode = self
            .get_sys_param_opt("supplier.name.sync.history")
            .await
            .unwrap_or(None)
            .unwrap_or_else(|| "KEEP".into());
        if sync_mode != "SYNC" {
            if let Some(ref snap_str) = c_sup_snap {
                if let Ok(Value::Object(snap_map)) = serde_json::from_str::<Value>(snap_str) {
                    for (k, v) in snap_map {
                        if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                            sup_vals.insert(k, s.to_string());
                        }
                    }
                }
            }
        }

        let mut vars = std::collections::HashMap::<String, String>::new();
        let mut declared_keys = std::collections::HashSet::<String>::new();
        for v in &tpl.variables {
            if !v.var_key.is_empty() {
                declared_keys.insert(v.var_key.clone());
            }
            if let Some(ref dv) = v.default_value {
                if !dv.is_empty() {
                    vars.insert(v.var_key.clone(), dv.clone());
                }
            }
        }

        let sup_get = |k: &str| sup_vals.get(k).cloned().unwrap_or_default();
        let today_str = Utc::now().format("%Y-%m-%d").to_string();
        let party_a = if undertaker.trim().is_empty() {
            "中国建筑第八工程局有限公司".to_string()
        } else {
            undertaker
        };
        let amt_num = c_amount.unwrap_or(0.0);
        let tax_str = c_tax_rate.map(|t| format!("{:.2}%", t)).unwrap_or_default();

        vars.insert("合同编号".into(), ccode);
        vars.insert("合同名称".into(), cname);
        vars.insert("合同类型".into(), type_name);
        vars.insert("合同子类型".into(), c_sub_type);
        vars.insert("合同额".into(), format!("{}", amt_num));
        vars.insert(
            "合同额大写".into(),
            calc_amount_to_chinese_capital(&format!("{:.2}", capital_base)),
        );
        vars.insert("税率".into(), tax_str);
        vars.insert("签订日期".into(), c_sign_date.unwrap_or_default());
        vars.insert("合同约定付款方式".into(), pay_name);
        vars.insert("项目名称".into(), proj_name);
        vars.insert("项目包保领导".into(), pkg_leader);
        vars.insert("项目经理".into(), proj_mgr);
        vars.insert("物资产地".into(), mat_origin);
        vars.insert("供应商名称".into(), sup_get("name"));
        vars.insert("公司地址".into(), sup_get("address"));
        vars.insert("银行名称".into(), sup_get("bankName"));
        vars.insert("银行账号".into(), sup_get("bankAccount"));
        vars.insert("法人姓名".into(), sup_get("legalPerson"));
        vars.insert("法人电话".into(), sup_get("legalPhone"));
        vars.insert("合同授权人姓名".into(), sup_get("contractAuthPerson"));
        vars.insert("合同授权人电话".into(), sup_get("contractAuthPhone"));
        vars.insert("合同授权人身份证号".into(), sup_get("contractAuthIdNo"));
        vars.insert("联系人姓名".into(), sup_get("contactName"));
        vars.insert("联系人电话".into(), sup_get("contactPhone"));
        vars.insert("联系人邮箱".into(), sup_get("contactEmail"));
        vars.insert("甲方名称".into(), party_a);
        vars.insert("乙方名称".into(), sup_get("name"));
        vars.insert("当前日期".into(), today_str);

        if let Some(obj) = input
            .get("manual")
            .or_else(|| input.get("variables"))
            .and_then(|v| v.as_object())
        {
            for (k, v) in obj {
                if !declared_keys.contains(k) {
                    continue;
                }
                let val_str = match v {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    _ => String::new(),
                };
                vars.insert(k.clone(), val_str);
            }
        }

        // Supplement placeholders from contract.form_data.supplement
        let mut supp_map = std::collections::HashMap::<String, String>::new();
        let allowed_supp_keys = [
            "补充协议编号",
            "补充协议类型",
            "原合同编号",
            "原合同名称",
            "补充协议表",
            "原合同金额总价大写",
            "新增合同金额总价大写",
            "数量汇总",
            "累计补充协议占比",
            "其他补充协议内容",
        ];
        if let Some(ref fd_raw) = c_form_data {
            if let Ok(Value::Object(fd_obj)) = serde_json::from_str::<Value>(fd_raw) {
                if let Some(Value::Object(sup_obj)) = fd_obj.get("supplement") {
                    for k in allowed_supp_keys {
                        if let Some(v) = sup_obj.get(k) {
                            let s = match v {
                                Value::String(s) => s.clone(),
                                Value::Number(n) => n.to_string(),
                                Value::Bool(b) => b.to_string(),
                                _ => String::new(),
                            };
                            supp_map.insert(k.to_string(), s);
                        }
                    }
                }
            }
        }

        // Normalize fullwidth / spaced double braces
        let mut rendered = tpl.content.clone().unwrap_or_default();
        rendered = rendered.replace("｛｛", "{{").replace("｝｝", "}}");
        rendered = rendered.replace("{{物料编码清单}}", &code_table);
        rendered = rendered.replace("{{合同清单}}", &item_table);
        for (k, v) in &vars {
            let ph = format!("{{{{{}}}}}", k);
            let ph_sp = format!("{{{{ {} }}}}", k);
            let esc_v = esc_html_val(v);
            rendered = rendered.replace(&ph, &esc_v).replace(&ph_sp, &esc_v);
        }
        for (k, v) in &supp_map {
            let ph = format!("{{{{{}}}}}", k);
            rendered = rendered.replace(&ph, v);
            vars.insert(k.clone(), v.clone());
        }

        Ok(json!({
            "html": rendered,
            "values": vars,
            "tables": {
                "codeTable": code_table,
                "itemTable": item_table,
                "materialTotal": material_total_r,
            },
            "templateName": tpl.name,
            "variables": tpl.variables,
            "pageSetup": tpl.page_setup,
            "fileUrl": tpl.file_url,
            "fileName": tpl.file_name,
        }))
    }
}

impl TemplateRepo for LocalStore {
    async fn list_templates(
        &self,
        project_id: Option<&str>,
        query: &Value,
    ) -> DomainResult<(Vec<ContractTemplate>, i64)> {
        self.list_contract_templates(project_id, query).await
    }

    async fn get_template(&self, id: &str) -> DomainResult<Option<ContractTemplate>> {
        self.get_contract_template(id).await
    }

    async fn list_clauses(&self, query: &Value) -> DomainResult<Vec<Clause>> {
        self.list_clauses(query).await
    }
}
