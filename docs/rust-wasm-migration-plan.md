# Rust / WASM 迁移方案（@cms/calc 与 CSV 解析试点）

> 本文是「用 Rust→WASM 重写部分纯计算热点」的**方案与决策文档**，不含实现。
> 目标读者：后端/前端/构建负责人。工具链已按 [rust-wasm-toolchain.md](rust-wasm-toolchain.md) 装好并端到端验证。
> 结论先行：**优先、且只对 `@cms/calc` 的纯函数子集做试点**；不整体重写业务 service。收益主要在
> 「公式单一事实源 + 前端口径与后端逐位一致 + 大表批量计算的稳定性」，而非「快几倍」。
>
> **实现状态（P1/P2 已完成）**：Rust 源码在 `rust/cms-calc`、`rust/cms-csv`；wasm 产物入库于
> `packages/calc/wasm/{calc,csv,calc-node,csv-node}`（`node rust/build-wasm.mjs` 重建）；server 侧开关层
> `server/src/common/calc/{calc-engine,csv-engine}.ts`（`CMS_CALC_ENGINE` / `CMS_IMPORT_CSV_ENGINE`，默认 ts、失败回退）；
> 差分门禁 `server/test/calcFnMap.spec.ts`（清单 128 条 golden，ts/wasm/expected 三方严格相等）；
> web 侧可选加载器 `web/src/utils/calcWasm.ts`（`VITE_CALC_ENGINE=wasm` 启用，默认 ts）。判定与边界签名以 §10 为准。

---

## 0. 三条集成路线的取舍（本方案的定位）

引入 Rust 有**三种主流形态**，成本与收益差异极大。本方案**明确选择第 2 条（进程内共享库）**，
并把第 1 条（微服务）、第 3 条（保持主干）作为**对照与边界**，而非候选。

| # | 路线 | 形态 | 一次性成本 | 运行期成本 | 适用判据 | 本方案取舍 |
|---|---|---|---|---|---|---|
| **1** | **Rust 微服务**（Axum 暴露内部 API，NestJS 经 HTTP 调用） | 独立进程/容器，结算、逾期利息引擎、OCR 后处理等整块抽离 | **高**：新增服务、部署拓扑、契约/版本管理、链路追踪、鉴权透传、错误与超时语义、双份 CI | **高**：每次调用一次 HTTP（序列化 + 网络 + 上下文传播）；双语言可观测与排障；一致性/事务跨进程 | 仅当：某模块**独立生命周期**、**重 CPU/长算**、且**天然异步/可离线批处理**，跨进程边界不痛 | ❌ 不作为本次主线 |
| **2** | **进程内共享计算库**（napi-rs 原生 `.node` 或 **WASM**），NestJS 进程内直接调用 | 一份编译产物，`import` 即用，**零架构改动、零网络** | **低**：只加构建步骤与加载管线 | **低**：同进程函数调用（WASM 几乎无跨界开销）；无新增部署/鉴权/链路 | 仅当：逻辑是**纯计算**（无 DB/无 IO）、边界是**标量**、可**差分验证** | ✅ **本方案主线**（选 WASM，理由见 §0.2） |
| **3** | **保持 NestJS 主干，仅在实测瓶颈处局部替换** | 先不引入 Rust，靠 profiling 定位 | **最低**（0） | 0 | 默认姿态；**在证实瓶颈前不动** | ✅ **默认前置纪律**（见 §0.3） |

### 0.1 为什么「整块微服务」对本项目收益/成本比最差

- **真正该先优化的不是运行时**：企业合同的性能热点普遍在 **SQL 查询与索引**（本项目已有
  `hot_path_indexes` 迁移、read-model 查询层 `src/query/`）。把它换成 Rust 微服务，慢的还是那条 SQL。
- **抽离整块业务 = 抽离业务语义**：结算/逾期利息**不是纯函数**——要读合同、台账、还款协议、参数表（Prisma/DB）。
  「按微服务抽离」意味着把**读库 + 事务 + 项目隔离（`projectId`）**也搬到 Rust 侧重现，等于用 Rust 重写一半后端
  + 维护跨进程一致性，违背「不碰 Prisma 和绝大多数 CRUD」的初衷。
- **跨进程一致性成本**：金额/状态链路涉及事务与幂等（导入中台已有一套事务边界），HTTP 分布式下要重新解决
  「部分成功/重试/对账」，得不偿失。

> 结论：Axum 微服务这条路，**留作将来「OCR 后处理」这类独立、可离线、重 CPU 的旁路任务**的候选；
> 结算计算/逾期利息引擎**不**走微服务，而是走路线 2（把其中的**纯函数内核**抽成共享库，DB 访问仍留 NestJS）。

### 0.2 为什么「进程内」选 WASM 而非 napi-rs

| 维度 | WASM（本方案） | napi-rs 原生 `.node` |
|---|---|---|
| 跨端复用 | **server(CJS) + web(ESM) 同一份 .wasm** | 仅 Node 侧，前端无线 |
| ABI/构建矩阵 | 无 ABI，`--target web` 一份产物 | 需按 OS/Node ABI 出多份二进制、随 Node 版本重建 |
| 部署/CI | 产物入库 + 新鲜度校验（已有先例） | 交叉编译矩阵、签名/杀软误报风险 |
| 加载与回退 | 启动期 `init(bytes)`，失败可回退 TS | `require(.node)` 失败即进程异常，回退更脆 |
| 性能量级 | 纯计算足够（跨界几乎 0 开销） | 略更快，但本项目热点不在这些纯函数上 |

> 本项目**必须双侧复用公式**（前端台账与后端对账要逐位一致，已有 `frontendChainParity.spec`），
> WASM 是唯一能「一份公式喂两侧」的选项 → **选 WASM**。napi-rs 只在「明确只需后端、且 WASM 性能实测不够」时才考虑。

### 0.3 默认前置纪律（路线 3，先 profiling 再动手）

在写任何 Rust 前，先按此顺序确认动因，**避免为迁移而迁移**：
1. **先 profiling**：用 Nest 的慢请求/慢 SQL 日志 + `EXPLAIN ANALYZE` 定位热点；**优先补索引/改查询/加缓存（Redis 已可选）**。
2. **确认瓶颈在运行时**：只有当 profiling 证明时间确实耗在 **JS 逐行 CPU 计算**（如万行导入的金额核、逐字符 CSV 扫描），
   而非 DB/网络/序列化，才进入 Rust 试点判据。
3. 满足判据也只是「**纯函数子集**」迁移，**不整体重写**。

> 与路线 1/2 的关系：路线 3 是**决策前置**；确认瓶颈在纯计算后，用路线 2 的方式局部替换；路线 1 基本不用。

---

## 1. 背景与动机

- 项目已有大量**纯计算**逻辑集中在共享包 `packages/calc`（`@cms/calc`）：`money`（舍入/中文大写）、
  `amounts`（含税价/合价）、`rate`（比例）、`numeric`、`aggregate`（按月分组求和/开累）、`time`。
  它们是**前后端共用的单一事实源**，规则微妙（如 `round()` 显式模拟 Excel ROUND 的「半值远离零」、
  `amountToChineseCapital` 的跨组补零），且已被 7 个单测/对账文件锁定（`money.spec.ts`、
  `ledgerDerived.spec.mts`、`frontendChainParity.spec.mts` 等）。
