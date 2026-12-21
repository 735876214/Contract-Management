#!/usr/bin/env bash
# 必须用 bash：node:20-slim 的 /bin/sh 指向 dash，不支持 `wait -n`，
# 之前用 #!/bin/sh 会导致脚本启动即因 "Illegal option -n" 报错退出，容器起不来。
set -e

cd /app/server

# 1) 数据库结构同步（PostgreSQL，应用 migrations 目录下的迁移；空库则自动建表）
#    ⚠️ 不再在启动时跑 `prisma generate`：镜像构建阶段（backend-proddeps）已生成好 client，
#    启动时重生会覆盖镜像内已瘦身的产物（重新拉引擎/写 edge/wasm 文件），既鼓胀可写层又依赖网络。
#    下方判断只是安全网：万一镜像里 client 缺失才临时生成（正常镜像永不触发）。
if [ ! -f node_modules/.prisma/client/index.js ]; then
  ./node_modules/.bin/prisma generate
fi
./node_modules/.bin/prisma migrate deploy

# 2) 确保上传目录存在（给默认值，避免环境变量缺失时 mkdir 空串报错）
#    STORAGE_DRIVER=minio 时这一目录不再承载附件（对象在桶里），建空目录无害、留着兼容回退。
mkdir -p "${UPLOAD_DIR:-/data/uploads}"

# 2.5) 可选 HTTPS（离线同步 P6）：nginx.conf 里有一行 `include /tmp/nginx/cms-tls-listen.conf;`。
#   这里按是否给了证书生成这个片段：给了 → 追加 `listen 8443 ssl` + 证书（同一 server 块，所有
#   location / 安全头复用，不重复一份）；没给 → 空文件（= 只有 8080 明文 HTTP，行为与之前完全一致）。
#   ⚠ 同一 server 块内 `listen 8443 ssl` 时 nginx 的 $scheme 就是 https → proxy_set_header
#   X-Forwarded-Proto $scheme → 后端 decideCookieSecure 按请求协议判定为 true（Secure）✅
ls /tmp/nginx >/dev/null 2>&1 || mkdir -p /tmp/nginx
TLS_LISTEN_CONF=/tmp/nginx/cms-tls-listen.conf
: > "$TLS_LISTEN_CONF"
if [ -n "${CMS_TLS_CERT:-}" ] || [ -n "${CMS_TLS_KEY:-}" ]; then
  if [ -n "${CMS_TLS_CERT:-}" ] && [ -n "${CMS_TLS_KEY:-}" ] && [ -f "${CMS_TLS_CERT}" ] && [ -f "${CMS_TLS_KEY}" ]; then
    {
      echo "listen 8443 ssl;"
      echo "ssl_certificate ${CMS_TLS_CERT};"
      echo "ssl_certificate_key ${CMS_TLS_KEY};"
      echo "ssl_protocols TLSv1.2 TLSv1.3;"
    } > "$TLS_LISTEN_CONF"
    echo "[start] 已启用 HTTPS：nginx 监听 8443（证书 $CMS_TLS_CERT）"
  else
    echo "[start] ⚠ CMS_TLS_CERT/CMS_TLS_KEY 不完整或文件不存在 → 不启用 HTTPS（继续 8080 明文 HTTP）" >&2
  fi
fi

# 3) 后端后台启动
node dist/src/main &
NODE_PID=$!

# 4) nginx 前台托管前端 + 反代 /api（作为容器存活锚点）
/usr/sbin/nginx -g 'daemon off;' &
NGINX_PID=$!

stop_all() {
  kill -TERM "$NODE_PID" "$NGINX_PID" 2>/dev/null || true
}

# 收到停止信号：优雅退出（143 = 128 + SIGTERM），不会被 restart 策略视为异常崩溃
trap 'stop_all; exit 143' INT TERM

# 任一进程退出则整体退出，交由 restart 策略自愈
# 用 `|| STATUS=$?` 而不是裸 wait：set -e 下 wait 返回非 0 会直接终止脚本，
# 导致下面的 stop_all 收不到尾、子进程被留在半死状态。
STATUS=0
wait -n "$NODE_PID" "$NGINX_PID" || STATUS=$?

stop_all
exit $(( STATUS == 0 ? 1 : STATUS ))
