use std::{collections::HashMap, sync::Mutex};

use chrono::{DateTime, Duration, Utc};
use platform_types::{ProcessId, WorkspaceId};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LanguageToolKind {
    Lsp,
    Dap,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovedToolProfile {
    pub tool_name: String,
    pub kind: LanguageToolKind,
    pub binary: String,
    pub idle_ttl_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSession {
    pub process_id: ProcessId,
    pub workspace_id: WorkspaceId,
    pub tool_name: String,
    pub kind: LanguageToolKind,
    pub started_at: DateTime<Utc>,
    pub last_activity_at: DateTime<Utc>,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum LspDapError {
    #[error("tool '{0}' is not in the environment's approved LSP/DAP profile")]
    UnapprovedTool(String),
    #[error("tool quota exceeded (max {max})")]
    QuotaExceeded { max: usize },
    #[error("workspace mismatch")]
    WorkspaceMismatch,
}

/// Manages lazy startup and idle eviction of approved LSP/DAP servers per workspace.
pub struct LspDapManager {
    workspace_id: WorkspaceId,
    max_tools: usize,
    approved: HashMap<String, ApprovedToolProfile>,
    active: Mutex<HashMap<String, ToolSession>>,
}

impl LspDapManager {
    #[must_use]
    pub fn new(
        workspace_id: WorkspaceId,
        max_tools: usize,
        profiles: Vec<ApprovedToolProfile>,
    ) -> Self {
        let approved = profiles
            .into_iter()
            .map(|p| (p.tool_name.clone(), p))
            .collect();
        Self {
            workspace_id,
            max_tools: max_tools.max(1),
            approved,
            active: Mutex::new(HashMap::new()),
        }
    }

    pub fn ensure_started(
        &self,
        workspace_id: WorkspaceId,
        tool_name: &str,
        now: DateTime<Utc>,
    ) -> Result<ToolSession, LspDapError> {
        if workspace_id != self.workspace_id {
            return Err(LspDapError::WorkspaceMismatch);
        }
        let profile = self
            .approved
            .get(tool_name)
            .ok_or_else(|| LspDapError::UnapprovedTool(tool_name.to_string()))?;

        let mut guard = self
            .active
            .lock()
            .map_err(|_| LspDapError::QuotaExceeded { max: 0 })?;
        if let Some(existing) = guard.get_mut(tool_name) {
            existing.last_activity_at = now;
            return Ok(existing.clone());
        }
        if guard.len() >= self.max_tools {
            return Err(LspDapError::QuotaExceeded {
                max: self.max_tools,
            });
        }

        let session = ToolSession {
            process_id: ProcessId::new_v4(),
            workspace_id: self.workspace_id,
            tool_name: profile.tool_name.clone(),
            kind: profile.kind,
            started_at: now,
            last_activity_at: now,
        };
        guard.insert(tool_name.to_string(), session.clone());
        Ok(session)
    }

    pub fn evict_idle(&self, now: DateTime<Utc>) -> Vec<String> {
        let Ok(mut guard) = self.active.lock() else {
            return Vec::new();
        };
        let mut evicted = Vec::new();
        guard.retain(|name, sess| {
            let ttl = self.approved.get(name).map_or(300, |p| p.idle_ttl_seconds);
            let expired = now - sess.last_activity_at >= Duration::seconds(ttl);
            if expired {
                evicted.push(name.clone());
            }
            !expired
        });
        evicted
    }
}
