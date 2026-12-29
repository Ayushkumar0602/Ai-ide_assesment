use std::{net::SocketAddr, process::ExitCode};

use edge_gateway::{GatewayState, PreviewRouteRegistry, build_preview_router};
use platform_config::TelemetryConfig;
use platform_telemetry::init_tracing;
use tokio::net::TcpListener;
use tracing::{error, info};

#[tokio::main]
async fn main() -> ExitCode {
    let _ = init_tracing(&TelemetryConfig {
        log_filter: std::env::var("RUST_LOG").unwrap_or_else(|_| "info".to_string()),
        json_logs: true,
    });

    let bind_raw =
        std::env::var("GATEWAY_BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8090".to_string());
    let bind_addr: SocketAddr = match bind_raw.parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("invalid GATEWAY_BIND_ADDR: {e}");
            return ExitCode::FAILURE;
        }
    };

    let registry = PreviewRouteRegistry::new("127.0.0.1:8090", true);
    let state = match GatewayState::new(registry, "http://localhost:5174") {
        Ok(s) => s.with_local_browser_mode(true),
        Err(e) => {
            eprintln!("failed to build gateway client: {e}");
            return ExitCode::FAILURE;
        }
    };

    let app = build_preview_router(state);
    let listener = match TcpListener::bind(bind_addr).await {
        Ok(l) => l,
        Err(e) => {
            error!(error = %e, bind_addr = %bind_addr, "failed to bind edge-gateway");
            return ExitCode::FAILURE;
        }
    };

    info!(bind_addr = %bind_addr, "edge-gateway listening (HTTP + WebSocket IDE & Preview proxy)");
    if let Err(e) = axum::serve(listener, app).await {
        error!(error = %e, "edge-gateway failed");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
