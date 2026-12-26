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

use serde::{Deserialize, Serialize};
use serde_json::Value;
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
        Some(v) if v.is_finite() && v >= 0.0 && v <= 9_007_199_254_740_991.0 && v.fract() == 0.0 => v as i64,
        _ => return JUDGE_INVALID,
    };
    let s = match server_version {
        Some(v) if v.is_finite() && v >= 0.0 && v <= 9_007_199_254_740_991.0 && v.fract() == 0.0 => v as i64,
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
    if !mine_client_at_ms.is_finite() || !theirs_client_at_ms.is_finite() {
        return PICK_MANUAL;
    }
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
    if !client_at_ms.is_finite() || !offset_ms.is_finite() || !received_at_ms.is_finite() {
        return true;
    }
    let tol = if tolerance_ms.is_finite() && tolerance_ms > 0.0 {
        tolerance_ms
    } else {
        CLOCK_TOLERANCE_MS
    };
    let adjusted = client_at_ms + offset_ms;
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
    if current_max_round < 0 { 1 } else { current_max_round.saturating_add(1) }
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
    if holder_user_id.is_empty()
        || !expires_at_ms.is_finite()
        || !now_ms.is_finite()
        || expires_at_ms <= 0.0
        || expires_at_ms <= now_ms
    {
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
    let ttl = if ttl_ms.is_finite() && ttl_ms > 60_000.0 { ttl_ms } else { 60_000.0 };
    now_ms + ttl
}

// ---------- client clock & outbox helpers（对齐 web/src/utils/offlineClock.ts & offlineOutbox.ts） ----------

/// 客户端校准后的「服务器时间」≈ 本地时刻 + offset。
#[wasm_bindgen]
pub fn off_clock_adjusted_now(local_now_ms: f64, offset_ms: f64) -> f64 {
    local_now_ms + offset_ms
}

/// 采样偏差是否超过容忍值（None 时使用 CLOCK_TOLERANCE_MS）。
#[wasm_bindgen]
pub fn off_offset_looks_suspicious(offset_ms: f64, tolerance_ms: Option<f64>) -> bool {
    let tol = tolerance_ms.unwrap_or(CLOCK_TOLERANCE_MS);
    if tol.is_nan() || offset_ms.is_nan() {
        return false;
    }
    offset_ms.abs() > tol
}

/// 规范化 op：只认 UPDATE / CREATE / DELETE → 大写，否则 `None`。
#[wasm_bindgen]
pub fn off_normalize_op(op: &str) -> Option<String> {
    let up = op.trim().to_ascii_uppercase();
    match up.as_str() {
        "UPDATE" | "CREATE" | "DELETE" => Some(up),
        _ => None,
    }
}

/// 幂等键：`deviceId:entityType:entityId:nonce`。
#[wasm_bindgen]
pub fn off_make_idempotency_key(
    device_id: &str,
    entity_type: &str,
    entity_id: &str,
    nonce: &str,
) -> String {
    format!("{device_id}:{entity_type}:{entity_id}:{nonce}")
}

/// 服务端回执状态 → 本地 outbox 状态：`APPLIED` / `CONFLICT` → `SENT`，其余 → `FAILED`。
#[wasm_bindgen]
pub fn off_local_status_for(server_status: &str) -> String {
    if server_status == "APPLIED" || server_status == "CONFLICT" {
        "SENT".to_string()
    } else {
        "FAILED".to_string()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OutboxDraftInput {
    device_id: String,
    entity_type: String,
    entity_id: String,
    op: String,
    #[serde(default)]
    base_version: Option<f64>,
    #[serde(default)]
    payload: Option<Value>,
    client_at: f64,
    #[serde(default)]
    clock_offset_ms: Option<f64>,
    #[serde(default)]
    clock_skew_known: Option<bool>,
    #[serde(default)]
    nonce: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalOutboxIntentDto {
    pub id: String,
    pub device_id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub op: String,
    pub base_version: Option<f64>,
    pub payload: String,
    pub client_at: f64,
    pub clock_offset_ms: f64,
    pub clock_skew_known: bool,
    pub idempotency_key: String,
    pub status: String,
    pub server_status: Option<String>,
    pub error_code: Option<String>,
    pub attempts: i32,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct WireIntentDto {
    id: String,
    device_id: String,
    entity_type: String,
    entity_id: String,
    op: String,
    base_version: Option<f64>,
    payload: Value,
    client_at: f64,
    clock_offset_ms: f64,
    clock_skew_known: bool,
    idempotency_key: String,
}

/// 草稿 JSON → `LocalOutboxIntent` JSON；非法 `op` 返回 `None`。
#[wasm_bindgen]
pub fn off_to_enqueue_intent_json(
    draft_json: &str,
    generated_id: Option<String>,
) -> Option<String> {
    let draft: OutboxDraftInput = serde_json::from_str(draft_json).ok()?;
    if !draft.client_at.is_finite() {
        return None;
    }
    let op = off_normalize_op(&draft.op)?;
    let nonce = draft
        .nonce
        .unwrap_or_else(|| draft.client_at.to_string());
    let idempotency_key = off_make_idempotency_key(
        &draft.device_id,
        &draft.entity_type,
        &draft.entity_id,
        &nonce,
    );
    let id = generated_id.unwrap_or_else(|| {
        format!("it-{}-{}-{nonce}", draft.entity_type, draft.entity_id)
    });
    let payload_val = draft.payload.unwrap_or_else(|| serde_json::json!({}));
    let payload = serde_json::to_string(&payload_val).unwrap_or_else(|_| "{}".to_string());
    let intent = LocalOutboxIntentDto {
        id,
        device_id: draft.device_id,
        entity_type: draft.entity_type,
        entity_id: draft.entity_id,
        op,
        base_version: draft.base_version.filter(|v| v.is_finite()),
        payload,
        client_at: draft.client_at,
        clock_offset_ms: draft.clock_offset_ms.filter(|v| v.is_finite()).unwrap_or(0.0),
        clock_skew_known: draft.clock_skew_known.unwrap_or(false),
        idempotency_key,
        status: "PENDING".to_string(),
        server_status: None,
        error_code: None,
        attempts: 0,
    };
    serde_json::to_string(&intent).ok()
}

/// 过滤 `PENDING` 并按 `clientAt` 升序、同刻 `id` 升序排列（保留输入对象上的全部字段，兼容最小 `{id, clientAt, status}` 泛型）。
#[wasm_bindgen]
pub fn off_order_pending_json(list_json: &str) -> String {
    let items: Vec<Value> = serde_json::from_str(list_json).unwrap_or_default();
    let mut pending: Vec<Value> = items
        .into_iter()
        .filter(|v| v.get("status").and_then(|s| s.as_str()) == Some("PENDING"))
        .collect();
    pending.sort_by(|a, b| {
        let ca = a.get("clientAt").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let cb = b.get("clientAt").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let ia = a.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let ib = b.get("id").and_then(|v| v.as_str()).unwrap_or("");
        ca.total_cmp(&cb).then_with(|| ia.cmp(ib))
    });
    serde_json::to_string(&pending).unwrap_or_else(|_| "[]".to_string())
}

/// `LocalOutboxIntent` JSON → `WireIntent` JSON（解析 `payload` 字符串为对象）。
#[wasm_bindgen]
pub fn off_to_wire_intent_json(local_json: &str) -> Option<String> {
    let local: LocalOutboxIntentDto = serde_json::from_str(local_json).ok()?;
    let payload: Value = if local.payload.is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(&local.payload).unwrap_or_else(|_| serde_json::json!({}))
    };
    let wire = WireIntentDto {
        id: local.id,
        device_id: local.device_id,
        entity_type: local.entity_type,
        entity_id: local.entity_id,
        op: local.op,
        base_version: local.base_version,
        payload,
        client_at: local.client_at,
        clock_offset_ms: local.clock_offset_ms,
        clock_skew_known: local.clock_skew_known,
        idempotency_key: local.idempotency_key,
    };
    serde_json::to_string(&wire).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_and_outbox_helpers() {
        assert_eq!(off_clock_adjusted_now(1000.0, 250.0), 1250.0);
        assert!(!off_offset_looks_suspicious(300_000.0, None));
        assert!(off_offset_looks_suspicious(300_001.0, None));
        assert!(off_offset_looks_suspicious(1.0, Some(0.0)));
        assert!(!off_offset_looks_suspicious(0.0, Some(0.0)));

        assert_eq!(off_normalize_op(" update "), Some("UPDATE".to_string()));
        assert_eq!(off_normalize_op("PATCH"), None);
        assert_eq!(
            off_make_idempotency_key("dev1", "contract", "c1", "n1"),
            "dev1:contract:c1:n1"
        );
        assert_eq!(off_local_status_for("APPLIED"), "SENT");
        assert_eq!(off_local_status_for("CONFLICT"), "SENT");
        assert_eq!(off_local_status_for("REJECTED"), "FAILED");

        let draft = r#"{"deviceId":"d1","entityType":"contract","entityId":"c1","op":"create","payload":{"name":"测试"},"clientAt":1700000000000,"nonce":"42"}"#;
        let enqueued = off_to_enqueue_intent_json(draft, None).expect("enqueue ok");
        let parsed: LocalOutboxIntentDto = serde_json::from_str(&enqueued).unwrap();
        assert_eq!(parsed.id, "it-contract-c1-42");
        assert_eq!(parsed.op, "CREATE");
        assert_eq!(parsed.idempotency_key, "d1:contract:c1:42");
        assert_eq!(parsed.status, "PENDING");

        let wire = off_to_wire_intent_json(&enqueued).expect("wire ok");
        assert!(wire.contains(r#""payload":{"name":"测试"}"#));

        let ordered = off_order_pending_json(
            r#"[
              {"id":"b","deviceId":"d","entityType":"e","entityId":"1","op":"UPDATE","baseVersion":1,"payload":"{}","clientAt":20,"clockOffsetMs":0,"clockSkewKnown":false,"idempotencyKey":"k2","status":"PENDING","serverStatus":null,"errorCode":null,"attempts":0},
              {"id":"a","deviceId":"d","entityType":"e","entityId":"1","op":"UPDATE","baseVersion":1,"payload":"{}","clientAt":20,"clockOffsetMs":0,"clockSkewKnown":false,"idempotencyKey":"k1","status":"PENDING","serverStatus":null,"errorCode":null,"attempts":0},
              {"id":"s","deviceId":"d","entityType":"e","entityId":"1","op":"UPDATE","baseVersion":1,"payload":"{}","clientAt":10,"clockOffsetMs":0,"clockSkewKnown":false,"idempotencyKey":"k0","status":"SENT","serverStatus":"APPLIED","errorCode":null,"attempts":1}
            ]"#,
        );
        let arr: Vec<LocalOutboxIntentDto> = serde_json::from_str(&ordered).unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0].id, "a");
        assert_eq!(arr[1].id, "b");

        // 最小泛型输入 + 额外字段应原样保留
        let minimal = off_order_pending_json(
            r#"[{"id":"2","clientAt":20,"status":"PENDING","extra":"keep"},{"id":"1","clientAt":10,"status":"PENDING"},{"id":"3","clientAt":5,"status":"SENT"}]"#,
        );
        let min_arr: Vec<Value> = serde_json::from_str(&minimal).unwrap();
        assert_eq!(min_arr.len(), 2);
        assert_eq!(min_arr[0]["id"], "1");
        assert_eq!(min_arr[1]["id"], "2");
        assert_eq!(min_arr[1]["extra"], "keep");
    }

    #[test]
    fn nan_and_huge_float_guards() {
        assert!(off_clock_suspicious(f64::NAN, 0.0, 1000.0, 0.0));
        assert!(off_clock_suspicious(1000.0, f64::NAN, 1000.0, 0.0));
        // offset = serverNow - localNow (+600_000 ms), client_at + offset == 602_000 == received_at -> not suspicious
        assert!(!off_clock_suspicious(2000.0, 600_000.0, 602_000.0, 300_000.0));
        assert!(off_clock_suspicious(2000.0, -600_000.0, 602_000.0, 300_000.0));
        assert_eq!(off_claim_state("u1", f64::NAN, 1000.0, "u1"), CLAIM_FREE);
        assert_eq!(off_claim_state("u1", 2000.0, f64::NAN, "u2"), CLAIM_FREE);
        assert_eq!(off_judge(Some(1e20), Some(1e20 + 1.0), true), JUDGE_INVALID);
    }
}
