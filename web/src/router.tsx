import { lazy, useEffect, useState } from 'react';
import type { ReactNode } from 'react';
import { Navigate, RouteObject, useLocation } from 'react-router-dom';
import { Spin } from 'antd';
import { BasicLayout } from '@/layouts/BasicLayout';
import { RequirePermission } from '@/components/RequirePermission';
import { routePermissionCodes } from '@/constants/routePermissions';
import { useAuthStore } from '@/store/auth';
import { Login } from '@/pages/Login';

/**
 * 路由懒加载：所有业务页面按需加载，首屏只加载登录页 + 布局。
 * `vite.config.ts` 的 manualChunks（react / antd / echarts）负责公共依赖分包。
 * 页面统一**具名导出**（第 23 轮：export 结构优化）；`React.lazy` 需要 default，故此处用
 * `.then((m) => ({ default: m.X }))` 把具名导出转成 lazy 期望的 default 形状（含 `Settlements.SettlementLedgerPage`、`System.*`）。
 */
const Dashboard = lazy(() => import('@/pages/Dashboard').then((m) => ({ default: m.Dashboard })));
const Dict = lazy(() => import('@/pages/Dict').then((m) => ({ default: m.Dict })));
const Projects = lazy(() => import('@/pages/Projects').then((m) => ({ default: m.Projects })));
const Suppliers = lazy(() => import('@/pages/Suppliers').then((m) => ({ default: m.Suppliers })));
const OtherProjects = lazy(() => import('@/pages/OtherProjects').then((m) => ({ default: m.OtherProjects })));
const Templates = lazy(() => import('@/pages/Templates').then((m) => ({ default: m.Templates })));
const DailyReports = lazy(() => import('@/pages/DailyReports').then((m) => ({ default: m.DailyReports })));
const ReceiptOrders = lazy(() => import('@/pages/ReceiptOrders').then((m) => ({ default: m.ReceiptOrders })));
const Materials = lazy(() => import('@/pages/Materials').then((m) => ({ default: m.Materials })));
const ContractMaterials = lazy(() => import('@/pages/ContractMaterials').then((m) => ({ default: m.ContractMaterials })));
const Payments = lazy(() => import('@/pages/Payments').then((m) => ({ default: m.Payments })));
const PaymentProcedures = lazy(() => import('@/pages/PaymentProcedures').then((m) => ({ default: m.PaymentProcedures })));
const DocTemplates = lazy(() => import('@/pages/DocTemplates').then((m) => ({ default: m.DocTemplates })));
const FinalSettlements = lazy(() => import('@/pages/FinalSettlements').then((m) => ({ default: m.FinalSettlements })));
const Invoices = lazy(() => import('@/pages/Invoices').then((m) => ({ default: m.Invoices })));
const Ledger = lazy(() => import('@/pages/Ledger').then((m) => ({ default: m.Ledger })));
const Repayments = lazy(() => import('@/pages/Repayments').then((m) => ({ default: m.Repayments })));
const FinanceFactoring = lazy(() => import('@/pages/FinanceFactoring').then((m) => ({ default: m.FinanceFactoring })));
const FinanceOverdue = lazy(() => import('@/pages/FinanceOverdue').then((m) => ({ default: m.FinanceOverdue })));
const LaborAuth = lazy(() => import('@/pages/LaborAuth').then((m) => ({ default: m.LaborAuth })));
const CostProfitLoss = lazy(() => import('@/pages/CostProfitLoss').then((m) => ({ default: m.CostProfitLoss })));
const CostLaborReceiving = lazy(() => import('@/pages/CostLaborReceiving').then((m) => ({ default: m.CostLaborReceiving })));
const Archive = lazy(() => import('@/pages/Archive').then((m) => ({ default: m.Archive })));
const Assets = lazy(() => import('@/pages/Assets').then((m) => ({ default: m.Assets })));
const Messages = lazy(() => import('@/pages/Messages').then((m) => ({ default: m.Messages })));
const AiAssistant = lazy(() => import('@/pages/AiAssistant').then((m) => ({ default: m.AiAssistant })));
const AnomalyPanel = lazy(() => import('@/pages/AnomalyPanel').then((m) => ({ default: m.AnomalyPanel })));
const QuoteAnomalyPanel = lazy(() => import('@/pages/QuoteAnomalyPanel').then((m) => ({ default: m.QuoteAnomalyPanel })));
const FulfillmentAnomalyPanel = lazy(() => import('@/pages/FulfillmentAnomalyPanel').then((m) => ({ default: m.FulfillmentAnomalyPanel })));
const ScmAnalysisPanel = lazy(() => import('@/pages/ScmAnalysisPanel').then((m) => ({ default: m.ScmAnalysisPanel })));
const AiAnalytics = lazy(() => import('@/pages/AiAnalytics').then((m) => ({ default: m.AiAnalyticsPage })));
const AiSettings = lazy(() => import('@/pages/AiSettings').then((m) => ({ default: m.AiSettings })));
const Reports = lazy(() => import('@/pages/Reports').then((m) => ({ default: m.Reports })));
const PluginsPage = lazy(() => import('@/pages/Plugins').then((m) => ({ default: m.PluginsPage })));
const McpAuditPage = lazy(() => import('@/pages/McpAudit').then((m) => ({ default: m.McpAuditPage })));
const Clauses = lazy(() => import('@/pages/Clauses').then((m) => ({ default: m.Clauses })));
const ContractDraft = lazy(() => import('@/pages/ContractDraft').then((m) => ({ default: m.ContractDraft })));
const ContractQuery = lazy(() => import('@/pages/ContractQuery').then((m) => ({ default: m.ContractQuery })));
const Settlements = lazy(() => import('@/pages/Settlements').then((m) => ({ default: m.Settlements })));
const SettlementLedgerPage = lazy(() =>
  import('@/pages/Settlements').then((m) => ({ default: m.SettlementLedgerPage })),
);
const SystemUsersPage = lazy(() => import('@/pages/System').then((m) => ({ default: m.SystemUsersPage })));
const SystemRolesPage = lazy(() => import('@/pages/System').then((m) => ({ default: m.SystemRolesPage })));
const SystemParamsPage = lazy(() => import('@/pages/System').then((m) => ({ default: m.SystemParamsPage })));
const SystemLogsPage = lazy(() => import('@/pages/System').then((m) => ({ default: m.SystemLogsPage })));
// 离线同步冲突中心（P3）：离线写回放的版本冲突 / 归档锁冲突，人工裁决
const OfflineConflicts = lazy(() => import('@/pages/OfflineConflicts').then((m) => ({ default: m.OfflineConflicts })));
// 离线队列（P7 · 桌面端）：本地 SQLite outbox —— 仅 Tauri 内可用（非 Tauri 显示「仅桌面客户端」）
const OfflineOutbox = lazy(() => import('@/pages/OfflineOutbox').then((m) => ({ default: m.OfflineOutbox })));
// 本地独立模式 · S3 云同步配置与状态
const LocalSync = lazy(() => import('@/pages/LocalSync').then((m) => ({ default: m.LocalSync })));
// 采购管理（批次一：采购模板 + 七个阶段模块）
const ProcurementTemplates = lazy(() => import('@/pages/Procurement/Templates').then((m) => ({ default: m.ProcurementTemplates })));
const ProcurementInitiate = lazy(() => import('@/pages/Procurement/Initiate').then((m) => ({ default: m.Initiate })));
const ProcurementPreMeetingMinutes = lazy(() => import('@/pages/Procurement/PreMeetingMinutes').then((m) => ({ default: m.PreMeetingMinutes })));
const ProcurementNotice = lazy(() => import('@/pages/Procurement/Notice').then((m) => ({ default: m.Notice })));
const ProcurementDocument = lazy(() => import('@/pages/Procurement/Document').then((m) => ({ default: m.Document })));
const ProcurementResultReport = lazy(() => import('@/pages/Procurement/ResultReport').then((m) => ({ default: m.ResultReport })));
const ProcurementPriceCompare = lazy(() => import('@/pages/Procurement/PriceCompare').then((m) => ({ default: m.PriceCompare })));
const ProcurementFrameworkExplanation = lazy(() => import('@/pages/Procurement/FrameworkExplanation').then((m) => ({ default: m.FrameworkExplanation })));

