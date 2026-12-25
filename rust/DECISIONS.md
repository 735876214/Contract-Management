# DECISIONS — Contract-Management whole-app Rust port

> 每个已确认的决策一条 ADR，按序号递增、不再重编号。被推翻的决策写一条新的 ADR 并标注 supersedes。
> 依据：`docs/rust-whole-app-analyze-2026-12-19.json`（`rust-anything analyze . --include '**' --whole-app --json`）。

## ADR-001: Shape — HTTP server, axum front door
Status: accepted (2026-12-19)
Context: analyze whole_app.shape = server；18 个 entry point（server/src/main.ts + mcp 服务 + 16 个 node 脚本）。主入口 server/src/main.ts，`app.listen(port)`，全局前缀 `/api`。
Decision: 用 axum 做 Rust 前门（`app front-door`），先接管服务器入口并代理未迁路由回原 Node 服务；mcp 与 16 个脚本同样是入口，按同一形态处理。
Consequences: 前门在第一步落地；未迁路由回退原服务，fallback rate 单调下降。

## ADR-002: Scope — 全量重写（117 单元、9 包全做）
Status: accepted (2026-12-19)（用户明确：Q2 全部重写）
Context: analyze 的 117 单元：ready 56 / caution 42 / blocked 2 / keep 17，92,161 行、567 文件。上一版方案（docs/rust-module-migration-plan.md）建议只做纯函数切片。
Decision: **全量重写**：server(117 单元) + web + mcp + scripts 全部纳入，不留下原位 TS 作为最终形态。
Consequences: 两个 blocked 单元（server/src/common/、web/src/api/）也必须解阻塞；keep 的 17 个 UI 单元也要 Rust 替代（见 ADR-004）。

## ADR-003: Equivalence bar — 归一化相等；错误 code 是契约、message 文案不是
Status: accepted (2026-12-19)
Context: `app replay` 默认逐字节比 error message。本项目的接口统一返回 `{code, data, message, timestamp}`，`code === 0` 成功（CLAUDE.md 铁律 2）。
Decision: HTTP 响应 status / 关键 header / body 归一化后相等（key 顺序、浮点格式、空白不较真，业务字段逐字段相等）；错误 **code 属契约，message 文案不属**；timestamp 视为噪声。
Consequences: `app record` 的 normalize 处理时间戳/ID；错误比对放宽文案。

## ADR-004: UI keep units — 用 Rust 替代（不是留 React）
Status: accepted (2026-12-19)（用户明确：Q4 用 rust 替代）
Context: analyze 把 web/src 的 17 个 unit（pages/components/App/main.tsx/router 等）判为 keep（UI 代码）。web 依赖：react 18、antd 5、echarts、zustand、react-router-dom、ant-design/icons、axios、dayjs、dompurify。
Decision: **用 Rust 替代 UI**，不留在 React/TS。前端技术栈选型待第 2 轮 grill（yew / leptos / dioxus 等）。
Consequences: 17 个 keep 单元的 Rust 等价实现进入范围；antd/echarts 等 UI 依赖需要 Rust 方案或自写。

## ADR-005: Dependencies — 优先开源 crate；无方案则自写
Status: accepted (2026-12-19)（用户明确：Q5 优先考虑开源方案，若无方案自己写）
Context: 42 个依赖：0 个 exact fit，6 个 partial（@prisma/client→sqlx/diesel/sea-orm；express→axum；dayjs→jiff；multer；rxjs→futures/tokio-stream；zod→serde/garde），其余 unknown（@nestjs/common 45 处、class-validator 20、antd 16、@nestjs/platform-express 15、exceljs 11、@ant-design/icons 10、react-router-dom 5 …）。
Decision: 每个依赖**先找开源 crate**（primary sources 调研进 `rust/research/<topic>.md`），找到就用；**没有 crate 就自己写**（照搬语义，不找借口留 TS）。partial 的先用推荐 crate，差异处 record cases 补。
Consequences: 42 个依赖都要各出一份 research 记录；@nestjs/common/class-validator 这类框架层要在 Rust 侧重实现等价语义。

