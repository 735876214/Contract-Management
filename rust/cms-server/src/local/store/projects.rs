use cms_domain::entities::{Project, ProjectMember};
use cms_domain::ports::ProjectRepo;
use cms_domain::{DomainError, DomainResult};
use serde_json::{json, Value};
use sqlx::{QueryBuilder, Row, Sqlite};
use uuid::Uuid;

use super::{
    db_err, fmt_ms, now_ms, num_from_val, opt_str, parse_date_ms, row_to_project, str_field,
    LocalStore,
};

pub const PROJECT_SCOPED_TABLES: &[(&str, &str)] = &[
    ("contracts", "合同"),
    ("contract_fulfillments", "合同履约节点"),
    ("daily_reports", "日报"),
    ("settlements", "结算单"),
    ("settlement_ledgers", "结算台账"),
    ("invoices", "发票"),
    ("payment_records", "付款记录"),
    ("payment_procedures", "付款手续"),
    ("final_settlements", "总结算单"),
    ("receipt_orders", "收领单"),
    ("asset_ledgers", "资产台账"),
    ("repayment_agreements", "还款协议"),
    ("labor_auth_ledgers", "分包授权台账"),
    ("labor_receiving_docs", "分包领用单据"),
    ("labor_receiving_summaries", "分包领用汇总"),
    ("monthly_profit_losses", "月度盈亏分析"),
    ("inspection_reports", "考察报告"),
    ("procurement_templates", "项目级采购模板"),
    ("procurement_tasks", "采购任务"),
    ("procurement_total_items", "总采购清单"),
    ("procurement_notices", "采购公告"),
    ("procurement_documents", "采购文件"),
    ("procurement_price_compares", "采购价格对比表"),
    ("procurement_result_reports", "成交报告"),
    ("procurement_bidders", "投标单位"),
    ("procurement_evaluations", "评标记录"),
    ("framework_explanations", "框架协议事前说明"),
    ("pre_meeting_minutes", "采前会会议纪要"),
    ("ai_analytics_reports", "AI 分析报告"),
];

fn validate_code_abbr(val: Option<&str>) -> DomainResult<Option<String>> {
    let Some(raw) = val.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if !raw.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
        return Err(DomainError::BadRequest(
            "项目简称（字母版）仅允许大写字母和数字".into(),
        ));
    }
    Ok(Some(raw.to_string()))
}

fn validate_branch_abbr(val: Option<&str>) -> DomainResult<Option<String>> {
    let Some(raw) = val.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let up = raw.to_ascii_uppercase();
    if up.len() > 20 || !up.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
        return Err(DomainError::BadRequest(
            "分公司简称仅允许大写字母和数字（最多 20 位）".into(),
        ));
    }
    Ok(Some(up))
}

fn has_key(v: &Value, k: &str) -> bool {
    v.get(k).is_some()
}

fn val_opt_str(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| {
        if x.is_null() {
            None
        } else {
            x.as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
        }
    })
}

impl LocalStore {
    pub async fn list_projects(
        &self,
        keyword: Option<&str>,
        status: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Project>, i64)> {
        self.list_projects_scoped(keyword, status, page, page_size, None, true)
            .await
    }

