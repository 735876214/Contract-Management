#!/usr/bin/env node
/**
 * 重建 `packages/calc/wasm/**` 产物（cms-calc + cms-csv）。
 *
 * 前置：Rust 工具链 + wasm32-unknown-unknown + wasm-pack（见 docs/rust-wasm-toolchain.md）。
 * 产物入库（与 calc 的 .js/.d.ts 同理）；改 `rust/` 下 Rust 源码后**必须**跑本脚本重建，
 * 否则 wasm 产物与 Rust 源漂移（差分测试仍会过，但跑的是旧 wasm）。
 *
 * 用法：node rust/build-wasm.mjs
 *   - `--web`  只出 --target web（给 web/vite）
 *   - `--node` 只出 --target nodejs（给 server/CJS）
 *   - 默认两者都出
 */
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, rmSync, statSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const OUT_ROOT = path.join(HERE, '..', 'packages', 'calc', 'wasm');

const wantWeb = !process.argv.includes('--node');
const wantNode = !process.argv.includes('--web');

function run(crate, target, outDir) {
  console.log(`[wasm] build ${crate} --target ${target} -> ${path.relative(HERE, outDir)}`);
  execFileSync(
    'wasm-pack',
    ['build', crate, '--target', target, '--release', '--out-dir', outDir],
    { stdio: 'inherit', cwd: HERE, env: { ...process.env, CARGO_HTTP_CHECK_REVOKE: 'false' } },
  );
}

/** wasm-pack 会把 --out-dir 相对 crate 目录解析，故用绝对路径最稳；建好后删掉其 .gitignore（内容 '*'） */
function build(crate, target, subdir) {
  const abs = path.join(OUT_ROOT, subdir);
  if (existsSync(abs)) rmSync(abs, { recursive: true, force: true });
  mkdirSync(path.dirname(abs), { recursive: true });
  run(crate, target, abs);
  const gi = path.join(abs, '.gitignore');
  if (existsSync(gi)) rmSync(gi, { force: true });
}

if (wantWeb) {
  build('cms-calc', 'web', 'calc');
  build('cms-csv', 'web', 'csv');
  build('cms-offline', 'web', 'offline');
}
if (wantNode) {
  build('cms-calc', 'nodejs', 'calc-node');
  build('cms-csv', 'nodejs', 'csv-node');
  build('cms-offline', 'nodejs', 'offline-node');
}
console.log('[wasm] 完成。产物在 ' + path.relative(HERE, OUT_ROOT));
