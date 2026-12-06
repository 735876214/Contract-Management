/**
 * 入口：
 *  - 默认 stdio（供 Claude Desktop / 各类 MCP 客户端以子进程方式启动）
 *  - `--http [port]` 启动 Streamable HTTP 服务（无状态，多客户端可连），默认 8787
 *
 * 用法：
 *   CMS_BASE_URL=http://localhost:3000/api CMS_USERNAME=admin CMS_PASSWORD=*** node dist/index.js
 *   node dist/index.js --http 8787
 */
import http from 'node:http';
import { randomUUID } from 'node:crypto';
import { isInitializeRequest } from '@modelcontextprotocol/sdk/types.js';
import { loadConfig } from './config.js';
import { createServer } from './server.js';
import { CmsClient } from './cms-client.js';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import { StreamableHTTPServerTransport } from '@modelcontextprotocol/sdk/server/streamableHttp.js';

async function runStdio(): Promise<void> {
  const config = loadConfig();
  const server = createServer(config);
  const transport = new StdioServerTransport();
  await server.connect(transport);
  // 注意：stdout 是 JSON-RPC 通道，日志一律走 stderr
  console.error(`[cms-mcp] stdio 就绪，后端=${config.baseUrl}`);
}

function readBody(req: http.IncomingMessage): Promise<string> {
  return new Promise((resolve, reject) => {
    const chunks: Buffer[] = [];
    req.on('data', (c) => chunks.push(Buffer.isBuffer(c) ? c : Buffer.from(c)));
    req.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
    req.on('error', reject);
  });
}

