# CMS 桌面客户端（Tauri v2）· 本地独立 + S3 云同步

桌面端**不依赖云端服务器即可独立运行**：

- 启动时打开本地 SQLite（`%APPDATA%\com.cms.contract-management.desktop\cms-local.db`）与本地附件目录（`files/`）；
- 后台线程内嵌启动 `cms-server` 本地 Axum 服务（`127.0.0.1` 随机端口），同源托管嵌入的 `web/dist` 与 `/api/*` 本地接口（本地登录/项目/供应商/合同/附件/权限）；
- 主窗口加载 `http://127.0.0.1:<port>/`，完全本地可用（首次默认管理员：`admin` / `admin123`，可用环境变量 `CMS_LOCAL_ADMIN_PASSWORD` 覆盖）；
- 联网后通过页面「S3 云同步」(`/offline/sync`) 配置任意 **S3 兼容桶**（AWS S3 / MinIO / 阿里云 OSS / 腾讯云 COS，可配 endpoint/region/bucket/accessKey/secretKey/prefix/forcePathStyle），将业务对象、变更日志、附件与快照清单双向同步，多端直接经 S3 协同。

> 旧版离线队列（SQLite outbox）仍保留在 `cms-outbox` / Tauri 命令中供兼容使用；口径见
> [docs/offline-sync-rust-plan.md](../../docs/offline-sync-rust-plan.md)。

## 目录

```
desktop/
├── package.json                # npm 脚本（tauri dev；安装包仅在 GitHub Actions 构建）
├── README.md
└── src-tauri/
    ├── Cargo.toml              # crate cms-desktop（lib: cms_desktop_lib）
    ├── build.rs                # tauri_build::build()
    ├── tauri.conf.json         # 窗口 / frontendDist=../../web/dist / devUrl=5173
    ├── capabilities/default.json
    ├── icons/                  # 从 web/public/icons/icon-512.png 生成（tauri icon）
    └── src/
        ├── main.rs             # 调 cms_desktop_lib::run()
        ├── lib.rs              # Tauri 命令：desktop_info / outbox_*
        └── platform.rs         # PlatformAdapter（Windows 已实现，macOS 接口占位）

> 本地离线队列实现已抽离至共享 workspace crate [`rust/cms-outbox`](../../rust/cms-outbox)，
> 桌面端与未来 HarmonyOS/FFI 共用同一份 SQLite 表结构与状态机。
> 多平台边界：Windows 当前构建 NSIS 安装包；macOS 仅保留 `PlatformAdapter` 接口；HarmonyOS 由 `rust/cms-ffi` 预留 C-ABI。
```

## 常用命令

```bash
cd desktop
npm install                     # 装 @tauri-apps/cli（第一次）
npm run dev                     # tauri dev（需 web 的 vite 起在 :5173；beforeDevCommand 已配）

# 安装包不在本地构建：请在 GitHub Actions 运行 Build Rust Desktop Installer 下载产物

cd desktop/src-tauri
cargo test                      # 本地队列纯函数 + SQLite 内存库单测（无 webview）
cargo check                     # 先不打包，只验 Rust 编译
```

- **先决**：Rust 工具链（本机 x86_64-pc-windows-gnu，见 docs/rust-wasm-toolchain.md）、
  WebView2 Runtime（Win10/11 自带 Edge 即有）、Node ≥ 22。
- 首次 `cargo check` 要下载 tauri 依赖（377 crates，本机实测慢网络 ~14 分钟，之后走本地缓存）。

## 本地独立模式 + S3 同步

- 本地数据库：`%APPDATA%\com.cms.contract-management.desktop\cms-local.db`（可用 `CMS_LOCAL_DB` 覆盖）
- 本地附件目录：`%APPDATA%\com.cms.contract-management.desktop\files`（可用 `CMS_LOCAL_FILES_DIR` 覆盖）
- S3 配置与状态接口：`GET/PUT /api/local/s3/config`、`POST /api/local/s3/test`、`POST /api/local/sync/run`、`GET /api/local/sync/status`
- S3 桶内布局（前缀默认 `cms/v1`）：
  - `objects/<entityType>/<id>.json` 业务对象（项目/供应商/合同，含版本号与软删除）
  - `files/<storageKey>` 附件二进制
  - `changes/<deviceId>/<ts>-<entityType>-<id>.json` 变更日志
  - `conflicts/<ts>-<entityType>-<id>.json` 冲突记录
  - `manifest.json` 快照清单

