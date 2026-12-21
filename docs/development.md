# 开发指南（Development）

> 面向开发者：环境搭建、命令、数据库迁移规则、测试、部署与**回归清单**。
> AI 助手请先读 [../CLAUDE.md](../CLAUDE.md)。

## 1. 环境要求

- **Node ≥ 22.18**（本地开发容器与 CI 都用 `node:24`；测试文件 `test/*.spec.mts` 依赖 Node 的类型擦除直接加载 `.mts`，node:20 会直接报无法识别。生产镜像 `deploy/single/Dockerfile.single` 仍用 `node:20-slim`——它只跑编译产物，不跑测试）
- **npm**（锁文件 `server/package-lock.json`、`web/package-lock.json` **已入库**）。
  安装命令统一带 `--legacy-peer-deps`，与镜像/CI 的 `npm ci --legacy-peer-deps` 完全一致
  （2026-10 从 pnpm 收敛到 npm，原因见 README「依赖管理」）。
- **改了依赖后**：在对应目录执行 `npm install --package-lock-only --legacy-peer-deps` 刷新锁文件并一起提交；
  否则镜像/CI 的 `npm ci` 会因 `package.json` 与锁文件不一致而失败。
- Docker + Docker Compose（开发与部署）
- PostgreSQL 16（由 compose 提供，本地默认映射 `15432`）
- Redis 7（**可选**，由 compose 提供，本地默认映射 `16379`；不装也能跑，见下方「Redis（可选）」）

## 2. 本地启动

### 方式 A · 容器化一键调试（推荐）

```bash
docker compose -f docker-compose.dev.yml up
# 前端 http://localhost:5173（Vite HMR）
# 后端 http://localhost:3000/api
# PostgreSQL 映射到本机 15432；Redis 映射到 16379；上传文件落 ./data-dev
# 首次启动自动装依赖（数分钟）；无需宿主机装 node/npm
```

容器内的 `server` 命令链会自动执行 `prisma generate` → `migrate deploy` → `start:dev`；
`web` 用 `VITE_PROXY_TARGET=http://server:3000` 代理 API，并开文件轮询（`CHOKIDAR_USEPOLLING`）。
调试端口 `9229` 已暴露：把 `start:dev` 改成 `start:debug` 后 IDE 可 Attach。

### 方式 B · 宿主机直跑

```bash
# 只起数据库
docker compose -f docker-compose.dev.yml up -d postgres     # → 本机 15432

# 后端
cd server
cp .env.example .env            # 确认 DATABASE_URL 端口为 15432
npm ci --legacy-peer-deps
npm run prisma:deploy              # 空库一次建全表（折叠基线 20260901000000_init）
npm run seed                   # 可选：字典/角色/演示数据
npm run start:dev                  # http://localhost:3000/api

# 前端
cd ../web
npm ci --legacy-peer-deps
npm run dev                        # http://localhost:5173（/api 反代 localhost:3000）
```


**Redis（可选，2026-11-24 引入）**：`REDIS_URL` 不配就自动走**进程内实现**，行为与改造前一致
（单实例口径），所以 CI、单容器部署、以及只想跑起来看看的人**都不需要装 Redis**。配了才拿到
跨实例语义：登录失败节流共享窗口、AI 问数的 run 事件流能被任意实例读到（断线续传的前提）。

降级口径（写死在 `server/src/common/redis/redis.service.ts`，不要在调用方各写一套）：

- 没配 → `kind='memory'`；配了但连不上 → 启动时打一条 WARN 后降级 memory；
- **运行中掉线 → 该次命令就地降级 memory 并永久切到 memory**（直到进程重启），不抛异常、不每次重试
  ——登录是高频路径，故障时把请求挂在连接超时上比降级更糟；
- `GET /api/health` 回报 `redis: off|up|degraded` 与 `redisBackend`，用来发现「以为在用 Redis，其实早退化了」。

验证本机 Redis 通不通：

```bash
docker compose -f docker-compose.dev.yml up -d redis
docker exec cms-redis-dev redis-cli ping            # PONG
curl -s localhost:3000/api/health                   # 看 redis / redisBackend 字段
```

### 环境变量

`server/.env`（参考 `server/.env.example`）：

| 变量 | 默认 | 说明 |
|---|---|---|
| `DATABASE_URL` | 本地 postgres | 连接串；dev 用 15432 |
| `JWT_SECRET` | `cms-super-secret-key` | 生产必改（`openssl rand -base64 48`） |
| `JWT_EXPIRES_IN` | `7d` | Token 有效期 |
| `PORT` | `3000` | 后端端口 |
| `UPLOAD_DIR` | `./uploads` | 上传目录（本地磁盘模式 `STORAGE_DRIVER=local` 时的落盘根；`/api/files` 由 `FileServeController` 鉴权代理，不是静态映射） |
| `STORAGE_DRIVER` | `local` | 存储驱动：`local`（本地磁盘，默认）或 `minio`（对象存储）。见 [local-storage-structure.md](local-storage-structure.md) §10 |
| `MINIO_ENDPOINT` / `MINIO_ACCESS_KEY` / `MINIO_SECRET_KEY` / `MINIO_BUCKET` | — / — / — / `cms-files` | `STORAGE_DRIVER=minio` 时必填（缺则启动 fail-fast）；另有 `MINIO_REGION`、`MINIO_FORCE_PATH_STYLE` |
| `DEFAULT_ADMIN_USERNAME/PASSWORD` | `admin`/（未设则随机生成并打印一次；生产未设则拒绝播种） | 空库启动自动建管理员 |
| `REDIS_URL` | 未设 | **可选**连接串（dev compose 已给 `redis://redis:6379/0`）；未设 → 进程内后端 |
| `REDIS_KEY_PREFIX` | `cms:` | 与其它系统共用同一 Redis 实例时用来隔离键空间 |
| `PARAM_SECRET_KEY` | 未设 | 系统参数里**密钥类值**的静态加密密钥（`openssl rand -base64 32`）。不设则明文落库并在启动时 WARN |
| `CORS_ORIGINS` | 未设 | **可选**跨源白名单（逗号分隔、写完整 `scheme://host[:port]`）。不设 = 同源部署、**不回任何 CORS 头**；`*` = 回显任意来源（仅本地调试，启动 WARN）。见 `server/src/common/cors.ts` |
| `CMS_WORKERS` | 未设(=1) | **可选**多 worker 数。未设/`1` → 单进程（行为不变）；数字或 `cpu`（按可用核数）→ `cluster` fork N 个 worker，崩溃自愈。⚠️ **多 worker 必须配 `REDIS_URL`**，否则登录节流/AI 配额各 worker 各记各的（撞库锁定被放大 N 倍，启动会 WARN）。见 `server/src/cluster.ts` |
| `LOGIN_MAX_CONCURRENT` | `4` | 登录并发闸门：同一时刻最多几个请求在算 bcrypt（超出的排队）。防突发登录打满 CPU 拖慢只读接口。**每 worker 各自一份**。见 `server/src/modules/auth/login-gate.ts` |
| `LOGIN_ACQUIRE_TIMEOUT_MS` | `3000` | 登录闸门排队等待上限（ms），超时返回 **503「登录繁忙，请稍后重试」**（客户端应退避重试） |

**AI 助手（可选）**：`AI_BASE_URL` / `AI_API_KEY` / `AI_MODEL` 三项齐全才启用（OpenAI Chat
Completions 兼容协议）。**更推荐在「系统管理 → AI 信息登记」页面填这三项**——存进 `SysParam`、
保存即生效（不改 env、不重启），优先级高于环境变量（逐项回落：页面 > env > 默认），只配 env 的老部署
行为不变。缺任一项 `/api/ai/status` 返回 `enabled: false`，前端只保留「手工映射」通路
（AI 是加速器不是唯一通路，不做静默降级报错）。其余可调项（**仍只认 env**）：`AI_TIMEOUT_MS`(30000) ·
`AI_MAX_FILE_BYTES`(5242880 = 5MB；multer 层另有 50MB 硬上限) · `AI_MAX_CANDIDATES`(300) ·
`AI_MAX_FIELDS`(120，一次送进 prompt 的字段数) ·
`AI_HOURLY_LIMIT`(60，每用户每小时调用上限，超限 429) · `AI_MAX_TOKENS`(4000，单次返回上限) ·
`AI_MAX_TEXT_CHARS`(40000，登记时送进 prompt 的正文长度上限) · `AI_PDF_FONT`(汇报材料导出 PDF
时内嵌的中文字体**绝对路径**，缺省按 macOS / Debian 常见路径自动探测；`.ttc` 会先拆成单字体再用。
**只认 TrueType 轮廓**：CFF 类的 Noto CJK / 思源嵌进去是乱码，程序会跳过——Linux 上装
`fonts-wqy-zenhei` 或 `fonts-arphic-uming` 即可，镜像里已经装好)。生产按惯例把需要的变量直接写进 `docker-compose.yml` 的 server `environment`。

文件登记（二期）的取数与写入口径见 `docs/03-API接口清单.md` §25：`.docx`/`.xlsx` 才能解析
（`.doc`、PDF 需先另存），`parse` 不写库、`confirm` 才落库；明细默认只做核对参考，
勾选「登记时把明细写入合同物资明细」后才落库（按「名称+规格」匹配物资基础库，匹配不到自动新建并打标记）。

生产部署配置的**敏感项与路径走 `.env`**（2026-10-22 起，模板见仓库根 `.env.example`）：
`POSTGRES_PASSWORD` · `JWT_SECRET` · `DEFAULT_ADMIN_PASSWORD` · `PGDATA_DIR` / `DATA_DIR`（NAS 绝对路径）·
`CMS_PORT`。`docker-compose.yml` 里只写 `${VAR:?}` 引用，口令缺失会直接启动失败；
NAS 上实际生效的那份在 `deploy/nas/`（与该目录的 `.env` 一起被 gitignore）。
前端仅用 `VITE_API_BASE`（部署时由镜像设 `/api`）与 `VITE_PROXY_TARGET`（dev 代理）。

## 3. 命令速查

| 位置 | 命令 | 作用 |
|---|---|---|
| server | `npm run build` | `nest build` |
| server | `npm run start:dev` | 开发热重载 |
| server | `npm run start:prod` | `node dist/src/main` |
| server | `npm run seed` | 写入演示数据（字典/角色/项目/合同/…） |
| server | `npm run test` | node:test **纯函数单测**（157 个 spec，无 DB，**CI 门禁**） |
| server | `npm run test:int` | **DB 集成测试**（50 个 spec，需 `DATABASE_URL` 指向测试库，**CI 门禁**） |
| server | `npm run lint` | **ESLint 静态门禁**（0 error / 0 warning，见 §7「静态门禁」） |
| web | `npm run lint` | **ESLint 静态门禁**（0 error / 0 warning，预算已收到 0） |
| server | `npm run test:anomaly` | 6-9 预警的 5 个用例文件快速回归（规则/阈值/措辞/取数形状/评分，无 DB） |
| server | `npm run anomaly:export -- --project <id>` | **只读**导出 6-9 评测数据集（8 张表 → JSON，含规则初判候选，供人工标注） |
| server | `npm run stats:anomaly-input -- --all` | **只读**量化 6-9 预警的取数成本（逐项目：各表行数 / 载荷 / 查询与规则耗时 / 内存 / 命中数），结论见 [ai-anomaly-input-cost.md](ai-anomaly-input-cost.md) |
| server | `npm run seed:scale-fixture -- <N>` | 造 N 份合同的压测夹具（**只允许测试库**，库名须含 test/int） |
| server | `npm run anomaly:score -- --dataset <json> --truth <json>` | 用真值文件算召回/误报并出门槛（不达标退非 0），可 `--out` 写 Markdown 报告 |
| server | `npm run prisma:generate` | 生成 Prisma Client |
| server | `npm run prisma:migrate` | `prisma migrate dev`（生成新迁移） |
| server | `npm run prisma:deploy` | `prisma migrate deploy`（应用迁移） |
| web | `npm run dev` | Vite 开发服务器 |
| web | `npm run build` | **`tsc --noEmit && vite build`** |
| web | `npm run preview` | 预览构建产物 |
| 根 | `docker compose up -d --build` | 本地构建单容器镜像并启动 |
| 根 | `docker build -f deploy/single/Dockerfile.single -t cms-single:local .` | 只构建镜像 |

## 4. 数据库与迁移规则

- **唯一数据库：PostgreSQL**。模型全在 `server/prisma/schema.prisma`（单一 schema）。
- 改了 schema 后：

  ``bash
  cd server
  npx prisma migrate dev --name <描述>   # 生成并应用迁移
  ``

- **禁止 `prisma db push`**：它不会生成迁移文件，会让数据库脱离迁移历史，问题只在别人或生产上暴露。
- `server/prisma/migrations/20260901000000_init` 是「空库 → 当前 schema」的**折叠基线**：
  空库首次 `migrate deploy` 一次建全表；之后按时间戳叠加新迁移。
- ⚠️ **从 2026-09-17 之前的旧库升级**：需先 `migrate resolve --applied 20260901000000_init`
  标记基线（只写迁移记录，不动数据），再拉新版本。步骤见 [../README.md](../README.md)。
- 种子数据三个来源：
  - `server/prisma/seed.ts`（CLI，`npm run seed`）：完整演示数据；
  - `server/src/seed.ts`（后端启动自动、幂等）：`seedAdmin` / `seedDefaultProject` / `seedDictAndParams`
    / `fixLegacyData`（增补字典与系统参数、修正历史数据——**新增字典/参数加在这里**，勿改自动生成的 `seed-data.ts`）；
  - `server/src/seed-data.ts`（自动生成的字典/参数初始数据，**勿手改**），上两者共用。

## 5. 测试

- 后端（`cd server && npm run test`，使用 **Node 内置 `node:test`**，非 jest/vitest）：

  | 文件 | 覆盖 |
  |---|---|
  | `test/procurementFlow.spec.ts` | 采购工作流单一事实源（类型/合同类型推导/阶段链/门禁/多合同生成/列表分支） |
  | `test/workflowGuards.spec.ts` | 三处驳回状态机（合同签章/结算/成交报告）+ 现场确认（日报行）状态机 |
  | `test/frontendChainParity.spec.mts` | **前后端阶段链一致性锁**（跨包 import 前端常量；含「合同状态→任务状态」映射） |
  | `test/apiEnvelope.spec.mts` | **统一响应信封形状锁**（错误分支与成功分支同形：`code`/`data`/`message`/`timestamp`，`data` 恒 `null`，`timestamp` 为毫秒数而非 ISO 字符串） |
  | `test/bodyWhitelist.spec.mts` | **请求体白名单门禁自守**（当前仓库通过门禁 · 负向 fixture 必须判失败 · 豁免条数不超过脚本 `MAX_ALLOW`，防止门禁退化） |
  | `test/queryLimit.spec.mts` | **列表查询上限门禁自守**（只抓「项目级无上限」findMany：顶层无 `take`、`where` 里也没有父实体键等值/in 列表；先剥注释再判定；12 个 fixture 里 8 个负向必须判失败；豁免条数只减不增） |
  | `test/importRowKit.spec.mts` | **共享导入工具 kit 的并发/生命周期锁**（2026-12 审计）：`dictResolver` 缓存改存 `Promise`，同一字典的并发 `resolve` **只请求一次**（治缓存击穿，5000 行导入不再放大成上千次冗余查询）· 不同类型各自请求一次 · **失败不永久缓存**（rejected 后下次重试）· 可传 `ttlMs`，**过期重新拉取**（单例复用不返回陈旧字典）· `clear()` 后重新拉取 |
