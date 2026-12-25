# 离线同步冲突解决 · Rust 实施计划

> 本文是前几轮讨论（Q1–Q5 定调 + 冲突策略定调 + 「按客户端时钟判先后」）的**落地计划**，
> 并采用「**尽量用 Rust 实现**」的语言选择。
> 状态：**P0 完成 · P1 完成 · P2 完成 · P3 完成 · P4 完成 · P5 完成 · P6 完成 · P7 完成**（见 §6）；离线同步计划全部收官。
> 关联：`docs/local-storage-structure.md §10`（MinIO 双驱动）、`rust/DECISIONS.md`（全量 Rust 重写的 ADR）。

## 1. 要做什么（上一轮评审告）

**5 台 Windows 电脑装桌面客户端 + 全部业务在客户端做 + 断网也能写 + 联网后同步到 NAS 服务器**；
**服务器为权威**；冲突**整行**判别；**禁止两台同时改**（占位锁）；**按客户端时钟判先后**；
**默认按操作者**；**冲突未解决仍可离线继续改**（冲突链）；客户端**记录并校验时钟**。

## 2. 语言选型：核心判定用 Rust（WASM），I/O 仍留 NestJS

| 部件 | 语言 | 理由 |
|---|---|---|
| 冲突判定内核（version 比对、时钟仲裁、时钟可疑检测、冲突链状态机） | **Rust**（wasm-bindgen，crate `cms-offline`） | 纯函数、无 IO；与既有 `cms-calc`/`cms-csv` 同一模式（同一 `rust/` workspace、同一 build 脚本）；一份 wasm 可 server+web 复用 |
| 存储 / HTTP / 鉴权 / 事务 | NestJS + Prisma（沿用） | 既有「不碰 Prisma 和绝大多数 CRUD」纪律（`docs/rust-wasm-migration-plan.md §0`） |
| 桌面客户端 | 待定（Tauri 优先） | 见 §5 |

> 纪律（沿用 `docs/rust-wasm-migration-plan.md`）：**不整体重写**；只在纯函数子集上加 Rust 模块。
> 开关：`CMS_OFFLINE_ENGINE=ts|wasm`（默认 ts，wasm 加载失败自动回退）。

## 3. 设计要点（与上一轮一致，简版）

- `ChangeIntent`：`deviceId,userId,entityType,entityId,op,baseVersion,payload,clientAt,clockOffsetMs,clockSkewKnown,idempotencyKey @unique,status,conflictId,resultVersion`
- `ConflictChain` / `ConflictEntry`：open → resolved；每条 entry 是 `round` 的一轮
- `EditClaim`：`(entityType,entityId)` 唯一、`holderUserId,holderDeviceId,expiresAt,lastHeartbeatAt`（占位租约）
- **判定**：`baseVersion === server.version → APPLY`；否则 `CONFLICT`（整行）
- **默认选边**：`clientAt` 更晚的一方（= 最后改的人）；同刻 / 时钟可疑 → 强制人工
- **时钟**：`GET /api/time` → 客户端算 `clockOffset`；每条 intent 记 `clientAt / clockOffsetMs / clockSkewKnown`；
  服务器 `|(clientAt−offset)−receivedAt| > 5min` → `clockSuspicious`（标红，强制人工，不拒收）
- **冲突链**：未解决仍可离线改 → 新 intent 挂同一条 ConflictChain（round+1）→ 解决以最后一次为准
- **前置校验复用**：归档锁 `contract-lock`、状态机 `workflowGuards`、唯一约束 46 个
- **幂等**：`idempotencyKey @unique`

### 3.1 Rust 内核职责（`cms-offline`，纯函数）

| 函数 | 语义 |
|---|---|
| `off_judge(server_version, base_version, op) -> i32` | 0=无冲突(APPLY) 1=版本冲突 2=记录不存在… |
| `off_pick_default(mine_client_at_ms, theirs_client_at_ms) -> i32` | 1=双方时钟都可信→取更晚的；同刻→-1 强制人工 |
| `off_clock_suspicious(client_at_ms, offset_ms, received_at_ms, tolerance_ms) -> bool` | 偏差检测 |
| `off_clock_monotonic(last_ms, now_ms) -> bool` | 同设备 clientAt 不得回退 |

