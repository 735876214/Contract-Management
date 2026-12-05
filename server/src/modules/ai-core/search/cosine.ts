/**
 * 余弦相似度与向量工具（**零依赖纯函数**：只用 number[]，可被 `server/test/*.spec.mts`
 * 用 Node 原生类型擦除直接加载）。
 *
 * 用途：向量检索（列 5 语义搜索 / 列 6 以图搜物）的排序依据。库里用 pgvector 的
 * `<=>`（余弦距离）在 SQL 侧做 ANN 粗筛，这里提供**同一口径**的 JS 实现——
 * 一是给单测一个不依赖 DB 的真值，二是小数据集/回填校验时可内存重排。
 *
 * 口径约定：
 * - 相似度 = 余弦（1 = 完全同向，0 = 正交，-1 = 相反）；**距离 = 1 - 相似度**（与 pgvector 一致）。
 * - 空向量 / 维度不一致 → 返回 0 相似度（不抛错：一条坏数据不该让整次检索 500）。
 * - 零向量（全 0）无方向，相似度记 0（避免 0/0）。
 */

/** 点积 */
export function dot(a: number[], b: number[]): number {
  const n = Math.min(a.length, b.length);
  let s = 0;
  for (let i = 0; i < n; i++) s += a[i] * b[i];
  return s;
}

/** L2 范数 */
export function norm(a: number[]): number {
  let s = 0;
  for (let i = 0; i < a.length; i++) s += a[i] * a[i];
  return Math.sqrt(s);
}

/**
 * 余弦相似度。维度不一致或任一为零向量 → 0。
 * 只比较前 min(len) 维（容错），但维度不一致本身说明数据有问题，调用方应优先保证等长。
 */
export function cosineSimilarity(a: number[], b: number[]): number {
  if (!Array.isArray(a) || !Array.isArray(b) || a.length === 0 || b.length === 0) return 0;
  const na = norm(a);
  const nb = norm(b);
  if (na === 0 || nb === 0) return 0;
  return dot(a, b) / (na * nb);
}

/** 余弦距离 = 1 - 余弦相似度（与 pgvector `<=>` 同向，越小越近） */
export function cosineDistance(a: number[], b: number[]): number {
  return 1 - cosineSimilarity(a, b);
}

/** 把向量归一化为单位向量（写库前可选，归一后点积即余弦，省一次除法）；零向量原样返回 */
export function normalize(a: number[]): number[] {
  const n = norm(a);
  if (n === 0) return a.slice();
  return a.map((x) => x / n);
}
