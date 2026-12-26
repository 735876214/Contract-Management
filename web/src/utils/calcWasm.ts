/**
 * 前端 WASM 计算引擎**可选加载器**（默认关闭）。
 *
 * ⚠️ 默认 `VITE_CALC_ENGINE=ts`：前端继续用 `@cms/calc` 的 TS 实现（现已由
 * `server/test/frontendChainParity.spec.mts` 锁住与后端一致）。本加载器只在
 * `VITE_CALC_ENGINE=wasm` 时**尝试**加载 wasm 产物，失败自动回退 TS，不影响页面。
 *
 * 为什么不在本文件静态 `import ... .wasm`：静态资源会进入构建期依赖，改变 web 打包产物；
 * 这里用**运行时 fetch + initSync**，对现有 vite build 零影响（未启用时连 fetch 都不发）。
 *
 * 产物来源：`packages/calc/wasm/calc/`（wasm-pack `--target web`）。由 vite 插件
 * `web/vite-plugins/calcWasmAssets.ts` 暴露成 `/calc-wasm/calc/*`（dev 中间件读同一份；
 * build 时 emit 到 dist，不重复入库），路径可由 `VITE_CALC_WASM_URL` 覆盖。
 *
 * ⚠️ web 运行时启用 wasm 必须在**有浏览器的环境**跑 `npm run build` 并真渲染核对（见 CLAUDE.md §5.5）。
 * 已用 headless Edge 真渲染核对（VITE_CALC_ENGINE=wasm）——见 docs/rust-wasm-migration-plan.md §11.3。
 */
import * as ts from '@cms/calc';

type Engine = 'ts' | 'wasm';

let _engine: Engine = (import.meta as any).env?.VITE_CALC_ENGINE === 'wasm' ? 'wasm' : 'ts';
let _wasmCalc: any = null;
let _initPromise: Promise<boolean> | null = null;

export function activeEngine(): Engine {
  return _engine;
}

/** 幂等初始化：wasm 未启用或加载失败都返回 false（调用方回退 ts） */
export function ensureCalcWasm(): Promise<boolean> {
  if (_engine !== 'wasm') return Promise.resolve(false);
  if (_initPromise) return _initPromise;
  _initPromise = (async () => {
    try {
      const base = (import.meta as any).env?.VITE_CALC_WASM_URL || '/calc-wasm/calc';
      // 动态导入 wasm-pack 的 --target web 绑定（其本身是 ESM，vite 能处理动态 import）
      const mod: any = await import(/* @vite-ignore */ `${base}/cms_calc.js`);
      const wasmUrl = `${base}/cms_calc_bg.wasm`;
      const resp = await fetch(wasmUrl);
      if (!resp.ok) throw new Error(`HTTP ${resp.status} fetching ${wasmUrl}`);
      const bytes = await resp.arrayBuffer();
      mod.initSync({ module: bytes });
      _wasmCalc = mod;
      (globalThis as any).__CMS_CALC_ENGINE__ = 'wasm'; // 供真渲染核对（headless Edge）读
      return true;
    } catch (e) {
      console.warn('[calcWasm] WASM 加载失败，回退 ts：' + (e as Error).message);
      _engine = 'ts';
      _wasmCalc = null;
      return false;
    }
  })();
  return _initPromise;
}

/** 供测试：强制重置引擎（未加载 wasm 时回退 ts） */
export function __resetEngine(engine: Engine): void {
  _engine = engine;
  _initPromise = null;
  if (engine === 'ts') _wasmCalc = null;
}

const numToStr = (v: unknown): string => {
  if (v === null || v === undefined) return '';
  if (typeof v === 'boolean') return v ? '1' : '0';
  return String(v);
};
const onWasm = (): boolean => _engine === 'wasm' && !!_wasmCalc;

// ---- money ----

export function round(n: number | null | undefined, digits = 2): number | null {
  if (onWasm()) {
    const r = _wasmCalc.calc_round(n ?? null, digits);
    return r === undefined ? null : r;
  }
  return ts.round(n, digits);
}

export const round2 = (n: number | null | undefined): number =>
  onWasm() ? _wasmCalc.calc_round2(n ?? null) : ts.round2(n);