- 另一处候选：`server/src/common/utils/csv-parse.ts`（RFC 4180 状态机，导入大文件时逐字符扫描）。
- 现状痛点：同一份公式用 TS 写、被 4 种运行时消费（server tsc / ts-node / Node 原生 `.mts` / vite），
  只能靠「产物入库 + 新鲜度检查 + 前后端 parity spec」来防漂移，机制成本高。

**Rust→WASM 的真实价值**（不要高估性能）：
1. **跨运行时单一二进制**：一份 `calc.wasm` 被 server(CJS) 与 web(ESM) 同时加载，彻底消除「前后端两份公式」的漂移面；
2. **精度语义可控**：舍入/比较用 Rust 显式实现，不依赖 JS 浮点细节与各引擎差异；
3. **大表批量**（万行级导入/汇总/台账）可稳定跑在编译后的紧凑循环里，内存与抖动更可控；
4. 为将来可能的其他语言/端（如 NAS 上的 CLI 校验工具）复用同一套公式。

**明确不是目标**（避免scope膨胀）：
- 不把 NestJS 的 service、Prisma 访问、ExcelJS/PDF、docxtemplater、DI/装饰器等搬去 Rust；
- 不追求「整体用 Rust 重写后端」；不引入 napi-rs/原生 `.node` 扩展（增加 ABI/构建矩阵成本）；
- 不为了性能而迁移；迁移判据是「纯度 × 复用面 × 可差分验证」。

---

## 2. 候选评估（按优先级）

| 候选 | 位置 | 纯度 | 复用面 | 计算密度 | 可差分验证 | 结论 |
|---|---|---|---|---|---|---|
| **① 数值/金额核** `round/round2/round4`、`mulDecimal/calcAmount/calcPriceWithTax/calcTotalWithTax/taxAmountDiff/sumRounded`、`ratio/calcRateNullable`、`num/finiteOr` | `packages/calc/src/{money,amounts,rate,numeric}.ts` | 高（零依赖零 IO） | **server+web 双侧** | 中（逐行 × 万行） | 强（`money.spec.ts`/`ledgerDerived`/`amountAlert` 直接喂） | **首选试点**（注意 `mulDecimal` 用 **BigInt**，边界需专门处理，见 §3.3） |
| ② 聚合核 `groupSumByMonth/cumulativeSumByMonth/groupSumByYear/sumAmounts/settlementAmountOf` | `packages/calc/src/aggregate.ts` | 高（依赖 ① 与 time） | 双侧 | 中高（大表求和） | 强（`amountAlert`/台账口径 spec） | 第二批（依赖 ① 完成） |
| ③ CSV 解析 `parseCsv` | `server/src/common/utils/csv-parse.ts` | 高（零依赖） | server 单侧 | **高**（大文件逐字符） | 强（新增 `csvParse.spec.ts` 16 项 + 可拿真实大 CSV 跑） | 平行试点（独立、无依赖，最快见效） |
| ④ 中文大写 `amountToChineseCapital` | `packages/calc/src/money.ts` | 高 | server（单据/合同正文） | 低 | 中（有 spec，但字符串断言需逐例） | 可选，随 ① |
| ⑤ `time`（`monthKey/periodMonthKey/parseMonthKey/compareMonthKey`） | `packages/calc/src/time.ts` | 中（涉及本地时区 `Date`） | 双侧 | 低 | 中（时区语义在 WASM 里无 `Date`，需传结构化输入） | **暂缓**（时区/Date 跨语言语义成本高，收益低） |
| ⑥ `procurement-status` 状态推导 | `packages/calc/src/procurement-status.ts` | 中（业务枚举） | server | 低 | 中 | 不做（业务口径留 TS） |

> 关键取舍：**①（数值核）先做、③（CSV）平行做**。理由是它们纯度最高、复用/验证面最好、且不碰时区与业务枚举。

---

## 3. 架构设计

### 3.1 仓库结构（拟新增）
```
rust/
├── Cargo.toml                # workspace
├── cms-calc/                 # ① 数值/金额核 → 导出 cms_calc.wasm
│   ├── Cargo.toml            # crate-type=["cdylib"]; wasm-opt=false
│   └── src/lib.rs            # round/round2/round4/calc*/sum/ratio/num（纯函数，#[wasm_bindgen]）
├── cms-csv/                  # ③ CSV 解析 → 导出 cms_csv.wasm
│   ├── Cargo.toml
│   └── src/lib.rs            # parse_csv(text)->Vec<Vec<String>> 经 serde 传 JSON 或按字节布局
└── build.mjs                 # 统一调用 wasm-pack，产物落到 packages/calc/wasm/ 与 server/.../wasm/
```

### 3.2 打包与加载（两套运行时都要能加载 .wasm）
- **产物位置**：`wasm-pack build --target bundler`（给 web/vite）与 `--target nodejs`（给 server）各出一份，
  或只出 `--target web`（`init(bytes)` 手动注入，两侧都能用，加载方式统一、可控）。**推荐后者**：
  产物固定在包内（如 `packages/calc/wasm/`），不依赖 CDN。
- **server（NestJS，CJS/ts-node/Node 原生 .mts 多入口）**：在服务启动时 `await init(fs.readFileSync('...wasm'))`
  完成 WebAssembly 实例化，暴露一个**同步**包装层（`cms-calc.node.ts`），对上层提供与现 TS 完全相同的函数签名。
  - ⚠️ WASM 实例必须在导入期一次性初始化；Nest 里放到 `onModuleInit` 或顶层 `await`（`main.ts` 已是 async）。
- **web（vite/rollup）**：`import init, { round } from '@cms/calc/wasm'`，在应用入口 `await init()`。
  注意 vite 对 `.wasm` 的资源处理（`?url` + 手动 init，或 `vite-plugin-wasm`）。
- **降级开关**：`CMS_CALC_ENGINE=ts|wasm`（默认先 `ts`，灰度切 `wasm`）。加载失败自动回退 TS 实现，
  保证「WASM 起不来也不影响业务」。**这是本方案最重要的安全阀。**

### 3.3 类型与边界
- WebAssembly 边界只传**标量**（number/string/bytes）；`groupSumByMonth` 这类带回调（`monthOf/amountOf`）
  的聚合**不直接跨边界**——改为：TS 侧先把行规约成 `Float64Array`/`(key,amount)[]`，WASM 只做求和+舍入；
  或在 TS 侧保留聚合循环、仅把 `round/num` 换成 WASM 版（**推荐后者：最小边界改动**）。
- 金额一律按 **number（double）** 或 **整数分（i64）** 传，禁止在边界做字符串↔数值的隐式类型体操。
- **BigInt 边界（关键）**：`amounts.mulDecimal` 用 `BigInt` 做十进制精确乘法（消 `1.005×3` 类 double 边界）。
  wasm-bindgen 的 `#[wasm_bindgen]` **不支持直接传 `bigint`**。两种做法：
  - (a) Rust 侧同样用 `i128`/整数尾数实现，边界进/出都按 **十进制字符串**（推荐：与 `decimalOf` 的字符串口径一致，零精度损失）；
  - (b) 传 `i64`（只适用于 18 位以内、且在 JS 侧先确认不超 2^53 或转 BigInt 再拆高低位）——不通用，不推荐。
  选 (a)：边界签名用 `&str` 入、`&str`（十进制结果）或 `f64` 出，Rust 内部用 `i128` 尾数。
