# Whole-app 全量重写 — grill 第 2 轮（待用户答复）

上一轮：Q2 全部重写、Q4 UI 用 Rust 替代、Q5 优先开源 crate 无则自写、其余按推荐 → ADR-001..007。

本轮 frontier（由 Q4/Q5 的答案新开）：

1. **Q8 UI 框架**：web 前端 Rust 化用哪个？（leptos / yew / dioxus / sycamore / 其它）
   - 规模：web 195 文件、1.75MB；~30 条路由（router.tsx）。
2. **Q9 UI 组件库**：antd 5（16 处）、@ant-design/icons（10 处）、echarts（echarts-for-react）、dompurify、dayjs、zustand、react-router-dom、axios 的 Rust 替代？
3. **Q10 Web 技术形态**：csr wasm 单页（wasm-bindgen + trunk）还是 ssr（leptos-ssr / axum）？
4. **Q11 契约不变**：HTTP 路由路径（/api 前缀）、query 参数名、JSON 字段名、统一响应包 `{code,data,message,timestamp}` 是否保持完全不变？
5. **Q12 数据库层**：@prisma/client（41 处）→ sqlx / diesel / sea-orm 选哪个？Prisma schema（68 model）怎么转？
6. **Q13 认证**：JWT（@nestjs/jwt、passport-jwt）、@node-rs/bcrypt 用什么 crate？
7. **Q14 入口顺序**：18 个 entry point 里 server/src/main.ts 第一，mcp 服务与 16 个脚本是否也做（全量下要做）？先做谁？
8. **Q15 全量范围下的 keep 单元**：web/src 17 个 keep 单元（含 web/src/pages、components）都做 Rust 替代，是否接受它们排在服务端之后？
