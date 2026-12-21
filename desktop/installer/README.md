# 直接 NSIS 打包（不经过 Tauri CLI / WiX）

当 `tauri build`（或 `--bundles msi`）因 WiX 下载/CLI 依赖不可用而无法打包时，可用本目录脚本直接以
`cargo build --release` + 本机 `makensis` 编译 Windows 安装包。

## 文件

- `cms-desktop.nsi`：NSIS 安装脚本（简体中文界面、安装/卸载、开始菜单与桌面快捷方式、卸载注册表项）。
- `build-installer.ps1`：一键流程：`web` 构建 → `cargo build --release` → `makensis`。
- `dist/CMS-Contract-Management_1.0.0_x64-setup.exe`：产物。

## 用法

```powershell
# 完整构建（前端 + Rust release + NSIS）
powershell -NoProfile -ExecutionPolicy Bypass -File desktop\installer\build-installer.ps1

# 已构建过前端 / Rust release 时，仅重打安装包
powershell -NoProfile -ExecutionPolicy Bypass -File desktop\installer\build-installer.ps1 -SkipWebBuild -SkipCargoBuild
```

`makensis` 查找顺序：环境变量 `%LOCALAPPDATA%\tauri\NSIS-*\makensis.exe`（Tauri 缓存）→ `PATH` → `C:\Program Files (x86)\NSIS\makensis.exe`。

## 安装行为

- 安装目录：`%LOCALAPPDATA%\Programs\CMS-Contract-Management`（当前用户，无需管理员权限）。
- 安装文件：`cms-desktop.exe` + `uninstall.exe`（GNU 工具链构建时会一并打包 `WebView2Loader.dll`；MSVC 工具链为静态链接，无需该 DLL）。
- 开始菜单：`CMS 合同管理\CMS 合同管理.lnk`、`卸载 CMS 合同管理.lnk`。
- 桌面快捷方式：`CMS 合同管理.lnk`。
- 卸载信息写入：`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\com.cms.contract-management.desktop`。
- 依赖系统 WebView2 Runtime（Win10/11 自带 Edge 即具备；本脚本不内置离线 WebView2 引导器）。