async function runHttp(port: number): Promise<void> {
  const config = loadConfig();
  // 安全：HTTP 模式对外暴露了一条「以本机 MCP 身份操作用户数据」的通道，
  // 必须默认只监听回环地址，并要求 Bearer Token（CMS_MCP_HTTP_TOKEN）。
  // 若显式设置 CMS_MCP_HTTP_HOST=0.0.0.0 对外暴露，强烈建议同时设置强 Token。
  const host = process.env.CMS_MCP_HTTP_HOST?.trim() || '127.0.0.1';
  const token = process.env.CMS_MCP_HTTP_TOKEN?.trim() || '';
  const isLoopback = host === '127.0.0.1' || host === '::1' || host === 'localhost';
  if (!token && !isLoopback) {
    console.error(
      '[cms-mcp] 拒绝启动：CMS_MCP_HTTP_HOST 非回环地址时必须设置 CMS_MCP_HTTP_TOKEN，' +
        '否则任何能访问该端口的人都能读写本系统数据。',
    );
    process.exit(1);
  }
  if (!token) {
    console.error(
      '[cms-mcp] 警告：HTTP 模式未设置 CMS_MCP_HTTP_TOKEN，仅能本机访问（' + host + '），不做鉴权。',
    );
  }

  function authorized(req: http.IncomingMessage): boolean {
    if (!token) return true; // 仅回环且无 token 时放行（已在上方警告）
    const auth = req.headers['authorization'];
    const bearer =
      typeof auth === 'string' && auth.startsWith('Bearer ') ? auth.slice(7).trim() : '';
    const headerToken = req.headers['x-mcp-token'];
    const alt = typeof headerToken === 'string' ? headerToken.trim() : '';
    return bearer === token || alt === token;
  }

  // ---- 有状态会话（MCP Streamable HTTP 官方推荐）----
  // ⚠️ 关键约束：MCP SDK 的 Protocol.connect 明确「一个 Protocol 实例只能连一条 transport」
  //   （重复 connect 抛 "Already connected to a transport"）。所以**不能**用一个 McpServer 共享给多个会话。
  // 正确做法：**每个会话一个独立 McpServer 实例**，但共享同一个 CmsClient——
  //   登录 token / 权限 scope 缓存在 client 里，跨会话复用（避免每会话重登 / 重复 /auth/profile）；
  //   server 只是 MCP 协议壳，每会话新建开销极小。
  // 状态在内存（每会话的 transport 连接与消息历史），按 Mcp-Session-Id 定位。
  const sharedClient = new CmsClient(config);
  const sessions = new Map<string, { transport: StreamableHTTPServerTransport; server: ReturnType<typeof createServer> }>();

  const httpServer = http.createServer(async (req, res) => {
    const url = new URL(req.url ?? '/', `http://localhost:${port}`);
    if (url.pathname !== '/mcp') {
      res.statusCode = 404;
      res.setHeader('Content-Type', 'application/json');
      res.end(JSON.stringify({ error: 'not found, use /mcp' }));
      return;
    }
    if (!authorized(req)) {
      res.statusCode = 401;
      res.setHeader('Content-Type', 'application/json');
      res.setHeader('WWW-Authenticate', 'Bearer');
      res.end(JSON.stringify({ error: 'unauthorized: 需要 Bearer Token（CMS_MCP_HTTP_TOKEN）' }));
      return;
    }
    try {
      const sessionId = req.headers['mcp-session-id'];
      const sid = typeof sessionId === 'string' ? sessionId : undefined;
      let body: unknown;
      if (req.method === 'POST') {
        const raw = await readBody(req);
        body = raw ? JSON.parse(raw) : undefined;
      }

      let transport: StreamableHTTPServerTransport | undefined;
      if (sid && sessions.has(sid)) {
        // 已有会话：复用其 transport（状态在内存）
        transport = sessions.get(sid)!.transport;
      } else if (!sid && req.method === 'POST' && isInitializeRequest(body)) {
        // 新会话的初始化请求：为**本会话**新建独立 McpServer（共享 client）+ 有状态 transport。
        // （一个 Protocol/server 实例只能连一条 transport，故每会话一个 server。）
        const sessionServer = createServer(config, sharedClient);
        const t = new StreamableHTTPServerTransport({
          sessionIdGenerator: () => randomUUID(),
          onsessioninitialized: (newSid: string) => {
            sessions.set(newSid, { transport: t, server: sessionServer });
          },
        });
        t.onclose = () => {
          const id = t.sessionId;
          if (id) {
            sessions.delete(id);
            void sessionServer.close().catch(() => undefined);
          }
        };
        await sessionServer.connect(t);
        transport = t;
      } else {
        // 带了未知 sessionId，或非初始化的无 session 请求：按规范拒绝
        res.statusCode = sid ? 404 : 400;
        res.setHeader('Content-Type', 'application/json');
        res.end(
          JSON.stringify({
            error: sid
              ? 'session not found（会话已过期，请重新 initialize）'
              : 'bad request: 缺少 Mcp-Session-Id（先发送 initialize 请求）',
          }),
        );
        return;
      }
      await transport!.handleRequest(req, res, body);
    } catch (e) {
      console.error('[cms-mcp] HTTP 请求处理失败', e);
      if (!res.headersSent) {
        res.statusCode = 500;
        res.setHeader('Content-Type', 'application/json');
        res.end(JSON.stringify({ error: e instanceof Error ? e.message : String(e) }));
      }
    }
  });

  await new Promise<void>((resolve) => httpServer.listen(port, host, resolve));
  console.error(
    `[cms-mcp] HTTP 就绪：http://${host}:${port}/mcp （POST/GET/DELETE，后端=${config.baseUrl}，` +
      (token ? '已启用 Token 鉴权）' : '未鉴权·仅回环）'),
  );
}

const arg = process.argv.slice(2);
if (arg[0] === '--http') {
  const port = Number(arg[1] ?? process.env.CMS_MCP_HTTP_PORT ?? '8787');
  runHttp(Number.isFinite(port) ? port : 8787).catch((e) => {
    console.error('[cms-mcp] 启动失败', e);
    process.exit(1);
  });
} else {
  runStdio().catch((e) => {
    console.error('[cms-mcp] 启动失败', e);
    process.exit(1);
  });
}
