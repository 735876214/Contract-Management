/**
 * 离线同步（离线写 + 冲突解决）—— P1 服务端回放核心。
 *
 * 口径（docs/offline-sync-rust-plan.md）：
 * - **服务器为权威**：客户端离线写的变更单（ChangeIntent）经本次回放才落到库里；
 * - **冲突粒度 = 整行**：`serverVersion === baseVersion` 才算无冲突 → 走 versionedUpdate 的原子写；
 * - `baseVersion !== serverVersion` → 建 `ConflictChain`（OPEN）+ `ConflictEntry`（我方整行快照）；
 * - **按客户端时钟判先后**：`pickDefault(我方 clientAt, 服务器 updatedAt)` → 默认推荐；
 *   同刻/可疑 → PICK_MANUAL（强制人工）；
 * - **时钟校验串联（P4）**：偏差 > 5min（|(clientAt−offset)−receivedAt|）· 同设备 clientAt 回退 ·
 *   未校准（clockSkewKnown=false）→ `clockSuspicious=true` → defaultPick 强制 PICK_MANUAL；
 *   不拒收（仍落库为冲突，由人裁决）；
 * - **幂等**：`idempotencyKey @unique` 命中已 APPLIED → 直接返回原结果；
 * - **冲突未解决仍可离线继续改**：新 intent 挂同一条 ConflictChain 的下一轮（round+1）；
 * - **前置校验**：已归档 / 状态机等「业务前置」本层暂不判（P1 留 TODO，见 §4）。
 *
 * 判定内核：`server/src/common/offline/offline-engine.ts`（ts↔wasm 等价）。
 */
import { BadRequestException, Injectable, Logger, NotFoundException } from '@nestjs/common';
import { PrismaClient } from '@prisma/client';
import { judge, judgeCreate, nextRound, isIdempotentHit, JUDGE_OK, JUDGE_NOT_FOUND, PICK_MANUAL } from '../../common/offline/offline-engine';
import { delegateNameOf, isOfflineEntity, contractIdOf } from './offline-entity';
import { judgeClock, effectiveDefaultPick } from './offline-clock';
import { ContractLockService } from '../../common/services/contract-lock.service';
import { paginate, buildResult } from '../../common/utils/helpers';

const STATUS_PENDING = 'PENDING';
const STATUS_APPLIED = 'APPLIED';
const STATUS_CONFLICT = 'CONFLICT';
const STATUS_REJECTED = 'REJECTED';
const STATUS_SUPERSEDED = 'SUPERSEDED';

export interface IntentInput {
  /** 客户端生成的 intent id（可为空，由服务端生成） */
  id?: string;
  deviceId: string;
  entityType: string;
  entityId: string;
  op: 'UPDATE' | 'CREATE' | 'DELETE';
  baseVersion?: number | null;
  /** 改过的字段（稀疏） */
  payload: Record<string, any>;
  /** 客户端本地时钟（ISO 或 ms） */
  clientAt: string | number;
  clockOffsetMs?: number;
  clockSkewKnown?: boolean;
  idempotencyKey: string;
  groupId?: string;
  dependsOn?: string;
}

@Injectable()
export class OfflineService {
  private readonly logger = new Logger(OfflineService.name);

  constructor(
    private prisma: PrismaClient,
    private contractLock: ContractLockService,
  ) {}

  /** 某个 Prisma delegate（camelCase） */
  private delegateOf(entityType: string): any | null {
    const d = (this.prisma as any)[delegateNameOf(entityType)];
    return d && typeof d.findUnique === 'function' ? d : null;
  }

  private toDate(v: string | number): Date {
    const d = typeof v === 'number' ? new Date(v) : new Date(v);
    if (Number.isNaN(d.getTime())) throw new BadRequestException('clientAt 不是合法时间');
    return d;
  }

  /** 同设备此前见过的最大 clientAt（ms）—— 单调性校验用（P4） */
  private async prevDeviceClientAt(deviceId: string, db: any = null): Promise<number | null> {
    const d: any = db ?? this.prisma;
    const prev = await d.changeIntent.findFirst({ where: { deviceId }, orderBy: { clientAt: 'desc' }, select: { clientAt: true } }).catch(() => null);
    return prev?.clientAt ? new Date(prev.clientAt).getTime() : null;
  }

