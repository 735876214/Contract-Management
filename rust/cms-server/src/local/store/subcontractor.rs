//! 本地分包商库存取与导入导出。

use super::*;
use crate::local::ooxml::{read_xlsx_or_csv, write_xlsx};
use cms_domain::entities::Subcontractor;
use cms_domain::ports::SubcontractorRepo;
use serde_json::json;
use std::collections::{HashMap, HashSet};

const SUBCONTRACTOR_DISABLED_WORDS: &[&str] = &["停用", "0", "禁用", "否", "disabled"];

pub(crate) fn row_to_subcontractor(r: &SqliteRow) -> DomainResult<Subcontractor> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(Subcontractor {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        name: r.try_get("name").map_err(db_err)?,
        credit_code: r.try_get("credit_code").map_err(db_err)?,
        legal_person: r.try_get("legal_person").map_err(db_err)?,
        contact_name: r.try_get("contact_name").map_err(db_err)?,
        contact_phone: r.try_get("contact_phone").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        status: r.try_get("status").map_err(db_err)?,
        ledger_count: None,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
    })
}

impl LocalStore {
    pub(crate) async fn get_share_scope(&self) -> DomainResult<String> {
        let val: Option<String> = sqlx::query_scalar(
            "SELECT value FROM sys_params WHERE key = 'supplier.share.scope' AND deleted = 0 LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .flatten();
        Ok(val.unwrap_or_else(|| "GLOBAL".into()))
    }

    pub(crate) async fn resolve_shared_scope_filter(
        &self,
        project_id: Option<&str>,
    ) -> DomainResult<Option<String>> {
        let scope = self.get_share_scope().await?;
        if scope == "PROJECT" {
            let pid = project_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DomainError::ProjectRequired("缺少项目上下文（x-project-id）".into()))?;
            Ok(Some(pid))
        } else {
            Ok(None)
        }
    }

    async fn assert_subcontractor_name_free(
        &self,
        name: &str,
        owner_pid: Option<&str>,
        except_id: Option<&str>,
    ) -> DomainResult<()> {
        let mut qb: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT id FROM subcontractors WHERE deleted = 0 AND name = ");
        qb.push_bind(name.to_string());
        match owner_pid {
            Some(pid) => {
                qb.push(" AND project_id = ");
                qb.push_bind(pid.to_string());
            }
            None => {
                qb.push(" AND project_id IS NULL");
            }
        }
        if let Some(eid) = except_id {
            qb.push(" AND id <> ");
            qb.push_bind(eid.to_string());
        }
        qb.push(" LIMIT 1");
        let dup: Option<String> = qb
            .build_query_scalar()
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        if dup.is_some() {
            return Err(DomainError::BadRequest("分包商名称已存在".into()));
        }
        Ok(())
    }

    pub async fn list_subcontractors(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Subcontractor>, i64)> {
        let scope_pid = self.resolve_shared_scope_filter(project_id).await?;
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM subcontractors WHERE deleted = 0");
        push_subcontractor_filters(&mut cq, scope_pid.as_deref(), keyword, status);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, project_id, name, credit_code, legal_person, contact_name, contact_phone, remark, status, version, created_at, updated_at FROM subcontractors WHERE deleted = 0",
        );
        push_subcontractor_filters(&mut q, scope_pid.as_deref(), keyword, status);
        q.push(" ORDER BY created_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let mut list: Vec<Subcontractor> = rows
            .iter()
            .map(row_to_subcontractor)
            .collect::<DomainResult<Vec<_>>>()?;

        // 附加 ledgerCount（如 labor_auth_ledgers 表已存在）
        let has_ledger_tbl: Option<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type='table' AND name='labor_auth_ledgers' LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if has_ledger_tbl.is_some() && !list.is_empty() {
            let mut map: HashMap<String, i64> = HashMap::new();
            let sub_ids: Vec<String> = list.iter().map(|s| s.id.clone()).collect();
            for chunk in sub_ids.chunks(500) {
                let mut lqb: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                    "SELECT subcontractor_id, COUNT(*) as cnt FROM labor_auth_ledgers WHERE subcontractor_id IN (",
                );
                for (idx, sid) in chunk.iter().enumerate() {
                    if idx > 0 {
                        lqb.push(", ");
                    }
                    lqb.push_bind(sid.clone());
                }
                lqb.push(") GROUP BY subcontractor_id");
                if let Ok(lrows) = lqb.build().fetch_all(&self.pool).await {
                    for lr in lrows {
                        if let (Ok(sid), Ok(cnt)) = (
                            lr.try_get::<String, _>("subcontractor_id"),
                            lr.try_get::<i64, _>("cnt"),
                        ) {
                            *map.entry(sid).or_insert(0) += cnt;
                        }
                    }
                }
            }
            for s in &mut list {
                s.ledger_count = Some(*map.get(&s.id).unwrap_or(&0));
            }
        } else {
            for s in &mut list {
                s.ledger_count = Some(0);
            }
        }