    pub async fn list_projects_scoped(
        &self,
        keyword: Option<&str>,
        status: Option<&str>,
        page: u32,
        page_size: u32,
        user_id: Option<&str>,
        is_super_admin: bool,
    ) -> DomainResult<(Vec<Project>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM projects WHERE deleted = 0");
        push_project_filters(&mut cq, keyword, status, user_id, is_super_admin);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT * FROM projects WHERE deleted = 0");
        push_project_filters(&mut q, keyword, status, user_id, is_super_admin);
        q.push(" ORDER BY created_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;

        let mut list = Vec::with_capacity(rows.len());
        for r in &rows {
            let mut p = row_to_project(r)?;
            p.members = self.list_project_members_raw(&p.id, false).await.unwrap_or_default();
            list.push(p);
        }
        Ok((list, total))
    }

    pub async fn list_user_projects(
        &self,
        user_id: &str,
        is_super_admin: bool,
    ) -> DomainResult<Vec<Value>> {
        let rows = if is_super_admin {
            sqlx::query("SELECT * FROM projects WHERE deleted = 0 ORDER BY created_at ASC")
                .fetch_all(&self.pool)
                .await
                .map_err(db_err)?
        } else {
            sqlx::query(
                r#"SELECT p.*, pm.role_code AS member_role_code FROM projects p
                   INNER JOIN project_members pm ON pm.project_id = p.id
                   WHERE p.deleted = 0 AND pm.user_id = ?
                   ORDER BY p.created_at ASC"#,
            )
            .bind(user_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
        };
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let p = row_to_project(&r)?;
            let role_code = if is_super_admin {
                "ADMIN".to_string()
            } else {
                r.try_get::<String, _>("member_role_code")
                    .unwrap_or_else(|_| "MEMBER".into())
            };
            let mut v = serde_json::to_value(p).map_err(|e| DomainError::Internal(e.to_string()))?;
            if let Some(obj) = v.as_object_mut() {
                obj.insert("roleCode".into(), json!(role_code));
            }
            out.push(v);
        }
        Ok(out)
    }

    pub async fn get_project(&self, id: &str) -> DomainResult<Option<Project>> {
        let row = sqlx::query("SELECT * FROM projects WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let mut p = row_to_project(&r)?;
        p.members = self.list_project_members_raw(&p.id, true).await.unwrap_or_default();
        Ok(Some(p))
    }

    pub async fn create_project(&self, input: &Value) -> DomainResult<Project> {
        self.create_project_by_user(input, None).await
    }

    pub async fn create_project_by_user(
        &self,
        input: &Value,
        creator_user_id: Option<&str>,
    ) -> DomainResult<Project> {
        let code = str_field(input, "code")
            .ok_or_else(|| DomainError::BadRequest("项目编码不能为空".into()))?;
        let name = str_field(input, "name")
            .ok_or_else(|| DomainError::BadRequest("项目名称不能为空".into()))?;

        let dup: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects WHERE code = ? AND deleted = 0")
            .bind(&code)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        if dup > 0 {
            return Err(DomainError::BadRequest("项目编码已存在".into()));
        }

        let code_abbr = validate_code_abbr(val_opt_str(input, "codeAbbr").as_deref())?;
        if let Some(ref ca) = code_abbr {
            let ca_dup: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM projects WHERE code_abbr = ? AND deleted = 0",
            )
            .bind(ca)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
            if ca_dup > 0 {
                return Err(DomainError::BadRequest(format!(
                    "项目简称（字母版）{} 已存在（用于合同编号，须唯一）",
                    ca
                )));
            }
        }
        let branch_company_abbr =
            validate_branch_abbr(val_opt_str(input, "branchCompanyAbbr").as_deref())?;

        if let Some(st) = val_opt_str(input, "status") {
            if !self.dict_validate("project_status", &st).await.unwrap_or(true) {
                return Err(DomainError::BadRequest(format!("无效的项目状态字典值: {}", st)));
            }
        }
        if let Some(it) = val_opt_str(input, "industryType") {
            if !self.dict_validate("industry_type", &it).await.unwrap_or(true) {
                return Err(DomainError::BadRequest(format!("无效的项目业态字典值: {}", it)));
            }
        }

        let id = str_field(input, "id").unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let now = now_ms();
        let status = str_field(input, "status").unwrap_or_else(|| "IN_PROGRESS".into());
        let self_contract_amount = num_from_val(input.get("selfContractAmount"));
        let settlement_start_date = parse_date_ms(input.get("settlementStartDate"))?;
        let start_date = parse_date_ms(input.get("startDate"))?;
        let end_date = parse_date_ms(input.get("endDate"))?;

        sqlx::query(
            r#"INSERT INTO projects (
                id, code, name, name_abbr, code_abbr, branch_company, branch_company_abbr,
                undertaker, package_leader, project_manager, self_contract_amount,
                industry_type, province_city, site_location, project_address, material_origin,
                status, description, settlement_start_date, start_date, end_date, manager_id,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(&code)
        .bind(&name)
        .bind(opt_str(input, "nameAbbr"))
        .bind(&code_abbr)
        .bind(opt_str(input, "branchCompany"))
        .bind(&branch_company_abbr)
        .bind(opt_str(input, "undertaker"))
        .bind(opt_str(input, "packageLeader"))
        .bind(opt_str(input, "projectManager"))
        .bind(self_contract_amount)
        .bind(opt_str(input, "industryType"))
        .bind(opt_str(input, "provinceCity"))
        .bind(opt_str(input, "siteLocation"))
        .bind(opt_str(input, "projectAddress"))
        .bind(opt_str(input, "materialOrigin"))
        .bind(&status)
        .bind(opt_str(input, "description"))
        .bind(settlement_start_date)
        .bind(start_date)
        .bind(end_date)
        .bind(opt_str(input, "managerId"))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        if let Some(uid) = creator_user_id {
            let _ = self.add_project_member(&id, uid, "ADMIN").await;
        }

        self.get_project(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建项目后读取失败".into()))
    }

    pub async fn update_project(&self, id: &str, input: &Value) -> DomainResult<Project> {
        let Some(existing) = self.get_project(id).await? else {
            return Err(DomainError::NotFound("项目不存在".into()));
        };
        if let Some(v_val) = input.get("version") {
            if !v_val.is_null() {
                let Some(v) = v_val.as_i64() else {
                    return Err(DomainError::Conflict(
                        "数据版本号无效，请刷新后重试".into(),
                    ));
                };
                if v != existing.version {
                    return Err(DomainError::Conflict(
                        "数据已被他人修改，请刷新后重试".into(),
                    ));
                }
            }
        }

        let code = str_field(input, "code").unwrap_or(existing.code.clone());
        if code != existing.code {
            let dup: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM projects WHERE code = ? AND id <> ? AND deleted = 0",
            )
            .bind(&code)
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
            if dup > 0 {
                return Err(DomainError::BadRequest("项目编码已存在".into()));
            }
        }
        let name = str_field(input, "name").unwrap_or(existing.name);
        let name_abbr = if has_key(input, "nameAbbr") {
            opt_str(input, "nameAbbr")
        } else {
            existing.name_abbr
        };
        let code_abbr = if has_key(input, "codeAbbr") {
            let ca = validate_code_abbr(val_opt_str(input, "codeAbbr").as_deref())?;
            if let Some(ref c) = ca {
                let dup: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM projects WHERE code_abbr = ? AND id <> ? AND deleted = 0",
                )
                .bind(c)
                .bind(id)
                .fetch_one(&self.pool)
                .await
                .map_err(db_err)?;
                if dup > 0 {
                    return Err(DomainError::BadRequest(format!(
                        "项目简称（字母版）{} 已存在（用于合同编号，须唯一）",
                        c
                    )));
                }
            }
            ca
        } else {
            existing.code_abbr
        };
        let branch_company = if has_key(input, "branchCompany") {
            opt_str(input, "branchCompany")
        } else {
            existing.branch_company
        };
        let branch_company_abbr = if has_key(input, "branchCompanyAbbr") {
            validate_branch_abbr(val_opt_str(input, "branchCompanyAbbr").as_deref())?
        } else {
            existing.branch_company_abbr
        };
        let undertaker = if has_key(input, "undertaker") {
            opt_str(input, "undertaker")
        } else {
            existing.undertaker
        };
        let package_leader = if has_key(input, "packageLeader") {
            opt_str(input, "packageLeader")
        } else {
            existing.package_leader
        };
        let project_manager = if has_key(input, "projectManager") {
            opt_str(input, "projectManager")
        } else {
            existing.project_manager
        };
        let self_contract_amount = if has_key(input, "selfContractAmount") {
            num_from_val(input.get("selfContractAmount"))
        } else {
            existing.self_contract_amount
        };
        let industry_type = if has_key(input, "industryType") {
            let it = opt_str(input, "industryType");
            if let Some(ref v) = it {
                if !v.is_empty() && !self.dict_validate("industry_type", v).await.unwrap_or(true) {
                    return Err(DomainError::BadRequest(format!("无效的项目业态字典值: {}", v)));
                }
            }
            it
        } else {
            existing.industry_type
        };
        let province_city = if has_key(input, "provinceCity") {
            opt_str(input, "provinceCity")
        } else {
            existing.province_city
        };
        let site_location = if has_key(input, "siteLocation") {
            opt_str(input, "siteLocation")
        } else {
            existing.site_location
        };
        let project_address = if has_key(input, "projectAddress") {
            opt_str(input, "projectAddress")
        } else {
            existing.project_address
        };
        let material_origin = if has_key(input, "materialOrigin") {
            opt_str(input, "materialOrigin")
        } else {
            existing.material_origin
        };
        let status = if has_key(input, "status") {
            let st = opt_str(input, "status");
            if let Some(ref v) = st {
                if !v.is_empty() && !self.dict_validate("project_status", v).await.unwrap_or(true) {
                    return Err(DomainError::BadRequest(format!("无效的项目状态字典值: {}", v)));
                }
            }
            st
        } else {
            existing.status
        };
        let description = if has_key(input, "description") {
            opt_str(input, "description")
        } else {
            existing.description
        };
        let settlement_start_date = if has_key(input, "settlementStartDate") {
            let next = parse_date_ms(input.get("settlementStartDate"))?;
            let prev = existing
                .settlement_start_date
                .as_deref()
                .and_then(|s| parse_date_ms(Some(&json!(s))).ok().flatten());
            if next != prev {
                let stl_cnt: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM settlements WHERE project_id = ? AND deleted = 0",
                )
                .bind(id)
                .fetch_one(&self.pool)
                .await
                .unwrap_or(0);
                if stl_cnt > 0 {
                    return Err(DomainError::BadRequest(format!(
                        "项目已有 {} 张结算单，修改结算起始日会让结算期归属整体漂移，请先处理结算数据。",
                        stl_cnt
                    )));
                }
            }
            next
        } else {
            existing
                .settlement_start_date
                .as_deref()
                .and_then(|s| parse_date_ms(Some(&json!(s))).ok().flatten())
        };
        let start_date = if has_key(input, "startDate") {
            parse_date_ms(input.get("startDate"))?
        } else {
            existing
                .start_date
                .as_deref()
                .and_then(|s| parse_date_ms(Some(&json!(s))).ok().flatten())
        };
        let end_date = if has_key(input, "endDate") {
            parse_date_ms(input.get("endDate"))?
        } else {
            existing
                .end_date
                .as_deref()
                .and_then(|s| parse_date_ms(Some(&json!(s))).ok().flatten())
        };
        let manager_id = if has_key(input, "managerId") {
            opt_str(input, "managerId")
        } else {
            existing.manager_id
        };

        let now = now_ms();
        sqlx::query(
            r#"UPDATE projects SET
                code = ?, name = ?, name_abbr = ?, code_abbr = ?, branch_company = ?, branch_company_abbr = ?,
                undertaker = ?, package_leader = ?, project_manager = ?, self_contract_amount = ?,
                industry_type = ?, province_city = ?, site_location = ?, project_address = ?, material_origin = ?,
                status = ?, description = ?, settlement_start_date = ?, start_date = ?, end_date = ?, manager_id = ?,
                version = version + 1, synced = 0, updated_at = ?
               WHERE id = ?"#,
        )
        .bind(code)
        .bind(name)
        .bind(name_abbr)
        .bind(code_abbr)
        .bind(branch_company)
        .bind(branch_company_abbr)
        .bind(undertaker)
        .bind(package_leader)
        .bind(project_manager)
        .bind(self_contract_amount)
        .bind(industry_type)
        .bind(province_city)
        .bind(site_location)
        .bind(project_address)
        .bind(material_origin)
        .bind(status)
        .bind(description)
        .bind(settlement_start_date)
        .bind(start_date)
        .bind(end_date)
        .bind(manager_id)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_project(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新项目后读取失败".into()))
    }

    async fn check_project_references(&self, id: &str) -> DomainResult<()> {
        let mut details = Vec::new();
        for (table, label) in PROJECT_SCOPED_TABLES {
            let has_deleted: i64 = sqlx::query_scalar(&format!(
                "SELECT COUNT(*) FROM pragma_table_info('{}') WHERE name = 'deleted'",
                table
            ))
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0);
            let sql = if has_deleted > 0 {
                format!("SELECT COUNT(*) FROM {} WHERE project_id = ? AND deleted = 0", table)
            } else {
                format!("SELECT COUNT(*) FROM {} WHERE project_id = ?", table)
            };
            let cnt: i64 = sqlx::query_scalar(&sql)
                .bind(id)
                .fetch_one(&self.pool)
                .await
                .unwrap_or(0);
            if cnt > 0 {
                details.push(format!("{} {} 条", label, cnt));
            }
        }
        if !details.is_empty() {
            return Err(DomainError::BadRequest(format!(
                "该项目下存在业务数据（{}），不可删除，建议归档",
                details.join("、")
            )));
        }
        Ok(())
    }

