import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { escapeHtmlText, sanitizeRichHtml, isSafeUrl } from '../src/common/utils/html-sanitize.ts';

/**
 * 合同模板导出 HTML 净化 / 文本转义单测（H1/H2 审计修复的回归锁）。
 *
 * 背景：`template.service.generate()` 会把「变量值（纯文本）」与「表格/补充协议表（富文本）」
 * 拼进合同正文再交 html-to-docx 生成 Word。此前变量值经 renderTemplate 原样插入不转义 →
 * formData 里塞 `<w:t>`/`<table>` 可破坏或注入文档结构；补充协议表可带任意 HTML/脚本。
 * 本测锁死两条口径：纯文本必转义、富文本必过白名单。
 */

describe('escapeHtmlText：纯文本值全部实体化，不含任何标签', () => {
  it('尖括号与 & 被转义，注入标签失效', () => {
    assert.equal(escapeHtmlText('<w:t>x</w:t>'), '&lt;w:t&gt;x&lt;/w:t&gt;');
    assert.equal(escapeHtmlText('<table><tr><td>注入</td></tr></table>'),
      '&lt;table&gt;&lt;tr&gt;&lt;td&gt;注入&lt;/td&gt;&lt;/tr&gt;&lt;/table&gt;');
  });

  it('引号与单引号被转义，闭合属性注入失效', () => {
    assert.equal(escapeHtmlText('a" onmouseover="x'), 'a&quot; onmouseover=&quot;x');
    assert.equal(escapeHtmlText("a'b"), 'a&#39;b');
  });

  it('null/undefined → 空串；普通文本（中文/数字/金额）原样保留', () => {
    assert.equal(escapeHtmlText(null), '');
    assert.equal(escapeHtmlText(undefined), '');
    assert.equal(escapeHtmlText('滨江项目 1,234.00 元'), '滨江项目 1,234.00 元');
    assert.equal(escapeHtmlText(0), '0');
  });
});

describe('sanitizeRichHtml：富文本白名单净化', () => {
  it('表格结构标签被保留（正常用法不受影响）', () => {
    const src = '<table><thead><tr><th>名称</th></tr></thead><tbody><tr><td>钢材</td></tr></tbody></table>';
    assert.equal(sanitizeRichHtml(src), src);
  });

  it('<script> 整块（含内容）被删除', () => {
    assert.equal(sanitizeRichHtml('<p>甲</p><script>alert(1)</script><p>乙</p>'), '<p>甲</p><p>乙</p>');
  });

  it('<style>/<iframe>/<object> 整块被删除', () => {
    assert.equal(
      sanitizeRichHtml('<style>.x{color:red}</style><iframe src="http://x"></iframe><object></object>'),
      '',
    );
  });

  it('on* 事件属性被剥离', () => {
    assert.equal(sanitizeRichHtml('<td onclick="alert(1)" colspan="2">甲</td>'), '<td colspan="2">甲</td>');
  });

  it('非白名单属性（如 style/src/href）被剥离', () => {
    assert.equal(sanitizeRichHtml('<span style="x" src="a" href="b" class="c">甲</span>'), '<span class="c">甲</span>');
  });

  it('未知标签：去标签保留内部文字（不整块删）', () => {
    assert.equal(sanitizeRichHtml('<marquee>跑马灯</marquee>'), '跑马灯');
  });

  it('属性值里的 javascript: 触发整条属性丢弃', () => {
    assert.equal(sanitizeRichHtml('<td title="javascript:alert(1)">甲</td>'), '<td>甲</td>');
  });

  it('未经闭合的 < 当作纯文本转义输出', () => {
    assert.equal(sanitizeRichHtml('<p>a<b</p>'), '<p>a&lt;b</p>');
  });

  it('空/null 输入 → 空串', () => {
    assert.equal(sanitizeRichHtml(''), '');
    assert.equal(sanitizeRichHtml(null), '');
  });

  it('注释被移除', () => {
    assert.equal(sanitizeRichHtml('<p>甲<!-- <script>x</script> -->乙</p>'), '<p>甲乙</p>');
  });
});

describe('isSafeUrl：协议白名单（与 safe-url 口径一致）', () => {
  it('相对路径与 http(s) 放行；javascript:/data:/file: 拒绝', () => {
    assert.equal(isSafeUrl('/api/files/a.pdf'), true);
    assert.equal(isSafeUrl('https://example.com/a'), true);
    assert.equal(isSafeUrl('javascript:alert(1)'), false);
    assert.equal(isSafeUrl('data:text/html,<script>'), false);
    assert.equal(isSafeUrl('file:///etc/passwd'), false);
    assert.equal(isSafeUrl('//host/x'), false);
    assert.equal(isSafeUrl(''), false);
  });
});
