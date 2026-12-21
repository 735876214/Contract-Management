/**
 * MinIO 对象存储的**纯函数层**（零 Nest / 零 SDK 依赖 → 可被 `server/test/*.spec.mts` 直接加载）。
 *
 * 只放「能单测的口径」：
 * - `normalizeMinioConfig`：env → 配置（缺省值、必填校验）；
 * - `isMinioNotFound`：S3 SDK 的「不存在」错误识别（只认 404/NotFound，不把网络错当 false）；
 * - `contentTypeOfStorageKey`：按键的扩展名定上传时的 Content-Type（与 FileServeController 的 MIME
 *   表同口径——那边响应时仍会再设一次，这里只是让对象元数据好看、cdn/工具可读）。
 */
import * as path from 'path';

export interface MinioConfig {
  endpoint: string;
  region: string;
  accessKey: string;
  secretKey: string;
  bucket: string;
  forcePathStyle: boolean;
}

/** env（`process.env` 或测试传入的普通对象）→ MinioConfig；缺必填项直接抛（fail-fast） */
export function normalizeMinioConfig(env: Record<string, string | undefined>): MinioConfig {
  const endpoint = String(env.MINIO_ENDPOINT ?? '').trim().replace(/\/+$/, '');
  const accessKey = String(env.MINIO_ACCESS_KEY ?? '').trim();
  const secretKey = String(env.MINIO_SECRET_KEY ?? '').trim();
  const missing: string[] = [];
  if (!endpoint) missing.push('MINIO_ENDPOINT');
  if (!accessKey) missing.push('MINIO_ACCESS_KEY');
  if (!secretKey) missing.push('MINIO_SECRET_KEY');
  if (missing.length) {
    throw new Error(`STORAGE_DRIVER=minio 但缺少必填环境变量：${missing.join('、')}（见 .env.example 的「对象存储 MinIO」段）`);
  }
  const bucket = String(env.MINIO_BUCKET ?? '').trim() || 'cms-files';
  const region = String(env.MINIO_REGION ?? '').trim() || 'us-east-1';
  const fp = String(env.MINIO_FORCE_PATH_STYLE ?? '').trim().toLowerCase();
  const forcePathStyle = fp === '' ? true : !['0', 'false', 'no', 'off'].includes(fp);
  return { endpoint, region, accessKey, secretKey, bucket, forcePathStyle };
}

/**
 * 是否「对象不存在」类错误（S3 SDK 的异常形状：`$metadata.httpStatusCode` 或 `name === 'NotFound'`/`'NoSuchKey'`）。
 * 只把明确的 404 / NotFound 认成「不存在」；超时、5xx、凭证错**不算**（否则 exists() 会把故障报成 false）。
 */
export function isMinioNotFound(e: unknown): boolean {
  if (!e || typeof e !== 'object') return false;
  const err = e as { name?: string; Code?: string; $metadata?: { httpStatusCode?: number } };
  if (err.name === 'NotFound' || err.name === 'NoSuchKey' || err.name === 'NoSuchBucket') return true;
  if (err.Code === 'NotFound' || err.Code === 'NoSuchKey') return true;
  const status = err.$metadata?.httpStatusCode;
  return status === 404;
}

const MIME: Record<string, string> = {
  '.pdf': 'application/pdf',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.png': 'image/png',
  '.gif': 'image/gif',
  '.webp': 'image/webp',
  '.bmp': 'image/bmp',
  '.xlsx': 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
  '.docx': 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
  '.csv': 'text/csv; charset=utf-8',
  '.txt': 'text/plain; charset=utf-8',
  '.zip': 'application/zip',
};

/** 键 → Content-Type（与 FileServeController 的 MIME 表一致；未知扩展名 → application/octet-stream） */
export function contentTypeOfStorageKey(key: string): string {
  return MIME[path.extname(String(key || '')).toLowerCase()] || 'application/octet-stream';
}
