/**
 * 离线同步：entityType（Prisma model 名）→ Prisma delegate 名（camelCase）。
 *
 * 纯函数、零依赖，可被 `*.spec.mts` 直接加载。
 * 允许列表（OFFLINE_ENTITIES）是「离线可写」的**白名单**——只有带乐观锁 version 的
 * 业务实体才允许离线写（避免把 readonly/日志/系统配置写坏）。
 */

/** 允许离线写的实体（= 有 version 字段的业务实体；见 docs/offline-sync-rust-plan.md） */
export const OFFLINE_ENTITIES = [
  'Contract',
  'Settlement',
  'SettlementItem',
  'SettlementLedger',
  'PaymentRecord',
  'PaymentProcedure',
  'FinalSettlement',
  'Invoice',
  'RepaymentAgreement',
  'FactoringCost',
  'OverduePayable',
  'OverduePayment',
  'AssetLedger',
  'ReceiptOrder',
  'DailyReport',
  'ContractFulfillment',
  'ContractMaterial',
  'Supplier',
  'Subcontractor',
  'OtherProject',
  'LaborAuthLedger',
  'LaborReceivingDoc',
  'LaborReceivingSummary',
  'MonthlyProfitLoss',
  'ProcurementTask',
  'ProcurementTotalItem',
  'ProcurementNotice',
  'ProcurementResultReport',
  'ProcurementPriceCompare',
  'ProcurementDocument',
  'ProcurementBidder',
  'ProcurementEvaluation',
  'ProcurementTemplate',
  'ProcurementTemplateVersion',
  'FrameworkExplanation',
  'PreMeetingMinutes',
  'InspectionReport',
  'ContractTemplate',
  'MaterialBase',
  'Project',
] as const;

export type OfflineEntity = (typeof OFFLINE_ENTITIES)[number];

/** 是否允许离线写 */
export function isOfflineEntity(t: string): boolean {
  return (OFFLINE_ENTITIES as readonly string[]).includes(t);
}

/**
 * Prisma model 名 → delegate 名（camelCase 首字母小写）。
 * 'Contract' → 'contract'；'DailyReport' → 'dailyReport'；'LaborAuthLedger' → 'laborAuthLedger'。
 */
export function delegateNameOf(entityType: string): string {
  if (!entityType) return '';
  return entityType[0].toLowerCase() + entityType.slice(1);
}

/**
 * 归档锁关联：从「服务器当前行」里取它挂在哪个合同上（给 ContractLockService 判 archivedAt）。
 *
 * 口径（2026-10-18 单向归档锁）：归档后锁定合同本体 + 收领单/结算/总结算的写操作。
 * 这里只做**字段映射**（纯函数，零 DB）：拿到 contractId 后由 service 去查 contract.archivedAt。
 *
 * 返回 null = 该实体不挂合同（如 Supplier / MaterialBase）→ 不查归档锁。
 */
export function contractIdOf(entityType: string, row: any): string | null {
  if (!row) return null;
  if (entityType === 'Contract') return row.id ?? null;
  if (entityType === 'ReceiptOrder') return row.materialContractId ?? row.subcontractId ?? row.supplySubcontractId ?? null;
  if (entityType === 'SettlementItem') return row.__contractId ?? null; // 由 service 通过 settlement 反查后传入
  if (typeof row.contractId === 'string' && row.contractId) return row.contractId;
  return null;
}

