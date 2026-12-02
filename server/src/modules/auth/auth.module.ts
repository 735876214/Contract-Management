import { Module } from '@nestjs/common';
import { ConfigModule, ConfigService } from '@nestjs/config';
import { JwtModule, JwtSignOptions } from '@nestjs/jwt';
import { PassportModule } from '@nestjs/passport';
import { AuthService } from './auth.service';
import { AuthController } from './auth.controller';
import { JwtStrategy } from './jwt.strategy';
import { LoginThrottle } from './login-throttle';
import { LoginGate } from './login-gate';
import { JwtAuthGuard } from './guards/jwt-auth.guard';
import { PermissionsGuard } from './guards/permissions.guard';
import { assertJwtSecret } from './jwt-secret';

@Module({
  imports: [
    PassportModule,
    /**
     * 用 registerAsync + ConfigService 而不是顶层 `process.env.X`：
     * 模块装饰器参数在**导入期**求值，此时 ConfigModule 还没加载 `.env`，
     * 于是签发用的是兜底密钥、而 JwtStrategy 在构造期读到了真密钥 → 签出来的 token 一律校验失败
     * （表现为「本地 .env 跑后端，登录成功但所有接口 1401」）。工厂在依赖注入期执行，顺序正确。
     */
    JwtModule.registerAsync({
      imports: [ConfigModule],
      inject: [ConfigService],
      useFactory: (cfg: ConfigService) => ({
        // 签发密钥与校验密钥**同一份强校验**：缺省/占位即 throw（不再回退源码可见常量），见 jwt-secret.ts
        secret: assertJwtSecret(cfg.get<string>('JWT_SECRET')),
        // @nestjs/jwt 12 起 expiresIn 收窄为 ms 的 StringValue 字面量类型（如 '7d'/'1h'）；
        // 配置值来源是运行时字符串，这里按 JwtSignOptions 的类型收敛（运行时语义不变）。
        signOptions: {
          expiresIn: (cfg.get<string>('JWT_EXPIRES_IN') || '7d') as JwtSignOptions['expiresIn'],
        },
      }),
    }),
  ],
  controllers: [AuthController],
  providers: [AuthService, JwtStrategy, JwtAuthGuard, PermissionsGuard, LoginThrottle, LoginGate],
  exports: [AuthService, JwtAuthGuard, PermissionsGuard, LoginThrottle, LoginGate],
})
export class AuthModule {}