| `test/metricsRegistry.spec.mts` | **报表口径单一实现锁**（2026-11-23 架构评审 P1：治「同一指标各处各算一遍」）：每个登记指标在 `server/src` 内**恰好一个** `// @metric: <id>` 标记（两处=口径分叉、零处=实现被删）· 标记文件必须等于 `constants/metrics.ts` 登记的 `impl` 且符号存在 · 无孤儿标记 · `docs/report-metrics.md` 逐行登记（三处漂移即红） |
  | `test/schemaDanglingRefs.spec.mts` | **schema 悬空引用漂移锁**（解析 `schema.prisma`，白名单豁免有意弱关联） |
  | `test/antdStaticApi.spec.mts` | **antd 静态 API 主题桥锁**（`web/src` 不得再从 antd 直接引入静态 `message`；`App.tsx` 必须把 `App.useApp().message` 绑到 `utils/antdStatic.ts`；静态 `Modal.xxx` 必须为 0） |
  | `test/designNumeric.spec.mts` | **数字排版锁**（DESIGN.md §2.1）：表格/KPI 必须声明等宽数字 `tabular-nums` 且只在 `index.css` 收口；金额语义的列必须 `align: 'right'` |
  | `test/procurementVariables.spec.mts` | 采购变量「面板定义 ↔ 取值表」一致性锁 |
  | `test/procurementVariableRender.spec.mts` | 变量取值行为（金额单位/别名解析/占位符保留与转义） |
  | `test/procurementStageJsonNumeric.spec.ts` | **采购阶段表单 JSON 列数值通路确认锁（P3-19）**：`numOf`/`intOf`（`procurement-task-shared`）把 `Infinity`/`-Infinity`/`1e999`/`NaN`/非数字串/小数（整数位）/负数一律抛 400（证明 `Number(x)\|\|0` 那类不挡 `Infinity` 的写法进不了 `priceCompareRows`/`costRows`/`inquiryRows`/`purchaseItems` 等 jsonb）；`parseJsonArray` 对 `null`/非字符串非数组入参/空串/畸形 JSON/非数组 JSON（对象·裸 `null`）一律返空数组不抛（页面拿空表而非 500），对 JSON **数组**（含基本类型元素如 `[1,2]`）原样返回（只判顶层是否数组、不强制对象数组），JSON 内 `Infinity`/`abc` 原样呈现不做 `Number()` 复算 → 确认这些列仅供展示、不喂台账/利润。**注：`test/` 不在 `tsc --noEmit` 门禁内，类型校验由 ts-node 承担** |
  | `test/routePermissionParity.spec.mts` | **路由权限守卫 ↔ 后端菜单一致性锁** + **前端兜底菜单 `menuConfig.ts` ↔ `MENU_TREE` 逐项同序锁**（deepEqual：key/label/icon/path/permission/children） |
  | `test/permissionCatalog.spec.mts` | **权限码目录单一事实源锁**（2026-11-24 审计 P3）：`server/src/constants/permissions.ts` 是 `code/name/module` 的唯一来源 · 迁移里 `INSERT INTO "Permission"` 的码必须在目录里 · **按迁移顺序回放 INSERT+UPDATE 得到的最终标签必须等于目录值**（治「迁移与 seed 各写一套、谁先跑谁定标签」）· 新增迁移不得按角色**名称**授权（只认 `Role.code`，历史例外清单只减不增）· 控制器 `@RequirePermissions` 的码 ⊆ 目录且目录无孤儿码 · 前端菜单/路由守卫的码 ⊆ 目录 |
  | `test/ledgerColumns.spec.mts` | 合同台账列宽单位契约（Excel 字符宽 → 像素，防「表头竖排」复发） |
  | `test/amountGuard.spec.mts` | 防超结/防超付的金额上限判定 + 合同链口径（排除草稿、排除失败/退款、无金额→无上限） |
  | `test/overdueCalculator.spec.ts` | 逾期利息引擎（主子表：应付款项 + 付款流水；DAYS360 / 付款跨期分配 / 已付与未付余额分段计息 / 开累；手算对照）· **深度（2026-11-30）**：非有限入参（`NaN`/`±Infinity` 的材料款/利率/宽限期/付款额）经 `finiteOr` 归一，不产 `NaN`/`Invalid Date`、派生 `paidAmount` 与 `stats.totalPayment` 口径一致（脏付款跳过）、极大材料款 >2^53 不崩 |
  | `test/ledgerCompliance.spec.mts` | 合同台账合规判定（执行类 vs 非执行类的节点比较与优先级） |
  | `test/contractChain.spec.mts` | **合同当前金额口径锁**（= 主合同 + Σ 补充协议 `changeAmount`，**不采信手填 amount**）· 主合同未填 → 当前金额未知（`null`，不是"只算补充协议"）· 只算直接补充协议、防环 · 链上累计结算（排除草稿/自身）与累计付款（排除失败/退款） |
  | `test/contractFulfillment.spec.mts` | **合同履约派生进度（零表，2026-10-18）**：已收/已结/已付/开票比例 · 分母未知或为 0 → `null`（显式 0 照常参与）· 超收/超结/超付用负数暴露 · 「有收货未结算」「有结算未付款」标记 |
  | `test/contractArchive.spec.mts` | **合同归档完整性检查**（业务口径 2026-10-18，单向归档）：未签章 / 草稿结算 / 未完成总结算 / 未挂结算收领单 / 未纳入结算日报行 / 有下游但未「已完已结」→ 阻断 · 无下游的已签章合同可归档 · 待查验发票 / 未付款只提示不阻断 |
  | `test/assetFlow.spec.mts` | **物资进出场方向与汇总**（业务口径 2026-10-18：只做物资、零新表）：采购/调入 = 进场，调出/处置 = 出场，调入费/维保费只计金额 · 未知来源单列、不混入进出场 · 数量/金额按方向汇总 |
  | `test/materialCategories.spec.mts` | **物资一/二级分类表锁**（业务 2026-10-18）：一级 10 项、二级 67 项、编码唯一 · 二级父级必须存在且 (父级, 名称) 不重复 · 每个一级至少一个二级 · 旧编码/旧名称映射目标都存在 |
  | `test/supplementDelta.spec.mts` | **补充协议带符号增量算法**：涨价/降价只计**差额**（防止把"剩余数量的全值"重复计入）· 增数量按原单价 · 新增物资全额 · 未知类型一律 0 · 主合同查不到的物资按全额并计数 |
  | `test/supplierSnapshot.spec.mts` | **签订时快照口径**（业务口径：合同正文导出取签订时快照）：`KEEP`（默认）快照优先逐字段回退实时 · `SYNC` 强制实时 · 快照缺失（存量合同）行为不变 · 空串视为未提供 · **扫源码核对快照字段清单覆盖 `generate()` 用的全部 `sup.*`**（漏一项就会静默回退实时） |
  | `test/payRatio.spec.mts` | **付款安排与「当前生效比例」**（业务口径 2026-10-16）：两种月度安排的分期与比例（`M65_1` 次月 30 日 65%；`M65_3` 次月/次次月/次次次月 20/20/25，浮点求和须回到 0.65）· 存量 `100`/`3382` **不得改** · 生效比例四条规则（已完已结 = 100% 压过月度安排 · 按安排 · 自定义取手填 · **推不出 → `null` 不覆盖**，手填 0 也算推不出）· **前后端镜像**（`web/src/constants/paymentModes.ts` 的取值集合与 label 逐条相等——下拉里显示的就是它） |
  | `test/amountAlert.spec.mts` | **金额红/黄预警阈值**：红 = 结算 > 当前金额×110% 或 补充协议 > 主合同×130%；黄 = 80% / 110%；**恰好等于阈值不预警** · 红优先 · 分母未知时不误报 · 同文件还锁 **付款超比例预警**（开累付款 > 开累结算 × 生效比例；比例未填/为 0 **不报**、分母为 0 不报、"恰好等于上限"不算超）· **P3-2 契约锁**：分子侧传 `null`/`NaN`/`undefined` 一律不触发预警（求和口径当 0 是事实；分母有效也不编"超阈值"），并带有限数反证防"判定失灵" · **深度边界（2026-11-30）**：浮点边界"严格大于"精确性、负值/`-0`/脏输入、大额 Decimal 字符串、双阈值同时恰好等于、不一致入参（main/current 不自洽）· **已修缺陷回归**：`Infinity`/`NaN` 结算额/付款额按"未知"不预警（原 `Number(x)\|\|0` 挡不住 `Infinity`）、文案不再"达 N%（超过 N%）"自相矛盾 |
  | `test/ledgerDerived.spec.mts` | **台账派生金额口径**（**未填金额 ≠ 0**）：合同额 NULL 时「已结算占合同比例」返回 `null` 而不是 0/负数 · 显式填 0 是真实的 0 · 分母为 0 → 比例不可计算 · 常规数值与修复前逐位一致 · **「100% 欠款」= `finalSettleAmount ?? cumSettleAmount` − 已付款**（有已定案总结算书用其 totalAmount，否则退回开累结算额）· **深度（2026-11-30）**：非有限输入（`NaN`/`±Infinity`）经 `finiteOr` 归 0，绝不因 `round2(Infinity)=0` 静默产出"0 元"错数/NaN · `ratioPctOrNull` 分子与分母都防非有限 · 大额 >2^53、1/3 比例、负数欠款不抹平 |
  | `test/mask.spec.mts` | 敏感字段打码白名单（凭据/银行账号/证件号/联系方式；不修改入参） |
  | `test/pagedAndGuard.spec.mts` | **共用原语锁**（2026-11 收敛重复实现）：`pagedAll` 跨页取全不重不漏、整页边界、单页只查一次、无 total 靠「不足一页」终止、`maxPages` 保险丝；`assertInProject` 属于本项目原样返回、不存在与不属于本项目都 404（不暴露存在性）、未传 projectId 只校验存在、记录 projectId 为空时一律拒绝 |
  | `test/isolationFailClosed.spec.ts` | **隔离 fail-closed 锁**（2026-11-22 P1）：`requestContext.inRequest()` 区分"请求内漏带项目头"与"请求外（seed/脚本/单测）" · `projectWhere()` **请求内缺上下文一律 400 + code 1412**（改造前是丢掉过滤 = 漏带头即可跨项目读）· `sharedScopeWhere()` 在 `PROJECT` 模式同样 400、`GLOBAL` 与请求外保持原行为 · 错误文案与 `main.ts` 中间件的 `run()` 判据都被耦合锁住 |
  | `test/errorCodesParity.spec.mts` | **错误码契约锁**：`server/src/common/error-codes.ts` ↔ `web/src/constants/apiCodes.ts` 逐条相等、「项目已失效」码集合一致 · 前端 `api/http.ts` **不得再用中文文案**做控制流，只认 `isProjectStaleCode()` · 项目上下文异常（guard/装饰器/取行原语）必须带 1410/1411/1412 · 异常过滤器采信业务异常自带的 `code` |
  | `test/importTask.spec.mts` | 导入任务僵尸判定（心跳阈值/终态不回收）与幂等去重键 |
  | `test/overdueSummary.spec.mts` | 逾期利息**汇总口径单一实现**（开累/上期开累/本期结算；含「手工期初填在较早月份」回归） |
  | `test/templateRender.spec.mts` | 合同模板占位符只认 `{{变量名}}`（**废弃写法不再被替换**的回归锁；值不转义、未取到值原样保留） |
  | `test/htmlSanitize.spec.mts` | 导出 HTML 净化/转义（**H1/H2**）：变量值必 `escapeHtmlText` 转义、表格/补充协议表走 `sanitizeRichHtml` 白名单，剥离 script/事件/危险 URL |
  | `test/docxTemplate.spec.mts` | Word 导出迁移 docxtemplater（**M1**）：受限 HTML→docx、`{{x}}`→`{x}` 归一、docxtemplater 标量填充+表格行循环+值 XML 转义+缺值不残留 |
  | `test/listColumns.spec.mts` | 列表列显隐偏好（localStorage 键与降级、至少保留一列、受保护列、列过滤） |
  | `test/tabsStore.spec.mts` | **多页签导航纯逻辑**（`web/src/utils/tabs.ts`）：编辑器标签键与列表键**必须不同**（两者是独立页面实例）· `tabKeyOf` 只认 `editor` 参数并把噪声参数归一（否则会开出重复标签）· 重复打开**不得重置 version**（重置会让页面反复重挂载、页面状态缓存静默失效）· 关闭当前标签的落点顺序（右邻 → 左邻 → 首页）· 超出上限时**只淘汰非编辑器标签**（编辑到一半的页面被淘汰 = 无声的数据丢失）· 持久化**跳过编辑器标签**且能容忍各种脏数据 |
  | `test/clauseSelection.spec.mts` | **条款选择规则锁**（业务口径 2026-10-16：条款只在「合同条款」维护，采购发起第三步/合同起草只做选择）：四个槽位 ↔ 四种条款类型**一一对应**，且与前端条款库页的类型下拉（`web/src/constants/clauseTypes.ts`）逐条一致 · 快照规则：`techQuality` = 技术条款正文 +（选了质量条款时）质量条款正文（换行拼接），`acceptanceMethod`/`paymentMethod` 各取自己的条款正文 · 槽位显式传 `null` = 清除 → 快照**一并清空**（否则界面看着没选、模板变量却还有值）· 全清空归 `null` 不归空串（保持"未填"语义）· 条款不存在 / 类型放错槽位 → 走调用方的 400 |
  | `test/dashboardTodo.spec.mts` | **「我的待办」分类的前后端镜像锁**（业务口径 2026-10-16：为每个模块都预留一个待办位置，0 条的分类 Tab 也常驻）：`server/src/constants/todoCategories.ts` ↔ `web/src/constants/dashboardTodoTabs.ts` 的 key/label **逐条一致且顺序相同** · 每分类必须声明权限码（决定对哪些用户可见）· 下发上限合理 · key 不重复 |
  | `test/archiveNaming.spec.mts` | **项目资料归档命名规则锁**（附件需求 2026-10-17）：目录清单 = 业务确认的 13 类（key/dir 不重复；**无** 4.收领单台账、**无** 12.采购文件）· 项目根 = `nameAbbr` 回退 `name`、非法字符清洗 · 收领单/发票 = `供应商-物资-结算账期-单据名.pdf`（**图片统一转单页 PDF**，扩展名固定 .pdf）· 账期目录 `2026.1 → 2026年1月` · 重名追加 (2)(3) 保留扩展名 · 空目录占位 `_说明.txt` 文案 · **归档清单（第 23 轮）**：`splitZipPath` 拆目录/文件名、`MANIFEST_NAME` 固定名、`buildManifestRows` 序号/目录/来源模块/大小回填（大小选择器可选） |
  | `test/archiveContractFolder.spec.mts` | **按合同归档 · 合同文件夹命名锁**（第二版口径）：`contractFolderName(code, name)` = `<合同编号>-<合同名称>`（清洗、60 字截断、空 code 回退 `合同-<id 前6位>`）· 4 个分类 `contractScoped`（收领单 / 月度结算单 / 总结算书 / 发票台账）· `contractScopedDir` 把 `5.物资结算/收领单` → `5.物资结算/<合同文件夹>/收领单` · `categoryMatchesZipPath` 新旧路径都判得对 · 同一合同 1/5/8 三处文件夹同名 |
  | `test/archiveMonthlyGroups.spec.mts` | **归档月度结算单分组来源（结算单 ∪ 台账行）**（2026-12-20 审计修）：有台账行无结算单也要出分组 · 同 (合同,月) 去重 · contractId null → 「未关联合同」· 无日期跳过 |
  | `test/contractCodeUnique.spec.mts` | **合同编号全系统唯一 · P2002 冲突识别锁**（2026-12-20）：`isContractCodeConflict`（P2002 且 target 含 `code`）· `conflictTargetFields` 认数组/空格串 · 其他唯一键不算 · `CONTRACT_CODE_DUPLICATE_MESSAGE` 含「全系统唯一」与预检同句 |
  | `test/archiveMap.spec.mts` | **项目文件地图（导图）纯函数锁**：`buildArchiveMap` 把 zipPath 切片成「项目根 → 分类 → 合同文件夹 → 收领单/月度结算单/总结算书 → 文件」树 · 同层目录在前文件在后（中文数字感知）· `fileCount` / `extCounts` 汇总 · `_说明.txt` 占位不进树 · file 节点带 zipPath/ext/storageKey/generated |
  | `test/storageKeys.spec.mts` | 存储键纯逻辑（相对键规范化 / 越权路径 `..`·绝对路径拦截 / 绝对路径与对外 URL） |
  | `test/storageUrl.spec.mts` | **文件引用归一化**：相对键 / `/api/files/...` / 完整 URL / 双前缀 → 相对键；绝对路径与 `..` 保留以交给安全校验 |
  | `test/storageAudit.spec.mts` | **本地文件审计（只读）**：missing / orphans / duplicates / invalid 分类与计数；空引用跳过；文件键归一 |
  | `test/storageMinio.spec.mts` | **MinIO 对象存储纯函数层**：env → 配置（缺省值/必填 fail-fast/forcePathStyle 开关）· S3「不存在」判定只认 404/NotFound（5xx/超时/凭证错不算，防 exists 把故障报成缺失）· 键扩展名 → Content-Type 与 FileServeController 的 MIME 表一致 |
  | `test/offlineEntity.spec.mts` | **离线可写白名单 + delegate 名 + 归档锁关联**：`isOfflineEntity` 白名单（有 version 的业务实体才可离线写；日志/系统表不在列）· 无重复 · `delegateNameOf`（Prisma model 名 → camelCase delegate）· `contractIdOf`（实体 → 所属合同：Contract 自身 id / contractId / ReceiptOrder 的 materialContractId） |
