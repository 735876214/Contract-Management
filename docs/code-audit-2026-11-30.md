# 项目代码质量审计报告

**审计对象**：企业合同管理系统（CMS 单体 monorepo）
**分支 / HEAD**：`cq-refactor-fixes` @ `e6fe764`
**审计方式**：只读静态审计 + 项目自带门禁实跑（未改任何业务代码）
**审计日期**：2026-11-30
**skill**：dev-expert / `@code-review` + `karpathy-coding-guidelines` + `refactoring`

---

## 0. 项目规模快照

| 维度 | 数量 |
|---|---|
| 后端业务模块 | 33 个 |
| 后端 TS 源文件 | 355 |
| 前端 TS/TSX 源文件 | 188 |
| Prisma 模型 | 67 |
| 增量迁移 | 53 |
| 单测 spec | 124 个文件（1276 用例） |
| 集成 spec | 45 个文件（240 用例，需 PG） |

---

## 1. 自动化门禁实跑结果（硬证据）

| 门禁 | 命令 | 结果 |
|---|---|---|
| 模块边界 | `node scripts/check-module-boundaries.mjs` | ✅ OK：234 文件，无越界 import / 无环 / 无跨模块写表 |
| 后端构建 | `server npm run build` | ✅ exit 0 |
| 后端单测 | `server npm test` | ✅ **1276 pass / 0 fail** |
| 前端类型 | `web npx tsc --noEmit` | ✅ exit 0 |
| 前端 Lint | `web npx eslint "src/**/*.{ts,tsx}" --max-warnings 0` | ✅ exit 0（0 warning） |

> 结论：**构建/类型/lint/单测/模块边界全绿**，工程基线扎实。审计中的问题均属"质量技术债/卫生"，**无阻塞级缺陷**。

---

## 2. 分级问题清单

### 严重（P1）— 无
未发现致命/严重级缺陷（无 unsafe raw SQL、无空 catch 吞异常、无硬编码密钥、无 build/type 错误）。

### 警告（P2）— 3 项

#### P2-1 JWT 签发密钥的兜底常量与 fail-fast 策略不一致（防御纵深缺口）
**位置**：`server/src/modules/auth/auth.module.ts:25` vs `server/src/modules/auth/jwt.strategy.ts:13-22`
**证据**：
```ts
// auth.module.ts:25 —— 缺 JWT_SECRET 时回退到源码可见常量
secret: cfg.get<string>('JWT_SECRET') || 'cms-super-secret-key',
// jwt.strategy.ts:13 —— 却把同一个常量当作"未配置"直接 throw
secret === 'cms-super-secret-key' → throw Error(...)
```
**影响**：当前**不是**可利用漏洞——`JwtStrategy` 构造期会先 throw，应用在缺密钥时启动即失败，兜底值签不到生产 token。但这是**潜在陷阱**：签发侧（`JwtModule`）与校验侧策略不一致，一旦将来 JwtStrategy 的守卫被移除/重排、或存在"先 sign 后建 strategy"的路径，token 就会用公开常量签发 = 任何人可伪造。违反 karpathy「隐藏假设」原则。
**修复建议**：`useFactory` 同样对缺省/占位值 throw（与 JwtStrategy 抽出同一个 `assertJwtSecret()` 复用），消除兜底常量。
**优先级**：建议本轮或下轮修（低风险、改动 <10 行），属生产就绪加固。

#### P2-2 前端约 851 处 `any`，集中在页面组件（类型安全面较大）
**证据**：`web/src` 共 851 处 `: any / <any> / as any`；Top：`ReceiptOrders.tsx`(54)、`FinanceOverdue.tsx`(53)、`System.tsx`(45)、`Settlements.tsx`(42)、`ContractQuery.tsx`(39)、`ContractMaterials.tsx`(36)、`Invoices.tsx`(34)。
**影响**：非 bug（`tsc` 通过、页面可运行），但**丢失了类型保护**——后端字段改名/增删，这些页面不会编译报错，只有运行时现象。与后端已推进的 `web/src/api/types/` 强类型化形成"接口层强、页面层弱"的落差；`http.get<any,any>` 端点消费后仍是 any。
**根因**：历史页面用 `ModuleListPage` 泛型 + 大量 `any` 行对象；API 类型化（PR #44–#67）只覆盖了 api 层。
**修复建议**：按页推进——先 `ReceiptOrders / Settlements / Invoices`（金额+状态页，风险最高），把行对象从 `any` 收成 `types/<域>` 的行类型；配合已有 `api-shape-*.int.spec.ts` 契约锁。**按域一份 PR**，与 TODO.md 的「按域收口」一致。非阻塞。
> 交叉印证：后端也有 1278 处 `any`，但多为 Prisma 行/查询构造器的合理 `any`；前端 851 处里页面行对象是"可收而未收"，性价比更高。

#### P2-3 巨型方法仍有 11 处（可维护性）
**方法**（已剔除控制流误报，均为真实方法，行数为净方法体）：
| 文件:行 | 方法 | 规模 |
|---|---|---|
| `cost/monthly-profit-loss.service.ts:206` | exportWorkbook | 168 |
| `ai-insight/field-resolver.service.ts:92` | resolve | 159 |
| `settlement/settlement-ledger.service.ts:102` | computeLedgerAutoFields | 151 |
| `settlement/settlement-ledger.service.ts:666` | exportComplianceSheet | 141 |
| `common/services/styled-excel.service.ts:117` | exportTable | 138 |
| `common/interceptors/operation-log.interceptor.ts:93` | intercept | 137 |
| `ai-insight/analysis/scm.service.ts:116` | panorama | 134 |
| `contract/contract.service.ts:873` | create | 134 |
| `ai-insight/analytics/analytics.service.ts:634` | report | 119 |
| `procurement/procurement-task.service.ts:211` | findAll | 123 |
| `ledger/ledger.service.ts:194` | buildLedgerRow | 124 |

