import { Injectable, UnauthorizedException, ForbiddenException, NotFoundException, BadRequestException } from '@nestjs/common';
import { JwtService } from '@nestjs/jwt';
import { PrismaClient } from '@prisma/client';
import * as bcrypt from '@node-rs/bcrypt';
import { LogService } from '../../common/services/log.service';
import { SysParamService } from '../../common/services/sys-param.service';
import { ProjectAccessService } from '../../common/services/project-access.service';
import { pickPublicParams } from '../../common/utils/public-params';
import { checkPasswordStrength } from '../../common/utils/password-policy';
import { LoginThrottle } from './login-throttle';
import { LoginGate } from './login-gate';
/**
 * User 表归 system 模块：登录记最后登录时间、改密码写哈希都走 system 的写入原语。
 *
 * 用**动态 import**：system 的控制器要引 `auth/guards/*`（横切基础设施），静态互引会让
 * 模块级依赖图成环（`scripts/check-module-boundaries.mjs` 的 SCC 检查）。动态 import 是运行期
 * 加载，Node 会缓存模块实例，只在首次多一个 Promise。
 */
const systemWrites = () => import('../system');

@Injectable()
export class AuthService {
  constructor(
    private prisma: PrismaClient,
    private jwt: JwtService,
    private logService: LogService,
    private sysParam: SysParamService,
    private projectAccess: ProjectAccessService,
    private throttle: LoginThrottle,
    private loginGate: LoginGate,
  ) {}

  async validateUser(username: string, password: string) {
    const user = await this.prisma.user.findUnique({ where: { username } });
    if (!user) throw new UnauthorizedException('用户名或密码错误');
    /**
     * ⚠️ 先比密码、再看停用状态（2026-11-23）：原来先判 `status !== 1` 报「账号已停用」，
     * 等于**不给密码就能确认这个用户名存在**（账号枚举）。现在密码不对一律是
     * 「用户名或密码错误」，只有真正知道口令的人才会看到停用提示。
     */
    const ok = await this.loginGate.run(() => bcrypt.compare(password, user.password));
    if (!ok) throw new UnauthorizedException('用户名或密码错误');
    if (user.status !== 1) throw new UnauthorizedException('账号已停用');
    return user;
  }

  async login(username: string, password: string, ip: string, userAgent: string) {
    // 撞库防护：同一「用户名 + IP」15 分钟内输错 5 次即临时锁定（见 LoginThrottle）。
    // 放在查库之前，被锁时连 bcrypt 都不做——既挡住爆破，也不给对手用 bcrypt 拖垮 CPU。
    const throttleKey = this.throttle.keyOf(username, ip);
    await this.throttle.assertNotThrottled(throttleKey);
    let user: any;
    try {
      user = await this.validateUser(username, password);
    } catch (e) {
      await this.throttle.fail(throttleKey);
      // 失败也要留痕：只记成功路径时，撞库/暴力破解在本系统没有任何审计记录，
      // 登录日志页的「失败」标签成了死代码。用户名记输入值（不存在也照记），不记密码。
      await this.logService.login({ username, ip, userAgent, result: 'FAIL' });
      // 刚好被锁上时把「还要等几分钟」告诉他，比继续报「用户名或密码错误」有用
      await this.throttle.assertNotThrottled(throttleKey);
      throw e;
    }
    // 成功即清零：正常用户输错一两次，不该在之后 15 分钟里被上一次的失败拖累
    await this.throttle.reset(throttleKey);
    const permissions = await this.getPermissions(user.id, user.isSuperAdmin);
    const projects = await this.getProjects(user.id, user.isSuperAdmin);

    // User 表归 system 模块：写最后登录时间走它的原语，不直接写表
    await (await systemWrites()).touchUserLastLogin(this.prisma, user.id);
    await this.logService.login({ userId: user.id, username: user.username, ip, userAgent, result: 'SUCCESS' });

    // `tv` = 令牌版本：改密 / 重置 / 停用会 +1，旧 token 立即失效（见 jwt.strategy 与 user-writes）
    const payload = { sub: user.id, username: user.username, tv: user.tokenVersion };
    return {
      token: this.jwt.sign(payload),
      user: {
        id: user.id,
        username: user.username,
        realName: user.realName,
        isSuperAdmin: user.isSuperAdmin,
        permissions,
      },
      projects,
    };
  }

