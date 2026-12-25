/**
 * **docxtemplater 渲染器**（docxtemplater 3.x 免费核心 + PizZip；MIT）。
 *
 * 用途：合同 Word 导出从 html-to-docx 迁移后，模板改为「上传 .docx」，本服务把变量填进
 * 模板里的 `{占位符}`，并据 `{#数组}…{/数组}` 循环展开表格行。
 *
 * 语法（docxtemplater 默认，单花括号）：
 * - 标量：`{合同名称}`、`{供应商名称}` …
 * - 表格循环：在**同一行**的首个单元格写 `{#合同清单}`、单元格内写 `{名称}`、行末单元格写
 *   `{/合同清单}` —— docxtemplater 会把这整行按数组重复（`docxtemplater` 的 table 行循环）。
 *   若模板作者把 `{#x}`/`{/x}` 放在行内任意位置，docxtemplater 也能识别整行重复。
 *
 * 安全：模板**必须**开启 `nullGetter` 返回空串（缺值不留 `{tag}` 残字），并用 `docxtemplater`
 * 的默认转义（它会把值里的 XML 特殊字符转义，天然不受 H3 那类页脚 XML 注入影响）。
 */

import PizZip from 'pizzip';
import Docxtemplater from 'docxtemplater';

export interface DocxRenderData {
  [key: string]: unknown;
}

/**
 * 用模板字节 + 数据渲染出 docx。
 * @param templateBuf .docx 模板（占位符为 `{名}` / `{#循环}…{/循环}`）
 * @param data 变量值（键与占位符同名）
 */
export function renderDocxTemplate(templateBuf: Buffer | Uint8Array, data: DocxRenderData): Buffer {
  const zip = new PizZip(Buffer.from(templateBuf));
  let doc: Docxtemplater;
  try {
    doc = new Docxtemplater(zip, {
      paragraphLoop: true,
      linebreaks: true,
      // 缺值 → 空串（不留下 {占位符} 残字，也不抛错打断导出）
      nullGetter: () => '',
    });
  } catch (e: any) {
    // 模板本身结构损坏（非 .docx / zip 坏）→ 明确报错
    const msg = e?.properties?.errors
      ? e.properties.errors.map((x: any) => x?.properties?.explanation || x?.message).join('; ')
      : e?.message || String(e);
    const err = new Error(`Word 模板解析失败：${msg}`) as Error & { cause?: unknown };
    err.cause = e;
    throw err;
  }

  doc.render(data as any);

  const out = doc.getZip().generate({ type: 'nodebuffer', compression: 'DEFLATE' }) as Buffer;
  return Buffer.from(out);
}
