import { Logger, ValidationPipe } from '@nestjs/common';
import { NestFactory } from '@nestjs/core';
import { NestExpressApplication } from '@nestjs/platform-express';
import { AppModule } from './app.module';
import { ResponseInterceptor } from './common/interceptors/response.interceptor';
import { OperationLogInterceptor } from './common/interceptors/operation-log.interceptor';
import { AllExceptionsFilter } from './common/filters/all-exceptions.filter';
import { LogService } from './common/services/log.service';
import { PrismaClient } from '@prisma/client';
import { StorageService } from './common/services/storage.service';
import { requestContext } from './common/services/request-context';
import { buildCorsOptions, parseCorsOrigins, describeCorsPolicy } from './common/cors';
import { describeCookieSecurePolicy, parseCookieSecureMode } from './common/cookie-secure';
import { randomUUID } from 'node:crypto';
import { runStartupSeed } from './seed';
import { secretsKeyConfigured } from './common/crypto/secret-box';
import { startWithCluster } from './cluster';

async function bootstrap() {
  const app = await NestFactory.create<NestExpressApplication>(AppModule);

  // 去掉 Express 默认的 `X-Powered-By: Express` 响应头（2026-12-12 安全审计：低危信息泄露，
  // 暴露后端框架便于攻击者针对性找漏洞）。nginx 侧另有 `proxy_hide_header X-Powered-By` 兜底，
  // 但直连后端（如内部调试、绕过 nginx 的场景）也要在这里堵死，双保险。
  app.disable('x-powered-by');

  /**
   * 反代后的真实客户端 IP（2026-12-16 审计）：不设 trust proxy 时 Express 的 `req.ip`
   * 永远是 socket 对端地址——单容器里 nginx 连 127.0.0.1:3000 → 全站 `req.ip` 恒为
   * `::ffff:127.0.0.1`。后果：LoginThrottle 的「用户名|IP」key 的 IP 段退化成常量
   * （同用户名共享 5 次失败额度，任何人错试 5 次就能锁住任意账号 15 分钟；
   * 共用出口的同事也互相连坐），LoginLog.ip 全是 127.0.0.1 无法溯源。
   * 设 trust proxy = 1（信任紧邻的一跳）：nginx 的 `$proxy_add_x_forwarded_for` 把自己
   * 看到的 `$remote_addr` 追加在 XFF 末尾，Express 取最右一格未受信地址 = 真实客户端 IP。
   * 注：只信 1 跳，客户端自带的 XFF 前缀不会被当成来源 IP（防伪造）。
   */
  app.set('trust proxy', 1);

  // 请求上下文（项目 id）→ AsyncLocalStorage：service 里按 id 取行的查询靠它补
  // `projectId` 过滤，堵住「守卫只管"能不能进这个项目"、不管这条数据属不属于它」的跨项目 IDOR。
  // 必须在路由之前注册；只认 header 与 query（multipart 的 body 在守卫阶段还读不到）。
  app.use((req: any, res: any, next: any) => {
    const raw = req?.headers?.['x-project-id'] ?? req?.query?.projectId;
    const projectId = Array.isArray(raw) ? String(raw[0] ?? '').trim() : String(raw ?? '').trim();
    /**
     * 链路 id（2026-11-24）：上游（nginx / 网关）给了就沿用，否则生成一个短 uuid。
     * 必须在 `next()` **之前**写响应头——否则异常分支先返回，头就丢了（恰恰是最需要它的场景）。
     */
    const incoming = String(req?.headers?.['x-request-id'] ?? '').trim();
    const requestId = incoming && incoming.length <= 64 ? incoming : randomUUID().slice(0, 8);
    res?.setHeader?.('x-request-id', requestId);
    requestContext.run({ projectId: projectId || undefined, requestId }, () => next());
  });

  // 优雅关闭：容器 stop / 滚动更新时触发 onModuleDestroy → PrismaService.$disconnect()，
  // 否则连接只能等 PostgreSQL 侧超时回收（2026-11-21 P0-3）。
  app.enableShutdownHooks();

  // CORS：默认**同源部署**（单容器 nginx 反代 /api、vite 代理），不向浏览器回 CORS 头；
  // 跨源托管前端时用 CORS_ORIGINS 白名单显式列出（口径见 common/cors.ts）。
  // 原来写的是 origin: true + credentials: true —— 任意来源都回显，只靠 SameSite=Lax 兜底。
  const corsAllowed = parseCorsOrigins(process.env.CORS_ORIGINS);
  app.enableCors(buildCorsOptions({ CORS_ORIGINS: process.env.CORS_ORIGINS }));
  app.setGlobalPrefix('api');
  // 授权委托书等需要返回「打印就绪 HTML」的接口，跳过统一 JSON 包装，
  // 否则前端拿到的会是 {code,data,message} 而非可直接 write 的文档
  app.useGlobalPipes(new ValidationPipe({ whitelist: true, transform: true }));
  app.useGlobalInterceptors(
    new ResponseInterceptor((ctx) => {
      const req = ctx.switchToHttp().getRequest();
      return req.headers['x-raw-response'] === '1';
    }),
    // 需求 2.6：全部写操作（增删改、导入）自动留痕
    new OperationLogInterceptor(app.get(PrismaClient), app.get(LogService)),
  );
  app.useGlobalFilters(new AllExceptionsFilter());

  // 本地存储根目录的创建仍走 StorageService；读取不再用 useStaticAssets（那是公开的），
  // 改由 FileServeController（JwtAuthGuard）代理 /api/files/**，URL 形态保持不变。
  // STORAGE_DRIVER=minio 时 provider 换成 MinioStorageService（其 ensureRoot 是 async 的桶探活，
  // 失败只告警不阻断启动）→ 统一用 Promise.resolve 兼容两种实现。
  await Promise.resolve(app.get(StorageService).ensureRoot());

  const port = process.env.PORT || 3000;
  await app.listen(port);
  new Logger('Bootstrap').log(`CMS server running on http://localhost:${port}/api`);
  /**
   * 启动期安全提示（2026-12-12 安全审计第 13 项）：生产环境未配置 PARAM_SECRET_KEY 时，AI 等
   * 密钥类系统参数会以**明文**落库（secret-box 的宽松降级是**有意的产品决策**——会破坏老部署升级，
   * 故此处**只告警、不 fail-fast、不抛错**）。建议用 openssl rand -base64 32 生成后配置。
   */
  if ((process.env.NODE_ENV || '').toLowerCase() === 'production' && !secretsKeyConfigured()) {
    new Logger('Bootstrap').warn(
      '生产环境未配置 PARAM_SECRET_KEY：AI 等密钥类系统参数将以明文落库。' +
        '建议用 `openssl rand -base64 32` 生成后配置该环境变量（仅告警，不阻止启动）。',
    );
  }
  // 启动即声明 CORS 口径：配成 * 是本地调试才该有的样子，生产上必须能一眼看出来
  const corsPolicy = describeCorsPolicy(corsAllowed);
  if (corsAllowed.includes('*')) new Logger('Bootstrap').warn(corsPolicy);
  else new Logger('Bootstrap').log(corsPolicy);

  // 文件 Cookie 的 Secure 口径（2026-12-20 · 离线同步 P6）：默认 auto = 按请求协议。
  // 生产环境（NODE_ENV=production）若还是 auto 且走明文 HTTP，Cookie 不带 Secure（浏览器才会收）——
  // 这与「生产一律 Secure」的旧行为不同，启动日志说清楚，避免误以为是漏了加固。
  new Logger('Bootstrap').log(describeCookieSecurePolicy(process.env.CMS_COOKIE_SECURE));
  if ((process.env.NODE_ENV || '').toLowerCase() === 'production' && parseCookieSecureMode(process.env.CMS_COOKIE_SECURE) === 'auto') {
    new Logger('Bootstrap').log(
      '生产环境文件 Cookie Secure=auto：HTTPS 请求自动带 Secure（前提：反代传 X-Forwarded-Proto）。' +
        ' 若反代终止 TLS 但不传该头，请在 .env 设 CMS_COOKIE_SECURE=true。',
    );
  }

  // 启动播种（空库首启初始化 + 每次启动的历史数据修正）统一入口。
  // ⚠️ 必须走这一条：它用事务级咨询锁把整段播种**串行化**，避免多进程同时启动时
  // 在字典/参数的唯一键上撞 P2002 导致"播种中断、后面的项漏播"（CI 的并发集成测试必现）。
  // 内部顺序：admin → 默认项目（依赖 admin）→ 字典/参数 → 历史数据修正。
  const prisma = app.get<PrismaClient>(PrismaClient);
  await runStartupSeed(prisma);
}
// 多 worker 启动器：CMS_WORKERS 未设/≤1 → 单进程（行为与改造前一致）；>1 → cluster。
// 见 src/cluster.ts（压测 2026-12-02：单进程只读混合并发≈100 达 ~427 QPS 即饱和）。
startWithCluster(bootstrap);
