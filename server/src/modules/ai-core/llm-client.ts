/**
 * OpenAI 兼容的最小 LLM 客户端（**零运行时依赖**：只用 Node 内置 `fetch`，不引 axios）。
 *
 * 为什么不用 SDK：本仓库明确不做 provider 抽象层（`.claude/rules/product-decisions.md`：
 * 不做"为将来可能的外部通道预留抽象层"）。DeepSeek / 通义 / Ollama / vLLM 都实现
 * `POST /v1/chat/completions`，一个函数就够；换模型只改环境变量。
 *
 * 两个硬要求：
 * 1. **超时必须可控**：AI 调用是同步请求（仓库无 MQ / 无调度器），
 *    超时由 `AbortController` 兜底，绝不能让一个挂起的上游把 Node 事件循环拖住。
 * 2. **只取 JSON**：模型爱把 JSON 包在 ``json 围栏里、或前面加一句"好的，结果如下"。
 *    `extractJsonBlock()` 负责把这层噪声剥掉，解析失败返回 `null` 由调用方降级（不抛）。
 */

export interface LlmMessage {
  role: 'system' | 'user' | 'assistant' | 'tool';
  content: string;
  /** 仅 `role='assistant'` 发起工具调用时携带（OpenAI 兼容形状，原样回给上游） */
  tool_calls?: LlmToolCallPayload[];
  /** 仅 `role='tool'`：对应哪一次工具调用 */
  tool_call_id?: string;
}

/** 工具定义（OpenAI `tools` 形状；本项目只用 function 一类） */
export interface ChatToolDef {
  type: 'function';
  function: { name: string; description: string; parameters: Record<string, unknown> };
}

export interface LlmToolCallPayload {
  id: string;
  type: 'function';
  function: { name: string; arguments: string };
}

export interface LlmOptions {
  baseUrl: string;
  apiKey: string;
  model: string;
  timeoutMs: number;
  temperature?: number;
  maxTokens?: number;
}

/** 拼出 chat/completions 地址：`baseUrl` 带不带 `/v1` 都认，末尾斜杠归一 */
export function chatCompletionsUrl(baseUrl: string): string {
  const base = String(baseUrl ?? '').trim().replace(/\/+$/, '');
  if (!base) return '';
  return /\/v1$/i.test(base) ? `${base}/chat/completions` : `${base}/v1/chat/completions`;
}

/** 请求体：`jsonMode` 时要求上游返回 JSON 对象（支持的模型会严格遵守，不支持的忽略该字段） */
export function buildChatBody(
  opts: Pick<LlmOptions, 'model' | 'temperature' | 'maxTokens'>,
  messages: LlmMessage[],
  jsonMode = true,
): Record<string, unknown> {
  const body: Record<string, unknown> = {
    model: opts.model,
    messages,
    temperature: opts.temperature ?? 0,
    stream: false,
  };
  if (opts.maxTokens && opts.maxTokens > 0) body.max_tokens = opts.maxTokens;
  if (jsonMode) body.response_format = { type: 'json_object' };
  return body;
}

/**
 * 从模型输出里剥出 JSON（对象或数组）。
 * 顺序：整体 `JSON.parse` → 去 ``json 围栏 → 取第一个 `{`/`[` 到最后一个闭合符。
 * 全部失败返回 `null`（**不抛**）：调用方按"AI 没帮上忙"降级，而不是让整次请求 500。
 */
export function extractJsonBlock(text: string): unknown {
  const raw = String(text ?? '').trim();
  if (!raw) return null;

  const tryParse = (s: string): unknown => {
    try {
      return JSON.parse(s);
    } catch {
      return undefined;
    }
  };

  const direct = tryParse(raw);
  if (direct !== undefined) return direct;

  const fenced = raw.match(/``(?:json)?\s*([\s\S]*?)``/i);
  if (fenced) {
    const inner = tryParse(fenced[1].trim());
    if (inner !== undefined) return inner;
  }

  for (const [open, close] of [
    ['{', '}'],
    ['[', ']'],
  ] as const) {
    const start = raw.indexOf(open);
    const end = raw.lastIndexOf(close);
    if (start >= 0 && end > start) {
      const sliced = tryParse(raw.slice(start, end + 1));
      if (sliced !== undefined) return sliced;
    }
  }
  return null;
}

export interface LlmCallResult {
  /** 解析出的 JSON（失败为 null） */
  data: unknown;
  /** 模型原始文本，便于日志排查 */
  raw: string;
  usage?: { promptTokens?: number; completionTokens?: number };
}

