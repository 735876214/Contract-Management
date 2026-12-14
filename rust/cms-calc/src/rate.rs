//! 比率——`packages/calc/src/rate.ts` 等价实现。
//! 税率单轨为百分数（13 = 13%）。

use crate::money::round2;
use crate::numeric::num;

/// 占比(%) = numerator/denominator×100，round2；分母 0/无效 → 0。
pub fn ratio(numerator: &str, denominator: &str) -> f64 {
    let d = num(denominator);
    match d {
        Some(dv) if dv != 0.0 => round2(Some(((num_or_zero(numerator)) / dv) * 100.0)),
        _ => 0.0,
    }
}

/// 差额比率(%) = (base−deal)/base×100，round2；base 为 null 或 0 或 deal 为 null → None。
pub fn calc_rate_nullable(base: &str, deal: &str) -> Option<f64> {
    let b = num(base);
    let d = num(deal);
    match (b, d) {
        (Some(bv), Some(dv)) if bv != 0.0 => Some(round2(Some(((bv - dv) / bv) * 100.0))),
        _ => None,
    }
}

fn num_or_zero(s: &str) -> f64 {
    num(s).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratio_cases() {
        assert_eq!(ratio("0", "5"), 0.0);
        assert_eq!(ratio("100", "0"), 0.0);
        assert_eq!(ratio("50", "200"), 25.0);
    }

    #[test]
    fn rate_nullable() {
        assert_eq!(calc_rate_nullable("0", "5"), None);
        assert_eq!(calc_rate_nullable("100", "80"), Some(20.0));
        assert_eq!(calc_rate_nullable("", "80"), None);
        assert_eq!(calc_rate_nullable("100", ""), None);
    }
}