- 中文大写需要字符串处理，放 TS 侧或单独确认（暂缓 ④）。

---

## 4. 正确性策略：**差分等价 + 冻结金标准**（本方案的核心）

1. **差分测试（differential test）**：同一输入分别跑「旧 TS 实现」与「WASM 实现」，断言输出**逐位相等**
   （金额用 `Object.is` 或严格相等；中文大写字符串严格相等）。
   - 输入集 = 现有 spec 用例 + 边界用例（`round` 的 `8.165/1234567.005/-1.005/-0/极大极小/NaN/Infinity/null`）
     + **随机 fuzz**（如 10⁵ 个随机 double × 0–10 位小数）。
2. **冻结金标准（golden vectors）**：从线上/台账真实数据导出 `{input, expected}` JSON 快照入库，
   作为回归基线，任何一侧改动都要对得上。
3. **接入现有锁**：`money.spec.ts`、`ledgerDerived.spec.mts`、`amountAlert.spec.mts`、`frontendChainParity.spec.mts`
   改为「双引擎参数化」——同一套断言分别对 TS 与 WASM 各跑一遍，**任何不一致即红**。
4. **CI 门禁**：新增 `server/test/calcWasmParity.spec.ts`（纯函数差分），纳入 `npm test`；
   `packages/calc` 产物新鲜度检查扩展为「`wasm/*.wasm` 与 `src` 同源」。

> 只有当「差分 + 金标准 + 现有 7 个 spec 在双引擎下全绿」才允许默认切 `wasm`。

---

## 5. 分阶段落地计划

| 阶段 | 内容 | 出口标准 |
|---|---|---|
| **P0（已完成）** | 安装并验证 Rust/wasm32/wasm-pack/mingw 工具链 | Rust→WASM→Node 跑通（已做） |
| **P1 · 试点 CSV** | `cms-csv` crate + `parseCsv` WASM 版；`CMS_IMPORT_CSV_ENGINE` 开关；差分 spec（16 现有用例 + fuzz + 真实大 CSV） | 双引擎对 `csvParse.spec` 全绿；大文件耗时/内存不劣于 TS |
| **P2 · 数值核** | `cms-calc` crate（round/round2/round4/mulDecimal/calcAmount/calcPriceWithTax/calcTotalWithTax/taxAmountDiff/sumRounded/ratio/num）；TS 薄包装 + 回退 | `money.spec`/`ledgerDerived`/`amountAlert` 双引擎全绿；随机 fuzz 逐位一致 |
| **P3 · 双侧接线** | server（启动 init + 回退）与 web（vite init + 回退）接入；`frontendChainParity` 双引擎 | 前后端都默认 `ts`，可切 `wasm`；切换后 CI 全绿、真打一次导入/台账 |
| **P4 · 聚合（可选）** | `aggregate` 的 round/num 内循环切 WASM（保持 TS 聚合循环） | 台账/用量聚合数值逐月一致 |
| **P5 · 灰度与固化** | 生产先 `ts`，灰度 `wasm`；观察一致性与性能；稳定后固化默认 | 一个发布周期无数值分歧告警 |

> 每阶段独立可回退；**任何阶段不达标即停在 TS 引擎，不影响业务**。

---

## 6. 风险与对策

| 风险 | 说明 | 对策 |
|---|---|---|
| **数值语义差异** | JS double 与 Rust f64 的舍入/比较细节可能不同（尤其 `round` 的半值、`toFixed` 口径） | 差分 + fuzz + 金标准；Rust 侧显式复刻「字符串位移法」语义，不用 `f64::round` 直接替代 |
| **多入口加载复杂** | server 有 tsc/ts-node/`.mts` 四种消费、web 有 vite | 统一 `--target web` + 手动 `init(bytes)`；启动期一次性实例化；提供同步包装 |
| **构建产物入库/新鲜度** | 现有 `packages/calc` 产物入库并有 CI 校验 | `wasm` 产物同样入库并在 CI 校验「与 src 同源」；构建脚本纳入 `pretest` |
| **wasm-opt/binaryen 下载失败** | 本机已踩 | `wasm-opt=false`（或手动装 binaryen，见工具链文档） |
| **包体积** | wasm 体积（试点 `add` 仅 19KB，实际含 wasm-bindgen 约几十~一两百 KB） | gzip 后评估；对 web 走 lazy 加载；不引入 binaryen 优化时体积可控 |
| **DX 成本** | 团队需懂 Rust | 试点限定在 `@cms/calc` 纯函数、边界极薄；TS 侧接口不变，业务层零感知 |
| **回退** | — | `CMS_CALC_ENGINE=ts`（默认）+ 加载失败自动回退，恒有 TS 兜底 |

---

## 7. 验收标准（Definition of Done，P1/P2）
- [ ] Rust crate 能 `wasm-pack build`，产物入库且 CI 校验与 `src` 同源；
- [ ] `CMS_*_ENGINE=wasm` 下，现有 7 个 calc/CSV 相关 spec 与新增差分 spec **全绿**；
- [ ] 随机 fuzz ≥10⁵ 用例，TS 与 WASM 输出**逐位一致**（金额）/ 严格相等（字符串）；
- [ ] 加载失败自动回退 TS，且回退路径有单测覆盖；
- [ ] 真打一次导入（CSV 大文件）与一次台账导出（金额链），数值与 TS 版一致；
- [ ] 文档：`docs/rust-wasm-toolchain.md` + 本方案 + 各 crate README。

---

## 8. 待决问题（需拍板）
0. **路线确认**：本方案已选定「路线 2（进程内 WASM）」为主、「路线 3（先 profiling）」为前置、「路线 1（Axum 微服务）」仅留作 OCR 等旁路候选（见 §0）。如认可，此项即视为已决。
1. **试点顺序**：先 CSV（③，独立快见效）还是先数值核（①，复用面最大）？建议**并行**，CSV 打通加载管线、数值核打通双端 parity。
2. **加载目标**：统一 `--target web` + 手动 init（推荐，可控），还是 server/web 各用 nodejs/bundler 产物（省事但两套）？
3. **金额边界类型**：金额核内部统一「整数尾数（i128）+ scale」运算、边界用十进制字符串出入（保住 `mulDecimal` 的 BigInt 精度语义，见 §3.3），最稳。
4. **是否引入 `vite-plugin-wasm`**：若要 web 侧丝滑，需评估其对现有 vite 构建的影响。
5. **golden vectors 来源**：拿测试库导出，还是脱敏后的真实台账样本？

---

## 9. 源码级可行性审查（逐文件核对 2026 现状）

> 本节不是复述 §2 的粗略打分，而是**对着现有 TS 源码逐条核对**「Rust/WASM 能否等价实现、哪里有坑」。
> 已实读：`packages/calc/src/{money,amounts,numeric,rate,aggregate,time}.ts`、
> `server/src/common/utils/csv-parse.ts`、`server/test/{money.spec.ts,csvParse.spec.ts,frontendChainParity.spec.mts}`。

### 9.1 可行性结论：**① 数值核与 ③ CSV 可等价移植；② 聚合只能「半移植」；⑤ time 不建议移植**

