use super::*;

impl LocalStore {

    pub async fn list_procurement_templates(
        &self,
        query: &Value,
    ) -> DomainResult<(Vec<ProcurementTemplate>, i64)> {
        let page = query.get("page").and_then(|v| v.as_i64()).unwrap_or(1).max(1);
        let page_size = query
            .get("pageSize")
            .and_then(|v| v.as_i64())
            .unwrap_or(20)
            .clamp(1, 500);
        let offset = (page - 1) * page_size;
        let keyword = opt_str(query, &["keyword", "search"]).map(|s| format!("%{}%", s));
        let module_type = opt_str(query, &["moduleType"]);
        if let Some(ref mt) = module_type {
            if !PROC_MODULE_TYPES.contains(&mt.as_str()) {
                return Err(DomainError::BadRequest("无效的采购模块类型".into()));
            }
        }
        let status = if let Some(v) = query.get("status") {
            if v.as_str().map(|s| s.trim().is_empty()).unwrap_or(false) {
                None
            } else {
                Some(parse_proc_tpl_status(Some(v), 1)?)
            }
        } else {
            None
        };

        let mut conds = vec!["deleted = 0".to_string()];
        if keyword.is_some() {
            conds.push("(template_name LIKE ? OR COALESCE(tags,'') LIKE ?)".to_string());
        }
        if module_type.is_some() {
            conds.push("module_type = ?".to_string());
        }
        if status.is_some() {
            conds.push("status = ?".to_string());
        }
        let where_sql = conds.join(" AND ");

        let count_sql = format!("SELECT COUNT(*) FROM procurement_templates WHERE {}", where_sql);
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql);
        if let Some(ref k) = keyword {
            cq = cq.bind(k).bind(k);
        }
        if let Some(ref mt) = module_type {
            cq = cq.bind(mt);
        }
        if let Some(st) = status {
            cq = cq.bind(st);
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT * FROM procurement_templates WHERE {} ORDER BY module_type ASC, updated_at DESC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql);
        if let Some(ref k) = keyword {
            lq = lq.bind(k).bind(k);
        }
        if let Some(ref mt) = module_type {
            lq = lq.bind(mt);
        }
        if let Some(st) = status {
            lq = lq.bind(st);
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok((rows.iter().map(row_to_proc_tpl).collect(), total))
    }

