import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { contentTypeOfStorageKey, isMinioNotFound, normalizeMinioConfig } from '../src/common/utils/storage-minio-helpers.ts';

/**
 * MinIO 对象存储的纯函数层口径锁（无 DB、无 SDK 调用）。
 *
 * 覆盖：env → 配置的缺省值与必填校验、S3「不存在」错误判定（只认 404/NotFound，
 * 不能把网络错/5xx 当 false）、Content-Type 与 FileServeController 的 MIME 口径一致。
 */

describe('normalizeMinioConfig：env → MinIO 配置', () => {
  it('缺省值：bucket=cms-files、region=us-east-1、forcePathStyle=true', () => {
    const c = normalizeMinioConfig({ MINIO_ENDPOINT: 'http://minio:9000', MINIO_ACCESS_KEY: 'k', MINIO_SECRET_KEY: 's' });
    assert.equal(c.bucket, 'cms-files');
    assert.equal(c.region, 'us-east-1');
    assert.equal(c.forcePathStyle, true);
    assert.equal(c.endpoint, 'http://minio:9000');
  });

  it('endpoint 末尾斜杠去掉；自定义 bucket/region 生效', () => {
    const c = normalizeMinioConfig({
      MINIO_ENDPOINT: 'http://minio:9000///',
      MINIO_ACCESS_KEY: 'k',
      MINIO_SECRET_KEY: 's',
      MINIO_BUCKET: 'my-bucket',
      MINIO_REGION: 'cn-north-1',
    });
    assert.equal(c.endpoint, 'http://minio:9000');
    assert.equal(c.bucket, 'my-bucket');
    assert.equal(c.region, 'cn-north-1');
  });

  it('MINIO_FORCE_PATH_STYLE 可关（0/false/no/off）', () => {
    for (const v of ['0', 'false', 'no', 'off', 'FALSE']) {
      const c = normalizeMinioConfig({ MINIO_ENDPOINT: 'http://x', MINIO_ACCESS_KEY: 'k', MINIO_SECRET_KEY: 's', MINIO_FORCE_PATH_STYLE: v });
      assert.equal(c.forcePathStyle, false, v);
    }
    assert.equal(normalizeMinioConfig({ MINIO_ENDPOINT: 'http://x', MINIO_ACCESS_KEY: 'k', MINIO_SECRET_KEY: 's', MINIO_FORCE_PATH_STYLE: '1' }).forcePathStyle, true);
  });

  it('缺必填（endpoint / access key / secret）直接抛，并点名缺哪几个', () => {
    assert.throws(() => normalizeMinioConfig({}), /MINIO_ENDPOINT/);
    assert.throws(() => normalizeMinioConfig({ MINIO_ENDPOINT: 'http://x', MINIO_ACCESS_KEY: 'k' }), /MINIO_SECRET_KEY/);
    try {
      normalizeMinioConfig({ MINIO_ACCESS_KEY: 'k' });
    } catch (e) {
      assert.match(String(e), /MINIO_ENDPOINT/);
      assert.match(String(e), /MINIO_SECRET_KEY/);
    }
    // 空白不算填了
    assert.throws(() => normalizeMinioConfig({ MINIO_ENDPOINT: '  ', MINIO_ACCESS_KEY: 'k', MINIO_SECRET_KEY: 's' }), /MINIO_ENDPOINT/);
  });
});

describe('isMinioNotFound：仅把 404/NotFound 认成「对象不存在」', () => {
  it('404 / NotFound / NoSuchKey → true', () => {
    assert.equal(isMinioNotFound({ $metadata: { httpStatusCode: 404 } }), true);
    assert.equal(isMinioNotFound({ name: 'NotFound' }), true);
    assert.equal(isMinioNotFound({ name: 'NoSuchKey' }), true);
    assert.equal(isMinioNotFound({ Code: 'NoSuchKey' }), true);
  });

  it('500 / 超时 / 凭证错 / 空值 → false（否则 exists 会把故障报成「文件没了」）', () => {
    assert.equal(isMinioNotFound({ $metadata: { httpStatusCode: 500 } }), false);
    assert.equal(isMinioNotFound({ name: 'TimeoutError' }), false);
    assert.equal(isMinioNotFound({ name: 'InvalidAccessKeyId' }), false);
    assert.equal(isMinioNotFound(new Error('ECONNREFUSED')), false);
    assert.equal(isMinioNotFound(null), false);
    assert.equal(isMinioNotFound(undefined), false);
    assert.equal(isMinioNotFound('nope'), false);
  });
});

describe('contentTypeOfStorageKey：键的扩展名 → Content-Type', () => {
  it('常见类型与 FileServeController 的 MIME 表一致', () => {
    assert.equal(contentTypeOfStorageKey('p/x/2026-12/a.pdf'), 'application/pdf');
    assert.equal(contentTypeOfStorageKey('a.PNG'), 'image/png');
    assert.equal(contentTypeOfStorageKey('a.xlsx'), 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet');
    assert.equal(contentTypeOfStorageKey('a.csv'), 'text/csv; charset=utf-8');
  });
  it('无扩展名/未知扩展名 → application/octet-stream', () => {
    assert.equal(contentTypeOfStorageKey('noext'), 'application/octet-stream');
    assert.equal(contentTypeOfStorageKey('a.bin'), 'application/octet-stream');
    assert.equal(contentTypeOfStorageKey(''), 'application/octet-stream');
  });
});