| 模块 | 真实实现要点（已核对） | Rust 可行性 | 关键障碍 |
|---|---|---|---|
| `money.round/round2/round4` | **不是数值运算**：`Number(`${abs}e${d}`)` → `Math.round` → `Number(`...e-${d}`)`，即「toString 转科学计数串位移 → 对整数取整 → 移位回来」 | **中** | Rust 没有 JS 的「`Number.toString()` 最短十进制」原语。必须用 `ryu`/`dtoa` 复刻「JS double 的最短往返十进制」，**否则 `8.165`、`1234567.005` 的半值口径对不上**。这是最大的隐性风险，见 §9.2-R1 |
| `amounts.mulDecimal` | 确认用 **`BigInt` 尾数相乘**，`decimalOf` 归一 decimal/科学计数法，最后**再调 `round(Number(s), d)`** | **中** | 边界必须是「十进制字符串进、十进制字符串或 f64 出」；量级 ≤10^12×100 落回 `Number()` 仍精确（spec 已证）。Rust 用 `i128` 尾数可行，但**末步仍要复刻 round 的字符串位移语义** |
| `amountToChineseCapital` | 4 位分组 `sectionToChinese` + **跨组补零 `needZero || section<1000`** + `Number(String(n)+'e2')` 取分 | **中** | 纯字符串逻辑，Rust 完全可写；但「桥接零」规则微妙），差分测试必须覆盖 `100005`（壹拾万零伍）、`100000001` 这类边界 |
| `numeric.num/finiteOr` | `Number(v)` + `Number.isFinite`，空串/null/NaN/±Inf → null/fallback | **高** | `Number('')=0` 但被前置 `v===''` 拦掉；Rust 的 `parse::<f64>()` 语义与 JS `Number()` **不同**（如 `Number('0x10')=16`、`Number(' 12 ')=12`、`Number('1_000')=NaN`）。需逐例对齐，见 R2 |
| `rate.ratio/calcRateNullable` | 分母 0：ratio→0、calcRateNullable→null；依赖 round2 | **高** | 无独立难点，随 ① |
| `aggregate.*`（groupSumByMonth 等） | **带 `monthOf/amountOf` 回调** + `canonicalMonthKey` 走 `time`；`settlementAmountOf` 做 `??` 优先级 | **低（不能整搬）** | 回调无法跨 WASM 边界。只能「TS 侧留循环与取月，只把内层 `round/num` 换 WASM」——即 §3.3 的『最小边界』策略。整块移植得不偿失 |
| `time.*`（monthKey/parseMonthKey/periodMonthKey/toDate/localMidnight…） | **深度依赖 JS `Date` 本地时区**（`getFullYear/getMonth`、`new Date(y,m,d)`、`setHours`），`TZ=Asia/Shanghai` 口径 | **不应移植** | WASM 无 `Date`；跨语言复刻「本地时区构造/进位/月中月末」极易出错。**坚持保留 TS**，这也是 §2 把 time 列「暂缓」的实证支撑。`aggregate` 因依赖 time，也被连累只能半移植 |
| `csv.parseCsv` | 状态机，`inQuotes`/`""` 转义/CRLF/BOM/末行/空白行过滤；**以 UTF-16 code unit 逐字符**扫描（`src[i]`） | **高（但要小心 Unicode）** | 逻辑纯字符串、无 `Date`/无 BigInt，最适合移植。唯一坑：JS 按 UTF-16 码元索引，Rust `String` 是 UTF-8 字节——**中文/BOM 边界要对齐码元语义**，见 R3 |

### 9.2 风险清单（按严重度排序，均为源码实证）

**R1（高）· `round()` 的「JS 最短十进制」语义是移植最大陷阱。**
现实现靠 `Number(\`${abs}e${d}\`)`——它吃的是 `abs.toString()` 给出的**能唯一还原该 double 的最短十进制**。
Rust 的 `format!("{}", f64)` 虽也走最短表示（ryu），但**边界写法、负零、极大/极小值**与 JS 不保证逐字符一致；
一旦差异落在「恰好是半值」的判定上（如 `8.165*100` 在某一侧得 `816.4999…` 另一侧 `816.5`），就会**静默差 1 分**。
→ 对策：Rust 侧显式用 `ryu`（或直接 `format!` 但锁定版本）+ **专门为 round 建 fuzz（含 ±0、次正规、1e±308）**；把 `money.spec.ts` 的 8.165/1234567.005/-1.005/99.995 设为**硬金标准**。

**R2（中）· `num()` 的 `Number()` 与 Rust `parse::<f64>()` 语义不同。**
`Number('0x1F')=31`、`Number(' 12 ')=12`、`Number('1_000')=NaN`、`Number('Infinity')=Infinity`、
`Number('')=0`（但本函数前置拦空串）。Rust `parse` 不认 `0x`、不认首尾空白需 `trim`、`"inf"` 是 `inf`。
→ 对策：Rust 侧**不直接 `parse`**，先做与 JS 等价的规范化（trim、拒绝 `0x`、显式处理 `inf/nan`），并对一整张「怪输入表」做差分（golden vectors 必含）。

**R3（中）· CSV 的 UTF-16 码元 vs UTF-8 字节。**
现 `parseCsv` 以 `src[i]`（JS UTF-16 code unit）逐位扫描、`i+=1/2` 处理 `""`/CRLF。
Rust 若按 `char`/字节遍历，`""` 的「前瞻一个字符」、BOM(`\uFEFF`) 剥离、CRLF 吞字都要重写到「按码元等价」。中文列名、emoji、BOM 是高风险用例。
→ 对策：Rust 用 `bytes()` 或 `chars()` 时**显式声明分隔/引号均为 ASCII**（`"`/`,`/`\r`/`\n` 都是单字节），则按字节扫描与 JS 码元语义在这些 ASCII 边界上等价；BOM 按 UTF-8 三字节 `EF BB BF` 处理。`csvParse.spec.ts` 8 条 + 中文/emoji/BOM 扩展为金标准。

**R4（中）· 半值「1 分容差」的业务耦合。**
`taxAmountDiff` spec 里 `taxAmountDiff(8.165,0,8.16) = -0.01` 依赖 `mulDecimal(8.165,1)=8.17`（半值远离零）。
这类断言是**业务容差边界**，一两分的差就翻转结论。→ 差分测试**不能只比「大致相等」**，金额必须 `Object.is` 严格相等（含 -0）。

**R5（低-中）· `aggregate` 的 `settlementAmountOf` `??` 语义。**
spec 明确：`{actualAmount:'', amount:99}` → `null`（空串≠缺失，不回退另一字段）。Rust 若要碰这块，`Option` 链要复刻「只认 null/undefined 为缺失」。→ 建议**不在 P4 之前动它**，保持 TS。

**R6（低）· 构建产物双份新鲜度。**
`packages/calc` 现在是「`src/*.ts` → `*.js/.d.ts` 入库 + CI 查新鲜度」。加 WASM 后变**三份产物**（ts源码 / js产物 / wasm），新鲜度校验脚本要同步扩展，否则 CI 会出现「src 改了、js 生成旧的、wasm 又是更旧」的三方漂移。→ 对策：`build.mjs` 纳入 wasm 构建，CI 校验三者同源。

