/**
 * 计算引擎开关层：`CMS_CALC_ENGINE=ts|wasm`。
 *
 * - `ts`（默认）：直接委托 `@cms/calc`（现有唯一事实源），行为零变化。
 * - `wasm`：加载 `packages/calc/wasm/calc-node`（CJS 产物）与 `csv-node`，同签名转发；
 *   **加载失败自动回退 ts**（打一条 warn），保证「wasm 起不来也不影响业务」。
 *
 * 为什么单独一层而不直接改 @cms/calc：后者是纯 TS 编译产物、被 server/web 多入口消费，
 * 不能依赖 wasm。本层只在 **server 侧** 提供可切换的引擎，业务按需 `import { round2 } from './calc-engine'`。
 *
 * 差分正确性由 `server/test/calcFnMap.spec.ts` 锁定（117 条 golden：ts vs wasm vs 清单三方对齐）。
 */
import * as ts from '@cms/calc';
import { loadWasmNodeModule } from './wasm-load.ts';
import type { CalcWasm, CsvWasm } from './wasm-types.ts';

type Engine = 'ts' | 'wasm';

let _engine: Engine = (process.env.CMS_CALC_ENGINE === 'wasm' ? 'wasm' : 'ts');
let _wasmCalc: CalcWasm | null = null;
let _wasmCsv: CsvWasm | null = null;
let _wasmReady = false;

function tryLoadWasm(): void {
  if (_wasmReady) return;
  _wasmReady = true;
  if (_engine !== 'wasm') return;
  try {
    _wasmCalc = loadWasmNodeModule('../../../../packages/calc/wasm/calc-node/cms_calc.js') as CalcWasm;
    _wasmCsv = loadWasmNodeModule('../../../../packages/calc/wasm/csv-node/cms_csv.js') as CsvWasm;
  } catch (e) {
    // 回退：WASM 加载失败不阻断业务
    console.warn('[calc-engine] WASM 加载失败，回退 ts 引擎：' + (e as Error).message);
    _engine = 'ts';
    _wasmCalc = null;
    _wasmCsv = null;
  }
}

tryLoadWasm();

/** 当前实际生效的引擎（wasm 加载失败后会是 'ts'） */
export function activeEngine(): Engine {
  return _engine;
}

/** 供测试：强制重置引擎并重新加载 */
export function __resetEngine(engine: Engine): void {
  _engine = engine;
  _wasmReady = false;
  _wasmCalc = null;
  _wasmCsv = null;
  tryLoadWasm();
}

const numToStr = (v: unknown): string => (v === null || v === undefined ? '' : String(v));

// ---- money ----
export function round(n: number | null | undefined, digits = 2): number | null {
  if (_engine === 'wasm') {
    const r = _wasmCalc!.calc_round(n ?? null, digits);
    return r === undefined ? null : r;
  }
  return ts.round(n, digits);
}

export function round2(n: number | null | undefined): number {
  return _engine === 'wasm' ? _wasmCalc!.calc_round2(n ?? null) : ts.round2(n);
}

export function round4(n: number | null | undefined): number {
  return _engine === 'wasm' ? _wasmCalc!.calc_round4(n ?? null) : ts.round4(n);
}

export function amountToChineseCapital(input: number | string | null | undefined): string {
  return _engine === 'wasm'
    ? _wasmCalc!.calc_amount_to_chinese_capital(numToStr(input))
    : ts.amountToChineseCapital(input);
}

// ---- numeric ----
export function num(v: unknown): number | null {
  if (_engine === 'wasm') {
    const r = _wasmCalc!.calc_num(numToStr(v));
    return r === undefined ? null : r;
  }
  return ts.num(v);
}

export function finiteOr(v: unknown, fallback = 0): number {
  return _engine === 'wasm' ? _wasmCalc!.calc_finite_or(numToStr(v), fallback) : ts.finiteOr(v, fallback);
}

