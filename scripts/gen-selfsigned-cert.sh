#!/usr/bin/env bash
# ============================================================================
# 自签 HTTPS 证书生成（可选 HTTPS · 离线同步 P6）
#
# 用法：
#   bash scripts/gen-selfsigned-cert.sh [输出目录] [主机名或IP]
#   例：bash scripts/gen-selfsigned-cert.sh /volume1/docker/cms/certs 192.168.1.10
#
# 生成两个文件（就是 nginx 需要的两个）：
#   <输出目录>/fullchain.pem   证书
#   <输出目录>/privkey.pem     私钥
#
# 然后在 .env 里设（容器内路径 = /certs 卷）：
#   CMS_TLS_DIR=/volume1/docker/cms/certs
#   CMS_TLS_CERT=/certs/fullchain.pem
#   CMS_TLS_KEY=/certs/privkey.pem
#   CMS_HTTPS_PORT=9443
# docker compose up -d 后访问 https://<主机>:9443 。
#
# ⚠ 自签证书浏览器会提示「不受信任」（点继续即可）；正式对外请用 Let's Encrypt / NAS 自带证书，
#   或继续用 NAS 反向代理终止 TLS（记得传 X-Forwarded-Proto: https，见 README）。
# ============================================================================
set -euo pipefail

OUT="${1:-./certs}"
HOST="${2:-localhost}"

mkdir -p "$OUT"

# -addext subjectAltName：现代浏览器只认 SAN，不认 CN（只写 CN 会报 NET::ERR_CERT_COMMON_NAME_INVALID）。
# IP:127.0.0.1 + DNS:localhost 总是带上，避免本机自检时主机名不匹配。
openssl req -x509 -newkey rsa:2048 -sha256 -days 825 -nodes \
  -keyout "$OUT/privkey.pem" -out "$OUT/fullchain.pem" \
  -subj "/CN=$HOST" \
  -addext "subjectAltName=DNS:$HOST,DNS:localhost,IP:127.0.0.1"

chmod 600 "$OUT/privkey.pem"
echo "[gen-selfsigned-cert] 已生成：$OUT/fullchain.pem 与 $OUT/privkey.pem（CN=$HOST）"
echo "[gen-selfsigned-cert] 在 .env 里设 CMS_TLS_DIR=$OUT、CMS_TLS_CERT=/certs/fullchain.pem、CMS_TLS_KEY=/certs/privkey.pem 后 docker compose up -d"
