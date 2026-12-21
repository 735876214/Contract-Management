/**
 * 文件 Cookie 的 `Secure` 判定（2026-12-20 · 离线同步 P6）。
 *
 * 坑：`auth.controller.ts` 的 `setFileCookie` 原先是 `isProd || req.secure || x-forwarded-proto === https`，
 * 即 `NODE_ENV=production` 就**无条件**给 `cms_token` 加 `Secure`。
 * 但默认部署（docker-compose.yml）是**明文 HTTP**（宿主 9080 → 容器 8080，nginx 只 listen 8080，没有 TLS）。
 * 浏览器不会在 HTTP 上保存/回传 Secure Cookie → 登录后 `window.open('/api/...export')`、
 * `/api/files/**` 这些「带不了 Authorization 头、只能靠 Cookie」的 GET 下载全部 401（看起来像「登录失效」）。
 *
 * 现在：默认 **auto = 按本次请求的协议**（`req.secure`，main.ts 已设 trust proxy=1，
 * 会采信 nginx 的 `X-Forwarded-Proto`）；HTTPS 访问 → Secure，HTTP 访问 → 不 Secure。
 * 需要显式控制时用 `CMS_COOKIE_SECURE=true|false|auto`（true=一律 Secure，false=一律不 Secure）。
 *
 * 安全底线：HTTPS 请求一定 Secure；不要在 HTTPS 站点上把覆盖设成 false。
 */

export type CookieSecureMode = 'auto' | 'true' | 'false';

/** 解析 `CMS_COOKIE_SECURE`：认 true/false/auto，也认 1/0/on/off/yes/no；其余一律回 auto。 */
export function parseCookieSecureMode(raw: string | undefined | null): CookieSecureMode {
  const v = String(raw ?? '').trim().toLowerCase();
  if (!v || v === 'auto') return 'auto';
  if (v === 'true' || v === '1' || v === 'on' || v === 'yes') return 'true';
  if (v === 'false' || v === '0' || v === 'off' || v === 'no') return 'false';
  return 'auto';
}

export interface CookieSecureContext {
  /** Express `req.secure`（trust proxy=1 时会按 X-Forwarded-Proto 判定） */
  reqSecure?: boolean;
  /** `req.headers['x-forwarded-proto']` 原值（可能是逗号串、大小写混写、带空格） */
  xForwardedProto?: string | string[] | undefined;
}

/** 请求是否 HTTPS：`req.secure` 或最左侧的 x-forwarded-proto 为 https。 */
export function isHttpsRequest(ctx: CookieSecureContext): boolean {
  if (ctx.reqSecure === true) return true;
  const raw = Array.isArray(ctx.xForwardedProto) ? ctx.xForwardedProto[0] : ctx.xForwardedProto;
  const first = String(raw ?? '').split(',')[0].trim().toLowerCase();
  return first === 'https';
}

/**
 * 最终要不要给 Cookie 加 Secure：
 * - `CMS_COOKIE_SECURE=true` → 永远 true（反代终止 TLS 但不传 X-Forwarded-Proto 时用）；
 * - `CMS_COOKIE_SECURE=false` → 永远 false（仅限本地 HTTP 调试，HTTPS 站点勿用）；
 * - 未设/auto → 按本次请求协议（HTTPS → true，HTTP → false）。
 */
export function decideCookieSecure(
  ctx: CookieSecureContext,
  rawMode?: string | undefined | null,
): boolean {
  const mode = parseCookieSecureMode(rawMode);
  if (mode === 'true') return true;
  if (mode === 'false') return false;
  return isHttpsRequest(ctx);
}

/** 启动日志的人话描述。 */
export function describeCookieSecurePolicy(rawMode?: string | undefined | null): string {
  const mode = parseCookieSecureMode(rawMode);
  if (mode === 'true') return '文件 Cookie Secure：CMS_COOKIE_SECURE=true（一律 Secure，要求全站 HTTPS）';
  if (mode === 'false') return '文件 Cookie Secure：CMS_COOKIE_SECURE=false（一律不 Secure，仅限本地调试）';
  return '文件 Cookie Secure：auto（按请求协议：HTTPS 才带 Secure）';
}