**R7（低）· 多入口加载的时序风险。**
server 有 tsc/ts-node/`.mts` 三种消费、web 有 vite。§3.2 的「启动期 `init(bytes)` + 同步包装」要靠**顶层 await / onModuleInit**保证「第一次调用前已注入」。`.mts` 单测直接 `import { round } from '@cms/calc/money'`——若 wasm 版是异步 init，**同步单测可能在 init 前调用**。→ 对策：默认 `CMS_CALC_ENGINE=ts`，wasm 路径单独测；包一层「init 未完成时抛错或回退」，禁止静默 undefined。

### 9.3 结论
- **③ CSV + ① 数值核**：源码级可行，风险集中且可差分兜住（R1/R2/R3/R4 全部靠「严格相等 + fuzz + 金标准」覆盖）。**建议按 P1→P2 做**。
- **② 聚合**：不整搬，只在内层换 `round/num`（P4，可选）。
- **⑤ time**：**源码证据支持「不移植」**——`Date` 本地时区语义跨语言成本极高、收益低。
- **综合**：方案「只试点纯函数子集、不碰 service/Prisma/Date」的判断，经源码核对**成立**；最大新增风险是 **R1（round 的最短十进制语义）**，必须在 P2 用 fuzz 先打死再谈接入。

---

## 10. `@cms/calc` 导出函数 → Rust 模块逐函数对照表

> 目标：把 `index.ts`（`export * from` 9 个文件）的**每一个导出**逐一落位——归属哪个 Rust crate/模块、
> WASM 边界签名、必测边界用例、现有语义验收要点；**不迁的也要写明理由**（用户要求"逐个对应"）。
>
> **crate 归属总则**：
> - `cms-calc`（新建）——① 数值/金额核 + 采购派生纯函数，`#[wasm_bindgen]`，导出 `cms_calc.wasm`。
> - `cms-csv`（新建）——③ CSV 解析，导出 `cms_csv.wasm`。
> - **`—（不迁，留 TS）`**——`format`（展示）、`time`（`Date` 时区）、`procurement-status`（枚举常量）、
>   `aggregate` 与 `procurement` 中带**回调/对象 shape** 的函数（只能 TS 侧半迁移，见各行注）。
>
> **边界签名约定**（承接 §3.3）：标量走 `f64`；金额精确乘法入参用 `&str`（十进制字符串）、出参 `String`（十进制）
> 或 `f64`；三态「缺 → null」在 wasm-bindgen 里用 `Option<f64>`（映射 JS `NaN`↔`null` 的包装在 TS 薄层做）。

### 10.1 `money.ts`（crate: **cms-calc**，module `money`）

| 导出函数 | Rust 归属 / 签名 | 现有语义（已核对源码） | 必测边界用例 | 验收要点 |
|---|---|---|---|---|
| `round(n, digits=2)` | `money::round(n: Option<f64>, digits: u32) -> Option<f64>` | **字符串位移法**：`Number(\`${abs}e${d}\`)` → 对整取整 → `e-${d}` 移回；按符号取整保证 `round(-x)===-round(x)`；`d` 夹到 0..10；`null/undefined/±Inf/NaN → null` | `8.165→8.17`、`1234567.005→1234567.01`、`-1.005→-1.01`、`-2.5→-3`、`2.5→3`、`99.995→100.00`、`0.005`、`±0`、次正规 `5e-324`、`1e308`、`NaN/±Inf→null`、`digits=-1→0`、`digits=99→10` | **R1 核心**：Rust 必须用 `ryu`/`format!` 复刻「JS 最短往返十进制」；fuzz ≥10⁵ 逐位相等 |
| `round2(n)` | `money::round2(n: Option<f64>) -> f64`（= `round(n,2) ?? 0`） | `round` 的 2 位糖，null 折 0 | `0.1+0.2→0.3`、`1234.5678→1234.57`、`0→0`、`null→0` | 同 round；`1e12` 量级逐分精确（spec §Decimal 精度） |
| `round4(n)` | `money::round4(n: Option<f64>) -> f64` | `round` 的 4 位糖 | `0.00005→0.0001`、`999999999.9999` 原样 | 同 round |
| `amountToChineseCapital(input: number\|string\|null)` | `money::amount_to_chinese_capital(input: &str) -> String`（数字/串统一按十进制字符串入口，避免边界丢精度） | 先 `round(n,2)`；`0→零元整`；`sectionToChinese` 4 位分组 + **跨组补零**（`out&&(needZero\|\|section<1000)` 补「零」）；`Number(String(n)+'e2')` 取角分；负号前置 | `0→零元整`、`1286000→壹佰贰拾捌万陆仟元整`、`1234.56→壹仟贰佰叁拾肆元伍角陆分`、`-1.01→负壹元零壹分`、`8.165→捌元壹角柒分`、`100005→壹拾万零伍元整`、`100000001`、`'100.5'`、`NaN→零元整`、纯角 `0.5`、纯分 `0.05`、整角 `x.10` | 字符串严格相等；**跨组补零是该函数最易错点**，须逐值冻结 |

### 10.2 `numeric.ts`（crate: **cms-calc**，module `numeric`）

| 导出函数 | Rust 归属 / 签名 | 现有语义 | 必测边界 | 验收 |
|---|---|---|---|---|
| `num(v)` / `numOrNull` | `numeric::num(v: JsValue) -> Option<f64>`（JS 侧读 `unknown`→判 `null/undefined/''`→`Number()`；Rust 收已判好的 `Option<f64>` 亦可） | `null/undefined/''`→null；否则 `Number(v)`，`Number.isFinite` 才返回，否则 null | `''→null`、`'  '`（有空格）→`Number('  ')=0`→**0**、`'0x10'→16`、`'1_000'→NaN→null`、`'abc'→null`、`Infinity→null`、`'1234.56'→1234.56` | **R2**：JS `Number()` ≠ Rust `parse`；规范化必须逐例对齐 |
| `finiteOr(v, fallback=0)` | 主要留 TS；若迁：`numeric::finite_or(v: Option<f64>, fallback: f64) -> f64` | `num(v) ?? fallback`；`Number(x)\|\|0` **挡不住 Infinity**，本函数挡 | `NaN/±Inf/null/''/'abc'→0`；`fallback=NaN` 时坏值→NaN；`'1234.56'→1234.56` | 与 `num` 同表；重点锁「Infinity 归 0」 |
| `sum(list, pick)` | **不迁**（带回调 `pick`） | `reduce` + `num(pick)\|\|0` | — | 留 TS；回调不可跨边界 |

### 10.3 `amounts.ts`（crate: **cms-calc**，module `amounts`）

