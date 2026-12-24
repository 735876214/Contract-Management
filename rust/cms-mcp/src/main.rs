use std::process::ExitCode;
use std::sync::Arc;

use cms_mcp::client::CmsClient;
use cms_mcp::config::CmsConfig;
use cms_mcp::server::McpServer;

#[tokio::main]
async fn main() -> ExitCode {
    let cfg = CmsConfig::from_env();
    let client = match CmsClient::new(cfg) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[cms-mcp] 启动失败：{}", e);
            return ExitCode::from(1);
        }
    };
    let server = Arc::new(McpServer::new(client));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let res = if args.first().map(|s| s.as_str()) == Some("--http") {
        let port: u16 = args
            .get(1)
            .and_then(|p| p.parse().ok())
            .or_else(|| std::env::var("CMS_MCP_HTTP_PORT").ok().and_then(|s| s.parse().ok()))
            .unwrap_or(8787);
        server.serve_http(port).await
    } else {
        server.serve_stdio().await
    };

    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("[cms-mcp] 启动失败：{}", e);
            ExitCode::from(1)
        }
    }
}
