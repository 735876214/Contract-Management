//! 桌面端平台适配层（`PlatformAdapter`）。
//!
//! - Windows：本阶段已实现并打包（NSIS 安装包）。
//! - macOS：预留接口占位（`#[cfg(target_os = "macos")]`），暂不实施打包与签名。
//! - HarmonyOS：由 `rust/cms-ffi` 提供 C-ABI 接口边界预留。

/// 平台无关的桌面适配接口：设备标识、配置文件、平台名称。
pub trait PlatformAdapter: Send + Sync {
    fn os_name(&self) -> &'static str;
    fn resolve_device_id(&self) -> String;
    fn config_file_name(&self) -> &'static str {
        "cms-desktop.json"
    }
    fn outbox_db_name(&self) -> &'static str {
        "cms-outbox.db"
    }
}

/// 解析设备 id：环境变量 `CMS_DEVICE_ID` 优先；否则读给定宿主名生成 `<host>-desktop`。
/// 纯函数（便于单测，不依赖 Tauri）。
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
/// 纯函数（便于单测）。非法 JSON 或空值返回 None。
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
}

/// macOS 接口占位（预留，暂不实施打包与签名）。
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
}
