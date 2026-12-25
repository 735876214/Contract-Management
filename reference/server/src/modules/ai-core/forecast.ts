/**
 * 阶段 0 · 预测底座（矩阵列 8 预测类共用）—— **确定性统计预测，纯函数**。
 *
 * == 红线：只做"可对账"的统计预测，不引第三方 ML 服务 ==
 * 矩阵列 8 有大量"供货趋势 / 需求趋势 / 价格趋势 / 办理周期 / 到货预测 / 应付预测"。
 * 这些如果交给模型"猜一个数"，就会违反本项目最硬的约束——**数字必须可对账**。
 * 所以预测只做三种**确定性**方法，每个结果都能复算：
 *   ① 移动平均（moving average）：稳、抗噪声，适合波动小的序列；
 *   ② 线性趋势（least-squares trend）：抓单调上升/下降，外推下一期；
 *   ③ 季节性分解（additive seasonal）：按固定周期（如月→季）剔除季节影响后预测。
 *
 * 所有函数只接收 number[]（调用方把事实层的数按时间排好序传进来），只输出数字与置信信息，
 * **不碰 DB、不碰模型、不碰时间类型**——时间对齐是调用方（service/query）的事。
 *
 * 缺口处理：序列里允许 null（缺月/缺期）。各方法对 null 的取舍写在函数注释里，
 * 且 **不会把 null 当 0**（那会把"没数据"预测成"销量归零"）。
 */

/** 预测方法码 */
export const FORECAST_METHODS = {
  MOVING_AVERAGE: 'MOVING_AVERAGE',
  LINEAR_TREND: 'LINEAR_TREND',
  SEASONAL: 'SEASONAL',
} as const;
export type ForecastMethod = (typeof FORECAST_METHODS)[keyof typeof FORECAST_METHODS];

/** 一期预测结果 */
export interface ForecastPoint {
  /** 下一期的预测值（保留原始量纲；调用方负责单位与舍入） */
  value: number;
  /** 采用的方法 */
  method: ForecastMethod;
  /** 用于计算的既有样本数（不含 null） */
  samples: number;
  /**
   * 拟合优度 / 可信度（0..1）。线性趋势用 R²；移动平均与季节分解用"1 - 归一化残差"。
   * 样本太少（< 2）或方差为 0 时给 1（完全可解释）或 0（无法拟合），由各函数注明。
   */
  confidence: number;
}

/** 去掉 null 后的有效值 + 其原始下标（保留间隔语义给趋势外推用） */
function cleaned(series: Array<number | null>): { idx: number[]; vals: number[] } {
  const idx: number[] = [];
  const vals: number[] = [];
  series.forEach((v, i) => {
    if (v !== null && v !== undefined && Number.isFinite(v)) {
      idx.push(i);
      vals.push(v as number);
    }
  });
  return { idx, vals };
}

/**
 * **移动平均预测**：下一期 = 最近 `window` 个有效值的算术平均。
 * - null 跳过（不算 0）；有效样本 < window 时用全部有效样本；
 * - 无任何有效值 → 返回 null（调用方据此显示"数据不足"，绝不吐一个假 0）。
 * - 置信度：有效样本越接近 window 越可信（samples/window，封顶 1）；全窗齐备且方差小则接近 1。
 */
export function movingAverageForecast(series: Array<number | null>, window = 3): ForecastPoint | null {
  const { vals } = cleaned(series);
  if (!vals.length) return null;
  const w = Math.max(1, Math.floor(window));
  const tail = vals.slice(-w);
  const mean = tail.reduce((a, b) => a + b, 0) / tail.length;
  // 置信度：样本覆盖率 × 稳定性（1 - 变异系数，夹到 0..1）
  const coverage = Math.min(1, tail.length / w);
  const m = mean;
  const variance = tail.reduce((a, b) => a + (b - m) * (b - m), 0) / tail.length;
  const sd = Math.sqrt(variance);
  const cv = m !== 0 ? Math.abs(sd / m) : sd === 0 ? 0 : 1;
  const stability = Math.max(0, Math.min(1, 1 - cv));
  return { value: mean, method: FORECAST_METHODS.MOVING_AVERAGE, samples: tail.length, confidence: round4(coverage * stability) };
}

/**
 * **线性趋势预测（最小二乘）**：对 (下标, 值) 做一元线性回归 y = a + b·x，
 * 外推到下一个下标（序列长度或最后一个有效下标 + 1）。
 * - 用**原始下标**做 x，缺月不压缩间隔（让斜率反映真实节奏）；
 * - 样本 < 2 → 只有 1 个点时返回该点（method 仍标 LINEAR_TREND，confidence 0）；0 点 → null；
 * - 置信度 = R²（0..1，负数夹到 0）。
 * - **外推不做正向兜底**：趋势为负时如实返回负值/0，调用方决定是否 it 夹到业务下限。
 */
