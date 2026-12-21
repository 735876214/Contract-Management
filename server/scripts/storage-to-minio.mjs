#!/usr/bin/env node
/**
 * 本地磁盘 → MinIO 桶 一次性搬迁（**幂等，可重复执行**）。
 *
 * 用法（必须在 server 目录执行，且先 build）：
 *   cd server
 *   npm run build
 *   MINIO_ENDPOINT="http://localhost:9000" MINIO_ACCESS_KEY=... MINIO_SECRET_KEY=... MINIO_BUCKET=cms-files \
 *     UPLOAD_DIR="/data/uploads" node scripts/storage-to-minio.mjs            # 预演（只列计划，不写桶）
 *   ... node scripts/storage-to-minio.mjs --apply                             # 真搬
 *
 * 口径：
 * - 对象名 = 相对键（与本地目录里的相对路径完全一致，**不改库里的任何字段**）；
 * - 已存在的对象跳过（幂等）；--force 可覆盖；
 * - 只用 build 产物里的 MinioStorageService（配置解析与线上同一套：normalizeMinioConfig）；
 * - 搬完用 node scripts/storage-audit.mjs --s3 对账（missing/orphans/duplicates/invalid）。
 */
import { readdir, readFile } from 'node:fs/promises';
import path from 'node:path';
import { resolveUploadRoot } from '../dist/src/common/utils/storage-keys.js';
import { MinioStorageService } from '../dist/src/common/services/storage.minio.js';

const args = process.argv.slice(2);
const apply = args.includes('--apply');
const force = args.includes('--force');
const root = resolveUploadRoot(process.env.UPLOAD_DIR);

async function walk(dir, prefix = '') {
  const out = [];
  let entries;
  try {
    entries = await readdir(dir, { withFileTypes: true });
  } catch (e) {
    throw new Error('读取上传目录失败：' + dir + '（UPLOAD_DIR 是否正确？）——' + (e?.code || e?.message || e));
  }
  for (const e of entries) {
    const rel = prefix ? prefix + '/' + e.name : e.name;
    if (e.isDirectory()) out.push(...(await walk(path.join(dir, e.name), rel)));
    else if (e.isFile()) out.push(rel);
  }
  return out;
}

async function main() {
  const svc = new MinioStorageService();
  console.log('[storage-to-minio] 源目录: ' + root + ' → 桶: ' + svc.bucket);
  const localKeys = await walk(root);
  console.log('[storage-to-minio] 本地文件: ' + localKeys.length + ' 个');
  let existing = new Set();
  try {
    existing = new Set(await svc.listKeys());
  } catch (e) {
    console.error('[storage-to-minio] 列桶失败（确认 MINIO_* 与桶是否已建）：', e?.message || e);
    process.exitCode = 1;
    return;
  }
  console.log('[storage-to-minio] 桶内已有对象: ' + existing.size + ' 个');

  let todo = 0, skipped = 0, done = 0;
  for (const key of localKeys) {
    if (existing.has(key) && !force) { skipped += 1; continue; }
    todo += 1;
    if (!apply) { if (todo <= 30) console.log('  (预演) ' + key); continue; }
    const abs = path.join(root, ...key.split('/'));
    const buf = await readFile(abs);
    const sub = path.posix.dirname(key);
    await svc.save(buf, { sub: sub === '.' ? undefined : sub, name: path.posix.basename(key), ext: path.extname(key) });
    done += 1;
  }
  console.log('[storage-to-minio] ' + (apply ? '已搬 ' + done + ' 个' : '待搬 ' + todo + ' 个（预演）') + '；跳过已存在 ' + skipped + ' 个');
  if (!apply) console.log('预演完成。确认后加 --apply 真搬。');
  console.log('搬完请跑：DATABASE_URL=... node scripts/storage-audit.mjs --s3');
}

main().catch((e) => { console.error('[storage-to-minio] 执行失败:', e); process.exitCode = 1; });
