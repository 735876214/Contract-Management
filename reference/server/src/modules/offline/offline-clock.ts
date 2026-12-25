/**
 * 离线同步 P4 —— 时钟校验的纯函数组装（零 DB）。
 *
 * 口径（docs/offline-sync-rust-plan.md §3「时钟」 + .claude/rules/product-decisions.md）：
 * - 客户端用 `GET /api/time` 的 serverNow 算 `clockOffset = serverNow − localNow`，每条 intent 带
 *   `clientAt / clockOffsetMs / clockSkewKnown`；
 * - 服务器判：`|(clientAt − clockOffsetMs) − receivedAt| > 5min` → 可疑（**不拒收**）；
 * - 同设备 `clientAt` 不得回退（新提交早于该设备已见的最大 clientAt → 可疑）；
 * - 没校准过（clockSkewKnown=false）→ 不能自动裁决，同样按可疑处理（强制人工）。
 *
 * 可疑 → 冲突链的 defaultPick 强制 PICK_MANUAL（标红，不自动选边）。
 * 判定原语在 common/offline/offline-engine.ts（ts↔wasm 等价），这里只做「多条件合并」。
 */
import { clockSuspicious, pickDefault, PICK_MANUAL } from '../../common/offline/offline-engine.ts';

export type ClockReason = 'SKEW' | 'REGRESSED' | 'UNCALIBRATED';

export interface ClockVerdict {
  suspicious: boolean;
  reasons: ClockReason[];
}

export interface ClockInput {
  clientAtMs: number;
  offsetMs: number;
  receivedAtMs: number;
  /** 客户端声称已校准过（intent.clockSkewKnown）；false/undefined → 不可自动裁决 */
  skewKnown?: boolean;
  /** 同设备此前见过的最大 clientAt（ms）；null → 没有历史可比 */
  prevMaxClientAtMs?: number | null;
  /** <=0 用引擎默认 CLOCK_TOLERANCE_MS */
  toleranceMs?: number;
}

export function judgeClock(input: ClockInput): ClockVerdict {
  const reasons: ClockReason[] = [];
  if (clockSuspicious(input.clientAtMs, input.offsetMs, input.receivedAtMs, input.toleranceMs ?? 0)) reasons.push('SKEW');
  if (input.prevMaxClientAtMs !== null && input.prevMaxClientAtMs !== undefined && input.clientAtMs < input.prevMaxClientAtMs) reasons.push('REGRESSED');
  if (input.skewKnown !== true) reasons.push('UNCALIBRATED');
  return { suspicious: reasons.length > 0, reasons };
}

/**
 * 冲突详情默认推荐：可疑 → 强制人工（PICK_MANUAL，-1）；否则按客户端时钟更晚者胜。
 */
export function effectiveDefaultPick(suspicious: boolean, mineClientAtMs: number, theirsClientAtMs: number): number {
  if (suspicious) return PICK_MANUAL;
  return pickDefault(mineClientAtMs, theirsClientAtMs);
}

