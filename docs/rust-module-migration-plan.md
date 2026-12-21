# 逐模块 Rust 迁移方案（rust-anything analyze 路线）

> 输入：`rust-anything analyze . --include '**' --json`（`rust-anything/analyze@1`，2026-12-19 采样）
> 覆盖：9 个包 / 567 源文件 / 92,161 行 / 117 个迁移单元。
> 前置阅读：[rust-wasm-migration-plan.md](rust-wasm-migration-plan.md)（已落地的 P1/P2 试点：`@cms/calc` + CSV，现有 `rust/cms-calc`、`rust/cms-csv`）。

## 0. 这份方案是什么、不是什么

- 它是 **rust-anything 的排序化迁移计划**：每个模块该不该迁、迁哪一块、按什么顺序、用什么桥接方式、怎么验收。
- 它**不是**「把 33 个 NestJS 模块全部改写成 Rust」的计划。`analyze` 的结论是：**绝大多数单元是 caution/blocked**，
  因为它们是 Prisma + NestJS 装饰器的 CRUD service（依赖 45 处 `@nestjs/common`、`class-validator`、`exceljs` 等），
  跨不过 N-API 边界。**纯业务口径函数（domain + 规则文件）才是候选**。
- 与既有方案的关系：既有方案已把 `@cms/calc` 的纯函数子集和 CSV 解析迁完（P1/P2 完成）。
  本文覆盖**剩下的 33 个业务模块**（`server/src/modules/*`）及周边包（`web`、`mcp`、`server/src/domain`）。

## 1. 总览（analyze 结果）

| Ready | Caution | Blocked | Keep（留在 TS） |
| ---: | ---: | ---: | ---: |
| 56 | 42 | 2 | 17 |

`start_here`（runtime 顺序前 10）：

1. `packages/calc/money.js` → `packages/calc/procurement-status.js` → `packages/calc/numeric.js`
2. `server/src/modules/ai-core/agent/` — 93 行，优先级 79，**唯一进入 start_here 的业务模块子单元**
3. `packages/calc/src/money.ts` → `server/src/modules/ai-core/dataset/` → `mcp/src/resources.ts` → `mcp/src/prompts.ts` → `mcp/src/context.ts` → `web/src/plugins/generated/`

> 注：`packages/calc/*` 的 .js 是既有 wasm 产物的胶水层（`packages/calc/wasm/*/cms_calc.js`），已由既有方案处置；
> 本文聚焦 **业务模块**。

## 2. 33 个业务模块的归类判据

用两条尺子给每个模块定档（数据来自 analyze 的 `status` / `readiness` / `risks`）：

- **R（可迁单元 ready）**：只依赖可桥接的纯函数，`readiness ≥ 50`，有直接测试 → 可走 `bridge → record → diff → gate`。
- **C（caution）**：能迁，但有风险（string-offsets / regex-syntax / date-parsing / intl / async / dynamic-typing）
  或依赖 import cycle，需先解依赖或只在纯子文件上做小切片。
- **B（blocked）**：被 import cycle / 未找到 crate 的依赖卡住 → 先解阻塞，或把该依赖隔离在数据接口后面。
- **K（keep）**：UI/编辑器类 → 留在源语言（`web/src/pages`、`web/src/components` 等）。

### 2.1 analyze 的分组陷阱（必须知道）

`analyze` 按 **import cycle 合并**成一个 unit，所以 33 个模块里有 6 个被并进别人的桶：

| 被并入的模块 | 落进哪个 unit | 该 unit 状态 |
|---|---|---|
| `auth`、`notification` | `server/src/common/` | blocked |
| `system` | `server/src/constants/` | caution |
| `procurement` | `server/src/modules/contract/` | caution |
| `receipt-order`、`settlement` | `server/src/modules/invoice/` | caution |

也就是说：**`analyze` 的 117 个 unit 里只有 27 个模块桶**。做逐模块判断时，要按「module 目录」而不是 unit id 看。

## 3. 逐模块表（33 个业务模块）

