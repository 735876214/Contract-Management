/**
 * 菜单配置（**菜单权威来源**，前端 `Sider/menuConfig.ts` 只是接口失败时的兜底）。
 *
 * 抽到 `constants/` 而非留在 `menu.service.ts`：与 `procurementFlow.ts` 同样保持
 * **零运行时依赖**，便于 `server/test/routePermissionParity.spec.mts` 直接加载校验，
 * 以及前端路由守卫（`web/src/constants/routePermissions.ts`）与菜单不漂移。
 *
 * 约定：
 * - `permission` 为对应模块的查看权限码；无权限的项（含子级全部无权限的分组）整体隐藏；
 * - 改菜单结构后需递增前端 `Sider/utils/storage.ts` 的缓存键版本；
 * - 新增图标须在 `Sider/utils/iconHelper.tsx` 的 ICON_MAP 注册；
 * - 前端兜底 `Sider/menuConfig.ts` 必须与本文件**逐项同序**（`routePermissionParity.spec.mts` 锁定）。
 */

import { applyPluginMenus, PLUGIN_MENU_NODES } from '../plugins/generated/plugin-catalog.generated.ts';

/** 菜单项结构（icon 为图标名字符串，前端动态映射） */
export interface MenuNode {
  key: string;
  label: string;
  icon: string;
  path?: string;
  permission?: string;
  children?: MenuNode[];
}