## ADR-006: Checkpoints — 每个 wave 结束停一次；切换前并行 shadow 跑一段
Status: accepted (2026-12-19)
Context: analyze 的 100 piece 分 14 个 wave（wave 0 36 piece 10170 loc；wave 8 最大 10618 loc）。
Decision: 每 wave 结束停下来交你 go-ahead；切换前让 Rust 前门与原 app **并行 shadow 跑**一段时间，再切。
Consequences: 每个 wave 末更新 MAP.md 并写 HANDOFF.md。

## ADR-007: Targets — Linux x86_64 Docker，stable Rust，无硬性体积/速度目标
Status: accepted (2026-12-19)
Context: 现有部署是 Docker（docker-compose.yml / docker-compose.dev.yml，单容器 nginx 反代）、PostgreSQL 16 唯一数据库。
Decision: 目标平台 Linux x86_64 Docker；stable Rust（非 nightly）；无硬性二进制体积/速度目标。
Consequences: 以 docker 构建为验收；不做 wasm/cross-compile 矩阵（除 UI 若选 wasm 框架）。

## ADR-008: Multi-platform & Shared Rust Core (supersedes ADR-004 immediate UI rewrite)
Status: accepted (2026-12-21)
Context: 项目需在 Rust 重写基础上支持 Windows Tauri 桌面安装包，并预留 macOS 与 HarmonyOS 多平台接口。
Decision: 采用「共享 Rust Core (`cms-calc` / `cms-csv` / `cms-offline` / `cms-outbox` / `cms-domain` / `cms-ffi`) + Axum 后端 + Tauri v2 桌面壳」架构，前端继续复用 `web/`（React/TS）供 Web 与 Tauri 共享；macOS 与 HarmonyOS 暂不构建工程产物，仅在 `cms-ffi` 与桌面端 `PlatformAdapter` 保留抽象接口。
Consequences: Core 逻辑三端复用，Windows 安装包可立即打包交付，未来接入 macOS / HarmonyOS 无需重构业务核。

## ADR-009: Database Layer — sqlx + PostgreSQL 16 (reuse Prisma migrations)
Status: accepted (2026-12-21)
Context: 现有 PostgreSQL 16 库由 `server/prisma/migrations/` 维护（72 个 model），需在 Axum 渐进式绞杀期间与原 NestJS 共享同一数据库。
Decision: Rust 后端选用 `sqlx` 直接连接 PostgreSQL 16，复用既有表结构与迁移基线，不破坏 Prisma 迁移链，严格执行 `projectId` 项目隔离过滤。
Consequences: 渐进迁移期间 NestJS 与 Axum 可并行读写同一数据库，零停机切换。

## ADR-010: Desktop Local Standalone + S3-Compatible Sync Hub
Status: accepted (2026-12-21)
Context: 桌面端不能只做云端壳 + outbox 回放；需脱离云端服务器具备本地独立功能，并以云对象存储 S3 桶作为多端协同枢纽。
Decision:
- 桌面端（Tauri v2）内嵌 `cms-server` 本地 Axum 服务 + 本地 SQLite（默认 `cms-local.db`）+ 本地附件目录，并同源托管嵌入的 `web/dist`；
- 本地提供登录/项目/供应商/合同/附件等核心业务接口与 S3 配置/同步接口，支持完全离线独立运行；
- 全部同步经由通用 S3 兼容桶（AWS S3 / MinIO / 阿里云 OSS / 腾讯云 COS，可配置 endpoint/region/bucket/AK/SK/prefix/forcePathStyle）：
  `objects/` 业务对象、`files/` 附件、`changes/` 变更日志、`conflicts/` 冲突记录、`manifest.json` 快照清单；
- 多端直接经 S3 桶双向协同（版本号 + 时间仲裁，冲突记录落桶待人工裁决）。
Consequences: 桌面端成为可独立运行的本地完整节点；后续业务模块按同一 SQLite 表 + S3 对象协议逐步补齐（本轮已落地登录/项目/供应商/合同/附件/S3 同步）。

