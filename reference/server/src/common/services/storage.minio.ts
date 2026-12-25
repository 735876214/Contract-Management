/**
 * MinIO（S3 兼容）对象存储实现 —— `StorageLike` 的第二个实现。
 *
 * 用法：设 `STORAGE_DRIVER=minio`（env），`common.module.ts` 的 provider 工厂会返回本类；
 * 不设或设 `local` 时仍用本地磁盘的 `StorageService`（行为完全不变）。
 *
 * 口径与本地实现一致（契约来自 `StorageLike`）：
 * - 对象名 = **相对键**（`p/<projectId>/YYYY-MM/<file>` 等，key 生成仍然只走 storage-keys 的纯函数）；
 * - 对外 URL 仍是 `publicUrlOf(key)` = `/api/files/<key>`（经 FileServeController 鉴权 + Range 代理，
 *   不发对象存储直链）；
 * - `read()` 找不到 → 400 `文件不存在或已被清理`（与本地一致），其他错误照常抛出；
 * - `exists()` 只把 404/NotFound 当 false（网络错不吞，避免"网断 ≠ 文件没了"）。
 *
 * 本文件**不得** import fs —— `server/test/storageBoundary.spec.mts` 锁着「server/src 里只有
 * storage.service.ts 能碰 fs」。纯逻辑（key/配置解析/错误判定）放在 `storage-minio-helpers.ts`
 * 里，可被 `*.spec.mts` 直接加载（零 Nest 依赖）。
 */
import { BadRequestException, Injectable, Logger } from '@nestjs/common';
import {
  DeleteObjectCommand,
  GetObjectCommand,
  HeadBucketCommand,
  HeadObjectCommand,
  ListObjectsV2Command,
  PutObjectCommand,
  S3Client,
} from '@aws-sdk/client-s3';
import { StorageKeyError, assertSafeStorageKey, defaultSubDir, normalizeStorageKey, publicUrlOf, storageFileName } from '../utils/storage-keys';
import {
  contentTypeOfStorageKey,
  isMinioNotFound,
  normalizeMinioConfig,
  type MinioConfig,
} from '../utils/storage-minio-helpers';
import type { SaveOptions, SavedFile, StorageLike } from './storage.service';

@Injectable()
export class MinioStorageService implements StorageLike {
  private readonly logger = new Logger(MinioStorageService.name);
  private readonly cfg: MinioConfig;
  private readonly client: S3Client;

  constructor(config?: Partial<MinioConfig>) {
    this.cfg = normalizeMinioConfig({ ...process.env, ...(config ?? {}) } as Record<string, string | undefined>);
    this.client = new S3Client({
      endpoint: this.cfg.endpoint,
      region: this.cfg.region,
      credentials: { accessKeyId: this.cfg.accessKey, secretAccessKey: this.cfg.secretKey },
      forcePathStyle: this.cfg.forcePathStyle,
    });
  }

  /** 桶名（测试/脚本用） */
  get bucket(): string {
    return this.cfg.bucket;
  }

  /** 校验并规范化键；非法 → 400（与本地 StorageService.safeKey 同口径） */
  private safeKey(key: string): string {
    try {
      assertSafeStorageKey(key);
    } catch (e) {
      if (e instanceof StorageKeyError) throw new BadRequestException(e.message);
      throw e;
    }
    return normalizeStorageKey(key);
  }

  publicUrl(key: string): string {
    return publicUrlOf(normalizeStorageKey(key));
  }

  /**
   * 对象存储没有"根目录"：ensureRoot 是本地版的启动引导。
   * 这里改成校验桶可达（HeadBucket）——桶不存在时打印告警但不阻断启动
   * （由 minio-init / 安装步骤建桶；启动失败会让整个服务起不来，代价太大）。
   */
  async ensureRoot(): Promise<void> {
    try {
      await this.client.send(new HeadBucketCommand({ Bucket: this.cfg.bucket }));
    } catch (e) {
      this.logger.warn(
        `MinIO 桶不可用（${this.cfg.bucket} @ ${this.cfg.endpoint}）：${e instanceof Error ? e.message : String(e)}。` +
          '请确认 MinIO 已启动、桶已由 minio-init 创建、MINIO_ACCESS_KEY/SECRET_KEY 正确。',
      );
    }
  }

