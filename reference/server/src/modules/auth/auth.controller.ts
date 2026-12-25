import { Body, Controller, Get, Post, Req, Res, UseGuards } from '@nestjs/common';
import { IsNotEmpty, IsString, MinLength } from 'class-validator';
import { Response } from 'express';
import { AuthService } from './auth.service';
import { Public } from '../../common/decorators/public.decorator';
import { CurrentUser, ClientIp, JwtUser } from '../../common/decorators/user.decorator';
import { JwtAuthGuard } from './guards/jwt-auth.guard';
import { decideCookieSecure } from '../../common/cookie-secure';

class LoginDto {
  @IsString()
  @IsNotEmpty({ message: '用户名不能为空' })
  // 由全局 ValidationPipe 填充，构造器里没有赋默认值
  username!: string;

  @IsString()
  @IsNotEmpty({ message: '密码不能为空' })
  // 由全局 ValidationPipe 填充，构造器里没有赋默认值
  password!: string;
}

class ChangePwdDto {
  @IsString()
  @IsNotEmpty({ message: '旧密码不能为空' })
  // 由全局 ValidationPipe 填充，构造器里没有赋默认值
  oldPassword!: string;

  @IsString()
  @MinLength(8, { message: '新密码长度不能少于 8 位（且需同时包含字母和数字）' })
  // 由全局 ValidationPipe 填充，构造器里没有赋默认值
  newPassword!: string;
}

@Controller('auth')
export class AuthController {
  constructor(private authService: AuthService) {}

  // @body: typed=inline
  @Public()
  @Post('login')
  async login(@Body() body: LoginDto, @ClientIp() ip: string, @Res({ passthrough: true }) res: Response) {
    const ua = (res.req as any)?.headers?.['user-agent'] || '';
    const result = await this.authService.login(body.username, body.password, ip, ua);
    // 文件/下载链接无法带 Authorization 头：登录时同步下发 httpOnly Cookie（仅 GET 接受）
    setFileCookie(res, result.token);
    return result;
  }

  /**
   * 为“已有本地 token 的会话”补发文件 Cookie（前端启动时调用一次）。
   * 只接受 Authorization: Bearer，不读取 URL query token（避免 JWT 落在日志/历史里）。
   */
  @UseGuards(JwtAuthGuard)
  @Get('file-session')
  fileSession(@Req() req: any, @Res({ passthrough: true }) res: Response) {
    const auth = String(req?.headers?.authorization || '');
    const token = auth.startsWith('Bearer ') ? auth.slice(7) : '';
    if (token) setFileCookie(res, token);
    return { ok: !!token };
  }

  @UseGuards(JwtAuthGuard)
  @Get('profile')
  async profile(@CurrentUser() user: JwtUser) {
    return this.authService.profile(user.userId, user.isSuperAdmin);
  }

  @UseGuards(JwtAuthGuard)
  @Post('logout')
  logout(@Res({ passthrough: true }) res: Response) {
    // 同步清掉文件 Cookie：否则浏览器端 localStorage 已清但 Cookie 还带着旧 token，
    // 「登录已失效 → 重登」后若新 token 未及时覆盖，GET 请求可能带旧 Cookie 互串。
    res.clearCookie('cms_token', { path: '/' });
    return true;
  }

  // @body: typed=inline
  @UseGuards(JwtAuthGuard)
  @Post('password')
  async changePassword(@CurrentUser() user: JwtUser, @Body() body: ChangePwdDto) {
    return this.authService.changePassword(user.userId, body.oldPassword, body.newPassword);
  }
}

/**
 * 文件读取 Cookie（httpOnly）：`/api/files/**` 与 GET 下载链接无法携带 Authorization 头，
 * 由浏览器自动带上该 Cookie。**JwtStrategy 只对 GET 请求接受它**，POST/PUT/DELETE 仍必须 Bearer，
 * 避免引入 CSRF 面。HTTPS 请求自动加 Secure。
 */
function setFileCookie(res: Response, token: string): void {
  const req: any = res.req;
  /**
   * Secure 判定走 `common/cookie-secure.ts` 的纯函数（2026-12-20 · 离线同步 P6）：
   * 原先是 `NODE_ENV=production` 就**无条件** Secure —— 但默认单容器部署是**明文 HTTP**
   * （nginx 只 listen 8080），浏览器会直接丢掉 Secure Cookie → `/api/files/**`、
   * `window.open` 导出的 GET 下载全部 401，症状像「登录失效」。
   * 现在默认 auto：按本次请求协议（trust proxy=1 已采信 nginx 的 X-Forwarded-Proto）。
   * 显式覆盖：`CMS_COOKIE_SECURE=true|false|auto`（true 用于反代终止 TLS 但不传 XFP 的部署）。
   * ⚠️ 有效期仍是 7 天：下载链接需长期可用是既定业务，不在本次加固范围内。
   */
  const secure = decideCookieSecure(
    { reqSecure: !!req?.secure, xForwardedProto: req?.headers?.['x-forwarded-proto'] },
    process.env.CMS_COOKIE_SECURE,
  );
  res.cookie('cms_token', token, {
    httpOnly: true,
    sameSite: 'lax',
    secure,
    path: '/',
    maxAge: 7 * 24 * 60 * 60 * 1000,
  });
}
