//! 本地其他项目库存取与导入导出。

use super::*;
use crate::local::ooxml::{read_xlsx_or_csv, write_xlsx};
use cms_domain::entities::OtherProject;
use cms_domain::ports::OtherProjectRepo;
use serde_json::json;
use std::collections::{HashMap, HashSet};

fn parse_other_project_status(raw: &str) -> i64 {
    let norm = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_ascii_lowercase();
    if matches!(
        norm.as_str(),
        "停用" | "0" | "禁用" | "false" | "否" | "n" | "no" | "disabled"
    ) {
        0
    } else {
        1
    }
}

pub(crate) fn row_to_other_project(r: &SqliteRow) -> DomainResult<OtherProject> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(OtherProject {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        code: r.try_get("code").map_err(db_err)?,
        name: r.try_get("name").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        status: r.try_get("status").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
    })
}

impl LocalStore {
    async fn assert_other_project_name_free(
        &self,
        name: &str,
        owner_pid: Option<&str>,
        except_id: Option<&str>,
    ) -> DomainResult<()> {
        let mut qb: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT id FROM other_projects WHERE deleted = 0 AND name = ");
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
            return Err(DomainError::BadRequest("其他项目名称已存在".into()));
        }
        Ok(())
    }

    pub async fn list_other_projects(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<OtherProject>, i64)> {
        let scope_pid = self.resolve_shared_scope_filter(project_id).await?;
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM other_projects WHERE deleted = 0");
        push_other_project_filters(&mut cq, scope_pid.as_deref(), keyword, status);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, project_id, code, name, remark, status, version, created_at, updated_at FROM other_projects WHERE deleted = 0",
        );
        push_other_project_filters(&mut q, scope_pid.as_deref(), keyword, status);
        q.push(" ORDER BY created_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let list = rows
            .iter()
            .map(row_to_other_project)
            .collect::<DomainResult<Vec<_>>>()?;
        Ok((list, total))
    }

    pub async fn other_project_options(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
    ) -> DomainResult<Vec<OtherProject>> {
        let scope_pid = self.resolve_shared_scope_filter(project_id).await?;
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, project_id, code, name, remark, status, version, created_at, updated_at FROM other_projects WHERE deleted = 0 AND status = 1",
        );
        if let Some(pid) = scope_pid {
            q.push(" AND project_id = ");
            q.push_bind(pid);
        }
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let pat = format!("%{}%", kw);
            q.push(" AND (name LIKE ");
            q.push_bind(pat.clone());
            q.push(" OR code LIKE ");
            q.push_bind(pat);
            q.push(")");
        }
        q.push(" ORDER BY name ASC LIMIT 500");
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        rows.iter().map(row_to_other_project).collect()
    }

    pub async fn get_other_project(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Option<OtherProject>> {
        let scope_pid = self.resolve_shared_scope_filter(project_id).await?;
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, project_id, code, name, remark, status, version, created_at, updated_at FROM other_projects WHERE deleted = 0 AND id = ",
        );
        q.push_bind(id.to_string());
        if let Some(pid) = scope_pid {
            q.push(" AND project_id = ");
            q.push_bind(pid);
        }
        let row = q.build().fetch_optional(&self.pool).await.map_err(db_err)?;
        row.as_ref().map(row_to_other_project).transpose()
    }

    pub async fn create_other_project(
        &self,
        input: &Value,
        project_id: Option<&str>,
    ) -> DomainResult<OtherProject> {
        let name = str_field(input, "name")
            .ok_or_else(|| DomainError::BadRequest("项目名称不能为空".into()))?;
        let owner_pid = self.resolve_shared_scope_filter(project_id).await?;
        self.assert_other_project_name_free(&name, owner_pid.as_deref(), None)
            .await?;

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let status = input.get("status").and_then(|v| v.as_i64()).unwrap_or(1);

        sqlx::query(
            "INSERT INTO other_projects (id, project_id, code, name, remark, status, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&owner_pid)
        .bind(opt_str(input, "code"))
        .bind(&name)
        .bind(opt_str(input, "remark"))
        .bind(status)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_other_project(&id, project_id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建其他项目后读取失败".into()))
    }

    pub async fn update_other_project(
        &self,
        id: &str,
        input: &Value,
        project_id: Option<&str>,
    ) -> DomainResult<OtherProject> {
        let existing = self
            .get_other_project(id, project_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("其他项目不存在".into()))?;
        let provided_ver = input.get("version").and_then(|v| v.as_i64());
        if provided_ver != Some(existing.version) {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }

        let name = if input.get("name").is_some() {
            str_field(input, "name").ok_or_else(|| DomainError::BadRequest("项目名称不能为空".into()))?
        } else {
            existing.name.clone()
        };
        if name != existing.name {
            self.assert_other_project_name_free(&name, existing.project_id.as_deref(), Some(id))
                .await?;
        }
        let code = if input.get("code").is_some() {
            opt_str(input, "code")
        } else {
            existing.code
        };
        let remark = if input.get("remark").is_some() {
            opt_str(input, "remark")
        } else {
            existing.remark
        };
        let status = input
            .get("status")
            .and_then(|v| v.as_i64())
            .unwrap_or(existing.status);

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE other_projects SET code = ?, name = ?, remark = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ? AND deleted = 0",
        )
        .bind(&code)
        .bind(&name)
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
        self.get_other_project(id, project_id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新其他项目后读取失败".into()))
    }

    pub async fn toggle_other_project(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<OtherProject> {
        let existing = self
            .get_other_project(id, project_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("其他项目不存在".into()))?;
        let next = if existing.status == 1 { 0 } else { 1 };
        let now = now_ms();
        sqlx::query(
            "UPDATE other_projects SET status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(next)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_other_project(id, project_id)
            .await?
            .ok_or_else(|| DomainError::Internal("切换其他项目状态后读取失败".into()))
    }

    pub async fn remove_other_project(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<bool> {
        if self.get_other_project(id, project_id).await?.is_none() {
            return Err(DomainError::NotFound("其他项目不存在".into()));
        }
        let ro_cols = self.table_columns("receipt_orders").await?;
        if ro_cols.contains("supply_unit_id") && ro_cols.contains("receiving_unit_id") {
            let sql = if ro_cols.contains("deleted") {
                "SELECT COUNT(*) FROM receipt_orders WHERE (supply_unit_id = ? OR receiving_unit_id = ?) AND COALESCE(deleted, 0) = 0"
            } else {
                "SELECT COUNT(*) FROM receipt_orders WHERE supply_unit_id = ? OR receiving_unit_id = ?"
            };
            let refs: i64 = sqlx::query_scalar(sql)
                .bind(id)
                .bind(id)
                .fetch_one(&self.pool)
                .await
                .map_err(db_err)?;
            if refs > 0 {
                return Err(DomainError::BadRequest(format!(
                    "该其他项目已被 {} 张收领单引用，不可删除，仅可停用",
                    refs
                )));
            }
        }
        let now = now_ms();
        sqlx::query(
            "UPDATE other_projects SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    pub async fn export_other_projects(&self, project_id: Option<&str>) -> DomainResult<Vec<u8>> {
        let (list, _) = self
            .list_other_projects(project_id, None, None, 1, 5000)
            .await?;
        let headers = ["项目编号", "项目名称", "备注", "状态"];
        let rows: Vec<Vec<String>> = list
            .into_iter()
            .map(|o| {
                vec![
                    o.code.unwrap_or_default(),
                    o.name,
                    o.remark.unwrap_or_default(),
                    if o.status == 1 { "启用".into() } else { "停用".into() },
                ]
            })
            .collect();
        write_xlsx("其他项目库", &headers, &rows).map_err(DomainError::Internal)
    }

    pub async fn template_other_projects(&self) -> DomainResult<Vec<u8>> {
        let headers = ["项目编号", "项目名称", "状态", "备注"];
        let example = vec![
            "XM-2026-001".into(),
            "某某二期工程".into(),
            "启用".into(),
            "示例行：导入时自动忽略".into(),
        ];
        write_xlsx("数据", &headers, &[example]).map_err(DomainError::Internal)
    }

    pub async fn import_other_projects(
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
            .position(|r| r.iter().any(|c| c.trim().trim_start_matches('*') == "项目名称"))
            .unwrap_or(0);
        let headers: Vec<String> = matrix[header_idx]
            .iter()
            .map(|h| h.trim().trim_start_matches('*').to_string())
            .collect();

        struct Plan {
            existing_id: Option<String>,
            code: Option<String>,
            name: String,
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
            let name = map.get("项目名称").copied().unwrap_or("").trim().to_string();
            if name.is_empty() {
                errors.push(json!({ "row": row_no, "field": "项目名称", "message": "项目名称为必填项" }));
                continue;
            }
            if !seen.insert(name.clone()) {
                errors.push(json!({
                    "row": row_no,
                    "field": "项目名称",
                    "message": format!("项目名称「{}」在本次导入中重复", name)
                }));
                continue;
            }
            let mut eqb: QueryBuilder<'_, Sqlite> =
                QueryBuilder::new("SELECT id FROM other_projects WHERE deleted = 0 AND name = ");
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
            plans.push(Plan {
                existing_id,
                code: opt("项目编号"),
                name,
                remark: opt("备注"),
                status: parse_other_project_status(map.get("状态").copied().unwrap_or("")),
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
                    "UPDATE other_projects SET code = ?, remark = ?, status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(&p.code)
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
                    "INSERT INTO other_projects (id, project_id, code, name, remark, status, version, synced, deleted, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
                )
                .bind(Uuid::new_v4().simple().to_string())
                .bind(&owner_pid)
                .bind(&p.code)
                .bind(&p.name)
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

impl OtherProjectRepo for LocalStore {
    async fn list(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<OtherProject>, i64)> {
        self.list_other_projects(project_id, keyword, status, page, page_size)
            .await
    }

    async fn options(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
    ) -> DomainResult<Vec<OtherProject>> {
        self.other_project_options(project_id, keyword).await
    }

    async fn get(&self, id: &str, project_id: Option<&str>) -> DomainResult<Option<OtherProject>> {
        self.get_other_project(id, project_id).await
    }

    async fn create(&self, input: &Value, project_id: Option<&str>) -> DomainResult<OtherProject> {
        self.create_other_project(input, project_id).await
    }

    async fn update(
        &self,
        id: &str,
        input: &Value,
        project_id: Option<&str>,
    ) -> DomainResult<OtherProject> {
        self.update_other_project(id, input, project_id).await
    }

    async fn toggle(&self, id: &str, project_id: Option<&str>) -> DomainResult<OtherProject> {
        self.toggle_other_project(id, project_id).await
    }

    async fn remove(&self, id: &str, project_id: Option<&str>) -> DomainResult<bool> {
        self.remove_other_project(id, project_id).await
    }
}

fn push_other_project_filters(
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
        q.push(" OR code LIKE ");
        q.push_bind(pat);
        q.push(")");
    }
    if let Some(st) = status {
        q.push(" AND status = ");
        q.push_bind(st);
    }
}
