# 企业合同管理系统（CMS）

> **运行时已全面切换为纯 Rust（v1.4.0，ADR-026）**
>
> - **后端服务**：纯 Rust `cms-server`（`rust/cms-server`），云端直连 PostgreSQL（Prisma 迁移与 Seed 已内嵌于 `cms-storage`，由 `cms-admin migrate/seed` 执行）、本地独立模式使用 SQLite；前端 React 静态资源由 Rust 直接托管（`CMS_WEB_DIST_DIR` 磁盘优先或 `rust-embed` 内嵌）。
> - **运维与迁移 CLI**：`cms-admin`（`rust/cms-admin`），提供 `migrate`、`seed`、`init-storage`、`backup`、`restore`、`verify-attachments`、`healthcheck`、`gen-cert` 等子命令。
> - **MCP 服务端**：纯 Rust `cms-mcp`（`rust/cms-mcp`），支持 `stdio` 与 `--http`（Streamable HTTP）。
> - **前端**：`web/` 保持 React + antd（`npm run build` 产出 `web/dist`）。
> - **桌面安装包**：仅通过 GitHub Actions 编译（`.github/workflows/desktop-installer.yml`）。
> - **历史参照**：原 NestJS `server/` 与 TS `mcp/` 已归档至 `reference/server/` 与 `reference/mcp-ts/` 供只读对照（不再参与构建与 CI）。下文中的旧 NestJS 本地开发说明仅作历史参考，现行开发请直接运行 `cargo test --manifest-path rust/Cargo.toml --workspace` 或启动 `cms-server`。


React 18 + TypeScript + Vite + Ant Design 5 + Zustand 前端，NestJS + Prisma + **PostgreSQL 16（唯一数据库）** 后端，JWT + RBAC 鉴权。

## 目录结构

```text
cms/
├── rust/                     # 现行纯 Rust 后端工作区（cms-server / cms-storage / cms-admin / cms-mcp 等）
├── deploy/single/            # 纯 Rust 单容器镜像 Dockerfile 与 entrypoint.sh（先 migrate + seed 再启动）
├── reference/server/         # 已归档的原 NestJS 源码（只读参照，含历史 schema.prisma）
├── reference/mcp-ts/         # 已归档的原 TS MCP 源码（只读参照）
├── docs/
└── web/                      # React 前端
    └── src/...
```

## 快速开始

> **依赖管理统一使用 `npm`**（锁文件 `server/package-lock.json`、`web/package-lock.json` 已入库）。
> 2026-10 起从 pnpm 收敛为 npm：镜像（`deploy/single/Dockerfile.single`）与 CI 一直用 npm 安装，
> 而当时**没有提交 npm 锁文件**（旧 `.gitignore` 反而排除了它）→ 构建不可复现；且 `pnpm-lock.yaml`
> 已过期（`package.json` 09-17 改过、锁文件停在 09-14）。pnpm 在镜像内曾评估并放弃
> （符号链接跨构建阶段 COPY 易踩坑），故统一到 npm 一侧。
> 安装命令统一带 `--legacy-peer-deps`（与镜像/CI 完全一致）：`npm ci --legacy-peer-deps`。

```bash
# 1. 方式 A · 容器化一键调试（推荐：前后端源码挂载 + 热重载 + PostgreSQL）
docker compose -f docker-compose.dev.yml up
#    前端 http://localhost:5173（vite HMR），后端 API http://localhost:3000/api，
#    PostgreSQL 映射到本机 15432，上传文件落在 ./data-dev；首次启动会安装依赖（约几分钟）。

# 1. 方式 B · 宿主机直跑（习惯 IDE 调试时用）
docker compose -f docker-compose.dev.yml up -d postgres   # PostgreSQL → 本机 15432

# 2. 后端（NestJS）
cd server
cp .env.example .env                    # 把 DATABASE_URL 的端口改成 15432
npm ci --legacy-peer-deps               # 按锁文件安装依赖（可复现）
npx prisma migrate deploy               # 空库一次建全表（含折叠基线 20260901000000_init）
npm run seed                            # 初始化字典 / 角色 / 演示数据
npm run start:dev                       # http://localhost:3000/api

# 3. 前端（React）
cd ../web
npm ci --legacy-peer-deps
npm run dev                             # http://localhost:5173（/api 反代到 localhost:3000）
```

> 改了 `server/prisma/schema.prisma` 之后，用 `npx prisma migrate dev --name xxx` 生成迁移文件。
> **不要用 `prisma db push`**：它会让本机库脱离迁移历史，缺失的迁移只在别人或生产上暴露。

