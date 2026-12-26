//! 复刻 JS 的「数字↔字符串」语义，是 round / mulDecimal / 大写金额逐位一致的基础。
//!
//! 为什么必须自己写：`money.round` 依赖 `Number(`${abs}e${d}`)`——它吃的是
//! **`abs.toString()` 的 JS 最短往返十进制**。Rust 的 `format!("{}")` 与 JS 在
//! 科学计数阈值（JS: |x|>=1e21 或 <1e-6 用 e 记法）、指数符号/补零上有差异，
//! 直接替换会造成 `round(5e-324,2)` 之类的行为分歧（详见迁移方案 §9.2-R1）。

use ryu;

/// 复刻 `Number.prototype.toString()`（十进制，radix 10）。
/// 用 ryu 得到最短往返尾数与指数，再按 JS 的记法规则排版。
pub fn js_number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_string();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if x == 0.0 {
        // JS String(-0) === "0"
        return "0".to_string();
    }
    let neg = x < 0.0;
    let abs = if neg { -x } else { x };

    // ryu 的最短表示：如 "8.165"、"1e308"、"5e-324"、"1.5e-7"
    let mut buf = ryu::Buffer::new();
    let s = buf.format_finite(abs);

    // 把 ryu 串解析成 (digits, exp10)，其中数值 = digits * 10^exp10，digits 不含小数点、无前导零
    let (digits, exp10) = decompose(s);

    // JS 规则（Number::toString，radix 10）：
    // 令 k = digits.len()（有效数字位数），n = exp10 + k（小数点位置：value = 0.digits * 10^n）
    // - 若 k <= n <= 21：整数，digits 后补 (n-k) 个 0
    // - 若 0 < n <= 21：digits 在第 n 位后插小数点
    // - 若 -6 < n <= 0：0. + (-n)个0 + digits
    // - 否则：科学计数 e±exp
    let k = digits.len() as i32;
    let n = exp10 + k;

    let out = if k <= n && n <= 21 {
        // 整数形态
        let mut r = digits.clone();
        for _ in 0..(n - k) {
            r.push('0');
        }
        r
    } else if 0 < n && n <= 21 {
        // 小数点插在第 n 位后
        let mut r = String::new();
        r.push_str(&digits[..n as usize]);
        r.push('.');
        r.push_str(&digits[n as usize..]);
        r
    } else if -6 < n && n <= 0 {
        // 0. 前缀
        let mut r = String::from("0.");
        for _ in 0..(-n) {
            r.push('0');
        }
        r.push_str(&digits);
        r
    } else {
        // 科学计数：digits[0] . digits[1..]  e±exp，exp = n-1
        let e = n - 1;
        let mut r = String::new();
        r.push_str(&digits[..1]);
        if digits.len() > 1 {
            r.push('.');
            r.push_str(&digits[1..]);
        }
        r.push('e');
        if e >= 0 {
            r.push('+');
        }
        r.push_str(&e.to_string());
        r
    };

    if neg {
        format!("-{}", out)
    } else {
        out
    }
}

/// 把 ryu 输出（如 "8.165"、"1e308"、"5e-324"、"1.5e-7"、"100"）拆成
/// (digits 无小数点整数串, exp10)，满足 value = digits × 10^exp10，digits 无多余前后导零。
fn decompose(s: &str) -> (String, i32) {
    // 分离尾数与指数
    let (mant, exp) = match s.find(['e', 'E']) {
        Some(i) => (&s[..i], s[i + 1..].parse::<i32>().unwrap_or(0)),
        None => (s, 0),
    };
    // 分离整数与小数
    let (int_part, frac_part) = match mant.find('.') {
        Some(i) => (&mant[..i], &mant[i + 1..]),
        None => (mant, ""),
    };
    let mut digits = String::new();
    digits.push_str(int_part);
    digits.push_str(frac_part);
    // exp10 = exp - frac_len，value = digits(整数值) × 10^exp10
    let mut exp10 = exp - frac_part.len() as i32;
    // 去掉前导零：不改变整数值，exp10 不动
    let trimmed = digits.trim_start_matches('0');
    if trimmed.is_empty() {
        return ("0".to_string(), 0);
    }
    // 去掉尾随零：每去一个，值缩小 10 倍，故 exp10 += 1 保持 value 不变
    let trimmed_end = trimmed.trim_end_matches('0');
    let trailing = trimmed.len() - trimmed_end.len();
    exp10 += trailing as i32;
    let digits2 = if trimmed_end.is_empty() { "0" } else { trimmed_end };
    (digits2.to_string(), exp10)
}