列含义：`loc`=模块代码行；`状态`=analyze 的 bucket 状态（`合并`=并入别人的桶，见 §2.1）；`纯函数占比`=无 Prisma 引用的行占比（源码扫描）；`首迁候选`=该模块里最像纯函数、最该先试的文件。

| 模块 | loc | 状态 | 纯函数占比 | 首迁候选 | 结论 |
|---|---:|---|---:|---|---|
| `ai` | 419 | ready 1 | 100% | `ai.controller.ts`（627 行 controller，见 note） | **R 但谨慎**：见 §5 注 |
| `ai-core` | 3036 | caution 2 + ready 2（4 单元） | 93% | `agent/agent-framework.ts`(93)、`dataset/dataset-registry.ts`(319)、`common/money.ts` | **C，优先**：唯一有 ready 子单元的 ai 模块 |
| `ai-fill` | 3603 | caution 4 | 71% | `quote/rules-quote.ts`(695)、`fulfillment/rules-fulfillment.ts`(569) | **C**：规则文件是纯函数富矿 |
| `ai-insight` | 10670 | caution 4 + ready 2（6 单元） | 59% | `alerts/rules-operations.ts`、`anomaly/anomaly-score.ts`、`intent/intent-rules.ts` | **C**：最大模块，先做 alerts/intent 的 ready 子单元 |
| `archive` | 606 | caution 1 | 32% | `archive-naming.ts`(166) | **C**：只需看 naming 纯函数 |
| `asset` | 488 | caution 1 | 30% | —（全是 service） | **C**：低优先，纯函数薄 |
| `auth` | 623 | 合并→`common`(blocked) | 68% | `login-throttle.ts` | **B**：被 common 的 cycle 卡住 |
| `contract` | 5254 | caution 1（含 procurement） | 34% | `contract-decimals.ts`、`pay-ratio.ts`、`supplement-delta.ts` | **C**：大且混，先拆纯子文件 |
| `cost` | 1322 | caution 1 | 24% | `labor-receiving.ts`(173) | **C**：纯函数少 |
| `daily-report` | 731 | caution 1 | 31% | — | **C**：低优先 |
| `dashboard` | 513 | caution 1 | 34% | `amount-alert.ts`(173) | **C**：amount-alert 可试 |
| `dict` | 539 | caution 1 | 32% | —（无 export function） | **C**：字典 CRUD，不迁 |
| `doc-template` | 497 | caution 1 | 57% | `doc-excel.ts`(189) | **C**：doc-excel 有 exceljs 依赖 |
| `file` | 246 | **ready 1** | 60% | — | **R**：小模块，可直接桥接 |
| `final-settlement` | 627 | caution 1 | 54% | — | **C** |
| `finance` | 1396 | caution 1 | 47% | `overdue-calculator.ts`(296)、`overdue-summary.ts`(140) | **C，高价值**：逾期利息是纯函数引擎（文件头明说「纯函数，无副作用」） |
| `invoice` | 4259 | caution 1（含 receipt-order/settlement） | 36% | — | **C**：被合并的桶 |
| `labor` | 541 | caution 1 | 69% | `labor-letter.ts`(156) | **C** |
| `ledger` | 632 | caution 1 | 47% | `ledger-derived.ts`(232) | **C，高价值**：ledger-derived 是派生算式 |
| `material` | 946 | caution 1 | 30% | — | **C** |
| `notification` | 112 | 合并→`common`(blocked) | 61% | — | **B**：最小模块，可等 common 解阻塞 |
| `other-project` | 288 | **ready 1** | 46% | — | **R** |
| `payment` | 398 | caution 1 | 30% | — | **C** |
| `payment-procedure` | 227 | **ready 1** | 49% | — | **R** |
| `procurement` | 3598 | 合并→`contract`(caution) | 26% | `procurement-task-shared.ts`(195)、`clause-snapshot.ts` | **C**：被合并桶，纯占比低 |
| `project` | 443 | **ready 1** | 44% | — | **R** |
| `receipt-order` | 1361 | 合并→`invoice`(caution) | 24% | — | **C** |
| `repayment` | 320 | **ready 1** | 42% | — | **R** |
| `settlement` | 3016 | 合并→`invoice`(caution) | 30% | `settlement-from-daily.ts`(216)、`settlement-ledger-auto.ts`(167) | **C**：大模块，纯子文件有限 |
| `subcontractor` | 345 | **ready 1** | 43% | — | **R** |
| `supplier` | 388 | **ready 1** | 47% | — | **R** |
| `system` | 785 | 合并→`constants`(caution) | 43% | — | **C** |
| `template` | 612 | caution 1 | 34% | — | **C** |