| `test/cookieSecure.spec.mts` | **文件 Cookie Secure 判定 · 离线同步 P6**（`server/src/common/cookie-secure.ts`）：`parseCookieSecureMode` 认 true/false/auto 与 1/0/on/off/yes/no（其余回落 auto）· `isHttpsRequest` 看 `req.secure` 或 `x-forwarded-proto` 最左格为 https · `decideCookieSecure` 默认按请求协议（**回归：production + 明文 HTTP 不再强塞 Secure**）· `CMS_COOKIE_SECURE=true` 强制 Secure / `=false` 强制不 Secure · `describeCookieSecurePolicy` 三种描述 |
| `test/offlineOutboxUi.spec.mts` | **离线同步 P7 · 桌面 outbox UI 纯函数**（`web/src/utils/offlineOutboxUi.ts`）：`outboxStatusMeta` PENDING/SENT/FAILED → 颜色/文案（未知原样）· `describeOutboxSummary` 一句人话 · `canRetryOutbox` 只有 FAILED 可重试 · `countOutbox` 按状态计数 · `formatOutboxClientAt` 毫秒→本地时间（非法 → —）· `filterOutboxByStatus` 空/ALL/`__ALL__` = 全部 · `sortOutboxForDisplay` 待发→失败→已发、同组 clientAt 升序 |
| `test/offlineOutbox.spec.mts` | **离线同步 P5 · 桌面 outbox 前端纯函数**（`web/src/utils/offlineOutbox.ts`）：normalizeOp 只认 UPDATE/CREATE/DELETE · makeIdempotencyKey 段命名 `deviceId:entityType:entityId:nonce` · toEnqueueIntent 草稿→LocalIntent（payload JSON 串、PENDING、非法 op 抛错）· localStatusFor APPLIED/CONFLICT→SENT 其余→FAILED · orderPending clientAt 升序同刻 id 升序 · clockFields 未校准/已校准 · 非 Tauri 环境 tauriInvoke 返回 null · toWireIntent payload 解回对象 · matchResults 按 idempotencyKey 对回 |
| `test/offlineClock.spec.mts` | **离线同步 P4 时钟校验组装**：`judgeClock` 合并「偏差 > 5min SKEW / 同设备 clientAt 回退 REGRESSED / 未校准 UNCALIBRATED」三种可疑原因 · 多因同时命中都列出 · `effectiveDefaultPick` 可疑 → 强制 `PICK_MANUAL`，否则 clientAt 更晚者胜 |
| `test/offlineKernel.spec.mts` | **离线冲突判定内核 + 占位锁**（Rust `cms-offline` ↔ TS 参考实现逐例相等）：整行冲突判定 `judge`（`serverVersion===baseVersion` 才 OK）· 默认选边 `pickDefault`（**客户端时钟** clientAt 更晚者胜，同刻→强制人工）· 时钟可疑 `clockSuspicious`（偏差 > 容忍值）· 单调性 · round/最后一条 · 幂等命中 · 占位锁 `claimState`（FREE/OWNED/HELD）· `claimAlive` · `claimRenewExpiresAt` |
| `test/uploadRules.spec.mts` | **上传类型规则**：拦截 html/svg/js/exe 等可执行/可脚本类型；pdf/office/图片/压缩包/dwg 等业务格式放行 |
  | `test/importTemplateCascade.spec.ts` | **导入模板级联下拉**（2026-10-18）：命名区域名合法化（非法字符→`_`、中文保留）· `INDIRECT` 区域名 = 前缀_父级 · 同名子选项跨父级各自成组不去重 · 真实 xlsx 序列化读回逐项断言 |
  | `test/milestone.spec.mts` | **履约节点逾期派生**（四域扩展按需项 2026-10-18）：到期日当天不逾期、过期未完成=逾期 · DONE/SKIPPED 不逾期 · 无/非法 planDate 不逾期 |
  | `test/templatePlaceholderSyntax.spec.mts` | **种子模板占位符语法漂移锁**（`prisma/seed.ts` 与模板文件不得出现单花括号；内容能被渲染器吃干净） |
  | `test/statusCodes.spec.mts` | **核心状态 code 漂移锁**（常量 ↔ 字典项 ↔ `schema.prisma` 的 enum；五态合同类型 / 任务状态 / 各状态组） |
  | `test/invoiceStatus.spec.mts` | **发票终态口径锁**（业务口径 2026-11-12：作废 `CANCELLED` / 红冲 `RED` 不计入金额口径）：排除清单常量、`countedInvoiceWhere()` 显式纳入 NULL（禁止 `NOT: { in }`）、内存谓词同口径、前后端镜像一致 · 源码扫描各金额聚合都接了过滤（含 `query/ai-fact-queries.ts` 的 `loadInvoiceFacts` 统一口径与 AI 经营分析取数）、AI 两处私有谓词已收敛到 `ai/common/invoice-facts` |
  | `test/aiDatasetRegistry.spec.mts` | **AI 经营数据助手数据集注册表**（2026-11-12 评审：27 个业务单据域单一事实源）：key 唯一 · **27 个域全部已实现**且每个域有 Excel 列定义 · 默认选中 4 个且必须是已实现 · 权限过滤无权限进 `denied` 而非静默消失 · 最多 8 个去重截断并回报截断数 |
  | `test/aiIntent.spec.mts` | **AI 经营数据助手的规则意图**（Phase 1 唯一解析路径）：自然语言 → scope / period preset / datasets / focus / reportKind / outputs · 同比与环比**单选**、累计至今归一 `none` · 前端 `datasets` 非空**整体替换**文本命中（不做并集），其余字段逐字段覆盖 · 未知数据集/关注点/范围丢弃并进 `warnings` · 自定义期间缺日期回落本月 · 超 8 个截断 · 默认只出报告、提到表格才带工作簿 · `rawText`≤2000 / `notes`≤300 |
  | `test/aiPeriod.spec.mts` | **AI 经营数据助手的期间原语**：本月/上月/本季度/今年/年初至今/近 30·90 天按本地日计算 · 累计至今没有起点 · 自定义期间按**本地零点**解析并含结束日、缺日期/倒置返回 null · 环比 = 紧邻本期之前等长段、同比 = 起止各回退一年 · `none` 与累计至今的对比期一律 null（展示 `-`，不当作下降 100%）· 空业务日期不落任何区间 |
  | `test/aiCommonFacts.spec.mts` | **AI 事实层共享原语**：有效发票排除作废/红冲、NULL 与未填状态计入、金额整数分合计且空金额跳过 · 合同链根多级上溯、父级缺失判断链（不猜）、成环按断链处理、链行数按链根归集 |
  | `test/aiAnalyticsFacts.spec.mts` | **AI 经营数据助手 · 事实包与确定性报告**（Phase 2）+ **模型叙述对账**（Phase 3）：注册表元信息回填、空数据集进 `warnings`（不是 0）· 风险由程序判定（付款超结算=高、开票缺口≥20pp=中、环比下降≥50%=中）· Markdown 固定小节与口径说明（合同链/业务发生日/发票两态/未填≠0）· 无对比期不显示变化列 · `analyticsFactNumbers` 放行总览/项目/风险文案里的数字 · 标题 ≤60 字 · 模型叙述按稳定章节 ID 追加、剥离标题/表格、编造数字**整段丢弃**并退回确定性报告、空/非对象结果不空窗 |
  | `test/aiAnalyticsWorkbook.spec.mts` | **AI 经营数据助手 · 多 sheet 工作簿模型**（Phase 4）：sheet 名净化（非法字符/31 字符/重名加序号）· 总览（本期/对比期/变化）· 项目对照（按签约额倒序）· 每个数据集一张 sheet + 截断说明 · 风险与提示（等级 + 数据提醒） |
  | `test/aiFieldCatalogScope.spec.mts` | **AI 填表字段目录 · 期间/跨项目作用域**（Phase 4）：字段键唯一、period/cross 字段齐备 · 金额/比例标签带单位 · 跨项目上下文不出现 contract/supplier、单项目不出现 cross · 权限映射 period=contract:view / cross=dashboard:view 且无权限进 denied |
  | `test/aiAnalyticsOptionsParity.spec.mts` | **AI 经营数据助手 · 前端选项与后端枚举 parity**：期间预设 / 报告类型的下拉取值集合与 `AI_PERIOD_PRESETS` / `AI_REPORT_KINDS` 完全一致、无重复、无空文案（防「界面能选、服务端归一掉」的静默降级） |
  | `test/aiAnalyticsParity.spec.mts` | **经营数据助手 · 注册表与列定义 parity**（Phase 5）：27 个域 key 集合完全相等（无遗漏/孤儿）· 每域列名非空不重复 · 关键列口径列名稳定（本月开票额/开票比例/逾期未付/文件类型） |
  | `test/noDbPush.spec.mts` | **迁移纪律**：可执行配置（package.json/CI/compose/Dockerfile/scripts）里禁止 `prisma db push`（剥注释避免误报） |
  | `test/storageBoundary.spec.mts` | **文件 I/O 边界**：`server/src` 里除 `StorageService` 外不得出现 `fs.` 调用 |
  | `test/docStats.spec.mts` | **活文档统计数字漂移锁**：本文件与 `CLAUDE.md` 里的 spec/model/模块/迁移计数须与代码一致，且本表列全了每个 spec |
  | `test/readmeTree.spec.mts` | **README 目录树漂移锁**（2026-11-28 自审：`mcp/README.md` 的注释指向 `generated/`，但目录树那一行漏了，读者按图找不到）：树里列出的条目必须真实存在（防幽灵条目）· 声明要穷尽的目录（`mcp/src`、`server/src/plugins` 整树）必须与磁盘逐个对上，漏写/多写都红 · 每个目标有解析条目数下限，防解析器失效后空转 |
  | `test/themeTokens.spec.mts` | **色值来源锁**：`web/src` 里除白名单（`theme.ts`、`index.css`、`Sider/index.less`、`RichTextEditor.tsx`、`docExport.ts`）外不得出现 `#hex` / `rgb()` 字面量——视觉改动只改 token 层 |
  | `test/startupSeed.spec.mts` | **启动播种的并发安全锁**：`src/main.ts` 与 `test-integration/helpers.ts` 都必须走 `runStartupSeed()`（不得直接调 `seed*` 函数）· 该入口必须保留**事务级**咨询锁（会话级在连接池下会「加锁/解锁不同连接」）。起因：CI 空库上多进程并发播种撞 P2002 → 字典漏播、用例红，而**本地因库已播种完全看不见** |
  | `test/aiFormScan.spec.mts` | **AI 填表槽位识别**（`server/src/modules/ai-core/form-scan.ts`，零依赖）：列字母/引用换算（1→A、27→AA、703→AAA，非法列号返回空串）· 标签归一（中英文冒号、全角空格）· 表头连排（`序号|名称|数量`）**不产出槽位** · 冒号结尾标签的右邻按值处理（已填的短中文公司名不会被当成另一个标签）· 纵向「标签在上值在下」· 同一格不被两个标签占用 · 截断保留前 N 个并**报告丢弃数量**（不静默截断）· **表格区识别**（行级填充）：表头连排 + 下方连续空行才成表区、数据行不被当表头、不连续列拆段、表区数量上限 |
  | `test/aiReport.spec.mts` | **汇报材料的事实包与产出对账**：`factsToMarkdown` 数字/风险/折算齐全 · `auditReport` **编造的数字必须被抓出来**、千分位与万元写法可识别、**量词（份/条/家）与百分比都参与对账**（2026-10-20 审计：原来一律跳过，等于编造的份数与百分比永远查不出来；百分数容许取整 82.38%→82%）、日期与章节序号不参与对账、**有序列表序号（`1.`/`2)`）不算数**（接真上游时实测误报过 2、3）、未知数字去重且有上限 · `markdownToHtml` 标题/列表/粗体/表格/HTML 转义/闭合 · 三种材料标签齐备 |
  | `test/aiRegisterMaterials.spec.mts` | **合同物资明细的落库映射**：`numOf` 吃千分位/货币符号/百分号且取不到返回 null（不落 0、不落 NaN）· 兼容 `unitPriceWithTax`/`amountWithTax` 与中文列名 · 合价缺失用「数量 × 单价」补齐并计数 · 缺名称与同「名称+规格」重复行被丢弃并计数 · 单位缺失兜底「项」· 税率未知时税前单价留空 · 非数组输入不抛错 · `itemsTotalWithTax` 四位小数累加 |
  | `test/isolationGuards.spec.ts` | **数据流转隔离锁**（2026-11-19 审计 P1/P2 回归）：`DashboardController` 类级必须要求 `dashboard:view` 且挂了 `PermissionsGuard`、「我的待办」用空码表显式放开 · 文件键 `p/<projectId>/…` 的项目前缀生成与解析（历史键返回 null 不阻断）· `PROJECT_SCOPED_TABLES` 必须与 `schema.prisma` 里全部 `projectId` 级联表一一对应（多一个/漏一个都红） |
  | `test/aiReportPdf.spec.mts` | **汇报材料 PDF 排版**（pdf-lib，无文件 I/O）：标题居中与层级字号 · 列表圆点行 · 表格分隔行丢弃、单元格用 `·` 连 · 粗体标记抹掉 · `wrapText` 按宽度折行不丢字、空串给一行、超长串可切 · `renderReportPdf` 多页分页且产出合法 PDF（magic 为 `%PDF-`）、标题写进元数据 · 空正文出单页 |
  | `test/aiTtcFont.spec.mts` | **TTC 字体集 → 单字体 TTF 提取**（汇报材料 PDF 内嵌中文字体用，零依赖纯函数）：认 `ttcf` 魔数、读字体数量 · 按表记录把选中的那一支重排偏移复制成独立 sfnt（表数据字节级一致、`align4` 对齐）· 非 TTC / 序号越界 / 表数据越界一律抛错（不静默截断） |
  | `test/aiRegister.spec.mts` | **AI 文件登记的纯函数层**：金额去千分位/货币符号 · 日期接受 `2026-08-01`/`2026/8/1`/`2026年8月1日`/`2026年8月`（日缺省 1 号）· 税率吃 13 / 13% / 0.13 · `isRealDay` 拒绝「格式对但不存在」的日期（2026-02-30 / 2025-02-29 / 2026-04-31，避免被 `new Date` 静默归一成下个月）· **每个值回原文核对**（`textHasMoney`/`textHasDate` 真命中用例 + 不命中用例）· 合同类型「执行合同」优先于「采购合同」· 付款安排从条款推断、判不出返回 null · `normalizeExtraction` 规整字段并给 `cross-check`/`missing-required`/`invalid`/`unverified` 告警 · 金额三角与明细合计对账 · 非法枚举不落库 · docx XML → 带表格结构的文本（单元格 ` \| ` 分隔、实体解码、空文档不抛错）· `looksLikeContract` 不误判短文 |
  | `test/aiPrompt.spec.mts` | **AI prompt 安全底线 + 模型输出规整**：**prompt 里绝不出现字段值**（`currentValue` 被显式忽略，用例直接断言值串不在消息里）· 字段/候选清单文本与截断 · `normalizeMapping` 丢弃越界序号/非整数/未知键 · 同一候选留最高置信度、同一字段只留一个（防两格填同一值）· confidence 夹 0~1 且 3 位小数 · 垃圾输入不抛错 · 字段目录键唯一、未关联合同时不下发 contract/supplier 域字段 |
  | `test/aiSetting.spec.mts` | **AI 配置取值优先级（页面登记 > 环境变量 > 默认值）**：页面填了逐项覆盖 env（不是整体替换）· 页面只填一部分 → 其余回落 env（老部署只配 env 的行为不变）· 空串/空白视为未登记 · 页面开关关掉即不启用且仍回显地址 · 页面开关打开压过 `AI_ENABLED=false` · **开关开着但缺 API Key 仍不启用**（避免「界面说已启用、调用必 401」）· 存储键名锁定 `ai.*` 命名空间（改名会让存量配置静默失效） |
   | `test/aiVectorBase.spec.mts` | **向量底座纯函数**（阶段 0 / pgvector）：余弦相似度与距离（同向/正交/反向/零向量/维度不一致容错）· RRF 多路排名融合（k 默认 60、两路都出现优于单路第一、同路去重、limit、空输入） |
   | `test/aiEmbedding.spec.mts` | **embedding 底座**（阶段 0）：`embeddingsUrl`（/v1 带不带）· `readAiConfig` 的 embeddingModel/Dim 解析与 `aiEmbeddingEnabled` 判定 · `embedText` 上游调用（单条/批量/维度不符/HTTP 错/未配置/条数不符，假 fetch 不打真网） |
   | `test/aiContentSafety.spec.mts` | **内容安全底座—敏感信息识别与脱敏**（阶段 0 / 矩阵列 3）：身份证/手机号/银行账号/统一社会信用代码/邮箱逐类识别（含「普通 11 位数字不误报手机号」）· 重叠去重（18 位身份证不被银行账号规则二次命中）· 掩码规则（首 3 尾 4、短串整体掩码、邮箱保留首字符+域名）· 分类计数与整段脱敏（替换全部命中且保留其它文本） |
   | `test/aiForecast.spec.mts` | **预测底座—确定性统计预测**（阶段 0 / 矩阵列 8）：移动平均（最近 N 期均值、null 跳过不当 0、全空返 null、样本不足用全部）· 线性趋势（等差外推、下降趋势如实为负、单点 confidence 0、缺月用原始下标不压缩）· 季节分解（完美周期可预测、样本不足退回移动平均、全空返 null）· 统一入口（默认移动平均、未知方法退回不抛错） |
   | `test/aiProfile.spec.mts` | **画像底座—维度聚合**（阶段 0 / 矩阵列 7）：按 key 聚合笔数/金额合计/平均/最大/最近日期 · 金额占比合计为 1 且单项正确 · amount 为 null 计入笔数但不并入金额 · 全部无金额时 note 提示且 grandTotal 0 · 默认按金额降序（无金额排末尾）· limit 截断 · 空 key 跳过 · 同 key 不同 label 取先到的有效 label |
   | `test/aiAgentFramework.spec.mts` | **Agent 执行框架—规划校验与两阶段确认**（阶段 0 / 矩阵列 11 底座）：白名单校验（未知工具拒绝）· 写工具需人确认、只读不需 · 必填参数缺失 → 失败并带步号 · **DANGER 高危工具一律拒绝自动执行** · 计划指纹对参数键顺序不敏感、参数变则指纹变 · 确认令牌与指纹绑定（确认后被篡改 → 拒绝执行，防"确认 A 执行 B"）· 空令牌拒绝 |
   | `test/aiSupplierAlerts.spec.mts` | **供应商主数据异常预警**（阶段 1 / 矩阵列 9·课题 1-9/2-9；纯函数 `ai-insight/alerts/rules-supplier.ts`）：名称规范化（去公司后缀/括号内容/全角分隔符，不同名不误并）· 停用供应商仍有未完成合同 → HIGH · 启用中缺关键字段（银行账号/法人/联系方式）→ MEDIUM · 规范化名称相同 → 疑似重复各成员各报一条 · 干净数据 0 命中 · HIGH 优先 · 两次调用逐字相同 |
   | `test/aiOpsAlerts.spec.mts` | **项目运营异常预警**（阶段 1 / 矩阵列 9·课题 7-9；纯函数 `ai-insight/alerts/rules-operations.ts`）：签约超 N 天无结算命中 · 阈值内不报 · 已结算 0 开票超期命中 · 成本>结算倒挂 HIGH 且金额正确 · 无成本数据进 notEvaluated 不误判 · 单供应商占比≥阈值命中 · 干净项目 0 命中 · HIGH 优先 · 基准日 asOf 注入不读系统时钟 |
   | `test/aiReview.spec.mts` | **单据字段完整性预审**（阶段 1 / 矩阵列 2·4·课题 1-2/2-2/5-2/6-2；纯函数 `ai-insight/review/review-service.ts`）：必填校验 · USCC/手机/邮箱格式（空值跳过、非法报错）· 结算单据表头=Σ明细（分比较、容差内通过、超容差报错、空明细/缺数量/表头为空报错）· 验收单据实收超应收仅 WARN、收货早于下单 ERROR、缺实收数量 ERROR |
   | `test/aiRecommend.spec.mts` | **推荐排序打分**（阶段 3 / 矩阵列 10；纯函数 `ai-core/recommend.ts`）：加权和/权重和归一（高分在前）· 缺失特征不参与、剩余权重重新归一 · 全缺失 score 0 且 usedFeatures 空、排最后 · 分值夹紧 0..1 · 同分按缺失少优先再按 id 稳定 · 权重≤0 忽略 · 默认供应商权重和=1 · 确定性 |
  | `test/aiPurposeModel.spec.mts` | **AI 用途级模型解析**（2026-10-23 需求：不同用途用不同模型）：四个用途（表单核验/文件登记/汇报材料/异常预警）码与环境变量名唯一且格式锁定 · 存储键 `ai.model.<用途>` 不侵占原有 `ai.*` 四键 · 未指定用途 → 全部等于全局模型且来源标 `default`（老部署只配全局的行为不变）· 取值链 **页面登记 > 用途环境变量 `AI_MODEL_<用途>` > 全局 `ai.model`** · 页面空串/空白 = 未覆盖（回落而非「用空模型」） · `aiModelFor()` 缺值回落全局（调用点拿不到空串） · **`enabled` 判据不变**：只配了某用途、全局模型为空 → 仍不启用 · 对外快照含 `models` 但不含 apiKey、未启用时不下发任何模型名 |
  | `test/aiAnomalyPayment.spec.mts` | **AI 预警「结算/付款异常」的 8 条规则**（矩阵课题 6-9；纯函数，`server/src/modules/ai-insight/anomaly/`）：金额全程 `bigint` 分（`Decimal(18,2)` 超 2^53 不丢精度 · 分位半进位 · **未填 ≠ 0** · 付款比例只认 0~1 小数，`13` 这种「百分数误填」必须 null 而不是 13 倍）· 夹具**双向对锁**（脏数据 8 条规则各命中、共 10 条；净数据 0 命中——防误报比防漏报更要紧）· `DRAFT` 结算与 `FAILED/REFUNDED` 付款不计入累计 · 付款**恰好等于**比例上限不算超付、超容差才报 · 跨单累计超清单量才判（没有清单量口径 → 记 `notEvaluated`）· 缺口径必须显式说出来（**0 命中 ≠ 账没问题**）· 输出确定性（两次调用逐字相同、HIGH 全排在 MEDIUM 之前） |
  | `test/aiAnomalyPrompt.spec.mts` | **AI 预警的阈值解析 + 措辞兜底**（同一模块，`anomaly-config.ts` / `anomaly-prompt.ts`）：系统参数 `ai.anomaly.*` 全空取默认值 · `0/false/off` 认作关 · **非法值回落并留 problem**（不静默变成「永不报」）· 金额容差按元→分、`0` 合法（严格相等）、负数与非数回落 · 数量容差夹 0~100、Jaccard 夹 0~1 · 默认值表必须覆盖全部键 · **数字对账**：模型结论里出现 `facts` 之外的数字即判编造（`HT-2026-001` 这类单据编号里的数字**不**误判）· 允许 0~10 计数词 · 兜底文案把「0 命中」与「N 条规则未判定」分得开（**0 命中 ≠ 账没问题**）· 提示词含铁律「不得计算任何新的数字」「不得给法律/税务定性」 |
  | `test/aiAnomalyBench.spec.mts` | **6-9 评测夹具与评分器**（`anomaly-bench.ts`）：同 seed 逐字节可复现 · 换 seed 只动随机量（超付额） · `mulberry32` 分布不退化 · 规模与注入条数（12 合同 / 61 结算单 / 9 条注入） · **8 个规则码全覆盖** · 规则层召回 100% 且**零误报** · 干净合同 c09～c12 零命中 · `notEvaluated` 为空 · **评分器自校准**（删真值→该命中变误报；加真值→变漏报） · 分列召回口径 · 判定结果可渲染 Markdown · 重复评测结果稳定 · 规模护栏（2 001 单 < 2 s） |
  | `test/aiAnomalyDataset.spec.mts` | **6-9 取数形状层**（`anomaly-dataset.ts`）：线上接口与离线评测共用同一份 `select`/`where`/行映射（各写一份等于「评测对象 ≠ 线上代码」）· 清单量按**链根**聚合、同物料求和、游离合同丢弃；聚合键必须是链根而非签约主体（否则补充协议永远「超额结算」）· `currentPayRatio` 从 `ext` 取、缺失为 null（R2 记未判定而不是超付）· **每个 where 都显式带 projectId**（跨项目串数据是事故）· 结算日期只约束结算单 · 窄列护栏（不得顺手 SELECT *）· 假 Prisma 行 → R3 命中端到端 |
  | `test/aiAnomalyScore.spec.mts` | **6-9 真值对账评分层**（`anomaly-score.ts`）：评分单位是 `(code, entityId)` 唯一键（不是「条数」）· 真值解析**带下标爆炸**（缺字段 / `hit` 非布尔 / 重复标注都要报——标注写错被静默忽略就会伪装成规则漏报）· 误报区分「人工判定不该报」与「真值未标注」· **按规则拆分召回**（合计 90% 掩盖某条规则 40% 是最危险的读法）· 真值无 `hit=true` 时召回为 `null` 而非 0%（不许给出假结论）· 门槛（召回比例 + 误报条数）与 Markdown 报告四段（空清单写「无。」） |
  | `test/anomalyWindow.spec.mts` | **AI 预警的取数区间口径**（`anomaly-window.ts`，P1-4 第三阶段）：不给区间 → 默认**近 12 个自然月**（含本月，末端取当日末刻）· 只给一端时按默认跨度回推另一端（缺的一端**不是「不限」**）· 自然月计数**含首尾**（1/20~2/3 = 2 个月，跨年 24 个月；按天数折算会把「近 12 个月」算成 13）· 日期按**本地零点**解析（`new Date("2026-01-01")` 是 UTC，容器 TZ=Asia/Shanghai 下会漏掉首日 0–8 点的单据）· 超上限（默认 24 个月）**拒绝**，文案说全「超了多少 / 上限多少 / 怎么继续（force=1）」· 恰好等于上限**不算超** · 只有 `force=1` 才放行并标 `forced`（未超限时给 force 不算「确认过」）· 参数非法回落默认、越界夹到 [1, 120]、**上限小于默认要抬到默认**（否则默认一开就超限，配置没有可执行语义） |
  | `test/aiQuoteBidder.spec.mts` | **AI 预警「报价与价差」的 12 条规则与真值夹具**（矩阵课题 3-9；纯函数，`server/src/modules/ai-fill/quote/`）：报价一律取 `ProcurementBidder` **结构化行**（JSON 快照只是发布快照）· 成交价口径 `最终确认价 → 第二轮 → 第一轮` 回退 · 控制价合计 = Σ 数量 × `planPrice`，缺项跳过（**未填 ≠ 0**）· 两轮降幅 ±、首轮离散系数（**只用首轮**，第二轮受议价影响天然收敛）、成交价与控制价双向偏离、单行成交单价超控制价/偏离市场价、税率合法性（0/1/3/5/6/9/11/13% ± 0.30pp）与两轮税率漂移、非最低价中标、家数不足与中标缺报价 · 夹具**12 条注入异常逐条对上 `(任务号, code, entityId)`**，另带一条干净任务做**零命中**负向断言 · 阈值可覆盖且非法值回落 · 坏数据不中断扫描（其余任务真值一条不少） · 每条事实自带「元/%/家」（模型只许照抄，不许自己算） |
  | `test/aiQuotePrompt.spec.mts` | **AI 预警「报价与价差」的阈值解析 + 措辞兜底**（同一模块，`quote-config.ts` / `quote-prompt.ts`）：`ai.quote.*` 九个参数**缺省用默认值且不报问题**、脏数据（「开吧」「一块钱」「很多」）**回落默认并留一句人话**、越界值夹到边界（降幅 300% → 100%、家数 99 → 20）、**负金额容差回落**、阈值文案把七个阈值都写成人话（面板与提示词共用同一句）· 对账：照抄 `facts` 与 `taskNo`（`PROC-20261001-001` 不被误判成编数字）通过、**模型自己算的金额（3000000.00）被挑出**、0~10 计数词放行而 12 要能对上 facts · 模板兜底：0 命中写明「未命中」、有命中按等级与类型汇总并给优先处理项、**未判定规则必须写进结论** · 提示词：范围/样本/阈值/命中清单/未判定清单齐全、12 条命中**不截断**、system 里写着不许算数/不许法律定性/不许声称核对原始单据 |
  | `test/aiFulfillmentRules.spec.mts` | **AI 预警「履约偏差」的 8 条规则与真值夹具**（矩阵课题 4-9；纯函数，`server/src/modules/ai-fill/fulfillment/`）：节点逾期（超宽限期才报，逾期 > 30 天升高风险）、完成未填实际日期、顺序倒挂（早节点未完成而后继已完成）、完成滞后（实际晚于计划超容忍天数）、计划日期早于合同签订、付款比例显著高于节点完成率、已出终期结算却仍有未完成节点、已签章合同没有任何履约节点 · 口径：`ContractFulfillment` 是履约节点唯一事实源、`SKIPPED`/`DONE` 不算逾期、付款排除 `FAILED`/`REFUNDED`、终期结算排除 `DRAFT`、基准日 `now` 显式注入（规则层不读系统时钟） · 夹具 10 条命中逐条对上 `(code, entityId, level)`，另带干净夹具做零命中负向断言 · 边界：宽限期与滞后天数**等于阈值不报、多 1 天才报**、付款差额等于阈值不报、缺合同金额写进「未判定」 · 命中顺序稳定且高风险在前 · 基准日后移能把「需复核」升为「高风险」（证明 now 真被注入） |
  | `test/aiFulfillmentPrompt.spec.mts` | **AI 预警「履约偏差」的阈值解析 + 措辞兜底**（同一模块，`fulfillment-config.ts` / `fulfillment-prompt.ts`）：`ai.fulfillment.*` 六个参数缺省用默认值且不报问题、脏数据（「七天」「maybe」）**回落默认并留一句人话**、越界夹逼（宽限 10000 天 → 365、差额 150 个百分点 → 100、负数 → 0）、默认值与 `fulfillmentParamHints()` 一一对应、阈值文案把四个阈值写成人话 · 对账：照抄 `facts` 与合同编号（`HT-2026-102` 不被误判成编数字）通过、**模型自己算的 33 被挑出**、0~10 计数词放行而 12 要能对上 facts · 模板兜底：0 命中写明扫过什么、有未判定规则必须点出覆盖不足、有命中给条数/等级/类型/优先项 · 提示词：范围/样本/阈值/命中清单/未判定清单五段齐全、40 条命中**不截断**、system 里保留「不得计算任何新的数字」「不得法律定性」「未判定必须说明」三条铁律 |
  | `test/aiScmFacts.spec.mts` | **供应链运营全景的事实层口径**（矩阵课题 7-11；纯函数，`server/src/modules/ai-insight/analysis/`）：签约额按**合同链**聚合（主合同 `amount` + 补充协议 `changeAmount` 带符号增量，补充协议自身 `amount` 不重复计），`DRAFT` 合同/草稿结算/`FAILED`·`REFUNDED` 付款/`RED`·`CANCELLED` 发票一律不计 · 主合同金额未填**不计入签约额但单独提示**（未填 ≠ 0）· 逾期节点复用 `isMilestoneOverdue`（未完成且计划日已过；`statusCode` 为 `null` 也算逾期，`SKIPPED`/`DONE` 不算）· 比例分母为 0 返回 `null` 而非 0%（付款超结算时未付为负）· 风险提示由程序判定（付款超结算、节点逾期）· 供应商集中度按签约额排且占比可对账 · 空项目集不抛错且报告仍能说明「没有数据」· Markdown 四小节齐全且金额带千分位 · `scmFactNumbers` 覆盖 totals/projects/suppliers 与基准日/项目编号里的数字 · 阈值参数非法值回落默认并留人话 |
  | `test/aiAuditRegressions.spec.mts` | **审计回归用例（守真实落库形状）**：2026-10-23 审计（历史见 `git log`）每条高危/中危都是生产形状复现出来的，这里逐条钉住：结算金额双空时不得据「0」判超付（必须进 `notEvaluated`）· R4 把「草稿结算」与「不在本项目」分开汇总（不按发票张数刷条目、不误诊成跨项目串数据）· 付款记在补充协议上时 C6 仍按整链口径判定 · C7 只认终结点字典里真有的 `SETTLED`（`PENDING_ATTACHMENT` 不算）· 同日并行节点不判顺序倒挂 · 价格对比表行的 `materialBaseId` 是总清单行 id 时 B4 仍能取到市场价 · 节点 `statusCode` 为 `null` 也算逾期 · 风险条里的数字与带编号的项目能过对账 · 命中超过 10 条时复述总数不算编造 · 正常精度被截断时不报「超出 0–100 范围」 |
  | `test/aiLlmRetry.spec.ts` | **推理型模型「只输出思考、没有正文」的重试口径**（接真上游时发现：`only_reasoning` 模型把 `max_tokens` 先花在 `reasoning_content` 上，思考一长就 `finish_reason:"length"` + 空 `content`，表现为同样提示词随机失败）：空正文且预算烧在思考上 → `max_tokens` 翻倍重试**一次**（未设 maxTokens 时兜底 ≥4096）· 两次都空 → `EMPTY` 错误且消息点明「推理模型、思考占满预算」（不是密钥/地址错）· 首次就有正文不重试 · 真·空回复（无思考、`finish=stop`）不重试，直接报「上游返回空内容」 |
  | `test/aiQuota.spec.ts` | **AI 配额（每用户每小时）的计数与失败退还**（2026-10-20 审计 P2：原来调用前扣、失败也计，上游一挂就把额度烧光并锁一小时）：逐次计数 · 达上限抛 429 · `limit<=0` 不限次 · 不同用户各自计数 · `refund` 退还一次后可再调 · 重复退还/从未调用不会退成负数 · 窗口滑过后旧计数失效 |
  | `test/loginThrottle.spec.ts` | **登录失败节流（撞库防护）**（2026-10-20 第 2 轮审计：原来 `login` 只记失败日志、不限制次数，`admin/admin123` 这种默认口令可被跑穿）：键 = `用户名|IP`（用户名去空格转小写，避免大小写各占一个窗口）· 15 分钟内失败 5 次后 `assertNotThrottled` 抛 **429** 且文案带「N 分钟后再试」· 成功一次即清零 · 窗口过期自动放开（不用重启）· 不同账号/不同 IP 互不影响（共用出口 IP 的同事不被连坐）· 单键只保留最近 `maxFailures` 条（长跑不膨胀） |
  | `test/loginGate.spec.ts` | **登录并发闸门（过载保护）**（2026-12-02 压测：登录 bcrypt CPU 密集，吞吐恒定 ~13.5 QPS，突发并发只让延迟线性膨胀）：进程级信号量限制同时算 bcrypt 的请求数（默认 `LOGIN_MAX_CONCURRENT=4`）· 未满立即执行、结束时 `active/queued` 归零 · 满则 FIFO 排队、释放后依次放行 · 排队超 `LOGIN_ACQUIRE_TIMEOUT_MS`（默认 3000）抛 **503** · 任务抛错也在 `finally` 释放槽位 |
  | `test/projectScope.spec.ts` | **项目口径收口（跨项目 IDOR）**（2026-10-20 第 3 轮审计：`@ProjectId()` 只回答「能不能进这个项目」，不回答「URL 里这条数据的 id 属不属于它」，于是 `findUnique({ where: { id } })` 成了跨项目读/改/删的入口）：有请求上下文就补 `projectId` · 无上下文（seed/定时任务/单测）保持原样 · 调用方在 `extra` 里塞别的 `projectId` 不能放宽过滤 · 查不到抛 404 且文案不暴露「存在但不属于你」 |
