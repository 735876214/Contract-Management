/**
 * **受限 HTML → docx 分块构建器**（`docx` 库 / dolanmiu；MIT）。
 *
 * 用途（Word 导出从 html-to-docx 迁移到 docxtemplater/docx 的配套）：
 * - 合同模板由「富文本 HTML」改为「上传 .docx」后，**存量 HTML 模板与 seed 模板**需要一次性
 *   转成 .docx 模板文件（占位符文本 `{{x}}` 原样保留在 docx 里，供 docxtemplater 填充）；
 * - 该构建器把**受限子集**的 HTML（模板编辑器与 seed 实际会用到的标签）转成 docx 段落/表格：
 *   段落 `p`、标题 `h1..h6`、无序/有序列表 `ul/ol/li`、表格 `table/tr/td/th`、行内 `strong/b`、
 *   `em/i`、`u`、`br`。不支持/不认识的行内标签 → 去标签保留文字（与 html-sanitize 口径一致）。
 *
 * 设计取舍：
 * - **不是通用 HTML 渲染器**（免费版 docxtemplater 不含 HTML 模块，且我们不需要它）——
 *   只覆盖模板会出现的结构，避免为罕见标签引入巨大复杂度。
 * - 输出的是 **docx 模板字节**：占位符 `{{名}}` 会先归一成 docxtemplater 语法 `{名}`
 *   （单花括号），再写进 docx 文本运行；渲染时由 `docx-template-render.ts` 填充。
 */

import {
  AlignmentType,
  BorderStyle,
  Document,
  Footer,
  Header,
  HeadingLevel,
  PageNumber,
  Packer,
  Paragraph,
  Table,
  TableCell,
  TableRow,
  TextRun,
  WidthType,
  type IParagraphOptions,
} from 'docx';

/** 行内片段：文本 + 粗/斜/下划线 */
interface Run {
  text: string;
  bold?: boolean;
  italics?: boolean;
  underline?: boolean;
}

/** 去标签、解码常见实体 → 纯文本（行内最终兜底） */
function decodeEntities(s: string): string {
  return s
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&nbsp;/g, ' ')
    .replace(/&amp;/g, '&');
}

/** 解析一段 HTML 里的行内标签，产出 Run[]（支持 strong/b、em/i、u、br） */
function parseInline(html: string): Run[] {
  const runs: Run[] = [];
  let bold = 0;
  let italics = 0;
  let underline = 0;
  let i = 0;
  const s = html;
  let buf = '';
  const flush = () => {
    if (buf) {
      runs.push({ text: decodeEntities(buf), bold: bold > 0, italics: italics > 0, underline: underline > 0 });
      buf = '';
    }
  };
  while (i < s.length) {
    const lt = s.indexOf('<', i);
    if (lt < 0) {
      buf += s.slice(i);
      break;
    }
    buf += s.slice(i, lt);
    const gt = s.indexOf('>', lt);
    if (gt < 0) {
      buf += s.slice(lt);
      break;
    }
    const tag = s.slice(lt + 1, gt).trim().toLowerCase();
    i = gt + 1;
    if (tag === 'br' || tag === 'br/') {
      flush();
      runs.push({ text: '\n' });
      continue;
    }
    if (tag.startsWith('/')) {
      const name = tag.slice(1).trim();
      if (/^(strong|b)$/.test(name)) bold = Math.max(0, bold - 1);
      else if (/^(em|i)$/.test(name)) italics = Math.max(0, italics - 1);
      else if (name === 'u') underline = Math.max(0, underline - 1);
      continue;
    }
    const name = tag.replace(/\/$/, '').split(/\s+/)[0];
    if (/^(strong|b)$/.test(name)) bold++;
    else if (/^(em|i)$/.test(name)) italics++;
    else if (name === 'u') underline++;
    // 其他行内标签（span/font/a…）忽略标签、保留内部文字
  }
  flush();
  return runs;
}