export class LlmError extends Error {
  readonly kind: 'NOT_CONFIGURED' | 'TIMEOUT' | 'HTTP' | 'EMPTY';
  readonly status?: number;
  // 不用构造函数参数属性（`readonly kind: ...`）：Node 的 `.mts` 原生类型擦除不支持该语法，
  // 而 `server/test/*.spec.mts` 直接加载本文件（见 testing.md）。显式字段赋值等价且可被擦除。
  constructor(message: string, kind: 'NOT_CONFIGURED' | 'TIMEOUT' | 'HTTP' | 'EMPTY', status?: number) {
    super(message);
    this.name = 'LlmError';
    this.kind = kind;
    this.status = status;
  }
}

/**
 * 调一次 chat/completions 并解析 JSON。
 * `fetchImpl` 显式注入：单测与集成测试用本地假上游替换，不打真网。
 */
interface ChatAttempt {
  raw: string;
  /** 推理型模型（DeepSeek-V4 / GLM 等）的思维链正文，正常情况下为空 */
  reasoning: string;
  finish?: string;
  usage?: { promptTokens?: number; completionTokens?: number };
}

/**
 * 单次尝试：发一次请求、判 HTTP 错、抠出 content。不做「空内容」判定（重试逻辑在外面）。
 *
 * ⚠️ 超时定时器必须**罩住响应体读取**（2026-10-20 审计 P1-7）：原来拿到响应头就 clearTimeout，
 * 上游 200 之后慢吐 body 时 `res.json()` 只能等 undici 默认（~300s），而前端 180s 先断，
 * 用户只看到英文 `timeout of 180000ms exceeded`，配额已扣、上游已计费。
 */
