#!/usr/bin/env bash
#
# 在 Windows（Git Bash）上安装 Docker Desktop + WSL2 后端，并可选拉起本仓库容器栈。
# 全程纯 Bash + 系统原生命令（dism/wsl/winget），仅使用 Git Bash 执行。
#
# 用法（以管理员身份打开 Git Bash）：
#   bash scripts/install-docker.sh
#
# 说明：
#   - 启用 WSL2 / 虚拟机平台、安装 Docker Desktop 需要管理员权限；
#   - 若本次新启用了 Windows 功能，需重启一次后 Docker 才能正常启动；
#   - 若仓库根目录缺少填写完整的 .env（POSTGRES_PASSWORD / JWT_SECRET），会跳过自动 up。

set -euo pipefail

# 防止 Git Bash (MSYS2) 把 /online 等参数自动转换成 Windows 路径
export MSYS_NO_PATHCONV=1

is_windows() {
    case "${OSTYPE:-}" in
        msys*|cygwin*|win32*) return 0 ;;
    esac
    case "$(uname -s 2>/dev/null || true)" in
        MINGW*|MSYS*|CYGWIN*) return 0 ;;
        *) return 1 ;;
    esac
}

# ---------- 0. 管理员自检 ----------
echo "==> [0/4] 检查管理员权限..."
if is_windows; then
    if ! net session >/dev/null 2>&1; then
        echo "[错误] 请以管理员身份运行本脚本。" >&2
        echo "请右键「终端」或「Git Bash」选择以管理员身份运行，再执行：" >&2
        echo "  bash scripts/install-docker.sh" >&2
        exit 1
    fi
    echo "[OK] 已确认为管理员。"
else
    if [ "$(id -u)" -ne 0 ] && ! sudo -n true 2>/dev/null; then
        echo "[提示] 当前非 root 且无免密 sudo，若需安装系统包可能提示输入密码。"
    fi
fi

# ---------- 1. 启用 WSL2 + 虚拟机平台（仅 Windows） ----------
if is_windows; then
    echo "==> [1/4] 启用 WSL2 与虚拟机平台特性..."
    dism_rc=0
    dism.exe /online /enable-feature /featurename:Microsoft-Windows-Subsystem-Linux /all /norestart >/dev/null || dism_rc=$?
    dism_vm_rc=0
    dism.exe /online /enable-feature /featurename:VirtualMachinePlatform /all /norestart >/dev/null || dism_vm_rc=$?

    # DISM 0=成功, 3010=成功但需重启, -2146498543 (0x800F0805 已启用/无需操作视版本而定)
    wsl_update_rc=0
    wsl.exe --update >/dev/null 2>&1 || wsl_update_rc=$?
    wsl_ver_rc=0
    wsl.exe --set-default-version 2 >/dev/null 2>&1 || wsl_ver_rc=$?

    if [ "$dism_rc" -ne 0 ] && [ "$dism_rc" -ne 3010 ] || [ "$dism_vm_rc" -ne 0 ] && [ "$dism_vm_rc" -ne 3010 ]; then
        echo "[警告] DISM 返回码异常（WSL=$dism_rc, VMPlatform=$dism_vm_rc）。请确认 BIOS 已开启虚拟化。" >&2
    else
        echo "[OK] WSL2 与虚拟机平台特性已启用（如本次新启用，需重启一次）。"
    fi
    if [ "$wsl_update_rc" -ne 0 ] || [ "$wsl_ver_rc" -ne 0 ]; then
        echo "[提示] wsl --update / --set-default-version 返回非零（update=$wsl_update_rc, version=$wsl_ver_rc），Docker 首次启动时若提示更新 WSL 内核，请按引导处理。"
    fi

    # ---------- 2. 安装 Docker Desktop ----------
    echo "==> [2/4] 检查 / 安装 Docker Desktop..."
    pf_unix="$(cygpath -u "${ProgramFiles:-C:\\Program Files}" 2>/dev/null || echo '/c/Program Files')"
    docker_desktop_exe="$pf_unix/Docker/Docker/Docker Desktop.exe"
    docker_bin_dir="$pf_unix/Docker/Docker/resources/bin"

    if [ -f "$docker_desktop_exe" ]; then
        echo "[OK] 已检测到 Docker Desktop，跳过 winget 安装。"
    elif command -v winget >/dev/null 2>&1 || command -v winget.exe >/dev/null 2>&1; then
        winget_rc=0
        winget.exe install Docker.DockerDesktop --silent --accept-package-agreements --accept-source-agreements --disable-interactivity || winget_rc=$?
        if [ "$winget_rc" -ne 0 ] && [ ! -f "$docker_desktop_exe" ]; then
            echo "[警告] winget 安装返回非零（$winget_rc），若已安装可忽略；否则请手动从 https://www.docker.com/products/docker-desktop 安装。" >&2
        else
            echo "[OK] Docker Desktop 安装步骤完成。"
        fi
    else
        echo "[警告] 未找到 winget，请手动从 https://www.docker.com/products/docker-desktop 下载安装 Docker Desktop。" >&2
    fi

    # 将 Docker CLI 目录加入当前会话 PATH（安装器写入的 PATH 不会自动刷新到当前 Bash）
    case ":$PATH:" in
        *":$docker_bin_dir:"*) ;;
        *) [ -d "$docker_bin_dir" ] && export PATH="$docker_bin_dir:$PATH" ;;
    esac

    # ---------- 3. 等待 Docker 守护进程就绪 ----------
    echo "==> [3/4] 等待 Docker 守护进程就绪（最多 5 分钟）..."
    if [ -f "$docker_desktop_exe" ] && ! tasklist //FI "IMAGENAME eq Docker Desktop.exe" 2>/dev/null | grep -qi "Docker Desktop.exe"; then
        echo "正在启动 Docker Desktop..."
        (nohup "$docker_desktop_exe" >/dev/null 2>&1 &) || true
    elif [ ! -f "$docker_desktop_exe" ]; then
        echo "[提示] 未找到 Docker Desktop 可执行文件，请手动安装并启动。"
    fi
