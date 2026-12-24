use super::*;

impl LocalStore {

    // ---------- AiEmbedding + 混合检索 (余弦 + 关键词 RRF) ----------

    pub async fn upsert_embedding_row(&self, item: &AiEmbedding) -> DomainResult<()> {
        let now = now_ms();
        let id = if item.id.is_empty() {
            Uuid::new_v4().to_string()
        } else {
            item.id.clone()
        };
        let vec_json = serde_json::to_string(&item.vector).unwrap_or_else(|_| "[]".into());
        sqlx::query(
            r#"INSERT INTO ai_embeddings (
                id, project_id, source, ref_id, chunk, content, model, dim, vector_json, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(project_id, source, ref_id, chunk, model) DO UPDATE SET
                content = excluded.content,
                dim = excluded.dim,
                vector_json = excluded.vector_json,
                updated_at = excluded.updated_at"#,
        )
        .bind(&id)
        .bind(&item.project_id)
        .bind(&item.source)
        .bind(&item.ref_id)
        .bind(item.chunk)
        .bind(&item.content)
        .bind(&item.model)
        .bind(item.dim)
        .bind(&vec_json)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn list_embedding_rows(
        &self,
        project_id: &str,
        source: &str,
    ) -> DomainResult<Vec<AiEmbedding>> {
        let rows = sqlx::query(
            r#"SELECT id, project_id, source, ref_id, chunk, content, model, dim, vector_json, created_at, updated_at
               FROM ai_embeddings WHERE project_id = ? AND source = ?"#,
        )
        .bind(project_id)
        .bind(source)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let vraw: String = r.try_get("vector_json").map_err(db_err)?;
            let vector: Vec<f64> = serde_json::from_str(&vraw).unwrap_or_default();
            let created: i64 = r.try_get("created_at").map_err(db_err)?;
            let updated: i64 = r.try_get("updated_at").map_err(db_err)?;
            out.push(AiEmbedding {
                id: r.try_get("id").map_err(db_err)?,
                project_id: r.try_get("project_id").map_err(db_err)?,
                source: r.try_get("source").map_err(db_err)?,
                ref_id: r.try_get("ref_id").map_err(db_err)?,
                chunk: r.try_get("chunk").map_err(db_err)?,
                content: r.try_get("content").map_err(db_err)?,
                model: r.try_get("model").map_err(db_err)?,
                dim: r.try_get("dim").map_err(db_err)?,
                vector,
                created_at: fmt_ms(created),
                updated_at: fmt_ms(updated),
            });
        }
        Ok(out)
    }

    pub async fn ai_reindex_source(
        &self,
        project_id: &str,
        source: &str,
    ) -> DomainResult<Value> {
        if source != "supplier" {
            return Ok(json!({
                "source": source,
                "total": 0,
                "written": false,
                "count": 0,
                "skippedReason": format!("不支持的来源域：{}", source),
            }));
        }
        let facts = self.load_supplier_profile_facts(project_id).await?;
        let mut items: Vec<(String, String)> = Vec::new();
        let mut seen = HashSet::new();
        for f in &facts {
            if !f.key.is_empty() && !f.label.is_empty() && seen.insert(f.key.clone()) {
                items.push((f.key.clone(), f.label.clone()));
            }
        }
        let total = items.len();
        if total == 0 {
            return Ok(json!({
                "source": source,
                "total": 0,
                "written": false,
                "count": 0,
                "skippedReason": "没有有效文本块",
            }));
        }

        let cfg = self.ai_resolve_config().await?;
        if !ai_embedding_enabled(&cfg) {
            // 即使未配向量模型，也写入内容以便关键词检索可命中（vector=[]）
            return Ok(json!({
                "source": source,
                "total": total,
                "written": false,
                "count": 0,
                "skippedReason": "未配置 embedding 模型或 AI 未启用",
            }));
        }

        let mut count = 0usize;
        for chunk in items.chunks(16) {
            let texts: Vec<String> = chunk.iter().map(|(_, c)| c.clone()).collect();
            let vecs = match embed_text(
                &cfg.base_url,
                &cfg.api_key,
                &cfg.embedding_model,
                cfg.timeout_ms,
                Some(cfg.embedding_dim),
                &texts,
            )
            .await
            {
                Ok(v) => v,
                Err(_) => continue,
            };
            for ((ref_id, content), vec) in chunk.iter().zip(vecs.into_iter()) {
                if vec.len() != cfg.embedding_dim {
                    continue;
                }
                let emb = AiEmbedding {
                    id: String::new(),
                    project_id: project_id.to_string(),
                    source: source.to_string(),
                    ref_id: ref_id.clone(),
                    chunk: 0,
                    content: content.clone(),
                    model: cfg.embedding_model.clone(),
                    dim: cfg.embedding_dim as i64,
                    vector: vec,
                    created_at: String::new(),
                    updated_at: String::new(),
                };
                self.upsert_embedding_row(&emb).await?;
                count += 1;
            }
        }

        Ok(json!({
            "source": source,
            "total": total,
            "written": true,
            "count": count,
        }))
    }

