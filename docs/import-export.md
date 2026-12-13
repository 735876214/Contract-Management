# 文件导入 / 导出 与 模板体系

> 本文件是「文件导入 / 导出」「模板」两大能力的**总览与口径登记**：有哪些入口、统一实现在哪、各自的约束与已知边界。
> 目的：改动这些能力前先看这里，避免重复造轮子或改坏统一口径。
> 计数类数字（业务模块数等）以代码为准；本文件**不锁**统计数（锁口径见 `server/test/docStats.spec.mts` 的职责范围）。

## 适用范围

本文件描述 **`server`（NestJS 后端）** 的以下能力，供后端开发、接口联调、审计与回归时查阅：

1. **业务数据导入**（Excel/CSV → 库）：上传、解析、校验、单事务写入、异步大文件、错误报告；以及配套的**导入填写模板**下载。
2. **文件导出**：Excel 列表导出、CSV、合同 Word（docxtemplater）、单据/报表（ExcelJS / docx / pdf-lib）。
3. **模板体系**：合同模板（.docx/docxtemplater）、单据模板（.xlsx/ExcelJS）、导入填写模板（程序生成）三层。
4. 上述能力共用的**统一底座**：`StorageService`（落盘）、`upload-rules`（上传安全）、`common/http/download.ts`（下载出口）、`FileServeController`（文件读取）。

**不覆盖**：前端上传/下载 UI 与交互（见 `web/`，另见 [docs/component-api.md](component-api.md)）、本地存储目录结构细则（见 [docs/local-storage-structure.md](local-storage-structure.md)）、MCP 外部导出/导入（见 [docs/mcp-integration.md](mcp-integration.md)）。所有路由均挂在全局前缀 **`/api`** 之下（如 `/templates` 实际为 `/api/templates`）。

## 相关代码路径（`server/src/`）

| 关注点 | 代码位置 |
|---|---|
| 导入执行 / 异步任务 / 填写模板 | `common/services/import-runner.service.ts`、`import-task.service.ts`、`import-template.service.ts` |
| 导入解析 / 校验 / 上传规则 / 返回形状 | `common/utils/import-parse.ts`、`helpers.ts`(assertImportRows/paginate/buildResult)、`upload-rules.ts`、`import-result.ts`、`import-task.ts` |
| 导出：Excel 骨架/风格 | `common/services/excel.service.ts`、`styled-excel.service.ts`、`common/utils/excel-sheet.ts`、`csv.ts` |
| 导出：合同 Word（docxtemplater） | `common/utils/docx-template-render.ts`、`html-to-docx-blocks.ts`；`modules/template/template.service.ts`、`modules/contract/contract.service.ts` |
| 导出：HTML 净化 / 统一下载出口 | `common/utils/html-sanitize.ts`、`common/http/download.ts` |
| 存储 / 文件读取 | `common/services/storage.service.ts`、`common/utils/storage-keys.ts`、`storage-url.ts`、`modules/file/file.controller.ts`、`file-serve.controller.ts` |
| 各业务路由与 handler | `modules/<域>/<域>.controller.ts`（下节逐条列出） |
| 存量模板迁移脚本 | `server/scripts/migrate-word-templates.ts`、`prisma/word-template-helpers.ts` |

---

## 0. 一张图看懂

```
业务数据导入          Excel 填写模板(下载)         文件导出
   │                      │                         │
 POST .../import      GET .../template          GET .../export
 POST .../import/validate                          ├─ Excel 列表导出（StyledExcel）
   │                      │                         ├─ CSV 导出（csv.ts）
   ▼                      ▼                         ├─ 合同 Word 导出（docxtemplater）
 ImportRunnerService   ImportTemplateService        ├─ Excel 单据模板渲染（ExcelJS）
 （校验→单事务写/异步）  （表头+示例+下拉校验）      └─ PDF / 报表导出（pdf-lib / docx）

统一底座：StorageService（唯一落盘口）· UploadRules（上传安全）· download.ts（统一下载出口）
```

---

## 1. 「模板」有三层，别混

系统里叫「模板」的东西分三层，技术形态完全不同：

