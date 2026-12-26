//! Prisma 72 个模型的静态元数据注册表与基于模型名的白名单通用 SQL 辅助。
//! 所有表名、列名均从 `prisma-models.json`（编译期内嵌）查表得出，值一律走 `bind` 参数化。

use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnMeta {
    pub field: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub optional: bool,
    pub id: bool,
    pub updated_at: bool,
    pub has_default: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelMeta {
    pub name: String,
    pub columns: Vec<ColumnMeta>,
}

static MODELS_JSON: &str = include_str!("prisma-models.json");
static MODELS_CACHE: std::sync::OnceLock<Vec<ModelMeta>> = std::sync::OnceLock::new();

pub fn all_models() -> &'static [ModelMeta] {
    MODELS_CACHE.get_or_init(|| serde_json::from_str(MODELS_JSON).unwrap_or_default())
}

pub fn find_model(name: &str) -> Option<&'static ModelMeta> {
    all_models().iter().find(|m| m.name == name)
}

pub fn has_column(m: &ModelMeta, field: &str) -> bool {
    m.columns.iter().any(|c| c.field == field)
}

/// 校验列名属于模型字段白名单；返回带双引号的安全标识符 `"field"`。
pub fn quote_col(m: &ModelMeta, field: &str) -> Option<String> {
    if m.columns.iter().any(|c| c.field == field) {
        Some(format!("\"{}\"", field))
    } else {
        None
    }
}

pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn json_to_string(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// 分页参数解析（对齐 NestJS `paginate`）。
pub fn paginate(q: &HashMap<String, String>) -> (i64, i64, i64) {
    let page = q
        .get("page")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 1.0)
        .map(|v| (v.floor().min(1_000_000.0)) as i64)
        .unwrap_or(1);
    let ps = q
        .get("pageSize")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| (v.floor().min(500.0) as i64).max(1))
        .unwrap_or(20);
    (page, ps, page.saturating_sub(1).saturating_mul(ps))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paginate_clamps_non_finite_and_zero_page_size() {
        let mut q = HashMap::new();
        q.insert("page".into(), "inf".into());
        q.insert("pageSize".into(), "0.5".into());
        assert_eq!(paginate(&q), (1, 1, 0));

        q.insert("page".into(), "1e20".into());
        q.insert("pageSize".into(), "9999".into());
        assert_eq!(paginate(&q), (1_000_000, 500, 499_999_500));
    }
}
