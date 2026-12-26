//! 跨平台「本地离线队列」（outbox）—— 离线写期间把 ChangeIntent 落本地 SQLite，联网后按序回放。
//!
//! 口径（docs/offline-sync-rust-plan.md §3）：
//! - 离线时：业务改动先写本地队列（status=PENDING），不丢、可续写；
//! - 联网时：把 PENDING 的 intent 按 clientAt 升序 打包 POST /api/offline/intents；
//! - 回执：results[i].status = APPLIED / CONFLICT / REJECTED / SUPERSEDED → 回写本地状态；
//! - 幂等：同一 idempotencyKey 重复提交命中已 APPLIED 的不会重复写（服务端保证，本地也不重复发）；
//! - 时钟：每条 intent 记 clientAt / clockOffsetMs / clockSkewKnown（服务端 clockSuspicious 判定用）。

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

/// 本地队列条目的状态机：PENDING → SENT(APPLIED/CONFLICT) / FAILED(可重试)
pub const ST_PENDING: &str = "PENDING";
pub const ST_SENT: &str = "SENT";
pub const ST_FAILED: &str = "FAILED";

/// 一条本地 ChangeIntent（与 server IntentInput 同形）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalIntent {
    pub id: String,
    pub device_id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub op: String,
    pub base_version: Option<i64>,
    /// JSON 字符串（稀疏 payload）
    pub payload: String,
    pub client_at: i64,
    pub clock_offset_ms: i64,
    pub clock_skew_known: bool,
    pub idempotency_key: String,
    /// 本地队列状态：PENDING / SENT / FAILED
    pub status: String,
    /// 服务端回执的 status（APPLIED / CONFLICT / REJECTED / SUPERSEDED）
    pub server_status: Option<String>,
    /// 服务端回执的 errorCode（如有）
    pub error_code: Option<String>,
    /// 重试次数
    pub attempts: i64,
}

/// 规范化 op：只认 UPDATE / CREATE / DELETE（其他 → None）
pub fn normalize_op(op: &str) -> Option<String> {
    let up = op.trim().to_ascii_uppercase();
    match up.as_str() {
        "UPDATE" | "CREATE" | "DELETE" => Some(up),
        _ => None,
    }
}

/// 幂等键（本地生成）：deviceId:entityType:entityId:idempotencyKey 的稳定拼装。
/// 同一用户同一条记录的同一「离线意图」应得同一个键。
pub fn make_idempotency_key(device_id: &str, entity_type: &str, entity_id: &str, nonce: &str) -> String {
    format!("{}:{}:{}:{}", device_id, entity_type, entity_id, nonce)
}

/// 此刻可否发送：PENDING 且（未被标记为不可重试）。
pub fn is_sendable(status: &str) -> bool {
    status == ST_PENDING
}

/// 待发队列的排序键：按 clientAt 升序（早的改动先回放），同刻按 id。
pub fn order_pending(list: &[LocalIntent]) -> Vec<&LocalIntent> {
    let mut v: Vec<&LocalIntent> = list.iter().filter(|i| is_sendable(&i.status)).collect();
    v.sort_by(|a, b| a.client_at.cmp(&b.client_at).then_with(|| a.id.cmp(&b.id)));
    v
}

/// 服务端回执 → 本地状态：APPLIED 或 CONFLICT 都算 SENT（已有结论），其余（REJECTED/SUPERSEDED）算 FAILED（可重试/人工看）。
pub fn local_status_for(server_status: Option<&str>) -> &'static str {
    match server_status {
        Some("APPLIED") | Some("CONFLICT") => ST_SENT,
        _ => ST_FAILED,
    }
}

/// 队列汇总（面板展示）：待发 / 已发 / 失败 计数
#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OutboxSummary {
    pub pending: i64,
    pub sent: i64,
    pub failed: i64,
}

pub fn summarize(list: &[LocalIntent]) -> OutboxSummary {
    let mut s = OutboxSummary::default();
    for i in list {
        match i.status.as_str() {
            ST_PENDING => s.pending += 1,
            ST_SENT => s.sent += 1,
            _ => s.failed += 1,
        }
    }
    s
}

/// 本地队列（SQLite）。表 outbox_intent。
pub struct Outbox {
    conn: Connection,
}

