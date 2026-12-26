import DOMPurify from 'dompurify';

/**
 * 富文本 HTML 的渲染前净化（2026-10-18 安全修复）。
 *
 * 条款 / 合同模板 / 采购文档的 HTML 由有编辑权限的用户录入并落库，模板变量（项目名、供应商名等）
 * 服务端替换时**不做 HTML 转义**；直接 `dangerouslySetInnerHTML` 会形成存储型 XSS。
 * 所有渲染用户可编辑 HTML 的位置都必须先过这里。
 */
export function sanitizeHtml(html: unknown): string {
  return DOMPurify.sanitize(String(html ?? ''), {
    USE_PROFILES: { html: true },
    ADD_ATTR: ['contenteditable'],
  });
}

/** 完整打印页 HTML 净化：保留 `<style>` 排版，但剥离脚本、危险标签及事件属性 */
export function sanitizePrintHtml(html: unknown): string {
  return DOMPurify.sanitize(String(html ?? ''), {
    WHOLE_DOCUMENT: true,
    ADD_TAGS: ['style'],
    FORBID_TAGS: ['script', 'iframe', 'object', 'embed', 'form'],
  });
}

/** 校验链接协议，仅允许站内相对路径、http(s) 与 blob */
export function safeHref(url: unknown): string | undefined {
  const s = String(url ?? '').trim();
  if (!s) return undefined;
  if (s.startsWith('/') && !s.startsWith('//')) return s;
  try {
    const parsed = new URL(s, window.location.origin);
    if (parsed.protocol === 'http:' || parsed.protocol === 'https:' || parsed.protocol === 'blob:') {
      return s;
    }
  } catch {
    return undefined;
  }
  return undefined;
}
