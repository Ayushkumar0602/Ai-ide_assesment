#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{any, delete, get, post},
};
use chrono::{DateTime, Utc};
use hyper_util::rt::TokioIo;
use platform_security::{SignedTokenCodec, constant_time_eq};
use platform_types::{CandidateId, OrganizationId, WorkspaceId};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use tower_http::{cors::CorsLayer, timeout::TimeoutLayer};
use tracing::{info, warn};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewRoute {
    pub preview_token: String,
    pub organization_id: OrganizationId,
    pub candidate_id: CandidateId,
    pub workspace_id: WorkspaceId,
    pub service_name: String,
    pub upstream_host: IpAddr,
    pub internal_port: u16,
    pub healthy: bool,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeRoute {
    pub workspace_id: WorkspaceId,
    pub organization_id: OrganizationId,
    pub candidate_id: CandidateId,
    pub upstream_host: IpAddr,
    pub internal_port: u16,
    pub healthy: bool,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum GatewayError {
    #[error("forbidden preview target address or port: {0}")]
    BlockedTarget(String),
    #[error("preview route not found")]
    NotFound,
}

/// Validates that an upstream IP is NOT a cloud metadata IP, multicast, or link-local infrastructure target.
#[must_use]
pub fn is_forbidden_upstream_ip(ip: IpAddr, allow_loopback_for_local_dev: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            if v4 == Ipv4Addr::new(169, 254, 169, 254)
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_unspecified()
                || v4.is_broadcast()
            {
                return true;
            }
            if v4.is_loopback() && !allow_loopback_for_local_dev {
                return true;
            }
            false
        }
        IpAddr::V6(v6) => {
            if let Some(mapped_v4) = v6.to_ipv4_mapped() {
                return is_forbidden_upstream_ip(
                    IpAddr::V4(mapped_v4),
                    allow_loopback_for_local_dev,
                );
            }
            let metadata_v6: Ipv6Addr = "fd00:ec2::254".parse().unwrap_or(Ipv6Addr::UNSPECIFIED);
            let is_link_local_v6 = (v6.segments()[0] & 0xffc0) == 0xfe80;
            if v6 == metadata_v6 || is_link_local_v6 || v6.is_multicast() || v6.is_unspecified() {
                return true;
            }
            if v6.is_loopback() && !allow_loopback_for_local_dev {
                return true;
            }
            false
        }
    }
}

fn is_reserved_control_plane_port(port: u16) -> bool {
    matches!(
        port,
        5432 | 6379 | 4222 | 8080 | 8085 | 8090 | 5173 | 5174 | 5175
    )
}

#[derive(Clone)]
pub struct PreviewRouteRegistry {
    preview_domain: String,
    allow_loopback_for_local_dev: bool,
    routes: Arc<Mutex<HashMap<String, PreviewRoute>>>,
    ide_routes: Arc<Mutex<HashMap<WorkspaceId, IdeRoute>>>,
}

