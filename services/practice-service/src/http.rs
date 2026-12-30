use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use platform_security::{SignedTokenCodec, is_prod_runtime};
use serde::Deserialize;
use tower_http::cors::CorsLayer;
use uuid::Uuid;

use crate::{
    application::PracticeService, domain::PracticeDomainError, ports::PracticeServiceError,
};

#[derive(Clone)]
struct PracticeApiState {
    pub service: Arc<PracticeService>,
    pub token_codec: Arc<SignedTokenCodec>,
}

pub fn build_router(service: Arc<PracticeService>) -> Router {
    let codec = Arc::new(
        SignedTokenCodec::from_env_strict(is_prod_runtime()).unwrap_or_else(|e| {
            tracing::error!("AUTH_SIGNING_SECRET error: {e}");
            SignedTokenCodec::from_env()
        }),
    );
    build_router_with_codec(service, codec)
}

pub fn build_router_with_codec(
    service: Arc<PracticeService>,
    token_codec: Arc<SignedTokenCodec>,
) -> Router {
    let raw_origins = std::env::var("PRACTICE_ALLOWED_ORIGINS").unwrap_or_else(|_| {
        "http://127.0.0.1:5175,http://localhost:5175,http://127.0.0.1:5174,http://localhost:5174"
            .to_string()
    });
    let origins: Vec<HeaderValue> = raw_origins
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter_map(|s| HeaderValue::from_str(s).ok())
        .collect();
    let cors = if origins.is_empty() {
        CorsLayer::new()
    } else {
        CorsLayer::new()
            .allow_origin(origins)
            .allow_methods([Method::GET, Method::POST, Method::DELETE, Method::OPTIONS])
            .allow_headers([
                http::header::AUTHORIZATION,
                http::header::CONTENT_TYPE,
                http::header::ACCEPT,
            ])
    };

    Router::new()
        .route("/health/live", get(health_live))
        .route("/v1/practice/session", post(create_learner_session))
        .route("/v1/practice/challenges", get(list_challenges))
        .route("/v1/practice/challenges/sync", post(sync_challenges))
        .route("/v1/practice/challenges/{slug}/start", post(start_attempt))
        .route("/v1/practice/attempts", get(list_attempts))
        .route("/v1/practice/attempts/{attempt_id}", delete(delete_attempt))
        .route(
            "/v1/practice/attempts/{attempt_id}/analysis",
            get(get_analysis),
        )
        .route(
            "/v1/practice/attempts/{attempt_id}/ai-coach",
            post(generate_ai_coach),
        )
        .route("/v1/practice/analytics/summary", get(learner_summary))
        .layer(cors)
        .with_state(PracticeApiState {
            service,
            token_codec,
        })
}

fn sanitize_handle(raw: &str) -> Result<String, PracticeServiceError> {
    let clean = raw.trim().to_ascii_lowercase();
    if clean.is_empty() {
        return Ok("guest".to_string());
    }
    if clean.len() > 64 {
        return Err(
            PracticeDomainError::Validation("handle must be <= 64 chars".to_string()).into(),
        );
    }
    Ok(clean)
}

fn extract_optional_learner(state: &PracticeApiState, headers: &HeaderMap) -> Option<String> {
    let hdr = headers
        .get(http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())?;
    let tok = hdr.strip_prefix("Bearer ")?.trim();
    state
        .token_codec
        .verify_scoped_claim("practice-learner", tok)
        .ok()
}

fn require_learner(
    state: &PracticeApiState,
    headers: &HeaderMap,
) -> Result<String, PracticeServiceError> {
    let hdr = headers
        .get(http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            PracticeDomainError::Unauthorized("missing learner bearer token".to_string())
        })?;
    let tok = hdr.strip_prefix("Bearer ").map(str::trim).ok_or_else(|| {
        PracticeDomainError::Unauthorized("invalid Authorization scheme".to_string())
    })?;
    state
        .token_codec
        .verify_scoped_claim("practice-learner", tok)
        .map_err(|e| PracticeDomainError::Unauthorized(e).into())
}

#[derive(Debug, Deserialize)]
struct CreateSessionBody {
    #[serde(default = "default_guest")]
    learner_handle: String,
}

async fn create_learner_session(
    State(state): State<PracticeApiState>,
    Json(body): Json<CreateSessionBody>,
) -> Response {
    let handle = match sanitize_handle(&body.learner_handle) {
        Ok(h) => h,
        Err(e) => return map_error(e),
    };
    let token = state
        .token_codec
        .issue_scoped_claim("practice-learner", &handle);
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "learner_handle": handle,
            "token": token,
        })),
    )
        .into_response()
}

async fn health_live() -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "service": "practice-service",
            "status": "ok"
        })),
    )
}

async fn list_challenges(State(state): State<PracticeApiState>, headers: HeaderMap) -> Response {
    let learner = extract_optional_learner(&state, &headers);
    match state.service.list_catalog(learner.as_deref()).await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(e) => map_error(e),
    }
}

