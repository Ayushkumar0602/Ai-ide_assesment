use std::collections::HashMap;

use platform_types::CellId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ports::ResourceQuotaSpec;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSlot {
    pub host_id: String,
    pub cell_id: CellId,
    pub healthy: bool,
    pub draining: bool,
    pub total_cpu_millicores: u32,
    pub allocated_cpu_millicores: u32,
    pub total_memory_bytes: u64,
    pub allocated_memory_bytes: u64,
    pub total_storage_bytes: u64,
    pub allocated_storage_bytes: u64,
    pub max_workspaces: u32,
    pub active_workspaces: u32,
}

impl HostSlot {
    #[must_use]
    pub fn available_cpu(&self) -> u32 {
        self.total_cpu_millicores
            .saturating_sub(self.allocated_cpu_millicores)
    }

    #[must_use]
    pub fn available_memory(&self) -> u64 {
        self.total_memory_bytes
            .saturating_sub(self.allocated_memory_bytes)
    }

    #[must_use]
    pub fn available_storage(&self) -> u64 {
        self.total_storage_bytes
            .saturating_sub(self.allocated_storage_bytes)
    }

    #[must_use]
    pub fn can_fit(&self, req: &ResourceQuotaSpec) -> bool {
        self.healthy
            && !self.draining
            && self.active_workspaces < self.max_workspaces
            && self.available_cpu() >= req.cpu_millicores_request
            && self.available_memory() >= req.memory_bytes_request
            && self.available_storage() >= req.storage_bytes_limit
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PlacementError {
    #[error("no eligible host capacity in cell {0}")]
    InsufficientCapacity(String),
    #[error("host not found: {0}")]
    HostNotFound(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementDecision {
    pub cell_id: CellId,
    pub host_id: String,
    pub score: u64,
}

#[derive(Default)]
pub struct HostInventory {
    hosts: HashMap<String, HostSlot>,
}

impl HostInventory {
    pub fn upsert_host(&mut self, slot: HostSlot) {
        self.hosts.insert(slot.host_id.clone(), slot);
    }

    pub fn mark_draining(&mut self, host_id: &str, draining: bool) -> Result<(), PlacementError> {
        let host = self
            .hosts
            .get_mut(host_id)
            .ok_or_else(|| PlacementError::HostNotFound(host_id.to_string()))?;
        host.draining = draining;
        Ok(())
    }

    pub fn mark_healthy(&mut self, host_id: &str, healthy: bool) -> Result<(), PlacementError> {
        let host = self
            .hosts
            .get_mut(host_id)
            .ok_or_else(|| PlacementError::HostNotFound(host_id.to_string()))?;
        host.healthy = healthy;
        Ok(())
    }

    pub fn reserve(
        &mut self,
        cell_id: &CellId,
        req: &ResourceQuotaSpec,
    ) -> Result<PlacementDecision, PlacementError> {
        let decision = PlacementScorer::select(self.hosts.values(), cell_id, req)?;
        if let Some(host) = self.hosts.get_mut(&decision.host_id) {
            host.allocated_cpu_millicores += req.cpu_millicores_request;
            host.allocated_memory_bytes += req.memory_bytes_request;
            host.allocated_storage_bytes += req.storage_bytes_limit;
            host.active_workspaces += 1;
        }
        Ok(decision)
    }

    pub fn release(&mut self, host_id: &str, req: &ResourceQuotaSpec) {
        if let Some(host) = self.hosts.get_mut(host_id) {
            host.allocated_cpu_millicores = host
                .allocated_cpu_millicores
                .saturating_sub(req.cpu_millicores_request);
            host.allocated_memory_bytes = host
                .allocated_memory_bytes
                .saturating_sub(req.memory_bytes_request);
            host.allocated_storage_bytes = host
                .allocated_storage_bytes
                .saturating_sub(req.storage_bytes_limit);
            host.active_workspaces = host.active_workspaces.saturating_sub(1);
        }
    }

    #[must_use]
    pub fn get_host(&self, host_id: &str) -> Option<&HostSlot> {
        self.hosts.get(host_id)
    }
}

pub struct PlacementScorer;

impl PlacementScorer {
    /// Selects the highest-scoring eligible host (hard constraints + balanced headroom score).
    pub fn select<'a, I>(
        hosts: I,
        cell_id: &CellId,
        req: &ResourceQuotaSpec,
    ) -> Result<PlacementDecision, PlacementError>
    where
        I: IntoIterator<Item = &'a HostSlot>,
    {
        let mut best: Option<PlacementDecision> = None;

        for host in hosts {
            if &host.cell_id != cell_id || !host.can_fit(req) {
                continue;
            }
            // Prefer hosts with balanced remaining CPU & memory headroom.
            let cpu_pct = (u64::from(host.available_cpu()) * 100)
                / u64::from(host.total_cpu_millicores.max(1));
            let mem_pct = (host.available_memory() * 100) / host.total_memory_bytes.max(1);
            let score = cpu_pct + mem_pct;

            if best.as_ref().is_none_or(|b| score > b.score) {
                best = Some(PlacementDecision {
                    cell_id: cell_id.clone(),
                    host_id: host.host_id.clone(),
                    score,
                });
            }
        }

        best.ok_or_else(|| PlacementError::InsufficientCapacity(cell_id.to_string()))
    }
}
