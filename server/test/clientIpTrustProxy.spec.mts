import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

/**
 * 客户端 IP 取值锁（2026-12-16 登录/数据录入审计）。
 *
 * 背景：部署在 nginx 反代之后但没有设 express 的 `trust proxy` → `req.ip` 永远是
 * socket 对端地址（单容器里 nginx 连 127.0.0.1:3000 → 全站 `req.ip` 恒为 ::ffff:127.0.0.1）。
 * 后果：LoginThrottle 的「用户名|IP」key 的 IP 段退化成一个常量（同用户名共享 5 次失败额度，
 * 任何人错试 5 次即可锁住任意账号 15 分钟），LoginLog.ip 全是 127.0.0.1 无法溯源；
 * 而 OperationLog 又反过来优先取裸 `x-forwarded-for` 头 —— 客户端可在其中塞任意前缀。
 *
 * 这里把修复钉住：main.ts 必须设 trust proxy；ClientIp 与 OperationLog 只认 req.ip。
 */

const read = (rel: string) => readFileSync(fileURLToPath(new URL(`../../${rel}`, import.meta.url)), 'utf8');

describe('客户端 IP：trust proxy 与取法', () => {
  it('main.ts 设置了 app.set(\'trust proxy\', 1)（反代后 req.ip 才能是真实客户端 IP）', () => {
    const src = read('server/src/main.ts');
    assert.match(src, /app\.set\(\s*['"]trust proxy['"]\s*,\s*1\s*\)/);
  });

  it('ClientIp 装饰器只取 req.ip，不再回落到可被伪造的 x-forwarded-for 头', () => {
    const src = read('server/src/common/decorators/user.decorator.ts');
    // 取 ClientIp 那一段（到下一个 createParamDecorator 或文件尾）
    const start = src.indexOf('export const ClientIp');
    assert.ok(start >= 0, 'ClientIp 装饰器不见了');
    const seg = src.slice(start, start + 600);
    assert.ok(seg.includes('request.ip'), 'ClientIp 应该优先用 req.ip');
    assert.ok(!/headers\s*\[\s*['"]x-forwarded-for['"]\s*\]/.test(seg), 'ClientIp 不应读取裸 x-forwarded-for 头');
  });

  it('OperationLog 拦截器不优先取 x-forwarded-for（否则客户端可伪造审计 IP）', () => {
    const src = read('server/src/common/interceptors/operation-log.interceptor.ts');
    assert.ok(!/req\.headers\[\s*['"]x-forwarded-for['"]\s*\]/.test(src), 'OperationLog 不应读取裸 x-forwarded-for 头');
    assert.ok(src.includes('req.ip'), 'OperationLog 应使用 req.ip');
  });
});
