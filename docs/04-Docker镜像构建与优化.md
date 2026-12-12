# 04 · Docker 镜像构建与优化

> 记录单容器镜像的构建流程、关键踩坑与取舍。运维/部署步骤见 [../README.md](../README.md)，
> 开发命令见 [development.md](development.md)。
>
> 涉及文件：[deploy/single/Dockerfile.single](../deploy/single/Dockerfile.single) ·
> [deploy/single/nginx.conf](../deploy/single/nginx.conf) ·
> [deploy/single/start.sh](../deploy/single/start.sh) ·
> [docker-compose.yml](../docker-compose.yml) · [.github/workflows/build.yml](../.github/workflows/build.yml)

## 1. 为什么是「单容器」

部署平台对容器数量有限制，或多容器长时间运行后易被按配额逐个回收/终止。
因此把**前端静态托管（nginx）+ 后端（NestJS）+ /api 反代**合并进**一个**镜像：
对外只暴露一个端口，nginx 把 `/api` 反代到同容器 `127.0.0.1:3000`。

但 **PostgreSQL 仍是独立服务**（`docker-compose.yml` 的 `postgres` 服务 + bind mount 到 NAS 数据目录），
不放进应用镜像——数据库需要独立持久化与生命周期。

```
docker-compose.yml
├── postgres:16-alpine     卷 = NAS 路径（如 /volume1/docker/cms/pgdata），healthcheck pg_isready
├── redis:7-alpine         （可选，2026-11-24 引入；设 REDIS_URL 启用，否则后端降级进程内实现）
└── cms (ghcr.io/735876214/cms-single)
      node:20-slim 内：nginx :8080（静态 + /api 反代） + Node :3000
      对外 9080 → 8080；上传落 NAS 路径（如 /volume1/docker/cms/data）
```

## 2. Dockerfile 五个阶段

基础镜像统一 `node:20-slim`。**镜像与本地开发统一用 npm**（`npm ci --legacy-peer-deps`，锁文件已入库）。

| 阶段 | 做什么 | 关键点 |
|---|---|---|
| `backend-deps` | COPY `server/package.json` → `npm ci --legacy-peer-deps` | 只带 package.json，依赖层可缓存 |
| `backend-build` | COPY `server/` → `prisma generate` + `nest build` | 产出 `dist/` |
| `backend-proddeps` | 装 openssl → 生产依赖 + Prisma CLI + generate + **同层瘦身** | 见 §3.1、§3.2、§9 |
| `frontend-build` | COPY `packages/calc/package.json` → `npm ci` → COPY `packages/calc` + `web/` → `vite build` | 产出 `web/dist`；共享计算引擎 `@cms/calc` 是 web 的 `file:` 依赖，见 §2.2 |
| `runtime` | 装 openssl/nginx/tzdata/中文字体 → 清 node 工具链 → 合并上述产物 | 见 §2.1、§9 |

### 2.1 runtime 合并了哪些产物

```
从 backend-proddeps → /app/server/node_modules   （只拷生产依赖 + 已瘦身，不拷 build 阶段的完整 node_modules）
从 backend-build    → /app/server/dist、package.json、prisma/
从 frontend-build   → /usr/share/nginx/html
deploy/single/nginx.conf → /etc/nginx/conf.d/default.conf
deploy/single/start.sh   → /usr/local/bin/start.sh
```

- `apt-get install openssl ca-certificates nginx tzdata fonts-wqy-zenhei fonts-wqy-microhei`（带 `-o Acquire::Retries=5`）。
  `openssl` 供 Prisma 查询引擎；`nginx` 托管前端与反代；`tzdata` 让 `TZ=Asia/Shanghai` 生效；
  字体供 PDF 内嵌中文。
- runtime 层清理 `apt` 缓存、`/usr/share/doc`、`/usr/share/man`、`locale`、`/var/cache/apt`
  —— ⚠️ **镜像体积 = 各层之和**，`RUN rm -rf` 必须与产生文件的操作**放在同一层**（这里 apt 安装与清理同一 `RUN`），
  否则只是在运行层"看不见"，体积不变。
- `EXPOSE 8080`；`HEALTHCHECK` 用 `node -e "require('net').connect(8080,...)"` 探测对外端口
  （`node:20-slim` **不带 wget**，不能用 wget 探针）。

### 2.2 前后端共享计算引擎 `@cms/calc`（`packages/calc`）

2026-11-23（架构解耦 P3）：原先前端靠**相对路径**直接 import 后端的计算原语
（`../../../server/src/common/calc/money.ts`），因此镜像里必须在**同一相对位置**补一份
`COPY server/src/common/calc /app/server/src/common/calc`，否则 `tsc` 阶段 TS2307；
dev compose 也要把 `./server:/server:ro` 挂进 web 容器、vite 还要 `fs.allow` 放行 web 目录之外。
三处 hack 的根因是"web 伸手进 server 的源码目录"。

