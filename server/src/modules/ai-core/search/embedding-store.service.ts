import { Injectable, Logger } from '@nestjs/common';
import { PrismaClient } from '@prisma/client';
import { AiSettingService } from '../ai-setting.service.ts';
import { aiEmbeddingEnabled } from '../ai-config.ts';
import { embedText } from '../llm-client.ts';

/**
 * **向量存储**（阶段 0 / pgvector 底座）——写路径唯一入口。
 *
 * 职责：把一条业务文本块向量化后写入 `AiEmbedding`（`$executeRaw` 直接写 vector 列，
 * 因为 Prisma 读不到 `Unsupported("vector")` 字段）。检索在 `VectorSearchService`。
 *
 * 设计边界（沿用全仓铁律）：
 * - **显式 projectId**：写入与检索都必须带项目，不存在"跨项目灌向量"。
 * - **只读服务消费**：语义检索本身不写业务表；本服务的写入只针对底座自有的 `AiEmbedding`。
 * - **可降级**：未配 embedding 模型 / AI 关闭时，`upsertText` 直接跳过（返回 skipped），
 *   检索侧据 `aiEmbeddingEnabled` 回退关键词路径——AI 是纯增量能力，缺失不影响主流程。
 * - **分批**：`upsertBatch` 按批调 embedding 上游，减少往返；单批条数走常量。
 */

const EMBED_BATCH = 16; // 单次 /v1/embeddings 的文本条数上限（多数上游支持更大，取保守值）

/** 写入一条待向量化的文本块（供业务回填/增量同步调用） */
export interface EmbeddingUpsert {
  projectId: string;
  /** 来源域：contract / supplier / material / settlement … */
  source: string;
  /** 源记录主键 */
  refId: string;
  /** 文本块序号（长文分段；短记录 0） */
  chunk?: number;
  /** 原文 */
  content: string;
}

export interface UpsertResult {
  /** 是否真的写了向量（false = 未配向量能力，已跳过） */
  written: boolean;
  /** 写入/更新的行数 */
  count: number;
  /** 跳过原因（written=false 时有值） */
  skippedReason?: string;
}

@Injectable()
export class EmbeddingStoreService {
  private readonly logger = new Logger(EmbeddingStoreService.name);
  constructor(
    private readonly prisma: PrismaClient,
    private readonly setting: AiSettingService,
  ) {}

  /**
   * 批量写入/更新（upsert）。同一 (projectId, source, refId, chunk, model) 覆盖旧向量。
   * 未配向量能力 → 全部跳过（written=false），不抛错（AI 纯增量，缺失不阻塞业务）。
   */
  async upsertBatch(items: EmbeddingUpsert[], fetchImpl: typeof fetch = globalThis.fetch): Promise<UpsertResult> {
    const cfg = await this.setting.resolve();
    if (!aiEmbeddingEnabled(cfg)) {
      return { written: false, count: 0, skippedReason: '未配置 embedding 模型或 AI 未启用' };
    }
    const model = cfg.embeddingModel;
    const dim = cfg.embeddingDim;
    const clean = items.filter((x) => x.projectId && x.source && x.refId && String(x.content ?? '').trim());
    if (clean.length === 0) return { written: false, count: 0, skippedReason: '没有有效文本块' };

    let total = 0;
    for (let i = 0; i < clean.length; i += EMBED_BATCH) {
      const batch = clean.slice(i, i + EMBED_BATCH);
      let vecs: number[][];
      try {
        vecs = await embedText(fetchImpl, { baseUrl: cfg.baseUrl, apiKey: cfg.apiKey, model, timeoutMs: cfg.timeoutMs, dim }, batch.map((b) => b.content));
      } catch (e: any) {
        // 向量化失败只记日志、不抛：调用方（回填/增量同步）不该因上游抖动而整批失败
        this.logger.warn(`向量化失败，跳过本批 ${batch.length} 条：${e?.message || e}`);
        continue;
      }
      for (let j = 0; j < batch.length; j++) {
        const it = batch[j];
        const vec = vecs[j];
        if (!vec || vec.length !== dim) continue;
        const chunk = Number.isFinite(it.chunk as number) ? (it.chunk as number) : 0;
        // vector 列只能以 '[..]' 字符串 + ::vector 转换写入（Prisma 不认 vector 类型）
        const vecLiteral = `[${vec.join(',')}]`;
        await this.prisma.$executeRawUnsafe(
          `INSERT INTO "AiEmbedding" ("id","projectId","source","refId","chunk","content","model","dim","vector","createdAt","updatedAt")
           VALUES (gen_random_uuid()::text, $1, $2, $3, $4, $5, $6, $7, $8::vector, now(), now())
           ON CONFLICT ("projectId","source","refId","chunk","model")
           DO UPDATE SET "content"=EXCLUDED."content", "vector"=EXCLUDED."vector", "dim"=EXCLUDED."dim", "updatedAt"=now()`,
          it.projectId,
          it.source,
          it.refId,
          chunk,
          String(it.content),
          model,
          dim,
          vecLiteral,
        );
        total++;
      }
    }
    return { written: true, count: total };
  }

  /** 单条便捷入口 */
  async upsertText(item: EmbeddingUpsert, fetchImpl: typeof fetch = globalThis.fetch): Promise<UpsertResult> {
    return this.upsertBatch([item], fetchImpl);
  }

  /** 删除某项目的某来源（重灌前清场用）；只删底座自有表 */
  async deleteBySource(projectId: string, source: string): Promise<number> {
    const r = await this.prisma.$executeRawUnsafe(
      `DELETE FROM "AiEmbedding" WHERE "projectId"=$1 AND "source"=$2`,
      projectId,
      source,
    );
    return Number(r) || 0;
  }
}
