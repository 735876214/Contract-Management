import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  computeLedgerAutoFieldsFrom,
  sumByPeriod,
  type LedgerAutoFieldsInput,
} from '../src/modules/settlement/settlement-ledger-auto.ts';

/**
 * 结算台账「自动抓取字段」纯计算的**口径锁**（db-split：超长方法拆分）。
 *
 * 从 `SettlementLedgerService.computeLedgerAutoFields` 的方法体切出（这段之前是 150 行的
 * 一个大方法，无法单测）。业务口径（2026-11-18 / 11-19 / 10-16）在这里逐条钉住：
 * - 本月结算额 = 当期结算单的「审定口径」金额（actualAmount ?? amount）
 * - 结算次数 = 该合同按结算期时间顺序的第几次（1、2、3…）
 * - 本年结算额 = 同一年度各期本月结算额之和
 * - 保理贴息 / 逾期利息 按账期归集；当月实际采购额 = 本月结算额 − 贴息 − 逾期
 * - 开工结算额 = Σ 全部期本月结算额；截止当月开累采购额 = Σ 期≤本期 (a − c − d)
 */
const d = (s: string) => new Date(`${s}T00:00:00`);

function baseInput(over: Partial<LedgerAutoFieldsInput> = {}): LedgerAutoFieldsInput {
  return {
    allSettlements: [],
    settlements: [],
    invoices: [],
    factoring: [],
    overdue: [],
    startDay: 1,
    period: '2026-09',
    settleMonth: '2026-09',
    settlementId: null,
    ...over,
  };
}

describe('computeLedgerAutoFieldsFrom · 单期台账', () => {
  it('当期只有一张结算单：本月结算额取审定口径、结算次数 1', () => {
    const s = { id: 's1', settleDate: d('2026-09-30'), amount: 100, actualAmount: 80 };
    const r = computeLedgerAutoFieldsFrom(
      baseInput({ allSettlements: [s], settlements: [s], settlementId: 's1' }),
    );
    assert.equal(r.monthSettleAmount, 80, '审定口径：actualAmount 优先');
    assert.equal(r.settleCount, 1);
    assert.equal(r.yearSettleAmount, 80);
    assert.equal(r.settlementId, 's1');
  });

  it('actualAmount 为空时回退 amount', () => {
    const s = { id: 's1', settleDate: d('2026-09-30'), amount: 100 };
    const r = computeLedgerAutoFieldsFrom(
      baseInput({ allSettlements: [s], settlements: [s], settlementId: 's1' }),
    );
    assert.equal(r.monthSettleAmount, 100);
  });

  it('当期无结算单（仅费用行）：settleCount 0、本月结算额 0', () => {
    const r = computeLedgerAutoFieldsFrom(baseInput());
    assert.equal(r.settleCount, 0);
    assert.equal(r.monthSettleAmount, 0);
    assert.equal(r.settlementId, null);
  });
});

describe('computeLedgerAutoFieldsFrom · 跨期累计', () => {
  const s1 = { id: 's1', settleDate: d('2026-08-31'), actualAmount: 50 };
  const s2 = { id: 's2', settleDate: d('2026-09-30'), actualAmount: 80 };
  const all = [s2, s1]; // 库里 settleDate desc 的默认序

  it('结算次数按结算期时间顺序：9 月是第 2 次', () => {
    const r = computeLedgerAutoFieldsFrom(
      baseInput({ allSettlements: all, settlements: [s2], settlementId: 's2' }),
    );
    assert.equal(r.settleCount, 2);
  });

  it('本年结算额 = 同年度各期本月结算额之和（跨年不计）', () => {
    const prior = { id: 's0', settleDate: d('2025-12-31'), actualAmount: 999 };
    const r = computeLedgerAutoFieldsFrom(
      baseInput({ allSettlements: [...all, prior], settlements: [s2], settlementId: 's2' }),
    );
    assert.equal(r.yearSettleAmount, 130);
    assert.equal(r.startSettleAmount, 1129, '开工结算额 = Σ 全部期本月结算额（含跨年）');
  });

  it('截止当月开累采购额 = Σ 期 ≤ 本期（a − c − d），当月实际采购额 = a − c − d', () => {
    const r = computeLedgerAutoFieldsFrom(
      baseInput({
        allSettlements: all,
        settlements: [s2],
        settlementId: 's2',
        factoring: [{ settlementMonth: '2026-09', totalCost: 5 }],
        overdue: [{ settlementMonth: '2026-09', overdueInterest: 2, waived: false }],
      }),
    );
    // 8 月 a=50（无 c/d）→ b=50；9 月 a=80 − c5 − d2 → b=73；累计 = 123
    assert.equal(r.cumPurchaseAmount, 123);
    assert.equal(r.monthActualPurchase, 73);
    assert.equal(r.factoringDiscount, 5);
    assert.equal(r.overdueInterest, 2);
  });

  it('逾期豁免（waived）行不计入', () => {
    const r = computeLedgerAutoFieldsFrom(
      baseInput({
        allSettlements: all,
        settlements: [s2],
        settlementId: 's2',
        overdue: [
          { settlementMonth: '2026-09', overdueInterest: 2, waived: true },
          { settlementMonth: '2026-09', overdueInterest: 4, waived: false },
        ],
      }),
    );
    assert.equal(r.overdueInterest, 4);
  });
});

describe('computeLedgerAutoFieldsFrom · 本月开票额归集', () => {
  it('已挂本行结算单的发票全算（与 settlePeriod 无关）', () => {
    const r = computeLedgerAutoFieldsFrom(
      baseInput({
        settlementId: 's1',
        invoices: [
          { settlementId: 's1', settlePeriod: '随便写的', invoiceDate: d('2026-09-01'), amountWithTax: 100 },
        ],
      }),
    );
    assert.equal(r.monthInvoiceAmount, 100);
  });

  it('未挂结算单的按「合同 + 月份」回退归集（settlePeriod 或 invoiceDate 同月）', () => {
    const r = computeLedgerAutoFieldsFrom(
      baseInput({
        settlementId: null,
        invoices: [
          { settlementId: null, settlePeriod: '2026-09', invoiceDate: d('2026-08-01'), amountWithTax: 10 },
          { settlementId: null, settlePeriod: null, invoiceDate: d('2026-09-02'), amountWithTax: 20 },
          { settlementId: null, settlePeriod: null, invoiceDate: d('2026-08-02'), amountWithTax: 30 },
        ],
      }),
    );
    assert.equal(r.monthInvoiceAmount, 30);
  });
});

describe('sumByPeriod', () => {
  it('按账期键逐期 2 位舍入累加，键为空跳过', () => {
    const m = sumByPeriod(
      [
        { k: '2026-09', v: 0.1 },
        { k: '2026-09', v: 0.2 },
        { k: null, v: 999 },
        { k: '2026-08', v: 1 },
      ],
      (r) => r.k,
      (r) => r.v,
    );
    assert.equal(m.get('2026-09'), 0.3, '0.1+0.2 经 round2 得 0.3（不是 0.30000000000000004）');
    assert.equal(m.get('2026-08'), 1);
    assert.equal(m.has(null as any), false);
  });
});