（具体签名以 `rust/cms-offline/src/lib.rs` 为准，实施时定）

## 4. 分期（按上轮既有排期）

- **P0**（↓↓ 本轮开工）：Rust crate `cms-offline` + TS 开关层（`offline-engine.ts`） + 纯函数 spec
- P1：`ChangeIntent`/`ConflictChain` 表 + `/api/offline/intents` 回放 + 判定接到 wasm
- P2：`EditClaim` 占位锁
- P3：冲突中心 UI
- P4：`/api/time` + 时钟校验串联
- P5：桌面客户端（Tauri）
- P6：HTTPS（`NODE_ENV=production` 的 `Secure` cookie 坑）

## 5. 选型记录（待定）

- 桌面壳：Tauri（体积小）优先，备选 Electron
- 本地库：SQLite

## 6. 开工记录

### P0 已完成（2026-12-20）

| 文件 | 内容 |
|---|---|
| `rust/cms-offline/src/lib.rs` | Rust 冲突判定内核（wasm-bindgen）：`off_judge` / `off_judge_create` / `off_pick_default` / `off_clock_suspicious` / `off_clock_monotonic` / `off_clock_offset` / `off_next_round` / `off_last_round_index` / `off_is_idempotent_hit`；常量 `JUDGE_*` / `PICK_*` / `CLOCK_TOLERANCE_MS` |
| `rust/cms-offline/Cargo.toml` · `rust/Cargo.toml` | 新 crate 加入 workspace members |
| `rust/build-wasm.mjs` | 增加 cms-offline 的 web/node 产物构建（`wasm/offline`、`wasm/offline-node`） |
| `packages/calc/wasm/offline-node/` | wasm 产物（cms_offline.js / .wasm / .d.ts），随仓库入库 |
| `server/src/common/offline/offline-engine.ts` | 开关层（`CMS_OFFLINE_ENGINE=ts\|wasm`，默认 ts；wasm 失败回退）；TS 参考实现与 wasm 同语义 |
| `server/src/common/offline/wasm-types.ts` | wasm 类型声明 |
| `server/test/offlineKernel.spec.mts` | 19 个断言（ts 断言 + ts↔wasm 逐例相等） |
| `docs/development.md §5` · `CLAUDE.md` | spec 登记 + 计数 151 → 152 |
| `.claude/rules/product-decisions.md` | 登记离线同步口径（§「离线同步…」） |

验收：`npm test` 1682 pass / 0 fail（新增 19）；`server npm run build` exit 0；docStats 通过。

设计边界：本 crate **只做纯函数**；落库 / HTTP 留后续 P1（§4）。

### P1 已完成（2026-12-20）

| 文件 | 内容 |
|---|---|
| `server/prisma/schema.prisma` | 新增 4 张表：`ChangeIntent` / `ConflictChain` / `ConflictEntry` / `EditClaim`（72 个 model） |
| `server/prisma/migrations/20261220120000_offline_sync/migration.sql` | 迁移（55 个增量迁移）；由 migrate diff 生成，**已剔除误判的 DROP INDEX AiEmbedding_vector_hnsw_idx**（HNSW 索引用原始 SQL 建的，不在 datamodel 里） |
| `server/src/modules/offline/offline-entity.ts` | 纯函数：离线可写白名单 `OFFLINE_ENTITIES`（有 version 的业务实体）+ `delegateNameOf` |
| `server/src/modules/offline/offline.service.ts` | 回放核心：`applyIntents`（幂等 → judge → APPLY/ CONFLICT）、`listConflicts`、`getConflict`（默认推荐 `pickDefault`）、`resolveConflict`（TAKE_MINE/TAKE_THEIRS）、`serverTime` |
| `server/src/modules/offline/offline.controller.ts` | `POST /api/offline/intents` · `GET /api/offline/conflicts` · `GET /api/offline/conflicts/:id` · `POST /api/offline/conflicts/:id/resolve` · `GET /api/time` |
| `server/src/modules/offline/offline.module.ts` + `app.module.ts` | 注册 OfflineModule（业务模块 33 → 34） |
| `server/test/offlineEntity.spec.mts` | 纯函数 spec（白名单 / delegate 名）· 8 断言 |
| `CLAUDE.md` | model 68→72、增量迁移 54→55、业务模块 33→34、spec 152→153 + 迁移名 `offline_sync` |