  /**
   * 回放一批变更单。
   *
   * - **无 groupId**：逐条独立处理（各自事务）。
   * - **同 groupId**（同一次业务动作的多表 intent，P2）：**同一个 Prisma 事务**内整组回放；
   *   任一条没 APPLY（冲突 / 被拒）→ 整组回滚，这一组都不落库。
   */
  async applyIntents(inputs: IntentInput[], user: { userId: string; username?: string }, projectId: string) {
    const results: any[] = [];
    const order: string[] = [];
    const groups = new Map<string, IntentInput[]>();
    for (const input of inputs) {
      const g = input.groupId ? String(input.groupId) : '';
      if (!g) {
        results.push(await this.applyOne(input, user, projectId));
        continue;
      }
      if (!groups.has(g)) { groups.set(g, []); order.push(g); }
      groups.get(g)!.push(input);
    }
    for (const g of order) {
      results.push(...(await this.applyGroup(g, groups.get(g)!, user, projectId)));
    }
    return { results };
  }

  /**
   * 同 groupId 整组回放（P2）：
   * - 在同一个 `$transaction` 里按输入顺序逐条 applyOne；
   * - 任何一条不是 APPLIED（冲突 / NOT_FOUND / ARCHIVED）→ 抛回滚哨兵 → 整个事务回滚；
   * - 回滚后**在事务外**重新落账：冲突的那条重新走 applyOne 建 ConflictChain + Entry，
   *   其余成员记 ChangeIntent SUPERSEDED（errorCode=GROUP_ROLLED_BACK）。
   */
  private async applyGroup(groupId: string, inputs: IntentInput[], user: { userId: string; username?: string }, projectId: string) {
    try {
      const res = await this.prisma.$transaction(async (tx: any) => {
        const out: any[] = [];
        for (const input of inputs) {
          const one = await this.applyOne(input, user, projectId, tx);
          out.push(one);
          if (one?.status !== STATUS_APPLIED) {
            // 非 APPLIED → 抛哨兵回滚整组
            const err: any = new Error('GROUP_ROLLBACK');
            err.__groupRollback = true;
            err.results = out;
            throw err;
          }
        }
        return out;
      });
      return res.map((r: any) => ({ ...r, groupId, groupStatus: 'APPLIED' }));
    } catch (e: any) {
      if (!e?.__groupRollback) throw e;
      return this.recordGroupRollback(groupId, inputs, e.results ?? [], user, projectId);
    }
  }

  /** 整组回滚后的落账：冲突那条重建冲突链；其余标 SUPERSEDED。事务外执行。 */
  private async recordGroupRollback(groupId: string, inputs: IntentInput[], partial: any[], user: { userId: string; username?: string }, projectId: string) {
    const out: any[] = [];
    const badIdx = partial.findIndex((r) => r?.status !== STATUS_APPLIED);
    for (let i = 0; i < inputs.length; i++) {
      const input = inputs[i];
      if (i === badIdx) {
        // 冲突那条：事务外的正常路径再走一次（重建 ChangeIntent → 建冲突链 → 返回 CONFLICT）
        const again = await this.applyOne(input, user, projectId);
        out.push({ ...again, groupId, groupStatus: 'ROLLED_BACK' });
        continue;
      }
      // 其余成员：整组已回滚 → 标 SUPERSEDED（不留 ChangeIntent 的 PENDING 脏数据）
      const row = await this.prisma.changeIntent.findUnique({ where: { idempotencyKey: input.idempotencyKey } });
      if (!row) {
        await this.prisma.changeIntent.create({
          data: {
            deviceId: input.deviceId,
            userId: user.userId,
            username: user.username ?? null,
            projectId,
            entityType: input.entityType,
            entityId: input.entityId,
            op: input.op,
            baseVersion: input.baseVersion ?? null,
            payload: input.payload as any,
            clientAt: this.toDate(input.clientAt),
            clockOffsetMs: input.clockOffsetMs ?? 0,
            clockSkewKnown: input.clockSkewKnown ?? false,
            idempotencyKey: input.idempotencyKey,
            status: STATUS_SUPERSEDED,
            groupId,
            dependsOn: input.dependsOn ?? null,
            errorCode: 'GROUP_ROLLED_BACK',
            message: '同组其它 intent 未通过（冲突/被拒），整组回滚',
          },
        });
      }
      out.push({ idempotencyKey: input.idempotencyKey, status: STATUS_SUPERSEDED, errorCode: 'GROUP_ROLLED_BACK', groupId, groupStatus: 'ROLLED_BACK' });
    }
    return out;
  }

