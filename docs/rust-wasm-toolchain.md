# Rust / WASM 工具链安装说明（本机已装好，供复现与团队参考）

> 目的：为「把纯计算热点（如 CSV 解析、金额求和/舍入）从 TS 迁到 Rust→WASM」准备可编译、可验证的工具链。
> 本机（Windows 11 x64，**无管理员权限**）已按本文装好并端到端验证（Rust→WASM→Node 跑通）。

## 已安装组件与版本
| 组件 | 版本 | 位置 |
|---|---|---|
| rustup | 1.29.3 | `%USERPROFILE%\.cargo\bin` |
| rustc / cargo（**GNU** 工具链，默认） | 1.100.1 | `%USERPROFILE%\.rustup\toolchains\stable-x86_64-pc-windows-gnu` |
| rustc / cargo（MSVC 工具链，保留备用） | 1.100.1 | 同上 `stable-x86_64-pc-windows-msvc` |
| wasm32 目标 | — | `rustup target add wasm32-unknown-unknown` |
| wasm-pack | 0.15.1 | `%USERPROFILE%\.cargo\bin\wasm-pack.exe` |
| mingw-w64（GCC 16.2.0 + ld，作主机链接器） | `BrechtSanders.WinLibs.POSIX.UCRT` | `%LOCALAPPDATA%\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT_*\mingw64\bin` |

## 关键点（都是本机踩过的坑）
1. **为什么用 GNU 而不用默认 MSVC**：本机没装 Visual Studio / Build Tools，缺 `link.exe`；
   MSVC 工具链能编「纯 Rust→WASM」，但 `wasm-pack` 要编 wasm-bindgen 的**过程宏（主机侧）**，
   需要主机 C 链接器 → MSVC 报 `linker link.exe not found`。改用 **GNU 工具链 + mingw-w64 的 gcc/ld** 作主机链接器即可。
2. **crates.io 的 SSL 吊销检查**：Windows schannel 会报 `CRYPT_E_NO_REVOCATION_CHECK`。
   已设用户环境变量 `CARGO_HTTP_CHECK_REVOKE=false`（也可用 `git config --global http.schannelCheckRevoke false`）。
3. **rustup 大文件下载易中断**（本机 rustup 自带下载器下 >20MB 组件会 0 字节卡住）：
   - 处理：用 `curl.exe -L -C -`（支持断点续传）把组件下好，按 **sha256 命名**放进 `~/.rustup/downloads/`，
     再 `rustup toolchain install` 会直接复用缓存、跳过下载。
   - 下载大文件请统一用 `curl.exe -L -C -`（断点续传）或 Bash `curl -L -C -`，避免其他下载器 EOF。
4. **wasm-pack 的 `wasm-opt`（binaryen）**：默认会去 GitHub 下 binaryen，本机下载失败。
   在 `Cargo.toml` 里关闭：
   ```toml
   [package.metadata.wasm-pack.profile.release]
   wasm-opt = false
   ```
   （或先用 `curl.exe` 手动装 binaryen 并放到 PATH。）

## 新建一个 WASM crate 的标准步骤
```bash
cargo new --lib my_crate && cd my_crate
# Cargo.toml: crate-type=["cdylib"]，依赖 wasm-bindgen；并加 wasm-opt=false（见上）
wasm-pack build --target nodejs --release
node -e "import('./pkg/my_crate.js').then(m=>console.log(m.add(2,3)))"   # 验证
```

## 环境变量（已写入用户级，新开终端自动生效）
- PATH 追加：`%USERPROFILE%\.cargo\bin`、`...\mingw64\bin`
- `CARGO_HTTP_CHECK_REVOKE=false`

## 验证结果（本机实测）
- `rustc --version` → 1.100.1；`cargo` 1.100.1；`wasm-pack` 0.15.1；`gcc` 16.2.0
- 主机 exe 编译运行 OK；`wasm-pack build` 产出 `*.wasm + JS glue + d.ts` OK；Node 调用 wasm `add(2,3)=5` OK。
