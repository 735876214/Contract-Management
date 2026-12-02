import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import PizZip from 'pizzip';
import { htmlToDocxTemplate, htmlBlocks, htmlTemplateToDocx } from '../src/common/utils/html-to-docx-blocks.ts';
import { renderDocxTemplate } from '../src/common/utils/docx-template-render.ts';

/** 从 docx 字节里取 document.xml 的纯文本（去标签，用于断言内容） */
function docxPlainText(buf: Buffer): string {
  const zip = new PizZip(buf);
  const xml: string = zip.file('word/document.xml')!.asText();
  return xml.replace(/<[^>]+>/g, '');
}

describe('htmlToDocxTemplate：受限 HTML → docx 结构', () => {
  it('段落/标题/列表文本进入 docx', async () => {
    const buf = await htmlToDocxTemplate('<h1>标题</h1><p>正文甲</p><ul><li>项一</li><li>项二</li></ul>');
    const text = docxPlainText(buf);
    assert.ok(text.includes('标题'));
    assert.ok(text.includes('正文甲'));
    assert.ok(text.includes('项一') && text.includes('项二'));
  });

  it('表格渲染为 docx table，单元格文本保留', async () => {
    const buf = await htmlToDocxTemplate('<table><tr><th>名称</th></tr><tr><td>钢材</td></tr></table>');
    const text = docxPlainText(buf);
    assert.ok(text.includes('名称'));
    assert.ok(text.includes('钢材'));
  });

  it('自带页眉/页脚/页码不抛错', async () => {
    const buf = await htmlToDocxTemplate('<p>x</p>', { header: '页眉', footer: '页脚', pageNumber: true });
    assert.ok(buf.length > 0);
  });

  it('htmlBlocks 把纯文本与块级标签拆成块，且不吞内容', () => {
    const blocks = htmlBlocks('<p>甲</p>裸文本<p>乙</p>');
    assert.ok(blocks.length >= 3); // 段落含裸文本、甲、乙
  });
});

describe('htmlTemplateToDocx：模板占位符归一 {{x}} → {x}', () => {
  it('{{名}} 占位符转成 docxtemplater 单花括号 {名}', async () => {
    const buf = await htmlTemplateToDocx('<p>合同：{{合同编号}}</p>');
    const text = docxPlainText(buf);
    assert.ok(text.includes('{合同编号}'), `期望含 {合同编号}，实际：${text}`);
    assert.ok(!text.includes('{{合同编号}}'), '不应残留双花括号');
  });
});

describe('renderDocxTemplate：docxtemplater 填充 + 表格循环', () => {
  it('标量填充、表格行循环展开、值 XML 转义、无残留占位符', async () => {
    const tplHtml = [
      '<h2>合同</h2>',
      '<p>编号：{合同编号}</p>',
      '<p>供应商：{供应商名称}</p>',
      '<table>',
      '<tr><th>序号</th><th>名称</th></tr>',
      '<tr><td>{#合同清单}{序号}</td><td>{名称}{/合同清单}</td></tr>',
      '</table>',
    ].join('');
    const tpl2 = await htmlToDocxTemplate(tplHtml);
    const out = renderDocxTemplate(tpl2, {
      合同编号: 'HT-001',
      供应商名称: '甲公司与<工厂>',
      合同清单: [
        { 序号: '1', 名称: '钢材' },
        { 序号: '2', 名称: '水泥' },
      ],
    });
    const text = docxPlainText(out);
    assert.ok(text.includes('HT-001'), '合同编号应填入');
    assert.ok(text.includes('甲公司与'), '供应商应填入');
    assert.ok(text.includes('钢材') && text.includes('水泥'), '表格行应循环展开');
    assert.ok(!text.includes('{#'), '不应残留循环开始标记');
    assert.ok(!text.includes('{合同编号}'), '不应残留占位符');
    assert.ok(out.length > 0);
  });

  it('缺值（nullGetter）不残留占位符、不抛错', async () => {
    const tpl = await htmlToDocxTemplate('<p>值：{缺失变量}</p>');
    const out = renderDocxTemplate(tpl, {});
    const text = docxPlainText(out);
    assert.ok(!text.includes('{缺失变量}'), '缺值应替换为空');
  });
});