> 注意：`node_modules/`、`*.db`、`uploads/`、`.env` 等均已在 `.gitignore` 中忽略，请勿提交。

默认账号：`admin`（超级管理员，拥有全部项目权限）；另有 `manager`、`staff` 演示账号。首次启动自动创建，登录后请立即修改密码。

## 目录结构说明

```
server/src/
├── common/            通用层：统一响应、异常过滤、装饰器、Excel、日志、系统参数
├── prisma/            全局 PrismaClient
└── modules/
    ├── auth/          JWT 登录、RBAC 权限守卫
    ├── dict/          字典类型/字典项、缓存、引用校验、导入导出
    ├── project/       项目管理与项目成员
    ├── supplier/      供应商库（合同创建自动带出）
    ├── contract/      合同 CRUD、编号查重、签章、变更留痕
    ├── template/      模板库、版本、条款库、生成向导
    ├── daily-report/  日报（物资种类按材料类别联动）
    ├── contract-item/ 合同清单
    ├── settlement/    结算单 + 结算台账
    ├── payment/       付款台账（只登记已完成付款）+ 逾期利息
    ├── invoice/       收票登记、查重、二维码/OCR 识别、查验（登记核对，不做验真）
    ├── ledger/        合同台账（聚合视图 + 合规性问题计算）
    ├── repayment/     还款协议 + 还款明细
    ├── notification/  站内信（邮件/短信/企微接口预留）
    ├── dashboard/     看板统计
    └── system/        用户/角色/权限/部门/参数/日志
```

## 核心约定

- **接口统一返回** `{ code, data, message }`，`code = 0` 表示成功。
- **项目隔离**：前端通过请求头 `x-project-id` 传递当前项目，后端所有业务数据强制按 `projectId` 过滤。
- **字典驱动**：所有下拉/单选/复选与标签颜色来自 `dict_type` / `dict_item`，后端字典服务带内存缓存，变更后自动刷新。
- **供应商信息不冗余**：合同仅存 `supplierId`，法人/授权人/联系人/银行等信息由供应商库实时关联。

## 常见问题

- **Prisma 引擎下载慢/失败**：`npx prisma generate` 需要从网络下载查询引擎，若失败可配置镜像
  `PRISMA_ENGINES_MIRROR=https://registry.npmmirror.com/-/binary/prisma` 后重试。
- **依赖安装**：项目统一使用 **`npm` + `--legacy-peer-deps`**（`npm ci --legacy-peer-deps` 最接近镜像/CI 行为）。
  锁文件 `server/package-lock.json`、`web/package-lock.json` **必须随 `package.json` 一起提交**——
  镜像与 CI 走 `npm ci`，缺锁文件会直接失败。改了依赖后请在对应目录跑
  `npm install --package-lock-only --legacy-peer-deps` 刷新锁文件。
- **npm 提示「install scripts not yet covered by allowScripts」**：npm 11 起的告警，
  prisma / esbuild 等确需构建脚本，可忽略（镜像内的 npm 10 不做拦截）。
- **dev 容器里报 `TS2307: Cannot find module '@cms/calc/*'`**：`server|web/package.json` 的
  `file:../packages/calc` 在容器里被解析成 **`/packages/calc`**（`/app` = `./server`，`..` 就是根），
  所以 `docker-compose.dev.yml` 必须把 `./packages/calc` 挂到 **`/packages/calc`**——挂到
  `/app/packages/calc` 时 npm 建的软链是断的，src 里所有 `@cms/calc/*` 全部报错。
  另外**改过挂载必须 `up -d` 重建容器**：`restart` 只重启进程，不会应用新挂载
  （2026-11-24 实测，旧容器里根本没有 `/packages/calc`）。
- **文件存储（双驱动）**：默认落 `server/uploads`（`STORAGE_DRIVER=local`，行为不变）；
  设 `STORAGE_DRIVER=minio` 后附件对象存 MinIO 桶（对象名 = 同一套相对键，对外仍走 `/api/files/<key>`）。
  **落盘统一走 `server/src/common/services/storage.service.ts`（`StorageService`）**，
  MinIO 实现见 `server/src/common/services/storage.minio.ts`（`MinioStorageService`）。
  通用上传经 `save()` 落盘（单文件 ≤50MB、单请求 ≤10 个，拒绝 html/svg/js/exe 等危险类型）。
  目录结构、数据库字段映射、生命周期、只读审计脚本与对象存储模式见
  [docs/local-storage-structure.md](docs/local-storage-structure.md) §10。

