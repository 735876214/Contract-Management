/**
 * 离线同步 P5 —— 桌面端 outbox → POST /api/offline/intents 的同步串联。
 *
 * 仅在 Tauri 桌面壳里生效（isTauriRuntime() 为 false 时静默返回 null）。
 *
 * 流程（口径 docs/offline-sync-rust-plan.md §3）：
 * 1. invoke outbox_pending 取待发（Rust 已按 clientAt 升序）；
 * 2. 批量 POST /api/offline/intents（offlineApi.applyIntents；每条的 idempotencyKey 就是本地那一条的）；
 * 3. 回执 results[i] 按 idempotencyKey 对回 → invoke outbox_mark_result（APPLIED/CONFLICT → SENT，其余 → FAILED）；
 * 4. 网络失败（请求抛错）→ 对每条 invoke outbox_mark_failed（attempts+1，仍是 PENDING 可重试）；
 * 5. 返回本次同步的计数（待发/已发/失败）；
 *
 * 纯函数（可单测）：
 * - toWireIntent(local)：LocalOutboxIntent → IntentInput（payload JSON 串 → 对象；clientAt 毫秒）
 * - matchResults(local[], results[])：按 idempotencyKey 对回
 */
import { offlineApi } from '@/api/modules';
import type { IntentResult } from '@/api/types/offline';
import { isTauriRuntime, tauriInvoke, toWireIntent, matchResults, type LocalOutboxIntent } from './offlineOutbox';

export interface SyncOutboxResult {
  /** 本次送的待发条数 */
  sent: number;
  /** 其中成功（APPLIED/CONFLICT） */
  ok: number;
  /** 失败（REJECTED/SUPERSEDED/未匹配到回执） */
  failed: number;
}

let inflightSync: Promise<SyncOutboxResult | null> | null = null;

/**
 * 执行一次 outbox 同步（只在 Tauri 内；并发调用复用同一次同步）。
 * @returns 同步计数；非 Tauri 环境返回 null（不报错）
 */
export async function syncOutbox(): Promise<SyncOutboxResult | null> {
  if (inflightSync) return inflightSync;
  inflightSync = runSyncOutbox().finally(() => {
    inflightSync = null;
  });
  return inflightSync;
}

async function runSyncOutbox(): Promise<SyncOutboxResult | null> {
  if (!isTauriRuntime()) return null;
  const pending = (await tauriInvoke<LocalOutboxIntent[]>('outbox_pending')) ?? [];
  if (pending.length === 0) return { sent: 0, ok: 0, failed: 0 };

  let results: IntentResult[] = [];
  try {
    const res = await offlineApi.applyIntents(pending.map(toWireIntent));
    results = res?.results ?? [];
  } catch {
    // 网络/HTTP 失败 → 每条 attempts+1，仍待发
    for (const l of pending) {
      await tauriInvoke('outbox_mark_failed', { id: l.id, errorCode: 'NETWORK' });
    }
    return { sent: pending.length, ok: 0, failed: pending.length };
  }

  let ok = 0;
  let failed = 0;
  for (const [l, r] of matchResults(pending, results)) {
    if (!r) {
      await tauriInvoke('outbox_mark_failed', { id: l.id, errorCode: 'NO_RECEIPT' });
      failed += 1;
      continue;
    }
    await tauriInvoke('outbox_mark_result', {
      id: l.id,
      serverStatus: r.status,
      errorCode: r.errorCode ?? null,
      attempts: l.attempts + 1,
    });
    if (r.status === 'APPLIED' || r.status === 'CONFLICT') ok += 1;
    else failed += 1;
  }
  return { sent: pending.length, ok, failed };
}
