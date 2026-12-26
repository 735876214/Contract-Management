//! 金额舍入与中文大写——`packages/calc/src/money.ts` 逐行为等价实现。
//! 依赖 `jsnum` 复刻 JS 数字串语义（round 的字符串位移法本质是在操作 JS 最短十进制串）。

use crate::jsnum::{js_number_parse, js_number_to_string};

/// 复刻 `Math.round`：half 朝 +∞。对非负数等价 `f64::round`；对负数需专门处理。
/// JS Math.round(-0.5) === -0，Math.round(-1.5) === -1。
fn js_math_round(x: f64) -> f64 {
    if x.is_nan() || x.is_infinite() {
        return x;
    }
    let f = x.floor();
    let diff = x - f;
    if diff < 0.5 {
        f
    } else if diff > 0.5 {
        f + 1.0
    } else {
        // 恰为 .5：朝 +∞
        f + 1.0
    }
}

/// round(n, digits)：模拟 Excel ROUND（半值远离零），字符串位移法。
/// 返回 None 表示 JS 的 null（入参 null/非有限）。
pub fn round(n: Option<f64>, digits: i32) -> Option<f64> {
    let n = n?;
    if !n.is_finite() {
        return None;
    }
    let d = digits.max(0).min(10) as i32;
    let neg = n < 0.0;
    let abs = n.abs();
    // shifted = Number(`${abs}e${d}`)
    let shifted = js_number_parse(&format!("{}e{}", js_number_to_string(abs), d));
    if !shifted.is_finite() {
        return Some(n);
    }
    // out = Number(`${Math.round(shifted)}e-${d}`)
    let rounded = js_math_round(shifted);
    let out = js_number_parse(&format!("{}e-{}", js_number_to_string(rounded), d));
    if !out.is_finite() {
        return Some(n);
    }
    Some(if neg { -out } else { out })
}

/// round2 = round(n,2) ?? 0
pub fn round2(n: Option<f64>) -> f64 {
    round(n, 2).unwrap_or(0.0)
}

/// round4 = round(n,4) ?? 0
pub fn round4(n: Option<f64>) -> f64 {
    round(n, 4).unwrap_or(0.0)
}

// ---- 中文大写 ----
const DIGIT: [&str; 10] = ["零", "壹", "贰", "叁", "肆", "伍", "陆", "柒", "捌", "玖"];
// 组单位(元/万/亿/兆/京/垓) 与 组内单位(拾/佰/仟)
const GROUP_UNIT: [&str; 6] = ["", "万", "亿", "兆", "京", "垓"];
const INNER_UNIT: [&str; 4] = ["", "拾", "佰", "仟"];

/// 单个 4 位组转中文（组内空位合并为一个「零」，不处理跨组补零）
fn section_to_chinese(section: u32) -> String {
    // String(section).padStart(4,'0') 的 4 位
    let digits: Vec<u32> = format!("{:04}", section)
        .chars()
        .map(|c| c.to_digit(10).unwrap())
        .collect();
    let mut out = String::new();
    let mut pending_zero = false;
    for j in 0..4 {
        let d = digits[j];
        if d == 0 {
            pending_zero = true;
            continue;
        }
        if pending_zero && !out.is_empty() {
            out.push('零');
        }
        out.push_str(DIGIT[d as usize]);
        out.push_str(INNER_UNIT[3 - j]);
        pending_zero = false;
    }
    out
}

/// 整数部分转中文（每 4 位一组，处理 万/亿/兆 与内部零；关键跨组补零）
fn convert_integer(num: f64) -> String {
    if num == 0.0 {
        return String::new();
    }
    let mut n = num.floor();
    if n == 0.0 {
        return String::new();
    }
    let mut sections: Vec<u32> = Vec::new();
    while n > 0.0 {
        sections.push((n % 10000.0) as u32);
        n = (n / 10000.0).floor();
    }
    let mut out = String::new();
    let mut need_zero = false;
    // i 从大到小
    for i in (0..sections.len()).rev() {
        let section = sections[i];
        if section == 0 {
            if !out.is_empty() {
                need_zero = true;
            }
            continue;
        }
        if !out.is_empty() && (need_zero || section < 1000) {
            out.push('零');
        }
        out.push_str(&section_to_chinese(section));
        out.push_str(GROUP_UNIT.get(i).copied().unwrap_or(""));
        need_zero = false;
    }
    out
}

