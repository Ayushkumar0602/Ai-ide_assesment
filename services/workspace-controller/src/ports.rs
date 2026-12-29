use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use control_plane_domain::WorkspaceLifecycleState;
use platform_types::{
    AssessmentId, AssessmentVersionId, CandidateId, CellId, IdempotencyKey, OrganizationId,
    ProcessId, RuntimeId, SessionId, Sha256Digest, StateVersion, WorkspaceId,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceQuotaSpec {
    pub cpu_millicores_request: u32,
    pub cpu_millicores_limit: u32,
    pub memory_bytes_request: u64,
    pub memory_bytes_limit: u64,
    pub storage_bytes_limit: u64,
    pub max_pids: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkPolicySpec {
    pub default_deny_egress: bool,
    pub package_proxy_enabled: bool,
    pub allowed_preview_ports: Vec<u16>,
    pub allowed_egress_hosts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeSpec {
    pub idempotency_key: IdempotencyKey,
    pub organization_id: OrganizationId,
    pub assessment_id: AssessmentId,
    pub assessment_version_id: AssessmentVersionId,
    pub candidate_id: CandidateId,
    pub session_id: SessionId,
    pub workspace_id: WorkspaceId,
    pub cell_id: CellId,
    pub target_host_id: String,
    pub environment_image_digest: Sha256Digest,
    pub ide_provider: String,
    pub extensions_profile: String,
    pub resources: ResourceQuotaSpec,
    pub network_policy: NetworkPolicySpec,
    pub restore_snapshot_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeHandle {
    pub runtime_id: RuntimeId,
    pub host_id: String,
    pub ide_internal_endpoint: String,
    pub agent_internal_endpoint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecRequest {
    pub idempotency_key: IdempotencyKey,
    pub argv: Vec<String>,
    pub working_directory: String,
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecHandle {
    pub process_id: ProcessId,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointRef {
    pub snapshot_uri: String,
    pub content_digest: Sha256Digest,
    pub high_water_seq: u64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeHealth {
    Starting,
    Ready,
    Degraded,
    Stopping,
    Terminated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeStatus {
    pub runtime_id: RuntimeId,
    pub health: RuntimeHealth,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ExecutionError {
    #[error("provider timeout: {0}")]
    Timeout(String),
    #[error("provider unavailable: {0}")]
    Unavailable(String),
    #[error("invalid spec: {0}")]
    InvalidSpec(String),
    #[error("runtime not found: {0}")]
    NotFound(String),
}

#[async_trait]
pub trait ExecutionProvider: Send + Sync {
    async fn create(&self, spec: &RuntimeSpec) -> Result<RuntimeHandle, ExecutionError>;
    async fn execute(
        &self,
        runtime_id: &RuntimeId,
        req: &ExecRequest,
    ) -> Result<ExecHandle, ExecutionError>;
    async fn checkpoint(
        &self,
        workspace_id: &WorkspaceId,
        runtime_id: &RuntimeId,
        freeze_writes: bool,
        idempotency_key: &IdempotencyKey,
    ) -> Result<CheckpointRef, ExecutionError>;
    async fn terminate(
        &self,
        workspace_id: &WorkspaceId,
        runtime_id: &RuntimeId,
        idempotency_key: &IdempotencyKey,
    ) -> Result<(), ExecutionError>;
    async fn status(&self, runtime_id: &RuntimeId) -> Result<RuntimeStatus, ExecutionError>;
}

/// Logical workspace state persisted independently of physical runtime/host identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRecord {
    pub workspace_id: WorkspaceId,
    pub organization_id: OrganizationId,
    pub assessment_id: AssessmentId,
    pub assessment_version_id: AssessmentVersionId,
    pub candidate_id: CandidateId,
    pub session_id: SessionId,
    pub cell_id: CellId,
    pub idempotency_key: IdempotencyKey,
    pub environment_image_digest: Sha256Digest,
    pub ide_provider: String,
    pub extensions_profile: String,
    pub resources: ResourceQuotaSpec,
    pub network_policy: NetworkPolicySpec,
    pub state: WorkspaceLifecycleState,
    pub state_version: StateVersion,
    pub assigned_host_id: Option<String>,
    pub active_runtime_id: Option<RuntimeId>,
    pub latest_checkpoint: Option<CheckpointRef>,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[async_trait]
pub trait WorkspaceStore: Send + Sync {
    async fn insert_if_absent(
        &self,
        record: &WorkspaceRecord,
    ) -> Result<(WorkspaceRecord, bool), String>;
    async fn get(&self, workspace_id: WorkspaceId) -> Result<Option<WorkspaceRecord>, String>;
    async fn update_optimistic(
        &self,
        record: &WorkspaceRecord,
        expected_version: StateVersion,
    ) -> Result<(), String>;
    async fn list_all(&self) -> Result<Vec<WorkspaceRecord>, String>;
}
