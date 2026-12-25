import { requestContext } from '../services/request-context';
import {
  CallHandler,
  ExecutionContext,
  Injectable,
  NestInterceptor,
} from '@nestjs/common';
import { PrismaClient } from '@prisma/client';
import { from, Observable, switchMap, tap, catchError, throwError } from 'rxjs';
import { LogService } from '../services/log.service';
import { slimSecrets } from '../utils/mask';
import { mcpAuditContext } from '../../constants/mcpAudit';

/**
 * 全局操作日志拦截器（需求 2.6）
 *
 * - 记录所有写操作（POST / PUT / PATCH / DELETE）：操作人、时间、IP、模块、动作、前后数据、结果、耗时
 * - 对更新/删除请求，先读取变更前快照（beforeData），响应后记录变更后数据（afterData）
 * - 记录导入专项统计：文件名、总行数、成功/失败行数、错误报告地址
 * - 日志写入失败绝不阻断业务
 */

/** 路由段 → { Prisma 模型名, 模块中文名 } */
const ROUTE_MAP: Record<string, { model?: string; module: string }> = {
  projects: { model: 'project', module: '项目信息' },
  suppliers: { model: 'supplier', module: '供应商库' },
  'other-projects': { model: 'otherProject', module: '其他项目库' },
  subcontractors: { model: 'subcontractor', module: '分包商库' },
  contracts: { model: 'contract', module: '合同台账' },
  'contract-materials': { model: 'contractMaterial', module: '合同物资清单' },
  materials: { model: 'materialBase', module: '物资基础库' },
  'daily-reports': { model: 'dailyReport', module: '物资日报' },
  settlements: { model: 'settlement', module: '结算单' },
  'settlement-ledgers': { model: 'settlementLedger', module: '结算台账' },
  payments: { model: 'paymentRecord', module: '付款台账' },
  invoices: { model: 'invoice', module: '发票台账' },
  ledger: { model: 'contract', module: '合同台账' },
  repayments: { model: 'repaymentAgreement', module: '还款协议' },
  assets: { model: 'assetLedger', module: '资产管理台账' },
  dict: { model: 'dictItem', module: '数据字典' },
  templates: { model: 'contractTemplate', module: '合同模板' },
  finance: { module: '资金费用' },
  system: { module: '系统管理' },
  auth: { module: '认证授权' },
  files: { module: '文件管理' },
  notifications: { module: '消息中心' },
  // 以下模块此前没登记：`beforeData` 永远为 null、module 记录成英文路由段，
  // 收领单/付款手续/总结算这类不可逆操作的「改前值」因此无法从审计日志还原
  'receipt-orders': { model: 'receiptOrder', module: '收领单' },
  'payment-procedures': { model: 'paymentProcedure', module: '付款手续' },
  'final-settlements': { model: 'finalSettlement', module: '总结算单' },
  'procurement-tasks': { model: 'procurementTask', module: '采购任务' },
  'procurement-templates': { model: 'procurementTemplate', module: '采购模板' },
  labor: { model: 'laborAuthLedger', module: '分包授权台账' },
  'doc-templates': { model: 'contractTemplate', module: '公文模板' },
  cost: { module: '成本管理' },
  archive: { module: '合同归档' },
  dashboard: { module: '看板' },
  menu: { module: '系统管理' },
  ai: { module: 'AI 助手' },
};

const ACTION_MAP: Record<string, string> = {
  POST: '新增',
  PUT: '修改',
  PATCH: '修改',
  DELETE: '删除',
};

function safeJson(v: any, limit = 4000): string | null {
  if (v === undefined || v === null) return null;
  try {
    const s = typeof v === 'string' ? v : JSON.stringify(v);
    return s.length > limit ? `${s.slice(0, limit)}…（已截断）` : s;
  } catch {
    return null;
  }
}

/**
 * 请求参数脱敏：按白名单深拷贝后打码（凭据 / 银行账号 / 证件号 / 联系方式）。
 * 白名单与打码规则见 `common/utils/mask.ts`；**不再只处理三个密码键名**——
 * 2026-10-14 实测发现登录响应里的 JWT、供应商银行账号都曾被明文写入日志。
 */
function slimParams(body: any): any {
  return slimSecrets(body);
}

@Injectable()
export class OperationLogInterceptor implements NestInterceptor {
  constructor(private prisma: PrismaClient, private log: LogService) {}

