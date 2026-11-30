# 代码审查报告 · 今日改动（2026-11-30）

**审查范围**：分支 `cq-refactor-fixes` 今日 5 个提交，base `aa529ab` → HEAD `f5b6bda`
**编程语言**：TypeScript（NestJS 后端 + React 前端）、Prisma
**变更规模**：18 文件，+1237 / −330 行
**问题总数**：1 个（致命 0 / 严重 0 / 警告 2 / 建议 3）

| 提交 | 内容 |
|---|---|
| `30c8c24` | web business.ts 71 端点去 any 类型化 + 主数据域契约测试 |
| `c8d7372` | test(int) 三处既有失败修复 + finance 契约键 |
| `2525c2f` | 台账 findAll / 结算 update 巨型方法拆分 |
| `e8f58ab` | 迁移方案文档 |
| `f5b6bda` | contract 跨域只读查询迁入 src/query |

---

## 总体结论

**改动质量高，未发现致命/严重问题。** 两个重构（`2525c2f`、`f5b6bda`）经**逐行比对验证为纯搬移、行为零变更**；类型化改动配套了**双向契约测试**；全部闸门实测全绿（server build ✓ / npm test 1276 ✓ / web tsc ✓ / module-boundaries 234 文件 ✓ / test:int 240 ✓）。以下为可提升项，均非阻塞。

---

## 一、已验证为「行为不变」的重构（正向证据）

对 `2525c2f` 与 `f5b6bda` 做了**删行/增行集合差集**分析（比目测更硬）：

- `ledger.findAll` 抽 `buildLedgerRow`：删行中**仅** `});` 与 `let rows = contracts.map((c,idx)=>` 两条结构行未出现在增行中；其余全部逻辑行**逐字保留**。新增行全为 `interface`/`ctx` 组装、注释、两行解构、一个调用点。
- `settlement.update` 抽 `buildUpdatePayload` / `assertUpdateGates`：**无一行「删而未增」的逻辑**，新增全为签名/注释/被搬移的原文函数体。
- `buildLedgerRow` 内**无泄漏外层闭包引用**（grep `this.|contracts.|query.` 为空），完全依赖 `ctx`+入参。
- 跨域查询 where/select/distinct/聚合与原文一致（`git diff` 逐字核对）；schema 字段（`dailyReport.confirmStatusCode`、`overduePayment.contractId` Cascade、`factoringCost/overduePayable.contractId`）实测存在。

结论：**重构可放心合并。**

---

## 二、警告级（建议修复，非阻塞）

### 警告 1：`Partial<XxxRow>` 充当「请求体类型」——请求/响应契约耦合

**位置**：`web/src/api/business.ts:61-62, 82-83, 99, 117, 208`
**现象**：
```ts
create: (data: Partial<ProjectRow>) => http.post<ProjectRow, ProjectRow>('/projects', data),
update: (id: string, data: Partial<ProjectRow>) => http.put<ProjectRow, ProjectRow>(`/projects/${id}`, data),
```
用**响应行类型** `ProjectRow` 的 `Partial<>` 作为**创建/更新请求体**。而 `ProjectRow` 含服务端字段 `id / createdAt / updatedAt / version / members`——这些**只该出现在响应、不该出现在请求**，却在类型上被允许传入。

**影响**：类型无法区分「可写字段」与「服务端生成字段」，调用方若误传 `id`/`createdAt` 不会被编译期拦截（后端 `pickFields` 白名单会静默剥离，故**不会**产生脏数据，属契约表达力问题而非运行时 Bug）。也与本仓既有更好范式不一致：`contractApi` 用 `ContractWritePayload/ContractUpdatePayload`、`settlementApi` 用 `SettlementCreatePayload`——**请求 DTO 与响应 Row 分离**。

**修复建议**：为 4 个主数据域各建 `XxxWritePayload`（仅可写字段），create/update 用它替代 `Partial<Row>`：
```ts
// types/project.ts
export type ProjectWritePayload = Partial<Pick<ProjectRow,
  'code'|'name'|'nameAbbr'|'codeAbbr'|'branchCompany'|'branchCompanyAbbr'|'undertaker'
  |'packageLeader'|'projectManager'|'selfContractAmount'|'industryType'|'provinceCity'
  |'siteLocation'|'projectAddress'|'materialOrigin'|'status'|'description'|'settlementStartDate'
  |'startDate'|'endDate'|'managerId'>>;
```
收益：编译期堵住「把服务端字段当可写字段」，且与既有 DTO 范式统一。

