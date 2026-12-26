use super::*;

impl LocalStore {

    // ==================== Material Pool & Draft Materials ====================

    pub async fn pool_list(&self, contract_id: &str, project_id: Option<&str>) -> DomainResult<Vec<ContractMaterialPool>> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        let rows = sqlx::query(
            "SELECT p.id, p.contract_id, p.material_base_id, p.sort_order, p.created_at, p.updated_at, m.name, m.spec, m.mdm_code, m.dsc_code
             FROM contract_material_pools p
             LEFT JOIN material_bases m ON m.id = p.material_base_id
             WHERE p.contract_id = ?
             ORDER BY p.sort_order ASC",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                let ca: i64 = r.try_get("created_at").unwrap_or(0);
                let ua: i64 = r.try_get("updated_at").unwrap_or(0);
                ContractMaterialPool {
                    id: r.try_get("id").unwrap_or_default(),
                    contract_id: r.try_get("contract_id").unwrap_or_default(),
                    material_base_id: r.try_get("material_base_id").unwrap_or_default(),
                    sort_order: r.try_get("sort_order").unwrap_or(0),
                    created_at: fmt_ms(ca),
                    updated_at: fmt_ms(ua),
                    name: r.try_get("name").ok().flatten(),
                    spec: r.try_get("spec").ok().flatten(),
                    mdm_code: r.try_get("mdm_code").ok().flatten(),
                    dsc_code: r.try_get("dsc_code").ok().flatten(),
                }
            })
            .collect())
    }

    pub async fn pool_add(
        &self,
        contract_id: &str,
        material_ids: &[String],
        project_id: Option<&str>,
    ) -> DomainResult<Value> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "修改合同物资清单")
            .await?;
        if material_ids.is_empty() {
            return Err(DomainError::BadRequest("请选择要导入的物资".into()));
        }
        let mut base_ids: Vec<String> = Vec::new();
        for chunk in material_ids.chunks(500) {
            let mut q = QueryBuilder::<Sqlite>::new(
                "SELECT id FROM material_bases WHERE status = 1 AND deleted = 0 AND id IN (",
            );
            for (i, mid) in chunk.iter().enumerate() {
                if i > 0 {
                    q.push(", ");
                }
                q.push_bind(mid.clone());
            }
            q.push(")");
            let rows: Vec<String> = q
                .build_query_scalar()
                .fetch_all(&self.pool)
                .await
                .map_err(db_err)?;
            base_ids.extend(rows);
        }
        if base_ids.is_empty() {
            return Err(DomainError::BadRequest("所选物资不存在或已停用".into()));
        }
        let existing: Vec<String> = sqlx::query_scalar(
            "SELECT material_base_id FROM contract_material_pools WHERE contract_id = ?",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let has: HashSet<String> = existing.into_iter().collect();
        let mut max_sort = has.len() as i64;
        let mut added = 0i64;
        let now = now_ms();
        for bid in &base_ids {
            if has.contains(bid) {
                continue;
            }
            max_sort += 1;
            let pid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO contract_material_pools (id, contract_id, material_base_id, sort_order, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(&pid)
            .bind(contract_id)
            .bind(bid)
            .bind(max_sort)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            added += 1;
        }
        Ok(json!({ "added": added, "skipped": (base_ids.len() as i64) - added }))
    }

    pub async fn pool_remove(
        &self,
        contract_id: &str,
        pool_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<bool> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "修改合同物资清单")
            .await?;
        let res = sqlx::query(
            "DELETE FROM contract_material_pools WHERE id = ? AND contract_id = ?",
        )
        .bind(pool_id)
        .bind(contract_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::NotFound("物料不存在".into()));
        }
        Ok(true)
    }

    pub async fn draft_material_list(
        &self,
        contract_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<Vec<ContractDraftMaterial>> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        let rows = sqlx::query(
            "SELECT d.id, d.contract_id, d.material_base_id, d.seq_no, d.unit, d.qty, d.price_before_tax, d.tax_rate_pct, d.price_with_tax, d.total_with_tax, d.remark, d.sort_order, d.created_at, d.updated_at, m.name, m.spec
             FROM contract_draft_materials d
             LEFT JOIN material_bases m ON m.id = d.material_base_id
             WHERE d.contract_id = ?
             ORDER BY d.sort_order ASC",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                let ca: i64 = r.try_get("created_at").unwrap_or(0);
                let ua: i64 = r.try_get("updated_at").unwrap_or(0);
                let qty: Option<f64> = r.try_get("qty").ok().flatten();
                let price_before_tax: Option<f64> = r.try_get("price_before_tax").ok().flatten();
                let tax_rate_pct: Option<f64> = r
                    .try_get::<Option<f64>, _>("tax_rate_pct")
                    .ok()
                    .flatten()
                    .or(c.tax_rate_pct);
                let price_with_tax: Option<f64> = r
                    .try_get::<Option<f64>, _>("price_with_tax")
                    .ok()
                    .flatten()
                    .or_else(|| {
                        match (price_before_tax, tax_rate_pct) {
                            (Some(p), Some(tr)) => calc_price_with_tax_opt(Some(p), Some(tr)),
                            (Some(p), None) => Some(p),
                            _ => None,
                        }
                    });
                let total_with_tax: Option<f64> = r
                    .try_get::<Option<f64>, _>("total_with_tax")
                    .ok()
                    .flatten()
                    .or_else(|| match (qty, price_with_tax) {
                        (Some(q), Some(p)) => calc_total_with_tax_opt(Some(p), Some(q), 2),
                        _ => None,
                    });
                ContractDraftMaterial {
                    id: r.try_get("id").unwrap_or_default(),
                    contract_id: r.try_get("contract_id").unwrap_or_default(),
                    material_base_id: r.try_get("material_base_id").unwrap_or_default(),
                    seq_no: r.try_get("seq_no").ok().flatten(),
                    unit: r.try_get("unit").ok().flatten(),
                    qty,
                    price_before_tax,
                    tax_rate_pct,
                    price_with_tax,
                    total_with_tax,
                    remark: r.try_get("remark").ok().flatten(),
                    sort_order: r.try_get("sort_order").unwrap_or(0),
                    created_at: fmt_ms(ca),
                    updated_at: fmt_ms(ua),
                    name: r.try_get("name").ok().flatten(),
                    spec: r.try_get("spec").ok().flatten(),
                }
            })
            .collect())
    }

    pub async fn draft_material_derive(
        &self,
        contract_id: &str,
        material_base_ids: &[String],
        project_id: Option<&str>,
    ) -> DomainResult<Value> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "修改合同清单")
            .await?;
        if material_base_ids.is_empty() {
            return Err(DomainError::BadRequest(
                "请先在「物料编码清单」中勾选物资".into(),
            ));
        }
        let mut pool_ids: Vec<String> = Vec::new();
        for chunk in material_base_ids.chunks(500) {
            let mut q = QueryBuilder::<Sqlite>::new(
                "SELECT material_base_id FROM contract_material_pools WHERE contract_id = ",
            );
            q.push_bind(contract_id.to_string());
            q.push(" AND material_base_id IN (");
            for (i, mid) in chunk.iter().enumerate() {
                if i > 0 {
                    q.push(", ");
                }
                q.push_bind(mid.clone());
            }
            q.push(") ORDER BY sort_order ASC");
            let rows: Vec<String> = q
                .build_query_scalar()
                .fetch_all(&self.pool)
                .await
                .map_err(db_err)?;
            pool_ids.extend(rows);
        }
        if pool_ids.is_empty() {
            return Err(DomainError::BadRequest(
                "所选物资不在本合同的物料编码清单中".into(),
            ));
        }
        let existing = sqlx::query(
            "SELECT material_base_id, sort_order FROM contract_draft_materials WHERE contract_id = ?",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let has: HashSet<String> = existing
            .iter()
            .filter_map(|r| r.try_get::<String, _>("material_base_id").ok())
            .collect();
        let mut max_sort = existing
            .iter()
            .filter_map(|r| r.try_get::<i64, _>("sort_order").ok())
            .max()
            .unwrap_or(0);
        let mut added = 0i64;
        let now = now_ms();
        for mid in &pool_ids {
            if has.contains(mid) {
                continue;
            }
            max_sort += 1;
            let did = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO contract_draft_materials (id, contract_id, material_base_id, seq_no, unit, tax_rate_pct, sort_order, remark, created_at, updated_at) VALUES (?, ?, ?, ?, '', ?, ?, '由物料编码清单派生', ?, ?)",
            )
            .bind(&did)
            .bind(contract_id)
            .bind(mid)
            .bind(max_sort)
            .bind(c.tax_rate_pct)
            .bind(max_sort)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            added += 1;
        }
        Ok(json!({ "added": added, "skipped": (pool_ids.len() as i64) - added }))
    }

    pub async fn draft_material_save(
        &self,
        contract_id: &str,
        rows: &[Value],
        project_id: Option<&str>,
    ) -> DomainResult<Value> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "修改合同清单")
            .await?;

        let row_ids: Vec<String> = rows
            .iter()
            .filter_map(|r| str_field(r, "id"))
            .collect();
        if !row_ids.is_empty() {
            let mut owned_cnt: i64 = 0;
            for chunk in row_ids.chunks(500) {
                let mut q = QueryBuilder::<Sqlite>::new(
                    "SELECT COUNT(*) FROM contract_draft_materials WHERE contract_id = ",
                );
                q.push_bind(contract_id.to_string());
                q.push(" AND id IN (");
                for (i, rid) in chunk.iter().enumerate() {
                    if i > 0 {
                        q.push(", ");
                    }
                    q.push_bind(rid.clone());
                }
                q.push(")");
                owned_cnt += q
                    .build_query_scalar::<i64>()
                    .fetch_one(&self.pool)
                    .await
                    .map_err(db_err)?;
            }
            if owned_cnt != row_ids.len() as i64 {
                return Err(DomainError::NotFound("清单行不存在".into()));
            }
        }

        let unit_opts = self.b2_dict_options("measurement_unit", None).await;
        let now = now_ms();
        let mut saved = 0i64;
        for (i, r) in rows.iter().enumerate() {
            let Some(rid) = str_field(r, "id") else {
                continue;
            };
            let raw_unit = opt_str(r, "unit").unwrap_or_default();
            let unit = if raw_unit.is_empty() {
                String::new()
            } else if !unit_opts.is_empty() {
                if let Some((_, uname, _)) = unit_opts
                    .iter()
                    .find(|(uc, un, _)| uc == &raw_unit || un == &raw_unit)
                {
                    uname.clone()
                } else {
                    return Err(DomainError::BadRequest(
                        "计量单位不在字典范围内，请先在字典管理中添加".into(),
                    ));
                }
            } else {
                raw_unit
            };
            let qty = json_num(r.get("qty"));
            let price_before = json_num(r.get("priceBeforeTax"));
            let tax = c.tax_rate_pct;
            let pwt = calc_price_with_tax_opt(price_before, tax.or(Some(0.0)));
            let twt = calc_total_with_tax_opt(pwt, qty, 4);
            let seq_no = json_i64(r.get("seqNo")).unwrap_or((i + 1) as i64);
            let sort_order = json_i64(r.get("sortOrder")).unwrap_or((i + 1) as i64);
            let remark = opt_str(r, "remark");
            sqlx::query(
                "UPDATE contract_draft_materials SET seq_no = ?, unit = ?, qty = ?, price_before_tax = ?, tax_rate_pct = ?, price_with_tax = ?, total_with_tax = ?, remark = ?, sort_order = ?, updated_at = ? WHERE id = ? AND contract_id = ?",
            )
            .bind(seq_no)
            .bind(&unit)
            .bind(qty)
            .bind(price_before)
            .bind(tax)
            .bind(pwt)
            .bind(twt)
            .bind(&remark)
            .bind(sort_order)
            .bind(now)
            .bind(&rid)
            .bind(contract_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
            saved += 1;
        }
        Ok(json!({ "saved": saved }))
    }

    pub async fn draft_material_remove(
        &self,
        contract_id: &str,
        row_id: &str,
        project_id: Option<&str>,
    ) -> DomainResult<bool> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "修改合同清单")
            .await?;
        let res = sqlx::query(
            "DELETE FROM contract_draft_materials WHERE id = ? AND contract_id = ?",
        )
        .bind(row_id)
        .bind(contract_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::NotFound("清单行不存在".into()));
        }
        Ok(true)
    }

    pub async fn sync_draft_tax_from_contract(&self, contract_id: &str) -> DomainResult<()> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Ok(());
        };
        let pct = c.tax_rate_pct;
        let rows = sqlx::query(
            "SELECT id, price_before_tax, qty FROM contract_draft_materials WHERE contract_id = ?",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let now = now_ms();
        for r in rows {
            let rid: String = r.try_get("id").unwrap_or_default();
            let pb: Option<f64> = r.try_get("price_before_tax").ok().flatten();
            let qty: Option<f64> = r.try_get("qty").ok().flatten();
            let pwt = calc_price_with_tax_opt(pb, pct.or(Some(0.0)));
            let twt = calc_total_with_tax_opt(pwt, qty, 4);
            sqlx::query(
                "UPDATE contract_draft_materials SET tax_rate_pct = ?, price_with_tax = ?, total_with_tax = ?, updated_at = ? WHERE id = ?",
            )
            .bind(pct)
            .bind(pwt)
            .bind(twt)
            .bind(now)
            .bind(&rid)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(())
    }

    pub(super) async fn b2_derive_contract_materials(
        &self,
        contract_id: &str,
        material_ids: &[String],
    ) -> DomainResult<()> {
        let mut bases = Vec::new();
        for chunk in material_ids.chunks(500) {
            let mut q = QueryBuilder::<Sqlite>::new(
                "SELECT id, unit FROM material_bases WHERE status = 1 AND deleted = 0 AND id IN (",
            );
            for (i, mid) in chunk.iter().enumerate() {
                if i > 0 {
                    q.push(", ");
                }
                q.push_bind(mid.clone());
            }
            q.push(")");
            let rows = q.build().fetch_all(&self.pool).await.map_err(db_err)?;
            bases.extend(rows);
        }
        if bases.is_empty() {
            return Ok(());
        }
        let now = now_ms();
        sqlx::query("DELETE FROM contract_materials WHERE contract_id = ?")
            .bind(contract_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        for (i, b) in bases.iter().enumerate() {
            let bid: String = b.try_get("id").unwrap_or_default();
            let unit: String = b.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default();
            let cid = Uuid::new_v4().simple().to_string();
            sqlx::query(
                "INSERT INTO contract_materials (id, contract_id, material_base_id, unit, sort_order, remark, version, synced, deleted, created_at, updated_at) VALUES (?, ?, ?, ?, ?, '由物资基础库派生', 0, 0, 0, ?, ?)",
            )
            .bind(&cid)
            .bind(contract_id)
            .bind(&bid)
            .bind(&unit)
            .bind((i + 1) as i64)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(())
    }

    pub async fn publish_contract(&self, contract_id: &str, project_id: Option<&str>) -> DomainResult<Value> {
        let Some(c) = self.get_contract(contract_id).await? else {
            return Err(DomainError::NotFound("合同不存在".into()));
        };
        if let Some(pid) = project_id {
            if c.project_id != pid {
                return Err(DomainError::NotFound("合同不存在".into()));
            }
        }
        self.assert_contract_writable(Some(contract_id), "发布合同")
            .await?;
        if c.status.as_deref() == Some("SIGNED") {
            return Err(DomainError::BadRequest(
                "合同已签章，不能重新发布；如需修改请先驳回为「合同起草」".into(),
            ));
        }
        if c.template_id.as_deref().unwrap_or("").is_empty() {
            return Err(DomainError::BadRequest("请先在基础信息中选择合同模板".into()));
        }

        let drafts = self.draft_material_list(contract_id, None).await?;
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM contract_materials WHERE contract_id = ?")
            .bind(contract_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        for (i, d) in drafts.iter().enumerate() {
            let mid = Uuid::new_v4().simple().to_string();
            let sort_order = if d.sort_order > 0 { d.sort_order } else { (i + 1) as i64 };
            sqlx::query(
                "INSERT INTO contract_materials (id, contract_id, material_base_id, unit, qty, price_before_tax, tax_rate_pct, price_with_tax, total_with_tax, remark, sort_order, version, synced, deleted, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, 0, ?, ?)",
            )
            .bind(&mid)
            .bind(contract_id)
            .bind(&d.material_base_id)
            .bind(d.unit.as_deref().unwrap_or(""))
            .bind(d.qty)
            .bind(d.price_before_tax)
            .bind(d.tax_rate_pct)
            .bind(d.price_with_tax)
            .bind(d.total_with_tax)
            .bind(&d.remark)
            .bind(sort_order)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        sqlx::query(
            "UPDATE contracts SET status = 'APPROVING', version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(contract_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;

        if let Some(ref tid) = c.task_id {
            let _ = self.sync_contract_status(tid).await;
        }

        let mut resp = json!({
            "pushed": drafts.len(),
            "status": "APPROVING",
        });

        if c.is_supplement.as_deref() == Some("Y") {
            if let Some(ref pid_c) = c.parent_contract_id {
                let supp_rows = self.load_contract_material_delta_rows(contract_id).await?;
                let parent_rows = self.load_contract_material_delta_rows(pid_c).await?;
                let (chg_amt, chg_qty) =
                    compute_supplement_delta(c.supplement_type_code.as_deref(), &supp_rows, &parent_rows);
                sqlx::query(
                    "UPDATE contracts SET change_amount = ?, change_qty = ?, version = version + 1, synced = 0, updated_at = ? WHERE id = ?",
                )
                .bind(chg_amt)
                .bind(chg_qty)
                .bind(now_ms())
                .bind(contract_id)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
                resp["changeAmount"] = json!(chg_amt);
                resp["changeQty"] = json!(chg_qty);
            }
        }
        Ok(resp)
    }

    pub(super) async fn load_contract_material_delta_rows(
        &self,
        contract_id: &str,
    ) -> DomainResult<Vec<(String, Option<f64>, Option<f64>, Option<f64>)>> {
        let rows = sqlx::query(
            "SELECT material_base_id, qty, price_with_tax, total_with_tax FROM contract_materials WHERE contract_id = ? AND deleted = 0",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows
            .iter()
            .map(|r| {
                (
                    r.try_get("material_base_id").unwrap_or_default(),
                    r.try_get("qty").ok().flatten(),
                    r.try_get("price_with_tax").ok().flatten(),
                    r.try_get("total_with_tax").ok().flatten(),
                )
            })
            .collect())
    }

    // ==================== ContractExt ====================

}
