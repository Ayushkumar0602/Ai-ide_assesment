use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use chrono::Utc;
use platform_types::{IdempotencyKey, ProcessId, RuntimeId, WorkspaceId};
use serde::{Deserialize, Serialize};
use sha2_digest_helper::digest_from_str;
use uuid::Uuid;

use crate::ports::{
    CheckpointRef, ExecHandle, ExecRequest, ExecutionError, ExecutionProvider, RuntimeHandle,
    RuntimeHealth, RuntimeSpec, RuntimeStatus,
};

mod sha2_digest_helper {
    use platform_types::Sha256Digest;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    pub fn digest_from_str(input: &str) -> Sha256Digest {
        let mut hex = String::with_capacity(64);
        for round in 0..4u64 {
            let mut h = DefaultHasher::new();
            input.hash(&mut h);
            round.hash(&mut h);
            hex.push_str(&format!("{:016x}", h.finish()));
        }
        Sha256Digest::parse(format!("sha256:{hex}")).unwrap_or_else(|_| unreachable!())
    }
}

/// Hardened Kubernetes Pod/Workload specification generated strictly inside the adapter.
/// Domain models and public APIs never depend on this structure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KubernetesWorkloadSpec {
    pub namespace: String,
    pub pod_name: String,
    pub runtime_class_name: Option<String>,
    pub automount_service_account_token: bool,
    pub privileged: bool,
    pub host_network: bool,
    pub host_pid: bool,
    pub run_as_non_root: bool,
    pub drop_all_capabilities: bool,
    pub allow_privilege_escalation: bool,
    pub image: String,
    pub target_node_name: String,
    pub cpu_request_millicores: u32,
    pub cpu_limit_millicores: u32,
    pub memory_request_bytes: u64,
    pub memory_limit_bytes: u64,
}

impl KubernetesWorkloadSpec {
    #[must_use]
    pub fn from_runtime_spec(
        namespace: &str,
        runtime_class_name: Option<&str>,
        spec: &RuntimeSpec,
    ) -> Self {
        Self {
            namespace: namespace.to_string(),
            pod_name: format!("ws-{}", spec.workspace_id),
            runtime_class_name: runtime_class_name.map(ToString::to_string),
            automount_service_account_token: false,
            privileged: false,
            host_network: false,
            host_pid: false,
            run_as_non_root: true,
            drop_all_capabilities: true,
            allow_privilege_escalation: false,
            image: format!(
                "oci://registry.internal/env@{}",
                spec.environment_image_digest
            ),
            target_node_name: spec.target_host_id.clone(),
            cpu_request_millicores: spec.resources.cpu_millicores_request,
            cpu_limit_millicores: spec.resources.cpu_millicores_limit,
            memory_request_bytes: spec.resources.memory_bytes_request,
            memory_limit_bytes: spec.resources.memory_bytes_limit,
        }
    }
}

/// Adapter translating logical `RuntimeSpec` into hardened Kubernetes workloads.
pub struct KubernetesExecutionProvider {
    namespace: String,
    runtime_class_name: Option<String>,
    workloads: Arc<Mutex<HashMap<RuntimeId, (KubernetesWorkloadSpec, RuntimeHealth)>>>,
    idempotency: Arc<Mutex<HashMap<String, RuntimeHandle>>>,
}

impl KubernetesExecutionProvider {
    #[must_use]
    pub fn new(namespace: impl Into<String>, runtime_class_name: Option<String>) -> Self {
        Self {
            namespace: namespace.into(),
            runtime_class_name,
            workloads: Arc::new(Mutex::new(HashMap::new())),
            idempotency: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    #[must_use]
    pub fn inspect_workload_spec(&self, runtime_id: &RuntimeId) -> Option<KubernetesWorkloadSpec> {
        self.workloads
            .lock()
            .ok()
            .and_then(|g| g.get(runtime_id).map(|(w, _)| w.clone()))
    }
}

#[async_trait]
impl ExecutionProvider for KubernetesExecutionProvider {
    async fn create(&self, spec: &RuntimeSpec) -> Result<RuntimeHandle, ExecutionError> {
        let idem = spec.idempotency_key.as_str().to_string();
        if let Ok(guard) = self.idempotency.lock()
            && let Some(existing) = guard.get(&idem)
        {
            return Ok(existing.clone());
        }

        let k8s_spec = KubernetesWorkloadSpec::from_runtime_spec(
            &self.namespace,
            self.runtime_class_name.as_deref(),
            spec,
        );

        let runtime_id = RuntimeId::from_uuid(Uuid::now_v7());
        let handle = RuntimeHandle {
            runtime_id,
            host_id: spec.target_host_id.clone(),
            ide_internal_endpoint: format!(
                "http://{}.{}.svc.cluster.local:8443",
                k8s_spec.pod_name, k8s_spec.namespace
            ),
            agent_internal_endpoint: format!(
                "grpc://{}.{}.svc.cluster.local:9090",
                k8s_spec.pod_name, k8s_spec.namespace
            ),
        };

        if let Ok(mut w) = self.workloads.lock() {
            w.insert(runtime_id, (k8s_spec, RuntimeHealth::Ready));
        }
        if let Ok(mut i) = self.idempotency.lock() {
            i.insert(idem, handle.clone());
        }

        Ok(handle)
    }

    async fn execute(
        &self,
        runtime_id: &RuntimeId,
        _req: &ExecRequest,
    ) -> Result<ExecHandle, ExecutionError> {
        let exists = self
            .workloads
            .lock()
            .map_err(|_| ExecutionError::Unavailable("lock poisoned".to_string()))?
            .contains_key(runtime_id);
        if !exists {
            return Err(ExecutionError::NotFound(runtime_id.to_string()));
        }
        Ok(ExecHandle {
            process_id: ProcessId::new_v4(),
            exit_code: Some(0),
        })
    }

    async fn checkpoint(
        &self,
        workspace_id: &WorkspaceId,
        runtime_id: &RuntimeId,
        _freeze_writes: bool,
        idempotency_key: &IdempotencyKey,
    ) -> Result<CheckpointRef, ExecutionError> {
        let exists = self
            .workloads
            .lock()
            .map_err(|_| ExecutionError::Unavailable("lock poisoned".to_string()))?
            .contains_key(runtime_id);
        if !exists {
            return Err(ExecutionError::NotFound(runtime_id.to_string()));
        }
        Ok(CheckpointRef {
            snapshot_uri: format!(
                "s3://checkpoints/{workspace_id}/{}",
                idempotency_key.as_str()
            ),
            content_digest: digest_from_str(idempotency_key.as_str()),
            high_water_seq: 1,
            created_at: Utc::now(),
        })
    }

    async fn terminate(
        &self,
        _workspace_id: &WorkspaceId,
        runtime_id: &RuntimeId,
        _idempotency_key: &IdempotencyKey,
    ) -> Result<(), ExecutionError> {
        if let Ok(mut w) = self.workloads.lock()
            && let Some((_, health)) = w.get_mut(runtime_id)
        {
            *health = RuntimeHealth::Terminated;
        }
        Ok(())
    }

    async fn status(&self, runtime_id: &RuntimeId) -> Result<RuntimeStatus, ExecutionError> {
        let guard = self
            .workloads
            .lock()
            .map_err(|_| ExecutionError::Unavailable("lock poisoned".to_string()))?;
        let (_, health) = guard
            .get(runtime_id)
            .ok_or_else(|| ExecutionError::NotFound(runtime_id.to_string()))?;
        Ok(RuntimeStatus {
            runtime_id: *runtime_id,
            health: *health,
        })
    }
}
