use super::*;

impl LocalStore {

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

    pub(super) async fn insert_contract_change_log(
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
        if let Some(ref tid) = c.task_id {
            let _ = self.sync_contract_status(tid).await;
        }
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

        if let Some(ref tid) = existing.task_id {
            let _ = self.sync_contract_status(tid).await;
        }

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
        if let Some(ref tid) = c.task_id {
            let _ = self.sync_contract_status(tid).await;
        }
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

    pub(super) async fn count_by_contract_ids(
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

}
