import { BadRequestException, Injectable } from '@nestjs/common';
import * as bcrypt from '@node-rs/bcrypt';
import { PrismaClient } from '@prisma/client';

import { paginate, buildResult } from '../../common/utils/helpers';
import { pickFields } from '../../common/pick-fields';
import { SysParamService } from '../../common/services/sys-param.service';
import { dateRange, keywordWhere } from '../../common/utils/list-where';
import { SECRET_PARAM_KEYS } from '../../common/utils/public-params';
import { checkPasswordStrength } from '../../common/utils/password-policy';

/**
 * 用户主表可写字段白名单（password 单独处理，roleIds 走关联表）。
 *
 * **`isSuperAdmin` 不在白名单里**（第 21 轮审计 P0）：超管在
 * `assertPermission()` / `PermissionsGuard` / `ProjectAccessService` 里**直接短路放行**，
 * 等于「全部权限 + 全部项目」。而它原来是可写字段——任何拿到 `system:user` 编辑权的人
 * 只要 `PUT /system/users/<自己的 id>` 带 `{ isSuperAdmin: true }`，一次请求就把自己提成超管
 * （新用户接口同理）。这条路径不是业务能力：前端根本没有这个开关，
 * 超管身份由种子/运维在库里指定，接口一律不接受该字段（传了会被 `pickFields` 丢弃）。
 */
const USER_WRITABLE_FIELDS = ['username', 'realName', 'phone', 'email', 'status'];

/** 角色主表可写字段（permissionIds 走关联表，单独处理） */
const ROLE_WRITABLE_FIELDS = ['code', 'name', 'remark', 'status'];

/** 出参统一剥掉 bcrypt 哈希：新增/修改/重置密码都不许把 `password` 回给前端 */
function stripPassword<T extends Record<string, any> | null | undefined>(row: T): T {
  if (!row) return row;
  const { password: _password, ...rest } = row as any;
  return rest as T;
}

@Injectable()
export class SystemService {
  constructor(private prisma: PrismaClient, private sysParam: SysParamService) {}

  // ---------------- 用户 ----------------
  async users(query: any = {}) {
    const { skip, take } = paginate(query);
    const where: any = {};
    const kw = keywordWhere(['username', 'realName'], query.keyword);
    if (kw) where.OR = kw.OR;
    if (query.status !== undefined && query.status !== '') where.status = Number(query.status);
    const [list, total] = await Promise.all([
      this.prisma.user.findMany({
        where, skip, take, orderBy: [{ createdAt: 'desc' }, { id: 'desc' }],
        include: { roles: { include: { role: true } } },
      }),
      this.prisma.user.count({ where }),
    ]);
    return buildResult(list.map(({ _password, ...u }: any) => u), total, query);
  }

  async createUser(data: any) {
    // 用户名是登录凭据的唯一键：空值会让 findUnique 抛 Prisma 校验错误变成 500，
    // 统一 trim 后必填校验，别把「表单没填」当服务器故障回给前端。
    const username = String(data?.username ?? '').trim();
    if (!username) throw new BadRequestException('用户名不能为空');
    data = { ...data, username };
    const exist = await this.prisma.user.findUnique({ where: { username: data.username } });
    if (exist) throw new BadRequestException('用户名已存在');
    // 显式给了口令就必须过强度口径；没给仍落到默认口令（管理台「密码」是必填项，这条只兜内部调用）
    if (data.password) {
      const weak = checkPasswordStrength(data.password);
      if (weak) throw new BadRequestException(weak);
    }
    const password = await bcrypt.hash(data.password || '123456', { cost: 10 });
    const { roleIds, ...rest } = data;
    const created = await this.prisma.user.create({
      data: {
        ...pickFields(rest, USER_WRITABLE_FIELDS, { label: '用户' }),
        password,
        roles: roleIds?.length ? { create: roleIds.map((roleId: string) => ({ role: { connect: { id: roleId } } })) } : undefined,
      },
    });
    return stripPassword(created);
  }

