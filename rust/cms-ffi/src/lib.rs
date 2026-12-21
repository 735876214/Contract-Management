//! CMS 多平台 FFI 接口边界预留（C-ABI）。
//!
//! 职责：为未来 HarmonyOS NEXT（`aarch64-unknown-linux-ohos` / `ohos-rs`）与 macOS 原生桥接
//! 预留稳定的 C-ABI 函数签名，底层直接复用 `cms-outbox` / `cms-offline` / `cms-domain`。
//! 当前仅保留接口定义与单元测试，暂不执行跨平台打包。

use cms_outbox::{LocalIntent, Outbox};
use std::ffi::{CStr, CString};
use std::os::raw::c_char;

pub const CMS_FFI_ABI_VERSION: u32 = 1;

/// 不透明 Outbox 句柄
pub struct CmsOutboxHandle {
    inner: Outbox,
}

#[no_mangle]
pub extern "C" fn cms_ffi_abi_version() -> u32 {
    CMS_FFI_ABI_VERSION
}

/// 打开本地 SQLite outbox（传 `":memory:"` 可用于内存模式测试）
///
/// # Safety
/// `path_ptr` 必须是以 `\0` 结尾的有效 UTF-8 C 字符串。
#[no_mangle]
pub unsafe extern "C" fn cms_outbox_open(path_ptr: *const c_char) -> *mut CmsOutboxHandle {
    if path_ptr.is_null() {
        return std::ptr::null_mut();
    }
    let Ok(path) = CStr::from_ptr(path_ptr).to_str() else {
        return std::ptr::null_mut();
    };
    let ob = if path == ":memory:" {
        Outbox::open_in_memory()
    } else {
        Outbox::open(path)
    };
    match ob {
        Ok(inner) => Box::into_raw(Box::new(CmsOutboxHandle { inner })),
        Err(_) => std::ptr::null_mut(),
    }
}

/// 释放 Outbox 句柄
///
/// # Safety
/// `handle` 必须由 `cms_outbox_open` 返回，且不可重复释放。
#[no_mangle]
pub unsafe extern "C" fn cms_outbox_close(handle: *mut CmsOutboxHandle) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

/// 入队一条 LocalIntent JSON；返回 1=新增，0=幂等忽略，-1=参数或存储错误
///
/// # Safety
/// `handle` 与 `intent_json` 均须为有效指针。
#[no_mangle]
pub unsafe extern "C" fn cms_outbox_enqueue_json(
    handle: *mut CmsOutboxHandle,
    intent_json: *const c_char,
) -> i32 {
    if handle.is_null() || intent_json.is_null() {
        return -1;
    }
    let Ok(raw) = CStr::from_ptr(intent_json).to_str() else {
        return -1;
    };
    let Ok(intent) = serde_json::from_str::<LocalIntent>(raw) else {
        return -1;
    };
    match (*handle).inner.enqueue(&intent) {
        Ok(true) => 1,
        Ok(false) => 0,
        Err(_) => -1,
    }
}