| 导出函数 | Rust 归属 / 签名 | 现有语义 | 必测边界 | 验收 |
|---|---|---|---|---|
| `mulDecimal(a, b, digits=2)` | `amounts::mul_decimal(a: &str, b: &str, digits: u32) -> Option<String>`（**入参十进制字符串、出参十进制字符串**；内部 `i128` 尾数相乘，scale 相加，按 `digits` 走 money::round 语义） | `decimalOf` 归一（number/string/科学计数/负号）；`BigInt` 尾数相乘；`totalScale=scaleA+scaleB` 还原十进制串；**末步 `round(Number(s),d)`**；任一非法→null；`0→0` | `1.005×3→3.02`、`0.1×0.2→0.02`、`1234567.005×3→3703701.02`、`-1.005×3→-3.02`、`2.675×1→2.68`、`0.0001×0.0001(8位)→1e-8`、`1e-7×2(8位)→2e-7`、`null/abc→null`、`0×3.5→0`、`-2×-3→6` | **R4**：金额严格相等；`decimalOf` 的科学计数/负号归一须逐例；i128 溢出量级（>10^38）需定义（业务不可达，可 panic 或回退 TS） |
| `calcAmount(price, qty, digits=2)` | `amounts::calc_amount(price: &str, qty: &str, digits: u32) -> f64`（= `mulDecimal ?? 0`） | 合价=单价×数量，null 折 0 | `'10'×3→30`、`3.015×1→3.02`、`'1.005'×3→3.02` | 同 mulDecimal；出口是 number 需再确认 `Number(串)` 无损（≤2^53） |
| `calcPriceWithTax(price, taxPct, digits=4)` | `amounts::calc_price_with_tax(price: &str, tax_pct: &str, digits: u32) -> Option<f64>` | 含税单价 = 税前 ×(1+pct/100)，**税率是百分数 13=13%**；任一 null→null | `10,13→11.3`、`100,13→113`、`100,9→109`、`10,null→null` | 税率**单轨百分数**（禁小数双轨）；`1+pct/100` 先算再 `mulDecimal` |
| `calcTotalWithTax(price, qty, digits=4)` | `amounts::calc_total_with_tax(...) -> Option<f64>` | 含税合价=含税单价×数量；null→null | `11.3×3→33.9`、`…,2→33.9`、`null×3→null` | 同 mulDecimal |
| `taxAmountDiff(beforeTax, taxPct, withTax, digits=2)` | `amounts::tax_amount_diff(...) -> Option<f64>` | 差额=`withTax - mulDecimal(before,1+pct/100,digits)` 再 `round(digits)`；任一 null→null（缺税率/缺含税不判错） | `1229305,13,1389114.65→0`、`56000,9,61040→0`、`661846.13,13,748485.12→598.99`、`1000,13,1120→-10`、`1000,null,1130→null`、`8.165,0,8.16→-0.01`、`1234.567,13,1395.06→0` | **R4 最敏感**：1 分容差边界，严格相等 |
| `sumRounded(values[], digits=2)` | 主要留 TS（数组边界）；若迁：`amounts::sum_rounded(values: &[f64], digits: u32) -> f64`（每步 `round(acc+v)` 再累加） | 逐项累加并**每步舍入**，避浮点尾差累积 | `[0.1,0.2,0.3]→0.6`、含 null 折 0 | 数组可走 `Float64Array` 传；「每步舍入」顺序不可变 |

### 10.4 `rate.ts`（crate: **cms-calc**，module `rate`）

| 导出函数 | Rust 归属 / 签名 | 现有语义 | 必测边界 | 验收 |
|---|---|---|---|---|
| `ratio(numerator, denominator)` | `rate::ratio(n: Option<f64>, d: Option<f64>) -> f64` | n/d×100，`round2`；**分母 0/无效 → 0** | `0,5→0`、`100,0→0`、`50,200→25`、`null,..→0` | 分母 0 → 0（非 null） |
| `calcRateNullable(base, deal)` | `rate::calc_rate_nullable(base: Option<f64>, deal: Option<f64>) -> Option<f64>` | (base-deal)/base×100，`round2`；**base=null 或 0 → null**（不可计算） | `0,5→null`、`100,80→20`、`null,80→null`、`100,null→null` | base=0 → **null**（与 ratio 语义相反，别混） |

### 10.5 `procurement.ts`（crate: **cms-calc**，module `procurement`；纯标量部分迁，对象 shape 部分留 TS）

| 导出函数 | Rust 归属 / 签名 | 现有语义 | 必测边界 | 验收 |
|---|---|---|---|---|
| `isYesFlag(v)` | `procurement::is_yes_flag(s: &str) -> bool` | `String(v??'').trim().toUpperCase()` ∈ {是,Y,YES,TRUE,1} | `'是'/'Y'/'yes'/'TRUE'/'1'→true`、`'否'/''/null→false`、`'  1 '`→true | 大小写/去空格口径 |
| `defaultFinalPrice(supplier)` | 留 TS（对象 shape）**或** `procurement::default_final_price(passed_first: bool, first: Option<f64>, second: Option<f64>) -> Option<f64>` | 通过第一轮且有第二轮→second，否则→first，都无→null | `{是,100,90}→90`、`{否,100,90}→100`、`{是,100,null}→100`、`{Y,100,88}→88` | 「第二轮→第一轮」回退口径，前后端同源 |
| `lowestPriceSuppliers(rows)` | 留 TS（数组/对象） | 过滤无 unit 或无数值行；**并列最低全保留** | 并列最低保留、空 unit 过滤、null 价格过滤 | Math.min 语义（并列不取首个） |
| `calcIncomeWan / calcCostWan` | `procurement::calc_income_wan(price: &str, qty: &str) -> f64`（内部 `mulDecimal(price,qty,2)/10000` 再 `round2`） | 元→万元：单价×数量÷10000，整数分乘法避尾差 | `100×10→0.1`、`1.005×3`（含边界）、`1234.56×7` | 除以 10000 用 f64 后 round2；量级安全 |
| `calcBenefitWan(income, cost)` | `procurement::calc_benefit_wan(i: Option<f64>, c: Option<f64>) -> f64` | `round2((income??0)-(cost??0))` | 正/负/0、null 折 0 | — |
| `calcBenefitRate(income, benefit)` | `procurement::calc_benefit_rate(i: Option<f64>, b: Option<f64>) -> f64` | benefit/income×100 round2；**income=0→0** | `income=0→0`、`0,50→0`、`100,20→20` | income=0 → 0 |
| `deriveCostRow / summarizeCost` | 留 TS（对象/数组；内部逐行 round2） | 单行派生 + 表底汇总（效益率按合计口径） | 多行汇总每步 round2 | 汇总顺序敏感，留 TS 并只在叶子换 wasm round |
| `costRowsFromTotalList` | 留 TS（数组 map） | 明细→成本分析初始行 | — | — |

### 10.6 `aggregate.ts`（**不迁整块**；仅内层 `round/num` 可换 cms-calc，采用 §3.3「最小边界」）

> 全部带 `monthOf/amountOf` 回调 + 依赖 `time` 的本地时区，**WASM 边界不成立**。

| 导出函数 | 归属 | 说明 | 验收 |
|---|---|---|---|
| `canonicalMonthKey / sortMonthKeys` | **留 TS**（依赖 time） | 月份键归一/排序 | 保持 TS；月份归一是 time 域 |
| `groupSumByMonth / cumulativeSumByMonth / groupSumByYear` | **留 TS 循环**，内层 `round/num` 可换 wasm | 分组求和、开累、按年 | 台账 `2026-09:1.31`、开累逐月、keepUnknown |
| `monthSequence(now, count)` | **留 TS**（`new Date` 本地） | 近 N 月序列 | 跨年不跳月 |
| `sumAmounts(rows, amountOf, digits)` | 留 TS 循环；内层 round 可换 wasm | 数组+回调求和 | 千亿合计逐分精确 |
| `settlementAmountOf / auditedAmountOf / submittedAmountOf` | **留 TS**（对象 shape + `??` 语义） | 审定`actualAmount??amount` / 送审`amount??actualAmount`；只认 null/undefined 为缺失 | `{'',99}→null`（空串不折另一字段）、`{0,99}→0` |
| `sumRoundedAmounts` | 留 TS（=sumAmounts 别名） | — | — |