/** 核心菜单（手写部分）。插件菜单由下方 `MENU_TREE` 合并进来，别在这里直接写插件项。 */
const CORE_MENU_TREE: MenuNode[] = [
  { key: 'dashboard', label: '工作台', icon: 'DashboardOutlined', path: '/dashboard', permission: 'dashboard:view' },
  // 采购管理模块（位于合同管理上方）
  // 说明：与前端 Sider/menuConfig.ts 的采购分组保持一致；子项权限码为 contract:view
  //       ——与后端 `/procurement-tasks` 的 @RequirePermissions 一致，避免出现
  //       「菜单可见但点进去只有空壳（接口 403）」；前端路由守卫登记同一权限码
  //       （web/src/constants/routePermissions.ts，由 routePermissionParity 单测锁定）。
  {
    key: 'procurement',
    label: '采购管理',
    icon: 'ShoppingCartOutlined',
    children: [
      { key: 'procurement-initiate', label: '采购发起', icon: 'RocketOutlined', path: '/procurement/initiate', permission: 'procurement:view' },
      { key: 'procurement-pre-meeting', label: '采前会会议纪要', icon: 'FileDoneOutlined', path: '/procurement/pre-meeting', permission: 'procurement:view' },
      { key: 'procurement-notice', label: '采购公告', icon: 'NotificationOutlined', path: '/procurement/notice', permission: 'procurement:view' },
      { key: 'procurement-document', label: '采购文件', icon: 'FolderOpenOutlined', path: '/procurement/document', permission: 'procurement:view' },
      { key: 'procurement-result-report', label: '成交报告', icon: 'TrophyOutlined', path: '/procurement/result-report', permission: 'procurement:view' },
      { key: 'procurement-price-compare', label: '采购价格对比表', icon: 'BarChartOutlined', path: '/procurement/price-compare', permission: 'procurement:view' },
      { key: 'procurement-framework', label: '框架协议事前说明', icon: 'FileSyncOutlined', path: '/procurement/framework', permission: 'procurement:view' },
    ],
  },
  {
    key: 'contract',
    label: '合同管理',
    icon: 'FileTextOutlined',
    children: [
      { key: 'contract-draft', label: '合同起草', icon: 'FileAddOutlined', path: '/contract/draft', permission: 'contract:view' },
      // 需求 2.2：新增「合同查询」二级菜单（已发布/正式合同，含导出 Word）
      { key: 'contract-query', label: '合同查询', icon: 'SearchOutlined', path: '/contract/query', permission: 'contract:view' },
      { key: 'contract-list', label: '合同台账', icon: 'UnorderedListOutlined', path: '/contract/list', permission: 'contract:view' },
      // 合同台账维护（/contracts）已并入本条（业务 2026-11-14）：台账列表同时承载增删改，
      // 编辑器由同一路径的 `?editor=<id>` 打开；`/contracts` 仅保号重定向。
      { key: 'contract-material', label: '合同物资清单', icon: 'AppstoreOutlined', path: '/contract/material', permission: 'material:view' },
    ],
  },
  {
    key: 'daily',
    label: '现场管理',
    icon: 'CalendarOutlined',
    children: [
      { key: 'daily-report', label: '总日报', icon: 'FileExcelOutlined', path: '/daily/report', permission: 'daily:view' },
      // 需求：收领单与总日报平级
      { key: 'daily-receipt', label: '收领单', icon: 'ContainerOutlined', path: '/daily/receipt', permission: 'receipt:view' },
      { key: 'daily-asset', label: '资产台账', icon: 'FundOutlined', path: '/daily/asset', permission: 'asset:view' },
    ],
  },
  {
    key: 'settlement',
    label: '结算及付款管理',
    icon: 'DollarOutlined',
    children: [
      { key: 'settlement-order', label: '结算单', icon: 'AuditOutlined', path: '/settlement/order', permission: 'settlement:view' },
      // 资金费用拆成两个独立菜单（业务口径 2026-10-16）：两张表结构完全不同，
      // 挤在一个页面里既没法分别配权限，也没法各自套结算台账的标准列表页骨架
      { key: 'settlement-factoring', label: '保理费用台账', icon: 'MoneyCollectOutlined', path: '/settlement/factoring', permission: 'finance:view' },
      { key: 'settlement-overdue', label: '逾期利息台账', icon: 'FundOutlined', path: '/settlement/overdue', permission: 'finance:view' },
      { key: 'settlement-ledger', label: '结算台账', icon: 'BookOutlined', path: '/settlement/ledger', permission: 'settlement:view' },
      { key: 'settlement-payment', label: '付款管理', icon: 'PayCircleOutlined', path: '/settlement/payment', permission: 'payment:view' },
      // 总结算单（业务口径 2026-10-16）：抓取该合同全部月度结算 → 附件上传 → 已结算 → 合同已完已结
      { key: 'settlement-final', label: '总结算单', icon: 'FileDoneOutlined', path: '/settlement/final-settlement', permission: 'settlement:view' },
      // 付款手续编制（业务口径 2026-10-16）：开累结算/付款/未付款三值由服务端按合同链口径取数
      { key: 'settlement-payment-procedure', label: '付款手续', icon: 'FileDoneOutlined', path: '/settlement/payment-procedure', permission: 'payment:view' },
    ],
  },
  { key: 'invoice', label: '发票管理', icon: 'FileInvoiceOutlined', path: '/invoice', permission: 'invoice:view' },
  { key: 'repayment', label: '还款协议', icon: 'FileProtectOutlined', path: '/repayment', permission: 'repayment:view' },
  // 分包与成本管理（业务 2026-11-14 合并）：原「分包管理」只有 1 个子项，合并进「成本管理」，
  // 分包授权台账排首位；子项权限码保持 labor:view / cost:view 不变。
  {
    key: 'cost',
    label: '分包与成本管理',
    icon: 'FundProjectionScreenOutlined',
    children: [
      { key: 'labor-auth', label: '分包授权台账', icon: 'SolutionOutlined', path: '/labor/auth', permission: 'labor:view' },
      { key: 'cost-labor-receiving', label: '分包单位领用汇总', icon: 'CalculatorOutlined', path: '/cost/labor-receiving', permission: 'cost:view' },
      { key: 'cost-profit-loss', label: '盈亏分析', icon: 'PieChartOutlined', path: '/cost/profit-loss', permission: 'cost:view' },
    ],
  },
  { key: 'message', label: '消息中心', icon: 'BellOutlined', path: '/message' },
  // AI 能力（业务 2026-11-14 收进两个分组）：原先 6 个入口全部平铺在一级，顶层被撑到 20 项。
  // 「AI 助手」放生产工具，「智能分析」放核对/汇报类只读分析；权限码统一 ai:view，不新增。
  {
    key: 'ai',
    label: 'AI 助手',
    icon: 'RobotOutlined',
    children: [
      // 文件登记与填报（2026-10-19）：上传文件自动登记 / 模版自动填报 / 自动生成汇报材料。
      // 标签刻意不与分组同名（否则侧栏出现「AI 助手 > AI 助手」），图标也用 EditOutlined 区分。
      { key: 'ai-assistant', label: '文件登记与填报', icon: 'EditOutlined', path: '/ai/assistant', permission: 'ai:view' },
      // 经营数据助手（2026-11-12）：按需范围/期间/数据集生成可导出的确定性报告，历史留痕
      { key: 'ai-analytics', label: '经营数据助手', icon: 'BarChartOutlined', path: '/ai/analytics', permission: 'ai:view' },
    ],
  },
  {
    key: 'ai-insight',
    label: '智能分析',
    icon: 'BarChartOutlined',
    children: [
      // 结算/付款异常预警（课题 6-9，2026-10-23）：独立入口而非 AI 助手的页签——
      // 它是财务月度核对的常驻动作，埋进页签会找不到；权限沿用 ai:view（不新增权限码，免迁移 seed）
      { key: 'ai-anomaly', label: '结算异常预警', icon: 'SafetyOutlined', path: '/ai/anomaly', permission: 'ai:view' },
      // 异常报价与价差预警（课题 3-9，2026-10-24）：采购定标前的价差/围标核对入口。
      // 权限同样沿用 ai:view（不新增权限码，免迁移 seed）；报价与控制价的可见性由
      // 接口内 contract:view 二次校验兜底。
      { key: 'ai-quote', label: '报价异常预警', icon: 'AuditOutlined', path: '/ai/quote', permission: 'ai:view' },
      { key: 'ai-fulfillment', label: '履约偏差预警', icon: 'AuditOutlined', path: '/ai/fulfillment', permission: 'ai:view' },
      // 供应链运营全景（课题 7-11，2026-10-25）：跨项目汇报材料入口。
      // 沿用 ai:view 进页面；跨项目看数由接口内 dashboard:view 二次校验兜底（只有一个项目权限时会被拒）。
      { key: 'ai-analysis', label: '供应链全景', icon: 'BarChartOutlined', path: '/ai/analysis', permission: 'ai:view' },
    ],
  },
  { key: 'statistics', label: '统计报表', icon: 'BarChartOutlined', path: '/statistics', permission: 'dashboard:view' },
  // 项目资料归档（附件需求 2026-10-17）：按需求目录树一键打包 ZIP
  { key: 'archive', label: '项目资料归档', icon: 'FolderOpenOutlined', path: '/archive', permission: 'archive:view' },
  // 离线同步冲突中心（P3，2026-12-20）：离线写回放时的版本冲突 / 归档锁冲突，人工裁决
  { key: 'offline-conflicts', label: '冲突中心', icon: 'WarningOutlined', path: '/offline/conflicts', permission: 'offline:view' },
  // 离线队列（P7，2026-12-20）：桌面端本地 SQLite outbox（仅 Tauri 内可用；浏览器里显示「仅桌面客户端」）
  { key: 'offline-outbox', label: '离线队列', icon: 'SyncOutlined', path: '/offline/outbox', permission: 'offline:view' },
  // 本地独立模式 · S3 兼容桶云同步（2026-12-21）：与前端 MENU_CONFIG 保持同序同项
  { key: 'offline-sync', label: 'S3 云同步', icon: 'SyncOutlined', path: '/offline/sync', permission: 'offline:view' },
  {
    key: 'base',
    label: '基础信息管理',
    icon: 'DatabaseOutlined',
    children: [
      { key: 'base-project', label: '项目管理', icon: 'ProjectOutlined', path: '/base/project', permission: 'project:view' },
      { key: 'base-supplier', label: '供应商库', icon: 'TeamOutlined', path: '/base/supplier', permission: 'supplier:view' },
      // 「分包商库」已并入「劳务管理 → 分包授权台账」（附件需求 2026-10-17；菜单删除，/base/subcontractor 保号重定向）
      // 分包商主数据（Subcontractor）由台账自动挂靠，收领单/成本侧按主数据 ID 取数
      { key: 'base-other-project', label: '其他项目库', icon: 'ApartmentOutlined', path: '/base/other-project', permission: 'other-project:view' },
      { key: 'base-material', label: '物资基础库', icon: 'DatabaseOutlined', path: '/base/material', permission: 'material:view' },
      { key: 'base-template', label: '合同模板', icon: 'SnippetsOutlined', path: '/base/template', permission: 'template:view' },
      // 单据模板（业务口径 2026-10-17）：结算单/总结算单/保理单/逾期利息/付款单五类 Excel 模板
      { key: 'base-doc-template', label: '单据模板', icon: 'FileDoneOutlined', path: '/base/doc-template', permission: 'template:view' },
      // 批次一 · 任务 1.2：采购模板（各采购模块 Word 模板管理）
      { key: 'base-procurement-template', label: '采购模板', icon: 'ShoppingOutlined', path: '/base/procurement-template', permission: 'procurement-template:view' },
      { key: 'base-clause', label: '合同条款', icon: 'FileTextOutlined', path: '/base/clause', permission: 'template:view' },
    ],
  },
  {
    key: 'system',
    label: '系统管理',
    icon: 'SettingOutlined',
    children: [
      { key: 'system-user', label: '用户管理', icon: 'UserOutlined', path: '/system/user', permission: 'system:user' },
      { key: 'system-role', label: '角色管理', icon: 'SafetyOutlined', path: '/system/role', permission: 'system:role' },
      { key: 'system-params', label: '系统参数', icon: 'ControlOutlined', path: '/system/params', permission: 'system:config' },
      { key: 'system-dict', label: '字典管理', icon: 'BookOutlined', path: '/system/dict', permission: 'dict:view' },
      { key: 'system-log', label: '日志', icon: 'FileSearchOutlined', path: '/system/log', permission: 'system:user' },
      // AI 信息登记（2026-10-20 需求）：登记全站共用的上游地址 / API Key / 模型名，
      // 让 AI 助手不依赖 docker 环境变量也能用。权限 `system:config`——
      // 这改的是全站配置（含密钥），只给管理员，业务用户看不到。
      { key: 'system-ai-register', label: 'AI 信息登记', icon: 'RobotOutlined', path: '/system/ai-register', permission: 'system:config' },
      // 构建期插件（B 档）：列出已声明插件的装配情况与启用状态（只读；启停走环境变量 + 重启）
      { key: 'system-plugins', label: '插件管理', icon: 'AppstoreOutlined', path: '/system/plugins', permission: 'system:config' },
      { key: 'system-mcp', label: 'MCP 调用', icon: 'ApiOutlined', path: '/system/mcp', permission: 'system:config' },
    ],
  },
];

