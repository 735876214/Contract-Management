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