## ADR-011: Windows-First Local Desktop, Cross-Platform Core Boundaries
Status: accepted (2026-12-21)
Context: 现阶段集中打磨 Windows 本地化体验，同时避免把同步/S3/平台能力绑死在 Windows 桌面壳里，未来可接入 macOS 与 HarmonyOS。
Decision:
- 抽出 `cms-sync-core`（纯协议/键布局/合并判定，零网络零 DB）与 `cms-s3`（SigV4 通用 S3 客户端，native-tls 支持 HTTPS）；
- `cms-ffi` 新增 `cms_sync_decide_merge` / `cms_sync_object_key` C-ABI，供 HarmonyOS NAPI / macOS 原生壳直接复用同一同步口径；
- Windows 桌面端补齐本地化能力：单实例、系统托盘、关闭到托盘、开机自启（HKCU Run）、DPAPI 加密 S3 密钥、本地备份（VACUUM INTO + 附件）、NSIS WebView2 检测；
- 平台差异收敛在 `PlatformAdapter`（desktop）与 `local/secret.rs` 前缀分支（`dpapi:` / 未来 `keychain:` / `asset:`）。
Consequences: macOS / HarmonyOS 仅保留接口与构建位（本轮不构建），后续接入不需改动同步协议、合并规则或存储模型。

## ADR-012: Layered Domain Ports, Sync Adapter Registry, Full Module Migration
Status: accepted (2026-12-22)
Context: NestJS 34 个模块需全量迁移到 Rust，且保持前端与 API 信封/camelCase 完全兼容；本地 SQLite 与未来 PostgreSQL 需共用业务契约。
Decision:
- `cms-domain` 提供 `DomainError`、强类型实体与存储无关的 Repository 端口（RPITIT）；
- `cms-server` 拆分 `AppState`（云）与 `LocalState`（本地），`build_router` / `build_local_router` 分离；本地 handlers/store 按模块分文件；
- 同步引擎以对象安全的 `SyncEntityAdapter` + `SyncRegistry` 注册各实体，新增实体只需实现适配器并注册；
- Phase 3 分 5 批迁移（#88 基础数据、#91 履约、#89 财务、#92 文档运营、#90 AI），每批配契约测试；AI 外部 LLM 调用可配置，CI 用本地 mock 验证。
Consequences: 前端零改动；新增模块沿用统一分层；云端 PostgreSQL 模式后续只需补 Repository 实现。

## ADR-013: AI Outbound SSRF Guard and Large Module Decomposition
Status: accepted (2026-12-24)
Context: 审计发现 AI 外呼地址仅校验 http(s) 前缀，未限制本机/内网目标；同时 Phase 3 迁移后出现多个 3000+ 行单体模块，影响维护与并行修改。
Decision:
- AI 配置保存与外呼请求统一走 `validate_ai_base_url`：仅允许 http/https、禁止 URL 内嵌凭据、默认拒绝回环/私网/链路本地/组播/保留网段（含 IPv4 映射 IPv6），并禁用 HTTP 重定向跟随；
- 本地调试与 CI mock 通过环境变量 `AI_ALLOW_PRIVATE_ENDPOINTS=1` 显式放开私网限制；
- 将 `handlers/ai.rs`、`handlers/ai_analytics.rs`、`store/{ai,contracts,procurement,settlement,offline,finance}.rs` 拆分为目录子模块（`mod.rs` + 领域文件），公开导出与行为保持不变。
Consequences: 默认阻止 SSRF 类内网探测；测试与本地 mock 显式 opt-in；后续新增 handler/store 方法可直接放入对应子模块。

## ADR-014: Retain React UI and Decouple Frontend Static Delivery from Rust Binary (supersedes ADR-004 immediate UI rewrite, complements ADR-008)
Status: accepted (2026-12-25)
Context: 项目管理前端包含大量 antd Form/Table/Upload/Modal 与导入向导，重写 Leptos/Dioxus 难以 1:1 保证上传进度、拖拽、校验与权限按钮交互；同时前端表单/上传逻辑调整频繁，若强制依赖 `rust-embed` 内嵌资源会导致每次纯前端发版都需重编 Rust 二进制。`rust-embed` 仅服务前端静态文件，附件上传/下载走 `/api` 动态接口，二者互不影响。
Decision:
- 保留 `web/`（React + antd + ECharts）作为 `keep` UI 单元，不重写 UI 框架；`rust/obligations-source.toml` 仅将 `server/src/main.ts` 与 `mcp/src/index.ts` 作为源迁移入口。
- 前端静态托管按优先级解析：环境变量 `CMS_WEB_DIST_DIR` 指定目录（支持原子切换）→ 当前目录 `./web/dist`（开发/预发磁盘直读）→ `embed-web` feature 下 `rust-embed` 内嵌资源兜底。
- **发布解耦默认与退出条件**：生产默认可通过挂载/分发 `web-dist` 目录实现纯前端独立发版（无需重编后端二进制）；若前端改动引入新的后端 API 字段/路由、上传下载协议变更或与后端常量不一致，则进入绑定发布，必须升级 Rust 二进制版本，并通过 `/api/meta/rust` 与前端构建元数据做最低兼容版本自检。
Consequences: 消除 UI 重写回归风险；纯前端调整无需重编二进制，跨协议变更明确走二进制升级；附件 API 链路完全不依赖静态托管方式。

