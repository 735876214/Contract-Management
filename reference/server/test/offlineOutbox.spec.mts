import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  normalizeOp,
  makeIdempotencyKey,
  toEnqueueIntent,
  isTauriRuntime,
  tauriInvoke,
  clockFields,
  localStatusFor,
  orderPending,
  toWireIntent,
  matchResults,
  type LocalOutboxIntent,
} from '../../web/src/utils/offlineOutbox.ts';

/**
 * 离线同步 P5 —— 桌面端本地 outbox 的前端纯函数锁。
 *
 * 对应 Rust 侧 desktop/src-tauri/src/offline_queue.rs 的同名语义（cargo test 覆盖 Rust 端）：
 * - normalizeOp：只认 UPDATE / CREATE / DELETE（大小写不敏感）
 * - makeIdempotencyKey：deviceId:entityType:entityId:nonce
 * - toEnqueueIntent：草稿 → LocalIntent（payload JSON 串、默认 PENDING、非法 op 抛错）
 * - localStatusFor：APPLIED/CONFLICT → SENT，其余 → FAILED
 * - orderPending：clientAt 升序、同刻 id 升序（只留 PENDING）
 * - clockFields：无采样 → {0,false}（未校准）；有采样 → offset + skewKnown=true
 * - 非 Tauri 环境 tauriInvoke 返回 null（不抛错）
 */
describe('离线同步 P5 · 桌面 outbox 前端纯函数', () => {
  it('normalizeOp 只认三种 op（大小写/空白归一）', () => {
    assert.equal(normalizeOp('update'), 'UPDATE');
    assert.equal(normalizeOp(' CREATE '), 'CREATE');
    assert.equal(normalizeOp('delete'), 'DELETE');
    assert.equal(normalizeOp('UPSERT'), null);
    assert.equal(normalizeOp(''), null);
  });

  it('makeIdempotencyKey 稳定且按段命名', () => {
    const a = makeIdempotencyKey('d1', 'Contract', 'c1', 'n1');
    assert.equal(a, 'd1:Contract:c1:n1');
    assert.equal(a, makeIdempotencyKey('d1', 'Contract', 'c1', 'n1'));
    assert.notEqual(a, makeIdempotencyKey('d1', 'Contract', 'c1', 'n2'));
  });

  it('toEnqueueIntent 拼出 PENDING 的 LocalIntent（payload 串化）', () => {
    const it0 = toEnqueueIntent({
      deviceId: 'dev-1',
      entityType: 'Contract',
      entityId: 'c-1',
      op: 'update',
      baseVersion: 3,
      payload: { remark: 'x' },
      clientAt: 1700000000000,
      clockOffsetMs: 12,
      clockSkewKnown: true,
    });
    assert.equal(it0.op, 'UPDATE');
    assert.equal(it0.status, 'PENDING');
    assert.equal(it0.payload, '{"remark":"x"}');
    assert.equal(it0.idempotencyKey, 'dev-1:Contract:c-1:1700000000000');
    assert.equal(it0.clockSkewKnown, true);
    assert.equal(it0.attempts, 0);
    assert.equal(it0.baseVersion, 3);

    assert.throws(() => toEnqueueIntent({ deviceId: 'd', entityType: 'C', entityId: 'e', op: 'UPSERT', payload: {}, clientAt: 1 }));
  });

  it('localStatusFor：APPLIED/CONFLICT → SENT，其余 → FAILED', () => {
    assert.equal(localStatusFor('APPLIED'), 'SENT');
    assert.equal(localStatusFor('CONFLICT'), 'SENT');
    assert.equal(localStatusFor('REJECTED'), 'FAILED');
    assert.equal(localStatusFor('SUPERSEDED'), 'FAILED');
    assert.equal(localStatusFor(null), 'FAILED');
  });

  it('orderPending 按 clientAt 升序、同刻 id 升序，且只留 PENDING', () => {
    const mk = (id: string, clientAt: number, status = 'PENDING'): LocalOutboxIntent => ({
      id, deviceId: 'd', entityType: 'Contract', entityId: 'c', op: 'UPDATE', baseVersion: null,
      payload: '{}', clientAt, clockOffsetMs: 0, clockSkewKnown: true, idempotencyKey: id,
      status, serverStatus: null, errorCode: null, attempts: 0,
    });
    const out = orderPending([mk('b', 200), mk('a', 100), mk('c', 100), mk('z', 50, 'SENT')]);
    assert.deepEqual(out.map((x) => x.id), ['a', 'c', 'b']);
  });

  it('clockFields：无采样=未校准；有采样=clockSkewKnown 真', () => {
    assert.deepEqual(clockFields(null), { clockOffsetMs: 0, clockSkewKnown: false });
    assert.deepEqual(clockFields({ offsetMs: 42 }), { clockOffsetMs: 42, clockSkewKnown: true });
  });

  it('非 Tauri 环境：isTauriRuntime=false，tauriInvoke 返回 null（不抛错）', async () => {
    assert.equal(isTauriRuntime(), false);
    assert.equal(await tauriInvoke('outbox_pending'), null);
  });
  it('toWireIntent：payload JSON 串解回对象，坏 JSON → 空对象', () => {
    const local: LocalOutboxIntent = {
      id: 'i1', deviceId: 'd1', entityType: 'Contract', entityId: 'c1', op: 'UPDATE', baseVersion: 3,
      payload: '{"remark":"x"}', clientAt: 1000, clockOffsetMs: 5, clockSkewKnown: true,
      idempotencyKey: 'k1', status: 'PENDING', serverStatus: null, errorCode: null, attempts: 0,
    };
    const w = toWireIntent(local);
    assert.deepEqual(w.payload, { remark: 'x' });
    assert.equal(w.baseVersion, 3);
    assert.equal(w.clockOffsetMs, 5);
    assert.equal(w.clockSkewKnown, true);
    const bad = toWireIntent({ ...local, payload: 'not-json' });
    assert.deepEqual(bad.payload, {});
  });

  it('matchResults：按 idempotencyKey 对回；没回执的为 null', () => {
    const mk = (id: string, key: string): LocalOutboxIntent => ({
      id, deviceId: 'd', entityType: 'Contract', entityId: 'c', op: 'UPDATE', baseVersion: null,
      payload: '{}', clientAt: 1, clockOffsetMs: 0, clockSkewKnown: true, idempotencyKey: key,
      status: 'PENDING', serverStatus: null, errorCode: null, attempts: 0,
    });
    const pairs = matchResults([mk('a', 'k1'), mk('b', 'k2')], [{ idempotencyKey: 'k1', status: 'APPLIED' }]);
    assert.equal(pairs[0][1]?.status, 'APPLIED');
    assert.equal(pairs[1][1], null);
  });
});
