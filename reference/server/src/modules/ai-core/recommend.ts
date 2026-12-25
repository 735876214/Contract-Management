/**
 * AI 推荐排序（矩阵列 10）—— **纯函数打分，不含模型**。
 *
 * == 定位 ==
 * 列 10 的"推荐排序"（供应商推荐 / 替代物料 / 询价对象 / 合同范本 / 风险处置建议）
 * 本质是"按可解释的规则特征给候选打分、再排序"。若交给模型排序，结果不可复现、不可对账，
 * 所以这一层**完全用规则打分**：每个特征都有明确权重，最终分是加权和，名次可逐项复核。
 * 模型最多把"为什么推荐它"说成人话（在 prompt 层），不参与排序本身。
 *
 * 阶段 3 口径：先做"规则打分"（本文件）；后续如需语义相似度，再把 embedding 相似度当作
 * 一个**额外特征**并入权重（不改本文件结构，只在 `ScoreFeature` 里加一项）。
 *
 * 打分特征统一归一化到 0..1，权重和 = 1，最终分 0..1；缺失特征按"中性 0.5"或"不参与"处理，
 * 具体由调用方构造 `features` 时决定（本文件只做加权与排序）。
 */

/** 一个候选的一条特征：原始值已由调用方归一化到 0..1（越小越差越大越好） */
export interface ScoreFeature {
  /** 特征名（展示与调试用，如"历史履约""报价竞争力""合作年限"） */
  name: string;
  /** 归一化分值 0..1（null = 该特征缺失，不参与加权） */
  value: number | null;
  /** 权重（>0；缺失特征不贡献，剩余权重自动重新归一） */
  weight: number;
}

/** 一个候选（供应商 / 物料 / 范本…） */
export interface ScoredCandidate {
  /** 候选标识 */
  id: string;
  /** 展示名 */
  label: string;
  /** 各特征 */
  features: ScoreFeature[];
}

/** 打分结果 */
export interface RankedCandidate {
  id: string;
  label: string;
  /** 最终加权分 0..1 */
  score: number;
  /** 实际参与加权的特征名（缺失的不列） */
  usedFeatures: string[];
  /** 缺失（value=null）的特征名 */
  missingFeatures: string[];
  /** 原始分项（name → value），便于前端展示"为什么推荐" */
  breakdown: Record<string, number>;
}

/**
 * 给一组候选打分并排序（分高在前；同分按 id 稳定排序）。
 *
 * - 某候选所有特征都缺失 → score=0 且 usedFeatures 为空（依然出现在结果里，但排最后，
 *   前端应提示"信息不足"，而不是当作"最差"）；
 * - 权重在**每个候选内部**按"有值的特征"重新归一（不用固定权重和，允许候选之间特征缺失不同）；
 * - 分值超出 0..1 会被夹紧（防调用方传脏数据把排序带偏）。
 */
export function rankCandidates(candidates: ScoredCandidate[]): RankedCandidate[] {
  const ranked: RankedCandidate[] = candidates.map((c) => {
    let weighted = 0;
    let weightSum = 0;
    const usedFeatures: string[] = [];
    const missingFeatures: string[] = [];
    const breakdown: Record<string, number> = {};
    for (const f of c.features) {
      const w = Number(f.weight);
      if (!Number.isFinite(w) || w <= 0) {
        missingFeatures.push(f.name);
        continue;
      }
      if (f.value === null || f.value === undefined || !Number.isFinite(f.value)) {
        missingFeatures.push(f.name);
        continue;
      }
      const v = Math.max(0, Math.min(1, f.value));
      weighted += v * w;
      weightSum += w;
      usedFeatures.push(f.name);
      breakdown[f.name] = round4(v);
    }
    const score = weightSum > 0 ? round4(weighted / weightSum) : 0;
    return { id: c.id, label: c.label, score, usedFeatures, missingFeatures, breakdown };
  });

  return ranked.sort((a, b) => {
    if (b.score !== a.score) return b.score - a.score;
    // 用信息更全的排前（同分时缺失少的更可信），再按 id 稳定
    if (a.missingFeatures.length !== b.missingFeatures.length) return a.missingFeatures.length - b.missingFeatures.length;
    return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
  });
}

function round4(n: number): number {
  return Math.round(n * 10000) / 10000;
}

/**
 * **供应商默认推荐特征权重**（单一事实源，前端/提示词共用）。
 * 说明：这些权重是**业务口径默认值**，可被系统参数覆盖（后续工单）；此处先给保守默认。
 */
export const SUPPLIER_RECOMMEND_WEIGHTS = {
  /** 历史履约（按时交付/无违约，0..1） */
  fulfillment: 0.35,
  /** 报价竞争力（相对最低价，0..1，1=最低价） */
  price: 0.3,
  /** 合作年限/合作次数（老客户优先） */
  history: 0.2,
  /** 主数据完整度（银行/法人/联系方式齐全比例） */
  completeness: 0.15,
} as const;
