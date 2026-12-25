/**
 * **合同生命周期取数（只读查询层）** —— 合同「归档前体检」与「删除前下游存在性计数」
 * 两处沿合同链聚合下游单据的只读查询。对齐 `.claude/rules/module-boundaries.md` §3.1。
 *
 * 边界：**只搬「读表」不搬「口径」**——
 * - 归档是否阻断、删除是否放行、提示文案，全部留在 `contract.service.ts`（`collectArchiveBlockers` /
 *   `remove()` 里的求和判定）；
 * - 本文件只把「散写在 service 里的十余个 `prisma.<他域模型>` 读」收成**具名返回值**，
 *   where / select / distinct / 聚合口径**逐字照搬**，不改一个字符。
 *
 * 约定：只读、**不带事务**、`db` 由调用方传入（一律 `this.prisma`）；链成员 `chainIds` 由调用方先算好传入。
 * 这些读都在无事务路径（归档检查 / 删除前体检），不要塞进 `$transaction`。
 */
import type { PrismaClient } from '@prisma/client';
import { INVOICE_STATUS, SITE_CONFIRM_STATUS, paidPaymentWhere } from '../constants/statuses.ts';
import { chainSettledTotal } from './contract-chain-queries.ts';

type Db = PrismaClient;

/**
 * 归档前体检需要的全部下游原始数据（**不含任何判定**）。
 * 返回**具名对象**而非元组：杜绝调用方解构错位（本文件里十来个并发查询，顺序敏感）。
 */
export interface ContractArchiveScan {
  /** 项目结算起始日（供调用方算 `startDay`）；项目不存在时为 `null` */
  settlementStartDate: Date | null;
  /** 链内全部结算单（任意状态） */
  settlements: { id: string; code: string | null; statusCode: string | null; settleDate: Date | null }[];
  /** 链内收领单总数 */
  receiptsTotal: number;
  /** 链内尚未挂结算单的收领单数（`settlementId: null`） */
  unsettledReceipts: number;
  /** 链内全部总结算书 */
  finals: { id: string; code: string | null; statusCode: string | null }[];
  /** 链内发票总数 */
  invoiceCount: number;
  /** 链内待查验发票数（`statusCode: WAIT_VERIFY`） */
  pendingInvoices: number;
  /** 链内付款流水总数 */
  paymentCount: number;
  /** 链内日报去重后的进场日期（`gated` 时只取已确认） */
  entryDates: { entryDate: Date | null }[];
  /** 链内有效付款金额合计（`paidPaymentWhere()` 口径） */
  paidSum: number;
  /** 链累计结算额（`chainSettledTotal`） */
  settledAmount: number;
}

/**
 * 归档检查取数：一次 `Promise.all` 跑完归档检查所需的全部下游查询。
 * ⚠️ `gated`（`settlement.require_confirmed` 开关）由调用方读 sysParam 后传入——关闭时未确认日报也计入。
 * ⚠️ `contractId` 是**被检查的那份合同**（`chainSettledTotal` 要它，不是链根）；`chainIds` 是链成员。
 */
export async function scanContractArchiveDownstream(
  db: Db,
  projectId: string,
  contractId: string,
  chainIds: string[],
  gated: boolean,
): Promise<ContractArchiveScan> {
  const [project, settlements, receiptsTotal, unsettledReceipts, finals, invoiceCount, pendingInvoices, paymentCount, dailyRows, paidAgg, settledAmount] =
    await Promise.all([
      db.project.findUnique({ where: { id: projectId }, select: { settlementStartDate: true } }),
      db.settlement.findMany({
        where: { projectId, contractId: { in: chainIds } },
        select: { id: true, code: true, statusCode: true, settleDate: true },
      }),
      db.receiptOrder.count({ where: { projectId, materialContractId: { in: chainIds } } }),
      db.receiptOrder.count({ where: { projectId, materialContractId: { in: chainIds }, settlementId: null } }),
      db.finalSettlement.findMany({
        where: { projectId, contractId: { in: chainIds } },
        select: { id: true, code: true, statusCode: true },
      }),
      db.invoice.count({ where: { projectId, contractId: { in: chainIds } } }),
      db.invoice.count({ where: { projectId, contractId: { in: chainIds }, statusCode: INVOICE_STATUS.WAIT_VERIFY } }),
      db.paymentRecord.count({ where: { projectId, contractId: { in: chainIds } } }),
      db.dailyReport.findMany({
        where: {
          projectId,
          contractId: { in: chainIds },
          ...(gated ? { confirmStatusCode: SITE_CONFIRM_STATUS.CONFIRMED } : {}),
        },
        // 只需要“哪些进场日期”，按日期去重避免把整份日报行加载进内存
        select: { entryDate: true },
        distinct: ['entryDate'],
      }),
      db.paymentRecord.aggregate({
        where: { projectId, contractId: { in: chainIds }, ...paidPaymentWhere() },
        _sum: { amount: true },
      }),
      chainSettledTotal(db, contractId),
    ]);

  return {
    settlementStartDate: project?.settlementStartDate ?? null,
    settlements,
    receiptsTotal,
    unsettledReceipts,
    finals,
    invoiceCount,
    pendingInvoices,
    paymentCount,
    entryDates: dailyRows,
    paidSum: Number(paidAgg._sum.amount ?? 0),
    settledAmount,
  };
}

/** 删除前「下游存在性」计数：任一 > 0 即拒绝物理删除。口径见 `contract.service.remove()` 注释。 */
export interface ContractDownstreamCounts {
  receipts: number;
  settlements: number;
  daily: number;
  finals: number;
  invoices: number;
  payments: number;
  milestones: number;
  factorings: number;
  overduePayables: number;
  overduePayments: number;
}

/**
 * 删除前下游计数：10 张跨域表各取行数（`Promise.all`）。
 * ⚠️ 其中 factoringCost / overduePayable / overduePayment **没有 projectId**，
 * 只按 `contractId: { in: chainIds }`（靠级联）—— 它们删合同会被级联清掉，故须一并在删前拦。
 * 本函数**不做**求和判定（`< 0` 判断与文案留 service）。
 */
export async function countContractDownstream(
  db: Db,
  projectId: string,
  chainIds: string[],
): Promise<ContractDownstreamCounts> {
  const [receipts, settlements, daily, finals, invoices, payments, milestones, factorings, overduePayables, overduePayments] =
    await Promise.all([
      db.receiptOrder.count({ where: { projectId, materialContractId: { in: chainIds } } }),
      db.settlement.count({ where: { projectId, contractId: { in: chainIds } } }),
      db.dailyReport.count({ where: { projectId, contractId: { in: chainIds } } }),
      db.finalSettlement.count({ where: { projectId, contractId: { in: chainIds } } }),
      db.invoice.count({ where: { projectId, contractId: { in: chainIds } } }),
      db.paymentRecord.count({ where: { projectId, contractId: { in: chainIds } } }),
      // 履约节点也是登记数据：删除合同会级联清掉，须与其他下游一样先提示
      db.contractFulfillment.count({ where: { projectId, contractId: { in: chainIds } } }),
      // 资金费用（无 projectId）：删合同会级联清掉已计融资费，台账/月度盈亏随之漂移
      db.factoringCost.count({ where: { contractId: { in: chainIds } } }),
      // 逾期利息应付款项（无 projectId）
      db.overduePayable.count({ where: { contractId: { in: chainIds } } }),
      // 逾期付款流水（无 projectId）
      db.overduePayment.count({ where: { contractId: { in: chainIds } } }),
    ]);
  return { receipts, settlements, daily, finals, invoices, payments, milestones, factorings, overduePayables, overduePayments };
}
