/**
 * 结算台账「自动抓取字段」的**纯计算**部分（从 `settlement-ledger.service.ts` 的
 * `computeLedgerAutoFields` 的方法体切出，db-split：超长方法拆分）。
 *
 * `computeLedgerAutoFields` 负责查库（结算单 / 发票 / 保理 / 逾期），拿到四组行之后，
 * 逐月归集与派生（本月结算额、结算次数、本年结算额、本月开票额、保理贴息、逾期利息、
 * 开工结算额、截止当月开累采购额、当月实际采购额）全部在这里，**零 DB、零 Nest 依赖**，
 * 可被 node:test 直接加载（口径锁见 `server/test/settlementLedgerAuto.spec.mts`）。
 *
 * 契约：入参均为「已查出的行」+ 当月上下文，返回值就是 computeLedgerAutoFields 的
 * 返回对象（字段与类型不变）——调用点无感知。
 */
import { num, round2 } from '../../common/calc/calc-engine.ts';
import { canonicalMonthKey, compareMonthKey, settlementAmountOf, sumAmounts } from '@cms/calc';
import { periodKeyOf, periodMonthKey } from '../../domain/settlement-period.ts';

/** 台账自动字段的返回形态（与 computeLedgerAutoFields 一致） */
export interface LedgerAutoFields {
  monthSettleAmount: number;
  monthInvoiceAmount: number;
  settleCount: number;
  yearSettleAmount: number;
  cumPurchaseAmount: number;
  startSettleAmount: number;
  monthActualPurchase: number;
  factoringDiscount: number;
  overdueInterest: number;
  settlementId: string | null;
}

/** 入参：查库结果 + 当月上下文 */
export interface LedgerAutoFieldsInput {
  /** 该合同**全部**结算单（orderBy settleDate desc, id desc 后的结果） */
  allSettlements: any[];
  /** 按账期过滤后的当期结算单（= allSettlements.filter(periodKeyOf === period)） */
  settlements: any[];
  invoices: any[];
  factoring: any[];
  overdue: any[];
  /** 项目的月度结算起始日（startDayOf） */
  startDay: number;
  /** 归一后的账期（canonicalMonthKey(settleMonth) ?? settleMonth） */
  period: string;
  /** 原样传入的 settleMonth（年判定用 canonicalMonthKey 再取前 4 位） */
  settleMonth: string;
  /** 当期对应的结算单 id（无则 null → 仅费用行） */
  settlementId: string | null;
}

/**
 * 按「账期键」聚合金额（逐期 2 位舍入累加）。
 * 结算台账里「本月结算额 / 保理贴息 / 逾期利息」此前各写一遍同款
 * `map.set(k, round2((map.get(k)||0)+v))` 循环；收敛到一处，避免漏一个 round2 造成浮点漂移。
 */
export const sumByPeriod = <T>(
  rows: T[],
  keyOf: (r: T) => string | null | undefined,
  valueOf: (r: T) => number | null | undefined,
): Map<string, number> => {
  const out = new Map<string, number>();
  for (const r of rows) {
    const k = keyOf(r);
    if (!k) continue;
    out.set(k, round2((out.get(k) || 0) + (valueOf(r) || 0)));
  }
  return out;
};

/**
 * 结算台账自动字段的纯计算（入参见 `LedgerAutoFieldsInput`）。
 * 口径注释全部沿用 `computeLedgerAutoFields` 里的原文（业务口径 2026-11-18 / 11-19 / 10-16）。
 */
