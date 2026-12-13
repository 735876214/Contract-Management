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

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly calc_amount_to_chinese_capital: (a: number, b: number) => [number, number];
    readonly calc_calc_amount: (a: number, b: number, c: number, d: number, e: number) => number;
    readonly calc_calc_benefit_rate: (a: number, b: number, c: number, d: number) => number;
    readonly calc_calc_benefit_wan: (a: number, b: number, c: number, d: number) => number;
    readonly calc_calc_cost_wan: (a: number, b: number, c: number, d: number) => number;
    readonly calc_calc_income_wan: (a: number, b: number, c: number, d: number) => number;
    readonly calc_calc_price_with_tax: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly calc_calc_rate_nullable: (a: number, b: number, c: number, d: number) => [number, number];
    readonly calc_calc_total_with_tax: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly calc_finite_or: (a: number, b: number, c: number) => number;
    readonly calc_is_yes_flag: (a: number, b: number) => number;
    readonly calc_mul_decimal: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly calc_num: (a: number, b: number) => [number, number];
    readonly calc_ratio: (a: number, b: number, c: number, d: number) => number;
    readonly calc_round: (a: number, b: number, c: number) => [number, number];
    readonly calc_round2: (a: number, b: number) => number;
    readonly calc_round4: (a: number, b: number) => number;
    readonly calc_sum_rounded: (a: number, b: number, c: number) => number;
    readonly calc_tax_amount_diff: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number];
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
