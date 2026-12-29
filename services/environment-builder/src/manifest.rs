use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ManifestError {
    #[error("invalid manifest field '{field}': {reason}")]
    InvalidField { field: String, reason: String },
    #[error("unsupported runtime '{name}' version '{version}'")]
    UnsupportedRuntime { name: String, version: String },
    #[error("unsafe policy rejected: {0}")]
    PolicyViolation(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvironmentManifest {
    pub api_version: String,
    pub kind: String,
    pub metadata: ManifestMetadata,
    pub source: SourceSpec,
    pub ide: IdeSpec,
    pub runtimes: Vec<RuntimeSpec>,
    #[serde(default)]
    pub services: Vec<ServiceSpec>,
    pub resources: ResourceSpec,
    pub network: NetworkSpec,
    pub persistence: PersistenceSpec,
    pub execution: ExecutionSpec,
    #[serde(default)]
    pub ai_policy: Option<AiPolicySpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManifestMetadata {
    pub name: String,
    pub version: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceSpec {
    pub mode: String,
    pub revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IdeSpec {
    pub provider: String,
    pub extensions_profile: String,
    #[serde(default)]
    pub allow_candidate_extensions: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeSpec {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub base_image_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ServiceSpec {
    #[serde(rename_all = "camelCase")]
    Process {
        name: String,
        command: Vec<String>,
        working_directory: Option<String>,
        internal_port: Option<u16>,
        #[serde(default)]
        preview: bool,
        health_check: Option<HealthCheckSpec>,
        #[serde(default)]
        depends_on: Vec<String>,
    },
    #[serde(rename_all = "camelCase")]
    ManagedDatabase {
        name: String,
        engine: String,
        version: Option<String>,
        #[serde(default)]
        optional: bool,
        isolation_class: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Fixture {
        name: String,
        artifact_digest: String,
        mount_path: String,
        #[serde(default = "default_true")]
        read_only: bool,
    },
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthCheckSpec {
    #[serde(rename = "type")]
    pub check_type: String,
    pub path: Option<String>,
    pub interval_seconds: Option<u32>,
    pub timeout_seconds: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceSpec {
    pub cpu_request: String,
    pub cpu_limit: String,
    pub memory_request: String,
    pub memory_limit: String,
    pub workspace_storage: String,
    pub max_pids: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkSpec {
    pub default_egress: String,
    pub package_proxy: String,
    pub workspace_lateral_traffic: String,
    #[serde(default)]
    pub preview_ports: Vec<u16>,
    #[serde(default)]
    pub allowed_egress_hosts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PersistenceSpec {
    pub workspace_files: String,
    pub checkpoint_interval_seconds: u32,
    pub final_submission_snapshot: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExecutionSpec {
    pub terminal: bool,
    #[serde(default)]
    pub build_commands: Vec<Vec<String>>,
    #[serde(default)]
    pub test_commands: Vec<Vec<String>>,
    pub command_timeout_seconds: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiPolicySpec {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_read_only")]
    pub mode: String,
}

fn default_read_only() -> String {
    "read-only".to_string()
}

pub fn validate_manifest_value(
    value: serde_json::Value,
) -> Result<EnvironmentManifest, ManifestError> {
    let manifest: EnvironmentManifest =
        serde_json::from_value(value).map_err(|e| ManifestError::InvalidField {
            field: "manifest".to_string(),
            reason: e.to_string(),
        })?;

    if manifest.api_version != "platform.example/v1" {
        return Err(ManifestError::InvalidField {
            field: "apiVersion".to_string(),
            reason: "must equal platform.example/v1".to_string(),
        });
    }
    if manifest.kind != "EnvironmentDefinition" {
        return Err(ManifestError::InvalidField {
            field: "kind".to_string(),
            reason: "must equal EnvironmentDefinition".to_string(),
        });
    }
    if manifest.runtimes.is_empty() {
        return Err(ManifestError::InvalidField {
            field: "runtimes".to_string(),
            reason: "must declare at least one runtime".to_string(),
        });
    }
    for rt in &manifest.runtimes {
        if !is_supported_runtime(&rt.name, &rt.version) {
            return Err(ManifestError::UnsupportedRuntime {
                name: rt.name.clone(),
                version: rt.version.clone(),
            });
        }
    }
    if manifest.ide.allow_candidate_extensions {
        return Err(ManifestError::PolicyViolation(
            "allowCandidateExtensions must be false".to_string(),
        ));
    }
    if manifest.network.default_egress != "deny" && manifest.network.default_egress != "allowlisted"
    {
        return Err(ManifestError::InvalidField {
            field: "network.defaultEgress".to_string(),
            reason: "must be deny or allowlisted".to_string(),
        });
    }
    if manifest.network.workspace_lateral_traffic != "deny-all"
        && manifest.network.workspace_lateral_traffic != "deny-except-declared-services"
    {
        return Err(ManifestError::InvalidField {
            field: "network.workspaceLateralTraffic".to_string(),
            reason: "invalid lateral policy".to_string(),
        });
    }
    if let Some(ai) = &manifest.ai_policy
        && ai.mode != "read-only"
        && ai.mode != "disabled"
    {
        return Err(ManifestError::PolicyViolation(
            "aiPolicy.mode must be read-only or disabled".to_string(),
        ));
    }

    for svc in &manifest.services {
        match svc {
            ServiceSpec::Process {
                command,
                working_directory,
                internal_port,
                ..
            } => {
                if command.is_empty() {
                    return Err(ManifestError::InvalidField {
                        field: "services[].command".to_string(),
                        reason: "command cannot be empty".to_string(),
                    });
                }
                if let Some(wd) = working_directory
                    && (!wd.starts_with("/workspace")
                        || Path::new(wd)
                            .components()
                            .any(|c| matches!(c, std::path::Component::ParentDir)))
                {
                    return Err(ManifestError::PolicyViolation(format!(
                        "unsafe workingDirectory: {wd}"
                    )));
                }
                if let Some(port) = internal_port
                    && *port < 1024
                {
                    return Err(ManifestError::PolicyViolation(
                        "privileged ports < 1024 are disallowed".to_string(),
                    ));
                }
            }
            ServiceSpec::ManagedDatabase { engine, .. } => {
                if !matches!(
                    engine.as_str(),
                    "mongodb" | "postgres" | "mysql" | "redis" | "sqlite"
                ) {
                    return Err(ManifestError::InvalidField {
                        field: "services[].engine".to_string(),
                        reason: format!("unsupported database engine: {engine}"),
                    });
                }
            }
            ServiceSpec::Fixture {
                mount_path,
                read_only,
                ..
            } => {
                if !*read_only || !mount_path.starts_with("/workspace/fixtures/") {
                    return Err(ManifestError::PolicyViolation(
                        "fixture must be readOnly and under /workspace/fixtures/".to_string(),
                    ));
                }
            }
        }
    }

    Ok(manifest)
}

#[must_use]
pub fn is_supported_runtime(name: &str, version: &str) -> bool {
    match name {
        "node" => matches!(version, "20" | "22"),
        "python" => matches!(version, "3.11" | "3.12"),
        "java" => matches!(version, "17" | "21"),
        "go" => matches!(version, "1.22" | "1.23"),
        "rust" => matches!(version, "1.82" | "1.100"),
        "cpp" => matches!(version, "13" | "14"),
        _ => false,
    }
}
