import { amountToChineseCapital } from '@cms/calc/money';
import { htmlTemplateToDocx } from '../src/common/utils/html-to-docx-blocks';
import { renderDocxTemplate } from '../src/common/utils/docx-template-render';
import JSZip from 'jszip';

/**
 * 人工冒烟校验（2026-12 更新）：
 * - 金额大写；
 * - 合同 Word 导出链路：HTML 模板 → .docx 模板字节（htmlToDocxTemplate）→ docxtemplater 填充
 *   （renderDocxTemplate）。原先基于已移除的 html-to-docx + 底层 XML 补丁（docx-patch），
 *   迁移到 docxtemplater/docx 后该补丁已删除，这里改用真实导出两步走。
 *
 * 用法（在 server/ 下）：node --require ts-node/register scripts/verify-features.ts
 */
async function main() {
  console.log('=== 1) 金额大写校验 ===');
  const cases: [number, string][] = [
    [0, '零元整'],
    [1234560, '壹佰贰拾叁万肆仟伍佰陆拾元整'],
    [1234.56, '壹仟贰佰叁拾肆元伍角陆分'],
    [100.5, '壹佰元伍角整'],
    [100.05, '壹佰元零伍分'],
    [0.01, '壹分'],
    [1080000.0, '壹佰零捌万元整'],
  ];
  for (const [n, exp] of cases) {
    const r = amountToChineseCapital(n);
    console.log(`  ${n} => ${r}  ${r === exp ? 'OK' : '❌ 期望 ' + exp}`);
  }

  console.log('=== 2) 合同 Word 导出链路校验（HTML → .docx 模板 → docxtemplater 填充） ===');
  // 模板 HTML：占位符 {{名}} 会被归一到 docxtemplater 的 {名}
  const html =
    '<html><body><h1>采购合同</h1><p>合同金额：{{合同额大写}}</p>' +
    '<table><tr><td>名称</td><td>数量</td></tr>' +
    '<tr><td>{#合同清单}{名称}</td><td>{数量}{/合同清单}</td></tr></table></body></html>';

  // ① HTML → .docx 模板字节（含页眉/页脚/页码，docx 库原生实现）
  const tplBuf = await htmlTemplateToDocx(html, {
    header: '合同编号：HT-001    项目名称：紫金街项目',
    pageNumber: true,
  });

  // 模板应为合法 docx（zip），且占位符已归一成单花括号
  const tplZip = await JSZip.loadAsync(tplBuf);
  const tplDoc = (await tplZip.file('word/document.xml')!.async('string'));

  // ② docxtemplater 填充：标量 + 表格行循环
  const outBuf = renderDocxTemplate(tplBuf, {
    合同额大写: '壹佰万元整',
    合同清单: [
      { 名称: '步道砖', 数量: 100 },
      { 名称: '盲道砖', 数量: 50 },
    ],
  });
  const outZip = await JSZip.loadAsync(outBuf);
  const outDoc = await outZip.file('word/document.xml')!.async('string');

  console.log('  模板 docx 字节数:', tplBuf.length);
  console.log('  模板占位符归一为单花括号:', /{合同额大写}/.test(tplDoc), '且无 {{}}:', !/\{\{/.test(tplDoc));
  console.log('  产出 docx 字节数:', outBuf.length);
  console.log('  标量已填充:', outDoc.includes('壹佰万元整'));
  console.log('  表格行已展开（步道砖/盲道砖均出现）:', outDoc.includes('步道砖') && outDoc.includes('盲道砖'));
  console.log('  无残留占位符:', !/\{合同额大写\}/.test(outDoc) && !/\{#合同清单\}/.test(outDoc));
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
