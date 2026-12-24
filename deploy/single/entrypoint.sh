#!/usr/bin/env sh
set -e

# 显式迁移（Prisma _prisma_migrations 桥接，已执行迁移 0 重跑）
/usr/local/bin/cms-admin migrate

# 确保附件目录与对象存储就绪
/usr/local/bin/cms-admin init-storage || echo "[entrypoint] 警告：init-storage 探活未通过，后端将按需重试" >&2

# 启动纯 Rust 后端（单进程托管 API + 前端静态文件）
exec /usr/local/bin/cms-server
