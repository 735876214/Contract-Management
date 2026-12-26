//! 附件二进制存储适配器（与数据库正交，二进制永不进 DB）+ 两阶段提交与元数据对账。
//! 支持 PG（云端）与 SQLite（桌面/本地）元数据登记。

use async_trait::async_trait;
use chrono::Utc;
use cms_s3::{S3Client, S3Config};
use futures_util::StreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row, SqlitePool};
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedFile {
    pub staging_key: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredObject {
    pub key: String,
    pub size: u64,
    pub sha256: String,
}

pub type ByteStream = futures_util::stream::BoxStream<'static, Result<bytes::Bytes, std::io::Error>>;

#[async_trait]
pub trait AttachmentStorage: Send + Sync {
    fn driver_name(&self) -> &str;
    /// 把本机暂存文件写入存储暂存区（或已在外层写入存储暂存区时直接返回）。
    async fn stage_from_file(&self, staging_key: &str, local_file: &Path) -> Result<StagedFile, String>;
    /// 原子提交（或 CopyObject）暂存对象到正式键；返回大小与 sha256（若本地可算）。
    async fn promote(&self, staging_key: &str, final_key: &str) -> Result<(), String>;
    async fn size(&self, key: &str) -> Result<Option<u64>, String>;
    /// 打开对象字节流；range 为闭区间 `(start, end)`。返回 `(可选总大小, 字节流)`。
    async fn open_stream(
        &self,
        key: &str,
        range: Option<(u64, u64)>,
    ) -> Result<Option<(Option<u64>, ByteStream)>, String>;
    async fn delete(&self, key: &str) -> Result<(), String>;
    async fn sha256_of(&self, key: &str) -> Result<Option<String>, String>;
    async fn list_keys(&self) -> Result<Vec<String>, String>;
    async fn ensure_ready(&self) -> Result<(), String>;
}

/// 路径安全：拒绝绝对路径、反斜杠、`..`、空段与控制字符。
pub fn is_safe_key(key: &str) -> bool {
    if key.is_empty() || key.starts_with('/') || key.starts_with('\\') || key.contains('\\') || key.contains(':') {
        return false;
    }
    if key.chars().any(|c| c.is_control()) {
        return false;
    }
    !key.split('/').any(|s| s.is_empty() || s == "." || s == "..")
}

pub fn safe_join(root: &Path, key: &str) -> Result<PathBuf, String> {
    if !is_safe_key(key) {
        return Err(format!("非法存储键: {}", key));
    }
    // 逐级检查路径段，即使目标文件尚未创建也拒绝经过符号链接目录
    let mut cur = root.to_path_buf();
    for seg in key.split('/') {
        cur.push(seg);
        if let Ok(meta) = std::fs::symlink_metadata(&cur) {
            if meta.file_type().is_symlink() {
                return Err(format!("拒绝符号链接存储路径: {}", key));
            }
        }
    }
    let joined = root.join(key);
    // 若路径已存在，拒绝解析后越出 root 的路径
    if std::fs::symlink_metadata(&joined).is_ok() {
        if let (Ok(canon_root), Ok(canon_target)) = (std::fs::canonicalize(root), std::fs::canonicalize(&joined)) {
            if !canon_target.starts_with(&canon_root) {
                return Err(format!("存储路径越出根目录: {}", key));
            }
        }
    }
    Ok(joined)
}

#[derive(Clone)]
pub struct LocalFsStorage {
    pub root: PathBuf,
}

impl LocalFsStorage {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

#[async_trait]
impl AttachmentStorage for LocalFsStorage {
    fn driver_name(&self) -> &str {
        "local"
    }

    async fn stage_from_file(&self, staging_key: &str, local_file: &Path) -> Result<StagedFile, String> {
        let dst = safe_join(&self.root, staging_key)?;
        if let Some(parent) = dst.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| format!("创建暂存目录失败: {}", e))?;
        }
        tokio::fs::copy(local_file, &dst)
            .await
            .map_err(|e| format!("复制到暂存区失败: {}", e))?;
        let (size, sha256) = hash_local_file(&dst).await?;
        Ok(StagedFile { staging_key: staging_key.into(), size, sha256 })
    }

    async fn promote(&self, staging_key: &str, final_key: &str) -> Result<(), String> {
        let src = safe_join(&self.root, staging_key)?;
        let dst = safe_join(&self.root, final_key)?;
        if !tokio::fs::try_exists(&src).await.unwrap_or(false) {
            // 幂等恢复：正式键已存在且可读则视为已落键
            if tokio::fs::try_exists(&dst).await.unwrap_or(false) {
                return Ok(());
            }
            return Err(format!("暂存对象不存在: {}", staging_key));
        }
        if let Some(parent) = dst.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| format!("创建正式目录失败: {}", e))?;
        }
        tokio::fs::rename(&src, &dst).await.map_err(|e| format!("原子改名失败: {}", e))?;
        Ok(())
    }

    async fn size(&self, key: &str) -> Result<Option<u64>, String> {
        let p = safe_join(&self.root, key)?;
        match tokio::fs::metadata(&p).await {
            Ok(m) if m.is_file() => Ok(Some(m.len())),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("读取文件元数据失败: {}", e)),
        }
    }

    async fn open_stream(
        &self,
        key: &str,
        range: Option<(u64, u64)>,
    ) -> Result<Option<(Option<u64>, ByteStream)>, String> {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let p = safe_join(&self.root, key)?;
        let mut file = match tokio::fs::File::open(&p).await {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("打开文件失败: {}", e)),
        };
        let total = file.metadata().await.map_err(|e| format!("读取大小失败: {}", e))?.len();
        let take_len = if let Some((start, end)) = range {
            if start >= total || start > end {
                return Ok(None);
            }
            file.seek(std::io::SeekFrom::Start(start)).await.map_err(|e| format!("seek 失败: {}", e))?;
            (end.min(total - 1) - start + 1) as usize
        } else {
            total as usize
        };
        let stream = futures_util::stream::try_unfold((file, take_len), |(mut f, remaining)| async move {
            if remaining == 0 {
                return Ok(None);
            }
            let cap = remaining.min(64 * 1024);
            let mut buf = vec![0u8; cap];
            let n = f.read(&mut buf).await?;
            if n == 0 {
                return Ok(None);
            }
            buf.truncate(n);
            Ok(Some((bytes::Bytes::from(buf), (f, remaining - n))))
        });
        let boxed: ByteStream = futures_util::StreamExt::boxed(stream);
        Ok(Some((Some(total), boxed)))
    }

    async fn delete(&self, key: &str) -> Result<(), String> {
        let p = safe_join(&self.root, key)?;
        match tokio::fs::remove_file(&p).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("删除文件失败: {}", e)),
        }
    }

    async fn sha256_of(&self, key: &str) -> Result<Option<String>, String> {
        let p = safe_join(&self.root, key)?;
        if !tokio::fs::try_exists(&p).await.unwrap_or(false) {
            return Ok(None);
        }
        let (_, h) = hash_local_file(&p).await?;
        Ok(Some(h))
    }

    async fn list_keys(&self) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        walk_files(&self.root, &self.root, &mut out).await?;
        Ok(out)
    }

    async fn ensure_ready(&self) -> Result<(), String> {
        tokio::fs::create_dir_all(self.root.join(".staging"))
            .await
            .map_err(|e| format!("初始化本地附件目录失败: {}", e))?;
        Ok(())
    }
}

