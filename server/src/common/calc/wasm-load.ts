/**
 * wasm 产物（`packages/calc/wasm/*-node`，CJS）的双环境加载器。
 *
 * - CJS（nest build 产物、ts-node 注册的 `.spec.ts`）：全局 `require` 可用，直接按相对本文件的路径加载。
 * - ESM（Node 原生类型擦除加载的 `.mts` spec）：没有 `require`，退用 `createRequire`，
 *   按 cwd 找 `server/package.json` 解析同一个绝对路径（`npm test` 的 cwd 就是 `server/`）。
 *
 * 两种环境下 `CMS_CALC_ENGINE=wasm` 都能真的启用 wasm，而不再在 ESM 测试里静默回退 ts。
 */
import { createRequire } from 'node:module';
import path from 'node:path';

export function loadWasmNodeModule(relFromCalcDir: string): unknown {
  if (typeof require === 'function') return require(relFromCalcDir);
  const serverDir = path.basename(process.cwd()) === 'server' ? process.cwd() : path.join(process.cwd(), 'server');
  const abs = path.resolve(path.join(serverDir, 'src/common/calc'), relFromCalcDir);
  return createRequire(path.join(serverDir, 'package.json'))(abs);
}
