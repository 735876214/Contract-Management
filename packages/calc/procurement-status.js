"use strict";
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
Object.defineProperty(exports, "__esModule", { value: true });
exports.PROCUREMENT_TASK_STATUS_LABELS = exports.PROCUREMENT_TASK_STATUSES = exports.isProcurementTaskType = exports.PROCUREMENT_TASK_TYPES = void 0;
/** 采购类型（本项目仅此三类） */
exports.PROCUREMENT_TASK_TYPES = ['FRAMEWORK', 'SINGLE', 'EMERGENCY'];
const isProcurementTaskType = (v) => typeof v === 'string' && exports.PROCUREMENT_TASK_TYPES.includes(v);
exports.isProcurementTaskType = isProcurementTaskType;
/** 采购任务状态码（顺序即阶段推进顺序） */
exports.PROCUREMENT_TASK_STATUSES = [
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
];
/** 状态 → 展示名（前后端唯一口径） */
exports.PROCUREMENT_TASK_STATUS_LABELS = {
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