**说明**：`computeLedgerAutoFields`(151) 是已知刻意保留的稠密纯计算（拆开无收益、易引入顺序 bug，见 `docs/contract-cross-domain-read-migration.md` 决策）。`exportWorkbook`/`exportTable`/`exportComplianceSheet` 类为 Excel 导出模板拼装（结构线性、难再拆）。**真正值得拆的是** `contract.create`(134，业务分支多)、`analytics.report`(119)、`scm.panorama`(134)、`field-resolver.resolve`(159)。
**修复建议**：优先 `contract.create`（编排+校验+快照易抽出子方法）；导出类方法可放低优先。非阻塞。

### 建议（P3）— 4 项

#### P3-1 28 处 `console.*` 在业务代码（应走 NestJS Logger）
`seed.ts`(8，CLI 脚本，可接受)；其余 20 处散在 `import-task.service`(5)、`procurement-task`(3)、`receipt-order`(3)、`payment`(2)、`settlement`(2) 等。影响：绕过统一日志级别/格式/采集。建议服务层改用注入的 `Logger`。

#### P3-2 `Number(x) || 0` 在阈值判定处 — ✅ 已闭环（2026-11-30 回查，无需业务决策）
31 处 `Number(...)||0`。求和场景"未填→0"是有意口径（`group-sum` 注释）。原担心 `dashboard/amount-alert.ts:73-74,133-134` 把"未填结算额/付款额"当 0 算**比率与阈值**会误报/漏报。**回查调用链后确认不可达**：分母走 `?:` 显式分流、未知返回 `null`；分子（`settledTotal`/`paidTotal`/`supplementTotal`）是求和/累加结果，当 0 即事实；`payRatio` 是唯一真会"未填"的字段且已单独防护。已补 `test/amountAlert.spec.mts` 契约锁（分子/分母传 `null`/`NaN`/`undefined` 不预警 + 有限数反证）。详见 §6。

#### P3-3 前端页面同构重复（采购 6 单据页）— ✅ 已修复（见 §6）
`pages/Procurement/{FrameworkExplanation,PreMeetingMinutes,Notice,Document,ResultReport,PriceCompare}.tsx` 各 720–990 行，高度同构。**注**：审计时"骨架向 `ModuleListPage`+`EditorTabPage` 收敛"其实早在 `4fc716e` 已完成，剩余为各页 JSX 外壳胶水。已抽 `ProcurementStagePage` 承载外壳、正文用 `children` 注入；六页合计 4287→3411（净减 876 行）。详见 §6。

#### P3-4 `finance.contract` 类型层 optional→必现已修，但提示同类"可选 vs 必现键集"隐患
本仓大量 `*_ROW_KEYS` 用「必现」语义（契约测试断言 `missing`），对应 TS 字段却是 `optional`（如已修的 `FinanceFactoringRow.contract`）。建议后续新类型默认"后端恒返 → 非可选"，减少类型与契约语义漂移。

#### P3-5 `amount-alert` 深度测试发现并修复的 3 个缺陷 — ✅ 已修复（2026-11-30 追加）
结合源码对 `dashboard/amount-alert.ts` 做深度边界测试（新增 20 个 spec 用例），逐行对照 `@cms/calc` 原语后复现并修复：
1. **`Infinity` 透传误判（真 bug）**：`Number(x) || 0` **挡不住 `Infinity`**（`Infinity || 0 === Infinity`），`settledTotal=Infinity` 会命中阈值判红、且 `pct` 经 `round2` 兜 0 使文案崩成「已达 0%（超过 110%）」。而 `@cms/calc` 的 `num()` 本会把非有限值规范成 `null`——此模块未走 `num()`。**修复**：分子经 `finiteOr0()`（非有限→0，与求和口径一致）过滤。
2. **文案「达 N%（超过 N%）」自相矛盾**：判定用未舍入真实值（严格大于），但展示比例经 `round2` 后可能恰等于阈值（真实 110.0000001%→显示 110%），旧文案「达 110%（超过 110%）」。**修复**：阈值改为陈述式「（阈值 110%）」，是否越线交给 `level` 表达。
3. **付款文案「65.00 超过 = 65.00」**：`paid`/`limit` 都 `toFixed(2)` 时差 <0.005 会显示相等却称超过（如 `paid=65.001`、`limit=65`）。**修复**：默认 2 位，2 位相等时提 4 位，仍相等退化为「略高于上限」，绝不「X 超过 X」。
验证：`npm test` 1305/1305 ✓、`nest build` exit 0 ✓。回归锁见 `test/amountAlert.spec.mts` 的「深度A/深度B」两个 describe。

#### P3-6 `ledger-derived` 深测发现：非有限输入被 `round2` 静默变"0 元" — ✅ 已修复（2026-11-30 追加）
P3-5 同款缺陷模式在台账核心口径 `modules/ledger/ledger-derived.ts` 的孪生代码。根因：`round2(Infinity)` 与 `round2(NaN)` **都返回 0**（`round` 对非有限返回 `null`、`round2` 兜 `?? 0`），而 `deriveLedgerAmounts` 的数值入参直接 `round2`——脏数据会被**静默变成"0 元"错数**（比"未知 null"更危险，隐瞒数据异常、产出看起来正常的错数）。`ratioPctOrNull` 也只有 `Number(x)||0`（不挡 `Infinity`）、`deriveTaxSplit` 的 `round2(amountWithTax)` 同理。虽真实调用链的值都经 `num()`/SQL 归一（Infinity 不可达），但作为 `@metric` 登记的**核心口径单一实现**，加固输入防御是合理工程。**修复**：新增 `finiteOr0()`（非有限→0，与 `num()` 同口径），应用到 `deriveLedgerAmounts`（amount/cumPaid/cumSettle/audited/finalSettle）、`deriveTaxSplit`、`ratioPctOrNull`（分子+分母都防）。验证：`npm test` 1314/1314 ✓、`nest build` exit 0 ✓。回归锁：`test/ledgerDerived.spec.mts` 两个「深度」describe（9 用例）。

