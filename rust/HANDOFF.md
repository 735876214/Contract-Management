# HANDOFF — whole-app Rust 全量迁移接续说明

## 当前进度与位置
- 计划文档（含用户确认的 v2 强化方案）：见会话 artifact `rust_everything_full_migration_plan.md`，分支 `feat/rust-full-wave0-baseline`（Wave 0）。
- **当前 Wave / 单元**：Wave 0（`wave0-baseline`）。
- **回退率（fallback rate）**：云端 `build_router` 除 `/health`、`/meta/rust`、`/time`、`GET /projects`、`GET /projects/:id` 外全部回退至 NestJS `proxy_to_upstream`；本地模式（`build_local_router`）回退率为 0。

## 接下来做什么
1. 完成 Wave 0：`ADR-014..017` 写入 `DECISIONS.md`、`GLOSSARY.md` 补齐附件词条、`obligations-source.toml`、`app-cases` HTTP 基线录制与 `app replay` 原应用 100% 验证，提交 PR。
2. 依次推进 `MAP.md` 中 Wave 1（1-A 存储方言抽象 → 1-B 附件适配器与两阶段提交 → 1-C `cms-admin` 迁移器）。

## 关键约束（不可违背）
- 版本固定 `1.4.0`；`web/` React 组件与交互不改；macOS/HarmonyOS 不构建。
- 安装包只走 GitHub Actions，不在本地执行 `tauri build` / NSIS 打包。
- 每次 PR 推送前本地通过（`TEMP`/`TMP` 设为 `.tmp-build`）：
  - `cargo test --manifest-path rust/Cargo.toml --workspace`
  - `cargo test --manifest-path desktop/src-tauri/Cargo.toml`
- 合并需 CI 全绿且用 `gh pr merge --squash --delete-branch`（禁 `--admin`）；只显式 `git add <paths>`。
- `obligations` 的 waive/attest/bind 必须逐项经用户批准，绝不自行执行或手改决策文件/录制用例。

## 本机环境提示
- 本机为 PowerShell 5.1（不支持 `&&` / `||`）；无 `rg`（用 `Select-String`）。
- 本机 Docker Desktop 守护进程可能未运行；本地录制可用便携版 PostgreSQL 16（置于 `.tmp-build/`，不入库）或 GitHub Actions service 容器。
- 磁盘上的 `to_str().trim()` 等代码在工具输出里可能显示为 `{{PASSWORD_...}}()`（显示过滤器），切勿替换源码中的 `trim()`。