  /**
   * 改用户：主表与角色关联必须同事务。
   * 原实现先 `userRole.deleteMany` → `createMany` → `user.update`，三步各自提交：
   * 用户名撞车（P2002）时 update 失败，而角色关联已经删掉 → 该用户下次登录无任何权限，
   * 且接口只回 500，管理员看不出「权限被清了」。
   */
  async updateUser(id: string, data: any) {
    const { roleIds, password, ...rest } = data;
    const payload = pickFields(rest, USER_WRITABLE_FIELDS, { label: '用户' });
    if (payload.username !== undefined) {
      payload.username = String(payload.username ?? '').trim();
      if (!payload.username) throw new BadRequestException('用户名不能为空');
    }
    if (payload.username) {
      const dup = await this.prisma.user.findFirst({ where: { username: payload.username, id: { not: id } } });
      if (dup) throw new BadRequestException('用户名已存在');
    }
    if (password) {
      const weak = checkPasswordStrength(password);
      if (weak) throw new BadRequestException(weak);
    }
    const hashed = password ? await bcrypt.hash(password, { cost: 10 }) : undefined;
    /**
     * 停用 / 改密都要失效旧令牌（2026-11-23）：`status` 变化会被 `JwtStrategy` 的
     * `status !== 1` 挡住，但「改密」挡不住——旧 token 还能用满 7 天。
     * 这里按"能不能改变凭据有效性"统一 +1：给了新口令，或这次把账号停用。
     */
    const revokeTokens = Boolean(hashed) || Number(payload.status) === 0;
    const updated = await this.prisma.$transaction(async (tx) => {
      if (roleIds) {
        await tx.userRole.deleteMany({ where: { userId: id } });
        if (roleIds.length) {
          await tx.userRole.createMany({ data: roleIds.map((roleId: string) => ({ userId: id, roleId })) });
        }
      }
      return tx.user.update({
        where: { id },
        data: {
          ...(hashed ? { ...payload, password: hashed } : payload),
          ...(revokeTokens ? { tokenVersion: { increment: 1 } } : {}),
        },
      });
    });
    return stripPassword(updated);
  }

  async removeUser(id: string) {
    await this.prisma.user.delete({ where: { id } });
    return true;
  }

  async resetPassword(id: string, password: string) {
    const weak = checkPasswordStrength(password);
    if (weak) throw new BadRequestException(weak);
    // 重置密码 = 管理员认为原口令已不可信：一并失效该用户的所有活跃会话
    const updated = await this.prisma.user.update({
      where: { id },
      data: { password: await bcrypt.hash(password, { cost: 10 }), tokenVersion: { increment: 1 } },
    });
    return stripPassword(updated);
  }

  // ---------------- 角色 ----------------
  async roles() {
    // @no-limit: 角色表全量（量级=权限体系里的角色数），前端整表渲染
    return this.prisma.role.findMany({ include: { permissions: { include: { permission: true } } }, orderBy: [{ createdAt: 'desc' }, { id: 'desc' }] });
  }

  async createRole(data: any) {
    /**
     * 前端提交的是 `{ code, name, remark, permissionIds }`。
     * 原来把整个 body 直接交给 `role.create({ data })`：`permissionIds` 不是 Role 的列，
     * Prisma 抛 Unknown argument → **新增角色恒 500**；即使不报错，勾选的权限也不会落库。
     */
    const { permissionIds, ...rest } = data || {};
    const payload = pickFields(rest, ROLE_WRITABLE_FIELDS, { label: '角色' });
    return this.prisma.$transaction(async (tx) => {
      const role = await tx.role.create({ data: payload });
      if (Array.isArray(permissionIds) && permissionIds.length) {
        await tx.rolePermission.createMany({
          data: permissionIds.map((permissionId: string) => ({ roleId: role.id, permissionId })),
        });
      }
      return role;
    });
  }

  /** 改角色：权限关联与主表同事务（理由同 `updateUser`，失败时不能留下「权限被清空」的角色） */
  async updateRole(id: string, data: any) {
    const { permissionIds, ...rest } = data || {};
    const payload = pickFields(rest, ROLE_WRITABLE_FIELDS, { label: '角色' });
    return this.prisma.$transaction(async (tx) => {
      if (permissionIds !== undefined) {
        await tx.rolePermission.deleteMany({ where: { roleId: id } });
        if (Array.isArray(permissionIds) && permissionIds.length) {
          await tx.rolePermission.createMany({ data: permissionIds.map((permissionId: string) => ({ roleId: id, permissionId })) });
        }
      }
      return tx.role.update({ where: { id }, data: payload });
    });
  }

