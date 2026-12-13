//! 数值归一——`packages/calc/src/numeric.ts` 等价实现（num / finiteOr）。
//! `sum(list, pick)` 带回调不迁（留 TS）。
//! 入参走字符串：TS 薄层把 null/undefined/'' 先拦成 None，其余 `String(v)` 传入，
//! Rust 用 `js_number_parse` 复刻 `Number()` 语义（含 0x/Infinity/空等）。

use crate::jsnum::js_number_parse;

/// num：解析成功且有限返回 Some，否则 None（对应 JS null）。
/// 注意：TS num 在 Number() 前**显式拦空串**（`v === ''` → null），故这里 `""` 必须 None，
/// 不能靠 js_number_parse（它对 "" 返回 0，那是 Number('')===0 的语义，用于别的拼接场景）。
pub fn num(s: &str) -> Option<f64> {
    if s.is_empty() {
        return None;
    }
    let n = js_number_parse(s);
    if n.is_finite() {
        Some(n)
    } else {
        None
    }
}

/// finiteOr：num ?? fallback。
pub fn finite_or(s: &str, fallback: f64) -> f64 {
    num(s).unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn num_cases() {
        assert_eq!(num(""), None);
        assert_eq!(num("   "), Some(0.0));
        assert_eq!(num("0x10"), Some(16.0));
        assert_eq!(num("1_000"), None);
        assert_eq!(num("abc"), None);
        assert_eq!(num("Infinity"), None);
        assert_eq!(num("1234.56"), Some(1234.56));
    }

    #[test]
    fn finite_or_cases() {
        assert_eq!(finite_or("", 0.0), 0.0);
        assert_eq!(finite_or("Infinity", 0.0), 0.0);
        assert_eq!(finite_or("1234.56", 0.0), 1234.56);
    }
}
