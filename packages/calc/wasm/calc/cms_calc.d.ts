/* tslint:disable */
/* eslint-disable */

export function calc_amount_to_chinese_capital(input: string): string;

export function calc_audited_amount_of(actual_amount?: string | null, amount?: string | null): number | undefined;

export function calc_calc_amount(price: string, qty: string, digits: number): number;

export function calc_calc_benefit_rate(income: string, benefit: string): number;

export function calc_calc_benefit_wan(income: string, cost: string): number;

export function calc_calc_cost_wan(plan_price: string, qty: string): number;

export function calc_calc_income_wan(income_price: string, qty: string): number;

export function calc_calc_price_with_tax(price_before_tax: string, tax_pct: string, digits: number): number | undefined;

export function calc_calc_rate_nullable(base: string, deal: string): number | undefined;

export function calc_calc_total_with_tax(price_with_tax: string, qty: string, digits: number): number | undefined;

export function calc_canonical_month_key(value: string | null | undefined, epoch_ms: number | null | undefined, tz_offset_min: number): string | undefined;

export function calc_compare_month_key(a?: string | null, b?: string | null): number;

export function calc_cost_rows_from_total_list_json(items_json: string): string;

export function calc_cumulative_sum_by_month_json(monthly_json: string, unknown_first: boolean, digits: number): string;

export function calc_default_final_price(passed_first: string, first_pre_tax_total: string, second_pre_tax_total: string): number | undefined;

export function calc_derive_cost_row_json(row_json: string): string;

export function calc_end_of_day_ms(date_str: string | null | undefined, epoch_ms: number | null | undefined, tz_offset_min: number): number | undefined;

export function calc_finite_or(s: string, fallback: number): number;

export function calc_fmt_amount(v: string): string;

export function calc_fmt_qty(v: string): string;

export function calc_fmt_rate(v: string, digits: number): string;

export function calc_fmt_wan(v: string): string;

export function calc_format_day(date_str: string | null | undefined, epoch_ms: number | null | undefined, tz_offset_min: number): string | undefined;

export function calc_group_sum_by_month_json(rows_json: string, keep_unknown: boolean, unknown_first: boolean, digits: number, tz_offset_min: number): string;

export function calc_group_sum_by_year_json(rows_json: string, digits: number, tz_offset_min: number): string;

export function calc_is_procurement_task_type(v: string): boolean;

export function calc_is_yes_flag(v: string): boolean;

export function calc_local_day_key(date_str: string | null | undefined, epoch_ms: number | null | undefined, tz_offset_min: number): string;

export function calc_lowest_price_suppliers_json(rows_json: string): string;

export function calc_month_key(epoch_ms: number | null | undefined, tz_offset_min: number): string | undefined;

export function calc_month_sequence_json(now_epoch_ms: number, tz_offset_min: number, count: number): string;

export function calc_mul_decimal(a: string, b: string, digits: number): number | undefined;

export function calc_next_day_start_ms(date_str: string | null | undefined, epoch_ms: number | null | undefined, tz_offset_min: number): number | undefined;

export function calc_num(s: string): number | undefined;

export function calc_parse_month_key(s: string): string | undefined;

export function calc_period_month_key(s: string): string | undefined;

export function calc_ratio(numerator: string, denominator: string): number;

export function calc_round(n: number | null | undefined, digits: number): number | undefined;

export function calc_round2(n?: number | null): number;

export function calc_round4(n?: number | null): number;

export function calc_settlement_amount_of(actual_amount: string | null | undefined, amount: string | null | undefined, priority: string): number | undefined;

export function calc_sort_month_keys_json(keys_json: string, unknown_first: boolean): string;

export function calc_start_of_day_ms(date_str: string | null | undefined, epoch_ms: number | null | undefined, tz_offset_min: number): number | undefined;

export function calc_submitted_amount_of(actual_amount?: string | null, amount?: string | null): number | undefined;

export function calc_sum_amounts_json(amounts_json: string, digits: number): number;

