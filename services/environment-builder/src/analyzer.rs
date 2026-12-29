use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    manifest::{
        EnvironmentManifest, ExecutionSpec, IdeSpec, ManifestMetadata, NetworkSpec,
        PersistenceSpec, ResourceSpec, RuntimeSpec, ServiceSpec, SourceSpec, is_supported_runtime,
    },
    unpacker::UnpackedRepo,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectedLanguage {
    NodeJs,
    Python,
    Java,
    Go,
    Rust,
    Cpp,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecruiterQuestion {
    pub code: String,
    pub prompt: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisProposal {
    pub detected_languages: Vec<DetectedLanguage>,
    pub lockfiles: Vec<String>,
    pub lockfile_mismatch: bool,
    pub confidence_score: f32,
    pub requires_recruiter_confirmation: bool,
    pub warnings: Vec<String>,
    pub questions: Vec<RecruiterQuestion>,
    pub proposed_manifest: EnvironmentManifest,
}

pub struct RepoAnalyzer;

impl RepoAnalyzer {
    /// Inspects safely unpacked repository files and produces a confidence-scored
    /// proposal. Never treats README commands or raw Docker Compose directives as trusted.
    #[must_use]
    pub fn analyze(
        repo: &UnpackedRepo,
        name: impl Into<String>,
        hint_runtime: Option<&str>,
    ) -> AnalysisProposal {
        let mut languages = Vec::new();
        let mut lockfiles = Vec::new();
        let mut warnings = Vec::new();
        let mut questions = Vec::new();
        let mut services = Vec::new();
        let mut runtimes = Vec::new();
        let mut test_commands = Vec::new();
        let mut preview_ports = Vec::new();
        let mut lockfile_mismatch = false;
        let mut confidence: f32 = 0.95;

        let has_file = |rel: &str| repo.files.contains_key(Path::new(rel));

        // 1. Detect Node.js project (root or backend/frontend subdirs)
        let root_pkg = repo.files.get(Path::new("package.json"));
        let backend_pkg = repo.files.get(Path::new("backend/package.json"));
        let frontend_pkg = repo.files.get(Path::new("frontend/package.json"));

        if root_pkg.is_some() || backend_pkg.is_some() || frontend_pkg.is_some() {
            languages.push(DetectedLanguage::NodeJs);
            runtimes.push(RuntimeSpec {
                name: "node".to_string(),
                version: "22".to_string(),
                base_image_digest: None,
            });

            for lf in [
                "package-lock.json",
                "pnpm-lock.yaml",
                "yarn.lock",
                "backend/package-lock.json",
                "frontend/package-lock.json",
            ] {
                if has_file(lf) {
                    lockfiles.push(lf.to_string());
                }
            }
            if lockfiles.is_empty() {
                lockfile_mismatch = true;
                confidence -= 0.25;
                warnings.push("Node.js package.json found without lockfile".to_string());
                questions.push(RecruiterQuestion {
                    code: "MISSING_LOCKFILE".to_string(),
                    prompt: "No lockfile detected; confirm reproducible dependency installation."
                        .to_string(),
                });
            }

            if let Some(bytes) = backend_pkg
                && let Ok(val) = serde_json::from_slice::<serde_json::Value>(bytes)
            {
                if val["scripts"]["dev"].is_string() {
                    services.push(ServiceSpec::Process {
                        name: "backend".to_string(),
                        command: vec!["npm".to_string(), "run".to_string(), "dev".to_string()],
                        working_directory: Some("/workspace/backend".to_string()),
                        internal_port: Some(3000),
                        preview: false,
                        health_check: None,
                        depends_on: Vec::new(),
                    });
                }
                if val["scripts"]["test"].is_string() {
                    test_commands.push(vec!["npm".to_string(), "test".to_string()]);
                }
            }

            if let Some(bytes) = frontend_pkg
                && let Ok(val) = serde_json::from_slice::<serde_json::Value>(bytes)
                && val["scripts"]["dev"].is_string()
            {
                services.push(ServiceSpec::Process {
                    name: "frontend".to_string(),
                    command: vec![
                        "npm".to_string(),
                        "run".to_string(),
                        "dev".to_string(),
                        "--".to_string(),
                        "--host".to_string(),
                        "0.0.0.0".to_string(),
                    ],
                    working_directory: Some("/workspace/frontend".to_string()),
                    internal_port: Some(5173),
                    preview: true,
                    health_check: None,
                    depends_on: Vec::new(),
                });
                preview_ports.push(5173);
            }

            if let Some(bytes) = root_pkg
                && let Ok(val) = serde_json::from_slice::<serde_json::Value>(bytes)
            {
                // Detect lockfile mismatch if packageManager specifies pnpm but package-lock.json exists
                if let Some(pm) = val["packageManager"].as_str()
                    && pm.starts_with("pnpm")
                    && has_file("package-lock.json")
                    && !has_file("pnpm-lock.yaml")
                {
                    lockfile_mismatch = true;
                    confidence -= 0.30;
                    warnings.push(
                        "packageManager declares pnpm but only package-lock.json is present"
                            .to_string(),
                    );
                }
                if val["scripts"]["test"].is_string() && test_commands.is_empty() {
                    test_commands.push(vec!["npm".to_string(), "test".to_string()]);
                }
            }
        }

        // 2. Python / Django detection
        if has_file("pyproject.toml") || has_file("requirements.txt") {
            languages.push(DetectedLanguage::Python);
            runtimes.push(RuntimeSpec {
                name: "python".to_string(),
                version: "3.12".to_string(),
                base_image_digest: None,
            });
            if has_file("poetry.lock") || has_file("uv.lock") || has_file("requirements.txt") {
                lockfiles.push("python-deps".to_string());
            }
            if test_commands.is_empty() {
                test_commands.push(vec!["pytest".to_string()]);
            }
        }

        // 3. Java / Spring Boot detection
        if has_file("pom.xml") || has_file("mvnw") {
            languages.push(DetectedLanguage::Java);
            runtimes.push(RuntimeSpec {
                name: "java".to_string(),
                version: "17".to_string(),
                base_image_digest: None,
            });
            if has_file("pom.xml") {
                lockfiles.push("pom.xml".to_string());
            }
            if test_commands.is_empty() {
                test_commands.push(vec![
                    "sh".to_string(),
                    "mvnw".to_string(),
                    "test".to_string(),
                ]);
            }
        }

        // 4. C++ project detection
        let has_cpp_sources = repo.files.keys().any(|p| {
            let s = p.to_string_lossy();
            s.ends_with(".cpp") || s.ends_with(".cc") || s.ends_with(".hpp")
        });
        if has_cpp_sources || has_file("test.sh") || has_file("CMakeLists.txt") {
            languages.push(DetectedLanguage::Cpp);
            runtimes.push(RuntimeSpec {
                name: "cpp".to_string(),
                version: "14".to_string(),
                base_image_digest: None,
            });
            if has_file("test.sh") {
                lockfiles.push("test.sh".to_string());
                if test_commands.is_empty() {
                    test_commands.push(vec!["sh".to_string(), "test.sh".to_string()]);
                }
            }
        }

        // 3. Explicit hint check for unsupported runtimes
        if let Some(rt_hint) = hint_runtime {
            let parts: Vec<&str> = rt_hint.split(':').collect();
            let (rt_name, rt_ver) = match parts.as_slice() {
                [n, v] => (*n, *v),
                [n] => (*n, ""),
                _ => (rt_hint, ""),
            };
            if !is_supported_runtime(rt_name, rt_ver) {
                confidence = (confidence - 0.50).max(0.1);
                warnings.push(format!("unsupported runtime requested: {rt_hint}"));
                questions.push(RecruiterQuestion {
                    code: "UNSUPPORTED_RUNTIME".to_string(),
                    prompt: format!(
                        "Runtime '{rt_hint}' is not in the supported catalog; select a supported runtime."
                    ),
                });
            }
        }

        // 4. Inspect docker-compose.yml ONLY for allowlisted hints; reject dangerous directives.
        for compose_file in ["docker-compose.yml", "docker-compose.yaml", "compose.yaml"] {
            if let Some(bytes) = repo.files.get(Path::new(compose_file)) {
                let text = String::from_utf8_lossy(bytes);
                for forbidden in [
                    "privileged: true",
                    "network_mode: host",
                    "/var/run/docker.sock",
                    "cap_add",
                ] {
                    if text.contains(forbidden) {
                        confidence = (confidence - 0.40).max(0.1);
                        warnings.push(format!(
                            "untrusted Compose directive '{forbidden}' ignored in {compose_file}"
                        ));
                        questions.push(RecruiterQuestion {
                            code: "UNTRUSTED_COMPOSE_DIRECTIVE".to_string(),
                            prompt: format!(
                                "{compose_file} contains disallowed directive '{forbidden}' which will not be executed."
                            ),
                        });
                    }
                }
                if text.contains("mongo") {
                    services.push(ServiceSpec::ManagedDatabase {
                        name: "database".to_string(),
                        engine: "mongodb".to_string(),
                        version: Some("7".to_string()),
                        optional: true,
                        isolation_class: Some("shared-shard".to_string()),
                    });
                } else if text.contains("postgres") {
                    services.push(ServiceSpec::ManagedDatabase {
                        name: "database".to_string(),
                        engine: "postgres".to_string(),
                        version: Some("16".to_string()),
                        optional: true,
                        isolation_class: Some("shared-shard".to_string()),
                    });
                }
            }
        }

        if languages.is_empty() {
            languages.push(DetectedLanguage::Unknown);
            confidence = 0.20;
            warnings.push("could not confidently detect project runtime".to_string());
            questions.push(RecruiterQuestion {
                code: "UNKNOWN_RUNTIME".to_string(),
                prompt: "Select a supported runtime and startup/test commands manually."
                    .to_string(),
            });
        }

        let requires_recruiter_confirmation =
            confidence < 0.85 || !questions.is_empty() || lockfile_mismatch;

        let proposed_manifest = EnvironmentManifest {
            api_version: "platform.example/v1".to_string(),
            kind: "EnvironmentDefinition".to_string(),
            metadata: ManifestMetadata {
                name: name.into(),
                version: 1,
            },
            source: SourceSpec {
                mode: "repository".to_string(),
                revision: repo.archive_digest.to_string(),
            },
            ide: IdeSpec {
                provider: "vscode-web".to_string(),
                extensions_profile: "node-web-safe".to_string(),
                allow_candidate_extensions: false,
            },
            runtimes,
            services,
            resources: ResourceSpec {
                cpu_request: "250m".to_string(),
                cpu_limit: "2".to_string(),
                memory_request: "512Mi".to_string(),
                memory_limit: "3Gi".to_string(),
                workspace_storage: "5Gi".to_string(),
                max_pids: Some(512),
            },
            network: NetworkSpec {
                default_egress: "deny".to_string(),
                package_proxy: "enabled".to_string(),
                workspace_lateral_traffic: "deny-except-declared-services".to_string(),
                preview_ports,
                allowed_egress_hosts: Vec::new(),
            },
            persistence: PersistenceSpec {
                workspace_files: "durable".to_string(),
                checkpoint_interval_seconds: 30,
                final_submission_snapshot: "required".to_string(),
            },
            execution: ExecutionSpec {
                terminal: true,
                build_commands: Vec::new(),
                test_commands,
                command_timeout_seconds: Some(300),
            },
            ai_policy: None,
        };

        AnalysisProposal {
            detected_languages: languages,
            lockfiles,
            lockfile_mismatch,
            confidence_score: confidence.clamp(0.0, 1.0),
            requires_recruiter_confirmation,
            warnings,
            questions,
            proposed_manifest,
        }
    }
}
