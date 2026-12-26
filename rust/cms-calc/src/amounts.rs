//! 金额计算原语——`packages/calc/src/amounts.ts` 等价实现。
//! `mulDecimal` 用任意精度整数（BigInt）复刻 JS 的十进制精确乘法，
//! 消除 1.005×3 类 double 边界（Excel/财务口径）。
//!
//! 为什么用 num-bigint 而非 i128：金额尾数（18 位整数 + 4~6 位小数 ≈ 24 位十进制）两两相乘
//! 可达 ~48 位十进制，超出 i128（~38 位）范围；JS 用 BigInt 是任意精度，故等价实现也须任意精度。

use crate::jsnum::{js_number_parse, js_number_to_string};
use crate::money::round;
use crate::numeric::num;
use num_bigint::BigInt;
use num_traits::Zero;

struct DecimalParts {
    sign: i32,
    mantissa: BigInt,
    scale: i64,
}

/// 任意数值字符串 → {符号, 整数尾数, 小数位数}；空/非法返回 None。复刻 `decimalOf`。
fn decimal_of(value: &str) -> Option<DecimalParts> {
    let s = value.trim().to_string();
    if s.is_empty() {
        return None;
    }
    let mut sign = 1i32;
    let bytes: Vec<char> = s.chars().collect();
    let mut idx = 0usize;
    if bytes[0] == '-' {
        sign = -1;
        idx = 1;
    } else if bytes[0] == '+' {
        idx = 1;
    }
    let rest: String = bytes[idx..].iter().collect();
    // 科学计数法：拆指数
    let mut exp: i64 = 0;
    let e_pos = rest.find(|c| c == 'e' || c == 'E');
    let mant_str: String;
    if let Some(ei) = e_pos {
        let exp_str = &rest[ei + 1..];
        match exp_str.parse::<i64>() {
            Ok(v) => {
                exp = v;
            }
            Err(_) => return None,
        }
        mant_str = rest[..ei].to_string();
    } else {
        mant_str = rest;
    }
    // 按 '.' 拆
    let (int_part, frac_part) = match mant_str.find('.') {
        Some(di) => (&mant_str[..di], &mant_str[di + 1..]),
        None => (&mant_str[..], ""),
    };
    if !int_part.chars().all(|c| c.is_ascii_digit()) || !frac_part.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if int_part.is_empty() && frac_part.is_empty() {
        return None;
    }
    let digits_str = format!(
        "{}{}",
        if int_part.is_empty() { "0" } else { int_part },
        frac_part
    );
    let mut mantissa = BigInt::parse_bytes(digits_str.as_bytes(), 10)
        .unwrap_or_else(|| BigInt::zero());
    if mantissa.is_zero() {
        return Some(DecimalParts { sign: 1, mantissa: BigInt::zero(), scale: 0 });
    }
    if exp.abs() > 400 {
        return None;
    }
    let mut scale: i64 = (frac_part.len() as i64).saturating_sub(exp);
    if scale.abs() > 400 {
        return None;
    }
    if scale < 0 {
        // mantissa *= 10^(-scale)
        let pow = BigInt::from(10u8).pow((-scale) as u32);
        mantissa *= pow;
        scale = 0;
    }
    Some(DecimalParts { sign, mantissa, scale })
}

/// mulDecimal：精确乘积，返回 number（None = JS null）。
pub fn mul_decimal(a: &str, b: &str, digits: i32) -> Option<f64> {
    let aa = decimal_of(a)?;
    let bb = decimal_of(b)?;
    let product = &aa.mantissa * &bb.mantissa;
    if product.is_zero() {
        return Some(0.0);
    }
    let d = digits.max(0).min(10);
    let total_scale = aa.scale + bb.scale;
    if total_scale.abs() > 800 {
        return None;
    }
    let mut s = product.to_string();
    if total_scale > 0 {
        let ts = total_scale as usize;
        if s.len() <= ts {
            let pad = ts - s.len() + 1;
            s = format!("{}{}", "0".repeat(pad), s);
        }
        let len = s.len();
        s = format!("{}.{}", &s[..len - ts], &s[len - ts..]);
    } else if total_scale < 0 {
        s.push_str(&"0".repeat((-total_scale) as usize));
    }
    if aa.sign * bb.sign < 0 {
        s = format!("-{}", s);
    }
    // round(Number(s), d)
    round(Some(js_number_parse(&s)), d)
}

/// 合价 = 单价 × 数量，null 折 0。
pub fn calc_amount(price: &str, qty: &str, digits: i32) -> f64 {
    mul_decimal(price, qty, digits).unwrap_or(0.0)
}

