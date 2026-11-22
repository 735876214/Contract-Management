import { CallHandler, ExecutionContext, Injectable, NestInterceptor } from '@nestjs/common';
import { Observable, map } from 'rxjs';
import { API_CODE } from '../error-codes';
import { ApiEnvelope, envelope } from '../utils/envelope';

/** 与 `common/utils/envelope.ts` 同一个形状（字段集合 + 类型由 `test/envelope.spec.mts` 锁） */
export type ApiResult<T> = ApiEnvelope<T>;

/**
 * 统一响应包装：{ code, data, message, timestamp }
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
        // 已经是标准结构则补齐信封字段（timestamp 由 envelope 统一生成，不许各处自己 Date.now()）
        if (raw && typeof raw === 'object' && 'code' in raw && 'data' in raw && 'message' in raw) {
          const r = raw as any;
          return envelope(Number(r.code) || 0, r.data ?? null, String(r.message ?? 'ok'));
        }
        return envelope(API_CODE.OK, raw ?? null, 'ok');
      }),
    );
  }
}
