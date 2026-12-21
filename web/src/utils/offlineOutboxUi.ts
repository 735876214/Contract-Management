/**
 * 离线同步 P7 —— 桌面端 outbox 页面的纯函数 helper（无 Tauri 依赖，可单测）。
 *
 * 页面本身（web/src/pages/OfflineOutbox.tsx）只做展示 + 调 tauriInvoke / syncOutbox；
 * 所有「状态 → 文案/颜色」「汇总 → 描述」「能不能重试」的判断都在这个文件里，供 spec 锁口径。
 *
 * 本地状态机（与 desktop/src-tauri/src/offline_queue.rs 的 local_status_for 同语义）：
 *   PENDING → SENT（回执 APPLIED / CONFLICT）| FAILED（REJECTED / SUPERSEDED / 网络失败）
 *   FAILED → （用户点重试 outbox_retry）→ PENDING
 */

export interface OutboxStatusMeta {
  color: string;
  label: string;
}

/** 本地 outbox 行状态（PENDING / SENT / FAILED） → 标签颜色与文案；未知原样显示。 */
export function outboxStatusMeta(status: string | null | undefined): OutboxStatusMeta {
  const s = String(status ?? '').toUpperCase();
  if (s === 'PENDING') return { color: 'blue', label: '待同步' };
  if (s === 'SENT') return { color: 'green', label: '已发送' };
  if (s === 'FAILED') return { color: 'red', label: '失败' };
  return { color: 'default', label: s || '—' };
}

/** 汇总 → 一句人话（页面卡片副标题）。 */
export function describeOutboxSummary(s: { pending: number; sent: number; failed: number } | null | undefined): string {
  if (!s) return '暂无本地队列数据';
  return `待发 ${s.pending} · 已发 ${s.sent} · 失败 ${s.failed}`;
}

/** 这条本地意图能不能「重试」（只有 FAILED 能 outbox_retry → PENDING）。 */
export function canRetryOutbox(item: { status: string }): boolean {
  return String(item?.status ?? '').toUpperCase() === 'FAILED';
}

/** 本地 outbox 里「待发」的条数（从 list_all 统计；页面用 summary 时的对账）。 */
export function countOutbox(list: Array<{ status: string }>): { pending: number; sent: number; failed: number } {
  let pending = 0;
  let sent = 0;
  let failed = 0;
  for (const i of list ?? []) {
    const s = String(i?.status ?? '').toUpperCase();
    if (s === 'PENDING') pending += 1;
    else if (s === 'SENT') sent += 1;
    else if (s === 'FAILED') failed += 1;
  }
  return { pending, sent, failed };
}

/** clientAt（毫秒）→ 本地时间文本；非法值 → '—'。 */
export function formatOutboxClientAt(ms: number | null | undefined): string {
  const n = Number(ms);
  if (!Number.isFinite(n) || n <= 0) return '—';
  const d = new Date(n);
  const p = (v: number) => String(v).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

/** 按状态筛选（页面 filter 下拉）：'' / 空 表示全部；否则全等（忽略大小写）。 */
export function filterOutboxByStatus<T extends { status: string }>(list: T[], status: string | null | undefined): T[] {
  const s = String(status ?? '').trim().toUpperCase();
  if (!s || s === 'ALL' || s === '__ALL__') return list ?? [];
  return (list ?? []).filter((i) => String(i?.status ?? '').toUpperCase() === s);
}

/** 列表排序：待发（PENDING）在前 → 失败 → 已发；同组内 clientAt 升序（与 orderPending 一致）。 */
export function sortOutboxForDisplay<T extends { status: string; clientAt: number; id: string }>(list: T[]): T[] {
  const rank = (s: string) => (s === 'PENDING' ? 0 : s === 'FAILED' ? 1 : 2);
  return [...(list ?? [])].sort((a, b) => {
    const d = rank(String(a.status).toUpperCase()) - rank(String(b.status).toUpperCase());
    if (d !== 0) return d;
    return Number(a.clientAt) - Number(b.clientAt) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
  });
}