impl PreviewRouteRegistry {
    #[must_use]
    pub fn new(preview_domain: impl Into<String>, allow_loopback_for_local_dev: bool) -> Self {
        Self {
            preview_domain: preview_domain.into(),
            allow_loopback_for_local_dev,
            routes: Arc::new(Mutex::new(HashMap::new())),
            ide_routes: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn register_route(&self, route: PreviewRoute) -> Result<String, GatewayError> {
        if route.internal_port < 1024
            || is_reserved_control_plane_port(route.internal_port)
            || is_forbidden_upstream_ip(route.upstream_host, self.allow_loopback_for_local_dev)
        {
            return Err(GatewayError::BlockedTarget(format!(
                "{}:{}",
                route.upstream_host, route.internal_port
            )));
        }
        let origin_url = format!("https://{}.{}", route.preview_token, self.preview_domain);
        if let Ok(mut guard) = self.routes.lock() {
            guard.insert(route.preview_token.clone(), route);
        }
        Ok(origin_url)
    }

    pub fn register_ide_route(&self, route: IdeRoute) -> Result<(), GatewayError> {
        if route.internal_port < 1024
            || is_reserved_control_plane_port(route.internal_port)
            || is_forbidden_upstream_ip(route.upstream_host, self.allow_loopback_for_local_dev)
        {
            return Err(GatewayError::BlockedTarget(format!(
                "{}:{}",
                route.upstream_host, route.internal_port
            )));
        }
        if let Ok(mut guard) = self.ide_routes.lock() {
            guard.insert(route.workspace_id, route);
        }
        Ok(())
    }

    pub fn deregister_port(&self, workspace_id: WorkspaceId, internal_port: u16) -> usize {
        let Ok(mut guard) = self.routes.lock() else {
            return 0;
        };
        let before = guard.len();
        guard.retain(|_, r| !(r.workspace_id == workspace_id && r.internal_port == internal_port));
        before.saturating_sub(guard.len())
    }

    #[must_use]
    pub fn lookup(&self, preview_token: &str) -> Option<PreviewRoute> {
        self.routes
            .lock()
            .ok()
            .and_then(|g| g.get(preview_token).cloned())
    }

    #[must_use]
    pub fn lookup_ide(&self, workspace_id: WorkspaceId) -> Option<IdeRoute> {
        self.ide_routes
            .lock()
            .ok()
            .and_then(|g| g.get(&workspace_id).cloned())
    }
}

#[derive(Clone)]
pub struct GatewayState {
    pub registry: PreviewRouteRegistry,
    pub http_client: reqwest::Client,
    pub portal_origin: String,
    pub allow_unauthenticated_local_preview: bool,
    pub internal_secret: Option<String>,
    pub token_codec: Arc<SignedTokenCodec>,
}

impl GatewayState {
    pub fn new(
        registry: PreviewRouteRegistry,
        portal_origin: impl Into<String>,
    ) -> Result<Self, String> {
        // Never automatically follow redirects to prevent SSRF redirect chaining to metadata IPs.
        let http_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            registry,
            http_client,
            portal_origin: portal_origin.into(),
            allow_unauthenticated_local_preview: false,
            internal_secret: None,
            token_codec: Arc::new(SignedTokenCodec::from_env()),
        })
    }

    #[must_use]
    pub fn with_local_browser_mode(mut self, enabled: bool) -> Self {
        self.allow_unauthenticated_local_preview = enabled;
        self
    }

    #[must_use]
    pub fn with_internal_secret(mut self, secret: impl Into<String>) -> Self {
        let s = secret.into();
        if !s.trim().is_empty() {
            self.internal_secret = Some(s);
        }
        self
    }

    #[must_use]
    pub fn with_token_codec(mut self, codec: SignedTokenCodec) -> Self {
        self.token_codec = Arc::new(codec);
        self
    }
}

fn check_internal_secret(state: &GatewayState, headers: &HeaderMap) -> bool {
    // Fail closed when internal secret is not configured.
    let Some(expected) = &state.internal_secret else {
        return false;
    };
    if expected.trim().is_empty() {
        return false;
    }
    let Some(provided) = headers
        .get("x-internal-gateway-secret")
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    constant_time_eq(provided.as_bytes(), expected.as_bytes())
}

fn extract_signed_token(req: &Request) -> Option<(String, bool)> {
    if let Some(auth_hdr) = req
        .headers()
        .get(http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        && let Some(tok) = auth_hdr.strip_prefix("Bearer ")
    {
        return Some((tok.trim().to_string(), false));
    }
    if let Some(tok) = req
        .headers()
        .get("x-gateway-auth")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some((tok.to_string(), false));
    }
    if let Some(query) = req.uri().query() {
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=')
                && matches!(k, "token" | "auth")
                && !v.is_empty()
            {
                return Some((v.to_string(), true));
            }
        }
    }
    if let Some(cookie_hdr) = req
        .headers()
        .get(http::header::COOKIE)
        .and_then(|v| v.to_str().ok())
    {
        for item in cookie_hdr.split(';') {
            if let Some((k, v)) = item.trim().split_once('=')
                && k == "cloud_ide_gw_auth"
                && !v.trim().is_empty()
            {
                return Some((v.trim().to_string(), false));
            }
        }
    }
    None
}

