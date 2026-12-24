# HANDOFF — whole-app Rust 全量迁移接续说明

## 当前进度与位置
- 计划：用户批准的 v2 强化方案（附件与元数据解耦、流式 I/O、两阶段提交、显式迁移、DB 队列异步导入、React 保留）。
- **Wave 0 已合并 `main`（PR #97，`6d944ec`）**：ADR-014..017、MAP/GLOSSARY/HANDOFF、`obligations-source.toml` 与 43 个 HTTP 录制用例（`app replay` 原 NestJS 43/43 通过）。
- **当前在 `feat/rust-full-wave1-admin-storage` 分支工作区（Wave 1 + Wave 3 + 部分 Wave 2/5 并行推进）**：
  - 新增 crate `cms-storage`（Prisma checksum 迁移桥接、幂等 Seed、`AttachmentStorage` local/S3 流式、两阶段提交、元数据对账与 `verify`、backup/restore）；
  - 新增 crate `cms-admin`（`migrate`/`seed`/`init-storage`/`verify-attachments`/`backup`/`restore`/`scan-legacy-attachments`/`healthcheck`/`gen-cert`/`check`）；
  - 新增 crate `cms-mcp`（stdio + Streamable HTTP，黄金 schema 10 工具对齐、8 核心工具 + 2 插件工具、流式上传下载与审计头，测试全绿）；
  - `cms-server` 新增 `cloud/*`（原生 PG 鉴权/项目/供应商/字典/导入任务/通用模型只读查询、流式附件上传下载、`static_web` 静态前端托管、`import_worker` DB 队列执行器）。
- **Docker 环境**：`cms-rec-pg`（PostgreSQL 16，宿主机端口 55432，user `cms` / password `postgres`）已启动并应用全部 57 个 Prisma 迁移。

## 接下来做什么
1. 跑通 `cargo test --workspace` 与 `cargo test`（desktop/src-tauri），提交推送当前分支并创建 PR（Wave 1+3）。
2. 构建 `cms-server` 后运行 `node scripts/rust-record/replay-baseline.mjs` 对 43 用例做 `app replay`，收敛已接管路由的差异；逐步补齐剩余写路由（合同/结算/收付款/发票等状态机）最终摘除 `proxy_to_upstream`。
3. CI `build.yml` 将 `mcp`/`mcp-e2e` 切到 `cms-mcp`（保留 job 名称），后续 Wave 5 归档 `reference/` 并推进 `obligations --check` 清零与 `app lift`。

## 关键约束与避坑
- 版本固定 `1.4.0`；`web/` 不改；安装包只走 GitHub Actions；`--admin` 禁用；只显式 `git add <paths>`。
- 本机 Docker Desktop 已启动，直接用 Docker PG 做测试（不要用便携版 PG）。Docker Hub 拉 `minio` 当前报 denied，MinIO/S3 测试可在 CI 或用本地 stub 验证。
- 本机 cargo 并发跑两个会互相等缓存锁，务必**串行执行**并带 `--offline`（及 `$env:CARGO_NET_OFFLINE='true'`）；`[profile.dev] debug = 1` 与 `num-bigint` 优化已写入 `rust/Cargo.toml` 加速链接与 RSA 生成。
- PowerShell 5.1 不支持 `&&`；不要把 `password`/`secret` 字面量直接写进会被提交的文件而不做防泄密检查（`app record` 会拒绝提交含环境密钥值的 case）。