现在这三处 hack 全部删除，改为一个**真包**：

| 事项 | 做法 |
|---|---|
| 包位置 | `packages/calc`（`name: @cms/calc`），源码 `packages/calc/src/*.ts` |
| 依赖声明 | `server/package.json` 与 `web/package.json` 各一行 `"@cms/calc": "file:../packages/calc"`（**不用** npm workspaces 提升：CI 是三个 job 各自 `npm ci`，compose 还按目录挂载） |
| 产物 | 包根 `*.js`（CJS）+ `*.d.ts`，**随仓库提交**；`node packages/calc/build.mjs` 生成，`server/web` 的 `prebuild`/`pretest` 会在产物过期时自动重编 |
| 镜像 | 各阶段 `COPY packages/calc/package.json` 后再 `npm ci`（`file:` 依赖解析需要）；runtime 额外 `COPY packages/calc`，因为 `node_modules/@cms/calc` 是指向它的软链 |
| vite | 删掉 `server.fs.allow`；新增 `resolve.preserveSymlinks: true`——否则软链被解析成真实路径，rollup 会把 CJS 产物当源码、不走 commonjs 互操作，报 `"calcPriceWithTax" is not exported` |

为什么产物要入库而不是每次现编：消费方有 4 种（server 的 `tsc`、ts-node 跑 `test:int`、Node 原生加载
`.mts` spec、vite/rollup），入口脚本 10+ 个，靠 `pre` 钩子覆盖不全；入库后任何入口都能直接用，
一致性由 CI 的**产物新鲜度检查**兜底（`node packages/calc/build.mjs --force` 后 `git diff --exit-code packages/calc`）。

为什么包要**扁平产物**（`money.js`/`money.d.ts` 在包根，而不是 `dist/` 下）：server 的 tsc 是 node10 解析，
不读 `exports` 字段，只有把 `<name>.d.ts` 放在包根，`@cms/calc/money` 才能同时被 tsc、ts-node、Node ESM、vite 解析到。

## 3. 关键踩坑

### 3.1 prisma CLI 运行时可用（现行：已归入 dependencies）

`start.sh` 需要 `prisma` CLI 执行 `migrate deploy`。**现行做法（2026-11 起）**：`prisma` 已放入
`server/package.json` 的 **`dependencies`**，Dockerfile 用 `npm ci --omit=dev --legacy-peer-deps` 即可，
CLI 随生产依赖装好、无需任何 hack。

> 【历史踩坑，保留备查】早期 `prisma` 在 `devDependencies`，`--omit=dev` 后 CLI 缺失。当时试过：
> - ❌ `npm install --no-save --omit=dev prisma@...` **无效**：npm 认为 spec 已被满足，不生成 `node_modules/.bin/prisma`（退出码 127）。
> - ✅ 曾经的 hack：用 `node -e` 把 `prisma` 临时挪进 `dependencies` 再 `npm install --omit=dev`。
> - 归入 `dependencies` 后该 hack **已删除**。⚠️ 仍**不能加 `--ignore-scripts`**：否则 prisma 的 `postinstall` 不下载 schema-engine，`migrate deploy` 会崩。

### 3.2 generate 必须显式带上 schema

`backend-proddeps` 只 COPY 过 `package.json`，做 `prisma generate` 前**必须显式 `COPY server/prisma ./prisma`**。
此前靠 Docker 层缓存"侥幸"通过，一旦 `package.json` 变化导致缓存失效，就报
`Could not find Prisma Schema`。

### 3.3 Prisma 引擎的 OpenSSL 目标必须与运行镜像一致（2026-12 修复）

**症状**：镜像能启动，但所有数据库查询在运行期报
`Prisma Client could not locate the Query Engine for runtime "debian-openssl-3.0.x"`。

**根因**：`node:20-slim` **不带 libssl/openssl**。`prisma generate`（在 `backend-proddeps` 阶段执行）探不到
OpenSSL 版本时，Prisma **回退到默认的 `debian-openssl-1.1.x`** 去生成引擎；而 `runtime` 阶段 `apt` 装了
**openssl 3.0**（Debian bookworm，`libssl.so.3`）→ 引擎与运行时目标不匹配。

**修复**：
1. `server/prisma/schema.prisma` 的 `generator client` 显式声明 `binaryTargets = ["native", "debian-openssl-3.0.x"]`
   （否则只有 `native`，构建机上 native 会被误判为 1.1.x）。
2. `backend-proddeps` 阶段在 `npm ci` 前先 `apt-get install openssl`，让 native 也解析为 3.0.x。

