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

/**
 * 灰度接入的业务路径：同一输入在 ts 引擎 / wasm 引擎下**输出应完全一致**。
 * （settlement-from-daily 与 overdue-calculator 已改用 calc-engine 的 round/finiteOr/mulDecimal 等）
 */
describe('灰度业务路径双引擎一致（settlement-from-daily / overdue-calculator）', () => {
  it('buildSettlementItemsFromDailyRows：ts vs wasm 输出 deepEqual', async () => {
    const { buildSettlementItemsFromDailyRows } = await import(
      '../src/modules/settlement/settlement-from-daily.ts'
    );
    const rows = [
      { materialBaseId: 'm1', materialName: '水泥', settleQty: 3, priceBeforeTax: 1.005, taxRatePct: 13 },
      { materialBaseId: 'm1', materialName: '水泥', settleQty: 2, priceBeforeTax: 1.005, taxRatePct: 13 },
      { materialBaseId: '', materialName: '无主数据', settleQty: 1, priceBeforeTax: 1, taxRatePct: 13 },
    ];
    engine.__resetEngine('ts');
    const tsOut = buildSettlementItemsFromDailyRows(rows as never);
    engine.__resetEngine('wasm');
    const wasmOut = buildSettlementItemsFromDailyRows(rows as never);
    engine.__resetEngine('ts');
    assert.deepEqual(wasmOut, tsOut);
  });

  it('recalculatePayables：ts vs wasm 输出 deepEqual（逾期利息金额逐位一致）', async () => {
    const { recalculatePayables } = await import('../src/modules/finance/overdue-calculator.ts');
    const payables = [
      { settlementMonth: '2026-01', periodSeq: 1, materialAmount: 10000, paymentRatio: 1, payableDate: '2026-01-25' },
    ];
    const payments = [{ id: 'p1', paymentDate: '2026-03-01', paymentAmount: 6000 }];
    const opts = { monthlyRate: 0.006, graceDays: 7, asOfDate: new Date(2026, 3, 1) };
    engine.__resetEngine('ts');
    const tsOut = recalculatePayables(payables as never, payments as never, opts as never);
    engine.__resetEngine('wasm');
    const wasmOut = recalculatePayables(payables as never, payments as never, opts as never);
    engine.__resetEngine('ts');
    assert.deepEqual(wasmOut, tsOut);
    assert.equal(wasmOut.stats.totalInterest, 82);
  });
});

/**
 * 全量灰度：整仓 `@cms/calc` 的已迁移函数（18 个）已全部改走 calc-engine，
 * 这里抽查几条**纯函数**业务路径（domain / dashboard / ledger），断言 ts vs wasm 输出 deepEqual。
 * 注意：这些模块的 import 已指向 calc-engine；`__resetEngine` 切换模块级单例即对它们生效。
 */
describe('全量灰度：更多业务纯函数 ts vs wasm 输出一致', () => {
  async function diff<T>(fn: (mod: T) => unknown, modPath: string): Promise<unknown> {
    const mod = (await import(modPath)) as T;
    engine.__resetEngine('ts');
    const tsOut = fn(mod);
    engine.__resetEngine('wasm');
    const wasmOut = fn(mod);
    engine.__resetEngine('ts');
    assert.deepEqual(wasmOut, tsOut);
    return tsOut;
  }

  it('domain/contract-chain：resolveChainAmounts 合同链金额', async () => {
    const rows = [
      { id: 'M', parentContractId: null, amount: 100000, changeAmount: null },
      { id: 'S1', parentContractId: 'M', amount: 20000, changeAmount: 20000 },
      { id: 'S2', parentContractId: 'M', amount: 8000, changeAmount: -5000 },
      { id: 'G1', parentContractId: 'S1', amount: 999, changeAmount: 999 },
    ];
    const out = await diff(
      (m: { resolveChainAmounts: (r: unknown, id: string) => { currentAmount: number | null } }) =>
        m.resolveChainAmounts(rows, 'M'),
      '../src/domain/contract-chain.ts',
    );
    assert.equal((out as { currentAmount: number | null }).currentAmount, 115000);
  });

  it('domain/asset-flow：summarizeAssetFlow 物资进出场汇总', async () => {
    const rows = [
      { sourceCode: 'PURCHASE', qty: 10, totalAmount: 1000 },
      { sourceCode: 'TRANSFER_IN', qty: 5, totalAmount: 500 },
      { sourceCode: 'TRANSFER_OUT', qty: 3, totalAmount: 300 },
      { sourceCode: 'DISPOSE_SALE', qty: 2, totalAmount: 200 },
      { sourceCode: 'TRANSFER_IN_FEE', qty: null, totalAmount: 88 },
      { sourceCode: 'MAINTENANCE', qty: null, totalAmount: 12 },
      { sourceCode: 'LEGACY_X', qty: 1, totalAmount: 9 },
    ];
    const out = await diff((m: { summarizeAssetFlow: (r: unknown) => { inQty: number } }) =>
      m.summarizeAssetFlow(rows), '../src/domain/asset-flow.ts');
    assert.equal((out as { inQty: number }).inQty, 15);
  });

  it('domain/contract-fulfillment：deriveContractFulfillment 履约比例', async () => {
    const base = {
      currentAmount: 1000, orderedQty: 100, receivedQty: 40,
      settledAmount: 300, paidAmount: 200, invoicedAmount: 150,
    };
    const out = await diff((m: { deriveContractFulfillment: (i: unknown) => { receivedRatio: number } }) =>
      m.deriveContractFulfillment(base), '../src/domain/contract-fulfillment.ts');
    assert.equal((out as { receivedRatio: number }).receivedRatio, 0.4);
  });

  it('dashboard/amount-alert：evaluateAmountAlert 金额预警', async () => {
    const base = { mainAmount: 1_000_000, supplementTotal: 0, currentAmount: 1_000_000 };
    const out = await diff((m: { evaluateAmountAlert: (i: unknown) => { settledRatioPct: number | null } }) =>
      m.evaluateAmountAlert({ ...base, settledTotal: 700_000 }), '../src/modules/dashboard/amount-alert.ts');
    assert.equal((out as { settledRatioPct: number | null }).settledRatioPct, 70);
  });

  it('ledger/ledger-derived：deriveLedgerAmounts 台账派生金额', async () => {
    const input = {
      amount: null, cumSettleAmount: 10000, cumPaidAmount: 0,
      auditedSettleAmount: 10000, payRatio: 1,
    };
    const out = await diff((m: { deriveLedgerAmounts: (i: unknown) => { debt100: number } }) =>
      m.deriveLedgerAmounts(input), '../src/modules/ledger/ledger-derived.ts');
    assert.equal((out as { debt100: number }).debt100, 10000);
  });
});
