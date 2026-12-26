/* tslint:disable */
/* eslint-disable */

/**
 * 租约是否有效（未过期）。
 */
export function off_claim_alive(expires_at_ms: number, now_ms: number): boolean;

/**
 * 心跳续期：新的到期时刻 = now + ttl（ttl 至少 1 分钟，防 0/负）。
 */
export function off_claim_renew_expires_at(now_ms: number, ttl_ms: number): number;

/**
 * 占位锁判定：同一 (entityType, entityId) 只能有一个人持有。
 *
 * - `holder_user_id`: 当前锁的持有者（空 → 视为无锁）
 * - `expires_at_ms`: 锁到期时刻（<=0 → 视为已过期）
 * - `now_ms`: 现在
 * - `user_id`: 请求者
 *
 * 规则：无锁 / 过期 → CLAIM_FREE；自己持有 → CLAIM_OWNED；他人持有且未过期 → CLAIM_HELD。
 */
export function off_claim_state(holder_user_id: string, expires_at_ms: number, now_ms: number, user_id: string): number;

/**
 * 客户端校准后的「服务器时间」≈ 本地时刻 + offset。
 */
export function off_clock_adjusted_now(local_now_ms: number, offset_ms: number): number;

/**
 * 同设备 `clientAt` 单调性：新提交不得早于该设备已见的最大 `clientAt`。
 * 回退 → false（可疑，记 flag）。
 */
export function off_clock_monotonic(last_ms: number, now_ms: number): boolean;

/**
 * 计算校准偏移：serverNow − localNow。
 */
export function off_clock_offset(server_now_ms: number, local_now_ms: number): number;

/**
 * 时钟偏差是否「可疑」：`|(client_at − offset) − received_at| > tolerance`。
 *
 * - `client_at_ms`: 客户端提交时记的本地时钟
 * - `offset_ms`: 客户端校准偏移（serverNow − localNow）
 * - `received_at_ms`: 服务器收到该 intent 的时刻
 * - `tolerance_ms`: 容忍值（<=0 用默认 CLOCK_TOLERANCE_MS）
 *
 * 可疑 → 冲突**强制人工**（不自动裁决），但**不拒收**（拒了用户会卡死）。
 */
export function off_clock_suspicious(client_at_ms: number, offset_ms: number, received_at_ms: number, tolerance_ms: number): boolean;

/**
 * 幂等键是否已 APPLIED → 重复提交直接返回原结果（不重复写）。
 */
export function off_is_idempotent_hit(existing_status: string): boolean;

/**
 * 判定一条 UPDATE/DELETE 的 `baseVersion` 是否仍与服务器一致。
 *
 * - `server_version`: 服务器当前行 version；`None` = 该行不存在（或 version 字段缺失）
 * - `base_version`: 客户端离线时读到的 version；`None` = 没带（无效）
 * - `exists`: 该行是否还在（false → 已被删 → NOT_FOUND）
 *
 * 规则（整行冲突）：`server_version == base_version` → OK；否则 VERSION_CONFLICT。
 */
export function off_judge(server_version: number | null | undefined, base_version: number | null | undefined, exists: boolean): number;

/**
 * 同上，但用于 CREATE：只要「没有同 id 的行」就算 OK（不走 version）。
 */
export function off_judge_create(exists: boolean): number;

/**
 * 解决冲突时「以最后一次为准」→ 取链上最大 round 的那一条。
 * 返回 index（入参序列里的下标）；空 → -1。
 */
export function off_last_round_index(rounds: Int32Array | number[]): number;

/**
 * 服务端回执状态 → 本地 outbox 状态：`APPLIED` / `CONFLICT` → `SENT`，其余 → `FAILED`。
 */
export function off_local_status_for(server_status: string): string;

/**
 * 幂等键：`deviceId:entityType:entityId:nonce`。
 */
export function off_make_idempotency_key(device_id: string, entity_type: string, entity_id: string, nonce: string): string;

/**
 * 冲突链下一轮 = 当前最大 round + 1（起初无冲突时 round=1）。
 */
export function off_next_round(current_max_round: number): number;

/**
 * 规范化 op：只认 UPDATE / CREATE / DELETE → 大写，否则 `None`。
 */
export function off_normalize_op(op: string): string | undefined;

/**
 * 采样偏差是否超过容忍值（None 时使用 CLOCK_TOLERANCE_MS）。
 */
export function off_offset_looks_suspicious(offset_ms: number, tolerance_ms?: number | null): boolean;

/**
 * 过滤 `PENDING` 并按 `clientAt` 升序、同刻 `id` 升序排列（保留输入对象上的全部字段，兼容最小 `{id, clientAt, status}` 泛型）。
 */
export function off_order_pending_json(list_json: string): string;

/**
 * 按**客户端时钟** `clientAt` 判默认选边：更晚的一方胜。
 * 相同（或任一缺失）→ PICK_MANUAL（分不出，强制人工）。
 *
 * 注：调用方应先过 `off_clock_suspicious`，可疑时不调用本函数（直接人工）。
 */
export function off_pick_default(mine_client_at_ms: number, theirs_client_at_ms: number): number;

/**
 * 草稿 JSON → `LocalOutboxIntent` JSON；非法 `op` 返回 `None`。
 */
export function off_to_enqueue_intent_json(draft_json: string, generated_id?: string | null): string | undefined;

/**
 * `LocalOutboxIntent` JSON → `WireIntent` JSON（解析 `payload` 字符串为对象）。
 */
export function off_to_wire_intent_json(local_json: string): string | undefined;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly off_claim_alive: (a: number, b: number) => number;
    readonly off_claim_renew_expires_at: (a: number, b: number) => number;
    readonly off_claim_state: (a: number, b: number, c: number, d: number, e: number, f: number) => number;
    readonly off_clock_adjusted_now: (a: number, b: number) => number;
    readonly off_clock_monotonic: (a: number, b: number) => number;
    readonly off_clock_offset: (a: number, b: number) => number;
    readonly off_clock_suspicious: (a: number, b: number, c: number, d: number) => number;
    readonly off_is_idempotent_hit: (a: number, b: number) => number;
    readonly off_judge: (a: number, b: number, c: number, d: number, e: number) => number;
    readonly off_judge_create: (a: number) => number;
    readonly off_last_round_index: (a: number, b: number) => number;
    readonly off_local_status_for: (a: number, b: number) => [number, number];
    readonly off_make_idempotency_key: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number];
    readonly off_next_round: (a: number) => number;
    readonly off_normalize_op: (a: number, b: number) => [number, number];
    readonly off_offset_looks_suspicious: (a: number, b: number, c: number) => number;
    readonly off_order_pending_json: (a: number, b: number) => [number, number];
    readonly off_pick_default: (a: number, b: number) => number;
    readonly off_to_enqueue_intent_json: (a: number, b: number, c: number, d: number) => [number, number];
    readonly off_to_wire_intent_json: (a: number, b: number) => [number, number];
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
