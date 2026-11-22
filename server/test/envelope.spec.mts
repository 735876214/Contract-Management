import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { envelope } from '../src/common/utils/envelope.ts';

/**
 * 统一响应信封锁（2026-11-22 第 24 轮审计）。
 *
 * 背景：CLAUDE.md 铁律 2 规定响应是 `{ code, data, message, timestamp }`，实际三种形态——
 * 成功分支有 `timestamp`（number）、**失败分支完全没有**、MCP 客户端却声明成 `string`。
 * 按契约做审计/回放的第三方在错误分支会拿到缺字段，并把 number 当 string。
 *
 * 本文件同时锁两件事：① `envelope()` 的形状；② 成功/失败两条路径**只允许**用它，
 * 不许再出现 `timestamp: Date.now()` 之类的就地拼装（否则又会漂）。
 */

const here = (rel: string) => fileURLToPath(new URL(rel, import.meta.url));
const interceptorSrc = readFileSync(here('../src/common/interceptors/response.interceptor.ts'), 'utf8');
const filterSrc = readFileSync(here('../src/common/filters/all-exceptions.filter.ts'), 'utf8');
const mcpClientSrc = readFileSync(here('../../mcp/src/cms-client.ts'), 'utf8');

const KEYS = ['code', 'data', 'message', 'timestamp'];

describe('envelope()：字段集合与类型', () => {
  it('恰好这四个字段（多一个少一个都算契约漂移）', () => {
    assert.deepEqual(Object.keys(envelope(0, { a: 1 }, 'ok')).sort(), [...KEYS].sort());
  });

  it('timestamp 是 number（毫秒），不是 ISO 字符串', () => {
    const e = envelope(0, null, 'ok');
    assert.equal(typeof e.timestamp, 'number');
    assert.ok(e.timestamp > 1_600_000_000_000 && e.timestamp < 4_000_000_000_000);
  });

  it('失败信封与成功信封字段完全一致（只是 data=null / code≠0）', () => {
    const ok = envelope(0, { a: 1 }, 'ok');
    const bad = envelope(1001, null, '参数错误');
    assert.deepEqual(Object.keys(ok).sort(), Object.keys(bad).sort());
    assert.equal(bad.data, null);
    assert.equal(bad.code, 1001);
  });

  it('可注入时间戳（便于审计回放/单测稳定）', () => {
    assert.equal(envelope(0, null, 'ok', 1700000000000).timestamp, 1700000000000);
  });
});

describe('成功/失败两条路径都只走 envelope()（防再次各写一份）', () => {
  it('ResponseInterceptor 用 envelope()，且不再自己拼 timestamp', () => {
    assert.match(interceptorSrc, /envelope\(/, '拦截器必须用 envelope() 构造响应');
    assert.ok(!/timestamp:\s*Date\.now\(\)/.test(interceptorSrc), '拦截器里不许再就地 Date.now()');
  });

  it('AllExceptionsFilter 用 envelope()（失败分支此前没有 timestamp）', () => {
    assert.match(filterSrc, /envelope\(/, '异常过滤器必须用 envelope() 构造响应');
    assert.ok(
      !/json\(\s*\{\s*code,/.test(filterSrc),
      '过滤器里不许再手写 { code, data, message } 字面量（会漏 timestamp）',
    );
  });

  it('MCP 客户端把 timestamp 声明为 number（与服务端一致）', () => {
    assert.match(mcpClientSrc, /timestamp\?:\s*number/, 'mcp/src/cms-client.ts 里 timestamp 应为 number');
    assert.ok(!/timestamp\?:\s*string/.test(mcpClientSrc), 'timestamp 不能声明成 string');
  });
});