/// amountToChineseCapital：入参十进制字符串（内部转 f64 后走 round(n,2)）。
pub fn amount_to_chinese_capital(input: &str) -> String {
    // n = Number(input)；非有限 → 0
    let mut n = js_number_parse(input);
    if !n.is_finite() {
        n = 0.0;
    }
    n = round(Some(n), 2).unwrap_or(0.0);
    if n == 0.0 {
        return "零元整".to_string();
    }
    let neg = n < 0.0;
    n = n.abs();

    // cents = Math.round(Number(String(n)+'e2'))
    let cents = js_math_round(js_number_parse(&format!("{}e2", js_number_to_string(n))));
    if !cents.is_finite() {
        return format!("{}零元整", if neg { "负" } else { "" });
    }
    let jiao = ((cents / 10.0).floor() % 10.0) as u32;
    let fen = (cents % 10.0) as u32;
    let int_part = (cents / 100.0).floor();

    let int_str = convert_integer(int_part);

    if int_part == 0.0 {
        let mut sub = String::new();
        if jiao != 0 {
            sub.push_str(DIGIT[jiao as usize]);
            sub.push('角');
        }
        if fen != 0 {
            sub.push_str(DIGIT[fen as usize]);
            sub.push('分');
        }
        let body = if sub.is_empty() { "零元整".to_string() } else { sub };
        return format!("{}{}", if neg { "负" } else { "" }, body);
    }

    let frac: String = if jiao == 0 && fen == 0 {
        "整".to_string()
    } else if jiao == 0 && fen != 0 {
        format!("零{}分", DIGIT[fen as usize])
    } else if jiao != 0 && fen == 0 {
        format!("{}角整", DIGIT[jiao as usize])
    } else {
        format!("{}角{}分", DIGIT[jiao as usize], DIGIT[fen as usize])
    };

    format!("{}{}元{}", if neg { "负" } else { "" }, int_str, frac)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_cases() {
        assert_eq!(round(Some(8.165), 2), Some(8.17));
        assert_eq!(round(Some(1234567.005), 2), Some(1234567.01));
        assert_eq!(round(Some(-1.005), 2), Some(-1.01));
        assert_eq!(round(Some(-2.5), 0), Some(-3.0));
        assert_eq!(round(Some(2.5), 0), Some(3.0));
        assert_eq!(round(Some(99.995), 2), Some(100.0));
        assert_eq!(round(Some(0.005), 2), Some(0.01));
        assert_eq!(round(Some(-0.0), 2), Some(0.0));
        assert_eq!(round(Some(5e-324), 2), Some(5e-324));
        assert_eq!(round(Some(1e308), 2), Some(1e308));
        assert_eq!(round(None, 2), None);
        assert_eq!(round(Some(f64::NAN), 2), None);
        assert_eq!(round(Some(f64::INFINITY), 2), None);
        assert_eq!(round(Some(1.2345), -1), Some(1.0));
        assert_eq!(round(Some(1.2345), 99), Some(1.2345));
    }

    #[test]
    fn round2_4() {
        assert_eq!(round2(Some(0.30000000000000004)), 0.3);
        assert_eq!(round2(Some(1234.5678)), 1234.57);
        assert_eq!(round2(Some(0.0)), 0.0);
        assert_eq!(round2(None), 0.0);
        assert_eq!(round2(Some(999999999999.99)), 999999999999.99);
        assert_eq!(round4(Some(0.00005)), 0.0001);
        assert_eq!(round4(Some(999999999.9999)), 999999999.9999);
    }

    #[test]
    fn capital() {
        assert_eq!(amount_to_chinese_capital("0"), "零元整");
        assert_eq!(amount_to_chinese_capital("1286000"), "壹佰贰拾捌万陆仟元整");
        assert_eq!(amount_to_chinese_capital("1234.56"), "壹仟贰佰叁拾肆元伍角陆分");
        assert_eq!(amount_to_chinese_capital("-1.01"), "负壹元零壹分");
        assert_eq!(amount_to_chinese_capital("8.165"), "捌元壹角柒分");
        assert_eq!(amount_to_chinese_capital("100005"), "壹拾万零伍元整");
        assert_eq!(amount_to_chinese_capital("100000001"), "壹亿零壹元整");
        assert_eq!(amount_to_chinese_capital("100.5"), "壹佰元伍角整");
        assert_eq!(amount_to_chinese_capital("NaN"), "零元整");
        assert_eq!(amount_to_chinese_capital("0.5"), "伍角");
        assert_eq!(amount_to_chinese_capital("0.05"), "伍分");
        assert_eq!(amount_to_chinese_capital("10.1"), "壹拾元壹角整");
        assert!(!amount_to_chinese_capital("10000000000000000").is_empty());
        assert_eq!(amount_to_chinese_capital("1e25"), "零元整");
        assert_eq!(amount_to_chinese_capital("-1e25"), "负零元整");
    }
}
