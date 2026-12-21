//! CMS 桌面客户端（Tauri v2）—— 离线同步的桌面壳，复用共享 Rust Core。
//!
//! 职责：
//! 1. 装载 web 构建产物（tauri.conf.json 的 frontendDist → ../../web/dist）；
//! 2. 复用共享 crate `cms-outbox`（本地 SQLite 离线队列）：离线写 → 本地排队 → 联网回放 POST /api/offline/intents；
//! 3. 暴露 Tauri 命令（invoke）：
//!    - outbox_enqueue / outbox_list / outbox_pending / outbox_summary / outbox_mark_result / outbox_mark_failed / outbox_retry
//!    - desktop_info（设备 id、平台、服务端地址）
//!
//! 平台策略：Windows 本阶段构建安装包；macOS 仅保留 `PlatformAdapter` 接口占位；HarmonyOS 由 `rust/cms-ffi` 预留 C-ABI。

pub mod platform;

/// 共享契约层（错误码 / 统一响应结构），供桌面端与 FFI/服务端保持口径一致。
pub use cms_domain as core_contract;
use cms_outbox::{LocalIntent, Outbox, OutboxSummary};
use platform::{create_platform_adapter, parse_server_url, server_url_from_env, PlatformAdapter};
use std::sync::Mutex;
use tauri::{Manager, State};

/// 应用状态：一个进程级 Outbox（路径在 setup 时定）+ 平台适配器。
pub struct AppState {
    pub outbox: Mutex<Outbox>,
    pub device_id: String,
    pub platform: Box<dyn PlatformAdapter>,
    pub server_url: Option<String>,
}

#[tauri::command]
fn desktop_info(state: State<'_, AppState>) -> serde_json::Value {
    serde_json::json!({
        "deviceId": state.device_id,
        "platform": state.platform.os_name(),
        "serverUrl": state.server_url,
    })
}

#[tauri::command]
fn outbox_enqueue(state: State<'_, AppState>, intent: LocalIntent) -> Result<bool, String> {
    let ob = state.outbox.lock().map_err(|e| e.to_string())?;
    ob.enqueue(&intent).map_err(|e| e.to_string())
}

#[tauri::command]
fn outbox_list(state: State<'_, AppState>) -> Result<Vec<LocalIntent>, String> {
    let ob = state.outbox.lock().map_err(|e| e.to_string())?;
    ob.list_all().map_err(|e| e.to_string())
}

#[tauri::command]
fn outbox_pending(state: State<'_, AppState>) -> Result<Vec<LocalIntent>, String> {
    let ob = state.outbox.lock().map_err(|e| e.to_string())?;
    ob.list_pending().map_err(|e| e.to_string())
}

#[tauri::command]
fn outbox_summary(state: State<'_, AppState>) -> Result<OutboxSummary, String> {
    let ob = state.outbox.lock().map_err(|e| e.to_string())?;
    ob.summary().map_err(|e| e.to_string())
}

#[tauri::command]
fn outbox_mark_result(
    state: State<'_, AppState>,
    id: String,
    server_status: String,
    error_code: Option<String>,
    attempts: i64,
) -> Result<(), String> {
    let ob = state.outbox.lock().map_err(|e| e.to_string())?;
    ob.mark_result(&id, &server_status, error_code.as_deref(), attempts)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn outbox_mark_failed(state: State<'_, AppState>, id: String, error_code: String) -> Result<(), String> {
    let ob = state.outbox.lock().map_err(|e| e.to_string())?;
    ob.mark_failed(&id, &error_code).map_err(|e| e.to_string())
}

#[tauri::command]
fn outbox_retry(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let ob = state.outbox.lock().map_err(|e| e.to_string())?;
    ob.retry(&id).map_err(|e| e.to_string())
}

/// 打开 outbox：优先环境变量 CMS_OUTBOX_PATH（测试/便携），否则 app data 目录下 cms-outbox.db。
fn open_outbox(app: &tauri::App, platform: &dyn PlatformAdapter) -> Outbox {
    if let Ok(p) = std::env::var("CMS_OUTBOX_PATH") {
        if !p.trim().is_empty() {
            if let Ok(ob) = Outbox::open(&p) {
                return ob;
            }
        }
    }
    let dir = app
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| std::path::PathBuf::from("."));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(platform.outbox_db_name());
    Outbox::open(path.to_string_lossy().as_ref()).expect("无法打开本地离线队列库")
}

/// 读取服务端地址：环境变量 `CMS_SERVER_URL` 优先，否则读 app data 下 `cms-desktop.json`。
fn load_server_url(app: &tauri::App, platform: &dyn PlatformAdapter) -> Option<String> {
    if let Some(env_url) = server_url_from_env() {
        return Some(env_url);
    }
    let dir = app.path().app_data_dir().ok()?;
    let cfg_path = dir.join(platform.config_file_name());
    let text = std::fs::read_to_string(cfg_path).ok()?;
    parse_server_url(&text)
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let platform = create_platform_adapter();
            let outbox = open_outbox(app, platform.as_ref());
            let device_id = platform.resolve_device_id();
            let server_url = load_server_url(app, platform.as_ref());
            app.manage(AppState {
                outbox: Mutex::new(outbox),
                device_id,
                platform,
                server_url,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            desktop_info,
            outbox_enqueue,
            outbox_list,
            outbox_pending,
            outbox_summary,
            outbox_mark_result,
            outbox_mark_failed,
            outbox_retry
        ])
        .run(tauri::generate_context!())
        .expect("error while running CMS desktop");
}