| 层 | 是什么 | 维护人 | 存储 | 填充引擎 |
|---|---|---|---|---|
| **① 合同模板** | 合同正文骨架，创建合同时引用 | 法务 / 商务 | `ContractTemplate`（`fileUrl` 指向 **.docx**；`content` 存历史 HTML） | **docxtemplater**（`{变量}` + `{#表}` 行循环） |
| **② 单据模板** | 付款单 / 总结算书等 Excel 单据 | 财务 | `ContractTemplate`（`fileUrl` 指向 **.xlsx**） | **ExcelJS**（单元格占位符） |
| **③ 导入填写模板** | 各业务导入时下载的**空白表** | 程序生成 | 不落库，实时生成 | **ImportTemplateService** |

> ⚠️ ①与②**共用 `ContractTemplate` 表**，靠 `categoryCode`（字典 `contract_template_category` / 单据模板分类）区分；改动务必分清，历史上出过"用合同模板 id 去改单据模板"的越权（已修）。

---

## 2. 业务数据「导入」

### 2.1 统一实现（`server/src/common/services/`）
| 文件 | 职责 |
|---|---|
| `import-runner.service.ts` | **执行器**：两阶段「先全量 `plan` 校验 → 再单事务 `write` 写入」；**全成或全败**；行级结构化错误（行号 + 字段 + 描述）；事务超时放宽到 180s（各模块逐行往返，默认 5s 会撞 P2028）。 |
| `import-task.service.ts` | **异步大文件**：`> ASYNC_IMPORT_THRESHOLD(1000)` 行转后台任务；进度 + 心跳（`lockedAt`）；**幂等去重**（`module+projectId+文件名+行数+内容摘要` 的 sha1，PG 事务级咨询锁串行化，挡双击/重试）；**僵尸回收**（10 分钟无心跳置 FAILED 并发通知，快照 CAS 避免误覆盖成功任务）；错误报告 Excel（落盘 `import-errors/`，返回下载地址）。 |
| `import-template.service.ts` | **填写模板生成**：第 1 行表头（`*` 必填）、第 2 行示例、第 3 行起 5000 行数据区；下拉 / 级联下拉 / 日期 / 数字数据验证；隐藏「选项」表；「填写说明」表。 |

### 2.2 解析与校验（`server/src/common/utils/`）
- `import-parse.ts`：日期单元格（Excel 序列号 / `2026年1月31日` / `2026/1/31` / 非法日期回读比对）；字典名称/编码 → itemCode（非空未命中返回 `null` 交调用方报行级错误，不再静默写 NULL）。
- `csv-parse.ts`（第 23 轮优化）：**CSV 导入解析**（RFC 4180 状态机：引号内逗号/换行、`""` 转义、CRLF/`\n`/`\r`、UTF-8 BOM 剥离、空行忽略）。`ExcelService.parse(buffer, skipRows, headerRowNo, fileName?)` 按扩展名或内容（非 zip 魔数）**自动分派** CSV 与 xlsx——导出 CSV → 改 → 导回 的闭环由此补齐，14 个导入域无需各自改即获 CSV 支持。
- `helpers.ts: assertImportRows()`：单批上限 `IMPORT_MAX_ROWS = 5000`，超出 400 提示分批。
- `upload-rules.ts: IMPORT_UPLOAD_OPTIONS`：导入 multer 限制 **10MB / 1 文件**（裸内存存储若无限会 OOM）。
- `import-result.ts`：13 个 controller 的"没带文件"统一返回形状（**只去重、不统一形状**——形状是前端解析契约）。
- 错误报告（`import-task.service.ts: writeErrorReport`）除「行号 / 错误字段 / 错误描述」外，**追加该行原始单元格值列**（第 23 轮优化），便于用户直接对照定位修正；同步导入的 `data.errors[]` 也带 `values`（新增可选字段，向后兼容）。

### 2.3 端点（14 个业务域，`import` + `import/validate` 成对）
资产、合同、日报、字典、发票、物资基础库(`materials`)、合同物资清单(`contract-materials`)、其他项目、付款记录(`records`)、项目、结算台账(`ledger`)、分包商、供应商。
> 另有采购任务内的 `framework-explanation/import-price-compare`、`result-report/import` 两个专用导入。

`validate` 端点只校验不写库（`validateOnly` 模式，始终同步），用于"先看能不能导"。

---

## 3. 「模板」上传 / 生成

