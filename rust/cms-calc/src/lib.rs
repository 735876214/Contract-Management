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
pub mod time;
pub mod format;
pub mod aggregate;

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

#[wasm_bindgen]
pub fn calc_is_procurement_task_type(v: &str) -> bool {
    procurement::is_procurement_task_type(v)
}

#[wasm_bindgen]
pub fn calc_default_final_price(
    passed_first: &str,
    first_pre_tax_total: &str,
    second_pre_tax_total: &str,
) -> Option<f64> {
    procurement::default_final_price(passed_first, first_pre_tax_total, second_pre_tax_total)
}

#[wasm_bindgen]
pub fn calc_lowest_price_suppliers_json(rows_json: &str) -> String {
    procurement::lowest_price_suppliers_json(rows_json)
}

#[wasm_bindgen]
pub fn calc_derive_cost_row_json(row_json: &str) -> String {
    procurement::derive_cost_row_json(row_json)
}

#[wasm_bindgen]
pub fn calc_summarize_cost_json(rows_json: &str) -> String {
    procurement::summarize_cost_json(rows_json)
}

#[wasm_bindgen]
pub fn calc_cost_rows_from_total_list_json(items_json: &str) -> String {
    procurement::cost_rows_from_total_list_json(items_json)
}

// ---------- time ----------

#[wasm_bindgen]
pub fn calc_format_day(date_str: Option<String>, epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<String> {
    time::format_day(date_str.as_deref(), epoch_ms, tz_offset_min)
}

#[wasm_bindgen]
pub fn calc_local_day_key(date_str: Option<String>, epoch_ms: Option<f64>, tz_offset_min: i32) -> String {
    time::local_day_key(date_str.as_deref(), epoch_ms, tz_offset_min)
}

#[wasm_bindgen]
pub fn calc_start_of_day_ms(date_str: Option<String>, epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<f64> {
    time::start_of_day_ms(date_str.as_deref(), epoch_ms, tz_offset_min)
}

#[wasm_bindgen]
pub fn calc_end_of_day_ms(date_str: Option<String>, epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<f64> {
    time::end_of_day_ms(date_str.as_deref(), epoch_ms, tz_offset_min)
}

#[wasm_bindgen]
pub fn calc_next_day_start_ms(date_str: Option<String>, epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<f64> {
    time::next_day_start_ms(date_str.as_deref(), epoch_ms, tz_offset_min)
}

#[wasm_bindgen]
pub fn calc_month_key(epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<String> {
    time::month_key(epoch_ms, tz_offset_min)
}

#[wasm_bindgen]
pub fn calc_parse_month_key(s: &str) -> Option<String> {
    time::parse_month_key(Some(s))
}

#[wasm_bindgen]
pub fn calc_period_month_key(s: &str) -> Option<String> {
    time::period_month_key(Some(s))
}

#[wasm_bindgen]
pub fn calc_compare_month_key(a: Option<String>, b: Option<String>) -> i32 {
    time::compare_month_key(a.as_deref(), b.as_deref())
}

#[wasm_bindgen]
pub fn calc_year_of(epoch_ms: Option<f64>, tz_offset_min: i32) -> Option<i32> {
    time::year_of(epoch_ms, tz_offset_min)
}

// ---------- format ----------

#[wasm_bindgen]
pub fn calc_fmt_amount(v: &str) -> String {
    format::fmt_amount(v)
}

#[wasm_bindgen]
pub fn calc_fmt_wan(v: &str) -> String {
    format::fmt_wan(v)
}

#[wasm_bindgen]
pub fn calc_fmt_qty(v: &str) -> String {
    format::fmt_qty(v)
}

#[wasm_bindgen]
pub fn calc_fmt_rate(v: &str, digits: i32) -> String {
    format::fmt_rate(v, digits)
}

// ---------- aggregate ----------

#[wasm_bindgen]
pub fn calc_canonical_month_key(
    value: Option<String>,
    epoch_ms: Option<f64>,
    tz_offset_min: i32,
) -> Option<String> {
    aggregate::canonical_month_key(value.as_deref(), epoch_ms, tz_offset_min)
}

#[wasm_bindgen]
pub fn calc_sort_month_keys_json(keys_json: &str, unknown_first: bool) -> String {
    aggregate::sort_month_keys_json(keys_json, unknown_first)
}

#[wasm_bindgen]
pub fn calc_group_sum_by_month_json(
    rows_json: &str,
    keep_unknown: bool,
    unknown_first: bool,
    digits: i32,
    tz_offset_min: i32,
) -> String {
    aggregate::group_sum_by_month_json(rows_json, keep_unknown, unknown_first, digits, tz_offset_min)
}

#[wasm_bindgen]
pub fn calc_cumulative_sum_by_month_json(
    monthly_json: &str,
    unknown_first: bool,
    digits: i32,
) -> String {
    aggregate::cumulative_sum_by_month_json(monthly_json, unknown_first, digits)
}

#[wasm_bindgen]
pub fn calc_group_sum_by_year_json(
    rows_json: &str,
    digits: i32,
    tz_offset_min: i32,
) -> String {
    aggregate::group_sum_by_year_json(rows_json, digits, tz_offset_min)
}

#[wasm_bindgen]
pub fn calc_month_sequence_json(now_epoch_ms: f64, tz_offset_min: i32, count: i32) -> String {
    aggregate::month_sequence_json(now_epoch_ms, tz_offset_min, count)
}

#[wasm_bindgen]
pub fn calc_sum_amounts_json(amounts_json: &str, digits: i32) -> f64 {
    aggregate::sum_amounts_json(amounts_json, digits)
}

#[wasm_bindgen]
pub fn calc_settlement_amount_of(
    actual_amount: Option<String>,
    amount: Option<String>,
    priority: &str,
) -> Option<f64> {
    aggregate::settlement_amount_of(actual_amount.as_deref(), amount.as_deref(), priority)
}

#[wasm_bindgen]
pub fn calc_audited_amount_of(
    actual_amount: Option<String>,
    amount: Option<String>,
) -> Option<f64> {
    aggregate::audited_amount_of(actual_amount.as_deref(), amount.as_deref())
}

#[wasm_bindgen]
pub fn calc_submitted_amount_of(
    actual_amount: Option<String>,
    amount: Option<String>,
) -> Option<f64> {
    aggregate::submitted_amount_of(actual_amount.as_deref(), amount.as_deref())
}
