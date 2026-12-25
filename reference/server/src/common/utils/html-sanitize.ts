/**
 * 合同模板导出的 HTML 净化 / 文本转义（零依赖纯函数，可被 `server/test/*.spec.mts` 直接加载）。
 *
 * 背景（H1/H2 审计）：`template.service.generate()` 会把两来源内容拼进合同正文 HTML，
 * 再交给 Word 导出链（历史 html-to-docx；2026-12 已迁移 docxtemplater/docx）：
 *   1. **模板变量值**（`values`，含外部决定值如供应商名、项目名、以及 `formData` 里手工填的
 *      `manual`）——本质是**纯文本**，此前经 `renderTemplate` 的 `split/join` **原样插入不转义**
 *      （见 `template-render.ts` 契约），于是值里出现 `<w:t>` / `<table>` / 尖括号就能破坏或注入
 *      生成的文档结构；
 *   2. **表格 HTML 与补充协议表**（`tables` / `supplement.补充协议表`）——本质是 **HTML**，允许
 *      真实标签（`<table>/<tr>/<td>` 与富文本），但不应允许 `<script>` / `onclick=` / `javascript:`
 *      等任何可执行/可外联内容进入导出件。
 *
 * 口径（两份工具，各司其职）：
 * - `escapeHtmlText()`：**纯文本**值（变量值）→ 转义 `& < > " '`，使其不含任何标签。
 * - `sanitizeRichHtml()`：**富文本/表格** HTML → 白名单标签 + 白名单属性 + 危险 URL 剥离，
 *   保留结构性排版；去掉 `script/style/iframe/object/embed/link/meta` 等整块，
 *   去掉 `on*` 事件属性，`href/src` 非安全协议一律清空。
 *
 * ⚠️ 这是「导出件」的防线（Word 文档结构完整性 + 文档安全），
 * 不是浏览器渲染的 XSS 唯一防线（存储型 XSS 另有 `safe-url.ts` 等）；两层独立，勿混为一谈。
 */