async function chatOnce(
  fetchImpl: typeof fetch,
  url: string,
  opts: LlmOptions,
  messages: LlmMessage[],
  jsonMode: boolean,
  maxTokens: number | undefined,
  timeoutMs: number = opts.timeoutMs,
): Promise<ChatAttempt> {
  const budget = Math.max(1000, timeoutMs);
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), budget);
  try {
    const res = await fetchImpl(url, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${opts.apiKey}`,
      },
      body: JSON.stringify(buildChatBody({ ...opts, maxTokens }, messages, jsonMode)),
      signal: controller.signal,
    });

    if (!res.ok) {
      // 只取前 300 字符：错误体可能是 HTML 网关页，整段塞进日志会把日志页撑爆
      const detail = await res.text().catch(() => '');
      throw new LlmError(`AI 上游返回 ${res.status}：${detail.slice(0, 300)}`, 'HTTP', res.status);
    }

    const body: any = await res.json().catch(() => null);
    const choice = body?.choices?.[0];
    return {
      raw: String(choice?.message?.content ?? ''),
      reasoning: String(choice?.message?.reasoning_content ?? ''),
      finish: choice?.finish_reason,
      usage: {
        promptTokens: body?.usage?.prompt_tokens,
        completionTokens: body?.usage?.completion_tokens,
      },
    };
  } catch (e: any) {
    if (e instanceof LlmError) throw e;
    if (e?.name === 'AbortError') {
      throw new LlmError(`AI 调用超时（>${Math.round(budget / 1000)}s）`, 'TIMEOUT');
    }
    throw new LlmError(`AI 调用失败：${e?.message || '网络异常'}`, 'HTTP');
  } finally {
    clearTimeout(timer);
  }
}

/**
 * 调一次 chat/completions，**空正文自动重试一次**。
 *
 * 为什么需要重试（2026-10-20 实测发现）：推理型模型（`only_reasoning`，如 DeepSeek-V4-Flash）
 * 先写 `reasoning_content` 再写 `content`，两者共用同一个 `max_tokens` 预算。思维链一长就把预算
 * 烧完 → `finish_reason: "length"`、`content` 为空、`reasoning_content` 一千多字。调用方只能看到
 * 「上游返回空内容」，表现为**随机失败**（同样的提示词时好时坏，取决于模型思考多长）。
 * 这里把预算翻倍重试一次（4000 → 8000 能覆盖实测的思考长度），仍然为空才报错，并在报错里
 * 说清原因，免得使用者以为是密钥或地址错了。
 */
export async function callChat(
  fetchImpl: typeof fetch,
  opts: LlmOptions,
  messages: LlmMessage[],
  jsonMode = true,
): Promise<{ raw: string; usage?: { promptTokens?: number; completionTokens?: number } }> {
  const url = chatCompletionsUrl(opts.baseUrl);
  if (!url || !opts.apiKey || !opts.model) {
    throw new LlmError('AI 未配置（缺少接口地址 / API Key / 模型名，请到「系统管理 → AI 信息登记」填写）', 'NOT_CONFIGURED');
  }

  const base = opts.maxTokens && opts.maxTokens > 0 ? opts.maxTokens : undefined;
  /**
   * 两次尝试**共享一个总预算**（2026-10-20 审计 P1-8）：原来每次各拿满 `timeoutMs`，
   * 汇报材料那边是 `max(cfg.timeoutMs, 90000)` → 最坏 2×90s=180s，正好撞上前端 axios 的
   * 180s 上限，客户端必先断。现在剩余预算收敛，最坏 ≈ timeoutMs（第二次至少留 1s）。
   * 配额只在调用前扣 1 次（防止刷接口），因此这里是 1 次配额 2 次上游调用，日志里会体现。
   */
  const deadline = Date.now() + Math.max(1000, opts.timeoutMs);
  const remaining = () => Math.max(1000, deadline - Date.now());

  const first = await chatOnce(fetchImpl, url, opts, messages, jsonMode, base, remaining());
  if (first.raw) {
    return { raw: first.raw, usage: first.usage };
  }

  // 只有「预算烧在思考上」这一种情况值得重试；真·空回复（模型什么都没写）重试也是空的
  const budgetStarved = Boolean(first.reasoning) || first.finish === 'length';
  if (budgetStarved) {
    const retryTokens = Math.min(Math.max((base ?? 2048) * 2, 4096), 32000);
    const second = await chatOnce(fetchImpl, url, opts, messages, jsonMode, retryTokens, remaining());
    if (second.raw) {
      return { raw: second.raw, usage: second.usage };
    }
    throw new LlmError(
      `AI 上游只输出了思考内容、没有正文（模型 ${opts.model} 是推理模型，思考已占满 max_tokens=${retryTokens}）；` +
        '可调小提示词、改换非推理模型，或在页面上换用其它模型',
      'EMPTY',
    );
  }

  throw new LlmError('AI 上游返回空内容', 'EMPTY');
}

/**
 * 调一次 chat/completions 并解析 JSON。
 * `fetchImpl` 显式注入：单测与集成测试用本地假上游替换，不打真网。
 */
export async function chatJson(
  fetchImpl: typeof fetch,
  opts: LlmOptions,
  messages: LlmMessage[],
  jsonMode = true,
): Promise<LlmCallResult> {
  const { raw, usage } = await callChat(fetchImpl, opts, messages, jsonMode);
  return { data: extractJsonBlock(raw), raw, usage };
}

/**
 * 调一次 chat/completions，**要原文不要 JSON**（汇报材料是 Markdown，不是结构化数据）。
 * 与 `chatJson` 共用同一份请求构造与错误口径，区别只在 `response_format`。
 */
export async function chatText(
  fetchImpl: typeof fetch,
  opts: LlmOptions,
  messages: LlmMessage[],
): Promise<{ text: string; usage?: { promptTokens?: number; completionTokens?: number } }> {
  const { raw, usage } = await callChat(fetchImpl, opts, messages, false);
  return { text: stripFence(raw), usage };
}

/** 去掉模型偶尔自作主张包的 ``markdown 围栏 */
export function stripFence(text: string): string {
  const raw = String(text ?? '').trim();
  const m = /^``(?:markdown|md)?\s*([\s\S]*?)\s*``$/i.exec(raw);
  return (m ? m[1] : raw).trim();
}

/** 拼出 embeddings 地址：与 chat 同源，`/v1` 带不带都认 */
export function embeddingsUrl(baseUrl: string): string {
  const base = String(baseUrl ?? '').trim().replace(/\/+$/, '');
  if (!base) return '';
  return /\/v1$/i.test(base) ? `${base}/embeddings` : `${base}/v1/embeddings`;
}

/**
 * **文本向量化**（阶段 0 / pgvector 底座）：调 OpenAI 兼容的 `POST /v1/embeddings`。
 *
 * 与 chat 同源、同一把 key（`product-decisions`：「不做 provider 抽象层」依旧成立——
 * embedding 也是一个 OpenAI 兼容端点，切换只改模型名/地址）。
 *
 * 硬约束：
 * 1. **超时必须可控**：AbortController 兜底，绝不让挂起的上游拖住事件循环；
 * 2. **批量入参**：`input` 可传多段文本，返回等长向量数组（灌库时按批，减少往返）；
 * 3. **维度校验**：返回值维度与调用方声明不一致 → 抛错（维度错配会让整个向量库废掉）。
 *
 * `fetchImpl` 显式注入：单测用假上游替换，不打真网（与 `chatJson` 同一约定）。
 */
export async function embedText(
  fetchImpl: typeof fetch,
  opts: { baseUrl: string; apiKey: string; model: string; timeoutMs: number; dim?: number },
  input: string | string[],
): Promise<number[][]> {
  const url = embeddingsUrl(opts.baseUrl);
  if (!url || !opts.apiKey || !opts.model) {
    throw new LlmError('向量化未配置（缺少接口地址 / API Key / 模型名）', 'NOT_CONFIGURED');
  }
  const texts = (Array.isArray(input) ? input : [input]).map((t) => String(t ?? ''));
  if (texts.length === 0) return [];
  const budget = Math.max(1000, opts.timeoutMs);
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), budget);
  try {
    const res = await fetchImpl(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${opts.apiKey}` },
      body: JSON.stringify({ model: opts.model, input: texts, encoding_format: 'float' }),
      signal: controller.signal,
    });
    if (!res.ok) {
      const detail = await res.text().catch(() => '');
      throw new LlmError(`向量化上游返回 ${res.status}：${detail.slice(0, 300)}`, 'HTTP', res.status);
    }
    const body: any = await res.json().catch(() => null);
    const arr = body?.data;
    if (!Array.isArray(arr) || arr.length !== texts.length) {
      throw new LlmError('向量化上游返回的条数与输入不一致', 'EMPTY');
    }
    const vecs: number[][] = arr.map((d: any) => (Array.isArray(d?.embedding) ? d.embedding.map(Number) : []));
    if (vecs.some((v) => v.length === 0)) throw new LlmError('向量化上游返回空向量', 'EMPTY');
    if (opts.dim && vecs.some((v) => v.length !== opts.dim)) {
      throw new LlmError(
        `向量维度不符：期望 ${opts.dim}，实际 ${vecs[0].length}（换 embedding 模型必须同步 AI_EMBEDDING_DIM 并重灌向量库）`,
        'EMPTY',
      );
    }
    return vecs;
  } catch (e: any) {
    if (e instanceof LlmError) throw e;
    if (e?.name === 'AbortError') throw new LlmError(`向量化超时（>${Math.round(budget / 1000)}s）`, 'TIMEOUT');
    throw new LlmError(`向量化失败：${e?.message || '网络异常'}`, 'HTTP');
  } finally {
    clearTimeout(timer);
  }
}

