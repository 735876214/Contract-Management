# 桌面端多平台架构（Windows 优先实现，macOS / HarmonyOS 接口预留）

## 分层

```
┌─────────────────────────────────────────────────────────────────────┐
│ 表现层  web/dist（React + AntD）  ·  同源加载自内嵌本地服务          │
├─────────────────────────────────────────────────────────────────────┤
│ 桌面壳  desktop/ (Tauri v2 · Windows)                               │
│   · 单实例 / 系统托盘 / 关闭最小化到托盘 / 开机自启（HKCU Run）      │
│   · PlatformAdapter（platform.rs）：设备 ID / 数据目录 / 文件管理器   │
│   · 内嵌启动 cms-server（127.0.0.1 随机端口）+ 主窗口加载本地 URL    │
├─────────────────────────────────────────────────────────────────────┤
│ 本地服务  rust/cms-server（local 模块 · SQLite + Axum）              │
│   · 认证 / 项目 / 供应商 / 合同 / 附件 / 备份 / S3 配置与触发同步    │
│   · secret.rs：Windows DPAPI 加密存储 S3 SecretKey（macOS/HarmonyOS 预留接口）│
├─────────────────────────────────────────────────────────────────────┤
│ 跨平台核心（可被 macOS / HarmonyOS / 服务端直接复用）                │
│   · cms-sync-core：同步对象协议、桶键布局、合并判定（零网络/零 DB）  │
│   · cms-s3：SigV4 通用 S3 客户端（native-tls → Windows SChannel）    │
│   · cms-offline：冲突/时钟判定内核     · cms-outbox：本地 outbox     │
│   · cms-domain / cms-calc / cms-csv：统一 DTO 与计算引擎             │
├─────────────────────────────────────────────────────────────────────┤
│ 平台 FFI  rust/cms-ffi（C-ABI，HarmonyOS NAPI / macOS Swift 预留）   │
│   · cms_outbox_* / cms_offline_* / cms_sync_decide_merge / cms_sync_object_key │
└─────────────────────────────────────────────────────────────────────┘
```

## Windows 本地能力（已实现）

| 能力 | 实现位置 |
|---|---|
| 独立运行（无需云端服务器） | `cms-server` 本地 SQLite 模式 + Tauri `spawn_local_server` |
| 同源前端托管 | `cms-server` feature `embed-web`（rust-embed 嵌入 `web/dist`） |
| 单实例 | `tauri-plugin-single-instance`，二次启动唤醒已有主窗口 |
| 系统托盘 | 显示主窗口 / 打开本地数据目录 / 开机自启 / 退出 |
| 关闭最小化到托盘 | `WindowEvent::CloseRequested` 拦截隐藏，托盘「退出」真正退出 |
| 开机自启 | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`（`winreg`） |
| S3 密钥保护 | Windows DPAPI（`CryptProtectData`/`CryptUnprotectData`） |
| 云同步 HTTPS | `reqwest` `native-tls`（Windows SChannel），支持 AWS S3 / MinIO / OSS / COS |
| 本地备份 | `POST /api/local/backup`：`VACUUM INTO` 一致性快照 + 附件复制到 `backups/backup-<ts>/` |
| 安装包体验 | 仅 GitHub Actions 构建 NSIS（简体中文、快捷方式/卸载项、WebView2 Bootstrapper），本地不打包 |

## macOS 预留（本轮不构建）

- 平台适配：`desktop/src-tauri/src/platform.rs` 的 `MacosPlatform` 占位；待实现 `NSWorkspace` 打开目录、
  `~/Library/LaunchAgents` 开机自启、`NSUserNotification`/通知中心。
- 构建目标：macOS 主机上 `tauri build --target universal-apple-darwin`；`cms-s3` 的 `native-tls` 自动走 SecureTransport。
- 密钥保护：在 `cms-server/src/local/secret.rs` 增加 `keychain` 分支（`dpapi:` → `keychain:`）。

## HarmonyOS 预留（本轮不构建）

- 纯逻辑内核：`cms-sync-core`（零网络/零数据库）+ `cms-offline` + `cms-outbox` 可通过 `cms-ffi` 暴露 C-ABI，
  与 Windows 端保持同一套桶键布局与合并规则（`cms_sync_decide_merge` / `cms_sync_object_key`）。
- 网络层：HarmonyOS 侧可用 `cms-s3`（Rust 编译到 `aarch64-unknown-linux-ohos`）或在 ArkTS 侧实现 S3 签名；
  协议字段完全由 `cms-sync-core` 定义。
- 壳与 UI：`harmony/entry`（DevEco Studio）加载 ArkWeb 复用 `web/dist`，或原生 ArkUI 调 `cms-ffi` NAPI；
  密钥存储接 HarmonyOS Asset Store（对应 `secret.rs` 的 `asset:` 分支）。
- 现有 `cms-ffi` 已提供 `cms_ffi_abi_version`、outbox、offline judge、sync merge/key 的 C-ABI 与 `ohos` feature 占位。
