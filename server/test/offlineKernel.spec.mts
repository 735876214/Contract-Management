import { describe, it, before } from 'node:test';
import assert from 'node:assert/strict';
import {
  JUDGE_OK,
  JUDGE_VERSION_CONFLICT,
  JUDGE_NOT_FOUND,
  JUDGE_INVALID,
  PICK_MANUAL,
  PICK_MINE,
  PICK_THEIRS,
  CLOCK_TOLERANCE_MS,
  activeOfflineEngine,
  __resetOfflineEngine,
  judge,
  judgeCreate,
  pickDefault,
  clockSuspicious,
  clockMonotonic,
  clockOffset,
  nextRound,
  lastRoundIndex,
  isIdempotentHit,
  CLAIM_FREE,
  CLAIM_OWNED,
  CLAIM_HELD,
  claimState,
  claimAlive,
  claimRenewExpiresAt,
} from '../src/common/offline/offline-engine.ts';

/**
 * 离线同步冲突判定内核的纯函数单测（Rust cms-offline ↔ TS 参考实现 逐例相等）。
 *
 * 锁定的口径（docs/offline-sync-rust-plan.md）：
 * - 冲突粒度=整行：serverVersion === baseVersion 才 OK；
 * - 默认选边 = 客户端时钟更晚的一方；相同时刻 → 强制人工（PICK_MANUAL）；
 * - 时钟偏差 > 容忍值 或 时间回退 → 可疑；
 * - 冲突链 round 递增 / 以最后一次为准。
 */

// ts 引擎下先跑一遍（默认）
describe('offline judge：版本判定（ts 引擎）', () => {
  it('version 相等 → 无冲突', () => {
    assert.equal(judge(3, 3, true), JUDGE_OK);
  });
  it('version 不等 → 冲突', () => {
    assert.equal(judge(4, 3, true), JUDGE_VERSION_CONFLICT);
  });
  it('记录不存在 → NOT_FOUND', () => {
    assert.equal(judge(3, 3, false), JUDGE_NOT_FOUND);
  });
  it('baseVersion 缺失 / 非法 → INVALID（保守）', () => {
    assert.equal(judge(3, null, true), JUDGE_INVALID);
    assert.equal(judge(3, -1, true), JUDGE_INVALID);
    assert.equal(judge(3, 1.5, true), JUDGE_INVALID);
  });
  it('CREATE 只判「是否已存在同 id」', () => {
    assert.equal(judgeCreate(false), JUDGE_OK);
    assert.equal(judgeCreate(true), JUDGE_VERSION_CONFLICT);
  });
});

describe('offline pickDefault：按客户端时钟选边（ts 引擎）', () => {
  it('clientAt 更晚的一方胜', () => {
    assert.equal(pickDefault(100, 50), PICK_MINE);
    assert.equal(pickDefault(50, 100), PICK_THEIRS);
  });
  it('同一时刻 → 强制人工', () => {
    assert.equal(pickDefault(100, 100), PICK_MANUAL);
  });
});

describe('offline 时钟：可疑 / 单调 / 偏移（ts 引擎）', () => {
  it('偏差在容忍内 → 不可疑', () => {
    assert.equal(clockSuspicious(1000, 0, 1000, 0), false);
    assert.equal(clockSuspicious(1000, 0, 1000 + CLOCK_TOLERANCE_MS, 0), false);
  });
  it('偏差超容忍 → 可疑', () => {
    assert.equal(clockSuspicious(1000, 0, 1000 + CLOCK_TOLERANCE_MS + 1, 0), true);
  });
  it('offset 校正后按校准时间比', () => {
    // clientAt=1000, offset=500 → 校准后 500；receivedAt=500 → 相等，不可疑
    assert.equal(clockSuspicious(1000, 500, 500, 0), false);
  });
  it('客户端时钟回退 → 不可单调', () => {
    assert.equal(clockMonotonic(100, 50), false);
    assert.equal(clockMonotonic(50, 100), true);
  });
  it('offset = serverNow − localNow', () => {
    assert.equal(clockOffset(1000, 400), 600);
  });
});

describe('offline 冲突链：round 与「以最后一次为准」', () => {
  it('nextRound：无冲突(0) → 1；有 round → max+1', () => {
    assert.equal(nextRound(0), 1);
    assert.equal(nextRound(2), 3);
  });
  it('lastRoundIndex 取最大 round 的下标', () => {
    assert.equal(lastRoundIndex([1, 3, 2]), 1);
    assert.equal(lastRoundIndex([]), -1);
  });
  it('幂等：已 APPLIED 的键重复提交 → 命中', () => {
    assert.equal(isIdempotentHit('APPLIED'), true);
    assert.equal(isIdempotentHit('PENDING'), false);
  });
});