fn authorize_gateway_request(
    state: &GatewayState,
    req: &Request,
    organization_id: OrganizationId,
    candidate_id: CandidateId,
    workspace_id: WorkspaceId,
) -> Result<Option<String>, Response> {
    if state.allow_unauthenticated_local_preview {
        return Ok(None);
    }
    let Some((raw_token, from_query)) = extract_signed_token(req) else {
        return Err((StatusCode::UNAUTHORIZED, "missing signed gateway auth").into_response());
    };
    let Ok(auth) = state.token_codec.verify(&raw_token) else {
        return Err((StatusCode::UNAUTHORIZED, "invalid signed gateway auth").into_response());
    };
    if auth
        .require_workspace(organization_id, candidate_id, workspace_id)
        .is_err()
    {
        return Err((
            StatusCode::FORBIDDEN,
            "cross-workspace gateway access denied",
        )
            .into_response());
    }
    Ok(from_query.then_some(raw_token))
}

pub fn build_preview_router(state: GatewayState) -> Router {
    let origins: Vec<HeaderValue> = state
        .portal_origin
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
            .allow_methods([
                Method::GET,
                Method::POST,
                Method::PUT,
                Method::PATCH,
                Method::DELETE,
                Method::OPTIONS,
            ])
            .allow_headers([
                http::header::AUTHORIZATION,
                http::header::CONTENT_TYPE,
                http::header::ACCEPT,
                http::header::HeaderName::from_static("x-gateway-auth"),
            ])
    };

    Router::new()
        .route(
            "/healthz",
            get(|| async { Json(serde_json::json!({"status":"ok","service":"edge-gateway"})) }),
        )
        .route(
            "/readyz",
            get(|| async { Json(serde_json::json!({"status":"ok","service":"edge-gateway"})) }),
        )
        .route("/internal/ide-routes", post(register_ide_route_handler))
        .route(
            "/internal/preview-routes",
            post(register_preview_route_handler),
        )
        .route(
            "/internal/preview-routes/{workspace_id}/{port}",
            delete(deregister_preview_route_handler),
        )
        .route("/ws/{workspace_id}/ide", any(proxy_ide_root))
        .route("/ws/{workspace_id}/ide/", any(proxy_ide_root_slash))
        .route("/ws/{workspace_id}/ide/{*rest}", any(proxy_ide_path))
        .route("/preview/{token}", any(proxy_preview_root))
        .route("/preview/{token}/", any(proxy_preview_root))
        .route("/preview/{token}/{*rest}", any(proxy_preview_path))
        .with_state(state)
        .layer(cors)
        .layer(DefaultBodyLimit::max(8 * 1024 * 1024))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::GATEWAY_TIMEOUT,
            Duration::from_secs(30),
        ))
}

