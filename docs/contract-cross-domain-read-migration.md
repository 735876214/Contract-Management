# 迁移方案：`contract.service` 跨域只读查询迁入 `src/query`

> 状态：**已实施完成**（2026-11-30）。
> 落地产物：`query/contract-lookup-queries.ts`（C/D）+ `query/contract-lifecycle-queries.ts`（A/B），
> `contract.service.ts` 已无任何跨域 `prisma.<他域模型>` 直读；build + npm test(1276) + test:int(240) +
> module-boundaries 检查器全绿。下文为当时方案原文（保留作决策留痕）。
>
> 目标：把 `contract.service.ts` 里散写的、对**其他业务域表**的只读查询，收敛到
> `server/src/query/contract-*-queries.ts`（或复用既有查询层），使 contract 模块的 service
> 不再直接 `prisma.<他域模型>.findMany/count/aggregate`。
>
> 依据：[.claude/rules/module-boundaries.md](../.claude/rules/module-boundaries.md) §3.1
> 「跨域读取统一走 `server/src/query/`」。注意该规则同时写明：**读侧 owner 判定不可靠，容易误报**，
> 所以 contract 目前**没有**被检查器用「不得出现 `prisma.<模型>`」硬锁（archive / dashboard / AI 只读域才有）。
> 这次迁移因此是 **review 守的清理**，不是修 CI 红。

---

## 1. 现状盘点（`contract.service.ts`，1517 行）

用 `this.prisma.<模型>` 统计，按「自有 / 跨域」分类：

**自有域（保留在 service，不动）**：`contract`(30) · `contractAttachment`(2) · `contractChangeLog`(2)
· `contractMaterial`(2) · `contractExt`(1) · `contractDraftMaterial`(1) · `clause`(1) · `contractFulfillment`(1)。
这些是合同模块**拥有**的表，读取本就该留在 service。

**跨域只读（迁移对象）**，按性质分 4 组：

| # | 位置 | 读的表 | 形态 | 性质 |
|---|---|---|---|---|
| A | `archiveCheck()` L201–L247 | project / settlement / receiptOrder / finalSettlement / invoice / paymentRecord / dailyReport | 1 个 project + 一批 `findMany/count/aggregate`（`Promise.all`） | **聚合只读**，纯取数 |
| B | `remove()` L1160–L1186 | receiptOrder / settlement / dailyReport / finalSettlement / invoice / paymentRecord / contractFulfillment / factoringCost / overduePayable / overduePayment | 10 个 `count`（`Promise.all`）+ 1 个 contract 自表 count | **下游存在性计数**，纯取数 |
| C | 编号生成 `L399 / L519 / L525` | project / supplier | 3 个 `findUnique` 取单个标量字段（`codeAbbr` / `nameAbbr|name` / `name`） | **单标量回填**，纯取数 |
| D | `assertTaskInProject()` L702 · 状态改 `L805` · 导入 `L1559` | procurementTask / supplier | `findFirst/findUnique` 取 `{id}` 或整行判存/取 `status` | **存在性/归属校验** |

> `chainSettledTotal` / `contractChainIds`（A、B 里已用）**已经在查询层**（`query/contract-chain-queries.ts`），无需处理。

---

## 2. 迁移边界与设计取舍

### 2.1 原则：**口径归 owner，取数归 read model**（module-boundaries §2.5）
迁移只搬「SQL where / select / 聚合」，**不搬**任何业务判定。判定（如「是否阻断归档」、
「是否允许删除」、「停用供应商不能挂合同」）继续留在 service。查询层函数只返回**原始行/计数**，
不做 `if` 分支决策。

### 2.2 只读、无事务、显式 `projectId`
与既有 `*-queries.ts` 同形状：`(db: PrismaClient, ...args)`，只读、不带事务、必带 `projectId`
（无 `projectId` 的表——factoringCost / overduePayable / overduePayment——只能按 `contractId in chainIds`，
函数签名对此显式注明）。

### 2.3 分组：一个还是几个文件？
按 #A–#D 的性质分**两个**新文件，避免一个万能文件：

- `query/contract-lifecycle-queries.ts` —— 承接 A（归档检查取数）与 B（删除下游存在性计数）。
  两者都是「沿合同链聚合下游单据」，语义同族：**合同生命周期（归档/删除前的下游体检）**。
