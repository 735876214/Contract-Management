//! 月度/年度聚合原语（对齐 `packages/calc/src/aggregate.ts`）。

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Deserialize;

use crate::{money, numeric, time};

/// 前端提取字段后传入的聚合行。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthAmountRow {
    pub month_str: Option<String>,
    pub month_ms: Option<f64>,
    pub amount: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MonthAmountInput {
    pub month_str: Option<String>,
    pub month_ms: Option<f64>,
    #[serde(default)]
    pub amount: serde_json::Value,
}

fn json_val_to_opt_str(v: serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(if b { "1".into() } else { "0".into() }),
        _ => None,
    }
}

fn parse_month_amount_rows(rows_json: &str) -> Vec<MonthAmountRow> {
    let raw: Vec<Option<MonthAmountInput>> = serde_json::from_str(rows_json).unwrap_or_default();
    raw.into_iter()
        .flatten()
        .map(|r| MonthAmountRow {
            month_str: r.month_str,
            month_ms: r.month_ms,
            amount: json_val_to_opt_str(r.amount),
        })
        .collect()
}

/// 任意来源 → 规范月份键 `YYYY-MM`。
pub fn canonical_month_key(
    value: Option<&str>,
    epoch_ms: Option<f64>,
    tz_offset_min: i32,
) -> Option<String> {
    if let Some(ms) = epoch_ms {
        return time::month_key(Some(ms), tz_offset_min);
    }
    let raw = value?;
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    time::parse_month_key(Some(s)).or_else(|| time::period_month_key(Some(s)))
}