    pub async fn ai_semantic_search(
        &self,
        project_id: &str,
        source: &str,
        query: &str,
        limit: usize,
    ) -> DomainResult<Value> {
        let project_id = project_id.trim();
        let source = source.trim();
        let query = query.trim();
        if project_id.is_empty() || source.is_empty() || query.is_empty() {
            return Ok(json!({
                "hits": [],
                "vectorUsed": false,
                "note": "projectId / source / query 不能为空",
            }));
        }
        let limit = limit.clamp(1, 200);
        let cand_limit = (limit * 4).min(200);
        let cfg = self.ai_resolve_config().await?;
        let can_vec = ai_embedding_enabled(&cfg);

        let rows = self.list_embedding_rows(project_id, source).await?;

        let mut vector_used = false;
        let mut note: Option<String> = None;
        let mut vec_ranked: Vec<(String, i64, String, Option<f64>)> = Vec::new();

        if can_vec {
            match embed_text(
                &cfg.base_url,
                &cfg.api_key,
                &cfg.embedding_model,
                cfg.timeout_ms,
                Some(cfg.embedding_dim),
                &[query.to_string()],
            )
            .await
            {
                Ok(mut vecs) if !vecs.is_empty() => {
                    let qvec = vecs.remove(0);
                    let mut scored: Vec<(f64, &AiEmbedding)> = rows
                        .iter()
                        .filter(|r| r.model == cfg.embedding_model && r.vector.len() == qvec.len())
                        .map(|r| (cosine_similarity(&qvec, &r.vector), r))
                        .collect();
                    scored.sort_by(|a, b| {
                        b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal)
                    });
                    for (sim, r) in scored.into_iter().take(cand_limit) {
                        vec_ranked.push((r.ref_id.clone(), r.chunk, r.content.clone(), Some(sim)));
                    }
                    vector_used = true;
                }
                Ok(_) => {
                    note = Some("向量化返回空向量，已降级为关键词".into());
                }
                Err(e) => {
                    note = Some(format!("向量检索失败，已降级为关键词：{}", e.message));
                }
            }
        } else {
            note = Some("未配置 embedding 模型，语义检索已降级为关键词".into());
        }

        // 关键词路：从 ai_embeddings 匹配；若索引为空且 source == "supplier"，兜底匹配 suppliers 表
        let q_lower = query.to_ascii_lowercase();
        let mut kw_ranked: Vec<(String, i64, String)> = rows
            .iter()
            .filter(|r| r.content.to_ascii_lowercase().contains(&q_lower))
            .map(|r| (r.ref_id.clone(), r.chunk, r.content.clone()))
            .collect();
        if kw_ranked.is_empty() && rows.is_empty() && source == "supplier" {
            let sups = self.load_supplier_profile_facts(project_id).await?;
            let mut seen = HashSet::new();
            for s in sups {
                if s.label.to_ascii_lowercase().contains(&q_lower) && seen.insert(s.key.clone()) {
                    kw_ranked.push((s.key, 0, s.label));
                }
            }
        }
        kw_ranked.sort_by_key(|x| x.2.len());
        kw_ranked.truncate(cand_limit);

        // RRF (k = 60)
        #[derive(Default)]
        struct AccHit {
            ref_id: String,
            chunk: i64,
            content: String,
            similarity: Option<f64>,
            score: f64,
            in_vec: bool,
            in_kw: bool,
        }
        let mut acc: HashMap<String, AccHit> = HashMap::new();
        for (rank, (ref_id, chunk, content, sim)) in vec_ranked.into_iter().enumerate() {
            let key = format!("{}#{}", ref_id, chunk);
            let e = acc.entry(key).or_insert_with(|| AccHit {
                ref_id,
                chunk,
                content,
                similarity: sim,
                ..Default::default()
            });
            e.score += 1.0 / (60.0 + (rank + 1) as f64);
            e.in_vec = true;
            if e.similarity.is_none() {
                e.similarity = sim;
            }
        }
        for (rank, (ref_id, chunk, content)) in kw_ranked.into_iter().enumerate() {
            let key = format!("{}#{}", ref_id, chunk);
            let e = acc.entry(key).or_insert_with(|| AccHit {
                ref_id,
                chunk,
                content,
                similarity: None,
                ..Default::default()
            });
            e.score += 1.0 / (60.0 + (rank + 1) as f64);
            e.in_kw = true;
        }

        let mut list: Vec<AccHit> = acc.into_values().collect();
        list.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.ref_id.cmp(&b.ref_id))
        });
        list.truncate(limit);

        let hits: Vec<Value> = list
            .into_iter()
            .map(|h| {
                let via = match (h.in_vec, h.in_kw) {
                    (true, true) => "both",
                    (true, false) => "vector",
                    _ => "keyword",
                };
                json!({
                    "refId": h.ref_id,
                    "chunk": h.chunk,
                    "content": h.content,
                    "similarity": h.similarity,
                    "score": h.score,
                    "via": via,
                })
            })
            .collect();

        Ok(json!({
            "hits": hits,
            "vectorUsed": vector_used,
            "note": note,
        }))
    }
}



pub fn cosine_similarity(a: &[f64], b: &[f64]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let n = a.len().min(b.len());
    let mut dot = 0.0;
    let mut na = 0.0;
    let mut nb = 0.0;
    for i in 0..n {
        dot += a[i] * b[i];
        na += a[i] * a[i];
        nb += b[i] * b[i];
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom == 0.0 {
        0.0
    } else {
        dot / denom
    }
}

impl AiEmbeddingRepo for LocalStore {
    async fn upsert_embedding(&self, item: &AiEmbedding) -> DomainResult<()> {
        self.upsert_embedding_row(item).await
    }

    async fn list_embeddings(
        &self,
        project_id: &str,
        source: &str,
    ) -> DomainResult<Vec<AiEmbedding>> {
        self.list_embedding_rows(project_id, source).await
    }
}