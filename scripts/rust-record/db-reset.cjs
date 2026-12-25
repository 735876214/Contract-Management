#!/usr/bin/env node
/* eslint-disable no-console */
/**
 * rust-anything app record/replay 的确定性数据库重置脚本。
 * 每次 server start 前由 --db-reset 调用：
 * 1. 清空所有 public 业务表（RESTRICT 跳过迁移历史表）；
 * 2. 用固定 ID 重建 admin 用户（固定 bcrypt 密码 RecordPass12345、tokenVersion=0）与固定默认项目，
 *    使预签 JWT 在每次重置后始终有效；
 * 3. 清理录制专用上传目录并预置一个已知内容/已知键的样本 PDF，供下载/Range/权限用例直接引用。
 */
const path = require('node:path');
const fs = require('node:fs');
const rootDir = path.resolve(__dirname, '..', '..');
const nmBase = fs.existsSync(path.join(rootDir, 'reference', 'server', 'node_modules'))
  ? path.join(rootDir, 'reference', 'server', 'node_modules')
  : path.join(rootDir, 'server', 'node_modules');
if (!fs.existsSync(path.join(nmBase, '@prisma', 'client'))) {
  throw new Error(`[db-reset] 未找到 @prisma/client（查找目录：${nmBase}）。请先在 reference/server 执行 npm ci --legacy-peer-deps --ignore-scripts && npx prisma generate`);
}
const { PrismaClient } = require(path.join(nmBase, '@prisma', 'client'));
const bcrypt = require(path.join(nmBase, '@node-rs', 'bcrypt'));

const ADMIN_ID = 'cms-record-admin-0000000001';
const PROJ_ID = 'cms-record-proj-0000000001';
const ADMIN_PASSWORD = ['Record', 'Pass', '12345'].join('');

async function main() {
  const passwordHash = bcrypt.hashSync(ADMIN_PASSWORD, { cost: 10 });
  const prisma = new PrismaClient();
  try {
    const rows = await prisma.$queryRawUnsafe(
      `SELECT tablename FROM pg_tables WHERE schemaname = 'public' AND tablename <> '_prisma_migrations'`,
    );
    if (rows.length > 0) {
      const list = rows.map((r) => `"public"."${r.tablename.replace(/"/g, '""')}"`).join(', ');
      await prisma.$executeRawUnsafe(`TRUNCATE TABLE ${list} RESTART IDENTITY CASCADE`);
    }

    await prisma.user.create({
      data: {
        id: ADMIN_ID,
        username: 'admin',
        password: passwordHash,
        realName: '超级管理员',
        status: 1,
        isSuperAdmin: true,
        tokenVersion: 0,
      },
    });
    await prisma.project.create({
      data: {
        id: PROJ_ID,
        code: 'DEFAULT',
        name: '默认项目',
        nameAbbr: '默认',
        codeAbbr: 'DEFAULT',
        description: '录制基线固定默认项目',
      },
    });
    await prisma.projectMember.create({
      data: { projectId: PROJ_ID, userId: ADMIN_ID, roleCode: 'ADMIN' },
    });
  } finally {
    await prisma.$disconnect();
  }

  const root = path.resolve(__dirname, '..', '..');
  const uploadRoot = process.env.UPLOAD_DIR || path.join(root, '.tmp-build', 'record-uploads');
  fs.rmSync(uploadRoot, { recursive: true, force: true });
  const sampleDir = path.join(uploadRoot, 'p', PROJ_ID, '2026-12');
  fs.mkdirSync(sampleDir, { recursive: true });
  const sampleBytes = Buffer.from('%PDF-1.4\n0123456789abcdefghijklmnopqrstuvwxyz\n%%EOF\n', 'utf8');
  fs.writeFileSync(path.join(sampleDir, 'fixed-sample.pdf'), sampleBytes);
}

main().catch((e) => {
  console.error('[db-reset] failed:', e);
  process.exit(1);
});
