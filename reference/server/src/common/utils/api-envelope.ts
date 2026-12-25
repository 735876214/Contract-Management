/**
 * 统一响应信封的**唯一构造**（零依赖，可被 `.mts`/`.ts` 单测直接加载）。
 *
 * 背景：`CLAUDE.md` 铁律 2 约定响应是 `{ code, data, message, timestamp }`，实际却长期是
 * 三种形态——成功分支由 `ResponseInterceptor` 就地拼 `timestamp: Date.now()`、
 * 失败分支（`AllExceptionsFilter`）此前**完全没有** timestamp、`mcp/` 客户端又把它
 * 声明成 `string`。按契约做审计/回放的第三方（MCP、外部 AI）在错误分支会拿到缺字段，
 * 并把 number 当 string 解析。
 *
 * 2026-11-21 质量评估 P0-2 先只把**错误分支**抽成纯函数；2026-12-02 再合并
 * `dsh-96c9ea6e-45e0` 的写法，把**成功分支也收进同一个构造**——否则两处各拼一份，
 * 「字段集合一致」只能靠人盯。现在成功/失败两条路径**只允许**调用本文件：
 * `buildEnvelope()` 通用，`buildErrorEnvelope()` 是 data 恒为 null 的收窄版。
 *
 * 形状由 `test/apiEnvelope.spec.mts` 钉死（含跨文件断言：不许再就地拼 timestamp）。
 */

/**
 * 成功与失败分支共用同一字段集合；`requestId` **只在有值时出现**
 * （启动期/脚本/单测没有请求上下文，不塞 undefined 噪音键）。
 */
export interface ApiEnvelope<T = unknown> {
  /** 0 = 成功；非 0 见 `common/error-codes.ts` */
  code: number;
  /** 成功时是业务数据；失败时恒为 null */
  data: T;
  /** 可直接展示给用户的文案（失败分支不得含表名/列名/SQL，见 prisma-error.ts） */
  message: string;
  /** 毫秒时间戳（**number**，不是 ISO 字符串），与响应体同源 */
  timestamp: number;
  /** 链路 id：与响应头 `x-request-id`、`OperationLog.requestId` 同源 */
  requestId?: string;
}

/** 失败分支的信封：data 恒为 null */
export type ErrorEnvelope = ApiEnvelope<null>;

export interface EnvelopeInput<T = unknown> {
  code: number;
  data: T;
  message: string;
  /** 便于测试注入；默认取当前时间 */
  timestamp?: number;
  /** 链路 id；传空/不传则不出现在信封里 */
  requestId?: string;
}

/** 统一信封构造：成功、失败都必须走这里 */
export function buildEnvelope<T>(input: EnvelopeInput<T>): ApiEnvelope<T> {
  const envelope: ApiEnvelope<T> = {
    code: input.code,
    data: input.data,
    message: input.message,
    timestamp: input.timestamp ?? Date.now(),
  };
  if (input.requestId) envelope.requestId = input.requestId;
  return envelope;
}

/** 错误信封：data 恒为 null 的收窄版，语义更明确，调用点少写一个字段 */
export function buildErrorEnvelope(input: {
  code: number;
  message: string;
  /** 便于测试注入；默认取当前时间 */
  timestamp?: number;
  /** 链路 id；传空/不传则不出现在信封里 */
  requestId?: string;
}): ErrorEnvelope {
  return buildEnvelope<null>({
    code: input.code,
    data: null,
    message: input.message,
    timestamp: input.timestamp,
    requestId: input.requestId,
  });
}
