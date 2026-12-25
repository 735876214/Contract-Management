import { Injectable } from '@nestjs/common';
import { PassportStrategy } from '@nestjs/passport';
import { ExtractJwt, Strategy } from 'passport-jwt';
import { PrismaClient } from '@prisma/client';
import { AuthService } from './auth.service';
import { assertJwtSecret } from './jwt-secret';

@Injectable()
export class JwtStrategy extends PassportStrategy(Strategy) {
  constructor(private prisma: PrismaClient, private authService: AuthService) {
    // fail-fast（2026-10-18 审计；2026-11-30 收敛到 assertJwtSecret）：缺省/占位/源码可见常量一律拒绝，
    // 与 auth.module 的签发侧共用同一校验，杜绝"签发用兜底常量、校验用真密钥"的分叉。
    const secret = assertJwtSecret(process.env.JWT_SECRET);
    super({
      // 支持 Bearer 头；文件/下载等 GET 请求额外接受 httpOnly Cookie（由 /auth/login 与
      // /auth/file-session 下发）。**不再接受 URL ?token=**：JWT 会落在访问日志/浏览器历史里。
      jwtFromRequest: ExtractJwt.fromExtractors([
        ExtractJwt.fromAuthHeaderAsBearerToken(),
        (req: any) => {
          if (req?.method !== 'GET') return null;
          const raw = String(req?.headers?.cookie || '');
          const m = raw.match(/(?:^|;\s*)cms_token=([^;]+)/);
          return m ? decodeURIComponent(m[1]) : null;
        },
      ]),
      ignoreExpiration: false,
      secretOrKey: secret,
    });
  }

  async validate(payload: any) {
    const user = await this.prisma.user.findUnique({ where: { id: payload.sub } });
    if (!user || user.status !== 1) return null;
    /**
     * 令牌版本校验（2026-11-23）：改密 / 重置密码 / 停用会把 `User.tokenVersion` +1，
     * 旧 token 里的 `tv` 对不上就当场失效——不必等 7 天有效期。
     * 存量 token（本字段上线前签发）没有 `tv`，按 0 处理：迁移后 `tokenVersion` 默认也是 0，
     * 因此**上线不会把所有人踢下线**。
     */
    if (Number(payload?.tv ?? 0) !== Number(user.tokenVersion ?? 0)) return null;
    const permissions = await this.authService.getPermissions(user.id, user.isSuperAdmin);
    return {
      userId: user.id,
      username: user.username,
      realName: user.realName,
      isSuperAdmin: user.isSuperAdmin,
      permissions,
    };
  }
}
