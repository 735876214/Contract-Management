use clap::{Parser, Subcommand};
use cms_s3::S3Config;
use cms_storage::attachment::{AttachmentStorage, LocalFsStorage, MetaDb, S3Storage};
use cms_storage::backup::{backup_all, restore_attachments, restore_db_from_snapshot};
use cms_storage::{migrate_postgres, seed_postgres};
use sqlx::postgres::PgPool;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

mod cert;
mod checks;

#[derive(Parser)]
#[command(name = "cms-admin", version = "1.4.0", about = "CMS 纯 Rust 运维管理工具")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// 执行数据库结构迁移（兼容 Prisma `_prisma_migrations` checksum 桥接 + `cms_*` 增量迁移）
    Migrate,
    /// 空库幂等 Seed（默认管理员、默认项目、字典与系统参数）
    Seed,
    /// 初始化附件存储目录或 S3/MinIO 桶及权限自检
    InitStorage,
    /// 校验 DB 元数据与附件存储一致性（缺失/大小/checksum/孤儿对象）
    VerifyAttachments {
        /// 全量重算文件 SHA-256
        #[arg(long)]
        deep: bool,
    },
    /// 备份数据库快照与附件到指定目录（含 backup-manifest.json 哈希绑定）
    Backup {
        #[arg(long)]
        out: PathBuf,
    },
    /// 从备份目录恢复附件并强制执行 `verify-attachments --deep` 校验（加 `--restore-db` 同时恢复 DB 快照）
    Restore {
        #[arg(long = "from")]
        from: PathBuf,
        #[arg(long = "restore-db")]
        restore_db: bool,
    },
    /// HTTP 健康自检（默认探测 `http://127.0.0.1:${PORT:-3000}/api/health`）
    Healthcheck {
        #[arg(long)]
        url: Option<String>,
    },
    /// 扫描附件存储中的既有文件并纳入 `cms_attachment_blobs`（用于历史附件接管）
    ScanLegacyAttachments {
        #[arg(long, default_value = "operator-scan")]
        uploader: String,
    },
    /// 生成自签名 TLS 证书（fullchain.pem / privkey.pem，纯 Rust 实现）
    GenCert {
        #[arg(long, default_value = "./certs")]
        dir: PathBuf,
        #[arg(long, default_value = "localhost")]
        host: String,
    },
    /// 执行代码质量门禁检查（无需 DB）
    Check {
        #[command(subcommand)]
        kind: CheckKind,
    },
}

#[derive(Subcommand)]
enum CheckKind {
    TxBoundaries,
    ImportIntegrity,
}

fn env_or(k: &str, default: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| default.to_string())
}

fn database_url() -> Result<String, String> {
    if let Ok(u) = std::env::var("DATABASE_URL") {
        if !u.trim().is_empty() {
            return Ok(u);
        }
    }
    let user = env_or("POSTGRES_USER", "cms");
    let pass = std::env::var("POSTGRES_PASSWORD").map_err(|_| "未设置 DATABASE_URL 或 POSTGRES_PASSWORD".to_string())?;
    let host = env_or("POSTGRES_HOST", "127.0.0.1");
    let port = env_or("POSTGRES_PORT", "5432");
    let db = env_or("POSTGRES_DB", "cms");
    Ok(format!("postgresql://{}:{}@{}:{}/{}", user, pass, host, port, db))
}