// 插件页面懒加载（构建期插件，页面在 web/src/plugins/<key>/index.tsx）
// <plugin-lazy> 由 scripts/gen-plugins.mjs 生成，勿手改
const DevExamplePluginPage = lazy(() => import('@/plugins/dev-example'));
// </plugin-lazy>

/**
 * 路由元素工厂：按 `ROUTE_PERMISSIONS` 自动包裹权限守卫。
 * 用工厂而非逐条手写包裹，避免 40+ 条路由漏包（权限码与维护约定见 @/constants/routePermissions）。
 */
function perm(path: string, element: ReactNode): ReactNode {
  const codes = routePermissionCodes(path);
  return codes.length ? <RequirePermission codes={codes}>{element}</RequirePermission> : element;
}

/**
 * 旧合同编辑页 `/contracts` 已并入「合同管理 → 合同台账」（业务 2026-11-14）。
 * 保号重定向并**保留查询串**：旧书签 `/contracts?editor=<id>` 仍能打开该合同的编辑器。
 */
function LegacyContractsRedirect() {
  const { search } = useLocation();
  return <Navigate to={{ pathname: '/contract/list', search }} replace />;
}

function RequireAuth({ children }: { children: React.ReactNode }) {
  const token = useAuthStore((s) => s.token);
  const user = useAuthStore((s) => s.user);
  const loadProfile = useAuthStore((s) => s.loadProfile);
  const location = useLocation();
  // 有 token 但内存中的用户信息为空（刷新页面 / 新标签页）时，先恢复会话再渲染，
  // 否则菜单按权限过滤后为空、项目切换与用户信息都会丢失。
  const [ready, setReady] = useState(false);

  useEffect(() => {
    if (!token) return;
    if (user) {
      setReady(true);
      return;
    }
    let alive = true;
    loadProfile()
      .catch(() => undefined)
      .finally(() => {
        if (alive) setReady(true);
      });
    return () => {
      alive = false;
    };
  }, [token, user, loadProfile]);

  if (!token) return <Navigate to="/login" state={{ from: location }} replace />;
  if (!ready) return <Spin size="large" fullscreen tip="正在恢复登录状态…" />;
  return <>{children}</>;
}

