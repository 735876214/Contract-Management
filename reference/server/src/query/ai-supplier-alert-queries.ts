import { PrismaClient } from "@prisma/client";
import { CONTRACT_STATUS, LEGACY_CONTRACT_STATUS_COMPLETED } from "../constants/statuses";

/**
 * 供应商主数据预警的只读取数（阶段 1 · 课题 1-9/2-9）。
 *
 * 约定同 query/ 其它文件：只读、不带事务、显式 projectId（全局共享 supplier 的 projectId 为空也要能取到）。
 * 「未完成合同」口径：status 已签章（SIGNED，兼容历史 COMPLETED）且 execStatus 不是已完已结。
 * 用 groupBy 一次聚合，避免逐个供应商查合同（N+1）。
 */
export async function loadSupplierAlertRows(prisma: PrismaClient, projectId: string) {
  // 本项目可见的供应商：全局共享（projectId 为空）或本项目的
  // @no-limit: AI 事实层：供应商主数据全量窄列，预警必须逐条扫描不能截断｜重看触发：单项目供应商 > 1 万时改 SQL 聚合
  const suppliers = await prisma.supplier.findMany({
    where: { OR: [{ projectId: null }, { projectId }] },
    select: {
      id: true,
      name: true,
      status: true,
      bankAccount: true,
      legalPerson: true,
      contactName: true,
      contactPhone: true,
    },
    orderBy: { name: "asc" },
  });

  // 本项目内「未完成」合同按 supplierId 计数
  const live = await prisma.contract.groupBy({
    by: ["supplierId"],
    where: {
      projectId,
      status: { in: [CONTRACT_STATUS.SIGNED, LEGACY_CONTRACT_STATUS_COMPLETED] },
      // execStatus 不是「已完已结」= 未完成；DONE_SETTLED 为已完已结
      NOT: { execStatus: "DONE_SETTLED" },
    },
    _count: { _all: true },
  });
  const liveMap = new Map<string, number>();
  for (const row of live) if (row.supplierId) liveMap.set(row.supplierId, row._count._all);

  return suppliers.map((s) => ({
    ...s,
    liveContractCount: liveMap.get(s.id) ?? 0,
  }));
}