- `query/contract-lookup-queries.ts` —— 承接 C（编号回填的项目简称/供应商名）与 D（采购任务归属、
  供应商存在性/状态）。都是「按 id/name 取一个关联对象的小查询」。

> 也可只做一个 `contract-queries.ts`。分两个的理由：生命周期取数是「批量聚合」，lookup 是「单行点查」，
> 消费场景（归档/删除 vs 编号/校验）完全不同，拆开后各自更易读、更好加注释。**建议分两个。**

### 2.4 不在本次范围
- `contract.service` 对 **contract 自有表**的 30 处查询：不动。
- 迁移**不改变**事务边界：这些读都在无事务路径（归档检查、删除前体检、编号生成、校验），
  维持现状即可。查询层函数明确「不要在 `$transaction` 里用 tx 调」。
- 不进 `domain/`：这里是**读表 IO**，按 §2.5 归 `query/`，口径纯函数（如 `periodKeyOf`/`startDayOf`）
  仍留 `domain/`。

---

## 3. 逐函数迁移计划

### 3.1 `query/contract-lifecycle-queries.ts`（新）

```ts
// 归档检查取数：一次返回归档检查需要的全部下游原始数据，判定留在 service
export interface ContractArchiveScan {
  projectSettlementStartDate: Date | null;
  settlements: { id; code; statusCode; settleDate }[];
  receiptTotal: number;
  unsettledReceiptTotal: number;
  finalSettlements: { id; code; statusCode }[];
  invoiceCount: number;
  pendingInvoiceCount: number;
  paymentCount: number;
  entryDates: { entryDate: Date | null }[];   // distinct
  paidSum: number;                            // _sum.amount（paidPaymentWhere()）
}
export async function scanContractArchiveDownstream(db, projectId, chainIds, gated): Promise<ContractArchiveScan>
```
- 承接 `archiveCheck()` L201–L247。**一个函数内部用 `Promise.all` 跑完那批查询**，service 侧从
  「写 10 个 prisma 调用」变成「调 1 个函数 + 用返回对象」。`gated` 开关仍由 service 传入。
- ⚠️ `chainSettledTotal` 保持在 service 现有调用（它已在查询层，且 archiveCheck 里还有非 SQL 的并用），
  或一并并入本函数返回 `settledAmount` —— **建议并入**，减少 service 里 query 函数的混合调用。
  并入后 `archiveCheck` 只剩「取 scan → 按口径算 blockers」。

```ts
// 删除前下游存在性计数：返回各下游表的行数
export interface ContractDownstreamCounts {
  receipts; settlements; daily; finals; invoices; payments; milestones;
  factorings; overduePayables; overduePayments;
}
export async function countContractDownstream(db, projectId, chainIds): Promise<ContractDownstreamCounts>
```
- 承接 `remove()` L1160–L1180 的 10 个 `count`（`Promise.all`）。
- **不搬** L1186 的 `contract.count({ parentContractId })`（自有表）和 L1187 的求和判定（业务）。

### 3.2 `query/contract-lookup-queries.ts`（新）

```ts
export async function loadProjectCodeAbbr(db, projectId): Promise<string | null>;      // C: codeAbbr
export async function loadProjectShortName(db, projectId): Promise<string | null>;    // C: nameAbbr ?? name
export async function loadSupplierName(db, supplierId): Promise<string | null>;       // C
export async function procurementTaskBelongs(db, taskId, projectId): Promise<boolean>;// D: assertTaskInProject
export async function loadProcurementTaskStage(db, taskId): Promise<{id;type;stage;preMeetingRequired;status} | null>; // D: L805
export async function findSupplierByName(db, name): Promise<{id; status} | null>;     // D: L1559（含 status 供停用判定）
```
- C 组三处都是「取一个标量」，各自一个极简函数；service 里 `proj?.codeAbbr` 之类**兜底逻辑保留**，
  函数只返回 `string | null`。
- D 组：`procurementTaskBelongs` 返回布尔，**抛错文案留在 service**（`assertTaskInProject` 仍是 service 私有方法，
  只是内部改调本函数）。`findSupplierByName` 返回 `{id,status}`，**「停用不能挂合同」的判定留 service**。

### 3.3 `query/index.ts`
两个新文件按现有约定（显式列出符号，不用 `export *`）补充导出。

---

## 4. 改动清单（预估）

