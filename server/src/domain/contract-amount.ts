/**
 * 合同金额业务上限判定（2026-12-02 渗透加固）。
 *
 * 由来：`assertAmountAndRate` 原来只校验「非负 + 有效数字」，无上限。
 * - `Contract.amount` 是 `numeric(18,2)`（上限约 1e16）。9e15（9 千万亿）这类值能落库，
 *   冲击台账/报表派生（Decimal 无损但语义荒谬）；
 * - 更大值（如 1e308）超 numeric(18,2) 精度，Prisma 写库抛错被异常过滤器兜成 **500**
 *   （本应是 400 的输入错误）。
 *
 * 口径：取 **1e15（1000 万亿）** 为业务金额上限——足够覆盖任何真实合同，又挡住异常大值。
 * 零 import，纯函数，可直接被 `server/test/*.spec.mts` 加载（同 amount-guard.ts）。
 */

/** 合同金额业务上限：1e15 = 1000 万亿。 */
export const CONTRACT_AMOUNT_MAX = 1e15;

export interface ContractAmountCheck {
  /** 是否通过（≥0 且 ≤上限，或「未填」空值） */
  ok: boolean;
  /** 失败原因（ok=true 时为 null） */
  error: string | null;
}

/**
 * 判定合同金额是否合法。
 *
 * 入参语义与 `assertAmountAndRate` 保持一致：
 * - `undefined` / `null` / `''` → 视为「未填」，合法（ok=true），与「未填≠0」口径一致；
 * - 非有限数字（NaN / Infinity / 'abc'）→ 非法（"不是有效数字"）；
 * - 负数 → 非法（"不能为负数"）；
 * - 超过 1e15 → 非法（"超过上限"）。
 *
 * ⚠️ 调用方负责把字符串转数字（前端/MCP 传来的可能是字符串）：本函数用 `Number()` 归一前
 * 先判空，与 `@cms/calc/numeric` 的 `num()` 语义对齐（非有限 → 视为非法）。
 */
export function checkContractAmount(amount: unknown): ContractAmountCheck {
  if (amount === undefined || amount === null || amount === '') {
    return { ok: true, error: null };
  }
  const n = Number(amount);
  if (!Number.isFinite(n)) {
    return { ok: false, error: `合同金额不是有效数字：${String(amount)}` };
  }
  if (n < 0) {
    return { ok: false, error: '合同金额不能为负数' };
  }
  if (n > CONTRACT_AMOUNT_MAX) {
    return { ok: false, error: `合同金额超过上限 ${CONTRACT_AMOUNT_MAX}：${String(amount)}` };
  }
  return { ok: true, error: null };
}
