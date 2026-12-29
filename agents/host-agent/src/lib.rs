#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use platform_types::{CellId, IdempotencyKey, RuntimeId, WorkspaceId};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::Mutex;
use workspace_controller::{
    ExecutionError, ExecutionProvider, HostSlot, ResourceQuotaSpec, RuntimeHandle, RuntimeSpec,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostTelemetryReport {
    pub host_id: String,
    pub cell_id: CellId,
    pub healthy: bool,
    pub draining: bool,
    pub allocatable_cpu_millicores: u32,
    pub allocatable_memory_bytes: u64,
    pub allocatable_storage_bytes: u64,
    pub active_workspaces: u32,
    pub max_workspaces: u32,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum HostAgentError {
    #[error("host is draining and cannot accept new workspaces")]
    HostDraining,
    #[error("workspace quota exceeded on host")]
    QuotaExceeded,
    #[error("execution provider error: {0}")]
    Provider(#[from] ExecutionError),
}

/// Manages host capacity, enforces workspace quotas, owns the local ExecutionProvider, and supports safe draining.
pub struct HostAgent {
    slot: Mutex<HostSlot>,
    draining: AtomicBool,
    provider: Arc<dyn ExecutionProvider>,
}

impl HostAgent {
    #[must_use]
    pub fn new(slot: HostSlot, provider: Arc<dyn ExecutionProvider>) -> Self {
        let draining = AtomicBool::new(slot.draining);
        Self {
            slot: Mutex::new(slot),
            draining,
            provider,
        }
    }

    pub async fn report_telemetry(&self) -> HostTelemetryReport {
        let guard = self.slot.lock().await;
        HostTelemetryReport {
            host_id: guard.host_id.clone(),
            cell_id: guard.cell_id.clone(),
            healthy: guard.healthy,
            draining: self.draining.load(Ordering::SeqCst),
            allocatable_cpu_millicores: guard.available_cpu(),
            allocatable_memory_bytes: guard.available_memory(),
            allocatable_storage_bytes: guard.available_storage(),
            active_workspaces: guard.active_workspaces,
            max_workspaces: guard.max_workspaces,
        }
    }

    pub async fn start_draining(&self) {
        self.draining.store(true, Ordering::SeqCst);
        let mut guard = self.slot.lock().await;
        guard.draining = true;
    }

    pub async fn provision_workspace_runtime(
        &self,
        spec: &RuntimeSpec,
    ) -> Result<RuntimeHandle, HostAgentError> {
        if self.draining.load(Ordering::SeqCst) {
            return Err(HostAgentError::HostDraining);
        }

        {
            let mut guard = self.slot.lock().await;
            if !guard.can_fit(&spec.resources) {
                return Err(HostAgentError::QuotaExceeded);
            }
            guard.allocated_cpu_millicores += spec.resources.cpu_millicores_request;
            guard.allocated_memory_bytes += spec.resources.memory_bytes_request;
            guard.allocated_storage_bytes += spec.resources.storage_bytes_limit;
            guard.active_workspaces += 1;
        }

        match self.provider.create(spec).await {
            Ok(handle) => Ok(handle),
            Err(err) => {
                self.release_quota(&spec.resources).await;
                Err(HostAgentError::Provider(err))
            }
        }
    }

    pub async fn terminate_workspace_runtime(
        &self,
        workspace_id: &WorkspaceId,
        runtime_id: &RuntimeId,
        resources: &ResourceQuotaSpec,
        idempotency_key: &IdempotencyKey,
    ) -> Result<(), HostAgentError> {
        self.provider
            .terminate(workspace_id, runtime_id, idempotency_key)
            .await?;
        self.release_quota(resources).await;
        Ok(())
    }

    async fn release_quota(&self, req: &ResourceQuotaSpec) {
        let mut guard = self.slot.lock().await;
        guard.allocated_cpu_millicores = guard
            .allocated_cpu_millicores
            .saturating_sub(req.cpu_millicores_request);
        guard.allocated_memory_bytes = guard
            .allocated_memory_bytes
            .saturating_sub(req.memory_bytes_request);
        guard.allocated_storage_bytes = guard
            .allocated_storage_bytes
            .saturating_sub(req.storage_bytes_limit);
        guard.active_workspaces = guard.active_workspaces.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use platform_types::{
        AssessmentId, AssessmentVersionId, CandidateId, OrganizationId, SessionId, Sha256Digest,
    };
    use workspace_controller::{KubernetesExecutionProvider, NetworkPolicySpec};

    use super::*;

    fn sample_runtime_spec(host_id: &str, idem: &str) -> RuntimeSpec {
        RuntimeSpec {
            idempotency_key: IdempotencyKey::parse(idem).unwrap(),
            organization_id: OrganizationId::new_v4(),
            assessment_id: AssessmentId::new_v4(),
            assessment_version_id: AssessmentVersionId::new_v4(),
            candidate_id: CandidateId::new_v4(),
            session_id: SessionId::new_v4(),
            workspace_id: WorkspaceId::new_v4(),
            cell_id: CellId::parse("cell-a").unwrap(),
            target_host_id: host_id.to_string(),
            environment_image_digest: Sha256Digest::parse(format!("sha256:{}", "a".repeat(64)))
                .unwrap(),
            ide_provider: "vscode-web".to_string(),
            extensions_profile: "node-web-safe".to_string(),
            resources: ResourceQuotaSpec {
                cpu_millicores_request: 500,
                cpu_millicores_limit: 2000,
                memory_bytes_request: 512 * 1024 * 1024,
                memory_bytes_limit: 2 * 1024 * 1024 * 1024,
                storage_bytes_limit: 2 * 1024 * 1024 * 1024,
                max_pids: 256,
            },
            network_policy: NetworkPolicySpec {
                default_deny_egress: true,
                package_proxy_enabled: true,
                allowed_preview_ports: vec![5173],
                allowed_egress_hosts: Vec::new(),
            },
            restore_snapshot_ref: None,
        }
    }

    #[tokio::test]
    async fn host_agent_enforces_quotas_and_draining() {
        let slot = HostSlot {
            host_id: "host-01".to_string(),
            cell_id: CellId::parse("cell-a").unwrap(),
            healthy: true,
            draining: false,
            total_cpu_millicores: 2000,
            allocated_cpu_millicores: 0,
            total_memory_bytes: 2 * 1024 * 1024 * 1024,
            allocated_memory_bytes: 0,
            total_storage_bytes: 10 * 1024 * 1024 * 1024,
            allocated_storage_bytes: 0,
            max_workspaces: 1,
            active_workspaces: 0,
        };
        let provider = Arc::new(KubernetesExecutionProvider::new("ws", None));
        let agent = HostAgent::new(slot, provider);

        let spec1 = sample_runtime_spec("host-01", "host-prov-1");
        let h1 = agent.provision_workspace_runtime(&spec1).await.unwrap();
        assert_eq!(agent.report_telemetry().await.active_workspaces, 1);

        // Quota prevents second workspace
        let spec2 = sample_runtime_spec("host-01", "host-prov-2");
        assert!(matches!(
            agent.provision_workspace_runtime(&spec2).await,
            Err(HostAgentError::QuotaExceeded)
        ));

        // Drain rejects new allocations
        agent.start_draining().await;
        agent
            .terminate_workspace_runtime(
                &spec1.workspace_id,
                &h1.runtime_id,
                &spec1.resources,
                &IdempotencyKey::parse("host-term-1").unwrap(),
            )
            .await
            .unwrap();
        assert!(matches!(
            agent.provision_workspace_runtime(&spec2).await,
            Err(HostAgentError::HostDraining)
        ));
    }
}