| `test/versionedLock.spec.ts` | **乐观锁的原子写入**（2026-11-23 第 24 轮审计：`assertVersion` 是「读 → 比 → 按 id 无条件 update」，两人同刻保存会**双双通过校验、后写覆盖前写**）：版本条件进 `where`、同一次写入里 `version + 1`、调用方塞的 `version` 一律被覆盖、版本不符/已删除 → **409**（不伪装成 404/500）、非 P2025 原样抛出、`include` 透传 |
| `test/secretParams.spec.ts` | **系统参数读取白名单**（第 24 轮审计：`GET /auth/profile` 曾回吐 `sysParam.getAll()`，把 `ai.apiKey` 明文交给**任意登录用户**，违反产品口径「密钥只写不读」）：`ai.apiKey` 必过滤 · 其余键原样保留 · 返回**新对象**（不污染进程内缓存本体）· 空/脏输入不抛错 · 清单不得为空（防恒真） |
| `test/contractAmount.spec.mts` | **合同金额上限判定**（2026-12-02 渗透加固：`assertAmountAndRate` 原来只校验「非负+有效数字」无上限，`9e15` 能落库、`1e308` 超 `numeric(18,2)` 精度写库抛错被兜成 500）：未填（undefined/null/空串）合法 · 0 合法 · 正常金额（含字符串/小数）合法 · 负数非法 · 非有限（NaN/Infinity/1e999/abc）非法 · `==1e15` 合法、`>1e15` 非法 · 9e15/1e308 攻击值被挡 |
| `test/passwordPolicy.spec.ts` | **口令强度口径**（第 24 轮审计：改密/重置只校验长度 ≥ 6，`123456` 直接放行）：≥ 8 位 · 必须同时含字母与数字 · **常见弱口令黑名单**（大小写不敏感，`admin123`/`password123` 等）· 超长拒绝 · 空口令拒绝 · 默认口令必须被判弱 |
| `test/money.spec.ts` | **金额/税率的舍入口径**（2026-10-20 第 4 轮审计：`toFixed` 家族是**四舍六入五成双**，`1.005 → 1.00`、`8.85 → 8.8`；`num()` 不拒绝 `Infinity`、`-0`）：`round2/round4` 按「四舍五入」且带 EPSILON 修正 · 大额与负数对称 · `toMoney` 空值/非法值给 null 而不是 0 · 税额、含税/不含税互算在 1e-4 精度内闭合 · **`finiteOr`（`@cms/calc/numeric`，2026-11-30 收敛）：`num(v) ?? fallback`，`NaN`/`±Infinity`/空值/非数字串归 fallback（默认 0）、可在坏值应被过滤时传 `NaN`**（`amount-alert`/`ledger-derived`/`overdue-calculator` 三处金额核心共用这一原语） |
| `test/contractDecimals.spec.mts` | **合同金额 JSON 口径单一实现**（2026-11-24 收口）：`Decimal` 原样下发的 string → number（与台账同口径）· `null` 保持 `null`（未填 ≠ 0）· 只转已知金额/比率列（`formData` 这类 JSON 文本不许误转）· `ext` 两个比例列同口径 · 幂等 |
| `test/commonGuards.spec.ts` | **导入解析 / 附件地址 / 结算状态三个守卫**（2026-10-20 第 8、9 轮审计）：`parseImportDate` 认 `2026年1月31日`、`2026/1/31`、Excel 序列号（45000 → 2023-03-15），识破 `2026-02-30`，空值给 null 而不是 1970 · `pickDictCode` 非空未命中返回 null 由调用方报行级错误（不能静默写 NULL） · `isSafeFileUrl` 只放行站内 `/...` 与 http(s)，`javascript:`/`data:`/`//host` 一律拒 · `assertSettlementProgress` 只允许沿链路前进，回退必须走驳回 |
| `test/csvExport.spec.ts` | **导出防护与字段长度兜底**（2026-10-21 第 16、19 轮审计）：`csvCell` 给以 `= + - @` 开头的值补单引号（Excel 打开 CSV 会把 `=cmd|'/c calc'!A1` 当公式执行），负数与小数保留为数字、按 RFC 4180 包裹引号换行 · `pickFields` 超 10 万 字符的字符串抛 400（Prisma 的 String 是 text，无 DTO 时能塞进几 MB） |
| `test/csvParse.spec.ts` | **CSV 导入解析（第 23 轮优化：补齐「导出 CSV → 改 → 导回」闭环）**：`parseCsv` 按 RFC 4180 切分（引号内逗号/换行、`""` 转义、CRLF/`\n`/`\r`、UTF-8 BOM 剥离、末尾/纯空行忽略、行内空字段不丢位）· `ExcelService.parse` 对 CSV 按扩展名或内容（非 zip 魔数）**自动分派**到轻量解析器（喂 CSV 不再被 ExcelJS 当 zip 报错）· CSV 表头 `*` 前缀同 xlsx 口径去掉、表头行自动探测（导出件 logo 头占 1~2 行）、示例行 `skipRowNumbers` 可跳过 · 错误报告原始行值快照 `snapshotRowValues`（去换行/超长截断/对象转 JSON/空值归空串） |
| `test/calcFnMap.spec.ts` | **Rust/WASM 计算引擎差分等价锁**（Rust/WASM 试点）：读 `rust/calc-fn-map.json` 的 128 条 golden，对 `ts` 引擎（`@cms/calc`）与 `wasm` 引擎（`packages/calc/wasm/*` 经 `server/src/common/calc/calc-engine.ts`、`csv-engine.ts`）**逐条严格相等**（金额 `Object.is` 含 `-0`）· 覆盖 money/amounts/rate/numeric/procurement 纯标量与 parseCsv · 断言 wasm 引擎**真能启用**（防静默回退掩盖产物缺失）· `CMS_CALC_ENGINE`/`CMS_IMPORT_CSV_ENGINE` 开关两侧各自对齐清单 expected |
| `test/workbookIndex.spec.mts` | **多 sheet 工作簿「目录 / 索引」页模型（第 23 轮优化）**：目录页固定名 `目录` · `buildWorkbookIndex` 过滤 meta 空值（未填期间不产生空行）、过滤无 name 的 entry、`title` 空回退「目录」、`footer` 空串归一 undefined、meta/entries 缺省不报错 |
  | `test/settlementPeriod.spec.mts` | **月度结算期纯函数**（业务口径 2026-10-16）：期 = 起始日 → 下月同日的前一日 · 自动生成结算抓的是**上一期**（业务原例：起始日 1 日、10/2 运行 → 抓 9/1–9/30）· 起始日 26 时**期跨自然月**（标签取期末所在月）· 起始日 29/30/31 在小月取月末 · `periodKeyOf` 判「同一结算期」（发票/收领单归属结算单就用它；起始日 1 日时与自然月等价）· `periodMonthKey` 容错解析「结算账期」自由文本 |
  | `test/settlementLedgerAuto.spec.mts` | **结算台账自动字段纯计算**（db-split 从 `computeLedgerAutoFields` 切出到 `settlement-ledger-auto.ts`）：本月结算额取审定口径（actualAmount 优先、空则回退 amount）· 结算次数按结算期时间顺序（9 月第 2 次）· 本年结算额只算同年（跨年不计）、开工结算额含跨年全部期 · 截止当月开累采购额 = Σ 期≤本期 (a − c − d)、当月实际采购额 = a − c − d · 逾期豁免行不计 · 本月开票额：已挂本行结算单全算、未挂按合同+月份回退 · `sumByPeriod` 逐期 2 位舍入累加 |
  | `test/settlementFromDaily.spec.mts` | **总日报 → 结算明细带出**（业务口径 2026-10-18：有总日报才有结算单、明细从日报带出且可改）：同物资多行按数量**加权平均**单价 · 金额按与 `normalizeItem()` **同一公式**重算（表头金额 = Σ 明细合价）· 缺 `materialBaseId` 的行计入 `skippedRows` 并带出名称（不静默丢）· 无单价 → 合价 `null`、金额按 0；显式 0 仍是 0 · 负数（退货/调出）参与聚合并按净额冲减；净 0 分组计入 `skippedNetZeroRowCount` |
  | `test/settlementFromReceipts.spec.mts` | **收领单 → 结算明细带出**（业务口径 2026-11-21：挂上收领单就能落明细，不再只有自动生成才带得出）：**明细优先**（数量取 
