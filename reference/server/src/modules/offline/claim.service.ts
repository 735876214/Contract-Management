/**
 * 离线同步（P2）—— **EditClaim 编辑占位锁** 租约。
 *
 * 口径（docs/offline-sync-rust-plan.md §4 · .claude/rules/product-decisions.md）：
 * - 同一条记录（entityType + entityId）不允许两台电脑同时改 → 租约锁（EditClaim，唯一键 entityType+entityId）；
 * - 租约带 TTL（默认 5 分钟），持锁方 **heartbeat 续期**；
 * - 释放：显式 release（SAVED / CANCELLED）或过期（EXPIRED）；
 * - 他人持有且未过期 → 409「被他人占用」（可带 holderUsername 展示）；
 * - 租约只是「软占位」，最终一致仍由 baseVersion 兜底（version 冲突走 ConflictChain）。
 *
 * 判定纯函数在 `common/offline/offline-engine.ts`（claimState/claimAlive/claimRenewExpiresAt）。
 */
import { BadRequestException, ConflictException, Injectable, NotFoundException } from '@nestjs/common';
import { PrismaClient } from '@prisma/client';
import { claimState, claimAlive, claimRenewExpiresAt, CLAIM_FREE, CLAIM_OWNED, CLAIM_HELD } from '../../common/offline/offline-engine';
import { isOfflineEntity } from './offline-entity';
import { paginate, buildResult } from '../../common/utils/helpers';

/** 默认租约 TTL：5 分钟 */
export const CLAIM_TTL_MS = 5 * 60_000;

export interface ClaimInput {
  entityType: string;
  entityId: string;
  deviceId?: string;
  /** 租约 TTL（ms，可选，默认 CLAIM_TTL_MS，范围 1 分钟 ~ 1 小时） */
  ttlMs?: number;
}

/** 释放原因 */
export type ReleaseReason = 'SAVED' | 'CANCELLED' | 'KICKED' | 'EXPIRED';

@Injectable()
export class ClaimService {
  constructor(private prisma: PrismaClient) {}

  private normalizeTtl(ttlMs?: number): number {
    if (ttlMs === undefined || ttlMs === null || !Number.isFinite(ttlMs)) return CLAIM_TTL_MS;
    const t = Math.floor(ttlMs);
    if (t < 60_000) return 60_000;
    if (t > 60 * 60_000) return 60 * 60_000;
    return t;
  }

  /** 读当前锁 + 判状态 */
  private async readState(entityType: string, entityId: string, userId: string) {
    const now = Date.now();
    const lock = await this.prisma.editClaim.findUnique({ where: { entityType_entityId: { entityType, entityId } } });
    const state = claimState(lock?.holderUserId ?? '', lock ? new Date(lock.expiresAt).getTime() : 0, now, userId);
    return { lock, state, now };
  }

  /**
   * 认领占位锁：
   * - 无锁 / 已过期 → 新建（或接管过期锁）
   * - 自己持有且未过期 → 续期（幂等返回）
   * - 他人持有且未过期 → 409（ConflictException，带 holder 信息）
   */
  async claim(input: ClaimInput, user: { userId: string; username?: string }, projectId: string) {
    if (!isOfflineEntity(input.entityType)) {
      throw new BadRequestException(`entityType「${input.entityType}」不在离线可写白名单内`);
    }
    if (!input.entityId) throw new BadRequestException('entityId 必填');
    const ttl = this.normalizeTtl(input.ttlMs);
    const { lock, state, now } = await this.readState(input.entityType, input.entityId, user.userId);

    if (state === CLAIM_HELD) {
      throw new ConflictException(`该记录已被 ${lock?.holderUsername || lock?.holderUserId || '他人'} 占用（到期 ${lock?.expiresAt?.toISOString?.() ?? ''}）`);
    }

    // 无锁 / 过期 → 新建或接管；自己持有 → 续期
    const expiresAt = new Date(claimRenewExpiresAt(now, ttl));
    if (lock) {
      // 已过期（可能他人在持但过期了）→ 接管：换持有者
      const updated = await this.prisma.editClaim.update({
        where: { id: lock.id },
        data: {
          holderUserId: user.userId,
          holderUsername: user.username ?? null,
          holderDeviceId: input.deviceId ?? null,
          claimedAt: state === CLAIM_OWNED ? lock.claimedAt : new Date(now),
          lastHeartbeatAt: new Date(now),
          expiresAt,
          releaseReason: null,
        },
      });
      return this.toView(updated, state === CLAIM_OWNED ? 'RENEWED' : 'TAKEN_OVER');
    }

    try {
      const created = await this.prisma.editClaim.create({
        data: {
          projectId,
          entityType: input.entityType,
          entityId: input.entityId,
          holderUserId: user.userId,
          holderUsername: user.username ?? null,
          holderDeviceId: input.deviceId ?? null,
          expiresAt,
        },
      });
      return this.toView(created, 'CLAIMED');
    } catch (e: any) {
      // 并发认领：unique 冲突 → 再读一次看是谁的
      if (e?.code === 'P2002') {
        const again = await this.readState(input.entityType, input.entityId, user.userId);
        if (again.state === CLAIM_OWNED) return this.toView(again.lock, 'RENEWED');
        throw new ConflictException('该记录已被他人占用');
      }
      throw e;
    }
  }

