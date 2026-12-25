import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { cosineSimilarity, cosineDistance, norm, normalize, dot } from '../src/modules/ai-core/search/cosine.ts';
import { reciprocalRankFusion } from '../src/modules/ai-core/search/rrf.ts';

/**
 * 阶段 0 向量底座：余弦相似度 + Reciprocal Rank Fusion 的口径锁。
 *
 * 这两条是混合检索的排序核心（列 5 语义搜索 / 列 6 以图搜物），必须在无 DB 的纯函数层锁死，
 * 否则换实现/换维度时排序会悄悄变，却没有任何测试能发现。
 */

describe('cosineSimilarity：余弦相似度', () => {
  it('同向 → 1', () => {
    assert.equal(cosineSimilarity([1, 0, 0], [1, 0, 0]), 1);
    assert.equal(cosineSimilarity([1, 2, 3], [2, 4, 6]), 1, '缩放不改变方向');
  });
  it('正交 → 0', () => {
    assert.equal(cosineSimilarity([1, 0], [0, 1]), 0);
  });
  it('反向 → -1', () => {
    assert.equal(cosineSimilarity([1, 0], [-1, 0]), -1);
  });
  it('零向量 → 0（不 0/0、不抛错）', () => {
    assert.equal(cosineSimilarity([0, 0, 0], [1, 2, 3]), 0);
  });
  it('空向量 → 0', () => {
    assert.equal(cosineSimilarity([], [1]), 0);
  });
  it('维度不一致 → 只比较前 min 维（容错，不抛错）', () => {
    // a=[1,0,0] b=[1,0,7] 前两维一致：dot=1, |a|=1, |b|=sqrt(1+0+49)... 实际按 min(3,3)
    // 用真正不同长度：[1,0] 与 [1,0,0] → min=2：dot=1,na=1,nb=1 → 1
    assert.equal(cosineSimilarity([1, 0], [1, 0, 0]), 1);
  });
});

describe('cosineDistance：余弦距离 = 1 - 相似度（与 pgvector <=> 同向）', () => {
  it('同向距离为 0', () => {
    assert.equal(cosineDistance([1, 2, 3], [1, 2, 3]), 0);
  });
  it('正交距离为 1', () => {
    assert.equal(cosineDistance([1, 0], [0, 1]), 1);
  });
});

describe('norm / normalize / dot', () => {
  it('dot 点积', () => {
    assert.equal(dot([1, 2, 3], [4, 5, 6]), 32);
  });
  it('norm = 各分量平方和开方', () => {
    assert.equal(norm([3, 4]), 5);
  });
  it('normalize 后范数为 1', () => {
    const v = normalize([3, 4]);
    assert.ok(Math.abs(norm(v) - 1) < 1e-12);
  });
  it('零向量 normalize 原样返回（不 NaN）', () => {
    assert.deepEqual(normalize([0, 0]), [0, 0]);
  });
});

describe('reciprocalRankFusion：多路排名融合', () => {
  it('两路都排第一 → 融合分最高', () => {
    const r = reciprocalRankFusion([
      { source: 'vector', ids: ['a', 'b', 'c'] },
      { source: 'keyword', ids: ['a', 'c', 'b'] },
    ]);
    assert.equal(r[0].id, 'a');
    // a = 1/(60+1)+1/(60+1)；b = 1/(60+2)+1/(60+3)；c = 1/(60+3)+1/(60+2)
    assert.ok(r[0].score > r[1].score);
  });
  it('默认 k=60：单路第一得 1/61', () => {
    const r = reciprocalRankFusion([{ ids: ['x'] }]);
    assert.ok(Math.abs(r[0].score - 1 / 61) < 1e-12);
  });
  it('多路都出现优于单路第一（RRF 的要点）', () => {
    // a 只在 list1 第一；b 在两路都第二 → b 融合分应高于 a
    const r = reciprocalRankFusion([
      { source: 'l1', ids: ['a', 'b'] },
      { source: 'l2', ids: ['b'] },
    ]);
    const a = r.find((x) => x.id === 'a')!;
    const b = r.find((x) => x.id === 'b')!;
    assert.ok(b.score > a.score, '两路都出现的 b 应高于单路第一的 a');
  });
  it('同一路里的重复 id 只算最靠前一次', () => {
    const r = reciprocalRankFusion([{ ids: ['a', 'a', 'a'] }]);
    assert.equal(r.length, 1);
    assert.equal(r[0].ranks.length, 1);
    assert.ok(Math.abs(r[0].score - 1 / 61) < 1e-12);
  });
  it('limit 截断', () => {
    const r = reciprocalRankFusion([{ ids: ['a', 'b', 'c', 'd'] }], { limit: 2 });
    assert.equal(r.length, 2);
  });
  it('空输入 → 空输出', () => {
    assert.deepEqual(reciprocalRankFusion([]), []);
    assert.deepEqual(reciprocalRankFusion([{ ids: [] }]), []);
  });
  it('raks 明细记录各路排名', () => {
    const r = reciprocalRankFusion([
      { source: 'v', ids: ['a'] },
      { source: 'k', ids: ['b', 'a'] },
    ]);
    const a = r.find((x) => x.id === 'a')!;
    assert.deepEqual(a.ranks.map((x) => x.source).sort(), ['k', 'v']);
    assert.equal(a.ranks.find((x) => x.source === 'k')!.rank, 2);
  });
});
