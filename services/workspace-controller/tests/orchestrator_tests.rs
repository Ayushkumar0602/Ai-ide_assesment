#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use chrono::{Duration as ChronoDuration, Utc};
use control_plane_domain::WorkspaceLifecycleState;
use platform_types::{
    AssessmentId, AssessmentVersionId, CandidateId, CellId, IdempotencyKey, OrganizationId,
    RuntimeId, SessionId, Sha256Digest, StateVersion, WorkspaceId,
};
use tokio::sync::Mutex as TokioMutex;
use workspace_controller::{
    CheckpointRef, CreateWorkspaceSpec, ExecHandle, ExecutionError, ExecutionProvider,
    HostInventory, HostSlot, KubernetesExecutionProvider, NetworkPolicySpec, OrchestratorError,
    PlacementError, ResourceQuotaSpec, RuntimeHandle, RuntimeSpec, RuntimeStatus,
    WorkspaceController, WorkspaceStore,
    ports::{ExecRequest, RuntimeHealth, WorkspaceRecord},
};

#[derive(Default)]
struct InMemoryWorkspaceStore {
    by_id: Mutex<HashMap<WorkspaceId, WorkspaceRecord>>,
    by_idem: Mutex<HashMap<(OrganizationId, SessionId, String), WorkspaceId>>,
}

#[async_trait]
impl WorkspaceStore for InMemoryWorkspaceStore {
    async fn insert_if_absent(
        &self,
        record: &WorkspaceRecord,
    ) -> Result<(WorkspaceRecord, bool), String> {
        let mut idem = self.by_idem.lock().unwrap();
        let key = (
            record.organization_id,
            record.session_id,
            record.idempotency_key.as_str().to_string(),
        );
        if let Some(existing_id) = idem.get(&key) {
            let existing = self
                .by_id
                .lock()
                .unwrap()
                .get(existing_id)
                .cloned()
                .unwrap();
            return Ok((existing, false));
        }
        idem.insert(key, record.workspace_id);
        self.by_id
            .lock()
            .unwrap()
            .insert(record.workspace_id, record.clone());
        Ok((record.clone(), true))
    }

    async fn get(&self, workspace_id: WorkspaceId) -> Result<Option<WorkspaceRecord>, String> {
        Ok(self.by_id.lock().unwrap().get(&workspace_id).cloned())
    }

    async fn update_optimistic(
        &self,
        record: &WorkspaceRecord,
        expected_version: StateVersion,
    ) -> Result<(), String> {
        let mut map = self.by_id.lock().unwrap();
        let cur = map
            .get_mut(&record.workspace_id)
            .ok_or_else(|| "not found".to_string())?;
        if cur.state_version != expected_version {
            return Err("optimistic concurrency conflict".to_string());
        }
        *cur = record.clone();
        Ok(())
    }

    async fn list_all(&self) -> Result<Vec<WorkspaceRecord>, String> {
        Ok(self.by_id.lock().unwrap().values().cloned().collect())
    }
}

struct SlowTimeoutProvider;

#[async_trait]
impl ExecutionProvider for SlowTimeoutProvider {
    async fn create(&self, _spec: &RuntimeSpec) -> Result<RuntimeHandle, ExecutionError> {
        tokio::time::sleep(Duration::from_millis(200)).await;
        unreachable!()
    }
    async fn execute(&self, _: &RuntimeId, _: &ExecRequest) -> Result<ExecHandle, ExecutionError> {
        unreachable!()
    }
    async fn checkpoint(
        &self,
        _: &WorkspaceId,
        _: &RuntimeId,
        _: bool,
        _: &IdempotencyKey,
    ) -> Result<CheckpointRef, ExecutionError> {
        unreachable!()
    }
    async fn terminate(
        &self,
        _: &WorkspaceId,
        _: &RuntimeId,
        _: &IdempotencyKey,
    ) -> Result<(), ExecutionError> {
        Ok(())
    }
    async fn status(&self, runtime_id: &RuntimeId) -> Result<RuntimeStatus, ExecutionError> {
        Ok(RuntimeStatus {
            runtime_id: *runtime_id,
            health: RuntimeHealth::Ready,
        })
    }
}

