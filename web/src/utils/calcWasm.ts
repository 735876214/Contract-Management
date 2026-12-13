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
 * 产物来源：`packages/calc/wasm/calc/`（wasm-pack `--target web`）。需要把该目录作为静态资源
 * 暴露（例如放到 web/public/calc-wasm/ 或由 vite 处理），路径由 `VITE_CALC_WASM_URL` 指定。
 *
 * ⚠️ web 运行时启用 wasm 必须在**有浏览器的环境**跑 `npm run build` 并真渲染核对（见 CLAUDE.md §5.5），
 * 本模块不改变默认行为，仅作为将来切换的接入点。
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
      return true;
    } catch (e) {
      // eslint-disable-next-line no-console
      console.warn('[calcWasm] WASM 加载失败，回退 ts：' + (e as Error).message);
      _engine = 'ts';
      _wasmCalc = null;
      return false;
    }
  })();
  return _initPromise;
}

const numToStr = (v: unknown): string => (v === null || v === undefined ? '' : String(v));

// 同步包装：init 完成前（或回退）走 ts；init 成功后走 wasm。
// 说明：ensureCalcWasm() 应在应用启动时 await，之后这些同步函数才会走 wasm。
export function round2(n: number | null | undefined): number {
  return _engine === 'wasm' && _wasmCalc ? _wasmCalc.calc_round2(n ?? null) : ts.round2(n);
}

export function calcAmount(price: unknown, qty: unknown, digits = 2): number {
  return _engine === 'wasm' && _wasmCalc
    ? _wasmCalc.calc_calc_amount(numToStr(price), numToStr(qty), digits)
    : ts.calcAmount(price, qty, digits);
}

export function amountToChineseCapital(input: number | string | null | undefined): string {
  return _engine === 'wasm' && _wasmCalc
    ? _wasmCalc.calc_amount_to_chinese_capital(numToStr(input))
    : ts.amountToChineseCapital(input);
}
