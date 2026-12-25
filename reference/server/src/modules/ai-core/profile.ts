/**
 * 阶段 0 · 画像底座（矩阵列 7 画像类共用）—— **纯函数聚合**。
 *
 * == 定位 ==
 * 带 "画像" 的需求（供应商履约画像 / 物料需求画像 / 区域价格画像 / 结算资金画像 / 运营画像）
 * 本质都是"把一批已发生的事实，按某个维度聚合成一组可解释的标量"。
 * 这些标量必须**确定**（同样输入同样输出），且每一项都能在明细里找到来源，
 * 所以聚合逻辑放这里做纯函数，取数（DB）放 `server/src/query/`，两边不混。
 *
 * 红线：画像只描述"过去发生了什么"，不做预测（预测在 `ai-core/forecast.ts`），
 * 也不做推荐（推荐在阶段 3）。三者分开，避免"画像里偷偷排序"这种口径分叉。
 *
 * 金额一律按**分（bigint）**传入再折元输出，避免浮点累加误差（与 anomaly-types 同口径）。
 */

import { centsToYuan, moneyToCents, type Cents } from './common/money.ts';

/** 一个维度（供应商/物料/区域…）的画像条目 */
export interface ProfileEntry {
  /** 维度键（供应商 ID / 物料 ID / 区域名…） */
  key: string;
  /** 展示名（缺失时调用方回退 key 截断） */
  label: string;
  /** 该维度下的发生笔数 */
  count: number;
  /** 金额合计（元字符串；无金额概念时为 null） */
  totalAmount: string | null;
  /** 平均单笔金额（元字符串；count=0 时 null） */
  avgAmount: string | null;
  /** 最大单笔金额（元字符串） */
  maxAmount: string | null;
  /** 最近一次发生的日期（YYYY-MM-DD；无则 null） */
  lastDate: string | null;
  /** 该维度金额占全部的比例（0..1；总额为 0 时 0） */
  amountShare: number;
}

/** 画像输入的一行事实 */
export interface ProfileFactRow {
  key: string;
  label?: string | null;
  amount?: unknown;
  date?: unknown;
}

/** 画像汇总结果 */
export interface ProfileSummary {
  entries: ProfileEntry[];
  /** 参与聚合的行数 */
  totalRows: number;
  /** 全部金额合计（元字符串） */
  grandTotal: string;
  /** 有金额的行的金额合计为 0 时，amountShare 全 0 而 avgAmount 仍按笔数算 */
  note: string;
}

function isoDay(raw: unknown): string | null {
  if (raw === null || raw === undefined || raw === '') return null;
  const dt = raw instanceof Date ? raw : new Date(raw as any);
  if (isNaN(dt.getTime())) return null;
  const p = (n: number) => String(n).padStart(2, '0');
  return `${dt.getFullYear()}-${p(dt.getMonth() + 1)}-${p(dt.getDate())}`;
}

/**
 * 按维度键聚合事实行，输出可解释的画像条目。
 *
 * @param rows 事实行；amount 转不出分的（null/非法）按"无金额行"处理，不并入金额合计（绝不当 0，
 *   与预警"未填≠0"同口径），但仍计入 count。
 * @param opts.sortBy 排序键：default=按金额降序（无金额时按笔数降序）；count=按笔数；key=按键
 * @param opts.limit 截断条数（默认不截断）
 */
export function buildProfile(
  rows: ProfileFactRow[],
  opts: { sortBy?: 'amount' | 'count' | 'key'; limit?: number } = {},
): ProfileSummary {
  interface Acc {
    label: string;
    count: number;
    cents: Cents;
    hasAmount: boolean;
    maxCents: Cents;
    lastDate: string | null;
  }
  const acc = new Map<string, Acc>();
  let totalCents = 0n;

  for (const row of rows) {
    const key = String(row.key ?? '');
    if (!key) continue;
    let a = acc.get(key);
    if (!a) {
      a = { label: row.label ? String(row.label) : key, count: 0, cents: 0n, hasAmount: false, maxCents: 0n, lastDate: null };
      acc.set(key, a);
    }
    a.count++;
    if (!a.label || a.label === key) {
      if (row.label) a.label = String(row.label);
    }
    const c = moneyToCents(row.amount);
    if (c !== null) {
      a.cents += c;
      a.hasAmount = true;
      totalCents += c;
      if (c > a.maxCents) a.maxCents = c;
    }
    const d = isoDay(row.date);
    if (d && (!a.lastDate || d > a.lastDate)) a.lastDate = d;
  }

  const entries: ProfileEntry[] = [...acc.entries()].map(([key, a]) => ({
    key,
    label: a.label,
    count: a.count,
    totalAmount: a.hasAmount ? centsToYuan(a.cents) : null,
    avgAmount: a.count > 0 ? centsToYuan(a.cents / BigInt(Math.max(1, a.count))) : null,
    maxAmount: a.hasAmount ? centsToYuan(a.maxCents) : null,
    lastDate: a.lastDate,
    amountShare: totalCents > 0n ? Number((a.cents * 10_000n) / totalCents) / 10_000 : 0,
  }));

  const sortBy = opts.sortBy ?? 'amount';
  entries.sort((x, y) => {
    if (sortBy === 'key') return x.key < y.key ? -1 : x.key > y.key ? 1 : 0;
    if (sortBy === 'count') return y.count - x.count || (x.key < y.key ? -1 : 1);
    // amount：无金额条目排在后面（它们没有可比金额，不应因 0 而冲到前
    const xc = x.totalAmount !== null ? Number(x.totalAmount) : -1;
    const yc = y.totalAmount !== null ? Number(y.totalAmount) : -1;
    if (yc !== xc) return yc - xc;
    return y.count - x.count || (x.key < y.key ? -1 : 1);
  });

  const limited = opts.limit && opts.limit > 0 ? entries.slice(0, opts.limit) : entries;
  return {
    entries: limited,
    totalRows: rows.length,
    grandTotal: centsToYuan(totalCents),
    note: totalCents === 0n ? '所有事实行都没有可用金额（amount 为空或非法），金额类指标不可用，仅统计笔数与时间' : '',
  };
}
