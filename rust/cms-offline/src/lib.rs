//! CMS 离线同步**冲突判定内核**（纯函数，零 IO）→ WASM。
//!
//! 上一轮定调（见 docs/offline-sync-rust-plan.md）：
//! - 冲突粒度 = **整行**；`baseVersion === server.version` 才算无冲突；
//! - 默认选边 = **客户端时钟 clientAt 更晚的一方**（「按客户端时钟判先后」）；
//! - 客户端时钟要**校准 + 校验**：偏差过大 / 回退 → 标「可疑」，强制人工；
//! - 同设备 clientAt 不得回退（单调性）；
//! - 同一时刻（分不出）→ 强制人工（返回 -1）。
//!
//! 边界约定：
//! - 时间一律用 **毫秒时间戳** f64（JS 侧 `Date.now()` 直接传；毫秒级在 2^53 内精确）；
//! - 枚举用 i32 常量：见下方 `pub const`；
//! - 纯函数、无 panics（入参非法走保守分支）。
//!
//! 调用方：server 侧 `server/src/common/offline/offline-engine.ts`（开关 `CMS_OFFLINE_ENGINE=ts|wasm`）。

use wasm_bindgen::prelude::*;

// ---------- judge：版本判定 ----------

/** 无冲突，可直接 APPLY */
pub const JUDGE_OK: i32 = 0;
/** 版本冲突（server.version ≠ baseVersion）→ 走 ConflictChain */
pub const JUDGE_VERSION_CONFLICT: i32 = 1;
/** 记录不存在（已被删）→ CONCURRENT_DELETE 冲突 */
pub const JUDGE_NOT_FOUND: i32 = 2;
/** 非法入参（baseVersion 缺失/非正）→ 视为冲突（保守） */
pub const JUDGE_INVALID: i32 = 3;

/// 判定一条 UPDATE/DELETE 的 `baseVersion` 是否仍与服务器一致。
///
/// - `server_version`: 服务器当前行 version；`None` = 该行不存在（或 version 字段缺失）
/// - `base_version`: 客户端离线时读到的 version；`None` = 没带（无效）
/// - `exists`: 该行是否还在（false → 已被删 → NOT_FOUND）
///
/// 规则（整行冲突）：`server_version == base_version` → OK；否则 VERSION_CONFLICT。
#[wasm_bindgen]
pub fn off_judge(server_version: Option<f64>, base_version: Option<f64>, exists: bool) -> i32 {
    if !exists {
        return JUDGE_NOT_FOUND;
    }
    // f64 入参（wasm-bindgen 的 i32 会截断 1.5 → 1）；这里做 is_integer 校验与 TS 侧一致
    let b = match base_version {
        Some(v) if v.is_finite() && v >= 0.0 && v.fract() == 0.0 => v as i64,
        _ => return JUDGE_INVALID,
    };
    let s = match server_version {
        Some(v) if v.is_finite() && v >= 0.0 && v.fract() == 0.0 => v as i64,
        _ => return JUDGE_INVALID,
    };
    if s == b { JUDGE_OK } else { JUDGE_VERSION_CONFLICT }
}

/// 同上，但用于 CREATE：只要「没有同 id 的行」就算 OK（不走 version）。
#[wasm_bindgen]
pub fn off_judge_create(exists: bool) -> i32 {
    if exists { JUDGE_VERSION_CONFLICT } else { JUDGE_OK }
}

// ---------- pick：默认选边（客户端时钟更晚者为胜） ----------

/// 无法判定（同一时刻 / 时钟可疑）→ 强制人工
pub const PICK_MANUAL: i32 = -1;
/// 我方（mine）胜
pub const PICK_MINE: i32 = 1;
/// 对方 / 服务器胜
pub const PICK_THEIRS: i32 = 2;

/// 按**客户端时钟** `clientAt` 判默认选边：更晚的一方胜。
/// 相同（或任一缺失）→ PICK_MANUAL（分不出，强制人工）。
///
/// 注：调用方应先过 `off_clock_suspicious`，可疑时不调用本函数（直接人工）。
#[wasm_bindgen]
pub fn off_pick_default(mine_client_at_ms: f64, theirs_client_at_ms: f64) -> i32 {
    if mine_client_at_ms > theirs_client_at_ms {
        PICK_MINE
    } else if mine_client_at_ms < theirs_client_at_ms {
        PICK_THEIRS
    } else {
        PICK_MANUAL
    }
}

// ---------- clock：客户端时钟校验 ----------

/// 服务器容忍值：5 分钟（300_000 ms）
pub const CLOCK_TOLERANCE_MS: f64 = 300_000.0;

