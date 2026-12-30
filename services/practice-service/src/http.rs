use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use serde::Deserialize;
use tower_http::cors::{Any, CorsLayer};
use uuid::Uuid;

use crate::{
    application::PracticeService, domain::PracticeDomainError, ports::PracticeServiceError,
};

#[derive(Clone)]
pub struct PracticeApiState {
    pub service: Arc<PracticeService>,
}

pub fn build_router(service: Arc<PracticeService>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST, Method::DELETE, Method::OPTIONS])
        .allow_headers(Any);

    Router::new()
        .route("/health/live", get(health_live))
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
        .with_state(PracticeApiState { service })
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

#[derive(Debug, Deserialize)]
struct LearnerQuery {
    #[serde(default)]
    learner_handle: Option<String>,
}

async fn list_challenges(
    State(state): State<PracticeApiState>,
    Query(query): Query<LearnerQuery>,
) -> Response {
    match state
        .service
        .list_catalog(query.learner_handle.as_deref())
        .await
    {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(e) => map_error(e),
    }
}

async fn sync_challenges(State(state): State<PracticeApiState>) -> Response {
    match state.service.sync_catalog().await {
        Ok(items) => (StatusCode::OK, Json(items)).into_response(),
        Err(e) => map_error(e),
    }
}

#[derive(Debug, Deserialize)]
struct StartPracticeBody {
    #[serde(default = "default_guest")]
    learner_handle: String,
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
    Path(slug): Path<String>,
    Json(body): Json<StartPracticeBody>,
) -> Response {
    match state
        .service
        .start_practice_attempt(
            &slug,
            &body.learner_handle,
            &body.ai_mode,
            body.duration_minutes,
        )
        .await
    {
        Ok(attempt) => (StatusCode::CREATED, Json(attempt)).into_response(),
        Err(e) => map_error(e),
    }
}

async fn list_attempts(
    State(state): State<PracticeApiState>,
    Query(query): Query<LearnerQuery>,
) -> Response {
    match state
        .service
        .list_attempts(query.learner_handle.as_deref())
        .await
    {
        Ok(attempts) => (StatusCode::OK, Json(attempts)).into_response(),
        Err(e) => map_error(e),
    }
}

async fn get_analysis(
    State(state): State<PracticeApiState>,
    Path(attempt_id): Path<Uuid>,
) -> Response {
    match state.service.get_attempt_analysis(attempt_id).await {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(e) => map_error(e),
    }
}

async fn delete_attempt(
    State(state): State<PracticeApiState>,
    Path(attempt_id): Path<Uuid>,
) -> Response {
    match state.service.delete_attempt(attempt_id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => map_error(e),
    }
}

async fn generate_ai_coach(
    State(state): State<PracticeApiState>,
    Path(attempt_id): Path<Uuid>,
) -> Response {
    match state.service.generate_ai_coach_review(attempt_id).await {
        Ok(review) => (StatusCode::OK, Json(review)).into_response(),
        Err(e) => map_error(e),
    }
}

async fn learner_summary(
    State(state): State<PracticeApiState>,
    Query(query): Query<LearnerQuery>,
) -> Response {
    let handle = query.learner_handle.as_deref().unwrap_or("guest");
    match state.service.get_learner_summary(handle).await {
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
