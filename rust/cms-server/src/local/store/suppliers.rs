use cms_domain::entities::Supplier;
use cms_domain::ports::SupplierRepo;
use cms_domain::{DomainError, DomainResult};
use serde_json::{json, Value};
use sqlx::{QueryBuilder, Row, Sqlite};
use uuid::Uuid;

use super::{
    db_err, decode_supplier_status, now_ms, opt_str, row_to_supplier, str_field, LocalStore,
};

fn has_key(v: &Value, k: &str) -> bool {
    v.get(k).is_some()
}

fn parse_status_input(v: Option<&Value>, default: i64) -> i64 {
    match v {
        None | Some(Value::Null) => default,
        Some(Value::Number(n)) => {
            if n.as_i64().unwrap_or(default) == 0 {
                0
            } else {
                1
            }
        }
        Some(Value::Bool(b)) => {
            if *b {
                1
            } else {
                0
            }
        }
        Some(Value::String(s)) => {
            let u = s.trim().to_ascii_uppercase();
            if u == "0" || u == "DISABLED" || u == "INACTIVE" || u == "FALSE" || s.trim() == "停用" || s.trim() == "禁用" || s.trim() == "否" {
                0
            } else {
                1
            }
        }
        _ => default,
    }
}

impl LocalStore {
    pub async fn supplier_share_scope(&self) -> String {
        self.get_sys_param_opt("supplier.share.scope")
            .await
            .ok()
            .flatten()
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "GLOBAL".to_string())
    }

    pub async fn list_suppliers(
        &self,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Supplier>, i64)> {
        self.list_suppliers_full(keyword, None, None, page, page_size)
            .await
    }

    pub async fn list_suppliers_full(
        &self,
        keyword: Option<&str>,
        status: Option<i64>,
        project_id: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Supplier>, i64)> {
        let scope = self.supplier_share_scope().await;
        let scoped_pid = if scope == "PROJECT" {
            let pid = project_id
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DomainError::ProjectRequired("缺少项目上下文（x-project-id）".into()))?;
            Some(pid)
        } else {
            None
        };

        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM suppliers s WHERE s.deleted = 0");
        push_supplier_filters(&mut cq, keyword, status, scoped_pid);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT s.*, (SELECT COUNT(*) FROM contracts c WHERE c.supplier_id = s.id AND c.deleted = 0) AS contract_count FROM suppliers s WHERE s.deleted = 0",
        );
        push_supplier_filters(&mut q, keyword, status, scoped_pid);
        q.push(" ORDER BY s.created_at DESC, s.id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;

        let mut list = Vec::with_capacity(rows.len());
        for r in &rows {
            let mut s = row_to_supplier(r)?;
            s.contract_count = r.try_get::<i64, _>("contract_count").ok().or(Some(0));
            list.push(s);
        }
        Ok((list, total))
    }

    pub async fn list_supplier_options(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
    ) -> DomainResult<Vec<Value>> {
        let scope = self.supplier_share_scope().await;
        let scoped_pid = if scope == "PROJECT" {
            let pid = project_id
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DomainError::ProjectRequired("缺少项目上下文（x-project-id）".into()))?;
            Some(pid)
        } else {
            None
        };

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, name, legal_person, contact_name, contact_phone, bank_name, bank_account FROM suppliers WHERE deleted = 0 AND status IN (1, '1', 'ACTIVE')",
        );
        if let Some(pid) = scoped_pid {
            q.push(" AND project_id = ");
            q.push_bind(pid.to_string());
        }
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push(" AND name LIKE ");
            q.push_bind(format!("%{}%", kw));
        }
        q.push(" ORDER BY name ASC LIMIT 500");

        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                json!({
                    "id": r.try_get::<String, _>("id").unwrap_or_default(),
                    "name": r.try_get::<String, _>("name").unwrap_or_default(),
                    "legalPerson": r.try_get::<Option<String>, _>("legal_person").ok().flatten(),
                    "contactName": r.try_get::<Option<String>, _>("contact_name").ok().flatten(),
                    "contactPhone": r.try_get::<Option<String>, _>("contact_phone").ok().flatten(),
                    "bankName": r.try_get::<Option<String>, _>("bank_name").ok().flatten(),
                    "bankAccount": r.try_get::<Option<String>, _>("bank_account").ok().flatten(),
                })
            })
            .collect())
    }

    pub async fn get_supplier(&self, id: &str) -> DomainResult<Option<Supplier>> {
        let row = sqlx::query(
            "SELECT s.*, (SELECT COUNT(*) FROM contracts c WHERE c.supplier_id = s.id AND c.deleted = 0) AS contract_count FROM suppliers s WHERE s.id = ? AND s.deleted = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let mut s = row_to_supplier(&r)?;
        s.contract_count = r.try_get::<i64, _>("contract_count").ok();
        Ok(Some(s))
    }

    pub async fn get_supplier_scoped(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Option<Supplier>> {
        let scope = self.supplier_share_scope().await;
        let scoped_pid = if scope == "PROJECT" {
            let pid = project_id
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DomainError::ProjectRequired("缺少项目上下文（x-project-id）".into()))?;
            Some(pid)
        } else {
            None
        };
        let Some(s) = self.get_supplier(id).await? else {
            return Ok(None);
        };
        if let Some(pid) = scoped_pid {
            if s.project_id.as_deref() != Some(pid) {
                return Ok(None);
            }
        }
        Ok(Some(s))
    }

    pub async fn create_supplier(&self, input: &Value) -> DomainResult<Supplier> {
        self.create_supplier_in_project(input, None).await
    }

    pub async fn create_supplier_in_project(
        &self,
        input: &Value,
        header_project_id: Option<&str>,
    ) -> DomainResult<Supplier> {
        let name = str_field(input, "name")
            .ok_or_else(|| DomainError::BadRequest("供应商名称不能为空".into()))?;
        let dup: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM suppliers WHERE name = ? AND deleted = 0",
        )
        .bind(&name)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        if dup > 0 {
            return Err(DomainError::BadRequest("供应商名称已存在（系统内唯一）".into()));
        }

        let scope = self.supplier_share_scope().await;
        let project_id = if scope == "PROJECT" {
            let pid = header_project_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DomainError::ProjectRequired("缺少项目上下文（x-project-id）".into()))?;
            Some(pid)
        } else {
            None
        };

        let id = str_field(input, "id").unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let now = now_ms();
        let status = parse_status_input(input.get("status"), 1);

        sqlx::query(
            r#"INSERT INTO suppliers (
                id, name, legal_person, legal_phone, contract_auth_person, contract_auth_phone,
                contract_auth_id_no, contact_name, contact_phone, contact_email, bank_name,
                bank_account, address, remark, status, project_id, version, synced, deleted,
                created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(&name)
        .bind(opt_str(input, "legalPerson"))
        .bind(opt_str(input, "legalPhone"))
        .bind(opt_str(input, "contractAuthPerson"))
        .bind(opt_str(input, "contractAuthPhone"))
        .bind(opt_str(input, "contractAuthIdNo"))
        .bind(opt_str(input, "contactName"))
        .bind(opt_str(input, "contactPhone"))
        .bind(opt_str(input, "contactEmail"))
        .bind(opt_str(input, "bankName"))
        .bind(opt_str(input, "bankAccount"))
        .bind(opt_str(input, "address"))
        .bind(opt_str(input, "remark"))
        .bind(status)
        .bind(project_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_supplier(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建供应商后读取失败".into()))
    }

    pub async fn update_supplier(&self, id: &str, input: &Value) -> DomainResult<Supplier> {
        let Some(existing) = self.get_supplier(id).await? else {
            return Err(DomainError::NotFound("供应商不存在".into()));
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
        let name = str_field(input, "name").unwrap_or(existing.name.clone());
        if name != existing.name {
            let dup: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM suppliers WHERE name = ? AND id <> ? AND deleted = 0",
            )
            .bind(&name)
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
            if dup > 0 {
                return Err(DomainError::BadRequest("供应商名称已存在（系统内唯一）".into()));
            }
        }

        let pick = |k: &str, prev: Option<String>| {
            if has_key(input, k) {
                opt_str(input, k)
            } else {
                prev
            }
        };
        let status = if has_key(input, "status") {
            parse_status_input(input.get("status"), existing.status)
        } else {
            existing.status
        };
        let now = now_ms();

        sqlx::query(
            r#"UPDATE suppliers SET
                name = ?, legal_person = ?, legal_phone = ?, contract_auth_person = ?,
                contract_auth_phone = ?, contract_auth_id_no = ?, contact_name = ?,
                contact_phone = ?, contact_email = ?, bank_name = ?, bank_account = ?,
                address = ?, remark = ?, status = ?, version = version + 1, synced = 0, updated_at = ?
               WHERE id = ?"#,
        )
        .bind(name)
        .bind(pick("legalPerson", existing.legal_person))
        .bind(pick("legalPhone", existing.legal_phone))
        .bind(pick("contractAuthPerson", existing.contract_auth_person))
        .bind(pick("contractAuthPhone", existing.contract_auth_phone))
        .bind(pick("contractAuthIdNo", existing.contract_auth_id_no))
        .bind(pick("contactName", existing.contact_name))
        .bind(pick("contactPhone", existing.contact_phone))
        .bind(pick("contactEmail", existing.contact_email))
        .bind(pick("bankName", existing.bank_name))
        .bind(pick("bankAccount", existing.bank_account))
        .bind(pick("address", existing.address))
        .bind(pick("remark", existing.remark))
        .bind(status)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_supplier(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新供应商后读取失败".into()))
    }

    pub async fn toggle_supplier(&self, id: &str) -> DomainResult<Supplier> {
        let row = sqlx::query("SELECT status FROM suppliers WHERE id = ? AND deleted = 0")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| DomainError::NotFound("供应商不存在".into()))?;
        let cur = decode_supplier_status(&row);
        let next = if cur == 1 { 0_i64 } else { 1_i64 };
        let now = now_ms();
        sqlx::query(
            "UPDATE suppliers SET status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(next)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_supplier(id)
            .await?
            .ok_or_else(|| DomainError::Internal("切换状态后读取失败".into()))
    }

    async fn check_supplier_references(&self, id: &str) -> DomainResult<()> {
        let checks = [
            ("contracts", true),
            ("repayment_agreements", true),
            ("receipt_orders", true),
            ("asset_ledgers", true),
        ];
        let mut total_refs = 0_i64;
        for (table, has_del) in checks {
            let sql = if has_del {
                format!("SELECT COUNT(*) FROM {} WHERE supplier_id = ? AND deleted = 0", table)
            } else {
                format!("SELECT COUNT(*) FROM {} WHERE supplier_id = ?", table)
            };
            let cnt: i64 = sqlx::query_scalar(&sql)
                .bind(id)
                .fetch_one(&self.pool)
                .await
                .unwrap_or(0);
            total_refs += cnt;
        }
        if total_refs > 0 {
            return Err(DomainError::BadRequest(format!(
                "该供应商已被 {} 处业务数据引用（合同/还款协议/收领单/资产台账），不可删除，仅可停用",
                total_refs
            )));
        }
        Ok(())
    }

    pub async fn delete_supplier(&self, id: &str) -> DomainResult<bool> {
        if self.get_supplier(id).await?.is_none() {
            return Ok(false);
        }
        self.check_supplier_references(id).await?;
        let now = now_ms();
        let res = sqlx::query(
            "UPDATE suppliers SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn delete_supplier_returning(&self, id: &str) -> DomainResult<Supplier> {
        let sup = self
            .get_supplier(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("供应商不存在".into()))?;
        self.check_supplier_references(id).await?;
        let now = now_ms();
        sqlx::query(
            "UPDATE suppliers SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(sup)
    }

    pub async fn export_suppliers_xlsx(&self, project_id: Option<&str>) -> DomainResult<Vec<u8>> {
        let (items, _) = self
            .list_suppliers_full(None, None, project_id, 1, 5000)
            .await?;
        let headers = [
            "供应商名称",
            "法人姓名",
            "法人电话",
            "合同授权人姓名",
            "合同授权人电话",
            "合同授权人身份证号",
            "联系人姓名",
            "联系人电话",
            "联系人邮箱",
            "银行名称",
            "银行账号",
            "公司地址",
            "备注",
            "状态",
        ];
        let rows: Vec<Vec<String>> = items
            .into_iter()
            .map(|s| {
                vec![
                    s.name,
                    s.legal_person.unwrap_or_default(),
                    s.legal_phone.unwrap_or_default(),
                    s.contract_auth_person.unwrap_or_default(),
                    s.contract_auth_phone.unwrap_or_default(),
                    s.contract_auth_id_no.unwrap_or_default(),
                    s.contact_name.unwrap_or_default(),
                    s.contact_phone.unwrap_or_default(),
                    s.contact_email.unwrap_or_default(),
                    s.bank_name.unwrap_or_default(),
                    s.bank_account.unwrap_or_default(),
                    s.address.unwrap_or_default(),
                    s.remark.unwrap_or_default(),
                    if s.status == 1 {
                        "启用".into()
                    } else {
                        "停用".into()
                    },
                ]
            })
            .collect();
        crate::local::ooxml::write_xlsx("供应商库", &headers, &rows)
            .map_err(DomainError::Storage)
    }

    pub fn supplier_import_template_xlsx(&self) -> DomainResult<Vec<u8>> {
        let headers = [
            "供应商名称",
            "法人姓名",
            "法人电话",
            "合同授权人姓名",
            "合同授权人电话",
            "合同授权人身份证号",
            "联系人姓名",
            "联系人电话",
            "联系人邮箱",
            "银行名称",
            "银行账号",
            "公司地址",
            "状态",
            "备注",
        ];
        let sample = [
            "某某钢铁贸易有限公司",
            "张三",
            "13800000001",
            "李四",
            "13800000002",
            "310101199001010011",
            "王五",
            "13800000003",
            "wangwu@example.com",
            "中国建设银行上海分行",
            "31001234567890123456",
            "上海市浦东新区某某路 88 号",
            "启用",
            "示例行：导入时自动忽略",
        ];
        crate::local::ooxml::write_xlsx(
            "数据",
            &headers,
            &[sample.iter().map(|s| s.to_string()).collect()],
        )
        .map_err(DomainError::Storage)
    }

    pub async fn validate_or_import_suppliers(
        &self,
        bytes: &[u8],
        file_name: &str,
        dry_run: bool,
        project_id: Option<&str>,
        user_id: Option<&str>,
        username: Option<&str>,
    ) -> DomainResult<Value> {
        let scope = self.supplier_share_scope().await;
        let owner_pid = if scope == "PROJECT" {
            let pid = project_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DomainError::ProjectRequired("缺少项目上下文（x-project-id）".into()))?;
            Some(pid)
        } else {
            None
        };
        let rows = crate::local::ooxml::read_xlsx_or_csv(bytes, file_name)
            .map_err(DomainError::BadRequest)?;
        if rows.is_empty() {
            return Err(DomainError::BadRequest("导入文件为空".into()));
        }
        let header_map: std::collections::HashMap<String, usize> = rows[0]
            .iter()
            .enumerate()
            .map(|(i, h)| (h.trim().trim_end_matches('*').trim().to_string(), i))
            .collect();
        let col_idx = |names: &[&str], fallback: usize| -> usize {
            for n in names {
                if let Some(&idx) = header_map.get(*n) {
                    return idx;
                }
            }
            fallback
        };
        let idx_name = col_idx(&["供应商名称", "名称", "name"], 0);
        let idx_legal_person = col_idx(&["法人姓名", "legalPerson"], 1);
        let idx_legal_phone = col_idx(&["法人电话", "legalPhone"], 2);
        let idx_auth_person = col_idx(&["合同授权人姓名", "contractAuthPerson"], 3);
        let idx_auth_phone = col_idx(&["合同授权人电话", "contractAuthPhone"], 4);
        let idx_auth_id = col_idx(&["合同授权人身份证号", "contractAuthIdNo"], 5);
        let idx_contact_name = col_idx(&["联系人姓名", "contactName"], 6);
        let idx_contact_phone = col_idx(&["联系人电话", "contactPhone"], 7);
        let idx_contact_email = col_idx(&["联系人邮箱", "contactEmail"], 8);
        let idx_bank_name = col_idx(&["银行名称", "bankName"], 9);
        let idx_bank_account = col_idx(&["银行账号", "bankAccount"], 10);
        let idx_address = col_idx(&["公司地址", "address"], 11);
        let idx_status = col_idx(&["状态", "status"], 12);
        let idx_remark = col_idx(&["备注", "remark"], 13);

        let mut data_rows: Vec<(usize, &[String])> = rows
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, r)| (i + 1, r.as_slice()))
            .collect();
        // 跳过填写模板第 2 行示例行
        if let Some((_, first)) = data_rows.first() {
            let is_sample = first.iter().any(|c| c.contains("示例行"))
                || first.get(idx_name).map(|s| s.trim()) == Some("某某钢铁贸易有限公司");
            if is_sample {
                data_rows.remove(0);
            }
        }
        let mut errors = Vec::new();
        let mut valid_items = Vec::new();
        let mut seen_names = std::collections::HashSet::new();
        for (row_no, r) in &data_rows {
            let name = r.get(idx_name).map(|s| s.trim()).unwrap_or("");
            if name.is_empty() {
                errors.push(json!({ "row": row_no, "message": "供应商名称不能为空" }));
                continue;
            }
            if !seen_names.insert(name.to_string()) {
                errors.push(json!({ "row": row_no, "message": format!("供应商名称「{}」在本次导入中重复", name) }));
                continue;
            }
            let exist: Option<(String, Option<String>)> = sqlx::query_as(
                "SELECT id, project_id FROM suppliers WHERE name = ? AND deleted = 0",
            )
            .bind(name)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if let Some((_, ref exist_pid)) = exist {
                if scope == "PROJECT" && exist_pid.as_deref() != owner_pid.as_deref() {
                    let msg = format!(
                        "供应商名称「{}」已被{}占用，本项目不能再导入同名供应商",
                        name,
                        if exist_pid.is_some() { "其他项目" } else { "全局共享库" }
                    );
                    errors.push(json!({ "row": row_no, "message": msg }));
                    continue;
                }
            }
            let opt = |i: usize| r.get(i).map(|s| s.trim()).filter(|s| !s.is_empty());
            let status_raw = opt(idx_status).unwrap_or("启用");
            let status_val = if matches!(status_raw, "停用" | "0" | "禁用" | "否" | "disabled" | "DISABLED") {
                0
            } else {
                1
            };
            valid_items.push((
                *row_no,
                exist.map(|(eid, _)| eid),
                json!({
                    "name": name,
                    "legalPerson": opt(idx_legal_person),
                    "legalPhone": opt(idx_legal_phone),
                    "contractAuthPerson": opt(idx_auth_person),
                    "contractAuthPhone": opt(idx_auth_phone),
                    "contractAuthIdNo": opt(idx_auth_id),
                    "contactName": opt(idx_contact_name),
                    "contactPhone": opt(idx_contact_phone),
                    "contactEmail": opt(idx_contact_email),
                    "bankName": opt(idx_bank_name),
                    "bankAccount": opt(idx_bank_account),
                    "address": opt(idx_address),
                    "status": status_val,
                    "remark": opt(idx_remark),
                }),
            ));
        }

        if dry_run {
            let preview: Vec<Value> = valid_items.iter().map(|(_, _, v)| v.clone()).collect();
            return Ok(json!({
                "validateOnly": true,
                "total": data_rows.len(),
                "validCount": preview.len(),
                "errorCount": errors.len(),
                "errors": errors,
                "preview": preview,
            }));
        }

        let mut created_count = 0usize;
        let mut updated_count = 0usize;
        if errors.is_empty() && !valid_items.is_empty() {
            let mut tx = self.pool.begin().await.map_err(db_err)?;
            let now = now_ms();
            let mut tx_err: Option<(usize, String)> = None;
            for (row_no, existing_id, item) in &valid_items {
                let res = if let Some(eid) = existing_id {
                    sqlx::query(
                        r#"UPDATE suppliers SET
                            name = ?, legal_person = ?, legal_phone = ?, contract_auth_person = ?,
                            contract_auth_phone = ?, contract_auth_id_no = ?, contact_name = ?,
                            contact_phone = ?, contact_email = ?, bank_name = ?, bank_account = ?,
                            address = ?, remark = ?, status = ?, version = version + 1, synced = 0, updated_at = ?
                           WHERE id = ?"#,
                    )
                    .bind(str_field(item, "name").unwrap_or_default())
                    .bind(opt_str(item, "legalPerson"))
                    .bind(opt_str(item, "legalPhone"))
                    .bind(opt_str(item, "contractAuthPerson"))
                    .bind(opt_str(item, "contractAuthPhone"))
                    .bind(opt_str(item, "contractAuthIdNo"))
                    .bind(opt_str(item, "contactName"))
                    .bind(opt_str(item, "contactPhone"))
                    .bind(opt_str(item, "contactEmail"))
                    .bind(opt_str(item, "bankName"))
                    .bind(opt_str(item, "bankAccount"))
                    .bind(opt_str(item, "address"))
                    .bind(opt_str(item, "remark"))
                    .bind(item.get("status").and_then(|v| v.as_i64()).unwrap_or(1))
                    .bind(now)
                    .bind(eid)
                    .execute(&mut *tx)
                    .await
                    .map(|_| updated_count += 1)
                } else {
                    let id = Uuid::new_v4().simple().to_string();
                    sqlx::query(
                        r#"INSERT INTO suppliers (
                            id, name, legal_person, legal_phone, contract_auth_person, contract_auth_phone,
                            contract_auth_id_no, contact_name, contact_phone, contact_email, bank_name,
                            bank_account, address, remark, status, project_id, version, synced, deleted,
                            created_at, updated_at
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(&id)
                    .bind(str_field(item, "name").unwrap_or_default())
                    .bind(opt_str(item, "legalPerson"))
                    .bind(opt_str(item, "legalPhone"))
                    .bind(opt_str(item, "contractAuthPerson"))
                    .bind(opt_str(item, "contractAuthPhone"))
                    .bind(opt_str(item, "contractAuthIdNo"))
                    .bind(opt_str(item, "contactName"))
                    .bind(opt_str(item, "contactPhone"))
                    .bind(opt_str(item, "contactEmail"))
                    .bind(opt_str(item, "bankName"))
                    .bind(opt_str(item, "bankAccount"))
                    .bind(opt_str(item, "address"))
                    .bind(opt_str(item, "remark"))
                    .bind(item.get("status").and_then(|v| v.as_i64()).unwrap_or(1))
                    .bind(&owner_pid)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *tx)
                    .await
                    .map(|_| created_count += 1)
                };
                if let Err(e) = res {
                    tx_err = Some((*row_no, e.to_string()));
                    break;
                }
            }
            if let Some((row_no, msg)) = tx_err {
                let _ = tx.rollback().await;
                created_count = 0;
                updated_count = 0;
                errors.push(json!({ "row": row_no, "message": msg }));
            } else {
                tx.commit().await.map_err(db_err)?;
            }
        }
        let success_count = if errors.is_empty() {
            created_count + updated_count
        } else {
            0
        };
        let fail_count = errors.len();
        let task_status = if fail_count == 0 { "SUCCESS" } else { "FAILED" };
        let _ = self
            .record_import_task(
                project_id,
                user_id.unwrap_or("local-admin"),
                username,
                "supplier",
                Some("供应商库"),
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
            "created": if errors.is_empty() { created_count } else { 0 },
            "updated": if errors.is_empty() { updated_count } else { 0 },
            "successCount": success_count,
            "failCount": fail_count,
            "errors": errors,
        }))
    }
}

impl SupplierRepo for LocalStore {
    async fn list(
        &self,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Supplier>, i64)> {
        self.list_suppliers(keyword, page, page_size).await
    }

    async fn get(&self, id: &str) -> DomainResult<Option<Supplier>> {
        self.get_supplier(id).await
    }
}

fn push_supplier_filters(
    q: &mut QueryBuilder<'_, Sqlite>,
    keyword: Option<&str>,
    status: Option<i64>,
    scoped_pid: Option<&str>,
) {
    if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (s.name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR COALESCE(s.legal_person, '') LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR COALESCE(s.contact_name, '') LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR COALESCE(s.contact_phone, '') LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
    if let Some(st) = status {
        if st == 1 {
            q.push(" AND s.status IN (1, '1', 'ACTIVE')");
        } else {
            q.push(" AND s.status IN (0, '0', 'DISABLED')");
        }
    }
    if let Some(pid) = scoped_pid {
        q.push(" AND s.project_id = ");
        q.push_bind(pid.to_string());
    }
}