/// 复刻 `Number(str)` 的解析（仅十进制相关分支；非法返回 f64::NAN）。
/// 覆盖 JS 会认而 Rust parse 不认/不同的：首尾空白、空串=0、十六进制 0x/0o/0b、
/// Infinity/-Infinity/+Infinity（区分大小写只有首字母大写为 Infinity）。
pub fn js_number_parse(s: &str) -> f64 {
    let t = s.trim(); // JS Number 会 trim 空白
    if t.is_empty() {
        return 0.0; // Number('')===0, Number('   ')===0
    }
    // 十六进制/八进制/二进制
    let lower = t.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("0x") {
        return if is_hex(rest) { u128_from_radix(rest, 16) } else { f64::NAN };
    }
    if let Some(rest) = lower.strip_prefix("0o") {
        return if is_hex(rest) && rest.chars().all(|c| ('0'..='7').contains(&c)) {
            u128_from_radix(rest, 8)
        } else {
            f64::NAN
        };
    }
    if let Some(rest) = lower.strip_prefix("0b") {
        return if rest.chars().all(|c| c == '0' || c == '1') && !rest.is_empty() {
            u128_from_radix(rest, 2)
        } else {
            f64::NAN
        };
    }
    // Infinity（JS 精确匹配 "Infinity"/"+Infinity"/"-Infinity"，首字母大写）
    let (sign, body) = if let Some(r) = t.strip_prefix('+') {
        (1.0, r)
    } else if let Some(r) = t.strip_prefix('-') {
        (-1.0, r)
    } else {
        (1.0, t)
    };
    if body == "Infinity" {
        return sign * f64::INFINITY;
    }
    // JS Number("inf") / Number("infinity") 是 NaN，不能交给 Rust f64::from_str
    if body.eq_ignore_ascii_case("inf") || body.eq_ignore_ascii_case("infinity") {
        return f64::NAN;
    }
    // 其余交给 Rust parse（对合法十进制串与 JS 同为最近 double）
    match t.parse::<f64>() {
        Ok(v) => v,
        Err(_) => f64::NAN,
    }
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn u128_from_radix(s: &str, radix: u32) -> f64 {
    match u128::from_str_radix(s, radix) {
        Ok(v) => v as f64,
        Err(_) => {
            let mut acc = 0.0f64;
            let base = radix as f64;
            for b in s.bytes() {
                let d = match b {
                    b'0'..=b'9' => (b - b'0') as u32,
                    b'a'..=b'f' => (b - b'a' + 10) as u32,
                    b'A'..=b'F' => (b - b'A' + 10) as u32,
                    _ => return f64::NAN,
                };
                if d >= radix {
                    return f64::NAN;
                }
                acc = acc * base + d as f64;
            }
            acc
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_string_matches_js() {
        // 与前面 Node 实测一致
        assert_eq!(js_number_to_string(1e308), "1e+308");
        assert_eq!(js_number_to_string(1e21), "1e+21");
        assert_eq!(js_number_to_string(1e20), "100000000000000000000");
        assert_eq!(js_number_to_string(1e-7), "1e-7");
        assert_eq!(js_number_to_string(1.5e-7), "1.5e-7");
        assert_eq!(js_number_to_string(5e-324), "5e-324");
        assert_eq!(js_number_to_string(8.165), "8.165");
        assert_eq!(js_number_to_string(1234567.005), "1234567.005");
        assert_eq!(js_number_to_string(0.1), "0.1");
        assert_eq!(js_number_to_string(1000000000000000128.0), "1000000000000000100");
        assert_eq!(js_number_to_string(0.0), "0");
    }

    #[test]
    fn parse_matches_js() {
        assert_eq!(js_number_parse(""), 0.0);
        assert_eq!(js_number_parse("   "), 0.0);
        assert_eq!(js_number_parse("0x10"), 16.0);
        assert!(js_number_parse("1_000").is_nan());
        assert!(js_number_parse("inf").is_nan());
        assert!(js_number_parse("-infinity").is_nan());
        assert_eq!(js_number_parse("Infinity"), f64::INFINITY);
        assert!(js_number_parse("0xffffffffffffffffffffffffffffffff0").is_finite());
        assert_eq!(js_number_parse("0xffffffffffffffffffffffffffffffff0"), 5.444517870735016e39);
        assert_eq!(js_number_parse("1234.56"), 1234.56);
        assert!(js_number_parse("Infinity").is_infinite());
        assert!(js_number_parse("abc").is_nan());
    }
}