**实机验证（dev server :3000，真打请求）**：
1. `GET /api/time` → 200 `{serverNow}` ✅
2. `POST /api/offline/intents`（baseVersion 命中）→ `APPLIED resultVersion=1` ✅
3. 旧 baseVersion → `CONFLICT`（round 1）；`GET /api/offline/conflicts` 可见 ✅
4. 未解决时再改 → 挂同一链 round 2 ✅
5. `POST .../resolve {decision:TAKE_MINE}` → 用「最后一次」我方写回，version 2 ✅
6. 同 `idempotencyKey` 连发两次 → 第二次命中已 APPLIED 的原结果，未重复写 ✅

**已知边界（未做，留给 P2+）**：
- 业务前置校验（归档锁 / 状态机 / 唯一键）本层还未接 —— 目前只判 version
- `EditClaim` 表已建，但 `/api/claims` 接口还没做（P2）
- `groupId` 同事务整组回放 / `dependsOn` 依赖链 未实现（当前逐条处理）
- `versionedUpdate` 的 409 语义还没改（回放路径自己判冲突，未碰原有路径）

### P2 已完成（2026-12-20）

| 文件 | 内容 |
|---|---|
| `rust/cms-offline/src/lib.rs` | 新增占位锁纯函数：`off_claim_state`（FREE/OWNED/HELD）+ `off_claim_alive` + `off_claim_renew_expires_at`；常量 `CLAIM_FREE/OWNED/HELD` |
| `packages/calc/wasm/offline-node/` | 重建 wasm 产物（含新函数） |
| `server/src/common/offline/offline-engine.ts` · `wasm-types.ts` | TS 引擎新增 `claimState / claimAlive / claimRenewExpiresAt`（ts↔wasm 逐例相等） |
| `server/src/modules/offline/claim.service.ts` · `claim.controller.ts` | **EditClaim 占位锁接口**：`POST /api/claims`（认领/续期/接管过期）· `POST /api/claims/heartbeat` · `POST /api/claims/release` · `GET /api/claims/state` · `GET /api/claims/mine` · `POST /api/claims/purge-expired`（`take` 分批） |
| `server/src/modules/offline/offline-entity.ts` | 新增 `contractIdOf` 纯函数（实体 → 所属合同：Contract 自身 id / contractId / ReceiptOrder→materialContractId/subcontractId/supplySubcontractId） |
| `server/src/modules/offline/offline.service.ts` | **业务前置校验**（归档锁 → `conflictType=ARCHIVED`）；**groupId 同事务整组回放**（`$transaction`，任一条非 APPLIED → 整组回滚；回滚后冲突那条重建 ConflictChain、其余标 `SUPERSEDED`/`GROUP_ROLLED_BACK`）；**dependsOn**（前置非 APPLIED → `SUPERSEDED`/`DEPENDS_ON_NOT_APPLIED`） |
| `server/src/modules/offline/offline.module.ts` | 注册 `ClaimController` + `ClaimService` |
| `server/test/offlineKernel.spec.mts` · `offlineEntity.spec.mts` | 新增 claimState 断言（7 个）、contractIdOf 断言（5 个）→ 全量 **1698 pass** |

**实机验证（dev server :3000，真打请求；测试数据已清理）**：
1. `POST /api/claims` → 201 CLAIMED；同人再认领 → RENEWED；state / mine / heartbeat / release 均通 ✅
2. 他人持有时认领/续期/释放 → 409（带 holder 名）✅
3. 过期锁被他人接管 → 201 成功；`purge-expired` 清理过期行 ✅
4. 归档合同上提交（baseVersion 命中）→ `CONFLICT` 且 `conflictType=ARCHIVED` ✅
5. 同 groupId 两条 → 均 APPLIED；其中一条 baseVersion 过期 → 整组回滚（合同 version 不变）+ 冲突那条 CONFLICT + 其余 `SUPERSEDED` ✅
6. dependsOn 不存在 / 前置为 CONFLICT → `SUPERSEDED`（DEPENDS_ON_NOT_APPLIED）；前置 APPLIED → 正常 APPLIED ✅