export function calc_sum_rounded(values: Float64Array | number[], digits: number): number;

export function calc_summarize_cost_json(rows_json: string): string;

export function calc_tax_amount_diff(before_tax: string, tax_pct: string, with_tax: string, digits: number): number | undefined;

export function calc_year_of(epoch_ms: number | null | undefined, tz_offset_min: number): number | undefined;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly calc_amount_to_chinese_capital: (a: number, b: number) => [number, number];
    readonly calc_audited_amount_of: (a: number, b: number, c: number, d: number) => [number, number];
    readonly calc_calc_amount: (a: number, b: number, c: number, d: number, e: number) => number;
    readonly calc_calc_benefit_rate: (a: number, b: number, c: number, d: number) => number;
    readonly calc_calc_benefit_wan: (a: number, b: number, c: number, d: number) => number;
    readonly calc_calc_cost_wan: (a: number, b: number, c: number, d: number) => number;
    readonly calc_calc_income_wan: (a: number, b: number, c: number, d: number) => number;
    readonly calc_calc_price_with_tax: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly calc_calc_rate_nullable: (a: number, b: number, c: number, d: number) => [number, number];
    readonly calc_calc_total_with_tax: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly calc_canonical_month_key: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly calc_compare_month_key: (a: number, b: number, c: number, d: number) => number;
    readonly calc_cost_rows_from_total_list_json: (a: number, b: number) => [number, number];
    readonly calc_cumulative_sum_by_month_json: (a: number, b: number, c: number, d: number) => [number, number];
    readonly calc_default_final_price: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number];
    readonly calc_derive_cost_row_json: (a: number, b: number) => [number, number];
    readonly calc_end_of_day_ms: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly calc_finite_or: (a: number, b: number, c: number) => number;
    readonly calc_fmt_amount: (a: number, b: number) => [number, number];
    readonly calc_fmt_qty: (a: number, b: number) => [number, number];
    readonly calc_fmt_rate: (a: number, b: number, c: number) => [number, number];
    readonly calc_fmt_wan: (a: number, b: number) => [number, number];
    readonly calc_format_day: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly calc_group_sum_by_month_json: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number];
    readonly calc_group_sum_by_year_json: (a: number, b: number, c: number, d: number) => [number, number];
    readonly calc_is_procurement_task_type: (a: number, b: number) => number;
    readonly calc_is_yes_flag: (a: number, b: number) => number;
    readonly calc_local_day_key: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly calc_lowest_price_suppliers_json: (a: number, b: number) => [number, number];
    readonly calc_month_key: (a: number, b: number, c: number) => [number, number];
    readonly calc_month_sequence_json: (a: number, b: number, c: number) => [number, number];
    readonly calc_mul_decimal: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly calc_next_day_start_ms: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly calc_num: (a: number, b: number) => [number, number];
    readonly calc_parse_month_key: (a: number, b: number) => [number, number];
    readonly calc_period_month_key: (a: number, b: number) => [number, number];
    readonly calc_ratio: (a: number, b: number, c: number, d: number) => number;
    readonly calc_round: (a: number, b: number, c: number) => [number, number];
    readonly calc_round2: (a: number, b: number) => number;
    readonly calc_round4: (a: number, b: number) => number;
    readonly calc_settlement_amount_of: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number];
    readonly calc_sort_month_keys_json: (a: number, b: number, c: number) => [number, number];
    readonly calc_start_of_day_ms: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly calc_submitted_amount_of: (a: number, b: number, c: number, d: number) => [number, number];
    readonly calc_sum_amounts_json: (a: number, b: number, c: number) => number;
    readonly calc_sum_rounded: (a: number, b: number, c: number) => number;
    readonly calc_summarize_cost_json: (a: number, b: number) => [number, number];
    readonly calc_tax_amount_diff: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number];
    readonly calc_year_of: (a: number, b: number, c: number) => number;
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