eceivedQty 实收、单价/税率取明细、合价取明细综合总价）· 明细缺物资主数据 → 退回该单**总日报行**（不丢数量）· 两者都带不出 → 记入 ordersWithoutItems（不静默丢）· 同物资跨多单按数量加权聚合成一行 · 负数量（退货）参与聚合、净额为负照常保留 · 数量为空/0 计入 skippedNoQtyRowCount · 价格公式复用 settlement-from-daily（单一事实源） |
  | `test/laborReceiving.spec.mts` | **劳务队领用月度汇总派生口径**（附件需求 2026-10-17 第二批）：净领 = 领用 − 退库（领用未填 → null）· 扣款单价 = 单价 × 1.2 · 设计小计 = 开累 × (1+损耗率) · **节超 = 实耗 − 设计小计**（正 = 超耗，样表口径）· 扣款只在超耗时发生（节约 → 0、口径未知 → null）· 实际损耗率分母 0/未知 → null · **三态契约**（未填 ≠ 0，显式 0 照常算）· 平均单价 = Σ税前总价 ÷ Σ数量 |
  | `test/docVariables.spec.mts` | **单据模板变量（第三套体系）**：面板与取值表**逐条一致** · 金额类变量名必须带单位后缀 `(元)` · 面板给 `raw` 一律是 `{{key}}` · 取值表对缺失对象返回空串（不写 `undefined`）· **源码扫描**：`RichTextEditor.insertVariable` 默认插入的是**双花括号**（2026-10-16 修过：默认值曾是 `{key}`，插了不替换） |
  | `test/excelParse.spec.ts` | **Excel 解析口径与表头行探测**（2026-10-20 审计）：`detectHeaderRow` 在「导出文件（logo 占 1~2 行、表头第 3 行）」与「填写模板（表头第 1 行、必填列带 `*`）」两种布局下都定位正确、列名对不上回退第 1 行 · `parse(buf, [], headerRowNo)` 按指定行取表头且不把表头行当数据 · **导出 → 探测 → 解析闭环**（这正是字典「导出后原样导回」静默 0 行的回归点） |
  | `test/docExcel.spec.mts` | **单据 Excel 渲染引擎**（`doc-excel.ts`）：单值/混排占位符替换（未取到值原样保留）· **表格占位符整格独占时真正的行展开**（向右向下写二维数组、插行、复制占位符行的样式与行高）· **下方合并单元格区域随插行下移**（ExcelJS 的 `spliceRows` 本身不会移动合并区域，不重映射就会「数据下移、合并框留原处」）· 空表清掉占位符且保留样式 · 占位符与文字混排时退回多行文本兜底 |
  | `test/docTemplateFile.spec.mts` | **单据模板文件键与文件名纯逻辑**：`normalizeDocTemplateFileKey` 剥 `/api/files/`（含双前缀）与完整 URL、保留其它绝对路径交给安全校验 · `.xlsx` 大小写通过、`.xlsm/.docx/.xls` 拒绝（宏会丢）· **前端 `toStorageKey/toFileUrl` 与后端逐条一致** |
  | `test/mtsConstraints.spec.mts` | **`.mts` 加载约束锁**：被 `.mts` spec 引用的模块内部，相对 `import` 必须带扩展名（别人给零依赖叶子加一行 `from './x'` 即红，报错直接给出两种修法） |
  | `test/containerQuery.spec.mts` | **组件级响应式（Container Queries）漂移锁**：视口值只许页面外壳用 · `@container` 条件只能写等于 `CONTAINER_BREAKPOINTS` 的字面值（`var()` 不被解析）· `container-type` 只许挂 `.cq`/`.ant-modal-body`/`.ant-drawer-body` · `containerSize.ts` ↔ `--cq-*` ↔ 规则三处一致 · `containers.css` 必须在 `index.css` 之后引入 · `.doc-preview` 必须挂 `.cq` · `.col-secondary` 规则成对 · 窄容器表单栅格覆盖不得含 `.cq` · `RichTextEditor` 必须 portal 全屏层且内容同步 effect 依赖 `fullscreen` |
   | `test/finalSettlementDocNumber.spec.mts` | **总结算书编号纯函数**（业务 2026-11-21）：`<分公司简称>-<项目编号>-WZZJS-<年份>-<流水号>` 拼装 · 流水号两位补零、超两位不截断 · 流水号 <=0/非数 一律按 1（不出 "00"）· 分公司简称为空兜底 `TMHB`、项目编号为空留空段 · 前缀/项目编号统一转大写去空格 · `normalizeBranchAbbr` 空串归 null · `BRANCH_ABBR_RE` 只放行大写字母数字且 ≤20 位 |

  | `test/timeBounds.spec.mts` | **列表筛选的日期区间边界（本地日原语）+ 列表 where 片段**：`startOfDay/endOfDay/nextDayStart` 按**本地**零点（`new Date('YYYY-MM-DD')` 是 UTC 解析，本地 08:00，会漏掉当天记录）· `endOfDay` 含当天最后一毫秒 · `nextDayStart` 跨月跨年进位 · 拒绝 `2026-02-30`（否则筛选悄悄挪到 3 月）· 空值/非法值返回 null 不落 where · 不改入参 Date · `dateRange` 只给一端时另一端不出现 · `keywordWhere` 空关键字返回 null、按给定字段展开（不猜字段）· **纯日期串的显示在任意时区都同一天**（子进程把 `TZ` 换成纽约/UTC+14/上海/UTC 四个值验 `formatDay('2026-01-05')`，钉住 2026-11-28 修掉的「单据日期随浏览器时区漂一天」） |
  | `test/moneyFormat.spec.mts` | **前端金额/数量展示的单一实现**（`web/src/utils/money.ts`）：空值一律占位符、**不兜成 0**（显式 0 仍是 0）· 金额固定两位 + 千分位 · `1234.5600000000001` 浮点尾数被吃掉 · 数量最多 N 位不补零 · 占位符可覆盖（HTML 文档空串 / 面板长横线）· 比率 0~1 → 百分数 |
  | `test/mcpPermissions.spec.mts` | **MCP 工具级权限的漂移锁**：`mcp/src/resources.ts` 每个资源都要声明 `permissions{read,write}` 且 `read` 非空 · 声明的每个权限码都必须存在于后端权限码目录（抄成 `contract:veiw` 会让该资源永远被判无权、**且不报错**）· `permissionCodesFor` 必须保持「import 走 write、其余走 read」· `server.ts` 的 6 个资源工具都要有 `assertAllowed`、`cms_list_resources` 必须把被挡掉的资源列进 `hiddenByPermission` |
  | `test/llmStream.spec.ts` | **LLM 流式 SSE 解析锁**（P3-B，`.ts` 不是 `.mts`——`llm-client.ts` 里 `LlmError` 用了参数属性，Node strip-only 加载会 SyntaxError）· 逐字拼接 content 并按序回调 `onDelta` · **一个帧被拆在两个网络包里不丢字**（按 `\n\n` 分帧 + 缓存余量）· `tool_calls` 按 index 合并（id/name/arguments 分批下发，否则参数是残缺 JSON）· 并行工具调用按 index 排序而非到达顺序 · 非 JSON 的 data 行跳过不整次失败 · **上游忽略 stream 直接回 JSON 时按 Content-Type 兜底**（按 `res.body` 判会把 JSON 当 SSE 解析出空串——写完用例才发现的真 bug）· 未配置上游抛 LlmError |
  | `test/chatTools.spec.mts` | **问数只读工具集锁**（P3-B）：工具清单**只有** `read_context` / `query_dataset` 两个（多一个写接口就是洞，写操作 P3-C 已暂缓）· 每个工具必须有描述（否则模型不会正确选）· `read_context` 返回的口径正文与 MCP resources **同一份**（不许另写摘要）· 未知 doc / 缺 datasetKey / 数据集无权限 / 参数非 JSON / 未知工具 → **一律回可读说明让模型自纠，不抛异常**（抛异常会把整轮对话打成 500） |
  | `test/aiChatAnswer.spec.mts` | **AI 问数的措辞与数字对账**（P3-A）：system prompt 必须写死「禁止计算 / 不许出现清单外数字 / 不覆盖就说系统不包含 / ≤200 字 / 不写标题表格」· 消息含范围+期间+事实清单 · 数字都在清单里→采用 · **模型自己加总的数字→整段丢弃并报出该数字** · 用户问题里的数字放行（复述不算编造）· 空回答不返回空串 · 剥掉标题/表格/代码块行 · 兜底文案 = 原因 + 完整事实清单 |
  | `test/aiContext.spec.mts` | **AI 口径上下文锁**（MCP `resources` 单一事实源）：状态码文档必须覆盖 `constants/statuses.ts` 里**每个**状态分组与其中每个码 · **统计排除项必须在文档里**（失败/退款付款不计入累计付款、作废/红冲发票不计入开票统计——最容易被外部 AI 自行发明的一条）· 必须列出全部字典类型并指路 `cms://dict/{typeCode}`（标签在库里，不许硬编码第二份）· 采购工作流覆盖阶段/类型/阶段链/每条任务状态中文标签 · 指标文档覆盖 `METRICS` 每个 id+名称+owner · 未知 key 抛错 · 正文不含机密字段名 · `mcp/src/context.ts` 的 key 与服务端一致 |
  | `test/aiPrompts.spec.mts` | **AI 口径提示词目录锁**（MCP `prompts` 原语的单一事实源）：渲染正文必须**含口径原文**（`REPORT_SYSTEM_PROMPT` / `ANOMALY_SYSTEM_PROMPT` / `SCM_SYSTEM_PROMPT`，防另写一份摘要）· 供应链四节标题逐字 · `kind` 切换公文骨架、非法值回落 monthly 而不 500 · 未知 key 抛错而非静默空串 · 正文不含机密字段名 · 列表接口只回元信息不带正文 · `mcp/src/prompts.ts` 的 key 与参数名与服务端目录一致 |
  | `test/mcpAudit.spec.mts` | **MCP 调用审计锁**：`x-cms-actor` / `x-cms-tool` → `OperationLog.actorTool`（null = 人工）· 无该头时不记录（普通 GET 不受影响）· 头值数组/大小写/空白容错 · 工具名归一（外部输入只留 `[a-z0-9_-]`、转小写、截断 64，防伪造注入）· **两端字面量一致性**（`mcp/` 是独立包，改了一边会让审计静默归零）· `headers()` 必须在统一出口注入审计头（否则导出/导入漏标）· 每个工具都必须走 `tool()` 包装注册 |
  | `test/pluginCatalog.spec.mts` | **构建期插件（B 档）装配漂移锁**：生成物新鲜度（改 `plugin.json` 未跑 `scripts/gen-plugins.mjs` 即红）· 权限码必须 `<插件名>:` 前缀且已并入单一事实源 `PERMISSIONS`（标签也要一致）· 每条插件菜单必须有路由守卫且守卫不得比菜单更严 · 插件菜单真的落在权威 `MENU_TREE` 里（挂载点/路径/权限码一致）· 插件权限码不得绕过清单写死进核心目录 · `CMS_PLUGINS_DISABLED` 能关插件且关掉后菜单进隐藏集合 · 菜单 key 全局唯一 |
  | `test/pluginMcp.spec.mts` | **插件 → MCP 工具的同源锁**（2026-11-24）：MCP 工具不再手写第二份——插件的 `plugin.json` 声明 `mcpTools`（工具名/描述/GET 路由/权限码/查询参数），`scripts/gen-plugins.mjs` 校验后生成 `mcp/src/generated/plugin-tools.generated.ts`，MCP 服务据此注册。断言：生成物新鲜 · 清单与生成物逐条对应（数量、路径按 `apiPrefix` 拼接、权限码原样）· **method 只允许 GET**（写操作按 P3-C 暂缓）· path 必须是控制器里真实存在的 `@Get`（否则 AI 被导到 404）· 工具级权限非空且 ⊆ 插件声明 · 工具名带 `<插件名>_` 前缀且全局唯一、不与核心工具撞名 · 生成物真被 `mcp/src/server.ts` 注册且走 `tool()` 审计包装（绕过就无法与人工操作区分） |
  | `test/secretBox.spec.mts` | **系统参数密钥静态加密**（2026-11-24，aes-256-gcm）：加解密往返（中文/4096 字符/符号原样还原）· 密文带 `enc:v1:` 自描述前缀且不含明文 · 同一明文两次加密不同（随机 IV）· **已是密文不二次加密** · 空串原样（空 = 清除该项）· **非前缀值按明文放行**（老数据不用迁移脚本，重存即升级）· 未配 `PARAM_SECRET_KEY` 时 `seal` 原样返回明文（否则老部署一保存就 500）· 没密钥却读到密文、换了密钥、密文被篡改、格式残缺 → 一律 `SecretBoxError` 且文案点明怎么自救 |
  | `test/cors.spec.mts` | **CORS 白名单口径锁**（2026-11-28 收敛）：`parseCorsOrigins` 空值→空表、去空白/去重/忽略尾部斜杠 · `normalizeOrigin` 只留 `scheme://host[:port]`（丢掉 path/query、默认端口归一、大小写归一）· **无 `Origin` 的请求不算 CORS**（回 false，不让响应里出现空的 `Access-Control-Allow-Origin`）· 不配白名单 = 谁都不放行（同源部署）· 精确匹配**不做**子串/前缀：`https://a.com.evil.io` / `?x=https://a.com` / 换协议 / 换端口 / 子域 一律拒 · `CORS_ORIGINS=*` 回显任意来源且日志提醒「仅本地调试」· `buildCorsOptions` 的 origin 回调 + `credentials` + 预检缓存 · 三种口径的启动文案 |
  | `test/requestId.spec.mts` | **请求链路 id**（2026-11-24）：上下文能带出 requestId 且与 projectId 互不影响 · 请求之外不伪造 id · 错误信封「有值才有这个键」（无值不多出 undefined 噪音键）· 与 `main.ts` 的耦合点：**响应头在 `next()` 之前写**（异常分支也要带上）、沿用上游 `x-request-id`、projectId 与 requestId 塞同一个 ALS |
  | `test/chatRunEvents.spec.mts` | **AI 问数后台 run 的事件流原语**（2026-11-24，断线续传）：序列化/解析往返（中文/嵌套/null）· 坏数据（空串、非 JSON、缺 event、数组、null）一律返回 null **不抛** · SSE 帧形状（event 行 + **单行** data + 空行收尾）· 续传起点：缺省/脏数据/负数一律当 0，小数取整（5.9→5，不多补一条）· 终态只有 done/failed/stopped 且大小写敏感 · **终态且已看到全部事件才算收流**（否则「done 了但少最后一段」）· 时间常量关系（事件 TTL ≥ 30min、僵尸判定远大于轮询间隔） |
  | `test/smallModules.spec.mts` | **三个零覆盖小模块的纯函数层**（`notification` / `other-project` / `payment-procedure`）：付款手续 `deriveProcedureAmounts` 三值各自 2 位舍入后相减、**未付款允许为负**、空值按 0、相等时为 `0` 不是 `-0` · `procedureCodeCandidates` 首个无后缀其后 `-2`/`-3`、合同号缺失回落 `HT` · 其他项目库导入状态**大小写/全角空格**都判对停用（原实现大小写敏感）· 通知列表 where 永远带当前用户、`isRead` 兼容 `true/1/read`、`projectId` 有值才过滤 |
  | `test/jwtSecret.spec.mts` | **JWT 签名密钥的唯一强校验**（2026-11-30 审计 P2-1）：签发侧（`JwtModule.useFactory`）与校验侧（`JwtStrategy`）共用 `assertJwtSecret`——缺省 / `null` / 空串 / 纯空白 / 源码可见常量 `cms-super-secret-key` / `change-me` 占位一律 throw，合法强随机密钥原样返回。起因：签发侧曾回退到源码可见常量、校验侧又把它当未配置 throw，两处对"缺密钥"处置不一致（防御纵深缺口，一旦 guard 被移走就会用公开常量签 token） |
  | `test/clientIpTrustProxy.spec.mts` | **客户端 IP 取值锁**（2026-12-16 登录/数据录入审计）：`main.ts` 必须 `app.set('trust proxy', 1)`（nginx 反代下 `req.ip` 才能是真实客户端 IP，否则 LoginThrottle 的「用户名\|IP」key 的 IP 段退化成常量、LoginLog.ip 全是 127.0.0.1）· `ClientIp` 与 OperationLog 只认 `req.ip`，不再读取可伪造的裸 `x-forwarded-for` 头 |

  > 断言项数（`node:test` 输出的 `pass` 数）**不写进文档**：它随每次加/改用例变动，以命令输出为准。
  > 但**加了 spec 文件就必须在本表登记**——`test/docStats.spec.mts` 会校验本表列全了每个 spec。