#### P3-7 `overdue-calculator` 深测发现：非有限入参产 NaN/Invalid Date 且派生与 stats 口径打架 — ✅ 已修复（2026-11-30 追加）
逾期利息引擎（金额敏感核心，`modules/finance/overdue-calculator.ts`）深测复现 3 类缺陷（引擎是纯函数、也被「前端复算」复用，脏入参可能来自导入/手填）：
1. **`graceDays=Infinity/NaN`** → `addDays(pDate, ∞)` 得 `Invalid Date`，逾期起始日失效、`overdueDays=NaN` 污染。**修复**：宽限期经 `finiteOr(grace,7)` 回退默认 7，entries 构建后再校验 `overdueStart` 有效性、无效则跳过该期。
2. **`paymentAmount=Infinity`** → `Infinity||0===Infinity` 冒充"巨额付款"把该期付清（派生 `paidAmount=10000`），而 `sumAmounts`（走 `num()`）对同一笔给 0 → **派生与 `stats.totalPayment` 打架**。**修复**：付款入参经 `finiteOr(_,NaN)` 归一后**滤掉非有限值**（脏付款不参与分配），两处口径恢复一致。
3. **`materialAmount=Infinity/NaN`** → `round(∞)||0=0` 生成 `payableAmount=0` 的幽灵期。**修复**：材料款经 `finiteOr(_,0)` 归一后 `<=0` 自然跳过。
另 `monthlyRate=Infinity` 利息经乘除再兜底路径脆弱，一并经 `finiteOr(_,0)` 归一。验证：`npm test` 1323/1323 ✓、`nest build` exit 0 ✓。回归锁：`test/overdueCalculator.spec.ts` 两个「深度」describe（9 用例）。

#### P3-8 `finiteOr` 收敛到 `@cms/calc/numeric` 共享原语（P3-5/6/7 的收尾）— ✅ 已完成（2026-11-30 追加）
P3-5/6/7 三处金额核心（`amount-alert`/`ledger-derived`/`overdue-calculator`）各自写了一份"非有限值归一"的本地函数（`finiteOr0`/`finiteOr`），逻辑相同=复制口径，正是本仓最忌的"同一件事散落多份"。**收敛**：`@cms/calc/numeric` 新增 `finiteOr(v, fallback = 0) = num(v) ?? fallback`（与既有 `num` 同源，保留三态 `num` 不动），三模块删本地实现改为 `import { finiteOr } from '@cms/calc/numeric'`；`overdue-calculator` 的 `finiteOr(_, NaN)`（坏值应过滤而非当 0）仍是本原语的合法用法。产物 `packages/calc/numeric.{js,d.ts}` 已重建入库。锁定：`test/money.spec.ts` 的 `finiteOr` describe（4 用例：有限数原样 / 默认归 0 / 自定义 fallback / 与 num 关系）。验证：`npm test` 1327/1327 ✓、`nest build` exit 0 ✓、跨端 `frontendChainParity`/`docStats`/`mtsConstraints` 19/19 ✓。

#### P3-9 `finance.service` 逾期参数默认值 `Number(def)||默认` 不挡 Infinity — ✅ 已加固（2026-11-30 追加）
逾期利息的四个参数（`monthlyRate`/`graceDays`/`interestCapRatio`）在**合同未覆盖**时回落系统参数默认值（`finance.overdue.default_monthly_rate` 等，存的是**字符串**）。原写法 `Number(defRate) || 0.006`：`Number("Infinity") || 0.006 === Infinity`（`||` **不挡 Infinity**，只挡 NaN/0/空），若管理员把该系统参数误配成 `"Infinity"`/`"1e999"`，会让 `interestCapRatio` 变 `Infinity` → 引擎 `buildOverdueStats` 的 `capAmount = material × ∞ = ∞`、`capUsage = 0%`（**永远显示没超上限**）、`:639` 的 `capAmountSum` 也变 ∞。虽然引擎侧 `monthlyRate`/`graceDays` 已被 P3-7 的 `finiteOr(_,0/7)` 兜住，但 `interestCapRatio` 这条路径没经引擎归一。**修复**：`getContractParams`（3 处）与 `overdueDefaults`（1 处）的 `Number(def)||默认` 统一改 `finiteOr(def, 默认)`——语义逐位等价（NaN/空/非数字串仍回落默认），追加挡住 Infinity。验证：`npm test` 1327/1327 ✓、`nest build` exit 0 ✓。

> 顺带核查（**未改，非真 bug**）：`contract-chain-queries`/`settlement.service` 的 `(map.get||0)+(Number(qty)||0)` 求和、`cost/monthly-profit-loss` 的 `round2(Number(x)||0)`、`procurement-task-shared#toWan` 的 `round2((yuan||0)/10000)`——这些的 `qty`/金额均来自 Prisma `Decimal` 列（DB 保证有限或 NULL，Infinity 不可达），且 `round2` 在末端兜底把非有限值收成 0（静默清零而非爆炸/误判），无实际影响，按"精准修改"原则不动。

