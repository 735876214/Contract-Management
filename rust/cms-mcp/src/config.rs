use std::env;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct CmsConfig {
    pub base_url: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub token: Option<String>,
    pub project_id: Option<String>,
    pub export_dir: PathBuf,
    pub timeout_ms: u64,
    pub max_upload_bytes: u64,
}

fn env_trim(name: &str) -> Option<String> {
    env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl CmsConfig {
    pub fn from_env() -> Self {
        let raw_base = env_trim("CMS_BASE_URL").unwrap_or_else(|| "http://localhost:3000/api".into());
        let base_url = raw_base.trim_end_matches('/').to_string();
        let timeout_ms = env_trim("CMS_TIMEOUT_MS").and_then(|s| s.parse::<u64>().ok()).filter(|v| *v > 0).unwrap_or(30000);
        let max_mb = env_trim("CMS_MAX_UPLOAD_MB").and_then(|s| s.parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(50.0);
        let export_dir = env_trim("CMS_EXPORT_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("exports"));
        let export_dir = if export_dir.is_absolute() {
            export_dir
        } else {
            env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(export_dir)
        };

        let cfg = Self {
            base_url,
            username: env_trim("CMS_USERNAME"),
            password: env_trim("CMS_PASSWORD"),
            token: env_trim("CMS_TOKEN"),
            project_id: env_trim("CMS_PROJECT_ID"),
            export_dir,
            timeout_ms,
            max_upload_bytes: (max_mb * 1024.0 * 1024.0) as u64,
        };
        if cfg.token.is_none() && (cfg.username.is_none() || cfg.password.is_none()) {
            eprintln!("[cms-mcp] 警告：未配置 CMS_TOKEN，也未配置 CMS_USERNAME + CMS_PASSWORD，接口调用将返回 1401 未登录。");
        }
        cfg
    }

    pub fn timeout(&self) -> Duration {
        Duration::from_millis(self.timeout_ms)
    }
}