> CI（ubuntu-24.04，自带 openssl 3.0）跑测试时不会暴露此问题——只有 Docker 构建（slim 无 openssl）才踩到，
> 因此 CI 绿 ≠ 镜像能用。**本轮 docker 实测**（真 Postgres + `GET /api/health` 的 `SELECT 1` 返回 `db:up`、
> 真实登录 201 拿到 token）确认修复后镜像数据库链路正常。

### 3.4 start.sh 必须用 bash

`node:20-slim` 的 `/bin/sh` 指向 **dash**，不支持 `wait -n`。若用 `#!/bin/sh`，脚本启动即报
`Illegal option -n` 退出，容器起不来。故 shebang 用 `#!/usr/bin/env bash`。

此外：`wait -n "$NODE_PID" "$NGINX_PID" || STATUS=$?` 必须写成 `|| STATUS=$?`
——`set -e` 下裸 `wait` 返回非 0 会直接终止脚本，导致 `stop_all` 收不到尾、子进程留在半死状态。

### 3.5 apt 镜像源偶发失败

镜像源偶发 502 / 连接超时（走代理时更常见）会让构建随机失败，故 apt 命令统一带
`-o Acquire::Retries=5`。

## 4. nginx.conf 要点

| 配置 | 值 | 原因 |
|---|---|---|
| `listen` | `8080` | 与应用容器对外端口一致 |
| `client_max_body_size` | `50m` | 合同 Word / 附件上传，防 413 |
| `gzip` | on，`comp_level 5`，`min_length 1024` | antd + echarts 产物体积大，压缩后首屏传输约降至 1/3 |
| `location ^~ /assets/` | `expires 1y` + `immutable` | 带 hash 的构建产物长期强缓存 |
| `location = /index.html` | `no-cache, must-revalidate` | 防发版后浏览器仍用旧 index 引用已删除的旧 chunk |
| `location /api/` | `proxy_pass http://127.0.0.1:3000/api/` | 反代到**同容器**后端；带 Host / X-Real-IP / X-Forwarded-For / X-Forwarded-Proto |
| API 超时 | connect 10s / send 300s / read 300s | 合同、报表导出（exceljs、docxtemplater）耗时较长，防 504 |
| `location /` | `try_files $uri $uri/ /index.html` | SPA 路由回退，刷新子路由不 404 |

## 5. start.sh 启动流程

```
[若 .prisma/client/index.js 缺失才 prisma generate]   # 安全网，正常镜像不触发（见 §9）
prisma migrate deploy                                 # 空库则应用折叠基线一次建全表
mkdir -p "${UPLOAD_DIR:-/data/uploads}"
node dist/src/main &          → NODE_PID              # 后端
nginx -g 'daemon off;' &      → NGINX_PID             # 前端（作为容器存活锚点）
trap 'stop_all; exit 143' INT TERM                    # 143 = 128+SIGTERM，不被 restart 视为异常崩溃
wait -n ...  →  任一进程退出即整体退出                # 交由 restart 策略自愈
```

## 6. CI 构建与发布

[.github/workflows/build.yml](../.github/workflows/build.yml)：

- **触发**：push `main`、push tag `v*`、PR 到 `main`（仅验证可构建，不推送）、`workflow_dispatch`。
- **镜像 tag**：`latest`（main / v*）、`sha-<sha>`、semver（v* tag）；PR 用 `ref` tag。
- **平台**：**仅 `linux/amd64`**（NAS 主流 x86_64；arm64 需 QEMU，会慢数倍）。
- **加速**：buildx + GHA 层缓存（`cache-from/to: type=gha, scope=cms-single, mode=max`）；
  `provenance: false`、`sbom: false`（避免 SLSA 证明附加 unknown 平台导致旧版 Docker 报 no matching manifest）。
- **推送目标**：`ghcr.io/<owner 小写>/cms-single`。

## 7. 本地构建

```bash
# 只构建镜像
docker build -f deploy/single/Dockerfile.single -t cms-single:local .

# 构建并启动（compose 已内置 build: 段）
docker compose up -d --build
```

## 8. 现状与取舍（可复核）

- **基础镜像用 `node:20-slim`（Debian）而非 alpine**：Prisma 依赖 glibc/openssl，
  Debian 系兼容性更稳；镜像体积的代价换取了运行期确定性。
- **前端用 nginx 托管，而非 Node 静态服务**：nginx 处理静态资源、缓存头与 gzip 更成熟，
  也是单容器方案的既定选择（前端与后端同容器，nginx 作存活锚点）。
- **镜像内构建统一用 npm**：`--legacy-peer-deps` 在容器内更稳定，避免把带符号链接的
  `node_modules` 结构问题带入镜像。**2026-10 起本地开发也统一为 npm**（锁文件入库，
  镜像与 CI 同为 `npm ci --legacy-peer-deps`）；pnpm 在镜像内曾评估并放弃（符号链接跨阶段 COPY 易踩坑）。