/// 月份键去重并排序；`unknown_first` 为 `true` 时将空串排在最前。
pub fn sort_month_keys(keys: &[String], unknown_first: bool) -> Vec<String> {
    let mut seen = HashSet::with_capacity(keys.len());
    let mut unique = Vec::with_capacity(keys.len());
    for k in keys {
        if seen.insert(k.clone()) {
            unique.push(k.clone());
        }
    }
    unique.sort_by(|a, b| {
        let ord = time::compare_month_key(Some(a.as_str()), Some(b.as_str()));
        if ord < 0 {
            std::cmp::Ordering::Less
        } else if ord > 0 {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    if !unknown_first {
        return unique;
    }
    let mut out = Vec::with_capacity(unique.len());
    for k in &unique {
        if k.is_empty() {
            out.push(k.clone());
        }
    }
    for k in unique {
        if !k.is_empty() {
            out.push(k);
        }
    }
    out
}

/// 将有序 `(key, value)` 列表序列化为保持键顺序的 JSON 对象字符串。
fn ordered_pairs_to_json(pairs: &[(String, f64)]) -> String {
    let mut out = String::from("{");
    for (idx, (k, v)) in pairs.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let k_json = serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_string());
        let val = if *v == 0.0 { 0.0 } else { *v };
        let v_json = serde_json::to_string(&val).unwrap_or_else(|_| "0".to_string());
        out.push_str(&k_json);
        out.push(':');
        out.push_str(&v_json);
    }
    out.push('}');
    out
}

/// 按月份分组求和；每月结果收敛精度，键按时间升序返回。
pub fn group_sum_by_month(
    rows: &[MonthAmountRow],
    keep_unknown: bool,
    unknown_first: bool,
    digits: i32,
) -> Vec<(String, f64)> {
    let mut acc: HashMap<String, f64> = HashMap::new();
    for row in rows {
        let canonical = canonical_month_key(row.month_str.as_deref(), row.month_ms, 0);
        if canonical.is_none() && !keep_unknown {
            continue;
        }
        let key = canonical.unwrap_or_default();
        let amt = row.amount.as_deref().and_then(numeric::num).unwrap_or(0.0);
        let prev = acc.get(&key).copied().unwrap_or(0.0);
        let next = money::round(Some(prev + amt), digits).unwrap_or(0.0);
        acc.insert(key, next);
    }
    let keys: Vec<String> = acc.keys().cloned().collect();
    let ordered = sort_month_keys(&keys, unknown_first);
    ordered
        .into_iter()
        .map(|k| {
            let v = acc.get(&k).copied().unwrap_or(0.0);
            (k, v)
        })
        .collect()
}

/// 兼容 `groupSumByMonth`（带时区偏移）。
pub fn group_sum_by_month_tz(
    rows: &[MonthAmountRow],
    keep_unknown: bool,
    unknown_first: bool,
    digits: i32,
    tz_offset_min: i32,
) -> Vec<(String, f64)> {
    let mut acc: HashMap<String, f64> = HashMap::new();
    for row in rows {
        let canonical = canonical_month_key(row.month_str.as_deref(), row.month_ms, tz_offset_min);
        if canonical.is_none() && !keep_unknown {
            continue;
        }
        let key = canonical.unwrap_or_default();
        let amt = row.amount.as_deref().and_then(numeric::num).unwrap_or(0.0);
        let prev = acc.get(&key).copied().unwrap_or(0.0);
        let next = money::round(Some(prev + amt), digits).unwrap_or(0.0);
        acc.insert(key, next);
    }
    let keys: Vec<String> = acc.keys().cloned().collect();
    let ordered = sort_month_keys(&keys, unknown_first);
    ordered
        .into_iter()
        .map(|k| {
            let v = acc.get(&k).copied().unwrap_or(0.0);
            (k, v)
        })
        .collect()
}

/// 月度金额 → 逐月开累（每一步都收敛精度）。
pub fn cumulative_sum_by_month(
    monthly: &HashMap<String, Option<String>>,
    unknown_first: bool,
    digits: i32,
) -> Vec<(String, f64)> {
    let keys: Vec<String> = monthly.keys().cloned().collect();
    let ordered = sort_month_keys(&keys, unknown_first);
    let mut out = Vec::with_capacity(ordered.len());
    let mut cum = 0.0;
    for key in ordered {
        let val = monthly
            .get(&key)
            .and_then(|opt| opt.as_deref())
            .and_then(numeric::num)
            .unwrap_or(0.0);
        cum = money::round(Some(cum + val), digits).unwrap_or(0.0);
        out.push((key, cum));
    }
    out
}

/// 按年份分组求和；无法识别月份的行丢弃。
pub fn group_sum_by_year(
    rows: &[MonthAmountRow],
    digits: i32,
    tz_offset_min: i32,
) -> Vec<(String, f64)> {
    let mut acc: BTreeMap<String, f64> = BTreeMap::new();
    for row in rows {
        let Some(key) = canonical_month_key(row.month_str.as_deref(), row.month_ms, tz_offset_min)
        else {
            continue;
        };
        if key.len() < 4 {
            continue;
        }
        let year = key[0..4].to_string();
        let amt = row.amount.as_deref().and_then(numeric::num).unwrap_or(0.0);
        let prev = acc.get(&year).copied().unwrap_or(0.0);
        let next = money::round(Some(prev + amt), digits).unwrap_or(0.0);
        acc.insert(year, next);
    }
    acc.into_iter().collect()
}

/// `count` 个月的本地月份序列（升序，`YYYY-MM`）。
pub fn month_sequence(now_epoch_ms: f64, tz_offset_min: i32, count: i32) -> Vec<String> {
    let Some(ym) = time::month_key(Some(now_epoch_ms), tz_offset_min) else {
        return Vec::new();
    };
    let (Some(base_y), Some(base_m)) = ym
        .rsplit_once('-')
        .map(|(y_s, m_s)| (y_s.parse::<i32>().ok(), m_s.parse::<i32>().ok()))
        .unwrap_or((None, None))
    else {
        return Vec::new();
    };
    let n = count.clamp(0, 12000);
    let mut out = Vec::with_capacity(n as usize);
    for i in (0..n).rev() {
        let total_months = base_y * 12 + (base_m - 1) - i;
        let y = total_months.div_euclid(12);
        let m = total_months.rem_euclid(12) + 1;
        out.push(format!("{y:04}-{m:02}"));
    }
    out
}

/// 金额求和并收敛精度。
pub fn sum_amounts(amounts: &[Option<String>], digits: i32) -> f64 {
    let total: f64 = amounts
        .iter()
        .map(|a| a.as_deref().and_then(numeric::num).unwrap_or(0.0))
        .sum();
    money::round(Some(total), digits).unwrap_or(0.0)
}

/// 结算单金额来源优先级：`actual`（审定）或 `submitted`（送审）。
pub fn settlement_amount_of(
    actual_amount: Option<&str>,
    amount: Option<&str>,
    priority: &str,
) -> Option<f64> {
    let chosen = if priority == "submitted" {
        amount.or(actual_amount)
    } else {
        actual_amount.or(amount)
    };
    chosen.and_then(numeric::num)
}

pub fn audited_amount_of(actual_amount: Option<&str>, amount: Option<&str>) -> Option<f64> {
    settlement_amount_of(actual_amount, amount, "actual")
}

pub fn submitted_amount_of(actual_amount: Option<&str>, amount: Option<&str>) -> Option<f64> {
    settlement_amount_of(actual_amount, amount, "submitted")
}

// ---------- JSON 边界辅助（供 lib.rs wasm_bindgen 导出） ----------

pub fn sort_month_keys_json(keys_json: &str, unknown_first: bool) -> String {
    let keys: Vec<String> = serde_json::from_str(keys_json).unwrap_or_default();
    let sorted = sort_month_keys(&keys, unknown_first);
    serde_json::to_string(&sorted).unwrap_or_else(|_| "[]".to_string())
}

pub fn group_sum_by_month_json(
    rows_json: &str,
    keep_unknown: bool,
    unknown_first: bool,
    digits: i32,
    tz_offset_min: i32,
) -> String {
    let rows = parse_month_amount_rows(rows_json);
    let pairs = group_sum_by_month_tz(&rows, keep_unknown, unknown_first, digits, tz_offset_min);
    ordered_pairs_to_json(&pairs)
}

pub fn cumulative_sum_by_month_json(
    monthly_json: &str,
    unknown_first: bool,
    digits: i32,
) -> String {
    let raw: HashMap<String, serde_json::Value> =
        serde_json::from_str(monthly_json).unwrap_or_default();
    let monthly: HashMap<String, Option<String>> = raw
        .into_iter()
        .map(|(k, v)| {
            let s = match v {
                serde_json::Value::Null => None,
                serde_json::Value::String(s) => Some(s),
                serde_json::Value::Number(n) => Some(n.to_string()),
                serde_json::Value::Bool(b) => Some(if b { "1".into() } else { "0".into() }),
                _ => None,
            };
            (k, s)
        })
        .collect();
    let pairs = cumulative_sum_by_month(&monthly, unknown_first, digits);
    ordered_pairs_to_json(&pairs)
}

pub fn group_sum_by_year_json(rows_json: &str, digits: i32, tz_offset_min: i32) -> String {
    let rows = parse_month_amount_rows(rows_json);
    let pairs = group_sum_by_year(&rows, digits, tz_offset_min);
    ordered_pairs_to_json(&pairs)
}

pub fn month_sequence_json(now_epoch_ms: f64, tz_offset_min: i32, count: i32) -> String {
    let seq = month_sequence(now_epoch_ms, tz_offset_min, count);
    serde_json::to_string(&seq).unwrap_or_else(|_| "[]".to_string())
}

pub fn sum_amounts_json(amounts_json: &str, digits: i32) -> f64 {
    let raw: Vec<serde_json::Value> = serde_json::from_str(amounts_json).unwrap_or_default();
    let amounts: Vec<Option<String>> = raw
        .into_iter()
        .map(|v| match v {
            serde_json::Value::Null => None,
            serde_json::Value::String(s) => Some(s),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .collect();
    sum_amounts(&amounts, digits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_and_sort_month_keys() {
        assert_eq!(
            canonical_month_key(Some("2026年9月"), None, -480),
            Some("2026-09".into())
        );
        assert_eq!(
            canonical_month_key(Some("202609"), None, -480),
            Some("2026-09".into())
        );
        assert_eq!(canonical_month_key(Some(" "), None, -480), None);

        let keys = vec![
            "2026-10".into(),
            "".into(),
            "2026-02".into(),
            "2026-02".into(),
        ];
        assert_eq!(
            sort_month_keys(&keys, false),
            vec!["2026-02", "2026-10", ""]
        );
        assert_eq!(
            sort_month_keys(&keys, true),
            vec!["", "2026-02", "2026-10"]
        );
    }

    #[test]
    fn group_and_cumulative_sums() {
        let rows_json = r#"[
            {"monthStr":"2026-10","amount":"10.005"},
            {"monthStr":"2026年2月","amount":"20.1"},
            {"monthStr":"invalid","amount":"5"}
        ]"#;
        assert_eq!(
            group_sum_by_month_json(rows_json, false, false, 2, -480),
            r#"{"2026-02":20.1,"2026-10":10.01}"#
        );
        assert_eq!(
            group_sum_by_month_json(rows_json, true, true, 2, -480),
            r#"{"":5.0,"2026-02":20.1,"2026-10":10.01}"#
        );
        assert_eq!(
            cumulative_sum_by_month_json(r#"{"2026-10":10.01,"2026-02":20.1,"":5}"#, true, 2),
            r#"{"":5.0,"2026-02":25.1,"2026-10":35.11}"#
        );
        assert_eq!(
            group_sum_by_year_json(rows_json, 2, -480),
            r#"{"2026":30.11}"#
        );
    }

    #[test]
    fn month_seq_and_settlement_priority() {
        // 2026-02-15 12:00:00+08:00
        let ms = (time::days_from_civil(2026, 2, 15) * 86_400_000 + 4 * 3_600_000) as f64;
        assert_eq!(
            month_sequence(ms, -480, 4),
            vec!["2025-11", "2025-12", "2026-01", "2026-02"]
        );

        assert_eq!(audited_amount_of(Some("100.5"), Some("120")), Some(100.5));
        assert_eq!(audited_amount_of(None, Some("120")), Some(120.0));
        // 空串视作「已填但无效」-> None，不回退到 amount
        assert_eq!(audited_amount_of(Some(""), Some("120")), None);
        assert_eq!(submitted_amount_of(Some("100.5"), Some("120")), Some(120.0));
        assert_eq!(sum_amounts_json(r#"["10.125","20.125",null]"#, 2), 30.25);
        assert_eq!(
            group_sum_by_month_json(
                r#"[null,{"monthStr":"2026-01","amount":10.5},{"monthStr":"2026-01","amount":"2.25"}]"#,
                false,
                false,
                2,
                -480
            ),
            r#"{"2026-01":12.75}"#
        );
        assert_eq!(
            group_sum_by_year_json(
                r#"[null,{"monthStr":"2026-02","amount":100},{"monthStr":"2026-03","amount":"50.5"}]"#,
                2,
                -480
            ),
            r#"{"2026":150.5}"#
        );
    }
}