### 3.1 合同模板（docxtemplater 迁移后）
- 维护：`POST /templates` 建、`PUT /templates/:id` 改、`POST /templates/:id/rollback` 回滚、`POST /templates/:id/toggle` 启停（**版本链**：每次编辑生成新版本行，`parentId` 指向根）。
- **上传 Word 模板**：`POST /templates/:id/word-template`（multipart `file`，仅 `.docx`）→ 落盘 `StorageService`（键 `p/<projectId>/templates/…`）→ 走版本链新版本携带 `fileUrl`。
- 渲染：`template.service.generate()` 取**版本链最新版本**（`findLatestVersion`），产出 `values`（系统值 + 模板默认值 + 仅已声明 varKey 的 `formData.manual`）与表格数据。
- 填充引擎：`common/utils/docx-template-render.ts`（docxtemplater 免费核心：`{变量}` 填充、`{#清单}…{/清单}` 表格行循环、`nullGetter` 空串、默认 XML 转义）。
- 存量兼容：`server/scripts/migrate-word-templates.ts` 把存量 HTML `content` 一次性转 .docx（`html-to-docx-blocks.ts: htmlTemplateToDocx`，`{{x}}`→`{x}`）。**未迁移 / 未上传 .docx 的模板导出会报明确错误。**

### 3.2 单据模板（Excel）
- `doc-template` 模块：上传 `.xlsx`，占位符写在单元格；`GET /doc-templates/render/payment-procedure/:procedureId` 渲染付款单。
- Excel 模板校验/渲染见 `modules/doc-template/doc-excel.ts`、`final-settlement/final-settlement-excel.ts`。

### 3.3 导入填写模板（下载）
- 各业务 `GET .../template`（资产、合同、日报、发票、物资、单据、结算、付款、项目、其他项目…）→ `ImportTemplateService.buildTemplate(spec)` 实时生成 xlsx。
- 合同模板体系另提供 `GET /templates/guide/generate`（条款引导生成）。

---

## 4. 文件「导出」

### 4.1 四类出口
| 类型 | 代表端点 | 实现 | 要点 |
|---|---|---|---|
| **Excel 列表导出** | `.../export`（物资/发票/日报/结算台账/付款/资产/劳务/财务/分包/供应商/其他项目/字典…） | `StyledExcelService` | logo 表头、合计行走 `@cms/calc`（`sumAmounts`+`round2`）保证导出→导入闭环；全量走 `pagedAll` |
| **CSV 导出** | `contract-materials/export` 等 | `common/utils/csv.ts` | RFC4180 + **公式注入防护**（`= + - @ \t \r` 开头补 `'`） |
| **合同 Word 导出** | `GET /contracts/:id/export-word` | **docxtemplater** | 模板 .docx + `{变量}` + `{#物料编码清单}` / `{#合同清单}` 行循环；草稿不可导出 |
| **单据 / 报表导出** | `render/payment-procedure`（ExcelJS）、`POST /ai/report/export`（docx/pdf）、汇总 PDF | ExcelJS / `docx`(dolanmiu) / `pdf-lib` | AI 报告 docx 用 `htmlToDocxTemplate`（markdown→HTML→docx）；PDF 内嵌中文字体 |
| **批量打包导出** | `GET /archive/download`（`scope=all` 或某分类 key） | **archiver 流式** + `modules/archive/*` | 项目资料按 13 类目录树打包一个 ZIP；图片转单页 PDF、台账 Excel 实时导出；**包根附 `_归档清单.xlsx` 索引**（第 23 轮：列目录/文件名/来源模块/大小 + 头部元数据：导出时间/文件总数/目录数/失败数） |

### 4.1.1 多 sheet 工作簿结构（第 23 轮优化）
多 sheet 导出（劳务「盘点/汇总/节超」三表、月度盈亏「封面/明细/汇总」三表、AI 经营分析工作簿）在**首张**放一页「目录 / 索引」（`common/utils/workbook-index.ts` 纯模型 + `workbook-index-render.ts` 写出）：
- 头部元数据（项目 / 期间 / 数据行数等，空值自动跳过）；
- 「序号 / 工作表 / 说明 / 数据行数」清单，一眼看清文件里有哪些表、各是什么；
- 页脚口径说明。AI 经营分析工作簿以「经营总览」自然承担总览角色，不额外加目录页。