export const round4 = (n: number | null | undefined): number =>
  onWasm() ? _wasmCalc.calc_round4(n ?? null) : ts.round4(n);

export function amountToChineseCapital(input: number | string | null | undefined): string {
  return onWasm() ? _wasmCalc.calc_amount_to_chinese_capital(numToStr(input)) : ts.amountToChineseCapital(input);
}

// ---- numeric ----

export function num(v: unknown): number | null {
  if (onWasm()) {
    const r = _wasmCalc.calc_num(numToStr(v));
    return r === undefined ? null : r;
  }
  return ts.num(v);
}

/** 语义别名：`num` 的强调「取不到就是没有」的写法 */
export const numOrNull = num;

export function finiteOr(v: unknown, fallback = 0): number {
  return onWasm() ? _wasmCalc.calc_finite_or(numToStr(v), fallback) : ts.finiteOr(v, fallback);
}

export function sum<T = any>(list: T[], pick: (item: T) => unknown): number {
  if (onWasm()) {
    return list.reduce<number>((acc, item) => acc + (num(pick(item)) || 0), 0);
  }
  return ts.sum(list, pick);
}

export {
  PROCUREMENT_TASK_TYPES,
  PROCUREMENT_TASK_STATUSES,
  PROCUREMENT_TASK_STATUS_LABELS,
} from '@cms/calc';

// ---- amounts ----

export function mulDecimal(a: unknown, b: unknown, digits = 2): number | null {
  if (onWasm()) {
    const r = _wasmCalc.calc_mul_decimal(numToStr(a), numToStr(b), digits);
    return r === undefined ? null : r;
  }
  return ts.mulDecimal(a, b, digits);
}

export function calcAmount(price: unknown, qty: unknown, digits = 2): number {
  return onWasm() ? _wasmCalc.calc_calc_amount(numToStr(price), numToStr(qty), digits) : ts.calcAmount(price, qty, digits);
}

export function calcPriceWithTax(priceBeforeTax: unknown, taxPct: unknown, digits = 4): number | null {
  if (onWasm()) {
    const r = _wasmCalc.calc_calc_price_with_tax(numToStr(priceBeforeTax), numToStr(taxPct), digits);
    return r === undefined ? null : r;
  }
  return ts.calcPriceWithTax(priceBeforeTax, taxPct, digits);
}

export function calcTotalWithTax(priceWithTax: unknown, qty: unknown, digits = 4): number | null {
  if (onWasm()) {
    const r = _wasmCalc.calc_calc_total_with_tax(numToStr(priceWithTax), numToStr(qty), digits);
    return r === undefined ? null : r;
  }
  return ts.calcTotalWithTax(priceWithTax, qty, digits);
}

export function taxAmountDiff(beforeTax: unknown, taxPct: unknown, withTax: unknown, digits = 2): number | null {
  if (onWasm()) {
    const r = _wasmCalc.calc_tax_amount_diff(numToStr(beforeTax), numToStr(taxPct), numToStr(withTax), digits);
    return r === undefined ? null : r;
  }
  return ts.taxAmountDiff(beforeTax, taxPct, withTax, digits);
}

export function sumRounded(values: Array<number | null | undefined>, digits = 2): number {
  return onWasm()
    ? _wasmCalc.calc_sum_rounded(Float64Array.from(values.map((v) => v ?? 0)), digits)
    : ts.sumRounded(values, digits);
}

// ---- rate ----

export function ratio(numerator: unknown, denominator: unknown): number {
  return onWasm() ? _wasmCalc.calc_ratio(numToStr(numerator), numToStr(denominator)) : ts.ratio(numerator, denominator);
}

export function calcRateNullable(base: unknown, deal: unknown): number | null {
  if (onWasm()) {
    const r = _wasmCalc.calc_calc_rate_nullable(numToStr(base), numToStr(deal));
    return r === undefined ? null : r;
  }
  return ts.calcRateNullable(base, deal);
}

// ---- procurement ----

export function isYesFlag(v: unknown): boolean {
  return onWasm() ? _wasmCalc.calc_is_yes_flag(numToStr(v)) : ts.isYesFlag(v);
}