**已知边界（未做，留给 P3+）**：
- 状态机 `workflowGuards` / 唯一键 46 个的前置校验尚未接入（只接了归档锁）
- 冲突中心 UI（P3）
- `versionedUpdate` 的 409 语义没改（回放路径自己判冲突）

### P3 已完成（2026-12-20）

| 文件 | 内容 |
|---|---|
| `web/src/api/types/offline.ts` · `web/src/api/modules.ts` | 冲突域类型（ConflictChainRow / ConflictEntryRow / ConflictDetail / ConflictListParams） + `offlineApi`（listConflicts / getConflict / resolveConflict） |
| `web/src/pages/OfflineConflicts.tsx` | **冲突中心页**：冲突链列表（状态筛选 OPEN/RESOLVED/全部 + 分页）· 裁决抽屉（链信息 + 默认推荐 `defaultPick` 提示 + 每轮「我方修改的字段」差异表 + 其余字段折叠 + TAKE_MINE / TAKE_THEIRS 两次确认） |
| `server/src/constants/permissions.ts` | 新增权限码 `offline:view`（查看离线同步冲突；module=离线同步） |
| `server/prisma/migrations/20261220130000_offline_conflict_permission/migration.sql` | 新迁移（增量迁移 55→56）：插 `offline:view` 权限 + 按 `Role.code` 给 PROJECT_MANAGER / STAFF 补授权（ON CONFLICT DO NOTHING） |
| `server/src/modules/offline/offline.controller.ts` | 冲突中心 3 个接口加 `PermissionsGuard` + `@RequirePermissions('offline:view')`（list / detail / resolve）；`POST /offline/intents` 不受影响 |
| `server/src/constants/menuTree.ts` · `web/src/components/Sider/menuConfig.ts` | 新增菜单「冲突中心」`/offline/conflicts`（icon WarningOutlined，permission `offline:view`），前端兜底与后端权威**逐项同序** |
| `web/src/constants/routePermissions.ts` · `web/src/router.tsx` | 路由 `/offline/conflicts` 懒加载 + `perm()` 守卫（同 `offline:view`） |
| `web/src/components/Sider/utils/iconHelper.tsx` · `storage.ts` | ICON_MAP 注册 `WarningOutlined`；菜单缓存键 v18→v19 |
| `CLAUDE.md` | 增量迁移 55→56，§2 迁移名登记 `offline_conflict_permission` |

**实机验证（dev server :3000，真打请求；测试数据已清理）**：
1. 重启 server（migrate deploy）→ Permission 表有 `offline:view`；RolePermission 给 PROJECT_MANAGER / STAFF 已授 ✅
2. admin（超管）+ staff（普通员工）→ `GET /api/offline/conflicts` 200；临时回收 STAFF 的 offline:view → **403 缺少权限:offline:view** → 恢复 → 200 ✅
3. 旧 baseVersion 造 CONFLICT → `GET /api/offline/conflicts/:id` 200（rounds 1，defaultPick 2）→ `POST .../resolve {TAKE_THEIRS}` 201 RESOLVED → 列表 status=RESOLVED 可筛 ✅
4. 真渲染（Edge headless + CDP）：菜单「冲突中心」+ 面包屑 + 列表行（Contract / 版本冲突 / 待裁决）→ 点「查看裁决」抽屉（默认推荐提示 + 「我方修改的字段」remark 差异 + 其余 47 个未改字段折叠）→ 点 TAKE_THEIRS 确认 → 状态 已解决 · 裁决结果 维持服务器 → 列表（OPEN）空 ✅

**验收**：`npm test` 1698 pass / 0 fail（无新增 spec）；`server npm run build` 与 `web npm run build` 均 exit 0；body-whitelist / query-limits 门禁通过；`docStats` / `permissionCatalog` / `routePermissionParity` 通过。

**已知边界（未做，留给 P4+）**：
- 状态机 `workflowGuards` / 唯一键 46 个的前置校验尚未接入（只接了归档锁）
- `versionedUpdate` 的 409 语义没改（回放路径自己判冲突）
- 时钟校验串联完善（P4）

