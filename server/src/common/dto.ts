import { Transform } from 'class-transformer';

/**
 * DTO 公共基座（2026-12-12 DTO 治理 · 第二批抽出）。
 *
 * 第一批在 finance.dto.ts 里把「金额上限」「空串→undefined」写成了模块内私有常量/工厂；
 * 第二批 settlement / invoice 也要用同一口径，故上提到 common 复用，避免各模块各写一份漂移。
 * 与 finance.dto.ts 的 `AMOUNT_MAX = 1e12`、`EmptyToUndefined` 完全等价。
 */

/** 金额上限（单笔 ≤ 1e12 ≈ 万亿级，远超真实业务，只为挡手滑多打的 0 / 科学计数溢出）。 */
export const AMOUNT_MAX = 1_000_000_000_000;

/**
 * 金额/比例归一：空串或 null → undefined（视作未提供，保持「部分更新」语义）；
 * 字符串数字 → Number()；其余原样交给后续 `@IsNumber` 判定。
 *
 * ⚠️ 只用于 service **不依赖 ''/null/undefined 三态区别** 的金额字段。
 * 若 service 用「'' 表示清空 → 归一为 null」（如 invoice/settlement 的金额三件套、
 * invoice 的 statusCode / redOfInvoiceId），不要用本装饰器（会把 '' 变成 undefined，
 * 使「清空某字段」失效），改用 `@Allow()` 放行原始值、让 service 自己按原语义处理。
 */
export const EmptyToUndefined = () =>
  Transform(({ value }) => (value === '' || value === null ? undefined : typeof value === 'string' ? Number(value) : value));
