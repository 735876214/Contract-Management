/**
 * 合同编号全系统唯一（2026-12-20）。
 *
 * 口径：合同编号 **全系统唯一**（原 sysParam `contract.code.unique.scope` 默认 GLOBAL，现固化为唯一口径）——
 * DB 上是 `@@unique([code])`（唯一索引 `Contract_code_key`），应用层 `checkCode` 预检 + 写入捕获 P2002 转可读 400。
 *
 * 纯函数（零依赖），供 contract.service 调用，由 server/test/contractCodeUnique.spec.mts 直接加载锁定。
 */

/** 重复冲突的统一提示（预检 / P2002 兜底同一句，前端不会看到两套说法） */
export const CONTRACT_CODE_DUPLICATE_MESSAGE = '合同编号已存在（合同编号全系统唯一），请换一个编号';

/** 从 Prisma P2002 的 meta.target 里取涉及的列名（数组或空格分隔字符串都认） */
export function conflictTargetFields(e: unknown): string[] {
  const t = (e as any)?.meta?.target;
  if (Array.isArray(t)) return t.filter((x): x is string => typeof x === 'string');
  if (typeof t === 'string') return t.split(/[\s,]+/).filter(Boolean);
  return [];
}

/** 是否「合同编号」唯一键冲突：P2002 且 target 含 code（不含 projectId_code 之类老键：新键就叫 Contract_code_key） */
export function isContractCodeConflict(e: unknown): boolean {
  if ((e as any)?.code !== 'P2002') return false;
  const fields = conflictTargetFields(e);
  return fields.length === 0 || fields.includes('code');
}

/** P2002 是否是合同编号冲突并可转成 400（调用方据此 throw BadRequestException） */
export function contractCodeConflictMessage(e: unknown): string | null {
  return isContractCodeConflict(e) ? CONTRACT_CODE_DUPLICATE_MESSAGE : null;
}