/**
 * **流式调用**（P3-B）：`stream: true` + 逐块回调，可选 `tools`。
 *
 * 为什么要自己解 SSE：仓库不引 SDK（见文件头）。SSE 帧格式固定（`data: {...}\n\n`），
 * 解析 20 行足够，不值得为它加一个依赖。
 *
 * 三个必须守住的点：
 * 1. **总超时**：用 `AbortController` 兜底，避免上游挂住事件循环；
 * 2. **增量拼接**：`delta.content` 可能被切成任意片段（半个汉字、半个数字都遇到过），
 *    所以只做字符串拼接、**不在流式过程中解析数字**；
 * 3. **tool_calls 按 index 累积**：OpenAI 兼容实现把 `id/name/arguments` 分批下发，
 *    必须按 `index` 合并，否则会拿到残缺的 JSON 参数。
 */
export async function streamChat(
  fetchImpl: typeof fetch,
  opts: LlmOptions,
  messages: LlmMessage[],
  streamOpts: {
    tools?: ChatToolDef[];
    onDelta?: (chunk: string) => void;
  } = {},
): Promise<{
  text: string;
  toolCalls: Array<{ id: string; name: string; arguments: string }>;
  usage?: { promptTokens?: number; completionTokens?: number };
  finish?: string;
}> {
  const url = chatCompletionsUrl(opts.baseUrl);
  if (!url || !opts.apiKey || !opts.model) {
    throw new LlmError('AI 未配置（缺少接口地址 / API Key / 模型名，请到「系统管理 → AI 信息登记」填写）', 'NOT_CONFIGURED');
  }
  const budget = Math.max(1000, opts.timeoutMs);
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), budget);
  const body: Record<string, unknown> = {
    ...buildChatBody(opts, messages, false),
    stream: true,
  };
  if (streamOpts.tools?.length) body.tools = streamOpts.tools;

  try {
    const res = await fetchImpl(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${opts.apiKey}` },
      body: JSON.stringify(body),
      signal: controller.signal,
    });
    if (!res.ok) {
      const detail = await res.text().catch(() => '');
      throw new LlmError(`AI 上游返回 ${res.status}：${detail.slice(0, 300)}`, 'HTTP', res.status);
    }
    /**
     * 判「上游到底流了没有」要看 **Content-Type**，不能看 `res.body` 是否有值——
     * JSON 响应同样带 body，按 body 判会把整段 JSON 当成 SSE 去分帧，结果 parsed 出空字符串，
     * 表现为「模型有回答但前端一个字都看不到」（这条是写完测试才发现的）。
     */
    const contentType = String(res.headers?.get?.('content-type') ?? '');
    if (contentType && !/event-stream/i.test(contentType)) {
      const raw = await res.text();
      let content = '';
      let usage: { promptTokens?: number; completionTokens?: number } | undefined;
      try {
        const parsed: any = JSON.parse(raw);
        content = String(parsed?.choices?.[0]?.message?.content ?? '');
        usage = { promptTokens: parsed?.usage?.prompt_tokens, completionTokens: parsed?.usage?.completion_tokens };
      } catch {
        content = raw; // 纯文本响应：原样当正文，也好过返回空
      }
      if (content) streamOpts.onDelta?.(content);
      return { text: content, toolCalls: [], usage };
    }
    if (!res.body) {
      throw new LlmError('AI 上游返回了空响应（既不是流也不是 JSON）', 'HTTP');
    }

    const reader = (res.body as ReadableStream<Uint8Array>).getReader();
    const decoder = new TextDecoder();
    let buffer = '';
    let text = '';
    let finish: string | undefined;
    let usage: { promptTokens?: number; completionTokens?: number } | undefined;
    const toolAcc = new Map<number, { id: string; name: string; arguments: string }>();

    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      // SSE 以空行分帧；保留最后一个不完整帧在 buffer 里
      let idx = buffer.indexOf('\n\n');
      while (idx >= 0) {
        const frame = buffer.slice(0, idx);
        buffer = buffer.slice(idx + 2);
        idx = buffer.indexOf('\n\n');
        for (const line of frame.split('\n')) {
          if (!line.startsWith('data:')) continue;
          const payload = line.slice(5).trim();
          if (!payload || payload === '[DONE]') continue;
          let chunk: any;
          try {
            chunk = JSON.parse(payload);
          } catch {
            continue; // 上游偶发心跳/非 JSON 行，跳过而不是整次失败
          }
          const choice = chunk?.choices?.[0];
          const delta = choice?.delta;
          const piece = typeof delta?.content === 'string' ? delta.content : '';
          if (piece) {
            text += piece;
            streamOpts.onDelta?.(piece);
          }
          if (Array.isArray(delta?.tool_calls)) {
            for (const tc of delta.tool_calls) {
              const i = typeof tc?.index === 'number' ? tc.index : 0;
              const cur = toolAcc.get(i) ?? { id: '', name: '', arguments: '' };
              if (tc?.id) cur.id = String(tc.id);
              if (tc?.function?.name) cur.name += String(tc.function.name);
              if (tc?.function?.arguments) cur.arguments += String(tc.function.arguments);
              toolAcc.set(i, cur);
            }
          }
          if (choice?.finish_reason) finish = String(choice.finish_reason);
          if (chunk?.usage) {
            usage = {
              promptTokens: chunk.usage.prompt_tokens,
              completionTokens: chunk.usage.completion_tokens,
            };
          }
        }
      }
    }

    return {
      text,
      toolCalls: [...toolAcc.entries()]
        .sort((a, b) => a[0] - b[0])
        .map(([, v]) => ({ id: v.id || `call_${Math.random().toString(36).slice(2, 10)}`, name: v.name, arguments: v.arguments || '{}' }))
        .filter((c) => c.name),
      usage,
      finish,
    };
  } catch (e: any) {
    if (e instanceof LlmError) throw e;
    if (e?.name === 'AbortError') throw new LlmError(`AI 流式调用超时（>${Math.round(budget / 1000)}s）`, 'TIMEOUT');
    throw new LlmError(`AI 流式调用失败：${e?.message || '网络异常'}`, 'HTTP');
  } finally {
    clearTimeout(timer);
  }
}
