/**
 * 离线冲突判定引擎开关层：`CMS_OFFLINE_ENGINE=ts|wasm`。
 *
 * - `ts`（默认）：下面的 TS 实现（与 Rust 逐条等价，单一语义；
 *   `server/test/offlineKernel.spec.mts` 锁 ts ↔ wasm 逐例相等）。
 * - `wasm`：加载 `packages/calc/wasm/offline-node/cms_offline.js`（Rust `rust/cms-offline`），
 *   同签名转发；**加载失败自动回退 ts**（打 warn），保证 wasm 起不来也不影响业务。
 *
 * 口径（见 docs/offline-sync-rust-plan.md）：
 * - 冲突粒度 = **整行**：`serverVersion === baseVersion` 才算无冲突；
 * - 默认选边 = **客户端时钟 clientAt 更晚的一方**（「按客户端时钟判先后」）；
 * - 时钟可疑（偏差过大）/ 时间相同 → 强制人工；
 * - 同设备 clientAt 不得回退（单调性）。
 */
import { loadWasmNodeModule } from '../calc/wasm-load.ts';
import type { OfflineWasm } from './wasm-types.ts';

type Engine = 'ts' | 'wasm';

let _engine: Engine = process.env.CMS_OFFLINE_ENGINE === 'wasm' ? 'wasm' : 'ts';
let _wasm: OfflineWasm | null = null;
let _wasmReady = false;

function tryLoadWasm(): void {
  if (_wasmReady) return;
  _wasmReady = true;
  if (_engine !== 'wasm') return;
  try {
    _wasm = loadWasmNodeModule('wasm/offline-node/cms_offline.js') as OfflineWasm;
  } catch (e) {
    console.warn('[offline-engine] WASM 加载失败，回退 ts 引擎：' + (e as Error).message);
    _engine = 'ts';
    _wasm = null;
  }
}

tryLoadWasm();

/** 当前实际生效的引擎 */
export function activeOfflineEngine(): Engine {
  return _engine;
}

/** 供测试：强制重置引擎并重新加载 */
export function __resetOfflineEngine(engine: Engine): void {
  _engine = engine;
  _wasmReady = false;
  _wasm = null;
  tryLoadWasm();
}

// ---------- 常量（与 rust/cms-offline/src/lib.rs 同值） ----------

export const JUDGE_OK = 0;
export const JUDGE_VERSION_CONFLICT = 1;
export const JUDGE_NOT_FOUND = 2;
export const JUDGE_INVALID = 3;

export const PICK_MANUAL = -1;
export const PICK_MINE = 1;
export const PICK_THEIRS = 2;

export const CLOCK_TOLERANCE_MS = 300_000;

// ---------- ts 实现（wasm 的同语义参考实现） ----------

function tsJudge(serverVersion: number | null | undefined, baseVersion: number | null | undefined, exists: boolean): number {
  if (!exists) return JUDGE_NOT_FOUND;
  const b = baseVersion;
  if (b === null || b === undefined || !Number.isInteger(b) || b < 0) return JUDGE_INVALID;
  const s = serverVersion;
  if (s === null || s === undefined || !Number.isInteger(s) || s < 0) return JUDGE_INVALID;
  return s === b ? JUDGE_OK : JUDGE_VERSION_CONFLICT;
}

function tsPickDefault(mine: number, theirs: number): number {
  return mine > theirs ? PICK_MINE : mine < theirs ? PICK_THEIRS : PICK_MANUAL;
}

function tsClockSuspicious(clientAt: number, offset: number, receivedAt: number, tolerance: number): boolean {
  const tol = tolerance > 0 ? tolerance : CLOCK_TOLERANCE_MS;
  return Math.abs(clientAt - offset - receivedAt) > tol;
}

// ---------- 对外导出（按开关转发） ----------

export function judge(serverVersion: number | null | undefined, baseVersion: number | null | undefined, exists: boolean): number {
  return _engine === 'wasm' ? _wasm!.off_judge(serverVersion ?? null, baseVersion ?? null, exists) : tsJudge(serverVersion, baseVersion, exists);
}

export function judgeCreate(exists: boolean): number {
  return _engine === 'wasm' ? _wasm!.off_judge_create(exists) : exists ? JUDGE_VERSION_CONFLICT : JUDGE_OK;
}

export function pickDefault(mineClientAtMs: number, theirsClientAtMs: number): number {
  return _engine === 'wasm' ? _wasm!.off_pick_default(mineClientAtMs, theirsClientAtMs) : tsPickDefault(mineClientAtMs, theirsClientAtMs);
}

export function clockSuspicious(clientAt: number, offset: number, receivedAt: number, tolerance = 0): boolean {
  return _engine === 'wasm'
    ? _wasm!.off_clock_suspicious(clientAt, offset, receivedAt, tolerance)
    : tsClockSuspicious(clientAt, offset, receivedAt, tolerance);
}

export function clockMonotonic(lastMs: number, nowMs: number): boolean {
  return _engine === 'wasm' ? _wasm!.off_clock_monotonic(lastMs, nowMs) : nowMs >= lastMs;
}

export function clockOffset(serverNowMs: number, localNowMs: number): number {
  return _engine === 'wasm' ? _wasm!.off_clock_offset(serverNowMs, localNowMs) : serverNowMs - localNowMs;
}

export function nextRound(currentMaxRound: number): number {
  return _engine === 'wasm' ? _wasm!.off_next_round(currentMaxRound) : currentMaxRound < 0 ? 1 : currentMaxRound + 1;
}

export function lastRoundIndex(rounds: number[]): number {
  if (rounds.length === 0) return -1;
  return _engine === 'wasm' ? _wasm!.off_last_round_index(rounds) : (() => {
    let best = 0;
    for (let i = 1; i < rounds.length; i++) if (rounds[i] > rounds[best]) best = i;
    return best;
  })();
}

export function isIdempotentHit(existingStatus: string): boolean {
  return _engine === 'wasm' ? _wasm!.off_is_idempotent_hit(existingStatus) : existingStatus === 'APPLIED';
}
// ---------- claim：编辑占位锁（EditClaim 租约） ----------

export const CLAIM_FREE = 0;
export const CLAIM_OWNED = 1;
export const CLAIM_HELD = 2;

function tsClaimState(holderUserId: string, expiresAtMs: number, nowMs: number, userId: string): number {
  if (!holderUserId || expiresAtMs <= 0 || expiresAtMs <= nowMs) return CLAIM_FREE;
  return holderUserId === userId ? CLAIM_OWNED : CLAIM_HELD;
}

export function claimState(holderUserId: string, expiresAtMs: number, nowMs: number, userId: string): number {
  return _engine === 'wasm'
    ? _wasm!.off_claim_state(holderUserId ?? '', expiresAtMs, nowMs, userId ?? '')
    : tsClaimState(holderUserId ?? '', expiresAtMs, nowMs, userId ?? '');
}

export function claimAlive(expiresAtMs: number, nowMs: number): boolean {
  return _engine === 'wasm' ? _wasm!.off_claim_alive(expiresAtMs, nowMs) : expiresAtMs > 0 && expiresAtMs > nowMs;
}

export function claimRenewExpiresAt(nowMs: number, ttlMs: number): number {
  return _engine === 'wasm'
    ? _wasm!.off_claim_renew_expires_at(nowMs, ttlMs)
    : nowMs + (ttlMs > 60_000 ? ttlMs : 60_000);
}