/** 纯文本转义：把任何 `<`/`>`/`&`/引号变成实体，使其在 HTML 里只当文字 */
export function escapeHtmlText(value: unknown): string {
  return String(value ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

/** 允许保留的富文本标签（结构性排版用；不含任何可执行/可外联标签） */
const ALLOWED_TAGS = new Set([
  'table', 'thead', 'tbody', 'tfoot', 'tr', 'td', 'th', 'caption', 'colgroup', 'col',
  'p', 'br', 'hr', 'div', 'span',
  'b', 'strong', 'i', 'em', 'u', 's', 'sub', 'sup', 'small',
  'ul', 'ol', 'li',
  'h1', 'h2', 'h3', 'h4', 'h5', 'h6',
  'blockquote', 'font', 'center',
]);

/**
 * 整块丢弃（连同其内部文本）的危险标签：脚本/样式/外联/可执行。
 * 剩下不在 `ALLOWED_TAGS` 里、又不在此集合里的标签 → 去掉标签本身、保留内部文字。
 */
const DROP_WITH_CONTENT = new Set([
  'script', 'style', 'iframe', 'object', 'embed', 'link', 'meta', 'base',
  'form', 'input', 'button', 'textarea', 'select', 'option', 'svg', 'math',
  'noscript', 'template', 'applet', 'frame', 'frameset',
]);

/** 单个标签上允许保留的属性（其余一律剥离，尤其 `on*` 事件与 `style` 里的表达式） */
const ALLOWED_ATTRS = new Set([
  'colspan', 'rowspan', 'width', 'height', 'align', 'valign', 'span', 'border',
  'cellpadding', 'cellspacing', 'class', 'dir', 'lang', 'title',
]);

/** 属性值里出现这些即整条属性丢弃（防 `expression()` / `javascript:` / `url(javascript:`） */
const DANGEROUS_ATTR_VALUE = /(javascript\s*:|vbscript\s*:|expression\s*\(|data\s*:\s*text\/html)/i;

/** 解析一个开标签的原始字符串（`<name attr="v" ...>`），产出净化后的标签（或空串表示丢弃标签、保留内容） */
function sanitizeOpenTag(raw: string): string {
  const m = /^<\s*([a-zA-Z][a-zA-Z0-9]*)([\s\S]*?)\/?>$/.exec(raw);
  if (!m) return '';
  const name = m[1].toLowerCase();
  const attrSrc = m[2] || '';
  if (DROP_WITH_CONTENT.has(name)) return '\u0000DROP'; // 具名标记，交由外层连内容一起删
  if (!ALLOWED_TAGS.has(name)) return ''; // 未知标签：去标签、保留内部文字

  const attrs: string[] = [];
  // 逐个属性：name 或 name=value / name='value' / name="value"
  const attrRe = /([a-zA-Z_:][a-zA-Z0-9_.:-]*)(?:\s*=\s*("([^"]*)"|'([^']*)'|([^\s"'>]+)))?/g;
  let am: RegExpExecArray | null;
  while ((am = attrRe.exec(attrSrc))) {
    const an = am[1].toLowerCase();
    if (!ALLOWED_ATTRS.has(an)) continue; // 非白名单属性（含所有 on*）直接丢
    const av = am[3] ?? am[4] ?? am[5] ?? '';
    if (DANGEROUS_ATTR_VALUE.test(av)) continue;
    // 属性值再转义引号，避免闭合属性后注入新标签
    const safeVal = av.replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    attrs.push(safeVal === '' ? an : `${an}="${safeVal}"`);
  }
  return attrs.length ? `<${name} ${attrs.join(' ')}>` : `<${name}>`;
}

/**
 * 富文本/表格 HTML 净化：白名单标签 + 白名单属性，丢弃脚本/样式/外联整块与事件属性。
 * 面向「允许真实排版标签、但绝不放进可执行内容」的场景（表格、补充协议表）。
 */
export function sanitizeRichHtml(html: unknown): string {
  const src = String(html ?? '');
  if (!src) return '';
  // 先整体掐掉注释，避免注释里的标签干扰
  const s = src.replace(/<!--[\s\S]*?-->/g, '');

  // 逐段扫描：<...> 与文本交替
  let out = '';
  let i = 0;
  const len = s.length;
  while (i < len) {
    const lt = s.indexOf('<', i);
    if (lt < 0) {
      out += s.slice(i);
      break;
    }
    // 该 '<' 之前的文本原样保留（文本里的裸 & 已由源本身是合法 HTML 处理；不重复转义）
    out += s.slice(i, lt);
    // 紧随 '<' 的不是标签起始字符（字母或 '/'）→ 视为正文里的字面 '<'，转义后当文本输出
    if (!/[a-zA-Z/]/.test(s[lt + 1] || '')) {
      out += '&lt;';
      i = lt + 1;
      continue;
    }
    const gt = s.indexOf('>', lt);
    if (gt < 0) {
      // 未闭合的 '<'：当作纯文本转义输出
      out += escapeHtmlText(s.slice(lt));
      break;
    }
    const raw = s.slice(lt, gt + 1);
    // 合法的单标签内不会再出现 '<'；出现说明这里的 '<' 是正文里的字面量 → 转义后当文本
    if (raw.indexOf('<', 1) >= 0) {
      out += '&lt;';
      i = lt + 1;
      continue;
    }
    i = gt + 1;

    // 结束标签 </name>
    if (/^<\s*\//.test(raw)) {
      const cm = /^<\s*\/\s*([a-zA-Z][a-zA-Z0-9]*)\s*>$/.exec(raw);
      const cn = cm ? cm[1].toLowerCase() : '';
      if (DROP_WITH_CONTENT.has(cn)) continue; // 理论上已被开标签整块处理，兜底
      if (ALLOWED_TAGS.has(cn)) out += `</${cn}>`;
      continue;
    }

    const tag = sanitizeOpenTag(raw);
    if (tag === '\u0000DROP') {
      // 丢弃整块：从当前位置起找匹配的 </name> 一并跳过
      const nm = /^<\s*([a-zA-Z][a-zA-Z0-9]*)/.exec(raw)?.[1]?.toLowerCase() || '';
      const closeRe = new RegExp(`<\\s*/\\s*${nm}\\s*>`, 'i');
      const rest = s.slice(i);
      const cm = closeRe.exec(rest);
      if (cm) i += cm.index + cm[0].length;
      continue;
    }
    out += tag;
  }
  return out;
}

/** 是否为安全协议（供内部属性/URL 判断复用；与 `safe-url.ts` 口径一致：相对路径或 http(s)） */
export function isSafeUrl(value: unknown): boolean {
  const url = String(value ?? '').trim();
  if (!url) return false;
  if (url.startsWith('/') && !url.startsWith('//')) return true;
  const lower = url.toLowerCase();
  if (!/^[a-z][a-z0-9+.-]*:/.test(lower)) return false;
  return lower.startsWith('http://') || lower.startsWith('https://');
}