更多说明见 `docs/` 目录。

## Docker 部署

镜像由 GitHub Actions 在 push 到 `main`（或打 `v*` 标签）时自动构建并推送到 `ghcr.io/stromboid/cms-single`
（目前是**私有包**：NAS 上要么先 `docker login ghcr.io -u <用户名>` 用带 `read:packages` 的 PAT 登录后拉取，
要么用 `docker compose up -d --build` 本地构建兜底）；每次推送同时产出 `latest` 与 `sha-<commit sha>` 两种 tag。

`docker-compose.yml` 是**唯一的部署入口**：前后端合并为**一个**容器（内部 nginx 托管前端并把 `/api` 反代到同容器
`127.0.0.1:3000`），对外只暴露一个端口，减少资源占用与容器数量，降低长时间运行被自动终止的概率。

```bash
# 凭证与路径都写进 .env（不入库），compose 里只引用变量：
cp .env.example .env
#   ① POSTGRES_PASSWORD   openssl rand -base64 24
#   ② JWT_SECRET          openssl rand -base64 48
#      ⚠️ 后端启动即校验：缺失或占位值（change-me-*）会让容器直接退出；
#      升级已有部署时若从未改过密钥，必须先填好再拉新镜像。
#   ③ DEFAULT_ADMIN_PASSWORD  仅空库首次启动用，登录后立刻在系统里再改一次
#   ④ PGDATA_DIR / DATA_DIR   NAS 绝对路径，如 /volume1/docker/cms/{pgdata,data}
#      （写相对路径会跟着执行目录走，换个目录 up 就是另一套空库）
docker compose up -d
```

> **跨源访问**：单个容器里前端与 `/api` 同源（nginx 反代），所以后端**默认不回任何 CORS 头**。
> 只有把前端单独托管到别的域名/端口时才需要在 `.env` 里写 `CORS_ORIGINS=https://你的前端域名`
> （逗号分隔、写完整 `scheme://host[:port]`）。写成 `*` 等于对任意站点开放，别在公网部署上用。

对外端口 `9080`（被占用就改 `.env` 里的 `CMS_PORT`）；PostgreSQL 数据与上传附件分别落在
compose 里指定的两个 NAS 绝对路径（bind mount，NAS 文件管理器直接可见、可纳入 NAS 备份计划），
容器重建不丢数据。

### 可选 · HTTPS（离线同步 P6）

默认部署是明文 HTTP。文件 Cookie（`cms_token`，httpOnly，给 `/api/files/**` 与导出 GET 下载用）的
Secure 标志默认**按请求协议**：HTTPS 才带 Secure。**之前 `NODE_ENV=production` 无条件强塞 Secure
→ 明文 HTTP 下浏览器丢掉 Cookie → 下载/导出 401「登录失效」的坑已修**（`server/src/common/cookie-secure.ts`
的 `decideCookieSecure`）。三种 HTTPS 姿势任选：

1. **NAS 反向代理终止 TLS**（推荐）——让反代传 `X-Forwarded-Proto: https`
   （nginx: `proxy_set_header X-Forwarded-Proto $scheme;`）→ auto 判对，不用改任何变量。
   反代终止 TLS 但不传该头：在 `.env` 设 `CMS_COOKIE_SECURE=true` 强制 Secure。
2. **容器内建 HTTPS**——`bash scripts/gen-selfsigned-cert.sh <目录> <主机名或IP>` 生成自签证书，
   `.env` 设 `CMS_TLS_DIR=<目录>`、`CMS_TLS_CERT=/certs/fullchain.pem`、`CMS_TLS_KEY=/certs/privkey.pem`、
   `CMS_HTTPS_PORT=9443` → `docker compose up -d` → `https://<主机>:9443`（nginx 8443 TLS 终止）。
3. **显式开关** `CMS_COOKIE_SECURE=true|false|auto`（默认 auto；false 仅限本地调试）。

> 自签证书浏览器会提示「不受信任」；正式对外请用 Let's Encrypt 或 NAS 自带证书。启用 HTTPS 后
> 统一用 https 访问（nginx 全站带 `Strict-Transport-Security`，浏览器会用 HSTS 把该 host 的
> http 自动升级成 https）。

