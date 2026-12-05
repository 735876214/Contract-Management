/**
 * **合同模块的跨域单行点查（只读查询层）** —— 编号回填、归属/存在性校验用到的
 * 「按 id / name 取一个关联对象」的小查询。对齐 `.claude/rules/module-boundaries.md` §3.1
 * 与 `contract-chain-queries.ts` 的写法。
 *
 * 边界：**只搬「读表」不搬「口径」**——本文件只返回原始标量/行/布尔，
 * 「该字段是否缺失要报错」「停用供应商不能挂合同」「任务不属本项目」这类判定与文案，
 * 一律留在 `contract.service.ts`。
 *
 * 约定：只读、**不带事务**、`db` 由调用方传入（`this.prisma` 或事务内的 `tx` —— 这些点查
 * 本就在写路径里，与合同写入同一连接是既有行为，不新增跨域事务读）。
 */
import type { PrismaClient } from '@prisma/client';

type Db = PrismaClient;

/** 取项目的字母简称（编号第 3 段回填用）；项目不存在或无值时返回 `null` */
export async function loadProjectCodeAbbr(db: Db, projectId: string | null | undefined): Promise<string | null> {
  if (!projectId) return null;
  const proj = await db.project.findUnique({ where: { id: projectId }, select: { codeAbbr: true } });
  return proj?.codeAbbr ?? null;
}

/** 取项目简称（`nameAbbr` 优先，退化到 `name`）；项目不存在时返回 `null` */
export async function loadProjectShortName(db: Db, projectId: string | null | undefined): Promise<string | null> {
  if (!projectId) return null;
  const proj = await db.project.findUnique({ where: { id: projectId }, select: { nameAbbr: true, name: true } });
  return proj?.nameAbbr || proj?.name || null;
}

/** 取供应商名称（编号里带出供应商名）；供应商不存在时返回 `null` */
export async function loadSupplierNameById(db: Db, supplierId: string | null | undefined): Promise<string | null> {
  if (!supplierId) return null;
  const sup = await db.supplier.findUnique({ where: { id: supplierId }, select: { name: true } });
  return sup?.name ?? null;
}

/** 采购任务是否属于本项目（归属校验用）；不存在或不属于都返回 `false` */
export async function procurementTaskBelongs(
  db: Db,
  taskId: string,
  projectId: string,
): Promise<boolean> {
  const t = await db.procurementTask.findFirst({ where: { id: taskId, projectId }, select: { id: true } });
  return Boolean(t);
}

/** 采购任务的阶段字段（同步任务状态用）；任务不存在时返回 `null` */
export async function loadProcurementTaskStage(
  db: Db,
  taskId: string,
): Promise<{ id: string; type: string; stage: number; preMeetingRequired: boolean; status: string } | null> {
  // 去掉 `as any`：`select` 已把返回形状定死为这 5 个非空标量，Prisma 生成类型与声明完全吻合，
  // 原 `as any` 徒然丢弃类型检查（2026-12-05 代码质量审查 P2）。
  return db.procurementTask.findUnique({
    where: { id: taskId },
    select: { id: true, type: true, stage: true, preMeetingRequired: true, status: true },
  });
}

/** 按名称查供应商（导入时关联校验用）；返回 `{id, status}` 供调用方判停用，不存在返回 `null` */
export async function findSupplierByName(
  db: Db,
  name: string,
): Promise<{ id: string; status: number | null } | null> {
  // 同上去掉 `as any`：select 只取 id/status，形状与返回类型一致（2026-12-05 代码质量审查 P2）。
  return db.supplier.findFirst({ where: { name }, select: { id: true, status: true } });
}