  async getPermissions(userId: string, isSuperAdmin: boolean): Promise<string[]> {
    if (isSuperAdmin) {
      // @no-limit: 权限码表是代码级常量集（百级）
      const all = await this.prisma.permission.findMany();
      return all.map((p) => p.code);
    }
    // @no-limit: 按 userId 过滤的用户角色（每人个位数）
    const roles = await this.prisma.userRole.findMany({
      where: { userId },
      include: { role: { include: { permissions: { include: { permission: true } } } } },
    });
    const set = new Set<string>();
    roles.forEach((r: any) => r.role?.permissions?.forEach((rp: any) => set.add(rp.permission.code)));
    return Array.from(set);
  }

  async getProjects(userId: string, isSuperAdmin: boolean) {
    const multiEnabled = (await this.sysParam.get('multi.project.enabled', 'true')) === 'true';
    if (isSuperAdmin) {
      // @no-limit: 超管可见的项目列表（项目数量级=十级）
      const list = await this.prisma.project.findMany({ orderBy: { createdAt: 'asc' } });
      return list.map((p) => ({ ...p, roleCode: 'ADMIN' }));
    }
    // @no-limit: 按 userId 过滤的项目成员（每人个位数）
    const members = await this.prisma.projectMember.findMany({
      where: { userId },
      include: { project: true },
      orderBy: { createdAt: 'asc' },
    });
    let list = members.map((m: any) => ({ ...m.project, roleCode: m.roleCode }));
    if (!multiEnabled) list = list.slice(0, 1);
    return list;
  }

  /** 校验当前用户是否可以访问项目（实现在 ProjectAccessService，guard 与这里共用同一口径） */
  async assertProjectAccess(userId: string, projectId: string, isSuperAdmin: boolean) {
    return this.projectAccess.assertAccess(userId, projectId, isSuperAdmin);
  }

  async profile(userId: string, isSuperAdmin: boolean) {
    const user = await this.prisma.user.findUnique({
      where: { id: userId },
      include: { roles: { include: { role: true } } },
    });
    if (!user) throw new UnauthorizedException('用户不存在');
    const { password: _password, ...rest } = user as any;
    return {
      ...rest,
      permissions: await this.getPermissions(user.id, isSuperAdmin),
      projects: await this.getProjects(user.id, isSuperAdmin),
      // ⚠️ 不能直接回 `getAll()`：它含 `ai.apiKey`（产品口径「密钥只写不读」），
      // 这条读取路径曾把上游密钥发给任意登录用户（第 24 轮审计）。
      params: pickPublicParams(await this.sysParam.getAll()),
    };
  }

  async changePassword(userId: string, oldPassword: string, newPassword: string) {
    // 改密同样限次：否则「已登录但想提权」的人可以拿它当旧密码爆破口
    const pwdKey = `pwd:${userId}`;
    await this.throttle.assertNotThrottled(pwdKey);
    const user = await this.prisma.user.findUnique({ where: { id: userId } });
    if (!user) throw new NotFoundException('用户不存在');
    const ok = await bcrypt.compare(oldPassword, user.password);
    if (!ok) {
      await this.throttle.fail(pwdKey);
      throw new ForbiddenException('原密码不正确');
    }
    const weak = checkPasswordStrength(newPassword);
    if (weak) throw new BadRequestException(weak);
    await this.throttle.reset(pwdKey);
    // 写哈希的同时把 tokenVersion +1：旧 token（含别处登录的会话）立即失效
    await (await systemWrites()).setUserPasswordHash(this.prisma, userId, await bcrypt.hash(newPassword, { cost: 10 }));
    return true;
  }
}
