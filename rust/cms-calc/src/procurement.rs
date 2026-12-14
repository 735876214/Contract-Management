//! 采购域派生纯函数——`packages/calc/src/procurement.ts` 中的**纯标量**部分等价实现。
//! 对象/数组 shape 的部分（defaultFinalPrice/lowestPriceSuppliers/deriveCostRow/summarizeCost/
//! costRowsFromTotalList）不迁，留 TS。

use crate::amounts::mul_decimal;
use crate::money::round2;
use crate::numeric::num;

/// 「是」判定：trim + 大写 ∈ {是, Y, YES, TRUE, 1}。
pub fn is_yes_flag(v: &str) -> bool {
    let s = v.trim().to_uppercase();
    matches!(s.as_str(), "是" | "Y" | "YES" | "TRUE" | "1")
}

fn to_wan(price: &str, qty: &str) -> f64 {
    let yuan = mul_decimal(price, qty, 2).unwrap_or(0.0);
    round2(Some(yuan / 10000.0))
}

/// 清单收入(万元) = 收入单价(元) × 数量 ÷ 10000。
pub fn calc_income_wan(income_price: &str, qty: &str) -> f64 {
    to_wan(income_price, qty)
}

/// 预计采购成本(万元) = 控制价(元) × 数量 ÷ 10000。
pub fn calc_cost_wan(plan_price: &str, qty: &str) -> f64 {
    to_wan(plan_price, qty)
}

/// 预计效益额(万元) = 清单收入 − 采购成本（round2）。
pub fn calc_benefit_wan(income: &str, cost: &str) -> f64 {
    round2(Some(num(income).unwrap_or(0.0) - num(cost).unwrap_or(0.0)))
}

/// 效益率(%) = 效益额/收入×100（round2）；收入=0 → 0。
pub fn calc_benefit_rate(income: &str, benefit: &str) -> f64 {
    let i = num(income).unwrap_or(0.0);
    if i == 0.0 {
        return 0.0;
    }
    round2(Some((num(benefit).unwrap_or(0.0) / i) * 100.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yes_flag() {
        assert!(is_yes_flag("是"));
        assert!(is_yes_flag("Y"));
        assert!(is_yes_flag("yes"));
        assert!(is_yes_flag("TRUE"));
        assert!(is_yes_flag("1"));
        assert!(is_yes_flag("  1 "));
        assert!(!is_yes_flag("否"));
        assert!(!is_yes_flag(""));
    }

    #[test]
    fn wan_cases() {
        assert_eq!(calc_income_wan("100", "10"), 0.1);
        assert_eq!(calc_income_wan("1.005", "3"), 0.0);
        assert_eq!(calc_income_wan("1234.56", "7"), 0.86);
        assert_eq!(calc_cost_wan("1234.56", "7"), 0.86);
    }

    #[test]
    fn benefit_cases() {
        assert_eq!(calc_benefit_wan("10", "8"), 2.0);
        assert_eq!(calc_benefit_wan("8", "10"), -2.0);
        assert_eq!(calc_benefit_wan("", ""), 0.0);
        assert_eq!(calc_benefit_rate("0", "50"), 0.0);
        assert_eq!(calc_benefit_rate("100", "20"), 20.0);
        assert_eq!(calc_benefit_rate("50", "10"), 20.0);
    }
}
