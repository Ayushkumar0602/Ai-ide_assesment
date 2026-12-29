#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod controller;
pub mod k8s_adapter;
pub mod ports;
pub mod scheduler;

pub use controller::{CreateWorkspaceSpec, OrchestratorError, WorkspaceController};
pub use k8s_adapter::{KubernetesExecutionProvider, KubernetesWorkloadSpec};
pub use ports::{
    CheckpointRef, ExecHandle, ExecutionError, ExecutionProvider, NetworkPolicySpec,
    ResourceQuotaSpec, RuntimeHandle, RuntimeSpec, RuntimeStatus, WorkspaceStore,
};
pub use scheduler::{HostInventory, HostSlot, PlacementDecision, PlacementError, PlacementScorer};
