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
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, State, WindowEvent};

/// 应用状态：本地独立服务信息 + 旧版 outbox + 平台适配器。
pub struct AppState {
    pub outbox: Mutex<Outbox>,
    pub device_id: String,
    pub platform: Box<dyn PlatformAdapter>,
    pub server_url: Option<String>,
    pub local_api_url: String,
    pub local_db_path: String,
    pub local_files_dir: String,
    pub server_handle: cms_server::local::LocalServerHandle,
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
        "autostartSupported": state.platform.autostart_supported(),
        "autostartEnabled": state.platform.is_autostart_enabled(),
    })
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Windows 系统托盘：显示主窗口 / 打开数据目录 / 开机自启开关 / 退出。
fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let (autostart_supported, autostart_enabled) = {
        let state = app.state::<AppState>();
        (
            state.platform.autostart_supported(),
            state.platform.is_autostart_enabled(),
        )
    };
    let show_item = MenuItem::with_id(app, "tray_show", "显示主窗口", true, None::<&str>)?;
    let data_item = MenuItem::with_id(app, "tray_data", "打开本地数据目录", true, None::<&str>)?;
    let autostart_item = CheckMenuItem::with_id(
        app,
        "tray_autostart",
        "开机自动启动",
        autostart_supported,
        autostart_enabled,
        None::<&str>,
    )?;
    let quit_item = MenuItem::with_id(app, "tray_quit", "退出 CMS 合同管理", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &data_item, &autostart_item, &quit_item])?;
    let auto_toggle = autostart_item.clone();
    let mut builder = TrayIconBuilder::with_id("cms-main-tray")
        .tooltip("CMS 合同管理（本地独立端）")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "tray_show" => show_main_window(app),
            "tray_data" => {
                if let Ok(dir) = app.path().app_data_dir() {
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = app.state::<AppState>().platform.open_in_file_manager(&dir);
                }
            }
            "tray_autostart" => {
                let next = !auto_toggle.is_checked().unwrap_or(false);
                match app.state::<AppState>().platform.set_autostart(next) {
                    Ok(()) => {
                        let _ = auto_toggle.set_checked(next);
                    }
                    Err(e) => eprintln!("切换开机自启失败: {}", e),
                }
            }
            "tray_quit" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.destroy();
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}

#[tauri::command]
fn outbox_enqueue(state: State<'_, AppState>, mut intent: LocalIntent) -> Result<bool, String> {
    let op = cms_outbox::normalize_op(&intent.op)
        .ok_or_else(|| format!("非法操作类型 op: {}", intent.op))?;
    if intent.id.trim().is_empty()
        || intent.device_id.trim().is_empty()
        || intent.entity_type.trim().is_empty()
        || intent.entity_id.trim().is_empty()
        || intent.idempotency_key.trim().is_empty()
    {
        return Err("离线队列参数缺失（id/deviceId/entityType/entityId/idempotencyKey 不能为空）".into());
    }
    intent.op = op.to_string();
    intent.status = cms_outbox::ST_PENDING.to_string();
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
fn open_outbox(app: &tauri::App, platform: &dyn PlatformAdapter) -> Result<Outbox, io::Error> {
    if let Ok(p) = std::env::var("CMS_OUTBOX_PATH") {
        let p = p.trim();
        if !p.is_empty() {
            if let Some(parent) = std::path::Path::new(p).parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .map_err(|e| io_err(format!("创建离线队列目录 {} 失败: {}", parent.display(), e)))?;
            }
            return Outbox::open(p)
                .map_err(|e| io_err(format!("无法打开 CMS_OUTBOX_PATH 指定的离线队列库: {}", e)));
        }
    }
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| io_err(format!("无法定位应用数据目录（请检查系统权限或设置 CMS_OUTBOX_PATH）: {}", e)))?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| io_err(format!("创建应用数据目录 {} 失败: {}", dir.display(), e)))?;
    let path = dir.join(platform.outbox_db_name());
    Outbox::open(path.to_string_lossy().as_ref())
        .map_err(|e| io_err(format!("无法打开本地离线队列库: {}", e)))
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

fn io_err(msg: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::Other, msg.to_string())
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .setup(|app| {
            let platform = create_platform_adapter();
            let outbox = open_outbox(app, platform.as_ref())?;
            let device_id = platform.resolve_device_id();
            let server_url = load_server_url(app, platform.as_ref());

            let data_dir: PathBuf = app
                .path()
                .app_data_dir()
                .map_err(|e| io_err(format!("无法定位应用数据目录: {}", e)))?;
            std::fs::create_dir_all(&data_dir)
                .map_err(|e| io_err(format!("创建应用数据目录失败: {}", e)))?;
            let db_path = std::env::var("CMS_LOCAL_DB")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| data_dir.join("cms-local.db"));
            if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .map_err(|e| io_err(format!("创建本地数据库目录 {} 失败: {}", parent.display(), e)))?;
            }
            let files_dir = std::env::var("CMS_LOCAL_FILES_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| data_dir.join("files"));
            std::fs::create_dir_all(&files_dir)
                .map_err(|e| io_err(format!("创建本地附件目录 {} 失败: {}", files_dir.display(), e)))?;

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
            let allowed_origin = url.origin();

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
                server_handle: server,
            });

            // 创建主窗口加载本地内嵌服务（同源 /api + 嵌入的 web/dist），锁定仅允许导航到同源本地服务
            let main_window = tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::External(url))
                .title("CMS 合同管理（本地端）")
                .inner_size(1440.0, 900.0)
                .min_inner_size(1024.0, 700.0)
                .resizable(true)
                .center()
                .on_navigation(move |nav_url| nav_url.origin() == allowed_origin)
                .on_new_window(|_url, _features| tauri::webview::NewWindowResponse::Deny)
                .build()?;
            // Windows 桌面习惯：点关闭按钮隐藏到系统托盘，托盘菜单「退出」才真正退出
            let win_for_close = main_window.clone();
            main_window.on_window_event(move |event| {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = win_for_close.hide();
                }
            });
            setup_tray(app)?;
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
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| {
            let msg = format!("CMS 桌面端启动失败: {}", e);
            eprintln!("{}", msg);
            let _ = std::fs::write(std::env::temp_dir().join("cms-desktop-startup-error.log"), &msg);
            std::process::exit(1);
        })
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    state.server_handle.shutdown();
                }
            }
        });
}
