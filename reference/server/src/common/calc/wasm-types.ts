/**
 * wasm-pack `--target nodejs` 产物的最小类型声明（供 calc-engine.ts 引用）。
 * 只声明我们实际用到的导出，与 `packages/calc/wasm/calc-node/cms_calc.d.ts` 保持一致。
 * 边界：可能为 null 的返回类型是 `number | undefined`（wasm-bindgen 的 Option<f64>）。
 */

export interface CalcWasm {
  calc_round(n: number | null | undefined, digits: number): number | undefined;
  calc_round2(n?: number | null): number;
  calc_round4(n?: number | null): number;
  calc_amount_to_chinese_capital(input: string): string;
  calc_num(s: string): number | undefined;
  calc_finite_or(s: string, fallback: number): number;
  calc_mul_decimal(a: string, b: string, digits: number): number | undefined;
  calc_calc_amount(price: string, qty: string, digits: number): number;
  calc_calc_price_with_tax(price_before_tax: string, tax_pct: string, digits: number): number | undefined;
  calc_calc_total_with_tax(price_with_tax: string, qty: string, digits: number): number | undefined;
  calc_tax_amount_diff(before_tax: string, tax_pct: string, with_tax: string, digits: number): number | undefined;
  calc_sum_rounded(values: Float64Array | number[], digits: number): number;
  calc_ratio(numerator: string, denominator: string): number;
  calc_calc_rate_nullable(base: string, deal: string): number | undefined;
  calc_is_yes_flag(v: string): boolean;
  calc_calc_income_wan(income_price: string, qty: string): number;
  calc_calc_cost_wan(plan_price: string, qty: string): number;
  calc_calc_benefit_wan(income: string, cost: string): number;
  calc_calc_benefit_rate(income: string, benefit: string): number;
}

export interface CsvWasm {
  parse_csv(text: string): string; // JSON 二维字符串数组
}