    pub async fn get_procurement_template(
        &self,
        id: &str,
    ) -> DomainResult<Option<ProcurementTemplate>> {
        let row = sqlx::query("SELECT * FROM procurement_templates WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(row.as_ref().map(row_to_proc_tpl))
    }

    pub async fn create_procurement_template(
        &self,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<Value> {
        let module_type = opt_str(input, &["moduleType"])
            .ok_or_else(|| DomainError::BadRequest("无效的采购模块类型".into()))?;
        if !PROC_MODULE_TYPES.contains(&module_type.as_str()) {
            return Err(DomainError::BadRequest("无效的采购模块类型".into()));
        }
        let template_name = opt_str(input, &["templateName"])
            .ok_or_else(|| DomainError::BadRequest("请填写模板名称".into()))?;
        let content = input
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if content.trim().is_empty() {
            return Err(DomainError::BadRequest("请填写模板内容".into()));
        }
        let status = parse_proc_tpl_status(input.get("status"), 1)?;
        let vars: Vec<String> = input
            .get("variables")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let vars_json = serde_json::to_string(&vars).unwrap_or_else(|_| "[]".into());
        let tags = opt_str(input, &["tags"]);
        let now = now_ms();

        if let Some(existing_row) = sqlx::query(
            "SELECT * FROM procurement_templates WHERE module_type = ? AND deleted = 0",
        )
        .bind(&module_type)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        {
            let ex = row_to_proc_tpl(&existing_row);
            let ex_vars: Option<String> = existing_row.try_get("variables").ok().flatten();
            let vid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO procurement_template_versions (id, template_id, template_name, content, variables, tags, version, operator, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&vid)
            .bind(&ex.id)
            .bind(&ex.template_name)
            .bind(&ex.content)
            .bind(ex_vars)
            .bind(&ex.tags)
            .bind(ex.version)
            .bind(user_id)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

            sqlx::query(
                "UPDATE procurement_templates SET template_name = ?, content = ?, variables = ?, tags = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
            )
            .bind(&template_name)
            .bind(&content)
            .bind(&vars_json)
            .bind(tags.or(ex.tags))
            .bind(status)
            .bind(now)
            .bind(&ex.id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

            let updated = self
                .get_procurement_template(&ex.id)
                .await?
                .ok_or_else(|| DomainError::Internal("更新采购模板失败".into()))?;
            let mut val = serde_json::to_value(updated).map_err(|e| DomainError::Internal(e.to_string()))?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert("overwritten".into(), json!(true));
            }
            return Ok(val);
        }

        let id = opt_str(input, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        sqlx::query(
            r#"INSERT INTO procurement_templates (
                id, project_id, module_type, template_name, content, variables, tags,
                status, version, synced, deleted, created_at, updated_at
            ) VALUES (?, NULL, ?, ?, ?, ?, ?, ?, 1, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(&module_type)
        .bind(&template_name)
        .bind(&content)
        .bind(&vars_json)
        .bind(&tags)
        .bind(status)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let created = self
            .get_procurement_template(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建采购模板失败".into()))?;
        serde_json::to_value(created).map_err(|e| DomainError::Internal(e.to_string()))
    }

    pub async fn update_procurement_template(
        &self,
        id: &str,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<ProcurementTemplate> {
        let row = sqlx::query("SELECT * FROM procurement_templates WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("采购模板不存在".into()))?;
        let ex = row_to_proc_tpl(&row);
        require_version(input, ex.version)?;
        let now = now_ms();
        let module_type = opt_str(input, &["moduleType"]).unwrap_or_else(|| ex.module_type.clone());
        if !PROC_MODULE_TYPES.contains(&module_type.as_str()) {
            return Err(DomainError::BadRequest("无效的采购模块类型".into()));
        }
        let template_name = opt_str(input, &["templateName"]).unwrap_or_else(|| ex.template_name.clone());
        let content = input
            .get("content")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| ex.content.clone());
        let ex_vars: Option<String> = row.try_get("variables").ok().flatten();
        let vars_json = if let Some(arr) = input.get("variables").and_then(|v| v.as_array()) {
            let list: Vec<String> = arr.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
            Some(serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()))
        } else {
            ex_vars.clone()
        };
        let tags = if input.get("tags").is_some() {
            opt_str(input, &["tags"])
        } else {
            ex.tags.clone()
        };
        let status = parse_proc_tpl_status(input.get("status"), ex.status)?;

        if module_type != ex.module_type {
            if let Some(conflict_row) = sqlx::query(
                "SELECT * FROM procurement_templates WHERE module_type = ? AND id <> ? AND deleted = 0",
            )
            .bind(&module_type)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            {
                let c_ex = row_to_proc_tpl(&conflict_row);
                let c_vars: Option<String> = conflict_row.try_get("variables").ok().flatten();
                let cvid = Uuid::new_v4().simple().to_string();
                sqlx::query(
                    "INSERT INTO procurement_template_versions (id, template_id, template_name, content, variables, tags, version, operator, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(&cvid)
                .bind(&c_ex.id)
                .bind(&c_ex.template_name)
                .bind(&c_ex.content)
                .bind(&c_vars)
                .bind(&c_ex.tags)
                .bind(c_ex.version)
                .bind(user_id)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
                sqlx::query("DELETE FROM procurement_templates WHERE id = ?")
                    .bind(&c_ex.id)
                    .execute(&self.pool)
                    .await
                    .map_err(db_err)?;
            }
        }

        let vid = Uuid::new_v4().simple().to_string();
        sqlx::query(
            "INSERT INTO procurement_template_versions (id, template_id, template_name, content, variables, tags, version, operator, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&vid)
        .bind(&ex.id)
        .bind(&ex.template_name)
        .bind(&ex.content)
        .bind(&ex_vars)
        .bind(&ex.tags)
        .bind(ex.version)
        .bind(user_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        sqlx::query(
            "UPDATE procurement_templates SET module_type = ?, template_name = ?, content = ?, variables = ?, tags = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(&module_type)
        .bind(&template_name)
        .bind(&content)
        .bind(&vars_json)
        .bind(&tags)
        .bind(status)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_procurement_template(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新采购模板失败".into()))
    }

    pub async fn list_procurement_template_versions(
        &self,
        id: &str,
    ) -> DomainResult<Vec<ProcurementTemplateVersion>> {
        let _ = self
            .get_procurement_template(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购模板不存在".into()))?;
        let rows = sqlx::query(
            "SELECT * FROM procurement_template_versions WHERE template_id = ? ORDER BY version DESC, created_at DESC",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.iter().map(row_to_proc_tpl_ver).collect())
    }

    pub async fn rollback_procurement_template(
        &self,
        id: &str,
        version_id: &str,
        user_id: Option<&str>,
    ) -> DomainResult<ProcurementTemplate> {
        let cur_row = sqlx::query("SELECT * FROM procurement_templates WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("采购模板不存在".into()))?;
        let cur = row_to_proc_tpl(&cur_row);
        let cur_vars: Option<String> = cur_row.try_get("variables").ok().flatten();

        let ver_row = sqlx::query(
            "SELECT * FROM procurement_template_versions WHERE id = ? AND template_id = ?",
        )
        .bind(version_id)
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| DomainError::NotFound("目标版本不存在".into()))?;
        let ver = row_to_proc_tpl_ver(&ver_row);

        let now = now_ms();
        let snap_id = Uuid::new_v4().simple().to_string();
        sqlx::query(
            "INSERT INTO procurement_template_versions (id, template_id, template_name, content, variables, tags, version, operator, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&snap_id)
        .bind(&cur.id)
        .bind(&cur.template_name)
        .bind(&cur.content)
        .bind(&cur_vars)
        .bind(&cur.tags)
        .bind(cur.version)
        .bind(user_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        sqlx::query(
            "UPDATE procurement_templates SET template_name = ?, content = ?, variables = ?, tags = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(&ver.template_name)
        .bind(&ver.content)
        .bind(&ver.variables)
        .bind(&ver.tags)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_procurement_template(id)
            .await?
            .ok_or_else(|| DomainError::Internal("回滚采购模板失败".into()))
    }

    pub async fn delete_procurement_template(&self, id: &str) -> DomainResult<bool> {
        let _ = self
            .get_procurement_template(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("采购模板不存在".into()))?;
        sqlx::query("DELETE FROM procurement_template_versions WHERE template_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        let now = now_ms();
        sqlx::query(
            "UPDATE procurement_templates SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

}
