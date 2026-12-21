//! 桌面端平台适配层（`PlatformAdapter`）—— Windows 已实现完整本地能力，macOS / HarmonyOS 预留接口。
//!
//! 平台边界：
//! - Windows：设备 ID、本地数据目录、文件管理器打开、开机自启（HKCU Run）、托盘/单实例（由 lib.rs 装配）
//! - macOS：保留 `MacosPlatform` 实现位（待接入 NSWorkspace / LaunchAgent / Keychain，本轮不构建）
//! - HarmonyOS：由 `rust/cms-ffi`（含 `cms-sync-core` C-ABI）提供数据/同步内核接口预留

use std::path::Path;

/// 平台无关的桌面适配接口。
pub trait PlatformAdapter: Send + Sync {
    fn os_name(&self) -> &'static str;
    fn resolve_device_id(&self) -> String;
    fn config_file_name(&self) -> &'static str {
        "cms-desktop.json"
    }
    fn outbox_db_name(&self) -> &'static str {
        "cms-outbox.db"
    }
    /// 是否支持开机自启
    fn autostart_supported(&self) -> bool {
        false
    }
    fn is_autostart_enabled(&self) -> bool {
        false
    }
    fn set_autostart(&self, _enabled: bool) -> Result<(), String> {
        Err("当前平台暂未实现开机自启".into())
    }
    /// 在系统文件管理器中打开目录/文件
    fn open_in_file_manager(&self, _path: &Path) -> bool {
        false
    }
}

/// 解析设备 id：环境变量 `CMS_DEVICE_ID` 优先；否则读给定宿主名生成 `<host>-desktop`。
pub fn resolve_device_id_with(env_override: Option<&str>, host: Option<&str>) -> String {
    if let Some(v) = env_override.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        return v.to_string();
    }
    let host = host
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown");
    format!("{}-desktop", host.to_ascii_lowercase())
}

/// 解析服务端地址配置文件 `cms-desktop.json`：支持 `{ "serverUrl": "..." }`。
pub fn parse_server_url(json_text: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json_text).ok()?;
    let url = v.get("serverUrl")?.as_str()?.trim();
    if url.is_empty() {
        None
    } else {
        Some(url.trim_end_matches('/').to_string())
    }
}

/// 读取 `CMS_SERVER_URL` 环境变量（若存在）覆盖配置文件。
pub fn server_url_from_env() -> Option<String> {
    std::env::var("CMS_SERVER_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
}

/// Windows `Run` 注册表启动命令格式（纯函数，可单测）。
pub fn windows_autostart_command(exe_path: &Path) -> String {
    format!("\"{}\"", exe_path.to_string_lossy())
}

#[cfg(windows)]
mod win_reg {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    use winreg::RegKey;

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE_NAME: &str = "CMSContractManagement";

    pub fn is_enabled() -> bool {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let Ok(key) = hkcu.open_subkey_with_flags(RUN_KEY, KEY_READ) else {
            return false;
        };
        key.get_value::<String, _>(VALUE_NAME)
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
    }

    pub fn set(enabled: bool, command: Option<&str>) -> Result<(), String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu
            .create_subkey(RUN_KEY)
            .map_err(|e| format!("打开 Windows Run 注册表键失败: {}", e))?;
        if enabled {
            let cmd = command.ok_or_else(|| "缺少当前程序路径".to_string())?;
            key.set_value(VALUE_NAME, &cmd.to_string())
                .map_err(|e| format!("写入开机自启注册表失败: {}", e))
        } else {
            match key.delete_value(VALUE_NAME) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("删除开机自启注册表失败: {}", e)),
            }
        }
    }
}

#[cfg(windows)]
pub struct WindowsPlatform;

