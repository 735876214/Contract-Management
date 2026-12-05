import { Injectable } from '@nestjs/common';
import { PrismaClient } from '@prisma/client';
import { AiSettingService } from '../ai-setting.service.ts';
import { aiEmbeddingEnabled } from '../ai-config.ts';
import { embedText, LlmError } from '../llm-client.ts';
import { reciprocalRankFusion } from './rrf.ts';

/**
 * **向量检索**（阶段 0 / pgvector 底座）——只读取数唯一入口。
 *
 * 检索流程（混合检索）：
 * 1. 查询文本向量化（embedText）；
 * 2. pgvector ANN：`ORDER BY vector <=> $query` 做余弦近邻粗筛（先按 projectId+source 过滤，
 *    命中 HNSW 索引）；
 * 3. （可选）关键词路径：同过滤条件下按 `content ILIKE` 召回，与向量路用 RRF 融合。
 *
 * 铁律：
 * - **只读**：不写任何表；**显式 projectId**：绝不跨项目。
 * - **可降级**：未配向量能力 → 直接用关键词路径（语义排序退化为关键词相关度）；
 *   两条路径都不可用 → 返回空并说明（不抛错）。
 * - **来源域限定**：`source` 必填，避免把合同、供应商混在一个空间里排序。
 */

/** 单次请求的候选上限（防一次把整库拉进内存；HNSW 索引下 top-k 很快） */
const MAX_CANDIDATES = 200;

export interface VectorSearchParams {
  projectId: string;
  /** 来源域（必填）：contract / supplier / material / settlement … */
  source: string;
  /** 查询文本 */
  query: string;
  /** 返回条数（默认 10，上限 MAX_CANDIDATES） */
  limit?: number;
  /** 关键词路权重是否启用（默认 true：向量 + 关键词混合） */
  hybrid?: boolean;
}

export interface VectorSearchHit {
  refId: string;
  chunk: number;
  content: string;
  /** 余弦相似度（1 = 最近）；关键词命中但无向量时为 null */
  similarity: number | null;
  /** RRF 融合分（混合模式）；纯向量模式等于 1/(60+rank) 便于排序 */
  score: number;
  /** 命中来源：vector / keyword / both */
  via: 'vector' | 'keyword' | 'both';
}

export interface VectorSearchResult {
  hits: VectorSearchHit[];
  /** 本次是否走了向量（false = 降级为关键词） */
  vectorUsed: boolean;
  /** 说明（降级原因等，便于前端提示） */
  note?: string;
}

interface RawRow {
  refId: string;
  chunk: number;
  content: string;
  similarity: number | null;
}

@Injectable()
export class VectorSearchService {
  constructor(
    private readonly prisma: PrismaClient,
    private readonly setting: AiSettingService,
  ) {}

  async search(params: VectorSearchParams, fetchImpl: typeof fetch = globalThis.fetch): Promise<VectorSearchResult> {
    const projectId = String(params.projectId ?? '').trim();
    const source = String(params.source ?? '').trim();
    const query = String(params.query ?? '').trim();
    if (!projectId || !source || !query) {
      return { hits: [], vectorUsed: false, note: 'projectId / source / query 不能为空' };
    }
    const limit = Math.min(MAX_CANDIDATES, Math.max(1, Number(params.limit) || 10));
    // 候选取 4x，供 RRF 融合后有足够料；最终再按 limit 截断
    const candLimit = Math.min(MAX_CANDIDATES, limit * 4);
    const hybrid = params.hybrid !== false;

    const cfg = await this.setting.resolve();
    const canVector = aiEmbeddingEnabled(cfg);

    const vectorRows: RawRow[] = [];
    let vectorUsed = false;
    let note: string | undefined;

    if (canVector) {
      try {
        const [qvec] = await embedText(
          fetchImpl,
          { baseUrl: cfg.baseUrl, apiKey: cfg.apiKey, model: cfg.embeddingModel, timeoutMs: cfg.timeoutMs, dim: cfg.embeddingDim },
          query,
        );
        if (qvec && qvec.length === cfg.embeddingDim) {
          const vecLiteral = `[${qvec.join(',')}]`;
          // 只读：先按项目+来源过滤（走 btree 索引），再按余弦距离排序（走 HNSW）
          const rows = await this.prisma.$queryRawUnsafe<RawRow[]>(
            `SELECT "refId","chunk","content", 1 - ("vector" <=> $1::vector) AS similarity
             FROM "AiEmbedding"
             WHERE "projectId"=$2 AND "source"=$3 AND "model"=$4
             ORDER BY "vector" <=> $1::vector
             LIMIT $5`,
            vecLiteral,
            projectId,
            source,
            cfg.embeddingModel,
            candLimit,
          );
          vectorRows.push(...rows);
          vectorUsed = true;
        }
      } catch (e: any) {
        note = `向量检索失败，已降级为关键词：${e instanceof LlmError ? e.message : e?.message || e}`;
      }
    } else {
      note = '未配置 embedding 模型，语义检索已降级为关键词';
    }

    // 关键词路（向量不可用或混合模式下都跑）
    let keywordRows: RawRow[] = [];
    if (hybrid || !vectorUsed) {
      keywordRows = await this.prisma.$queryRawUnsafe<RawRow[]>(
        `SELECT "refId","chunk","content", NULL::float8 AS similarity
         FROM "AiEmbedding"
         WHERE "projectId"=$1 AND "source"=$2 AND "content" ILIKE $3
         ORDER BY length("content") ASC
         LIMIT $4`,
        projectId,
        source,
        `%${query.replace(/[%_]/g, (m) => '\\' + m)}%`,
        candLimit,
      );
    }

    // 组装命中：向量路按 similarity 给分，关键词路按名次给分，两路 RRF 融合
    const vecIds = vectorRows.map((r) => `${r.refId}#${r.chunk}`);
    const kwIds = keywordRows.map((r) => `${r.refId}#${r.chunk}`);
    const fused = reciprocalRankFusion(
      [
        { source: 'vector', ids: vecIds },
        { source: 'keyword', ids: kwIds },
      ],
      { limit },
    );

    const byKey = new Map<string, RawRow>();
    for (const r of vectorRows) byKey.set(`${r.refId}#${r.chunk}`, r);
    for (const r of keywordRows) if (!byKey.has(`${r.refId}#${r.chunk}`)) byKey.set(`${r.refId}#${r.chunk}`, r);

    const hits: VectorSearchHit[] = [];
    for (const f of fused) {
      const row = byKey.get(f.id);
      if (!row) continue;
      const inVec = f.ranks.some((x) => x.source === 'vector');
      const inKw = f.ranks.some((x) => x.source === 'keyword');
      const via: VectorSearchHit['via'] = inVec && inKw ? 'both' : inVec ? 'vector' : 'keyword';
      const sim = row.similarity == null ? null : Number(row.similarity);
      hits.push({ refId: row.refId, chunk: row.chunk, content: row.content, similarity: sim, score: f.score, via });
    }

    return { hits, vectorUsed, note };
  }
}