### P4 已完成（2026-12-20）

| 文件 | 内容 |
|---|---|
| `server/src/modules/offline/offline-clock.ts` | 时钟校验纯函数组装：`judgeClock`（合并 **SKEW** 偏差 >5min · **REGRESSED** 同设备 clientAt 回退 · **UNCALIBRATED** 未校准 clockSkewKnown=false → suspicious）· `effectiveDefaultPick`（可疑 → 强制 PICK_MANUAL） |
| `server/src/modules/offline/offline.service.ts` | 时钟校验串联：`applyOne` 用 `judgeClock` 判可疑（替代单一 clockSuspicious 调用；新增 `prevDeviceClientAt` 查同设备最大 clientAt）→ 存 `ChangeIntent.clockSuspicious`；`getConflict` 的 defaultPick 用 `effectiveDefaultPick`（可疑 → -1 强制人工）；`enrichEntriesClock` 给每条 entry 挂 `clockSuspicious / clockOffsetMs / clockSkewKnown`（listConflicts 同）；`serverTime()` 增 `serverIso` + `timeZone` |
| `server/test/offlineClock.spec.mts` | 新增纯函数 spec（9 个断言）：judgeClock 的 SKEW/OFFSET 校正/REGRESSED/UNCALIBRATED/多因合并 → effectiveDefaultPick 可疑强制人工。`docs/development.md §5` 清单登记 + spec 计数 153 → 154（CLAUDE.md 同步） |
| `web/src/api/types/offline.ts` · `web/src/api/modules.ts` | `ServerTimeInfo` 类型 + `offlineApi.serverTime()`（GET /time）；`ConflictEntryRow` 增 `clockSuspicious / clockOffsetMs / clockSkewKnown` |
| `web/src/utils/offlineClock.ts` | 客户端时钟校准工具：`computeClockOffset`（serverNow − localNow）· `adjustedNow` · `offsetLooksSuspicious`（>5min）· `sampleFromServerTime` · `calibrateClientClock`（调 /api/time 并写 localStorage `cms_clock_offset`） |
| `web/src/pages/OfflineConflicts.tsx` | 冲突抽屉每轮显示 `时钟可疑（强制人工）` / `时钟正常` 标签 + 校准偏移 / 未校准时钟；defaultPick 为 -1 且最新一轮可疑时 Alert 描述切「时钟可疑」文案；页面头部显示本机时钟偏移（进页时 /time 采样） |

**实机验证（dev server :3000，真打请求；测试数据已清理）**：
1. `GET /api/time` → 200 `{serverNow, serverIso, timeZone}` ✅
2. 未校准（不带 clockSkewKnown）→ `ChangeIntent.clockSuspicious=true`，冲突详情 `defaultPick=-1`（强制人工）✅
3. 已校准 `clockSkewKnown:true` 且 clientAt≈当前时刻 → suspicious=false，defaultPick 按 clientAt 更晚者胜（=2）✅
4. 同设备 clientAt 回退（新提交早于该设备已见最大 clientAt）→ suspicious=true（REGRESSED）✅
5. 偏差 >5min（clientAt 明显偏离 receivedAt）→ suspicious=true（SKEW）✅

**验收**：`npm test` 1707 pass / 0 fail（新增 9，spec 154）；`server npm run build` 与 `web npm run build` 均 exit 0；body-whitelist / query-limits 门禁通过；`docStats` 通过。

**已知边界（未做，留给 P5+）**：
- 状态机 `workflowGuards` / 唯一键 46 个的前置校验尚未接入（只接了归档锁）
- `versionedUpdate` 的 409 语义没改（回放路径自己判冲突）
- 桌面客户端（Tauri）P5

### P5 已完成（2026-12-20）

