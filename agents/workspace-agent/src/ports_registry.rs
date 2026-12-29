use std::{collections::HashMap, sync::Mutex};

use platform_types::WorkspaceId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PortRegistryError {
    #[error("port quota exceeded (max {max})")]
    QuotaExceeded { max: usize },
    #[error("privileged port {0} < 1024 cannot be registered")]
    PrivilegedPort(u16),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisteredPort {
    pub workspace_id: WorkspaceId,
    pub service_name: String,
    pub internal_port: u16,
    pub preview_enabled: bool,
    pub healthy: bool,
}

pub struct PortRegistry {
    max_ports: usize,
    ports: Mutex<HashMap<u16, RegisteredPort>>,
}

impl PortRegistry {
    #[must_use]
    pub fn new(max_ports: usize) -> Self {
        Self {
            max_ports: max_ports.max(1),
            ports: Mutex::new(HashMap::new()),
        }
    }

    pub fn register(&self, entry: RegisteredPort) -> Result<(), PortRegistryError> {
        if entry.internal_port < 1024 {
            return Err(PortRegistryError::PrivilegedPort(entry.internal_port));
        }
        let mut guard = self
            .ports
            .lock()
            .map_err(|_| PortRegistryError::QuotaExceeded { max: 0 })?;
        if !guard.contains_key(&entry.internal_port) && guard.len() >= self.max_ports {
            return Err(PortRegistryError::QuotaExceeded {
                max: self.max_ports,
            });
        }
        guard.insert(entry.internal_port, entry);
        Ok(())
    }

    pub fn deregister(&self, port: u16) -> bool {
        self.ports
            .lock()
            .map(|mut g| g.remove(&port).is_some())
            .unwrap_or(false)
    }

    #[must_use]
    pub fn get(&self, port: u16) -> Option<RegisteredPort> {
        self.ports.lock().ok().and_then(|g| g.get(&port).cloned())
    }

    #[must_use]
    pub fn list(&self) -> Vec<RegisteredPort> {
        self.ports
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default()
    }
}
