//! 本地物资基础库与合同物资清单存取。

use super::*;
use crate::local::ooxml::{read_xlsx_or_csv, write_xlsx};
use cms_domain::entities::{ContractMaterial, MaterialBase};
use cms_domain::ports::MaterialRepo;
use serde_json::json;
use std::collections::{HashMap, HashSet};

fn bool_from_row(r: &SqliteRow, col: &str) -> DomainResult<bool> {
    Ok(r.try_get::<i64, _>(col).map_err(db_err)? != 0)
}

pub(crate) fn row_to_material_base(r: &SqliteRow) -> DomainResult<MaterialBase> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(MaterialBase {
        id: r.try_get("id").map_err(db_err)?,
        name: r.try_get("name").map_err(db_err)?,
        spec: r.try_get("spec").map_err(db_err)?,
        category_level1: r.try_get("category_level1").map_err(db_err)?,
        category_level2: r.try_get("category_level2").map_err(db_err)?,
        mdm_code: r.try_get("mdm_code").map_err(db_err)?,
        dsc_code: r.try_get("dsc_code").map_err(db_err)?,
        unit: r.try_get("unit").map_err(db_err)?,
        is_asset: bool_from_row(r, "is_asset")?,
        is_safety_material: bool_from_row(r, "is_safety_material")?,
        status: r.try_get("status").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        ref_count: None,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
    })
}

pub(crate) fn row_to_contract_material(
    r: &SqliteRow,
    material_base: Option<MaterialBase>,
) -> DomainResult<ContractMaterial> {
    let created: i64 = r.try_get("created_at").map_err(db_err)?;
    let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok(ContractMaterial {
        id: r.try_get("id").map_err(db_err)?,
        contract_id: r.try_get("contract_id").map_err(db_err)?,
        material_base_id: r.try_get("material_base_id").map_err(db_err)?,
        unit: r.try_get("unit").map_err(db_err)?,
        qty: r.try_get("qty").map_err(db_err)?,
        price_before_tax: r.try_get("price_before_tax").map_err(db_err)?,
        tax_rate_pct: r.try_get("tax_rate_pct").map_err(db_err)?,
        price_with_tax: r.try_get("price_with_tax").map_err(db_err)?,
        total_with_tax: r.try_get("total_with_tax").map_err(db_err)?,
        remark: r.try_get("remark").map_err(db_err)?,
        income_price: r.try_get("income_price").map_err(db_err)?,
        income_total: r.try_get("income_total").map_err(db_err)?,
        std_price: r.try_get("std_price").map_err(db_err)?,
        std_total: r.try_get("std_total").map_err(db_err)?,
        sort_order: r.try_get("sort_order").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
        created_at: fmt_ms(created),
        updated_at: fmt_ms(updated),
        material_base,
    })
}

fn json_num(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    if val.is_null() {
        return None;
    }
    if let Some(n) = val.as_f64() {
        return if n.is_finite() { Some(n) } else { None };
    }
    if let Some(s) = val.as_str() {
        return cms_calc::calc_num(s.trim());
    }
    None
}

fn json_bool(v: Option<&Value>, label: &str, default_if_missing: Option<bool>) -> DomainResult<bool> {
    match v {
        None | Some(Value::Null) => match default_if_missing {
            Some(d) => Ok(d),
            None => Err(DomainError::BadRequest(format!("{}为必填项", label))),
        },
        Some(Value::Bool(b)) => Ok(*b),
        Some(Value::Number(n)) => match n.as_i64() {
            Some(1) => Ok(true),
            Some(0) => Ok(false),
            _ => Err(DomainError::BadRequest(format!("{}仅支持填写「是」或「否」", label))),
        },
        Some(Value::String(s)) => match s.trim() {
            "1" | "true" | "TRUE" | "True" | "Y" | "y" | "是" => Ok(true),
            "0" | "false" | "FALSE" | "False" | "N" | "n" | "否" => Ok(false),
            "" => match default_if_missing {
                Some(d) => Ok(d),
                None => Err(DomainError::BadRequest(format!("{}为必填项", label))),
            },
            _ => Err(DomainError::BadRequest(format!("{}仅支持填写「是」或「否」", label))),
        },
        _ => Err(DomainError::BadRequest(format!("{}为必填项", label))),
    }
}