/// 获取 OutboxSummary JSON 字符串（调用方须用 `cms_ffi_free_str` 释放）
///
/// # Safety
/// `handle` 必须由 `cms_outbox_open` 返回。
#[no_mangle]
pub unsafe extern "C" fn cms_outbox_summary_json(handle: *mut CmsOutboxHandle) -> *mut c_char {
    if handle.is_null() {
        return std::ptr::null_mut();
    }
    let Ok(summary) = (*handle).inner.summary() else {
        return std::ptr::null_mut();
    };
    let Ok(json) = serde_json::to_string(&summary) else {
        return std::ptr::null_mut();
    };
    CString::new(json).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// 释放由 `cms_ffi` 分配的 C 字符串
///
/// # Safety
/// `ptr` 必须由本 crate 返回且未释放。
#[no_mangle]
pub unsafe extern "C" fn cms_ffi_free_str(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

/// 离线冲突判定 C-ABI 包装（直接复用 `cms_offline::off_judge`）
#[no_mangle]
pub extern "C" fn cms_offline_judge(
    server_version: f64,
    has_server_version: bool,
    base_version: f64,
    has_base_version: bool,
    exists: bool,
) -> i32 {
    cms_offline::off_judge(
        has_server_version.then_some(server_version),
        has_base_version.then_some(base_version),
        exists,
    )
}

/// 跨平台 S3 同步合并判定（复用 `cms-sync-core::decide_merge`）：
/// 返回 1=远端胜（拉取），0=本地胜（推送），-1=冲突（人工裁决）。
/// 供 HarmonyOS / macOS 原生桥接层使用，保证与 Windows 同步口径一致。
#[no_mangle]
pub extern "C" fn cms_sync_decide_merge(
    local_version: i64,
    local_updated_at: i64,
    local_synced: bool,
    remote_version: i64,
    remote_updated_at: i64,
) -> i32 {
    let (remote_wins, conflict) = cms_sync_core::decide_merge(
        local_version,
        local_updated_at,
        local_synced,
        remote_version,
        remote_updated_at,
    );
    if conflict {
        -1
    } else if remote_wins {
        1
    } else {
        0
    }
}

/// 生成 S3 业务对象键（`{prefix}/objects/{entityType}/{id}.json`）；返回值须用 `cms_ffi_free_str` 释放。
///
/// # Safety
/// 三个参数必须是以 `\0` 结尾的有效 UTF-8 C 字符串。
#[no_mangle]
pub unsafe extern "C" fn cms_sync_object_key(
    prefix: *const c_char,
    entity_type: *const c_char,
    id: *const c_char,
) -> *mut c_char {
    if prefix.is_null() || entity_type.is_null() || id.is_null() {
        return std::ptr::null_mut();
    }
    let (Ok(p), Ok(t), Ok(i)) = (
        CStr::from_ptr(prefix).to_str(),
        CStr::from_ptr(entity_type).to_str(),
        CStr::from_ptr(id).to_str(),
    ) else {
        return std::ptr::null_mut();
    };
    CString::new(cms_sync_core::object_key(p, t, i)).map_or(std::ptr::null_mut(), CString::into_raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffi_outbox_roundtrip_in_memory() {
        assert_eq!(cms_ffi_abi_version(), 1);
        let mem = CString::new(":memory:").unwrap();
        let h = unsafe { cms_outbox_open(mem.as_ptr()) };
        assert!(!h.is_null());

        let intent = LocalIntent {
            id: "i1".into(),
            device_id: "ohos-dev".into(),
            entity_type: "Contract".into(),
            entity_id: "c1".into(),
            op: "UPDATE".into(),
            base_version: Some(1),
            payload: "{}".into(),
            client_at: 1000,
            clock_offset_ms: 0,
            clock_skew_known: true,
            idempotency_key: "ohos-dev:Contract:c1:1".into(),
            status: "PENDING".into(),
            server_status: None,
            error_code: None,
            attempts: 0,
        };
        let json = CString::new(serde_json::to_string(&intent).unwrap()).unwrap();
        assert_eq!(unsafe { cms_outbox_enqueue_json(h, json.as_ptr()) }, 1);
        assert_eq!(unsafe { cms_outbox_enqueue_json(h, json.as_ptr()) }, 0);

        let sum_ptr = unsafe { cms_outbox_summary_json(h) };
        assert!(!sum_ptr.is_null());
        let sum_str = unsafe { CStr::from_ptr(sum_ptr) }.to_str().unwrap().to_string();
        assert!(sum_str.contains("\"pending\":1"));
        unsafe {
            cms_ffi_free_str(sum_ptr);
            cms_outbox_close(h);
        }
    }

    #[test]
    fn ffi_offline_judge_matches_core() {
        assert_eq!(cms_offline_judge(2.0, true, 2.0, true, true), cms_offline::JUDGE_OK);
        assert_eq!(
            cms_offline_judge(3.0, true, 2.0, true, true),
            cms_offline::JUDGE_VERSION_CONFLICT
        );
    }

    #[test]
    fn ffi_sync_core_wrappers() {
        assert_eq!(cms_sync_decide_merge(1, 100, true, 2, 90), 1);
        assert_eq!(cms_sync_decide_merge(3, 100, false, 2, 90), 0);
        assert_eq!(cms_sync_decide_merge(2, 100, false, 2, 100), -1);
        let p = CString::new("cms/v1").unwrap();
        let t = CString::new("project").unwrap();
        let i = CString::new("p1").unwrap();
        let ptr = unsafe { cms_sync_object_key(p.as_ptr(), t.as_ptr(), i.as_ptr()) };
        assert!(!ptr.is_null());
        let key = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_string();
        assert_eq!(key, "cms/v1/objects/project/p1.json");
        unsafe { cms_ffi_free_str(ptr) };
    }
}