/// 含税单价 = 税前 × (1 + 税率百分数/100)；任一 null → None。
pub fn calc_price_with_tax(price_before_tax: &str, tax_pct: &str, digits: i32) -> Option<f64> {
    let price = num(price_before_tax)?;
    let pct = num(tax_pct)?;
    mul_decimal(&js_number_to_string(price), &js_number_to_string(1.0 + pct / 100.0), digits)
}

/// 含税合价 = 含税单价 × 数量；任一 null → None。
pub fn calc_total_with_tax(price_with_tax: &str, qty: &str, digits: i32) -> Option<f64> {
    let price = num(price_with_tax)?;
    let q = num(qty)?;
    mul_decimal(&js_number_to_string(price), &js_number_to_string(q), digits)
}

/// 票面差额 = round(withTax - mulDecimal(before, 1+pct/100, digits), digits)；任一 null → None。
pub fn tax_amount_diff(before_tax: &str, tax_pct: &str, with_tax: &str, digits: i32) -> Option<f64> {
    let before = num(before_tax)?;
    let pct = num(tax_pct)?;
    let with_t = num(with_tax)?;
    let expect = mul_decimal(&js_number_to_string(before), &js_number_to_string(1.0 + pct / 100.0), digits)?;
    round(Some(with_t - expect), digits)
}

/// 逐项累加并每步舍入。
pub fn sum_rounded(values: &[f64], digits: i32) -> f64 {
    let mut acc = 0.0;
    for &v in values {
        acc = round(Some(acc + v), digits).unwrap_or(acc);
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mul_decimal_cases() {
        assert_eq!(mul_decimal("1.005", "3", 2), Some(3.02));
        assert_eq!(mul_decimal("0.1", "0.2", 2), Some(0.02));
        assert_eq!(mul_decimal("1234567.005", "3", 2), Some(3703701.02));
        assert_eq!(mul_decimal("-1.005", "3", 2), Some(-3.02));
        assert_eq!(mul_decimal("2.675", "1", 2), Some(2.68));
        assert_eq!(mul_decimal("0.0001", "0.0001", 8), Some(0.00000001));
        assert_eq!(mul_decimal("1e-7", "2", 8), Some(0.0000002));
        assert_eq!(mul_decimal("", "3", 2), None);
        assert_eq!(mul_decimal("abc", "3", 2), None);
        assert_eq!(mul_decimal("0", "3.5", 2), Some(0.0));
        assert_eq!(mul_decimal("-2", "-3", 2), Some(6.0));
    }

    #[test]
    fn calc_amount_cases() {
        assert_eq!(calc_amount("10", "3", 2), 30.0);
        assert_eq!(calc_amount("3.015", "1", 2), 3.02);
        assert_eq!(calc_amount("1.005", "3", 2), 3.02);
    }

    #[test]
    fn tax_cases() {
        assert_eq!(calc_price_with_tax("10", "13", 4), Some(11.3));
        assert_eq!(calc_price_with_tax("100", "13", 4), Some(113.0));
        assert_eq!(calc_price_with_tax("100", "9", 4), Some(109.0));
        assert_eq!(calc_price_with_tax("10", "", 4), None);
        assert_eq!(calc_total_with_tax("11.3", "3", 4), Some(33.9));
        assert_eq!(calc_total_with_tax("11.3", "3", 2), Some(33.9));
        assert_eq!(calc_total_with_tax("", "3", 4), None);
    }

    #[test]
    fn tax_diff_cases() {
        assert_eq!(tax_amount_diff("1229305", "13", "1389114.65", 2), Some(0.0));
        assert_eq!(tax_amount_diff("56000", "9", "61040", 2), Some(0.0));
        assert_eq!(tax_amount_diff("1000", "0", "1000", 2), Some(0.0));
        assert_eq!(tax_amount_diff("661846.13", "13", "748485.12", 2), Some(598.99));
        assert_eq!(tax_amount_diff("1000", "13", "1120", 2), Some(-10.0));
        assert_eq!(tax_amount_diff("8.165", "0", "8.16", 2), Some(-0.01));
        assert_eq!(tax_amount_diff("1234.567", "13", "1395.06", 2), Some(0.0));
        assert_eq!(tax_amount_diff("1000", "", "1130", 2), None);
    }

    #[test]
    fn sum_rounded_cases() {
        assert_eq!(sum_rounded(&[0.1, 0.2, 0.3], 2), 0.6);
        assert_eq!(sum_rounded(&[1.0, 0.0, 2.0], 2), 3.0);
    }

    #[test]
    fn extreme_exponent_does_not_oom() {
        assert_eq!(mul_decimal("1e1000000000", "2", 2), None);
        assert_eq!(mul_decimal("1e-1000000000", "2", 2), None);
        assert_eq!(mul_decimal("0e1000000000", "2", 2), Some(0.0));
        assert_eq!(calc_amount("1e1000000000", "2", 2), 0.0);
    }
}
