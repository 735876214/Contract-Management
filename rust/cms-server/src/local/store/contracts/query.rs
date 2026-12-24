use super::*;

impl LocalStore {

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

    pub(super) async fn hydrate_contract_list_relations(&self, c: &mut Contract) -> DomainResult<()> {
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

}
