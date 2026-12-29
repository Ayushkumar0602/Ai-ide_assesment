#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::path::{Component, Path, PathBuf};

use platform_types::{CandidateId, OrganizationId, WorkspaceId};
use serde::{Deserialize, Serialize};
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
}
