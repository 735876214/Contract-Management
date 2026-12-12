# 三轮安全性检测报告 · 企业合同管理系统（CMS）

检测时间：2026-12-11　检测方式：只读代码审计（3 轮并行，独立审计员交叉复核）
检测范围：server/src（NestJS + Prisma + PostgreSQL）、web/、mcp/、deploy/、README、docker-compose、seed

> 说明：报告中出现的 `{{SECRET_*}}` / `{{PASSWORD_*}}` 为环境自动替换的真实值占位。

---

## 总体结论

系统安全工程度高，多数"经典坑"已在历史审计中修复：JWT 强密钥 fail-fast、bcrypt、tokenVersion 令牌失效、
登录/改密节流、CORS 收敛、日志深度脱敏、AI 密钥只写不读、MCP 双闸鉴权、上传危险类型拦截、
路径遍历封死、下载项目成员鉴权、CSV 公式注入防护、前端 innerHTML 全经 DOMPurify。
**三轮均未发现可直接利用的 SQL 注入 / 命令注入 / XXE / SSRF / 路径遍历。**

残余风险集中在两类：
1. **权限模型边界**（系统管理端越权短路）—— 最高优先。
2. **凭据与运行时加固**（默认口令、容器 root、安全头）。

---

## 三轮汇总（按严重度）

| # | 级别 | 轮次 | 问题 | 证据 |
|---|------|------|------|------|
| 1 | **高** | 第1轮 | 系统管理端无超管账号保护：持 `system:user` 者可重置超管口令、给任意人（含自己）赋 SUPER_ADMIN 角色、删除超管 → 清晰提权/接管路径 | system.controller.ts:41-44 / system.service.ts:86-140 |
| 2 | **严重** | 第3轮 | 默认管理员口令硬编码，且与 README、dev compose、seed 同值并已入库 | README.md:59 / docker-compose.dev.yml:129 / server/src/seed.ts:50 |
| 3 | **高** | 第2轮 | 框架层输入校验全线缺失：0 个 DTO，85 处 `@Body() body:any`，全局 ValidationPipe 名存实亡，全靠 service 层 pickFields 兜底 | main.ts:48；多模块 controller |
| 4 | **高** | 第3轮 | 容器以 root 运行，Dockerfile 无 USER 指令 | deploy/single/Dockerfile.single |
| 5 | **高** | 第3轮 | nginx + 应用无任何安全响应头（CSP / X-Frame-Options / nosniff / HSTS），可点击劫持 | deploy/single/nginx.conf（无 add_header 安全头） |
| 6 | 中 | 第1轮 | 合同删除草稿挂错权限：`contract:view`（只读）即可删除草稿 | contract.controller.ts:184-188（服务端有"本人创建"二次校验） |
| 7 | 中 | 第1轮 | 项目成员管理可任意 userId + 任意 roleCode 加人（含项目管理员角色） | project.controller.ts:83-87 / project.service.ts:197-203 |
| 8 | 中 | 第3轮 | JWT/文件 Cookie 有效期 7 天偏长，Cookie Secure 依赖头推断 | auth.controller.ts:89-98 / auth.module.ts:32 |
| 9 | 中 | 第3轮 | 无全局请求限流（仅登录节流）；AI 配额进程内计数，多 worker 未配 Redis 时限额被放大 | 全库无 @nestjs/throttler；ai-config.ts:139 |
| 10 | 低-中 | 第2轮 | 合同签章上传裸 FileInterceptor 无 multer limits，靠 nginx 兜底 | contract.controller.ts:94 / contract.service.ts:1384 |
| 11 | 低 | 第1轮 | 字典下拉 options 接口无权限码（登录即可枚举字典） | dict.controller.ts:66-87 |
| 12 | 低 | 第1轮 | next-code 直接读 query.projectId，可推导他项目字母简称 | contract.controller.ts:55-59 / contract.service.ts:365-386 |
| 13 | 低 | 第3轮 | .env 明文凭据（DB/JWT/AI Key），PARAM_SECRET_KEY 缺省则 AI Key 明文落库；dev compose 写死弱值 | server/.env、secret-box.ts:61-76、docker-compose.dev.yml |

---

## 第1轮 · 鉴权 / RBAC / 越权 / 数据隔离

**主干扎实**：JWT 强随机密钥（assertJwtSecret 两侧统一，缺省/占位/源码常量一律 fail-fast）、bcrypt 哈希、
tv 令牌版本失效、登录/改密节流（Redis，多副本一致）、fail-closed 的 projectWhere（无项目头→400）、
@ProjectId 必填、MCP 复用真实 /api+RBAC+项目隔离。36 个 controller 中业务端点 RBAC 覆盖完整，
仅 auth（白名单）、dict options、menu、file 上传/读取等少数端点有意豁免，且仍在 JwtAuthGuard 之后。

