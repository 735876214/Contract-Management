/**
 * 统一响应的**唯一构造**（零依赖，服务端 + 前端遥测 + MCP 共用同一形状）。
 *
 * 为什么要收成一个函数（2026-11-22 第 24 轮审计）：CLAUDE.md 铁律 2 规定响应是
 * `{ code, data, message, timestamp }`，实际却有三种形态——
 * - 成功：`ResponseInterceptor` 返回 `timestamp: Date.now()`（number）；
 * - 失败：`AllExceptionsFilter` **完全没有 timestamp**；
 * - 消费方：`mcp/src/cms-client.ts` 把 timestamp 声明成 `string`。
 * 于是"按契约做审计/回放"的第三方（MCP、外部 AI）在错误分支会拿到缺字段、并把 number 当 string。
 * 现在两处都只允许调用本函数，字段集合与类型由 `test/envelope.spec.mts` 钉死。
 */
export interface ApiEnvelope<T = unknown> {
  /** 0 = 成功；非 0 见 `common/error-codes.ts` */
  code: number;
  data: T;
  message: string;
  /** 服务端生成的毫秒时间戳（**number**，不是 ISO 字符串） */
  timestamp: number;
}

export function envelope<T>(code: number, data: T, message: string, timestamp: number = Date.now()): ApiEnvelope<T> {
  return { code, data, message, timestamp };
}