async fn register_ide_route_handler(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !check_internal_secret(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            "unauthorized internal gateway call",
        )
            .into_response();
    }
    let route: IdeRoute = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, format!("invalid route json: {e}")).into_response();
        }
    };
    match state.registry.register_ide_route(route) {
        Ok(()) => StatusCode::CREATED.into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn register_preview_route_handler(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !check_internal_secret(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            "unauthorized internal gateway call",
        )
            .into_response();
    }
    let route: PreviewRoute = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, format!("invalid route json: {e}")).into_response();
        }
    };
    match state.registry.register_route(route) {
        Ok(origin) => (
            StatusCode::CREATED,
            Json(serde_json::json!({"origin": origin})),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn deregister_preview_route_handler(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Path((workspace_id, port)): Path<(Uuid, u16)>,
) -> Response {
    if !check_internal_secret(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            "unauthorized internal gateway call",
        )
            .into_response();
    }
    let removed = state
        .registry
        .deregister_port(WorkspaceId::from_uuid(workspace_id), port);
    (
        StatusCode::OK,
        Json(serde_json::json!({ "removed": removed })),
    )
        .into_response()
}

async fn proxy_ide_root(Path(workspace_id): Path<Uuid>, req: Request) -> Response {
    let query = req.uri().query().map_or(String::new(), |q| format!("?{q}"));
    let target = format!("/ws/{workspace_id}/ide/{query}");
    Response::builder()
        .status(StatusCode::TEMPORARY_REDIRECT)
        .header(http::header::LOCATION, target)
        .body(Body::empty())
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn proxy_ide_root_slash(
    State(state): State<GatewayState>,
    Path(workspace_id): Path<Uuid>,
    req: Request,
) -> Response {
    proxy_ide_inner(state, workspace_id, String::new(), req).await
}

async fn proxy_ide_path(
    State(state): State<GatewayState>,
    Path((workspace_id, rest)): Path<(Uuid, String)>,
    req: Request,
) -> Response {
    proxy_ide_inner(state, workspace_id, rest, req).await
}

fn strip_auth_query_params(raw_query: Option<&str>) -> String {
    let Some(q) = raw_query else {
        return String::new();
    };
    let filtered: Vec<&str> = q
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter(|pair| {
            let key = pair.split('=').next().unwrap_or("");
            !matches!(key, "token" | "auth")
        })
        .collect();
    if filtered.is_empty() {
        String::new()
    } else {
        format!("?{}", filtered.join("&"))
    }
}

async fn proxy_ide_inner(
    state: GatewayState,
    workspace_id: Uuid,
    rest: String,
    req: Request,
) -> Response {
    if rest.split('/').any(|seg| seg == "..") || rest.contains('\\') {
        return (StatusCode::BAD_REQUEST, "invalid IDE path").into_response();
    }
    let Some(route) = state
        .registry
        .lookup_ide(WorkspaceId::from_uuid(workspace_id))
    else {
        return (StatusCode::NOT_FOUND, "workspace IDE route not registered").into_response();
    };
    let query_tok = match authorize_gateway_request(
        &state,
        &req,
        route.organization_id,
        route.candidate_id,
        route.workspace_id,
    ) {
        Ok(tok) => tok,
        Err(resp) => return resp,
    };
    if !route.healthy {
        return (StatusCode::SERVICE_UNAVAILABLE, "workspace IDE unhealthy").into_response();
    }
    if is_forbidden_upstream_ip(
        route.upstream_host,
        state.registry.allow_loopback_for_local_dev,
    ) {
        return (StatusCode::FORBIDDEN, "upstream address blocked").into_response();
    }

    let addr = SocketAddr::new(route.upstream_host, route.internal_port);
    let query = strip_auth_query_params(req.uri().query());
    let upstream_path = if rest.is_empty() {
        format!("/{query}")
    } else {
        format!("/{rest}{query}")
    };

    if is_websocket_upgrade(req.headers()) {
        return forward_websocket(addr, &upstream_path, req).await;
    }

    let mut resp = forward_http(
        &state.http_client,
        addr,
        &upstream_path,
        req,
        true,
        Some(&format!("/ws/{workspace_id}/ide")),
    )
    .await;
    if let Some(tok) = query_tok
        && let Ok(val) = HeaderValue::from_str(&format!(
            "cloud_ide_gw_auth={tok}; Path=/ws/{workspace_id}/ide; HttpOnly; SameSite=Lax"
        ))
    {
        resp.headers_mut().append(http::header::SET_COOKIE, val);
    }
    resp
}

async fn proxy_preview_root(
    State(state): State<GatewayState>,
    Path(token): Path<String>,
    req: Request,
) -> Response {
    proxy_inner(state, token, String::new(), req).await
}

async fn proxy_preview_path(
    State(state): State<GatewayState>,
    Path((token, rest)): Path<(String, String)>,
    req: Request,
) -> Response {
    proxy_inner(state, token, rest, req).await
}

async fn proxy_inner(state: GatewayState, token: String, rest: String, req: Request) -> Response {
    // Reject path traversal in preview URL
    if rest.split('/').any(|seg| seg == "..") || rest.contains('\\') {
        return (StatusCode::BAD_REQUEST, "invalid preview path").into_response();
    }

    let Some(route) = state.registry.lookup(&token) else {
        return (StatusCode::NOT_FOUND, "preview route not registered").into_response();
    };

    let query_tok = match authorize_gateway_request(
        &state,
        &req,
        route.organization_id,
        route.candidate_id,
        route.workspace_id,
    ) {
        Ok(tok) => tok,
        Err(resp) => return resp,
    };

    if !route.healthy || route.expires_at <= Utc::now() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "preview route unavailable or expired",
        )
            .into_response();
    }

    if is_forbidden_upstream_ip(
        route.upstream_host,
        state.registry.allow_loopback_for_local_dev,
    ) {
        return (StatusCode::FORBIDDEN, "upstream address blocked").into_response();
    }

    let addr = SocketAddr::new(route.upstream_host, route.internal_port);
    let query = strip_auth_query_params(req.uri().query());
    let upstream_path = if rest.is_empty() {
        format!("/{query}")
    } else {
        format!("/{rest}{query}")
    };

    if is_websocket_upgrade(req.headers()) {
        return forward_websocket(addr, &upstream_path, req).await;
    }

    let mut resp = forward_http(&state.http_client, addr, &upstream_path, req, false, None).await;
    let headers_mut = resp.headers_mut();
    if let Some(tok) = query_tok
        && let Ok(val) = HeaderValue::from_str(&format!(
            "cloud_ide_gw_auth={tok}; Path=/preview/{token}; HttpOnly; SameSite=Lax"
        ))
    {
        headers_mut.append(http::header::SET_COOKIE, val);
    }
    headers_mut.insert(
        http::header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self' 'unsafe-inline' 'unsafe-eval' ws: wss: data:;",
        ),
    );
    headers_mut.insert(
        http::header::HeaderName::from_static("x-preview-isolated-origin"),
        HeaderValue::from_static("true"),
    );
    resp
}

fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    headers
        .get(http::header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
}

async fn forward_http(
    client: &reqwest::Client,
    addr: SocketAddr,
    upstream_path: &str,
    req: Request,
    is_ide_proxy: bool,
    ide_prefix: Option<&str>,
) -> Response {
    let method: Method = req.method().clone();
    let in_headers = req.headers().clone();
    let target_url = format!("http://{addr}{upstream_path}");

    let req_bytes = match axum::body::to_bytes(req.into_body(), 8 * 1024 * 1024).await {
        Ok(b) => b,
        Err(_) => return (StatusCode::PAYLOAD_TOO_LARGE, "body too large").into_response(),
    };

    let mut builder = client.request(method, &target_url).body(req_bytes);
    for (name, val) in &in_headers {
        if matches!(
            name.as_str(),
            "host"
                | "connection"
                | "content-length"
                | "accept-encoding"
                | "x-gateway-auth"
                | "x-internal-gateway-secret"
                | "authorization"
                | "cookie"
        ) {
            continue;
        }
        builder = builder.header(name, val);
    }

    let wants_json = upstream_path.starts_with("/api")
        || in_headers
            .get(http::header::ACCEPT)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|a| a.contains("application/json"));

    let upstream_res = match builder.send().await {
        Ok(r) => r,
        Err(err) => {
            warn!(error = %err, target = %target_url, "upstream HTTP proxy failure");
            if wants_json {
                return (
                    StatusCode::BAD_GATEWAY,
                    Json(serde_json::json!({
                        "error": "upstream_error",
                        "message": "Preview application server crashed or is offline. Click Restart Server or check Preview Logs."
                    })),
                )
                    .into_response();
            }
            return (StatusCode::BAD_GATEWAY, "upstream error").into_response();
        }
    };

    let status = upstream_res.status();
    if status.is_redirection()
        && let Some(loc) = upstream_res.headers().get(http::header::LOCATION)
        && let Ok(loc_str) = loc.to_str()
    {
        let lower = loc_str.trim().to_ascii_lowercase();
        let unsafe_literal = lower.contains("169.254.169.254")
            || lower.contains("fd00:ec2::254")
            || lower.contains("metadata.google.internal")
            || (!is_ide_proxy
                && (lower.starts_with("http://localhost")
                    || lower.starts_with("https://localhost")
                    || lower.starts_with("http://127.")
                    || lower.starts_with("https://127.")
                    || lower.starts_with("http://[::1]")
                    || lower.starts_with("https://[::1]")));
        if unsafe_literal {
            return (StatusCode::BAD_GATEWAY, "blocked unsafe redirect target").into_response();
        }
    }

    let res_headers = upstream_res.headers().clone();
    let body_bytes = match upstream_res.bytes().await {
        Ok(b) => b,
        Err(_) => return (StatusCode::BAD_GATEWAY, "upstream read error").into_response(),
    };

    let mut resp = (status, body_bytes).into_response();
    let out_headers = resp.headers_mut();
    for (name, val) in &res_headers {
        let key = name.as_str();
        if matches!(
            key,
            "transfer-encoding" | "content-length" | "connection" | "x-frame-options"
        ) {
            continue;
        }
        if key == "location"
            && is_ide_proxy
            && let (Some(prefix), Ok(loc_str)) = (ide_prefix, val.to_str())
            && loc_str.starts_with('/')
            && !loc_str.starts_with(prefix)
            && let Ok(rewritten) = HeaderValue::from_str(&format!("{prefix}{loc_str}"))
        {
            out_headers.insert(name.clone(), rewritten);
            continue;
        }
        out_headers.insert(name.clone(), val.clone());
    }
    if let Ok(req_id) = HeaderValue::from_str(&Uuid::new_v4().to_string()) {
        out_headers.insert(
            http::header::HeaderName::from_static("x-request-id"),
            req_id,
        );
    }
    resp
}