| 文件 | 动作 | 规模 |
|---|---|---|
| `query/contract-lifecycle-queries.ts` | 新建 | ~120 行（含接口+注释） |
| `query/contract-lookup-queries.ts` | 新建 | ~70 行 |
| `query/index.ts` | 加导出 | +8 行 |
| `modules/contract/contract.service.ts` | A/B/C/D 四处改调查询层 | 净值**减少**约 60–80 行（删内联 prisma，保留判定） |
| `docs/development.md` §5 / `CLAUDE.md` §2 | 若新增 spec 才需要；本次**先把既有 int spec 跑绿**再决定是否补专测 | — |

> `contract.service` **净值会变小**，因为搬走的是十几行 `prisma.xxx(...)`，换回的是一行函数调用 + 解构。

---

## 5. 验证策略（这是方案的关键，因为无编译器硬锁）

迁移是纯「搬 SQL、留判定」，风险点是**where/select 抄错 → 少算/多算下游**。闸门：

1. **既有 int spec 必须全绿**（改动前后各跑一次）——首要是 `test-integration/contract-archive.int.spec.ts`：
   - 「有草稿结算单时阻断，草稿删除后可归档」（锁 settlement 取数）
   - 「归档检查遵循 require_confirmed 开关」（锁 dailyReport gated 分支）
   - 「归档覆盖补充协议链」（锁 chainIds 传递）
   - 「合同删除按 projectId 隔离」（锁 remove 的 count 与隔离）
   这四条正好分别覆盖 A 组 gated / chainIds / settlement 与 B 组 remove，是本次迁移的**回归主闸**。
2. **`node scripts/check-module-boundaries.mjs`**：确认新 query 文件的 import 方向合法、
   没引入模块环（contract → query 是允许方向）。
3. **`npm run build` + `npm test`（1276）**：类型与纯函数不回归。
4. **`npm run test:int`（240）**：整域集成，尤其 finance/payment/settlement 那批（下游计数来源）。
5. **人工抽查**：迁移后逐行 diff，确认每个 `count`/`findMany` 的 `where` 与迁移前**逐字一致**
   （`projectId` + `contractId in chainIds`、`settledId:null`、`statusCode: INVOICE_STATUS.WAIT_VERIFY`、
   `paidPaymentWhere()`、`gated ? confirmStatusCode: CONFIRMED : {}`、distinct entryDate）。这是硬要求。

> 建议**按组拆成 2 个小 PR**（先 C/D 低风险点查，再 A/B 聚合），而不是一个 PR 全推 —— 每组都能独立跑绿，
> 出问题好定位，也符合并行开发下的可回滚粒度。

---

## 6. 风险与缓解

| 风险 | 缓解 |
|---|---|
| `where` 抄漏（少算下游 → 归档/删除闸门放行，脏数据） | 逐字 diff；archive/remove 的 int spec 必须绿 |
| `Promise.all` 顺序/字段名错位 | 返回**具名对象**（`ContractArchiveScan`）而非元组，杜绝解构错位 |
| 把判定搬进查询层，越界 | 查询层只返回原始行/计数/布尔；判定、抛错、文案一律留 service |
| 过度设计成一个万能文件 | 按 §2.3 分 lifecycle / lookup 两文件，各自加注释 |
| 将来又被写回 prisma | 可选：在检查器里给 contract 加**只锁这 12 张外部表**的规则（比「禁全部 prisma」精准，避免误报自有表）。本次可先不做，留作 backstop |

---

## 7. 建议执行顺序

1. 新建 `contract-lookup-queries.ts`，迁 C+D（3 处编号回填 + 3 处校验），改 service，跑 build+test。
2. 新建 `contract-lifecycle-queries.ts`，迁 B（remove 计数）→ 跑 `contract-archive` int spec。
3. 迁 A（archiveCheck），把 `chainSettledTotal` 并入 scan → 跑完整 `test:int`。
4. 补 `query/index.ts` 导出、更新需要更新的活文档计数（若加了 spec）。
5. 推分支、开 PR（复用 `cq-refactor-fixes` 或另开 `contract-query-migration`）。

> **一句话**：搬的是「读表」，不是「业务口径」；判定全留 service，查询层只回原始数据；
> 靠 `contract-archive.int.spec.ts` 四条 + 逐字 diff 守住「下游不减不增」。