### 警告 2：`<unknown,unknown>` 端点让 `any` 从定义搬到调用点——类型化收益部分被抵消

**位置**：`web/src/api/business.ts` 中 28 处 `http.get/post<unknown,unknown>`（`nextCode/nextSupplementCode/changes/milestones/fulfillment/archiveCheck/...`）
**现象**：定义侧确实无 `any`（0 处），但消费侧立即回落 `any`：
- `ContractEditor.tsx:99` `const res: any = await contractApi.nextCode(...)`
- `ContractDraft.tsx:122` `const nc: any = await contractApi.nextCode(...)`
- `SupplementDraft.tsx:189` 用 `as` 断言
- `ContractQuery.tsx:179` `const check: any = await contractApi.archiveCheck(...)`

**影响**：「71→0 any」的**净收益被部分抵消**——`any` 只是从 api 定义层转移到每个调用点，跨端字段契约对这些端点仍无保护。**但**：TODO.md 已明确「辅助端点若返回操作结果包，等真正消费时再收，别为类型而类型」，属**已知的、刻意的中间态**，不是回归。

**建议**：报告口径上不宣称「已完全去 any」；后续按 TODO 的「一个域一份 PR」把这些高频消费端点（`nextCode`/`archiveCheck` 优先）收成具名类型，消除调用点 `any`。**优先级低于警告 1。**

---

## 三、建议级（可选）

### 建议 1：`FinanceFactoringRow.contract` 声明为可选但列入"必现"键集
`web/src/api/types/finance.ts`：`contract?` 是 optional，却加入 `FINANCE_FACTORING_ROW_KEYS`（契约测试按「必现」断言 `missing`）。当前后端 `FactoringCost.contractId` 非空 + `include.contract`，故恒存在、测试通过。**潜在脆弱**：若将来允许无合同保理行，测试会误红。建议：要么去掉 `?`（既然恒在），要么契约测试对该键单独放宽。一行注释说明即可。

### 建议 2：`archive()` 重复计算 `chainIds` ✅ 已修复
`contract.service.ts` `archive()` 原先调 `archiveCheck()`（内部已 `contractChainIds`），随后又 `contractChainIds` 一次。
**已修**：抽出私有 `runArchiveCheckCore()` 返回 `{ check, chainIds }`，`archive()` 复用同一次 `chainIds`
（公开 `archiveCheck()` 仍只返 `check`，不把 `chainIds` 泄进 HTTP 响应）；归档链路 `contractChainIds` 由 2 次降为 1 次。
验证：build ✓ / contract-archive int 6/6 ✓ / npm test 1276 ✓。

### 建议 3：`business.ts` 28 个 `unknown` 端点无集中清单
便于后续「按域收口」追踪，建议在 TODO 或代码注释里列一份「尚未真正类型化的端点清单」，避免「0 any」给人已完成的错觉。

---

## 四、Karpathy 维度

- **精准修改**：重构均为纯搬移，无「顺手改相邻代码」，✅。
- **简洁优先**：`contract-lifecycle-queries.ts` 具名返回对象（而非元组）杜绝解构错位——好设计；`scanContractArchiveDownstream` 把原内联 `chainSettledTotal` 并入，减少 service 混调，✅。
- **编码前思考**：`unknown` vs 具体类型的取舍已在 TODO 留痕，属「显式假设」而非「隐藏假设」，✅。`Partial<Row>` 的隐含契约（Row 当 DTO）未见注释说明，可补。

---

## 五、残余风险与验证建议

- 已覆盖：build / 单测 / 集成测试 / 模块边界 / 前端 tsc 均实测绿。
- **未覆盖**：无运行中的端到端 UI 手点（本次纯后端重构 + API 类型，风险低）；`<unknown,unknown>` 端点的实际消费正确性依赖各页面自测，建议对 `ContractEditor/ContractDraft/ContractQuery` 编号生成与归档检查做一次真机点验。
- 合并前无需额外动作；警告 1/2 可在后续独立 PR 处理。

---

## 审查总结

- **整体评分**：88/100
- **主要风险**：请求体类型用 `Partial<Row>`（契约不精准，但被 `pickFields` 兜底，无脏数据风险）
- **优先修复**：警告 1（建 WritePayload）> 警告 2（高频端点收口）> 建议 1
- **正向评价**：两个重构经逐行差集验证为**行为零变更**；类型化配套**双向契约测试**且真库实测；schema 字段、跑通全绿，工程纪律扎实。