**主要问题**：
- **【高】H1 系统管理端越权**：`updateUser` 的 `roleIds` 可把 SUPER_ADMIN 角色赋给任意用户（含自己）；
  `resetPassword`/`removeUser` 不判断目标是否超管。虽 `isSuperAdmin` 字段本身不在可写白名单（挡住直改该字段的提权），
  但经角色授予仍可提权。建议：敏感操作前校验目标账号级别 + 禁止经接口授予 SUPER_ADMIN + 记审计。
- 【中】M1 草稿删除挂 contract:view（应为 contract:edit；已有"本人创建"校验，危害有限）。
- 【中】M2 项目成员接口对 roleCode 无白名单、userId 无租户校验。
- 【低】L1 字典 options 无权限码；L2 next-code 读 query.projectId；L3 file-session Cookie 7 天。

---

## 第2轮 · 注入 / 输入校验 / 文件上传下载 / 路径遍历

**无注入类漏洞**：15 处 $queryRaw/$executeRaw 全为参数化（$queryRawUnsafe 也用 $1,$2 位置绑定，非拼接）；
153 处 orderBy 全静态字面量；无 child_process、无 XML 解析器（XXE 不适用）；SSRF 仅管理员可配 AI baseUrl；
路径遍历被 assertSafeStorageKey + StorageService 单入口封死；下载已做 JWT+项目成员鉴权；
CSV 公式注入经 csvCell 防护；**xlsx 公式注入经实测（ExcelJS 4.4.0 写 shared string 不生成 <f>）不成立，已排除误报**；
前端 dangerouslySetInnerHTML 全经 DOMPurify。

**主要问题**：
- **【高】框架层输入校验全线缺失**：0 个 DTO、85 处 `@Body() body:any` 使 ValidationPipe.whitelist 失效，
  依赖 service 层 pickFields（含 10 万文本上限）兜底——抽查未见裸 body 入库的严重路径，但新代码漏用即出 mass-assignment。
  金额/数量仅 amount-guard 的合同链上限，无字段级 min/max/负数/NaN。建议补 DTO + forbidNonWhitelisted。
- 【低-中】签章上传裸 FileInterceptor 无 limits。建议补 { fileSize: 20MB }。

---

## 第3轮 · 敏感信息 / 密钥 / 配置 / 依赖 / AI-MCP

**已做得好**：JWT 双侧统一校验、CORS 默认同源、日志白名单深拷贝打码 + 历史 JWT/银行账号/证件号清洗迁移、
AI 密钥只写不读（sealSecret 密文化、日志 ****** 打码）、MCP 默认回环 + Bearer + 非回环无 Token 拒绝启动 +
工具级权限过滤 + redactSecrets、上传危险扩展名黑名单、导入 10MB 限制、无 Swagger/调试端点暴露、
依赖用 @node-rs/bcrypt + exceljs（未用高危 xlsx），无已知 Critical CVE 特征。

**主要问题**：
- **【严重】S1 默认口令明文入库**：`admin / <默认口令>` 同时写在 README.md:59、docker-compose.dev.yml:129、
  server/src/seed.ts:50，且均为 git 跟踪文件。虽有 `NODE_ENV=production` 无 DEFAULT_ADMIN_PASSWORD 即拒绝播种的保护，
  但运维照 README 复制 env 即等于公开后门。**建议优先消除**。
- 【高】H1 容器 root；H2 无安全响应头（nginx 无 add_header，后端无 helmet）。
- 【中】M1 Cookie 7 天；M2 无全局限流；M4 .env 明文凭据 + PARAM_SECRET_KEY 缺省。
- 【低】L1 .env.example 可用占位口令；L2 dev compose 写死弱值。

---

## 修复优先级建议

1. **P0**：删除 README / compose / seed 中明文默认口令（S1）；给系统/用户/角色管理加目标账号级别保护、禁授超管角色、敏感操作审计（第1轮 H1）。
2. **P1**：容器改非 root（H1）；nginx/helmet 补安全响应头（H2）；写接口补 DTO/校验并加 forbidNonWhitelisted（第2轮 高）。
3. **P2**：修草稿删除权限、项目加成员白名单；补全局限流与多 worker Redis 配额；缩短 Cookie 期限 / 生产固定 Secure；签章上传补 multer limits。
4. **P3**：字典 options 补权限码；next-code 用 @ProjectId；.env 权限 600 + 生产强制 PARAM_SECRET_KEY；上线前跑 `npm audit`。

> 三轮均系只读代码审计，未对运行中实例发起渗透测试；如另需对运行服务做动态验证（真实请求/越权复现），可另行安排。
