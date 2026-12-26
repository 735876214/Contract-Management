/**
 * 前端**日期/月份展示**的统一封装 —— 页面里不要再手写 `dayjs(x).format(...)`。
 *
 * 背景（2026-12 共享层审计）：`dayjs(x).format('YYYY-MM-DD')` 等 48 处散落 25 个文件，
 * 空值兜底各页不一（null / '-' / '—' / ''），同一日期可能在不同页显示成不同样式。
 * 这里把「空值统一占位 + 格式固定」收敛成单一实现。
 *
 * 口径分工（与 `utils/money.ts` 对齐）：
 * - **业务日期**（签订日等，要印在单据上）用 `formatDayText`/`formatDayOrNull`（`YYYY-MM-DD`）——
 *   核心转换复用 `@cms/calc/time` 的 `formatDay`（正确处理纯日期串不被 UTC 回退）。
 * - **月份**（结算月等）用 `formatMonthText`/`formatMonthOrNull`（`YYYY-MM`，内部用 dayjs）。
 * - **时间戳**（操作时间/创建时间，带时分）用 `formatDateTimeMinute`（`YYYY-MM-DD HH:mm`，内部用 dayjs）；
 *   需要秒级用 `utils/money.ts` 的 `formatDateTime`。
 */
import dayjs from 'dayjs';
import { formatDay } from '@/utils/calcWasm';

/**
 * 业务日期 `YYYY-MM-DD`，空值/非法给占位符（默认 `-`）。
 * 内部复用 `@cms/calc/time` 的 `formatDay`：纯日期串按本地解析，不会因时区回退一天。
 */
export function formatDayText(v: unknown, blank = '-'): string {
  return formatDay(v) ?? blank;
}

/** 业务日期 `YYYY-MM-DD`，空值返回 `null`（表单回填用：`initialValues` 期望 null 而非 '-'） */
export function formatDayOrNull(v: unknown): string | null {
  return formatDay(v) ?? null;
}

/** 月份 `YYYY-MM`，空值给占位符 */
export function formatMonthText(v: unknown, blank = '-'): string {
  if (v === null || v === undefined || v === '') return blank;
  const d = dayjs(v as any);
  return d.isValid() ? d.format('YYYY-MM') : blank;
}

/** 月份 `YYYY-MM`，空值返回 `null`（表单回填用） */
export function formatMonthOrNull(v: unknown): string | null {
  if (v === null || v === undefined || v === '') return null;
  const d = dayjs(v as any);
  return d.isValid() ? d.format('YYYY-MM') : null;
}

/** 时间戳 `YYYY-MM-DD HH:mm`（分钟精度），空值/非法给占位符 */
export function formatDateTimeMinute(v: unknown, blank = '-'): string {
  if (v === null || v === undefined || v === '') return blank;
  const d = dayjs(v as any);
  return d.isValid() ? d.format('YYYY-MM-DD HH:mm') : blank;
}
