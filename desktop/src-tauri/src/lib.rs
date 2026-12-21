//! CMS 桌面客户端（Tauri v2）—— **本地独立 + S3 同步** 壳。
//!
//! 架构：
//! 1. 启动时打开本地 SQLite (`cms-local.db`) 与本地附件目录 (`files/`)；
//! 2. 在后台线程内嵌启动 `cms-server` 本地 Axum 服务（随机 127.0.0.1 端口），
//!    同时托管嵌入的 `web/dist` 静态资源与 `/api/*` 本地业务接口；
//! 3. 主窗口加载 `http://127.0.0.1:<port>/`，同源访问 `/api`，脱离云端服务器也能独立使用；
//! 4. 联网后通过「S3 云同步」页配置任意 S3 兼容桶（AWS S3 / MinIO / 阿里云 OSS / 腾讯云 COS），
//!    将业务对象、变更日志、附件与快照清单双向同步到 S3；
//! 5. 保留既有 `outbox_*` Tauri 命令与 `PlatformAdapter`（Windows 已实现、macOS 接口占位）。

pub mod platform;

/// 共享契约层（错误码 / 统一响应结构），供桌面端与 FFI/服务端保持口径一致。
pub use cms_domain as core_contract;
use cms_outbox::{LocalIntent, Outbox, OutboxSummary};
use cms_server::local::store::LocalStore;
use platform::{create_platform_adapter, parse_server_url, server_url_from_env, PlatformAdapter};
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{Manager, State};

/// 应用状态：本地独立服务信息 + 旧版 outbox + 平台适配器。
pub struct AppState {
    pub outbox: Mutex<Outbox>,
    pub device_id: String,
    pub platform: Box<dyn PlatformAdapter>,
    pub server_url: Option<String>,
    pub local_api_url: String,
    pub local_db_path: String,
    pub local_files_dir: String,
}

#[tauri::command]
fn desktop_info(state: State<'_, AppState>) -> serde_json::Value {
    serde_json::json!({
        "deviceId": state.device_id,
        "platform": state.platform.os_name(),
        "serverUrl": state.server_url,
        "localMode": true,
        "localApiUrl": state.local_api_url,
        "localDbPath": state.local_db_path,
        "localFilesDir": state.local_files_dir,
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

fn io_err(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::Other, msg.into())
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let platform = create_platform_adapter();
            let outbox = open_outbox(app, platform.as_ref());
            let device_id = platform.resolve_device_id();
            let server_url = load_server_url(app, platform.as_ref());

            let data_dir: PathBuf = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            let _ = std::fs::create_dir_all(&data_dir);
            let db_path = std::env::var("CMS_LOCAL_DB")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| data_dir.join("cms-local.db"));
            let files_dir = std::env::var("CMS_LOCAL_FILES_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| data_dir.join("files"));

            let store = tauri::async_runtime::block_on(LocalStore::open(
                &db_path,
                &files_dir,
                Some(device_id.clone()),
            ))
            .map_err(io_err)?;
            let server = cms_server::local::spawn_local_server(store).map_err(io_err)?;
            let url: tauri::Url = format!("{}/", server.base_url)
                .parse()
                .map_err(|e| io_err(format!("非法本地服务地址: {}", e)))?;

            let local_db_path = db_path.to_string_lossy().to_string();
            let local_files_dir = files_dir.to_string_lossy().to_string();
            let local_api_url = server.base_url.clone();
            app.manage(AppState {
                outbox: Mutex::new(outbox),
                device_id,
                platform,
                server_url,
                local_api_url,
                local_db_path,
                local_files_dir,
            });

            // 创建主窗口加载本地内嵌服务（同源 /api + 嵌入的 web/dist）
            tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::External(url))
                .title("CMS 合同管理（本地端）")
                .inner_size(1440.0, 900.0)
                .min_inner_size(1024.0, 700.0)
                .resizable(true)
                .center()
                .build()?;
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
