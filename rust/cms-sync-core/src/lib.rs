//! CMS 跨平台同步协议与冲突合并纯逻辑。
//!
//! 设计目标：**不依赖网络、SQLite、Axum、Tauri**，可被 Windows 桌面端、macOS 原生壳、
//! HarmonyOS NAPI/C-ABI（`cms-ffi`）及服务端直接复用，保证三端对象协议与合并判定完全一致。

use cms_offline::{off_pick_default, PICK_THEIRS};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SCHEMA_VERSION: u32 = 1;

/// S3 桶内业务对象（`{prefix}/objects/{entityType}/{entityId}.json`）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEntity {
    pub schema_version: u32,
    pub entity_type: String,
    pub entity_id: String,
    pub version: i64,
    pub updated_at: i64,
    pub device_id: String,
    pub deleted: bool,
    pub payload: Value,
}

/// 一次同步的报告（本地保存 + UI 展示）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub last_sync_at: i64,
    pub pushed: i64,
    pub pulled: i64,
    pub files_uploaded: i64,
    pub files_downloaded: i64,
    pub conflicts: i64,
    pub manifest_key: String,
    pub endpoint: String,
    pub bucket: String,
    pub errors: Vec<String>,
}

/// 本地待同步实体快照（与具体数据库实现解耦）
#[derive(Debug, Clone, PartialEq)]
pub struct LocalSyncRecord {
    pub entity_type: String,
    pub id: String,
    pub version: i64,
    pub updated_at: i64,
    pub synced: bool,
    pub deleted: bool,
    pub payload: Value,
}

/// 本地实体同步元数据（用于合并判定）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalSyncState {
    pub version: i64,
    pub updated_at: i64,
    pub synced: bool,
}

pub fn object_key(prefix: &str, entity_type: &str, id: &str) -> String {
    format!("{}/objects/{}/{}.json", prefix.trim_matches('/'), entity_type, id)
}

pub fn file_key(prefix: &str, storage_key: &str) -> String {
    format!("{}/files/{}", prefix.trim_matches('/'), storage_key)
}

pub fn manifest_key(prefix: &str) -> String {
    format!("{}/manifest.json", prefix.trim_matches('/'))
}

pub fn change_log_key(prefix: &str, device_id: &str, ts_ms: i64, entity_type: &str, id: &str) -> String {
    format!(
        "{}/changes/{}/{}-{}-{}.json",
        prefix.trim_matches('/'),
        device_id,
        ts_ms,
        entity_type,
        id
    )
}

pub fn conflict_key(prefix: &str, ts_ms: i64, entity_type: &str, id: &str) -> String {
    format!(
        "{}/conflicts/{}-{}-{}.json",
        prefix.trim_matches('/'),
        ts_ms,
        entity_type,
        id
    )
}

pub fn strip_etag(e: &str) -> String {
    e.trim().trim_matches('"').to_string()
}

/// 归一化后的同步合并决策：返回 `(remote_wins, conflict)`。
/// - 版本号高者优先；
/// - 版本相同：本地已同步且远端不早于本地 → 以远端为准；否则按时间较晚者；
/// - 同版本同时间但双方均有未同步改动 → 冲突（交人工裁决）。
pub fn decide_merge(
    local_version: i64,
    local_updated_at: i64,
    local_synced: bool,
    remote_version: i64,
    remote_updated_at: i64,
) -> (bool, bool) {
    if remote_version > local_version {
        return (true, false);
    }
    if local_version > remote_version {
        return (false, false);
    }
    if local_synced && local_updated_at <= remote_updated_at {
        return (true, false);
    }
    if remote_updated_at > local_updated_at {
        return (true, false);
    }
    if local_updated_at > remote_updated_at {
        return (false, false);
    }
    let pick = off_pick_default(local_updated_at as f64, remote_updated_at as f64);
    if pick == PICK_THEIRS {
        (true, false)
    } else if pick > 0 {
        (false, false)
    } else if local_synced {
        (true, false)
    } else {
        (false, true)
    }
}

/// 附件 storageKey（`p/<projectId>/...`）反解所属项目
pub fn project_id_from_storage_key(key: &str) -> Option<String> {
    let mut parts = key.split('/');
    let first = parts.next()?;
    if first == "p" {
        parts.next().filter(|s| !s.is_empty()).map(|s| s.to_string())
    } else {
        None
    }
}

pub fn file_name_from_storage_key(key: &str) -> String {
    key.rsplit('/').next().unwrap_or(key).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_prefers_higher_version_and_later_timestamp() {
        assert_eq!(decide_merge(1, 100, true, 2, 90), (true, false));
        assert_eq!(decide_merge(3, 100, false, 2, 90), (false, false));
        assert_eq!(decide_merge(2, 100, false, 2, 200), (true, false));
        assert_eq!(decide_merge(2, 200, false, 2, 100), (false, false));
        assert_eq!(decide_merge(2, 100, true, 2, 100), (true, false));
    }

    #[test]
    fn key_layout_is_stable() {
        assert_eq!(object_key("cms/v1/", "project", "p1"), "cms/v1/objects/project/p1.json");
        assert_eq!(file_key("cms/v1", "p/p1/2026-12/a.pdf"), "cms/v1/files/p/p1/2026-12/a.pdf");
        assert_eq!(manifest_key("cms/v1"), "cms/v1/manifest.json");
        assert_eq!(
            change_log_key("cms/v1/", "dev-1", 12345, "project", "p1"),
            "cms/v1/changes/dev-1/12345-project-p1.json"
        );
        assert_eq!(
            conflict_key("cms/v1/", 12345, "contract", "c1"),
            "cms/v1/conflicts/12345-contract-c1.json"
        );
        assert_eq!(project_id_from_storage_key("p/p1/2026-12/a.pdf").as_deref(), Some("p1"));
        assert_eq!(project_id_from_storage_key("signed/a.pdf"), None);
        assert_eq!(file_name_from_storage_key("p/p1/2026-12/a.pdf"), "a.pdf");
        assert_eq!(strip_etag("\"abc\""), "abc");
    }
}