async fn forward_websocket(addr: SocketAddr, upstream_path: &str, mut req: Request) -> Response {
    let mut upstream = match TcpStream::connect(addr).await {
        Ok(s) => s,
        Err(err) => {
            warn!(error = %err, addr = %addr, "failed to connect upstream websocket");
            return (StatusCode::BAD_GATEWAY, "upstream websocket unreachable").into_response();
        }
    };

    let mut raw_req = format!("GET {upstream_path} HTTP/1.1\r\nHost: {addr}\r\n");
    for (name, val) in req.headers() {
        if name == http::header::HOST {
            continue;
        }
        if let Ok(v) = val.to_str() {
            raw_req.push_str(&format!("{name}: {v}\r\n"));
        }
    }
    raw_req.push_str("\r\n");

    if upstream.write_all(raw_req.as_bytes()).await.is_err() {
        return (
            StatusCode::BAD_GATEWAY,
            "failed writing websocket handshake",
        )
            .into_response();
    }

    // Read upstream HTTP 101 response header boundary (`\r\n\r\n`)
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 1024];
    let header_end = loop {
        match upstream.read(&mut tmp).await {
            Ok(0) | Err(_) => {
                return (
                    StatusCode::BAD_GATEWAY,
                    "upstream closed during ws handshake",
                )
                    .into_response();
            }
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
                if buf.len() > 16384 {
                    return (StatusCode::BAD_GATEWAY, "ws handshake response too large")
                        .into_response();
                }
            }
        }
    };

    let header_text = String::from_utf8_lossy(&buf[..header_end]);
    if !header_text.starts_with("HTTP/1.1 101") {
        return (
            StatusCode::BAD_GATEWAY,
            "upstream rejected websocket upgrade",
        )
            .into_response();
    }

    let leftover = buf[header_end..].to_vec();
    let mut resp_builder = Response::builder().status(StatusCode::SWITCHING_PROTOCOLS);
    for line in header_text.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            resp_builder = resp_builder.header(k.trim(), v.trim());
        }
    }

    let on_upgrade = hyper::upgrade::on(&mut req);
    tokio::spawn(async move {
        match on_upgrade.await {
            Ok(upgraded) => {
                let mut client_io = TokioIo::new(upgraded);
                if !leftover.is_empty() && client_io.write_all(&leftover).await.is_err() {
                    return;
                }
                let _ = tokio::io::copy_bidirectional(&mut client_io, &mut upstream).await;
            }
            Err(err) => {
                warn!(error = %err, "client websocket upgrade failed");
            }
        }
    });

    info!(addr = %addr, path = %upstream_path, "proxied websocket session");
    resp_builder
        .body(Body::empty())
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[allow(dead_code)]
fn _uri_check(_u: &Uri) {}

