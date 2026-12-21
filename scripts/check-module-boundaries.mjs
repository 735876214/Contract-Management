#!/usr/bin/env node
/**
 * 模块边界检查（秒级，无 DB）。
 *
 * 规则：
 * 1. 模块之间只允许通过公开入口 `<module>/index.ts` 互相引用；
 *    直接引另一个模块的 `.module.ts` / `.service.ts` 等内部文件 = 越界。
 * 2. `auth` 是横切基础设施（JWT / 权限守卫），按白名单允许深层引用。
 * 3. 模块级依赖图不允许出现**静态**循环（SCC > 1）。
 *    循环只看静态 `import ... from`：`await import('../x')` 是运行期加载，不成环，
 *    因此「只借用对方若干无状态写入函数、不注入对方 Service」的场景用动态 import 表达。
 *    此外禁止跨模块直写他人表（见规则 4）。
 * 4. 模块只能写自己拥有的表：`<模块>/*.ts` 里出现 `prisma.<模型>.create/update/upsert/delete*`
 *    或事务句柄 `tx.<模型>.<写方法>`，且该模型的 owner 是别的模块 = 越界。
 *    owner 由「谁在写」聚合成表（见 MODEL_OWNER）。

 * 5. `server/src/common/utils/` **白名单制**：只放「与业务口径无关的通用件」，
 *    新增文件必须登记在 COMMON_UTILS_ALLOWLIST 并写明理由。
 *    业务语义（谁能改这个数字/状态）请放 owner 模块或 `server/src/domain/`——
 *    否则这里会重新变成口径的垃圾场（2026-11-23 P2 前它装着 16 个业务口径文件）。
 *
 * 背景：跨模块 import 曾全部指向 `<m>.module` / `<m>.service`，没有 DTO/类型，
 * 因此可以用一个入口文件收口；`archive` / `ai` 是刻意的聚合器（fan-out 大，但仍须走入口）。
 *
 * 用法：node scripts/check-module-boundaries.mjs [--quiet] [--self-test]
 * 退出码：0 通过 / 1 有越界或环 / 2 环境错误
 */
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import path from 'node:path';

const quiet = process.argv.includes('--quiet');

/** 横切基础设施：允许任何模块深层引用（守卫/装饰器） */
const INFRA_MODULES = new Set(['auth']);

/**
 * **「库型」模块目录**（2026-11-23 P4）：\`ai-core\` 是 AI 家族的**纯函数底座**，等价于
 * \`server/src/domain/\`——它不提供 \`index.ts\` 门面，调用方**按文件引用**（\`../ai-core/common/money.ts\`）。
 *
 * 为什么不能给它一个 barrel：`ai-insight`/`ai-fill` 的规则层与类型要被 `.mts` spec 用 Node
 * **原生类型擦除**加载，而 barrel 会**贪婪加载**它转出的全部模块——里面既有 `@Injectable()` 服务
 * （装饰器擦不掉），也有用参数属性的类，两者都会让 `.mts` 直接 SyntaxError。实测踩过。
 */
const LIBRARY_MODULES = new Set(['ai-core']);

/**
 * **额外的公开入口**（\`index.ts\` 之外，按完整路径登记）。
 *
 * \`ai-core/pure.ts\`：纯函数入口。`ai-insight` / `ai-fill` 的规则层与类型被 \`.mts\` spec 用 Node
 * **原生类型擦除**加载，而 \`@Injectable()\` 擦不掉——所以纯函数链路绝不能引带上服务的 \`index.ts\`，
 * 只能引 \`pure.ts\`。两者都是该模块的合法门面（见 \`ai-core/pure.ts\` 文件头）。
 */
const EXTRA_PUBLIC_ENTRIES = new Set(['server/src/modules/ai-core/pure.ts']);

