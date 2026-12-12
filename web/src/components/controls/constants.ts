/**
 * 共享控件层的统一格式规范（单一事实源）。
 *
 * 目的：把「日期格式 / 数字精度 / 默认占位符」集中在一处，避免各页手写
 * 'YYYY-MM-DD'、precision=2、'请输入' 等字面量到处漂移。控件实现只引用这里，
 * 页面无需再关心默认值。改口径只改本文件。
 */

/* ---------- 日期 / 月份 / 年份展示格式 ---------- */

/** 业务日期一律 YYYY-MM-DD（不带时分；带时分的时间戳另走 utils/money 的 formatDateTime） */
export const DATE_FORMAT = 'YYYY-MM-DD';
/** 月份选择器 / 月度呈现：YYYY-MM */
export const MONTH_FORMAT = 'YYYY-MM';
/** 年份选择器：YYYY */
export const YEAR_FORMAT = 'YYYY';

/* ---------- 数字精度 ---------- */

/** 金额默认 2 位小数（分） */
export const MONEY_PRECISION = 2;
/** 数量默认整数（0 位小数） */
export const QTY_PRECISION = 0;

/* ---------- 默认占位符 ---------- */

export const PLACEHOLDER = {
  input: '请输入',
  select: '请选择',
  date: '选择日期',
  month: '选择月份',
  year: '选择年份',
} as const;