- **未采用 distroless**：需要 nginx、prisma CLI、shell（`start.sh`）与运行期迁移，
  distroless 无 shell 无法承载该启动流程。

## 9. 体积优化（2026-12，docker 实测）

目标：在**不改变运行时行为**的前提下压小镜像。核心原则：**运行时镜像只看 `runtime` 阶段的层**，
多阶段构建的前几个 stage 不进最终镜像；且「删除必须与产生文件的操作同层」（镜像体积 = 各层之和）。

### 9.1 实测结果（同时构建「原始 Dockerfile」与「优化 Dockerfile」对比）

| 镜像 | 大小 | 说明 |
|---|---|---|
| `cms-single:baseline`（原始 Dockerfile + 原始 schema） | **741MB** | 且**运行期 DB 查询会崩**（见 §3.3，引擎目标 1.1.x ≠ 运行 3.0.x） |
| `cms-single:opt4`（优化后，含 §3.3 修复） | **717MB** | 数据库链路实测正常 |

**净减少 ≈ 24MB**，且顺带修好了一个会导致「镜像启动正常、查询全 500」的**既有缺陷**（§3.3）。

体积差异集中在 `COPY node_modules` 这一层：**285MB → 268MB（−17MB）**（`du` 实测 272M → 256M）。
其余层（base、apt 51.5MB、dist、web）两版一致。

### 9.2 真正有效、且**实测**减小的项

| 优化 | 做法 | 实测收益 | 依据 |
|---|---|---|---|
| **删 `@prisma/engines` 内重复的 query/libquery 引擎** | `backend-proddeps` 同层 `find @prisma/engines -name 'query_engine-*' -o -name 'libquery_engine-*' -delete`（只留 `schema-engine-*`） | **~16–17MB**（`@prisma` 44M→28M） | 运行期查库读的是 `.prisma/client/libquery_engine-*.so.node`；CLI `migrate deploy` 只用 schema-engine。删后实测 `GET /api/health` 仍 `db:up` |
| apt 层清理 | 同层加 `rm -rf .../locale/* /var/cache/apt/*` | 数 MB | 与 apt 安装同层，真实减小 |

### 9.3 我原先以为能省、但**实测不减小**的项（重要纠正）

> ⚠️ **删除 base 镜像自带的文件不减小镜像体积**：`node:20-slim` 自带的 `npm`/`yarn`/`corepack`、
> `/opt/yarn-v*`、`/usr/local/include/node` 都在 **base 层**；在后面的 `runtime` 层 `rm` 只是加一个
> whiteout 标记把文件「藏起来」，**底层字节仍在，镜像总大小不变**。实测 `opt3` 与 `opt4`（多删了 `/opt/yarn`）
> 都是 **717MB**，证明该删除未减小体积。

因此下列改动**保留**（它们让运行层更干净、攻击面更小，但**不承诺减小镜像体积**）：
- `runtime` 层删除 npm/yarn/corepack/npx/include。实测镜像大小无变化；`node` 本体保留（`start.sh` 走 node 跑 prisma）。
- 删 `.prisma/client/{edge,wasm}.js`、`index-browser.js`、`deno/`：属 MB 级以下，收益小。

### 9.4 package.json 的 `typescript` 调整（保留，但实测对本镜像无影响）

`server/package.json` 把 `typescript` 从 `dependencies` 移到只留 `devDependencies`（`package-lock.json` 同步）。
**实测**：baseline 的 `--omit=dev` 生产依赖里本就没有 `typescript`（npm 未把它作为顶层生产依赖装入），
所以该项在本单容器镜像里**省不了体积**；保留它是为了语义正确（`dist` 已是编译后 JS，运行期不需要 tsc）。

### 9.5 未做的取舍（有意保留）

- **不删 `prisma` CLI**：`start.sh` 需 `prisma migrate deploy`；换瘦启动器会显著增加启动脆弱性。
  （已删其 `@prisma/engines` 里运行期无用的 query 引擎，见 9.2。）
- **不换 alpine / distroless**：Prisma 依赖 glibc/openssl；distroless 无 shell 承载 `start.sh`（见 §8）。
- **启动时不再无条件 `prisma generate`**：改「仅当 client 缺失才生成」的安全网，避免每次启动重写可写层、依赖网络。

> 复核方式（本轮已做）：
> ```bash
> docker build -f deploy/single/Dockerfile.single -t cms-single:local .
> docker images cms-single           # 对比 baseline
> # 起真 Postgres + cms 容器，验证 prune 后引擎仍可查库：
> #   prisma migrate deploy 成功 + GET /api/health 返回 {"db":"up"} + /api/auth/login 201
> ```
