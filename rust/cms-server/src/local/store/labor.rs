use chrono::Utc;
use cms_domain::entities::LaborAuthLedger;
use cms_domain::ports::LaborRepo;
use cms_domain::{DomainError, DomainResult};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use super::{db_err, fmt_ms, fmt_opt_ms, now_ms, parse_date_ms, LocalStore};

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

pub(crate) fn row_to_labor(r: &sqlx::sqlite::SqliteRow) -> LaborAuthLedger {
    LaborAuthLedger {
        id: r.try_get("id").unwrap_or_default(),
        project_id: r.try_get("project_id").unwrap_or_default(),
        subcontractor_id: r.try_get("subcontractor_id").ok().flatten(),
        subcontractor_name: r.try_get("subcontractor_name").unwrap_or_default(),
        subcontract_content: r.try_get("subcontract_content").ok().flatten(),
        subcontract_id: r.try_get("subcontract_id").ok().flatten(),
        legal_person: r.try_get("legal_person").ok().flatten(),
        authorized_person: r.try_get("authorized_person").ok().flatten(),
        authorized_person_id_no: r.try_get("authorized_person_id_no").ok().flatten(),
        project_name: r.try_get("project_name").ok().flatten(),
        id_card_front: r.try_get("id_card_front").ok().flatten(),
        id_card_back: r.try_get("id_card_back").ok().flatten(),
        signature_screenshot: r.try_get("signature_screenshot").ok().flatten(),
        signed_auth_file: r.try_get("signed_auth_file").ok().flatten(),
        auth_start_date: fmt_opt_ms(r.try_get("auth_start_date").ok().flatten()),
        auth_end_date: fmt_opt_ms(r.try_get("auth_end_date").ok().flatten()),
        status: r.try_get("status").unwrap_or_else(|_| "EDITING".into()),
        remark: r.try_get("remark").ok().flatten(),
        created_by: r.try_get("created_by").ok().flatten(),
        version: r.try_get("version").unwrap_or(0),
        created_at: fmt_ms(r.try_get("created_at").unwrap_or(0)),
        updated_at: fmt_ms(r.try_get("updated_at").unwrap_or(0)),
    }
}

fn is_safe_file_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("file:")
    {
        return false;
    }
    if lower.starts_with("http://") || lower.starts_with("https://") || trimmed.starts_with('/') {
        return true;
    }
    // Relative storage key (no arbitrary URL scheme before slash)
    if let Some(colon_pos) = trimmed.find(':') {
        if let Some(slash_pos) = trimmed.find('/') {
            return slash_pos < colon_pos;
        }
        return false;
    }
    true
}