  intercept(context: ExecutionContext, next: CallHandler): Observable<any> {
    if (context.getType() !== 'http') return next.handle();
    const req: any = context.switchToHttp().getRequest();
    const method: string = req.method;
    /**
     * 导出/下载也记一条（第 13/14 轮审计）：原来这里只放行写方法，而导出下载全是 GET
     * —— 合同台账、签章件原件、归档包这类最敏感数据的批量外发**完全无审计**，
     * 事后答不出「谁在什么时候导走了什么」。下面 `action = '导出'` 的分支也是因此
     * 从来命中不到（写方法里几乎没有 /export）。
     */
    const probeUrl: string = req.originalUrl || req.url || '';
    const isReadExport =
      method === 'GET' && /(export|download|signed-file|archive|attachment)/i.test(probeUrl);
    /**
     * 外部 AI 经 MCP 发起的请求（2026-11-24 审计）：`mcp/` 会带 `x-cms-actor: mcp` + `x-cms-tool`。
     *
     * 认到这个头就**无论方法**都记——MCP 的 8 个工具里有 4 个是纯 GET 查询
     * （cms_query / cms_get / cms_whoami / cms_list_resources），按「只记写方法」的口径
     * 它们一条日志都不会留下，「AI 查走了什么」就永远答不出来。
     * 落库写进 `actorTool`，人工操作该列为 null，二者在日志页可按「来源」筛选区分。
     */
    const mcpAudit = mcpAuditContext(req.headers || {});
    if (!['POST', 'PUT', 'PATCH', 'DELETE'].includes(method) && !isReadExport && !mcpAudit) {
      return next.handle();
    }

    const started = Date.now();
    const url: string = req.originalUrl || req.url || '';
    const segs = url.split('?')[0].split('/').filter(Boolean);
    const apiIdx = segs.indexOf('api');
    const biz = segs[apiIdx + 1] || '';
    const route = ROUTE_MAP[biz] || { module: biz || '未知模块' };

    const isImport = /import/i.test(url);
    // GET 的兜底动作：原来是裸 'GET'（只出现在导出下载与 MCP 查询上），改成中文口径；
    // 导出/下载下面会被覆盖成「导出」，MCP 查询则由 `actorTool` 标明是哪个工具。
    let action = ACTION_MAP[method] || (method === 'GET' ? '查询' : method);
    if (isImport) action = '导入';
    if (/export|download/i.test(url)) action = '导出';
    if (/toggle/i.test(url)) action = '启停';

    const user = req.user || {};
    // 只用 req.ip（main.ts 设了 trust proxy=1，Express 按 nginx 追加的 XFF 最右一格取真实客户端 IP）。
    // 原来优先取 x-forwarded-for 请求头 —— 那是客户端可伪造的整串（nginx 只会追加，
    // 不去掉客户端自带的前缀），实测可把 OperationLog.ip 写成「9.9.9.9, 172.19.0.1」。
    const ip = req.ip || req.connection?.remoteAddress || null;

    // 业务主键：URL 里的 id 段。
    // ⚠️ 不能取「最后一段」——动作型子路由的最后一段是动作名（submit/reject/toggle/status/
    //    reset-password…），据此 findUnique 必然查空，变更前快照全丢、也没法按业务 ID 检索。
    // 主键都是 Prisma cuid（c + 20 位以上小写字母数字），优先按形状取第一段；
    // 兜底仍用最后一段，但要排掉已知的动作/查询段。
    const rest = segs.slice(apiIdx + 2);
    const idSeg = rest.find((s) => /^c[a-z0-9]{20,}$/i.test(s)) || null;
    const ACTION_SEGMENTS = /^(import|export|template|options|logs|params|validate|submit|reject|publish|sign|status|toggle|reset-password|refresh|detail|sync|close|confirm)$/;
    const lastSeg = segs[segs.length - 1];
    const bizId = idSeg || (segs.length > apiIdx + 2 && !ACTION_SEGMENTS.test(lastSeg) ? lastSeg : null);

    const snapshotModel = (this.prisma as any)[route.model || ''];
    let beforePromise: Promise<any> = Promise.resolve(null);
    if (snapshotModel?.findUnique && bizId && (method === 'PUT' || method === 'PATCH' || method === 'DELETE')) {
      beforePromise = snapshotModel
        .findUnique({ where: { id: bizId } })
        .then((row: any) => row)
        .catch(() => null);
    }

    return from(beforePromise).pipe(
      switchMap((before) =>
        next.handle().pipe(
          tap((res) => {
            const data = res && typeof res === 'object' && 'data' in res ? res.data : res;
            const duration = Date.now() - started;
            let importRows: number | undefined;
            let successCount: number | undefined;
            let failCount: number | undefined;
            if (isImport && data && typeof data === 'object') {
              importRows = Number(data.total ?? data.totalRows ?? NaN) || undefined;
              successCount = Number(data.created ?? 0) + Number(data.updated ?? 0);
              failCount = Array.isArray(data.errors) ? data.errors.length : 0;
            }
            void this.log.operation({
              userId: user.userId || user.sub || user.id,
              username: user.username || user.realName,
              module: route.module,
              action,
              method,
              url,
              params: slimParams({ ...req.body, ...req.query }),
              ip,
              beforeData: safeJson(slimSecrets(before)),
              afterData: safeJson(slimSecrets(data), 8000),
              result: 'SUCCESS',
              duration,
              bizType: route.model || biz,
              /**
               * 异步导入（>1000 行）在响应时 only taskId，`created/updated/errors` 都是占位 0；
               * 以 taskId 作为 bizId，任务结束后由 ImportTaskService.syncOperationLog 回填真实统计
               * （见 import-task.service.ts）。否则大文件导入在审计日志里永远是成功 0、失败 0。
               */
              bizId: (data && data.async && data.taskId) || bizId || (data && data.id) || null,
              projectId: (req.headers['x-project-id'] as string) || undefined,
              importFile: isImport ? (req as any).file?.originalname || null : null,
              importRows,
              successCount,
              failCount,
              actorTool: mcpAudit?.tool ?? null,
              requestId: requestContext.requestId ?? null,
            });
          }),
          catchError((err) => {
            void this.log.operation({
              userId: user.userId || user.sub || user.id,
              username: user.username || user.realName,
              module: route.module,
              action,
              method,
              url,
              params: slimParams({ ...req.body, ...req.query }),
              ip,
              beforeData: safeJson(slimSecrets(before)),
              result: 'FAIL',
              message: err?.message || String(err),
              duration: Date.now() - started,
              bizType: route.model || biz,
              bizId: bizId ?? undefined,
              projectId: (req.headers['x-project-id'] as string) || undefined,
              actorTool: mcpAudit?.tool ?? null,
              requestId: requestContext.requestId ?? null,
            });
            return throwError(() => err);
          }),
        ),
      ),
    );
  }
}
