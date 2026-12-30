#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::{net::SocketAddr, sync::Arc, time::Duration};

use platform_config::TelemetryConfig;
use platform_security::is_prod_runtime;
use platform_telemetry::init_tracing;
use sqlx::postgres::PgPoolOptions;
use tokio::{net::TcpListener, signal};
use tracing::{error, info};

use practice_service::{
    adapters::{
        gemini_coach::GeminiPostTestCoach, github_catalog::GitHubPracticeCatalogAdapter,
        http_ide_engine::HttpControlPlaneAdapter, postgres_store::PostgresPracticeStore,
    },
    application::PracticeService,
    http::build_router_checked,
};

#[tokio::main]
async fn main() {
    let _ = init_tracing(&TelemetryConfig {
        log_filter: std::env::var("RUST_LOG")
            .unwrap_or_else(|_| "info,practice_service=debug".to_string()),
        json_logs: true,
    });

    if is_prod_runtime() {
        let key = std::env::var("RECRUITER_ACCESS_KEY").unwrap_or_default();
        if key.trim().is_empty() || key.trim() == "recruiter-dev-key" {
            error!("RECRUITER_ACCESS_KEY must be set to a non-default secret in production");
            std::process::exit(1);
        }
    }

    let database_url = std::env::var("DATABASE_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| read_dotenv_var("DATABASE_URL"))
        .unwrap_or_else(|| {
            "postgres://platform:platform_dev_password@127.0.0.1:5432/cloud_ide".to_string()
        });

    let bind_addr: SocketAddr = std::env::var("PRACTICE_BIND_ADDR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "127.0.0.1:8085".to_string())
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 8085)));

    let pool = match PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&database_url)
        .await
    {
        Ok(p) => p,
        Err(err) => {
            error!("failed to connect to PostgreSQL: {err}");
            std::process::exit(1);
        }
    };

    let store = Arc::new(PostgresPracticeStore::new(pool));
    if let Err(err) = store.migrate().await {
        error!("practice-service database migrations failed: {err}");
        std::process::exit(1);
    }

    let catalog = Arc::new(GitHubPracticeCatalogAdapter::from_env());
    let ide_engine = Arc::new(HttpControlPlaneAdapter::from_env());
    let coach = Arc::new(GeminiPostTestCoach::from_env());

    let service = Arc::new(PracticeService::new(catalog, ide_engine, store, coach));
    let app = match build_router_checked(service) {
        Ok(r) => r,
        Err(err) => {
            error!("practice-service configuration error: {err}");
            std::process::exit(1);
        }
    };

    let listener = match TcpListener::bind(bind_addr).await {
        Ok(l) => l,
        Err(err) => {
            error!("failed to bind practice-service to {bind_addr}: {err}");
            std::process::exit(1);
        }
    };
    info!("practice-service listening on http://{bind_addr}");

    if let Err(err) = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
    {
        error!("practice-service server error: {err}");
        std::process::exit(1);
    }
    info!("practice-service shut down cleanly");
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

fn read_dotenv_var(name: &str) -> Option<String> {
    let raw = std::fs::read_to_string(".env").ok()?;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == name
        {
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}