## ADR-015: Dual-Backend Store (Metadata Only) and AttachmentStorage Adapter with Two-Phase Commit
Status: accepted (2026-12-25)
Context: 云端去 NestJS 后需直连 PostgreSQL，同时桌面端继续使用 SQLite。附件二进制若存入 PG `bytea`/large object 会拖垮备份、WAL 与内存；而上传涉及「写物理内容 + 写元数据 + 更新业务关联」，跨文件系统/S3 与数据库没有单一 ACID 事务，处理不当易产生孤儿文件或半截可见文件。
Decision:
- D1 双后端统一的是**元数据表与业务 Store 代码**（`DbPool` 支持 `Postgres(PgPool)` 与 `Sqlite(SqlitePool)`，统一占位符、方言与类型解码；SQLite 强制 WAL、`busy_timeout=30s`、`foreign_keys=ON`；PG 批量更新排序加锁防死锁），**绝不把附件二进制纳入 DB 双后端**。
- 附件二进制独立走 `AttachmentStorage` trait（`LocalFsStorage` 基于 `UPLOAD_DIR`/桌面 `files/`，`S3Storage` 基于 `cms-s3` 支持流式读写、`Range` 透传与 `CopyObject`），由 `STORAGE_DRIVER=local|minio` 工厂选择。
- 新增独立元数据侧车表 `cms_attachment_blobs`（`storage_key`、`staging_key`、`size_bytes`、`sha256`、`status`(`pending|committed|orphan|deleting`)、`project_id`、`uploader_id`、`batch_id`、`idempotency_key` 唯一索引、`committed_at` 等），不破坏既有 Prisma 表结构。
- **两阶段提交**：A. 流式写入存储暂存区并增量计算 sha256（不占 DB 事务）→ B. 短 DB 事务校验权限与幂等键、写入 `pending` 元数据与业务关联并提交 → C. 同卷原子 rename（或 S3 CopyObject+Delete）落正式键并更新 `committed`。配套启动对账器（补标已落键的 `pending`）与超期孤儿暂存清理器。
- 保留存储键项目前缀 `p/<projectId>/` 与 `storage-keys.ts` 语义（含历史键归属反查），确保跨项目权限隔离不回归。
Consequences: 元数据与业务逻辑在 PG 和 SQLite 间完全复用；大附件不进入数据库；进程崩溃或事务回滚均可幂等恢复，不暴露半截文件、不产生不可追溯孤儿对象。

