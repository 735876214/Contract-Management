import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  parseCookieSecureMode,
  isHttpsRequest,
  decideCookieSecure,
  describeCookieSecurePolicy,
} from '../src/common/cookie-secure.ts';

/**
 * 文件 Cookie 的 Secure 判定口径锁（2026-12-20 · 离线同步 P6）。
 *
 * 坑：原先是 `NODE_ENV=production || req.secure || xfp===https` → 默认单容器部署是明文 HTTP，
 * 浏览器丢掉 Secure Cookie → 导出/文件下载 401。现在默认按请求协议（auto），可用
 * CMS_COOKIE_SECURE=true|false|auto 显式覆盖。
 */

describe('文件 Cookie Secure 判定', () => {
  it('parseCookieSecureMode：认 true/false/auto 与 1/0/on/off，其余回落 auto', () => {
    assert.equal(parseCookieSecureMode(undefined), 'auto');
    assert.equal(parseCookieSecureMode(''), 'auto');
    assert.equal(parseCookieSecureMode('auto'), 'auto');
    assert.equal(parseCookieSecureMode(' TRUE '), 'true');
    assert.equal(parseCookieSecureMode('1'), 'true');
    assert.equal(parseCookieSecureMode('on'), 'true');
    assert.equal(parseCookieSecureMode('yes'), 'true');
    assert.equal(parseCookieSecureMode('false'), 'false');
    assert.equal(parseCookieSecureMode('0'), 'false');
    assert.equal(parseCookieSecureMode('off'), 'false');
    assert.equal(parseCookieSecureMode('no'), 'false');
    assert.equal(parseCookieSecureMode('weird'), 'auto');
  });

  it('isHttpsRequest：req.secure 或 x-forwarded-proto 最左格为 https', () => {
    assert.equal(isHttpsRequest({}), false);
    assert.equal(isHttpsRequest({ reqSecure: false }), false);
    assert.equal(isHttpsRequest({ reqSecure: true }), true);
    assert.equal(isHttpsRequest({ xForwardedProto: 'https' }), true);
    assert.equal(isHttpsRequest({ xForwardedProto: 'HTTPS, http' }), true);
    assert.equal(isHttpsRequest({ xForwardedProto: 'http, https' }), false);
    assert.equal(isHttpsRequest({ xForwardedProto: ['https'] }), true);
    assert.equal(isHttpsRequest({ xForwardedProto: '  https  ' }), true);
    assert.equal(isHttpsRequest({ xForwardedProto: 'http' }), false);
    assert.equal(isHttpsRequest({ xForwardedProto: undefined }), false);
  });

  it('decideCookieSecure：默认 auto = 按请求协议（HTTP 部署不再强塞 Secure）', () => {
    // 关键回归：NODE_ENV=production + 明文 HTTP → 不能加 Secure（否则浏览器丢 Cookie → 下载 401）
    assert.equal(decideCookieSecure({ reqSecure: false }, undefined), false);
    assert.equal(decideCookieSecure({ xForwardedProto: 'http' }, 'auto'), false);
    assert.equal(decideCookieSecure({ xForwardedProto: 'https' }, undefined), true);
    assert.equal(decideCookieSecure({ reqSecure: true }, 'auto'), true);
  });

  it('CMS_COOKIE_SECURE=true 强制 Secure；=false 强制不 Secure', () => {
    assert.equal(decideCookieSecure({ reqSecure: false }, 'true'), true);
    assert.equal(decideCookieSecure({ xForwardedProto: 'http' }, 'true'), true);
    assert.equal(decideCookieSecure({ reqSecure: true }, 'false'), false);
    assert.equal(decideCookieSecure({ xForwardedProto: 'https' }, 'false'), false);
  });

  it('describeCookieSecurePolicy：三种模式各有人话描述', () => {
    assert.match(describeCookieSecurePolicy(undefined), /auto/);
    assert.match(describeCookieSecurePolicy('true'), /CMS_COOKIE_SECURE=true/);
    assert.match(describeCookieSecurePolicy('false'), /CMS_COOKIE_SECURE=false/);
  });
});