### 4.2 统一底座
- **下载响应** `common/http/download.ts`：唯一出口。`Content-Disposition` 按 RFC 5987（`filename*=UTF-8''…` + ASCII 兜底），CRLF/引号全编码，**防响应头注入**；统一 MIME / Content-Length；`sendAttachmentHeaders` 供 archiver 流式场景。
- **存储** `common/services/storage.service.ts`：唯一落盘口（上传 / 签章件 / 导入错误报告 / 模板文件 / 导出临时件）。键为相对 POSIX 路径，`assertSafeStorageKey` 拒绝对路径 / `..` / UNC；`p/<projectId>/` 项目隔离；`server/test/storageBoundary.spec.mts` 锁住"业务代码不直接碰 fs"。
- **文件读取** `modules/file/file-serve.controller.ts`：`GET /api/files/{*key}` 需登录 + 项目成员校验；Range(206)；`nosniff` + `CSP default-src 'none'; sandbox` 防存储型 XSS。

---

## 5. 关键常量 / 配置

| 项 | 值 / 来源 | 位置 |
|---|---|---|
| 导入单文件大小上限 | 10 MB | `upload-rules.ts: IMPORT_UPLOAD_LIMITS` |
| 单批导入行数上限 | 5000 | `helpers.ts: IMPORT_MAX_ROWS` |
| 异步导入阈值 | 1000 行 | `import-task.service.ts: ASYNC_IMPORT_THRESHOLD` |
| 导入任务僵尸阈值 | 10 分钟无心跳 | `import-task.service.ts` |
| 导入事务超时 | 180s（maxWait 20s） | `import-runner.service.ts` |
| 通用上传 | 单文件 50MB ×10 + 单请求合计 50MB 兜底；拒 `.html/.svg/.js/.exe` 等 | `file.controller.ts` / `upload-rules.ts` |
| 存储根目录 | `UPLOAD_DIR`（默认 `./uploads`） | `storage-keys.ts: resolveUploadRoot` |
| 填写模板数据区 | 5000 行 | `import-template.service.ts: TEMPLATE_MAX_ROWS` |

---

## 6. 已知边界 / 技术债（知悉即可，非当前需求缺口）

1. **上传文档解析无解压体积上限（H4，未修）**：`ai-core/document-text.ts` 用 `JSZip.loadAsync` 后直接读 `word/document.xml`，xlsx 的 `XLSX_MAX_ROWS/COLS` 在**全量 load 之后**才生效。高压缩比 docx/xlsx（zip 炸弹）可耗尽单实例内存。建议：读 XML 前用 zip 元数据判解压体积上限。
2. **全量导出 OOM 面**：Excel 导出全量经 `pagedAll` 一次性进内存再 `writeBuffer`，大表 + 并发（认证后）有内存压力。可选：改 `ExcelJS.stream.xlsx` 流式或设导出条数上限。
3. **合同 Word 导出无 HTML 兜底**：存量 HTML 模板必须先跑 `scripts/migrate-word-templates.ts`（或重传 .docx）才能导出，否则报明确错误——这是"彻底移除 html-to-docx"策略的预期行为。
4. **付费模块边界**：合同导出的"模板固定格式（加粗/列表/表格）+ 变量替换"用 **docxtemplater 免费核心即可**；仅当需要"运行时把用户在线编辑的动态 HTML 富文本整段塞进文档"时才需付费 HTML 模块（当前无此场景）。

---

## 7. 验收 / 回归要点

- 改金额/状态/导入 → 必须跑 `npm run test:int`（DB 集成）。
- 导入相关纯函数：`test/importParse*.spec.*`、`import-template` 级联；导出 HTML 净化：`test/htmlSanitize.spec.mts`；Word 模板：`test/docxTemplate.spec.mts`。
- 新增 spec 须同步 `docs/development.md §5` 清单与计数（`docStats.spec.mts` 锁定）。
- 真实回归：起后端真打一个导入/导出请求（dev 容器 watch 不感知宿主机变更，需 `docker compose ... restart server`）。

---

## 8. 路由与 Handler 详解

