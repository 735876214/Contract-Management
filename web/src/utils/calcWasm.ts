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
  if (engine === 'ts') _wasmCalc = null;
}

const numToStr = (v: unknown): string => (v === null || v === undefined ? '' : String(v));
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