**可选 · MinIO 对象存储**：`docker-compose.yml` 里已带 `minio` 服务（`minio/minio`，数据落
`${MINIO_DATA_DIR:-/volume1/docker/cms/minio}`）与一次性的 `minio-init`（建桶 `cms-files`）。
默认 `STORAGE_DRIVER=local` 走本地盘；要切对象存储就在 `.env` 里设
`STORAGE_DRIVER=minio`、`MINIO_ACCESS_KEY`、`MINIO_SECRET_KEY`（`docker compose up -d` 后生效），
再用 `node server/scripts/storage-to-minio.mjs --apply` 把存量文件搬进桶，
`storage-audit.mjs --s3` 对账。细节与回退见 [docs/local-storage-structure.md](docs/local-storage-structure.md) §10。
容器设置 `restart: unless-stopped`、`healthcheck`、`init: true`，被平台回收后会自动重启并正确回收僵尸进程。

首次启动（空库）会自动创建一个默认管理员账号 `admin`（口令由 `.env` 的 `DEFAULT_ADMIN_PASSWORD` 注入；未配置时由启动日志随机生成并打印一次），以及默认项目
以及字典 / 系统参数，装好后请立即修改密码；已有数据则跳过，重复启动安全。

### 手动更新

更新是**手动触发**的（有意不做 Watchtower / NAS 计划任务自动更新——升级前可以看一眼变更、先备份）：

```bash
docker compose pull && docker compose up -d     # 升级前建议先跑一次备份（见下节）
```

数据库结构由新镜像内的 `prisma migrate deploy` 在启动时自动叠加，无需手工迁移。

