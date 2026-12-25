//! CMS 附件存储适配器、两阶段提交、Prisma 迁移桥接与幂等 Seed。

pub mod attachment;
pub mod backup;
pub mod migrate;
pub mod seed;

pub use attachment::{
    hash_local_file, is_safe_key, parse_range, safe_join, spool_stream_to_staging,
    AttachmentBlobRow, AttachmentStorage, CommittedAttachment, LocalFsStorage, MetaDb,
    ParsedRange, PendingBlobMeta, S3Storage, StagedFile, StoredObject, VerifyReport,
};
pub use migrate::{migrate_postgres, sql_sha256_hex, MigrateReport};
pub use seed::seed_postgres;
pub use backup::{backup_all, restore_attachments, BackupManifest};