/** Run[] → docx TextRun[]（\n 拆成换行） */
function toTextRuns(runs: Run[]): TextRun[] {
  const out: TextRun[] = [];
  for (const r of runs) {
    const parts = r.text.split('\n');
    parts.forEach((p, idx) => {
      if (idx > 0) out.push(new TextRun({ break: 1, bold: r.bold, italics: r.italics, underline: r.underline ? {} : undefined }));
      if (p) out.push(new TextRun({ text: p, bold: r.bold, italics: r.italics, underline: r.underline ? {} : undefined }));
    });
  }
  return out;
}

const HEADING_OF: Record<string, (typeof HeadingLevel)[keyof typeof HeadingLevel]> = {
  h1: HeadingLevel.HEADING_1,
  h2: HeadingLevel.HEADING_2,
  h3: HeadingLevel.HEADING_3,
  h4: HeadingLevel.HEADING_4,
  h5: HeadingLevel.HEADING_5,
  h6: HeadingLevel.HEADING_6,
};

/** 表格单元格边框（细黑线，与既有导出观感一致） */
const cellBorders = {
  top: { style: BorderStyle.SINGLE, size: 4, color: '000000' },
  bottom: { style: BorderStyle.SINGLE, size: 4, color: '000000' },
  left: { style: BorderStyle.SINGLE, size: 4, color: '000000' },
  right: { style: BorderStyle.SINGLE, size: 4, color: '000000' },
};

/** 一个 `<table>` 块 → docx Table；无有效行时返回 null */
function parseTable(block: string): Table | null {
  const rowMatches = [...block.matchAll(/<tr\b[^>]*>([\s\S]*?)<\/tr>/gi)];
  if (!rowMatches.length) return null;
  const rows: TableRow[] = [];
  for (const rm of rowMatches) {
    const cellMatches = [...rm[1].matchAll(/<(td|th)\b[^>]*>([\s\S]*?)<\/\1>/gi)];
    if (!cellMatches.length) continue;
    const cells = cellMatches.map((cm) => {
      const isHeader = cm[1].toLowerCase() === 'th';
      const runs = toTextRuns(parseInline(cm[2]));
      return new TableCell({
        children: [
          new Paragraph({
            children: runs.length ? runs : [new TextRun('')],
            ...(isHeader ? { spacing: { before: 20, after: 20 } } : {}),
          }),
        ],
        borders: cellBorders,
      });
    });
    rows.push(new TableRow({ children: cells, tableHeader: /^<th/i.test(rm[1].trim()) }));
  }
  if (!rows.length) return null;
  return new Table({
    rows,
    width: { size: 100, type: WidthType.PERCENTAGE },
  });
}

/** 把一条 `<p>`/标题/`<li>` 内联内容做成一个段落 */
function paraFromInline(inner: string, opts: IParagraphOptions = {}): Paragraph {
  const runs = toTextRuns(parseInline(inner));
  return new Paragraph({ children: runs.length ? runs : [new TextRun('')], ...opts });
}

/**
 * 受限 HTML → docx 顶层子元素数组（Paragraph | Table）。
 * 只处理顶层块标签；块内再嵌套块（极罕见）按行内兜底处理。
 */
