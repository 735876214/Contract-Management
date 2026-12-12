import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { buildEnvelope, buildErrorEnvelope } from '../src/common/utils/api-envelope.ts';

/**
 * **统一响应信封的形状锁**（质量评估 2026-11-21 P0-2）。
 *
 * `CLAUDE.md` 铁律 2 约定 `{ code, data, message, timestamp }`，
 * 曾经只有成功分支带 `timestamp`、错误分支不带 —— 前端不读它所以线上没炸，
 * 但 `mcp/` 按文档解析会拿到 `undefined`。这里把形状钉死，两分支必须同形。
 */
describe('统一响应信封：错误分支与成功分支同形', () => {
  it('四个字段齐全，且 data 恒为 null', () => {
    const env = buildErrorEnvelope({ code: 1001, message: '参数错误' });
    assert.deepEqual(Object.keys(env).sort(), ['code', 'data', 'message', 'timestamp']);
    assert.equal(env.code, 1001);
    assert.equal(env.data, null);
    assert.equal(env.message, '参数错误');
  });

  it('timestamp 是毫秒数（number），不是 ISO 字符串', () => {
    const before = Date.now();
    const env = buildErrorEnvelope({ code: 1500, message: '服务器内部错误' });
    assert.equal(typeof env.timestamp, 'number');
    assert.ok(Number.isFinite(env.timestamp));
    assert.ok(env.timestamp >= before && env.timestamp <= Date.now());
    // 与成功分支（ResponseInterceptor 用 Date.now()）同量级：13 位
    assert.equal(String(Math.trunc(env.timestamp)).length, 13);
  });

  it('允许注入固定时间戳（供断言与重放）', () => {
    assert.equal(buildErrorEnvelope({ code: 1404, message: 'x', timestamp: 1234 }).timestamp, 1234);
  });

  it('错误码按项目约定透出，不被包装或改写', () => {
    for (const code of [1001, 1401, 1403, 1404, 1500]) {
      assert.equal(buildErrorEnvelope({ code, message: 'm' }).code, code);
    }
  });
});

/**
 * **成功分支也必须走同一个构造**（2026-12-02，合并自 `dsh-96c9ea6e-45e0` 的信封锁）。
 *
 * 上一组只锁了错误分支的形状，成功分支仍由 `ResponseInterceptor` 就地写
 * `timestamp: Date.now()`——「两分支同形」还只是约定。这里补上成功分支，
 * 并用跨文件断言把「不许再各写一份」从注释变成机制。
 */
describe('成功分支与失败分支共用同一个构造', () => {
  it('成功信封同样是四个字段（无 requestId 时不多一个键）', () => {
    const env = buildEnvelope({ code: 0, data: { a: 1 }, message: 'ok' });
    assert.deepEqual(Object.keys(env).sort(), ['code', 'data', 'message', 'timestamp']);
    assert.deepEqual(env.data, { a: 1 });
    assert.equal(env.code, 0);
  });

  it('成功与失败字段集合完全一致（只有 code / data 不同）', () => {
    const ok = buildEnvelope({ code: 0, data: { a: 1 }, message: 'ok' });
    const bad = buildErrorEnvelope({ code: 1001, message: '参数错误' });
    assert.deepEqual(Object.keys(ok).sort(), Object.keys(bad).sort());
    assert.equal(bad.data, null);
  });

  it('成功信封的 timestamp 同样是毫秒数（number，13 位）', () => {
    const env = buildEnvelope({ code: 0, data: null, message: 'ok' });
    assert.equal(typeof env.timestamp, 'number');
    assert.equal(String(Math.trunc(env.timestamp)).length, 13);
  });

  it('requestId 只在有值时出现（成功分支同一口径）', () => {
    assert.equal('requestId' in buildEnvelope({ code: 0, data: null, message: 'ok' }), false);
    assert.equal(buildEnvelope({ code: 0, data: null, message: 'ok', requestId: 'r1' }).requestId, 'r1');
  });
});

describe('两条路径都只允许用信封构造（防再次各写一份）', () => {
  const src = (rel: string) => readFileSync(fileURLToPath(new URL(rel, import.meta.url)), 'utf8');
  const interceptorSrc = src('../src/common/interceptors/response.interceptor.ts');
  const filterSrc = src('../src/common/filters/all-exceptions.filter.ts');
  const mcpClientSrc = src('../../mcp/src/cms-client.ts');

  it('ResponseInterceptor 用 buildEnvelope()，且不再就地拼 timestamp', () => {
    assert.match(interceptorSrc, /buildEnvelope[<(]/, '拦截器必须用 buildEnvelope() 构造响应');
    assert.ok(!/timestamp:\s*Date\.now\(\)/.test(interceptorSrc), '拦截器里不许再就地 Date.now()');
  });

  it('AllExceptionsFilter 用 buildErrorEnvelope()，不手写信封字面量', () => {
    assert.match(filterSrc, /buildErrorEnvelope\(/);
    assert.ok(!/json\(\s*\{\s*code,/.test(filterSrc), '过滤器里不许再手写信封字面量（会漏 timestamp）');
  });

  it('MCP 客户端把 timestamp 声明为 number（与服务端同类型）', () => {
    assert.match(mcpClientSrc, /timestamp\?:\s*number/, 'mcp/src/cms-client.ts 里 timestamp 应为 number');
    assert.ok(!/timestamp\?:\s*string/.test(mcpClientSrc), 'timestamp 不能声明成 string');
  });
});