fn sample_spec(cell: &str, idem: &str) -> CreateWorkspaceSpec {
    CreateWorkspaceSpec {
        organization_id: OrganizationId::new_v4(),
        assessment_id: AssessmentId::new_v4(),
        assessment_version_id: AssessmentVersionId::new_v4(),
        candidate_id: CandidateId::new_v4(),
        session_id: SessionId::new_v4(),
        cell_id: CellId::parse(cell).unwrap(),
        idempotency_key: IdempotencyKey::parse(idem).unwrap(),
        environment_image_digest: Sha256Digest::parse(format!("sha256:{}", "e".repeat(64)))
            .unwrap(),
        ide_provider: "vscode-web".to_string(),
        extensions_profile: "node-web-safe".to_string(),
        resources: ResourceQuotaSpec {
            cpu_millicores_request: 500,
            cpu_millicores_limit: 2000,
            memory_bytes_request: 512 * 1024 * 1024,
            memory_bytes_limit: 2 * 1024 * 1024 * 1024,
            storage_bytes_limit: 5 * 1024 * 1024 * 1024,
            max_pids: 512,
        },
        network_policy: NetworkPolicySpec {
            default_deny_egress: true,
            package_proxy_enabled: true,
            allowed_preview_ports: vec![5173],
            allowed_egress_hosts: Vec::new(),
        },
    }
}

fn make_host(host_id: &str, cell: &str, max_ws: u32, healthy: bool) -> HostSlot {
    HostSlot {
        host_id: host_id.to_string(),
        cell_id: CellId::parse(cell).unwrap(),
        healthy,
        draining: false,
        total_cpu_millicores: 4000,
        allocated_cpu_millicores: 0,
        total_memory_bytes: 8 * 1024 * 1024 * 1024,
        allocated_memory_bytes: 0,
        total_storage_bytes: 100 * 1024 * 1024 * 1024,
        allocated_storage_bytes: 0,
        max_workspaces: max_ws,
        active_workspaces: 0,
    }
}

#[tokio::test]
async fn duplicate_create_overcommit_and_placement_rejection() {
    let store = Arc::new(InMemoryWorkspaceStore::default());
    let k8s = Arc::new(KubernetesExecutionProvider::new(
        "candidate-ws",
        Some("gvisor".to_string()),
    ));
    let mut inv = HostInventory::default();
    inv.upsert_host(make_host("node-1", "cell-a", 1, true));
    inv.upsert_host(make_host("node-unhealthy", "cell-a", 10, false));
    let inv = Arc::new(TokioMutex::new(inv));

    let ctrl = WorkspaceController::new(
        store,
        k8s.clone(),
        inv.clone(),
        Duration::from_secs(5),
        ChronoDuration::seconds(30),
    );

    let now = Utc::now();
    let spec1 = sample_spec("cell-a", "idem-ws-create-1");
    let ws1 = ctrl.create_and_start(spec1.clone(), now).await.unwrap();
    assert_eq!(ws1.state, WorkspaceLifecycleState::Active);
    assert_eq!(ws1.assigned_host_id.as_deref(), Some("node-1"));

    // Verify K8s adapter hardened workload spec (gVisor, non-root, no service account token)
    let k8s_spec = k8s
        .inspect_workload_spec(&ws1.active_runtime_id.unwrap())
        .unwrap();
    assert_eq!(k8s_spec.runtime_class_name.as_deref(), Some("gvisor"));
    assert!(!k8s_spec.automount_service_account_token);
    assert!(!k8s_spec.privileged);
    assert!(k8s_spec.run_as_non_root);
    assert!(k8s_spec.drop_all_capabilities);

    // Duplicate create with same idempotency key returns identical logical WorkspaceId
    let ws1_dup = ctrl.create_and_start(spec1, now).await.unwrap();
    assert_eq!(ws1.workspace_id, ws1_dup.workspace_id);

    // Second distinct workspace rejected due to host capacity (overcommit prevention)
    let spec2 = sample_spec("cell-a", "idem-ws-create-2");
    let err = ctrl.create_and_start(spec2, now).await.unwrap_err();
    assert!(matches!(
        err,
        OrchestratorError::Placement(PlacementError::InsufficientCapacity(_))
    ));
}

