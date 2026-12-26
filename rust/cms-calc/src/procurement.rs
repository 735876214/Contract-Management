//! 采购域派生纯函数（对齐 `packages/calc/src/procurement.ts` 与 `procurement-status.ts`）。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::amounts::mul_decimal;
use crate::money::round2;
use crate::numeric::num;

fn val_to_str(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => {
            if *b {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        _ => String::new(),
    }
}

fn val_to_num_str(v: &Value) -> String {
    match v {
        Value::Bool(b) => if *b { "1".to_string() } else { "0".to_string() },
        _ => val_to_str(v),
    }
}

/// 采购任务类型判定（精确匹配 `FRAMEWORK` / `SINGLE` / `EMERGENCY`）。
pub fn is_procurement_task_type(v: &str) -> bool {
    matches!(v, "FRAMEWORK" | "SINGLE" | "EMERGENCY")
}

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

/// 候选人「最终确认不含税价格」的默认回退：
/// 优先第二轮报价（仅当通过第一轮且有报价），否则回退第一轮报价；都没有返回 `None`。
pub fn default_final_price(
    passed_first: &str,
    first_pre_tax_total: &str,
    second_pre_tax_total: &str,
) -> Option<f64> {
    let first = num(first_pre_tax_total);
    let second = num(second_pre_tax_total);
    if is_yes_flag(passed_first) && second.is_some() {
        second
    } else {
        first
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InquiryRowInput {
    #[serde(default)]
    unit: Value,
    #[serde(default)]
    total_price: Value,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LowestPriceSupplier {
    pub supplier: String,
    pub amount: f64,
}

/// 从询价情况表取「报价最低」的单位与金额（并列最低全部保留）。
pub fn lowest_price_suppliers_json(rows_json: &str) -> String {
    let rows: Vec<Option<InquiryRowInput>> = serde_json::from_str(rows_json).unwrap_or_default();
    let priced: Vec<LowestPriceSupplier> = rows
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let unit = val_to_str(&r.unit).trim().to_string();
            if unit.is_empty() {
                return None;
            }
            let price_str = val_to_num_str(&r.total_price);
            let amount = num(&price_str)?;
            Some(LowestPriceSupplier {
                supplier: unit,
                amount,
            })
        })
        .collect();
    if priced.is_empty() {
        return "[]".to_string();
    }
    let min = priced.iter().map(|r| r.amount).fold(f64::INFINITY, f64::min);
    let filtered: Vec<LowestPriceSupplier> =
        priced.into_iter().filter(|r| r.amount == min).collect();
    serde_json::to_string(&filtered).unwrap_or_else(|_| "[]".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CostRowInput {
    #[serde(default)]
    income: Value,
    #[serde(default)]
    cost: Value,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DerivedCostRow {
    pub income: f64,
    pub cost: f64,
    pub benefit: f64,
    pub rate: f64,
}

/// 单行派生值：清单收入 / 预计采购成本 / 预计效益额 / 效益率。
pub fn derive_cost_row(income: &str, cost: &str) -> DerivedCostRow {
    let inc = round2(Some(num(income).unwrap_or(0.0)));
    let cst = round2(Some(num(cost).unwrap_or(0.0)));
    let benefit = round2(Some(inc - cst));
    let rate = if inc == 0.0 {
        0.0
    } else {
        round2(Some((benefit / inc) * 100.0))
    };
    DerivedCostRow {
        income: inc,
        cost: cst,
        benefit,
        rate,
    }
}

pub fn derive_cost_row_json(row_json: &str) -> String {
    let row: CostRowInput = serde_json::from_str(row_json).unwrap_or(CostRowInput {
        income: Value::Null,
        cost: Value::Null,
    });
    let derived = derive_cost_row(&val_to_num_str(&row.income), &val_to_num_str(&row.cost));
    serde_json::to_string(&derived)
        .unwrap_or_else(|_| r#"{"income":0.0,"cost":0.0,"benefit":0.0,"rate":0.0}"#.to_string())
}

/// 表底汇总：清单收入、预计采购成本、预计效益额（效益率按合计口径计算）。
pub fn summarize_cost_json(rows_json: &str) -> String {
    let rows: Vec<Option<CostRowInput>> = serde_json::from_str(rows_json).unwrap_or_default();
    let mut income = 0.0_f64;
    let mut cost = 0.0_f64;
    let mut benefit = 0.0_f64;
    for r in rows.into_iter().flatten() {
        let d = derive_cost_row(&val_to_num_str(&r.income), &val_to_num_str(&r.cost));
        income = round2(Some(income + d.income));
        cost = round2(Some(cost + d.cost));
        benefit = round2(Some(benefit + d.benefit));
    }
    let rate = if income == 0.0 {
        0.0
    } else {
        round2(Some((benefit / income) * 100.0))
    };
    serde_json::to_string(&DerivedCostRow {
        income,
        cost,
        benefit,
        rate,
    })
    .unwrap_or_else(|_| r#"{"income":0.0,"cost":0.0,"benefit":0.0,"rate":0.0}"#.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TotalListRowInput {
    #[serde(default)]
    material_name: Value,
    #[serde(default)]
    spec: Value,
    #[serde(default)]
    qty: Value,
    #[serde(default)]
    income_price: Value,
    #[serde(default)]
    plan_price: Value,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct CostRowFromTotal {
    material_name: String,
    spec: String,
    income: f64,
    cost: f64,
}

/// 由「总采购清单」明细换算成本分析表的初始行（income/cost 单位：万元）。
pub fn cost_rows_from_total_list_json(items_json: &str) -> String {
    let items: Vec<Option<TotalListRowInput>> = serde_json::from_str(items_json).unwrap_or_default();
    let out: Vec<CostRowFromTotal> = items
        .into_iter()
        .flatten()
        .map(|i| {
            let qty = val_to_num_str(&i.qty);
            CostRowFromTotal {
                material_name: val_to_str(&i.material_name),
                spec: val_to_str(&i.spec),
                income: calc_income_wan(&val_to_num_str(&i.income_price), &qty),
                cost: calc_cost_wan(&val_to_num_str(&i.plan_price), &qty),
            }
        })
        .collect();
    serde_json::to_string(&out).unwrap_or_else(|_| "[]".to_string())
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

    #[test]
    fn task_type_and_derived_helpers() {
        assert!(is_procurement_task_type("FRAMEWORK"));
        assert!(is_procurement_task_type("SINGLE"));
        assert!(is_procurement_task_type("EMERGENCY"));
        assert!(!is_procurement_task_type("framework"));
        assert!(!is_procurement_task_type("OTHER"));

        assert_eq!(default_final_price("是", "100", "90"), Some(90.0));
        assert_eq!(default_final_price("否", "100", "90"), Some(100.0));
        assert_eq!(default_final_price("是", "100", ""), Some(100.0));
        assert_eq!(default_final_price("否", "", "90"), None);

        let lowest = lowest_price_suppliers_json(
            r#"[{"unit":"A公司","totalPrice":120},{"unit":"B公司","totalPrice":"100"},{"unit":"C公司","totalPrice":100},{"unit":"","totalPrice":50}]"#,
        );
        assert_eq!(
            lowest,
            r#"[{"supplier":"B公司","amount":100.0},{"supplier":"C公司","amount":100.0}]"#
        );

        assert_eq!(
            derive_cost_row_json(r#"{"income":"100","cost":"80"}"#),
            r#"{"income":100.0,"cost":80.0,"benefit":20.0,"rate":20.0}"#
        );
        assert_eq!(
            summarize_cost_json(r#"[{"income":100,"cost":80},{"income":50,"cost":40}]"#),
            r#"{"income":150.0,"cost":120.0,"benefit":30.0,"rate":20.0}"#
        );
        assert_eq!(
            cost_rows_from_total_list_json(
                r#"[{"materialName":"钢筋","spec":"HRB400","qty":10,"incomePrice":5000,"planPrice":4000}]"#
            ),
            r#"[{"materialName":"钢筋","spec":"HRB400","income":5.0,"cost":4.0}]"#
        );

        // null 元素应被安全跳过，不应清空整批结果
        assert_eq!(
            lowest_price_suppliers_json(r#"[null,{"unit":"A","totalPrice":50}]"#),
            r#"[{"supplier":"A","amount":50.0}]"#
        );
        assert_eq!(
            summarize_cost_json(r#"[null,{"income":100,"cost":80}]"#),
            r#"{"income":100.0,"cost":80.0,"benefit":20.0,"rate":20.0}"#
        );
        assert_eq!(
            cost_rows_from_total_list_json(r#"[null,{"materialName":"水泥","qty":10,"incomePrice":1000,"planPrice":800}]"#),
            r#"[{"materialName":"水泥","spec":"","income":1.0,"cost":0.8}]"#
        );
    }
}