export function linearTrendForecast(series: Array<number | null>): ForecastPoint | null {
  const { idx, vals } = cleaned(series);
  if (!vals.length) return null;
  if (vals.length === 1) {
    return { value: vals[0], method: FORECAST_METHODS.LINEAR_TREND, samples: 1, confidence: 0 };
  }
  const n = vals.length;
  const meanX = idx.reduce((a, b) => a + b, 0) / n;
  const meanY = vals.reduce((a, b) => a + b, 0) / n;
  let sxx = 0;
  let sxy = 0;
  for (let i = 0; i < n; i++) {
    const dx = idx[i] - meanX;
    sxx += dx * dx;
    sxy += dx * (vals[i] - meanY);
  }
  const slope = sxx === 0 ? 0 : sxy / sxx;
  const intercept = meanY - slope * meanX;
  const nextX = (idx[idx.length - 1] ?? n - 1) + 1;
  const value = intercept + slope * nextX;
  // R²
  let ssTot = 0;
  let ssRes = 0;
  for (let i = 0; i < n; i++) {
    const pred = intercept + slope * idx[i];
    ssTot += (vals[i] - meanY) * (vals[i] - meanY);
    ssRes += (vals[i] - pred) * (vals[i] - pred);
  }
  const r2 = ssTot === 0 ? 1 : 1 - ssRes / ssTot;
  return { value, method: FORECAST_METHODS.LINEAR_TREND, samples: n, confidence: round4(Math.max(0, Math.min(1, r2))) };
}

/**
 * **季节性分解预测（加法模型）**：周期 = `period`（如月度数据按 4 个/季、或 12 个月/年）。
 *
 * 做法（经典 additive decomposition，可手算复核）：
 *   1. 计算全局均值；
 *   2. 每个"季节位"（i % period）算该位的平均偏移 = 该位所有有效值均值 - 全局均值；
 *   3. 去季节后序列的下一期基线用移动平均；
 *   4. 预测 = 基线 + 下一期所在季节位的偏移。
 *
 * - 有效样本 < period×1（连一个完整季节都凑不齐）→ 退回移动平均预测（method 标 MOVING_AVERAGE）；
 * - 全部 null → null。
 * - 置信度：季节位覆盖 + 去季节后稳定性，取较小者。
 */
export function seasonalForecast(series: Array<number | null>, period = 4): ForecastPoint | null {
  const { vals, idx } = cleaned(series);
  if (!vals.length) return null;
  const p = Math.max(2, Math.floor(period));
  if (vals.length < p) {
    const fallback = movingAverageForecast(series, Math.min(3, vals.length));
    return fallback ? { ...fallback } : null;
  }
  const mean = vals.reduce((a, b) => a + b, 0) / vals.length;
  // 季节偏移：按原始下标取模（缺月不改变季节位归属，调用方需保证序列按等间隔期排列）
  const buckets: number[][] = Array.from({ length: p }, () => []);
  vals.forEach((v, i) => {
    const pos = idx[i] % p;
    buckets[pos].push(v);
  });
  const offsets = buckets.map((b) => (b.length ? b.reduce((a, c) => a + c, 0) / b.length - mean : 0));
  // 去季节序列
  const deseason = vals.map((v, i) => v - offsets[idx[i] % p]);
  const base = movingAverageForecast(deseason, Math.min(3, deseason.length));
  if (!base) return null;
  const nextPos = ((idx[idx.length - 1] ?? vals.length - 1) + 1) % p;
  const value = base.value + offsets[nextPos];
  // 置信度：覆盖的季节位比例 × 去季节稳定性
  const coveredPositions = buckets.filter((b) => b.length > 0).length / p;
  return {
    value,
    method: FORECAST_METHODS.SEASONAL,
    samples: vals.length,
    confidence: round4(Math.min(1, coveredPositions * base.confidence)),
  };
}

/** 统一入口：按方法选择预测（未知方法退回移动平均，绝不抛错） */
export function forecastNext(
  series: Array<number | null>,
  method: ForecastMethod = FORECAST_METHODS.MOVING_AVERAGE,
  opts: { window?: number; period?: number } = {},
): ForecastPoint | null {
  switch (method) {
    case FORECAST_METHODS.LINEAR_TREND:
      return linearTrendForecast(series);
    case FORECAST_METHODS.SEASONAL:
      return seasonalForecast(series, opts.period ?? 4);
    case FORECAST_METHODS.MOVING_AVERAGE:
    default:
      return movingAverageForecast(series, opts.window ?? 3);
  }
}

function round4(n: number): number {
  return Math.round(n * 10000) / 10000;
}
