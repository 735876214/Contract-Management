//! 运行配置：对齐原 NestJS 的环境变量口径（PORT / DATABASE_URL / JWT_SECRET / CORS_ORIGINS），
//! 另加 `NESTJS_UPSTREAM_URL` 指定反代兜底的上游 NestJS 服务。

#[derive(Debug, Clone)]
pub struct Config {
    /// 本前门监听端口（默认 3000，与原 server 一致）
    pub port: u16,
    /// PostgreSQL 16 连接串（可选：未配置时仅做代理/健康检查）
    pub database_url: Option<String>,
    /// 原 NestJS 服务地址（未迁路由反代到这里；设空/`off` 关闭代理）
    pub upstream_url: Option<String>,
    /// JWT 签名密钥（对应 server/src/modules/auth/jwt-secret.ts）
    pub jwt_secret: Option<String>,
    /// 跨源白名单（为空则保持同源部署、不发宽松 CORS 头）
    pub cors_origins: Vec<String>,
}

fn non_empty(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

impl Config {
    pub fn from_env() -> Self {
        let port = std::env::var("PORT")
            .ok()
            .and_then(|s| s.trim().parse::<u16>().ok())
            .unwrap_or(3000);
        let upstream_url = non_empty(std::env::var("NESTJS_UPSTREAM_URL").ok())
            .or_else(|| Some("http://127.0.0.1:3001".to_string()))
            .filter(|u| !matches!(u.as_str(), "off" | "false" | "none"));
        let cors_origins = std::env::var("CORS_ORIGINS")
            .ok()
            .map(|raw| {
                raw.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        Self {
            port,
            database_url: non_empty(std::env::var("DATABASE_URL").ok()),
            upstream_url,
            jwt_secret: non_empty(std::env::var("JWT_SECRET").ok()),
            cors_origins,
        }
    }
}
