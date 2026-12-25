#!/usr/bin/env node
/**
 * Wave 0 黑盒录制基线脚本（对 NestJS 原应用录制，并对指定构建重放）。
 *
 * 用法（PowerShell / Node 均可）：
 *   node scripts/rust-record/record-baseline.mjs                 # 录制原 NestJS 并自回放
 *   node scripts/rust-record/record-baseline.mjs --replay-build "path/to/cms-server.exe"
 *
 * 前置条件：Docker 中运行隔离 PostgreSQL（默认 127.0.0.1:55432，可用 RECORD_PG_* 环境变量覆盖）。
 */
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(__dirname, '..', '..');
const serverDir = fs.existsSync(path.join(root, 'reference', 'server'))
  ? path.join(root, 'reference', 'server')
  : path.join(root, 'server');

const pgHost = process.env.RECORD_PG_HOST || '127.0.0.1';
const pgPort = process.env.RECORD_PG_PORT || '55432';
const pgUser = process.env.RECORD_PG_USER || 'cms';
const pgPassword = process.env.RECORD_PG_PASSWORD || 'postgres';
const pgDb = process.env.RECORD_PG_DB || 'cms_record';
const databaseUrl = `postgresql://${pgUser}:${encodeURIComponent(pgPassword)}@${pgHost}:${pgPort}/${pgDb}?schema=public`;

// 确保 `node` 解析到真实的 node.exe（本机 PATH 上可能是 node.cmd 包装，Rust Command 直接 spawn 找不到）
const realNodeDir = path.dirname(process.execPath);
const rustAnythingExe = process.platform === 'win32' ? 'rust-anything.exe' : 'rust-anything';
const cargoBin = path.join(process.env.USERPROFILE || process.env.HOME || '', '.cargo', 'bin');
const rustAnythingPath = fs.existsSync(path.join(cargoBin, rustAnythingExe))
  ? path.join(cargoBin, rustAnythingExe)
  : rustAnythingExe;

const recordEnv = {
  ...process.env,
  PATH: `${realNodeDir};${cargoBin};${process.env.PATH || ''}`,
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
// 清除根 .env 可能注入的外部 LLM / MinIO 配置干扰
for (const k of Object.keys(recordEnv)) {
  if (/^AI_|^MINIO_|^OSS_/i.test(k)) delete recordEnv[k];
}
fs.mkdirSync(recordEnv.UPLOAD_DIR, { recursive: true });
fs.mkdirSync(path.join(root, '.tmp-build'), { recursive: true });

function run(cmd, args, opts = {}) {
  console.log(`\n>>> ${cmd} ${args.join(' ')}`);
  const r = spawnSync(cmd, args, {
    cwd: root,
    env: recordEnv,
    stdio: 'inherit',
    ...opts,
  });
  if (r.status !== 0) {
    throw new Error(`command failed (${r.status}): ${cmd} ${args.join(' ')}`);
  }
}

// 1. 确认 PG 可达并执行 prisma migrate deploy
execFileSync(
  process.execPath,
  [path.join(serverDir, 'node_modules', 'prisma', 'build', 'index.js'), 'migrate', 'deploy'],
  { cwd: serverDir, env: recordEnv, stdio: 'inherit' },
);

// 2. 录制（指定 --run-from-root 包装：server/dist/src/main.js 相对于仓库根目录）
const serverEntry = path.join('server', 'dist', 'src', 'main.js');
if (!fs.existsSync(path.join(root, serverEntry))) {
  run(process.execPath, [path.join(serverDir, 'node_modules', '@nestjs', 'cli', 'bin', 'nest.js'), 'build'], {
    cwd: serverDir,
  });
}

const recordArgs = [
  'app',
  'record',
  '.',
  '--http',
  '--ready',
  'GET /api/health',
  '--ready-timeout',
  '120',
  '--timeout',
  '60',
  '--no-traps',
  '--normalize',
  'timestamps',
  '--normalize',
  'storage_key=[0-9]{4}-[0-9]{2}/[0-9]+-[a-z0-9]+',
  '--normalize',
  'jwt=eyJ[A-Za-z0-9_-]+\\.[A-Za-z0-9_-]+\\.[A-Za-z0-9_-]+',
  '--normalize',
  'ms_latency="(dbLatencyMs|uptimeSec)":[0-9]+',
  '--inputs',
  path.join('scripts', 'rust-record', 'inputs.jsonl'),
  '--db-reset',
  'node scripts/rust-record/db-reset.cjs',
  '--',
  'node',
  serverDir.endsWith('reference/server') || serverDir.replace(/\\/g, '/').endsWith('reference/server')
    ? 'reference/server/dist/src/main.js'
    : 'server/dist/src/main.js',
];
run(rustAnythingPath, recordArgs);

// 3. 原应用自回放确认 100%
run(rustAnythingPath, ['app', 'replay', '.']);

// 4. 若传入 --replay-build，额外对该二进制重放
const buildIdx = process.argv.indexOf('--replay-build');
if (buildIdx >= 0 && process.argv[buildIdx + 1]) {
  run(rustAnythingPath, ['app', 'replay', '.', '--build', process.argv[buildIdx + 1]]);
}
