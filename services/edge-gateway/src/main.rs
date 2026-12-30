use std::{net::SocketAddr, process::ExitCode};

use edge_gateway::{GatewayState, PreviewRouteRegistry, build_preview_router};
use platform_config::TelemetryConfig;
use platform_security::{SignedTokenCodec, is_prod_runtime};
use platform_telemetry::init_tracing;
use tokio::{net::TcpListener, signal};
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

    let is_prod = is_prod_runtime();
    let token_codec = match SignedTokenCodec::from_env_strict(is_prod) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("edge-gateway configuration error: {e}");
            return ExitCode::FAILURE;
        }
    };

    let configured_secret = std::env::var("INTERNAL_GATEWAY_SECRET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let internal_secret = match configured_secret {
        Some(s) if !is_prod || (s != "local-dev-gateway-secret" && s.len() >= 16) => s,
        Some(_) => {
            eprintln!(
                "edge-gateway configuration error: INTERNAL_GATEWAY_SECRET must be non-default (>=16 chars) in production"
            );
            return ExitCode::FAILURE;
        }
        None if is_prod => {
            eprintln!(
                "edge-gateway configuration error: INTERNAL_GATEWAY_SECRET required in production"
            );
            return ExitCode::FAILURE;
        }
        None => "local-dev-gateway-secret".to_string(),
    };

    let local_browser_mode = if is_prod {
        false
    } else {
        std::env::var("GATEWAY_REQUIRE_AUTH").as_deref() != Ok("true")
    };
    let allow_loopback =
        std::env::var("GATEWAY_ALLOW_LOOPBACK").as_deref() == Ok("true") || !is_prod;
    let portal_origin = std::env::var("PORTAL_ORIGIN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:5174".to_string());

    let registry = PreviewRouteRegistry::new("127.0.0.1:8090", allow_loopback);
    let state = match GatewayState::new(registry, portal_origin) {
        Ok(s) => s
            .with_local_browser_mode(local_browser_mode)
            .with_internal_secret(internal_secret)
            .with_token_codec(token_codec),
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
    if let Err(e) = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
    {
        error!(error = %e, "edge-gateway failed");
        return ExitCode::FAILURE;
    }
    info!("edge-gateway shut down cleanly");
    ExitCode::SUCCESS
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match signal::unix::signal(signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
