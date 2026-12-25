import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { assertJwtSecret, INSECURE_DEFAULT_JWT_SECRET } from '../src/modules/auth/jwt-secret.ts';

/**
 * JWT 密钥强校验（2026-11-30 审计 P2-1）：签发侧与校验侧共用 assertJwtSecret，
 * 缺省 / 空白 / 源码可见常量 / change-me 占位一律 throw，合法强随机密钥原样返回。
 */
describe('assertJwtSecret', () => {
  it('合法强随机密钥原样返回', () => {
    const strong = 'Zx9fK2pQ7rT4mN8vL1wH6sY3bC5dG0jAqWeRtYuIoPaSdF';
    assert.equal(assertJwtSecret(strong), strong);
  });

  it('缺省（undefined / null / 空串 / 纯空白）一律 throw', () => {
    for (const v of [undefined, null, '', '   ', '\t\n']) {
      assert.throws(() => assertJwtSecret(v as any), /JWT_SECRET 未配置/);
    }
  });

  it('源码可见兜底常量被拒（杜绝签发侧用公开常量）', () => {
    assert.throws(() => assertJwtSecret(INSECURE_DEFAULT_JWT_SECRET), /JWT_SECRET 未配置/);
  });

  it('compose 模板占位 change-me... 被拒', () => {
    assert.throws(() => assertJwtSecret('change-me-please-rotate-me'), /JWT_SECRET 未配置/);
  });
});
