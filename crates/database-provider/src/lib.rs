#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use platform_security::AuthContext;
use platform_telemetry::Redacted;
use platform_types::{CandidateId, DatabaseBindingId, OrganizationId, WorkspaceId};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatabaseEngine {
    Postgres,
    MongoDb,
    Redis,
    Sqlite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IsolationClass {
    SharedShard,
    Dedicated,
    LocalFile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseProvisionRequest {
    pub organization_id: OrganizationId,
    pub candidate_id: CandidateId,
    pub workspace_id: WorkspaceId,
    pub engine: DatabaseEngine,
    pub version: String,
    pub isolation_class: IsolationClass,
    pub max_connections: u32,
    pub statement_timeout_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseBinding {
    pub binding_id: DatabaseBindingId,
    pub organization_id: OrganizationId,
    pub candidate_id: CandidateId,
    pub workspace_id: WorkspaceId,
    pub engine: DatabaseEngine,
    pub version: String,
    pub isolation_class: IsolationClass,
    pub shard_or_instance_id: String,
    pub logical_db_name: String,
    pub username: String,
    pub password: Redacted<String>,
    pub max_connections: u32,
    pub statement_timeout_ms: u32,
    pub active_connections: u32,
    pub revoked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseShard {
    pub shard_id: String,
    pub engine: DatabaseEngine,
    pub healthy: bool,
    pub max_bindings: usize,
    pub active_bindings: usize,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DatabaseError {
    #[error("database shard saturated for engine {0:?}")]
    ShardSaturated(DatabaseEngine),
    #[error("database binding not found: {0}")]
    NotFound(DatabaseBindingId),
    #[error("credentials revoked for binding {0}")]
    CredentialsRevoked(DatabaseBindingId),
    #[error("connection limit exceeded (max {max})")]
    ConnectionLimitExceeded { max: u32 },
    #[error("authorization denied: {0}")]
    Security(#[from] platform_security::SecurityError),
    #[error("invalid database request: {0}")]
    InvalidRequest(String),
}

#[async_trait]
pub trait DatabaseProvider: Send + Sync {
    async fn provision(
        &self,
        req: &DatabaseProvisionRequest,
    ) -> Result<DatabaseBinding, DatabaseError>;
    async fn acquire_connection(
        &self,
        auth: &AuthContext,
        binding_id: DatabaseBindingId,
    ) -> Result<(), DatabaseError>;
    async fn release_connection(&self, binding_id: DatabaseBindingId) -> Result<(), DatabaseError>;
    async fn revoke_and_cleanup(&self, workspace_id: WorkspaceId) -> Result<usize, DatabaseError>;
}

/// Shared-shard + dedicated + local SQLite database provisioner enforcing per-candidate identity,
/// least-privilege credentials, connection saturation caps, and revocation on finalization.
pub struct RegionalDatabaseProvider {
    shards: Arc<Mutex<Vec<DatabaseShard>>>,
    bindings: Arc<Mutex<HashMap<DatabaseBindingId, DatabaseBinding>>>,
}

impl RegionalDatabaseProvider {
    #[must_use]
    pub fn new(shards: Vec<DatabaseShard>) -> Self {
        Self {
            shards: Arc::new(Mutex::new(shards)),
            bindings: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    #[must_use]
    pub fn get_binding(&self, id: DatabaseBindingId) -> Option<DatabaseBinding> {
        self.bindings.lock().ok().and_then(|g| g.get(&id).cloned())
    }
}

#[async_trait]
impl DatabaseProvider for RegionalDatabaseProvider {
    async fn provision(
        &self,
        req: &DatabaseProvisionRequest,
    ) -> Result<DatabaseBinding, DatabaseError> {
        if req.max_connections == 0 || req.statement_timeout_ms == 0 {
            return Err(DatabaseError::InvalidRequest(
                "max_connections and statement_timeout_ms must be > 0".to_string(),
            ));
        }

        let binding_id = DatabaseBindingId::new_v7();
        let shard_or_instance_id = match req.isolation_class {
            IsolationClass::LocalFile => {
                if req.engine != DatabaseEngine::Sqlite {
                    return Err(DatabaseError::InvalidRequest(
                        "local-file isolation class is only valid for SQLite".to_string(),
                    ));
                }
                format!("workspace-local-{}", req.workspace_id)
            }
            IsolationClass::Dedicated => format!("dedicated-{}-{binding_id}", req.workspace_id),
            IsolationClass::SharedShard => {
                let mut shards = self
                    .shards
                    .lock()
                    .map_err(|_| DatabaseError::InvalidRequest("lock poisoned".to_string()))?;
                let shard = shards
                    .iter_mut()
                    .find(|s| {
                        s.engine == req.engine && s.healthy && s.active_bindings < s.max_bindings
                    })
                    .ok_or(DatabaseError::ShardSaturated(req.engine))?;
                shard.active_bindings += 1;
                shard.shard_id.clone()
            }
        };

        let short_ws = req.workspace_id.as_uuid().simple().to_string();
        let logical_db_name = format!("db_{}", &short_ws[..12]);
        let username = format!("u_{}", &short_ws[..12]);
        let password = Redacted::new(format!("pw_{}", Uuid::new_v4().simple()));

        let binding = DatabaseBinding {
            binding_id,
            organization_id: req.organization_id,
            candidate_id: req.candidate_id,
            workspace_id: req.workspace_id,
            engine: req.engine,
            version: req.version.clone(),
            isolation_class: req.isolation_class,
            shard_or_instance_id,
            logical_db_name,
            username,
            password,
            max_connections: req.max_connections,
            statement_timeout_ms: req.statement_timeout_ms,
            active_connections: 0,
            revoked: false,
        };

        if let Ok(mut guard) = self.bindings.lock() {
            guard.insert(binding_id, binding.clone());
        }
        Ok(binding)
    }

    async fn acquire_connection(
        &self,
        auth: &AuthContext,
        binding_id: DatabaseBindingId,
    ) -> Result<(), DatabaseError> {
        let mut guard = self
            .bindings
            .lock()
            .map_err(|_| DatabaseError::InvalidRequest("lock poisoned".to_string()))?;
        let binding = guard
            .get_mut(&binding_id)
            .ok_or(DatabaseError::NotFound(binding_id))?;

        auth.require_workspace(
            binding.organization_id,
            binding.candidate_id,
            binding.workspace_id,
        )?;

        if binding.revoked {
            return Err(DatabaseError::CredentialsRevoked(binding_id));
        }
        if binding.active_connections >= binding.max_connections {
            return Err(DatabaseError::ConnectionLimitExceeded {
                max: binding.max_connections,
            });
        }
        binding.active_connections += 1;
        Ok(())
    }

    async fn release_connection(&self, binding_id: DatabaseBindingId) -> Result<(), DatabaseError> {
        let mut guard = self
            .bindings
            .lock()
            .map_err(|_| DatabaseError::InvalidRequest("lock poisoned".to_string()))?;
        let binding = guard
            .get_mut(&binding_id)
            .ok_or(DatabaseError::NotFound(binding_id))?;
        binding.active_connections = binding.active_connections.saturating_sub(1);
        Ok(())
    }

    async fn revoke_and_cleanup(&self, workspace_id: WorkspaceId) -> Result<usize, DatabaseError> {
        let mut revoked_shards = Vec::new();
        let mut count = 0usize;
        {
            let mut guard = self
                .bindings
                .lock()
                .map_err(|_| DatabaseError::InvalidRequest("lock poisoned".to_string()))?;
            for b in guard.values_mut() {
                if b.workspace_id == workspace_id && !b.revoked {
                    b.revoked = true;
                    b.active_connections = 0;
                    count += 1;
                    if b.isolation_class == IsolationClass::SharedShard {
                        revoked_shards.push(b.shard_or_instance_id.clone());
                    }
                }
            }
        }
        if !revoked_shards.is_empty()
            && let Ok(mut shards) = self.shards.lock()
        {
            for shard_id in revoked_shards {
                if let Some(s) = shards.iter_mut().find(|s| s.shard_id == shard_id) {
                    s.active_bindings = s.active_bindings.saturating_sub(1);
                }
            }
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use platform_security::ActorRole;

    use super::*;

    #[tokio::test]
    async fn database_provider_enforces_tenant_isolation_limits_shard_saturation_and_revocation() {
        let provider = RegionalDatabaseProvider::new(vec![DatabaseShard {
            shard_id: "pg-shard-01".to_string(),
            engine: DatabaseEngine::Postgres,
            healthy: true,
            max_bindings: 1,
            active_bindings: 0,
        }]);

        let org = OrganizationId::new_v4();
        let cand_a = CandidateId::new_v4();
        let cand_b = CandidateId::new_v4();
        let ws_a = WorkspaceId::new_v4();

        let b1 = provider
            .provision(&DatabaseProvisionRequest {
                organization_id: org,
                candidate_id: cand_a,
                workspace_id: ws_a,
                engine: DatabaseEngine::Postgres,
                version: "16".to_string(),
                isolation_class: IsolationClass::SharedShard,
                max_connections: 2,
                statement_timeout_ms: 5000,
            })
            .await
            .unwrap();

        // Password never leaks in Debug output
        assert!(!format!("{:?}", b1.password).contains("pw_"));

        // Shard saturation blocks second Postgres binding on saturated shard
        let sat_err = provider
            .provision(&DatabaseProvisionRequest {
                organization_id: org,
                candidate_id: cand_b,
                workspace_id: WorkspaceId::new_v4(),
                engine: DatabaseEngine::Postgres,
                version: "16".to_string(),
                isolation_class: IsolationClass::SharedShard,
                max_connections: 2,
                statement_timeout_ms: 5000,
            })
            .await
            .unwrap_err();
        assert_eq!(
            sat_err,
            DatabaseError::ShardSaturated(DatabaseEngine::Postgres)
        );

        // Cross-candidate authorization rejected
        let auth_b = AuthContext {
            actor_id: cand_b.as_uuid(),
            organization_id: org,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_b),
            bound_workspace_id: None,
        };
        assert!(matches!(
            provider.acquire_connection(&auth_b, b1.binding_id).await,
            Err(DatabaseError::Security(_))
        ));

        // Connection limit enforced
        let auth_a = AuthContext {
            actor_id: cand_a.as_uuid(),
            organization_id: org,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_a),
            bound_workspace_id: Some(ws_a),
        };
        provider
            .acquire_connection(&auth_a, b1.binding_id)
            .await
            .unwrap();
        provider
            .acquire_connection(&auth_a, b1.binding_id)
            .await
            .unwrap();
        assert!(matches!(
            provider.acquire_connection(&auth_a, b1.binding_id).await,
            Err(DatabaseError::ConnectionLimitExceeded { max: 2 })
        ));

        // Revocation frees shard and rejects subsequent connections
        assert_eq!(provider.revoke_and_cleanup(ws_a).await.unwrap(), 1);
        assert!(matches!(
            provider.acquire_connection(&auth_a, b1.binding_id).await,
            Err(DatabaseError::CredentialsRevoked(_))
        ));
    }
}