## ADR-016: Streaming I/O Boundaries, Explicit Migration Entrypoint, Three-Tier TLS, and DB-Queue Async Import
Status: accepted (2026-12-25)
Context: NestJS 原实现部分上传使用 `memoryStorage()` 整包入内存，下载非 Range 分支 `read()` 整包缓冲；过去由 nginx 承担 `client_max_body_size 50m`、`proxy_read_timeout 300s` 与 TLS 终止。去掉 Node/Prisma/nginx 后，边界保护必须由 Rust 与部署入口显式承担；同时原 Prisma 迁移不能在 server 启动时隐式执行，大批量导入也不能在请求线程同步做完。
Decision:
- **流式 I/O 与边界**：multipart 逐 chunk 流式写入暂存文件（禁止 `field.bytes()`），下载流式发送（Range 走 seek/read_range 或 S3 Range 流）；按路由精确配置限额（`/api/files/upload` 单文件 50MB / 最多 10 个 / 合计 50MB，签章 20MB，通用导入 10MB，AI 50MB），普通 JSON 路由收紧默认 body limit；配置请求总超时、body 空闲超时、全局/单用户并发上传 Semaphore 与 `TempFileGuard` 断连清理。
- **下载与安全头契约**：严格对齐 `FileServeController` 的项目成员归属校验与历史键反查、单段 Range（206 / 416 + `Content-Range`）、`Cache-Control: private, max-age=0`、`X-Content-Type-Options: nosniff`、`Content-Security-Policy: default-src 'none'; sandbox`。上传保留 `DANGEROUS_UPLOAD_EXTS` 黑名单并叠加文件名净化、魔数嗅探与可插拔病毒扫描钩子（`CMS_CLAMAV_ADDR`）。
- **代理与 TLS 三层方案**：生产镜像不含 Node/Prisma/nginx；支持 (a) 云 LB 终止 TLS（默认推荐）、(b) 可选薄反代 `docker-compose.proxy.yml`（极简 Caddy 仅做 TLS 与慢连接缓冲、流式透传）、(c) Rust 内建可选 `rustls`（HTTP/2 ALPN 与证书热重载）；后端统一正确解析 `X-Forwarded-Proto`。
- **显式迁移入口**：`cms-admin migrate` 负责兼容 Prisma `_prisma_migrations`（校验 `migration_name` 与 SHA-256 `checksum`，已执行 0 重跑）并执行 `cms_*` 增量迁移（大表索引并发创建、`lock_timeout` 保护）；容器 entrypoint 只执行 `cms-admin migrate && exec cms-server`，`cms-server` 启动绝不跑 DDL；存储桶/目录初始化在 `cms-admin init-storage`（及受控幂等 Seed）完成。
- **DB 队列异步导入**：大批量导入采用 `ImportTask` 表队列 + tokio 受控 worker（PG `FOR UPDATE SKIP LOCKED` 或条件 CAS 领取，对齐 NestJS `(id,status,lockedAt)` 语义），支持 `dedupe_key` 去重、心跳与 `reap_stale_tasks` 僵死回收、分阶段（解析→校验→staging→事务提交→附件提交→错误报告 Excel 与通知/操作日志），不强制依赖 Redis。
Consequences: 大附件不撑爆内存且慢连接可控；生产不依赖 Node/Prisma；迁移成为可审计的显式运维动作；批量导入具备幂等、可观测进度与崩溃恢复能力。

