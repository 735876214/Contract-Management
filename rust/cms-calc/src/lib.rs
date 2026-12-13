//! @cms/calc 数值核 → WASM。TS 侧薄包装（cms-calc.wasm.ts）从这里导出调用。
//!
//! 边界约定（与 rust/calc-fn-map.json 一致）：
//! - 标量 f64；可能为 null 的返回用 `Option<f64>`（wasm-bindgen → `number | undefined`，TS 薄层 `?? null`）。
//! - 金额精确乘除的入参用十进制字符串 `&str`（TS 薄层把 number 用 String(v) 传入）。
//! - digits 用 i32。

pub mod jsnum;
pub mod money;
pub mod amounts;
pub mod numeric;
pub mod rate;
pub mod procurement;

use wasm_bindgen::prelude::*;

// ---------- money ----------

#[wasm_bindgen]
pub fn calc_round(n: Option<f64>, digits: i32) -> Option<f64> {
    money::round(n, digits)
}

#[wasm_bindgen]
pub fn calc_round2(n: Option<f64>) -> f64 {
    money::round2(n)
}

#[wasm_bindgen]
pub fn calc_round4(n: Option<f64>) -> f64 {
    money::round4(n)
}

#[wasm_bindgen]
pub fn calc_amount_to_chinese_capital(input: &str) -> String {
    money::amount_to_chinese_capital(input)
}

// ---------- numeric ----------

#[wasm_bindgen]
pub fn calc_num(s: &str) -> Option<f64> {
    numeric::num(s)
}

#[wasm_bindgen]
pub fn calc_finite_or(s: &str, fallback: f64) -> f64 {
    numeric::finite_or(s, fallback)
}

// ---------- amounts ----------

#[wasm_bindgen]
pub fn calc_mul_decimal(a: &str, b: &str, digits: i32) -> Option<f64> {
    amounts::mul_decimal(a, b, digits)
}

#[wasm_bindgen]
pub fn calc_calc_amount(price: &str, qty: &str, digits: i32) -> f64 {
    amounts::calc_amount(price, qty, digits)
}

#[wasm_bindgen]
pub fn calc_calc_price_with_tax(price_before_tax: &str, tax_pct: &str, digits: i32) -> Option<f64> {
    amounts::calc_price_with_tax(price_before_tax, tax_pct, digits)
}

#[wasm_bindgen]
pub fn calc_calc_total_with_tax(price_with_tax: &str, qty: &str, digits: i32) -> Option<f64> {
    amounts::calc_total_with_tax(price_with_tax, qty, digits)
}

#[wasm_bindgen]
pub fn calc_tax_amount_diff(before_tax: &str, tax_pct: &str, with_tax: &str, digits: i32) -> Option<f64> {
    amounts::tax_amount_diff(before_tax, tax_pct, with_tax, digits)
}

#[wasm_bindgen]
pub fn calc_sum_rounded(values: &[f64], digits: i32) -> f64 {
    amounts::sum_rounded(values, digits)
}

// ---------- rate ----------

#[wasm_bindgen]
pub fn calc_ratio(numerator: &str, denominator: &str) -> f64 {
    rate::ratio(numerator, denominator)
}

#[wasm_bindgen]
pub fn calc_calc_rate_nullable(base: &str, deal: &str) -> Option<f64> {
    rate::calc_rate_nullable(base, deal)
}

// ---------- procurement ----------

#[wasm_bindgen]
pub fn calc_is_yes_flag(v: &str) -> bool {
    procurement::is_yes_flag(v)
}

#[wasm_bindgen]
pub fn calc_calc_income_wan(income_price: &str, qty: &str) -> f64 {
    procurement::calc_income_wan(income_price, qty)
}

#[wasm_bindgen]
pub fn calc_calc_cost_wan(plan_price: &str, qty: &str) -> f64 {
    procurement::calc_cost_wan(plan_price, qty)
}

#[wasm_bindgen]
pub fn calc_calc_benefit_wan(income: &str, cost: &str) -> f64 {
    procurement::calc_benefit_wan(income, cost)
}

#[wasm_bindgen]
pub fn calc_calc_benefit_rate(income: &str, benefit: &str) -> f64 {
    procurement::calc_benefit_rate(income, benefit)
}
