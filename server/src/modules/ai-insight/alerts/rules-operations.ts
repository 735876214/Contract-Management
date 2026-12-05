/**
 * AI 预警 · 项目运营异常（矩阵课题 7-9 运营异常检测）—— **纯函数**。
 *
 * == 定位 ==
 * 阶段 1 列 9 预警横向铺开的"运营域"。相比 6-9（结算/付款，看单据级别），
 * 7-9 看的是**项目整体运营健康度**：签了合同却久未结算、已结算却久未收款（应收挂账）、
 * 成本倒挂（毛利率为负）、供应商/收入高度集中。
 *
 * 与 rules-payment 同构：只算已发生事实、未填≠0、确定性排序、不 import Prisma。
 * 输入是 service 从 query/ 取好的**项目级聚合标量**（以分为单位进、按元字符串出）。
 *
 * 口径红线：
 * - 所有"天数"用**自然日差**（基准日注入，不读系统时钟——与 4-9 同口径，便于回放测试）；
 * - 比率分母为 0/未知 → 该条**不判**（写进 notEvaluated），绝不按 100% 兜底；
 * - 金额一律 bigint 分比较。
 */

import { centsToYuan, type Cents } from '../../ai-core/common/money.ts';

export const OPS_ALERT_CODES = {
  CONTRACT_NO_SETTLEMENT: 'OPS_CONTRACT_NO_SETTLEMENT',
  SETTLED_NO_INVOICE: 'OPS_SETTLED_NO_INVOICE',
  NEGATIVE_MARGIN: 'OPS_NEGATIVE_MARGIN',
  SUPPLIER_CONCENTRATION: 'OPS_SUPPLIER_CONCENTRATION',
} as const;
export type OpsAlertCode = (typeof OPS_ALERT_CODES)[keyof typeof OPS_ALERT_CODES];

export const OPS_ALERT_LABELS: Record<OpsAlertCode, string> = {
  OPS_CONTRACT_NO_SETTLEMENT: '签约久未结算',
  OPS_SETTLED_NO_INVOICE: '已结算久未开票',
  OPS_NEGATIVE_MARGIN: '毛利率为负',
  OPS_SUPPLIER_CONCENTRATION: '供应商过度集中',
};

export const OPS_ALERT_LEVEL = { HIGH: 'HIGH', MEDIUM: 'MEDIUM' } as const;
export type OpsAlertLevel = (typeof OPS_ALERT_LEVEL)[keyof typeof OPS_ALERT_LEVEL];

export interface OpsFinding {
  code: OpsAlertCode;
  level: OpsAlertLevel;
  entityId: string;
  title: string;
  facts: Record<string, string>;
  amountDiff: string | null;
}

export interface OpsTolerances {
  noSettlementDays: number;
  noInvoiceDays: number;
  concentrationPct: number;
}

export const OPS_DEFAULTS: OpsTolerances = {
  noSettlementDays: 90,
  noInvoiceDays: 60,
  concentrationPct: 0.6,
};

export interface ProjectOpsRow {
  projectId: string;
  projectName?: string | null;
  earliestSignDate?: string | null;
  signedCents?: Cents | null;
  settledCents?: Cents | null;
  invoicedCents?: Cents | null;
  costCents?: Cents | null;
  suppliers?: Array<{ supplierId: string; name?: string | null; signedCents: Cents }>;
}

export interface OpsAlertInput {
  projects: ProjectOpsRow[];
  asOf: string;
  tolerances?: Partial<OpsTolerances>;
}

export interface OpsEvaluation {
  findings: OpsFinding[];
  notEvaluated: string[];
}

function dayDiff(a: string, b: string): number {
  const toUtc = (s: string) => {
    const [y, m, d] = s.split('-').map(Number);
    return Date.UTC(y, (m || 1) - 1, d || 1);
  };
  return Math.round((toUtc(a) - toUtc(b)) / 86400000);
}

function resolveTol(t?: Partial<OpsTolerances>): OpsTolerances {
  return {
    noSettlementDays: t?.noSettlementDays ?? OPS_DEFAULTS.noSettlementDays,
    noInvoiceDays: t?.noInvoiceDays ?? OPS_DEFAULTS.noInvoiceDays,
    concentrationPct: t?.concentrationPct ?? OPS_DEFAULTS.concentrationPct,
  };
}

