import { Injectable } from "@nestjs/common";
import { PrismaClient } from "@prisma/client";
import { assertPermission } from "../../../common/utils/assert-permission.ts";
import { VectorSearchService } from "../../ai-core/search/vector-search.service.ts";
import { EmbeddingStoreService } from "../../ai-core/search/embedding-store.service.ts";
import { buildProfile, type ProfileSummary } from "../../ai-core/profile.ts";
import { forecastNext, FORECAST_METHODS, type ForecastPoint, type ForecastMethod } from "../../ai-core/forecast.ts";
import { centsToYuan, moneyToCents } from "../../ai-core/common/money.ts";
import {
  loadSupplierProfileFacts,
  loadSettlementMonthlySeries,
} from "../../../query/index.ts";

/**
 * AI 底座能力服务（阶段 2）：语义检索（列 5）、供应商画像（列 7）、结算预测（列 8）。
 *
 * 全部**只读**（唯一写路径是检索索引回填，写的是底座自有的 AiEmbedding，见 EmbeddingStoreService）；
 * 取数走 query 层、聚合/预测走 ai-core 纯函数、向量检索走 VectorSearchService，本服务只做编排。
 * AI 关闭 / 未配 embedding 时优雅降级（检索退关键词、画像/预测不依赖模型照常可用）。
 */
@Injectable()
export class AiBaseService {
  constructor(
    private prisma: PrismaClient,
    private search: VectorSearchService,
    private embedding: EmbeddingStoreService,
  ) {}

  /** 语义检索（列 5）：向量 + 关键词混合，按 source 域限定，显式 projectId */
  async semanticSearch(params: { source?: string; query?: string; limit?: number }, projectId: string, user: any) {
    assertPermission(user, "contract:view", "语义检索会暴露业务单据内容，需要「合同-查看」权限");
    const source = String(params.source ?? "").trim();
    const query = String(params.query ?? "").trim();
    if (!source || !query) return { hits: [], vectorUsed: false, note: "source / query 不能为空" };
    return this.search.search({ projectId, source, query, limit: params.limit });
  }

  /**
   * 索引回填（列 5/6）：把指定来源域的业务文本重新向量化写入 AiEmbedding。
   * 当前支持 source=supplier（供应商名称画像）。写的是底座自有表，不碰业务表。
   * 未配向量能力 → 跳过并说明（不抛错）。
   */
  async reindex(params: { source?: string }, projectId: string, user: any) {
    assertPermission(user, "system:config", "索引回填会写入向量底座，需要系统配置权限");
    const source = String(params.source ?? "supplier").trim();
    if (source === "supplier") {
      const facts = await loadSupplierProfileFacts(this.prisma, projectId);
      const items = facts
        .filter((f) => f.key && f.label)
        .map((f) => ({ projectId, source: "supplier", refId: f.key, chunk: 0, content: String(f.label) }));
      const res = await this.embedding.upsertBatch(items);
      return { source, total: items.length, ...res };
    }
    return { source, total: 0, written: false, count: 0, skippedReason: `不支持的来源域：${source}` };
  }

  /** 供应商签约额画像（列 7）：纯聚合，不需要模型 */
  async supplierProfile(params: { limit?: number; sortBy?: "amount" | "count" | "key" }, projectId: string, user: any): Promise<ProfileSummary & { generatedAt: string }> {
    assertPermission(user, "contract:view", "供应商画像会暴露合同金额，需要「合同-查看」权限");
    const facts = await loadSupplierProfileFacts(this.prisma, projectId);
    const summary = buildProfile(facts, { sortBy: params.sortBy ?? "amount", limit: params.limit });
    return { ...summary, generatedAt: new Date().toISOString() };
  }

  /**
   * 结算额趋势预测（列 8）：确定性统计预测（默认线性趋势），把月度结算净额按时间排序后外推下一期。
   * 返回下一期预测值（元字符串）+ 方法 + 置信度 + 样本数；无数据时返回 note（不吐假 0）。
   */
  async settlementForecast(params: { method?: ForecastMethod; window?: number; period?: number }, projectId: string, user: any) {
    assertPermission(user, "contract:view", "结算预测会暴露结算金额，需要「合同-查看」权限");
    const facts = await loadSettlementMonthlySeries(this.prisma, projectId);
    // 按结算月聚合成有序序列（缺月不做插值，交由预测函数按原始下标处理）
    const byMonth = new Map<string, bigint>();
    for (const f of facts) {
      const d = f.date instanceof Date ? f.date : f.date ? new Date(f.date as any) : null;
      if (!d || isNaN(d.getTime())) continue;
      const key = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}`;
      const cents = moneyToCents(f.amount) ?? 0n;
      byMonth.set(key, (byMonth.get(key) ?? 0n) + cents);
    }
    const months = [...byMonth.keys()].sort();
    const seriesYuan = months.map((m) => Number(byMonth.get(m)!) / 100);
    const point = forecastNext(seriesYuan, params.method ?? FORECAST_METHODS.LINEAR_TREND, { window: params.window, period: params.period });
    if (!point) {
      return { generatedAt: new Date().toISOString(), months: months.length, forecast: null, note: "没有可用的结算数据，无法预测（不能视作「预测为 0」）" };
    }
    return {
      generatedAt: new Date().toISOString(),
      months: months.length,
      history: months.map((m) => ({ month: m, amount: centsToYuan(byMonth.get(m)!) })),
      forecast: { ...point, valueYuan: point.value.toFixed(2) } as ForecastPoint & { valueYuan: string },
    };
  }
}