备份与恢复见下文「[备份与恢复](#备份与恢复2026-10-17-起已演练验证)」（`scripts/backup.sh` 每日 cron +
硬链接增量；恢复 `scripts/restore.sh <日期>`）——**升级前建议先跑一次备份**。

数据库结构由 `server/prisma/migrations` 管理：`20260901000000_init` 是「空库 → 当前 schema」的**折叠基线**，
空库首次启动 `prisma migrate deploy` 一次建全表；之后的新迁移按时间戳顺序叠加。

> **从 2026-09-17 之前的旧版本升级（NAS 等已有库）必读**：旧版本的 11 条增量迁移已折叠进 init 并删除，
> 旧库 `_prisma_migrations` 里记录的还是这些已删除的迁移，升级前需先标记基线（只写一条迁移记录，不动数据）：
>
> ``bash
> docker cp ./server/prisma/migrations/20260901000000_init cms:/app/server/prisma/migrations/
> docker exec cms sh -c "cd /app/server && ./node_modules/.bin/prisma migrate resolve --applied 20260901000000_init"
> ``
> 之后再拉新镜像重启即可（已实测：库中残留的旧迁移记录不会影响 `migrate deploy`）。

本地构建（镜像不可访问时的兜底，仓库根目录执行；compose 已内置 `build:` 段）：

```bash
docker compose up -d --build    # 构建并启动，产出同一个 ghcr.io/stromboid/cms-single:latest tag
```

内部 `start.sh` 让后端与 nginx 任一进程退出即整体退出，由重启策略自愈。

### 不可逆迁移：升级前必备份、升完对一次账

镜像启动时会自动 `prisma migrate deploy`，所以「先备份再拉镜像」是**唯一的人工窗口**。
下面这些迁移删表 / 删列 / 改写金额，结构可以由旧镜像重建，**数据不行**：

| 迁移 | 不可逆动作 |
|---|---|
| `20261014000000_p1_consistency` | 删 `PaymentRecord.applyId` / `ProcurementTask.contractId` |
| `20261021000000_drop_contract_type_enum` | 删 `Contract.contractType` |
| `20261029000000_merge_subcontractor_into_labor` | 删 `LaborAuthLedger.subcontractorId` 与 `Subcontractor` 表（当时合并进台账，`20261120120000` 又建回） |
| `20261101000000_monthly_profit_loss` | DROP `ProfitLossAnalysis` |
| `20261102000000_drop_subcontract_receiving` | DROP `SubcontractReceiving` |
| `20261116000000_calc_single_source` | 删 4 张表的 `taxRate`（税率改由共享计算引擎按税率表推） |
| `20261120000000_overdue_payable_payment` | **DROP `OverdueInterest`**，并丢弃「材料款与付款皆空」的计息承载行 |
| `20261120000001_overdue_payable_material_share` | 按 `paymentRatio` 把 `materialAmount` 回乘成「该期份额」（**依赖上一迁移搬的是毛额**这一假设） |
| `20261120120000_subcontractor_other_project_libs` | 合并重复 `LaborReceivingDoc`（冲突明细先删）、非供应商类型的 `ReceiptOrder.supplierId` 置空、`subcontractorId` 改指 `Subcontractor` |

升级动作（两步都别省）：

```bash
scripts/backup.sh                        # 先备份（库 + 附件）。cron 有每日备份也建议手工再跑一次
docker compose pull && docker compose up -d
```

逾期利息这批判迁移**还应在库里对一次账**：升级前在旧库跑第一段，升级后跑第二段，数字应相等。

```sql
-- 升级前（旧单表 OverdueInterest）
SELECT count(*) AS 期数, COALESCE(SUM("overdueInterest"), 0) AS 利息合计
FROM "OverdueInterest" WHERE "materialAmount" > 0;
SELECT count(*) AS 笔数, COALESCE(SUM("paymentAmount"), 0) AS 付款合计
FROM "OverdueInterest" WHERE "paymentAmount" > 0 AND "paymentDate" IS NOT NULL;

-- 升级后（主子表）
SELECT count(*) AS 期数, COALESCE(SUM("overdueInterest"), 0) AS 利息合计 FROM "OverduePayable";
SELECT count(*) AS 笔数, COALESCE(SUM("paymentAmount"), 0) AS 付款合计 FROM "OverduePayment";

-- 材料款份额：升级后应等于「升级前 materialAmount × COALESCE(paymentRatio,1)」的合计。
-- 若差一个比例（0.8 / 0.9…），说明历史行里已经存过含比例的金额，被 `20261120000001` 二次打折了。
SELECT COALESCE(SUM("materialAmount"), 0) AS 材料款份额合计 FROM "OverduePayable";
```

> 迁移文件是**历史记录、不追改**：搬数口径写错时补一个归一迁移（参照
> `20261124080000_lib_permission_canonical_labels` 修权限标签的写法），别回头改已上线的 SQL。

## 备份与恢复（2026-10-17 起，已演练验证）

**每天一次**：首次全量、之后**硬链接增量**（rsync `--link-dest`，未变文件是到前一日的硬链接，不占额外空间），
**保留 7 天**滚动清理。范围 = **PostgreSQL 数据库**（`pg_dump -Fc` 自定义格式）+ **上传附件**（上传目录按优先级取值：显式 `DATA_DIR` > docker-compose.yml 里 cms 服务 `/data` 挂载解析出的宿主路径 > `${CMS_DIR}/data` 兜底，兜底时会告警——生产请务必配置 `DATA_DIR`）。

### 产物结构

```
backups/
├── db/<YYYY-MM-DD>/cms.dump     # 数据库（pg_restore 恢复）
├── files/<YYYY-MM-DD>/...       # 附件快照（恢复 = 直接拷贝该目录）
└── backup.log                   # 运行日志（cron 重定向追加）
```

### 配置每日定时（Linux/NAS 宿主机）

```bash
crontab -e
# 每天 02:30 备份（容器名/路径可用环境变量覆盖，见脚本头注释）
30 2 * * * CMS_DIR=/path/to/Contract-Management /path/to/Contract-Management/scripts/backup.sh >> /path/to/Contract-Management/backups/backup.log 2>&1
```

- 脚本幂等：同一天重复跑会覆盖当天产物；postgres 容器名不匹配时自动按名字兜底查找。
- **NAS 计划任务注意**：用绝对路径，不依赖工作目录；脚本只依赖 `bash / docker / rsync`。
- 首次运行（无前一日目录）自动为全量；`RETAIN_DAYS=7` 可改，目录数 < 2 时**不会**执行清理（防呆）。

### 恢复（与备份同一入口演练过）

```bash
scripts/restore.sh 2026-10-17            # 交互确认后 pg_restore --clean 覆盖 + 附件目录还原
scripts/restore.sh 2026-10-17 --drop     # 演练模式：先 DROP 重建再重放（会断开现有连接）
scripts/restore.sh 2026-10-17 --yes      # 跳过交互确认（自动化）
```

> 生产恢复前**先停后端容器**（`docker compose stop cms`）避免恢复期间写入；恢复完 `docker compose start cms`。

### 演练记录

- **2026-10-17 本机全流程演练通过**（alpine 容器内跑同一脚本，连 dev 库 cms）：
  ① 首日全量（db 352K + 附件 2 文件）；② 次日增量——改 1 文件 + 新增 1 文件后重跑，
  「新建 3 个（硬链接复用 1 个）」，`find -links +1` 验证硬链接成立；
  ③ 插入脏数据后 `restore.sh --drop` 回滚——脏数据消失、users=3 冒烟通过；
  ④ 手工造 10 天前的过期目录再跑——「清理 2 个过期目录」，最近备份保留。