async fn sync_challenges(State(state): State<PracticeApiState>, headers: HeaderMap) -> Response {
    if let Err(e) = require_learner(&state, &headers) {
        return map_error(e);
    }
    match state.service.sync_catalog().await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(e) => map_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct StartPracticeBody {
    #[serde(default = "default_ai_mode")]
    ai_mode: String,
    #[serde(default)]
    duration_minutes: Option<u32>,
}

fn default_guest() -> String {
    "guest".to_string()
}

fn default_ai_mode() -> String {
    "read_only".to_string()
}

async fn start_attempt(
    State(state): State<PracticeApiState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Json(body): Json<StartPracticeBody>,
) -> Response {
    let caller = match require_learner(&state, &headers) {
        Ok(h) => h,
        Err(e) => return map_error(e),
    };
    match state
        .service
        .start_practice_attempt(&slug, &caller, &body.ai_mode, body.duration_minutes)
        .await
    {
        Ok(attempt) => (StatusCode::CREATED, Json(attempt)).into_response(),
        Err(e) => map_error(e),
    }
}

async fn list_attempts(State(state): State<PracticeApiState>, headers: HeaderMap) -> Response {
    let caller = match require_learner(&state, &headers) {
        Ok(h) => h,
        Err(e) => return map_error(e),
    };
    match state.service.list_attempts(Some(&caller)).await {
        Ok(attempts) => (StatusCode::OK, Json(attempts)).into_response(),
        Err(e) => map_error(e),
    }
}

async fn get_analysis(
    State(state): State<PracticeApiState>,
    headers: HeaderMap,
    Path(attempt_id): Path<Uuid>,
) -> Response {
    let caller = match require_learner(&state, &headers) {
        Ok(h) => h,
        Err(e) => return map_error(e),
    };
    if let Err(e) = state
        .service
        .verify_attempt_owner(attempt_id, &caller)
        .await
    {
        return map_error(e);
    }
    match state.service.get_attempt_analysis(attempt_id).await {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(e) => map_error(e),
    }
}

async fn delete_attempt(
    State(state): State<PracticeApiState>,
    headers: HeaderMap,
    Path(attempt_id): Path<Uuid>,
) -> Response {
    let caller = match require_learner(&state, &headers) {
        Ok(h) => h,
        Err(e) => return map_error(e),
    };
    if let Err(e) = state
        .service
        .verify_attempt_owner(attempt_id, &caller)
        .await
    {
        return map_error(e);
    }
    match state.service.delete_attempt(attempt_id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => map_error(e),
    }
}

async fn generate_ai_coach(
    State(state): State<PracticeApiState>,
    headers: HeaderMap,
    Path(attempt_id): Path<Uuid>,
) -> Response {
    let caller = match require_learner(&state, &headers) {
        Ok(h) => h,
        Err(e) => return map_error(e),
    };
    if let Err(e) = state
        .service
        .verify_attempt_owner(attempt_id, &caller)
        .await
    {
        return map_error(e);
    }
    match state.service.generate_ai_coach_review(attempt_id).await {
        Ok(review) => (StatusCode::OK, Json(review)).into_response(),
        Err(e) => map_error(e),
    }
}

async fn learner_summary(State(state): State<PracticeApiState>, headers: HeaderMap) -> Response {
    let caller = match require_learner(&state, &headers) {
        Ok(h) => h,
        Err(e) => return map_error(e),
    };
    match state.service.get_learner_summary(&caller).await {
        Ok(summary) => (StatusCode::OK, Json(summary)).into_response(),
        Err(e) => map_error(e),
    }
}

fn map_error(err: PracticeServiceError) -> Response {
    let (status, code) = match &err {
        PracticeServiceError::Domain(PracticeDomainError::ChallengeNotFound(_))
        | PracticeServiceError::Domain(PracticeDomainError::AttemptNotFound(_)) => {
            (StatusCode::NOT_FOUND, "NOT_FOUND")
        }
        PracticeServiceError::Domain(PracticeDomainError::Validation(_)) => {
            (StatusCode::BAD_REQUEST, "VALIDATION_ERROR")
        }
        PracticeServiceError::Domain(PracticeDomainError::Unauthorized(_)) => {
            (StatusCode::UNAUTHORIZED, "UNAUTHORIZED")
        }
        PracticeServiceError::Domain(PracticeDomainError::Forbidden(_)) => {
            (StatusCode::FORBIDDEN, "FORBIDDEN")
        }
        PracticeServiceError::Domain(PracticeDomainError::SolutionLockedUntilSubmitted) => {
            (StatusCode::FORBIDDEN, "SOLUTION_LOCKED")
        }
        PracticeServiceError::Upstream(_) => (StatusCode::BAD_GATEWAY, "UPSTREAM_ERROR"),
        PracticeServiceError::Storage(_) => (StatusCode::INTERNAL_SERVER_ERROR, "STORAGE_ERROR"),
    };
    (
        status,
        Json(serde_json::json!({
            "error": code,
            "message": err.to_string(),
        })),
    )
        .into_response()
}
