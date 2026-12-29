use std::{sync::Arc, time::Duration};

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use control_plane_domain::WorkspaceLifecycleState;
use platform_types::{
    AssessmentId, AssessmentVersionId, CandidateId, CellId, IdempotencyKey, OrganizationId,
    SessionId, Sha256Digest, StateVersion, WorkspaceId,
};
use thiserror::Error;
use tokio::sync::Mutex;
use tracing::{info, warn};

use crate::{
    ports::{
        CheckpointRef, ExecutionError, ExecutionProvider, NetworkPolicySpec, ResourceQuotaSpec,
        RuntimeSpec, WorkspaceRecord, WorkspaceStore,
    },
    scheduler::{HostInventory, PlacementError},
};

#[derive(Debug, Clone)]
pub struct CreateWorkspaceSpec {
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
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum OrchestratorError {
    #[error("placement rejected: {0}")]
    Placement(#[from] PlacementError),
    #[error("execution provider error: {0}")]
    Provider(#[from] ExecutionError),
    #[error("invalid transition from {from} to {to}")]
    InvalidTransition { from: String, to: String },
    #[error("workspace not found: {0}")]
    NotFound(String),
    #[error("store error: {0}")]
    Store(String),
}

pub struct WorkspaceController {
    store: Arc<dyn WorkspaceStore>,
    provider: Arc<dyn ExecutionProvider>,
    inventory: Arc<Mutex<HostInventory>>,
    provider_timeout: Duration,
    lease_ttl: ChronoDuration,
}

impl WorkspaceController {
    #[must_use]
    pub fn new(
        store: Arc<dyn WorkspaceStore>,
        provider: Arc<dyn ExecutionProvider>,
        inventory: Arc<Mutex<HostInventory>>,
        provider_timeout: Duration,
        lease_ttl: ChronoDuration,
    ) -> Self {
        Self {
            store,
            provider,
            inventory,
            provider_timeout,
            lease_ttl,
        }
    }

    pub async fn create_and_start(
        &self,
        spec: CreateWorkspaceSpec,
        now: DateTime<Utc>,
    ) -> Result<WorkspaceRecord, OrchestratorError> {
        let candidate_ws = WorkspaceRecord {
            workspace_id: WorkspaceId::new_v7(),
            organization_id: spec.organization_id,
            assessment_id: spec.assessment_id,
            assessment_version_id: spec.assessment_version_id,
            candidate_id: spec.candidate_id,
            session_id: spec.session_id,
            cell_id: spec.cell_id.clone(),
            idempotency_key: spec.idempotency_key.clone(),
            environment_image_digest: spec.environment_image_digest,
            ide_provider: spec.ide_provider,
            extensions_profile: spec.extensions_profile,
            resources: spec.resources,
            network_policy: spec.network_policy,
            state: WorkspaceLifecycleState::Requested,
            state_version: StateVersion::initial(),
            assigned_host_id: None,
            active_runtime_id: None,
            latest_checkpoint: None,
            lease_expires_at: None,
            created_at: now,
            updated_at: now,
        };

        let (mut record, created) = self
            .store
            .insert_if_absent(&candidate_ws)
            .await
            .map_err(OrchestratorError::Store)?;

        if !created
            && matches!(
                record.state,
                WorkspaceLifecycleState::Ready | WorkspaceLifecycleState::Active
            )
        {
            return Ok(record);
        }

        if record.state == WorkspaceLifecycleState::Requested {
            // Reserve host capacity BEFORE calling execution provider.
            let decision = {
                let mut inv = self.inventory.lock().await;
                inv.reserve(&record.cell_id, &record.resources)?
            };
            let prev = record.state_version;
            record.assigned_host_id = Some(decision.host_id);
            record.state = WorkspaceLifecycleState::Reserved;
            record.state_version = prev.next().unwrap_or(prev);
            record.updated_at = now;
            self.store
                .update_optimistic(&record, prev)
                .await
                .map_err(OrchestratorError::Store)?;
        }

        self.provision_reserved_or_recovering(&mut record, now)
            .await?;
        Ok(record)
    }

    async fn provision_reserved_or_recovering(
        &self,
        record: &mut WorkspaceRecord,
        now: DateTime<Utc>,
    ) -> Result<(), OrchestratorError> {
        let host_id = record
            .assigned_host_id
            .clone()
            .ok_or_else(|| OrchestratorError::Store("missing assigned_host_id".to_string()))?;

        if record.state == WorkspaceLifecycleState::Reserved {
            let prev = record.state_version;
            record.state = WorkspaceLifecycleState::Provisioning;
            record.state_version = prev.next().unwrap_or(prev);
            record.updated_at = now;
            self.store
                .update_optimistic(record, prev)
                .await
                .map_err(OrchestratorError::Store)?;
        }

        let runtime_spec = RuntimeSpec {
            idempotency_key: IdempotencyKey::parse(format!(
                "prov-{}-v{}",
                record.workspace_id,
                record.state_version.value()
            ))
            .map_err(|e| OrchestratorError::Store(e.to_string()))?,
            organization_id: record.organization_id,
            assessment_id: record.assessment_id,
            assessment_version_id: record.assessment_version_id,
            candidate_id: record.candidate_id,
            session_id: record.session_id,
            workspace_id: record.workspace_id,
            cell_id: record.cell_id.clone(),
            target_host_id: host_id.clone(),
            environment_image_digest: record.environment_image_digest.clone(),
            ide_provider: record.ide_provider.clone(),
            extensions_profile: record.extensions_profile.clone(),
            resources: record.resources.clone(),
            network_policy: record.network_policy.clone(),
            restore_snapshot_ref: record
                .latest_checkpoint
                .as_ref()
                .map(|c| c.snapshot_uri.clone()),
        };

        let create_res =
            tokio::time::timeout(self.provider_timeout, self.provider.create(&runtime_spec)).await;

        let handle = match create_res {
            Ok(Ok(h)) => h,
            Ok(Err(e)) => {
                self.fail_and_release(record, &host_id, now).await?;
                return Err(OrchestratorError::Provider(e));
            }
            Err(_) => {
                self.fail_and_release(record, &host_id, now).await?;
                return Err(OrchestratorError::Provider(ExecutionError::Timeout(
                    "execution provider create timed out".to_string(),
                )));
            }
        };

        let prev = record.state_version;
        record.active_runtime_id = Some(handle.runtime_id);
        record.state = WorkspaceLifecycleState::Ready;
        record.state_version = prev.next().unwrap_or(prev);
        record.lease_expires_at = Some(now + self.lease_ttl);
        record.updated_at = now;
        self.store
            .update_optimistic(record, prev)
            .await
            .map_err(OrchestratorError::Store)?;

        let prev = record.state_version;
        record.state = WorkspaceLifecycleState::Active;
        record.state_version = prev.next().unwrap_or(prev);
        self.store
            .update_optimistic(record, prev)
            .await
            .map_err(OrchestratorError::Store)?;

        info!(
            workspace_id = %record.workspace_id,
            cell_id = %record.cell_id,
            state = "ACTIVE",
            "workspace runtime provisioned"
        );

        Ok(())
    }

    async fn fail_and_release(
        &self,
        record: &mut WorkspaceRecord,
        host_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), OrchestratorError> {
        {
            let mut inv = self.inventory.lock().await;
            inv.release(host_id, &record.resources);
        }
        let prev = record.state_version;
        record.state = WorkspaceLifecycleState::Failed;
        record.state_version = prev.next().unwrap_or(prev);
        record.assigned_host_id = None;
        record.updated_at = now;
        warn!(workspace_id = %record.workspace_id, host_id = %host_id, "workspace provisioning failed; capacity released");
        self.store
            .update_optimistic(record, prev)
            .await
            .map_err(OrchestratorError::Store)
    }

    pub async fn record_heartbeat(
        &self,
        workspace_id: WorkspaceId,
        now: DateTime<Utc>,
    ) -> Result<WorkspaceRecord, OrchestratorError> {
        let mut record = self
            .store
            .get(workspace_id)
            .await
            .map_err(OrchestratorError::Store)?
            .ok_or_else(|| OrchestratorError::NotFound(workspace_id.to_string()))?;

        let prev = record.state_version;
        record.lease_expires_at = Some(now + self.lease_ttl);
        record.updated_at = now;
        record.state_version = prev.next().unwrap_or(prev);
        self.store
            .update_optimistic(&record, prev)
            .await
            .map_err(OrchestratorError::Store)?;
        Ok(record)
    }

    pub async fn sweep_stale_leases(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Vec<WorkspaceId>, OrchestratorError> {
        let all = self
            .store
            .list_all()
            .await
            .map_err(OrchestratorError::Store)?;
        let mut degraded = Vec::new();
        for mut ws in all {
            if matches!(
                ws.state,
                WorkspaceLifecycleState::Active | WorkspaceLifecycleState::Ready
            ) && ws.lease_expires_at.is_some_and(|exp| exp <= now)
            {
                let prev = ws.state_version;
                ws.state = WorkspaceLifecycleState::Degraded;
                ws.state_version = prev.next().unwrap_or(prev);
                ws.updated_at = now;
                self.store
                    .update_optimistic(&ws, prev)
                    .await
                    .map_err(OrchestratorError::Store)?;
                degraded.push(ws.workspace_id);
            }
        }
        Ok(degraded)
    }

    pub async fn disconnect_workspace(
        &self,
        workspace_id: WorkspaceId,
        now: DateTime<Utc>,
    ) -> Result<WorkspaceRecord, OrchestratorError> {
        self.transition_simple(workspace_id, WorkspaceLifecycleState::Disconnected, now)
            .await
    }

    pub async fn reconnect_workspace(
        &self,
        workspace_id: WorkspaceId,
        now: DateTime<Utc>,
    ) -> Result<WorkspaceRecord, OrchestratorError> {
        let mut ws = self
            .store
            .get(workspace_id)
            .await
            .map_err(OrchestratorError::Store)?
            .ok_or_else(|| OrchestratorError::NotFound(workspace_id.to_string()))?;

        if ws.state == WorkspaceLifecycleState::Active {
            return Ok(ws);
        }
        if !ws.state.can_transition_to(WorkspaceLifecycleState::Active) {
            return Err(OrchestratorError::InvalidTransition {
                from: ws.state.as_str().to_string(),
                to: "ACTIVE".to_string(),
            });
        }
        let prev = ws.state_version;
        ws.state = WorkspaceLifecycleState::Active;
        ws.lease_expires_at = Some(now + self.lease_ttl);
        ws.state_version = prev.next().unwrap_or(prev);
        ws.updated_at = now;
        self.store
            .update_optimistic(&ws, prev)
            .await
            .map_err(OrchestratorError::Store)?;
        Ok(ws)
    }

    pub async fn checkpoint_workspace(
        &self,
        workspace_id: WorkspaceId,
        idempotency_key: IdempotencyKey,
        now: DateTime<Utc>,
    ) -> Result<CheckpointRef, OrchestratorError> {
        let mut ws = self
            .store
            .get(workspace_id)
            .await
            .map_err(OrchestratorError::Store)?
            .ok_or_else(|| OrchestratorError::NotFound(workspace_id.to_string()))?;
        let runtime_id = ws
            .active_runtime_id
            .ok_or_else(|| OrchestratorError::NotFound("active runtime".to_string()))?;

        let ckpt = tokio::time::timeout(
            self.provider_timeout,
            self.provider
                .checkpoint(&workspace_id, &runtime_id, false, &idempotency_key),
        )
        .await
        .map_err(|_| ExecutionError::Timeout("checkpoint timed out".to_string()))??;

        let prev = ws.state_version;
        ws.latest_checkpoint = Some(ckpt.clone());
        ws.state_version = prev.next().unwrap_or(prev);
        ws.updated_at = now;
        self.store
            .update_optimistic(&ws, prev)
            .await
            .map_err(OrchestratorError::Store)?;
        Ok(ckpt)
    }

    pub async fn drain_host(
        &self,
        host_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<WorkspaceRecord>, OrchestratorError> {
        {
            let mut inv = self.inventory.lock().await;
            inv.mark_draining(host_id, true)?;
        }
        let all = self
            .store
            .list_all()
            .await
            .map_err(OrchestratorError::Store)?;
        let mut recovered = Vec::new();
        for mut ws in all {
            if ws.assigned_host_id.as_deref() == Some(host_id)
                && matches!(
                    ws.state,
                    WorkspaceLifecycleState::Active
                        | WorkspaceLifecycleState::Ready
                        | WorkspaceLifecycleState::Disconnected
                )
            {
                if let Some(old_rt) = ws.active_runtime_id {
                    let key = IdempotencyKey::parse(format!("drain-term-{}", ws.workspace_id))
                        .map_err(|e| OrchestratorError::Store(e.to_string()))?;
                    let _ = self
                        .provider
                        .terminate(&ws.workspace_id, &old_rt, &key)
                        .await;
                }
                {
                    let mut inv = self.inventory.lock().await;
                    inv.release(host_id, &ws.resources);
                }

                let prev = ws.state_version;
                ws.state = WorkspaceLifecycleState::Degraded;
                ws.state_version = prev.next().unwrap_or(prev);
                ws.updated_at = now;
                self.store
                    .update_optimistic(&ws, prev)
                    .await
                    .map_err(OrchestratorError::Store)?;

                self.recover_degraded_workspace(&mut ws, now).await?;
                recovered.push(ws);
            }
        }
        Ok(recovered)
    }

    pub async fn recover_degraded_workspace(
        &self,
        ws: &mut WorkspaceRecord,
        now: DateTime<Utc>,
    ) -> Result<(), OrchestratorError> {
        let decision = {
            let mut inv = self.inventory.lock().await;
            inv.reserve(&ws.cell_id, &ws.resources)?
        };
        let prev = ws.state_version;
        ws.state = WorkspaceLifecycleState::Recovering;
        ws.assigned_host_id = Some(decision.host_id);
        ws.active_runtime_id = None;
        ws.state_version = prev.next().unwrap_or(prev);
        ws.updated_at = now;
        self.store
            .update_optimistic(ws, prev)
            .await
            .map_err(OrchestratorError::Store)?;

        self.provision_reserved_or_recovering(ws, now).await
    }

    pub async fn finalize_and_terminate(
        &self,
        workspace_id: WorkspaceId,
        idempotency_key: IdempotencyKey,
        now: DateTime<Utc>,
    ) -> Result<WorkspaceRecord, OrchestratorError> {
        let mut ws = self
            .store
            .get(workspace_id)
            .await
            .map_err(OrchestratorError::Store)?
            .ok_or_else(|| OrchestratorError::NotFound(workspace_id.to_string()))?;

        // Idempotent repeat terminate/finalize
        if ws.state == WorkspaceLifecycleState::Terminated {
            return Ok(ws);
        }

        if matches!(
            ws.state,
            WorkspaceLifecycleState::Ready
                | WorkspaceLifecycleState::Active
                | WorkspaceLifecycleState::Disconnected
        ) {
            let prev = ws.state_version;
            ws.state = WorkspaceLifecycleState::Finalizing;
            ws.state_version = prev.next().unwrap_or(prev);
            ws.updated_at = now;
            self.store
                .update_optimistic(&ws, prev)
                .await
                .map_err(OrchestratorError::Store)?;

            if let Some(rt) = ws.active_runtime_id {
                let ckpt = self
                    .provider
                    .checkpoint(&workspace_id, &rt, true, &idempotency_key)
                    .await?;
                ws.latest_checkpoint = Some(ckpt);
            }

            let prev = ws.state_version;
            ws.state = WorkspaceLifecycleState::Frozen;
            ws.state_version = prev.next().unwrap_or(prev);
            self.store
                .update_optimistic(&ws, prev)
                .await
                .map_err(OrchestratorError::Store)?;
        }

        if ws.state != WorkspaceLifecycleState::Terminating {
            let prev = ws.state_version;
            ws.state = WorkspaceLifecycleState::Terminating;
            ws.state_version = prev.next().unwrap_or(prev);
            self.store
                .update_optimistic(&ws, prev)
                .await
                .map_err(OrchestratorError::Store)?;
        }

        if let Some(rt) = ws.active_runtime_id {
            self.provider
                .terminate(&workspace_id, &rt, &idempotency_key)
                .await?;
        }
        if let Some(host) = ws.assigned_host_id.clone() {
            let mut inv = self.inventory.lock().await;
            inv.release(&host, &ws.resources);
        }

        let prev = ws.state_version;
        ws.state = WorkspaceLifecycleState::Terminated;
        ws.active_runtime_id = None;
        ws.assigned_host_id = None;
        ws.state_version = prev.next().unwrap_or(prev);
        ws.updated_at = now;
        self.store
            .update_optimistic(&ws, prev)
            .await
            .map_err(OrchestratorError::Store)?;

        Ok(ws)
    }

    pub async fn reconcile_desired_state(
        &self,
        now: DateTime<Utc>,
    ) -> Result<usize, OrchestratorError> {
        let all = self
            .store
            .list_all()
            .await
            .map_err(OrchestratorError::Store)?;
        let mut reconciled = 0usize;
        for mut ws in all {
            match ws.state {
                WorkspaceLifecycleState::Reserved | WorkspaceLifecycleState::Provisioning => {
                    self.provision_reserved_or_recovering(&mut ws, now).await?;
                    reconciled += 1;
                }
                WorkspaceLifecycleState::Degraded => {
                    self.recover_degraded_workspace(&mut ws, now).await?;
                    reconciled += 1;
                }
                _ => {}
            }
        }
        Ok(reconciled)
    }

    async fn transition_simple(
        &self,
        workspace_id: WorkspaceId,
        next: WorkspaceLifecycleState,
        now: DateTime<Utc>,
    ) -> Result<WorkspaceRecord, OrchestratorError> {
        let mut ws = self
            .store
            .get(workspace_id)
            .await
            .map_err(OrchestratorError::Store)?
            .ok_or_else(|| OrchestratorError::NotFound(workspace_id.to_string()))?;

        if !ws.state.can_transition_to(next) {
            return Err(OrchestratorError::InvalidTransition {
                from: ws.state.as_str().to_string(),
                to: next.as_str().to_string(),
            });
        }
        let prev = ws.state_version;
        ws.state = next;
        ws.state_version = prev.next().unwrap_or(prev);
        ws.updated_at = now;
        self.store
            .update_optimistic(&ws, prev)
            .await
            .map_err(OrchestratorError::Store)?;
        Ok(ws)
    }
}
