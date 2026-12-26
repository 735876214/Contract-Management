//! 本地数据字典存取与导入导出。

use super::*;
use crate::local::ooxml::{read_xlsx_or_csv, write_xlsx};
use cms_domain::entities::{DictItem, DictOption, DictType};
use cms_domain::ports::DictRepo;
use serde_json::json;
use std::collections::{HashMap, HashSet};

const DICT_DISABLED_WORDS: &[&str] = &["停用", "0", "禁用", "否", "disabled"];

fn int_field(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(|x| {
        if let Some(n) = x.as_i64() {
            Some(n)
        } else if let Some(f) = x.as_f64() {
            if f.is_finite() { Some(f.trunc() as i64) } else { None }
        } else if let Some(s) = x.as_str() {
            s.trim().parse::<i64>().ok()
        } else {
            None
        }
    })
}

pub(crate) fn row_to_dict_type(r: &SqliteRow) -> DomainResult<DictType> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(DictType {
        id: r.try_get("id").map_err(db_err)?,
        code: r.try_get("code").map_err(db_err)?,
        name: r.try_get("name").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        sort: r.try_get("sort").map_err(db_err)?,
        status: r.try_get("status").map_err(db_err)?,
        is_system: r.try_get::<i64, _>("is_system").map_err(db_err)? != 0,
        scope: r.try_get("scope").map_err(db_err)?,
        item_count: None,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
    })
}

pub(crate) fn row_to_dict_item(r: &SqliteRow) -> DomainResult<DictItem> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(DictItem {
        id: r.try_get("id").map_err(db_err)?,
        type_code: r.try_get("type_code").map_err(db_err)?,
        item_code: r.try_get("item_code").map_err(db_err)?,
        item_name: r.try_get("item_name").map_err(db_err)?,
        sort_order: r.try_get("sort_order").map_err(db_err)?,
        status: r.try_get("status").map_err(db_err)?,
        color: r.try_get("color").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        ext_field1: r.try_get("ext_field1").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
    })
}

struct UsageTarget {
    table: &'static str,
    label: &'static str,
    columns: &'static [&'static str],
}