#[cfg(windows)]
impl PlatformAdapter for WindowsPlatform {
    fn os_name(&self) -> &'static str {
        "windows"
    }

    fn resolve_device_id(&self) -> String {
        let env_override = std::env::var("CMS_DEVICE_ID").ok();
        let host = std::env::var("COMPUTERNAME")
            .ok()
            .or_else(|| std::env::var("HOSTNAME").ok());
        resolve_device_id_with(env_override.as_deref(), host.as_deref())
    }

    fn autostart_supported(&self) -> bool {
        true
    }

    fn is_autostart_enabled(&self) -> bool {
        win_reg::is_enabled()
    }

    fn set_autostart(&self, enabled: bool) -> Result<(), String> {
        let command = if enabled {
            let exe = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败: {}", e))?;
            Some(windows_autostart_command(&exe))
        } else {
            None
        };
        win_reg::set(enabled, command.as_deref())
    }

    fn open_in_file_manager(&self, path: &Path) -> bool {
        use std::process::Command;
        if path.is_file() {
            Command::new("explorer")
                .arg(format!("/select,{}", path.to_string_lossy()))
                .spawn()
                .is_ok()
        } else {
            Command::new("explorer").arg(path).spawn().is_ok()
        }
    }
}

/// macOS 接口占位（预留 NSWorkspace / LaunchAgent / Keychain 接入，本轮不构建）。
#[cfg(target_os = "macos")]
pub struct MacosPlatform;

#[cfg(target_os = "macos")]
impl PlatformAdapter for MacosPlatform {
    fn os_name(&self) -> &'static str {
        "macos"
    }

    fn resolve_device_id(&self) -> String {
        let env_override = std::env::var("CMS_DEVICE_ID").ok();
        let host = std::env::var("HOSTNAME").ok();
        resolve_device_id_with(env_override.as_deref(), host.as_deref())
    }

    // 预留：
    // - autostart → LaunchAgent plist (~/Library/LaunchAgents)
    // - open_in_file_manager → `open -R <path>`
    // - 密钥保护 → macOS Keychain（替换 cms-server `secret.rs` 的非 Windows 占位编码）
}

/// Linux / 其它平台兜底（测试/开发环境）
#[cfg(not(any(windows, target_os = "macos")))]
pub struct GenericPlatform;

#[cfg(not(any(windows, target_os = "macos")))]
impl PlatformAdapter for GenericPlatform {
    fn os_name(&self) -> &'static str {
        std::env::consts::OS
    }

    fn resolve_device_id(&self) -> String {
        let env_override = std::env::var("CMS_DEVICE_ID").ok();
        let host = std::env::var("HOSTNAME").ok();
        resolve_device_id_with(env_override.as_deref(), host.as_deref())
    }
}

pub fn create_platform_adapter() -> Box<dyn PlatformAdapter> {
    #[cfg(windows)]
    {
        Box::new(WindowsPlatform)
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(MacosPlatform)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Box::new(GenericPlatform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_id_prefers_env_override() {
        assert_eq!(
            resolve_device_id_with(Some(" custom-dev "), Some("MyPC")),
            "custom-dev"
        );
    }

    #[test]
    fn device_id_uses_lowercased_host_when_no_override() {
        assert_eq!(resolve_device_id_with(None, Some("MyPC")), "mypc-desktop");
        assert_eq!(resolve_device_id_with(Some("  "), None), "unknown-desktop");
    }

    #[test]
    fn parse_server_url_reads_json_and_trims_slash() {
        assert_eq!(
            parse_server_url(r#"{"serverUrl":"http://127.0.0.1:3000/"}"#).as_deref(),
            Some("http://127.0.0.1:3000")
        );
        assert!(parse_server_url(r#"{"serverUrl":"   "}"#).is_none());
        assert!(parse_server_url("not-json").is_none());
    }

    #[test]
    fn current_platform_builds() {
        let p = create_platform_adapter();
        assert!(!p.os_name().is_empty());
        assert!(p.resolve_device_id().ends_with("-desktop"));
    }

    #[test]
    fn windows_autostart_command_quotes_exe_path() {
        assert_eq!(
            windows_autostart_command(Path::new(r"C:\Program Files\CMS\cms-desktop.exe")),
            r#""C:\Program Files\CMS\cms-desktop.exe""#
        );
    }
}