- **两条本仓口径写进了 ESLint（2026-11-22 质量审计）**，均为 **error 级**、报错文案直接给修法：
  · `web/eslint.config.mjs`：金额/数量展示只能用 `@/utils/money`（禁止裸 `toLocaleString` ——
    无参写法会把 `1234.5600000000001` 直接印到页面）；
  · `server/eslint.config.mjs`：列表日期区间只能用 `@cms/calc/time` 的 `startOfDay/endOfDay`
    （禁止 `new Date(query.endDate)` —— 按 UTC 解析会漏掉当天记录）。
  门禁本身（`npm run lint`、`--max-warnings` 冻结存量）见 §7「静态门禁」。

- **前端无独立测试框架**（不引入 jest/vitest）：前端纯逻辑通过 `server/test/*.spec.mts`
  直接 import `web/src/**` 中的**无 `@/` 别名依赖**模块来覆盖（见 `frontendChainParity.spec.mts` 的注释）。
  要求：① `.mts` 由 Node 原生擦除类型加载，故 **Node 需 ≥22.18**（本地 v24、CI 用 24）；
  ② 被测文件若有**相对**运行时 `import`，**必须带扩展名**（`from './x.ts'`；`import type` 可被擦除，
  裸包与内置模块可以）。前端质量门另有 `npm run build` 中的 `tsc --noEmit`。

  > **`.mts` 的约束**（2026-10-15 专项调查；**2026-10-17 解除第 ① 条**，`server/test/mtsConstraints.spec.mts` 继续锁）：
  > ① 相对 import 必须带扩展名——**已解除「零依赖叶子」限制**：tsconfig 开了
  > `allowImportingTsExtensions` + `rewriteRelativeImportExtensions`（配 `ts-node.experimentalResolver`），
  > src 模块可写 `from './x.ts'`：nest build / ts-node 在 emit 时自动改写为 `.js`（产物无 `.ts` 残留），
  > `.mts` 原生 loader 也直接认识 `.ts` 后缀。**无扩展名相对 import 仍禁止**（`from './x'` 会运行时炸）。
  > 已接线范例：`procurementFlow.ts` import `./statuses.ts`；两份单据变量共享 `doc-var-shared.ts`。
  > ② **装饰器与 JSX 不被擦除**：NestJS 服务（`@Injectable()`）
  > 与 `.tsx` 组件**永远**进不了 `.mts`——这是结构性限制，**不是编译选项问题**，想覆盖它们只能用
  > `test-integration/`（ts-node），引入打包器型测试框架已被本仓库否决；③ 内联 enum / 带运行时的
  > namespace 同样不支持。
- 联调/验收脚本（**非单测**，需要先起本地栈，会写数据）：

  ``bash
  node scripts/e2e-procurement-flow.mjs      # 采购工作流端到端（走前端代理 5173/api）
  node scripts/verify-async-import.js        # 异步导入（>1000 行）验收；环境变量 BASE/ROWS
  node scripts/verify-import-rollback.js     # 导入事务回滚验收；环境变量 ROWS/BAD_ROW
  ``

  这些脚本**不在 CI 里跑**（CI 只跑无 DB 的单测 + DB 集成套件）；改动采购工作流时人工跑一遍。
  断言项数随用例增减（脚本末行自己会打印 `N/M 通过`），故不在此写死。
  注：早期文档里提到的 `e2e-module-list.py` 已删除，采购六模块列表
  由 `e2e-procurement-flow.mjs` 覆盖。

## 5.1 DB 集成测试（`npm run test:int`）

纯函数套件（`npm test`）**不碰数据库**——它证明不了"闸门到底接上没有"。真事务、真约束、真闸门由
`server/test-integration/*.int.spec.ts` 覆盖（用 `NestFactory.createApplicationContext(AppModule)`
拿真实 DI 后直接调 service，**不引入 `@nestjs/testing`**）：

| spec | 覆盖 |
|---|---|
| `audit-round24.int.spec.ts` | **第 24 轮审计的三条安全/一致性修复**（真事务、真约束）：① 乐观锁**原子性**——同一版本号并发两次写入只能成功一次（旧实现两个都成功 = 后写静默覆盖），且 `version` 只涨 1；② `GET /auth/profile` 的 `params` **不含 `ai.apiKey`**，而服务端内部仍读得到（过滤只发生在对外出口）；③ **改密即失效旧令牌**——`User.tokenVersion` +1、新 JWT 载荷 `tv` 跟随、旧口令登录被拒 |
| `settlement-link.int.spec.ts` | 结算台账 ↔ 结算单关联：结算单保存后**自动生成台账行并挂 `settlementId`**（改造前 `syncLedgerByContract` 全仓无调用点）· **同合同同月第二张结算单被 400 拦住** · 改月份时**先清后挂**（`settlementId` 唯一键，否则新月建行撞旧月）· 删结算单后台账行退回「仅费用行」· **只有资金费用没有结算单时也建行** · 台账「保理贴息/逾期利息」写入一律 400 · **换合同同时解绑旧合同的收领单** · **未挂合同（`contractId`/`materialContractId` 为空）的已挂发票/收领单不被合同过滤漏掉或误解绑** |
| `ledger-derived.int.spec.ts` | **合同台账派生金额口径**（2026-11-14 审计修复）：项目「合同额」合计按**链**只计一次（补充协议的自由 `amount` 不参与相加）· 「审定结算额」**排除草稿**且 `actualAmount` 为空时回退 `amount` · 税率未填时税前/进项税留 `null`（未知不兜 0%），显式 0/13% 正常拆分 |
| `ledger-compliance-filter.int.spec.ts` | **台账「合规性问题」筛选**（2026-11-22 全量行收口）：窄投影扫一遍算命中 id、只回查当页完整行，判定仍是同一份 `calcLedgerCompliance`；断言六种结果各自命中且互不串、`total` 为**命中条数**、跨页不重不漏、顺序与未筛选一致 |
| `api-shape-ledger.int.spec.ts` | **台账接口契约双侧锁**（锁 `web/src/api/types/ledger.ts`）：① **响应**——`findAll()` 返回的键必须都在 `LEDGER_ROW_KEYS` 里、声明的非 optional 键必须真实出现（后端偷偷加/删字段、前端凭空造字段都会红）；② **请求**——`LEDGER_LIST_PARAM_KEYS` 必须与 `findAll()` 实际读取的 `query.*` 逐字一致。起因：台账页 `extraFilters` 的 key 写成 `code/type/executionStatus/category` 而服务端认 `contractCode/typeCode/execStatus/supplierCategory`，**四个筛选器静默失效**（发 `code=DEMO` 仍返回全部，发 `contractCode=DEMO` 才收窄） |
| `api-shape-payment.int.spec.ts` | **付款域接口契约双侧锁**（锁 `web/src/api/types/payment.ts`）：付款记录行（14 键）/ 付款手续行（17 键）的字段集与类型声明一致（多一个/少一个必填都红）· 两个列表的**查询参数名**与服务端 `query.*` 逐字一致——付款记录**不支持 `keyword`** 这条也钉住了 · 额外钉一笔 `amount` 经 JSON 后是 **string**（Prisma `Decimal` 原样下发，与台账过 `num()` 给 number 不同） |
| `api-shape-settlement.int.spec.ts` | **结算域接口契约双侧锁**（锁 `web/src/api/types/settlement.ts`）：结算单行（15 键）/ 结算台账行（22 键）字段集与类型声明一致 · 两套**查询参数名**与服务端 `query.*` 逐字一致 · 钉住结算金额经 JSON 是 **string**（Decimal 原样下发）· 钉住台账 `settlementId` 可为空是**合法形态**（仅费用行 / 删单后保留） |
| `api-shape-contract.int.spec.ts` | **合同域接口契约双侧锁**（锁 `web/src/api/types/contract.ts`）：合同行 50 键（44 标量 + id/createdAt/version/updatedAt + `supplier` + `ext`）字段集与类型一致 · 查询参数名与服务端 `query.*` 逐字一致（并锁住「合同用 `code/name/execStatus`、台账用 `contractCode/typeCode/supplierCategory`」这**两套名字**不许混） · 钉住 `status`（起草流转）与 `execStatus`（执行情况）是两个字段 · 钉住金额经 JSON 是 string |
| `api-shape-misc-domains.int.spec.ts` | **多域行字段集契约锁**（锁 `web/src/api/types/{finance,invoice,final-settlement,subcontractor,repayment}.ts`）：保理费用台账行 / 发票行 / 总结算单行 / 分包商行 / 还款协议行，实际字段集与各自 `*_ROW_KEYS` 双向一致（多返/少返必填都红）· 钉住这些「原始 Prisma 行」域的金额经 JSON 是 **string**（Decimal 原样下发，与台账过 `num()` 给 number 不同） |
| `api-shape-master-data.int.spec.ts` | **主数据/模板域行字段集契约锁**（锁 `web/src/api/types/{project,supplier,other-project,contract-template}.ts`）：`web/src/api/business.ts` 原先 71 个端点全 `<any, any>`，2026-11 逐端点类型化后用本 spec 在真库上双向断言——项目行（含 `members`）/ 供应商行（列表含 `contractCount`）/ 其他项目行 / 合同模板行（列表含 `variables`）/ 条款行，实际字段集与各自 `*_ROW_KEYS` 一致（多返/少返必填都红）· 钉住项目 `selfContractAmount` 经 JSON 是 **string**（Decimal 原样下发） |
| `api-shape-procurement.int.spec.ts` | **采购任务域接口契约双侧锁**（锁 `web/src/api/types/procurement.ts`）：任务行 22 键（`serializeTask` 派生，含 `statusLabel` / 派生 `contractId`）· 列表行另带 `estimatedAmountWan`+`module` · 详情带 `stages` · 总采购清单行 12 键（`serializeItem`，金额过 `num()` → number）· `findAll()` 实际读取的 `query.*` 键（21 个）与 `PROCUREMENT_TASK_LIST_PARAM_KEYS` 逐字一致。起因：采购任务 `findAll` 按 `module` 联表带出**不同形状**的 `module` 字段，字段漂移会让列表读到 `undefined` 而静默空白 |
| `other-project.int.spec.ts` | **其他项目库写路径**：GLOBAL 共享下「同名」**跨项目也算重复**（落库 `projectId` 为空）· 乐观锁缺 `version` / 版本过期一律 **409** · 被收领单的 `supplyUnitId`/`receivingUnitId`（泛型 ID 无外键）引用时**不可删除、仅可停用** · 停用/启用只翻 `status` 不改名称 |
| `notification.int.spec.ts` | **站内通知读写边界**：`send` 必须给收件人（`userId=null` 是查不到的孤儿 → 400）· **只能标记自己的已读**（跨用户 → 404，不暴露存在性）· `readAll` 只清自己的未读 · 列表/未读数按用户过滤、`isRead` 兼容历史 `'read'/'unread'` |
| `payment-procedure.int.spec.ts` | **付款手续的「开累」快照**（业务口径 2026-10-16）：新建时开累结算/付款/未付款由**服务端按合同链口径**算出并落库（前端直传被忽略、供应商由合同带出）· **快照语义**：不换合同时事后补录付款**不改写**已出单据 · **换合同**才按新合同重取四个数字 · 编号 `FK-<合同号>-<YYYYMMDD>`、同日第二张追加 `-2` · 付款超结算时「未付款」为负（不抹平） |
| `settlement-period-link.int.spec.ts` | 发票/收领单 ↔ 结算单关联 + **月度结算生成**（业务口径 2026-10-18：明细从**总日报**带出）：发票保存自动挂**同结算期**的结算单（只有账期落在本期、开票日期在别的月份也按账期归）· 台账「本月开票额」按**关联**归集、改账期后自动解绑并回落 · 人工把发票挂到**别的结算期** → 400 · 收领单保存自动匹配、显式传 `null` 解绑 · 生成结算单（按物资合同分组、明细从总日报按物资聚合、`settleDate` = **期末**、期内收领单仅回挂、**重跑幂等**且迟到的收领单只补关联不改金额）· **手工日报行（无收领单）也参与生成** · `require_confirmed` 开启时未确认日报行不计入 · 起始日 26 时 **9/28 的日报行与期末 10/25 的结算单同期**（用自然月判会漏） |
| `contract-fulfillment.int.spec.ts` | **合同履约派生进度（零表）**（业务口径 2026-10-18）：合同链金额（主合同 + 补充协议增量）· 已收量按总日报且只算「已确认」· 结算排除草稿 · 付款排除失败/退款 · 发票合计（**作废/红冲排除、空状态计入**）· 跨项目 404 |
| `invoice-terminal.int.spec.ts` | **发票作废/红冲联动**（业务口径 2026-11-12）：作废/红冲后**保留 `settlementId`**，结算台账「本月开票额」、合同台账「开累发票金额」、履约、工作台、AI 经营数据全部归零 · 终态不可重复/互转 · 通用 PUT 拒绝状态进出终态（原值回传放行）· 终态不能查验 · 跨项目 404 · 空状态历史票仍计入 · 终态孤儿发票不建「幽灵台账行」· 状态分布仍统计终态张数 · **红冲票关联原票（`redOfInvoiceId`）时原票在同一事务里自动作废、两张票都不计入金额**（条件更新 + `count` 校验，防并发双红冲；红冲票未填合同时按原票合同刷台账） · 通用 PUT 不放行「非终态 → 红冲」（红冲只能新建票时建立关联） · **红冲票与原票两侧都不能换合同（请求省略 `redOfInvoiceId` 也不能绕过同合同校验）** · 原票须有效且同项目同合同、红冲票状态必须 RED · 关联创建后不可修改/解绑 · 已有红冲票的原票不可删除、删红冲票不自动恢复原票 |
| `aiAnalyticsAccess.int.spec.ts` | **AI 经营数据助手 · 访问矩阵**：创建人可见、同项目非创建人 404、超管默认只看本人且 `all=1` 看全部 · 数据集权限被收回后存档记录 404 · DELETE 缺 `ai:use` 403、有权限可删 |
| `aiAnalyticsPlan.int.spec.ts` | **AI 经营数据助手（Phase 1）权限与意图**：注册表只返回已实现且有权限的条目、无权限进 `denied`（超管全量）· `scope=current` 必须是成员项目 · `scope=all` 需 `dashboard:view` 且返回成员项目集合 · `scope=selected` 忽略无权/未知项目并提示、`mentions` 回写匹配到的项目名 · 无权数据集被剔除（`deniedDatasets`） |
| `aiAnalyticsStore.int.spec.ts` | **AI 经营数据助手（Phase 2）报告与历史**：确定性报告落库（合同链 = 主合同 + 补充协议 `changeAmount`、草稿结算/失败付款/红冲发票不计入、日报条数）· 历史默认本人全部、非创建人 404、`projectId` 可选筛选 · 删除后不可再取 |
| `aiAnalyticsWorkbook.int.spec.ts` | **AI 经营数据助手（Phase 4）工作簿与行级填充**：多 sheet 工作簿落库/下载（合法 xlsx、`hasReport`+`hasWorkbook` 同记录；**带 `reportId` 时忽略请求 body，只用存档事实快照**）· 行级填充按列映射写入数据集行（插行复制样式、数值列落 number、公式前缀文本化、行数上限） |
| `aiAnalyticsCoverage.int.spec.ts` | **AI 经营数据助手（Phase 5）全模块数据集覆盖**：还款协议/总结算/付款手续/合同变更/物资主数据与合同清单/分包授权与领用单据/采购过程文件（公告、评标、考察）逐一造数并断言取数行数 · 采集器一次产出 27 个数据集结构 |
| `contract-archive.int.spec.ts` | **合同归档锁定**（业务口径 2026-10-18，单向）：未签章/草稿结算阻断 · 下游收口后可归档 · 归档后合同/结算/收领单写入口 400、读取仍可用 · 不可重复归档 |
| `contract-milestone.int.spec.ts` | **合同履约节点**（四域扩展按需项 2026-10-18）：CRUD 全链与 overdue 派生 · 跨项目 404 · 非法状态 400 · 归档合同禁止写 · 逾期节点进工作台 OVERDUE_MILESTONE 组 |
| `material-categories.int.spec.ts` | **物资分类字典与基础库引用**（2026-10-18 分类表）：启动同步后一级 10/二级 67 项且二级挂一级 · 创建物资存名称、同名二级按一级归位 · 二级不属于所选一级/旧分类名 → 400 · 只传二级自动带出一级 · 导入模板的一/二级分类列**预置下拉**（隐藏选项表 + 数据验证） |
| `material-row-write.int.spec.ts` | **合同物资清单行写路径的数值归一**（回归 P3-14）：`normalizeRow` 的 `sortOrder` 曾为 `Math.trunc(Number(x) \|\| 0)`（`Infinity \|\| 0 === Infinity` 挡不住，`Math.trunc(Infinity)` 写 Int 列 → 500），改 `num()` 归一——脏串 `1e999` → 0 不 500 · `qty`/`priceBeforeTax` 合法值原样落库、脏串（`1e999`/`abc`）→ null（`num()` 归一不误伤） |
| `amount-guard.int.spec.ts` | 金额上限闸门：`BLOCK` 真的拦住超结/超付、`WARN` 放行、草稿豁免、**合同未填金额=无上限**、失败/退款不计入累计、**补充协议带符号增量进上限**（降价→上限下降拦住原本合法的单；增项→回升放行；求和用 `changeAmount` 而非手填 `amount`） |
| `contract-flow.int.spec.ts` | 合同 草稿→审批中→签章→驳回 全链 + 采购任务状态联动 + 签章件落盘/下载 + 两条防误改规则（非主合同、阶段链未走完）· **合同子资源按 id 直达须校验项目归属**（跨项目详情/变更/扩展/草稿/发布/签章件 404、跨项目 `taskId` 400）· **已签章合同不得重新发布**（状态机不回退）· 草稿清单保存只能写本合同的行 · **草稿清单保存 qty/priceBeforeTax 脏串（`1e999`/`abc`）归一为 null**（此前裸 `Number()` 让 Infinity/NaN 进 Prisma `Decimal?` 列：静默存 null 或抛 P2023 变 500，回归 P3-13） |
| `contract-code-unique.int.spec.ts` | **合同编号全系统唯一（2026-12-20）**：同项目同号第二次 create → 400「合同编号已存在」且库里只 1 条 · 跨项目同号也被拦（全系统唯一）· 绕过 service 的 prisma.contract.create 同号 → P2002（DB 唯一索引 `Contract_code_key` 兜底） |
| `project-access.int.spec.ts` | **项目级访问控制（成员关系）**：非成员按 id 读详情/看成员名单/改删项目/增删成员一律 403，成员与超管按口径放行 · 成员管理只作用于 URL 指向的项目 |
| `system-users.int.spec.ts` | **用户与角色维护**：角色新建/编辑时 `permissionIds` 真正落关联表且可整体替换 · 用户 `roleIds` 落关联表且可清空 · 用户名缺失 400（不再由 Prisma 抛 500） |
| `ai-facts.int.spec.ts` | **AI 事实层金额口径**：累计合同金额按**链根**只算一次（主合同 `amount` + Σ 补充协议 `changeAmount`，补充协议的 `amount` 不参与）· 主合同金额未填时该链不计入（未知不兜 0） |
| `import-two-phase.int.spec.ts` | 导入两阶段：一行非法 → **零写入**、全合法 → 写入并计数、同一文件并发提交 → 复用同一任务 |
| `tender-bidders.int.spec.ts` | 招标域：导入**双写**结构化投标单位与幂等、有评标记录的单位不被静默删除、勾选候选人=**定标**（WON+确认价）与取消回落、评标记录全量替换与三条校验、**定标行 → 发布 → 生成多份合同**（快照被篡改也不采信） |
| `procurement-forms.int.spec.ts` | **采购阶段表单**（P1-3 拆分后回归）：列表批算 `estimatedAmountMap` 与详情单算 `estimatedAmountYuan` **逐分同口径**（P2：旧实现列表用裸浮点会漂移，用 3×333.335 制造分位差）· 采购公告 / 采购文件 / 采前会会议纪要 / 框架协议事前说明 / 成交报告 的 save→get 往返（含 JSON 列解析回数组、候选人快照、采前会金额≥阈值放行） |
| `procurement-publish.int.spec.ts` | **采购发布主链 + 隔离 fail-closed**（2026-11-22 审计补测）：总清单未编制 → `publish()` **400 且 stage 不变**（门禁真的接在发布上）· 编制后发布 → 阶段推进 + **自动生成 1 份草稿合同**（类型由采购类型派生）+ 总清单量价**带入合同起草清单** · 跨项目按 id 读 **404**、请求内漏带 `x-project-id` **400 + code 1412** |
| `settlement-item.int.spec.ts` | **清单项级结算明细 + 量级校验**（业务 2026-10-17）：items 随结算单落库、综合单价/合价由服务端重算 · update 整体替换明细（replace-all）· 量级闸门（Σ明细量 + 历史已结 ≤ 合同链清单量）：**WARN 策略带 overQtyWarning、BLOCK 策略 400** · 链上无清单行的物资=**无上限不拦** · **草稿不校验量级**（提交时才拦）· **qty 非有限（`"1e999"`→Infinity）→ 400 且不留结算单**（不静默 `round4` 成 0）· 负数量（退货）是合法值不误伤 |
| `template-management.int.spec.ts` | **三套模板管理语义**（2026-10-18）：合同模板新建接受 Y/N 归一、编辑生成新版本且**停用真的生效**、过期 version 409、**删除整条版本链** · 采购模板 `keyword/moduleType/status` 筛选与 `{list,total}` 分页形态、非法状态 400、同类型覆盖写版本快照、停用后不出现在 `status=1` 查询 · 单据模板**历史 `/api/files/` URL 入库归一为相对键**并能读盘渲染、`.docx`/损坏/不存在文件一律 400 |
| `anomaly-payment.int.spec.ts` | **结算/付款异常预警的真库口径**（2026-10-23 审计补测，落地计划 §4.5 承诺项）：清单量按**合同链根**归集（结算挂母合同、明细跨补充协议）· 按补充协议**下钻时服务端展开整条链**（不得因收窄合同把链切断）· 付款按**链根**归集（结算挂母合同、付款记补充协议不得报超付）· 真超付时事实为**链级累计口径** · 区间上界取**当日末刻**（库里 14:30 的付款不得漏判） · 不给区间时按**系统默认近 12 个自然月**取数并在 `warnings` 里说明（默认区间必须显式可见）· 区间超上限**未带 `force=1` 一律 400**（文案含「超了 84 个月 / 上限 24 / 怎么继续」），带 `force=1` 才放行并留痕 |
| `cost-labor-receiving.int.spec.ts` | **分包领用数据准确性**（2026-11-13 审计修复）：**只认领用单位=分包商**（供应侧分包商不重复计入，防串户虚增）· 平均单价取**截至本期末**加权均价（后期补录不追溯改写历史期）· 单价**只读**（客户端回传不生效）· **未填实收 ≠ 0**（不建数量桶、不参与加权）· `options().periods` 供月度盈亏「新增」· 重新抓取按新价重算盈亏金额 |
| `final-settlement.int.spec.ts` | **总结算单 生成/编辑明细/编号**（2026-11-21 审计修复回归）：生成抓该合同全部非草稿月度结算成明细快照、`totalAmount` = 明细合计、编号落库（`docNumber`）· 编辑明细（月份/金额）+ 审减保存即重算合计、编号不变 · 明细超过 36 行 → 400（模板槽位固定，防导出静默丢行）· 已上传附件（`SETTLED`）后不可再改明细 · 乐观锁 version 不匹配 → 冲突 |
| `finance.int.spec.ts` | **资金参数与逾期应付**（此前 finance 近千行零集成覆盖）：合同未设置时月利率/宽限期/上限比例**回落系统参数**且 `overrides` 只回显合同上真填过的值 · 写入校验（月利率必须正数、宽限期非负整数、付款安排必须在可选范围）一律 400 · **归档合同禁止改资金参数** · 跨项目按「合同不存在」**404**（不给存在性信标）· `generateOverdueRows`（100 模式）生成一期、材料款不拆分、读路径同一套重算引擎取回同额 |
| `payment.int.spec.ts` | **付款登记写路径**（此前零集成覆盖）：默认 `WARN` 策略下超付**只提示不拦**（返回 `overAmountWarning`，不静默通过）· `FAILED`/`REFUNDED` 不计入累计付款也不参与超付判定 · `payMonth` 非 `YYYY-MM`（`2026-9`/`2026/09`/`202609`/`2026-13`）一律 400（否则该笔付款在所有月度统计里消失）· 跨项目挂合同 400 · `updateRecord` 缺 version **409** 且正常修改后 version 自增 · **付款金额「填了却非有限数」（`1e999`/`abc`/`Infinity`）一律 400**（`num` 会把空值与非法值都压 null，此前交互式写入把脏金额静默存 null、从月度合计消失，而导入分支早拒；空值仍允许 null，create 与 update 同口径，回归 P3-12） |
| `asset.int.spec.ts` | **资产台账写路径**（此前零集成覆盖）：7 个派生金额列由 service 计算（`totalAmount = qty × price`）· 在用/闲置/报废/丢失合计 ≠ 数量 **400**，而调入费/维保费（纯费用行）不受约束 · 计量单位必须命中字典 `measurement_unit` · 乐观锁缺 version **409**、修改后 version 自增（2026-11-23 修的正是这里）· 进出场汇总三分：采购/调入=进场、调出=出场、维保费**只计金额不混入进场数量** · **周转次数（Int）非整/溢出串 → 400**（此前裸 `Number()` 让 1.5 静默截成 1、1e999 静默存 null），qty 溢出串 → null（回归 P3-15） |
| `project-repayment-numeric.int.spec.ts` | **项目自施合同额 / 还款明细期数的数值归一**（回归 P3-16/P3-17）：`project.create/update` 的 `selfContractAmount`（Decimal?）脏串（`1e999`/`abc`）→ 归一为 null 不 **500**（此前未归一，字符串直交 Prisma 抛 Unknown/Validation）· 还款明细 `period`（Int?）非整/溢出串 → 回落顺序号（此前 `Number(x) \|\| i+1` 挡不住 Infinity 静默存 null、1.5 静默截成 1） |
| `supplier.int.spec.ts` | **供应商库写路径**（此前零集成覆盖）：`name` 全库唯一（同名 400 且不留残行）· 乐观锁缺 version/旧版本号 **409**、改名撞名 400 · 被合同引用时**不可删除**（文案点明仅可停用，防裸 P2003 → 500）· 停用/启用只翻 `status` 不改名 |
| `auth.int.spec.ts` | **登录/改密的真实写路径**（此前只有纯函数层）：**账号枚举防线**——密码错与用户不存在**同一句文案**、停用账号只在**密码正确**时才提示「账号已停用」· 弱口令改密 400 且**零写入** · 改密成功 `tokenVersion` +1 且旧口令立即失效、原密码错 403 · 撞库节流：同「用户名+IP」连错 5 次 → **429**（锁定期间连 bcrypt 都不做） |
| `dashboard.int.spec.ts` | **工作台「合同额」按合同链只计一次**（2026-11-23 P1，治看板/台账口径不一致）：无补充协议时与旧实现等价 · 有补充协议时 = 主合同 + Σ`changeAmount` 且**忽略手填 `amount`** · 草稿补充协议（`changeAmount` 空）贡献 0 · `contractType` 按**链根类型**归桶且各桶之和 == `overview.contractAmount` · 父合同在别项目（本项目行集缺失）时按自身金额计入、不漏不掺 |
| `procurement-full-chain.int.spec.ts` | **单项采购全链路端到端**（SINGLE + 物资，预计采购 ≥100 万触发采前会）：从「未发起」逐阶段先验证「缺内容发布 400」再补齐 publish，一路推到「合同阶段」；断言阶段链推进（总清单→采前会→公告→文件→成交报告→价格对比表→生成合同）与 2 中标生成 2 份草稿合同。补 `procurement-publish`（仅 EMERGENCY）缺失的 SINGLE 全链覆盖，挡住阶段下标错位这类回归 |
| `receipt-settlement-invoice-chain.int.spec.ts` | **收领 → 结算 → 发票 全链路端到端**（真库真明细真闸门真台账）：建收领单（含物资明细）挂到结算单 → `rebuildItemsFromReceipts()` 明细按**收领单明细**带出（非日报兜底）、合价 = 实收×含税单价、表头金额不被改写、差额如实返回 → 提交结算按链上清单量放量级闸门 → 建发票自动挂同期结算单 → 台账「本月开票额」按关联归集。把既有一段一段测的用例串成一条主链，任一环断开必红 |

