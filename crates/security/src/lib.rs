#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::{
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use platform_types::{CandidateId, OrganizationId, WorkspaceId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorRole {
    Recruiter,
    Candidate,
    PlatformOperator,
    InternalService,
}

/// Authenticated caller context bound to organization and optional candidate/workspace scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthContext {
    pub actor_id: Uuid,
    pub organization_id: OrganizationId,
    pub role: ActorRole,
    pub candidate_id: Option<CandidateId>,
    pub bound_workspace_id: Option<WorkspaceId>,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SecurityError {
    #[error("forbidden: caller does not own target organization")]
    CrossOrganizationDenied,
    #[error("forbidden: role {0:?} is not permitted for operation")]
    InsufficientRole(ActorRole),
    #[error("forbidden: candidate does not own target resource")]
    CandidateOwnershipDenied,
    #[error("forbidden: workspace ownership mismatch")]
    WorkspaceOwnershipDenied,
    #[error("unsafe workspace path rejected: {0}")]
    UnsafePath(String),
}

impl AuthContext {
    pub fn require_organization(&self, target: OrganizationId) -> Result<(), SecurityError> {
        if self.organization_id != target {
            return Err(SecurityError::CrossOrganizationDenied);
        }
        Ok(())
    }

    pub fn require_recruiter(&self, target_org: OrganizationId) -> Result<(), SecurityError> {
        self.require_organization(target_org)?;
        match self.role {
            ActorRole::Recruiter | ActorRole::PlatformOperator => Ok(()),
            other => Err(SecurityError::InsufficientRole(other)),
        }
    }

    pub fn require_candidate(
        &self,
        target_org: OrganizationId,
        target_candidate: CandidateId,
    ) -> Result<(), SecurityError> {
        self.require_organization(target_org)?;
        match self.role {
            ActorRole::Candidate => {
                if self.candidate_id == Some(target_candidate) {
                    Ok(())
                } else {
                    Err(SecurityError::CandidateOwnershipDenied)
                }
            }
            ActorRole::PlatformOperator | ActorRole::InternalService => Ok(()),
            other => Err(SecurityError::InsufficientRole(other)),
        }
    }

    pub fn require_workspace(
        &self,
        target_org: OrganizationId,
        target_candidate: CandidateId,
        target_workspace: WorkspaceId,
    ) -> Result<(), SecurityError> {
        self.require_candidate(target_org, target_candidate)?;
        if self.role == ActorRole::Candidate
            && let Some(bound) = self.bound_workspace_id
            && bound != target_workspace
        {
            return Err(SecurityError::WorkspaceOwnershipDenied);
        }
        Ok(())
    }
}

/// Normalizes a relative path and rejects absolute paths, `..` traversal, NUL bytes, and empty paths.
pub fn normalize_workspace_relative_path(raw: &str) -> Result<PathBuf, SecurityError> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(SecurityError::UnsafePath("empty or NUL byte".to_string()));
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        return Err(SecurityError::UnsafePath(raw.to_string()));
    }

    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(SecurityError::UnsafePath(raw.to_string()));
            }
        }
    }

    if clean.as_os_str().is_empty() {
        return Err(SecurityError::UnsafePath(raw.to_string()));
    }

    Ok(clean)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SignedTokenClaims {
    v: u8,
    exp: u64,
    ctx: AuthContext,
}

/// Returns true when running in a non-local staging/production environment.
#[must_use]
pub fn is_prod_runtime() -> bool {
    std::env::var("RUNTIME_ENV")
        .ok()
        .or_else(|| std::env::var("CLOUD_IDE_ENV").ok())
        .is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "prod" | "production" | "staging"
            )
        })
}

/// Cryptographic HMAC-SHA256 token codec (`v1.<payload_b64>.<sig_b64>`) preventing unsigned token forgery.
#[derive(Clone)]
pub struct SignedTokenCodec {
    secret: Vec<u8>,
    ttl_secs: u64,
}

impl SignedTokenCodec {
    #[must_use]
    pub fn new(secret: impl Into<Vec<u8>>, ttl_secs: u64) -> Self {
        Self {
            secret: secret.into(),
            ttl_secs: ttl_secs.max(60),
        }
    }