async fn walk_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let mut entries = tokio::fs::read_dir(dir).await.map_err(|e| format!("遍历目录失败: {}", e))?;
    while let Some(entry) = entries.next_entry().await.map_err(|e| format!("读取目录项失败: {}", e))? {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(".staging") {
            continue;
        }
        if p.is_dir() {
            Box::pin(walk_files(root, &p, out)).await?;
        } else if p.is_file() {
            if let Ok(rel) = p.strip_prefix(root) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    Ok(())
}

pub async fn hash_local_file(path: &Path) -> Result<(u64, String), String> {
    use tokio::io::AsyncReadExt;
    let mut f = tokio::fs::File::open(path).await.map_err(|e| format!("打开文件失败: {}", e))?;
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).await.map_err(|e| format!("读取文件失败: {}", e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hex::encode(hasher.finalize())))
}

#[derive(Clone)]
pub struct S3Storage {
    pub client: S3Client,
}

impl S3Storage {
    pub fn from_config(cfg: S3Config) -> Result<Self, String> {
        Ok(Self { client: S3Client::new(cfg)? })
    }
}

#[async_trait]
impl AttachmentStorage for S3Storage {
    fn driver_name(&self) -> &str {
        "minio"
    }

    async fn stage_from_file(&self, staging_key: &str, local_file: &Path) -> Result<StagedFile, String> {
        self.client.put_object_stream(staging_key, local_file, None).await?;
        let (size, sha256) = hash_local_file(local_file).await?;
        Ok(StagedFile { staging_key: staging_key.into(), size, sha256 })
    }