fn csv_escape_cell(v: &str) -> String {
    let is_plain_num = !v.is_empty()
        && v.chars().enumerate().all(|(i, c)| {
            c.is_ascii_digit() || (i == 0 && (c == '+' || c == '-')) || c == '.'
        });
    let guarded = if !is_plain_num
        && v.starts_with(|c: char| matches!(c, '=' | '+' | '-' | '@' | '\t' | '\r'))
    {
        format!("'{}", v)
    } else {
        v.to_string()
    };
    if guarded.contains(['"', ',', '\n', '\r']) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

pub fn compute_contract_material_amounts(
    qty: Option<f64>,
    price_before_tax: Option<f64>,
    tax_rate_pct: Option<f64>,
) -> (Option<f64>, Option<f64>) {
    let price_with_tax = match price_before_tax {
        Some(p) => {
            let tax = tax_rate_pct.unwrap_or(0.0);
            cms_calc::calc_calc_price_with_tax(&p.to_string(), &tax.to_string(), 4)
        }
        None => None,
    };
    let total_with_tax = match (price_with_tax, qty) {
        (Some(pwt), Some(q)) => cms_calc::calc_calc_total_with_tax(&pwt.to_string(), &q.to_string(), 4),
        _ => None,
    };
    (price_with_tax, total_with_tax)
}

impl LocalStore {
    async fn resolve_unit(&self, raw: &str) -> DomainResult<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(DomainError::BadRequest("计量单位不能为空".into()));
        }
        let items = self.list_dict_items(Some("measurement_unit"), None, Some(1)).await?;
        let hit = items
            .into_iter()
            .find(|u| u.item_name == trimmed || u.item_code == trimmed);
        match hit {
            Some(u) => Ok(u.item_name),
            None => Err(DomainError::BadRequest(format!(
                "计量单位不在字典范围内，请先在字典管理中添加（当前值：「{}」）",
                trimmed
            ))),
        }
    }

    async fn resolve_categories(
        &self,
        l1_raw: Option<&str>,
        l2_raw: Option<&str>,
    ) -> DomainResult<(Option<String>, Option<String>)> {
        let l1_text = l1_raw.map(|s| s.trim()).unwrap_or("");
        let l2_text = l2_raw.map(|s| s.trim()).unwrap_or("");
        if l1_text.is_empty() && l2_text.is_empty() {
            return Ok((None, None));
        }
        let l1s = self.list_dict_items(Some("material_category"), None, Some(1)).await?;
        let l2s = self.list_dict_items(Some("material_type"), None, Some(1)).await?;

        let mut l1 = None;
        if !l1_text.is_empty() {
            l1 = l1s
                .iter()
                .find(|i| i.item_name == l1_text || i.item_code == l1_text)
                .cloned();
            if l1.is_none() {
                return Err(DomainError::BadRequest(format!(
                    "一级分类不在字典范围内（当前值：「{}」），请先在字典管理中选择规范分类",
                    l1_text
                )));
            }
        }
        let mut l2 = None;
        if !l2_text.is_empty() {
            let candidates: Vec<_> = l2s
                .iter()
                .filter(|i| i.item_name == l2_text || i.item_code == l2_text)
                .cloned()
                .collect();
            if candidates.is_empty() {
                return Err(DomainError::BadRequest(format!(
                    "二级分类不在字典范围内（当前值：「{}」），请先在字典管理中选择规范分类",
                    l2_text
                )));
            }
            if let Some(ref p1) = l1 {
                l2 = candidates
                    .iter()
                    .find(|i| i.ext_field1.as_deref() == Some(p1.item_code.as_str()))
                    .cloned();
                if l2.is_none() {
                    return Err(DomainError::BadRequest(format!(
                        "二级分类「{}」不属于一级分类「{}」",
                        l2_text, p1.item_name
                    )));
                }
            } else {
                let parents: HashSet<&str> = candidates
                    .iter()
                    .filter_map(|i| i.ext_field1.as_deref())
                    .filter(|s| !s.is_empty())
                    .collect();
                if parents.len() > 1 {
                    return Err(DomainError::BadRequest(format!(
                        "二级分类「{}」存在多个一级分类，请先选择一级分类",
                        l2_text
                    )));
                }
                l2 = Some(candidates[0].clone());
            }
            let picked_l2 = l2.as_ref().unwrap();
            let parent = l1s
                .iter()
                .find(|i| Some(i.item_code.as_str()) == picked_l2.ext_field1.as_deref())
                .cloned();
            if parent.is_none() {
                return Err(DomainError::BadRequest(format!(
                    "二级分类「{}」未绑定一级分类，请在字典管理中维护关联",
                    picked_l2.item_name
                )));
            }
            l1 = parent;
        }
        Ok((l1.map(|i| i.item_name), l2.map(|i| i.item_name)))
    }

    pub async fn list_material_bases(
        &self,
        keyword: Option<&str>,
        category_level1: Option<&str>,
        category_level2: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<MaterialBase>, i64)> {
        let mut cq: QueryBuilder<'_, Sqlite> =
            QueryBuilder::new("SELECT COUNT(*) FROM material_bases WHERE deleted = 0");
        push_material_base_filters(&mut cq, keyword, category_level1, category_level2, status);
        let total: i64 = cq
            .build_query_scalar()
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, name, spec, category_level1, category_level2, mdm_code, dsc_code, unit, is_asset, is_safety_material, status, remark, version, created_at, updated_at FROM material_bases WHERE deleted = 0",
        );
        push_material_base_filters(&mut q, keyword, category_level1, category_level2, status);
        q.push(" ORDER BY created_at DESC, id DESC LIMIT ");
        q.push_bind(page_size as i64);
        q.push(" OFFSET ");
        q.push_bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;

        let mut list = Vec::with_capacity(rows.len());
        let mut ids = Vec::with_capacity(rows.len());
        for r in &rows {
            let b = row_to_material_base(r)?;
            ids.push(b.id.clone());
            list.push(b);
        }

        if !ids.is_empty() {
            let mut ref_map: HashMap<String, i64> = HashMap::new();
            for chunk in ids.chunks(500) {
                let mut rqb: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                    "SELECT material_base_id, COUNT(*) as cnt FROM contract_materials WHERE deleted = 0 AND material_base_id IN (",
                );
                for (idx, id) in chunk.iter().enumerate() {
                    if idx > 0 {
                        rqb.push(", ");
                    }
                    rqb.push_bind(id.clone());
                }
                rqb.push(") GROUP BY material_base_id");
                let ref_rows = rqb.build().fetch_all(&self.pool).await.map_err(db_err)?;
                for rr in ref_rows {
                    if let (Ok(mid), Ok(cnt)) = (
                        rr.try_get::<String, _>("material_base_id"),
                        rr.try_get::<i64, _>("cnt"),
                    ) {
                        *ref_map.entry(mid).or_insert(0) += cnt;
                    }
                }
            }
            for item in &mut list {
                item.ref_count = Some(*ref_map.get(&item.id).unwrap_or(&0));
            }
        }
        Ok((list, total))
    }

    pub async fn material_base_options(&self, keyword: Option<&str>) -> DomainResult<Vec<MaterialBase>> {
        let mut q: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT id, name, spec, category_level1, category_level2, mdm_code, dsc_code, unit, is_asset, is_safety_material, status, remark, version, created_at, updated_at FROM material_bases WHERE deleted = 0 AND status = 1",
        );
        push_material_base_filters(&mut q, keyword, None, None, None);
        q.push(" ORDER BY created_at DESC, id DESC LIMIT 500");
        let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
        rows.iter().map(row_to_material_base).collect()
    }

    pub async fn get_material_base(&self, id: &str) -> DomainResult<Option<MaterialBase>> {
        let row = sqlx::query(
            "SELECT id, name, spec, category_level1, category_level2, mdm_code, dsc_code, unit, is_asset, is_safety_material, status, remark, version, created_at, updated_at FROM material_bases WHERE id = ? AND deleted = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_material_base).transpose()
    }

    pub async fn create_material_base(&self, input: &Value) -> DomainResult<MaterialBase> {
        let name = str_field(input, "name")
            .ok_or_else(|| DomainError::BadRequest("物资名称不能为空".into()))?;
        let spec = str_field(input, "spec")
            .ok_or_else(|| DomainError::BadRequest("规格型号不能为空".into()))?;
        let (cat1, cat2) = self
            .resolve_categories(
                opt_str(input, "categoryLevel1").as_deref(),
                opt_str(input, "categoryLevel2").as_deref(),
            )
            .await?;
        let unit = match opt_str(input, "unit").filter(|s| !s.is_empty()) {
            Some(u) => Some(self.resolve_unit(&u).await?),
            None => None,
        };
        let is_asset = json_bool(input.get("isAsset"), "是否资产", Some(false))?;
        let is_safety = json_bool(input.get("isSafetyMaterial"), "是否安全物资", Some(false))?;

        let dup: Option<String> = sqlx::query_scalar(
            "SELECT id FROM material_bases WHERE name = ? AND spec = ? AND deleted = 0 LIMIT 1",
        )
        .bind(&name)
        .bind(&spec)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if dup.is_some() {
            return Err(DomainError::BadRequest("该材料已创建".into()));
        }

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        let status = input
            .get("status")
            .and_then(|v| v.as_i64())
            .unwrap_or(1);

        sqlx::query(
            "INSERT INTO material_bases (id, name, spec, category_level1, category_level2, mdm_code, dsc_code, unit, is_asset, is_safety_material, status, remark, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&name)
        .bind(&spec)
        .bind(&cat1)
        .bind(&cat2)
        .bind(opt_str(input, "mdmCode"))
        .bind(opt_str(input, "dscCode"))
        .bind(&unit)
        .bind(if is_asset { 1i64 } else { 0i64 })
        .bind(if is_safety { 1i64 } else { 0i64 })
        .bind(status)
        .bind(opt_str(input, "remark"))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.get_material_base(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建物资基础信息后读取失败".into()))
    }

    pub async fn update_material_base(&self, id: &str, input: &Value) -> DomainResult<MaterialBase> {
        let existing = self
            .get_material_base(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("物资基础信息不存在".into()))?;
        let provided_ver = input.get("version").and_then(|v| v.as_i64());
        if provided_ver != Some(existing.version) {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }

        let name = if input.get("name").is_some() {
            str_field(input, "name").ok_or_else(|| DomainError::BadRequest("物资名称不能为空".into()))?
        } else {
            existing.name.clone()
        };
        let spec = if input.get("spec").is_some() {
            str_field(input, "spec").ok_or_else(|| DomainError::BadRequest("规格型号不能为空".into()))?
        } else {
            existing.spec.clone()
        };

        let (cat1, cat2) = if input.get("categoryLevel1").is_some() || input.get("categoryLevel2").is_some() {
            let l1_in = if input.get("categoryLevel1").is_some() {
                opt_str(input, "categoryLevel1")
            } else {
                existing.category_level1.clone()
            };
            let l2_in = if input.get("categoryLevel2").is_some() {
                opt_str(input, "categoryLevel2")
            } else {
                existing.category_level2.clone()
            };
            self.resolve_categories(l1_in.as_deref(), l2_in.as_deref()).await?
        } else {
            (existing.category_level1.clone(), existing.category_level2.clone())
        };

        let unit = if let Some(u_raw) = opt_str(input, "unit").filter(|s| !s.is_empty()) {
            let resolved = self.resolve_unit(&u_raw).await?;
            if let Some(ref old_u) = existing.unit {
                if !old_u.is_empty() && resolved != *old_u {
                    return Err(DomainError::BadRequest(
                        "计量单位创建后不可修改，如需新单位请先在字典管理中添加".into(),
                    ));
                }
            }
            Some(resolved)
        } else {
            existing.unit.clone()
        };

        let dup: Option<String> = sqlx::query_scalar(
            "SELECT id FROM material_bases WHERE name = ? AND spec = ? AND id <> ? AND deleted = 0 LIMIT 1",
        )
        .bind(&name)
        .bind(&spec)
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if dup.is_some() {
            return Err(DomainError::BadRequest("该材料已创建".into()));
        }

        let is_asset = if input.get("isAsset").is_some() {
            json_bool(input.get("isAsset"), "是否资产", Some(existing.is_asset))?
        } else {
            existing.is_asset
        };
        let is_safety = if input.get("isSafetyMaterial").is_some() {
            json_bool(input.get("isSafetyMaterial"), "是否安全物资", Some(existing.is_safety_material))?
        } else {
            existing.is_safety_material
        };
        let mdm_code = if input.get("mdmCode").is_some() {
            opt_str(input, "mdmCode")
        } else {
            existing.mdm_code
        };
        let dsc_code = if input.get("dscCode").is_some() {
            opt_str(input, "dscCode")
        } else {
            existing.dsc_code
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
            "UPDATE material_bases SET name = ?, spec = ?, category_level1 = ?, category_level2 = ?, mdm_code = ?, dsc_code = ?, unit = ?, is_asset = ?, is_safety_material = ?, status = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ? AND deleted = 0",
        )
        .bind(&name)
        .bind(&spec)
        .bind(&cat1)
        .bind(&cat2)
        .bind(&mdm_code)
        .bind(&dsc_code)
        .bind(&unit)
        .bind(if is_asset { 1i64 } else { 0i64 })
        .bind(if is_safety { 1i64 } else { 0i64 })
        .bind(status)
        .bind(&remark)
        .bind(now)
        .bind(id)
        .bind(existing.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }
        self.get_material_base(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新物资基础信息后读取失败".into()))
    }

    pub async fn toggle_material_base(&self, id: &str) -> DomainResult<MaterialBase> {
        let existing = self
            .get_material_base(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("物资基础信息不存在".into()))?;
        let next = if existing.status == 1 { 0 } else { 1 };
        let now = now_ms();
        sqlx::query(
            "UPDATE material_bases SET status = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(next)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        self.get_material_base(id)
            .await?
            .ok_or_else(|| DomainError::Internal("切换物资状态后读取失败".into()))
    }

    async fn count_ref_if_table_exists(
        &self,
        table: &str,
        column: &str,
        id: &str,
    ) -> DomainResult<i64> {
        let cols = self.table_columns(table).await?;
        if !cols.contains(column) {
            return Ok(0);
        }
        let sql = if cols.contains("deleted") {
            format!("SELECT COUNT(*) FROM {} WHERE {} = ? AND deleted = 0", table, column)
        } else {
            format!("SELECT COUNT(*) FROM {} WHERE {} = ?", table, column)
        };
        let cnt: i64 = sqlx::query_scalar(&sql)
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(cnt)
    }

    pub async fn remove_material_base(&self, id: &str) -> DomainResult<bool> {
        if self.get_material_base(id).await?.is_none() {
            return Err(DomainError::NotFound("物资基础信息不存在".into()));
        }
        let cm_refs = self
            .count_ref_if_table_exists("contract_materials", "material_base_id", id)
            .await?;
        if cm_refs > 0 {
            return Err(DomainError::BadRequest(format!(
                "该物资已被 {} 条合同物资清单引用，不可删除；如需保留历史合同数据，请改为「停用」",
                cm_refs
            )));
        }
        for (tbl, col, label) in [
            ("daily_reports", "material_base_id", "日报"),
            ("settlement_items", "material_base_id", "结算明细"),
            ("receipt_order_details", "material_id", "收领单明细"),
            ("procurement_total_items", "material_base_id", "采购总清单"),
        ] {
            let cnt = self.count_ref_if_table_exists(tbl, col, id).await?;
            if cnt > 0 {
                return Err(DomainError::BadRequest(format!(
                    "该物资已被 {} 条{}记录引用，不可删除，仅可停用",
                    cnt, label
                )));
            }
        }
        let now = now_ms();
        sqlx::query(
            "UPDATE material_bases SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(true)
    }

    pub async fn export_material_bases(&self) -> DomainResult<Vec<u8>> {
        let (all, _) = self.list_material_bases(None, None, None, None, 1, 50_000).await?;
        let headers = [
            "物资名称", "规格型号", "一级分类", "二级分类", "计量单位",
            "是否资产", "是否安全物资", "MDM编码", "DSC编码", "状态", "被引用次数", "备注",
        ];
        let rows: Vec<Vec<String>> = all
            .into_iter()
            .map(|i| {
                vec![
                    i.name,
                    i.spec,
                    i.category_level1.unwrap_or_default(),
                    i.category_level2.unwrap_or_default(),
                    i.unit.unwrap_or_default(),
                    if i.is_asset { "是".into() } else { "否".into() },
                    if i.is_safety_material { "是".into() } else { "否".into() },
                    i.mdm_code.unwrap_or_default(),
                    i.dsc_code.unwrap_or_default(),
                    if i.status == 1 { "启用".into() } else { "停用".into() },
                    i.ref_count.unwrap_or(0).to_string(),
                    i.remark.unwrap_or_default(),
                ]
            })
            .collect();
        write_xlsx("物资基础库", &headers, &rows).map_err(DomainError::Internal)
    }

    pub async fn template_material_bases(&self) -> DomainResult<Vec<u8>> {
        let headers = [
            "物资名称", "规格型号", "一级分类", "二级分类", "计量单位",
            "是否资产", "是否安全物资", "MDM编码", "DSC编码", "备注",
        ];
        let example = vec![
            "螺纹钢 HRB400E".into(),
            "Φ20".into(),
            "工程材料".into(),
            "钢材".into(),
            "吨(t)".into(),
            "否".into(),
            "否".into(),
            "MDM-GC-001".into(),
            "DSC-001".into(),
            "示例行：导入时自动忽略".into(),
        ];
        write_xlsx("数据", &headers, &[example]).map_err(DomainError::Internal)
    }

    pub async fn import_material_bases(
        &self,
        bytes: &[u8],
        file_name: &str,
        validate_only: bool,
    ) -> DomainResult<Value> {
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
                norm.iter().any(|h| h == "物资名称") && norm.iter().any(|h| h == "规格型号")
            })
            .unwrap_or(0);
        let headers: Vec<String> = matrix[header_idx]
            .iter()
            .map(|h| h.trim().trim_start_matches('*').to_string())
            .collect();

        let mut plans = Vec::new();
        let mut errors = Vec::new();
        let mut seen = HashSet::new();
        let mut total_rows = 0usize;

        struct BasePlan {
            existing_id: Option<String>,
            name: String,
            spec: String,
            cat1: Option<String>,
            cat2: Option<String>,
            unit: Option<String>,
            is_asset: bool,
            is_safety: bool,
            mdm_code: Option<String>,
            dsc_code: Option<String>,
            remark: Option<String>,
        }

        for (idx, row) in matrix[header_idx + 1..].iter().enumerate() {
            let row_no = header_idx + 2 + idx;
            // Skip template example row at row 2 when header is row 1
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
            let name = map.get("物资名称").copied().unwrap_or("").trim().to_string();
            let spec = map.get("规格型号").copied().unwrap_or("").trim().to_string();
            if name.is_empty() {
                errors.push(json!({ "row": row_no, "field": "物资名称", "message": "物资名称为必填项" }));
                continue;
            }
            if spec.is_empty() {
                errors.push(json!({ "row": row_no, "field": "规格型号", "message": "规格型号为必填项" }));
                continue;
            }
            let dup_key = format!("{}|{}", name, spec);
            if !seen.insert(dup_key) {
                errors.push(json!({
                    "row": row_no,
                    "field": "物资名称",
                    "message": format!("批内重复：{} / {} 在导入文件中出现多次", name, spec)
                }));
                continue;
            }
            let unit_raw = map.get("计量单位").copied().unwrap_or("").trim();
            let unit = match self.resolve_unit(unit_raw).await {
                Ok(u) => u,
                Err(e) => {
                    errors.push(json!({ "row": row_no, "field": "计量单位", "message": e.message() }));
                    continue;
                }
            };
            let is_asset = match json_bool(
                map.get("是否资产").map(|s| Value::String((*s).to_string())).as_ref(),
                "是否资产",
                Some(false),
            ) {
                Ok(b) => b,
                Err(e) => {
                    errors.push(json!({ "row": row_no, "field": "是否资产", "message": e.message() }));
                    continue;
                }
            };
            let is_safety = match json_bool(
                map.get("是否安全物资").map(|s| Value::String((*s).to_string())).as_ref(),
                "是否安全物资",
                Some(false),
            ) {
                Ok(b) => b,
                Err(e) => {
                    errors.push(json!({ "row": row_no, "field": "是否安全物资", "message": e.message() }));
                    continue;
                }
            };
            let (cat1, cat2) = match self
                .resolve_categories(map.get("一级分类").copied(), map.get("二级分类").copied())
                .await
            {
                Ok(c) => c,
                Err(e) => {
                    errors.push(json!({ "row": row_no, "field": "一级分类", "message": e.message() }));
                    continue;
                }
            };
            let existing: Option<(String, Option<String>)> = sqlx::query_as(
                "SELECT id, unit FROM material_bases WHERE name = ? AND spec = ? AND deleted = 0 LIMIT 1",
            )
            .bind(&name)
            .bind(&spec)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;

            let opt = |k: &str| {
                map.get(k)
                    .copied()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            };
            let (existing_id, final_unit) = match existing {
                Some((eid, Some(old_u))) if !old_u.is_empty() && old_u != unit => (Some(eid), Some(old_u)),
                Some((eid, _)) => (Some(eid), Some(unit)),
                None => (None, Some(unit)),
            };
            plans.push(BasePlan {
                existing_id,
                name,
                spec,
                cat1,
                cat2,
                unit: final_unit,
                is_asset,
                is_safety,
                mdm_code: opt("MDM编码"),
                dsc_code: opt("DSC编码"),
                remark: opt("备注"),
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
            return Ok(json!({
                "total": total_rows,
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
            if let Some(eid) = p.existing_id {
                sqlx::query(
                    "UPDATE material_bases SET category_level1 = ?, category_level2 = ?, unit = ?, is_asset = ?, is_safety_material = ?, mdm_code = ?, dsc_code = ?, remark = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(&p.cat1)
                .bind(&p.cat2)
                .bind(&p.unit)
                .bind(if p.is_asset { 1i64 } else { 0i64 })
                .bind(if p.is_safety { 1i64 } else { 0i64 })
                .bind(&p.mdm_code)
                .bind(&p.dsc_code)
                .bind(&p.remark)
                .bind(now)
                .bind(&eid)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                updated += 1;
            } else {
                sqlx::query(
                    "INSERT INTO material_bases (id, name, spec, category_level1, category_level2, mdm_code, dsc_code, unit, is_asset, is_safety_material, status, remark, version, synced, deleted, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, 0, 0, 0, ?, ?)",
                )
                .bind(Uuid::new_v4().simple().to_string())
                .bind(&p.name)
                .bind(&p.spec)
                .bind(&p.cat1)
                .bind(&p.cat2)
                .bind(&p.mdm_code)
                .bind(&p.dsc_code)
                .bind(&p.unit)
                .bind(if p.is_asset { 1i64 } else { 0i64 })
                .bind(if p.is_safety { 1i64 } else { 0i64 })
                .bind(&p.remark)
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

    // ==================== 合同物资清单 ====================

    async fn assert_contract_in_project(
        &self,
        contract_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<(String, Option<String>, String, Option<String>, Option<f64>)> {
        let cid = contract_id.trim();
        if cid.is_empty() {
            return Err(DomainError::BadRequest("缺少合同 ID".into()));
        }
        let cols = self.table_columns("contracts").await?;
        let code_expr = if cols.contains("code") {
            "COALESCE(code, contract_code)"
        } else {
            "contract_code"
        };
        let tax_expr = if cols.contains("tax_rate_pct") {
            "tax_rate_pct"
        } else {
            "NULL as tax_rate_pct"
        };
        let mut sql = format!(
            "SELECT id, {} as code, name, supplier_id, project_id, sign_date, {} FROM contracts WHERE id = ? AND deleted = 0",
            code_expr, tax_expr
        );
        if project_id.is_some() {
            sql.push_str(" AND project_id = ?");
        }
        let mut q = sqlx::query(&sql).bind(cid);
        if let Some(pid) = project_id {
            q = q.bind(pid);
        }
        let row = q.fetch_optional(&self.pool).await.map_err(db_err)?;
        let Some(r) = row else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        Ok((
            r.try_get("id").map_err(db_err)?,
            r.try_get("code").map_err(db_err)?,
            r.try_get("name").map_err(db_err)?,
            r.try_get("supplier_id").map_err(db_err)?,
            r.try_get::<Option<f64>, _>("tax_rate_pct").unwrap_or(None),
        ))
    }

    pub async fn find_contract_material_rows_with_header(
        &self,
        contract_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Value> {
        let (cid, code, name, supplier_id, _) =
            self.assert_contract_in_project(contract_id, project_id).await?;
        let c_row = sqlx::query(
            "SELECT project_id, sign_date FROM contracts WHERE id = ?",
        )
        .bind(&cid)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        let pid: String = c_row.try_get("project_id").map_err(db_err)?;
        let sign_date: Option<String> = c_row.try_get("sign_date").map_err(db_err)?;

        let supplier_name: String = if let Some(sid) = supplier_id {
            sqlx::query_scalar::<_, String>("SELECT name FROM suppliers WHERE id = ?")
                .bind(sid)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
                .unwrap_or_default()
        } else {
            String::new()
        };

        let p_cols = self.table_columns("projects").await?;
        let p_sql = if p_cols.contains("industry_type") {
            "SELECT name, industry_type FROM projects WHERE id = ?"
        } else {
            "SELECT name, NULL as industry_type FROM projects WHERE id = ?"
        };
        let p_row = sqlx::query(p_sql)
            .bind(&pid)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        let (project_name, industry_type) = match p_row {
            Some(pr) => (
                pr.try_get::<String, _>("name").unwrap_or_default(),
                pr.try_get::<Option<String>, _>("industry_type").unwrap_or(None).unwrap_or_default(),
            ),
            None => (String::new(), String::new()),
        };

        let list = self.list_contract_materials(&cid, project_id).await?;
        Ok(json!({
            "contract": {
                "id": cid,
                "code": code.unwrap_or_default(),
                "name": name,
                "supplierName": supplier_name,
                "projectName": project_name,
                "industryType": industry_type,
                "signDate": sign_date,
            },
            "list": list,
        }))
    }

    pub async fn list_contract_materials(
        &self,
        contract_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Vec<ContractMaterial>> {
        let (cid, _, _, _, _) = self.assert_contract_in_project(contract_id, project_id).await?;
        let rows = sqlx::query(
            "SELECT id, contract_id, material_base_id, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, income_price, income_total, std_price, std_total, sort_order, version, created_at, updated_at
             FROM contract_materials WHERE contract_id = ? AND deleted = 0 ORDER BY sort_order ASC, created_at ASC",
        )
        .bind(&cid)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let mut cm = row_to_contract_material(r, None)?;
            cm.material_base = self.get_material_base(&cm.material_base_id).await?;
            out.push(cm);
        }
        Ok(out)
    }

    pub async fn list_all_contract_materials(
        &self,
        project_id: &str,
        contract_id: Option<&str>,
        supplier_id: Option<&str>,
        supplier_name: Option<&str>,
        material_name: Option<&str>,
        contract_code: Option<&str>,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<Value>, i64)> {
        let c_cols = self.table_columns("contracts").await?;
        let code_expr = if c_cols.contains("code") {
            "COALESCE(c.code, c.contract_code)"
        } else {
            "c.contract_code"
        };

        let mut where_sql = String::from(
            " FROM contract_materials cm
              JOIN contracts c ON c.id = cm.contract_id AND c.deleted = 0
              JOIN material_bases mb ON mb.id = cm.material_base_id AND mb.deleted = 0
              LEFT JOIN suppliers s ON s.id = c.supplier_id
              WHERE cm.deleted = 0 AND c.project_id = ?",
        );
        let mut binds: Vec<String> = vec![project_id.to_string()];

        if let Some(cid) = contract_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            where_sql.push_str(" AND cm.contract_id = ?");
            binds.push(cid.to_string());
        }
        if let Some(sid) = supplier_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            where_sql.push_str(" AND c.supplier_id = ?");
            binds.push(sid.to_string());
        }
        if let Some(sn) = supplier_name.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            where_sql.push_str(" AND s.name LIKE ?");
            binds.push(format!("%{}%", sn));
        }
        if let Some(mn) = material_name.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            where_sql.push_str(" AND mb.name LIKE ?");
            binds.push(format!("%{}%", mn));
        }
        if let Some(cc) = contract_code.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            where_sql.push_str(&format!(" AND {} LIKE ?", code_expr));
            binds.push(format!("%{}%", cc));
        }
        if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            where_sql.push_str(&format!(
                " AND (mb.name LIKE ? OR mb.spec LIKE ? OR {} LIKE ? OR s.name LIKE ?)",
                code_expr
            ));
            let pat = format!("%{}%", kw);
            binds.push(pat.clone());
            binds.push(pat.clone());
            binds.push(pat.clone());
            binds.push(pat);
        }

        let count_sql = format!("SELECT COUNT(*){}", where_sql);
        let mut cq = sqlx::query_scalar::<_, i64>(&count_sql);
        for b in &binds {
            cq = cq.bind(b);
        }
        let total = cq.fetch_one(&self.pool).await.map_err(db_err)?;

        let select_sql = format!(
            "SELECT cm.id, cm.contract_id, cm.material_base_id, cm.unit, cm.qty, cm.price_before_tax, cm.tax_rate_pct, cm.price_with_tax, cm.total_with_tax, cm.remark, cm.income_price, cm.income_total, cm.std_price, cm.std_total, cm.sort_order, cm.version, cm.created_at, cm.updated_at,
                    {} as c_code, c.name as c_name, s.id as s_id, s.name as s_name{}
             ORDER BY c_code ASC, cm.sort_order ASC LIMIT ? OFFSET ?",
            code_expr, where_sql
        );
        let mut q = sqlx::query(&select_sql);
        for b in &binds {
            q = q.bind(b);
        }
        q = q.bind(page_size as i64).bind(((page.saturating_sub(1)) * page_size) as i64);
        let rows = q.fetch_all(&self.pool).await.map_err(db_err)?;

        let mut list = Vec::with_capacity(rows.len());
        for r in &rows {
            let mid: String = r.try_get("material_base_id").map_err(db_err)?;
            let base = self.get_material_base(&mid).await?;
            let cm = row_to_contract_material(r, base)?;
            let mut val = serde_json::to_value(&cm).map_err(|e| DomainError::Internal(e.to_string()))?;
            let c_code: Option<String> = r.try_get("c_code").ok().flatten();
            let c_name: String = r.try_get("c_name").unwrap_or_default();
            let s_id: Option<String> = r.try_get("s_id").ok().flatten();
            let s_name: Option<String> = r.try_get("s_name").ok().flatten();
            let supplier_val = match (s_id, s_name) {
                (Some(sid), Some(sn)) => json!({ "id": sid, "name": sn }),
                _ => Value::Null,
            };
            if let Some(obj) = val.as_object_mut() {
                obj.insert(
                    "contract".into(),
                    json!({
                        "id": cm.contract_id,
                        "code": c_code.unwrap_or_default(),
                        "name": c_name,
                        "supplier": supplier_val,
                    }),
                );
            }
            list.push(val);
        }
        Ok((list, total))
    }

    pub async fn get_contract_material_by_id(&self, id: &str) -> DomainResult<Option<ContractMaterial>> {
        let row = sqlx::query(
            "SELECT id, contract_id, material_base_id, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, income_price, income_total, std_price, std_total, sort_order, version, created_at, updated_at
             FROM contract_materials WHERE id = ? AND deleted = 0",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let mut cm = row_to_contract_material(&r, None)?;
        cm.material_base = self.get_material_base(&cm.material_base_id).await?;
        Ok(Some(cm))
    }

    pub async fn create_contract_material(
        &self,
        input: &Value,
        project_id: Option<&str>,
    ) -> DomainResult<ContractMaterial> {
        let contract_id = str_field(input, "contractId")
            .ok_or_else(|| DomainError::BadRequest("缺少合同 ID".into()))?;
        let (_, _, _, _, contract_tax) =
            self.assert_contract_in_project(&contract_id, project_id).await?;
        let base_id = str_field(input, "materialBaseId")
            .ok_or_else(|| DomainError::BadRequest("请从物资基础库中选择物资".into()))?;
        if self.get_material_base(&base_id).await?.is_none() {
            return Err(DomainError::NotFound("物资基础信息不存在，请先在物资基础库中维护".into()));
        }
        let unit_raw = opt_str(input, "unit").unwrap_or_default();
        let unit = self.resolve_unit(&unit_raw).await?;

        let dup: Option<String> = sqlx::query_scalar(
            "SELECT id FROM contract_materials WHERE contract_id = ? AND material_base_id = ? AND deleted = 0 LIMIT 1",
        )
        .bind(&contract_id)
        .bind(&base_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if dup.is_some() {
            return Err(DomainError::BadRequest("同一物资在当前合同内只能出现一次".into()));
        }

        let qty = json_num(input.get("qty"));
        let price_before_tax = json_num(input.get("priceBeforeTax"));
        let tax_rate_pct = json_num(input.get("taxRatePct")).or(contract_tax);
        let (price_with_tax, total_with_tax) =
            compute_contract_material_amounts(qty, price_before_tax, tax_rate_pct);
        let sort_order = match json_num(input.get("sortOrder")) {
            Some(n) => n.trunc() as i64,
            None => {
                let max_sort: i64 = sqlx::query_scalar(
                    "SELECT COALESCE(MAX(sort_order), 0) FROM contract_materials WHERE contract_id = ? AND deleted = 0",
                )
                .bind(&contract_id)
                .fetch_one(&self.pool)
                .await
                .map_err(db_err)?;
                max_sort + 1
            }
        };

        let id = Uuid::new_v4().simple().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO contract_materials (id, contract_id, material_base_id, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, version, synced, deleted, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&contract_id)
        .bind(&base_id)
        .bind(&unit)
        .bind(qty)
        .bind(price_before_tax)
        .bind(tax_rate_pct)
        .bind(price_with_tax)
        .bind(total_with_tax)
        .bind(opt_str(input, "remark"))
        .bind(sort_order)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        let _ = self.b2_sync_ledger_by_contract(&contract_id).await;
        self.get_contract_material_by_id(&id)
            .await?
            .ok_or_else(|| DomainError::Internal("创建合同物资清单行后读取失败".into()))
    }

    pub async fn update_contract_material(
        &self,
        id: &str,
        input: &Value,
        project_id: Option<&str>,
    ) -> DomainResult<ContractMaterial> {
        let existing = self
            .get_contract_material_by_id(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("合同物资清单行不存在".into()))?;
        let provided_ver = input.get("version").and_then(|v| v.as_i64());
        if provided_ver != Some(existing.version) {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }
        let (_, _, _, _, contract_tax) = self
            .assert_contract_in_project(&existing.contract_id, project_id)
            .await?;

        let material_base_id = if let Some(new_bid) = str_field(input, "materialBaseId") {
            if new_bid != existing.material_base_id {
                if self.get_material_base(&new_bid).await?.is_none() {
                    return Err(DomainError::NotFound("物资基础信息不存在".into()));
                }
                let dup: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM contract_materials WHERE contract_id = ? AND material_base_id = ? AND id <> ? AND deleted = 0 LIMIT 1",
                )
                .bind(&existing.contract_id)
                .bind(&new_bid)
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                if dup.is_some() {
                    return Err(DomainError::BadRequest("同一物资在当前合同内只能出现一次".into()));
                }
            }
            new_bid
        } else {
            existing.material_base_id.clone()
        };

        let unit = if input.get("unit").is_some() {
            let raw = opt_str(input, "unit").unwrap_or_default();
            self.resolve_unit(&raw).await?
        } else {
            existing.unit.clone()
        };
        if unit.trim().is_empty() {
            return Err(DomainError::BadRequest("计量单位不能为空".into()));
        }

        let qty = if input.get("qty").is_some() {
            json_num(input.get("qty"))
        } else {
            existing.qty
        };
        let price_before_tax = if input.get("priceBeforeTax").is_some() {
            json_num(input.get("priceBeforeTax"))
        } else {
            existing.price_before_tax
        };
        let tax_rate_pct = if input.get("taxRatePct").is_some() {
            json_num(input.get("taxRatePct")).or(contract_tax)
        } else {
            existing.tax_rate_pct.or(contract_tax)
        };
        let (price_with_tax, total_with_tax) =
            compute_contract_material_amounts(qty, price_before_tax, tax_rate_pct);
        let remark = if input.get("remark").is_some() {
            opt_str(input, "remark")
        } else {
            existing.remark
        };
        let sort_order = if input.get("sortOrder").is_some() {
            json_num(input.get("sortOrder")).map(|n| n.trunc() as i64).unwrap_or(0)
        } else {
            existing.sort_order
        };

        let now = now_ms();
        let res = sqlx::query(
            "UPDATE contract_materials SET material_base_id = ?, unit = ?, qty = ?, price_before_tax = ?, tax_rate_pct = ?, price_with_tax = ?, total_with_tax = ?, remark = ?, sort_order = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ? AND version = ? AND deleted = 0",
        )
        .bind(&material_base_id)
        .bind(&unit)
        .bind(qty)
        .bind(price_before_tax)
        .bind(tax_rate_pct)
        .bind(price_with_tax)
        .bind(total_with_tax)
        .bind(&remark)
        .bind(sort_order)
        .bind(now)
        .bind(id)
        .bind(existing.version)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::Conflict("数据已被其他用户修改，请刷新后重试".into()));
        }
        let _ = self.b2_sync_ledger_by_contract(&existing.contract_id).await;
        self.get_contract_material_by_id(id)
            .await?
            .ok_or_else(|| DomainError::Internal("更新合同物资清单行后读取失败".into()))
    }

    pub async fn remove_contract_material(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<bool> {
        let existing = self
            .get_contract_material_by_id(id)
            .await?
            .ok_or_else(|| DomainError::NotFound("合同物资清单行不存在".into()))?;
        self.assert_contract_in_project(&existing.contract_id, project_id)
            .await?;
        let now = now_ms();
        sqlx::query(
            "UPDATE contract_materials SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        let _ = self.b2_sync_ledger_by_contract(&existing.contract_id).await;
        Ok(true)
    }

    pub async fn sort_contract_materials(
        &self,
        items: &[Value],
        project_id: Option<&str>,
    ) -> DomainResult<bool> {
        if items.is_empty() {
            return Err(DomainError::BadRequest("缺少排序数据".into()));
        }
        let mut pairs = Vec::with_capacity(items.len());
        let mut uniq_ids = HashSet::new();
        for it in items {
            let id = str_field(it, "id").unwrap_or_default();
            if id.is_empty() {
                continue;
            }
            let sort = json_num(it.get("sortOrder"))
                .map(|n| n.trunc() as i64)
                .unwrap_or(0);
            uniq_ids.insert(id.clone());
            pairs.push((id, sort));
        }
        if pairs.is_empty() {
            return Err(DomainError::BadRequest("缺少排序数据".into()));
        }

        if let Some(pid) = project_id {
            let uniq_vec: Vec<String> = uniq_ids.iter().cloned().collect();
            let mut owned_count = 0usize;
            for chunk in uniq_vec.chunks(500) {
                let mut qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
                    "SELECT cm.id FROM contract_materials cm JOIN contracts c ON c.id = cm.contract_id WHERE cm.deleted = 0 AND c.deleted = 0 AND c.project_id = ",
                );
                qb.push_bind(pid.to_string());
                qb.push(" AND cm.id IN (");
                for (idx, id) in chunk.iter().enumerate() {
                    if idx > 0 {
                        qb.push(", ");
                    }
                    qb.push_bind(id.clone());
                }
                qb.push(")");
                owned_count += qb.build().fetch_all(&self.pool).await.map_err(db_err)?.len();
            }
            if owned_count != uniq_ids.len() {
                return Err(DomainError::NotFound("合同物资清单行不存在".into()));
            }
        }

        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for (id, sort) in pairs {
            sqlx::query("UPDATE contract_materials SET sort_order = ?, synced = 0, updated_at = ? WHERE id = ?")
                .bind(sort)
                .bind(now)
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    pub async fn derive_contract_materials(
        &self,
        contract_id: &str,
        material_ids: &[String],
        project_id: Option<&str>,
    ) -> DomainResult<Value> {
        let (cid, _, _, _, _) = self.assert_contract_in_project(contract_id, project_id).await?;
        if material_ids.is_empty() {
            return Err(DomainError::BadRequest("请选择要派生的物资（来自物资基础库）".into()));
        }
        let mut seen_ids = HashSet::new();
        let mut bases = Vec::new();
        for mid in material_ids {
            let trimmed = mid.trim();
            if trimmed.is_empty() || !seen_ids.insert(trimmed.to_string()) {
                continue;
            }
            if let Some(b) = self.get_material_base(trimmed).await? {
                if b.status == 1 {
                    bases.push(b);
                }
            }
        }
        if bases.is_empty() {
            return Err(DomainError::BadRequest("所选物资不存在或已停用".into()));
        }

        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "UPDATE contract_materials SET deleted = 1, version = version + 1, synced = 0, updated_at = ? WHERE contract_id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(&cid)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        for (i, base) in bases.iter().enumerate() {
            sqlx::query(
                "INSERT INTO contract_materials (id, contract_id, material_base_id, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, version, synced, deleted, created_at, updated_at)
                 VALUES (?, ?, ?, ?, NULL, NULL, NULL, NULL, NULL, '由物资基础库派生', ?, 0, 0, 0, ?, ?)",
            )
            .bind(Uuid::new_v4().simple().to_string())
            .bind(&cid)
            .bind(&base.id)
            .bind(base.unit.as_deref().unwrap_or(""))
            .bind((i + 1) as i64)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;
        let _ = self.b2_sync_ledger_by_contract(&cid).await;
        Ok(json!({ "created": bases.len(), "removed": true }))
    }

    pub async fn template_contract_materials(&self) -> DomainResult<Vec<u8>> {
        let headers = ["物资名称", "规格型号", "计量单位", "暂定数量", "税前单价", "税率", "备注"];
        let example = vec![
            "螺纹钢 HRB400E".into(),
            "Φ20".into(),
            "吨(t)".into(),
            "1200".into(),
            "3850".into(),
            "13".into(),
            "示例行：导入时自动忽略".into(),
        ];
        write_xlsx("数据", &headers, &[example]).map_err(DomainError::Internal)
    }

    pub async fn export_contract_materials(
        &self,
        contract_id: &str,
        format: &str,
        project_id: Option<&str>,
    ) -> DomainResult<(Vec<u8>, String, &'static str)> {
        let val = self
            .find_contract_material_rows_with_header(contract_id, project_id)
            .await?;
        let c = &val["contract"];
        let c_code = c["code"].as_str().unwrap_or("");
        let c_name = c["name"].as_str().unwrap_or("");
        let s_name = c["supplierName"].as_str().unwrap_or("");
        let p_name = c["projectName"].as_str().unwrap_or("");
        let list = self.list_contract_materials(contract_id, project_id).await?;

        let headers = [
            "序号", "合同编号", "项目名称", "供应商名称", "物资名称", "规格型号",
            "计量单位", "暂定数量", "税前单价", "税率(%)", "含税单价", "暂定含税合价", "备注",
        ];
        let mut rows = Vec::with_capacity(list.len());
        for (i, r) in list.iter().enumerate() {
            let m_name = r.material_base.as_ref().map(|b| b.name.as_str()).unwrap_or("");
            let m_spec = r.material_base.as_ref().map(|b| b.spec.as_str()).unwrap_or("");
            let fmt_opt = |o: Option<f64>| o.map(|v| v.to_string()).unwrap_or_default();
            rows.push(vec![
                (i + 1).to_string(),
                c_code.to_string(),
                p_name.to_string(),
                s_name.to_string(),
                m_name.to_string(),
                m_spec.to_string(),
                r.unit.clone(),
                fmt_opt(r.qty),
                fmt_opt(r.price_before_tax),
                fmt_opt(r.tax_rate_pct),
                fmt_opt(r.price_with_tax),
                fmt_opt(r.total_with_tax),
                r.remark.clone().unwrap_or_default(),
            ]);
        }

        let slug = if c_code.is_empty() { contract_id } else { c_code };
        if format.eq_ignore_ascii_case("csv") {
            let mut lines = Vec::new();
            lines.push(format!("合同名称,{}", csv_escape_cell(c_name)));
            lines.push(format!("供应商名称,{}", csv_escape_cell(s_name)));
            lines.push(format!("合同编号,{}", csv_escape_cell(c_code)));
            lines.push(format!("项目名称,{}", csv_escape_cell(p_name)));
            lines.push(String::new());
            lines.push(headers.iter().map(|h| csv_escape_cell(h)).collect::<Vec<_>>().join(","));
            for r in &rows {
                lines.push(r.iter().map(|c| csv_escape_cell(c)).collect::<Vec<_>>().join(","));
            }
            let mut bytes = vec![0xEF, 0xBB, 0xBF];
            bytes.extend_from_slice(lines.join("\r\n").as_bytes());
            return Ok((
                bytes,
                format!("contract-materials-{}.csv", slug),
                "text/csv; charset=utf-8",
            ));
        }

        let bytes = write_xlsx("合同物资清单", &headers, &rows).map_err(DomainError::Internal)?;
        Ok((
            bytes,
            format!("contract-materials-{}.xlsx", slug),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ))
    }

    pub async fn import_contract_materials(
        &self,
        contract_id: &str,
        bytes: &[u8],
        file_name: &str,
        validate_only: bool,
        project_id: Option<&str>,
    ) -> DomainResult<Value> {
        let (cid, _, _, _, contract_tax) =
            self.assert_contract_in_project(contract_id, project_id).await?;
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
            .take(10)
            .position(|r| {
                let norm: Vec<String> = r.iter().map(|c| c.trim().trim_start_matches('*').to_string()).collect();
                norm.iter().any(|h| h == "物资名称") && norm.iter().any(|h| h == "规格型号")
            })
            .unwrap_or(0);
        let headers: Vec<String> = matrix[header_idx]
            .iter()
            .map(|h| h.trim().trim_start_matches('*').to_string())
            .collect();

        let max_sort: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(sort_order), 0) FROM contract_materials WHERE contract_id = ? AND deleted = 0",
        )
        .bind(&cid)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        struct RowPlan {
            base_id: String,
            unit: String,
            qty: f64,
            price_before_tax: f64,
            tax_rate_pct: f64,
            price_with_tax: Option<f64>,
            total_with_tax: Option<f64>,
            remark: Option<String>,
            sort_order: i64,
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
            let name = map.get("物资名称").copied().unwrap_or("").trim();
            let spec = map.get("规格型号").copied().unwrap_or("").trim();
            if name.is_empty() {
                errors.push(json!({ "row": row_no, "field": "物资名称", "message": "物资名称为必填项" }));
                continue;
            }
            if spec.is_empty() {
                errors.push(json!({ "row": row_no, "field": "规格型号", "message": "规格型号为必填项" }));
                continue;
            }
            let unit = match self.resolve_unit(map.get("计量单位").copied().unwrap_or("")).await {
                Ok(u) => u,
                Err(e) => {
                    errors.push(json!({ "row": row_no, "field": "计量单位", "message": e.message() }));
                    continue;
                }
            };
            let Some(qty) = map.get("暂定数量").and_then(|s| cms_calc::calc_num(s)) else {
                errors.push(json!({ "row": row_no, "field": "暂定数量", "message": "暂定数量为必填数字" }));
                continue;
            };
            let Some(price) = map.get("税前单价").and_then(|s| cms_calc::calc_num(s)) else {
                errors.push(json!({ "row": row_no, "field": "税前单价", "message": "税前单价为必填数字" }));
                continue;
            };
            if qty < 0.0 {
                errors.push(json!({ "row": row_no, "field": "暂定数量", "message": "暂定数量不能为负数" }));
                continue;
            }
            if price < 0.0 {
                errors.push(json!({ "row": row_no, "field": "税前单价", "message": "税前单价不能为负数" }));
                continue;
            }
            let tax_opt = map
                .get("税率")
                .or_else(|| map.get("税率(%)"))
                .and_then(|s| cms_calc::calc_num(s))
                .or(contract_tax);
            let Some(tax) = tax_opt else {
                errors.push(json!({ "row": row_no, "field": "税率", "message": "税率为必填数字（如 13 表示 13%）" }));
                continue;
            };
            if !(0.0..=100.0).contains(&tax) {
                errors.push(json!({ "row": row_no, "field": "税率", "message": "税率应在 0–100 之间（百分比数字）" }));
                continue;
            }
            let base_id: Option<String> = sqlx::query_scalar(
                "SELECT id FROM material_bases WHERE name = ? AND spec = ? AND deleted = 0 LIMIT 1",
            )
            .bind(name)
            .bind(spec)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            let Some(base_id) = base_id else {
                errors.push(json!({
                    "row": row_no,
                    "field": "物资名称",
                    "message": format!("关联校验失败：物资基础库中不存在「{} / {}」，请先维护物资基础库", name, spec)
                }));
                continue;
            };
            if !seen.insert(base_id.clone()) {
                errors.push(json!({
                    "row": row_no,
                    "field": "物资名称",
                    "message": format!("批内重复：「{} / {}」在导入文件中出现多次", name, spec)
                }));
                continue;
            }
            let dup: Option<String> = sqlx::query_scalar(
                "SELECT id FROM contract_materials WHERE contract_id = ? AND material_base_id = ? AND deleted = 0 LIMIT 1",
            )
            .bind(&cid)
            .bind(&base_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if dup.is_some() {
                errors.push(json!({
                    "row": row_no,
                    "field": "物资名称",
                    "message": format!("唯一性校验失败：该合同下已存在「{} / {}」，导入不覆盖已有数据", name, spec)
                }));
                continue;
            }
            let (pwt, twt) = compute_contract_material_amounts(Some(qty), Some(price), Some(tax));
            plans.push(RowPlan {
                base_id,
                unit,
                qty,
                price_before_tax: price,
                tax_rate_pct: tax,
                price_with_tax: pwt,
                total_with_tax: twt,
                remark: map.get("备注").copied().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
                sort_order: max_sort + (plans.len() as i64) + 1,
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
            return Ok(json!({
                "total": total_rows,
                "created": 0,
                "updated": 0,
                "errors": errors,
            }));
        }

        let created = plans.len() as i64;
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for p in plans {
            sqlx::query(
                "INSERT INTO contract_materials (id, contract_id, material_base_id, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, version, synced, deleted, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
            )
            .bind(Uuid::new_v4().simple().to_string())
            .bind(&cid)
            .bind(&p.base_id)
            .bind(&p.unit)
            .bind(p.qty)
            .bind(p.price_before_tax)
            .bind(p.tax_rate_pct)
            .bind(p.price_with_tax)
            .bind(p.total_with_tax)
            .bind(&p.remark)
            .bind(p.sort_order)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;
        let _ = self.b2_sync_ledger_by_contract(&cid).await;
        Ok(json!({ "total": total_rows, "created": created, "updated": 0, "errors": [] }))
    }
}

impl MaterialRepo for LocalStore {
    async fn list_bases(
        &self,
        keyword: Option<&str>,
        category_level1: Option<&str>,
        category_level2: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> DomainResult<(Vec<MaterialBase>, i64)> {
        self.list_material_bases(keyword, category_level1, category_level2, status, page, page_size)
            .await
    }

    async fn base_options(&self, keyword: Option<&str>) -> DomainResult<Vec<MaterialBase>> {
        self.material_base_options(keyword).await
    }

    async fn create_base(&self, input: &Value) -> DomainResult<MaterialBase> {
        self.create_material_base(input).await
    }

    async fn update_base(&self, id: &str, input: &Value) -> DomainResult<MaterialBase> {
        self.update_material_base(id, input).await
    }

    async fn toggle_base(&self, id: &str) -> DomainResult<MaterialBase> {
        self.toggle_material_base(id).await
    }

    async fn remove_base(&self, id: &str) -> DomainResult<bool> {
        self.remove_material_base(id).await
    }

    async fn list_contract_materials(
        &self,
        contract_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Vec<ContractMaterial>> {
        self.list_contract_materials(contract_id, project_id).await
    }

    async fn create_contract_material(
        &self,
        input: &Value,
        project_id: Option<&str>,
    ) -> DomainResult<ContractMaterial> {
        self.create_contract_material(input, project_id).await
    }

    async fn update_contract_material(
        &self,
        id: &str,
        input: &Value,
        project_id: Option<&str>,
    ) -> DomainResult<ContractMaterial> {
        self.update_contract_material(id, input, project_id).await
    }

    async fn remove_contract_material(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<bool> {
        self.remove_contract_material(id, project_id).await
    }
}

fn push_material_base_filters(
    q: &mut QueryBuilder<'_, Sqlite>,
    keyword: Option<&str>,
    category_level1: Option<&str>,
    category_level2: Option<&str>,
    status: Option<i64>,
) {
    if let Some(kw) = keyword.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let pat = format!("%{}%", kw);
        q.push(" AND (name LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR spec LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR mdm_code LIKE ");
        q.push_bind(pat.clone());
        q.push(" OR dsc_code LIKE ");
        q.push_bind(pat);
        q.push(")");
    }
    if let Some(c1) = category_level1.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND category_level1 = ");
        q.push_bind(c1.to_string());
    }
    if let Some(c2) = category_level2.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        q.push(" AND category_level2 = ");
        q.push_bind(c2.to_string());
    }
    if let Some(st) = status {
        q.push(" AND status = ");
        q.push_bind(st);
    }
}