export function calcIncomeWan(incomePrice: unknown, qty: unknown): number {
  return onWasm()
    ? _wasmCalc.calc_calc_income_wan(numToStr(incomePrice), numToStr(qty))
    : ts.calcIncomeWan(incomePrice, qty);
}

export function calcCostWan(planPrice: unknown, qty: unknown): number {
  return onWasm() ? _wasmCalc.calc_calc_cost_wan(numToStr(planPrice), numToStr(qty)) : ts.calcCostWan(planPrice, qty);
}

export function calcBenefitWan(income: unknown, cost: unknown): number {
  return onWasm()
    ? _wasmCalc.calc_calc_benefit_wan(numToStr(income), numToStr(cost))
    : ts.calcBenefitWan(income, cost);
}

export function calcBenefitRate(income: unknown, benefit: unknown): number {
  return onWasm()
    ? _wasmCalc.calc_calc_benefit_rate(numToStr(income), numToStr(benefit))
    : ts.calcBenefitRate(income, benefit);
}

export function isProcurementTaskType(v: unknown): boolean {
  return onWasm()
    ? typeof v === 'string' && _wasmCalc.calc_is_procurement_task_type(v)
    : ts.isProcurementTaskType(v);
}

export function defaultFinalPrice(supplier: ts.PriceSupplierLike | null | undefined): number | null {
  if (onWasm()) {
    if (!supplier) return null;
    const r = _wasmCalc.calc_default_final_price(
      numToStr(supplier.passedFirst),
      numToStr(supplier.firstPreTaxTotal),
      numToStr(supplier.secondPreTaxTotal),
    );
    return r === undefined ? null : r;
  }
  return ts.defaultFinalPrice(supplier);
}

export function lowestPriceSuppliers(rows: ts.InquiryRowLike[] = []): Array<{ supplier: string; amount: number }> {
  return onWasm()
    ? JSON.parse(_wasmCalc.calc_lowest_price_suppliers_json(JSON.stringify(rows ?? [])))
    : ts.lowestPriceSuppliers(rows);
}

export function deriveCostRow(row: ts.CostRowLike | null | undefined) {
  return onWasm()
    ? JSON.parse(_wasmCalc.calc_derive_cost_row_json(JSON.stringify(row ?? {})))
    : ts.deriveCostRow(row);
}

export function summarizeCost(rows: ts.CostRowLike[] = []) {
  return onWasm()
    ? JSON.parse(_wasmCalc.calc_summarize_cost_json(JSON.stringify(rows ?? [])))
    : ts.summarizeCost(rows);
}

export function costRowsFromTotalList(
  items: ts.TotalListRowLike[] = [],
): Array<{ materialName: string; spec: string; income: number; cost: number }> {
  return onWasm()
    ? JSON.parse(_wasmCalc.calc_cost_rows_from_total_list_json(JSON.stringify(items ?? [])))
    : ts.costRowsFromTotalList(items);
}

// ---- time ----

export const toDate = ts.toDate;

function splitTimeInput(v: unknown): { dateStr?: string; epochMs?: number; tzOffsetMin: number } | null {
  if (v === null || v === undefined || v === '') return null;
  if (typeof v === 'string') {
    const trimmed = v.trim();
    const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(trimmed);
    if (m) {
      const y = Number(m[1]);
      const mo = Number(m[2]);
      const d = Number(m[3]);
      return { dateStr: trimmed, tzOffsetMin: new Date(y, mo - 1, d).getTimezoneOffset() };
    }
  }
  const d = ts.toDate(v);
  if (!d) return null;
  return { epochMs: d.getTime(), tzOffsetMin: d.getTimezoneOffset() };
}

export function formatDay(v: unknown): string | null {
  if (onWasm()) {
    const p = splitTimeInput(v);
    if (!p) return null;
    const r = _wasmCalc.calc_format_day(p.dateStr, p.epochMs, p.tzOffsetMin);
    return r === undefined ? null : r;
  }
  return ts.formatDay(v);
}

export const fmtDate = formatDay;