fn usage_targets(type_code: &str) -> Option<&'static [UsageTarget]> {
    match type_code {
        "contract_type" => Some(&[UsageTarget { table: "contracts", label: "合同", columns: &["type_code"] }]),
        "contract_execution_status" => Some(&[UsageTarget { table: "contracts", label: "合同", columns: &["exec_status"] }]),
        "supplement_agreement_type" => Some(&[UsageTarget { table: "contracts", label: "合同", columns: &["supplement_type_code"] }]),
        "contract_status" => Some(&[UsageTarget { table: "contracts", label: "合同", columns: &["status"] }]),
        "contract_sub_type" => Some(&[UsageTarget { table: "contracts", label: "合同", columns: &["sub_type_code"] }]),
        "asset_status" => Some(&[UsageTarget { table: "daily_reports", label: "日报", columns: &["asset_status"] }]),
        "material_source" => Some(&[UsageTarget { table: "daily_reports", label: "日报", columns: &["source_code"] }]),
        "material_category" => Some(&[
            UsageTarget { table: "daily_reports", label: "日报", columns: &["material_category"] },
            UsageTarget { table: "material_bases", label: "物资基础库", columns: &["category_level1", "category_level2"] },
        ]),
        "material_type" => Some(&[
            UsageTarget { table: "daily_reports", label: "日报", columns: &["material_type"] },
            UsageTarget { table: "material_bases", label: "物资基础库", columns: &["category_level1", "category_level2"] },
        ]),
        "measurement_unit" => Some(&[
            UsageTarget { table: "daily_reports", label: "日报", columns: &["unit"] },
            UsageTarget { table: "material_bases", label: "物资基础库", columns: &["unit"] },
            UsageTarget { table: "contract_materials", label: "合同清单", columns: &["unit"] },
            UsageTarget { table: "receipt_order_details", label: "收领单", columns: &["unit"] },
            UsageTarget { table: "asset_ledgers", label: "资产台账", columns: &["unit"] },
        ]),
        "settlement_type" => Some(&[UsageTarget { table: "settlements", label: "结算单", columns: &["type_code"] }]),
        "settlement_status" => Some(&[UsageTarget { table: "settlements", label: "结算单", columns: &["status_code"] }]),
        "payment_method" => Some(&[
            UsageTarget { table: "contracts", label: "合同", columns: &["payment_method_code"] },
            UsageTarget { table: "payment_records", label: "付款记录", columns: &["method_code"] },
        ]),
        "payment_status" => Some(&[UsageTarget { table: "payment_records", label: "付款记录", columns: &["status_code"] }]),
        "project_status" => Some(&[UsageTarget { table: "projects", label: "项目", columns: &["status"] }]),
        "invoice_type" => Some(&[UsageTarget { table: "invoices", label: "发票", columns: &["type_code"] }]),
        "invoice_status" => Some(&[UsageTarget { table: "invoices", label: "发票", columns: &["status_code"] }]),
        "invoice_review_status" => Some(&[UsageTarget { table: "invoices", label: "发票", columns: &["review_status"] }]),
        "finance_transfer_status" => Some(&[UsageTarget { table: "invoices", label: "发票", columns: &["finance_transfer_status"] }]),
        "goods_category" => Some(&[UsageTarget { table: "invoices", label: "发票", columns: &["goods_category"] }]),
        "procurement_source" => Some(&[UsageTarget { table: "contract_exts", label: "合同扩展", columns: &["procurement_src"] }]),
        "supplier_category" => Some(&[UsageTarget { table: "contract_exts", label: "合同扩展", columns: &["supplier_category"] }]),
        "is_direct_purchase" => Some(&[UsageTarget { table: "contract_exts", label: "合同扩展", columns: &["is_direct_purchase"] }]),
        "yes_no" => Some(&[
            UsageTarget { table: "contracts", label: "合同", columns: &["is_framework", "is_supplement"] },
            UsageTarget { table: "daily_reports", label: "日报", columns: &["is_asset", "is_safety_material", "is_weighed", "is_proxy"] },
            UsageTarget { table: "settlement_ledgers", label: "结算台账", columns: &["is_on_account"] },
        ]),
        "contract_template_category" => Some(&[UsageTarget { table: "contract_templates", label: "合同模板", columns: &["category_code"] }]),
        "doc_template_category" => Some(&[UsageTarget { table: "contract_templates", label: "单据模板", columns: &["category_code"] }]),
        "final_settlement_status" => Some(&[UsageTarget { table: "final_settlements", label: "总结算单", columns: &["status_code"] }]),
        "project_member_role" => Some(&[UsageTarget { table: "project_members", label: "项目成员", columns: &["role_code"] }]),
        "bidder_status" => Some(&[UsageTarget { table: "procurement_bidders", label: "投标单位", columns: &["status"] }]),
        _ => None,
    }
}

