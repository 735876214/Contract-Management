/**
 * 离线同步 P4 —— 客户端时钟校准工具（纯函数 + 一次 /time 采样）。
 *
 * 口径（docs/offline-sync-rust-plan.md §3「时钟」）：
 * - 客户端用 `GET /api/time` 的 serverNow 算 `clockOffset = serverNow − localNow`；
 * - 提交 intent 时带 `clientAt`（本地时钟）、`clockOffsetMs`、`clockSkewKnown=true`；
 * - 服务器判 |(clientAt − offset) − receivedAt| > 5min → clockSuspicious（标红，强制人工，不拒收）。
 *
 * 这里只做「校准 + 取值」；判定在服务端（common/offline/offline-engine.ts 的 clockSuspicious）。
 */
import { offlineApi } from '@/api/modules';
import type { ServerTimeInfo } from '@/api/types/offline';
import { getWasmOffline } from './offlineWasm';

/** 与后端 CLOCK_TOLERANCE_MS 同值：5 分钟 */
export const CLOCK_TOLERANCE_MS = 300_000;

/** 本地缓存键：上次校准得到的时钟偏移（ms） */
export const CLOCK_OFFSET_STORAGE_KEY = 'cms_clock_offset';

export interface ClockSample {
  /** serverNow − localNow（ms）；客户端时间 + offset = 服务器时间 */
  offsetMs: number;
  /** 采样时的本地时刻（ms） */
  sampledAt: number;
  /** 采样时的服务器时间（ms） */
  serverNow: number;
  /** 服务器时区（如有） */
  timeZone?: string;
}

/** 纯函数：clockOffset = serverNow − localNow（与 Rust off_clock_offset 同义） */
export function computeClockOffset(serverNowMs: number, localNowMs: number): number {
  const w = getWasmOffline();
  return w ? w.off_clock_offset(serverNowMs, localNowMs) : serverNowMs - localNowMs;
}

/** 客户端校准后的「服务器时间」≈ 本地时刻 + offset */
export function adjustedNow(localNowMs: number, offsetMs: number): number {
  const w = getWasmOffline();
  return w ? w.off_clock_adjusted_now(localNowMs, offsetMs) : localNowMs + offsetMs;
}

/** 采样偏差是否超过容忍值（本地未校准的粗判；服务端才是权威） */
export function offsetLooksSuspicious(offsetMs: number, toleranceMs = CLOCK_TOLERANCE_MS): boolean {
  const w = getWasmOffline();
  return w ? w.off_offset_looks_suspicious(offsetMs, toleranceMs) : Math.abs(offsetMs) > toleranceMs;
}

/** 用 /time 返回值 + 本地时刻组装一份采样 */
export function sampleFromServerTime(info: ServerTimeInfo, localNowMs: number): ClockSample {
  return {
    offsetMs: computeClockOffset(info.serverNow, localNowMs),
    sampledAt: localNowMs,
    serverNow: info.serverNow,
    timeZone: info.timeZone,
  };
}

/** 从 localStorage 读上次校准偏移（没有 → null） */
export function readStoredClockOffset(): number | null {
  try {
    const raw = localStorage.getItem(CLOCK_OFFSET_STORAGE_KEY);
    if (raw === null) return null;
    const n = Number(raw);
    return Number.isFinite(n) ? n : null;
  } catch {
    return null;
  }
}

/** 调 /api/time 采样并写入 localStorage；返回采样（失败时静默返回 null，不阻断业务） */
export async function calibrateClientClock(localNowMs: number = Date.now()): Promise<ClockSample | null> {
  try {
    const info = await offlineApi.serverTime();
    if (!info || typeof info.serverNow !== 'number') return null;
    const sample = sampleFromServerTime(info, localNowMs);
    try {
      localStorage.setItem(CLOCK_OFFSET_STORAGE_KEY, String(sample.offsetMs));
    } catch {
      /* 忽略存储失败 */
    }
    return sample;
  } catch {
    return null;
  }
}