### 10.7 `time.ts`（**全不迁**，理由见 §9.1 / R5）

> 深度依赖 JS `Date` 本地时区（`TZ=Asia/Shanghai`），WASM 无 `Date`，跨语言复刻成本 > 收益。

| 导出函数 | 归属 | 说明 |
|---|---|---|
| `toDate / formatDay / localDayKey / startOfDay / endOfDay / nextDayStart` | **留 TS** | 本地零点/末日/次日、纯日期串不走 UTC |
| `monthKey / yearOf` | **留 TS** | 本地时区取年月 |
| `parseMonthKey / periodMonthKey / compareMonthKey` | **留 TS** | 月份键校验/自由文本归一/排序（其实这几个是纯字符串、**理论可迁**，但聚合依赖它们、迁了反裂口径，统一留 TS） |
| `fmtDate`（= `formatDay` 别名） | **留 TS** | 兼容旧 `helpers.fmtDate`，纯别名 |

### 10.8 `format.ts`（**全不迁**——展示层，落库/比较不走这里）

| 导出函数 | 归属 | 说明 |
|---|---|---|
| `fmtAmount / fmtQty / fmtRate / fmtWan` | **留 TS** | 千分位/百分比展示；依赖 `toLocaleString('zh-CN')`、`toFixed`，浏览器/Node locale 差异无移植价值 |

### 10.9 `procurement-status.ts`（**全不迁**——枚举常量）

| 导出 | 归属 | 说明 |
|---|---|---|
| `PROCUREMENT_TASK_TYPES / isProcurementTaskType / PROCUREMENT_TASK_STATUSES / PROCUREMENT_TASK_STATUS_LABELS` 及各 type | **留 TS** | 纯常量/类型守卫，零计算，迁 Rust 无收益且破坏类型导出 |

### 10.10 迁移归属汇总（回答"每个导出对应哪个 Rust 模块"）

- **迁入 `cms-calc`（P2 范围，逐函数映射见上表）**：
  `round`·`round2`·`round4`·`amountToChineseCapital`（money）；
  `num`·`numOrNull`（numeric，边界薄，`num` 真算则迁、`sum` 留）；
  `mulDecimal`·`calcAmount`·`calcPriceWithTax`·`calcTotalWithTax`·`taxAmountDiff`（amounts，核心）；`sumRounded`（可选）；
  `ratio`·`calcRateNullable`（rate）；
  `isYesFlag`·`calcIncomeWan`·`calcCostWan`·`calcBenefitWan`·`calcBenefitRate`（procurement 纯标量部分）。
- **迁入 `cms-csv`（P1）**：`parseCsv`（单函数，见 §9.1 与 §10.1 表的规则；其 9 条 golden 见 `rust/calc-fn-map.json`）。
- **留 TS（不迁，含理由）**：`format.*`（展示/locale）、`time.*`（`Date` 时区）、`procurement-status.*`（常量）、
  `aggregate.*`（回调+time，仅内层 round 可换）、`procurement.{sum,lowestPriceSuppliers,defaultFinalPrice(可选),deriveCostRow,summarizeCost,costRowsFromTotalList}`（对象/数组 shape）。
- **边界签名统一**：标量 `f64`；金额精确乘除 `&str`↔`String`（十进制）；三态「缺→null」用 `Option<f64>` + TS 薄层 `NaN↔null` 映射；数组用 `Float64Array`。

> **建议的 P2 落地顺序**（由内到外，先易后被依赖）：`round/round2/round4` → `num` → `mulDecimal` → `calcAmount/calcPriceWithTax/calcTotalWithTax/taxAmountDiff` → `rate.*` → `procurement` 纯标量 → `amountToChineseCapital`。每步都过「严格相等 + fuzz + 对应现有 spec 双引擎」。

### 10.11 机器可读清单文件：`rust/calc-fn-map.json`

本节所有映射已固化为**机器可读 JSON**，供 P1/P2 差分测试直接驱动：
[`rust/calc-fn-map.json`](../rust/calc-fn-map.json)。

- **结构**：`functions[]`（每个 `{fn, file, module, crate, migrated, ts_sig, rust_sig, semantics, risk?, cases[{args,expected,note?}]}`）
  + `not_migrated[]`（含理由）+ `summary`（三档汇总）+ `p2_order`（建议落地顺序）。
- **用例即 golden**：`cases` 里的 `expected` **已用 TS 真实现逐条跑过**（执行 `packages/calc/*.js` 与 `csv-parse.ts`
  → **128 条全部一致，0 失败**：数值 119（含 finiteOr 11）+ CSV 9）。因此它可直接当「TS 金标准」，WASM 实现须逐条 `Object.is`/深比较对齐。
- **校验脚本约定**（供 CI 复用）：解析 JSON → 对每个 `migrated` 函数用 `module` 定位实现 → 逐 `case` 调 `impl[fn](...args)`
  与 `expected` 比对；再对源码 `export` 做覆盖差集（确保无遗漏声明）。建议落到 `server/test/calcFnMap.spec.ts`。
- **维护规则**：`@cms/calc/src` 增删导出时，必须同步本 JSON（与 `docStats`、`docs/development.md §5` 同级别维护），
  否则差分测试会因「清单缺项」而红——这与「新增 spec 必须同步清单」是同一纪律。

---

## 11. 全量灰度落地记录（2026-12-14）

已迁入 `calc-engine` 的 19 个函数（`rust/calc-fn-map.json` 的 `migrate_calc` 共 20 项，其中 `numOrNull`
是 `num` 的别名 —— `calcFnMap.spec` 的 `engineFn` 特判借用 `engine.num`）的**业务调用点已全量切到 `calc-engine`**：
`server/src` 下所有 `@cms/calc{,/money,/numeric,/amounts,/rate,/procurement}` 的 import 均按函数改名分流——
已迁移函数 → `server/src/common/calc/calc-engine.ts`（默认 `ts`，`CMS_CALC_ENGINE=wasm` 可切）；
未迁移函数（`time` / `aggregate` / `format` / `procurement-status` 等，见 §10.7–10.10）继续走 `@cms/calc`。
共 46 个源文件（modules / domain / common/utils / query / constants），同一文件多条 import 已合并为 1 条。

- **双环境加载**：新增 `server/src/common/calc/wasm-load.ts` —— CJS（nest build / ts-node `.spec.ts`）用全局 `require`；
  ESM（Node 原生类型擦除的 `.mts` spec，无 `require`）用 `createRequire` 按 cwd 解析同一路径。
  此前 ESM 环境下只会静默回退 `ts`（`require is not defined`）。现在 `CMS_CALC_ENGINE=wasm npm test`
  **1601 项全过且 0 条回退警告**（全量测试真跑在 wasm 引擎上）。
  ⚠️ 该版用「相对本文件 4 层」的路径，只在 ts-node 源码树下成立；**nest build 产物（dist）下会多一层
  `dist/src` → 找不到 → 静默回退 ts**。已改为从 `@cms/calc` 的解析结果反推 `packages/calc` 根
  （`require.resolve('@cms/calc')` / `createRequire`），见 §11.3。