/// 时钟偏差是否「可疑」：`|(client_at − offset) − received_at| > tolerance`。
///
/// - `client_at_ms`: 客户端提交时记的本地时钟
/// - `offset_ms`: 客户端校准偏移（serverNow − localNow）
/// - `received_at_ms`: 服务器收到该 intent 的时刻
/// - `tolerance_ms`: 容忍值（<=0 用默认 CLOCK_TOLERANCE_MS）
///
/// 可疑 → 冲突**强制人工**（不自动裁决），但**不拒收**（拒了用户会卡死）。
#[wasm_bindgen]
pub fn off_clock_suspicious(
    client_at_ms: f64,
    offset_ms: f64,
    received_at_ms: f64,
    tolerance_ms: f64,
) -> bool {
    let tol = if tolerance_ms > 0.0 { tolerance_ms } else { CLOCK_TOLERANCE_MS };
    let adjusted = client_at_ms - offset_ms;
    let diff = (adjusted - received_at_ms).abs();
    diff > tol
}

/// 同设备 `clientAt` 单调性：新提交不得早于该设备已见的最大 `clientAt`。
/// 回退 → false（可疑，记 flag）。
#[wasm_bindgen]
pub fn off_clock_monotonic(last_ms: f64, now_ms: f64) -> bool {
    now_ms >= last_ms
}

/// 计算校准偏移：serverNow − localNow。
#[wasm_bindgen]
pub fn off_clock_offset(server_now_ms: f64, local_now_ms: f64) -> f64 {
    server_now_ms - local_now_ms
}

// ---------- conflict chain：冲突链轮次 ----------

/// 冲突链下一轮 = 当前最大 round + 1（起初无冲突时 round=1）。
#[wasm_bindgen]
pub fn off_next_round(current_max_round: i32) -> i32 {
    if current_max_round < 0 { 1 } else { current_max_round + 1 }
}

/// 解决冲突时「以最后一次为准」→ 取链上最大 round 的那一条。
/// 返回 index（入参序列里的下标）；空 → -1。
#[wasm_bindgen]
pub fn off_last_round_index(rounds: &[i32]) -> i32 {
    if rounds.is_empty() { return -1; }
    let mut best = 0usize;
    for (i, r) in rounds.iter().enumerate() {
        if *r > rounds[best] { best = i; }
    }
    best as i32
}

// ---------- 失败时是否可重试（幂等） ----------

/// 幂等键是否已 APPLIED → 重复提交直接返回原结果（不重复写）。
#[wasm_bindgen]
pub fn off_is_idempotent_hit(existing_status: &str) -> bool {
    existing_status == "APPLIED"
}

// ---------- claim：编辑占位锁（EditClaim 租约） ----------

/** 没有占位锁 / 已过期 / 已被释放 → 可认领 */
pub const CLAIM_FREE: i32 = 0;
/** 占位锁仍生效且是本持有者 → 可续期 / 直接使用 */
pub const CLAIM_OWNED: i32 = 1;
/** 占位锁仍生效且是别人持有 → 被占（拒绝认领） */
pub const CLAIM_HELD: i32 = 2;

/// 占位锁判定：同一 (entityType, entityId) 只能有一个人持有。
///
/// - `holder_user_id`: 当前锁的持有者（空 → 视为无锁）
/// - `expires_at_ms`: 锁到期时刻（<=0 → 视为已过期）
/// - `now_ms`: 现在
/// - `user_id`: 请求者
///
/// 规则：无锁 / 过期 → CLAIM_FREE；自己持有 → CLAIM_OWNED；他人持有且未过期 → CLAIM_HELD。
#[wasm_bindgen]
pub fn off_claim_state(holder_user_id: &str, expires_at_ms: f64, now_ms: f64, user_id: &str) -> i32 {
    if holder_user_id.is_empty() || expires_at_ms <= 0.0 || expires_at_ms <= now_ms {
        return CLAIM_FREE;
    }
    if holder_user_id == user_id {
        CLAIM_OWNED
    } else {
        CLAIM_HELD
    }
}

/// 租约是否有效（未过期）。
#[wasm_bindgen]
pub fn off_claim_alive(expires_at_ms: f64, now_ms: f64) -> bool {
    expires_at_ms > 0.0 && expires_at_ms > now_ms
}

/// 心跳续期：新的到期时刻 = now + ttl（ttl 至少 1 分钟，防 0/负）。
#[wasm_bindgen]
pub fn off_claim_renew_expires_at(now_ms: f64, ttl_ms: f64) -> f64 {
    let ttl = if ttl_ms > 60_000.0 { ttl_ms } else { 60_000.0 };
    now_ms + ttl
}