| 文件 | 内容 |
|---|---|
| `desktop/src-tauri/Cargo.toml` · `build.rs` · `src/main.rs` · `src/lib.rs` | **Tauri v2 桌面壳**（crate `cms-desktop` / lib `cms_desktop_lib`）：窗口 main 1440×900；Tauri 命令 `desktop_info` · `outbox_enqueue` · `outbox_list` · `outbox_pending` · `outbox_summary` · `outbox_mark_result` · `outbox_mark_failed` · `outbox_retry`；`CMS_OUTBOX_PATH` 覆盖本地库路径；`CMS_DEVICE_ID` 覆盖设备 id（缺省 `<COMPUTERNAME>-desktop`） |
| `desktop/src-tauri/tauri.conf.json` · `capabilities/default.json` · `icons/` | `frontendDist=../../web/dist`（复用既有 React 前端）· `devUrl=http://localhost:5173` · `withGlobalTauri=true`（前端用 `window.__TAURI__.core.invoke`，不引 @tauri-apps/api）· 图标由 `tauri icon` 从 web/public/icons/icon-512.png 生成（只留桌面集，删 android/ios）· bundle target nsis |
| `desktop/src-tauri/src/offline_queue.rs` | **本地离线队列（SQLite outbox，表 outbox_intent）** + 纯函数：`normalize_op`（只认 UPDATE/CREATE/DELETE）· `make_idempotency_key` · `order_pending`（clientAt 升序同刻 id 升序）· `local_status_for`（APPLIED/CONFLICT→SENT，其余→FAILED）· `summarize` · `Outbox`：enqueue（同 idempotencyKey 忽略）/ list_all / list_pending / mark_result / mark_failed（网络失败：attempts+1，仍 PENDING）/ retry / summary。**cargo test 6 个单测**（内存库） |
| `web/src/utils/offlineOutbox.ts` | 桌面 outbox 的前端桥纯函数 + `isTauriRuntime` / `tauriInvoke`（非 Tauri 返回 null）；`toEnqueueIntent` / `toWireIntent` / `matchResults` / `orderPending` / `localStatusFor` / `clockFields` |
| `web/src/utils/offlineSync.ts` | **同步串联** `syncOutbox()`（仅 Tauri 内）：outbox_pending → `offlineApi.applyIntents`（POST /api/offline/intents）→ 回执按 idempotencyKey 对回 → outbox_mark_result；网络失败 → outbox_mark_failed |
| `web/src/api/types/offline.ts` · `web/src/api/modules.ts` | `IntentInput` / `IntentResult` / `ApplyIntentsResult` 类型 + `offlineApi.applyIntents`（POST /offline/intents） |
| `server/test/offlineOutbox.spec.mts` | 新增纯函数 spec（9 个断言）：normalizeOp / makeIdempotencyKey / toEnqueueIntent / localStatusFor / orderPending / clockFields / 非 Tauri invoke 返回 null / toWireIntent / matchResults。`docs/development.md §5` 清单登记 + spec 计数 154 → 155（CLAUDE.md 同步） |
| `desktop/package.json` · `desktop/README.md` | npm 脚本（dev/build/tauri）+ @tauri-apps/cli devDependency；DESKTOP README（目录/命令/outbox 表/命令/边界） |

**验收**：`desktop/src-tauri` 的 `cargo check` exit 0（Rust 1.100.1 · GNU 工具链 · WebView2 Runtime 159 已装 · tauri 2.13.1）；
`cargo test --lib` **6 pass / 0 fail**；`npm test`（server）全绿；`server npm run build` 与 `web npm run build` exit 0；`docStats` 等门禁通过。

**已知边界（未做，留给 P6+）**：
- **HTTPS**（`NODE_ENV=production` 的 Secure cookie 坑）未处理 → P6
- 桌面端 UI 尚未接 outbox 命令（本轮只交 Rust 列队与前端桥纯函数/syncOutbox；UI 接入后续）
- 桌面安装包签名（codesign）未做
- 本机 gcc 编 sqlite3 时 `$TEMP` 目录权限被沙箱拦（`Cannot create temporary file`）→ 在 Bash 中把 TMP/TEMP 指到仓库内可写目录再跑 `TMP="$PWD/.tmp-build" TEMP="$PWD/.tmp-build" cargo test`

### P6 已完成（2026-12-20）

