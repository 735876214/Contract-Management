use super::*;

// ---------- 期间与对比 ----------

#[derive(Debug, Clone)]
pub struct DayRange {
    pub from: Option<NaiveDate>,
    pub to: NaiveDate,
}

pub fn resolve_preset_period(
    preset: &str,
    now: NaiveDate,
    from_str: Option<&str>,
    to_str: Option<&str>,
) -> Option<DayRange> {
    let y = now.year();
    let m = now.month();
    match preset {
        "this_month" => Some(DayRange {
            from: NaiveDate::from_ymd_opt(y, m, 1),
            to: now,
        }),
        "last_month" => {
            let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
            let first = NaiveDate::from_ymd_opt(py, pm, 1)?;
            let this_first = NaiveDate::from_ymd_opt(y, m, 1)?;
            let last = this_first.pred_opt()?;
            Some(DayRange {
                from: Some(first),
                to: last,
            })
        }
        "this_quarter" => {
            let qm = ((m - 1) / 3) * 3 + 1;
            Some(DayRange {
                from: NaiveDate::from_ymd_opt(y, qm, 1),
                to: now,
            })
        }
        "this_year" | "ytd" => Some(DayRange {
            from: NaiveDate::from_ymd_opt(y, 1, 1),
            to: now,
        }),
        "last_30_days" => Some(DayRange {
            from: now.checked_sub_days(chrono::Days::new(29)),
            to: now,
        }),
        "last_90_days" => Some(DayRange {
            from: now.checked_sub_days(chrono::Days::new(89)),
            to: now,
        }),
        "all" => Some(DayRange {
            from: None,
            to: now,
        }),
        "custom" => {
            let f = NaiveDate::parse_from_str(from_str?.trim(), "%Y-%m-%d").ok()?;
            let t = NaiveDate::parse_from_str(to_str?.trim(), "%Y-%m-%d").ok()?;
            if f > t {
                return None;
            }
            Some(DayRange {
                from: Some(f),
                to: t,
            })
        }
        _ => None,
    }
}

pub fn compare_range(range: &DayRange, mode: &str) -> Option<DayRange> {
    let from = range.from?;
    if mode == "none" {
        return None;
    }
    if mode == "yoy" {
        let cf = NaiveDate::from_ymd_opt(from.year() - 1, from.month(), from.day().min(28))?;
        let ct = NaiveDate::from_ymd_opt(range.to.year() - 1, range.to.month(), range.to.day().min(28))?;
        return Some(DayRange {
            from: Some(cf),
            to: ct,
        });
    }
    // mom
    let days = (range.to - from).num_days().max(0) as u64;
    let cmp_to = from.pred_opt()?;
    let cmp_from = cmp_to.checked_sub_days(chrono::Days::new(days))?;
    Some(DayRange {
        from: Some(cmp_from),
        to: cmp_to,
    })
}

pub fn range_label(range: &DayRange) -> String {
    match range.from {
        None => format!("累计至今（截至 {}）", range.to.format("%Y-%m-%d")),
        Some(f) => format!("{} ~ {}", f.format("%Y-%m-%d"), range.to.format("%Y-%m-%d")),
    }
}

pub(super) fn parse_naive_date(raw: Option<&str>) -> Option<NaiveDate> {
    let s = raw?.trim();
    let prefix: String = s.chars().take(10).collect();
    if prefix.len() == 10 && prefix.is_ascii() {
        if let Ok(d) = NaiveDate::parse_from_str(&prefix, "%Y-%m-%d") {
            return Some(d);
        }
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Local).date_naive());
    }
    None
}

pub(super) fn month_in_range(raw: Option<&str>, range: &DayRange) -> bool {
    let Some(from) = range.from else {
        return true;
    };
    let Some(s) = raw.map(|x| x.trim()).filter(|x| !x.is_empty()) else {
        return false;
    };
    let ym: String = s.chars().take(7).collect();
    if ym.len() < 7 || !ym.is_ascii() {
        return false;
    }
    let from_ym = format!("{:04}-{:02}", from.year(), from.month());
    let to_ym = format!("{:04}-{:02}", range.to.year(), range.to.month());
    ym >= from_ym && ym <= to_ym
}

pub(super) fn date_in_range(raw: Option<&str>, range: &DayRange) -> bool {
    let Some(d) = parse_naive_date(raw) else {
        return range.from.is_none();
    };
    if let Some(f) = range.from {
        if d < f {
            return false;
        }
    }
    d <= range.to
}

pub(super) fn date_to_epoch_ms_start(d: NaiveDate) -> i64 {
    let ndt = d.and_hms_opt(0, 0, 0).unwrap_or_default();
    Local
        .from_local_datetime(&ndt)
        .earliest()
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

pub(super) fn date_to_epoch_ms_end(d: NaiveDate) -> i64 {
    let ndt = d.and_hms_milli_opt(23, 59, 59, 999).unwrap_or_default();
    Local
        .from_local_datetime(&ndt)
        .earliest()
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