    pub async fn delete_project(&self, id: &str) -> DomainResult<bool> {
        if self.get_project(id).await?.is_none() {
            return Ok(false);
        }
        self.check_project_references(id).await?;
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE projects SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn delete_project_returning(&self, id: &str) -> DomainResult<Project> {
        let project = self
            .get_project(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("项目不存在".into()))?;
        self.check_project_references(id).await?;
        sqlx::query("DELETE FROM project_members WHERE project_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        let now = now_ms();
        sqlx::query(
            "UPDATE projects SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(project)
    }

    pub async fn list_project_members_raw(
        &self,
        project_id: &str,
        include_contact: bool,
    ) -> DomainResult<Vec<Value>> {
        let rows = sqlx::query(
            r#"SELECT pm.id, pm.project_id, pm.user_id, pm.role_code, pm.created_at,
                      u.username, u.real_name, u.phone, u.email
               FROM project_members pm
               LEFT JOIN users u ON u.id = pm.user_id
               WHERE pm.project_id = ?
               ORDER BY pm.created_at ASC"#,
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let mut user_obj = serde_json::Map::new();
                user_obj.insert("id".into(), json!(r.try_get::<String, _>("user_id").unwrap_or_default()));
                user_obj.insert("realName".into(), json!(r.try_get::<Option<String>, _>("real_name").ok().flatten()));
                user_obj.insert("username".into(), json!(r.try_get::<Option<String>, _>("username").ok().flatten()));
                if include_contact {
                    user_obj.insert("phone".into(), json!(r.try_get::<Option<String>, _>("phone").ok().flatten()));
                    user_obj.insert("email".into(), json!(r.try_get::<Option<String>, _>("email").ok().flatten()));
                }
                json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "projectId": r.try_get::<String, _>("project_id").unwrap_or_default(),
                    "userId": r.try_get::<String, _>("user_id").unwrap_or_default(),
                    "roleCode": r.try_get::<String, _>("role_code").unwrap_or_else(|_| "MEMBER".into()),
                    "createdAt": fmt_ms(r.try_get::<i64, _>("created_at").unwrap_or(0)),
                    "user": Value::Object(user_obj),
                })
            })
            .collect())
    }

    pub async fn add_project_member(
        &self,
        project_id: &str,
        user_id: &str,
        role_code: &str,
    ) -> DomainResult<ProjectMember> {
        let _ = self
            .get_project(project_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("项目不存在".into()))?;
        if !self
            .dict_validate("project_member_role", role_code)
            .await
            .unwrap_or(true)
        {
            return Err(DomainError::BadRequest(format!(
                "无效的成员角色: {}",
                role_code
            )));
        }
        let user_row = sqlx::query("SELECT id, status FROM users WHERE id = ?")
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("用户不存在".into()))?;
        let status: i64 = user_row.try_get("status").unwrap_or(0);
        if status != 1 {
            return Err(DomainError::BadRequest("该用户已停用，不能加入项目".into()));
        }

        let now = now_ms();
        let existing_id: Option<String> = sqlx::query_scalar(
            "SELECT id FROM project_members WHERE project_id = ? AND user_id = ?",
        )
        .bind(project_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;

        let id = if let Some(eid) = existing_id {
            sqlx::query("UPDATE project_members SET role_code = ? WHERE id = ?")
                .bind(role_code)
                .bind(&eid)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            eid
        } else {
            let new_id = Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO project_members (id, project_id, user_id, role_code, created_at) VALUES (?, ?, ?, ?, ?)",
            )
            .bind(&new_id)
            .bind(project_id)
            .bind(user_id)
            .bind(role_code)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            new_id
        };

        Ok(ProjectMember {
            id,
            project_id: project_id.to_string(),
            user_id: user_id.to_string(),
            role_code: role_code.to_string(),
            created_at: fmt_ms(now),
            user: None,
        })
    }

    pub async fn remove_project_member(
        &self,
        project_id: &str,
        user_id: &str,
    ) -> DomainResult<bool> {
        sqlx::query("DELETE FROM project_members WHERE project_id = ? AND user_id = ?")
            .bind(project_id)
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(true)
    }

    pub fn project_import_template_xlsx(&self) -> DomainResult<Vec<u8>> {
        let headers = [
            "项目编码*",
            "项目名称*",
            "项目简称（文字）",
            "项目简称（字母）",
            "分管分公司",
            "分公司简称",
            "承接单位",
            "项目包保领导",
            "项目经理",
            "项目自施合同额（万元）",
            "项目业态",
            "项目所在省市",
            "工程地点",
            "项目地址",
            "状态",
            "开工日期",
            "竣工日期",
            "描述",
        ];
        let sample = [
            "XM-2026-003",
            "城东科创园项目",
            "城东科创园",
            "CDKC",
            "土木公司华北分公司",
            "TMHB",
            "中国建筑土木建设有限公司",
            "张三",
            "李四",
            "35000",
            "HOUSING",
            "广东省深圳市",
            "深圳市南山区科技园南区",
            "深圳市南山区科苑南路 3099 号",
            "IN_PROGRESS",
            "2026-03-01",
            "2028-06-30",
            "示例行：导入时自动忽略",
        ];
        crate::local::ooxml::write_xlsx(
            "数据",
            &headers,
            &[sample.iter().map(|s| s.to_string()).collect()],
        )
        .map_err(DomainError::Storage)
    }

    pub async fn validate_or_import_projects(
        &self,
        bytes: &[u8],
        file_name: &str,
        dry_run: bool,
        user_id: Option<&str>,
        username: Option<&str>,
    ) -> DomainResult<Value> {
        let rows = crate::local::ooxml::read_xlsx_or_csv(bytes, file_name)
            .map_err(DomainError::BadRequest)?;
        if rows.is_empty() {
            return Err(DomainError::BadRequest("导入文件为空".into()));
        }
        let mut data_rows: Vec<(usize, &[String])> = rows
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, r)| (i + 1, r.as_slice()))
            .collect();
        // 跳过填写模板第 2 行示例行
        if let Some((_, first)) = data_rows.first() {
            let is_sample = first.iter().any(|c| c.contains("示例行"))
                || first.first().map(|s| s.trim()) == Some("XM-2026-003");
            if is_sample {
                data_rows.remove(0);
            }
        }
        let mut errors = Vec::new();
        let mut valid_items = Vec::new();
        let mut seen_codes = std::collections::HashSet::new();
        for (row_no, r) in &data_rows {
            let code = r.first().map(|s| s.trim()).unwrap_or("");
            let name = r.get(1).map(|s| s.trim()).unwrap_or("");
            if code.is_empty() || name.is_empty() {
                errors.push(json!({ "row": row_no, "message": "项目编码和项目名称不能为空" }));
                continue;
            }
            if !seen_codes.insert(code.to_string()) {
                errors.push(json!({ "row": row_no, "message": format!("项目编码「{}」在本次导入中重复", code) }));
                continue;
            }
            let dup: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM projects WHERE code = ? AND deleted = 0",
            )
            .bind(code)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
            if dup > 0 {
                errors.push(json!({ "row": row_no, "message": format!("唯一性校验失败：项目编码 {} 已存在，导入不覆盖已有数据", code) }));
                continue;
            }
            let opt = |i: usize| r.get(i).map(|s| s.trim()).filter(|s| !s.is_empty());
            let code_abbr = match validate_code_abbr(opt(3)) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(json!({ "row": row_no, "message": e.to_string() }));
                    continue;
                }
            };
            if let Some(ref ca) = code_abbr {
                let ca_dup: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM projects WHERE code_abbr = ? AND deleted = 0",
                )
                .bind(ca)
                .fetch_one(&self.pool)
                .await
                .map_err(db_err)?;
                if ca_dup > 0 {
                    errors.push(json!({ "row": row_no, "message": format!("项目简称（字母版）{} 已存在", ca) }));
                    continue;
                }
            }
            let branch_abbr = match validate_branch_abbr(opt(5)) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(json!({ "row": row_no, "message": e.to_string() }));
                    continue;
                }
            };
            let status_str = opt(14).unwrap_or("IN_PROGRESS");
            if !self.dict_validate("project_status", status_str).await.unwrap_or(true) {
                errors.push(json!({ "row": row_no, "message": format!("无效的项目状态字典值: {}", status_str) }));
                continue;
            }
            if let Some(it) = opt(10) {
                if !self.dict_validate("industry_type", it).await.unwrap_or(true) {
                    errors.push(json!({ "row": row_no, "message": format!("无效的项目业态字典值: {}", it) }));
                    continue;
                }
            }
            let start_ms = match parse_date_ms(opt(15).map(|s| json!(s)).as_ref()) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(json!({ "row": row_no, "message": e.to_string() }));
                    continue;
                }
            };
            let end_ms = match parse_date_ms(opt(16).map(|s| json!(s)).as_ref()) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(json!({ "row": row_no, "message": e.to_string() }));
                    continue;
                }
            };
            valid_items.push((
                *row_no,
                start_ms,
                end_ms,
                json!({
                    "code": code,
                    "name": name,
                    "nameAbbr": opt(2),
                    "codeAbbr": code_abbr,
                    "branchCompany": opt(4),
                    "branchCompanyAbbr": branch_abbr,
                    "undertaker": opt(6),
                    "packageLeader": opt(7),
                    "projectManager": opt(8),
                    "selfContractAmount": opt(9).and_then(|s| s.parse::<f64>().ok()),
                    "industryType": opt(10),
                    "provinceCity": opt(11),
                    "siteLocation": opt(12),
                    "projectAddress": opt(13),
                    "status": status_str,
                    "startDate": opt(15),
                    "endDate": opt(16),
                    "description": opt(17),
                }),
            ));
        }

        if dry_run {
            let preview: Vec<Value> = valid_items.iter().map(|(_, _, _, v)| v.clone()).collect();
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
        if errors.is_empty() && !valid_items.is_empty() {
            let mut tx = self.pool.begin().await.map_err(db_err)?;
            let now = now_ms();
            let mut tx_err: Option<(usize, String)> = None;
            for (row_no, start_ms, end_ms, item) in &valid_items {
                let id = Uuid::new_v4().simple().to_string();
                let res = sqlx::query(
                    r#"INSERT INTO projects (
                        id, code, name, name_abbr, code_abbr, branch_company, branch_company_abbr,
                        undertaker, package_leader, project_manager, self_contract_amount,
                        industry_type, province_city, site_location, project_address, material_origin,
                        status, description, settlement_start_date, start_date, end_date, manager_id,
                        version, synced, deleted, created_at, updated_at
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?, ?, NULL, ?, ?, NULL, 0, 0, 0, ?, ?)"#,
                )
                .bind(&id)
                .bind(str_field(item, "code").unwrap_or_default())
                .bind(str_field(item, "name").unwrap_or_default())
                .bind(opt_str(item, "nameAbbr"))
                .bind(opt_str(item, "codeAbbr"))
                .bind(opt_str(item, "branchCompany"))
                .bind(opt_str(item, "branchCompanyAbbr"))
                .bind(opt_str(item, "undertaker"))
                .bind(opt_str(item, "packageLeader"))
                .bind(opt_str(item, "projectManager"))
                .bind(num_from_val(item.get("selfContractAmount")))
                .bind(opt_str(item, "industryType"))
                .bind(opt_str(item, "provinceCity"))
                .bind(opt_str(item, "siteLocation"))
                .bind(opt_str(item, "projectAddress"))
                .bind(str_field(item, "status").unwrap_or_else(|| "IN_PROGRESS".into()))
                .bind(opt_str(item, "description"))
                .bind(start_ms)
                .bind(end_ms)
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await;
                if let Err(e) = res {
                    tx_err = Some((*row_no, e.to_string()));
                    break;
                }
                if let Some(uid) = user_id {
                    let mid = Uuid::new_v4().to_string();
                    let _ = sqlx::query(
                        "INSERT OR IGNORE INTO project_members (id, project_id, user_id, role_code, created_at) VALUES (?, ?, ?, 'ADMIN', ?)",
                    )
                    .bind(&mid)
                    .bind(&id)
                    .bind(uid)
                    .bind(now)
                    .execute(&mut *tx)
                    .await;
                }
                success_count += 1;
            }
            if let Some((row_no, msg)) = tx_err {
                let _ = tx.rollback().await;
                success_count = 0;
                errors.push(json!({ "row": row_no, "message": msg }));
            } else {
                tx.commit().await.map_err(db_err)?;
            }
        }
        let fail_count = errors.len();
        let task_status = if fail_count == 0 { "SUCCESS" } else { "FAILED" };
        let _ = self
            .record_import_task(
                None,
                user_id.unwrap_or("local-admin"),
                username,
                "project",
                Some("项目信息"),
                file_name,
                data_rows.len() as i64,
                success_count as i64,
                fail_count as i64,
                task_status,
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

impl ProjectRepo for LocalStore {
    async fn list(
        &self,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Project>, i64)> {
        self.list_projects(keyword, None, page, page_size).await
    }

    async fn get(&self, id: &str) -> DomainResult<Option<Project>> {
        self.get_project(id).await
    }
}

fn push_project_filters(
    q: &mut QueryBuilder<'_, Sqlite>,
    keyword: Option<&str>,
    status: Option<&str>,
    user_id: Option<&str>,
    is_super_admin: bool,
) {
    if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR code LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
    if let Some(st) = status.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND status = ");
        q.push_bind(st.to_string());
    }
    if !is_super_admin {
        let uid = user_id.unwrap_or("").to_string();
        q.push(" AND id IN (SELECT project_id FROM project_members WHERE user_id = ");
        q.push_bind(uid);
        q.push(")");
    }
}