/** 归档是聚合器，但跨域读取必须走 query/，不得自己 prisma.<模型> */
const ARCHIVE_DIR = 'server/src/modules/archive/';
/**
 * 工作台同样是纯只读聚合器（读 10 张表），跨域读取一律走 `query/dashboard-queries.ts`。
 * 2026-11-23 收敛前它有 37 处 `prisma.<模型>`——口径改动要在工作台里再抄一遍 where，
 * 抄漏就是第二套口径，而且检查器锁不住。收敛后为 0，从此由本规则守门。
 */
const DASHBOARD_DIR = 'server/src/modules/dashboard/';

/**
 * AI 根目录的 service 不得直查业务域事实表（必须走 server/src/query/）。
 * 例外：`register.service.ts` 是刻意的写路径（复用 ContractService/SupplierService 的校验）。
 * 子目录（analytics/anomaly/analysis）按只读子域规则处理。
 */
const AI_ROOT_DIR = 'server/src/modules/ai-insight/';
const AI_ROOT_WRITE_ALLOWLIST = new Set();

/**
 * **AI 写路径的显式白名单（按完整路径）**：`ai-fill/register.service.ts` 是刻意的写路径——
 * 它复用 `ContractService` / `SupplierService` 的编号唯一、名称拼接、字典校验，因此**必然**会写
 * `Contract` / `ContractMaterial` / `MaterialBase` 这些别人的表。P4 拆模块后 mdoule 名变了，
 * 这里按路径放行（而不是按文件名），避免"任意目录放个同名文件就自动豁免"。
 */
const AI_WRITE_PATH_ALLOWLIST = new Set([
  'server/src/modules/ai-fill/register.service.ts',
  // 阶段 4 Agent 自主执行：执行写工具时只走 SupplierService.create（owner 的写入原语，与 register 同口径），
  // 不绕过业务校验；两阶段人确认 + 计划指纹在 ai-core/agent/agent-framework.ts 锁死。
  'server/src/modules/ai-fill/agent/agent.service.ts',
]);
const AI_FACT_MODELS = new Set([
  'contract',
  'settlement',
  'paymentRecord',
  'invoice',
  'dailyReport',
  'procurementTask',
  'monthlyProfitLoss',
  'assetLedger',
  'settlementLedger',
  'project',
  'supplier',
]);

/**
 * AI 的只读子域：只允许读、不允许依赖业务模块。
 * `ai/register.service.ts` 是刻意的写路径（复用 ContractService/SupplierService 的校验），不在名单内。
 */
const AI_READ_ONLY_DIRS = [
  'server/src/modules/ai-insight/analytics/',
  'server/src/modules/ai-insight/anomaly/',
  'server/src/modules/ai-insight/analysis/',
];

/**
 * **AI 家族内的共享底座**（2026-11-23 P4）：`ai-core` 是 LLM 调用/配额/提示词/字段目录/金额原语，
 * 零业务依赖（它只 import `query/`、`constants/`、`domain/`）。只读子域**可以**依赖它——
 * 规则要禁的是「只读分析反向依赖业务模块」（那会触发业务逻辑、让预警跟着业务改），
 * 而不是「不能共用自家底座」。`ai-insight` / `ai-fill` 仍不在白名单内（分析不得依赖写路径）。
 */
const AI_FAMILY_MODULES = new Set(['ai-core']);
/**
 * **AI 只读子域不得直接读业务表**（2026-11-24 解耦路线图 P1 收尾）。
 *
 * 原先 `dataset-collector`（33 处）与 `anomaly.service`（12 处）在 AI 里散写 `prisma.<模型>`，
 * 横跨 10+ 张业务表：改一张表的列/口径就要进 AI 改一遍，而且检查器锁不住。
 * 取数已收进 `query/ai-dataset-queries.ts` / `query/ai-anomaly-queries.ts`，
 * 这里从此按 `archive` / `dashboard` 同样的口径锁死。
 *
 * 唯一例外是 AI **自己的表**（分析报告存档），它本来就该由 AI 自己读写。
 */