#[tokio::test]
async fn stale_heartbeat_host_drain_reconnect_and_controller_reconciliation() {
    let store = Arc::new(InMemoryWorkspaceStore::default());
    let k8s = Arc::new(KubernetesExecutionProvider::new("candidate-ws", None));
    let mut inv = HostInventory::default();
    inv.upsert_host(make_host("node-1", "cell-a", 4, true));
    inv.upsert_host(make_host("node-2", "cell-a", 4, true));
    let inv = Arc::new(TokioMutex::new(inv));

    let ctrl = WorkspaceController::new(
        store.clone(),
        k8s.clone(),
        inv.clone(),
        Duration::from_secs(5),
        ChronoDuration::seconds(30),
    );

    let t0 = Utc::now();
    let ws = ctrl
        .create_and_start(sample_spec("cell-a", "idem-drain-1"), t0)
        .await
        .unwrap();
    let original_ws_id = ws.workspace_id;
    let first_runtime = ws.active_runtime_id.unwrap();
    let first_host = ws.assigned_host_id.clone().unwrap();

    // Browser disconnect -> reconnect preserves workspace identity
    let disc = ctrl.disconnect_workspace(original_ws_id, t0).await.unwrap();
    assert_eq!(disc.state, WorkspaceLifecycleState::Disconnected);
    let recon = ctrl.reconnect_workspace(original_ws_id, t0).await.unwrap();
    assert_eq!(recon.state, WorkspaceLifecycleState::Active);
    assert_eq!(recon.workspace_id, original_ws_id);

    // Host drain moves workspace off first_host to the other healthy host, preserving WorkspaceId
    let recovered = ctrl.drain_host(&first_host, t0).await.unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].workspace_id, original_ws_id);
    assert_ne!(
        recovered[0].assigned_host_id.as_deref(),
        Some(first_host.as_str())
    );
    assert_ne!(recovered[0].active_runtime_id.unwrap(), first_runtime);

    // Stale heartbeat sweep marks workspace DEGRADED
    let degraded = ctrl
        .sweep_stale_leases(t0 + ChronoDuration::seconds(60))
        .await
        .unwrap();
    assert_eq!(degraded, vec![original_ws_id]);

    // Simulate controller restart: new controller reconciles DEGRADED workspace back to ACTIVE
    let restarted_ctrl = WorkspaceController::new(
        store,
        k8s,
        inv,
        Duration::from_secs(5),
        ChronoDuration::seconds(30),
    );
    let reconciled_count = restarted_ctrl
        .reconcile_desired_state(t0 + ChronoDuration::seconds(61))
        .await
        .unwrap();
    assert_eq!(reconciled_count, 1);

    // Finalize and repeated terminate is idempotent
    let f1 = restarted_ctrl
        .finalize_and_terminate(
            original_ws_id,
            IdempotencyKey::parse("final-key-0001").unwrap(),
            t0 + ChronoDuration::seconds(70),
        )
        .await
        .unwrap();
    assert_eq!(f1.state, WorkspaceLifecycleState::Terminated);
    let f2 = restarted_ctrl
        .finalize_and_terminate(
            original_ws_id,
            IdempotencyKey::parse("final-key-0001").unwrap(),
            t0 + ChronoDuration::seconds(71),
        )
        .await
        .unwrap();
    assert_eq!(f2.state, WorkspaceLifecycleState::Terminated);
}

#[tokio::test]
async fn provider_timeout_releases_reserved_capacity() {
    let store = Arc::new(InMemoryWorkspaceStore::default());
    let mut inv = HostInventory::default();
    inv.upsert_host(make_host("node-1", "cell-a", 1, true));
    let inv = Arc::new(TokioMutex::new(inv));

    let ctrl = WorkspaceController::new(
        store,
        Arc::new(SlowTimeoutProvider),
        inv.clone(),
        Duration::from_millis(20),
        ChronoDuration::seconds(30),
    );

    let err = ctrl
        .create_and_start(sample_spec("cell-a", "idem-timeout-1"), Utc::now())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        OrchestratorError::Provider(ExecutionError::Timeout(_))
    ));

    // Verify reserved host capacity was released cleanly after timeout
    let host = inv.lock().await.get_host("node-1").unwrap().clone();
    assert_eq!(host.active_workspaces, 0);
    assert_eq!(host.allocated_cpu_millicores, 0);
}
