import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  outboxStatusMeta,
  describeOutboxSummary,
  canRetryOutbox,
  countOutbox,
  formatOutboxClientAt,
  filterOutboxByStatus,
  sortOutboxForDisplay,
} from '../../web/src/utils/offlineOutboxUi.ts';

/**
 * 离线同步 P7 —— 桌面端 outbox 页面纯函数 helper 锁（web/src/utils/offlineOutboxUi.ts）。
 *
 * 本地状态：PENDING / SENT / FAILED；只有 FAILED 可重试（outbox_retry → PENDING）；
 * 列表默认排序：待发 → 失败 → 已发，同组 clientAt 升序。
 */
describe('离线同步 P7 · 桌面 outbox UI 纯函数', () => {
  it('outboxStatusMeta：三种本地状态各有颜色/文案，未知原样显示', () => {
    assert.deepEqual(outboxStatusMeta('PENDING'), { color: 'blue', label: '待同步' });
    assert.deepEqual(outboxStatusMeta('SENT'), { color: 'green', label: '已发送' });
    assert.deepEqual(outboxStatusMeta('FAILED'), { color: 'red', label: '失败' });
    assert.deepEqual(outboxStatusMeta('pending'), { color: 'blue', label: '待同步' });
    assert.deepEqual(outboxStatusMeta('WHATEVER'), { color: 'default', label: 'WHATEVER' });
    assert.deepEqual(outboxStatusMeta(undefined), { color: 'default', label: '—' });
  });

  it('describeOutboxSummary：汇总一句人话；null → 暂无数据', () => {
    assert.equal(describeOutboxSummary({ pending: 3, sent: 12, failed: 1 }), '待发 3 · 已发 12 · 失败 1');
    assert.equal(describeOutboxSummary(null), '暂无本地队列数据');
  });

  it('canRetryOutbox：只有 FAILED 能重试', () => {
    assert.equal(canRetryOutbox({ status: 'FAILED' }), true);
    assert.equal(canRetryOutbox({ status: 'failed' }), true);
    assert.equal(canRetryOutbox({ status: 'PENDING' }), false);
    assert.equal(canRetryOutbox({ status: 'SENT' }), false);
  });

  it('countOutbox：按状态计数（与 Rust summarize 同语义）', () => {
    const c = countOutbox([{ status: 'PENDING' }, { status: 'SENT' }, { status: 'SENT' }, { status: 'FAILED' }, { status: 'X' }]);
    assert.deepEqual(c, { pending: 1, sent: 2, failed: 1 });
    assert.deepEqual(countOutbox([]), { pending: 0, sent: 0, failed: 0 });
  });

  it('formatOutboxClientAt：毫秒 → 本地时间文本；非法 → —', () => {
    const t = formatOutboxClientAt(new Date(2026, 11, 20, 9, 5, 7).getTime());
    assert.equal(t, '2026-12-20 09:05:07');
    assert.equal(formatOutboxClientAt(0), '—');
    assert.equal(formatOutboxClientAt(null), '—');
    assert.equal(formatOutboxClientAt(NaN), '—');
  });

  it('filterOutboxByStatus：空/ALL = 全部；否则全等（忽略大小写）', () => {
    const list = [{ status: 'PENDING' }, { status: 'SENT' }, { status: 'FAILED' }];
    assert.equal(filterOutboxByStatus(list, '').length, 3);
    assert.equal(filterOutboxByStatus(list, '__ALL__').length, 3);
    assert.deepEqual(filterOutboxByStatus(list, 'pending'), [{ status: 'PENDING' }]);
    assert.deepEqual(filterOutboxByStatus(list, 'FAILED'), [{ status: 'FAILED' }]);
  });

  it('sortOutboxForDisplay：待发 → 失败 → 已发；同组 clientAt 升序、同刻 id 升序', () => {
    const list = [
      { id: 'c', status: 'SENT', clientAt: 100 },
      { id: 'b', status: 'FAILED', clientAt: 300 },
      { id: 'a', status: 'PENDING', clientAt: 200 },
      { id: 'd', status: 'PENDING', clientAt: 100 },
      { id: 'e', status: 'PENDING', clientAt: 100 },
    ];
    const out = sortOutboxForDisplay(list).map((i) => i.id);
    assert.deepEqual(out, ['d', 'e', 'a', 'b', 'c']);
  });
});