  /** 心跳续期（只有持有者能续） */
  async heartbeat(entityType: string, entityId: string, user: { userId: string; username?: string }, ttlMs?: number) {
    const { lock, state, now } = await this.readState(entityType, entityId, user.userId);
    if (!lock || state === CLAIM_FREE) throw new NotFoundException('占位锁不存在或已过期');
    if (state === CLAIM_HELD) throw new ConflictException('该记录被他人占用，不能续期');
    const ttl = this.normalizeTtl(ttlMs);
    const updated = await this.prisma.editClaim.update({
      where: { id: lock.id },
      data: { lastHeartbeatAt: new Date(now), expiresAt: new Date(claimRenewExpiresAt(now, ttl)) },
    });
    return this.toView(updated, 'RENEWED');
  }

  /** 释放占位锁（只有持有者能释放） */
  async release(entityType: string, entityId: string, user: { userId: string; username?: string }, reason?: ReleaseReason) {
    const { lock, state } = await this.readState(entityType, entityId, user.userId);
    if (!lock || state === CLAIM_FREE) throw new NotFoundException('占位锁不存在或已过期');
    if (state === CLAIM_HELD) throw new ConflictException('该记录被他人占用，不能释放');
    const r = reason && ['SAVED', 'CANCELLED', 'KICKED'].includes(reason) ? reason : 'CANCELLED';
    const updated = await this.prisma.editClaim.update({
      where: { id: lock.id },
      data: { releaseReason: r, expiresAt: new Date(0) },
    });
    return { id: updated.id, released: true, releaseReason: r };
  }

  /** 当前锁状态（无锁 → null） */
  async getClaim(entityType: string, entityId: string) {
    const lock = await this.prisma.editClaim.findUnique({ where: { entityType_entityId: { entityType, entityId } } });
    if (!lock) return null;
    const alive = claimAlive(new Date(lock.expiresAt).getTime(), Date.now());
    return { ...lock, alive };
  }

  /** 我的占位锁列表（当前用户持有的） */
  async myClaims(projectId: string, user: { userId: string }, query: any = {}) {
    const { skip, take } = paginate(query);
    const where: any = { projectId, holderUserId: user.userId, expiresAt: { gt: new Date() } };
    const [list, total] = await Promise.all([
      this.prisma.editClaim.findMany({ where, skip, take, orderBy: { lastHeartbeatAt: 'desc' } }),
      this.prisma.editClaim.count({ where }),
    ]);
    return buildResult(list, total, query);
  }

  /** 清理过期锁（物理删除已过期的，写 releaseReason=EXPIRED 后再删）；按批（take 500）循环，直到清完 */
  async purgeExpired(now = new Date()) {
    let purged = 0;
    for (;;) {
      const dead = await this.prisma.editClaim.findMany({ where: { expiresAt: { lte: now } }, select: { id: true }, take: 500 });
      if (dead.length === 0) break;
      const ids = dead.map((d) => d.id);
      await this.prisma.editClaim.updateMany({ where: { id: { in: ids } }, data: { releaseReason: 'EXPIRED' } });
      const res = await this.prisma.editClaim.deleteMany({ where: { id: { in: ids } } });
      purged += res.count;
      if (dead.length < 500) break;
    }
    return { purged };
  }

  private toView(lock: any, action: string) {
    return {
      id: lock.id,
      entityType: lock.entityType,
      entityId: lock.entityId,
      holderUserId: lock.holderUserId,
      holderUsername: lock.holderUsername,
      holderDeviceId: lock.holderDeviceId,
      claimedAt: lock.claimedAt,
      lastHeartbeatAt: lock.lastHeartbeatAt,
      expiresAt: lock.expiresAt,
      action,
    };
  }
}