impl Outbox {
    /// 打开（或建）本地库文件
    pub fn open(path: &str) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        let me = Outbox { conn };
        me.init()?;
        Ok(me)
    }

    /// 内存库（测试用）
    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        let me = Outbox { conn };
        me.init()?;
        Ok(me)
    }

    fn init(&self) -> rusqlite::Result<()> {
        let _ = self.conn.busy_timeout(std::time::Duration::from_millis(5000));
        let _ = self.conn.pragma_update(None, "journal_mode", "WAL");
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS outbox_intent (
                id TEXT PRIMARY KEY,
                device_id TEXT NOT NULL,
                entity_type TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                op TEXT NOT NULL,
                base_version INTEGER,
                payload TEXT NOT NULL,
                client_at INTEGER NOT NULL,
                clock_offset_ms INTEGER NOT NULL DEFAULT 0,
                clock_skew_known INTEGER NOT NULL DEFAULT 0,
                idempotency_key TEXT NOT NULL UNIQUE,
                status TEXT NOT NULL DEFAULT 'PENDING',
                server_status TEXT,
                error_code TEXT,
                attempts INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_outbox_status ON outbox_intent(status, client_at);",
        )
    }

    /// 入队一条 intent；同 idempotencyKey 已存在 → 不覆盖（返回 false）
    pub fn enqueue(&self, i: &LocalIntent) -> rusqlite::Result<bool> {
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO outbox_intent
                (id, device_id, entity_type, entity_id, op, base_version, payload, client_at,
                 clock_offset_ms, clock_skew_known, idempotency_key, status, server_status, error_code, attempts)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
            params![
                i.id,
                i.device_id,
                i.entity_type,
                i.entity_id,
                i.op,
                i.base_version,
                i.payload,
                i.client_at,
                i.clock_offset_ms,
                i.clock_skew_known,
                i.idempotency_key,
                if i.status.is_empty() { ST_PENDING } else { &i.status },
                i.server_status,
                i.error_code,
                i.attempts
            ],
        )?;
        Ok(n > 0)
    }

    /// 全部条目（按 clientAt 升序）
    pub fn list_all(&self) -> rusqlite::Result<Vec<LocalIntent>> {
        let mut st = self.conn.prepare(
            "SELECT id, device_id, entity_type, entity_id, op, base_version, payload, client_at,
                    clock_offset_ms, clock_skew_known, idempotency_key, status, server_status, error_code, attempts
             FROM outbox_intent ORDER BY client_at ASC, id ASC",
        )?;
        let rows = st.query_map([], |r| {
            Ok(LocalIntent {
                id: r.get(0)?,
                device_id: r.get(1)?,
                entity_type: r.get(2)?,
                entity_id: r.get(3)?,
                op: r.get(4)?,
                base_version: r.get(5)?,
                payload: r.get(6)?,
                client_at: r.get(7)?,
                clock_offset_ms: r.get(8)?,
                clock_skew_known: r.get::<_, i64>(9)? != 0,
                idempotency_key: r.get(10)?,
                status: r.get(11)?,
                server_status: r.get(12)?,
                error_code: r.get(13)?,
                attempts: r.get(14)?,
            })
        })?;
        rows.collect()
    }

    /// 待发（PENDING）按 clientAt 升序（直接走 status 索引查询）
    pub fn list_pending(&self) -> rusqlite::Result<Vec<LocalIntent>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, device_id, entity_type, entity_id, op, base_version, payload, client_at, clock_offset_ms, clock_skew_known, idempotency_key, status, server_status, error_code, attempts
             FROM outbox_intent WHERE status = 'PENDING' ORDER BY client_at ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(LocalIntent {
                id: r.get(0)?,
                device_id: r.get(1)?,
                entity_type: r.get(2)?,
                entity_id: r.get(3)?,
                op: r.get(4)?,
                base_version: r.get(5)?,
                payload: r.get(6)?,
                client_at: r.get(7)?,
                clock_offset_ms: r.get(8)?,
                clock_skew_known: r.get::<_, i64>(9)? != 0,
                idempotency_key: r.get(10)?,
                status: r.get(11)?,
                server_status: r.get(12)?,
                error_code: r.get(13)?,
                attempts: r.get(14)?,
            })
        })?;
        rows.collect()
    }

    /// 回写服务端回执：server_status（APPLIED/CONFLICT/REJECTED/SUPERSEDED）→ 本地 status
    pub fn mark_result(&self, id: &str, server_status: &str, error_code: Option<&str>, attempts: i64) -> rusqlite::Result<()> {
        let st = local_status_for(Some(server_status));
        self.conn.execute(
            "UPDATE outbox_intent SET status=?2, server_status=?3, error_code=?4, attempts=?5 WHERE id=?1",
            params![id, st, server_status, error_code, attempts],
        )?;
        Ok(())
    }

    /// 发送失败（网络/超时）→ 仍是 PENDING，attempts+1（下次重试）
    pub fn mark_failed(&self, id: &str, error_code: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE outbox_intent SET attempts=attempts+1, error_code=?2 WHERE id=?1",
            params![id, error_code],
        )?;
        Ok(())
    }

    /// 把一条 FAILED 重新排回 PENDING（人工重试按钮用）
    pub fn retry(&self, id: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE outbox_intent SET status='PENDING', server_status=NULL, error_code=NULL WHERE id=?1 AND status='FAILED'",
            params![id],
        )?;
        Ok(())
    }

    /// 汇总计数
    pub fn summary(&self) -> rusqlite::Result<OutboxSummary> {
        Ok(summarize(&self.list_all()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(id: &str, at: i64) -> LocalIntent {
        LocalIntent {
            id: id.into(),
            device_id: "dev-1".into(),
            entity_type: "Contract".into(),
            entity_id: "c-1".into(),
            op: "UPDATE".into(),
            base_version: Some(3),
            payload: "{\"remark\":\"x\"}".into(),
            client_at: at,
            clock_offset_ms: 0,
            clock_skew_known: true,
            idempotency_key: format!("dev-1:Contract:c-1:{}", id),
            status: ST_PENDING.into(),
            server_status: None,
            error_code: None,
            attempts: 0,
        }
    }

    #[test]
    fn normalize_op_only_three() {
        assert_eq!(normalize_op("update").unwrap(), "UPDATE");
        assert_eq!(normalize_op(" CREATE ").unwrap(), "CREATE");
        assert_eq!(normalize_op("delete").unwrap(), "DELETE");
        assert!(normalize_op("UPSERT").is_none());
        assert!(normalize_op("").is_none());
    }

    #[test]
    fn idempotency_key_is_stable_and_namespaced() {
        let a = make_idempotency_key("d", "Contract", "c1", "n1");
        let b = make_idempotency_key("d", "Contract", "c1", "n1");
        assert_eq!(a, b);
        assert_ne!(a, make_idempotency_key("d", "Contract", "c1", "n2"));
        assert!(a.contains("Contract"));
    }

    #[test]
    fn order_pending_sorts_by_client_at_then_id() {
        let list = vec![mk("b", 200), mk("a", 100), mk("c", 100)];
        let ids: Vec<&str> = order_pending(&list).iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "c", "b"]);
    }

    #[test]
    fn local_status_for_receipts() {
        assert_eq!(local_status_for(Some("APPLIED")), ST_SENT);
        assert_eq!(local_status_for(Some("CONFLICT")), ST_SENT);
        assert_eq!(local_status_for(Some("REJECTED")), ST_FAILED);
        assert_eq!(local_status_for(Some("SUPERSEDED")), ST_FAILED);
        assert_eq!(local_status_for(None), ST_FAILED);
    }

    #[test]
    fn summarize_counts() {
        let mut a = mk("a", 1);
        let mut b = mk("b", 2);
        let c = mk("c", 3);
        a.status = ST_SENT.into();
        b.status = ST_FAILED.into();
        let s = summarize(&[a, b, c]);
        assert_eq!(s.pending, 1);
        assert_eq!(s.sent, 1);
        assert_eq!(s.failed, 1);
    }

    #[test]
    fn outbox_enqueue_is_idempotent_and_marks_results() {
        let ob = Outbox::open_in_memory().unwrap();
        let i = mk("a", 100);
        assert!(ob.enqueue(&i).unwrap());
        assert!(!ob.enqueue(&i).unwrap(), "同 idempotencyKey 入队应被忽略");
        assert_eq!(ob.list_pending().unwrap().len(), 1);

        ob.mark_result("a", "APPLIED", None, 1).unwrap();
        assert_eq!(ob.list_pending().unwrap().len(), 0);
        let all = ob.list_all().unwrap();
        assert_eq!(all[0].status, ST_SENT);
        assert_eq!(all[0].server_status.as_deref(), Some("APPLIED"));

        // CONFLICT 也算有结论（SENT）
        let i2 = mk("b", 101);
        ob.enqueue(&i2).unwrap();
        ob.mark_result("b", "CONFLICT", None, 1).unwrap();
        assert_eq!(ob.summary().unwrap().sent, 2);

        // 网络失败 → 仍是 PENDING（下次自动重试），attempts+1
        let i3 = mk("c", 102);
        ob.enqueue(&i3).unwrap();
        ob.mark_failed("c", "NETWORK").unwrap();
        let c = ob.list_all().unwrap().into_iter().find(|x| x.id == "c").unwrap();
        assert_eq!(c.attempts, 1);
        assert_eq!(c.status, ST_PENDING);
        assert!(ob.list_pending().unwrap().iter().any(|x| x.id == "c"));

        // 服务端回执 REJECTED → FAILED（不再自动重发），retry 可回 PENDING
        ob.mark_result("c", "REJECTED", Some("NOT_FOUND"), 2).unwrap();
        let c2 = ob.list_all().unwrap().into_iter().find(|x| x.id == "c").unwrap();
        assert_eq!(c2.status, ST_FAILED);
        assert!(ob.list_pending().unwrap().iter().all(|x| x.id != "c"));
        ob.retry("c").unwrap();
        assert_eq!(ob.list_pending().unwrap().len(), 1);
    }
}