  /** 单条 intent 回放。`db` = 事务 client（groupId 整组回放时传 tx；默认 this.prisma） */
  private async applyOne(input: IntentInput, user: { userId: string; username?: string }, projectId: string, db: any = null) {
    const d: any = db ?? this.prisma;
    if (!isOfflineEntity(input.entityType)) {
      throw new BadRequestException(`entityType「${input.entityType}」不在离线可写白名单内`);
    }
    const delegate = (db ?? this.prisma)[delegateNameOf(input.entityType)];
    if (!delegate || typeof delegate.findUnique !== 'function') throw new BadRequestException(`未知实体 ${input.entityType}`);

    // ---- 幂等：同 idempotencyKey 已存在 → 直接返回原结果（不重复写）----
    const existing = await d.changeIntent.findUnique({ where: { idempotencyKey: input.idempotencyKey } });
    if (existing) {
      if (isIdempotentHit(existing.status)) {
        return { idempotencyKey: input.idempotencyKey, status: existing.status, resultVersion: existing.resultVersion };
      }
      return { idempotencyKey: input.idempotencyKey, status: existing.status, conflictId: existing.conflictId };
    }

    const clientAt = this.toDate(input.clientAt);
    const receivedAt = new Date();
    // P4 时钟校验串联：偏差 > 5min / 同设备 clientAt 回退 / 未校准 → 可疑（标红，强制人工，不拒收）
    const prevMaxClientAt = await this.prevDeviceClientAt(input.deviceId, d);
    const clockVerdict = judgeClock({
      clientAtMs: clientAt.getTime(),
      offsetMs: input.clockOffsetMs ?? 0,
      receivedAtMs: receivedAt.getTime(),
      skewKnown: input.clockSkewKnown,
      prevMaxClientAtMs: prevMaxClientAt,
    });
    const suspicious = clockVerdict.suspicious;

    // ---- dependsOn（P2）：前置 intent 未 APPLIED → 本 intent SUPERSEDED（不写）----
    if (input.dependsOn) {
      const dep = await this.findDependency(input.dependsOn, d);
      if (!dep || dep.status !== STATUS_APPLIED) {
        const sup = await d.changeIntent.create({
          data: {
            deviceId: input.deviceId,
            userId: user.userId,
            username: user.username ?? null,
            projectId,
            entityType: input.entityType,
            entityId: input.entityId,
            op: input.op,
            baseVersion: input.baseVersion ?? null,
            payload: input.payload as any,
            clientAt,
            clockOffsetMs: input.clockOffsetMs ?? 0,
            clockSkewKnown: input.clockSkewKnown ?? false,
            receivedAt,
            idempotencyKey: input.idempotencyKey,
            status: STATUS_SUPERSEDED,
            groupId: input.groupId ?? null,
            dependsOn: input.dependsOn,
            clockSuspicious: suspicious,
            errorCode: 'DEPENDS_ON_NOT_APPLIED',
            message: dep ? `前置 intent 状态为 ${dep.status}，未 APPLIED` : '前置 intent 不存在',
          },
        });
        return { id: sup.id, idempotencyKey: input.idempotencyKey, status: STATUS_SUPERSEDED, errorCode: 'DEPENDS_ON_NOT_APPLIED' };
      }
    }

    // ---- 找服务器当前行（整行：冲突快照 / 归档锁判定都要用） ----
    const current = await delegate.findUnique({ where: { id: input.entityId } }).catch(() => null);
    const exists = !!current;
    const serverVersion = current?.version ?? null;

    // ---- 建 intent 账本行 ----
    const intent = await d.changeIntent.create({
      data: {
        deviceId: input.deviceId,
        userId: user.userId,
        username: user.username ?? null,
        projectId,
        entityType: input.entityType,
        entityId: input.entityId,
        op: input.op,
        baseVersion: input.baseVersion ?? null,
        payload: input.payload as any,
        clientAt,
        clockOffsetMs: input.clockOffsetMs ?? 0,
        clockSkewKnown: input.clockSkewKnown ?? false,
        receivedAt,
        idempotencyKey: input.idempotencyKey,
        status: STATUS_PENDING,
        groupId: input.groupId ?? null,
        dependsOn: input.dependsOn ?? null,
        clockSuspicious: suspicious,
      },
    });

    // ---- 业务前置校验（P2）：归档锁 → ARCHIVED 冲突（不 APPLY，进冲突中心由人裁决）----
    const pre = await this.preconditionConflict(input, current, projectId, d);
    if (pre) {
      return this.openConflict(intent.id, input, current, serverVersion, suspicious, projectId, user, pre, db);
    }

    // ---- 判定 ----
    const verdict = input.op === 'CREATE' ? judgeCreate(exists) : judge(serverVersion, input.baseVersion ?? null, exists);

    if (verdict === JUDGE_OK) {
      // APPLY（原子 version 条件写 for UPDATE；CREATE 直接 create；DELETE 直接 delete）
      try {
        if (input.op === 'CREATE') {
          const created = await delegate.create({ data: { ...input.payload, ...(input.id ? { id: input.id } : {}) } });
          return this.markApplied(intent.id, created?.version ?? null, created, db);
        }
        if (input.op === 'DELETE') {
          await delegate.delete({ where: { id: input.entityId } });
          return this.markApplied(intent.id, null, null, db);
        }
        // UPDATE：带 version 条件
        const v = input.baseVersion;
        const updated = await delegate.update({ where: { id: input.entityId, version: v }, data: { ...input.payload, version: { increment: 1 } } });
        return this.markApplied(intent.id, updated?.version ?? null, updated, db);
      } catch (e: any) {
        // version 条件未命中 → 退化成冲突
        if (e?.code === 'P2025') {
          return this.openConflict(intent.id, input, current, serverVersion, suspicious, projectId, user, 'VERSION_MISMATCH', db);
        }
        throw e;
      }
    }

    if (verdict === JUDGE_NOT_FOUND) {
      await d.changeIntent.update({ where: { id: intent.id }, data: { status: STATUS_REJECTED, errorCode: 'NOT_FOUND', message: '目标记录不存在' } });
      return { idempotencyKey: input.idempotencyKey, status: STATUS_REJECTED, reason: 'NOT_FOUND' };
    }

    // 其他（VERSION_CONFLICT / INVALID）→ 冲突
    return this.openConflict(intent.id, input, current, serverVersion, suspicious, projectId, user, 'VERSION_MISMATCH', db);
  }

