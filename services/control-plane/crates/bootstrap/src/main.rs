#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod runtime;
mod sample_repos;

use std::{path::PathBuf, process::ExitCode, sync::Arc, time::Duration};

use async_trait::async_trait;
use control_plane_adapter_postgres::PostgresControlPlaneStore;
use control_plane_api_http::{ApiState, AuthError, RequestAuthenticator, build_router};
use control_plane_application::{ControlPlaneService, HealthService, SystemClock, UuidV7Generator};
use control_plane_ports::ReadinessProbe;
use http::HeaderMap;
use platform_config::ControlPlaneConfig;
use platform_security::{ActorRole, AuthContext, SignedTokenCodec};
use platform_telemetry::init_tracing;
use platform_types::OrganizationId;
use runtime::LightweightOnDemandRuntime;
use sqlx::postgres::PgPoolOptions;
use tokio::{net::TcpListener, signal};
use tracing::{error, info};
use uuid::Uuid;

struct SignedBearerAuthenticator {
    codec: SignedTokenCodec,
    allow_legacy_unverified: bool,
}

impl SignedBearerAuthenticator {
    fn from_env_checked() -> Result<Self, String> {
        let is_prod = platform_security::is_prod_runtime();
        let codec = SignedTokenCodec::from_env_strict(is_prod)?;
        let allow_legacy_unverified =
            !is_prod && std::env::var("ALLOW_LEGACY_UNVERIFIED_TOKENS").as_deref() == Ok("true");
        Ok(Self {
            codec,
            allow_legacy_unverified,
        })
    }
}

#[async_trait]
impl RequestAuthenticator for SignedBearerAuthenticator {
    async fn authenticate(&self, headers: &HeaderMap) -> Result<AuthContext, AuthError> {
        let header = headers
            .get(http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| AuthError("missing Authorization bearer token".to_string()))?;

        let token = header
            .strip_prefix("Bearer ")
            .ok_or_else(|| AuthError("invalid Authorization scheme".to_string()))?;

        if token.starts_with("v1.") {
            return self.codec.verify(token).map_err(AuthError);
        }

        if !self.allow_legacy_unverified {
            return Err(AuthError(
                "unsigned legacy bearer tokens are disabled; obtain a signed session token"
                    .to_string(),
            ));
        }

        let parts: Vec<&str> = token.split(':').collect();
        if parts.len() != 3 {
            return Err(AuthError("invalid bearer token format".to_string()));
        }
        let org_id = Uuid::parse_str(parts[0]).map_err(|e| AuthError(e.to_string()))?;
        let actor_id = Uuid::parse_str(parts[1]).map_err(|e| AuthError(e.to_string()))?;
        let role = match parts[2] {
            "recruiter" => ActorRole::Recruiter,
            "candidate" => ActorRole::Candidate,
            "operator" => ActorRole::PlatformOperator,
            _ => return Err(AuthError("unknown role claim".to_string())),
        };
        Ok(AuthContext {
            actor_id,
            organization_id: OrganizationId::from_uuid(org_id),
            role,
            candidate_id: (role == ActorRole::Candidate).then_some(actor_id.into()),
            bound_workspace_id: None,
        })
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let config = match ControlPlaneConfig::from_env() {
        Ok(c) => c,
        Err(err) => {
            eprintln!("configuration error: {err}");
            return ExitCode::FAILURE;
        }
    };

    if let Err(err) = init_tracing(&config.telemetry) {
        eprintln!("telemetry initialization error: {err}");
        return ExitCode::FAILURE;
    }

    let pool = match PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .min_connections(config.database.min_connections)
        .acquire_timeout(Duration::from_millis(config.database.acquire_timeout_ms))
        .connect_lazy(&config.database.url)
    {
        Ok(p) => p,
        Err(err) => {
            error!(error = %err, "failed to configure PostgreSQL pool");
            return ExitCode::FAILURE;
        }
    };

    let pg_store = Arc::new(PostgresControlPlaneStore::new(pool));
    if std::env::var("RUN_MIGRATIONS").as_deref() == Ok("true")
        && let Err(err) = pg_store.run_migrations().await
    {
        error!(error = %err, "failed to run database migrations");
        return ExitCode::FAILURE;
    }

    let gateway_url =
        std::env::var("EDGE_GATEWAY_URL").unwrap_or_else(|_| "http://127.0.0.1:8090".to_string());
    let data_root = PathBuf::from(
        std::env::var("PLATFORM_DATA_DIR").unwrap_or_else(|_| ".platform-data".to_string()),
    );
    let runtime = match LightweightOnDemandRuntime::new(data_root, gateway_url) {
        Ok(r) => Arc::new(r),
        Err(err) => {
            error!(error = %err, "failed to initialize lightweight on-demand runtime");
            return ExitCode::FAILURE;
        }
    };

    let probes: Vec<Arc<dyn ReadinessProbe>> = vec![pg_store.clone()];
    let health = Arc::new(HealthService::new(
        config.service_name.clone(),
        env!("CARGO_PKG_VERSION"),
        probes,
    ));

    let control_plane = Arc::new(ControlPlaneService::new(
        pg_store.clone(),
        pg_store.clone(),
        pg_store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        config.cell_id.clone(),
    ));

    let authenticator = match SignedBearerAuthenticator::from_env_checked() {
        Ok(a) => Arc::new(a),
        Err(err) => {
            error!(error = %err, "authentication codec initialization error");
            return ExitCode::FAILURE;
        }
    };

    let api_state = ApiState {
        health,
        control_plane,
        authenticator,
        runtime: Some(runtime),
        invites: Some(pg_store),
    };

    let reaper_state = api_state.clone();
    let (reaper_stop_tx, mut reaper_stop_rx) = tokio::sync::oneshot::channel::<()>();
    let reaper_handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(15));
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    control_plane_api_http::sweep_expired_invites(&reaper_state).await;
                }
                _ = &mut reaper_stop_rx => {
                    break;
                }
            }
        }
    });

    let app = build_router(
        api_state,
        config.request_timeout(),
        config.http.max_body_bytes,
    );

    let listener = match TcpListener::bind(config.http.bind_addr).await {
        Ok(l) => l,
        Err(err) => {
            error!(error = %err, bind_addr = %config.http.bind_addr, "failed to bind HTTP listener");
            let _ = reaper_stop_tx.send(());
            let _ = reaper_handle.await;
            return ExitCode::FAILURE;
        }
    };

    info!(
        service = %config.service_name,
        cell_id = %config.cell_id,
        bind_addr = %config.http.bind_addr,
        "control-plane listening"
    );

    if let Err(err) = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
    {
        error!(error = %err, "HTTP server terminated with error");
        let _ = reaper_stop_tx.send(());
        let _ = reaper_handle.await;
        return ExitCode::FAILURE;
    }

    let _ = reaper_stop_tx.send(());
    let _ = reaper_handle.await;

    info!("control-plane shut down cleanly");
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