  async save(buffer: Buffer, options: SaveOptions = {}): Promise<SavedFile> {
    const name = (options.name ?? '').trim() || storageFileName(options.ext);
    const sub = (options.sub ?? '').trim() || defaultSubDir();
    const key = this.safeKey(`${sub}/${name}`);
    await this.client.send(
      new PutObjectCommand({
        Bucket: this.cfg.bucket,
        Key: key,
        Body: buffer,
        ContentType: contentTypeOfStorageKey(key),
        ContentLength: buffer?.length ?? 0,
      }),
    );
    return { key, url: this.publicUrl(key), size: buffer?.length ?? 0 };
  }

  async read(key: string): Promise<Buffer> {
    const objectKey = this.safeKey(key);
    try {
      const res = await this.client.send(new GetObjectCommand({ Bucket: this.cfg.bucket, Key: objectKey }));
      const bytes = await res.Body?.transformToByteArray();
      return Buffer.from(bytes ?? new Uint8Array());
    } catch (e) {
      if (isMinioNotFound(e)) throw new BadRequestException('文件不存在或已被清理');
      throw e;
    }
  }

  /** 对象大小（字节）；不存在 → null（HeadObject 的 ContentLength） */
  async size(key: string): Promise<number | null> {
    const objectKey = this.safeKey(key);
    try {
      const res = await this.client.send(new HeadObjectCommand({ Bucket: this.cfg.bucket, Key: objectKey }));
      return typeof res.ContentLength === 'number' ? res.ContentLength : null;
    } catch (e) {
      if (isMinioNotFound(e)) return null;
      throw e;
    }
  }

  /** 读字节区间（闭区间 [start, end]）——用 S3 的 Range 头只取需要的字节（大文件预览不整包进内存） */
  async readRange(key: string, start: number, end: number): Promise<Buffer> {
    const objectKey = this.safeKey(key);
    try {
      const res = await this.client.send(
        new GetObjectCommand({ Bucket: this.cfg.bucket, Key: objectKey, Range: `bytes=${start}-${end}` }),
      );
      const bytes = await res.Body?.transformToByteArray();
      return Buffer.from(bytes ?? new Uint8Array());
    } catch (e) {
      if (isMinioNotFound(e)) throw new BadRequestException('文件不存在或已被清理');
      throw e;
    }
  }

  async exists(key: string): Promise<boolean> {
    const objectKey = this.safeKey(key);
    try {
      await this.client.send(new HeadObjectCommand({ Bucket: this.cfg.bucket, Key: objectKey }));
      return true;
    } catch (e) {
      if (isMinioNotFound(e)) return false;
      throw e;
    }
  }

  async remove(key: string): Promise<boolean> {
    const objectKey = this.safeKey(key);
    // 与本地 remove 的语义（返回"是否真的删掉了"）一致：先存在性判定
    if (!(await this.exists(objectKey))) return false;
    await this.client.send(new DeleteObjectCommand({ Bucket: this.cfg.bucket, Key: objectKey }));
    return true;
  }

  /**
   * 对象存储没有本地绝对路径：`absPath` 是 local-only（StorageLike 里仍保留该签名给本地实现）。
   * 返回 s3 形态的「定位串」仅供日志/排查，**不能**当本地路径喂给 fs。
   */
  absPath(key: string): string {
    return `s3://${this.cfg.bucket}/${normalizeStorageKey(this.safeKey(key))}`;
  }

  /** 列桶内全部对象名（分页），供审计/迁移脚本用（脚本可直接调用本方法，避免重复实现） */
  async listKeys(): Promise<string[]> {
    const out: string[] = [];
    let token: string | undefined;
    do {
      const res = await this.client.send(
        new ListObjectsV2Command({ Bucket: this.cfg.bucket, ContinuationToken: token, MaxKeys: 1000 }),
      );
      for (const c of res.Contents ?? []) if (c.Key) out.push(c.Key);
      token = res.IsTruncated ? res.NextContinuationToken : undefined;
    } while (token);
    return out;
  }
}
