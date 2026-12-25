/**
 * AI 预审 · 单据字段完整性预审（矩阵 1-2 准入 / 2-2 商品参数 / 5-2 验收 / 6-2 结算）—— **纯函数**。
 *
 * == 定位 ==
 * 阶段 1 "列 2/4 预审类横向铺开"。已有 4-2 表单核验与 1-4 登记是"上传→映射→人确认"；
 * 这里补的是**不依赖模型就能做的规则预审**：给定单据字段值与"该类型必填/口径要求"，
 * 直接指出缺什么、哪里不合规。判定必须在纯函数层锁死，模型最多帮忙把结论说成人话，
 * 绝不能替程序判"是否合规"（红线：判定走规则）。
 *
 * 覆盖：结算单据（必填+金额自洽）、验收单据（实收 vs 应收、日期倒挂）、准入资料/商品参数（格式）。
 */

import { centsToYuan, moneyToCents } from "../../ai-core/common/money.ts";

export const REVIEW_SEVERITY = { ERROR: "ERROR", WARN: "WARN" } as const;
export type ReviewSeverity = (typeof REVIEW_SEVERITY)[keyof typeof REVIEW_SEVERITY];

export interface ReviewIssue {
  field: string;
  severity: ReviewSeverity;
  message: string;
}

export interface ReviewResult {
  ok: boolean;
  issues: ReviewIssue[];
  errorCount: number;
  warnCount: number;
}

export interface FieldSpec {
  key: string;
  label: string;
  required?: boolean;
}

const isEmpty = (v: unknown): boolean =>
  v === null || v === undefined || (typeof v === "string" && v.trim() === "");

function finalize(issues: ReviewIssue[]): ReviewResult {
  const errorCount = issues.filter((i) => i.severity === REVIEW_SEVERITY.ERROR).length;
  const warnCount = issues.filter((i) => i.severity === REVIEW_SEVERITY.WARN).length;
  return { ok: errorCount === 0, issues, errorCount, warnCount };
}

/** 通用必填校验 */
export function checkRequired(values: Record<string, unknown>, specs: FieldSpec[]): ReviewIssue[] {
  const issues: ReviewIssue[] = [];
  for (const s of specs) {
    if (s.required && isEmpty(values[s.key])) {
      issues.push({ field: s.key, severity: REVIEW_SEVERITY.ERROR, message: s.label + "不能为空" });
    }
  }
  return issues;
}

const USCC_RE = /^[0-9A-HJ-NPQRTUWXY]{2}\d{6}[0-9A-HJ-NPQRTUWXY]{10}$/;
const PHONE_RE = /^1[3-9]\d{9}$/;
const EMAIL_RE = /^[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}$/;

/** 格式校验（只对已填字段校验；空的交给必填校验） */
export function checkFormats(
  values: Record<string, unknown>,
  checks: Array<{ key: string; label: string; kind: "USCC" | "PHONE" | "EMAIL" }>,
): ReviewIssue[] {
  const issues: ReviewIssue[] = [];
  for (const c of checks) {
    const v = values[c.key];
    if (isEmpty(v)) continue;
    const s = String(v).trim();
    const ok = c.kind === "USCC" ? USCC_RE.test(s) : c.kind === "PHONE" ? PHONE_RE.test(s) : EMAIL_RE.test(s);
    if (!ok) {
      const expect = c.kind === "USCC" ? "18 位统一社会信用代码" : c.kind === "PHONE" ? "中国大陆手机号" : "合法邮箱";
      issues.push({ field: c.key, severity: REVIEW_SEVERITY.ERROR, message: c.label + "格式不正确（应为" + expect + "）" });
    }
  }
  return issues;
}

export interface SettlementItemLite {
  name?: string | null;
  qty?: unknown;
  price?: unknown;
  /** 该行合价（不含税或综合，由调用方按口径给）；用于校验表头 = Σ明细 */
  total?: unknown;
}

/**
 * 结算单据预审（6-2）：明细非空、逐行必填与数字合法性、表头金额 = Σ明细合价（容差内）。
 * 金额全程分（bigint），不用浮点；表头/明细为空 → ERROR（未填≠0）。
 */
