#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod file_sync;
pub mod lsp_dap;
pub mod ports_registry;
pub mod process_manager;
pub mod pty_manager;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use chrono::{DateTime, Utc};
use platform_security::AuthContext;
use platform_types::{IdempotencyKey, RuntimeId, Sha256Digest, WorkspaceId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

pub use file_sync::{
    ChunkedUploadState, FileEntry, FileSyncError, FileSyncOperation, FileSyncOutcome,
    FileSyncStore, WatchEvent, WatchEventKind,
};
pub use ports_registry::{PortRegistry, PortRegistryError, RegisteredPort};
pub use process_manager::{
    ManagedProcessInfo, ProcessLimits, ProcessManager, ProcessManagerError, ProcessOutputChunk,
    ProcessState,
};
pub use pty_manager::{PtyError, PtyManager, PtyOutputSlice, PtyShellTarget};

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum AgentError {
    #[error("security error: {0}")]
    Security(#[from] platform_security::SecurityError),
    #[error("file sync error: {0}")]
    FileSync(#[from] FileSyncError),
    #[error("process error: {0}")]
    Process(#[from] ProcessManagerError),
    #[error("pty error: {0}")]
    Pty(#[from] PtyError),
    #[error("port error: {0}")]
    Port(#[from] PortRegistryError),
    #[error("workspace is frozen at high-water mark {0}")]
    WorkspaceFrozen(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentHeartbeat {
    pub workspace_id: WorkspaceId,
    pub runtime_id: RuntimeId,
    pub high_water_seq: u64,
    pub active_processes: usize,
    pub active_ptys: usize,
    pub frozen: bool,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointOutcome {
    pub workspace_id: WorkspaceId,
    pub high_water_seq: u64,
    pub content_digest: Sha256Digest,
    pub file_count: usize,
    pub idempotency_key: IdempotencyKey,
}

/// Narrow workspace-scoped agent runtime managing files, PTYs, processes, ports, and checkpoints.
pub struct WorkspaceAgent {
    pub workspace_id: WorkspaceId,
    pub organization_id: platform_types::OrganizationId,
    pub candidate_id: platform_types::CandidateId,
    pub runtime_id: RuntimeId,
    pub files: Arc<FileSyncStore>,
    pub processes: Arc<ProcessManager>,
    pub ptys: Arc<PtyManager>,
    pub ports: Arc<PortRegistry>,
    frozen: AtomicBool,
}

impl WorkspaceAgent {
    pub fn new(
        workspace_id: WorkspaceId,
        organization_id: platform_types::OrganizationId,
        candidate_id: platform_types::CandidateId,
        runtime_id: RuntimeId,
        workspace_root: std::path::PathBuf,
        process_limits: ProcessLimits,
    ) -> Result<Self, AgentError> {
        let files = Arc::new(FileSyncStore::new(
            workspace_root.clone(),
            4 * 1024 * 1024,
            64,
        )?);
        let processes = Arc::new(ProcessManager::new(workspace_root.clone(), process_limits));
        let ptys = Arc::new(PtyManager::new(workspace_root, 16, 64 * 1024));
        let ports = Arc::new(PortRegistry::new(16));
        Ok(Self {
            workspace_id,
            organization_id,
            candidate_id,
            runtime_id,
            files,
            processes,
            ptys,
            ports,
            frozen: AtomicBool::new(false),
        })
    }

    pub fn authorize(&self, auth: &AuthContext) -> Result<(), AgentError> {
        auth.require_workspace(self.organization_id, self.candidate_id, self.workspace_id)?;
        Ok(())
    }

    pub fn heartbeat(&self, now: DateTime<Utc>) -> AgentHeartbeat {
        AgentHeartbeat {
            workspace_id: self.workspace_id,
            runtime_id: self.runtime_id,
            high_water_seq: self.files.high_water_seq(),
            active_processes: self.processes.active_count(),
            active_ptys: self.ptys.active_count(),
            frozen: self.frozen.load(Ordering::SeqCst),
            timestamp: now,
        }
    }

    pub fn freeze_and_checkpoint(
        &self,
        idempotency_key: IdempotencyKey,
    ) -> Result<CheckpointOutcome, AgentError> {
        self.frozen.store(true, Ordering::SeqCst);
        self.files.freeze()?;
        let entries = self.files.list_all_sorted()?;
        let mut hasher = Sha256::new();
        for entry in &entries {
            hasher.update(entry.relative_path.as_bytes());
            hasher.update(entry.revision.to_le_bytes());
            if !entry.is_dir {
                let read = self.files.read(&entry.relative_path)?;
                hasher.update(&read.bytes);
            }
        }
        let sum = hasher.finalize();
        let hex: String = sum.iter().map(|b| format!("{b:02x}")).collect();
        let content_digest =
            Sha256Digest::parse(format!("sha256:{hex}")).unwrap_or_else(|_| unreachable!());

        tracing::info!(
            workspace_id = %self.workspace_id,
            high_water_seq = self.files.high_water_seq(),
            file_count = entries.len(),
            "workspace frozen and checkpointed"
        );

        Ok(CheckpointOutcome {
            workspace_id: self.workspace_id,
            high_water_seq: self.files.high_water_seq(),
            content_digest,
            file_count: entries.len(),
            idempotency_key,
        })
    }

    #[must_use]
    pub fn is_frozen(&self) -> bool {
        self.frozen.load(Ordering::SeqCst)
    }
}
