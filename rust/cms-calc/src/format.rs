//! 展示层数值格式化（对齐 `packages/calc/src/format.ts`）。

use crate::{jsnum, money, numeric};

/// 将非负整数字符串按每 3 位插入千分位逗号。
fn group_thousands(int_str: &str) -> String {
    let bytes = int_str.as_bytes();
    let len = bytes.len();
    if len <= 3 {
        return int_str.to_string();
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

/// 金额：千分位 + 2 位小数；空值/非法值返回空串（0 正常显示 `0.00`）。
pub fn fmt_amount(v: &str) -> String {
    let Some(n) = numeric::num(v) else {
        return String::new();
    };
    let rounded = money::round(Some(n), 2).unwrap_or(n);
    let is_neg = rounded.is_sign_negative();
    let abs_val = if rounded == 0.0 { 0.0 } else { rounded.abs() };
    let formatted = format!("{abs_val:.2}");
    let (int_part, frac_part) = formatted.split_once('.').unwrap_or((&formatted, "00"));
    let grouped = group_thousands(int_part);
    if is_neg {
        format!("-{grouped}.{frac_part}")
    } else {
        format!("{grouped}.{frac_part}")
    }
}

/// 万元金额格式：与 `fmt_amount` 同口径。
pub fn fmt_wan(v: &str) -> String {
    fmt_amount(v)
}

/// 数量：整数原样、小数去掉多余的 0；空值/非法值返回空串。
pub fn fmt_qty(v: &str) -> String {
    let Some(n) = numeric::num(v) else {
        return String::new();
    };
    jsnum::js_number_to_string(n)
}

/// 比率：百分比保留 `digits` 位小数（入参本身已是百分数数值，如 `12.34` -> `"12.34%"`）。
pub fn fmt_rate(v: &str, digits: i32) -> String {
    let Some(n) = numeric::num(v) else {
        return String::new();
    };
    let Some(r) = money::round(Some(n), digits) else {
        return String::new();
    };
    let d = digits.clamp(0, 100) as usize;
    let val = if r == 0.0 { 0.0 } else { r };
    if val.abs() >= 1e21 {
        format!("{}%", jsnum::js_number_to_string(val))
    } else {
        format!("{val:.d$}%")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_amount_cases() {
        assert_eq!(fmt_amount(""), "");
        assert_eq!(fmt_amount("abc"), "");
        assert_eq!(fmt_amount("0"), "0.00");
        assert_eq!(fmt_amount("-0"), "0.00");
        assert_eq!(fmt_amount("-0.001"), "-0.00");
        assert_eq!(fmt_amount("1234.5"), "1,234.50");
        assert_eq!(fmt_amount("1234567.895"), "1,234,567.90");
        assert_eq!(fmt_amount("-987654.321"), "-987,654.32");
        assert_eq!(fmt_wan("1000"), "1,000.00");
    }

    #[test]
    fn fmt_qty_cases() {
        assert_eq!(fmt_qty(""), "");
        assert_eq!(fmt_qty("NaN"), "");
        assert_eq!(fmt_qty("10"), "10");
        assert_eq!(fmt_qty("10.500"), "10.5");
        assert_eq!(fmt_qty("-0"), "0");
    }

    #[test]
    fn fmt_rate_cases() {
        assert_eq!(fmt_rate("", 2), "");
        assert_eq!(fmt_rate("12.345", 2), "12.35%");
        assert_eq!(fmt_rate("0", 2), "0.00%");
        assert_eq!(fmt_rate("5", 0), "5%");
        assert_eq!(fmt_rate("-3.4", 2), "-3.40%");
    }
}
