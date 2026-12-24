-- CMS 附件元数据侧车表（PostgreSQL 版本；仅记录元数据，附件二进制永不进数据库）。
CREATE TABLE IF NOT EXISTS cms_attachment_blobs (
    id VARCHAR(36) PRIMARY KEY,
    storage_key TEXT NOT NULL,
    staging_key TEXT NOT NULL,
    driver VARCHAR(16) NOT NULL DEFAULT 'local',
    size_bytes BIGINT NOT NULL DEFAULT 0,
    sha256 VARCHAR(64) NOT NULL DEFAULT '',
    status VARCHAR(16) NOT NULL DEFAULT 'pending',
    project_id TEXT,
    uploader_id TEXT,
    batch_id VARCHAR(36),
    idempotency_key VARCHAR(128),
    original_name TEXT,
    mime_declared TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    committed_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS uq_cms_attachment_storage_key ON cms_attachment_blobs(storage_key);
CREATE UNIQUE INDEX IF NOT EXISTS uq_cms_attachment_idempotency ON cms_attachment_blobs(idempotency_key) WHERE idempotency_key IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_cms_attachment_status ON cms_attachment_blobs(status, updated_at);
CREATE INDEX IF NOT EXISTS idx_cms_attachment_project ON cms_attachment_blobs(project_id);
