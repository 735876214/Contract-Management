-- 离线同步冲突中心（P3，2026-12-20）：新增权限码 offline:view（看冲突列表/详情、裁决冲突）。
-- 目录单一事实源：server/src/constants/permissions.ts。
-- 存量角色补授权：按 Role.code 给 项目管理员 / 普通员工 各授一条（超级管理员走 isSuperAdmin 直通，无需授权行）。
-- 幂等：ON CONFLICT DO NOTHING（重复执行不报错）。

-- 1) 新权限码
INSERT INTO "Permission" ("id", "code", "name", "module", "createdAt")
VALUES (gen_random_uuid()::text, 'offline:view', '查看离线同步冲突', '离线同步', now())
ON CONFLICT ("code") DO NOTHING;

-- 2) 存量角色补授权（只认 Role.code，不按角色名）
INSERT INTO "RolePermission" ("id", "roleId", "permissionId")
SELECT gen_random_uuid()::text, r."id", p."id"
FROM "Role" r
JOIN "Permission" p ON p."code" = 'offline:view'
WHERE r."code" IN ('PROJECT_MANAGER', 'STAFF')
ON CONFLICT ("roleId", "permissionId") DO NOTHING;