// ---- amounts ----
export function mulDecimal(a: unknown, b: unknown, digits = 2): number | null {
  if (_engine === 'wasm') {
    const r = _wasmCalc!.calc_mul_decimal(numToStr(a), numToStr(b), digits);
    return r === undefined ? null : r;
  }
  return ts.mulDecimal(a, b, digits);
}

export function calcAmount(price: unknown, qty: unknown, digits = 2): number {
  return _engine === 'wasm'
    ? _wasmCalc!.calc_calc_amount(numToStr(price), numToStr(qty), digits)
    : ts.calcAmount(price, qty, digits);
}

export function calcPriceWithTax(priceBeforeTax: unknown, taxPct: unknown, digits = 4): number | null {
  if (_engine === 'wasm') {
    const r = _wasmCalc!.calc_calc_price_with_tax(numToStr(priceBeforeTax), numToStr(taxPct), digits);
    return r === undefined ? null : r;
  }
  return ts.calcPriceWithTax(priceBeforeTax, taxPct, digits);
}

export function calcTotalWithTax(priceWithTax: unknown, qty: unknown, digits = 4): number | null {
  if (_engine === 'wasm') {
    const r = _wasmCalc!.calc_calc_total_with_tax(numToStr(priceWithTax), numToStr(qty), digits);
    return r === undefined ? null : r;
  }
  return ts.calcTotalWithTax(priceWithTax, qty, digits);
}

export function taxAmountDiff(beforeTax: unknown, taxPct: unknown, withTax: unknown, digits = 2): number | null {
  if (_engine === 'wasm') {
    const r = _wasmCalc!.calc_tax_amount_diff(numToStr(beforeTax), numToStr(taxPct), numToStr(withTax), digits);
    return r === undefined ? null : r;
  }
  return ts.taxAmountDiff(beforeTax, taxPct, withTax, digits);
}

export function sumRounded(values: Array<number | null | undefined>, digits = 2): number {
  return _engine === 'wasm'
    ? _wasmCalc!.calc_sum_rounded(Float64Array.from(values.map((v) => v ?? 0)), digits)
    : ts.sumRounded(values, digits);
}

// ---- rate ----
export function ratio(numerator: unknown, denominator: unknown): number {
  return _engine === 'wasm'
    ? _wasmCalc!.calc_ratio(numToStr(numerator), numToStr(denominator))
    : ts.ratio(numerator, denominator);
}

export function calcRateNullable(base: unknown, deal: unknown): number | null {
  if (_engine === 'wasm') {
    const r = _wasmCalc!.calc_calc_rate_nullable(numToStr(base), numToStr(deal));
    return r === undefined ? null : r;
  }
  return ts.calcRateNullable(base, deal);
}

// ---- procurement ----
export function isYesFlag(v: unknown): boolean {
  return _engine === 'wasm' ? _wasmCalc!.calc_is_yes_flag(numToStr(v)) : ts.isYesFlag(v);
}

export function calcIncomeWan(incomePrice: unknown, qty: unknown): number {
  return _engine === 'wasm'
    ? _wasmCalc!.calc_calc_income_wan(numToStr(incomePrice), numToStr(qty))
    : ts.calcIncomeWan(incomePrice, qty);
}

export function calcCostWan(planPrice: unknown, qty: unknown): number {
  return _engine === 'wasm'
    ? _wasmCalc!.calc_calc_cost_wan(numToStr(planPrice), numToStr(qty))
    : ts.calcCostWan(planPrice, qty);
}

export function calcBenefitWan(income: unknown, cost: unknown): number {
  return _engine === 'wasm'
    ? _wasmCalc!.calc_calc_benefit_wan(numToStr(income), numToStr(cost))
    : ts.calcBenefitWan(income, cost);
}

export function calcBenefitRate(income: unknown, benefit: unknown): number {
  return _engine === 'wasm'
    ? _wasmCalc!.calc_calc_benefit_rate(numToStr(income), numToStr(benefit))
    : ts.calcBenefitRate(income, benefit);
}