async fn build_storage_from_env() -> Result<Box<dyn AttachmentStorage>, String> {
    let driver = env_or("STORAGE_DRIVER", "local").trim().to_lowercase();
    match driver.as_str() {
        "" | "local" => {
            let root = std::env::var("UPLOAD_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("./uploads"));
            Ok(Box::new(LocalFsStorage::new(root)))
        }
        "minio" => {
            let mut missing = Vec::new();
            for k in ["MINIO_ENDPOINT", "MINIO_ACCESS_KEY", "MINIO_SECRET_KEY", "MINIO_BUCKET"] {
                if std::env::var(k).unwrap_or_default().trim().is_empty() {
                    missing.push(k);
                }
            }
            if !missing.is_empty() {
                return Err(format!("STORAGE_DRIVER=minio 但缺少必填环境变量：{}（见 .env.example 的「对象存储 MinIO」段）", missing.join("、")));
            }
            let cfg = S3Config {
                endpoint: env_or("MINIO_ENDPOINT", ""),
                region: env_or("MINIO_REGION", "us-east-1"),
                bucket: env_or("MINIO_BUCKET", ""),
                access_key: env_or("MINIO_ACCESS_KEY", ""),
                secret_key: env_or("MINIO_SECRET_KEY", ""),
                prefix: env_or("MINIO_PREFIX", "cms"),
                force_path_style: true,
            };
            Ok(Box::new(S3Storage::from_config(cfg)?))
        }
        other => Err(format!("STORAGE_DRIVER 只支持 local / minio，收到：{}", other)),
    }
}

async fn run() -> Result<bool, String> {
    let cli = Cli::parse();
    match cli.command {
        Commands::GenCert { dir, host } => {
            let (cp, kp) = cert::generate_self_signed(&dir, &host)?;
            println!("[gen-cert] 已生成自签证书:\n  cert: {}\n  key: {}", cp.display(), kp.display());
            Ok(true)
        }
        Commands::Check { kind } => match kind {
            CheckKind::TxBoundaries => {
                let root = if std::path::Path::new("server/src").exists() {
                    std::path::Path::new("server/src")
                } else if std::path::Path::new("reference/server/src").exists() {
                    std::path::Path::new("reference/server/src")
                } else {
                    return Err("未找到 server/src 或 reference/server/src，请在仓库根目录执行".into());
                };
                let v = checks::check_tx_boundaries(root)?;
                for line in &v { eprintln!("{}", line); }
                println!("[check tx-boundaries] 违规数 {}", v.len());
                Ok(v.is_empty())
            }
            CheckKind::ImportIntegrity => {
                let v = checks::check_import_integrity(std::path::Path::new("."), None)?;
                for line in &v { eprintln!("{}", line); }
                println!("[check import-integrity] 缺失引用数 {}", v.len());
                Ok(v.is_empty())
            }
        },
        Commands::Healthcheck { url } => {
            let port = env_or("PORT", "3000");
            let target = url.unwrap_or_else(|| format!("http://127.0.0.1:{}/api/health", port));
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .map_err(|e| format!("HTTP 客户端初始化失败: {}", e))?;
            let resp = client.get(&target).send().await.map_err(|e| format!("健康检查请求失败: {}", e))?;
            if resp.status().is_success() {
                println!("[healthcheck] OK {}", resp.status());
                Ok(true)
            } else {
                eprintln!("[healthcheck] unhealthy status={}", resp.status());
                Ok(false)
            }
        }
        Commands::InitStorage => {
            let storage = build_storage_from_env().await?;
            storage.ensure_ready().await?;
            let test_key = format!(".staging/init-probe-{}.txt", std::process::id());
            let tmp = std::env::temp_dir().join(format!("cms-init-probe-{}.txt", std::process::id()));
            tokio::fs::write(&tmp, b"cms-storage-init-ok").await.map_err(|e| e.to_string())?;
            storage.stage_from_file(&test_key, &tmp).await?;
            let final_key = format!(".staging/init-probe-final-{}.txt", std::process::id());
            storage.promote(&test_key, &final_key).await?;
            let _ = storage.delete(&final_key).await;
            let _ = tokio::fs::remove_file(&tmp).await;
            println!("[init-storage] 驱动 {} 读写探活成功", storage.driver_name());
            Ok(true)
        }
        cmd => {
            let url = database_url()?;
            let pool = PgPool::connect(&url).await.map_err(|e| format!("连接 PostgreSQL 失败: {}", e))?;
            match cmd {
                Commands::Migrate => {
                    let report = migrate_postgres(&pool).await?;
                    println!("{}", serde_json::to_string_pretty(&report).unwrap());
                    Ok(true)
                }
                Commands::Seed => {
                    let logs = seed_postgres(&pool).await?;
                    for l in logs {
                        println!("{}", l);
                    }
                    println!("[seed] 完成");
                    Ok(true)
                }
                Commands::VerifyAttachments { deep } => {
                    let storage = build_storage_from_env().await?;
                    let meta = MetaDb::Postgres(pool);
                    meta.reconcile_pending(storage.as_ref(), 3600).await?;
                    let report = meta.verify(storage.as_ref(), deep).await?;
                    println!("{}", serde_json::to_string_pretty(&report).unwrap());
                    Ok(report.ok)
                }
                Commands::Backup { out } => {
                    let storage = build_storage_from_env().await?;
                    let manifest = backup_all(&pool, storage.as_ref(), &out).await?;
                    println!("[backup] 完成：{} 个附件，manifest={}", manifest.attachments_count, out.join("backup-manifest.json").display());
                    Ok(true)
                }
                Commands::Restore { from, restore_db } => {
                    let storage = build_storage_from_env().await?;
                    storage.ensure_ready().await?;
                    if restore_db {
                        let custom_file = from.join("db.pgdump");
                        let pg_restore_bin = find_tool_in_path("pg_restore");
                        if custom_file.exists() && pg_restore_bin.is_some() {
                            // 使用 --single-transaction 保证原子恢复；任何非零退出码立即中止整个恢复并返回失败。
                            let (safe_url, pg_pw) = cms_storage::backup::split_pg_url_password(&url);
                            let mut cmd = tokio::process::Command::new(pg_restore_bin.unwrap());
                            cmd.arg("--clean").arg("--if-exists").arg("--single-transaction")
                                .arg("--no-owner").arg("--no-privileges")
                                .arg("-d").arg(&safe_url).arg(&custom_file);
                            if let Some(pw) = pg_pw {
                                cmd.env("PGPASSWORD", pw);
                            }
                            let out = cmd.output().await.map_err(|e| format!("调用 pg_restore 失败: {}", e))?;
                            if !out.status.success() {
                                eprintln!("[restore] pg_restore stderr: {}", String::from_utf8_lossy(&out.stderr));
                                return Err(format!("pg_restore 失败（退出码 {:?}），已回滚，中止恢复", out.status.code()));
                            }
                        } else {
                            // 无 pg_restore（极简运行时）或 custom dump 时：优先使用经哈希校验的 db-snapshot.json 纯 Rust 事务恢复
                            let n = restore_db_from_snapshot(&pool, &from).await?;
                            println!("[restore] 已通过 db-snapshot.json 事务恢复 {} 行数据", n);
                        }
                    }
                    let meta = MetaDb::Postgres(pool.clone());
                    migrate_postgres(&pool).await?;
                    let rep = restore_attachments(&from, storage.as_ref(), &meta).await?;
                    println!("{}", serde_json::to_string_pretty(&rep).unwrap());
                    Ok(rep.ok)
                }
                Commands::ScanLegacyAttachments { uploader } => {
                    let storage = build_storage_from_env().await?;
                    let meta = MetaDb::Postgres(pool.clone());
                    let rep = meta.verify(storage.as_ref(), false).await?;
                    let mut imported = 0usize;
                    for k in rep.orphan_objects {
                        if k.is_empty() || k.starts_with(".staging/") {
                            continue;
                        }
                        let existing_status: Option<String> = sqlx::query_scalar(
                            r#"SELECT status FROM cms_attachment_blobs WHERE storage_key=$1 LIMIT 1"#,
                        )
                        .bind(&k)
                        .fetch_optional(&pool)
                        .await
                        .map_err(|e| format!("检查历史附件元数据失败 ({}): {}", k, e))?;
                        if existing_status.is_some() {
                            continue;
                        }
                        let size = storage.size(&k).await?.unwrap_or(0);
                        let sha = storage.sha256_of(&k).await?.unwrap_or_default();
                        let pid = k.strip_prefix("p/").and_then(|r| r.split('/').next()).map(|s| s.to_string());
                        meta.insert_pending(
                            &uuid_like_id(),
                            &k,
                            &k,
                            storage.driver_name(),
                            size,
                            &sha,
                            pid.as_deref(),
                            Some(&uploader),
                            None,
                            Some(&k),
                            None,
                        )
                        .await?;
                        meta.mark_committed_by_key(&k).await?;
                        imported += 1;
                    }
                    println!("[scan-legacy] 新纳管 {} 个历史附件", imported);
                    Ok(true)
                }
                Commands::Healthcheck { .. } | Commands::InitStorage | Commands::GenCert { .. } | Commands::Check { .. } => unreachable!(),
            }
        }
    }
}

fn find_tool_in_path(name: &str) -> Option<PathBuf> {
    for dir in std::env::split_paths(&std::env::var_os("PATH")?) {
        let p = dir.join(if cfg!(windows) { format!("{}.exe", name) } else { name.to_string() });
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn uuid_like_id() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{:024x}{:08x}", nanos, seq & 0xffff_ffff)
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_init();
    match run().await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("[cms-admin] 错误: {}", e);
            ExitCode::from(1)
        }
    }
}

fn tracing_init() {}