> 全部挂 `/api` 前缀。**鉴权**：所有路由都经 `JwtAuthGuard`（登录）+ `PermissionsGuard`（权限码）；下文「权限」列给出 `@RequirePermissions` 值。
> **项目上下文**：`@ProjectId()` 从 `JwtAuthGuard` 解析（header `X-Project-Id` / token），**绝不读 body**；service 用它做项目隔离与归属校验。
> **上传统一**：`@UseInterceptors(FileInterceptor('file', IMPORT_UPLOAD_OPTIONS))`——字段名 **`file`**，单文件、10MB、内存存储；危险扩展名在 `upload-rules` 拒。
> **导出统一**：读写 `@Res()`，经 `sendFile(res, filename, buffer, kind)` 输出（`kind∈{xlsx,docx,pdf,csv,bin,zip}`），自动 RFC5987 文件名。

### 8.1 统一返回结构

**导入/校验返回**（`ImportOutcome`，见 `common/services/import-runner.service.ts`）：

```ts
{
  total: number;                                // 解析出的总行数
  created: number;                              // 新增条数
  updated: number;                              // 更新条数
  errors: { row: number; field?: string; message: string }[];  // 行级错误（行号 + 字段 + 描述）
  valid?: boolean;                              // 仅 validateOnly：是否全部通过
  // 异步大文件（>1000 行）额外返回：
  taskId?: string; async?: boolean; deduped?: boolean;
}
```

- "没带文件" 的三种历史形状（`common/utils/import-result.ts`，**只去重不统一**，是前端解析契约）：
  - `noFileImportResult()` → `{ total:0, created:0, updated:0, errors:[{row:0,message:'未上传文件'}], valid:false }`
  - `noFileImportResultLegacy()` → `{ created:0, updated:0, errors:['未上传文件'] }`
  - `noFileImportResultLegacyNoUpdate()` → `{ created:0, errors:['未上传文件'] }`
- 业务成功走全局响应包裹（`{ code:0, data:<上方结构>, message, timestamp }`，`code===0` 成功）——异步任务时 `data` 里是 `{ total, created:0, updated:0, errors:[], taskId, async:true }`。

### 8.2 业务数据导入（14 域 × `import` / `import/validate`）

模式一致：`POST`、multipart 字段 `file`；`import` 真写库，`import/validate` 只校验（`validateOnly`，始终同步）。返回见 §8.1。

| 方法 | 路径 | 额外请求参数 | Handler → Service |
|---|---|---|---|
| POST | `/assets/import` · `/assets/import/validate` | — | `asset.controller.importAssets/…Validate` → `service.importAssets(buffer, projectId, {fileName,user,validateOnly?})` |
| POST | `/contracts/import` · `/contracts/import/validate` | — | `contract.controller.import/…Validate` → `contractService.import(buffer, projectId, user, [fileName,] [validateOnly])` |
| POST | `/daily-reports/import` · `…/validate` | — | `daily-report.controller` → `service.import(...)` |
| POST | `/dict/import` · `…/validate` | — | `dict.controller` → `dictService.import(...)` |
| POST | `/invoices/import` · `…/validate` | — | `invoice.controller` → `service.import(...)` |
| POST | `/materials/materials/import` · `…/validate` | — | `material.controller.importBases` → `service.importBases(buffer,{fileName,user,validateOnly?})` |
| POST | `/materials/contract-materials/import` · `…/validate` | query `contractId`（必填） | `material.controller.importRows` → `service.importRows(contractId, buffer, {…}, projectId)` |
| POST | `/other-projects/import` · `…/validate` | — | `other-project.controller` → `service.import(...)` |
| POST | `/payments/records/import` · `…/validate` | — | `payment.controller.importRecords` → `service.importRecords(...)` |
| POST | `/projects/import` · `…/validate` | — | `project.controller` → `projectService.import(...)` |
| POST | `/settlements/ledger/import` · `…/validate` | — | `settlement.controller.importLedger` → `service.importLedger(...)` |
| POST | `/subcontractors/import` · `…/validate` | — | `subcontractor.controller` → `service.import(...)` |
| POST | `/suppliers/import` · `…/validate` | — | `supplier.controller` → `service.import(...)` |

> 另有采购任务内两个专用导入：`POST /procurement-tasks/:id/framework-explanation/import-price-compare`（`@Param id`，导入价格对比表）、`POST /procurement-tasks/:id/result-report/import`（导入成交报告）。二者非标准 `file` 导入范式，走各自 service。

### 8.3 导入填写模板下载（GET，返回 xlsx 附件）

`GET`，无 body；返回 `application/vnd...spreadsheetml.sheet` 附件（经 `sendFile`）。

