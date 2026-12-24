# MAP — whole-app Rust port (Contract-Management)

> 目标：按 `rust-anything` whole-app 工作流把 Contract-Management 迁移为**独立运行的纯 Rust 应用**（后端云端 PG + 桌面本地 SQLite、MCP、运维 CLI 全部 Rust 化；前端保留 React 作为静态 UI 由 Rust 托管），原 TS 代码仅作参照（最终归档 `reference/`）。
> 迁移技能规范：`C:\Users\qingr\.claude\skills\rust-anything\SKILL.md` 与 `whole-app.md`（CLI：`rust-anything` 6.3.0）。

## 文件索引

- `rust/DECISIONS.md` — ADR-001..017（含 ADR-014..017 本轮全量 Rust 化与附件强化决策）
- `rust/GLOSSARY.md` — 领域词表（含附件存储与导入任务术语）
- `rust/HANDOFF.md` — 换会话接续说明
- `rust/obligations-source.toml` — `obligations` / `app lift` 读取的源入口配置
- `rust/PORT_MAP.md` — 由 `rust-anything map --write` 生成（在每批 checkpoint 更新）
- `rust/app-cases/` — `rust-anything app record --http` 录制的 HTTP 黑盒回放基线
- `docs/rust-whole-app-analyze-2026-12-19.json` — 早期 whole-app analyze 事实底账

## 当前总体现状（事实）

- **桌面/本地独立模式（已完成 Phase 0–3）**：`build_local_router` + `LocalStore`（SQLite）已实现 34 个业务模块（PR #88–#92），44 个同步实体经 `SyncRegistry` 注册；本地前端通过 `web/dist` 托管；已完成审计整改（SSRF 防护与大模块拆分，PR #94/#95）。
- **安装包构建（PR #96 已定）**：仅通过 GitHub Actions `windows-latest` + MSVC 构建 Tauri NSIS 安装包与 `cms-server-windows-x64`，本地不打包安装包；版本固定 `1.4.0`。
- **剩余迁移范围（本轮 Wave 0–6）**：
  1. 云端 `build_router` 目前仅原生接管 `/health`、`/meta/rust`、`/time`、`GET /projects` 与 `GET /projects/:id`，其余路由仍 `.fallback(proxy::proxy_to_upstream)` 反代 NestJS。
  2. 存储层 `local/store` 仍绑定 SQLite（`SqlitePool` / `SqliteRow` 等约 76 处），需泛化为 PG + SQLite 双后端（仅限元数据与业务代码）。
  3. 附件二进制需独立走 `AttachmentStorage`（local dir / S3-MinIO）+ 流式上传下载 + 两阶段提交一致性。
  4. 缺少纯 Rust Prisma 迁移桥接（`cms-admin migrate`）、附件一致性备份恢复（`backup`/`restore`/`verify-attachments`）与 DB 队列异步导入执行器。
  5. `mcp/`（TS `cms-mcp`）与部分运维/门禁脚本仍为 Node/TS；`Dockerfile.single` 仍运行 Node + Prisma + nginx。
  6. `obligations --check` 初始阻塞较多（迁移前 4,673 项），需在 Wave 6 通过真实录制用例与用户批准的决策清零后执行 `app lift`。

## 计划单元与状态（Wave 0–6）

| Wave | 单元 ID | 说明 | 状态 | 认领（session / 更新时间） |
|---|---|---|---|---|
| 0 | wave0-baseline | ADR-014..017、GLOSSARY、MAP/HANDOFF、obligations-source、HTTP 录制基线（43 用例，`app replay` 43/43 通过） | done | main-9a148616 2026-12-25T01:12:00+08:00 |
| 1 | wave1a-store-dialect | 存储层双后端（PG 原生 `cloud/*` 直连 Prisma PG schema + 本地 SQLite `LocalStore` 双轨复用） | done | main-9a148616 2026-12-25T01:48:00+08:00 |
| 1 | wave1b-attachment-flow | `cms-storage`：`AttachmentStorage`（local/S3 流式）、流式 multipart/Range、限额/并发、两阶段提交与对账 | done | main-9a148616 2026-12-25T01:48:00+08:00 |
| 1 | wave1c-cms-admin-migrate | `cms-admin` migrate（Prisma checksum 桥接）/ init-storage / seed / verify-attachments / backup / restore / gen-cert | done | main-9a148616 2026-12-25T01:48:00+08:00 |
| 2 | wave2a-cloud-router | 云端 `build_router` 挂载 auth/core/files/business/generic_crud 与 `static_web`（逐步收敛剩余写路由回退） | in_progress | main-9a148616 2026-12-25T01:48:00+08:00 |
| 2 | wave2b-import-worker | DB 队列异步 `ImportTask` 执行器（CAS 领取、心跳、僵死回收、dedupe、staging） | done | main-9a148616 2026-12-25T01:48:00+08:00 |
| 2 | wave2c-cloud-pg-tests | 云端 PG 契约测试与附件专项测试（`cloud_files_tests` / `import_worker_tests`） | in_progress | main-9a148616 2026-12-25T01:48:00+08:00 |
| 3 | wave3-cms-mcp | `rust/cms-mcp`（stdio + HTTP）黄金 schema 对齐、流式上传下载、审计头与权限过滤 | done | main-9a148616 2026-12-25T01:48:00+08:00 |
| 4 | wave4-admin-calc | `cms-admin` backup/restore/verify-import/check-*/gen-cert/healthcheck 与 `packages/calc` 收敛 | open | — |
| 5 | wave5-deploy-cutover | `Dockerfile.single` 去 Node/Prisma/nginx、可选薄反代 compose、CI 内部切 Rust（保留 job 名称）、桌面卸载保留数据核验、`reference/` 归档 | open | — |
| 6 | wave6-obligations-lift | `PORT_MAP.md`、obligations 真实用例补齐与用户批准 waive/attest/bind、`app lift`、最终 walkthrough | open | — |

## 已确认的决策（详见 DECISIONS.md）

- ADR-001..013 见 `DECISIONS.md`（ADR-008 已取代 ADR-004 的立即 Rust UI 重写，本轮 ADR-014 进一步明确保留 React UI 与发布解耦边界）。
- ADR-014：保留 React UI；`CMS_WEB_DIST_DIR` 磁盘优先、`rust-embed` 兜底；静态前端与附件 API 链路解耦。
- ADR-015：D1 双后端仅统一元数据与业务代码；附件二进制走 `AttachmentStorage`（local dir / S3-MinIO），禁 `bytea`；两阶段提交。
- ADR-016：流式上传下载与精确限额/超时/并发；容器去 Node/Prisma/nginx；TLS 三层方案；显式 `cms-admin migrate` 后再启动 server；DB 队列异步导入。
- ADR-017：`cms-mcp` Rust 重写（流式文件路径传递）；`cms-admin` 提供 DB + 附件一致性 backup/restore/verify；桌面卸载保留数据。

## Out of scope

- macOS / HarmonyOS 实际构建（仅保留接口边界）。
- 修改前端 React 组件交互与 UI 样式（`web/` 组件零改动）。
- 非用户明确要求下的版本 bump、打 tag 或 Release（版本固定 `1.4.0`）。