```bash
# 1) 准备一个**专用测试库**（库名必须含 test 或 int，否则测试拒绝启动——防误连开发/生产库）
docker exec cms-postgres-dev psql -U cms -d postgres -c 'CREATE DATABASE cms_int;'
# 2) 跑（脚本内已含 prisma migrate deploy）
cd server && DATABASE_URL="postgresql://cms:cms123456@localhost:15432/cms_int?schema=public" npm run test:int
```

- 每个用例自建独立 `Project`（业务表都带 `projectId`）隔离，**不清理数据**；测试库可随时重建。
- ⚠️ 报 **P3005（database schema is not empty）** = 该库的迁移历史被清掉了（典型原因：把
  `prisma migrate diff --shadow-database-url` 指到了它）→ `DROP DATABASE` + `CREATE DATABASE` 重建即可。
- ⚠️ `migrate diff` 的**影子库必须是另一个库**（如 `cms_shadow`）——它会重置影子库内容；
  CI 里用 `prisma db execute --stdin` 先建影子库，再跑 diff。

## 5.2 前端真渲染核验（本机无 Playwright）

构建通过**发现不了**「表头被挤成竖排」「弹窗溢出屏幕」这类破版，改前端 UI 必须真渲染看一眼。
本机与 CI 都没有浏览器自动化库（无 Playwright/Puppeteer/Selenium），可行路径是
**Edge headless + CDP 直连**（零依赖：Node 自带 `WebSocket` 与 `fetch`）：

```bash
"C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe" \
  --headless=new --remote-debugging-port=9333 --user-data-dir=<临时目录> \
  --no-first-run --disable-gpu --hide-scrollbars about:blank
```

然后写一个临时 `mjs` 驱动（放 `%TEMP%`，**不要留在仓库里**）：

1. `fetch http://127.0.0.1:9333/json/list` 取页面目标的 `webSocketDebuggerUrl`；
2. `Page.navigate` 到 `/login`，用 `Runtime.evaluate` 注入
   `localStorage.cms_token` 与 `localStorage.cms_project_id`（token 由 `POST /api/auth/login` 现取），
   再 `Page.navigate` 到目标路由；
3. 用 `Runtime.evaluate` 断言/驱动 DOM（点按钮、读表头、读 `localStorage`）；切视口用
   `Emulation.setDeviceMetricsOverride`（375 / 768 / 1280）；
4. `Page.captureScreenshot` 存图后用 Read 工具**看图**确认版式。

⚠️ 断言要挑**可见**元素（如 `.ant-popover:not(.ant-popover-hidden)`）——antd 会把关闭的浮层留在 DOM 里，
拿 `.ant-popover` 直接量会得到 `width: 0` 的假通过。

### 5.2.1 响应式改动的**容器级**验收（不能只切视口）

组件级响应式（Container Queries，规则见 [DESIGN.md](../DESIGN.md) §10.2）的判定依据是**容器宽度**，
所以"切三档视口看页面"**测不到它**——1280 视口下把表格塞进 900px 弹窗，视口量出来仍是"宽屏"。

正确手法：**固定视口，只改容器宽度**，看同一视口下形态是否翻转（这才是 CQ 与视口断点的判别点）：

```js
await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 900, ... });  // 全程不动
// 断言初始形态 → 再只改容器：
await evaluate(`document.querySelector('.ant-modal-body').style.width = '600px'`);
await sleep(600);                                    // 等 ResizeObserver + React 重渲染
// 断言：列数 / max-width / flex-basis / padding / 表头集合 变了，且视口仍是 1280
```

已用此手法验证过的判别点（照抄即可）：弹窗内 `md={12}` 的 `max-width` 100% ↔ 50% ·
`.col-secondary` 列的显隐 · 列表页筛选区 `flex-basis` 25% ↔ 50% · 台账冻结列数 2 ↔ 1 ·
`.doc-preview` padding 24 ↔ 12 · 卡片 KPI 字号。

⚠️ 两个坑：① 断言 `getComputedStyle` 的值（`max-width`/`flex-basis`/`display`）比数元素个数稳，
antd 会留占位行与隐藏浮层；② 打字要用 `Input.dispatchKeyEvent{type:'char'}`，
`Input.insertText` 在 headless 下不一定触发 React 的 `onInput`（受控组件的值不会更新，测出来是假结果）。

## 6. 回归清单（改完必做，做完才算完工）

> 这是本项目的「验收铁律」。逐条执行并确认，不要"改完即报完成"。

- [ ] **① 编译门禁**：`cd web && npm run build`（含 `tsc --noEmit`）与 `cd server && npm run build` 均通过。
- [ ] **② 真打接口**：重启后端，**实际请求一次触发改动的接口**确认不报旧错——只看启动日志不算。
- [ ] **③ schema 变更**：`npx prisma migrate dev --name …` 生成并应用迁移，复查目标列/表已落地。
- [ ] **④ 前端构建**：涉及前端改动时确认 `vite build` 通过（`npm run build` 已含）。
- [ ] **⑤ 采购工作流改动**：同步改后端 `constants/procurementFlow.ts` 与前端 `constants/procurementWorkflow.ts`，
      并跑 `cd server && npm run test` 确认一致性锁通过。
- [ ] **⑥ 菜单改动**：改后端 `constants/menuTree.ts` 的 `MENU_TREE`（权威来源）；
      前端兜底 `Sider/menuConfig.ts` **逐项同序**同步（`routePermissionParity.spec.mts` 用 deepEqual 锁定）；
      icon 在 `Sider/utils/iconHelper.tsx` 的 `ICON_MAP` 注册；递增 `Sider/utils/storage.ts` 缓存键版本。
- [ ] **⑦ 导入改动**：确认「全成功或全失败」与 >1000 行异步路径仍成立；跑 `npm run test:int`
      （`import-two-phase.int.spec.ts` 会在真库上验证「零写入」与并发去重）。
- [ ] **⑦' 金额 / 状态流转改动**：跑 `cd server && npm run test:int`——纯函数单测证明不了闸门与状态机
      **是否真的接上了**（金额上限策略、合同↔任务状态联动都在集成套件里）。
- [ ] **⑧ 项目隔离**：新增业务查询/写入确认带上 `projectId`（或明确属于 dict/finance/supplier 例外）。
- [ ] **⑨ 响应式改动**：按 §5.2.1 做**容器级**验收（固定视口、只改容器宽度，断言形态翻转）——
      只切视口证明不了 Container Queries 生效；顺带跑三档视口回归确认没破版。

## 7. 编码约定

