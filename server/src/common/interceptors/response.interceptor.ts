import { CallHandler, ExecutionContext, Injectable, NestInterceptor } from '@nestjs/common';
import { Observable, map } from 'rxjs';
import { requestContext } from '../services/request-context';
import { ApiEnvelope, buildEnvelope } from '../utils/api-envelope';

export type ApiResult<T> = ApiEnvelope<T>;

/**
 * 统一响应包装：`{ code, data, message, timestamp[, requestId] }`
 *
 * 形状**不再就地拼装**（2026-12-02）：成功与失败两条路径都只经
 * `common/utils/api-envelope.ts` 的 `buildEnvelope` / `buildErrorEnvelope`。
 * 此前这里自己取一次时间戳、过滤器写自己那份，两处各写一份的结果是
 * 失败响应曾整段漏掉 timestamp（2026-11-21 质量评估 P0-2 的根因）。
 * 单测 `test/apiEnvelope.spec.mts` 会扫本文件源码：这里不许再出现就地拼时间戳的写法。
 *
 * 例外：部分接口需要直接返回原始内容（如授权委托书 HTML —— 前端要拿它
 * 直接 document.write 后打印）。这类请求由前端带 `x-raw-response: 1`，
 * 通过 shouldSkip 判定后原样返回，避免被 JSON 包装破坏。
 */
@Injectable()
export class ResponseInterceptor<T> implements NestInterceptor<T, ApiResult<T> | T> {
  constructor(private readonly shouldSkip?: (ctx: ExecutionContext) => boolean) {}

  intercept(context: ExecutionContext, next: CallHandler): Observable<ApiResult<T> | T> {
    return next.handle().pipe(
      map((raw) => {
        if (this.shouldSkip?.(context)) return raw;
        const requestId = requestContext.requestId;
        // 已经是标准结构：只补 timestamp / requestId，形状仍由信封构造统一
        if (raw && typeof raw === 'object' && 'code' in raw && 'data' in raw && 'message' in raw) {
          const std = raw as unknown as ApiResult<T>;
          return buildEnvelope<T>({
            code: std.code,
            data: std.data,
            message: std.message,
            requestId,
          });
        }
        return buildEnvelope<T>({ code: 0, data: (raw ?? null) as T, message: 'ok', requestId });
      }),
    );
  }
}