const AI_OWN_MODELS = new Set(['aiAnalyticsReport', 'aiChatRun']);

/**
 * **AI 只读子域不得内联口径片段**（2026-11-23 架构评审 P1）。
 *
 * §3.1 允许只读子域自己写**明细查询**（数据集逐行取数，字段各异、无法复用 `load*Facts()`），
 * 但口径的原子片段只能来自单一来源：`notDraft` / `paidPaymentWhere()` / `countedInvoiceWhere()`。
 * 手写等价 where 的后果是"排除草稿/排除失败退款/排除红冲"各写一遍，改一处漏一处——
 * 这类副本在 SQL 三值逻辑下还会静默漏掉 `NULL` 状态行。
 */
const INLINE_PREDICATE_RULES = [
  {
    re: /statusCode:\s*\{\s*not:\s*['"]DRAFT['"]\s*\}/g,
    hint: "改用 constants/statuses.ts 的 notDraft（它显式把 NULL 算作非草稿）",
  },
  {
    re: /notIn:\s*\[[^\]]*['"]DRAFT['"][^\]]*\]/g,
    hint: '改用 notDraft：手写 notIn 会在 SQL 三值逻辑下漏掉 statusCode IS NULL 的行',
  },
  {
    re: /(?:notIn|in):\s*\[[^\]]*['"](?:FAILED|REFUNDED)['"][^\]]*\]/g,
    hint: '改用 constants/statuses 的 paidPaymentWhere() / PAYMENT_EXCLUDED_STATUSES',
  },
  {
    re: /(?:notIn|in):\s*\[[^\]]*['"](?:CANCELLED|RED)['"][^\]]*\]/g,
    hint: '改用 constants/statuses 的 countedInvoiceWhere() / INVOICE_EXCLUDED_STATUSES',
  },
];

/** fan-out 超过该值的模块会在输出里标为聚合器（仅供参考，不是错误） */
const AGGREGATOR_FANOUT = 5;

/**
 * 任意句柄（`this.prisma` / `tx` / `t` / `db` …）上的写方法调用。
 *
 * ⚠️ 句柄与模型名之间、模型名与方法名之间**允许换行**（`\s*`）。
 * 2026-11-23 之前这里是行内正则，格式化把 `.deleteMany(...)` 折到下一行时该写点会**静默漏检**——
 * 真实后果：`procurement` 越过 `contract` 直接删合同表，门禁仍打印 OK。
 * 改动本正则必须同时跑 `--self-test`（见下）。
 */
const WRITE_RE =
  /\b([A-Za-z_$][\w$]*)\s*\.\s*([A-Za-z]\w*)\s*\.\s*(create|createMany|createManyAndReturn|update|updateMany|upsert|delete|deleteMany)\b/g;

/** 扫描一段源码里的写点（不判归属）；行号按原文偏移算，跨行也能报准 */
function scanWriteSites(source) {
  const out = [];
  for (const m of source.matchAll(WRITE_RE)) {
    out.push({ handle: m[1], model: m[2], op: m[3], line: source.slice(0, m.index).split('\n').length });
  }
  return out;
}

/**
 * 门禁自证（`--self-test`）：证明「写点检测」本身有效，而不只是当前代码恰好干净。
 *
 * 没有反向断言的检查器等于没有检查器：2026-11-23 之前正是因为它漏检跨行写点，
 * 才让跨模块直写他人表在门禁全绿的情况下长期存在。
 */
function runSelfTest() {
  const MODELS = new Set(['contract', 'settlement', 'materialBase']);
  const cases = [
    { name: '单行写点', src: 'await this.prisma.contract.delete({ where: { id } });', want: [['contract', 'delete', 1]] },
    { name: '跨行：模型名与方法名之间换行', src: 'await this.prisma.contract\n  .deleteMany({ where: { id: { in: ids } } });', want: [['contract', 'deleteMany', 1]] },
    { name: '跨行：句柄与模型名之间换行', src: 'await tx\n  .settlement.update({ where: { id }, data });', want: [['settlement', 'update', 1]] },
    { name: '多行链式（真实回归样例）', src: 'if (x) {\n  await this.prisma.contract\n    .deleteMany({ where: { id: { in: ids } } })\n    .catch(() => undefined);\n}', want: [['contract', 'deleteMany', 2]] },
    { name: '非模型字段不算写点', src: 'await foo.bar.create({ data });', want: [] },
    { name: '读方法不是写点', src: 'await this.prisma.contract.findMany({ where: { projectId } });', want: [] },
  ];
  let failed = 0;
  for (const c of cases) {
    const got = scanWriteSites(c.src)
      .filter((s) => MODELS.has(s.model))
      .map((s) => [s.model, s.op, s.line]);
    if (JSON.stringify(got) !== JSON.stringify(c.want)) {
      failed++;
      console.error(`  ✗ ${c.name}\n      期望 ${JSON.stringify(c.want)}\n      实际 ${JSON.stringify(got)}`);
    } else if (!quiet) {
      console.log(`  ✓ ${c.name}`);
    }
  }
  if (failed) {
    console.error(`[module-boundaries] 自证失败 ${failed}/${cases.length}：写点检测已失效，规则 4 的「无跨模块写表」结论不可信`);
    process.exit(1);
  }
  if (!quiet) console.log('[module-boundaries] 自证通过：写点检测覆盖单行与跨行形态');
  process.exit(0);
}

// 自证要在读 git 之前就结束，保证它只依赖正则、不依赖仓库状态
if (process.argv.includes('--self-test')) runSelfTest();

/**
 * **`common/utils/` 白名单**（2026-11-23 架构评审 P2，规则 5）。
 *
 * 这个目录只放「与业务口径无关、谁都能用」的通用件：where 组合器 / CSV / 掩码 / 存储键 /
 * 导入解析 / 分页 / 上传规则 / 口令强度 …。迁移前它还装着 16 个**业务口径**文件
 * （合同链金额、结算期、金额上限、逾期汇总、台账派生、付款安排…），后果是
 * 「这个数字该找谁签」没人答得出——`docs/report-metrics.md` 的 owner 列只能靠记性。
 *
 * 新增文件时二选一，然后把它登记到下面：
 * - 业务口径 → owner 模块（`modules/<owner>/`，跨模块走 `index.ts`）；
 * - 多模块共用且不能归任一模块的**纯口径原语** → `server/src/domain/`（零 DB、零装饰器）。
 */
const COMMON_UTILS_ALLOWLIST = new Set([
  'assert-permission.ts',
  'csv.ts',
  // CSV 导入解析（第 23 轮）：RFC 4180 状态机，零依赖纯函数，与导出侧 csv.ts 配套；
  // 被 ExcelService.parse 与 `.mts` 单测共同消费，属通用件。
  'csv-parse.ts',
  'doc-vars.ts',
  // Word 导出链的通用件（docxtemplater/docx 迁移配套，零业务口径）：
  // - docx-template-render.ts：docxtemplater 渲染器（把变量填进 .docx 模板的 {占位符}）；
  // - html-to-docx-blocks.ts：受限 HTML → docx 分块构建器（存量 HTML 模板转 .docx）；
  // - html-sanitize.ts：导出 HTML 的净化/转义（纯函数，可被 .mts spec 直接加载）。
  //   （原 docx-patch.ts 页眉/页脚 XML 补丁已删除，改由 docx 库原生 Header/Footer/PageNumber 承载。）
  'docx-template-render.ts',
  // 响应信封单一构造（success/fail 信封唯一来源，替换原 error-envelope.ts）。
  'api-envelope.ts',
  'excel-sheet.ts',
  'group-sum.ts',
  'helpers.ts',
  'html-sanitize.ts',
  'html-to-docx-blocks.ts',
  'import-parse.ts',
  'import-result.ts',
  'import-task.ts',
  'list-where.ts',
  'mask.ts',
  'paged.ts',
  'password-policy.ts',
  'prisma-error.ts',
  'project-context-message.ts',
  'project-scope.ts',
  'public-params.ts',
  'safe-url.ts',
  'storage-audit.ts',
  'storage-keys.ts',
  // MinIO 对象存储纯函数口径（env 归一化 / 404 识别 / Content-Type；零 Nest/SDK 依赖，供 .mts 单测与 StorageService 共用）。
  'storage-minio-helpers.ts',
  'storage-url.ts',
  'upload-rules.ts',
  // 多 sheet 工作簿「目录 / 索引」页（第 23 轮）：纯模型 + ExcelJS 渲染，零业务口径，
  // 被劳务三表、盈亏三表等导出共用；模型可被 `.mts` 单测直接加载，属通用件。
  'workbook-index.ts',
  'workbook-index-render.ts',
]);

let root;
try {
  root = execFileSync('git', ['rev-parse', '--show-toplevel'], { encoding: 'utf8' }).trim();
} catch {
  console.error('[module-boundaries] 不在 git 仓库内');
  process.exit(2);
}

const tracked = execFileSync('git', ['ls-files'], { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 })
  .split('\n')
  .filter(Boolean);
const trackedSet = new Set(tracked);

const MODULES_DIR = 'server/src/modules/';
const isTs = (f) => /\.(ts|tsx)$/.test(f) && !f.endsWith('.d.ts');

/**
 * **构建期插件目录**（B 档，2026-11-24）：`server/src/plugins/<key>/` 与 `modules/<名>/`
 * 同等对待。理由：插件代码如果不进这张图，就等于「门禁外挂」——插件可以随意深层引别人的
 * service、直写别人的表，而检查器一句不报。这正是「运行时加载第三方代码」不可接受的核心原因
 * （见 server/src/plugins/README.md §为什么不做热插拔）。
 *
 * 两类路径**不算模块**：
 * - `server/src/plugins/` 根下的手写文件（门面 / 运行期投影）。
 * - `server/src/plugins/generated/`（生成物，由 scripts/gen-plugins.mjs 产出）。
 */
const PLUGINS_DIR = 'server/src/plugins/';
const PLUGIN_RESERVED_DIRS = new Set(['generated']);
const moduleOf = (f) => {
  if (f.startsWith(MODULES_DIR)) return f.slice(MODULES_DIR.length).split('/')[0];
  if (f.startsWith(PLUGINS_DIR)) {
    const [head, ...rest] = f.slice(PLUGINS_DIR.length).split('/');
    if (rest.length === 0) return null;
    if (PLUGIN_RESERVED_DIRS.has(head)) return null;
    return head;
  }
  return null;
};

const IMPORT_RE = /\bfrom\s+['"]([^'"]+)['"]|\bimport\s*\(\s*['"]([^'"]+)['"]\s*\)/g;
/** 只匹配静态 import：循环检测用它（动态 import 是运行期加载，不成环） */
const STATIC_IMPORT_RE = /\bfrom\s+['"]([^'"]+)['"]/g;

function resolve(fromFile, spec) {
  if (!spec.startsWith('.')) return null;
  const base = path.posix.normalize(path.posix.join(path.posix.dirname(fromFile), spec));
  const candidates = [base + '.ts', base + '.tsx', base + '/index.ts', base + '/index.tsx'];
  for (const c of candidates) if (trackedSet.has(c)) return c;
  return null;
}

const files = tracked.filter(
  (f) => (f.startsWith(MODULES_DIR) || f.startsWith(PLUGINS_DIR)) && isTs(f) && !f.endsWith('/index.ts'),
);
const violations = [];
const readViolations = [];
const edges = new Map(); // module -> Set<module>

for (const file of files) {
  const fromMod = moduleOf(file);
  if (!fromMod) continue;
  const src = readFileSync(path.join(root, file), 'utf8');

  // 归档：跨域读取必须走 server/src/query/*
  if (file.startsWith(ARCHIVE_DIR)) {
    const m = /\bprisma\.[A-Za-z]\w*/.exec(src);
    if (m) {
      readViolations.push({
        file,
        line: src.slice(0, m.index).split('\n').length,
        rule: `archive 不得直接查表（命中 ${m[0]}），改走 server/src/query/ 的只读查询`,
      });
    }
  }

  // 工作台：同上（聚合读取全部收进 query/dashboard-queries.ts）
  if (file.startsWith(DASHBOARD_DIR)) {
    const m = /\bprisma\.[A-Za-z]\w*/.exec(src);
    if (m) {
      readViolations.push({
        file,
        line: src.slice(0, m.index).split('\n').length,
        rule: `dashboard 不得直接查表（命中 ${m[0]}），改走 server/src/query/dashboard-queries.ts 的只读查询`,
      });
    }
  }

  // AI 根目录：业务事实表必须走 query/（register 的写路径是刻意例外）
  const aiRel = file.startsWith(AI_ROOT_DIR) ? file.slice(AI_ROOT_DIR.length) : '';
  if (aiRel && !aiRel.includes('/') && !AI_ROOT_WRITE_ALLOWLIST.has(aiRel)) {
    for (const m of src.matchAll(/\bprisma\.([A-Za-z]\w*)/g)) {
      if (!AI_FACT_MODELS.has(m[1])) continue;
      readViolations.push({
        file,
        line: src.slice(0, m.index).split('\n').length,
        rule: `AI 根目录不得直查业务事实表（命中 prisma.${m[1]}），请改用 server/src/query/ 的 load*Facts()`,
      });
    }
  }

  const aiReadOnly = AI_READ_ONLY_DIRS.some((d) => file.startsWith(d));

  // AI 只读子域：不得直接查业务表（取数一律走 server/src/query/）
  if (aiReadOnly) {
    for (const m of src.matchAll(/\bprisma\.([A-Za-z]\w*)/g)) {
      if (AI_OWN_MODELS.has(m[1])) continue;
      readViolations.push({
        file,
        line: src.slice(0, m.index).split('\n').length,
        rule: `AI 只读子域不得直接查业务表（命中 prisma.${m[1]}），改走 server/src/query/ 的 load* 取数层（见 module-boundaries §3.1）`,
      });
    }
  }

  // AI 只读子域：明细查询允许，但口径片段不得内联（必须 import 单一来源）
  if (aiReadOnly) {
    for (const rule of INLINE_PREDICATE_RULES) {
      rule.re.lastIndex = 0;
      let pm;
      while ((pm = rule.re.exec(src))) {
        readViolations.push({
          file,
          line: src.slice(0, pm.index).split('\n').length,
          rule: `AI 只读子域不得内联口径片段（命中「${pm[0].replace(/\s+/g, ' ').trim()}」）— ${rule.hint}`,
        });
      }
    }
  }
  for (const m of src.matchAll(IMPORT_RE)) {
    const spec = m[1] || m[2];
    const target = resolve(file, spec);
    if (!target) continue;
    const toMod = moduleOf(target);
    if (!toMod || toMod === fromMod) continue;

    if (INFRA_MODULES.has(toMod)) continue;

    // AI 只读子域不得依赖业务模块（读数据走 Prisma / 查询层，写数据走 register 的显式白名单）
    // 例外：自家底座 `ai-core`（见 AI_FAMILY_MODULES 的说明）
    if (aiReadOnly && !AI_FAMILY_MODULES.has(toMod)) {
      readViolations.push({
        file,
        line: src.slice(0, m.index).split('\n').length,
        rule: `AI 只读子域不得依赖业务模块（${fromMod} -> ${toMod}）；需要数据请在 ai 内直接查询或用 server/src/query/`,
      });
      continue;
    }

    // 库型目录（ai-core）允许按文件引用；其余模块必须走 index.ts（见 LIBRARY_MODULES）
    const isPublicEntry =
      target === `${MODULES_DIR}${toMod}/index.ts` ||
      target === `${PLUGINS_DIR}${toMod}/index.ts` ||
      EXTRA_PUBLIC_ENTRIES.has(target) ||
      LIBRARY_MODULES.has(toMod);
    if (!isPublicEntry) {
      violations.push({
        file,
        from: fromMod,
        to: toMod,
        target,
        spec,
        line: src.slice(0, m.index).split('\n').length,
      });
    }
  }

  // 依赖边只取静态 import（动态 import 是运行期加载，不进 SCC 图）
  for (const m of src.matchAll(STATIC_IMPORT_RE)) {
    const target = resolve(file, m[1]);
    if (!target) continue;
    const toMod = moduleOf(target);
    if (!toMod || toMod === fromMod) continue;
    if (!edges.has(fromMod)) edges.set(fromMod, new Set());
    edges.get(fromMod).add(toMod);
  }
}

// ---------------- 规则 4：跨模块直写他人表 ----------------
/** schema.prisma 里的模型名集合（PascalCase → Prisma 客户端属性名 camelCase） */
const SCHEMA = trackedSet.has('server/prisma/schema.prisma')
  ? readFileSync(path.join(root, 'server/prisma/schema.prisma'), 'utf8')
  : '';
const MODEL_PROPS = new Set(
  [...SCHEMA.matchAll(/^model\s+(\w+)\s*\{/gm)].map((m) => m[1].charAt(0).toLowerCase() + m[1].slice(1)),
);
/** 表归属覆盖：语义归属与「写入次数最多者」不一致时在此钉死 */
const MODEL_OWNER_OVERRIDES = {
  user: 'system',
  contractTemplate: 'template',
  contractMaterial: 'material',
};

const writeSites = []; // {file, module, model, line}
for (const file of files) {
  const fromMod = moduleOf(file);
  if (!fromMod) continue;
  const src = readFileSync(path.join(root, file), 'utf8');
  const rel = path.posix.basename(file);
  for (const site of scanWriteSites(src)) {
    if (!MODEL_PROPS.has(site.model)) continue;
    // 写白名单按**完整路径**判（AI 家族拆成 4 个模块后，只放行 ai-fill/register.service.ts）
    writeSites.push({ file, module: fromMod, model: site.model, line: site.line, aiAllow: AI_WRITE_PATH_ALLOWLIST.has(file) });
  }
}

/** 归属 = 覆盖表优先，否则取写该表次数最多的模块（并列时按模块名排序取第一个） */
const ownerOf = new Map();
{
  const counts = new Map(); // model -> Map(module -> n)
  for (const s of writeSites) {
    if (!counts.has(s.model)) counts.set(s.model, new Map());
    const c = counts.get(s.model);
    c.set(s.module, (c.get(s.module) || 0) + 1);
  }
  for (const [model, c] of counts) {
    const best = [...c.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))[0][0];
    ownerOf.set(model, MODEL_OWNER_OVERRIDES[model] || best);
  }
  for (const [model, owner] of Object.entries(MODEL_OWNER_OVERRIDES)) ownerOf.set(model, owner);
}

const writeViolations = writeSites
  .filter((s) => !s.aiAllow && ownerOf.get(s.model) !== s.module)
  .map((s) => ({
    file: s.file,
    line: s.line,
    rule: `跨模块直写他人表：${s.module} 写了 ${s.model}（owner=${ownerOf.get(s.model)}）。改走对方模块 index.ts 导出的写入原语，或在对方模块提供语义化写入函数`,
  }));

// ---------------- 规则 5：common/utils 只许白名单 ----------------
const COMMON_UTILS_DIR = 'server/src/common/utils/';
const commonUtilsViolations = tracked
  .filter((f) => f.startsWith(COMMON_UTILS_DIR) && isTs(f))
  .filter((f) => !COMMON_UTILS_ALLOWLIST.has(path.posix.basename(f)))
  .map((f) => ({
    file: f,
    line: 1,
    rule: 'common/utils 只放通用件（白名单制）：先判断归属——业务口径放 owner 模块，多模块共用的纯口径原语放 server/src/domain/；确属通用件再登记 COMMON_UTILS_ALLOWLIST',
  }));

// 模块级循环检测（Tarjan SCC）
function findCycles(graph) {
  let index = 0;
  const stack = [];
  const onStack = new Set();
  const indices = new Map();
  const low = new Map();
  const sccs = [];
  const strongConnect = (v) => {
    indices.set(v, index);
    low.set(v, index);
    index++;
    stack.push(v);
    onStack.add(v);
    for (const w of graph.get(v) || []) {
      if (!indices.has(w)) {
        strongConnect(w);
        low.set(v, Math.min(low.get(v), low.get(w)));
      } else if (onStack.has(w)) {
        low.set(v, Math.min(low.get(v), indices.get(w)));
      }
    }
    if (low.get(v) === indices.get(v)) {
      const comp = [];
      let w;
      do {
        w = stack.pop();
        onStack.delete(w);
        comp.push(w);
      } while (w !== v);
      if (comp.length > 1) sccs.push(comp.sort());
    }
  };
  for (const v of graph.keys()) if (!indices.has(v)) strongConnect(v);
  return sccs;
}

const cycles = findCycles(edges);
const aggregators = [...edges]
  .filter(([, s]) => s.size > AGGREGATOR_FANOUT)
  .sort((a, b) => b[1].size - a[1].size);

if (!violations.length && !readViolations.length && !cycles.length && !writeViolations.length && !commonUtilsViolations.length) {
  if (!quiet) {
    const msg = [`[module-boundaries] OK：${files.length} 个模块内文件，无越界 import、无模块环、无跨模块写表，common/utils 全部在白名单内`];
    if (aggregators.length) {
      msg.push(`  聚合器（fan-out > ${AGGREGATOR_FANOUT}，允许但请走公开入口）：` +
        aggregators.map(([m, s]) => `${m}(${s.size})`).join(', '));
    }
    console.log(msg.join('\n'));
  }
  process.exit(0);
}

if (cycles.length) {
  console.error('[module-boundaries] 模块级循环依赖：');
  for (const c of cycles) console.error(`  - ${c.join(' ↔ ')}`);
  console.error('  修法：把共享部分下沉到 common/，或改成只依赖对方公开入口的单向调用；\n  若只是借用对方几个无状态写入函数，改 `await import(...)`（运行期加载，不进 SCC 图）。\n');
}
if (commonUtilsViolations.length) {
  console.error('[module-boundaries] ' + commonUtilsViolations.length + ' 个 common/utils 文件不在白名单：');
  for (const v of commonUtilsViolations) console.error('  ' + v.file + '  ' + v.rule);
  
}
if (readViolations.length) {
  console.error('[module-boundaries] 读取边界违规：');
  for (const v of readViolations) console.error(`  ${v.file}:${v.line}  ${v.rule}`);
  console.error('');
}
if (writeViolations.length) {
  console.error(`[module-boundaries] ${writeViolations.length} 处跨模块直写他人表：\n`);
  for (const v of writeViolations) console.error(`  ${v.file}:${v.line}  ${v.rule}`);
  console.error('');
}
if (violations.length) {
  console.error(`[module-boundaries] ${violations.length} 处越界 import（必须走公开入口 <module>/index.ts）：\n`);
  for (const v of violations) {
    console.error(`  ${v.file}:${v.line}  ${v.from} -> ${v.to}`);
    console.error(`      from '${v.spec}'   （目标 ${v.target}）`);
    console.error(`      改成 from '${v.spec.replace(/\/[^/]+\/?$/, '')}' 并确认 index.ts 已导出所需符号`);
  }
}
process.exit(1);