    pub fn from_env_strict(require_configured: bool) -> Result<Self, String> {
        let configured = std::env::var("AUTH_SIGNING_SECRET")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        match configured {
            Some(secret) => {
                if require_configured
                    && (secret == "dev-only-change-in-prod-signing-key-32bytes"
                        || secret.len() < 32)
                {
                    return Err(
                        "AUTH_SIGNING_SECRET must be a non-default secret (>=32 chars) in production"
                            .to_string(),
                    );
                }
                Ok(Self::new(secret.into_bytes(), 12 * 3600))
            }
            None if require_configured => Err(
                "AUTH_SIGNING_SECRET is required when running in production/staging".to_string(),
            ),
            None => Ok(Self::new(
                b"dev-only-change-in-prod-signing-key-32bytes".to_vec(),
                12 * 3600,
            )),
        }
    }

    #[must_use]
    pub fn from_env() -> Self {
        Self::from_env_strict(false).unwrap_or_else(|_| {
            Self::new(
                b"dev-only-change-in-prod-signing-key-32bytes".to_vec(),
                12 * 3600,
            )
        })
    }

    #[must_use]
    pub fn issue(&self, ctx: &AuthContext) -> String {
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let claims = SignedTokenClaims {
            v: 1,
            exp: now_secs.saturating_add(self.ttl_secs),
            ctx: ctx.clone(),
        };
        let payload_bytes = serde_json::to_vec(&claims).unwrap_or_default();
        let payload_b64 = URL_SAFE_NO_PAD.encode(payload_bytes);
        let mac = hmac_sha256(&self.secret, payload_b64.as_bytes());
        let sig_b64 = URL_SAFE_NO_PAD.encode(mac);
        format!("v1.{payload_b64}.{sig_b64}")
    }

    pub fn verify(&self, token: &str) -> Result<AuthContext, String> {
        let mut parts = token.split('.');
        let (Some(ver), Some(payload_b64), Some(sig_b64), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err("invalid signed token envelope".to_string());
        };
        if ver != "v1" {
            return Err("unsupported token version".to_string());
        }
        let provided_sig = URL_SAFE_NO_PAD
            .decode(sig_b64)
            .map_err(|_| "invalid token signature encoding".to_string())?;
        let expected_sig = hmac_sha256(&self.secret, payload_b64.as_bytes());
        if !constant_time_eq(&provided_sig, &expected_sig) {
            return Err("invalid token signature".to_string());
        }
        let payload_bytes = URL_SAFE_NO_PAD
            .decode(payload_b64)
            .map_err(|_| "invalid token payload encoding".to_string())?;
        let claims: SignedTokenClaims = serde_json::from_slice(&payload_bytes)
            .map_err(|_| "malformed token claims".to_string())?;
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if claims.exp <= now_secs {
            return Err("token expired".to_string());
        }
        Ok(claims.ctx)
    }

    #[must_use]
    pub fn issue_scoped_claim(&self, scope: &str, subject: &str) -> String {
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let payload = serde_json::json!({
            "v": 1,
            "scope": scope,
            "sub": subject,
            "exp": now_secs.saturating_add(self.ttl_secs),
        });
        let payload_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap_or_default());
        let mac = hmac_sha256(&self.secret, payload_b64.as_bytes());
        let sig_b64 = URL_SAFE_NO_PAD.encode(mac);
        format!("c1.{payload_b64}.{sig_b64}")
    }

    pub fn verify_scoped_claim(&self, expected_scope: &str, token: &str) -> Result<String, String> {
        let mut parts = token.split('.');
        let (Some(ver), Some(payload_b64), Some(sig_b64), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err("invalid claim token envelope".to_string());
        };
        if ver != "c1" {
            return Err("unsupported claim token version".to_string());
        }
        let provided_sig = URL_SAFE_NO_PAD
            .decode(sig_b64)
            .map_err(|_| "invalid claim token signature encoding".to_string())?;
        let expected_sig = hmac_sha256(&self.secret, payload_b64.as_bytes());
        if !constant_time_eq(&provided_sig, &expected_sig) {
            return Err("invalid claim token signature".to_string());
        }
        let payload_bytes = URL_SAFE_NO_PAD
            .decode(payload_b64)
            .map_err(|_| "invalid claim token payload".to_string())?;
        let val: serde_json::Value = serde_json::from_slice(&payload_bytes)
            .map_err(|_| "malformed claim token json".to_string())?;
        if val.get("scope").and_then(|v| v.as_str()) != Some(expected_scope) {
            return Err("claim token scope mismatch".to_string());
        }
        let exp = val.get("exp").and_then(|v| v.as_u64()).unwrap_or(0);
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if exp <= now_secs {
            return Err("claim token expired".to_string());
        }
        val.get("sub")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .ok_or_else(|| "missing claim subject".to_string())
    }
}