**坑**：`server/src/modules/auth/auth.controller.ts` 的 `setFileCookie` 原先 `isProd || req.secure || x-forwarded-proto === 'https'` ——
`NODE_ENV=production` 就**无条件**给 `cms_token` 加 `Secure`。但默认部署（docker-compose.yml）是**明文 HTTP**
（宿主 9080 → 容器 8080，nginx 只 listen 8080）。**浏览器不会保存/回传 Secure Cookie** → 登录后
`/api/files/**`、`window.open` 导出的 GET 下载全部 401，症状像「登录失效」（实测生产容器 login 的
Set-Cookie 确带 `Secure`）。

| 文件 | 内容 |
|---|---|
| `server/src/common/cookie-secure.ts` | **Secure 判定纯函数**：`parseCookieSecureMode`（`CMS_COOKIE_SECURE` 认 true/false/auto、1/0/on/off/yes/no，其余回落 auto）· `isHttpsRequest`（`req.secure` 或 `x-forwarded-proto` 最左格=https）· `decideCookieSecure`（true→连 Secure；false→不 Secure；auto→按请求协议）· `describeCookieSecurePolicy` |
| `server/src/modules/auth/auth.controller.ts` | `setFileCookie` 的 secure 改用 `decideCookieSecure({reqSecure, xForwardedProto}, process.env.CMS_COOKIE_SECURE)` —— **不再 NODE_ENV=production 一刀切**（main.ts 已设 trust proxy=1，`req.secure` 采信 nginx 的 `X-Forwarded-Proto`） |
| `server/src/main.ts` | 启动日志打 `describeCookieSecurePolicy`；production+auto 时提示「HTTPS 请求自动带 Secure（前提：反代传 X-Forwarded-Proto）；反代终止 TLS 但不传该头请设 CMS_COOKIE_SECURE=true」 |
| `server/test/cookieSecure.spec.mts` | 新增纯函数 spec（**5 个断言**）：模式解析 / isHttpsRequest（含逗号串最左格、数组）/ decideCookieSecure（**回归：production + 明文 HTTP 不再强塞 Secure**）/ 强制 true/false / 描述。`docs/development.md §5` 登记 + spec 计数 155 → 156（CLAUDE.md 同步） |
| `deploy/single/nginx.conf` · `deploy/single/start.sh` | **可选内建 HTTPS**：nginx server 块 `include /tmp/nginx/cms-tls-listen.conf;`；start.sh 在 `CMS_TLS_CERT`/`CMS_TLS_KEY` 存在时写 `listen 8443 ssl` + 证书片段（同一 server 块复用所有 location / 安全头），没给 → 空文件（行为不变）。`$scheme=https` → `X-Forwarded-Proto: https` → Cookie 自动 Secure |
| `docker-compose.yml` | 新增 `CMS_HTTPS_PORT`（默认 9443→容器 8443）端口映射 · `CMS_COOKIE_SECURE: auto` · `CMS_TLS_CERT`/`CMS_TLS_KEY` · `CMS_TLS_DIR` 证书卷（`/certs:ro`，默认 /volume1/docker/cms/certs） |
| `scripts/gen-selfsigned-cert.sh` | 生成自签证书（`openssl req -x509 -newkey rsa:2048 -addext subjectAltName=DNS:$HOST,DNS:localhost,IP:127.0.0.1` → fullchain.pem / privkey.pem，chmod 600 私钥） |
| `.env.example` · `README.md` | 「HTTPS（可选 · 离线同步 P6）」段：三种姿势（NAS 反代传 X-Forwarded-Proto / 容器内建 HTTPS / CMS_COOKIE_SECURE 显式开关）+ HSTS 提醒 |

**实机验证**（dev server :3000，真打 login）：
1. dev（NODE_ENV=development，HTTP）→ Set-Cookie 无 Secure ✅
2. 同请求加 `X-Forwarded-Proto: https` → Set-Cookie 带 `Secure` ✅（trust proxy=1 生效）
3. 生产容器（NODE_ENV=production，HTTP 9080）修复前：Set-Cookie 带 Secure → 坑复现 ✅
4. 新镜像（含修复）→ 生产 HTTP 的 Set-Cookie 不再带 Secure；HTTPS(8443) → 带 Secure
5. nginx -t：空片段（无 TLS）与 TLS 片段（自签证书 + listen 8443 ssl）两种都 syntax ok ✅

**验收**：`npm test` 全绿（新增 5 断言，spec 156）；`server npm run build` exit 0；`nginx -t` 通过；`docStats` 等门禁通过。