export const routes: RouteObject[] = [
  { path: '/login', element: <Login /> },
  {
    path: '/',
    element: (
      <RequireAuth>
        <BasicLayout />
      </RequireAuth>
    ),
    children: [
      { index: true, element: <Navigate to="/dashboard" replace /> },
      { path: 'dashboard', element: <Dashboard /> },

      // —— 合同管理 ——
      { path: 'contract/list', element: perm('/contract/list', <Ledger />) },
      { path: 'contract/material', element: perm('/contract/material', <ContractMaterials />) },
      { path: 'contract/draft', element: perm('/contract/draft', <ContractDraft />) },
      { path: 'contract/query', element: perm('/contract/query', <ContractQuery />) },

      // —— 采购管理（批次一）——
      // 菜单、路由守卫与后端权限码三者一致：采购工作流 `procurement:view`，采购模板 `procurement-template:view`
      { path: 'procurement/initiate', element: perm('/procurement/initiate', <ProcurementInitiate />) },
      { path: 'procurement/pre-meeting', element: perm('/procurement/pre-meeting', <ProcurementPreMeetingMinutes />) },
      { path: 'procurement/notice', element: perm('/procurement/notice', <ProcurementNotice />) },
      { path: 'procurement/document', element: perm('/procurement/document', <ProcurementDocument />) },
      { path: 'procurement/result-report', element: perm('/procurement/result-report', <ProcurementResultReport />) },
      { path: 'procurement/price-compare', element: perm('/procurement/price-compare', <ProcurementPriceCompare />) },
      { path: 'procurement/framework', element: perm('/procurement/framework', <ProcurementFrameworkExplanation />) },
      { path: 'base/procurement-template', element: perm('/base/procurement-template', <ProcurementTemplates />) },

      // —— 日报管理 ——
      { path: 'daily/report', element: perm('/daily/report', <DailyReports />) },
      { path: 'daily/receipt', element: perm('/daily/receipt', <ReceiptOrders />) },
      { path: 'daily/asset', element: perm('/daily/asset', <Assets />) },

      // —— 结算及付款管理 ——
      { path: 'settlement/order', element: perm('/settlement/order', <Settlements />) },
      { path: 'settlement/factoring', element: perm('/settlement/factoring', <FinanceFactoring />) },
      { path: 'settlement/overdue', element: perm('/settlement/overdue', <FinanceOverdue />) },
      { path: 'settlement/ledger', element: perm('/settlement/ledger', <SettlementLedgerPage />) },
      { path: 'settlement/payment', element: perm('/settlement/payment', <Payments />) },
      { path: 'settlement/payment-procedure', element: perm('/settlement/payment-procedure', <PaymentProcedures />) },
      { path: 'settlement/final-settlement', element: perm('/settlement/final-settlement', <FinalSettlements />) },

      // —— 发票 / 还款 / 消息 / 报表 ——
      { path: 'invoice', element: perm('/invoice', <Invoices />) },
      { path: 'repayment', element: perm('/repayment', <Repayments />) },
      { path: 'message', element: <Messages /> },
      { path: 'statistics', element: perm('/statistics', <Reports />) },

      // —— 劳务管理 / 成本管理 / 项目资料归档（附件需求 2026-10-17）——
      { path: 'labor/auth', element: perm('/labor/auth', <LaborAuth />) },
      { path: 'cost/labor-receiving', element: perm('/cost/labor-receiving', <CostLaborReceiving />) },
      { path: 'cost/profit-loss', element: perm('/cost/profit-loss', <CostProfitLoss />) },
      { path: 'archive', element: perm('/archive', <Archive />) },
      // 冲突中心（P3）：离线同步的冲突链列表 + 裁决
      { path: 'offline/conflicts', element: perm('/offline/conflicts', <OfflineConflicts />) },
      // 离线队列（P7 · 桌面端 outbox）
      { path: 'offline/outbox', element: perm('/offline/outbox', <OfflineOutbox />) },
      // 本地独立模式 · S3 云同步
      { path: 'offline/sync', element: perm('/offline/sync', <LocalSync />) },
      { path: 'ai/assistant', element: perm('/ai/assistant', <AiAssistant />) },
      // 结算/付款异常预警（课题 6-9）：独立页，入口在侧边栏「结算异常预警」
      { path: 'ai/anomaly', element: perm('/ai/anomaly', <AnomalyPanel />) },
      // 异常报价与价差预警（课题 3-9）：独立页，入口在侧边栏「报价异常预警」
      { path: 'ai/quote', element: perm('/ai/quote', <QuoteAnomalyPanel />) },
      { path: 'ai/fulfillment', element: perm('/ai/fulfillment', <FulfillmentAnomalyPanel />) },
      // 供应链运营全景（课题 7-11）：跨项目汇报材料，可导出 Word/PDF
      { path: 'ai/analysis', element: perm('/ai/analysis', <ScmAnalysisPanel />) },
      // 经营数据助手（2026-11-12）：按需范围/期间/数据集生成报告，历史留痕
      { path: 'ai/analytics', element: perm('/ai/analytics', <AiAnalytics />) },

      // —— 基础信息管理 ——
      { path: 'base/project', element: perm('/base/project', <Projects />) },
      { path: 'base/supplier', element: perm('/base/supplier', <Suppliers />) },
      // 「分包商库」已并入「劳务管理 → 分包授权台账」（附件需求 2026-10-17）：保号重定向
      { path: 'base/subcontractor', element: <Navigate to='/labor/auth' replace /> },
      { path: 'base/other-project', element: perm('/base/other-project', <OtherProjects />) },
      { path: 'base/material', element: perm('/base/material', <Materials />) },
      { path: 'base/template', element: perm('/base/template', <Templates />) },
      { path: 'base/doc-template', element: perm('/base/doc-template', <DocTemplates />) },
      { path: 'base/clause', element: perm('/base/clause', <Clauses />) },

      // 插件路由（构建期插件，path/守卫码由 plugin.json 生成，勿手改）
      // <plugin-routes> 由 scripts/gen-plugins.mjs 生成，勿手改
      { path: 'plugin/dev-example', element: perm('/plugin/dev-example', <DevExamplePluginPage />) },
      // </plugin-routes>

      // —— 系统管理 ——
      { path: 'system', element: <Navigate to="/system/user" replace /> },
      { path: 'system/user', element: perm('/system/user', <SystemUsersPage />) },
      { path: 'system/role', element: perm('/system/role', <SystemRolesPage />) },
      { path: 'system/params', element: perm('/system/params', <SystemParamsPage />) },
      { path: 'system/dict', element: perm('/system/dict', <Dict />) },
      { path: 'system/log', element: perm('/system/log', <SystemLogsPage />) },
      // AI 信息登记（2026-10-20）：登记全站共用的上游地址/密钥/模型，页面与 AI 助手是两回事，
      // 权限也分开——改配置属于系统配置（system:config），用 AI 属于 ai:view / ai:use
      { path: 'system/ai-register', element: perm('/system/ai-register', <AiSettings />) },
      { path: 'system/plugins', element: perm('/system/plugins', <PluginsPage />) },
      { path: 'system/mcp', element: perm('/system/mcp', <McpAuditPage />) },

      // —— 旧扁平路径（历史书签 / 深链兼容）：**重定向保号** ——
      // 原约定是「新旧路径并存，勿删」（两套路径渲染同一组件）；此处收敛为 301 式重定向：
      // URL 仍然可用（书签不失效），但不再重复维护两套路由映射，也不再重复打包同一页面。
      { path: 'dict', element: <Navigate to="/system/dict" replace /> },
      { path: 'projects', element: <Navigate to="/base/project" replace /> },
      { path: 'suppliers', element: <Navigate to="/base/supplier" replace /> },
      { path: 'subcontractors', element: <Navigate to='/labor/auth' replace /> },
      { path: 'templates', element: <Navigate to="/base/template" replace /> },
      { path: 'materials', element: <Navigate to="/base/material" replace /> },
      { path: 'daily', element: <Navigate to="/daily/report" replace /> },
      { path: 'receipt-orders', element: <Navigate to="/daily/receipt" replace /> },
      { path: 'assets', element: <Navigate to="/daily/asset" replace /> },
      { path: 'contract-materials', element: <Navigate to="/contract/material" replace /> },
      { path: 'ledger', element: <Navigate to="/contract/list" replace /> },
      { path: 'settlements', element: <Navigate to="/settlement/order" replace /> },
      // 旧路径保号：资金费用台账已拆成「保理费用台账 / 逾期利息台账」两个模块（2026-10-16）
      { path: 'settlement/fund', element: <Navigate to="/settlement/factoring" replace /> },
      { path: 'finance', element: <Navigate to="/settlement/factoring" replace /> },
      { path: 'payments', element: <Navigate to="/settlement/payment" replace /> },
      { path: 'invoices', element: <Navigate to="/invoice" replace /> },
      { path: 'repayments', element: <Navigate to="/repayment" replace /> },
      { path: 'messages', element: <Navigate to="/message" replace /> },
      { path: 'reports', element: <Navigate to="/statistics" replace /> },
      // `contracts` 为旧合同编辑页，已并入「合同管理 → 合同台账」（业务 2026-11-14）：
      // 保号重定向并保留查询串（见 LegacyContractsRedirect）。
      { path: 'contracts', element: <LegacyContractsRedirect /> },
    ],
  },
  { path: '*', element: <Navigate to="/dashboard" replace /> },
];
