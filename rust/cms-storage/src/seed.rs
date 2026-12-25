//! 纯 Rust 幂等 Seed：空库创建 admin（生产缺口令拒绝播种，非生产随机口令只打印一次）、默认项目、字典与系统参数。

use chrono::Utc;
use serde::Deserialize;
use sqlx::postgres::PgPool;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DictTypeSeed {
    code: String,
    name: String,
    remark: Option<String>,
    sort: i32,
    status: i32,
    is_system: bool,
    scope: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DictItemSeed {
    type_code: String,
    item_code: String,
    item_name: String,
    sort_order: i32,
    status: i32,
    color: Option<String>,
    remark: Option<String>,
    ext_field1: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SysParamSeed {
    key: String,
    value: Option<String>,
    remark: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SeedBundle {
    #[serde(rename = "dictTypes")]
    dict_types: Vec<DictTypeSeed>,
    #[serde(rename = "dictItems")]
    dict_items: Vec<DictItemSeed>,
    #[serde(rename = "sysParams")]
    sys_params: Vec<SysParamSeed>,
}

#[derive(Debug, Deserialize)]
struct PermSeed {
    code: String,
    name: String,
    module: String,
}

pub async fn seed_postgres(pool: &PgPool) -> Result<Vec<String>, String> {
    let mut logs = Vec::new();
    let mut tx = pool.begin().await.map_err(|e| format!("开启 Seed 事务失败: {}", e))?;
    sqlx::query("SELECT pg_advisory_xact_lock(854412)")
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("获取 Seed 咨询锁失败: {}", e))?;

    // 0. 权限目录与内置角色（每次幂等 upsert，保证 Role/Permission/RolePermission 完整）
    let perms: Vec<PermSeed> = serde_json::from_str(include_str!("permissions-seed.json"))
        .map_err(|e| format!("解析内嵌 permissions-seed 失败: {}", e))?;
    for p in &perms {
        sqlx::query(
            r#"INSERT INTO "Permission" (id, code, name, module, "createdAt")
               VALUES ($1, $2, $3, $4, CURRENT_TIMESTAMP)
               ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name, module = EXCLUDED.module"#,
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&p.code)
        .bind(&p.name)
        .bind(&p.module)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Seed Permission {} 失败: {}", p.code, e))?;
    }

    let builtin_roles = [
        ("SUPER_ADMIN", "超级管理员", "拥有全部权限"),
        ("PROJECT_MANAGER", "项目管理员", "项目管理"),
        ("STAFF", "普通员工", "基础录入与查看"),
    ];
    for (code, name, remark) in builtin_roles {
        sqlx::query(
            r#"INSERT INTO "Role" (id, code, name, remark, status, "createdAt", "updatedAt")
               VALUES ($1, $2, $3, $4, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
               ON CONFLICT (code) DO NOTHING"#,
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(code).bind(name).bind(remark)
        .execute(&mut *tx).await
        .map_err(|e| format!("Seed Role {} 失败: {}", code, e))?;
    }

    // 角色权限映射：SUPER_ADMIN=全部；PROJECT_MANAGER=非 system: 全部；STAFF=全部 :view + ai:use
    sqlx::query(
        r#"INSERT INTO "RolePermission" (id, "roleId", "permissionId")
           SELECT gen_random_uuid()::text, r.id, p.id FROM "Role" r CROSS JOIN "Permission" p
           WHERE r.code = 'SUPER_ADMIN' AND NOT EXISTS (SELECT 1 FROM "RolePermission" rp WHERE rp."roleId"=r.id AND rp."permissionId"=p.id)"#,
    ).execute(&mut *tx).await.map_err(|e| format!("Seed SUPER_ADMIN RolePermission 失败: {}", e))?;

    sqlx::query(
        r#"INSERT INTO "RolePermission" (id, "roleId", "permissionId")
           SELECT gen_random_uuid()::text, r.id, p.id FROM "Role" r CROSS JOIN "Permission" p
           WHERE r.code = 'PROJECT_MANAGER' AND p.code NOT LIKE 'system:%' AND NOT EXISTS (SELECT 1 FROM "RolePermission" rp WHERE rp."roleId"=r.id AND rp."permissionId"=p.id)"#,
    ).execute(&mut *tx).await.map_err(|e| format!("Seed PROJECT_MANAGER RolePermission 失败: {}", e))?;

    sqlx::query(
        r#"INSERT INTO "RolePermission" (id, "roleId", "permissionId")
           SELECT gen_random_uuid()::text, r.id, p.id FROM "Role" r CROSS JOIN "Permission" p
           WHERE r.code = 'STAFF' AND (right(p.code, 5) = ':view' OR p.code = 'ai:use') AND NOT EXISTS (SELECT 1 FROM "RolePermission" rp WHERE rp."roleId"=r.id AND rp."permissionId"=p.id)"#,
    ).execute(&mut *tx).await.map_err(|e| format!("Seed STAFF RolePermission 失败: {}", e))?;

    // 内置示例条款（与原 Prisma seed 对齐）
    let clauses = [
        ("clause-sample-technical", "技术标准条款", "technical", 1),
        ("clause-sample-quality", "质量验收与质保条款", "quality", 2),
        ("clause-sample-payment", "付款方式条款", "payment", 3),
        ("clause-sample-acceptance", "验收标准条款", "acceptance", 4),
    ];
    for (cid, title, ctype, sort) in clauses {
        sqlx::query(
            r#"INSERT INTO "Clause" (id, title, content, "categoryCode", type, "sortOrder", status, "createdAt", "updatedAt")
               SELECT $1, $2, '', $3, $3, $4, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
               WHERE NOT EXISTS (SELECT 1 FROM "Clause" WHERE id=$1 OR title=$2)"#,
        )
        .bind(cid).bind(title).bind(ctype).bind(sort as i32)
        .execute(&mut *tx).await
        .map_err(|e| format!("Seed Clause {} 失败: {}", cid, e))?;
    }

    let user_count: i64 = sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "User""#)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| format!("查询用户数量失败: {}", e))?;

    if user_count == 0 {
        let username = std::env::var("DEFAULT_ADMIN_USERNAME").unwrap_or_else(|_| "admin".into());
        let env_pw = std::env::var("DEFAULT_ADMIN_PASSWORD").unwrap_or_default().trim().to_string();
        let is_prod = std::env::var("NODE_ENV").unwrap_or_default().eq_ignore_ascii_case("production");
        if is_prod && env_pw.is_empty() {
            logs.push("[seed] 拒绝创建默认管理员：生产环境未设置 DEFAULT_ADMIN_PASSWORD".into());
        } else {
            let generated = env_pw.is_empty();
            let password = if generated {
                format!("{}{}", uuid::Uuid::new_v4().simple(), &uuid::Uuid::new_v4().simple().to_string()[..8])
            } else {
                env_pw
            };
            let hash = bcrypt::hash(&password, 10).map_err(|e| format!("bcrypt 哈希失败: {}", e))?;
            let uid = uuid::Uuid::new_v4().to_string();
            sqlx::query(
                r#"INSERT INTO "User" (id, username, password, "realName", status, "isSuperAdmin", "tokenVersion", "createdAt", "updatedAt")
                   VALUES ($1, $2, $3, '超级管理员', 1, true, 0, $4, $4)"#,
            )
            .bind(&uid)
            .bind(&username)
            .bind(&hash)
            .bind(Utc::now().naive_utc())
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("创建默认管理员失败: {}", e))?;
            if generated {
                logs.push(format!("[seed] 已生成随机管理员口令（仅此一次显示）: username={} password={}", username, password));
            }
        }
    }

    let proj_count: i64 = sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "Project""#)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| format!("查询项目数量失败: {}", e))?;
    if proj_count == 0 {
        let pid = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().naive_utc();
        sqlx::query(
            r#"INSERT INTO "Project" (id, code, name, "nameAbbr", "codeAbbr", description, "createdAt", "updatedAt")
               VALUES ($1, 'DEFAULT', '默认项目', '默认', 'DEFAULT', '系统初始默认项目，可删除后自建项目', $2, $2)"#,
        )
        .bind(&pid)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("创建默认项目失败: {}", e))?;
        let admin_name = std::env::var("DEFAULT_ADMIN_USERNAME").unwrap_or_else(|_| "admin".into());
        let admin: Option<(String,)> = sqlx::query_as(r#"SELECT id FROM "User" WHERE username = $1 LIMIT 1"#)
            .bind(&admin_name)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("查找 admin 失败: {}", e))?;
        if let Some((aid,)) = admin {
            sqlx::query(
                r#"INSERT INTO "ProjectMember" (id, "projectId", "userId", "roleCode", "createdAt")
                   VALUES ($1, $2, $3, 'ADMIN', $4) ON CONFLICT DO NOTHING"#,
            )
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(&pid)
            .bind(&aid)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("添加默认项目成员失败: {}", e))?;
            // 为 admin 绑定内置 SUPER_ADMIN 角色（确保角色权限表一致且无重复）
            sqlx::query(
                r#"INSERT INTO "UserRole" (id, "userId", "roleId")
                   SELECT $1, $2, r.id FROM "Role" r
                   WHERE r.code='SUPER_ADMIN' AND NOT EXISTS (SELECT 1 FROM "UserRole" ur WHERE ur."userId"=$2 AND ur."roleId"=r.id)"#,
            )
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(&aid)
            .execute(&mut *tx)
            .await
            .ok();
        }
    }

    let bundle: SeedBundle = serde_json::from_str(include_str!("seed-data.json"))
        .map_err(|e| format!("解析内嵌 seed-data 失败: {}", e))?;
    let now = Utc::now().naive_utc();
    for t in &bundle.dict_types {
        sqlx::query(
            r#"INSERT INTO "DictType" (id, code, name, remark, sort, status, "isSystem", scope, "createdAt", "updatedAt")
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9) ON CONFLICT (code) DO NOTHING"#,
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&t.code)
        .bind(&t.name)
        .bind(&t.remark)
        .bind(t.sort)
        .bind(t.status)
        .bind(t.is_system)
        .bind(&t.scope)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Seed DictType 失败: {}", e))?;
    }
    for it in &bundle.dict_items {
        sqlx::query(
            r#"INSERT INTO "DictItem" (id, "typeCode", "itemCode", "itemName", "sortOrder", status, color, remark, "extField1", "createdAt", "updatedAt")
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $10) ON CONFLICT ("typeCode", "itemCode") DO NOTHING"#,
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&it.type_code)
        .bind(&it.item_code)
        .bind(&it.item_name)
        .bind(it.sort_order)
        .bind(it.status)
        .bind(&it.color)
        .bind(&it.remark)
        .bind(&it.ext_field1)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Seed DictItem 失败: {}", e))?;
    }
    for p in &bundle.sys_params {
        sqlx::query(
            r#"INSERT INTO "SysParam" (id, key, value, remark, "createdAt", "updatedAt")
               VALUES ($1, $2, $3, $4, $5, $5) ON CONFLICT (key) DO NOTHING"#,
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&p.key)
        .bind(&p.value)
        .bind(&p.remark)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Seed SysParam 失败: {}", e))?;
    }

    tx.commit().await.map_err(|e| format!("提交 Seed 事务失败: {}", e))?;
    Ok(logs)
}
