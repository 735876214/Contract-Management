/**
 * 离线同步 P5 —— 桌面端本地离线队列（outbox）的前端桥。
 *
 * 只有「跑在 Tauri 桌面壳里」时才可用（window.__TAURI__ 存在，withGlobalTauri 已开）：
 * - 把一条离线写（ChangeIntent 入参）入队本地 SQLite（invoke outbox_enqueue）；
 * - 取待发（outbox_pending）→ 按 clientAt 升序 → POST /api/offline/intents → 回执回写（outbox_mark_result）；
 * - 网络失败 → outbox_mark_failed（attempts+1，仍是 PENDING）；可 outbox_retry。
 *
 * 纯函数（可单测、无 Tauri 依赖）：
 * - toEnqueueIntent：从「本地离线写草稿」拼一条 LocalIntent（时钟字段来自 offlineClock 的采样）；
 * - isTauriRuntime / tauriInvoke：运行环境判定 + 安全 invoke 包装（非 Tauri 下返回 null）。
 *
 * 口径：docs/offline-sync-rust-plan.md §3 / §6「P5」。
 */
import type { ServerTimeInfo } from '@/api/types/offline';
import { getWasmOffline } from './offlineWasm';

/** 本地离线队列条目（与 Rust desktop/src-tauri/src/offline_queue.rs 的 LocalIntent 同形，camelCase） */
export interface LocalOutboxIntent {
  id: string;
  deviceId: string;
  entityType: string;
  entityId: string;
  /** UPDATE | CREATE | DELETE */
  op: string;
  baseVersion?: number | null;
  /** JSON 字符串（稀疏 payload） */
  payload: string;
  /** clientAt 毫秒 */
  clientAt: number;
  clockOffsetMs: number;
  clockSkewKnown: boolean;
  idempotencyKey: string;
  /** PENDING | SENT | FAILED */
  status: string;
  serverStatus?: string | null;
  errorCode?: string | null;
  attempts: number;
}

/** outbox 汇总计数（Rust OutboxSummary） */
export interface OutboxSummary {
  pending: number;
  sent: number;
  failed: number;
}

/** 一条入队草稿（还没 id/幂等键） */
export interface OutboxDraft {
  deviceId: string;
  entityType: string;
  entityId: string;
  op: string;
  baseVersion?: number | null;
  payload: Record<string, unknown>;
  clientAt: number;
  clockOffsetMs?: number;
  clockSkewKnown?: boolean;
  /** 幂等 nonce（本地随机/顺序号），缺省用 clientAt */
  nonce?: string;
}

/** 规范化 op（与 Rust normalize_op 同语义）：只认 UPDATE/CREATE/DELETE → 大写，否则 null */
export function normalizeOp(op: string): string | null {
  const w = getWasmOffline();
  if (w) {
    const r = w.off_normalize_op(String(op ?? ''));
    return r === undefined ? null : r;
  }
  const up = String(op ?? '').trim().toUpperCase();
  return up === 'UPDATE' || up === 'CREATE' || up === 'DELETE' ? up : null;
}

/** 幂等键：deviceId:entityType:entityId:nonce（与 Rust make_idempotency_key 同拼法） */
export function makeIdempotencyKey(deviceId: string, entityType: string, entityId: string, nonce: string): string {
  const w = getWasmOffline();
  const d = deviceId ?? '';
  const et = entityType ?? '';
  const ei = entityId ?? '';
  const n = nonce ?? '';
  return w
    ? w.off_make_idempotency_key(String(d), String(et), String(ei), String(n))
    : [d, et, ei, n].join(':');
}

/** 草稿 → LocalIntent（纯函数；id 默认「deviceId-entityType-entityId-nonce」；非法 op 抛错） */
export function toEnqueueIntent(draft: OutboxDraft, generatedId?: string): LocalOutboxIntent {
  if (!Number.isFinite(draft.clientAt)) {
    throw new Error('非法 clientAt');
  }
  const w = getWasmOffline();
  if (w) {
    const r = w.off_to_enqueue_intent_json(JSON.stringify(draft), generatedId);
    if (r === undefined) throw new Error('非法 op：' + draft.op);
    return JSON.parse(r);
  }
  const op = normalizeOp(draft.op);
  if (!op) throw new Error('非法 op：' + draft.op);
  const nonce = draft.nonce ?? String(draft.clientAt);
  const idempotencyKey = makeIdempotencyKey(draft.deviceId, draft.entityType, draft.entityId, nonce);
  const id = generatedId ?? ['it', draft.entityType, draft.entityId, nonce].join('-');
  return {
    id,
    deviceId: draft.deviceId,
    entityType: draft.entityType,
    entityId: draft.entityId,
    op,
    baseVersion: Number.isFinite(draft.baseVersion) ? (draft.baseVersion as number) : null,
    payload: JSON.stringify(draft.payload ?? {}),
    clientAt: draft.clientAt,
    clockOffsetMs: Number.isFinite(draft.clockOffsetMs) ? (draft.clockOffsetMs as number) : 0,
    clockSkewKnown: draft.clockSkewKnown ?? false,
    idempotencyKey,
    status: 'PENDING',
    serverStatus: null,
    errorCode: null,
    attempts: 0,
  };
}

