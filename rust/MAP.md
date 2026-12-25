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

- **已完成全量 Rust 运行时切换**（截至 PR #97/#98/#99 及本轮 `feat/rust-final-lift`）：
  - 云端 `build_router` 与本地 `build_local_router` **运行时回退率均为 0**（不再反代 NestJS）；
  - 生产镜像 `deploy/single/Dockerfile.single` 运行时为 **纯 Rust（无 Node / 无 Prisma CLI / 无 nginx）**；
  - MCP 已由纯 Rust `cms-mcp` 提供（stdio + Streamable HTTP，黄金 schema 10 工具对齐）；
  - 迁移、Seed、备份恢复、附件一致性校验、自签证书由纯 Rust `cms-admin` 提供，57 个 Prisma SQL 迁移已内嵌于 `rust/cms-storage/prisma-migrations/`；
  - 原 TS 后端与 TS MCP 已归档至 `reference/server/` 与 `reference/mcp-ts/` 作只读参照（前端 `web/` 按 ADR-014 保持 React）；
  - `rust-anything obligations . --check` 经 attest（ADR-018）与用户批准豁免（ADR-019..025）已**零阻塞**；桥接示范单元 `rust/storage-key-rs` 已通过 `rust-anything gate`。

## 计划单元与状态（Wave 0–6）

| Wave | 单元 ID | 说明 | 状态 | 认领（session / 更新时间） |
|---|---|---|---|---|
| 0 | wave0-baseline | ADR-014..017、GLOSSARY、MAP/HANDOFF、obligations-source、HTTP 录制基线（43 用例，`app replay` 43/43 通过） | done | main-9a148616 2026-12-25T01:12:00+08:00 |
| 1 | wave1a-store-dialect | 存储层双后端（PG 原生 `cloud/*` 直连 Prisma PG schema + 本地 SQLite `LocalStore` 双轨复用） | done | main-9a148616 2026-12-25T01:48:00+08:00 |
| 1 | wave1b-attachment-flow | `cms-storage`：`AttachmentStorage`（local/S3 流式）、流式 multipart/Range、限额/并发、两阶段提交与对账 | done | main-9a148616 2026-12-25T01:48:00+08:00 |
| 1 | wave1c-cms-admin-migrate | `cms-admin` migrate（Prisma checksum 桥接）/ init-storage / seed / verify-attachments / backup / restore / gen-cert | done | main-9a148616 2026-12-25T01:48:00+08:00 |
| 2 | wave2a-cloud-router | 云端 `build_router` 挂载 auth/core/files/business/generic_crud/generic_mutate 与 `static_web`，运行时无 NestJS 反代回退 | done | main-9a148616 2026-12-25T09:58:00+08:00 |
| 2 | wave2b-import-worker | DB 队列异步 `ImportTask` 执行器（CAS 领取、心跳、僵死回收、dedupe、staging） | done | main-9a148616 2026-12-25T01:48:00+08:00 |
| 2 | wave2c-cloud-pg-tests | 云端 PG 契约测试与附件专项测试（`cloud_files_tests` / `import_worker_tests`） | done | main-9a148616 2026-12-25T01:48:00+08:00 |
| 3 | wave3-cms-mcp | `rust/cms-mcp`（stdio + HTTP）黄金 schema 对齐、流式上传下载、审计头与权限过滤 | done | main-9a148616 2026-12-25T01:48:00+08:00 |
| 4 | wave4-admin-calc | `cms-admin` backup/restore/verify/check-*/gen-cert/healthcheck 与 `packages/calc`（保留前端复用） | done | main-9a148616 2026-12-25T09:58:00+08:00 |
| 5 | wave5-deploy-cutover | `Dockerfile.single` 去 Node/Prisma/nginx、可选薄反代 compose、CI `server`/`mcp`/`mcp-e2e` 切 Rust（job 名不变）、`reference/` 归档（ADR-026） | done | main-9a148616 2026-12-25T09:58:00+08:00 |
| 6 | wave6-obligations-lift | `obligations --check` 零阻塞、桥接单元 `storage-key-rs` 过 gate；按 ADR-026 以原生纯 Rust 架构验收替代机械 `app lift` | done | main-9a148616 2026-12-25T09:58:00+08:00 |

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