/**
 * 权威菜单树 = 核心菜单 + 已声明插件菜单。
 *
 * 插件节点来自 `server/src/plugins/<key>/plugin.json` 的 `menus`，由
 * `node scripts/gen-plugins.mjs` 生成（`PLUGIN_MENU_NODES`，全量静态）。
 * 这样 `routePermissionParity` / `permissionCatalog` 两个漂移锁看到的始终是**完整**菜单；
 * 「某个插件当前是否启用」是**运行期**问题，由 `MenuService` 用 `hiddenPluginMenuKeys()` 过滤，
 * 不在这里做成环境相关的静态值（否则单测与 CI 会随 env 飘）。
 */
export const MENU_TREE: MenuNode[] = applyPluginMenus(CORE_MENU_TREE, PLUGIN_MENU_NODES);

/** 展平菜单树为 [{ path, permission }]，忽略无 path 的分组节点 */
export function flattenMenu(nodes: MenuNode[] = MENU_TREE): Array<{ path: string; permission?: string }> {
  const out: Array<{ path: string; permission?: string }> = [];
  const walk = (list: MenuNode[]): void => {
    for (const n of list) {
      if (n.path) out.push({ path: n.path, permission: n.permission });
      if (n.children) walk(n.children);
    }
  };
  walk(nodes);
  return out;
}

