/**
 * 月度结算单归档分组 · 纯函数（2026-12-20 审计修）。
 *
 * 分组来源 = 非草稿结算单的 settleDate（-> periodKeyOf -> 账期） ∪ 结算台账行的 settleMonth。
 *  - 只从结算单派生时：『有台账行、无结算单』(台账 import 手工录的)的 (合同, 月) 整个月丢包；
 *  - contractId 为 null 的组：归档要传 null（只导未关联合同的台账行），不能把 undefined 当同义（undefined=不过滤）。
 */
import { periodKeyOf } from '../../domain/settlement-period.ts';

export interface ArchiveMonthlyGroup {
  contractId: string | null;
  /** 合同文件夹名（<编号>-<名称> / 未关联合同） */
  cf: string;
  /** 账期 key：YYYY-MM */
  month: string;
}

export interface ArchiveMonthlySettlementRow {
  settleDate: Date | null;
  contractId: string | null;
  contractCode: string | null;
  contractName: string | null;
}

export interface ArchiveMonthlyLedgerRow {
  settleMonth: string | null;
  contractId: string | null;
  contractCode: string | null;
  contractName: string | null;
}

export function collectArchiveMonthlyGroups(
  settleDates: ArchiveMonthlySettlementRow[],
  ledgerGroups: ArchiveMonthlyLedgerRow[],
  startDay: number,
  opts: { folderName: (code: string | null, name: string | null, id: string) => string; unlinked: string },
): ArchiveMonthlyGroup[] {
  const out = new Map<string, ArchiveMonthlyGroup>();
  const add = (contractId: string | null, contractCode: string | null, contractName: string | null, month: string) => {
    const cf = contractId ? opts.folderName(contractCode, contractName, contractId) : opts.unlinked;
    const key = `${contractId || '_unlinked'}|${month}`;
    if (!out.has(key)) out.set(key, { contractId, cf, month });
  };
  for (const r of settleDates) {
    if (!r.settleDate) continue;
    const month = periodKeyOf(startDay, r.settleDate);
    if (!month) continue;
    add(r.contractId, r.contractCode, r.contractName, month);
  }
  for (const g of ledgerGroups) {
    if (!g.settleMonth) continue;
    add(g.contractId, g.contractCode, g.contractName, g.settleMonth);
  }
  return [...out.values()];
}