import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import * as ts from '@cms/calc';
import { parseCsv as tsParseCsv } from '../src/common/utils/csv-parse.ts';
import * as engine from '../src/common/calc/calc-engine.ts';
import { parseCsv as engineParseCsv, __resetCsvEngine, activeCsvEngine } from '../src/common/calc/csv-engine.ts';

/**
 * 差分等价测试：`rust/calc-fn-map.json` 的每一条 golden，分别对
 *   - ts 引擎（@cms/calc 原实现）
 *   - wasm 引擎（calc-engine wasm 后端）
 * 逐条断言与清单 `expected` 严格相等（金额 Object.is，含 -0；字符串严格相等）。
 *
 * 这是「Rust/WASM 试点」的核心门禁：任何一侧漂移即红。
 * 若 wasm 产物缺失/加载失败，engine 会回退 ts —— 此时 wasm 路径用例仍通过（因为已回退），
 * 但本文件末尾单独断言 wasm 引擎确实可加载（防止「静默回退」掩盖 wasm 坏了）。
 */

interface Case {
  args: unknown[];
  expected: unknown;
  note?: string;
}
interface FnMap {
  functions: Array<{ fn: string; module: string; crate: string; migrated: boolean; cases: Case[] }>;
}

const MAP: FnMap = JSON.parse(
  readFileSync(path.join(__dirname, '..', '..', 'rust', 'calc-fn-map.json'), 'utf8'),
);

const eq = (a: unknown, b: unknown): boolean => {
  if (typeof a === 'number' && typeof b === 'number') return Object.is(a, b) || a === b;
  return JSON.stringify(a) === JSON.stringify(b);
};

// 从清单 fn 名映射到 @cms/calc 导出（csv 单独处理）
const tsFn = (fn: string): ((...a: unknown[]) => unknown) | null => {
  if (fn === 'parseCsv') return null;
  if (fn === 'numOrNull') return ts.num;
  const f = (ts as unknown as Record<string, unknown>)[fn];
  return typeof f === 'function' ? (f as (...a: unknown[]) => unknown) : null;
};

// engine fn 名映射（csv 单独处理）
const engineFn = (fn: string): ((...a: unknown[]) => unknown) | null => {
  if (fn === 'parseCsv') return null;
  if (fn === 'numOrNull') return engine.num;
  const f = (engine as unknown as Record<string, unknown>)[fn];
  return typeof f === 'function' ? (f as (...a: unknown[]) => unknown) : null;
};

const migrated = MAP.functions.filter((f) => f.migrated && f.cases.length > 0);

describe('calc-fn-map 差分：ts 引擎 vs 清单 expected', () => {
  for (const fn of migrated) {
    it(fn.fn, () => {
      const f = fn.fn === 'parseCsv' ? tsParseCsv : tsFn(fn.fn);
      assert.ok(f, `ts 缺实现：${fn.fn}`);
      for (const c of fn.cases) {
        const got = (f as Function).apply(null, c.args);
        assert.ok(
          eq(got, c.expected),
          `ts ${fn.fn}(${JSON.stringify(c.args)}) = ${JSON.stringify(got)} ≠ ${JSON.stringify(c.expected)}` +
            (c.note ? ` [${c.note}]` : ''),
        );
      }
    });
  }
});

describe('calc-fn-map 差分：wasm 引擎 vs 清单 expected', () => {
  for (const fn of migrated) {
    it(fn.fn, () => {
      const f = fn.fn === 'parseCsv' ? (t: string) => { __resetCsvEngine('wasm'); return engineParseCsv(t); } : engineFn(fn.fn);
      assert.ok(f, `engine 缺实现：${fn.fn}`);
      if (fn.fn !== 'parseCsv') engine.__resetEngine('wasm');
      for (const c of fn.cases) {
        const got = (f as Function).apply(null, c.args);
        assert.ok(
          eq(got, c.expected),
          `wasm ${fn.fn}(${JSON.stringify(c.args)}) = ${JSON.stringify(got)} ≠ ${JSON.stringify(c.expected)}` +
            (c.note ? ` [${c.note}]` : ''),
        );
      }
    });
  }
});

describe('WASM 引擎可加载（防止静默回退掩盖缺失产物）', () => {
  it('calc wasm 引擎能真正启用到 wasm', () => {
    engine.__resetEngine('wasm');
    assert.equal(engine.activeEngine(), 'wasm', 'wasm 未启用（产物缺失或加载失败，已回退 ts）');
  });

  it('csv wasm 引擎能真正启用到 wasm', () => {
    __resetCsvEngine('wasm');
    assert.equal(activeCsvEngine(), 'wasm', 'csv wasm 未启用（产物缺失或加载失败）');
  });

  it('ts 引擎可切回', () => {
    engine.__resetEngine('ts');
    assert.equal(engine.activeEngine(), 'ts');
    assert.equal(engine.round2(8.165), 8.17);
  });
});
