/**
 * JWT 签名密钥的唯一校验入口（签发侧 `JwtModule` 与校验侧 `JwtStrategy` 共用）。
 *
 * **为什么抽出来**：原来 `auth.module.ts` 的 `useFactory` 缺 `JWT_SECRET` 时回退到源码可见常量
 * `'cms-super-secret-key'`，而 `jwt.strategy.ts` 又把同一个常量当"未配置"直接 throw——
 * 签发侧与校验侧对"缺密钥"的处置不一致（2026-11-30 审计 P2-1）。
 * 当前不是可利用漏洞（strategy 构造期先 throw、启动即失败），但属**防御纵深陷阱**：
 * 一旦 guard 被移除/重排、或存在"先 sign 后建 strategy"的路径，token 就会用公开常量签发。
 *
 * 现在两侧都走本函数：缺省 / 空白 / 等于公开常量 / `change-me...` 占位 → 一律 throw，
 * 保证「签发密钥 == 校验密钥 == 强随机密钥」，不存在任何源码可见兜底值。
 */

/** 历史遗留的源码可见兜底常量：任何来源若得到此值，视为"未配置"。 */
export const INSECURE_DEFAULT_JWT_SECRET = 'cms-super-secret-key';

/**
 * 断言并返回可用的 JWT 密钥；不满足即抛错（fail-fast）。
 * @param raw 原始密钥（通常来自 `ConfigService.get('JWT_SECRET')` 或 `process.env.JWT_SECRET`）
 */
export function assertJwtSecret(raw: string | undefined | null): string {
  const secret = typeof raw === 'string' ? raw : '';
  if (
    !secret.trim() ||
    secret === INSECURE_DEFAULT_JWT_SECRET ||
    secret.startsWith('change-me')
  ) {
    throw new Error(
      'JWT_SECRET 未配置或仍为默认/占位值：请用 `openssl rand -base64 48` 生成随机密钥并写入环境变量后再启动',
    );
  }
  return secret;
}