impl LocalStore {
    async fn resolve_or_create_subcontractor(
        &self,
        name: &str,
        project_id: &str,
    ) -> DomainResult<String> {
        let trimmed = name.trim();
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT id FROM subcontractors WHERE name = ? AND (project_id = ? OR project_id IS NULL) AND deleted = 0 LIMIT 1",
        )
        .bind(trimmed)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if let Some(sid) = existing {
            return Ok(sid);
        }
        let sid = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO subcontractors (id, project_id, name, status, version, synced, deleted, created_at, updated_at) VALUES (?, ?, ?, 1, 0, 0, 0, ?, ?)",
        )
        .bind(&sid)
        .bind(project_id)
        .bind(trimmed)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(sid)
    }

    pub async fn list_labor_ledgers(
        &self,
        project_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<LaborAuthLedger>, i64)> {
        let page = query.get("page").and_then(|v| v.as_i64()).unwrap_or(1).max(1);
        let page_size = query
            .get("pageSize")
            .and_then(|v| v.as_i64())
            .unwrap_or(20)
            .clamp(1, 500);
        let offset = (page - 1) * page_size;
        let keyword = opt_str(query, &["keyword", "search"]).map(|s| format!("%{}%", s));
        let status = opt_str(query, &["status"]);

        let mut conds = vec!["project_id = ?".to_string(), "deleted = 0".to_string()];
        if keyword.is_some() {
            conds.push(
                "(subcontractor_name LIKE ? OR COALESCE(legal_person,'') LIKE ? OR COALESCE(authorized_person,'') LIKE ? OR COALESCE(subcontract_content,'') LIKE ?)".to_string(),
            );
        }
        if status.is_some() {
            conds.push("status = ?".to_string());
        }
        let where_sql = conds.join(" AND ");

        let count_sql = format!("SELECT COUNT(*) FROM labor_auth_ledgers WHERE {}", where_sql);
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql).bind(project_id);
        if let Some(ref k) = keyword {
            cq = cq.bind(k).bind(k).bind(k).bind(k);
        }
        if let Some(ref st) = status {
            cq = cq.bind(st);
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let list_sql = format!(
            "SELECT * FROM labor_auth_ledgers WHERE {} ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?",
            where_sql
        );
        let mut lq = sqlx::query(&list_sql).bind(project_id);
        if let Some(ref k) = keyword {
            lq = lq.bind(k).bind(k).bind(k).bind(k);
        }
        if let Some(ref st) = status {
            lq = lq.bind(st);
        }
        let rows = lq
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok((rows.iter().map(row_to_labor).collect(), total))
    }

    pub async fn labor_options(
        &self,
        project_id: &str,
        keyword: Option<&str>,
    ) -> DomainResult<Vec<LaborAuthLedger>> {
        let like = keyword
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{}%", s));
        let rows = if let Some(ref l) = like {
            sqlx::query(
                "SELECT * FROM labor_auth_ledgers WHERE project_id = ? AND deleted = 0 AND status IN ('EDITING','COMPLETED') AND (subcontractor_name LIKE ? OR COALESCE(legal_person,'') LIKE ? OR COALESCE(authorized_person,'') LIKE ?) ORDER BY created_at DESC LIMIT 500",
            )
            .bind(project_id)
            .bind(l)
            .bind(l)
            .bind(l)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
        } else {
            sqlx::query(
                "SELECT * FROM labor_auth_ledgers WHERE project_id = ? AND deleted = 0 AND status IN ('EDITING','COMPLETED') ORDER BY created_at DESC LIMIT 500",
            )
            .bind(project_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
        };
        Ok(rows.iter().map(row_to_labor).collect())
    }

    pub async fn get_labor_ledger(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Option<LaborAuthLedger>> {
        let row = sqlx::query(
            "SELECT * FROM labor_auth_ledgers WHERE id = ? AND project_id = ? AND deleted = 0",
        )
        .bind(id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.as_ref().map(row_to_labor))
    }

    pub async fn create_labor_ledger(
        &self,
        project_id: &str,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<LaborAuthLedger> {
        let sub_name = opt_str(input, &["subcontractorName", "subcontractor_name"])
            .ok_or_else(|| DomainError::BadRequest("分包商名称不能为空".into()))?;
        let sub_id = self
            .resolve_or_create_subcontractor(&sub_name, project_id)
            .await?;
        let id = opt_str(input, &["id"]).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let auth_start = parse_date_ms(input.get("authStartDate"))?;
        let auth_end = parse_date_ms(input.get("authEndDate"))?;
        let now = now_ms();

        sqlx::query(
            r#"INSERT INTO labor_auth_ledgers (
                id, project_id, subcontractor_id, subcontractor_name, subcontract_content, subcontract_id,
                legal_person, authorized_person, authorized_person_id_no, project_name,
                id_card_front, id_card_back, signature_screenshot, signed_auth_file,
                auth_start_date, auth_end_date, status, remark, created_by,
                version, synced, deleted, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'EDITING', ?, ?, 0, 0, 0, ?, ?)"#,
        )
        .bind(&id)
        .bind(project_id)
        .bind(&sub_id)
        .bind(&sub_name)
        .bind(opt_str(input, &["subcontractContent"]))
        .bind(opt_str(input, &["subcontractId"]))
        .bind(opt_str(input, &["legalPerson"]))
        .bind(opt_str(input, &["authorizedPerson"]))
        .bind(opt_str(input, &["authorizedPersonIdNo"]))
        .bind(opt_str(input, &["projectName"]))
        .bind(opt_str(input, &["idCardFront"]))
        .bind(opt_str(input, &["idCardBack"]))
        .bind(opt_str(input, &["signatureScreenshot"]))
        .bind(opt_str(input, &["signedAuthFile"]))
        .bind(auth_start)
        .bind(auth_end)
        .bind(opt_str(input, &["remark"]))
        .bind(user_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_labor_ledger(project_id, &id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建分包授权台账失败".into()))
    }

    pub async fn update_labor_ledger(
        &self,
        project_id: &str,
        id: &str,
        input: &Value,
    ) -> DomainResult<LaborAuthLedger> {
        let existing = self
            .get_labor_ledger(project_id, id)
            .await?
            .ok_or_else(|| DomainError::NotFound("分包授权台账记录不存在".into()))?;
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

        let pick = |k: &str, prev: Option<String>| {
            if input.get(k).is_some() {
                opt_str(input, &[k])
            } else {
                prev
            }
        };

        let (sub_name, sub_id) = if input.get("subcontractorName").is_some() {
            let n = opt_str(input, &["subcontractorName"])
                .ok_or_else(|| DomainError::BadRequest("分包商名称不能为空".into()))?;
            let sid = self.resolve_or_create_subcontractor(&n, project_id).await?;
            (n, Some(sid))
        } else {
            (existing.subcontractor_name, existing.subcontractor_id)
        };

        let auth_start = if input.get("authStartDate").is_some() {
            parse_date_ms(input.get("authStartDate"))?
        } else {
            existing
                .auth_start_date
                .as_deref()
                .and_then(|s| parse_date_ms(Some(&json!(s))).ok().flatten())
        };
        let auth_end = if input.get("authEndDate").is_some() {
            parse_date_ms(input.get("authEndDate"))?
        } else {
            existing
                .auth_end_date
                .as_deref()
                .and_then(|s| parse_date_ms(Some(&json!(s))).ok().flatten())
        };
        let status = match opt_str(input, &["status"]).as_deref() {
            Some("EDITING") => "EDITING".to_string(),
            Some("COMPLETED") => "COMPLETED".to_string(),
            _ => existing.status,
        };
        let now = now_ms();

        let res = sqlx::query(
            r#"UPDATE labor_auth_ledgers SET
                subcontractor_id = ?, subcontractor_name = ?, subcontract_content = ?, subcontract_id = ?,
                legal_person = ?, authorized_person = ?, authorized_person_id_no = ?, project_name = ?,
                id_card_front = ?, id_card_back = ?, signature_screenshot = ?, signed_auth_file = ?,
                auth_start_date = ?, auth_end_date = ?, status = ?, remark = ?,
                version = version + 1, synced = 0, updated_at = ?
               WHERE id = ? AND project_id = ? AND version = ? AND deleted = 0"#,
        )
        .bind(sub_id)
        .bind(sub_name)
        .bind(pick("subcontractContent", existing.subcontract_content))
        .bind(pick("subcontractId", existing.subcontract_id))
        .bind(pick("legalPerson", existing.legal_person))
        .bind(pick("authorizedPerson", existing.authorized_person))
        .bind(pick("authorizedPersonIdNo", existing.authorized_person_id_no))
        .bind(pick("projectName", existing.project_name))
        .bind(pick("idCardFront", existing.id_card_front))
        .bind(pick("idCardBack", existing.id_card_back))
        .bind(pick("signatureScreenshot", existing.signature_screenshot))
        .bind(pick("signedAuthFile", existing.signed_auth_file))
        .bind(auth_start)
        .bind(auth_end)
        .bind(status)
        .bind(pick("remark", existing.remark))
        .bind(now)
        .bind(id)
        .bind(project_id)
        .bind(existing.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被他人修改，请刷新后重试".into()));
        }

        self.get_labor_ledger(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新分包授权台账失败".into()))
    }

    pub async fn export_mark_labor(
        &self,
        project_id: &str,
        user_id: Option<&str>,
        input: &Value,
    ) -> DomainResult<LaborAuthLedger> {
        if let Some(id) = opt_str(input, &["id"]) {
            let existing = self
                .get_labor_ledger(project_id, &id)
                .await?
                .ok_or_else(|| DomainError::NotFound("分包授权台账记录不存在".into()))?;
            let mut patch = input.clone();
            if let Some(obj) = patch.as_object_mut() {
                obj.insert("status".into(), json!("EDITING"));
                obj.insert("version".into(), json!(existing.version));
            }
            return self.update_labor_ledger(project_id, &id, &patch).await;
        }
        let sub_name = opt_str(input, &["subcontractorName"])
            .ok_or_else(|| DomainError::BadRequest("分包商名称不能为空".into()))?;
        let auth_person = opt_str(input, &["authorizedPerson"]);
        let dup_row = sqlx::query(
            "SELECT id, version FROM labor_auth_ledgers WHERE project_id = ? AND subcontractor_name = ? AND COALESCE(authorized_person, '') = COALESCE(?, '') AND deleted = 0 LIMIT 1",
        )
        .bind(project_id)
        .bind(&sub_name)
        .bind(&auth_person)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if let Some(r) = dup_row {
            let eid: String = r.try_get("id").unwrap_or_default();
            let ever: i64 = r.try_get("version").unwrap_or(0);
            let mut patch = input.clone();
            if let Some(obj) = patch.as_object_mut() {
                obj.insert("status".into(), json!("EDITING"));
                obj.insert("version".into(), json!(ever));
            }
            return self.update_labor_ledger(project_id, &eid, &patch).await;
        }
        self.create_labor_ledger(project_id, user_id, input).await
    }

    pub async fn complete_labor(
        &self,
        project_id: &str,
        id: &str,
        input: &Value,
    ) -> DomainResult<LaborAuthLedger> {
        let existing = self
            .get_labor_ledger(project_id, id)
            .await?
            .ok_or_else(|| DomainError::NotFound("分包授权台账记录不存在".into()))?;
        let signed_file = opt_str(input, &["signedAuthFile"])
            .or(existing.signed_auth_file)
            .ok_or_else(|| DomainError::BadRequest("请先上传签字盖章版委托书".into()))?;
        let sig_shot = opt_str(input, &["signatureScreenshot"])
            .or(existing.signature_screenshot)
            .ok_or_else(|| DomainError::BadRequest("请先上传委托书签字部分截图".into()))?;
        if !is_safe_file_url(&signed_file) {
            return Err(DomainError::BadRequest("签字盖章版委托书地址协议不安全".into()));
        }
        if !is_safe_file_url(&sig_shot) {
            return Err(DomainError::BadRequest("签字页截图地址协议不安全".into()));
        }
        let auth_person = opt_str(input, &["authorizedPerson"]).or(existing.authorized_person);
        let auth_id_no = opt_str(input, &["authorizedPersonIdNo"]).or(existing.authorized_person_id_no);
        let sub_content = opt_str(input, &["subcontractContent"]).or(existing.subcontract_content);
        let remark = opt_str(input, &["remark"]).or(existing.remark);
        let now = now_ms();
        sqlx::query(
            "UPDATE labor_auth_ledgers SET signed_auth_file = ?, signature_screenshot = ?, authorized_person = ?, authorized_person_id_no = ?, subcontract_content = ?, remark = ?, status = 'COMPLETED', version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(&signed_file)
        .bind(&sig_shot)
        .bind(&auth_person)
        .bind(&auth_id_no)
        .bind(&sub_content)
        .bind(&remark)
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_labor_ledger(project_id, id)
            .await?
            .ok_or_else(|| DomainError::Internal("完成分包授权台账失败".into()))
    }

    pub async fn delete_labor_ledger(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<bool> {
        let _ = self
            .get_labor_ledger(project_id, id)
            .await?
            .ok_or_else(|| DomainError::NotFound("分包授权台账记录不存在".into()))?;
        let now = now_ms();
        sqlx::query(
            "UPDATE labor_auth_ledgers SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(now)
        .bind(id)
        .bind(project_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    pub async fn export_labor_xlsx(&self, project_id: &str) -> DomainResult<Vec<u8>> {
        let (items, _) = self
            .list_labor_ledgers(project_id, &json!({ "page": 1, "pageSize": 5000 }))
            .await?;
        let headers = [
            "分包商名称",
            "法人代表",
            "授权委托人",
            "材料员身份证号",
            "分包合同内容",
            "项目名称",
            "授权开始日期",
            "授权结束日期",
            "状态",
            "备注",
        ];
        let rows: Vec<Vec<String>> = items
            .into_iter()
            .map(|x| {
                vec![
                    x.subcontractor_name,
                    x.legal_person.unwrap_or_default(),
                    x.authorized_person.unwrap_or_default(),
                    x.authorized_person_id_no.unwrap_or_default(),
                    x.subcontract_content.unwrap_or_default(),
                    x.project_name.unwrap_or_default(),
                    x.auth_start_date.unwrap_or_default(),
                    x.auth_end_date.unwrap_or_default(),
                    x.status,
                    x.remark.unwrap_or_default(),
                ]
            })
            .collect();
        crate::local::ooxml::write_xlsx("分包材料员授权信息表", &headers, &rows)
            .map_err(DomainError::Storage)
    }

    pub fn render_labor_letter_html(row: &Value) -> String {
        let sub_name = row
            .get("subcontractorName")
            .and_then(|v| v.as_str())
            .unwrap_or("-");
        let legal_person = row
            .get("legalPerson")
            .and_then(|v| v.as_str())
            .unwrap_or("-");
        let auth_person = row
            .get("authorizedPerson")
            .and_then(|v| v.as_str())
            .unwrap_or("-");
        let id_no = row
            .get("authorizedPersonIdNo")
            .and_then(|v| v.as_str())
            .unwrap_or("-");
        let proj_name = row
            .get("projectName")
            .and_then(|v| v.as_str())
            .unwrap_or("-");
        let content = row
            .get("subcontractContent")
            .and_then(|v| v.as_str())
            .unwrap_or("按分包合同约定内容执行");
        let start = row
            .get("authStartDate")
            .and_then(|v| v.as_str())
            .unwrap_or("-");
        let end = row
            .get("authEndDate")
            .and_then(|v| v.as_str())
            .unwrap_or("-");

        format!(
            r#"<!DOCTYPE html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>分包材料员授权委托书-{sub}</title>
<style>body{{font-family:"SimSun","Microsoft YaHei",sans-serif;line-height:1.9;padding:36px;color:#111}}h1{{text-align:center;font-size:22px;margin-bottom:24px}}.sig{{margin-top:48px;display:flex;justify-content:space-between}}</style>
</head>
<body>
<div style="text-align:right;font-size:12px;color:#555;margin-bottom:8px;">表号：CCCEC-SW-B40410</div>
<h1>分包材料员授权委托书</h1>
<p>兹委托 <strong>{auth}</strong>（身份证号：{id_no}）作为我单位（<strong>{sub}</strong>，法定代表人：{legal}）在 <strong>{proj}</strong> 的专职材料员，负责工程材料收领及对账工作。</p>
<p>分包施工内容：{content}。</p>
<p>授权期限：{start} 至 {end}。</p>
<div class="sig"><div>委托单位（盖章）：{sub}</div><div>受托人（签字）：{auth}</div></div>
</body></html>"#,
            sub = escape_html(sub_name),
            auth = escape_html(auth_person),
            id_no = escape_html(id_no),
            legal = escape_html(legal_person),
            proj = escape_html(proj_name),
            content = escape_html(content),
            start = escape_html(start),
            end = escape_html(end),
        )
    }

    pub async fn labor_letter_html(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<String> {
        let item = self
            .get_labor_ledger(project_id, id)
            .await?
            .ok_or_else(|| DomainError::NotFound("分包授权台账记录不存在".into()))?;
        let val = serde_json::to_value(item).map_err(|e| DomainError::Internal(e.to_string()))?;
        Ok(Self::render_labor_letter_html(&val))
    }

    pub async fn labor_letter_filename(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<String> {
        let item = self
            .get_labor_ledger(project_id, id)
            .await?
            .ok_or_else(|| DomainError::NotFound("分包授权台账记录不存在".into()))?;
        let today = Utc::now().format("%Y%m%d").to_string();
        let clean_sub: String = item
            .subcontractor_name
            .chars()
            .filter(|c| {
                !c.is_whitespace()
                    && !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>')
            })
            .collect();
        let safe_sub = if clean_sub.is_empty() {
            "分包商"
        } else {
            clean_sub.as_str()
        };
        Ok(format!("分包材料员授权委托书_{}_{}.pdf", safe_sub, today))
    }
}

impl LaborRepo for LocalStore {
    async fn list_labor(
        &self,
        project_id: &str,
        query: &Value,
    ) -> DomainResult<(Vec<LaborAuthLedger>, i64)> {
        self.list_labor_ledgers(project_id, query).await
    }

    async fn get_labor(
        &self,
        project_id: &str,
        id: &str,
    ) -> DomainResult<Option<LaborAuthLedger>> {
        self.get_labor_ledger(project_id, id).await
    }
}
