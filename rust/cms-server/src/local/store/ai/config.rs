use super::*;

// ---------- SQLite 元数据自省辅助 ----------

pub(super) fn register_tx_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}


impl LocalStore {

    pub async fn table_exists(&self, table: &str) -> bool {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name = ?",
        )
        .bind(table)
        .fetch_one(&self.pool)
        .await
        .unwrap_or(0);
        count > 0
    }

    pub async fn ai_table_columns(&self, table: &str) -> HashSet<String> {
        if !self.table_exists(table).await {
            return HashSet::new();
        }
        let sql = format!("PRAGMA table_info({})", table);
        let rows = sqlx::query(&sql)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();
        rows.into_iter()
            .filter_map(|r| r.try_get::<String, _>("name").ok())
            .collect()
    }

    // ---------- SysParam 读写与 AI Setting ----------

    pub async fn get_sys_params_map(&self) -> DomainResult<HashMap<String, String>> {
        if !self.table_exists("sys_params").await {
            return Ok(HashMap::new());
        }
        let cols = self.ai_table_columns("sys_params").await;
        let sql = if cols.contains("deleted") {
            "SELECT key, value FROM sys_params WHERE deleted = 0"
        } else {
            "SELECT key, value FROM sys_params"
        };
        let rows = sqlx::query(sql)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        let mut map = HashMap::new();
        for r in rows {
            let k: String = r.try_get("key").unwrap_or_default();
            let v: Option<String> = r.try_get("value").unwrap_or(None);
            if !k.is_empty() {
                map.insert(k, v.unwrap_or_default());
            }
        }
        Ok(map)
    }

    pub async fn get_ai_sys_param(&self, key: &str) -> DomainResult<Option<String>> {
        if !self.table_exists("sys_params").await {
            return Ok(None);
        }
        let cols = self.ai_table_columns("sys_params").await;
        let sql = if cols.contains("deleted") {
            "SELECT value FROM sys_params WHERE key = ? AND deleted = 0"
        } else {
            "SELECT value FROM sys_params WHERE key = ?"
        };
        let val: Option<Option<String>> = sqlx::query_scalar(sql)
            .bind(key)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(val.flatten())
    }

    pub async fn set_sys_params_many(
        &self,
        writes: &[(String, String)],
        remark: &str,
    ) -> DomainResult<()> {
        let now = now_ms();
        let cols = self.ai_table_columns("sys_params").await;
        let has_sync = cols.contains("version") && cols.contains("synced") && cols.contains("deleted");
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for (k, v) in writes {
            let id = Uuid::new_v4().to_string();
            if has_sync {
                let res = sqlx::query(
                    r#"UPDATE sys_params
                       SET value = ?,
                           remark = ?,
                           version = version + 1,
                           synced = 0,
                           deleted = 0,
                           updated_at = ?
                       WHERE key = ?"#,
                )
                .bind(v)
                .bind(remark)
                .bind(now)
                .bind(k)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                if res.rows_affected() == 0 {
                    sqlx::query(
                        r#"INSERT INTO sys_params (id, key, value, remark, version, synced, deleted, created_at, updated_at)
                           VALUES (?, ?, ?, ?, 0, 0, 0, ?, ?)"#,
                    )
                    .bind(id)
                    .bind(k)
                    .bind(v)
                    .bind(remark)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
                }
            } else {
                let res = sqlx::query(
                    r#"UPDATE sys_params
                       SET value = ?,
                           remark = ?,
                           updated_at = ?
                       WHERE key = ?"#,
                )
                .bind(v)
                .bind(remark)
                .bind(now)
                .bind(k)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                if res.rows_affected() == 0 {
                    sqlx::query(
                        r#"INSERT INTO sys_params (id, key, value, remark, created_at, updated_at)
                           VALUES (?, ?, ?, ?, ?, ?)"#,
                    )
                    .bind(id)
                    .bind(k)
                    .bind(v)
                    .bind(remark)
                    .bind(now)
                    .bind(now)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
                }
            }
        }
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }

    pub async fn ai_stored_settings(&self) -> DomainResult<AiStoredSettings> {
        let all = self.get_sys_params_map().await?;
        let enabled_raw = all
            .get("ai.enabled")
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let enabled = match enabled_raw.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        };
        let api_key = all
            .get("ai.apiKey")
            .map(|raw| {
                let t = raw.trim();
                if t.is_empty() {
                    String::new()
                } else {
                    unprotect_secret(t).unwrap_or_default()
                }
            })
            .unwrap_or_default();
        let mut models = HashMap::new();
        for p in AI_PURPOSES {
            let pk = ai_purpose_param_key(p.code);
            let v = all.get(&pk).map(|s| s.trim().to_string()).unwrap_or_default();
            models.insert(p.code.to_string(), v);
        }
        Ok(AiStoredSettings {
            enabled,
            base_url: all.get("ai.baseUrl").map(|s| s.trim().to_string()).unwrap_or_default(),
            api_key,
            model: all.get("ai.model").map(|s| s.trim().to_string()).unwrap_or_default(),
            models,
        })
    }

    pub async fn ai_resolve_config(&self) -> DomainResult<AiConfig> {
        let stored = self.ai_stored_settings().await?;
        Ok(read_ai_config(&stored))
    }

    pub async fn ai_setting_view(&self) -> DomainResult<AiSettingView> {
        let stored = self.ai_stored_settings().await?;
        let cfg = read_ai_config(&stored);
        let env_cfg = read_ai_config(&AiStoredSettings::default());
        let env_configured =
            !env_cfg.base_url.is_empty() && !env_cfg.api_key.is_empty() && !env_cfg.model.is_empty();

        let has_env = |k: &str| !std::env::var(k).unwrap_or_default().trim().is_empty();
        let source = AiSettingSource {
            enabled: if stored.enabled.is_some() {
                "db"
            } else if has_env("AI_ENABLED") {
                "env"
            } else {
                "default"
            }
            .into(),
            base_url: if !stored.base_url.is_empty() {
                "db"
            } else if has_env("AI_BASE_URL") {
                "env"
            } else {
                "default"
            }
            .into(),
            model: if !stored.model.is_empty() {
                "db"
            } else if has_env("AI_MODEL") {
                "env"
            } else {
                "default"
            }
            .into(),
            api_key: if !stored.api_key.is_empty() {
                "db"
            } else if has_env("AI_API_KEY") {
                "env"
            } else {
                "none"
            }
            .into(),
        };

        let mut missing = Vec::new();
        if cfg.base_url.is_empty() {
            missing.push("接口地址");
        }
        if cfg.api_key.is_empty() {
            missing.push("API Key");
        }
        if cfg.model.is_empty() {
            missing.push("模型名");
        }

        let purposes: Vec<AiSettingPurposeView> = AI_PURPOSES
            .iter()
            .map(|p| AiSettingPurposeView {
                code: p.code.into(),
                name: p.name.into(),
                desc: p.desc.into(),
                model: cfg.models.get(p.code).cloned().unwrap_or_default(),
                source: cfg
                    .model_sources
                    .get(p.code)
                    .cloned()
                    .unwrap_or_else(|| "default".into()),
                stored: stored.models.get(p.code).cloned().unwrap_or_default(),
            })
            .collect();

        let hint = if !missing.is_empty() {
            format!(
                "还缺 {}，填完并保存后 AI 功能即可使用",
                missing.join(" / ")
            )
        } else if cfg.enabled {
            let own: Vec<String> = purposes
                .iter()
                .filter(|p| p.source != "default")
                .map(|p| format!("{}={}", p.name, p.model))
                .collect();
            let suffix = if own.is_empty() {
                "（各用途均跟随全局模型）".to_string()
            } else {
                format!("（{} 个用途单独指定：{}）", own.len(), own.join("、"))
            };
            format!(
                "已启用，全局模型 {}{}{}",
                cfg.model,
                if source.api_key == "env" {
                    "（密钥来自环境变量）"
                } else {
                    ""
                },
                suffix
            )
        } else {
            "配置齐全但已停用：打开上方开关即可恢复使用".to_string()
        };

        Ok(AiSettingView {
            enabled: cfg.enabled,
            model: cfg.model,
            base_url: cfg.base_url,
            api_key_saved: !cfg.api_key.is_empty(),
            source,
            env_configured,
            hint,
            purposes,
        })
    }

    pub async fn ai_setting_save(&self, input: &Value) -> DomainResult<AiSettingView> {
        let mut writes: Vec<(String, String)> = Vec::new();
        if let Some(b) = input.get("enabled").and_then(|v| v.as_bool()) {
            writes.push((
                "ai.enabled".into(),
                if b { "true" } else { "false" }.into(),
            ));
        }
        if let Some(s) = input.get("baseUrl").and_then(|v| v.as_str()) {
            let trimmed = s.trim().to_string();
            if !trimmed.is_empty() {
                crate::local::ai_client::validate_ai_base_url(&trimmed)
                    .await
                    .map_err(DomainError::BadRequest)?;
            }
            writes.push(("ai.baseUrl".into(), trimmed));
        }
        if let Some(s) = input.get("model").and_then(|v| v.as_str()) {
            writes.push(("ai.model".into(), s.trim().to_string()));
        }
        if let Some(obj) = input.get("models").and_then(|v| v.as_object()) {
            for (code, val) in obj {
                if ai_purpose_meta(code).is_none() {
                    return Err(DomainError::BadRequest(format!("未知的 AI 用途：{}", code)));
                }
                if let Some(s) = val.as_str() {
                    writes.push((ai_purpose_param_key(code), s.trim().to_string()));
                }
            }
        }
        if let Some(s) = input.get("apiKey").and_then(|v| v.as_str()) {
            let raw = s.trim();
            let stored = if raw.is_empty() {
                String::new()
            } else {
                protect_secret(raw)
            };
            writes.push(("ai.apiKey".into(), stored));
        }

        if writes.is_empty() {
            return Err(DomainError::BadRequest("没有需要保存的内容".into()));
        }
        self.set_sys_params_many(&writes, "AI 信息登记（系统管理页面维护）")
            .await?;
        self.ai_setting_view().await
    }
}
