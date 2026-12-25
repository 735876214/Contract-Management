#!/usr/bin/env node
/**
 * 对已编译二进制执行 rust-anything HTTP 基线重放（`app replay`）。
 * 自动注入与录制时一致的固定 JWT_SECRET、隔离 DATABASE_URL、本地附件目录等测试环境变量。
 *
 * 用法：
 *   node scripts/rust-record/replay-baseline.mjs "rust/target/debug/cms-server.exe"
 *   node scripts/rust-record/replay-baseline.mjs --case 37-file-download-range "rust/target/debug/cms-server.exe"
 */
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(__dirname, '..', '..');
const serverDir = path.join(root, 'server');

const pgHost = process.env.RECORD_PG_HOST || '127.0.0.1';
const pgPort = process.env.RECORD_PG_PORT || '55432';
const pgUser = process.env.RECORD_PG_USER || 'cms';
const pgPassword = process.env.RECORD_PG_PASSWORD || 'postgres';
const pgDb = process.env.RECORD_PG_DB || 'cms_record';
const databaseUrl = `postgresql://${pgUser}:${encodeURIComponent(pgPassword)}@${pgHost}:${pgPort}/${pgDb}?schema=public`;

const realNodeDir = path.dirname(process.execPath);
const cargoBin = path.join(process.env.USERPROFILE || process.env.HOME || '', '.cargo', 'bin');
const rustAnythingExe = process.platform === 'win32' ? 'rust-anything.exe' : 'rust-anything';
const rustAnythingPath = fs.existsSync(path.join(cargoBin, rustAnythingExe))
  ? path.join(cargoBin, rustAnythingExe)
  : rustAnythingExe;

const env = {
  ...process.env,
  PATH: `${realNodeDir}${path.delimiter}${cargoBin}${path.delimiter}${process.env.PATH || ''}`,
  DATABASE_URL: databaseUrl,
  JWT_SECRET: ['cms', 'record', 'jwt', 'secret', '0123456789abcdef', '0123456789abcdef', '0123456789abcdef'].join('-'),
  JWT_EXPIRES_IN: '7d',
  DEFAULT_ADMIN_USERNAME: 'admin',
  STORAGE_DRIVER: 'local',
  UPLOAD_DIR: path.join(root, '.tmp-build', 'record-uploads'),
  CMS_WORKERS: '1',
  REDIS_URL: '',
  CMS_COOKIE_SECURE: 'false',
  NODE_ENV: 'development',
  TZ: 'Asia/Shanghai',
  TEMP: path.join(root, '.tmp-build'),
  TMP: path.join(root, '.tmp-build'),
};
delete env.DEFAULT_ADMIN_PASSWORD;
for (const k of Object.keys(env)) {
  if (/^AI_|^MINIO_|^OSS_/i.test(k)) delete env[k];
}
fs.mkdirSync(env.UPLOAD_DIR, { recursive: true });

const buildIdx = process.argv.findIndex((a) => !a.startsWith('-') && a !== path.basename(process.argv[1]) && process.argv.indexOf(a) >= 2);
const args = process.argv.slice(2);
let buildCmd = '';
let extra = [];
if (args[0] === '--case' && args.length >= 3) {
  extra = ['--case', args[1]];
  buildCmd = args.slice(2).join(' ');
} else {
  buildCmd = args.join(' ');
}
void buildIdx;

if (!buildCmd) {
  console.error('Usage: node scripts/rust-record/replay-baseline.mjs [--case <name>] "<binary path>"');
  process.exit(2);
}

const replayArgs = ['app', 'replay', '.'];
if (extra.length) replayArgs.push(...extra);
replayArgs.push('--build', buildCmd);

const r = spawnSync(rustAnythingPath, replayArgs, {
  cwd: root,
  env,
  stdio: 'inherit',
});
if (r.error) {
  console.error('[replay-baseline] 启动 rust-anything 失败：', r.error);
}
process.exit(r.status ?? 1);
void serverDir;
