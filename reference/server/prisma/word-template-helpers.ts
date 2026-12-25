/**
 * 合同模板「HTML → .docx 模板文件」的落地辅助（供 seed 与存量迁移脚本共用）。
 *
 * 迁移后合同 Word 导出走 docxtemplater，模板必须是 .docx 文件（`Template.fileUrl` 指向的相对键）。
 * 本模块把模板 HTML（占位符 `{{名}}`）转成 docx，落盘到 StorageService（默认 `UPLOAD_DIR`），
 * 返回 `{ fileUrl, fileName }` 供写库。
 */
import { StorageService } from '../src/common/services/storage.service';
import { htmlTemplateToDocx } from '../src/common/utils/html-to-docx-blocks';

export interface WordTemplateFile {
  fileUrl: string;
  fileName: string;
}

/**
 * 把模板 HTML 转成 .docx 并落盘。
 * @param html 模板正文（占位符 `{{名}}`，会自动归一为 docxtemplater 的 `{名}`）
 * @param name 逻辑文件名（落库给用户看；实际存储文件名用时间戳避免撞名）
 */
export async function writeWordTemplate(
  html: string,
  name: string,
  pageSetup?: { header?: string; footer?: string; pageNumber?: boolean } | null,
): Promise<WordTemplateFile> {
  const buffer = await htmlTemplateToDocx(html || '', {
    header: pageSetup?.header,
    footer: pageSetup?.footer,
    pageNumber: pageSetup?.pageNumber ?? false,
  });
  const storage = new StorageService();
  const safeName = `${(name || 'template').replace(/[\\/:*?"<>|]/g, '_')}-${Date.now()}.docx`;
  const saved = await storage.save(buffer, { sub: 'templates', ext: '.docx', name: safeName });
  return { fileUrl: saved.key, fileName: `${name || '合同模板'}.docx` };
}
