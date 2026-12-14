/**
 * CSV 解析引擎开关：`CMS_IMPORT_CSV_ENGINE=ts|wasm`（独立于 CMS_CALC_ENGINE）。
 *
 * - `ts`（默认）：委托 `parseCsv`（csv-parse.ts）。
 * - `wasm`：走 `packages/calc/wasm/csv-node`（Rust 状态机），失败自动回退 ts。
 *
 * 正确性由 `server/test/calcFnMap.spec.ts` 的 parseCsv 9 条 golden 锁定。
 */
import { parseCsv as tsParseCsv } from '../utils/csv-parse.ts';
import { loadWasmNodeModule } from './wasm-load.ts';
import type { CsvWasm } from './wasm-types.ts';

let _engine: 'ts' | 'wasm' = process.env.CMS_IMPORT_CSV_ENGINE === 'wasm' ? 'wasm' : 'ts';
let _wasm: CsvWasm | null = null;
let _ready = false;

function tryLoad(): void {
  if (_ready) return;
  _ready = true;
  if (_engine !== 'wasm') return;
  try {
    _wasm = loadWasmNodeModule('../../../../packages/calc/wasm/csv-node/cms_csv.js') as CsvWasm;
  } catch (e) {
    console.warn('[csv-engine] WASM 加载失败，回退 ts：' + (e as Error).message);
    _engine = 'ts';
    _wasm = null;
  }
}

tryLoad();

export function activeCsvEngine(): 'ts' | 'wasm' {
  return _engine;
}

/** 供测试：强制重置并重新加载 */
export function __resetCsvEngine(engine: 'ts' | 'wasm'): void {
  _engine = engine;
  _ready = false;
  _wasm = null;
  tryLoad();
}

/** 解析 CSV 文本为二维字符串数组；引擎按 CMS_IMPORT_CSV_ENGINE。 */
export function parseCsv(text: string): string[][] {
  if (_engine === 'wasm') {
    return JSON.parse(_wasm!.parse_csv(text)) as string[][];
  }
  return tsParseCsv(text);
}
