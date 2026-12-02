/**
 * 存量合同模板一次性迁移：把 `content`（HTML）转为 .docx 模板并写回 `fileUrl`/`fileName`。
 *
 * 背景（2026-12 Word 导出迁移到 docxtemplater）：合同导出不再吃 HTML，必须用 .docx 模板文件。
 * 存量模板 content 是富文本 HTML、没有 fileUrl，导出会报错。本脚本把它们的 HTML 转成
 * docxtemplater 可用的 .docx（占位符 `{{名}}` 归一为 `{名}`），落盘并更新该模板**当前版本**行。
 *
 * 用法（在 server/ 下，需 DATABASE_URL 与 UPLOAD_DIR）：
 *   node --require ts-node/register scripts/migrate-word-templates.ts
 * 幂等：已有 fileUrl 的模板跳过，可重复执行。
 */
import { PrismaClient } from '@prisma/client';
import { writeWordTemplate } from '../prisma/word-template-helpers';

const prisma = new PrismaClient();

async function main() {
  const templates = await prisma.contractTemplate.findMany({
    where: { fileUrl: null, content: { not: null } },
    select: { id: true, name: true, content: true },
  });
  console.log(`[migrate] 待迁移模板 ${templates.length} 个`);
  let ok = 0;
  let failed = 0;
  for (const t of templates) {
    if (!t.content || !t.content.trim()) continue;
    try {
      const docx = await writeWordTemplate(t.content, t.name || '合同模板');
      // 仅更新该行（版本链下每个历史版本各自一行；这里迁移所有无 fileUrl 的 content 行）
      await prisma.contractTemplate.update({
        where: { id: t.id },
        data: { fileUrl: docx.fileUrl, fileName: docx.fileName },
      });
      ok += 1;
      console.log(`[migrate] ✔ ${t.name} → ${docx.fileUrl}`);
    } catch (e: any) {
      failed += 1;
      console.error(`[migrate] ✘ ${t.name}（${t.id}）失败：${e?.message || e}`);
    }
  }
  console.log(`[migrate] 完成：成功 ${ok}，失败 ${failed}`);
  await prisma.$disconnect();
  if (failed) process.exitCode = 1;
}

main().catch(async (e) => {
  console.error(e);
  await prisma.$disconnect();
  process.exit(1);
});