    async fn promote(&self, staging_key: &str, final_key: &str) -> Result<(), String> {
        if !is_safe_key(staging_key) || !is_safe_key(final_key) {
            return Err("非法 S3 存储键".into());
        }
        match self.client.copy_object(staging_key, final_key).await {
            Ok(()) => {
                // 复制已成功，删除暂存键失败不应中断提交（由后续 reconcile 兜底）
                let _ = self.client.delete_object(staging_key).await;
                Ok(())
            }
            Err(e) => {
                if self.client.head_object(final_key).await?.is_some()
                    && self.client.head_object(staging_key).await?.is_none()
                {
                    return Ok(());
                }
                Err(e)
            }
        }
    }

    async fn size(&self, key: &str) -> Result<Option<u64>, String> {
        self.client.head_object(key).await
    }

    async fn open_stream(
        &self,
        key: &str,
        range: Option<(u64, u64)>,
    ) -> Result<Option<(Option<u64>, ByteStream)>, String> {
        let Some((total, resp)) = self.client.get_object_stream(key, range).await? else {
            return Ok(None);
        };
        let s = resp.bytes_stream().map(|item| item.map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e)));
        Ok(Some((total, futures_util::StreamExt::boxed(s))))
    }

    async fn delete(&self, key: &str) -> Result<(), String> {
        self.client.delete_object(key).await
    }

    async fn sha256_of(&self, key: &str) -> Result<Option<String>, String> {
        let Some((_total, mut stream)) = (match self.open_stream(key, None).await? {
            Some((t, s)) => Some((t, s)),
            None => return Ok(None),
        }) else { return Ok(None) };
        let mut hasher = Sha256::new();
        while let Some(chunk) = stream.next().await {
            hasher.update(&chunk.map_err(|e| e.to_string())?);
        }
        Ok(Some(hex::encode(hasher.finalize())))
    }

    async fn list_keys(&self) -> Result<Vec<String>, String> {
        let prefix = if self.client.cfg().prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", self.client.cfg().prefix)
        };
        Ok(self
            .client
            .list_objects(&prefix)
            .await?
            .into_iter()
            .map(|o| self.client.strip_prefix(&o.key).to_string())
            .filter(|k| !k.is_empty() && !k.starts_with(".staging/"))
            .collect())
    }

    async fn ensure_ready(&self) -> Result<(), String> {
        self.client.ensure_bucket().await
    }
}

/// 从 multipart 流增量写入本地暂存文件，返回 `(暂存相对键, 大小, sha256, 前512字节)`。
pub async fn spool_stream_to_staging<S>(
    root: &Path,
    original_name: &str,
    mut stream: S,
    max_bytes: u64,
) -> Result<(String, u64, String, Vec<u8>), String>
where
    S: futures_util::Stream<Item = Result<bytes::Bytes, String>> + Unpin,
{
    let dir = root.join(".staging");
    tokio::fs::create_dir_all(&dir).await.map_err(|e| format!("创建暂存目录失败: {}", e))?;
    let safe_ext = Path::new(original_name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.chars().filter(|c| c.is_ascii_alphanumeric()).take(12).collect::<String>())
        .filter(|s| !s.is_empty())
        .map(|s| format!(".{}", s))
        .unwrap_or_default();
    let name = format!(".staging/{}-staging{}", uuid::Uuid::new_v4().simple(), safe_ext);
    let full = root.join(&name);
    let mut file = tokio::fs::File::create(&full).await.map_err(|e| format!("创建暂存文件失败: {}", e))?;
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut first_512 = Vec::new();
    while let Some(item) = stream.next().await {
        let chunk = match item {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(&full).await;
                return Err(e);
            }
        };
        size += chunk.len() as u64;
        if size > max_bytes {
            drop(file);
            let _ = tokio::fs::remove_file(&full).await;
            return Err(format!("__LIMIT_EXCEEDED__:{}", max_bytes));
        }
        if first_512.len() < 512 {
            let need = 512 - first_512.len();
            first_512.extend_from_slice(&chunk[..chunk.len().min(need)]);
        }
        hasher.update(&chunk);
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            let _ = tokio::fs::remove_file(&full).await;
            return Err(format!("写入暂存文件失败: {}", e));
        }
    }
    file.flush().await.map_err(|e| format!("flush 暂存文件失败: {}", e))?;
    Ok((name, size, hex::encode(hasher.finalize()), first_512))
}

