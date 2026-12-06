/**
 * HTTP 传输冒烟测试：以 --http 启动，验证**有状态会话**：
 *   ① POST initialize → 200，返回 serverInfo.name===cms-mcp，且响应头带 Mcp-Session-Id；
 *   ② 用该 session 头发 tools/list → 200（复用同一会话）；
 *   ③ 不带 session 头的非 initialize 请求 → 400（规范要求先 initialize）。
 */
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';

const PORT = 8799;
const child = spawn(process.execPath, ['dist/index.js', '--http', String(PORT)], {
  env: { ...process.env, CMS_BASE_URL: 'http://localhost:3000/api' },
  stdio: ['ignore', 'ignore', 'ignore'],
});

async function waitReady(tries = 50) {
  for (let i = 0; i < tries; i++) {
    try {
      const r = await fetch(`http://localhost:${PORT}/mcp`, { method: 'GET' });
      if (r.status < 500) return;
    } catch {
      /* not up yet */
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('HTTP 服务未就绪');
}

const post = (body, sessionId) =>
  fetch(`http://localhost:${PORT}/mcp`, {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      Accept: 'application/json, text/event-stream',
      ...(sessionId ? { 'Mcp-Session-Id': sessionId } : {}),
    },
    body: JSON.stringify(body),
  });

try {
  await waitReady();

  // ① initialize：应 200，带 session id，含 serverInfo 名
  const init = await post({
    jsonrpc: '2.0',
    id: 1,
    method: 'initialize',
    params: { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'smoke', version: '1.0.0' } },
  });
  assert.equal(init.status, 200, `initialize 应返回 200，实际 ${init.status}`);
  const text = await init.text();
  assert.ok(text.includes('cms-mcp'), `响应应包含 serverInfo.name=cms-mcp，实际：${text.slice(0, 200)}`);
  const sid = init.headers.get('mcp-session-id');
  assert.ok(sid, '有状态模式 initialize 响应应带 Mcp-Session-Id 头');

  // ② 复用会话：带 session 头请求 tools/list → 200
  const list = await post({ jsonrpc: '2.0', id: 2, method: 'tools/list', params: {} }, sid);
  assert.equal(list.status, 200, `带 session 的 tools/list 应 200，实际 ${list.status}`);

  // ③ 不带 session 的非 initialize 请求 → 400（规范：必须先 initialize）
  const bad = await post({ jsonrpc: '2.0', id: 3, method: 'tools/list', params: {} });
  assert.equal(bad.status, 400, `无 session 的非初始化请求应 400，实际 ${bad.status}`);

  // ④ 并发多会话：两个独立会话各自 initialize + tools/list 都应成功。
  //    回归点：SDK 一个 server 只能连一条 transport；若共用单例 server，第二个会话会 500。
  const init2 = await post({
    jsonrpc: '2.0',
    id: 10,
    method: 'initialize',
    params: { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'smoke2', version: '1.0.0' } },
  });
  assert.equal(init2.status, 200, `第二个并发会话 initialize 应 200，实际 ${init2.status}`);
  const sid2 = init2.headers.get('mcp-session-id');
  assert.ok(sid2 && sid2 !== sid, '第二个会话应拿到不同的 Mcp-Session-Id');
  const list2 = await post({ jsonrpc: '2.0', id: 11, method: 'tools/list', params: {} }, sid2);
  assert.equal(list2.status, 200, `第二个并发会话 tools/list 应 200，实际 ${list2.status}`);
  // 原会话仍可用
  const list1again = await post({ jsonrpc: '2.0', id: 12, method: 'tools/list', params: {} }, sid);
  assert.equal(list1again.status, 200, `第一个会话复用仍应 200，实际 ${list1again.status}`);

  console.log('HTTP SMOKE OK');
} finally {
  child.kill();
}