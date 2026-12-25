import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  rankCandidates,
  SUPPLIER_RECOMMEND_WEIGHTS,
  type ScoredCandidate,
} from '../src/modules/ai-core/recommend.ts';

/** 阶段 3 列 10 · 推荐排序打分口径锁。 */

describe('rankCandidates：加权打分排序', () => {
  it('加权和除以权重和 → 高分在前', () => {
    const cands: ScoredCandidate[] = [
      { id: 'a', label: '甲', features: [{ name: 'x', value: 0.9, weight: 0.5 }, { name: 'y', value: 0.9, weight: 0.5 }] },
      { id: 'b', label: '乙', features: [{ name: 'x', value: 0.2, weight: 0.5 }, { name: 'y', value: 0.2, weight: 0.5 }] },
    ];
    const r = rankCandidates(cands);
    assert.equal(r[0].id, 'a');
    assert.equal(r[0].score, 0.9);
    assert.equal(r[1].score, 0.2);
  });
  it('缺失特征不参与、剩余权重重新归一', () => {
    // 只有 x 有值(1.0,w=.5)，y 缺失 → score = 1.0（不是 0.5）
    const cands: ScoredCandidate[] = [
      { id: 'a', label: '甲', features: [{ name: 'x', value: 1, weight: 0.5 }, { name: 'y', value: null, weight: 0.5 }] },
    ];
    const r = rankCandidates(cands);
    assert.equal(r[0].score, 1);
    assert.deepEqual(r[0].usedFeatures, ['x']);
    assert.deepEqual(r[0].missingFeatures, ['y']);
  });
  it('全缺失 → score 0、usedFeatures 空、排最后', () => {
    const cands: ScoredCandidate[] = [
      { id: 'a', label: '甲', features: [{ name: 'x', value: null, weight: 1 }] },
      { id: 'b', label: '乙', features: [{ name: 'x', value: 0.1, weight: 1 }] },
    ];
    const r = rankCandidates(cands);
    assert.equal(r[1].id, 'a');
    assert.equal(r[1].score, 0);
    assert.deepEqual(r[1].usedFeatures, []);
  });
  it('分值夹紧到 0..1（脏数据不带偏排序）', () => {
    const r = rankCandidates([{ id: 'a', label: '甲', features: [{ name: 'x', value: 5, weight: 1 }] }]);
    assert.equal(r[0].score, 1);
  });
  it('同分按缺失少优先，再按 id 稳定', () => {
    const cands: ScoredCandidate[] = [
      { id: 'b', label: '乙', features: [{ name: 'x', value: 0.5, weight: 1 }, { name: 'y', value: null, weight: 1 }] },
      { id: 'a', label: '甲', features: [{ name: 'x', value: 0.5, weight: 1 }] },
    ];
    const r = rankCandidates(cands);
    // a 无缺失、b 缺 y → a 排前
    assert.equal(r[0].id, 'a');
  });
  it('权重<=0 的特征被忽略', () => {
    const r = rankCandidates([{ id: 'a', label: '甲', features: [{ name: 'x', value: 1, weight: 0 }] }]);
    assert.equal(r[0].score, 0);
    assert.ok(r[0].missingFeatures.includes('x'));
  });
  it('默认供应商权重和 = 1', () => {
    const sum = Object.values(SUPPLIER_RECOMMEND_WEIGHTS).reduce((a, b) => a + b, 0);
    assert.ok(Math.abs(sum - 1) < 1e-9);
  });
  it('确定性：同输入同输出', () => {
    const cands: ScoredCandidate[] = [{ id: 'a', label: '甲', features: [{ name: 'x', value: 0.42, weight: 1 }] }];
    assert.deepEqual(rankCandidates(cands), rankCandidates(cands));
  });
});