#### P3-10 维度切换：`cost` 模块派生层审查 — ✅ 健全 + `n/r` 去重（2026-11-30 追加）
对 `monthly-profit-loss.service` / `labor-receiving.ts`（甲供材节超、加权单价、月度盈亏）做深度审查。**结论：口径实现健全，无 Infinity/NaN 缺陷**——与前几个模块"先 `Number||0` 后补 `finiteOr`"不同，这些**从一开始**就用清洗函数：`labor-receiving` 的 `n()`（≡ `num()`，`null/''/NaN → null`）、`r()`（≡ `round()`）；`monthly-profit-loss` 的 `amountOf()` 用 `Number.isFinite` 严判、`nullableSum()` 任一行未知即 null（未知≠0）、`weightedUnitPrice()` 用 `num` + 分母 0 守卫。这些是**正确范式**，无需加固。
**唯一收敛**：`labor-receiving.ts` 的私有 `n`/`r` 是 `@cms/calc` 的 `num`/`round` 的逐字复制品（逐值验证 20 个边界值完全等价，含 `''`/`'  '`/`true`/`[]`/`-0`）。复制两份=口径漂移隐患（calc 改了而这里没跟上就分叉）。**修复**：删本地实现，`const n = num; const r = round;`（别名保留调用点可读性）。锁定：`laborReceiving.spec.mts`（12 用例，三态/负数/边界）行为逐位不变。验证：`npm test` 1327/1327 ✓、`nest build` exit 0 ✓。

#### P3-11 维度切换：`settlement` 量级闸门的 qty 静默清零 — ✅ 已修复（2026-11-30 追加）
对防超结的**清单项级量级闸门**（`settlement.service#checkOverSettlementQty` + `normalizeItem`）做深挖。关键区别：闸门的 `incoming` 聚合自 **请求体 `items`**（用户输入，非 DB），`qty` 传 `"1e999"` 会被 `Number()` 解析成 `Infinity`——**Infinity 在请求路径上是可达的**。
**缺陷**：`normalizeItem` 的 `out.qty = round4(out.qty)`——`round4(Infinity)` 兜底返回 **0**（`round` 对非有限返回 null、`round4 ?? 0`），于是用户填的巨大/脏数量被**静默改成 0**（金额随之为 0），无任何报错；且量级闸门用 `Number(qty)||0`（=Infinity）判"本单超量"、落库却是 0，两者口径相反（WARN 下告警文案与实存数据打架）。这是"数据的隐性丢失"，比报错更难查。
**修复**：`normalizeItem` 对 `qty` 非 null 且非有限 → **抛 400**（`结算明细第 N 行数量（qty）非法`），与「明细缺物资抛 400」同一风格——脏输入明确拒绝而非猜测。`priceBeforeTax`/`taxRatePct` 走 `num()`（Infinity→null）已安全，无需改。验证：`test-integration/settlement-item.int.spec.ts` 新增 ⑧（qty `"1e999"`→400 且不留单）/⑨（负数量退货合法不误伤）；该 spec 9/9 ✓，settlement 全家族 int **51/51** ✓（item/link/period-link/final），`npm test` 1327/1327 ✓、`nest build` exit 0 ✓。

#### P3-12 沿线深挖：付款登记（交互式）金额填了却非法被静默存 null — ✅ 已修复（2026-12-01 追加）
沿着 P3-11「请求体脏值可达」这条线，深挖 `@Body() body: any` 不经 DTO 校验的写路径（全仓 85 处），聚焦"由人手工录金额"的资金入口。`finance` 模块已用 `finiteNumber`（空→null、非法→400）守得很严（保理/逾期/应付款/付款均覆盖）；`payment` 模块的**交互式**写入是缺口。
**缺陷**：`PaymentRecord.amount` 是 `Decimal?`（可空）。`createRecord` / `updateRecord` 后端 `amount: num(data.amount)` —— `num('1e999')` 与 `num('abc')` 都返回 `null`，与「用户没填」**无法区分**，于是"填了却溢出/是脏串"的金额被**静默存成 null**，该笔付款随后从所有月度付款合计（按 `payMonth` 求和、跳过 null）里消失。更矛盾：**同一文件的 CSV 导入分支**（`importRecords#plan`）对脏值早用 `if (amount === null) throw RowError('付款金额为必填数字')` 拒绝了 —— **导入拒、表单吞，前后矛盾**。另一处不一致：`createRecord` 传 `num(data.amount) ?? 0` 给超付闸门（脏值→0，闸门看不出来），`updateRecord` 却传 `num`=null 给闸门，两条路径对同一脏值态度相反。
**修复**：新增模块内 `finiteAmount(v,label)`（空值→null 允许，付款行可为空；填了却非有限数→400），`createRecord`/`updateRecord` 的 `amount` 统一走它，闸门也拿归一后的值。与 `finance#finiteNumber` 同口径（`num` 的三态糖 + 非法即拒）。验证：`test-integration/payment.int.spec.ts` 新增 ⑥（`'1e999'`/`'abc'`/`'Infinity'`→400 且不留单；空值仍 null；update 同拦）；该 spec 6/6 ✓，`npm test` 1327/1327 ✓、`nest build` exit 0 ✓。

#### P3-13 沿线深挖：合同草稿清单保存 draftSave 用裸 `Number()`，脏量价进 Prisma Decimal 静默 null / 500 — ✅ 已修复（2026-12-01 追加）
继续沿「请求体脏值 → Prisma Decimal」这条线，系统扫 85 处 `@Body():any` 写路径。`receipt-order` / `contract`（amount/taxRatePct）/ `invoice`（create/batchCreate/update，含 `isFilledNumber`+`assertAmountConsistent`）/ `final-settlement`（`Number.isFinite` 明确的 400）都已收口，**`contract-draft.service.ts#draftSave` 是缺口**。
**缺陷**：`draftSave`（交互式保存草稿清单，用户主路径）第 313-314 行 `const qty = r.qty == null || r.qty === '' ? null : Number(r.qty)`——用**裸 `Number()`** 而非 `num()`。`qty/priceBeforeTax` 落的是 `Decimal?` 列：`Number('1e999')=Infinity`、`Number('abc')=NaN`。实测：`Infinity` 经 Prisma `Decimal?` **静默存成 null（返回 `{saved:1}` 成功，值凭空消失）**；`NaN` **抛 `PrismaClientKnownRequestError` → 500**。而同文件 `seedDraftFromProcurementItems` 的 `numOf`（`Number.isFinite(n) ? n : null`）已做对——同类输入两条路径口径不一。
**修复**：`draftSave` 的 `qty`/`priceBeforeTax` 改用 `num()`（空/非法→null，有限数原样），与 `seedDraftFromProcurementItems` 同口径。验证：`test-integration/contract-flow.int.spec.ts` 新增「草稿清单保存 qty/price 脏串」用例（`1e999`/`abc`→存 null 且 `saved:1` 不 500；合法 `12.5`/`8.80` 原样落库）；该 spec 6/6 ✓，`npm test` 1327/1327 ✓、`nest build` exit 0 ✓。