/// 元数据侧车存储句柄（支持 PG 或 SQLite）。
#[derive(Clone)]
pub enum MetaDb {
    Postgres(PgPool),
    Sqlite(SqlitePool),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentBlobRow {
    pub id: String,
    pub storage_key: String,
    pub staging_key: String,
    pub driver: String,
    pub size_bytes: i64,
    pub sha256: String,
    pub status: String,
    pub project_id: Option<String>,
    pub original_name: Option<String>,
}

impl MetaDb {
    pub async fn init_sqlite_meta(&self) -> Result<(), String> {
        if let MetaDb::Sqlite(pool) = self {
            sqlx::raw_sql(include_str!("../migrations_sqlite/20261225000000_cms_attachment_meta.sql"))
                .execute(pool)
                .await
                .map_err(|e| format!("初始化 SQLite 附件元数据表失败: {}", e))?;
        }
        Ok(())
    }

    pub async fn find_by_idempotency(&self, key: &str) -> Result<Option<AttachmentBlobRow>, String> {
        match self {
            MetaDb::Postgres(pool) => {
                let r = sqlx::query(
                    r#"SELECT id, storage_key, staging_key, driver, size_bytes, sha256, status, project_id, original_name
                       FROM cms_attachment_blobs WHERE idempotency_key = $1"#,
                )
                .bind(key)
                .fetch_optional(pool)
                .await
                .map_err(|e| format!("查询附件元数据失败: {}", e))?;
                Ok(r.map(|row| row_to_blob_pg(&row)))
            }
            MetaDb::Sqlite(pool) => {
                let r = sqlx::query(
                    r#"SELECT id, storage_key, staging_key, driver, size_bytes, sha256, status, project_id, original_name
                       FROM cms_attachment_blobs WHERE idempotency_key = ?1"#,
                )
                .bind(key)
                .fetch_optional(pool)
                .await
                .map_err(|e| format!("查询附件元数据失败: {}", e))?;
                Ok(r.map(|row| row_to_blob_sqlite(&row)))
            }
        }
    }

    pub async fn insert_pending(
        &self,
        id: &str,
        storage_key: &str,
        staging_key: &str,
        driver: &str,
        size_bytes: u64,
        sha256: &str,
        project_id: Option<&str>,
        uploader_id: Option<&str>,
        idempotency_key: Option<&str>,
        original_name: Option<&str>,
        mime: Option<&str>,
    ) -> Result<(), String> {
        match self {
            MetaDb::Postgres(pool) => {
                sqlx::query(
                    r#"INSERT INTO cms_attachment_blobs
                       (id, storage_key, staging_key, driver, size_bytes, sha256, status, project_id, uploader_id, idempotency_key, original_name, mime_declared)
                       VALUES ($1,$2,$3,$4,$5,$6,'pending',$7,$8,$9,$10,$11)
                       ON CONFLICT (storage_key) DO UPDATE SET size_bytes=EXCLUDED.size_bytes, sha256=EXCLUDED.sha256, staging_key=EXCLUDED.staging_key, updated_at=now()
                       WHERE cms_attachment_blobs.status = 'pending'"#,
                )
                .bind(id)
                .bind(storage_key)
                .bind(staging_key)
                .bind(driver)
                .bind(size_bytes as i64)
                .bind(sha256)
                .bind(project_id)
                .bind(uploader_id)
                .bind(idempotency_key)
                .bind(original_name)
                .bind(mime)
                .execute(pool)
                .await
                .map_err(|e| format!("写入 pending 附件记录失败: {}", e))?;
            }
            MetaDb::Sqlite(pool) => {
                let now = Utc::now().timestamp_millis();
                sqlx::query(
                    r#"INSERT INTO cms_attachment_blobs
                       (id, storage_key, staging_key, driver, size_bytes, sha256, status, project_id, uploader_id, idempotency_key, original_name, mime_declared, created_at, updated_at)
                       VALUES (?1,?2,?3,?4,?5,?6,'pending',?7,?8,?9,?10,?11,?12,?12)
                       ON CONFLICT (storage_key) DO UPDATE SET size_bytes=excluded.size_bytes, sha256=excluded.sha256, staging_key=excluded.staging_key, updated_at=excluded.updated_at
                       WHERE cms_attachment_blobs.status = 'pending'"#,
                )
                .bind(id)
                .bind(storage_key)
                .bind(staging_key)
                .bind(driver)
                .bind(size_bytes as i64)
                .bind(sha256)
                .bind(project_id)
                .bind(uploader_id)
                .bind(idempotency_key)
                .bind(original_name)
                .bind(mime)
                .bind(now)
                .execute(pool)
                .await
                .map_err(|e| format!("写入 pending 附件记录失败: {}", e))?;
            }
        }
        Ok(())
    }