  /**
   * 业务前置校验（P2）：归档锁。
   *
   * 口径（2026-10-18 单向归档）：合同归档后锁定 **合同本体 / 收领单 / 结算 / 总结算** 的写操作。
   * 命中 → 返回 conflictType 'ARCHIVED'（进冲突中心，由人裁决；不静默 APPLY）。
   * 只做「行挂在哪条合同」的判定（contractIdOf 纯函数）；归档状态查 contract.archivedAt。
   */
  private async preconditionConflict(input: IntentInput, current: any, projectId: string, db: any = null): Promise<string | null> {
    const d: any = db ?? this.prisma;
    // 新建（CREATE）时没有服务器当前行 → 用 payload 里的 contractId（若有）
    const candidate = current ?? (input.op === 'CREATE' ? input.payload : null);
    let contractId = contractIdOf(input.entityType, candidate);
    // SettlementItem 没有 contractId 字段 → 通过 settlement 反查
    if (!contractId && input.entityType === 'SettlementItem' && candidate?.settlementId) {
      const s = await d.settlement.findUnique({ where: { id: candidate.settlementId }, select: { contractId: true } }).catch(() => null);
      contractId = s?.contractId ?? null;
    }
    // payload 里改挂到另一条合同（如结算单换合同）→ 新合同也要查归档锁
    const nextContractId = input.op === 'UPDATE' && input.payload && typeof input.payload.contractId === 'string' && input.payload.contractId !== contractId
      ? input.payload.contractId
      : null;
    if (contractId && (await this.isContractArchived(contractId, d))) return 'ARCHIVED';
    if (nextContractId && (await this.isContractArchived(nextContractId, d))) return 'ARCHIVED';
    return null;
  }

