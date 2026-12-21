import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { judgeClock, effectiveDefaultPick } from '../src/modules/offline/offline-clock.ts';
import { PICK_MANUAL, PICK_MINE, PICK_THEIRS, CLOCK_TOLERANCE_MS } from '../src/common/offline/offline-engine.ts';

/**
 * 离线同步 P4 —— 时钟校验的纯函数组装（judgeClock / effectiveDefaultPick）。
 *
 * 口径（docs/offline-sync-rust-plan.md §3「时钟」）：
 * - 偏差 > 5 分钟（|(clientAt−offset)−receivedAt|）→ 可疑；
 * - 同设备 clientAt 回退 → 可疑；
 * - 未校准（clockSkewKnown=false）→ 不可自动裁决 → 可疑；
 * - 可疑 → defaultPick 强制 PICK_MANUAL（-1），不拒收；否则按 clientAt 更晚者胜。
 */

describe('offline-clock：judgeClock（时钟可疑合并判定）', () => {
  it('已校准 + 偏差在容忍内 + 无回退 → 不可疑', () => {
    const v = judgeClock({ clientAtMs: 1000, offsetMs: 0, receivedAtMs: 1000, skewKnown: true });
    assert.equal(v.suspicious, false);
    assert.deepEqual(v.reasons, []);
  });
  it('偏差超容忍 → SKEW 可疑', () => {
    const v = judgeClock({ clientAtMs: 1000, offsetMs: 0, receivedAtMs: 1000 + CLOCK_TOLERANCE_MS + 1, skewKnown: true });
    assert.equal(v.suspicious, true);
    assert.ok(v.reasons.includes('SKEW'));
  });
  it('offset 校正后按校准时间比', () => {
    // clientAt=1000, offset=500 → 校准后 500；receivedAt=500 → 相等，不可疑
    const v = judgeClock({ clientAtMs: 1000, offsetMs: 500, receivedAtMs: 500, skewKnown: true });
    assert.equal(v.suspicious, false);
  });
  it('同设备 clientAt 回退 → REGRESSED 可疑', () => {
    const v = judgeClock({ clientAtMs: 500, offsetMs: 0, receivedAtMs: 500, skewKnown: true, prevMaxClientAtMs: 1000 });
    assert.equal(v.suspicious, true);
    assert.ok(v.reasons.includes('REGRESSED'));
  });
  it('相等/更晚的 clientAt 不算回退', () => {
    assert.equal(judgeClock({ clientAtMs: 1000, offsetMs: 0, receivedAtMs: 1000, skewKnown: true, prevMaxClientAtMs: 1000 }).suspicious, false);
    assert.equal(judgeClock({ clientAtMs: 1001, offsetMs: 0, receivedAtMs: 1001, skewKnown: true, prevMaxClientAtMs: 1000 }).suspicious, false);
  });
  it('未校准（clockSkewKnown=false/undefined）→ UNCALIBRATED 可疑', () => {
    assert.equal(judgeClock({ clientAtMs: 1000, offsetMs: 0, receivedAtMs: 1000, skewKnown: false }).suspicious, true);
    assert.ok(judgeClock({ clientAtMs: 1000, offsetMs: 0, receivedAtMs: 1000 }).reasons.includes('UNCALIBRATED'));
  });
  it('多个原因同时命中 → 都列出', () => {
    const v = judgeClock({ clientAtMs: 1, offsetMs: 0, receivedAtMs: 1e9, skewKnown: false, prevMaxClientAtMs: 1000 });
    assert.deepEqual(v.reasons.sort(), ['REGRESSED', 'SKEW', 'UNCALIBRATED']);
  });
});

describe('offline-clock：effectiveDefaultPick（可疑 → 强制人工）', () => {
  it('可疑 → PICK_MANUAL（忽略时钟比较）', () => {
    assert.equal(effectiveDefaultPick(true, 200, 100), PICK_MANUAL);
    assert.equal(effectiveDefaultPick(true, 100, 200), PICK_MANUAL);
  });
  it('不可疑 → 客户端时钟更晚的一方胜', () => {
    assert.equal(effectiveDefaultPick(false, 200, 100), PICK_MINE);
    assert.equal(effectiveDefaultPick(false, 100, 200), PICK_THEIRS);
    assert.equal(effectiveDefaultPick(false, 100, 100), PICK_MANUAL);
  });
});
