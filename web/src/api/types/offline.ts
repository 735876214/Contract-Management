/**
 * 离线同步域（`offlineApi`）。真理源：`server/src/modules/offline/offline.service.ts`。
 * 相关模型：`ConflictChain` / `ConflictEntry`（`ChangeIntent` 的内部引用）。
 */

/** 冲突链（`ConflictChain` 行，列表 `include entries` 时带 entries）。 */
export interface ConflictChainRow {
  id: string;
  projectId: string;
  entityType: string;
  entityId: string;
  status: string;
  conflictType: string;
  currentRound: number;
  serverSnapshot: unknown;
  serverVersion: number | null;
  defaultPick: number | null;
  resolvedBy: string | null;
  resolvedAt: string | null;
  resolution: string | null;
  createdAt: string;
  updatedAt: string;
  entries?: ConflictEntryRow[];
}

/** 冲突链的一轮（`ConflictEntry` 行）。 */
export interface ConflictEntryRow {
  id: string;
  chainId: string;
  round: number;
  intentId: string | null;
  mine: unknown;
  mineUserId: string | null;
  mineUsername: string | null;
  mineClientAt: string;
  theirs: unknown;
  createdAt: string;
  /** P4 时钟校验：该轮 intent 是否被判为可疑（偏差 > 5min / 同设备回退 / 未校准） */
  clockSuspicious?: boolean | null;
  /** 该轮客户端校准偏移（serverNow − localNow，ms） */
  clockOffsetMs?: number | null;
  /** 该轮是否已校准时钟 */
  clockSkewKnown?: boolean | null;
}

/** `GET /offline/conflicts/:id` 详情：链 + entries + 默认推荐（PICK_MINE=1 / PICK_THEIRS=2 / PICK_MANUAL=-1）。 */
export interface ConflictDetail extends ConflictChainRow {
  entries: ConflictEntryRow[];
  defaultPick: number;
}

/** 冲突列表查询参数。 */
export interface ConflictListParams {
  page?: number;
  pageSize?: number;
  /** OPEN | RESOLVED */
  status?: string;
}

/** 冲突列表响应（`buildResult` 形状）。 */
export interface ConflictListResponse {
  list: ConflictChainRow[];
  total: number;
  page: number;
  pageSize: number;
}

/** 解决冲突的裁决。 */
export type ConflictDecision = 'TAKE_MINE' | 'TAKE_THEIRS';

/** `POST /offline/conflicts/:id/resolve` 的返回。 */
export interface ConflictResolveResult {
  id: string;
  status: string;
  resolution: string;
  version?: number | null;
}

/** `GET /time` 的返回（P4 客户端时钟校准用）。 */
export interface ServerTimeInfo {
  /** 服务器当前毫秒时间戳 */
  serverNow: number;
  /** 服务器时间 ISO 串（展示用） */
  serverIso?: string;
  /** 服务器时区（IANA） */
  timeZone?: string;
}

/** 冲突类型的中文标签（`ConflictChain.conflictType`）。 */
export const CONFLICT_TYPE_LABELS: Record<string, string> = {
  VERSION_MISMATCH: '版本冲突',
  CONCURRENT_DELETE: '并发删除',
  ARCHIVED: '合同已归档',
  STATE_CHANGED: '状态已变更',
  UNIQUE_KEY: '唯一键冲突',
};

/** 默认推荐（`defaultPick`）的中文标签。 */
export function conflictPickLabel(pick: number | null | undefined): string {
  if (pick === 1) return '建议采用我方';
  if (pick === 2) return '建议采用服务器';
  return '需人工裁决';
}

/** 离线变更单入参（POST /offline/intents 的 intents[] 元素，与 server IntentInput 同形） */
export interface IntentInput {
  /** 客户端生成的 intent id（可为空，由服务端生成） */
  id?: string;
  deviceId: string;
  entityType: string;
  entityId: string;
  op: 'UPDATE' | 'CREATE' | 'DELETE';
  baseVersion?: number | null;
  payload: Record<string, unknown>;
  clientAt: string | number;
  clockOffsetMs?: number;
  clockSkewKnown?: boolean;
  idempotencyKey: string;
  groupId?: string;
  dependsOn?: string;
}

/** POST /offline/intents 的单条结果（按 idempotencyKey 对回） */
export interface IntentResult {
  idempotencyKey: string;
  status: string;
  errorCode?: string;
  conflictId?: string;
  resultVersion?: number | null;
  round?: number;
}

/** POST /offline/intents 的返回 */
export interface ApplyIntentsResult {
  results: IntentResult[];
}