**已知边界（离线同步计划收官后仍留）**：
- 自签证书需用户手动生成（没在镜像里塞默认证书）；正式对外用 Let's Encrypt / NAS 证书
- 启用 HTTPS 后浏览器 HSTS 会把该 host 的 http 自动升级 https（统一用 https 访问即可）
- 全站启用 HTTPS 后仍要 `CMS_COOKIE_SECURE=true` 的情况：反代终止 TLS 但不传 X-Forwarded-Proto
- 桌面端 UI 接 outbox 命令 / 安装包签名 仍未做（见 P5 边界）

### P7 已完成（2026-12-20）

**把 P5 的本地 outbox（Tauri 命令 + 前端桥 `syncOutbox`）接到 UI** —— 离线队列页 + 顶栏待发指示 + 进页/联网自动同步。

| 文件 | 内容 |
|---|---|
| `web/src/pages/OfflineOutbox.tsx` | **离线队列页**（`/offline/outbox`）：仅 Tauri 内读 `outbox_list`/`outbox_summary` → 待发/已发/失败 三张统计卡 + outbox 列表（实体 / op / 本地状态 / 服务端回执 / 错误码 / 尝试 / clientAt / 重试）；「立即同步」→ `syncOutbox()`；「重试」→ `outbox_retry`；状态筛选。**非 Tauri（浏览器）显示「仅桌面客户端可用」提示 + Empty**。进页有 pending 自动同步一次（useRef 防循环） |
| `web/src/utils/offlineOutboxUi.ts` | 页面纯函数 helper：`outboxStatusMeta`（PENDING/SENT/FAILED → 颜色/文案）· `describeOutboxSummary` · `canRetryOutbox`（只有 FAILED 可重试）· `countOutbox` · `formatOutboxClientAt` · `filterOutboxByStatus`（空/ALL/`__ALL__`=全部）· `sortOutboxForDisplay`（待发→失败→已发，同组 clientAt 升序） |
| `web/src/components/OutboxIndicator.tsx` | **顶栏待发指示**（仅 Tauri 显示）：Badge=待发数 → 点进 `/offline/outbox`；`window online` → 自动 `syncOutbox()` 后刷新；`cms-outbox-changed` 自定义事件（页面 load 后 dispatch）→ 刷新计数 |
| `web/src/layouts/BasicLayout.tsx` | Header 里 `<OutboxIndicator />`（消息中心 Badge 之前） |
| `server/src/constants/menuTree.ts` · `web/src/components/Sider/menuConfig.ts` | 双侧加「离线队列」`/offline/outbox`（icon SyncOutlined，permission `offline:view`），逐项同序 |
| `web/src/constants/routePermissions.ts` · `web/src/router.tsx` | `'/offline/outbox': ['offline:view']` + 懒加载路由（`perm()` 守卫） |
| `web/src/components/Sider/utils/iconHelper.tsx` · `storage.ts` | ICON_MAP 注册 `SyncOutlined`；菜单缓存键 v19→v20 |
| `server/test/offlineOutboxUi.spec.mts` | 新增纯函数 spec（**7 个断言**）。`docs/development.md §5` 登记 + spec 计数 156 → 157（CLAUDE.md 同步） |

**实机验证**（Edge headless + CDP）：
1. 登录 admin → 导航 `/offline/outbox` → 标题「离线队列」、Alert「仅桌面客户端可用」、Empty「浏览器端不提供离线队列」、无 console error ✅
2. 重启 dev server 后菜单出现「离线队列」（SyncOutlined）+ 面包屑 工作台 / 离线队列 + 标签页 ✅

**验收**：`npm test` 1728 pass / 0 fail（+7，suites 366）；`server npm run build` · `web npm run build` exit 0；web tsc 0；eslint 0；body-whitelist / query-limits / docStats / routePermissionParity / permissionCatalog / readmeTree 过。

**已知边界**：
- 业务页面的「离线写」入队入口（把表单提交转成 OutboxDraft → outbox_enqueue）仍未接 —— 本轮只交「看队列 + 同步 + 重试 + 顶栏指示」
- 桌面安装包签名仍未做