impl LocalStore {
    pub(crate) async fn table_columns(&self, table: &str) -> DomainResult<HashSet<String>> {
        let sql = format!("PRAGMA table_info({})", table);
        let rows = sqlx::query(&sql).fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .filter_map(|r| r.try_get::<String, _>("name").ok())
            .collect())
    }

    pub async fn check_dict_item_usage(
        &self,
        type_code: &str,
        item_code: &str,
        item_name: Option<&str>,
    ) -> DomainResult<(i64, Vec<String>)> {
        let Some(targets) = usage_targets(type_code) else {
            return Ok((0, vec![]));
        };
        let mut values: Vec<String> = Vec::new();
        if !item_code.is_empty() {
            values.push(item_code.to_string());
        }
        if let Some(n) = item_name.filter(|s| !s.is_empty()) {
            if !values.iter().any(|v| v == n) {
                values.push(n.to_string());
            }
        }
        if values.is_empty() {
            return Ok((0, vec![]));
        }

        let mut total_count = 0i64;
        let mut tables = Vec::new();
        for t in targets {
            let cols = self.table_columns(t.table).await?;
            if cols.is_empty() {
                continue;
            }
            let valid_cols: Vec<&str> = t
                .columns
                .iter()
                .copied()
                .filter(|c| cols.contains(*c))
                .collect();
            if valid_cols.is_empty() {
                continue;
            }
            let mut qb: QueryBuilder<'_, Sqlite> =
                QueryBuilder::new(format!("SELECT COUNT(*) FROM {} WHERE ", t.table));
            if cols.contains("deleted") {
                qb.push("deleted = 0 AND ");
            }
            qb.push("(");
            let mut first = true;
            for col in valid_cols {
                for val in &values {
                    if !first {
                        qb.push(" OR ");
                    }
                    first = false;
                    qb.push(col);
                    qb.push(" = ");
                    qb.push_bind(val.clone());
                }
            }
            qb.push(")");
            let c: i64 = qb
                .build_query_scalar()
                .fetch_one(&self.pool)
                .await
                .map_err(db_err)?;
            if c > 0 {
                total_count += c;
                tables.push(format!("{}({})", t.label, c));
            }
        }
        Ok((total_count, tables))
    }

    pub async fn check_dict_type_usage(&self, type_code: &str) -> DomainResult<i64> {
        let items = self.list_dict_items(Some(type_code), None, None).await?;
        let mut total = 0i64;
        for item in items {
            let (c, _) = self
                .check_dict_item_usage(type_code, &item.item_code, Some(&item.item_name))
                .await?;
            total += c;
        }
        Ok(total)
    }

    pub async fn list_dict_types(
        &self,
        keyword: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<DictType>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM dict_types WHERE deleted = 0");
        push_dict_type_filters(&mut cq, keyword, status);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, code, name, remark, sort, status, is_system, scope, version, created_at, updated_at FROM dict_types WHERE deleted = 0",
        );
        push_dict_type_filters(&mut q, keyword, status);
        q.push(" ORDER BY sort ASC, created_at ASC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;

        let count_rows = sqlx::query(
            "SELECT type_code, COUNT(*) as cnt FROM dict_items WHERE deleted = 0 GROUP BY type_code",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut count_map: HashMap<String, i64> = HashMap::new();
        for r in count_rows {
            if let (Ok(tc), Ok(cnt)) = (r.try_get::<String, _>("type_code"), r.try_get::<i64, _>("cnt")) {
                count_map.insert(tc, cnt);
            }
        }

        let mut list = Vec::with_capacity(rows.len());
        for r in &rows {
            let mut dt = row_to_dict_type(r)?;
            dt.item_count = Some(*count_map.get(&dt.code).unwrap_or(&0));
            list.push(dt);
        }
        Ok((list, total))
    }

    pub async fn get_dict_type_by_id(&self, id: &str) -> DomainResult<Option<DictType>> {
        let row = sqlx::query(
            "SELECT id, code, name, remark, sort, status, is_system, scope, version, created_at, updated_at FROM dict_types WHERE id = ? AND deleted = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_dict_type).transpose()
    }

    pub async fn get_dict_type_by_code(&self, code: &str) -> DomainResult<Option<DictType>> {
        let row = sqlx::query(
            "SELECT id, code, name, remark, sort, status, is_system, scope, version, created_at, updated_at FROM dict_types WHERE code = ? AND deleted = 0",
        )
        .bind(code)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_dict_type).transpose()
    }

    pub async fn create_dict_type(&self, input: &Value) -> DomainResult<DictType> {
        let code = str_field(input, "code")
            .ok_or_else(|| DomainError::BadRequest("字典类型编码不能为空".into()))?;
        let name = str_field(input, "name")
            .ok_or_else(|| DomainError::BadRequest("字典类型名称不能为空".into()))?;
        if self.get_dict_type_by_code(&code).await?.is_some() {
            return Err(DomainError::BadRequest("字典类型编码已存在".into()));
        }
        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let sort = int_field(input, "sort").unwrap_or(0);
        let status = int_field(input, "status").unwrap_or(1);
        let scope = str_field(input, "scope").unwrap_or_else(|| "GLOBAL".into());
        sqlx::query(
            "INSERT INTO dict_types (id, code, name, remark, sort, status, is_system, scope, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, 0, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&code)
        .bind(&name)
        .bind(opt_str(input, "remark"))
        .bind(sort)
        .bind(status)
        .bind(&scope)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_dict_type_by_id(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建字典类型后读取失败".into()))
    }

    pub async fn update_dict_type(&self, id: &str, input: &Value) -> DomainResult<DictType> {
        let existing = self
            .get_dict_type_by_id(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("字典类型不存在".into()))?;
        let new_code = str_field(input, "code").unwrap_or_else(|| existing.code.clone());
        let renaming = new_code != existing.code;
        if renaming {
            let dup: Option<String> = sqlx::query_scalar(
                "SELECT id FROM dict_types WHERE code = ? AND id <> ? AND deleted = 0 LIMIT 1",
            )
            .bind(&new_code)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if dup.is_some() {
                return Err(DomainError::BadRequest("字典类型编码已存在".into()));
            }
        }
        let name = str_field(input, "name").unwrap_or(existing.name);
        let remark = if input.get("remark").is_some() {
            opt_str(input, "remark")
        } else {
            existing.remark
        };
        let sort = int_field(input, "sort").unwrap_or(existing.sort);
        let status = int_field(input, "status").unwrap_or(existing.status);
        let scope = str_field(input, "scope").unwrap_or(existing.scope);
        let now = now_ms();

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        if renaming {
            sqlx::query(
                "UPDATE dict_items SET type_code = ?, version = version + 1, synced = 0, updated_at = ? WHERE type_code = ? AND deleted = 0",
            )
            .bind(&new_code)
            .bind(now)
            .bind(&existing.code)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        sqlx::query(
            "UPDATE dict_types SET code = ?, name = ?, remark = ?, sort = ?, status = ?, scope = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(&new_code)
        .bind(&name)
        .bind(&remark)
        .bind(sort)
        .bind(status)
        .bind(&scope)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;

        self.get_dict_type_by_id(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新字典类型后读取失败".into()))
    }

    pub async fn remove_dict_type(&self, id: &str) -> DomainResult<bool> {
        let existing = self
            .get_dict_type_by_id(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("字典类型不存在".into()))?;
        let usage_count = self.check_dict_type_usage(&existing.code).await?;
        if usage_count > 0 {
            return Err(DomainError::BadRequest(format!(
                "该字典类型已被业务数据引用（{} 处），不可删除",
                usage_count
            )));
        }
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "UPDATE dict_items SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE type_code = ? AND deleted = 0",
        )
        .bind(now)
        .bind(&existing.code)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "UPDATE dict_types SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    pub async fn list_dict_items(
        &self,
        type_code: Option<&str>,
        keyword: Option<&str>,
        status: Option<i64>,
    ) -> DomainResult<Vec<DictItem>> {
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, type_code, item_code, item_name, sort_order, status, color, remark, ext_field1, version, created_at, updated_at FROM dict_items WHERE deleted = 0",
        );
        if let Some(tc) = type_code.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push(" AND type_code = ");
            q.push_bind(tc.to_string());
        }
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            q.push(" AND (item_name LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(" OR item_code LIKE ");
            q.push_bind(format!("%{}%", kw));
            q.push(")");
        }
        if let Some(st) = status {
            q.push(" AND status = ");
            q.push_bind(st);
        }
        q.push(" ORDER BY sort_order ASC, created_at ASC");
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        rows.iter().map(row_to_dict_item).collect()
    }

    pub async fn dict_options(
        &self,
        type_code: &str,
        ext_value: Option<&str>,
    ) -> DomainResult<Vec<DictOption>> {
        let items = self.list_dict_items(Some(type_code), None, Some(1)).await?;
        let ev = ext_value.map(|s| s.trim()).filter(|s| !s.is_empty());
        Ok(items
            .into_iter()
            .filter(|i| match ev {
                Some(v) => i
                    .ext_field1
                    .as_deref()
                    .map(|f| f.is_empty() || f == v)
                    .unwrap_or(true),
                None => true,
            })
            .map(|i| DictOption {
                value: i.item_code,
                label: i.item_name,
                color: i.color,
                ext_field1: i.ext_field1,
            })
            .collect())
    }

    pub async fn get_dict_item_by_id(&self, id: &str) -> DomainResult<Option<DictItem>> {
        let row = sqlx::query(
            "SELECT id, type_code, item_code, item_name, sort_order, status, color, remark, ext_field1, version, created_at, updated_at FROM dict_items WHERE id = ? AND deleted = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_dict_item).transpose()
    }

    pub async fn create_dict_item(&self, input: &Value) -> DomainResult<DictItem> {
        let type_code = str_field(input, "typeCode")
            .ok_or_else(|| DomainError::BadRequest("字典类型、编码与名称不能为空".into()))?;
        let item_code = str_field(input, "itemCode")
            .ok_or_else(|| DomainError::BadRequest("字典类型、编码与名称不能为空".into()))?;
        let item_name = str_field(input, "itemName")
            .ok_or_else(|| DomainError::BadRequest("字典类型、编码与名称不能为空".into()))?;

        let dup: Option<String> = sqlx::query_scalar(
            "SELECT id FROM dict_items WHERE type_code = ? AND item_code = ? AND deleted = 0 LIMIT 1",
        )
        .bind(&type_code)
        .bind(&item_code)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if dup.is_some() {
            return Err(DomainError::BadRequest("同一字典类型下字典项编码已存在".into()));
        }

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let sort_order = int_field(input, "sortOrder").unwrap_or(0);
        let status = int_field(input, "status").unwrap_or(1);
        sqlx::query(
            "INSERT INTO dict_items (id, type_code, item_code, item_name, sort_order, status, color, remark, ext_field1, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&type_code)
        .bind(&item_code)
        .bind(&item_name)
        .bind(sort_order)
        .bind(status)
        .bind(opt_str(input, "color"))
        .bind(opt_str(input, "remark"))
        .bind(opt_str(input, "extField1"))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_dict_item_by_id(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建字典项后读取失败".into()))
    }

    pub async fn update_dict_item(&self, id: &str, input: &Value) -> DomainResult<DictItem> {
        let existing = self
            .get_dict_item_by_id(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("字典项不存在".into()))?;
        let new_status = int_field(input, "status").unwrap_or(existing.status);
        if existing.status == 1 && new_status == 0 {
            let (cnt, tables) = self
                .check_dict_item_usage(&existing.type_code, &existing.item_code, Some(&existing.item_name))
                .await?;
            if cnt > 0 {
                return Err(DomainError::BadRequest(format!(
                    "该选项已被使用（{} 处，{}），停用后历史数据将无法编辑；请先确认或改用新选项后再停用",
                    cnt,
                    tables.join("、")
                )));
            }
        }
        let item_name = str_field(input, "itemName").unwrap_or(existing.item_name);
        let sort_order = int_field(input, "sortOrder").unwrap_or(existing.sort_order);
        let color = if input.get("color").is_some() {
            opt_str(input, "color")
        } else {
            existing.color
        };
        let remark = if input.get("remark").is_some() {
            opt_str(input, "remark")
        } else {
            existing.remark
        };
        let ext_field1 = if input.get("extField1").is_some() {
            opt_str(input, "extField1")
        } else {
            existing.ext_field1
        };
        let now = now_ms();
        sqlx::query(
            "UPDATE dict_items SET item_name = ?, sort_order = ?, status = ?, color = ?, remark = ?, ext_field1 = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(&item_name)
        .bind(sort_order)
        .bind(new_status)
        .bind(&color)
        .bind(&remark)
        .bind(&ext_field1)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_dict_item_by_id(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新字典项后读取失败".into()))
    }

    pub async fn toggle_dict_item(&self, id: &str) -> DomainResult<DictItem> {
        let existing = self
            .get_dict_item_by_id(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("字典项不存在".into()))?;
        if existing.status == 1 {
            let (cnt, tables) = self
                .check_dict_item_usage(&existing.type_code, &existing.item_code, Some(&existing.item_name))
                .await?;
            if cnt > 0 {
                return Err(DomainError::BadRequest(format!(
                    "该选项已被使用（{} 处，{}），停用后历史数据将无法编辑；请先确认或改用新选项后再停用",
                    cnt,
                    tables.join("、")
                )));
            }
        }
        let next_status = if existing.status == 1 { 0 } else { 1 };
        let now = now_ms();
        sqlx::query(
            "UPDATE dict_items SET status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(next_status)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_dict_item_by_id(id)
            .await?
            .ok_or_else(|| DomainError::Internal("切换字典项状态后读取失败".into()))
    }

    pub async fn remove_dict_item(&self, id: &str) -> DomainResult<bool> {
        let existing = self
            .get_dict_item_by_id(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("字典项不存在".into()))?;
        if usage_targets(&existing.type_code).is_none() {
            return Err(DomainError::BadRequest(format!(
                "字典类型「{}」的引用检查尚未登记，为防止删掉历史数据正在用的选项，不允许删除；请改用「停用」",
                existing.type_code
            )));
        }
        let (cnt, tables) = self
            .check_dict_item_usage(&existing.type_code, &existing.item_code, Some(&existing.item_name))
            .await?;
        if cnt > 0 {
            return Err(DomainError::BadRequest(format!(
                "该选项已被使用（{} 处，{}），不可删除，仅可停用",
                cnt,
                tables.join("、")
            )));
        }
        let now = now_ms();
        sqlx::query(
            "UPDATE dict_items SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    pub async fn sort_dict_items(&self, type_code: &str, ids: &[String]) -> DomainResult<bool> {
        let tc = type_code.trim();
        if tc.is_empty() || ids.is_empty() {
            return Err(DomainError::BadRequest("缺少 typeCode 或 ids".into()));
        }
        let uniq_vec: Vec<&str> = ids.iter().map(|s| s.as_str()).collect::<HashSet<_>>().into_iter().collect();
        let mut owned: i64 = 0;
        for chunk in uniq_vec.chunks(500) {
            let mut qb: QueryBuilder<'_, Sqlite> =
                QueryBuilder::new("SELECT COUNT(*) FROM dict_items WHERE deleted = 0 AND type_code = ");
            qb.push_bind(tc.to_string());
            qb.push(" AND id IN (");
            for (idx, id) in chunk.iter().enumerate() {
                if idx > 0 {
                    qb.push(", ");
                }
                qb.push_bind((*id).to_string());
            }
            qb.push(")");
            owned += qb
                .build_query_scalar::<i64>()
                .fetch_one(&self.pool)
                .await
                .map_err(db_err)?;
        }
        if owned as usize != uniq_vec.len() {
            return Err(DomainError::BadRequest("ids 中有不属于该字典类型的项".into()));
        }

        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for (idx, id) in ids.iter().enumerate() {
            sqlx::query(
                "UPDATE dict_items SET sort_order = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
            )
            .bind(idx as i64)
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    pub async fn export_dict_items(&self, type_code: &str) -> DomainResult<Vec<u8>> {
        let dt = self.get_dict_type_by_code(type_code).await?;
        let sheet = dt.as_ref().map(|d| d.name.as_str()).unwrap_or(type_code);
        let items = self.list_dict_items(Some(type_code), None, None).await?;
        let headers = ["字典项编码", "字典项名称", "排序号", "状态", "颜色", "扩展字段1", "备注"];
        let rows: Vec<Vec<String>> = items
            .into_iter()
            .map(|i| {
                vec![
                    i.item_code,
                    i.item_name,
                    i.sort_order.to_string(),
                    if i.status == 1 { "启用".into() } else { "停用".into() },
                    i.color.unwrap_or_default(),
                    i.ext_field1.unwrap_or_default(),
                    i.remark.unwrap_or_default(),
                ]
            })
            .collect();
        write_xlsx(sheet, &headers, &rows).map_err(DomainError::Internal)
    }

    pub async fn import_dict_items(
        &self,
        type_code: &str,
        bytes: &[u8],
        file_name: &str,
        validate_only: bool,
    ) -> DomainResult<Value> {
        if self.get_dict_type_by_code(type_code).await?.is_none() {
            return Err(DomainError::NotFound(format!("字典类型 {} 不存在", type_code)));
        }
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
            .position(|r| {
                let norm: Vec<String> = r.iter().map(|c| c.trim().trim_start_matches('*').to_string()).collect();
                norm.iter().any(|h| h == "字典项编码") && norm.iter().any(|h| h == "字典项名称")
            })
            .unwrap_or(0);
        let headers: Vec<String> = matrix[header_idx]
            .iter()
            .map(|h| h.trim().trim_start_matches('*').to_string())
            .collect();
        let data_rows = &matrix[header_idx + 1..];

        struct Plan {
            item_code: String,
            item_name: String,
            sort_order: i64,
            status: i64,
            color: Option<String>,
            ext_field1: Option<String>,
            remark: Option<String>,
        }

        let mut plans = Vec::new();
        let mut errors = Vec::new();
        let mut seen = HashSet::new();

        for (i, row) in data_rows.iter().enumerate() {
            let row_no = header_idx + 2 + i;
            let mut map = HashMap::new();
            for (c_idx, h) in headers.iter().enumerate() {
                if !h.is_empty() {
                    map.insert(h.as_str(), row.get(c_idx).map(|s| s.trim()).unwrap_or(""));
                }
            }
            let item_code = map.get("字典项编码").copied().unwrap_or("").trim().to_string();
            let item_name = map.get("字典项名称").copied().unwrap_or("").trim().to_string();
            if item_code.is_empty() || item_name.is_empty() {
                continue;
            }
            if !seen.insert(item_code.clone()) {
                errors.push(json!({
                    "row": row_no,
                    "field": "字典项编码",
                    "message": format!("字典项编码「{}」在本次导入中重复", item_code),
                }));
                continue;
            }
            let sort_order = map
                .get("排序号")
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|f| f.is_finite())
                .map(|f| f.trunc() as i64)
                .unwrap_or(0);
            let status_txt = map.get("状态").copied().unwrap_or("").trim().to_ascii_lowercase();
            let status = if DICT_DISABLED_WORDS.iter().any(|w| *w == status_txt) {
                0
            } else {
                1
            };
            let opt = |k: &str| {
                map.get(k)
                    .copied()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            };
            plans.push(Plan {
                item_code,
                item_name,
                sort_order,
                status,
                color: opt("颜色"),
                ext_field1: opt("扩展字段1"),
                remark: opt("备注"),
            });
        }

        let total = data_rows.len();
        if validate_only {
            return Ok(json!({
                "total": total,
                "created": 0,
                "updated": 0,
                "errors": errors,
                "valid": errors.is_empty(),
            }));
        }
        if !errors.is_empty() {
            return Ok(json!({
                "total": total,
                "created": 0,
                "updated": 0,
                "errors": errors,
            }));
        }

        let mut created = 0i64;
        let mut updated = 0i64;
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for p in plans {
            let exist: Option<String> = sqlx::query_scalar(
                "SELECT id FROM dict_items WHERE type_code = ? AND item_code = ? AND deleted = 0 LIMIT 1",
            )
            .bind(type_code)
            .bind(&p.item_code)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
            if let Some(eid) = exist {
                sqlx::query(
                    "UPDATE dict_items SET item_name = ?, sort_order = ?, status = ?, color = ?, ext_field1 = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(&p.item_name)
                .bind(p.sort_order)
                .bind(p.status)
                .bind(&p.color)
                .bind(&p.ext_field1)
                .bind(&p.remark)
                .bind(now)
                .bind(&eid)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                updated += 1;
            } else {
                sqlx::query(
                    "INSERT INTO dict_items (id, type_code, item_code, item_name, sort_order, status, color, remark, ext_field1, version, synced, deleted, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
                )
                .bind(Uuid::new_v4().simple().to_string())
                .bind(type_code)
                .bind(&p.item_code)
                .bind(&p.item_name)
                .bind(p.sort_order)
                .bind(p.status)
                .bind(&p.color)
                .bind(&p.remark)
                .bind(&p.ext_field1)
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                created += 1;
            }
        }
        tx.commit().await.map_err(db_err)?;

        Ok(json!({
            "total": total,
            "created": created,
            "updated": updated,
            "errors": [],
        }))
    }
}

impl DictRepo for LocalStore {
    async fn list_types(
        &self,
        keyword: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<DictType>, i64)> {
        self.list_dict_types(keyword, status, page, page_size).await
    }

    async fn create_type(&self, input: &Value) -> DomainResult<DictType> {
        self.create_dict_type(input).await
    }

    async fn update_type(&self, id: &str, input: &Value) -> DomainResult<DictType> {
        self.update_dict_type(id, input).await
    }

    async fn remove_type(&self, id: &str) -> DomainResult<bool> {
        self.remove_dict_type(id).await
    }

    async fn list_items(
        &self,
        type_code: Option<&str>,
        keyword: Option<&str>,
        status: Option<i64>,
    ) -> DomainResult<Vec<DictItem>> {
        self.list_dict_items(type_code, keyword, status).await
    }

    async fn options(
        &self,
        type_code: &str,
        ext_value: Option<&str>,
    ) -> DomainResult<Vec<DictOption>> {
        self.dict_options(type_code, ext_value).await
    }

    async fn create_item(&self, input: &Value) -> DomainResult<DictItem> {
        self.create_dict_item(input).await
    }

    async fn update_item(&self, id: &str, input: &Value) -> DomainResult<DictItem> {
        self.update_dict_item(id, input).await
    }

    async fn remove_item(&self, id: &str) -> DomainResult<bool> {
        self.remove_dict_item(id).await
    }

    async fn toggle_item(&self, id: &str) -> DomainResult<DictItem> {
        self.toggle_dict_item(id).await
    }

    async fn sort_items(&self, type_code: &str, ids: &[String]) -> DomainResult<bool> {
        self.sort_dict_items(type_code, ids).await
    }
}

fn push_dict_type_filters(
    q: &mut QueryBuilder<'_, Sqlite>,
    keyword: Option<&str>,
    status: Option<i64>,
) {
    if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND (code LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(" OR name LIKE ");
        q.push_bind(format!("%{}%", kw));
        q.push(")");
    }
    if let Some(st) = status {
        q.push(" AND status = ");
        q.push_bind(st);
    }
}
