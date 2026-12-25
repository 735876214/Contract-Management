import { PrismaClient } from "@prisma/client";
import { notDraft } from "../constants/statuses";

/**
 * 画像 / 预测底座取数（阶段 2 · 列 7 画像 + 列 8 预测）。
 *
 * 只读、不带事务、显式 projectId（铁律 3）。返回的都是**扁平事实行**，
 * 聚合由 ai-core 的纯函数（profile.ts / forecast.ts）做，本文件不写任何口径算式。
 */

/** 供应商签约额画像行：把本项目合同按供应商聚合成金额事实（供 buildProfile） */
export async function loadSupplierProfileFacts(prisma: PrismaClient, projectId: string) {
  // @no-limit: AI 事实层：本项目合同窄列，画像需逐条聚合｜重看触发：单项目合同 > 1 万时改 SQL 聚合
  const contracts = await prisma.contract.findMany({
    where: { projectId, parentContractId: null },
    select: { supplierId: true, amount: true, signDate: true, supplier: { select: { name: true } } },
  });
  return contracts.map((c) => ({
    key: c.supplierId ?? "",
    label: c.supplier?.name ?? null,
    amount: c.amount,
    date: c.signDate,
  }));
}

/** 月度结算额序列（供 forecast）：按结算月份聚合净额，返回 { month, cents } 升序 */
export async function loadSettlementMonthlySeries(prisma: PrismaClient, projectId: string) {
  // @no-limit: AI 事实层：本项目结算窄列，预测需逐月序列｜重看触发：单项目结算 > 1 万时改 SQL 聚合
  const rows = await prisma.settlement.findMany({
    where: { projectId, ...notDraft },
    select: { settleDate: true, amount: true, actualAmount: true },
  });
  return rows.map((r) => ({
    date: r.settleDate,
    amount: r.actualAmount ?? r.amount,
  }));
}