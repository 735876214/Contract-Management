# MAP — whole-app Rust port (Contract-Management)

> 目标：把 Contract-Management 全量重写成纯 Rust app（原 TS 代码只留作参照）。
> 状态：**Phase 0–3 已完成**（34 模块已迁移到 Rust 本地模式，见 DECISIONS.md ADR-012）。
> 事实底账：[docs/rust-whole-app-analyze-2026-12-19.json](../docs/rust-whole-app-analyze-2026-12-19.json)。

## 文件索引

- `rust/DECISIONS.md` — ADR-001..007（第 1 轮已确认）
- `rust/GLOSSARY.md` — 领域词表
- `rust/GRILL-ROUND-1.md` — 第 1 轮问题原文
- `rust/HANDOFF.md` — 换会话时的接续说明（有则写）
- `rust/PORT_MAP.md` — `rust-anything map --write` 生成（尚未生成）
- `rust/research/<topic>.md` — 依赖调研（尚未写）
- `rust/app-cases/` — `app record` 的记录（尚未生成）

## 现状（事实）

- shape：server；18 个 entry point；117 单元 = ready 56 / caution 42 / blocked 2 / keep 17；92,161 行 / 567 文件。
- 100 piece / 14 wave；69 条 analyze decisions → 第 1 轮已答 7 条，其余在后续轮补。
- 两个 blocked：`server/src/common/`（3352 loc）、`web/src/api/`（4107 loc，含 store/utils）。
- 6 个 tangled 组合：见 analyze whole_app.pieces[].tangled。

## 已确认的决策（详见 DECISIONS.md）

- ADR-001: axum 前门接管 server 入口
- ADR-002: **全量重写**（117 单元全做，含 web/mcp/scripts）
- ADR-003: 归一化相等；错误 code 契约、message 不契约
- ADR-004: **web UI 也用 Rust 替代**
- ADR-005: 依赖优先开源 crate，无则自写
- ADR-006: 每 wave 结束停一次 go-ahead；切换前并行 shadow
- ADR-007: Linux x86_64 Docker，stable Rust，无硬性体积/速度目标

## 单元状态

（尚未开始。按 analyze 的 14 个 wave 推进；wave 0 有 36 个 piece。）

## Open questions（第 2 轮 grill 已发）

- 前端 Rust 框架选型（yew / leptos / dioxus …）
- antd / echarts / react-router-dom / zustand / ant-design/icons 的 Rust 替代
- 是否保留原 HTML/API 契约不变（路由路径、query 名、JSON 字段名）
- 数据库层选型（sqlx / sea-orm / diesel）
- Prisma schema → 迁移与 DB 一致性
- 认证/JWT 实现（jsonwebtoken 等）
- 是否保留 `/api` 前缀、统一响应包 `{code,data,message,timestamp}`
- 18 个入口的先后（mcp 服务、16 个脚本是否照做）

