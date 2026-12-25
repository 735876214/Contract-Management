/**
 * 多 sheet 工作簿的「目录 / 索引」页模型（第 23 轮优化，纯函数，可单测）。
 *
 * 为什么要有目录页：劳务三表、月度盈亏三表、AI 经营分析等多个 sheet 的工作簿，
 * 用户打开只看到第一张表，很难知道「这份文件里到底有哪几张表、各张是什么」。
 * 成熟做法（财务报表、Excel 报告模板）都在开头放一张「目录 / Contents」说明页。
 *
 * 这里只产出**纯数据模型**：sheet 名 + 一句话说明 + 元数据键值对。
 * 真正的 xlsx 写出在各自 service（ExcelJS 不是纯函数）。
 */

/** 目录页里的一行（对应工作簿中的一张 sheet） */
export interface WorkbookIndexEntry {
  /** sheet 名（与实际 sheet 一致） */
  name: string;
  /** 该表用途的一句话说明 */
  desc: string;
  /** 该表的行数（数据行，可选；未知时省略不显示） */
  rowCount?: number;
}

/** 目录页模型：标题 + 元数据（项目/期间/导出时间等）+ 各 sheet 说明 */
export interface WorkbookIndexModel {
  title: string;
  /** 元数据键值对（按展示顺序） */
  meta: Array<{ label: string; value: string }>;
  entries: WorkbookIndexEntry[];
  /** 页脚补充说明（口径、备注等），可空 */
  footer?: string;
}

/** 目录页 sheet 的固定名（放在工作簿最前） */
export const WORKBOOK_INDEX_SHEET = '目录';

/**
 * 组装目录页模型。纯函数：不做 IO、不依赖 ExcelJS。
 * `meta` 里空值（undefined/''）自动跳过，避免出现「期间：」这种空行。
 */
export function buildWorkbookIndex(input: {
  title: string;
  meta?: Array<{ label: string; value: string | null | undefined }>;
  entries: WorkbookIndexEntry[];
  footer?: string;
}): WorkbookIndexModel {
  const meta = (input.meta ?? [])
    .map((m) => ({ label: String(m.label ?? '').trim(), value: String(m.value ?? '').trim() }))
    .filter((m) => m.label && m.value);
  return {
    title: String(input.title ?? '').trim() || '目录',
    meta,
    entries: (input.entries ?? []).filter((e) => e && e.name),
    footer: input.footer?.trim() || undefined,
  };
}