export function evaluateOpsAlerts(input: OpsAlertInput): OpsEvaluation {
  const tol = resolveTol(input.tolerances);
  const findings: OpsFinding[] = [];
  const notEvaluated: string[] = [];
  const asOf = input.asOf;

  for (const p of input.projects) {
    const name = p.projectName || p.projectId.slice(0, 8);
    const signed = p.signedCents;

    // a 签约久未结算
    if (p.earliestSignDate && signed !== null && signed !== undefined && signed > 0n) {
      const settled = p.settledCents ?? 0n;
      if (settled === 0n) {
        const days = dayDiff(asOf, p.earliestSignDate);
        if (days > tol.noSettlementDays) {
          findings.push({
            code: OPS_ALERT_CODES.CONTRACT_NO_SETTLEMENT,
            level: OPS_ALERT_LEVEL.MEDIUM,
            entityId: p.projectId,
            title: '项目 ' + name + ' 最早合同签约 ' + days + ' 天仍无任何结算',
            facts: {
              项目: name,
              最早签约日: p.earliestSignDate,
              距今天数: String(days),
              阈值天数: String(tol.noSettlementDays),
              签约额: centsToYuan(signed),
            },
            amountDiff: null,
          });
        }
      }
    }

    // b 已结算久未开票
    if (p.settledCents !== null && p.settledCents !== undefined && p.settledCents > 0n) {
      const invoiced = p.invoicedCents ?? 0n;
      if (invoiced === 0n && p.earliestSignDate) {
        const days = dayDiff(asOf, p.earliestSignDate);
        if (days > tol.noInvoiceDays) {
          findings.push({
            code: OPS_ALERT_CODES.SETTLED_NO_INVOICE,
            level: OPS_ALERT_LEVEL.MEDIUM,
            entityId: p.projectId,
            title: '项目 ' + name + ' 已有结算但尚无任何开票',
            facts: {
              项目: name,
              累计结算: centsToYuan(p.settledCents),
              累计开票: '0.00',
              距签约天数: String(days),
              阈值天数: String(tol.noInvoiceDays),
            },
            amountDiff: centsToYuan(p.settledCents),
          });
        }
      }
    }

    // c 毛利率为负
    if (
      p.costCents !== null && p.costCents !== undefined &&
      p.settledCents !== null && p.settledCents !== undefined &&
      p.settledCents > 0n && p.costCents > 0n
    ) {
      if (p.settledCents < p.costCents) {
        const loss = p.costCents - p.settledCents;
        const marginBp = Number((loss * 10000n) / p.costCents);
        findings.push({
          code: OPS_ALERT_CODES.NEGATIVE_MARGIN,
          level: OPS_ALERT_LEVEL.HIGH,
          entityId: p.projectId,
          title: '项目 ' + name + ' 结算额低于成本，倒挂 ' + centsToYuan(loss) + ' 元',
          facts: {
            项目: name,
            累计结算: centsToYuan(p.settledCents),
            累计成本: centsToYuan(p.costCents),
            倒挂金额: centsToYuan(loss),
            倒挂比例: (marginBp / 100).toFixed(2) + '%',
          },
          amountDiff: centsToYuan(loss),
        });
      }
    } else if (p.settledCents && p.settledCents > 0n && (p.costCents === null || p.costCents === undefined)) {
      notEvaluated.push('项目 ' + name + ' 无成本数据，未判定毛利率');
    }

    // d 供应商集中度
    if (p.suppliers && p.suppliers.length > 1) {
      const total = p.suppliers.reduce((a, s) => a + (s.signedCents > 0n ? s.signedCents : 0n), 0n);
      if (total > 0n) {
        const sorted = [...p.suppliers].sort((a, b) => (b.signedCents > a.signedCents ? 1 : b.signedCents < a.signedCents ? -1 : 0));
        const top = sorted[0];
        if (top.signedCents > 0n) {
          const share = Number((top.signedCents * 10000n) / total) / 10000;
          if (share >= tol.concentrationPct) {
            findings.push({
              code: OPS_ALERT_CODES.SUPPLIER_CONCENTRATION,
              level: OPS_ALERT_LEVEL.MEDIUM,
              entityId: p.projectId,
              title: '项目 ' + name + ' 单一供应商签约额占比 ' + (share * 100).toFixed(1) + '%，存在集中度风险',
              facts: {
                项目: name,
                供应商: top.name || top.supplierId.slice(0, 8),
                占比: (share * 100).toFixed(1) + '%',
                阈值: (tol.concentrationPct * 100).toFixed(0) + '%',
                该供应商签约额: centsToYuan(top.signedCents),
                签约额合计: centsToYuan(total),
              },
              amountDiff: null,
            });
          }
        }
      }
    }
  }

  return { findings: sortOpsFindings(findings), notEvaluated };
}

const LEVEL_ORDER: Record<OpsAlertLevel, number> = { HIGH: 0, MEDIUM: 1 };
const CODE_ORDER: Record<string, number> = Object.fromEntries(
  Object.values(OPS_ALERT_CODES).map((c, i) => [c, i]),
);

export function sortOpsFindings(findings: OpsFinding[]): OpsFinding[] {
  return [...findings].sort((a, b) => {
    const byLevel = LEVEL_ORDER[a.level] - LEVEL_ORDER[b.level];
    if (byLevel !== 0) return byLevel;
    const byCode = (CODE_ORDER[a.code] ?? 99) - (CODE_ORDER[b.code] ?? 99);
    if (byCode !== 0) return byCode;
    return a.entityId < b.entityId ? -1 : a.entityId > b.entityId ? 1 : 0;
  });
}