    pub async fn mark_committed(&self, id: &str) -> Result<(), String> {
        match self {
            MetaDb::Postgres(pool) => {
                sqlx::query(r#"UPDATE cms_attachment_blobs SET status='committed', committed_at=now(), updated_at=now() WHERE id=$1"#)
                    .bind(id)
                    .execute(pool)
                    .await
                    .map_err(|e| format!("更新附件 committed 状态失败: {}", e))?;
            }
            MetaDb::Sqlite(pool) => {
                let now = Utc::now().timestamp_millis();
                sqlx::query(r#"UPDATE cms_attachment_blobs SET status='committed', committed_at=?2, updated_at=?2 WHERE id=?1"#)
                    .bind(id)
                    .bind(now)
                    .execute(pool)
                    .await
                    .map_err(|e| format!("更新附件 committed 状态失败: {}", e))?;
            }
        }
        Ok(())
    }

    pub async fn mark_restored_committed(
        &self,
        storage_key: &str,
        size_bytes: u64,
        sha256: &str,
    ) -> Result<(), String> {
        match self {
            MetaDb::Postgres(pool) => {
                sqlx::query(
                    r#"UPDATE cms_attachment_blobs
                       SET status='committed', size_bytes=$2, sha256=$3, committed_at=COALESCE(committed_at, now()), updated_at=now()
                       WHERE storage_key=$1"#,
                )
                .bind(storage_key)
                .bind(size_bytes as i64)
                .bind(sha256)
                .execute(pool)
                .await
                .map_err(|e| format!("更新恢复附件 committed 状态失败: {}", e))?;
            }
            MetaDb::Sqlite(pool) => {
                let now = Utc::now().timestamp_millis();
                sqlx::query(
                    r#"UPDATE cms_attachment_blobs
                       SET status='committed', size_bytes=?2, sha256=?3, committed_at=COALESCE(committed_at, ?4), updated_at=?4
                       WHERE storage_key=?1"#,
                )
                .bind(storage_key)
                .bind(size_bytes as i64)
                .bind(sha256)
                .bind(now)
                .execute(pool)
                .await
                .map_err(|e| format!("更新恢复附件 committed 状态失败: {}", e))?;
            }
        }
        Ok(())
    }

    pub async fn mark_committed_by_key(&self, storage_key: &str) -> Result<(), String> {
        match self {
            MetaDb::Postgres(pool) => {
                sqlx::query(r#"UPDATE cms_attachment_blobs SET status='committed', committed_at=COALESCE(committed_at, now()), updated_at=now() WHERE storage_key=$1"#)
                    .bind(storage_key).execute(pool).await.map_err(|e| format!("更新附件 committed 状态失败: {}", e))?;
            }
            MetaDb::Sqlite(pool) => {
                let now = Utc::now().timestamp_millis();
                sqlx::query(r#"UPDATE cms_attachment_blobs SET status='committed', committed_at=COALESCE(committed_at, ?2), updated_at=?2 WHERE storage_key=?1"#)
                    .bind(storage_key).bind(now).execute(pool).await.map_err(|e| format!("更新附件 committed 状态失败: {}", e))?;
            }
        }
        Ok(())
    }

    pub async fn mark_orphan_or_delete_row(&self, id: &str) -> Result<(), String> {
        match self {
            MetaDb::Postgres(pool) => {
                sqlx::query(r#"DELETE FROM cms_attachment_blobs WHERE id=$1 AND status <> 'committed'"#)
                    .bind(id)
                    .execute(pool)
                    .await
                    .map_err(|e| format!("清理失败附件记录失败: {}", e))?;
            }
            MetaDb::Sqlite(pool) => {
                sqlx::query(r#"DELETE FROM cms_attachment_blobs WHERE id=?1 AND status <> 'committed'"#)
                    .bind(id)
                    .execute(pool)
                    .await
                    .map_err(|e| format!("清理失败附件记录失败: {}", e))?;
            }
        }
        Ok(())
    }

    pub async fn has_committed_storage_key(&self, storage_key: &str) -> Result<bool, String> {
        let exists: bool = match self {
            MetaDb::Postgres(pool) => {
                sqlx::query_scalar(
                    r#"SELECT EXISTS(SELECT 1 FROM cms_attachment_blobs WHERE storage_key=$1 AND status='committed')"#,
                )
                .bind(storage_key)
                .fetch_one(pool)
                .await
                .map_err(|e| format!("检查已提交附件 key 失败: {}", e))?
            }
            MetaDb::Sqlite(pool) => {
                let n: i64 = sqlx::query_scalar(
                    r#"SELECT EXISTS(SELECT 1 FROM cms_attachment_blobs WHERE storage_key=?1 AND status='committed')"#,
                )
                .bind(storage_key)
                .fetch_one(pool)
                .await
                .map_err(|e| format!("检查已提交附件 key 失败: {}", e))?;
                n != 0
            }
        };
        Ok(exists)
    }

    pub async fn delete_restored_row_by_id(&self, id: &str) -> Result<(), String> {
        match self {
            MetaDb::Postgres(pool) => {
                sqlx::query(r#"DELETE FROM cms_attachment_blobs WHERE id=$1"#)
                    .bind(id)
                    .execute(pool)
                    .await
                    .map_err(|e| format!("回滚恢复附件记录失败: {}", e))?;
            }
            MetaDb::Sqlite(pool) => {
                sqlx::query(r#"DELETE FROM cms_attachment_blobs WHERE id=?1"#)
                    .bind(id)
                    .execute(pool)
                    .await
                    .map_err(|e| format!("回滚恢复附件记录失败: {}", e))?;
            }
        }
        Ok(())
    }

    /// 执行两阶段提交（stage 文件已写入暂存区后调用）：
    /// 1. 幂等键命中 `committed` 直接返回既有正式键并清理新暂存文件；
    /// 2. DB 事务外写 `pending`（或事务内关联后 commit）；
    /// 3. `storage.promote(staging, final)` 原子落键，成功后标记 `committed`；
    /// 任何失败路径都会尽力删除暂存文件并清理非 committed 记录。
    #[allow(clippy::too_many_arguments)]
    pub async fn commit_staged_file(
        &self,
        storage: &dyn AttachmentStorage,
        staging_key: &str,
        final_key: &str,
        size: u64,
        sha256: &str,
        project_id: Option<&str>,
        uploader_id: Option<&str>,
        idempotency_key: Option<&str>,
        original_name: Option<&str>,
        mime: Option<&str>,
    ) -> Result<CommittedAttachment, String> {
        if let Some(ik) = idempotency_key {
            if let Some(existing) = self.find_by_idempotency(ik).await? {
                if existing.status == "committed" {
                    let _ = storage.delete(staging_key).await;
                    return Ok(CommittedAttachment {
                        id: existing.id,
                        key: existing.storage_key,
                        size: existing.size_bytes as u64,
                        sha256: existing.sha256,
                        deduplicated: true,
                    });
                }
                if existing.storage_key != final_key {
                    let _ = self.mark_orphan_or_delete_row(&existing.id).await;
                }
            }
        }

        let id = uuid::Uuid::new_v4().to_string();
        self.insert_pending(
            &id,
            final_key,
            staging_key,
            storage.driver_name(),
            size,
            sha256,
            project_id,
            uploader_id,
            idempotency_key,
            original_name,
            mime,
        )
        .await?;

        if let Err(e) = storage.promote(staging_key, final_key).await {
            let _ = storage.delete(staging_key).await;
            let _ = self.mark_orphan_or_delete_row(&id).await;
            return Err(e);
        }

        // 崩溃恢复兼容：promote 成功后 mark_committed 若失败，重启对账器也能凭文件存在+size 恢复
        self.mark_committed(&id).await?;
        Ok(CommittedAttachment {
            id,
            key: final_key.into(),
            size,
            sha256: sha256.into(),
            deduplicated: false,
        })
    }

    /// 崩溃恢复：扫描 `pending` 记录，若正式键已存在则补标 committed；超期未完成且无正式键的清理。
    pub async fn reconcile_pending(&self, storage: &dyn AttachmentStorage, stale_secs: i64) -> Result<usize, String> {
        let cutoff_ms = Utc::now().timestamp_millis() - stale_secs * 1000;
        let cutoff_dt = chrono::DateTime::<Utc>::from_timestamp_millis(cutoff_ms).unwrap_or_else(Utc::now);
        let mut fixed = 0usize;

        match self {
            MetaDb::Postgres(pool) => {
                let rows = sqlx::query(r#"SELECT id, storage_key, size_bytes FROM cms_attachment_blobs WHERE status='pending'"#)
                    .fetch_all(pool)
                    .await
                    .map_err(|e| format!("查询 pending 附件失败: {}", e))?;
                for r in rows {
                    let id: String = r.get("id");
                    let key: String = r.get("storage_key");
                    let expected_sz: i64 = r.get("size_bytes");
                    let actual_sz = match storage.size(&key).await {
                        Ok(sz) => sz,
                        Err(e) => {
                            eprintln!("[reconcile_pending] size({}) failed: {}", key, e);
                            continue;
                        }
                    };
                    if actual_sz == Some(expected_sz as u64) {
                        // 必须核对文件大小与登记大小一致，防止把半截/旧文件误标为 committed
                        self.mark_committed(&id).await?;
                        fixed += 1;
                    } else {
                        let old: i64 = sqlx::query_scalar(r#"SELECT (EXTRACT(EPOCH FROM (now() - updated_at)) * 1000)::bigint FROM cms_attachment_blobs WHERE id=$1 AND status='pending'"#)
                            .bind(&id)
                            .fetch_one(pool)
                            .await
                            .unwrap_or(0);
                        if old > stale_secs * 1000 {
                            // 先查询暂存键再原子移除仍为 pending 的 DB 记录，然后清理暂存文件
                            let stage_key: Option<String> = sqlx::query_scalar(r#"SELECT staging_key FROM cms_attachment_blobs WHERE id=$1 AND status='pending'"#)
                                .bind(&id).fetch_optional(pool).await.ok().flatten();
                            let deleted = sqlx::query(r#"DELETE FROM cms_attachment_blobs WHERE id=$1 AND status='pending'"#)
                                .bind(&id).execute(pool).await.map(|r| r.rows_affected()).unwrap_or(0);
                            if deleted > 0 {
                                if let Some(sk) = stage_key {
                                    let _ = storage.delete(&sk).await;
                                }
                            }
                        }
                    }
                }
            }
            MetaDb::Sqlite(pool) => {
                let rows = sqlx::query(r#"SELECT id, storage_key, size_bytes, updated_at FROM cms_attachment_blobs WHERE status='pending'"#)
                    .fetch_all(pool)
                    .await
                    .map_err(|e| format!("查询 pending 附件失败: {}", e))?;
                for r in rows {
                    let id: String = r.get("id");
                    let key: String = r.get("storage_key");
                    let updated: i64 = r.get("updated_at");
                    let actual_sz = match storage.size(&key).await {
                        Ok(sz) => sz,
                        Err(e) => {
                            eprintln!("[reconcile_pending] size({}) failed: {}", key, e);
                            continue;
                        }
                    };
                    if actual_sz == Some(sqlx::Row::get::<i64, _>(&r, "size_bytes") as u64) {
                        self.mark_committed(&id).await?;
                        fixed += 1;
                    } else if updated < cutoff_ms {
                        // 先查询暂存键再删除 pending 记录，随后清理暂存键文件
                        let stage_key = sqlx::query_scalar::<_, String>("SELECT staging_key FROM cms_attachment_blobs WHERE id=?1 AND status='pending'")
                            .bind(&id).fetch_optional(pool).await.ok().flatten();
                        let deleted = sqlx::query("DELETE FROM cms_attachment_blobs WHERE id=?1 AND status='pending'")
                            .bind(&id).execute(pool).await.map(|r| r.rows_affected()).unwrap_or(0);
                        if deleted > 0 {
                            if let Some(sk) = stage_key {
                                let _ = storage.delete(&sk).await;
                            }
                        }
                    }
                }
            }
        }
        let _ = cutoff_dt;
        Ok(fixed)
    }

    /// 附件一致性校验：检查 DB `committed` 元数据对应的物理对象是否存在（可选全量 sha256），
    /// 同时检查存储中有但 DB 无引用且无业务关联的孤儿对象。
    pub async fn verify(&self, storage: &dyn AttachmentStorage, deep: bool) -> Result<VerifyReport, String> {
        let mut report = VerifyReport::default();
        let mut known_keys = std::collections::HashSet::new();

        match self {
            MetaDb::Postgres(pool) => {
                let rows = sqlx::query(r#"SELECT storage_key, size_bytes, sha256 FROM cms_attachment_blobs WHERE status='committed'"#)
                    .fetch_all(pool)
                    .await
                    .map_err(|e| format!("查询 committed 附件失败: {}", e))?;
                for r in rows {
                    let key: String = r.get("storage_key");
                    let size: i64 = r.get("size_bytes");
                    let sha: String = r.get("sha256");
                    known_keys.insert(key.clone());
                    report.checked += 1;
                    check_one(storage, &key, size as u64, &sha, deep, &mut report).await?;
                }
            }
            MetaDb::Sqlite(pool) => {
                let rows = sqlx::query(r#"SELECT storage_key, size_bytes, sha256 FROM cms_attachment_blobs WHERE status='committed'"#)
                    .fetch_all(pool)
                    .await
                    .map_err(|e| format!("查询 committed 附件失败: {}", e))?;
                for r in rows {
                    let key: String = r.get("storage_key");
                    let size: i64 = r.get("size_bytes");
                    let sha: String = r.get("sha256");
                    known_keys.insert(key.clone());
                    report.checked += 1;
                    check_one(storage, &key, size as u64, &sha, deep, &mut report).await?;
                }
            }
        }

        let all_keys = storage.list_keys().await?;
        for k in all_keys {
            if !known_keys.contains(&k) {
                report.orphan_objects.push(k);
            }
        }
        report.ok = report.missing.is_empty() && report.checksum_mismatch.is_empty() && report.size_mismatch.is_empty();
        Ok(report)
    }
}

async fn check_one(
    storage: &dyn AttachmentStorage,
    key: &str,
    expected_size: u64,
    expected_sha: &str,
    deep: bool,
    report: &mut VerifyReport,
) -> Result<(), String> {
    match storage.size(key).await? {
        None => report.missing.push(key.into()),
        Some(actual) => {
            if actual != expected_size {
                report.size_mismatch.push(key.into());
            }
            if deep && !expected_sha.is_empty() {
                if let Some(actual_sha) = storage.sha256_of(key).await? {
                    if actual_sha != expected_sha {
                        report.checksum_mismatch.push(key.into());
                    }
                } else {
                    report.missing.push(key.into());
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyReport {
    pub ok: bool,
    pub checked: usize,
    pub missing: Vec<String>,
    pub size_mismatch: Vec<String>,
    pub checksum_mismatch: Vec<String>,
    pub orphan_objects: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommittedAttachment {
    pub id: String,
    pub key: String,
    pub size: u64,
    pub sha256: String,
    pub deduplicated: bool,
}

fn row_to_blob_pg(r: &sqlx::postgres::PgRow) -> AttachmentBlobRow {
    AttachmentBlobRow {
        id: r.get("id"),
        storage_key: r.get("storage_key"),
        staging_key: r.get("staging_key"),
        driver: r.get("driver"),
        size_bytes: r.get("size_bytes"),
        sha256: r.get("sha256"),
        status: r.get("status"),
        project_id: r.try_get("project_id").ok().flatten(),
        original_name: r.try_get("original_name").ok().flatten(),
    }
}

fn row_to_blob_sqlite(r: &sqlx::sqlite::SqliteRow) -> AttachmentBlobRow {
    AttachmentBlobRow {
        id: r.get("id"),
        storage_key: r.get("storage_key"),
        staging_key: r.get("staging_key"),
        driver: r.get("driver"),
        size_bytes: r.get("size_bytes"),
        sha256: r.get("sha256"),
        status: r.get("status"),
        project_id: r.try_get("project_id").ok().flatten(),
        original_name: r.try_get("original_name").ok().flatten(),
    }
}

/// 流式 Range 解析：与 NestJS `parseRange` 完全一致。
pub enum ParsedRange {
    Full,
    Range(u64, u64),
    Invalid,
}

pub fn parse_range(header: Option<&str>, total: u64) -> ParsedRange {
    let Some(raw) = header else { return ParsedRange::Full };
    let s = raw.trim();
    let Some(rest) = s.strip_prefix("bytes=") else { return ParsedRange::Invalid };
    if rest.matches('-').count() != 1 {
        return ParsedRange::Invalid;
    }
    let mut parts = rest.splitn(2, '-');
    let a = parts.next().unwrap_or("");
    let b = parts.next().unwrap_or("");
    if a.chars().any(|c| !c.is_ascii_digit()) || b.chars().any(|c| !c.is_ascii_digit()) {
        return ParsedRange::Invalid;
    }
    if a.is_empty() && b.is_empty() {
        return ParsedRange::Invalid;
    }
    if total == 0 {
        return ParsedRange::Invalid;
    }
    if a.is_empty() {
        let Ok(n) = b.parse::<u64>() else { return ParsedRange::Invalid };
        if n == 0 {
            return ParsedRange::Invalid;
        }
        (total.saturating_sub(n), total - 1)
            .pipe_range()
    } else {
        let Ok(start) = a.parse::<u64>() else { return ParsedRange::Invalid };
        let end = if b.is_empty() { total - 1 } else {
            let Ok(e) = b.parse::<u64>() else { return ParsedRange::Invalid };
            e
        };
        if start > end || start >= total {
            return ParsedRange::Invalid;
        }
        ParsedRange::Range(start, end.min(total - 1))
    }
}

trait PipeRange {
    fn pipe_range(self) -> ParsedRange;
}
impl PipeRange for (u64, u64) {
    fn pipe_range(self) -> ParsedRange {
        ParsedRange::Range(self.0, self.1)
    }
}
