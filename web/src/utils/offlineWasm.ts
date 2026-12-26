/**
 * 前端离线同步状态机 WASM 可选加载器（默认关闭，VITE_OFFLINE_ENGINE=wasm 时启用，失败自动回退 TS）。
 * 产物来源：`packages/calc/wasm/offline/`（wasm-pack --target web）。
 */

type Engine = 'ts' | 'wasm';

let _engine: Engine = (import.meta as any).env?.VITE_OFFLINE_ENGINE === 'wasm' ? 'wasm' : 'ts';
let _wasmOffline: any = null;
let _initPromise: Promise<boolean> | null = null;

export function activeOfflineEngine(): Engine {
  return _engine;
}

export function ensureOfflineWasm(): Promise<boolean> {
  if (_engine !== 'wasm') return Promise.resolve(false);
  if (_initPromise) return _initPromise;
  _initPromise = (async () => {
    try {
      const base = (import.meta as any).env?.VITE_OFFLINE_WASM_URL || '/calc-wasm/offline';
      const mod: any = await import(/* @vite-ignore */ `${base}/cms_offline.js`);
      const wasmUrl = `${base}/cms_offline_bg.wasm`;
      const resp = await fetch(wasmUrl);
      if (!resp.ok) throw new Error(`HTTP ${resp.status} fetching ${wasmUrl}`);
      const bytes = await resp.arrayBuffer();
      mod.initSync({ module: bytes });
      _wasmOffline = mod;
      (globalThis as any).__CMS_OFFLINE_ENGINE__ = 'wasm';
      return true;
    } catch (e) {
      console.warn('[offlineWasm] WASM 加载失败，回退 ts：' + (e as Error).message);
      _engine = 'ts';
      _wasmOffline = null;
      return false;
    }
  })();
  return _initPromise;
}

export function __resetOfflineEngine(engine: Engine): void {
  _engine = engine;
  _initPromise = null;
  if (engine === 'ts') _wasmOffline = null;
}

export function getWasmOffline(): any {
  return _engine === 'wasm' ? _wasmOffline : null;
}