- **新增差分断言**：`server/test/calcFnMap.spec.ts` 「全量灰度：更多业务纯函数 ts vs wasm 输出一致」5 条
  （contract-chain / asset-flow / contract-fulfillment / amount-alert / ledger-derived）——双引擎 `deepEqual`。
  该 spec 现 48 条断言；`npm test` 总 1606。
- **验证**：server build ✅ / server lint ✅ / `check-module-boundaries` ✅ / `check-import-integrity` ✅ /
  `check-body-whitelist` ✅ / `check-query-limits` ✅ / `check-tx-boundaries` ✅。

### 11.1 web 侧 calcWasm 接线（同日）

- `web/src/utils/calcWasm.ts` 从 3 个包装补齐到 19 个已迁移函数（签名与 server `calc-engine` 的导出对齐：18 个迁移函数 + `numOrNull` 别名；server 侧另有 `finiteOr`、web 未用）；
  默认 `ts` 时直接委托 `@cms/calc`，`VITE_CALC_ENGINE=wasm` 才走 wasm 包装）。
- web 侧 8 个文件的已迁移函数 import 改为 `utils/calcWasm.ts`（`ContractItemTab` / `SupplementDraft` /
  `ContractMaterials` / `ReceiptOrders` / `Settlements` / `preMeetingMinutes` / `procurementPriceCompare` /
  `procurementResultReport`）；`time` / `format` / `procurement` 对象 shape / `procurement-status` 继续 `@cms/calc`。
- **vite 插件 `web/vite-plugins/calcWasmAssets.ts`**：把 `packages/calc/wasm/calc/`（`--target web`）
  暴露成 `/calc-wasm/calc/*`（dev 中间件读同一份源；build 时 `emitFile` 到 `dist/calc-wasm/calc/`）——
  不把 180KB 产物复制进 `web/public/`（不重复入库）。**只有 `VITE_CALC_ENGINE=wasm` 的构建才 emit**。
- `web/src/main.tsx`：`bootstrap()` 里 `activeEngine()==='wasm'` 时先 `await ensureCalcWasm()` 再 render；
  默认 ts 直接 render（零开销）。`ensureCalcWasm()` 成功后设 `globalThis.__CMS_CALC_ENGINE__='wasm'`（核对用）。

### 11.2 web 运行时 wasm 真渲染核对（headless Edge CDP，2026-12-14）

`VITE_CALC_ENGINE=wasm npm run build` → `web/dist` 静态服务 `http://127.0.0.1:4173` → headless Edge（--remote-debugging-port=9333）：

- `performance` 里两条 `calc-wasm` 资源都 200：`calc-wasm/calc/cms_calc.js`、`cms_calc_bg.wasm`；
- `globalThis.__CMS_CALC_ENGINE__ === 'wasm'`（wasm 引擎真的启用），页面跳 `/login` 渲染正常（截图核对）、
  console 无 `[calcWasm] WASM 加载失败` / 无 exception；
- 页面内 `import('/calc-wasm/calc/cms_calc.js')` + `initSync` 后数值对齐 golden：`round2(8.165)=8.17`、
  `round2(1.005)=1.01`、`amountToChineseCapital('0.5')='伍角'`、`calcAmount('1.005','3',2)=3.02`、`calcIncomeWan('10000','3')=3`；
- 默认 ts 构建：`__CMS_CALC_ENGINE__` 为空、`calc-wasm` 资源 0 条（零开销、行为未变）。
- 未做：登录后带数据的页面（需 PostgreSQL，本机 Docker 未启）——仅登录页真渲染核对。

### 11.3 24h 审计发现与修复（2026-12-14 晚）

对 24h 内提交（#71–#74）的审计发现并修了 4 条：

1. **【主要】dist（nest build 产物）下 `CMS_CALC_ENGINE=wasm` 加载不到 wasm，静默回退 ts。**
   旧 `wasm-load.ts` 的 CJS 分支 `require('../../../../packages/calc/wasm/...')` 只在 ts-node 源码树下成立
   （`server/src/common/calc` 上 4 层 = 仓库根）；nest build 后是 `server/dist/src/common/calc`，上 4 层
   到 `server/` → `server/packages/...` 不存在（Docker 里 `/app/server/packages` 也不存在）→ 加载失败
   只打一条 warn 后回退 ts → **生产 `CMS_CALC_ENGINE=wasm` 实际等于没开**。
   修法：`wasm-load.ts` 改为从 `@cms/calc` 的解析结果反推 `packages/calc` 根
   （CJS：`require.resolve('@cms/calc')`；ESM：`createRequire(cwd 的 package.json)` 同法），
   接口 `loadWasmNodeModule(pkgRelPath)` 改为传「相对 packages/calc」的路径（`wasm/calc-node/cms_calc.js`）。
   同时把 ESM 分支的 cwd 假设去掉（改用 `calcDirVia` 的候选锚点）；CI 的 server job 在 build 后新增一步
   「`CMS_CALC_ENGINE=wasm node -e require('./dist/src/common/calc/calc-engine.js').activeEngine() === 'wasm'`」
   的回归锁（`npm test` 走 ts-node、看不到 dist，所以只能放 build 之后）。
2. **`finiteOr` 走 wasm 但无 golden 覆盖**：`calc-engine` 导出 `finiteOr`（wasm 走 `calc_finite_or`）、
   `overdue-calculator.ts` 已在用；但 `rust/calc-fn-map.json` 的 `migrate_calc` 里没有它（在 `not_migrated`），
   `calcFnMap.spec.ts` 的 golden 也没覆盖。→ 把 `finiteOr` 补进 `functions`（`migrated: true`，11 条 cases）
   并从 `not_migrated` / `keep_ts` 移除；`migrate_calc` 19 → 20（含 `numOrNull` 别名）、calc-engine 导出 19 个
   （18 + finiteOr）；`calcFnMap.spec` 48 → 50 条（ts / wasm 各多 1 条 finiteOr）。
3. **文档计数对齐**：§11 原写「18 个已迁移函数（migrate_calc）」≠ `migrate_calc` 19 项（多了 `numOrNull` 别名，
   calc-engine 未单独导出它、spec 的 `engineFn` 特判借 `engine.num`）→ 已改为「已迁入 calc-engine 的 19 个函数
   （migrate_calc 20 项，numOrNull 是 num 的别名）」；§11.1 web 侧 18 → 19（18 迁移函数 + numOrNull 别名）。
4. **`wasm-load.ts` 的 ESM 分支依赖 cwd 名**：旧 `path.basename(process.cwd()) === 'server'` 一遇到别的工作目录
   就找不到。→ 改为候选锚点：cwd 的 package.json、cwd/server 的 package.json，找到能解析 `@cms/calc` 的为准。

验证：server build ✅ · lint ✅ · `npm test`（1623 + 2 = 1625）✅ · `CMS_CALC_ENGINE=wasm npm test` ✅ ·
dist 下 `activeEngine()==='wasm'` ✅ · 5 个 checker ✅ · `npm run test:int` ✅。