  /** dependsOn 前置：按 ChangeIntent.id 查；兼容传 idempotencyKey（客户端只有幂等键时） */
  private async findDependency(ref: string, db: any = null): Promise<{ id: string; status: string } | null> {
    const d: any = db ?? this.prisma;
    const byId = await d.changeIntent.findUnique({ where: { id: ref }, select: { id: true, status: true } }).catch(() => null);
    if (byId) return byId;
    const byKey = await d.changeIntent.findUnique({ where: { idempotencyKey: ref }, select: { id: true, status: true } }).catch(() => null);
    return byKey;
  }

  private async isContractArchived(contractId: string, db: any = null): Promise<boolean> {
    // 同事务里必须用 tx client（ContractLockService 走共享连接池，事务内再取连接会挂起）
    if (db) {
      const c = await db.contract.findUnique({ where: { id: contractId }, select: { archivedAt: true } }).catch(() => null);
      return !!c?.archivedAt;
    }
    return this.contractLock.isArchived(contractId);
  }

  private async markApplied(intentId: string, resultVersion: number | null, _row: any, db: any = null) {
    const d: any = db ?? this.prisma;
    await d.changeIntent.update({ where: { id: intentId }, data: { status: STATUS_APPLIED, resultVersion } });
    return { id: intentId, status: STATUS_APPLIED, resultVersion };
  }

  /** 开冲突链：建 ConflictChain（OPEN）+ ConflictEntry（我方整行） */
  private async openConflict(
    intentId: string,
    input: IntentInput,
    current: any,
    serverVersion: number | null,
    suspicious: boolean,
    projectId: string,
    user: { userId: string; username?: string },
    conflictType: string = 'VERSION_MISMATCH',
    db: any = null,
  ) {
    const d: any = db ?? this.prisma;
    const intent = await d.changeIntent.findUnique({ where: { id: intentId } });
    const clientAt = intent!.clientAt;

    // 是否已有 OPEN 的链（冲突未解决时继续改）→ 挂下一轮
    let chain = await d.conflictChain.findFirst({ where: { projectId, entityType: input.entityType, entityId: input.entityId, status: 'OPEN' } });
    if (!chain) {
      chain = await d.conflictChain.create({
        data: {
          projectId,
          entityType: input.entityType,
          entityId: input.entityId,
          status: 'OPEN',
          conflictType,
          currentRound: 0,
          serverSnapshot: (current ?? {}) as any,
          serverVersion,
        },
      });
    }
    const entry = await d.conflictEntry.create({
      data: {
        chainId: chain.id,
        round: nextRound(chain.currentRound),
        intentId,
        mine: input.payload as any,
        mineUserId: user.userId,
        mineUsername: user.username ?? null,
        mineClientAt: clientAt,
        theirs: (current ?? null) as any,
      },
    });

    await d.conflictChain.update({ where: { id: chain.id }, data: { currentRound: entry.round } });
    await d.changeIntent.update({ where: { id: intentId }, data: { status: STATUS_CONFLICT, conflictId: chain.id } });

    return { id: intentId, status: STATUS_CONFLICT, conflictId: chain.id, round: entry.round };
  }

  /** 冲突列表（分页：`paginate` 上限，防全表扫） */
  async listConflicts(projectId: string, query: any = {}) {
    const { skip, take } = paginate(query);
    const where: any = { projectId };
    if (query.status) where.status = query.status;
    const [list, total] = await Promise.all([
      this.prisma.conflictChain.findMany({ where, skip, take, orderBy: { createdAt: 'desc' }, include: { entries: { orderBy: { round: 'asc' } } } }),
      this.prisma.conflictChain.count({ where }),
    ]);
    const enriched = await Promise.all(list.map(async (c: any) => ({ ...c, entries: await this.enrichEntriesClock(c.entries ?? []) })));
    return buildResult(enriched, total, query);
  }