| 路径 | 权限 | 说明 |
|---|---|---|
| `/assets/template` | `asset:view` | 资产填写模板 |
| `/contracts/template` | `contract:view` | 合同导入模板 |
| `/invoices/template` | `invoice:view` | 发票模板 |
| `/materials/materials/template` | `material:view` | 物资基础库模板 |
| `/materials/contract-materials/template` | `material:view` | 合同物资清单模板 |
| `/other-projects/template` | — | 其他项目模板 |
| `/payments/records/template` | `payment:view` | 付款记录模板 |
| `/projects/template` | — | 项目模板 |
| `/settlements/ledger/template` | `settlement:view` | 结算台账模板 |
| `/subcontractors/template` | — | 分包商模板 |
| `/suppliers/template` | `supplier:view` | 供应商模板 |
| `/procurement-tasks/:id/result-report/template` | — | 成交报告模板 |

### 8.4 文件导出（GET，返回二进制附件）

`GET`；多数仅需 `@ProjectId()`，返回二进制（`sendFile`）。`kind` 见各表。

| 路径 | 参数 | 权限 | 输出 |
|---|---|---|---|
| `/assets/export` | — | `asset:view` | xlsx |
| `/daily-reports/export` | — | `daily:view` | xlsx |
| `/dict/export` | query `typeCode` | `dict:view`/`system:config` | xlsx |
| `/invoices/export` | — | `invoice:view` | xlsx |
| `/materials/materials/export` | — | `material:view` | xlsx |
| `/materials/contract-materials/export` | query `contractId`(必填)、`format`(`csv`→CSV，否则 xlsx) | `material:view` | xlsx/csv |
| `/other-projects/export` | — | — | xlsx |
| `/payments/records/export` | — | — | xlsx |
| `/repayments/export` | — | — | xlsx |
| `/settlements/ledger/export` | — | `settlement:view` | xlsx |
| `/ledgers/export` | — | — | xlsx |
| `/subcontractors/export` | — | `subcontractor:view` | xlsx |
| `/suppliers/export` | — | `supplier:view` | xlsx |
| `/labor/auth-ledger/export` | — | — | xlsx（分包材料员授权信息表） |
| `/cost/labor-receiving/docs/:id/export` | param `id` | `cost:view` | xlsx |
| `/cost/monthly-profit-loss/:id/export` | param `id` | `cost:view` | xlsx |
| `/finance/factoring-costs/export` | query `contractId`(可选) | — | xlsx |
| `/finance/overdue-interests/export` | query `contractId`(可选) + 任意筛选 query | — | xlsx |
| `/final-settlements/:id/export` | param `id` | `settlement:view` | xlsx |
| `/analytics/:id/export` | param `id`、query `format` | — | 该分析记录导出 |
| `/archive/download` | query `scope`(可选) | — | zip（归档下载，archiver 流式；包根含 `_归档清单.xlsx` 索引） |

> **合同 Word 导出**（特殊，见 §8.5）：`GET /contracts/:id/export-word`。

### 8.5 合同 Word 导出（docxtemplater）

| 项 | 内容 |
|---|---|
| 方法/路径 | `GET /contracts/:id/export-word` |
| 参数 | param `id`（合同 id）；`@ProjectId()` |
| 权限 | `contract:view` |
| Handler | `contract.controller.exportWord(id, projectId, res)` → `contractService.exportWord(id, projectId)` |
| 内部流程 | ①校验非草稿、有 `templateId`；②`templateSvc.generate()` 取**模板版本链最新版本**产出 `values`（系统值 + 模板默认值 + 仅已声明 varKey 的 `formData.manual`）；③`templateSvc.buildMaterialTableData(id)` 取 `物料编码清单/合同清单` 结构化数组；④读模板 `.docx`（`fileUrl`）经 `renderDocxTemplate(tplBuf, data)`（docxtemplater：`{变量}` 填充 + `{#表}` 行循环 + XML 转义）|
| 返回 | `{ buffer, filename: '<合同名称>.docx' }` → `sendFile(..., 'docx')` |
| 错误 | 草稿 → 400「草稿中的合同不可导出」；无 .docx 模板 → 400「请到模板管理重新上传 .docx 模板」 |

### 8.6 模板维护（`/templates`，合同模板版本链）

`template.controller` / `template.service`。除 `POST :id/word-template` 用 multipart(`file`) 外，其余 JSON。