## ADR-017: Rust cms-mcp, Consistent DB+Attachment Backup/Restore, and Desktop Data Retention
Status: accepted (2026-12-25)
Context: TS MCP 文件下载/上传虽按本机路径传参，但内部仍 `arrayBuffer()`/`readFile()` 整包入内存；系统恢复若只 dump 数据库而不核对附件内容，会出现元数据指向不存在或已变更文件。桌面端本地合同与附件存于用户数据目录，升级/卸载必须保留。
Decision:
- `rust/cms-mcp` 完整重写 MCP 服务（stdio + Streamable HTTP）：覆盖 8 个核心工具（含 `cms_import` 的 `validateOnly`、`cms_export`、`cms_download_template`、`cms_export_contract_word`）+ 构建期生成的只读 `PLUGIN_MCP_TOOLS`（保持仅 GET）+ resources + prompts；工具名、schema、描述、`annotations`、审计头（`MCP_ACTOR_HEADER` 与工具名头）与返回结构 1:1 对齐，并用从 TS 版导出的 `mcp-tools.golden.json` 做 CI diff 测试。文件上传下载走本机路径 + 流式磁盘读写（禁 base64、禁整包入内存），保留 `CMS_MAX_UPLOAD_MB`（默认 50MB）预检与 401 重试。
- `cms-admin backup` 同时导出一致性 DB 快照（PG 一致性快照/`pg_dump --format=custom` 或 SQLite `VACUUM INTO`）、附件内容/清单（`storage_key`、size、`sha256`，对象存储记录版本信息并给出跨区域容灾说明）及绑定两者的 `backup-manifest.json`；`cms-admin restore` 恢复 DB 与附件后**强制自动执行 `verify-attachments --deep`** 全量 checksum 校验，失败返回非 0。
- CI 新增附件专项矩阵（PG+local dir、PG+MinIO、SQLite+local dir 三组合），覆盖大文件、慢客户端、并发、超时、Range、权限、导入幂等、备份恢复 checksum 与 NestJS 录制回放；CI job 保持 `server`、`web`、`test`、`mcp`、`mcp-e2e` 等既有名称不变（内容切换为 Rust 测试）以免改动分支保护。
- Tauri/NSIS 保持 `deleteAppDataOnUninstall` 关闭（默认不删），桌面升级/卸载均保留 `%APPDATA%\com.cms.contract-management.desktop\` 下的 `cms-local.db` 与 `files/`。
Consequences: MCP 契约零漂移且内存安全；备份恢复具备 DB 与附件双向可验证一致性；CI 分支保护平滑切换且附件风险有专项回归网；桌面用户数据不因卸载/升级丢失。

## ADR-018: Attest 6 families: export, command, flag, route, env, error-path
Status: accepted (2026-12-25)
Context: the ledger cannot prove these families complete (`export`: partial, 3658 listed, 69 not listed; `command`: unknown, 0 listed, 91 not listed; `flag`: unknown, 0 listed, 91 not listed; `route`: partial, 62 listed, 314 not listed; `env`: partial, 51 listed, 77 not listed; `error-path`: partial, 908 listed, 42 not listed)
Decision: attested by a person, because 用户已审查并批准（2026-12-25 授权）：业务行为通过 HTTP 黑盒录制基线（app-cases）与 Rust workspace 契约测试验收；TS AST 检测器无法穷举插件/字典派发与动态路由表，经核对无遗漏对外入口。
Consequences: `app lift` accepts the families as they are listed today; the attestation stops holding as soon as the ledger of any of them changes, and a new one is then needed

## ADR-019: Waive 62 obligations
Status: accepted (2026-12-25)
Context: no recorded case exercises 62 obligations: `route:web/src/api/auth.ts#POST /files/upload`, `route:web/src/api/auth.ts#POST /system/roles`, `route:web/src/api/auth.ts#POST /system/users`, `route:web/src/api/auth.ts#PUT /system/params`, `route:web/src/api/business.ts#POST /contracts`, `route:web/src/api/business.ts#POST /other-projects`, `route:web/src/api/business.ts#POST /projects`, `route:web/src/api/business.ts#POST /projects/import`, `route:web/src/api/business.ts#POST /subcontractors`, `route:web/src/api/business.ts#POST /suppliers` and 52 more, listed in rust/obligations-decisions.toml
Decision: waived, because 保留的 React 前端（web/ 按 ADR-014 不重写为 Rust）HTTP 客户端调用声明：接口行为已由 Rust 后端 HTTP 录制用例与契约测试覆盖（用户 2026-12-25 授权豁免）。
Consequences: `app lift` no longer stops on them, and nothing proves the lifted program reproduces them; delete the entry from the decisions file to make them block again

## ADR-020: Waive 3084 obligations
Status: accepted (2026-12-25)
Context: no recorded case exercises 3084 obligations: `export:reference/mcp-ts/src/cms-client.ts#CmsApiError.constructor`, `export:reference/mcp-ts/src/cms-client.ts#CmsClient.constructor`, `export:reference/mcp-ts/src/cms-client.ts#CmsClient.contextDoc`, `export:reference/mcp-ts/src/cms-client.ts#CmsClient.dictOptions`, `export:reference/mcp-ts/src/cms-client.ts#CmsClient.dictTypes`, `export:reference/mcp-ts/src/cms-client.ts#CmsClient.download`, `export:reference/mcp-ts/src/cms-client.ts#CmsClient.profile`, `export:reference/mcp-ts/src/cms-client.ts#CmsClient.promptText`, `export:reference/mcp-ts/src/cms-client.ts#CmsClient.requestJson`, `export:reference/mcp-ts/src/cms-client.ts#CmsClient.scope` and 3074 more, listed in rust/obligations-decisions.toml
Decision: waived, because 已归档只读参照（reference/）内原 TS 内部模块导出：不单独桥接为 N-API 单元，整体行为由 HTTP 黑盒基线、Rust 契约测试及 44 项同步适配器测试验证（用户 2026-12-25 授权豁免）。
Consequences: `app lift` no longer stops on them, and nothing proves the lifted program reproduces them; delete the entry from the decisions file to make them block again

