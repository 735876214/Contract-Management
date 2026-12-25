#!/usr/bin/env sh
set -e

# 1. 显式迁移（Prisma _prisma_migrations 桥接 + 事务原子执行，已执行迁移 0 重跑）
/usr/local/bin/cms-admin migrate

# 2. 幂等 Seed（空库首次启动创建 admin、权限目录、内置角色、字典与系统参数；已初始化库不重复创建）
/usr/local/bin/cms-admin seed

# 3. 确保附件目录与对象存储就绪（探活失败直接退出，避免带病启动造成写入丢失）
/usr/local/bin/cms-admin init-storage

# 4. 启动纯 Rust 后端（单进程托管 API + 前端静态文件）
exec /usr/local/bin/cms-server