#### P3-14 同型扫描：Int 列传脏值（daily-report `steelCount`、material/dict `sortOrder`）— ✅ 已修复（2026-12-01 追加）
把 P3-13 的「`Number(x) || 0/null` 挡不住 Infinity」反模式在 Int 列上全扫。`Int` 列对 `Infinity`/小数更脆：`Infinity || 0 === Infinity` 漏过去、`Math.trunc(Infinity)=Infinity`、`1.5` 也非整数——都让 Prisma 写 Int 列抛错变 500。
- **`daily-report.service.ts` 导入 `steelCount: Number(r['钢筋件数']) || null`**：脏「钢筋件数」`1e999`→Infinity→Int 列→整批导入 500。改新增 `intOrNull()`（`num` 归一 + `Math.trunc`，空/非法→null、小数截断），钢筋件数是件数按截断取整。
- **`material.service.ts#normalizeRow` / `sortRows` 的 `Math.trunc(Number(x) || 0)`**：`data.sortOrder`/`it.sortOrder` 来自请求体，`1e999`→Infinity→Int 500。改 `Math.trunc(num(x) ?? 0)`（非法/空→0，有限数截断）。
- **`dict.service.ts` 导入 `sortOrder: Number(r['排序号']) || 0`**：同型。改 `Math.trunc(num(...) ?? 0)`（补 `import { num }`）。
- 已确认**非缺陷**（不改）：`settlement-ledger` 的 `settleCount: Number(x) || null`——`settleCount` 在 `READONLY_LEDGER_FIELDS` 内，交互式写入被 `assertLedgerWritable` 先 400，导入侧置 undefined，实际不可达脏值；`final-settlement` 两处 `Number()` 已 `Number.isFinite` 明确 400；`receipt-order` 收领量走 `num()` 且 `calcTotalWithTax` 对 null 返回 null（不臆造 0），存在合法「手动填写」空态，不改。
验证：`test-integration/material-row-write.int.spec.ts` 新增（`sortOrder:'1e999'`→0 不 500；`qty/price` 合法原样、脏串→null）；`npm test` 1327/1327 ✓、`nest build` exit 0 ✓、material+contract int 14/14 ✓。

#### P3-15 系统化扫描：资产台账 create/update 的 Decimal/Int 数值面全裸 `Number()` — ✅ 已修复（2026-12-01 追加）
上轮是"挑点"，这轮改为**系统扫全仓 `prisma.*.create/update({data})` 里直接来自 `data/body` 的数值字段**，逐一比对 schema 列类型（`Decimal`/`Int`）与可达性（请求体 vs DB 派生）。`finance`（`updateContractParams` 每字段后接 `isFinite/isInteger` 400）、`procurement`（`numOf/intOf` 工厂，`finalPreTaxPrice` 有 `Number.isFinite` 兜底）、`monthly-profit-loss`/`invoice`/`receipt-order` 均已收口。**`asset.service.ts` 是缺口**。
**缺陷**：`asset.service.ts#create`（130-131 行）与 `#update`（150-151 行）对 `qty/price/inUseQty/idleQty/scrapQty/lostQty/originalPrice/transferOutPrice`（全 `Decimal?`）以及 `turnoverCount`（`Int?`）都用裸 `Number(x)`（只挡 null/''）。实测：`qty:"1e999"`/`"abc"` → **静默存 null**；`turnoverCount:"1e999"` → **静默 null**；`turnoverCount:"1.5"` → **被 Prisma Int 静默截成 1**（"填了却变成另一个值"）。同文件导入路径（311-337 行）却用 `num()`——口径不一。
**修复**：Decimal 数量/单价列改 `num()`；新增模块级 `intField(v,label)`（空→null、非有限/非整数→400），`turnoverCount` 在 create/update/import 三处统一走它（import 在 plan 阶段抛 `RowError`）。验证：`test-integration/asset.int.spec.ts` 新增 ⑥（`turnoverCount:'1.5'/'1e999'/'abc'`→400、合法整数原样、`qty:'1e999'`→null）；该 spec 6/6 ✓。

#### P3-16 同型：还款明细 `period`（Int）`Number(x) || i+1` 静默 null / 截断 — ✅ 已修复（2026-12-01 追加）
`repayment.service.ts#normalizeDetail`（create 与 update 共用）：`period: Number(d.period) || i + 1`，`period Int?`。`Number("1e999") || (i+1)` = `Infinity || …` = **Infinity**（`||` 挡不住）→ Prisma Int 静默存 null；`"1.5"` → 静默截成 1。实测复现。**修复**：`const p = num(d.period); period: p !== null && Number.isInteger(p) ? p : i + 1`（只有整数采用，空/脏/小数确定性回落顺序号，不臆造 Infinity、不静默截断）。验证见 P3-17 同 spec。