export function htmlBlocks(html: string): (Paragraph | Table)[] {
  const out: (Paragraph | Table)[] = [];
  const src = String(html ?? '').replace(/<!--[\s\S]*?-->/g, '');

  // 顺序扫描顶层标签：table / p / h1..6 / ul / ol / 其它
  let i = 0;
  const lower = () => src.toLowerCase();
  while (i < src.length) {
    const lt = src.indexOf('<', i);
    if (lt < 0) {
      const tail = src.slice(i).trim();
      if (tail) out.push(new Paragraph({ children: toTextRuns(parseInline(tail)) }));
      break;
    }
    // 纯文本在前
    const lead = src.slice(i, lt).trim();
    if (lead) out.push(new Paragraph({ children: toTextRuns(parseInline(lead)) }));

    // 找该块的结束位置
    const m = /^<\s*(table|p|h[1-6]|ul|ol)\b[^>]*>/i.exec(src.slice(lt));
    if (!m) {
      // 非块级（孤立标签）：跳到 '>' 后面，忽略
      const gt = src.indexOf('>', lt);
      i = gt < 0 ? src.length : gt + 1;
      continue;
    }
    const tag = m[1].toLowerCase();
    const openEnd = lt + m[0].length;
    const closeTag = `</${tag}>`;
    const closeIdx = lower().indexOf(closeTag, openEnd);
    const inner = closeIdx < 0 ? src.slice(openEnd) : src.slice(openEnd, closeIdx);
    i = closeIdx < 0 ? src.length : closeIdx + closeTag.length;

    if (tag === 'table') {
      const t = parseTable(`<table>${inner}</table>`);
      if (t) out.push(t);
    } else if (tag === 'p') {
      out.push(paraFromInline(inner));
    } else if (HEADING_OF[tag]) {
      out.push(paraFromInline(inner, { heading: HEADING_OF[tag] }));
    } else if (tag === 'ul' || tag === 'ol') {
      const lis = [...inner.matchAll(/<li\b[^>]*>([\s\S]*?)<\/li>/gi)];
      lis.forEach((lm, idx) => {
        const bullet = tag === 'ul' ? '• ' : `${idx + 1}. `;
        const runs = toTextRuns(parseInline(lm[1]));
        out.push(new Paragraph({ children: [new TextRun(bullet), ...runs], indent: { left: 240 } }));
      });
    }
  }
  return out;
}

/**
 * 把**合同模板 HTML**（占位符 `{{名}}`）转成 **docxtemplater 的 .docx 模板字节**：
 * 先把 `{{名}}` 归一成 `{名}`（docxtemplater 语法），再渲染成 docx。
 * 供 seed 生成模板、以及存量 HTML 模板一次性迁移使用。
 *
 * ⚠️ 只对 `{{…}}` 占位符做单花括号归一；正文里其它花括号按字面保留（与模板编辑口径一致）。
 */
export async function htmlTemplateToDocx(
  html: string,
  opts: { header?: string; footer?: string; pageNumber?: boolean } = {},
): Promise<Buffer> {
  const normalized = String(html ?? '').replace(/\{\{\s*([^{}]{1,60}?)\s*\}\}/g, (_m, name: string) => `{${name}}`);
  return htmlToDocxTemplate(normalized, opts);
}

/**
 * 把受限 HTML 渲染成一份**完整 docx 模板字节**（含可选页眉/页脚/页码）。
 * 用于：seed 生成合同模板、存量 HTML 模板一次性迁移为 .docx、AI 报告导出。
 *
 * ⚠️ 占位符：调用方应传入已把 `{{名}}` 归一成 `{名}`（docxtemplater 语法）的 HTML，
 * 或在需要时于此处统一替换。本函数不擅自改占位符形态，保持"所见即所得"。
 */
export async function htmlToDocxTemplate(
  html: string,
  opts: { header?: string; footer?: string; pageNumber?: boolean; title?: string } = {},
): Promise<Buffer> {
  const children = htmlBlocks(html);
  const footerChildren: Paragraph[] = [];
  if (opts.footer) {
    footerChildren.push(new Paragraph({ alignment: AlignmentType.CENTER, children: toTextRuns(parseInline(opts.footer)) }));
  }
  if (opts.pageNumber) {
    footerChildren.push(
      new Paragraph({
        alignment: AlignmentType.CENTER,
        children: [
          new TextRun({ text: '第 ' }),
          new TextRun({ children: [PageNumber.CURRENT] }),
          new TextRun({ text: ' 页 / 共 ' }),
          new TextRun({ children: [PageNumber.TOTAL_PAGES] }),
          new TextRun({ text: ' 页' }),
        ],
      }),
    );
  }
  const doc = new Document({
    sections: [
      {
        properties: {},
        ...(opts.header
          ? { headers: { default: new Header({ children: [new Paragraph({ alignment: AlignmentType.RIGHT, children: toTextRuns(parseInline(opts.header)) })] }) } }
          : {}),
        ...(footerChildren.length ? { footers: { default: new Footer({ children: footerChildren }) } } : {}),
        children: children.length ? children : [new Paragraph({ children: [new TextRun('')] })],
      },
    ],
  });
  return Buffer.from(await Packer.toBuffer(doc));
}