#[cfg(test)]
mod tests {
    use axum::routing::get;
    use chrono::Duration as ChronoDuration;
    use platform_security::{ActorRole, AuthContext};
    use tokio::net::TcpListener;
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn preview_gateway_enforces_ownership_ssrf_blocks_isolation_and_deregistration() {
        let app_router = Router::new()
            .route("/", get(|| async { "<h1>Candidate App</h1>" }))
            .route("/api/ping", get(|| async { "pong" }))
            .route(
                "/evil-redirect",
                get(|| async {
                    (
                        StatusCode::FOUND,
                        [(
                            http::header::LOCATION,
                            "http://169.254.169.254/latest/meta-data/",
                        )],
                    )
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port().max(1024);
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app_router).await;
        });

        let registry = PreviewRouteRegistry::new("preview.platform.example", true);
        let org = OrganizationId::new_v4();
        let cand_a = CandidateId::new_v4();
        let cand_b = CandidateId::new_v4();
        let ws_a = WorkspaceId::new_v4();

        assert!(matches!(
            registry.register_route(PreviewRoute {
                preview_token: "bad-meta".to_string(),
                organization_id: org,
                candidate_id: cand_a,
                workspace_id: ws_a,
                service_name: "meta".to_string(),
                upstream_host: "169.254.169.254".parse().unwrap(),
                internal_port: 8080,
                healthy: true,
                expires_at: Utc::now() + ChronoDuration::minutes(10),
            }),
            Err(GatewayError::BlockedTarget(_))
        ));

        let origin_url = registry
            .register_route(PreviewRoute {
                preview_token: "tok-ws-a".to_string(),
                organization_id: org,
                candidate_id: cand_a,
                workspace_id: ws_a,
                service_name: "frontend".to_string(),
                upstream_host: "127.0.0.1".parse().unwrap(),
                internal_port: port,
                healthy: true,
                expires_at: Utc::now() + ChronoDuration::minutes(10),
            })
            .unwrap();
        assert_eq!(origin_url, "https://tok-ws-a.preview.platform.example");

        let codec = SignedTokenCodec::from_env();
        let state = GatewayState::new(registry.clone(), "https://portal.platform.example").unwrap();
        let gw = build_preview_router(state);

        let auth_a = codec.issue(&AuthContext {
            actor_id: cand_a.as_uuid(),
            organization_id: org,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_a),
            bound_workspace_id: Some(ws_a),
        });
        let auth_b = codec.issue(&AuthContext {
            actor_id: cand_b.as_uuid(),
            organization_id: org,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_b),
            bound_workspace_id: None,
        });

        let res = gw
            .clone()
            .oneshot(
                http::Request::builder()
                    .uri("/preview/tok-ws-a/api/ping")
                    .header("x-gateway-auth", &auth_a)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(res.headers().contains_key("content-security-policy"));
        assert!(res.headers().contains_key("x-preview-isolated-origin"));

        let cross = gw
            .clone()
            .oneshot(
                http::Request::builder()
                    .uri("/preview/tok-ws-a/api/ping")
                    .header("x-gateway-auth", &auth_b)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cross.status(), StatusCode::FORBIDDEN);

        let trav = gw
            .clone()
            .oneshot(
                http::Request::builder()
                    .uri("/preview/tok-ws-a/../../etc/passwd")
                    .header("x-gateway-auth", &auth_a)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(trav.status(), StatusCode::BAD_REQUEST);

        let redir = gw
            .clone()
            .oneshot(
                http::Request::builder()
                    .uri("/preview/tok-ws-a/evil-redirect")
                    .header("x-gateway-auth", &auth_a)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(redir.status(), StatusCode::BAD_GATEWAY);

        assert_eq!(registry.deregister_port(ws_a, port), 1);
        let after = gw
            .clone()
            .oneshot(
                http::Request::builder()
                    .uri("/preview/tok-ws-a/")
                    .header("x-gateway-auth", &auth_a)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(after.status(), StatusCode::NOT_FOUND);

        // Internal route secret enforcement
        let sec_state = GatewayState::new(registry.clone(), "https://portal.platform.example")
            .unwrap()
            .with_internal_secret("super-secret-gw");
        let sec_gw = build_preview_router(sec_state);
        let route_payload = serde_json::json!({
            "preview_token": "tok-sec",
            "organization_id": org,
            "candidate_id": cand_a,
            "workspace_id": ws_a,
            "service_name": "app",
            "upstream_host": "127.0.0.1",
            "internal_port": port,
            "healthy": true,
            "expires_at": (Utc::now() + ChronoDuration::minutes(10)),
        })
        .to_string();

        let unauth_reg = sec_gw
            .clone()
            .oneshot(
                http::Request::builder()
                    .method("POST")
                    .uri("/internal/preview-routes")
                    .header("content-type", "application/json")
                    .body(Body::from(route_payload.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_reg.status(), StatusCode::UNAUTHORIZED);

        let auth_reg = sec_gw
            .oneshot(
                http::Request::builder()
                    .method("POST")
                    .uri("/internal/preview-routes")
                    .header("content-type", "application/json")
                    .header("x-internal-gateway-secret", "super-secret-gw")
                    .body(Body::from(route_payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auth_reg.status(), StatusCode::CREATED);

        // Internal endpoints fail closed when no internal secret is configured.
        let unconfigured =
            GatewayState::new(registry.clone(), "https://portal.platform.example").unwrap();
        let unconfigured_gw = build_preview_router(unconfigured);
        let denied = unconfigured_gw
            .oneshot(
                http::Request::builder()
                    .method("POST")
                    .uri("/internal/preview-routes")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);

        // Forged raw unsigned JSON is rejected.
        let forged_json = serde_json::to_string(&AuthContext {
            actor_id: cand_a.as_uuid(),
            organization_id: org,
            role: ActorRole::PlatformOperator,
            candidate_id: None,
            bound_workspace_id: None,
        })
        .unwrap();
        let forged_resp = gw
            .clone()
            .oneshot(
                http::Request::builder()
                    .uri("/preview/tok-sec/api/ping")
                    .header("x-gateway-auth", &forged_json)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(forged_resp.status(), StatusCode::UNAUTHORIZED);

        // IPv4-mapped IPv6 and link-local IPv6 metadata targets are blocked.
        assert!(is_forbidden_upstream_ip(
            "::ffff:169.254.169.254".parse().unwrap(),
            true
        ));
        assert!(is_forbidden_upstream_ip("fe80::1".parse().unwrap(), true));

        // Readyz endpoint responds 200 and auth query params are stripped before upstream forwarding.
        let ready = gw
            .clone()
            .oneshot(
                http::Request::builder()
                    .uri("/readyz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ready.status(), StatusCode::OK);
        assert_eq!(
            strip_auth_query_params(Some("token=secret.jwt&view=logs&auth=bad")),
            "?view=logs"
        );
        assert_eq!(strip_auth_query_params(Some("token=secret")), "");

        server_task.abort();
    }
}
