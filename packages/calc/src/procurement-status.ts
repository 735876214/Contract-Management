/**
 * 采购任务状态与类型的**单一事实源**（零依赖，前后端共用）。
 *
 * 背景（2026-12 共享层审计）：`TASK_STATUS_LABELS` / `TASK_TYPES` 在
 * `server/src/constants/procurementFlow.ts` 与 `web/src/constants/procurementWorkflow.ts`
 * 各写一份，靠注释「保持一致」+ 一个 parity spec 兜底。改一侧忘另一侧就会红。下沉到这里后，
 * 两侧都 import 同一份，从根上消除漂移。
 *
 * 只放**纯常量与纯判定**；阶段链里涉及 gating 的业务函数仍留在各自侧（后端是权威）。
 */

/** 采购类型（本项目仅此三类） */
export const PROCUREMENT_TASK_TYPES = ['FRAMEWORK', 'SINGLE', 'EMERGENCY'] as const;
export type ProcurementTaskType = (typeof PROCUREMENT_TASK_TYPES)[number];
export const isProcurementTaskType = (v: unknown): v is ProcurementTaskType =>
  typeof v === 'string' && (PROCUREMENT_TASK_TYPES as readonly string[]).includes(v);

/** 采购任务状态码（顺序即阶段推进顺序） */
export const PROCUREMENT_TASK_STATUSES = [
  'NOT_STARTED',
  'LIST_EDITING',
  'PRE_MEETING_EDITING',
  'NOTICE_EDITING',
  'DOCUMENT_EDITING',
  'RESULT_EDITING',
  'PRICE_COMPARE_EDITING',
  'FRAMEWORK_EDITING',
  'CONTRACT_EDITING',
  'CONTRACT_APPROVING',
  'COMPLETED',
] as const;
export type ProcurementTaskStatus = (typeof PROCUREMENT_TASK_STATUSES)[number];

/** 状态 → 展示名（前后端唯一口径） */
export const PROCUREMENT_TASK_STATUS_LABELS: Record<ProcurementTaskStatus, string> = {
  NOT_STARTED: '未发起',
  LIST_EDITING: '总清单编制中',
  PRE_MEETING_EDITING: '采前会纪要编制中',
  NOTICE_EDITING: '采购公告编制中',
  DOCUMENT_EDITING: '采购文件编制中',
  RESULT_EDITING: '成交报告编制中',
  PRICE_COMPARE_EDITING: '价格对比表编制中',
  FRAMEWORK_EDITING: '事前报告编制中',
  CONTRACT_EDITING: '合同编制中',
  CONTRACT_APPROVING: '合同待签章',
  COMPLETED: '已完成',
};
