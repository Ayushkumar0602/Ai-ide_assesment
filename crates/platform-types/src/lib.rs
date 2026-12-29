#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

macro_rules! define_typed_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            #[must_use]
            pub fn new_v4() -> Self {
                Self(Uuid::new_v4())
            }

            #[must_use]
            pub fn new_v7() -> Self {
                Self(Uuid::now_v7())
            }

            #[must_use]
            pub const fn from_uuid(id: Uuid) -> Self {
                Self(id)
            }

            #[must_use]
            pub const fn as_uuid(&self) -> Uuid {
                self.0
            }

            pub fn parse_str(raw: &str) -> Result<Self, uuid::Error> {
                Uuid::parse_str(raw).map(Self)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl From<Uuid> for $name {
            fn from(value: Uuid) -> Self {
                Self(value)
            }
        }
    };
}

define_typed_id!(
    OrganizationId,
    "Unique identifier for a tenant organization."
);
define_typed_id!(AssessmentId, "Unique identifier for an assessment.");
define_typed_id!(
    AssessmentVersionId,
    "Unique identifier for an immutable or draft assessment version."
);
define_typed_id!(CandidateId, "Unique identifier for a candidate user.");
define_typed_id!(
    SessionId,
    "Unique identifier for a candidate assessment session."
);
define_typed_id!(
    WorkspaceId,
    "Logical workspace identity decoupled from physical runtime/host."
);
define_typed_id!(
    SubmissionId,
    "Unique identifier for a finalized immutable submission."
);
define_typed_id!(
    RuntimeId,
    "Opaque physical execution runtime handle owned by ExecutionProvider."
);
define_typed_id!(
    ProcessId,
    "Logical process handle inside a workspace, never a raw host OS PID."
);
define_typed_id!(
    DatabaseBindingId,
    "Unique identifier for an optional candidate database binding."
);

/// Bounded identifier for a regional execution cell.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CellId(String);

impl CellId {
    pub fn parse(raw: impl Into<String>) -> Result<Self, ValidationError> {
        let value = raw.into();
        if value.is_empty()
            || value.len() > 64
            || !value
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(ValidationError::InvalidCellId(value));
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CellId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Monotonic optimistic-concurrency version for persisted aggregates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StateVersion(u64);

impl StateVersion {
    #[must_use]
    pub const fn initial() -> Self {
        Self(1)
    }

    #[must_use]
    pub const fn from_u64(v: u64) -> Option<Self> {
        if v == 0 { None } else { Some(Self(v)) }
    }

    #[must_use]
    pub const fn value(&self) -> u64 {
        self.0
    }

    #[must_use]
    pub const fn next(&self) -> Option<Self> {
        match self.0.checked_add(1) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }
}

impl fmt::Display for StateVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Request idempotency key used for create/start/finalize operations.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    pub fn parse(raw: impl Into<String>) -> Result<Self, ValidationError> {
        let value = raw.into();
        let trimmed = value.trim();
        if trimmed.len() < 8 || trimmed.len() > 128 || trimmed != value {
            return Err(ValidationError::InvalidIdempotencyKey);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Immutable SHA-256 artifact digest (`sha256:<64 hex>`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Sha256Digest(String);

impl Sha256Digest {
    pub fn parse(raw: impl Into<String>) -> Result<Self, ValidationError> {
        let value = raw.into();
        let Some(hex) = value.strip_prefix("sha256:") else {
            return Err(ValidationError::InvalidDigest);
        };
        if hex.len() != 64
            || !hex
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return Err(ValidationError::InvalidDigest);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ValidationError {
    #[error("invalid cell_id: {0}")]
    InvalidCellId(String),
    #[error("idempotency key must be 8..=128 non-whitespace-padded characters")]
    InvalidIdempotencyKey,
    #[error("digest must match sha256:<64 lowercase hex chars>")]
    InvalidDigest,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_ids_round_trip() {
        let id = WorkspaceId::new_v4();
        let parsed = WorkspaceId::parse_str(&id.to_string()).unwrap();
        assert_eq!(id, parsed);
    }

    #[test]
    fn state_version_starts_at_one_and_increments() {
        assert_eq!(StateVersion::from_u64(0), None);
        let v1 = StateVersion::initial();
        let v2 = v1.next().unwrap();
        assert_eq!(v2.value(), 2);
    }

    #[test]
    fn cell_id_validates_format() {
        assert!(CellId::parse("us-east-1-cell-01").is_ok());
        assert!(CellId::parse("").is_err());
        assert!(CellId::parse("BAD_CELL").is_err());
    }

    #[test]
    fn sha256_digest_validates_lowercase_hex() {
        let good = format!("sha256:{}", "a".repeat(64));
        assert!(Sha256Digest::parse(good).is_ok());
        assert!(Sha256Digest::parse("sha256:short").is_err());
        assert!(Sha256Digest::parse(format!("sha256:{}", "A".repeat(64))).is_err());
    }
}
