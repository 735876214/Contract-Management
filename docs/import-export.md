# 文件导入 / 导出 与 模板体系

> 本文件是「文件导入 / 导出」「模板」两大能力的**总览与口径登记**：有哪些入口、统一实现在哪、各自的约束与已知边界。
> 目的：改动这些能力前先看这里，避免重复造轮子或改坏统一口径。
> 计数类数字（业务模块数等）以代码为准；本文件**不锁**统计数（锁口径见 `server/test/docStats.spec.mts` 的职责范围）。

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
- `helpers.ts: assertImportRows()`：单批上限 `IMPORT_MAX_ROWS = 5000`，超出 400 提示分批。
- `upload-rules.ts: IMPORT_UPLOAD_OPTIONS`：导入 multer 限制 **10MB / 1 文件**（裸内存存储若无限会 OOM）。
- `import-result.ts`：13 个 controller 的"没带文件"统一返回形状（**只去重、不统一形状**——形状是前端解析契约）。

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