  async removeRole(id: string) {
    const role = await this.prisma.role.findUnique({ where: { id } });
    if (role?.code === 'SUPER_ADMIN') throw new BadRequestException('超级管理员角色不可删除');
    await this.prisma.role.delete({ where: { id } });
    return true;
  }

  async permissions() {
    // @no-limit: 权限码表（代码级常量集，百级）
    const list = await this.prisma.permission.findMany({ orderBy: [{ module: 'asc' }, { code: 'asc' }] });
    const grouped: Record<string, any[]> = {};
    list.forEach((p: any) => (grouped[p.module] = [...(grouped[p.module] || []), p]));
    return Object.entries(grouped).map(([module, items]) => ({ module, items }));
  }

  // ---------------- 系统参数 ----------------
  /**
   * 敏感参数：**只由「系统管理 → AI 信息登记」页面维护**，通用参数接口既不返回也不接受。
   *
   * 2026-10-20 审计 P2：`ai.apiKey` 存在 SysParam 里，通用参数页会把它明文铺在表格中，
   * 与「密钥只写不读」的口径冲突；而且页面「保存全部」会把别的页面刚改的键覆盖回去。
   * 这里直接不透出，避免任何读取路径（含导出、日志）带出明文。
   */
  private readonly secretParamKeys = SECRET_PARAM_KEYS;

  async params() {
    // @no-limit: 系统参数表（全局配置，几十行）
    const rows = await this.prisma.sysParam.findMany({ orderBy: { key: 'asc' } });
    return rows.filter((r) => !this.secretParamKeys.has(r.key));
  }

  async saveParams(items: { key: string; value?: string }[]) {
    for (const item of items) {
      // 敏感键不从这里写：否则「读不到值 → 提交空串 → 把密钥清掉」是必然结果
      if (this.secretParamKeys.has(item.key)) continue;
      await this.sysParam.set(item.key, item.value ?? '');
    }
    await this.sysParam.refresh();
    return this.params();
  }

  // ---------------- 日志 ----------------
  async operationLogs(query: any = {}) {
    const { skip, take } = paginate(query);
    const where: any = {};
    if (query.userId) where.userId = query.userId;
    if (query.module) where.module = query.module;
    if (query.action) where.action = query.action;
    if (query.result) where.result = query.result;
    if (query.bizType) where.bizType = query.bizType;
    if (query.projectId) where.projectId = query.projectId;
    /**
     * 「来源」筛选（2026-11-24 MCP 审计）：`actor=mcp` 只看外部 AI 工具发起的，`actor=human` 只看人工。
     * 用 `actorTool` 是否为空来判——这也是该列存在的唯一目的，别再让 bizType 兼职。
     */
    if (query.actor === 'mcp') where.actorTool = { not: null };
    else if (query.actor === 'human') where.actorTool = null;
    if (query.actorTool) where.actorTool = query.actorTool;
    const kw = keywordWhere(['username', 'action', 'url', 'bizId'], query.keyword);
    if (kw) where.OR = kw.OR;
    const range = dateRange(query.startDate, query.endDate);
    if (range) where.createdAt = range;
    const [list, total] = await Promise.all([
      this.prisma.operationLog.findMany({ where, skip, take, orderBy: [{ createdAt: 'desc' }, { id: 'desc' }] }),
      this.prisma.operationLog.count({ where }),
    ]);
    return buildResult(list, total, query);
  }

  async loginLogs(query: any = {}) {
    const { skip, take } = paginate(query);
    const where: any = {};
    if (query.keyword) where.username = { contains: query.keyword };
    const [list, total] = await Promise.all([
      this.prisma.loginLog.findMany({ where, skip, take, orderBy: [{ createdAt: 'desc' }, { id: 'desc' }] }),
      this.prisma.loginLog.count({ where }),
    ]);
    return buildResult(list, total, query);
  }
}
