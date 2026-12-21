# Whole-app 全量重写 — grill 第 1 轮（待用户答复）

数据：`docs/rust-whole-app-analyze-2026-12-19.json`（`rust-anything analyze . --include '**' --whole-app --json`）

- shape: server；18 个入口（server/src/main.ts + mcp + 16 个 scripts）
- 117 单元：ready 56 / caution 42 / blocked 2 / keep 17；92,161 行 / 567 文件
- 100 pieces / 14 wave；69 条 decisions（`whole_app.decisions`）
- 42 个依赖：0 个 exact fit，6 个 partial（@prisma/client→sqlx/diesel/sea-orm、express→axum、dayjs→jiff、multer、rxjs、zod），其余 unknown

## 第 1 轮问题（frontier）

1. **Q1 形态**：整个 app 是 HTTP server，入口是 server/src/main.ts（+ mcp 服务 + 16 个 node 脚本）。是否用 axum 做 Rust 前门接管服务器入口？
2. **Q2 范围**：33 个 NestJS 模块 + 117 单元全量重写，还是只做「全量」范围的一个子集（如只 server 后端，不含 web/mcp/scripts）？
3. **Q3 等价性 bar**：HTTP 响应（status / 关键 header / body）逐字节相等，还是归一化后相等（key 顺序、浮点、空白、错误文案）？错误文案是否属契约？
4. **Q4 UI keep 单元**：web/src 的 17 个 keep unit（pages/components/App/main.tsx/router）怎么办——Rust 替代（如 WASM + yew/leptos）还是留在 TS/React？
5. **Q5 依赖**：42 依赖里 0 exact、6 partial、其余 unknown（@nestjs/common 45 处、class-validator 20、antd 16、exceljs 11）。是否接受「不找等价 crate，而是照搬语义重写」的做法？
6. **Q6 检查点/切换**：多久停一次给你 go-ahead？切换是「一次切」还是「先与原 app 并行跑 shadow」？
7. **Q7 目标**：平台（Linux/Docker？）、最低 Rust 版本、打包/体积/速度目标？

推荐答案见聊天回复。