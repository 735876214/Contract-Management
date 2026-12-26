/**
 * vite 插件：把 `packages/calc/wasm/calc/`（`--target web` 产物）作为静态资源暴露在
 * `/calc-wasm/calc/*`，供 `web/src/utils/calcWasm.ts` 运行时 fetch + initSync。
 *
 * 为什么不把文件复制进 `web/public/`：那是 180KB 的**双份产物**，改 Rust 要记着同步两份。
 * 这里只在 dev 中间件读源目录（同一份），build 时把文件 emit 进 dist（不重复入库）。
 *
 * 用法（vite.config.ts）：`plugins: [react(), calcWasmAssets()]`。
 * 默认零影响：`VITE_CALC_ENGINE` 不是 wasm 时 `calcWasm.ts` 连 fetch 都不发（本插件只多了一个 URL 路由）。
 */
import fs from 'node:fs';
import path from 'node:path';
import { loadEnv, type Plugin } from 'vite';

const CALC_WASM_DIR = path.resolve(__dirname, '..', '..', 'packages', 'calc', 'wasm', 'calc');
const OFFLINE_WASM_DIR = path.resolve(__dirname, '..', '..', 'packages', 'calc', 'wasm', 'offline');
const CALC_PREFIX = '/calc-wasm/calc/';
const OFFLINE_PREFIX = '/calc-wasm/offline/';

export function calcWasmAssets(): Plugin {
  let resolvedEnv: Record<string, string> = {};
  return {
    name: 'cms-calc-wasm-assets',
    configResolved(config) {
      resolvedEnv = loadEnv(config.mode, config.root, 'VITE_');
    },
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        const url = (req.url || '').split('?')[0];
        let dir = '';
        if (url.startsWith(CALC_PREFIX)) dir = CALC_WASM_DIR;
        else if (url.startsWith(OFFLINE_PREFIX)) dir = OFFLINE_WASM_DIR;
        else return next();
        const name = path.basename(url);
        const file = path.join(dir, name);
        if (!name || !fs.existsSync(file)) return next();
        const type =
          name.endsWith('.wasm')
            ? 'application/wasm'
            : name.endsWith('.js')
              ? 'text/javascript'
              : 'application/octet-stream';
        res.setHeader('Content-Type', type);
        fs.createReadStream(file).pipe(res);
      });
    },
    generateBundle() {
      const calcEngine = process.env.VITE_CALC_ENGINE || resolvedEnv.VITE_CALC_ENGINE;
      const offlineEngine = process.env.VITE_OFFLINE_ENGINE || resolvedEnv.VITE_OFFLINE_ENGINE;
      if (calcEngine === 'wasm' && fs.existsSync(CALC_WASM_DIR)) {
        for (const name of ['cms_calc.js', 'cms_calc_bg.wasm']) {
          const file = path.join(CALC_WASM_DIR, name);
          if (!fs.existsSync(file)) continue;
          this.emitFile({ type: 'asset', fileName: `calc-wasm/calc/${name}`, source: fs.readFileSync(file) });
        }
      }
      if (offlineEngine === 'wasm' && fs.existsSync(OFFLINE_WASM_DIR)) {
        for (const name of ['cms_offline.js', 'cms_offline_bg.wasm']) {
          const file = path.join(OFFLINE_WASM_DIR, name);
          if (!fs.existsSync(file)) continue;
          this.emitFile({ type: 'asset', fileName: `calc-wasm/offline/${name}`, source: fs.readFileSync(file) });
        }
      }
    },
  };
}
