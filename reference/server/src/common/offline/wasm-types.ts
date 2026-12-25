/**
 * cms-offline wasm（`wasm-pack --target nodejs` 产物）的最小类型声明。
 * 与 `packages/calc/wasm/offline-node/cms_offline.d.ts` 保持一致。
 * 边界：时间一律 ms 的 number（f64，2^53 内精确）。
 */

export interface OfflineWasm {
  off_judge(server_version: number | null | undefined, base_version: number | null | undefined, exists: boolean): number;
  off_judge_create(exists: boolean): number;
  off_pick_default(mine_client_at_ms: number, theirs_client_at_ms: number): number;
  off_clock_suspicious(client_at_ms: number, offset_ms: number, received_at_ms: number, tolerance_ms: number): boolean;
  off_clock_monotonic(last_ms: number, now_ms: number): boolean;
  off_clock_offset(server_now_ms: number, local_now_ms: number): number;
  off_next_round(current_max_round: number): number;
  off_last_round_index(rounds: Int32Array | number[]): number;
  off_is_idempotent_hit(existing_status: string): boolean;
  off_claim_state(holder_user_id: string, expires_at_ms: number, now_ms: number, user_id: string): number;
  off_claim_alive(expires_at_ms: number, now_ms: number): boolean;
  off_claim_renew_expires_at(now_ms: number, ttl_ms: number): number;
}
