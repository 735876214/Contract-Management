/* tslint:disable */
/* eslint-disable */

export function calc_amount_to_chinese_capital(input: string): string;

export function calc_calc_amount(price: string, qty: string, digits: number): number;

export function calc_calc_benefit_rate(income: string, benefit: string): number;

export function calc_calc_benefit_wan(income: string, cost: string): number;

export function calc_calc_cost_wan(plan_price: string, qty: string): number;

export function calc_calc_income_wan(income_price: string, qty: string): number;

export function calc_calc_price_with_tax(price_before_tax: string, tax_pct: string, digits: number): number | undefined;

export function calc_calc_rate_nullable(base: string, deal: string): number | undefined;

export function calc_calc_total_with_tax(price_with_tax: string, qty: string, digits: number): number | undefined;

export function calc_finite_or(s: string, fallback: number): number;

export function calc_is_yes_flag(v: string): boolean;

export function calc_mul_decimal(a: string, b: string, digits: number): number | undefined;

export function calc_num(s: string): number | undefined;

export function calc_ratio(numerator: string, denominator: string): number;

export function calc_round(n: number | null | undefined, digits: number): number | undefined;

export function calc_round2(n?: number | null): number;

export function calc_round4(n?: number | null): number;

export function calc_sum_rounded(values: Float64Array | number[], digits: number): number;

export function calc_tax_amount_diff(before_tax: string, tax_pct: string, with_tax: string, digits: number): number | undefined;