| 方法 | 路径 | 权限 | 请求参数 → Handler | 返回 |
|---|---|---|---|---|
| GET | `/templates` | `template:view` | query（分页/筛选）+ `@ProjectId` → `findAll` | 分页列表 `{list,total,page,pageSize}` |
| GET | `/templates/:id` | `template:view` | param `id` → `findOne` | 模板详情（含 variables） |
| GET | `/templates/:id/versions` | `template:view` | param `id` → 版本列表 | 版本数组 |
| POST | `/templates` | `template:edit` | body（`pickFields=TPL_FIELDS`: name/categoryCode/tags/status/content/fileUrl/fileName/pageSetup/projectId/parentId）→ `create` | 新建模板行 |
| PUT | `/templates/:id` | `template:edit` | body（含 `version` 乐观锁）→ `update`（生成新版本，旧版本 status→0） | 新版本行 |
| **POST** | **`/templates/:id/word-template`** | `template:edit` | multipart 字段 **`file`**（仅 `.docx`）→ `setWordTemplate(id, file, user)` | 走版本链新版本，携带 `fileUrl/fileName` |
| POST | `/templates/:id/rollback` | `template:edit` | body（目标版本）→ 回滚为当前 | 结果行 |
| POST | `/templates/:id/toggle` | `template:edit` | body（启停）→ `toggle` | 结果行 |
| DELETE | `/templates/:id` | `template:edit` | param `id` → `remove`（版本链整体） | — |
| POST | `/templates/guide/generate` | — | body `{title,content,categoryCode}` 等 → 条款引导生成 | 生成结果 |

### 8.7 单据模板渲染（Excel）

| 方法/路径 | 参数 | 权限 | 返回 |
|---|---|---|---|
| GET `/doc-templates/render/payment-procedure/:procedureId` | param `procedureId`、query `templateId`(可选，缺省用启用中的付款单模板)、`@ProjectId` | `template:view` | xlsx（付款单，ExcelJS 渲染） |

### 8.8 通用文件上传 / 读取

| 方法 | 路径 | 参数 | 权限 | 返回 |
|---|---|---|---|---|
| POST | `/files/upload` | multipart 字段 **`files`**（1–10 个，单文件 50MB、单请求合计 50MB）；header/query `projectId`（可选，决定 `p/<projectId>/` 前缀） | 登录即可 | **数组** `[{ fileName, url, key, size }]`（`url=/api/files/<key>` 展示用，`key` 相对存储键落库用） |
| GET | `/files/{*key}` | path 通配 `key`（含 `/` 的多段相对键） | 登录 + **项目成员校验** | 文件二进制；支持单段 Range(206)；`nosniff`+`CSP default-src 'none'; sandbox` |

> `POST /files/upload` 拒 `.html/.svg/.js/.exe` 等（`isDangerousUploadName`）；落盘走 `StorageService.save()`，禁用其它 fs 直写（`test/storageBoundary.spec.mts` 锁）。

### 8.9 AI 报告导出（docx/pdf）

| 方法 | 路径 | 请求参数（body） | Handler → Service | 返回 |
|---|---|---|---|---|
| POST | `/ai/report/export` | `{ markdown?, title?, header?, footer?, format? }`（`format`: `docx`(默认)/`pdf`） | `ai.controller.exportReport` → `report.exportDocx` / `report.exportPdf` | `sendFile(..., 'docx'|'pdf')`，文件名 `<title>.docx|.pdf` |

### 8.10 异步导入任务 API（`/import-tasks`）

> 导入返回 `async:true + taskId` 后，用这两个接口轮询进度 / 取错误报告链接。**按提交人隔离**（错误报告含业务行数据，`findOne` 限定 `userId`，超管除外）。

| 方法 | 路径 | 参数 | 返回 |
|---|---|---|---|
| GET | `/import-tasks` | query（`module?`/`status?`/分页） | 分页列表 `{list,total,page,pageSize}`；非超管仅见本人任务。行字段含 `status`(PENDING/RUNNING/SUCCESS/FAILED)、`totalRows`、`successCount`、`failCount`、`errorFileUrl`、`message` |
| GET | `/import-tasks/:id` | param `id` | 单条任务详情（同上字段；`errorFileUrl` 为错误报告 xlsx 下载地址） |