export function reviewSettlement(input: {
  headerAmount?: unknown;
  items?: SettlementItemLite[];
  toleranceCents?: bigint;
}): ReviewResult {
  const issues: ReviewIssue[] = [];
  const items = input.items ?? [];
  if (!items.length) {
    issues.push({ field: "items", severity: REVIEW_SEVERITY.ERROR, message: "结算明细为空，至少需要一行明细" });
  }
  items.forEach((it, i) => {
    const n = i + 1;
    if (isEmpty(it.name)) issues.push({ field: "items[" + i + "].name", severity: REVIEW_SEVERITY.ERROR, message: "第 " + n + " 行缺少物资名称" });
    if (isEmpty(it.qty)) issues.push({ field: "items[" + i + "].qty", severity: REVIEW_SEVERITY.ERROR, message: "第 " + n + " 行缺少数量" });
    else if (!Number.isFinite(Number(it.qty))) issues.push({ field: "items[" + i + "].qty", severity: REVIEW_SEVERITY.ERROR, message: "第 " + n + " 行数量不是有效数字" });
    if (!isEmpty(it.price) && !Number.isFinite(Number(it.price))) issues.push({ field: "items[" + i + "].price", severity: REVIEW_SEVERITY.ERROR, message: "第 " + n + " 行单价不是有效数字" });
    if (isEmpty(it.total)) issues.push({ field: "items[" + i + "].total", severity: REVIEW_SEVERITY.WARN, message: "第 " + n + " 行缺少合价，无法校验表头金额" });
  });
  // 表头 = Σ明细合价（只对明细齐全、都有合价时校验）
  const header = moneyToCents(input.headerAmount);
  const totals = items.map((it) => moneyToCents(it.total));
  const allTotals = totals.every((t) => t !== null);
  if (header === null) {
    issues.push({ field: "headerAmount", severity: REVIEW_SEVERITY.ERROR, message: "表头金额为空，无法核对" });
  } else if (allTotals && totals.length) {
    const sum = (totals as bigint[]).reduce((a, b) => a + b, 0n);
    const gap = sum > header ? sum - header : header - sum;
    const tol = input.toleranceCents ?? 100n;
    if (gap > tol) {
      issues.push({
        field: "headerAmount",
        severity: REVIEW_SEVERITY.ERROR,
        message: "表头金额 " + centsToYuan(header) + " 与明细合计 " + centsToYuan(sum) + " 相差 " + centsToYuan(gap) + " 元（容差 " + centsToYuan(tol) + "）",
      });
    }
  }
  return finalize(issues);
}

/** 验收单据预审（5-2）：实收 ≤ 应收、有数量必须能对上物资、收货日期不倒挂 */
export function reviewReceipt(input: {
  rows?: Array<{ materialName?: string | null; orderedQty?: unknown; receivedQty?: unknown }>;
  orderDate?: unknown;
  receiveDate?: unknown;
}): ReviewResult {
  const issues: ReviewIssue[] = [];
  const rows = input.rows ?? [];
  if (!rows.length) issues.push({ field: "rows", severity: REVIEW_SEVERITY.ERROR, message: "验收没有明细行" });
  rows.forEach((r, i) => {
    const n = i + 1;
    if (isEmpty(r.materialName)) issues.push({ field: "rows[" + i + "].materialName", severity: REVIEW_SEVERITY.ERROR, message: "第 " + n + " 行缺少物资名称" });
    const ordered = Number(r.orderedQty);
    const received = Number(r.receivedQty);
    if (isEmpty(r.receivedQty)) issues.push({ field: "rows[" + i + "].receivedQty", severity: REVIEW_SEVERITY.ERROR, message: "第 " + n + " 行缺少实收数量" });
    else if (Number.isFinite(ordered) && Number.isFinite(received) && received > ordered) {
      issues.push({ field: "rows[" + i + "].receivedQty", severity: REVIEW_SEVERITY.WARN, message: "第 " + n + " 行实收 " + received + " 超过应收 " + ordered });
    }
  });
  // 日期倒挂：收货日早于下单日
  const od = parseDay(input.orderDate);
  const rd = parseDay(input.receiveDate);
  if (od && rd && rd < od) {
    issues.push({ field: "receiveDate", severity: REVIEW_SEVERITY.ERROR, message: "收货日期 " + rd + " 早于下单日期 " + od });
  }
  return finalize(issues);
}

function parseDay(raw: unknown): string | null {
  if (raw === null || raw === undefined || raw === "") return null;
  const dt = raw instanceof Date ? raw : new Date(raw as any);
  if (isNaN(dt.getTime())) return null;
  const p = (n: number) => String(n).padStart(2, "0");
  return dt.getFullYear() + "-" + p(dt.getMonth() + 1) + "-" + p(dt.getDate());
}