## ADR-021: Waive 573 obligations
Status: accepted (2026-12-25)
Context: no recorded case exercises 573 obligations: `export:packages/calc/aggregate.js#__esModule`, `export:packages/calc/aggregate.js#auditedAmountOf`, `export:packages/calc/aggregate.js#canonicalMonthKey`, `export:packages/calc/aggregate.js#cumulativeSumByMonth`, `export:packages/calc/aggregate.js#groupSumByMonth`, `export:packages/calc/aggregate.js#groupSumByYear`, `export:packages/calc/aggregate.js#monthSequence`, `export:packages/calc/aggregate.js#settlementAmountOf`, `export:packages/calc/aggregate.js#sortMonthKeys`, `export:packages/calc/aggregate.js#submittedAmountOf` and 563 more, listed in rust/obligations-decisions.toml
Decision: waived, because 保留的 React 前端辅助函数与共享计算 JS/WASM 绑定（Rust 核心对应 cms-calc/cms-csv 已有全量契约测试）：按 ADR-014 保留 React，不重复录制前端内部函数（用户 2026-12-25 授权豁免）。
Consequences: `app lift` no longer stops on them, and nothing proves the lifted program reproduces them; delete the entry from the decisions file to make them block again

## ADR-022: Waive 50 obligations
Status: accepted (2026-12-25)
Context: no recorded case exercises 50 obligations: `env:AI_API_KEY`, `env:AI_BASE_URL`, `env:AI_ENABLED`, `env:AI_MODEL`, `env:AI_PDF_FONT`, `env:BAD_ROW`, `env:BASE`, `env:BODY_WHITELIST_MAX_ALLOW`, `env:CMS_CALC_ENGINE`, `env:CMS_COOKIE_SECURE` and 40 more, listed in rust/obligations-decisions.toml
Decision: waived, because 原 TS 环境变量读取点已由纯 Rust cms-server / cms-mcp / cms-admin 逐一接管或废弃（如 Prisma/NestJS 专用变量）；运行时配置以 Rust 文档与 ADR-016 为准（用户 2026-12-25 授权豁免）。
Consequences: `app lift` no longer stops on them, and nothing proves the lifted program reproduces them; delete the entry from the decisions file to make them block again

## ADR-023: Waive 858 obligations
Status: accepted (2026-12-25)
Context: no recorded case exercises 858 obligations: `error:packages/calc/build.mjs#(module):process.exit(2)`, `error:packages/calc/wasm/calc-node/cms_calc.js#calc_calc_amount:throw e;`, `error:packages/calc/wasm/calc-node/cms_calc.js#calc_calc_benefit_rate:throw e;`, `error:packages/calc/wasm/calc-node/cms_calc.js#calc_calc_benefit_wan:throw e;`, `error:packages/calc/wasm/calc-node/cms_calc.js#calc_calc_cost_wan:throw e;`, `error:packages/calc/wasm/calc-node/cms_calc.js#calc_calc_income_wan:throw e;`, `error:packages/calc/wasm/calc-node/cms_calc.js#calc_calc_price_with_tax:throw e;`, `error:packages/calc/wasm/calc-node/cms_calc.js#calc_calc_rate_nullable:throw e;`, `error:packages/calc/wasm/calc-node/cms_calc.js#calc_calc_total_with_tax:throw e;`, `error:packages/calc/wasm/calc-node/cms_calc.js#calc_mul_decimal:throw e;` and 848 more, listed in rust/obligations-decisions.toml
Decision: waived, because 归档 TS 与共享计算包 JS/WASM 胶水层的内部 throw 语句与 Vite 构建插件导出：不单独桥接为单元，运行时由纯 Rust 服务及 cms-calc 测试覆盖（用户 2026-12-25 授权豁免）。
Consequences: `app lift` no longer stops on them, and nothing proves the lifted program reproduces them; delete the entry from the decisions file to make them block again

## ADR-024: Waive 44 obligations
Status: accepted (2026-12-25)
Context: no recorded case exercises 44 obligations: `error:scripts/check-body-whitelist.mjs#(module):process.exit(1)`, `error:scripts/check-body-whitelist.mjs#(module):process.exit(r.ok ? 0 : 1)`, `error:scripts/check-body-whitelist.mjs#(module):process.exit(violations.length ? 1 : 0)`, `error:scripts/check-import-integrity.mjs#(module):process.exit(1)`, `error:scripts/check-import-integrity.mjs#(module):process.exit(2)`, `error:scripts/check-module-boundaries.mjs#(module):process.exit(1)`, `error:scripts/check-module-boundaries.mjs#(module):process.exit(2)`, `error:scripts/check-module-boundaries.mjs#runSelfTest:process.exit(1)`, `error:scripts/check-query-limits.mjs#(module):process.exit(1)`, `error:scripts/check-query-limits.mjs#(module):process.exit(r.ok ? 0 : 1)` and 34 more, listed in rust/obligations-decisions.toml
Decision: waived, because 旧 Node 运维/校验脚本的 process.exit/throw 退出分支已由纯 Rust cms-admin（check/migrate/backup/verify 等子命令）替代：运行时不再执行这些 .mjs 脚本，不逐个录制（用户 2026-12-25 授权豁免）。
Consequences: `app lift` no longer stops on them, and nothing proves the lifted program reproduces them; delete the entry from the decisions file to make them block again

