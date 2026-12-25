/**
 * wasm 产物（`packages/calc/wasm/*-node`，CJS）的加载器。
 *
 * 定位方式**不依赖「当前文件在第几层目录」**：`@cms/calc` 是 `file:../packages/calc` 的
 * 软链依赖（`server/node_modules/@cms/calc` → `packages/calc`），从 `@cms/calc` 的解析结果
 * 反推 `packages/calc` 根，再 `join(wasm, ...)`。
 *
 * 之前的实现用的是「相对本文件 4 层」的 `require('../../../../packages/...')`：
 * - ts-node 读源码：`server/src/common/calc` → 上 4 层 = 仓库根 → 命中 ✓
 * - **nest build 产物**：`server/dist/src/common/calc` → 上 4 层 = `server/` → `server/packages/…`
 *   不存在 ✗（Docker 里同理，`/app/server/packages` 不存在）→ 于是生产 `CMS_CALC_ENGINE=wasm`
 *   静默回退 ts（只打一条 warn）——「全量灰度」在生产等于没开。
 *
 * 现在两种运行方式共用一个锚点：CJS 直接用全局 `require`；ESM（Node 原生类型擦除加载的
 * `.mts` spec，没有 `require`）用 `createRequire` 从 cwd 的 `server/package.json` 起解析
 * （`npm test` 的 cwd 是 `server/`、仓库根也能解析到，见 `resolveCalcDir` 的候选顺序）。
 */
import { createRequire } from 'node:module';
import path from 'node:path';

/** 从某个 anchor 文件出发，尝试 `require.resolve('@cms/calc')` 拿到 packages/calc 目录。 */
function calcDirVia(anchorFile: string): string | null {
  try {
    const req = createRequire(anchorFile);
    return path.dirname(req.resolve('@cms/calc'));
  } catch {
    return null;
  }
}

/**
 * 找 `packages/calc` 根（= `@cms/calc` 包的目录）。
 *
 * 候选锚点按「离得最近 → 最远」：cwd 的 package.json、cwd/server 的 package.json。
 * CJS 下用全局 require 直接 `require.resolve('@cms/calc')`（按本文件所在模块解析）。
 */
function resolveCalcDir(): string {
  if (typeof require === 'function') {
    try {
      return path.dirname(require.resolve('@cms/calc'));
    } catch {
      /* fallthrough 到 createRequire 候选 */
    }
  }
  const cwd = process.cwd();
  for (const anchor of [path.join(cwd, 'package.json'), path.join(cwd, 'server', 'package.json')]) {
    const dir = calcDirVia(anchor);
    if (dir) return dir;
  }
  throw new Error(`[wasm-load] 找不到 @cms/calc 包目录（cwd=${cwd}）`);
}

/** ESM 下的 anchor 文件（cwd 的 package.json 或 cwd/server 的 package.json）。 */
function esmAnchor(): string {
  const cwd = process.cwd();
  const atCwd = path.join(cwd, 'package.json');
  if (calcDirVia(atCwd)) return atCwd;
  return path.join(cwd, 'server', 'package.json');
}

/**
 * 加载 `packages/calc` 下的 wasm Node 产物（CJS）。
 *
 * @param pkgRelPath 相对 `packages/calc` 的路径，如 `wasm/calc-node/cms_calc.js`
 * @returns 该 CJS 模块的导出对象
 */
export function loadWasmNodeModule(pkgRelPath: string): unknown {
  const abs = path.join(resolveCalcDir(), pkgRelPath);
  if (typeof require === 'function') return require(abs);
  // ESM（.mts spec）没有全局 require：借 cwd 的 package.json 建一个 createRequire 再加载绝对路径
  return createRequire(esmAnchor())(abs);
}
