//! 日期/月份原语（对齐 `packages/calc/src/time.ts`）。
//!
//! 纯日期串 `YYYY-MM-DD` 仅校验真实日历日，不做任何时区换算；
//! 涉及 `Date` 的本地零点/末毫秒/月份/年份计算通过 `epoch_ms` + `tz_offset_min`
//! （与 JS `Date.prototype.getTimezoneOffset()` 同口径：UTC - local，单位分钟，如 UTC+8 为 -480）
//! 保持与运行环境本地时区完全一致。

const MS_PER_DAY: i64 = 86_400_000;
const MS_PER_MIN: i64 = 60_000;

/// 判断公历年份是否为闰年。
#[inline]
pub fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// 返回指定年月的天数；月份不在 1..=12 时返回 0。
#[inline]
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// 校验是否为真实存在的公历日期。
#[inline]
pub fn is_real_day(year: i32, month: u32, day: u32) -> bool {
    let dim = days_in_month(year, month);
    dim > 0 && day >= 1 && day <= dim
}

/// Howard Hinnant 公历日期 → 1970-01-01 起算的天数（支持公元前/负年份）。
#[inline]
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let m = i64::from(month);
    let d = i64::from(day);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 1970-01-01 起算的天数 → `(year, month, day)`。
#[inline]
pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u32, d as u32)
}

/// 解析严格的 `YYYY-MM-DD`（先 trim），并校验真实日历日。
fn parse_date_only(s: &str) -> Option<(i32, u32, u32)> {
    let trimmed = s.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !bytes[0..4].iter().all(u8::is_ascii_digit)
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
        || !bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let y: i32 = trimmed[0..4].parse().ok()?;
    let m: u32 = trimmed[5..7].parse().ok()?;
    let d: u32 = trimmed[8..10].parse().ok()?;
    if !is_real_day(y, m, d) {
        return None;
    }
    Some((y, m, d))
}

#[inline]
fn epoch_ms_to_local_civil(epoch_ms: f64, tz_offset_min: i32) -> Option<(i32, u32, u32)> {
    if !epoch_ms.is_finite() || epoch_ms.abs() > 8.64e15 {
        return None;
    }
    let local_ms = (epoch_ms.trunc() as i64).saturating_sub(i64::from(tz_offset_min) * MS_PER_MIN);
    let days = local_ms.div_euclid(MS_PER_DAY);
    Some(civil_from_days(days))
}