## 本地离线队列（`offline_queue.rs`）

| 函数 | 语义 |
|---|---|
| `normalize_op` | 只认 UPDATE / CREATE / DELETE（大小写不敏感），其他 → None |
| `make_idempotency_key(deviceId, entityType, entityId, nonce)` | 幂等键（本地生成） |
| `order_pending(list)` | 待发按 clientAt 升序（同刻按 id） |
| `local_status_for(server_status)` | 回执 → 本地：APPLIED/CONFLICT → SENT，其余 → FAILED |
| `summarize(list)` | 待发/已发/失败 计数 |
| `Outbox` | SQLite 表 `outbox_intent`：enqueue（同幂等键忽略）/ list_all / list_pending / mark_result / mark_failed / retry / summary |

状态机：`PENDING → SENT（APPlied/CONFLICT）` 或 `PENDING → FAILED（REJECTED/SUPERSEDED/网络失败）`，
FAILED 可 `retry` 回 PENDING。

## 暴露给前端的 Tauri 命令（invoke）

`desktop_info` · `outbox_enqueue` · `outbox_list` · `outbox_pending` · `outbox_summary` ·
`outbox_mark_result` · `outbox_mark_failed` · `outbox_retry`

本地库路径：`%APPDATA%\com.cms.contract-management.desktop\cms-outbox.db`（可用 `CMS_OUTBOX_PATH` 覆盖）。
设备 id：`CMS_DEVICE_ID` 环境变量，缺省 `<COMPUTERNAME>-desktop`。

## 桌面端 outbox UI（P7）

- 页面 `/offline/outbox`（`web/src/pages/OfflineOutbox.tsx`，「离线队列」菜单，权限 `offline:view`）：统计卡（待发/已发/失败）+ outbox 列表 + 立即同步 / 重试 / 状态筛选。
  浏览器里打开显示「仅桌面客户端可用」；只有 Tauri 桌面壳里才 invoke `outbox_*`。
- 顶栏 `OutboxIndicator`（仅 Tauri 显示）：待发数 Badge → 点进离线队列；`window online` 时自动 `syncOutbox()`。
- 进页若 `outbox_summary.pending > 0` 自动 sync 一次。

## 已知边界

- 业务页面「离线写」的入队入口（表单提交 → OutboxDraft → `outbox_enqueue`）尚未接（P7 只交队列视图 + 同步/重试）
- 桌面壳的打包签名（codesign）未做
- HTTPS 已由 P6 处理（`CMS_COOKIE_SECURE` / 可选内建 TLS）

## 常见问题：启动就弹 `msedgewebview2.exe - 应用程序错误`

症状：双击 `cms-desktop.exe` 后弹「应用程序发生异常 unknown software exception (0x80000003)」，随后窗口闪退。

原因多半是**本机 WebView2 Runtime 的某个版本装坏了**（Windows/Edge 自动更新中断：WER 里有 `msedgewebview2setup.exe` 的 EdgeInstallerError）。
`C:\Program Files (x86)\Microsoft\EdgeWebView\Application\` 下会同时留着旧版（好的）与新版（坏的）——WebView2 默认选**最高版本**，于是崩。

怎么确认 / 怎么修：
- 看 `C:\Program Files (x86)\Microsoft\EdgeWebView\Application\` 里有两个版本目录（如 159.0.4402.55 与 159.0.4402.72，后者是当天新建的坏版本）。
- **修复**：设置 → 应用 → Microsoft Edge WebView2 Runtime → 修改 → 修复；或去 microsoft-edge/webview2 下 Evergreen Standalone Installer 重装。
- **临时绕过**（不用修系统）：设环境变量指向好版本目录
  `set WEBVIEW2_BROWSER_EXECUTABLE_FOLDER=C:\Program Files (x86)\Microsoft\EdgeWebView\Application\159.0.4402.55`
  再启动 `cms-desktop.exe`（实测：登录页正常显示）。
- 另：`%LOCALAPPDATA%\com.cms.contract-management.desktop`（WebView2 用户数据）与 `%APPDATA%\com.cms.contract-management.desktop`（cms-outbox.db）要对当前用户可写；不可写时也会在 setup 阶段 panic（`Failed to setup app: 拒绝访问` / `unable to open database file`）。