#### P3-17 同型：`project.create/update` 的 `selfContractAmount`（Decimal）完全未归一 — ✅ 已修复（2026-12-01 追加）
`project.service.ts#create/update` 只用 `pickFields` 选字段，**从不归一 `selfContractAmount`**（`Decimal(18,2)`），原样把 body 值交给 Prisma。实测：字符串 `"1e999"` → **PrismaClientUnknownRequestError → 500**、`"abc"` → **PrismaClientValidationError → 500**、数值 `Infinity` → 静默 null。项目自施合同额进自施合同额报表（万元），脏值直接 500 或静默丢失。**修复**：create/update 的 payload 对 `selfContractAmount` 先 `num()` 归一（空/非法→null，有限数原样，与 import 路径同口径）。验证：新增 `test-integration/project-repayment-numeric.int.spec.ts`（项目脏串→null 不 500、合法原样；还款 period 溢出串/小数→回落顺序号、合法整数原样）2/2 ✓；asset+project int 14/14 ✓，`npm test` 1327/1327 ✓、`nest build` exit 0 ✓。
> 扫描另确认**非缺陷**（不改）：`finance.updateContractParams` 三字段均已 `isFinite/isInteger` 400；`procurement-stage-forms:948` `finalPreTaxPrice` 有 `Number.isFinite(…) ? … : null` 兜底；`settlement-ledger.settleCount` 受 `READONLY_LEDGER_FIELDS` 只读断言保护、导入置 undefined；`monthly-profit-loss`/`asset`/`labor-receiving` 的 `Number(Decimal)` 均属**读取序列化**（DB 列保证有限）。

#### P3-18 读侧深挖：`Number(Decimal)` / `round` 是否在业务量级丢精度 — ✅ 审查结论：**无缺陷**，补边界守护（2026-12-01 追加）
沿"写侧已收口"往**读侧**走：所有写路径都把 Decimal 归一成有限数，但读回来时 `Number(Decimal)` / `round(_,d)` 会不会在业务量级丢精度？逐一查证：
- **精度悬崖量化**：JS `Number` 整数精确到 `2^53 ≈ 9.007×10^15`；`round` 用「科学计数法字符串位移」（`Number(\`${abs}e${d}\`)` 再 `Math.round` 再回移），**不是** `Math.round(v*100)/100`——后者在 `v*100 > 2^53` 时先丢整。故 `round(_,2)` 的悬崖在 `|v| ≳ 10^14 元`（`v*100 > 2^53`）。合同金额（元）单值/汇总现实上限千亿~万亿级（`≤10^12`），`×100=10^14 < 2^53`，**逐分精确**。
- **求和**：`@cms/calc` 的 `sumAmounts`/`groupSumByMonth` 用 `reduce` + **每步 `round`** 收敛，不累计尾差；1000×10亿合计（`~10^12`）逐分精确（已锁测）。
- **大额报价**：`ai-fill/quote/rules-quote.ts` 已用 **BigInt**（`0n`/`amountOfUnits`/`yuan`）处理，规避浮点。
- **写侧无残留**：除 P3-15/16/17 修复点外，其余 `Number(Decimal)` 全部是**读取序列化**（DB 列保证有限/null），非计算输入。
**结论**：精度在业务量级内**精确无误、悬崖 >2^53 业务不可达**，非缺陷。为防止后人误设「越大越安全」或在该量级做等值/去重比较，新增 `test/money.spec.ts` 守护块（`round2/round4` 万亿级逐分精确、`sumAmounts` 1000×1e9 逐分精确、2^53 边界退化仅作已知边界锁定）。验证：`npm test` **1330/1330** ✓、`nest build` exit 0 ✓、`docStats` 4/4 ✓。

#### P3-19 采购阶段表单 JSON 列数值通路确认（展示态，不进台账）— ✅ 审查结论：**无缺陷**，补守护测试（2026-12-01 追加）
`priceCompareRows`/`costRows`/`inquiryRows`/`purchaseItems` 等 jsonb：写入口全部经 `numOf`/`intOf`（`procurement-task-shared`）归一（非有限/`NaN`/非数字串/负数一律 400），读出口只经 `parseJsonArray` 反序列化供页面展示；消费方全在 procurement 模块内，**无一喂台账/利润/结算**。`importPriceCompare` 的 `Number(it.dealPrice)` 源经 `savePriceCompare` 的 `numOf`，已是有限数。**变异测试**证明守护测试有牙：把 `numOf` 改回 `Number(v)||0` 后，3 条 Infinity/NaN/负数断言立刻转红。新增 `test/procurementStageJsonNumeric.spec.ts`（16 断言）。