export function localDayKey(now: Date | string | null = new Date()): string {
  if (onWasm()) {
    if (now === null) return '';
    const p = splitTimeInput(now);
    if (!p) return '';
    return _wasmCalc.calc_local_day_key(p.dateStr, p.epochMs, p.tzOffsetMin);
  }
  return ts.localDayKey(now);
}

export function startOfDay(v: unknown): Date | null {
  if (onWasm()) {
    const p = splitTimeInput(v);
    if (!p) return null;
    const ms = _wasmCalc.calc_start_of_day_ms(p.dateStr, p.epochMs, p.tzOffsetMin);
    return ms === undefined ? null : new Date(ms);
  }
  return ts.startOfDay(v);
}

export function endOfDay(v: unknown): Date | null {
  if (onWasm()) {
    const p = splitTimeInput(v);
    if (!p) return null;
    const ms = _wasmCalc.calc_end_of_day_ms(p.dateStr, p.epochMs, p.tzOffsetMin);
    return ms === undefined ? null : new Date(ms);
  }
  return ts.endOfDay(v);
}

export function nextDayStart(v: unknown): Date | null {
  if (onWasm()) {
    const p = splitTimeInput(v);
    if (!p) return null;
    const ms = _wasmCalc.calc_next_day_start_ms(p.dateStr, p.epochMs, p.tzOffsetMin);
    return ms === undefined ? null : new Date(ms);
  }
  return ts.nextDayStart(v);
}

export function monthKey(d: unknown): string | null {
  if (onWasm()) {
    const dt = ts.toDate(d);
    if (!dt) return null;
    const r = _wasmCalc.calc_month_key(dt.getTime(), dt.getTimezoneOffset());
    return r === undefined ? null : r;
  }
  return ts.monthKey(d);
}

export function parseMonthKey(value: unknown): string | null {
  if (onWasm()) {
    if (value === null || value === undefined) return null;
    const r = _wasmCalc.calc_parse_month_key(String(value));
    return r === undefined ? null : r;
  }
  return ts.parseMonthKey(value);
}

export function periodMonthKey(text: string | null | undefined): string | null {
  if (onWasm()) {
    if (!text) return null;
    const r = _wasmCalc.calc_period_month_key(String(text));
    return r === undefined ? null : r;
  }
  return ts.periodMonthKey(text);
}

export function compareMonthKey(a: unknown, b: unknown): number {
  if (onWasm()) {
    return _wasmCalc.calc_compare_month_key(
      typeof a === 'string' ? a : undefined,
      typeof b === 'string' ? b : undefined,
    );
  }
  return ts.compareMonthKey(a, b);
}

export function yearOf(v: unknown): number | null {
  if (onWasm()) {
    const dt = ts.toDate(v);
    if (!dt) return null;
    const r = _wasmCalc.calc_year_of(dt.getTime(), dt.getTimezoneOffset());
    return r === undefined ? null : r;
  }
  return ts.yearOf(v);
}

// ---- format ----

export function fmtAmount(v: unknown): string {
  return onWasm() ? _wasmCalc.calc_fmt_amount(numToStr(v)) : ts.fmtAmount(v);
}

export const fmtWan = fmtAmount;

export function fmtQty(v: unknown): string {
  return onWasm() ? _wasmCalc.calc_fmt_qty(numToStr(v)) : ts.fmtQty(v);
}

export function fmtRate(v: unknown, digits = 2): string {
  return onWasm() ? _wasmCalc.calc_fmt_rate(numToStr(v), digits) : ts.fmtRate(v, digits);
}

// ---- aggregate ----

export function canonicalMonthKey(value: unknown): string | null {
  if (onWasm()) {
    if (value === null || value === undefined || value === '') return null;
    if (value instanceof Date) return monthKey(value);
    const r = _wasmCalc.calc_canonical_month_key(String(value), undefined, 0);
    return r === undefined ? null : r;
  }
  return ts.canonicalMonthKey(value);
}

export function sortMonthKeys(keys: readonly string[], unknownFirst = false): string[] {
  return onWasm()
    ? JSON.parse(_wasmCalc.calc_sort_month_keys_json(JSON.stringify(keys.map(String)), unknownFirst))
    : ts.sortMonthKeys(keys, unknownFirst);
}

