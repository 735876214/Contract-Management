use super::*;

// ---------- 进程内 Chat Run 事件缓冲（替代 Redis list + stop flag） ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunEvent {
    pub event: String,
    pub data: Value,
}

#[derive(Debug, Default, Clone)]
pub struct ChatRunBuffer {
    pub events: Vec<RunEvent>,
    pub stop_requested: bool,
    pub finished_at_ms: Option<i64>,
    pub updated_at_ms: i64,
}

const CHAT_RUN_BUFFER_TTL_MS: i64 = 2 * 60 * 60 * 1000;
const CHAT_RUN_BUFFER_MAX: usize = 256;

fn chat_run_buffers() -> &'static Arc<RwLock<HashMap<String, ChatRunBuffer>>> {
    static BUFFERS: OnceLock<Arc<RwLock<HashMap<String, ChatRunBuffer>>>> = OnceLock::new();
    BUFFERS.get_or_init(|| Arc::new(RwLock::new(HashMap::new())))
}

fn evict_chat_run_buffers(guard: &mut HashMap<String, ChatRunBuffer>, now: i64) {
    guard.retain(|_, buf| match buf.finished_at_ms {
        Some(fin) => now.saturating_sub(fin) <= CHAT_RUN_BUFFER_TTL_MS,
        None => buf.updated_at_ms == 0 || now.saturating_sub(buf.updated_at_ms) <= CHAT_RUN_BUFFER_TTL_MS * 2,
    });
    while guard.len() > CHAT_RUN_BUFFER_MAX {
        let victim = guard
            .iter()
            .filter(|(_, b)| b.finished_at_ms.is_some())
            .min_by_key(|(_, b)| b.updated_at_ms)
            .map(|(k, _)| k.clone())
            .or_else(|| {
                guard
                    .iter()
                    .min_by_key(|(_, b)| b.updated_at_ms)
                    .map(|(k, _)| k.clone())
            });
        let Some(k) = victim else { break };
        guard.remove(&k);
    }
}

pub async fn push_run_event(run_id: &str, event: &str, data: Value) -> usize {
    let now = now_ms();
    let mut guard = chat_run_buffers().write().await;
    evict_chat_run_buffers(&mut guard, now);
    let buf = guard.entry(run_id.to_string()).or_default();
    buf.updated_at_ms = now;
    buf.events.push(RunEvent {
        event: event.to_string(),
        data,
    });
    buf.events.len()
}

pub async fn get_run_events_from(run_id: &str, from: usize) -> Vec<RunEvent> {
    let guard = chat_run_buffers().read().await;
    match guard.get(run_id) {
        Some(buf) if from < buf.events.len() => buf.events[from..].to_vec(),
        _ => Vec::new(),
    }
}

pub async fn get_run_buffered_count(run_id: &str) -> usize {
    let guard = chat_run_buffers().read().await;
    guard.get(run_id).map(|b| b.events.len()).unwrap_or(0)
}

pub async fn set_run_stop_flag(run_id: &str) {
    let now = now_ms();
    let mut guard = chat_run_buffers().write().await;
    evict_chat_run_buffers(&mut guard, now);
    let buf = guard.entry(run_id.to_string()).or_default();
    buf.updated_at_ms = now;
    buf.stop_requested = true;
}

pub async fn mark_run_finished(run_id: &str) {
    let now = now_ms();
    let mut guard = chat_run_buffers().write().await;
    if let Some(buf) = guard.get_mut(run_id) {
        buf.finished_at_ms = Some(now);
        buf.updated_at_ms = now;
    }
    evict_chat_run_buffers(&mut guard, now);
}

pub async fn is_run_stopped(run_id: &str) -> bool {
    let guard = chat_run_buffers().read().await;
    guard
        .get(run_id)
        .map(|b| b.stop_requested)
        .unwrap_or(false)
}