        Ok((list, total))
    }

    pub async fn subcontractor_options(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
    ) -> DomainResult<Vec<Subcontractor>> {
        let scope_pid = self.resolve_shared_scope_filter(project_id).await?;
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, project_id, name, credit_code, legal_person, contact_name, contact_phone, remark, status, version, created_at, updated_at FROM subcontractors WHERE deleted = 0 AND status = 1",
        );
        if let Some(pid) = scope_pid {
            q.push(" AND project_id = ");
            q.push_bind(pid);
        }
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push(" AND name LIKE ");
            q.push_bind(format!("%{}%", kw));
        }
        q.push(" ORDER BY name ASC LIMIT 500");
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        rows.iter().map(row_to_subcontractor).collect()
    }

    pub async fn get_subcontractor(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Option<Subcontractor>> {
        let scope_pid = self.resolve_shared_scope_filter(project_id).await?;
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, project_id, name, credit_code, legal_person, contact_name, contact_phone, remark, status, version, created_at, updated_at FROM subcontractors WHERE deleted = 0 AND id = ",
        );
        q.push_bind(id.to_string());
        if let Some(pid) = scope_pid {
            q.push(" AND project_id = ");
            q.push_bind(pid);
        }
        let row = q.build().fetch_optional(&self.pool).await.map_err(db_err)?;
        row.as_ref().map(row_to_subcontractor).transpose()
    }

    pub async fn create_subcontractor(
        &self,
        input: &Value,
        project_id: Option<&str>,
    ) -> DomainResult<Subcontractor> {
        let name = str_field(input, "name")
            .ok_or_else(|| DomainError::BadRequest("分包商名称不能为空".into()))?;
        let owner_pid = self.resolve_shared_scope_filter(project_id).await?;
        self.assert_subcontractor_name_free(&name, owner_pid.as_deref(), None)
            .await?;

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let status = input.get("status").and_then(|v| v.as_i64()).unwrap_or(1);

        sqlx::query(
            "INSERT INTO subcontractors (id, project_id, name, credit_code, legal_person, contact_name, contact_phone, remark, status, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&owner_pid)
        .bind(&name)
        .bind(opt_str(input, "creditCode"))
        .bind(opt_str(input, "legalPerson"))
        .bind(opt_str(input, "contactName"))
        .bind(opt_str(input, "contactPhone"))
        .bind(opt_str(input, "remark"))
        .bind(status)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_subcontractor(&id, project_id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建分包商后读取失败".into()))
    }

    pub async fn update_subcontractor(
        &self,
        id: &str,
        input: &Value,
        project_id: Option<&str>,
    ) -> DomainResult<Subcontractor> {
        let existing = self
            .get_subcontractor(id, project_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("分包商不存在".into()))?;
        let provided_ver = input.get("version").and_then(|v| v.as_i64());
        if provided_ver != Some(existing.version) {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }

        let name = if input.get("name").is_some() {
            str_field(input, "name").ok_or_else(|| DomainError::BadRequest("分包商名称不能为空".into()))?
        } else {
            existing.name.clone()
        };
        if name != existing.name {
            self.assert_subcontractor_name_free(&name, existing.project_id.as_deref(), Some(id))
                .await?;
        }

        let pick = |key: &str, prev: Option<String>| {
            if input.get(key).is_some() { opt_str(input, key) } else { prev }
        };
        let credit_code = pick("creditCode", existing.credit_code);
        let legal_person = pick("legalPerson", existing.legal_person);
        let contact_name = pick("contactName", existing.contact_name);
        let contact_phone = pick("contactPhone", existing.contact_phone);
        let remark = pick("remark", existing.remark);
        let status = input
            .get("status")
            .and_then(|v| v.as_i64())
            .unwrap_or(existing.status);

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE subcontractors SET name = ?, credit_code = ?, legal_person = ?, contact_name = ?, contact_phone = ?, remark = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ? AND deleted = 0",
        )
        .bind(&name)
        .bind(&credit_code)
        .bind(&legal_person)
        .bind(&contact_name)
        .bind(&contact_phone)
        .bind(&remark)
        .bind(status)
        .bind(now)
        .bind(id)
        .bind(existing.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }
        self.get_subcontractor(id, project_id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新分包商后读取失败".into()))
    }

    pub async fn toggle_subcontractor(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Subcontractor> {
        let existing = self
            .get_subcontractor(id, project_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("分包商不存在".into()))?;
        let next = if existing.status == 1 { 0 } else { 1 };
        let now = now_ms();
        sqlx::query(
            "UPDATE subcontractors SET status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(next)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_subcontractor(id, project_id)
            .await?
            .ok_or_else(|| DomainError::Internal("切换分包商状态后读取失败".into()))
    }

    async fn count_table_ref(&self, table: &str, col: &str, id: &str) -> DomainResult<i64> {
        let cols = self.table_columns(table).await?;
        if !cols.contains(col) {
            return Ok(0);
        }
        let sql = if cols.contains("deleted") {
            format!(
                "SELECT COUNT(*) FROM {} WHERE {} = ? AND COALESCE(deleted, 0) = 0",
                table, col
            )
        } else {
            format!("SELECT COUNT(*) FROM {} WHERE {} = ?", table, col)
        };
        sqlx::query_scalar::<_, i64>(&sql)
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn remove_subcontractor(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<bool> {
        if self.get_subcontractor(id, project_id).await?.is_none() {
            return Err(DomainError::NotFound("分包商不存在".into()));
        }
        let mut refs = 0i64;
        for (tbl, col) in [
            ("labor_auth_ledgers", "subcontractor_id"),
            ("receipt_orders", "subcontractor_id"),
            ("labor_receiving_docs", "subcontractor_id"),
            ("monthly_profit_loss_details", "subcontractor_id"),
        ] {
            refs += self.count_table_ref(tbl, col, id).await?;
        }
        if refs > 0 {
            return Err(DomainError::BadRequest(format!(
                "该分包商已被 {} 处业务数据引用（授权台账/收领单/领用单据/盈亏分析），不可删除，仅可停用",
                refs
            )));
        }
        let now = now_ms();
        sqlx::query(
            "UPDATE subcontractors SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    pub async fn export_subcontractors(&self, project_id: Option<&str>) -> DomainResult<Vec<u8>> {
        let (list, _) = self
            .list_subcontractors(project_id, None, None, 1, 5000)
            .await?;
        let headers = [
            "分包商名称", "统一社会信用代码", "法人代表", "联系人", "联系电话", "备注", "状态",
        ];
        let rows: Vec<Vec<String>> = list
            .into_iter()
            .map(|s| {
                vec![
                    s.name,
                    s.credit_code.unwrap_or_default(),
                    s.legal_person.unwrap_or_default(),
                    s.contact_name.unwrap_or_default(),
                    s.contact_phone.unwrap_or_default(),
                    s.remark.unwrap_or_default(),
                    if s.status == 1 { "启用".into() } else { "停用".into() },
                ]
            })
            .collect();
        write_xlsx("分包商库", &headers, &rows).map_err(DomainError::Internal)
    }

    pub async fn template_subcontractors(&self) -> DomainResult<Vec<u8>> {
        let headers = [
            "分包商名称", "统一社会信用代码", "法人代表", "联系人", "联系电话", "状态", "备注",
        ];
        let example = vec![
            "某某建筑劳务有限公司".into(),
            "91310000MA1FL00000".into(),
            "张三".into(),
            "李四".into(),
            "13800000000".into(),
            "启用".into(),
            "示例行：导入时自动忽略".into(),
        ];
        write_xlsx("数据", &headers, &[example]).map_err(DomainError::Internal)
    }

    pub async fn import_subcontractors(
        &self,
        bytes: &[u8],
        file_name: &str,
        project_id: Option<&str>,
        validate_only: bool,
    ) -> DomainResult<Value> {
        let owner_pid = self.resolve_shared_scope_filter(project_id).await?;
        let matrix = read_xlsx_or_csv(bytes, file_name).map_err(DomainError::BadRequest)?;
        if matrix.is_empty() {
            return Ok(if validate_only {
                json!({ "total": 0, "created": 0, "updated": 0, "errors": [], "valid": true })
            } else {
                json!({ "total": 0, "created": 0, "updated": 0, "errors": [] })
            });
        }

        let header_idx = matrix
            .iter()
            .take(6)
            .position(|r| r.iter().any(|c| c.trim().trim_start_matches('*') == "分包商名称"))
            .unwrap_or(0);
        let headers: Vec<String> = matrix[header_idx]
            .iter()
            .map(|h| h.trim().trim_start_matches('*').to_string())
            .collect();

        struct Plan {
            existing_id: Option<String>,
            name: String,
            credit_code: Option<String>,
            legal_person: Option<String>,
            contact_name: Option<String>,
            contact_phone: Option<String>,
            remark: Option<String>,
            status: i64,
        }

        let mut plans = Vec::new();
        let mut errors = Vec::new();
        let mut seen = HashSet::new();
        let mut total_rows = 0usize;

        for (idx, row) in matrix[header_idx + 1..].iter().enumerate() {
            let row_no = header_idx + 2 + idx;
            if header_idx == 0 && idx == 0 && row.iter().any(|c| c.contains("示例行")) {
                continue;
            }
            total_rows += 1;
            let mut map = HashMap::new();
            for (c_idx, h) in headers.iter().enumerate() {
                if !h.is_empty() {
                    map.insert(h.as_str(), row.get(c_idx).map(|s| s.trim()).unwrap_or(""));
                }
            }
            let name = map.get("分包商名称").copied().unwrap_or("").trim().to_string();
            if name.is_empty() {
                errors.push(json!({ "row": row_no, "field": "分包商名称", "message": "分包商名称为必填项" }));
                continue;
            }
            if !seen.insert(name.clone()) {
                errors.push(json!({
                    "row": row_no,
                    "field": "分包商名称",
                    "message": format!("分包商名称「{}」在本次导入中重复", name)
                }));
                continue;
            }
            let mut eqb: QueryBuilder<'_, Sqlite> =
                QueryBuilder::new("SELECT id FROM subcontractors WHERE deleted = 0 AND name = ");
            eqb.push_bind(name.clone());
            match &owner_pid {
                Some(pid) => {
                    eqb.push(" AND project_id = ");
                    eqb.push_bind(pid.clone());
                }
                None => {
                    eqb.push(" AND project_id IS NULL");
                }
            }
            eqb.push(" LIMIT 1");
            let existing_id: Option<String> = eqb
                .build_query_scalar()
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;

            let opt = |k: &str| {
                map.get(k)
                    .copied()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            };
            let st_txt = map.get("状态").copied().unwrap_or("").trim().to_ascii_lowercase();
            let status = if SUBCONTRACTOR_DISABLED_WORDS.iter().any(|w| *w == st_txt) {
                0
            } else {
                1
            };
            plans.push(Plan {
                existing_id,
                name,
                credit_code: opt("统一社会信用代码"),
                legal_person: opt("法人代表"),
                contact_name: opt("联系人"),
                contact_phone: opt("联系电话"),
                remark: opt("备注"),
                status,
            });
        }

        if validate_only {
            return Ok(json!({
                "total": total_rows,
                "created": 0,
                "updated": 0,
                "errors": errors,
                "valid": errors.is_empty(),
            }));
        }
        if !errors.is_empty() {
            return Ok(json!({ "total": total_rows, "created": 0, "updated": 0, "errors": errors }));
        }

        let mut created = 0i64;
        let mut updated = 0i64;
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for p in plans {
            if let Some(eid) = p.existing_id {
                sqlx::query(
                    "UPDATE subcontractors SET credit_code = ?, legal_person = ?, contact_name = ?, contact_phone = ?, remark = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(&p.credit_code)
                .bind(&p.legal_person)
                .bind(&p.contact_name)
                .bind(&p.contact_phone)
                .bind(&p.remark)
                .bind(p.status)
                .bind(now)
                .bind(&eid)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                updated += 1;
            } else {
                sqlx::query(
                    "INSERT INTO subcontractors (id, project_id, name, credit_code, legal_person, contact_name, contact_phone, remark, status, version, synced, deleted, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
                )
                .bind(Uuid::new_v4().simple().to_string())
                .bind(&owner_pid)
                .bind(&p.name)
                .bind(&p.credit_code)
                .bind(&p.legal_person)
                .bind(&p.contact_name)
                .bind(&p.contact_phone)
                .bind(&p.remark)
                .bind(p.status)
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                created += 1;
            }
        }
        tx.commit().await.map_err(db_err)?;
        Ok(json!({ "total": total_rows, "created": created, "updated": updated, "errors": [] }))
    }
}

impl SubcontractorRepo for LocalStore {
    async fn list(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Subcontractor>, i64)> {
        self.list_subcontractors(project_id, keyword, status, page, page_size)
            .await
    }

    async fn options(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
    ) -> DomainResult<Vec<Subcontractor>> {
        self.subcontractor_options(project_id, keyword).await
    }

    async fn get(&self, id: &str, project_id: Option<&str>) -> DomainResult<Option<Subcontractor>> {
        self.get_subcontractor(id, project_id).await
    }

    async fn create(&self, input: &Value, project_id: Option<&str>) -> DomainResult<Subcontractor> {
        self.create_subcontractor(input, project_id).await
    }

    async fn update(
        &self,
        id: &str,
        input: &Value,
        project_id: Option<&str>,
    ) -> DomainResult<Subcontractor> {
        self.update_subcontractor(id, input, project_id).await
    }

    async fn toggle(&self, id: &str, project_id: Option<&str>) -> DomainResult<Subcontractor> {
        self.toggle_subcontractor(id, project_id).await
    }

    async fn remove(&self, id: &str, project_id: Option<&str>) -> DomainResult<bool> {
        self.remove_subcontractor(id, project_id).await
    }
}

fn push_subcontractor_filters(
    q: &mut QueryBuilder<'_, Sqlite>,
    scope_pid: Option<&str>,
    keyword: Option<&str>,
    status: Option<i64>,
) {
    if let Some(pid) = scope_pid {
        q.push(" AND project_id = ");
        q.push_bind(pid.to_string());
    }
    if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let pat = format!("%{}%", kw);
        q.push(" AND (name LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR legal_person LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR contact_name LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR contact_phone LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR credit_code LIKE ");
        q.push_bind(pat);
        q.push(")");
    }
    if let Some(st) = status {
        q.push(" AND status = ");
        q.push_bind(st);
    }
}