function extractMonthAmountRows<T>(
  rows: readonly T[],
  monthOf: (row: T) => unknown,
  amountOf: (row: T) => unknown,
) {
  const extracted = rows.map((row) => {
    const m = monthOf(row);
    const a = amountOf(row);
    const amount = a === null || a === undefined ? null : numToStr(a);
    if (m instanceof Date) {
      if (Number.isNaN(m.getTime())) {
        return { monthStr: null, monthMs: null, amount };
      }
      const mk = `${m.getFullYear()}-${String(m.getMonth() + 1).padStart(2, '0')}`;
      return { monthStr: mk, monthMs: null, amount };
    }
    return {
      monthStr: m === null || m === undefined ? null : String(m),
      monthMs: null,
      amount,
    };
  });
  return { extracted, tzOffsetMin: 0 };
}

export function groupSumByMonth<T>(rows: readonly T[], opts: ts.GroupSumByMonthOptions<T>): Record<string, number> {
  if (onWasm()) {
    const { extracted, tzOffsetMin } = extractMonthAmountRows(rows, opts.monthOf, opts.amountOf);
    return JSON.parse(
      _wasmCalc.calc_group_sum_by_month_json(
        JSON.stringify(extracted),
        opts.keepUnknown ?? false,
        opts.unknownFirst ?? false,
        opts.digits ?? 2,
        tzOffsetMin,
      ),
    );
  }
  return ts.groupSumByMonth(rows, opts);
}

export function cumulativeSumByMonth(
  monthly: Record<string, number>,
  opts: { unknownFirst?: boolean; digits?: number } = {},
): Record<string, number> {
  if (onWasm()) {
    return JSON.parse(
      _wasmCalc.calc_cumulative_sum_by_month_json(
        JSON.stringify(monthly ?? {}),
        opts.unknownFirst ?? false,
        opts.digits ?? 2,
      ),
    );
  }
  return ts.cumulativeSumByMonth(monthly, opts);
}

export function groupSumByYear<T>(rows: readonly T[], opts: ts.GroupSumByYearOptions<T>): Record<string, number> {
  if (onWasm()) {
    const { extracted, tzOffsetMin } = extractMonthAmountRows(rows, opts.monthOf, opts.amountOf);
    return JSON.parse(
      _wasmCalc.calc_group_sum_by_year_json(
        JSON.stringify(extracted),
        opts.digits ?? 2,
        tzOffsetMin,
      ),
    );
  }
  return ts.groupSumByYear(rows, opts);
}

export function monthSequence(now: Date | string, count = 12): string[] {
  if (onWasm()) {
    const base = ts.toDate(now) ?? new Date();
    return JSON.parse(
      _wasmCalc.calc_month_sequence_json(base.getTime(), base.getTimezoneOffset(), Math.floor(count)),
    );
  }
  return ts.monthSequence(now, count);
}

export function sumAmounts<T>(rows: readonly T[], amountOf: (row: T) => unknown, digits = 2): number {
  if (onWasm()) {
    const arr = rows.map((row) => {
      const v = amountOf(row);
      return v === null || v === undefined ? null : numToStr(v);
    });
    return _wasmCalc.calc_sum_amounts_json(JSON.stringify(arr), digits);
  }
  return ts.sumAmounts(rows, amountOf, digits);
}

export const sumRoundedAmounts = sumAmounts;

export function settlementAmountOf(
  row: any,
  priority: ts.SettlementAmountPriority = 'actual',
): number | null {
  if (onWasm()) {
    if (!row || typeof row !== 'object') return null;
    const actual = row.actualAmount === null || row.actualAmount === undefined ? undefined : String(row.actualAmount);
    const amount = row.amount === null || row.amount === undefined ? undefined : String(row.amount);
    const r = _wasmCalc.calc_settlement_amount_of(actual, amount, priority);
    return r === undefined ? null : r;
  }
  return ts.settlementAmountOf(row, priority);
}

export const auditedAmountOf = (row: any): number | null => settlementAmountOf(row, 'actual');
export const submittedAmountOf = (row: any): number | null => settlementAmountOf(row, 'submitted');
