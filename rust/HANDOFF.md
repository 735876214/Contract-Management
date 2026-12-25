# HANDOFF — whole-app Rust 全量迁移接续说明

## 迁移状态：已完成（终局）
- **Wave 0（PR #97，`6d944ec`）**：ADR-014..017、`MAP.md`/`GLOSSARY.md`/`HANDOFF.md`、`obligations-source.toml` 与 43 个 HTTP 黑盒录制用例（`rust/app-cases/`）。
- **Wave 1 / Wave 3（PR #98，`09d6d91`）**：
  - `cms-storage`：Prisma `_prisma_migrations` checksum 桥接迁移（57 个迁移内嵌于 `cms-storage/prisma-migrations/`，0 重跑）、幂等 Seed、`AttachmentStorage`（local/S3 流式、Range、两阶段提交、checksum 校验）、backup/restore 一致性；
  - `cms-admin`：`migrate`/`seed`/`init-storage`/`verify-attachments`/`backup`/`restore`/`scan-legacy-attachments`/`healthcheck`/`gen-cert`/`check`；
  - `cms-mcp`：stdio + Streamable HTTP（会话管理、TTL 回收、Bearer 鉴权），黄金清单 10 工具 schema 对齐、流式上传下载与审计头；
  - `cms-server/src/cloud/*`：原生 PG 鉴权/菜单/项目/供应商/字典/导入任务/通用模型读写、流式附件上传下载、`static_web` 托管前端 `web/dist`、`import_worker` DB 队列执行器。生产 `build_router` 已无 NestJS `proxy_to_upstream` 回退。
- **Wave 2（PR #99，`0289f1e`）**：白名单参数化通用写操作与乐观锁 `version`（`generic_mutate.rs`），扩展 20+ 业务模块原生 PG 写路由。
- **终局归档与 CI 切换（PR #100）**：
  - 原 NestJS `server/` 与原 TS `mcp/` 归档至 `reference/server` 与 `reference/mcp-ts`（仅作参考与基线 `db-reset` Prisma Client 来源，生产运行与镜像均不再包含 Node/Prisma/nginx）；
  - `obligations . --check` 清零（ADR-018 attest，ADR-019..025 经用户授权 waive；`obligations-decisions.toml` 入库）；
  - `storage-key-rs` 桥接 crate `gate` 通过（16/16 diff 匹配）；
  - 按 ADR-026 采用原生纯 Rust 验收（生产 `build_router` 零回退 + 纯 Rust 运行时镜像 + 43/43 黑盒回放 100% 匹配），未执行破坏性机械 `app lift`（避免破坏既有 workspace 分层 crate）；
  - CI `server`、`mcp`、`mcp-e2e` 全部切换为纯 Rust 门禁（保留 `server`/`web`/`mcp`/`mcp-e2e`/`test`/`build`/`windows-installer` job 名称不变），镜像构建改为纯 Rust 单进程运行时。

## 运维与验证命令
- 本地回放前置：准备 PG 16 并设置 `RECORD_PG_HOST` / `RECORD_PG_PORT` / `RECORD_PG_USER` / `RECORD_PG_PASSWORD` / `RECORD_PG_DB`（默认对应本机 Docker 55432 录制库），在 `reference/server` 下 `npm ci --ignore-scripts` + `npx prisma generate` 供 `scripts/rust-record/db-reset.cjs` 重置数据使用。
- 回放命令：`node scripts/rust-record/replay-baseline.mjs "<cms-server 二进制路径>"`。
- 生产部署：容器入口先执行 `cms-admin migrate && cms-admin seed`（或显式 operator 执行）再启动 `cms-server`；附件一致性用 `cms-admin verify-attachments [--deep]`，备份恢复用 `cms-admin backup --out <dir>` / `cms-admin restore --from <dir>`。

## 关键约束（持续有效）
- 版本固定 `1.4.0`（不 bump、不打 tag/release）；`web/` React 交互不改；macOS/HarmonyOS 不构建。
- 安装包只走 GitHub Actions，不在本地打包安装包；合并 PR 用 `gh pr merge --squash --delete-branch`（禁 `--admin`）；只显式 `git add <paths>`。
- 桌面端 Tauri 代码位于 `desktop/src-tauri`，共用 `cms-storage` SQLite 本地库与本地附件目录，升级/卸载不得删除用户附件目录。
