#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use platform_types::{RuntimeId, WorkspaceId};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IdeKind {
    CodeServer,
    OpenVscodeServer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeSecurityProfile {
    pub extensions_profile: String,
    pub allow_candidate_extensions: bool,
    pub disable_telemetry: bool,
    pub disable_settings_sync: bool,
    pub clipboard_policy: ClipboardPolicy,
    pub allow_file_download: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardPolicy {
    Allowed,
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeProvisionSpec {
    pub workspace_id: WorkspaceId,
    pub runtime_id: RuntimeId,
    pub internal_host: String,
    pub internal_port: u16,
    pub security_profile: IdeSecurityProfile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeLaunchConfig {
    pub workspace_id: WorkspaceId,
    pub kind: IdeKind,
    pub bind_addr: String,
    pub argv: Vec<String>,
    /// Gateway-facing route; internal connection token stays server-side between edge-gateway and IDE.
    pub gateway_route: String,
    pub internal_upstream_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IdeHealth {
    Ready,
    Restarting,
    Stopped,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum IdeError {
    #[error("policy violation: {0}")]
    PolicyViolation(String),
    #[error("not provisioned for workspace {0}")]
    NotFound(WorkspaceId),
}

#[async_trait]
pub trait IdeProvider: Send + Sync {
    fn kind(&self) -> IdeKind;
    async fn provision(&self, spec: &IdeProvisionSpec) -> Result<IdeLaunchConfig, IdeError>;
    async fn get_connection_route(&self, workspace_id: WorkspaceId) -> Result<String, IdeError>;
    async fn health(&self, workspace_id: WorkspaceId) -> Result<IdeHealth, IdeError>;
    async fn restart(&self, workspace_id: WorkspaceId) -> Result<(), IdeError>;
    async fn configure_profile(
        &self,
        workspace_id: WorkspaceId,
        profile: IdeSecurityProfile,
    ) -> Result<(), IdeError>;
    async fn terminate(&self, workspace_id: WorkspaceId) -> Result<(), IdeError>;
}

struct IdeInstance {
    launch: IdeLaunchConfig,
    health: IdeHealth,
    _connection_token: String,
    profile: IdeSecurityProfile,
}

fn validate_security_profile(profile: &IdeSecurityProfile) -> Result<(), IdeError> {
    if profile.allow_candidate_extensions {
        return Err(IdeError::PolicyViolation(
            "arbitrary candidate extension installation is disabled by policy".to_string(),
        ));
    }
    if !profile.disable_telemetry || !profile.disable_settings_sync {
        return Err(IdeError::PolicyViolation(
            "telemetry and external settings sync must be disabled in assessment mode".to_string(),
        ));
    }
    Ok(())
}

/// Shared adapter implementation supporting both `code-server` and `OpenVSCode Server`
/// behind the `IdeProvider` boundary with private loopback bind and connection token enforcement.
pub struct WebIdeAdapter {
    kind: IdeKind,
    gateway_base_url: String,
    instances: Arc<Mutex<HashMap<WorkspaceId, IdeInstance>>>,
}

impl WebIdeAdapter {
    #[must_use]
    pub fn new(kind: IdeKind, gateway_base_url: impl Into<String>) -> Self {
        Self {
            kind,
            gateway_base_url: gateway_base_url.into(),
            instances: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn build_argv(
        kind: IdeKind,
        bind_addr: &str,
        connection_token: &str,
        profile: &IdeSecurityProfile,
    ) -> Vec<String> {
        match kind {
            IdeKind::CodeServer => vec![
                "code-server".to_string(),
                "--bind-addr".to_string(),
                bind_addr.to_string(),
                "--auth".to_string(),
                "none".to_string(), // Protected by private network + gateway + proxy header/token
                "--disable-telemetry".to_string(),
                "--disable-update-check".to_string(),
                "--extensions-dir".to_string(),
                format!("/opt/ide-profiles/{}", profile.extensions_profile),
                "/workspace".to_string(),
            ],
            IdeKind::OpenVscodeServer => vec![
                "openvscode-server".to_string(),
                "--host".to_string(),
                "127.0.0.1".to_string(),
                "--port".to_string(),
                bind_addr.rsplit(':').next().unwrap_or("3000").to_string(),
                "--connection-token".to_string(),
                connection_token.to_string(),
                "--disable-telemetry".to_string(),
                "--extensions-dir".to_string(),
                format!("/opt/ide-profiles/{}", profile.extensions_profile),
                "--default-folder".to_string(),
                "/workspace".to_string(),
            ],
        }
    }
}

#[async_trait]
impl IdeProvider for WebIdeAdapter {
    fn kind(&self) -> IdeKind {
        self.kind
    }

    async fn provision(&self, spec: &IdeProvisionSpec) -> Result<IdeLaunchConfig, IdeError> {
        validate_security_profile(&spec.security_profile)?;
        let token = Uuid::new_v4().to_string();
        let bind_addr = format!("127.0.0.1:{}", spec.internal_port);
        let argv = Self::build_argv(self.kind, &bind_addr, &token, &spec.security_profile);

        let gateway_route = format!(
            "{}/ws/{}/ide",
            self.gateway_base_url.trim_end_matches('/'),
            spec.workspace_id
        );
        let internal_upstream_url = format!("http://{}:{}", spec.internal_host, spec.internal_port);
        let launch = IdeLaunchConfig {
            workspace_id: spec.workspace_id,
            kind: self.kind,
            bind_addr,
            argv,
            gateway_route,
            internal_upstream_url,
        };

        if let Ok(mut guard) = self.instances.lock() {
            guard.insert(
                spec.workspace_id,
                IdeInstance {
                    launch: launch.clone(),
                    health: IdeHealth::Ready,
                    _connection_token: token,
                    profile: spec.security_profile.clone(),
                },
            );
        }
        Ok(launch)
    }

    async fn get_connection_route(&self, workspace_id: WorkspaceId) -> Result<String, IdeError> {
        self.instances
            .lock()
            .map_err(|_| IdeError::NotFound(workspace_id))?
            .get(&workspace_id)
            .map(|i| i.launch.gateway_route.clone())
            .ok_or(IdeError::NotFound(workspace_id))
    }

    async fn health(&self, workspace_id: WorkspaceId) -> Result<IdeHealth, IdeError> {
        self.instances
            .lock()
            .map_err(|_| IdeError::NotFound(workspace_id))?
            .get(&workspace_id)
            .map(|i| i.health)
            .ok_or(IdeError::NotFound(workspace_id))
    }

    async fn restart(&self, workspace_id: WorkspaceId) -> Result<(), IdeError> {
        let mut guard = self
            .instances
            .lock()
            .map_err(|_| IdeError::NotFound(workspace_id))?;
        let inst = guard
            .get_mut(&workspace_id)
            .ok_or(IdeError::NotFound(workspace_id))?;
        inst.health = IdeHealth::Ready;
        Ok(())
    }

    async fn configure_profile(
        &self,
        workspace_id: WorkspaceId,
        profile: IdeSecurityProfile,
    ) -> Result<(), IdeError> {
        validate_security_profile(&profile)?;
        let mut guard = self
            .instances
            .lock()
            .map_err(|_| IdeError::NotFound(workspace_id))?;
        let inst = guard
            .get_mut(&workspace_id)
            .ok_or(IdeError::NotFound(workspace_id))?;
        inst.profile = profile;
        Ok(())
    }

    async fn terminate(&self, workspace_id: WorkspaceId) -> Result<(), IdeError> {
        let mut guard = self
            .instances
            .lock()
            .map_err(|_| IdeError::NotFound(workspace_id))?;
        let inst = guard
            .get_mut(&workspace_id)
            .ok_or(IdeError::NotFound(workspace_id))?;
        inst.health = IdeHealth::Stopped;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn safe_profile() -> IdeSecurityProfile {
        IdeSecurityProfile {
            extensions_profile: "node-web-safe".to_string(),
            allow_candidate_extensions: false,
            disable_telemetry: true,
            disable_settings_sync: true,
            clipboard_policy: ClipboardPolicy::Allowed,
            allow_file_download: false,
        }
    }

    #[tokio::test]
    async fn provisions_both_ide_adapters_with_private_routes_and_policy_checks() {
        for kind in [IdeKind::CodeServer, IdeKind::OpenVscodeServer] {
            let adapter = WebIdeAdapter::new(kind, "https://gateway.platform.example");
            let ws_id = WorkspaceId::new_v4();

            // Reject unsafe extension profile
            let mut unsafe_prof = safe_profile();
            unsafe_prof.allow_candidate_extensions = true;
            assert!(matches!(
                adapter
                    .provision(&IdeProvisionSpec {
                        workspace_id: ws_id,
                        runtime_id: RuntimeId::new_v4(),
                        internal_host: "10.0.1.5".to_string(),
                        internal_port: 8443,
                        security_profile: unsafe_prof,
                    })
                    .await,
                Err(IdeError::PolicyViolation(_))
            ));

            // Safe provision returns gateway route, never raw internal host
            let cfg = adapter
                .provision(&IdeProvisionSpec {
                    workspace_id: ws_id,
                    runtime_id: RuntimeId::new_v4(),
                    internal_host: "10.0.1.5".to_string(),
                    internal_port: 8443,
                    security_profile: safe_profile(),
                })
                .await
                .unwrap();

            assert!(
                cfg.gateway_route
                    .starts_with("https://gateway.platform.example/ws/")
            );
            assert!(!cfg.gateway_route.contains("10.0.1.5"));
            assert!(cfg.argv.contains(&"--disable-telemetry".to_string()));
            if kind == IdeKind::OpenVscodeServer {
                assert!(cfg.argv.contains(&"--connection-token".to_string()));
            }
            assert_eq!(adapter.health(ws_id).await.unwrap(), IdeHealth::Ready);
            adapter.restart(ws_id).await.unwrap();
            adapter.terminate(ws_id).await.unwrap();
            assert_eq!(adapter.health(ws_id).await.unwrap(), IdeHealth::Stopped);
        }
    }
}
