/**
 * Reciprocal Rank Fusion（**零依赖纯函数**）：把多路召回（向量 / 关键词）的**排名**融合成
 * 一个综合排名，用于混合检索。
 *
 * 为什么用 RRF 而不是加权分数相加：向量余弦分与 BM25/关键词分的**量纲不可比**，
 * 加权相加要先做归一，而归一又会放大小样本噪声。RRF 只看排名（`score = Σ 1/(k + rank)`），
 * 天然免归一、对量纲不敏感，是混合检索的事实标准做法。
 *
 * `k` 默认 60（Cormack 2009 的经验值，业界通用）；rank 从 1 起。
 * 输入是多路的 id 有序列表（越靠前越相关），输出按融合分降序的 id 列表 + 各 id 的贡献明细。
 */

export interface RankedList {
  /** 这一路召回的有序 id（越前越相关）；可带来源标签便于诊断 */
  source?: string;
  ids: string[];
}

export interface RrfOptions {
  /** RRF 常数 k（默认 60）：越大越平滑、越看重「多路都出现」而非「单路排第一」 */
  k?: number;
  /** 只保留融合后前 N 条（0/未传 = 不截断） */
  limit?: number;
}

export interface RrfHit {
  id: string;
  /** 融合分 = Σ 1/(k + rank) */
  score: number;
  /** 各路里的排名（便于诊断：为什么它高） */
  ranks: Array<{ source: string; rank: number }>;
}

/**
 * 多路排名融合。同一 id 在越多的路、越靠前出现，融合分越高。
 * 空输入 → 空输出（不抛错）。
 */
export function reciprocalRankFusion(lists: RankedList[], opts: RrfOptions = {}): RrfHit[] {
  const k = Number.isFinite(opts.k) && (opts.k as number) > 0 ? (opts.k as number) : 60;
  const acc = new Map<string, RrfHit>();
  for (let li = 0; li < lists.length; li++) {
    const list = lists[li];
    const source = list.source ?? `list${li}`;
    const seen = new Set<string>();
    for (let rank = 0; rank < list.ids.length; rank++) {
      const id = list.ids[rank];
      if (!id || seen.has(id)) continue; // 同一路里的重复 id 只算最靠前那次
      seen.add(id);
      const r = rank + 1; // rank 从 1 起
      const add = 1 / (k + r);
      let hit = acc.get(id);
      if (!hit) {
        hit = { id, score: 0, ranks: [] };
        acc.set(id, hit);
      }
      hit.score += add;
      hit.ranks.push({ source, rank: r });
    }
  }
  let out = [...acc.values()].sort((a, b) => b.score - a.score || a.id.localeCompare(b.id));
  if (opts.limit && opts.limit > 0) out = out.slice(0, opts.limit);
  return out;
}