/// Constant-time slice comparison to mitigate HMAC timing side channels.
#[must_use]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut padded_key = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        padded_key[..32].copy_from_slice(&hashed);
    } else {
        padded_key[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= padded_key[i];
        opad[i] ^= padded_key[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let outer_hash = outer.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer_hash);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_cross_tenant_and_wrong_candidate() {
        let org_a = OrganizationId::new_v4();
        let org_b = OrganizationId::new_v4();
        let cand_a = CandidateId::new_v4();
        let cand_b = CandidateId::new_v4();
        let ws_a = WorkspaceId::new_v4();

        let ctx = AuthContext {
            actor_id: cand_a.as_uuid(),
            organization_id: org_a,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_a),
            bound_workspace_id: Some(ws_a),
        };

        assert_eq!(
            ctx.require_organization(org_b),
            Err(SecurityError::CrossOrganizationDenied)
        );
        assert_eq!(
            ctx.require_candidate(org_a, cand_b),
            Err(SecurityError::CandidateOwnershipDenied)
        );
        assert_eq!(
            ctx.require_workspace(org_a, cand_a, WorkspaceId::new_v4()),
            Err(SecurityError::WorkspaceOwnershipDenied)
        );
        assert!(ctx.require_workspace(org_a, cand_a, ws_a).is_ok());
    }

    #[test]
    fn rejects_path_traversal_and_absolute_paths() {
        assert_eq!(
            normalize_workspace_relative_path("src/./index.ts").unwrap(),
            PathBuf::from("src/index.ts")
        );
        assert!(normalize_workspace_relative_path("../etc/passwd").is_err());
        assert!(normalize_workspace_relative_path("src/../../secret").is_err());
        assert!(normalize_workspace_relative_path("/etc/passwd").is_err());
        assert!(normalize_workspace_relative_path("").is_err());
        assert!(normalize_workspace_relative_path("foo\0bar").is_err());
    }

    #[test]
    fn signed_token_codec_verifies_valid_and_rejects_tampered_tokens() {
        let codec = SignedTokenCodec::new(b"test-secret-key".to_vec(), 300);
        let org = OrganizationId::new_v4();
        let cand = CandidateId::new_v4();
        let ctx = AuthContext {
            actor_id: cand.as_uuid(),
            organization_id: org,
            role: ActorRole::Candidate,
            candidate_id: Some(cand),
            bound_workspace_id: None,
        };
        let token = codec.issue(&ctx);
        assert!(token.starts_with("v1."));
        assert_eq!(codec.verify(&token).unwrap(), ctx);

        // Tamper signature byte
        let mut chars: Vec<char> = token.chars().collect();
        let last = chars.last_mut().unwrap();
        *last = if *last == 'A' { 'B' } else { 'A' };
        let tampered: String = chars.into_iter().collect();
        assert!(codec.verify(&tampered).is_err());
        assert!(codec.verify("raw:unsigned:token").is_err());
    }

    #[test]
    fn scoped_claim_tokens_verify_scope_and_signature() {
        let codec = SignedTokenCodec::new(b"test-secret-key-32-bytes-minimum".to_vec(), 300);
        let tok = codec.issue_scoped_claim("practice-learner", "alice");
        assert!(tok.starts_with("c1."));
        assert_eq!(
            codec.verify_scoped_claim("practice-learner", &tok).unwrap(),
            "alice"
        );
        assert!(codec.verify_scoped_claim("other-scope", &tok).is_err());
        assert!(
            codec
                .verify_scoped_claim("practice-learner", "c1.tampered.sig")
                .is_err()
        );
    }
}