else
    echo "==> [1/4] 非 Windows 系统，跳过 WSL2 特性启用。"
    echo "==> [2/4] 非 Windows 系统，跳过 Docker Desktop winget 安装。"
    echo "==> [3/4] 检查 Docker 守护进程..."
fi

if ! command -v docker >/dev/null 2>&1; then
    echo "[提示] 当前 PATH 中找不到 docker 命令，请先安装/启动 Docker 后重新运行本脚本。" >&2
    exit 0
fi

ready=false
for _ in $(seq 1 60); do
    if docker info >/dev/null 2>&1; then
        ready=true
        break
    fi
    sleep 5
done

if [ "$ready" != true ]; then
    echo "[提示] Docker 守护进程尚未就绪。请确认 Docker Desktop 已启动（已勾选 WSL 2 based engine）且系统已重启，稍后重新运行本脚本。" >&2
    exit 0
fi
echo "[OK] Docker 守护进程已就绪：$(docker --version 2>/dev/null || echo 'docker ready')"

# ---------- 4. 拉起本仓库容器栈（docker-compose.yml，需先配置 .env） ----------
script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/.." && pwd)"
compose_file="$repo_root/docker-compose.yml"
env_file="$repo_root/.env"

if [ ! -f "$compose_file" ]; then
    echo "[提示] 未找到 docker-compose.yml，跳过启动。"
    exit 0
fi

env_ready=false
if [ -f "$env_file" ]; then
    if grep -Eq '^[[:space:]]*POSTGRES_PASSWORD[[:space:]]*=[[:space:]]*[^[:space:]]+' "$env_file" \
        && grep -Eq '^[[:space:]]*JWT_SECRET[[:space:]]*=[[:space:]]*[^[:space:]]+' "$env_file"; then
        env_ready=true
    fi
fi

if [ "$env_ready" != true ]; then
    echo "[4/4] 检测到 docker-compose.yml，但 .env 不存在或未填写 POSTGRES_PASSWORD / JWT_SECRET，已跳过自动启动。"
    echo "      请先复制 .env.example 为 .env 并填写密钥"
    echo "      （Windows 本机部署时，把 PGDATA_DIR / DATA_DIR / MINIO_DATA_DIR 改为本机磁盘路径，不要用默认 NAS 的 /volume1/...），"
    echo "      然后在仓库根目录执行：docker compose up -d"
    exit 0
fi

echo "==> [4/4] 在 $repo_root 校验并启动容器栈..."
(
    cd "$repo_root"
    if ! docker compose config --quiet 2>/dev/null; then
        echo "[错误] docker compose 配置校验失败。请检查 .env 与数据挂载目录（Windows 下请改为本机路径，勿用默认 /volume1/...）。" >&2
        exit 1
    fi
    docker compose up -d
)
echo "[OK] 容器栈已启动。可用 'docker compose ps' 查看状态。"
