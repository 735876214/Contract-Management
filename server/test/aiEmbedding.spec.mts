import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readAiConfig, aiEmbeddingEnabled, aiPublicStatus } from '../src/modules/ai-core/ai-config.ts';
import { embedText, embeddingsUrl, LlmError } from '../src/modules/ai-core/llm-client.ts';

/**
 * 阶段 0：embedding 配置解析 + embedText 上游调用口径（用假 fetch，不打真网）。
 */

describe('embeddingsUrl：/v1 带不带都认', () => {
  it('无 /v1 自动补', () => {
    assert.equal(embeddingsUrl('https://api.x.com'), 'https://api.x.com/v1/embeddings');
  });
  it('已带 /v1 不重复', () => {
    assert.equal(embeddingsUrl('https://api.x.com/v1'), 'https://api.x.com/v1/embeddings');
  });
  it('末尾斜杠归一', () => {
    assert.equal(embeddingsUrl('https://api.x.com/v1/'), 'https://api.x.com/v1/embeddings');
  });
});

describe('readAiConfig：embedding 相关字段', () => {
  it('未配 embedding 模型 → aiEmbeddingEnabled=false', () => {
    const cfg = readAiConfig({ AI_BASE_URL: 'https://x', AI_API_KEY: 'k', AI_MODEL: 'm' });
    assert.equal(cfg.embeddingModel, '');
    assert.equal(cfg.embeddingDim, 1024);
    assert.equal(aiEmbeddingEnabled(cfg), false);
  });
  it('配了 embedding 模型 + AI 可用 → true', () => {
    const cfg = readAiConfig({ AI_BASE_URL: 'https://x', AI_API_KEY: 'k', AI_MODEL: 'm', AI_EMBEDDING_MODEL: 'bge-m3' });
    assert.equal(cfg.embeddingModel, 'bge-m3');
    assert.equal(aiEmbeddingEnabled(cfg), true);
  });
  it('配了 embedding 模型但 AI 关闭（无 key）→ false', () => {
    const cfg = readAiConfig({ AI_BASE_URL: 'https://x', AI_EMBEDDING_MODEL: 'bge-m3' });
    assert.equal(cfg.enabled, false);
    assert.equal(aiEmbeddingEnabled(cfg), false);
  });
  it('自定义维度', () => {
    const cfg = readAiConfig({ AI_BASE_URL: 'https://x', AI_API_KEY: 'k', AI_MODEL: 'm', AI_EMBEDDING_DIM: '1536' });
    assert.equal(cfg.embeddingDim, 1536);
  });
  it('公开状态不含密钥', () => {
    const cfg = readAiConfig({ AI_BASE_URL: 'https://x', AI_API_KEY: 'SECRET', AI_MODEL: 'm' });
    const st = aiPublicStatus(cfg) as any;
    assert.equal(JSON.stringify(st).includes('SECRET'), false);
  });
});

/** 造一个假 fetch：返回 OpenAI 兼容的 /v1/embeddings 响应 */
function fakeFetch(payload: any, status = 200): typeof fetch {
  return (async () => ({
    ok: status >= 200 && status < 300,
    status,
    json: async () => payload,
    text: async () => JSON.stringify(payload),
  })) as unknown as typeof fetch;
}

describe('embedText：上游调用与校验', () => {
  const opts = (dim?: number) => ({ baseUrl: 'https://x', apiKey: 'k', model: 'bge-m3', timeoutMs: 5000, dim });

  it('单条 → 返回一个向量', async () => {
    const vec = Array.from({ length: 1024 }, (_, i) => i / 1024);
    const f = fakeFetch({ data: [{ embedding: vec }] });
    const r = await embedText(f, opts(1024), 'hello');
    assert.equal(r.length, 1);
    assert.equal(r[0].length, 1024);
  });

  it('批量 → 条数一致', async () => {
    const v = (n: number) => Array.from({ length: 1024 }, () => n);
    const f = fakeFetch({ data: [{ embedding: v(1) }, { embedding: v(2) }] });
    const r = await embedText(f, opts(1024), ['a', 'b']);
    assert.equal(r.length, 2);
  });

  it('维度不符 → 抛 LlmError', async () => {
    const f = fakeFetch({ data: [{ embedding: [0.1, 0.2] }] });
    await assert.rejects(() => embedText(f, opts(1024), 'x'), (e: any) => e instanceof LlmError && /维度不符/.test(e.message));
  });

  it('上游 HTTP 错 → 抛 LlmError', async () => {
    const f = fakeFetch({ error: 'bad' }, 500);
    await assert.rejects(() => embedText(f, opts(), 'x'), (e: any) => e instanceof LlmError && e.kind === 'HTTP');
  });

  it('未配置（缺 key）→ NOT_CONFIGURED', async () => {
    const f = fakeFetch({ data: [] });
    await assert.rejects(() => embedText(f, { baseUrl: 'https://x', apiKey: '', model: 'm', timeoutMs: 1000 }, 'x'), (e: any) => e instanceof LlmError && e.kind === 'NOT_CONFIGURED');
  });

  it('空输入数组 → 返回空', async () => {
    const f = fakeFetch({ data: [] });
    assert.deepEqual(await embedText(f, opts(), []), []);
  });

  it('返回条数与输入不一致 → 抛错', async () => {
    const f = fakeFetch({ data: [{ embedding: Array(1024).fill(0.1) }] });
    await assert.rejects(() => embedText(f, opts(), ['a', 'b']), (e: any) => e instanceof LlmError);
  });
});