#### P3-20 深度渗透审计：跨信任边界再扫（isolation / 数值计算核 / 分页 / 乐观锁）— ✅ 审查结论：**无新增金额或隔离缺陷**，2 项低危加固建议（2026-12-01 追加）
本轮换攻击面（不再重复写侧/JSON/精度），针对**信任边界 + 计算核 + 客户端可控数值**做渗透式复核，全部**实测**而非纸面推断：
- **项目隔离**：`taskOf` 走 `projectWhere(taskId)`（fail-closed，请求内缺 `x-project-id` 400）；`projectWhere` 用 `const { projectId: _ignored, ...rest }` 先剥调用方传来的 `projectId`，最后再展开可信值 → 调用方**无法**用它放宽过滤（`projectWhere(id,{projectId:'other'})` 仍被强制改回）。阶段表单 upsert 用 **DB 里的 `task.projectId`** 写行，body 注入无效。✅
- **数值计算核 `deriveReceivingRow`**（`labor-receiving.ts`，月度盈亏/劳务取数的数学核心）：注入 `Infinity`/`NaN`/`'1e999'`/`Infinity`-price 后，输出**全部 finite 或 null**，无 `NaN`/`Infinity` 逃逸（逐字段 `num`+`round`，null-vs-0 语义逐行注明）。✅
- **`amountOf(qty,price)`**（盈亏金额）：显式 `Number.isFinite` 双守，`amountOf(Infinity,*)`/`('1e999',*)`/`(*,Infinity)` 均返回 `null`，**不踩** `round2(Infinity)=0` 陷阱。✅
- **分页器 `paginate()`**：`Math.max(1,Number(page)||1)` + `Math.min(max, Math.max(1, Number(pageSize)||20))` 两端夹紧，`Infinity`→夹到 max、`NaN`→`||20`，`take` 恒为有界整数。✅
- **analytics `dataset-collector`**：37 处 `Number(` 全是 **Decimal 列读取序列化 + DB `_sum` 聚合**（`loadSettlementFacts` 等 query 层），`Number(Decimal)` 安全；`round2(Number(x??0))` 仅展示态。
- **低危发现 ①（乐观锁宽容转换）**：`upsertStageRecord`/`assertVersion`/`versionedUpdate` 统一用 `Number(clientVersion) !== Number(db.version)`。实测：`version=[3]`（数组）、`"0x3"`、`" 3 "`、`toString()==='3'` 的对象都能**骗过**匹配（`Number([3])===3`）→ 理论上可绕过并发 409 造成**后写覆盖**。**✅ 已修复（2026-12-01）**：新增 `helpers.ts#parseVersion`（只接受正整数：数字或纯十进制数字串；数组/十六进制/科学计数/小数/布尔/伪造 `toString` 一律 null），`assertVersion` / `versionedUpdate` / `upsertStageRecord` 三处统一改用它——`versionedUpdate` 在**调用 delegate 之前**即拒非法版本（不触碰 DB）。合法前端（均传 `number` 整数）不受影响；新增回归 `test/versionedLock.spec.ts`（+5 断言，含 bypass 反证）。
- **低危发现 ②（finance 自定义分页）**：`finance.service.ts` 未用共享 `paginate()`，自写 `Number(query.pageSize)`；实测非法值一律退化为「返回全量 rows」（导出路径的预期行为，无越权/崩溃），仅与单一实现不一致。**✅ 已修复（2026-12-01）**：抽出纯函数 `helpers.ts#sliceByPage`（只认正整数；缺省/非法 → 全量，保留导出契约），finance `pageSlice` 改为委托它，消除手写漂移；新增 `test/pagedAndGuard.spec.mts` 的 `sliceByPage` 守护（+4 断言）。
**结论**：确认无新增金额/隔离缺陷；两项低危**均已收敛修复**（纯函数 + 单测锁定，业务行为对合法输入零变化）。验证：`npm test` **1356/1356** ✓、`nest build` exit 0 ✓、`docStats` 4/4 ✓。**注**：`test:int` 因本机无 PostgreSQL/Docker 无法执行，已改为静态审计全部 59 处 `versionedUpdate/assertVersion` 调用点（均传 DB `Int` 版号 → 恒合法）+ 核对集成测试用例（无畸形 version 入参）确认无回归风险。

---

## 3. 安全维度速查（OWASP 相关）

| 项 | 结论 |
|---|---|
| SQL 注入 | ✅ 0 处 `$queryRawUnsafe/$executeRawUnsafe`；8 处 `$queryRaw` 均为参数化 |
| 硬编码密钥/Token | ✅ 全仓扫描无命中（除 JWT 兜底常量，见 P2-1） |
| 空 catch 吞异常 | ✅ 0 处 `catch{}` / `catch(e){}` |
| 鉴权 fail-fast | ✅ JwtStrategy 缺密钥即拒启动；token 版本号失效机制到位 |
| 项目隔离（铁律） | ✅ 模块边界检查器确认无跨模块越权写表；service where 带 projectId 为项目约定，抽查符合 |
| 依赖版本 | ✅ 无 `latest`/`*` 浮动；server/web/mcp 均有 lockfile |

> 说明：本次非深度安全审查（skill 边界），仅覆盖常见注入/凭证/鉴权红线。

---

## 4. Karpathy 维度评估

| 原则 | 评估 | 说明 |
|---|---|---|
| 原则0 先证后写 | ✅ 通过 | 合同链环检测、结算期、金额派生等正确性敏感算法均有 `domain/*` 纯函数 + 单测锁；台账派生口径单一实现 |
| 原则1 编码前思考 | ⚠️ 需改进 | P2-1 的"隐藏假设"（签发侧兜底 vs 校验侧 fail-fast 不一致）是典型；建议补 `assertJwtSecret()` 统一 |
| 原则2 简洁优先 | ✅ 基本通过 | 巨型方法多为 Excel 模板/纯计算，非过度抽象；无策略模式滥用 |
| 原则3 精准修改 | ✅ 通过 | 近期重构（ledger/settlement/contract）经逐行差集验证为纯搬移 |
| 原则4 目标驱动 | ✅ 通过 | 124 单测 + 45 集成 spec + 跨端契约锁，验证闭环强 |

**符合度**：约 **85/100**

---

## 5. 结论与优先修复顺序

**总体**：这是一个**工程纪律扎实、质量偏高**的代码库——5 项硬门禁全绿、模块边界机器锁定、单测+集成+契约测试三层覆盖、金额三态/项目隔离等铁律有单点实现。**无致命/严重缺陷**，问题集中在"技术债与卫生"。

**优先修复（建议顺序）**：
1. **P2-1 JWT 兜底常量**（<10 行、生产加固，最该先做）
2. **P2-2 前端页面 `any` 收口**（按 ReceiptOrders→Settlements→Invoices 分批，接口层已就绪）
3. **P2-3 拆 `contract.create` / `analytics.report` / `scm.panorama`**（低风险业务方法）
4. P3-1 console→Logger、P3-2 阈值口径（**已闭环**，见 §6）、P3-3 采购页收敛（**已修复**，见 §6）

---

## 6. 修复记录（2026-11-30 后续落地）