#[inline]
fn local_midnight_utc_ms(date_str: Option<&str>, epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<i64> {
    if let Some(s) = date_str {
        if let Some((y, m, d)) = parse_date_only(s) {
            let local_ms = days_from_civil(y, m, d) * MS_PER_DAY;
            return Some(local_ms + i64::from(tz_offset_min) * MS_PER_MIN);
        }
    }
    let ms = epoch_ms?;
    let (y, m, d) = epoch_ms_to_local_civil(ms, tz_offset_min)?;
    let local_ms = days_from_civil(y, m, d) * MS_PER_DAY;
    Some(local_ms + i64::from(tz_offset_min) * MS_PER_MIN)
}

/// 本地口径 `YYYY-MM-DD`；纯日期串不经时区换算，非法日期返回 `None`。
pub fn format_day(date_str: Option<&str>, epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<String> {
    if let Some(s) = date_str {
        let trimmed = s.trim();
        if trimmed.len() == 10
            && trimmed.as_bytes()[4] == b'-'
            && trimmed.as_bytes()[7] == b'-'
            && trimmed.as_bytes()[0..4].iter().all(u8::is_ascii_digit)
            && trimmed.as_bytes()[5..7].iter().all(u8::is_ascii_digit)
            && trimmed.as_bytes()[8..10].iter().all(u8::is_ascii_digit)
        {
            return parse_date_only(trimmed).map(|_| trimmed.to_string());
        }
    }
    let ms = epoch_ms?;
    let (y, m, d) = epoch_ms_to_local_civil(ms, tz_offset_min)?;
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// 兼容 `helpers.localDayKey`：非法日期返回空串。
pub fn local_day_key(date_str: Option<&str>, epoch_ms: Option<f64>, tz_offset_min: i32) -> String {
    format_day(date_str, epoch_ms, tz_offset_min).unwrap_or_default()
}

/// 当天本地零点（UTC 毫秒时间戳）。
pub fn start_of_day_ms(date_str: Option<&str>, epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<f64> {
    local_midnight_utc_ms(date_str, epoch_ms, tz_offset_min).map(|ms| ms as f64)
}

/// 当天本地最后一毫秒 23:59:59.999（UTC 毫秒时间戳）。
pub fn end_of_day_ms(date_str: Option<&str>, epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<f64> {
    local_midnight_utc_ms(date_str, epoch_ms, tz_offset_min)
        .map(|ms| (ms + MS_PER_DAY - 1) as f64)
}

/// 次日本地零点（UTC 毫秒时间戳）。
pub fn next_day_start_ms(date_str: Option<&str>, epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<f64> {
    local_midnight_utc_ms(date_str, epoch_ms, tz_offset_min).map(|ms| (ms + MS_PER_DAY) as f64)
}

/// 日期 → 月份键 `YYYY-MM`（本地时区）。
pub fn month_key(epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<String> {
    let (y, m, _) = epoch_ms_to_local_civil(epoch_ms?, tz_offset_min)?;
    Some(format!("{y:04}-{m:02}"))
}

/// 严格校验并归一化月份键 `YYYY-MM`；`2026-9` / `2026/09` 一律拒绝。
pub fn parse_month_key(value: Option<&str>) -> Option<String> {
    let s = value?.trim();
    let b = s.as_bytes();
    if b.len() != 7 || b[4] != b'-' {
        return None;
    }
    if !b[0..4].iter().all(u8::is_ascii_digit) || !b[5..7].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let month: u32 = s[5..7].parse().ok()?;
    if !(1..=12).contains(&month) {
        return None;
    }
    Some(format!("{}-{month:02}", &s[0..4]))
}

/// 自由文本「结算账期」→ 月份键 `YYYY-MM`；认不出返回 `None`。
pub fn period_month_key(text: Option<&str>) -> Option<String> {
    let raw = text?;
    if raw.is_empty() {
        return None;
    }
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }

    // 1. 匹配 /(\d{4})\s*[-/.年]\s*(\d{1,2})/（ASCII 数字 + JS \s）
    let chars: Vec<char> = s.chars().collect();
    for i in 0..chars.len() {
        if i + 4 >= chars.len() {
            break;
        }
        if !chars[i..i + 4].iter().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let mut j = i + 4;
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        if j >= chars.len() || !matches!(chars[j], '-' | '/' | '.' | '年') {
            continue;
        }
        j += 1;
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        if j >= chars.len() || !chars[j].is_ascii_digit() {
            continue;
        }
        let mut k = j + 1;
        if k < chars.len() && chars[k].is_ascii_digit() {
            k += 1;
        }
        let year_str: String = chars[i..i + 4].iter().collect();
        let month_str: String = chars[j..k].iter().collect();
        let year: u32 = year_str.parse().ok()?;
        let month: u32 = month_str.parse().ok()?;
        if year == 0 || !(1..=12).contains(&month) {
            return None;
        }
        return Some(format!("{year_str}-{month:02}"));
    }

    // 2. 匹配 /^(\d{4})(\d{2})$/
    let b = s.as_bytes();
    if b.len() == 6 && b.iter().all(u8::is_ascii_digit) {
        let year: u32 = s[0..4].parse().ok()?;
        let month: u32 = s[4..6].parse().ok()?;
        if year == 0 || !(1..=12).contains(&month) {
            return None;
        }
        return Some(format!("{}-{month:02}", &s[0..4]));
    }

    None
}

/// 月份键排序：零补齐后按字典序比较，空值排末尾。
pub fn compare_month_key(a: Option<&str>, b: Option<&str>) -> i32 {
    let ka = a.unwrap_or("");
    let kb = b.unwrap_or("");
    if ka.is_empty() && kb.is_empty() {
        return 0;
    }
    if ka.is_empty() {
        return 1;
    }
    if kb.is_empty() {
        return -1;
    }
    if ka < kb {
        -1
    } else if ka > kb {
        1
    } else {
        0
    }
}

/// 本地时区年份。
pub fn year_of(epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<i32> {
    let (y, _, _) = epoch_ms_to_local_civil(epoch_ms?, tz_offset_min)?;
    Some(y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TZ_SHANGHAI: i32 = -480;

    #[test]
    fn date_only_validation_and_format() {
        assert_eq!(
            format_day(Some("2026-01-05"), None, TZ_SHANGHAI),
            Some("2026-01-05".into())
        );
        assert_eq!(
            format_day(Some(" 2024-02-29 "), None, TZ_SHANGHAI),
            Some("2024-02-29".into())
        );
        // 非闰年 2 月 29 日、2 月 30 日均拒绝
        assert_eq!(format_day(Some("2026-02-29"), None, TZ_SHANGHAI), None);
        assert_eq!(format_day(Some("2026-02-30"), None, TZ_SHANGHAI), None);
        assert_eq!(format_day(Some("2026-04-31"), None, TZ_SHANGHAI), None);
        assert_eq!(local_day_key(None, None, TZ_SHANGHAI), "");
    }

    #[test]
    fn local_day_boundaries_asia_shanghai() {
        // 2026-01-05 00:00:00+08:00 == 2026-01-04 16:00:00Z
        let expected_start = (days_from_civil(2026, 1, 5) * MS_PER_DAY - 8 * 3_600_000) as f64;
        assert_eq!(
            start_of_day_ms(Some("2026-01-05"), None, TZ_SHANGHAI),
            Some(expected_start)
        );
        assert_eq!(
            end_of_day_ms(Some("2026-01-05"), None, TZ_SHANGHAI),
            Some(expected_start + 86_399_999.0)
        );
        assert_eq!(
            next_day_start_ms(Some("2026-01-05"), None, TZ_SHANGHAI),
            Some(expected_start + 86_400_000.0)
        );
        // 2026-02-01 01:30:00+08:00 == 2026-01-31 17:30:00Z -> 本地仍是 2026-02-01
        let feb1_0130 = expected_start + 27.0 * 86_400_000.0 + 5_400_000.0;
        assert_eq!(
            format_day(None, Some(feb1_0130), TZ_SHANGHAI),
            Some("2026-02-01".into())
        );
        assert_eq!(
            month_key(Some(feb1_0130), TZ_SHANGHAI),
            Some("2026-02".into())
        );
        assert_eq!(year_of(Some(feb1_0130), TZ_SHANGHAI), Some(2026));
    }

    #[test]
    fn month_key_parsers_and_compare() {
        assert_eq!(parse_month_key(Some("2026-09")), Some("2026-09".into()));
        assert_eq!(parse_month_key(Some("2026-9")), None);
        assert_eq!(parse_month_key(Some("2026/09")), None);
        assert_eq!(parse_month_key(Some("2026-13")), None);

        assert_eq!(period_month_key(Some("2026年9月")), Some("2026-09".into()));
        assert_eq!(period_month_key(Some("账期 2026 / 10")), Some("2026-10".into()));
        assert_eq!(period_month_key(Some("2026.3")), Some("2026-03".into()));
        assert_eq!(period_month_key(Some("202609")), Some("2026-09".into()));
        assert_eq!(period_month_key(Some("0000-09")), None);
        assert_eq!(period_month_key(Some("2026-13")), None);
        assert_eq!(period_month_key(Some("")), None);

        assert_eq!(compare_month_key(Some("2026-09"), Some("2026-10")), -1);
        assert_eq!(compare_month_key(Some(""), Some("2026-01")), 1);
        assert_eq!(compare_month_key(Some("2026-01"), None), -1);
        assert_eq!(compare_month_key(None, Some("")), 0);
    }
}