export function computeLedgerAutoFieldsFrom(input: LedgerAutoFieldsInput): LedgerAutoFields {
  const { allSettlements, settlements, invoices, factoring, overdue, startDay, period, settleMonth, settlementId } = input;

  // 审定口径（actualAmount ?? amount）统一走共享原语，避免台账/合同链各写一次 ??
  const monthSettleAmount = sumAmounts(settlements, (r: any) => settlementAmountOf(r, 'actual'));

  /**
   * 结算次数：该合同按结算期（账期/自然月）**时间顺序的第几次结算**（1、2、3…），供导出/列定义展示；
   * 当期无结算单（仅费用行）→ 0。序号依据本合同全部结算单去重后的结算期升序确定，
   * 与 Excel 源表「结算次数」以时间顺序编号的口径一致（用户 2026-11-18 口径）。
   */
  const settlementPeriods = Array.from(
    new Set(
      allSettlements
        .map((r: any) => periodKeyOf(startDay, r.settleDate))
        .filter((k: string | null): k is string => Boolean(k)),
    ),
  ).sort();
  const settleCount = settlements.length ? settlementPeriods.indexOf(period) + 1 : 0;

  /**
   * 本年结算额：该合同**同一自然年内**各结算期「本月结算额」之和（业务口径 2026-11-19，用户确认，
   * 与 Excel 源表 col9 的 `SUMIFS(本月结算额, 合同=本, 结算月份∈本行同一年)` 一致）。
   * 按账期分月汇总后再按年（YYYY）累加；当期无结算单（仅费用行）不影响——它只贡献本年其他月份的合计。
   */
  const settleAmountByPeriod = sumByPeriod(
    allSettlements,
    (r: any) => periodKeyOf(startDay, r.settleDate),
    (r: any) => settlementAmountOf(r, 'actual'),
  );
  const targetYear = String(canonicalMonthKey(settleMonth) ?? settleMonth).slice(0, 4);
  let yearSettleAmount = 0;
  for (const [k, v] of settleAmountByPeriod) {
    if (k.slice(0, 4) === targetYear) yearSettleAmount += v;
  }
  yearSettleAmount = round2(yearSettleAmount);
  const monthInvoiceAmount = round2(
    invoices
      .filter(
        (i: any) =>
          (settlementId && i.settlementId === settlementId) ||
          (periodMonthKey(i.settlePeriod) ?? periodKeyOf(startDay, i.invoiceDate)) === period,
      )
      .reduce((s: number, i: any) => s + (num(i.amountWithTax) || 0), 0),
  );
  // 保理贴息 / 逾期利息按**账期**归集（settlementMonth 可能非零补齐，统一 canonical）：
  // 既取本行当月值（c、d），也供「截止当月开累采购额 = Σ当月实际采购额 b」按历史各期累计。
  const costOf = (r: any) => num(r.totalCost) ?? (num(r.financingInterest) || 0) + (num(r.handlingFee) || 0);
  const factoringByPeriod = sumByPeriod(
    factoring,
    (r: any) => canonicalMonthKey(r.settlementMonth),
    (r: any) => costOf(r),
  );
  const overdueByPeriod = sumByPeriod(
    overdue,
    (r: any) => canonicalMonthKey(r.settlementMonth),
    // waived 行按 0 排除，与逾期汇总 interestOf 同口径
    (r: any) => (r.waived ? 0 : num(r.overdueInterest) || 0),
  );
  const factoringDiscount = round2(factoringByPeriod.get(period) || 0);
  const overdueSum = round2(overdueByPeriod.get(period) || 0);

  /**
   * 截止当月开累采购额 / 开工结算额 / 当月实际采购额：按 Excel 源表公式、用本项目实际结算单重算（用户 2026-11-19 口径）：
   * - 开工结算额 = Σ 该合同**全部结算期**「本月结算额」（= 合同累计结算额，各行相同）；
   *   对应 Excel `SUMIFS(本月结算额, 合同=本)`。
   * - 截止当月开累采购额 = Σ **结算期 ≤ 本行** 的「当月实际采购额 b」(= a − c − d)
   *   （用户 2026-11-19 修正口径：不再按「本月结算额 a」累计，而是按 b 累计）。
   * - 当月实际采购额 b = 本月结算额 a − 保理贴息 c − 逾期利息 d（对应 `b = a - c - d`）。
   */
  // 汇总期集合 = 结算期 ∪ 保理期 ∪ 逾期期（仅费用、无结算单的账期也要计入 b 的累计，b 可能为负）
  const allPeriods = new Set<string>([
    ...settleAmountByPeriod.keys(),
    ...factoringByPeriod.keys(),
    ...overdueByPeriod.keys(),
  ]);
  let startSettleAmount = 0;
  let cumPurchaseAmount = 0;
  for (const k of allPeriods) {
    const a = settleAmountByPeriod.get(k) || 0;
    startSettleAmount += a; // 开工结算额 = Σ 全部期「本月结算额」a
    if (compareMonthKey(k, period) <= 0) {
      // 截止当月开累采购额 = Σ 结算期≤本行的「当月实际采购额」b = a − c − d
      const bPeriod = a - (factoringByPeriod.get(k) || 0) - (overdueByPeriod.get(k) || 0);
      cumPurchaseAmount += bPeriod;
    }
  }
  startSettleAmount = round2(startSettleAmount);
  cumPurchaseAmount = round2(cumPurchaseAmount);
  const monthActualPurchase = round2(monthSettleAmount - factoringDiscount - overdueSum);

  return {
    monthSettleAmount,
    monthInvoiceAmount,
    settleCount,
    yearSettleAmount,
    cumPurchaseAmount,
    startSettleAmount,
    monthActualPurchase,
    factoringDiscount,
    overdueInterest: overdueSum,
    settlementId,
  };
}