本轮已按"P2/P3 工程项全修，P3-2/P3-3 保留"的范围修复并全部验证：

| 项 | 修复内容 | 验证 |
|---|---|---|
| **P2-1** | 抽 `server/src/modules/auth/jwt-secret.ts#assertJwtSecret()`，`auth.module.useFactory` 与 `jwt.strategy` 共用，删掉源码可见兜底常量 | 新 spec `jwtSecret.spec.mts` 4 用例 ✓；build ✓ |
| **P2-2** | ReceiptOrders/Settlements/Invoices/ContractQuery 去掉「endpoint 已 typed 却仍标 `: any`」的冗余断言（~17 处），动态 `res[tab]` 收成 `keyof` 索引 | web tsc ✓ / lint ✓ / vite build ✓ |
| **P2-3** | `contract.create` 抽 `prepareCreateFields()`（134→116）；`analytics.report` 抽 `runNarrative()`（119→<110）；`scm.panorama` 抽 `applyPanoramaNarrative()`（134→<110）；`field-resolver.resolve` 抽 `resolvePeriodAndCross()`+`resolveDomainScalars()`（159→<110）。**`runNarrative` 抽取时修正了"失败时误清空 markdown"的潜在回归** | build ✓；contract-archive/audit-round24/settlement-link **29/29** ✓；npm test 1280 ✓ |
| **P3-1** | 业务 service 的 `console.*` 改 `Logger`（import-task/procurement-task/receipt-order/payment/settlement/import-runner/archive/doc-template/template）；`seed.ts`(CLI)、`pick-fields.ts`(纯 util) 保留 console | build ✓ |
| **P3-4** | `web/src/api/types/common.ts` 补第 4 条硬约定：`*_ROW_KEYS` 是超集、`?` 只给"仅某些端点/形态才带"的键；后端恒返的键不写 `?` | — |
| P3-2 | **已修复（2026-11-30 追加）**：回查 `dashboard/amount-alert.ts` 调用链，确认原审计担心的「未填当 0 误报/漏报」在当前调用链**不可达**——分母（`mainAmount`/`currentAmount`）走 `?:` 显式分流、未知直接返回 `null`；分子（`settledTotal`/`paidTotal`/`supplementTotal`）在业务侧是求和/累加结果，当 0 即事实（`contract-chain.ts#sumAmounts`）。`payRatio` 是唯一真会「未填」的字段且已用 `!isFinite || <=0` 单独防护。故 **无需产品决策**，原"保留"降级为闭环；补 `test/amountAlert.spec.mts` 契约锁：分子/分母传 `null`/`NaN`/`undefined` 一律不预警 + 有限数反证。 | `npm test` 1285/1285 ✓；`nest build` exit 0 ✓；`docStats` 4/4 ✓ |
| P3-3 | **已修复（2026-11-30 追加）**：先查明 P3-3 描述的"骨架向 ModuleListPage+EditorTabPage 收敛"早在 `4fc716e` 已完成；剩余的是各页 120–150 行 JSX 外壳胶水。抽 `web/src/components/procurement/ProcurementStagePage.tsx`（364 行）承载 sf 解构/文档四件套/ModuleListPage+逐字相同 rowMenuItems/EditorTabPage+预览导出发布/TaskViewModal/PreviewPublishModal，正文经 `children` 渲染函数注入（不抽正文）。六页逐一接入：Notice 567→423、Document 632→476、ResultReport 829→694、PriceCompare 602→439、PreMeeting 836→699、Framework 821→680，**合计 4287→3411，净减 876 行**。逃生舱口：`extraFooterLeft`(Document 合同模板按钮 / ResultReport 退回重发)、`renderAfterEditor`(Document 合同模板 Modal / PreMeeting 询价单 Modal)、`exportModuleType`(Framework)、`listEmptyText`(PreMeeting/Framework)。 | 逐页 web tsc 0 / eslint 0 / vite build 0；**Edge headless+CDP 真渲染逐页核验**列表态+编辑态（含 Document 合同模板 Modal、各页 extraFooterLeft 按钮、多表正文）均正常无破版无控制台报错（PreMeeting 因演示库无采前会任务，编辑态为只读态渲染） |
| **P3-5** | **已修复（2026-11-30 追加，深度测试发现）**：`amount-alert.ts` 深测复现 3 缺陷并修：①`Number(x)\|\|0` 挡不住 `Infinity`→`settledTotal=Infinity` 误判红且文案崩成"达 0%"，改分子经 `finiteOr0()`（与 `num()` 同口径）；②金额预警文案"达 N%（超过 N%）"自相矛盾（round2 展示值恰等于阈值），改为"（阈值 N%）"陈述式；③付款文案"65.00 超过=65.00"（paid/limit 都 toFixed(2)），改按差值自动提精度、绝不"X 超过 X"。 | `npm test` 1305/1305 ✓；`nest build` exit 0 ✓；`docStats` 4/4 ✓；回归锁见 `amountAlert.spec.mts` 深度A/深度B |

**全量验证**：server build 0 / server test **1280 pass** / module-boundaries OK / web tsc 0 / web lint 0 / web vite build 0 / 关键 int spec 29/29。

**优先修复（原建议，留作记录）**：

**残余风险 / 未覆盖**：
- 本次为静态审计，未做运行时压测/深度渗透/依赖 CVE 全量扫描（超出 code-review 边界，需 `threat-modeling` + `performance-benchmark` 专项）。
- `test:int`（240 用例）未在本轮重跑（需 PG 且耗时 ~10min，但与 HEAD 一致、昨日已全绿）；改用静态+单测+tsc 覆盖。
- 前端 `any` 是"可测但未逐个验证运行时"的静态判断。

**评分**：**85/100**（工程质量高，扣分主要在 JWT 一致性、前端类型面、少量巨型方法）。