  /**
   * 冲突中心：算默认推荐（客户端时钟更晚的一方）。
   *
   * P4 时钟校验串联：最后一轮 intent 若 `clockSuspicious`（偏差 > 5min / 同设备 clientAt 回退 /
   * 未校准）→ 强制人工（PICK_MANUAL=-1）；否则才按客户端时钟更晚的一方推荐。
   * 同时给每条 entry 挂上时钟信息（clockSuspicious / clockOffsetMs / clockSkewKnown）。
   */
  async getConflict(id: string, projectId: string) {
    const chain = await this.prisma.conflictChain.findFirst({ where: { id, projectId }, include: { entries: { orderBy: { round: 'asc' } } } });
    if (!chain) throw new NotFoundException('冲突不存在');
    const entries = await this.enrichEntriesClock(chain.entries as any[]);
    const last = entries[entries.length - 1];
    const serverAt = chain.updatedAt?.getTime?.() ?? 0;
    const pick = last
      ? effectiveDefaultPick(!!last.clockSuspicious, new Date(last.mineClientAt).getTime(), serverAt)
      : PICK_MANUAL;
    return { ...chain, entries, defaultPick: pick };
  }

  /** 给冲突轮的 entry 挂上 ChangeIntent 的时钟信息（P4）；intentId 缺失时时钟字段为 null。 */
  private async enrichEntriesClock(entries: any[]): Promise<any[]> {
    const ids = entries.map((e) => e.intentId).filter((x): x is string => !!x);
    if (ids.length === 0) return entries.map((e) => ({ ...e, clockSuspicious: null, clockOffsetMs: null, clockSkewKnown: null }));
    const intents = await this.prisma.changeIntent.findMany({
      where: { id: { in: ids } },
      select: { id: true, clockSuspicious: true, clockOffsetMs: true, clockSkewKnown: true },
    });
    const byId = new Map(intents.map((i: any) => [i.id, i]));
    return entries.map((e) => {
      const it = e.intentId ? byId.get(e.intentId) : null;
      return {
        ...e,
        clockSuspicious: it ? it.clockSuspicious : null,
        clockOffsetMs: it ? it.clockOffsetMs : null,
        clockSkewKnown: it ? it.clockSkewKnown : null,
      };
    });
  }

  /**
   * 解决冲突：
   * - TAKE_MINE → 用「最后一次」的我方整行写回（带 serverVersion 条件）
   * - TAKE_THEIRS → 丢弃我方修改（仅关闭链）
   */
  async resolveConflict(id: string, projectId: string, decision: 'TAKE_MINE' | 'TAKE_THEIRS', user: { userId: string; username?: string }) {
    const chain = await this.prisma.conflictChain.findFirst({ where: { id, projectId }, include: { entries: { orderBy: { round: 'asc' } } } });
    if (!chain) throw new NotFoundException('冲突不存在');
    if (chain.status !== 'OPEN') throw new BadRequestException('该冲突已解决');
    const last = chain.entries[chain.entries.length - 1];
    if (!last) throw new BadRequestException('冲突没有 entry');

    if (decision === 'TAKE_MINE') {
      const delegate = this.delegateOf(chain.entityType);
      if (!delegate) throw new BadRequestException('未知实体');
      // 用最后一次我方快照写回，条件 = 当前 serverVersion
      const updated = await delegate.update({
        where: { id: chain.entityId, ...(chain.serverVersion !== null ? { version: chain.serverVersion } : {}) },
        data: { ...(last.mine as any), version: { increment: 1 } },
      }).catch(async (e: any) => {
        if (e?.code === 'P2025') throw new BadRequestException('服务器版本已变化，请刷新后重试');
        throw e;
      });
      await this.prisma.conflictChain.update({ where: { id }, data: { status: 'RESOLVED', resolution: decision, resolvedBy: user.userId, resolvedAt: new Date() } });
      return { id, status: 'RESOLVED', resolution: decision, version: updated?.version ?? null };
    }

    await this.prisma.conflictChain.update({ where: { id }, data: { status: 'RESOLVED', resolution: decision, resolvedBy: user.userId, resolvedAt: new Date() } });
    return { id, status: 'RESOLVED', resolution: decision };
  }

  /**
   * 服务器时间（客户端时钟校准用，P4）。
   *
   * - `serverNow`: 毫秒时间戳（客户端据此算 clockOffset = serverNow − localNow）；
   * - `serverIso`: ISO 串（人看的）；
   * - `timeZone`: 服务器时区（IANA，默认 Asia/Shanghai）。
   */
  serverTime() {
    const now = Date.now();
    return { serverNow: now, serverIso: new Date(now).toISOString(), timeZone: process.env.TZ || 'Asia/Shanghai' };
  }
}