describe('offline 占位锁：claim 状态（ts 引擎）', () => {
  it('无锁 → CLAIM_FREE', () => {
    assert.equal(claimState('', 0, 1000, 'u1'), CLAIM_FREE);
  });
  it('锁已过期 → CLAIM_FREE', () => {
    assert.equal(claimState('u2', 1000, 1000, 'u1'), CLAIM_FREE);
    assert.equal(claimState('u2', 900, 1000, 'u1'), CLAIM_FREE);
  });
  it('自己持有且未过期 → CLAIM_OWNED', () => {
    assert.equal(claimState('u1', 2000, 1000, 'u1'), CLAIM_OWNED);
  });
  it('他人持有且未过期 → CLAIM_HELD', () => {
    assert.equal(claimState('u2', 2000, 1000, 'u1'), CLAIM_HELD);
  });
  it('claimAlive：到期时刻 > now 才活着', () => {
    assert.equal(claimAlive(2000, 1000), true);
    assert.equal(claimAlive(1000, 1000), false);
    assert.equal(claimAlive(0, 1000), false);
  });
  it('claimRenewExpiresAt：now + ttl，ttl 至少 1 分钟', () => {
    assert.equal(claimRenewExpiresAt(1000, 5 * 60_000), 1000 + 5 * 60_000);
    assert.equal(claimRenewExpiresAt(1000, 0), 1000 + 60_000);
  });
});
// wasm 引擎（Rust）跑同一组断言 → 逐例与 ts 相等即为等价
describe('wasm 引擎与 ts 参考实现逐例相等', () => {
  before(() => {
    __resetOfflineEngine('wasm');
    assert.equal(activeOfflineEngine(), 'wasm', 'wasm 加载失败：请确认 packages/calc/wasm/offline-node 已构建');
  });

  it('judge 覆盖', () => {
    for (const [s, b, e] of [
      [3, 3, true], [4, 3, true], [3, 3, false], [3, null, true], [3, -1, true], [3, 1.5, true],
    ] as Array<[number, number | null, boolean]>) {
      assert.equal(judge(s, b, e), (() => { __resetOfflineEngine('ts'); const v = judge(s, b, e); __resetOfflineEngine('wasm'); return v; })());
    }
  });

  it('pickDefault 覆盖', () => {
    const cases: Array<[number, number]> = [[100, 50], [50, 100], [100, 100], [0, 0]];
    for (const [a, b] of cases) {
      const wasmVal = pickDefault(a, b);
      __resetOfflineEngine('ts');
      const tsVal = pickDefault(a, b);
      __resetOfflineEngine('wasm');
      assert.equal(wasmVal, tsVal, `pickDefault(${a},${b})`);
    }
  });

  it('clockSuspicious 覆盖', () => {
    const cases: Array<[number, number, number, number]> = [
      [1000, 0, 1000, 0], [1000, 0, 1000 + CLOCK_TOLERANCE_MS + 1, 0], [1000, 500, 500, 0], [0, 0, 1e6, 0],
    ];
    for (const c of cases) {
      const wasmVal = clockSuspicious(...c);
      __resetOfflineEngine('ts');
      const tsVal = clockSuspicious(...c);
      __resetOfflineEngine('wasm');
      assert.equal(wasmVal, tsVal, `clockSuspicious(${c.join(',')})`);
    }
  });

  it('clockMonotonic / clockOffset / nextRound / lastRoundIndex / isIdempotentHit 覆盖', () => {
    const v1 = clockMonotonic(100, 50);
    const v2 = clockOffset(1000, 400);
    const v3 = nextRound(0);
    const v4 = lastRoundIndex([1, 3, 2]);
    const v5 = isIdempotentHit('APPLIED');
    __resetOfflineEngine('ts');
    assert.equal(v1, clockMonotonic(100, 50));
    assert.equal(v2, clockOffset(1000, 400));
    assert.equal(v3, nextRound(0));
    assert.equal(v4, lastRoundIndex([1, 3, 2]));
    assert.equal(v5, isIdempotentHit('APPLIED'));
    __resetOfflineEngine('wasm');
  });
});
  it('claim 三函数 覆盖', () => {
    const cases: Array<[string, number, number, string]> = [["", 0, 1000, "u1"], ["u2", 1000, 1000, "u1"], ["u1", 2000, 1000, "u1"], ["u2", 2000, 1000, "u1"]];
    for (const [h, e, n, u] of cases) {
      const wasmVal = claimState(h, e, n, u);
      __resetOfflineEngine('ts');
      const tsVal = claimState(h, e, n, u);
      __resetOfflineEngine('wasm');
      assert.equal(wasmVal, tsVal, `claimState(${h},${e},${n},${u})`);
    }
    const a1 = claimAlive(2000, 1000);
    const r1 = claimRenewExpiresAt(1000, 300000);
    __resetOfflineEngine('ts');
    assert.equal(a1, claimAlive(2000, 1000));
    assert.equal(r1, claimRenewExpiresAt(1000, 300000));
    __resetOfflineEngine('wasm');
  });