/** 是否跑在 Tauri 桌面壳里 */
export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && !!(window as any).__TAURI__;
}

/** 安全 invoke：非 Tauri 环境返回 null（不抛错） */
export async function tauriInvoke<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T | null> {
  if (!isTauriRuntime()) return null;
  const core = (window as any).__TAURI__.core;
  if (!core || typeof core.invoke !== 'function') return null;
  return (await core.invoke(cmd, args ?? {})) as T;
}

/** 从 /time 采样构造时钟字段（复用 offlineClock 的 ClockSample 语义） */
export function clockFields(sample: { offsetMs: number } | null | undefined): { clockOffsetMs: number; clockSkewKnown: boolean } {
  if (!sample) return { clockOffsetMs: 0, clockSkewKnown: false };
  return { clockOffsetMs: sample.offsetMs, clockSkewKnown: true };
}

/** 服务端回执的 status → 本地状态（与 Rust local_status_for 同语义） */
export function localStatusFor(serverStatus: string | null | undefined): 'SENT' | 'FAILED' {
  const w = getWasmOffline();
  if (w) return w.off_local_status_for(String(serverStatus ?? '')) as 'SENT' | 'FAILED';
  return serverStatus === 'APPLIED' || serverStatus === 'CONFLICT' ? 'SENT' : 'FAILED';
}

/** 待发排序（与 Rust order_pending 同语义）：clientAt 升序，同刻 id 升序 */
export function orderPending<T extends { clientAt: number; id: string; status: string }>(list: T[]): T[] {
  const w = getWasmOffline();
  if (w) return JSON.parse(w.off_order_pending_json(JSON.stringify(list)));
  return list
    .filter((i) => i.status === 'PENDING')
    .sort((a, b) => a.clientAt - b.clientAt || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
}

/** 回执 → 回写本地（调 Rust outbox_mark_result） */
export async function markOutboxResult(id: string, serverStatus: string, errorCode: string | null, attempts: number): Promise<void> {
  await tauriInvoke('outbox_mark_result', { id, serverStatus, errorCode, attempts });
}

/** 发送失败 → attempts+1（调 Rust outbox_mark_failed） */
export async function markOutboxFailed(id: string, errorCode: string): Promise<void> {
  await tauriInvoke('outbox_mark_failed', { id, errorCode });
}

export type { ServerTimeInfo };

/** 本地 outbox 条目 → 服务端 IntentInput 形状（payload JSON 串解回对象，clientAt 毫秒） */
export interface WireIntent {
  id: string;
  deviceId: string;
  entityType: string;
  entityId: string;
  op: 'UPDATE' | 'CREATE' | 'DELETE';
  baseVersion: number | null;
  payload: Record<string, unknown>;
  clientAt: number;
  clockOffsetMs: number;
  clockSkewKnown: boolean;
  idempotencyKey: string;
}

export function toWireIntent(local: LocalOutboxIntent): WireIntent {
  const w = getWasmOffline();
  if (w) {
    const r = w.off_to_wire_intent_json(JSON.stringify(local));
    if (r !== undefined) return JSON.parse(r);
  }
  let payload: Record<string, unknown> = {};
  try {
    payload = JSON.parse(local.payload || '{}');
  } catch {
    payload = {};
  }
  return {
    id: local.id,
    deviceId: local.deviceId,
    entityType: local.entityType,
    entityId: local.entityId,
    op: local.op as WireIntent['op'],
    baseVersion: local.baseVersion ?? null,
    payload,
    clientAt: local.clientAt,
    clockOffsetMs: local.clockOffsetMs,
    clockSkewKnown: local.clockSkewKnown,
    idempotencyKey: local.idempotencyKey,
  };
}

/** 回执按 idempotencyKey 对回本地条目：返回 [local, result|null][] */
export function matchResults<T extends { idempotencyKey: string }>(
  locals: LocalOutboxIntent[],
  results: T[],
): Array<[LocalOutboxIntent, T | null]> {
  const byKey = new Map(results.map((r) => [r.idempotencyKey, r]));
  return locals.map((l) => [l, byKey.get(l.idempotencyKey) ?? null]);
}