- **统一响应** `{ code, data, message, timestamp }`；异常走 `AllExceptionsFilter`，别在 controller 手写返回体。
- **权限**：controller 类级 `@UseGuards(JwtAuthGuard, PermissionsGuard)` + 方法级 `@RequirePermissions('x:view')`。
- **项目隔离**：controller 用 `@ProjectId()` 取，service 显式带入 `where`（见 [architecture.md §5](architecture.md)）。
- **写字段白名单**：service 用 `pickFields` 过滤未知字段；每个 `@Body()` 必须带 `// @body:` 声明
  （`pickFields=` / `normalize=` / `typed=` / `mapped=` / `render=` / `array=`），
  门禁 `node scripts/check-body-whitelist.mjs`（CI + `npm test` 双处守门，存量豁免已清零）。
- **健康检查**：`GET /api/health`（免登录，真打 `SELECT 1`；DB 不可用返回 503）。
  容器/监控应探这个而不是只探端口——只探端口的话「服务在、业务全 500」发现不了。
- **列表查询上限**：`node scripts/check-query-limits.mjs`（CI 一步）。只抓**项目级**无上限
  `findMany`，只认三种有界写法：① 顶层 `take`；② `where` 字面量里直接写父实体键的等值/简写/`in` 列表
  （`contractId`、`taskId`、`settlementId` … 见脚本里的 `PARENT_KEYS`；`projectId` 不算，
  `contractNo: { contains }` 这类模糊条件也不算）；③ 写 `// @no-limit: <理由>`。
  2026-11-28 收紧了判定：先剥注释再解析，父实体键只看 `where` 的顶层键、`take` 只看顶层参数，
  嵌套 `select/include` 里的 `take` 不再算数（旧实现因此放过 31 处项目级全量查询，已逐条补理由）；
  同时 `contractId: null` 这类 **IS NULL 筛选不算有界**（它恰恰是「全项目未挂单」的全量）。
  **写 `@no-limit` 的规矩**：会随项目体量涨的表（归档导出、AI 事实层、台账、逐合同重算）还要写
  「｜重看触发：<具体阈值>」，把「什么时候该回头改」也钉在注释里（现 53 条带触发条件）；
  角色/成员/模板版本/下拉主数据这类量级由设计上限决定的小表，只写「为什么必须全量」即可。
  **豁免表已清零**，新增查询不得再走豁免。纯「分组求和」一律走
  `aggregate`/`groupBy`（`common/utils/group-sum.ts` 收口了 `actualAmount ?? amount` 这类
  SQL 表达不了的求和口径），别再把整项目明细行取回内存 reduce。
- **静态门禁（ESLint）**：`server` / `web` 各有 `npm run lint`（CI 两个 job 各一步）。口径：
  **0 error / 0 warning**（`--max-warnings` 双方均为 **0**，预算已归零，新代码不得再引入 warning）。
  2026-11-22 两批清理：先清未用变量/导入（server 44→0、web 73→20），再逐个人工判断
  `react-hooks/exhaustive-deps` 的 20 条依赖数组（web 20→0），故现在没有「冻结存量」了。
  关掉的规则及理由写在各自的 `eslint.config.mjs` 里（`no-explicit-any` 存量约 1400 处、
  `no-require-imports` 因 pngjs 无类型声明；合同 Word 导出已迁 docxtemplater，不再 require html-to-docx）。
  `no-restricted-syntax` 里另有四条**本仓口径**（都是 error）：裸 `toLocaleString`（web）、
  `new Date(query.endDate)` 这类 UTC 解析（两端）、`reduce` 里手写 `Number(...)` 求和（server）、
  web 里 `new Date(x.xxxDate)`（纯日期字段）。
- **TypeScript 严格模式**：`server` 与 `web` 均为 `strict: true`（2026-11-21 打开）。
  新代码不得再靠 `any` 绕过 null 检查；确实没有类型的第三方包用 `require(...) as any` 并注明原因。
- **乐观锁**：更新时 `assertVersion(oldRow, data)`（不一致抛 409）。
- **字典**：下拉/标签/颜色走字典；业务表存字典项**编码字符串**，不新增数据库枚举。
- **采购阶段子模块**需同步改六处（schema+反引用 → 迁移 SQL → service → controller → 前端 api/变量 → utils/页面），
  硬约定见 [../CLAUDE.md](../CLAUDE.md) §4（改动前必看的高危约定），变量体系（三套）与约定见
  [../.claude/rules/procurement-and-tender.md](../.claude/rules/procurement-and-tender.md)「三套变量体系」。
- 前端样式遵循 [../DESIGN.md](../DESIGN.md)；组件接口见 [component-api.md](component-api.md)。

## 8. 构建与部署

```bash
# 本地构建单容器镜像（仓库根执行）
docker build -f deploy/single/Dockerfile.single -t cms-single:local .

# 生产（拉最新镜像）：先 cp .env.example .env 并填好（POSTGRES_PASSWORD / JWT_SECRET / PGDATA_DIR / DATA_DIR）
docker compose up -d

# NAS 一键部署/更新
bash scripts/nas-deploy.sh
```

- 单容器镜像 `ghcr.io/stromboid/cms-single` 由 CI 构建：push `main` / tag `v*` 触发，
  **仅 linux/amd64**，输出 `latest` 与 `sha-<sha>` 两种 tag。
- 镜像内 `nginx.conf` 托管前端并把 `/api` 反代到同容器后端；`start.sh` 用 bash `wait -n`
  实现「任一进程退出即整体退出」由重启策略自愈。
- 详见 [../README.md](../README.md) 与部署文件 [deploy/single/](../deploy/single/)。

## 9. 工具与本机操作要点（AI 助手/自动化脚本必看）

> 这一节是**干活时的操作坑**，不是项目规则（项目规则见 [../CLAUDE.md](../CLAUDE.md)）。
> 每条都是本机（Windows + Git Bash）实测踩过的。

- **判成败看退出码，不要 grep 输出**：`nest build` 的输出带 ANSI 颜色码，`grep "error TS"` 会漏判
  （见 §6 ①）；另外 **`cmd | head` 的 `$?` 是 `head` 的**，要判成败就别接管道——直连命令，
  或 `> "$LOG" 2>&1` 落文件后再 grep。
- **临时文件不要用 `/tmp`**：Git Bash 会把 `/tmp/x` 解析成 `C:\tmp\x`，重定向常报 `Permission denied`。
  一律用 `C:/Users/<用户>/AppData/Local/Temp/...`。
- **Git Bash 会把 `/` 开头的参数当路径改写**：`node shot.mjs /dashboard out.png` 里的 `/dashboard`
  会变成 `C:/Program Files/Git/dashboard`（导航到非法 URL，页面停在登录页，**症状极像"登录态没注入成功"**）。
  传路由/Unix 绝对路径参数时加 `MSYS_NO_PATHCONV=1`，或把值写进脚本而不要走命令行。
- **改代码用编辑器/Edit 工具，别用 `sed`/`python -c`/`node -e`/heredoc 拼字符串**：heredoc 会吞反斜杠
  （`\b` 曾写成退格符 0x08，导致正则静默失效、断言恒真）；确要用脚本改，改完必须 `cat -A` 或重跑测试复核。
  ⚠️ **含中文（尤其全角标点 `（）「」`）的批量替换只能用 Edit 工具**——经 shell 传参时这些字符会被改写：
  2026-10-16 实测 `node -e` 收到的字符串里全角括号变了样，`split/join` 因此**命中错位**，
  把一批文件里所有 `（` 替换成了别的字（连"压缩多余空格"的正则也把行首 2 空格缩进一起压掉，
  12 个文件被整体改写）。恢复正常的方式是 `git show HEAD:<路径> > <路径>`（比 `git checkout --` 更不容易被权限拦），
  然后用 Edit 重做。
- **推送只走 SSH**：`git push git@github.com:Stromboid/Contract-Management.git main`
  （本机 HTTPS 的 POST 被阻断）。推完 `git status` 可能仍显示 `ahead 1`，需用同址
  `git fetch git@github.com:Stromboid/Contract-Management.git main:refs/remotes/origin/main` 复核远端。
- **Prisma 命令的非交互姿势**：`prisma migrate dev` 在非交互 shell 直接拒绝。改完 schema 生成迁移用
  ``bash
  npx prisma migrate diff --from-migrations prisma/migrations \
    --to-schema-datamodel prisma/schema.prisma \
    --shadow-database-url "postgresql://cms:***@localhost:15432/cms_shadow?schema=public" \
    --script > prisma/migrations/<时间戳>_<名字>/migration.sql
  ``
  再 `npm run prisma:deploy`。⚠️ **影子库会被这条命令重置**——绝不能指向 `cms_int` 或任何真库
  （迁移历史会被清掉，随后 `migrate deploy` 报 P3005）。
- **本机 `server/.env` 可有可无**（已 gitignore）：只用 dev 容器时不建也能跑；要**宿主机直跑后端**
  （`PORT=3100 node dist/src/main.js`）才需要，且连接串指向 compose 映射出来的 `15432`
  （主库 `cms`、集成测试库 `cms_int`、影子库 `cms_shadow`）。直跑两个坑：① 宿主机 3000 被 dev 容器占着，
  换 `PORT=3100`；② `JwtModule` 已改 `registerAsync + ConfigService`——装饰器顶层读 `process.env` 时
  `.env` 还没加载，会造成「登录成功但所有接口 1401」。
- **AI 助手联调**：模型网关若只有 IPv6（如 `workbuddy.735876214.xyz`），宿主机能连、**Docker 容器没有
  IPv6 出口**（`ENETUNREACH`），所以 AI 联调要宿主机直跑后端，再把前端容器反代指过去：
  `VITE_PROXY_TARGET=http://host.docker.internal:3100 docker compose -f docker-compose.dev.yml up -d web`
  （dev compose 已把该变量做成可覆盖，默认仍是 `http://server:3000`）。这类网关的 API Key
  **大小写敏感**，遇到 401 `invalid_api_key` 先核对原样大小写。
- **改后端要重启 dev 容器**：`docker compose -f docker-compose.dev.yml restart server`
  （`nest start --watch` 不感知宿主机新增/修改的文件，见 §6 ③）。
- **容器里的 `<defunct>` 僵尸进程（2026-10 已根治，别把 `init: true` 删了）**：dev compose 的
  postgres / server / web 三个服务都开了 `init: true`，由 tini 当 PID1 负责回收孤儿进程。
  - **症状**：调试久了容器里 `<defunct>` 越来越多；`kill -9` 它们毫无反应（Z 状态不占 CPU/内存，
    只占 PID 表槽位，要等父进程 `wait()` 才消失），只有重建容器才清得掉——「删不掉」不是权限问题，
    是僵尸进程的定义。
  - **自检**：`sh scripts/dev-zombie-check.sh`（逐个容器扫 `/proc/*/stat` 数 Z，退出码 1 = 有僵尸；
    容器基础镜像通常没有 `ps`，脚本因此不用 `ps`）。
  - **清理**：`sh scripts/dev-zombie-check.sh --fix`，或
    `docker compose -f docker-compose.dev.yml up -d --force-recreate`（数据在命名卷里，不会丢）。
  - **为什么需要 init**：没有它 PID1 就是应用自身（`npm` / `npx` / `nest`，都是 node 进程），
    node 只回收自己 fork 的孩子，不回收「过继」来的孤儿；调试期间的短命进程
    （watch 热重启的旧实例、prisma schema-engine、IDE attach 残留、`docker exec` 里的临时命令）
    生父先退出后就被挂到 PID1 名下，退出即定格成 Z。生产 compose 与 NAS compose 早就用 `init: true`
    兜住了，只有 dev compose 漏了——这就是「只有调试时才出问题」的由来。
  - 同理：给 dev 服务加 healthcheck / 探针时也要确认 `init: true` 还在，否则探针命令会成为僵尸来源。
- **改前端要真渲染核验**：手法见 §5.2（Edge headless + CDP）。两条实践细节：
  ① 先访问 `/login` 再注入 `cms_token` 再跳目标路由（直接冷启动到受保护路由会被 `RequireAuth` 弹回登录页）；
  ② 断言"控制台无报错"时要先**过滤 `chrome-extension://` 噪音**（headless 的 Edge 里挂了扩展，
  会持续抛 `siteHostMap` 异常，否则全站每一步都"失败"）。

## 10. 并行开发与模块级验收（多任务同时改代码）

> 完整约定见 [.claude/rules/parallel-development.md](../.claude/rules/parallel-development.md)。
> 起因：多个模块审查对话共用一个工作区时，B 的全局验收会被 A 的未提交改动弄红
> （真实记录：某会话 `test:int` 42 个失败全部来自另一处未提交的 `settlement.service.ts`），
> 且提交了引用未跟踪文件的代码会让 HEAD 不自洽。

### 10.1 每任务一棵 worktree

```powershell
docker compose -f docker-compose.dev.yml up -d postgres   # 只起共享数据库
node scripts/new-task-worktree.mjs <slug> --port 3111      # 建树/建库/写 env/装依赖
cd .worktrees/<slug>; node scripts/verify-module.mjs       # 模块级验收
node scripts/remove-task-worktree.mjs <slug> [--yes]       # 清理（先解 junction）
```

- 树在 `<主仓>/.worktrees/<slug>`，分支 `<type>/<slug>`，从 `origin/main` 切出；`.worktrees/` 已 gitignore。
- 三只库按 slug 分开：`cms_wt_*` / `cms_int_wt_*` / `cms_shadow_wt_*`。
  `verify-module` 有守卫：`DATABASE_URL` 不是 `*_wt_*` 库直接 exit 2。
- 端口：后端 `31xx`、前端 `51xx`（脚本默认 `--port` 与 `--port+2000`）。

### 10.2 worktree 的跑法（宿主机，不走容器）

dev 容器挂的是**主树**的 `./server` / `./web`，服务不了 worktree：

```powershell
cd .worktrees/<slug>/server; $env:PORT=3111; npm run start:dev
cd .worktrees/<slug>/web;    $env:VITE_PROXY_TARGET="http://localhost:3111"; npm run dev -- --port 5111
```

宿主机 watch 能感知文件变更，**不需要** §9 的 `restart server`（旧 dist 坑只属于容器命名卷）。

### 10.3 `verify-module` 覆盖什么

| 改动 | 执行 |
|---|---|
| 总是 | `check-import-integrity`（已入库文件）+ `check-module-boundaries`（跨模块只走公开入口、无环） |
| `web/**` | 全量 `npm run build`；`--fast` 且改动全在 `web/src/pages/` → 子集 tsc |
| `server/**` | `nest build` + **全量** `npm test` |
| schema/迁移 | `migrate diff --exit-code`（本树影子库） |
| 金额/状态/导入 | `migrate deploy` + 选中的 int spec（`--test-concurrency=2`） |

**边界**：`nest build` / `tsc` 是整程序编译，无法只编一个模块；verify 收窄的是**测试与数据库范围**，
不是类型检查范围。真实渲染与 E2E 仍按 §5.2。

### 10.4 提交自洽（提交前必跑）

```powershell
node scripts/check-import-integrity.mjs
```

`tsc` / `vite` 会把**未跟踪文件**一起编进依赖图，所以"工作树 build 绿"证明不了"提交是完整的"。
检查器只认 `git ls-files` 的已入库文件，目标缺失或未入库即报错（CI 的 `server` job 也会跑）。

### 10.5 分支与合并

- 任务在分支上完成 → 推分支 + PR；`main` 只经合并进入（并行时直推 main 会 race）。
- 推送只走 SSH，见 §9。
- 已知冲突热点：`CLAUDE.md` §2/§4 与 `docs/development.md` §5/§5.1 的**全局计数行**
  （`docStats.spec.mts` 锁定）。合并前先 rebase，解决原则 = 合并后计数等于实际文件数。

### 10.6 禁用项

- **禁止在 worktree 里 `git clean -xdf`**：会穿透 junction 删主树 `node_modules`。
- **不要用 `git stash` 在多会话间搬改动**：stash 栈共享，可能抽走/弹出别人的内容。
- 集成测试**禁止"全库计数"断言**，一律按自己的 `projectId` 或唯一前缀计数。

### 10.7 模块边界（跨模块只走公开入口）

`scripts/check-module-boundaries.mjs`（秒级）锁定：

- 模块之间只能 `from '../<module>'`，即 `<module>/index.ts` 公开入口；
  直接引 `.module` / `.service` / 内部工具文件 = 越界（`auth` 守卫按基础设施白名单例外）；
- 模块级依赖图不允许出现环（Tarjan SCC，当前 0）；
- `archive` / `ai` 是刻意的聚合器，fan-out 大会被标注，但仍须走公开入口。

`scripts/check-tx-boundaries.mjs`（秒级）锁定**事务边界**：`$transaction` 回调体内不得调用跨域 service、
不得做外部 IO（HTTP / 文件），超时放宽需写明理由。两处"锁 + 写入"必须同事务的位置登记在
[.claude/rules/backend-conventions.md](../.claude/rules/backend-conventions.md) 的「不可拆事务清单」。

新增跨模块符号时，**同时**加进该模块 `index.ts`。完整约定见
[.claude/rules/module-boundaries.md](../.claude/rules/module-boundaries.md)。

**跨域读取层**：`server/src/query/` 是唯一允许散写跨域只读查询的地方。`archive` 的 11 个域读取已收敛到
`query/archive-queries.ts`，`modules/archive/**` 不得再出现 `prisma.<模型>`；工作台同口径，全部读取收敛在
`query/dashboard-queries.ts`（`modules/dashboard/**` 同样不得出现 `prisma.<模型>`）；
合同台账的跨域读取收敛在 `query/ledger-queries.ts`（台账拥有 `SettlementLedger`，自身表读写留在 service，故此条无检查器锁）；AI 的窗口事实
（合同链 / 结算 / 付款 / 发票 / 项目范围 / 日报与采购计数）统一走 `query/ai-fact-queries.ts`，
`field-resolver` / `report` / `dataset-collector` / `scm` 已接入；AI 只读子域（`analytics` / `anomaly` /
`analysis`）不得依赖业务模块，`ai/register.service.ts` 的写路径是刻意例外；
只读子域**允许**写明细查询（数据集逐行取数），但**不得内联口径片段**（
`statusCode: { not: 'DRAFT' }` / `notIn: ['FAILED','REFUNDED']` / `in: ['CANCELLED','RED']`），
必须 import `notDraft` / `paidPaymentWhere()` / `countedInvoiceWhere()`。
两类规则都由 `check-module-boundaries` 锁定。



