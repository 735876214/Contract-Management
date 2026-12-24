-- CMS 附件元数据侧车表（SQLite 版本）。
CREATE TABLE IF NOT EXISTS cms_attachment_blobs (
    id TEXT PRIMARY KEY,
    storage_key TEXT NOT NULL,
    staging_key TEXT NOT NULL,
    driver TEXT NOT NULL DEFAULT 'local',
    size_bytes INTEGER NOT NULL DEFAULT 0,
    sha256 TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'pending',
    project_id TEXT,
    uploader_id TEXT,
    batch_id TEXT,
    idempotency_key TEXT,
    original_name TEXT,
    mime_declared TEXT,
    created_at INTEGER NOT NULL,
    committed_at INTEGER,
    updated_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uq_cms_attachment_storage_key ON cms_attachment_blobs(storage_key);
CREATE UNIQUE INDEX IF NOT EXISTS uq_cms_attachment_idempotency ON cms_attachment_blobs(idempotency_key) WHERE idempotency_key IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_cms_attachment_status ON cms_attachment_blobs(status, updated_at);
CREATE INDEX IF NOT EXISTS idx_cms_attachment_project ON cms_attachment_blobs(project_id);