## ADR-025: Waive 7 obligations
Status: accepted (2026-12-25)
Context: no recorded case exercises 7 obligations: `error:web/src/api/http.ts#(module):Promise.reject(error)`, `error:web/src/api/http.ts#(module):Promise.reject(new Error('登录已失效'))`, `error:web/src/api/http.ts#(module):Promise.reject(new Error(body.message || '请求失败'))`, `error:web/src/plugins/generated/plugin-catalog.generated.ts#applyPluginMenus:throw new Error("插件菜单挂载点不存在：" + spec.parent);`, `error:web/src/utils/offlineOutbox.ts#toEnqueueIntent:throw new Error('非法 op：' + draft.op);`, `error:web/src/utils/procurementTaskDocs.ts#buildTaskModuleDoc:throw new Error('该模块尚未生成');`, `error:web/src/utils/procurementTaskDocs.ts#buildTaskModuleDoc:throw new Error(`${TASK_MODULE_LABELS[moduleType]}尚未发布，无法导出``
Decision: waived, because 保留的 React 前端（web/）内部错误提示语句：UI 按 ADR-014 保持 React 不重写，后端错误响应已由 HTTP 录制基线覆盖（用户 2026-12-25 授权豁免）。
Consequences: `app lift` no longer stops on them, and nothing proves the lifted program reproduces them; delete the entry from the decisions file to make them block again


## ADR-026: Archive Original TS to reference/ and Complete Native Pure-Rust Cutover
Status: accepted (2026-12-25)
Context: 经用户明确授权（“全部按你说的来”），NestJS `server/` 与 TS `mcp/` 已移入纳入 Git 管理的只读参照目录 `reference/`；57 个 Prisma SQL 迁移文件已内嵌至 `rust/cms-storage/prisma-migrations/`，Rust 后端编译与迁移不再依赖外部 TS 目录。`obligations --check` 已通过 HTTP 录制基线、6 个 family 的 attest（ADR-018）及用户授权的分类 waive（ADR-019..025）达到 **零阻塞**。
Decision:
- `server/` → `reference/server/`，`mcp/` → `reference/mcp-ts/`（纳入 Git 只读管理，仅忽略其 `node_modules` 与 `dist`）；运行时与生产镜像完全不引用 `reference/`。
- CI `build.yml` 的 `server` job 改为执行 `cms-admin` 检查、Rust workspace 全量测试（含 PG service 集成测试）、43 用例 `rust-anything app replay` 与 `cms-admin migrate/seed/verify-attachments`；`mcp` 与 `mcp-e2e` 执行 `cms-mcp` 与云端契约测试。所有 CI job 名称保持不变。
- 桥接单元的实证（`rust/storage-key-rs`）已通过 `rust-anything gate`（fmt/clippy/test/diff 16/16 全过）。**不执行工具自带的机械 `app lift` 写入命令**：实测其会在副本中删除 `rust/Cargo.toml` workspace 并把 `rust/` 下所有分层 crate（`cms-calc`/`cms-csv`/`cms-server` 等）视作带 `port.rs` 的临时桥接 crate 而剥除 `wasm-bindgen`/`cdylib` 依赖，破坏现有分层架构。生产代码的纯 Rust 化改由“零 NestJS 反代回退 + 纯 Rust 运行时镜像 + `app replay` 100% 通过”直接验收。
Consequences: 仓库主开发、测试、部署、MCP 与安装包构建链全部为纯 Rust；原 TS 仅在 `reference/` 中作历史查阅；用户批准的豁免范围与理由完整记录在 ADR-018..025 与 `rust/obligations-decisions.toml` 中，可随时撤销重审。