> 上表「纯函数占比」为粗筛（无 `PrismaService`/`$transaction`/`this.prisma` 引用的行/总行），只用来排序，不等于可迁移。
> 真正该迁的判据是 analyze 的 `status`，其次是 `readiness`。

## 4. 三条迁移路线（沿用既有方案 §0 的取舍）

1. **进程内共享库（wasm-bindgen / napi-rs）** — 主线，适用于 `server/src/modules/*` 的纯函数。
   - 纯函数、标量边界、可差分验证 → 可走 `bridge` → `record` → `diff` → `gate`。
   - analyze 给的桥接方式：业务模块几乎全是 **napi-rs**（Node 侧）；只有 `web` 侧才需要 wasm-bindgen。
2. **Rust 微服务（Axum）** — ❌ 不用（既有方案 §0.1 已判定收益/成本最差）。
3. **保持 TS 主干** — ✅ 默认姿态：在 profiling 证明瓶颈前，**不迁**。

**关键结论：本仓库的 33 个业务模块整体是「route 3（保持 TS）」，只有 §5 列出的纯函数切片值得进 route 2。**

## 5. 迁移顺序（分波）

### Wave 1 — 已 ready 的小模块（先做，风险最低）

analyze 判 **ready** 的单模块单元共 8 个：`file`、`project`、`other-project`、`repayment`、`subcontractor`、`supplier`、`payment-procedure`、`ai`。

- 前 7 个每个 200–450 行，跨单元依赖少，analyze 判 **ready**，可直接试。
- `ai` 虽 ready（readiness 65）但只有 `ai.controller.ts` 一个 627 行的 controller（exports 2、bridgeable 1），是 HTTP 壳 → **先不动它**。
- 做法：`rust-anything bridge <repo> <unit-id> --end-state scaffold` → `record` → 写 `src/port.rs` → `build` → `diff` → `gate`。

> ⚠️ 关键前提：这 7 个桶是 **模块级 unit**，主要成员是 NestJS service（**`exports` 多，`bridgeable` 只有 1–4 个**）。
> analyze 的 `bridgeable < exports` 说明大多数导出跨不了桥（依赖注入的 class / 回调）。
> 实做时要**先用 `rust-anything bridge` 看它实际能桥接的导出**；对不能桥接的，改为「只迁其中真正的纯函数子文件」。

### Wave 2 — 纯函数富矿（高价值，先做候选子文件）

| 模块 | 首迁候选（文件） | 判据 |
|---|---|---|
| `finance` | `overdue-calculator.ts` + `overdue-summary.ts` | 文件头写明「纯函数，无副作用，便于单测与前端复算对照」；逾期利息引擎（DAYS360 等） |
| `ledger` | `ledger-derived.ts` | 派生算式（232 行） |
| `ai-core` | `agent/agent-framework.ts`(ready) / `dataset/dataset-registry.ts`(ready) / `common/money.ts` | 有 2 个 ready 子单元 |
| `ai-fill` | `quote/rules-quote.ts`、`fulfillment/rules-fulfillment.ts` | 规则纯函数（695/569 行） |
| `ai-insight` | `alerts/rules-operations.ts`、`intent/intent-rules.ts`、`anomaly/anomaly-score.ts` | 2 个 ready 子单元；规则纯函数 |
| `archive` | `archive-naming.ts` | 命名纯函数 |
| `dashboard` | `amount-alert.ts` | 阈值告警纯函数 |
| `labor` | `labor-letter.ts` | 单据纯函数 |

### Wave 3 — 解阻塞再谈

`auth` / `notification` → 卡在 `server/src/common/`（blocked：import cycle + 找不到 crate 的 `@node-rs/bcrypt`）；
`system` → 卡在 `server/src/constants/`（caution，import cycle）；
`procurement` → 卡在 `contract` 桶；`receipt-order` / `settlement` → 卡在 `invoice` 桶。

**这些不在本轮动手**，直到 §6 的阻塞项解决。

### 不迁（keep）

`web/src/pages/*`、`web/src/components/*`、`web/src/api/*`（blocked：139 个导出不能跨桥）、`web/src/router.tsx` 等 17 个 unit → 留在 TS。

## 6. 阻塞项与风险（analyze 原始数据）

### 6.1 全局阻塞（blocked，2 个 unit）

- `server/src/common/` — 64 文件 3352 行，**blocked**：`parseCsv` 定义两次（重名）；import cycle；`@node-rs/bcrypt` 无 crate。
- `web/src/api/` — 139 导出不能跨桥。

### 6.2 高频风险（按出现次数，全仓 117 单元聚合）

- `async` 4122、`dynamic-typing` 3266 —— analyze 判 caution 的主因：async/await 遍布 service，**跨不了同步 N-API 边界**。
- `exceptions` 1189、`string-offsets` 572（JS 字符串按 UTF-16 下标/切片，Rust string 是 UTF-8 字节偏移）、`ordered-collections` 547（JS 对象/Map 键序）。
- `date-parsing` 329、`callbacks` 268、`regex-syntax` 207（JS 正则有 lookaround/反引用，Rust `regex` 不支持，需 `fancy-regex`）、`number-semantics` 203、`clock-and-random` 168。
- 另有 `intl` 等 intl 语义在 Rust 无等价物。

### 6.3 未找到 crate 的依赖（analyze `dependencies` fit=unknown）

`@nestjs/common`(45 处)、`class-validator`(20)、`@nestjs/platform-express`(15)、`exceljs`(11)、`@nestjs/core`、`@node-rs/bcrypt`、`@modelcontextprotocol/sdk`、`@nestjs/config`、`@nestjs/passport`、`class-transformer`、`jszip`、`pdf-lib`、`@nestjs/jwt`。

→ 这些都是 **框架/IO 层**，**不找替代 crate**：它们不在 Rust 里重写，留在 NestJS；只把纯函数切片过桥。

## 7. 每个可迁单元的标准流程（rust-anything 的 5 步）

```sh
rust-anything next <crate> --json                     # 下一步建议（先看 argv / review_required）
rust-anything bridge <repo> <unit-id> --end-state scaffold
rust-anything record <crate>                          # 原函数行为 → cases.jsonl
rust-anything build <crate> && rust-anything diff <crate>   # 必须 N/N
rust-anything gate <crate>                            # 定义完成（fmt/clippy/test/unsafe/unwrap/大小）
```

验收门禁（gate 硬性）：fmt、clippy `-D warnings`、cargo test、无 `unwrap/expect/panic!`（原函数返回错误的）、
每条 recorded case 通过、行数 ≤ 原 × 3 + 50、每个导出都在。

## 8. 建议的下一步（需要你拍板）

1. **先确认走哪条**：本方案建议「纯函数切片 + route 2」，**不整体重写**。你同意的话，
   从 Wave 1 的 `file` 模块开第一刀（最小的 ready 单元）。
2. **每个单元的 `--end-state`** 要先定：`replace`（Rust 替换原实现）/ `bindings`（长期经绑定调用）/ `scaffold`（临时，切完删）。
3. **是否先做 profiling**：既有方案 §0.3 的纪律仍适用 —— 没有实测瓶颈前不推大范围迁移。
4. 全量 analyze 数据已随文档落在 `docs/`（JSON 390 KB + MD 42 KB），是否要把它们提交入库由你定。

---

*数据文件：[rust-analyze-2026-12-19.json](rust-analyze-2026-12-19.json)（`rust-anything/analyze@1` 全量）/ [rust-analyze-2026-12-19.md](rust-analyze-2026-12-19.md)（可读版）。*
*分析命令：`rust-anything analyze . --include '**' --json`。*