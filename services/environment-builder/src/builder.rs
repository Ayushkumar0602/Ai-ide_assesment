use std::{collections::HashMap, sync::Mutex, time::Duration};

use async_trait::async_trait;
use platform_types::Sha256Digest;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    manifest::EnvironmentManifest,
    unpacker::{UnpackedRepo, compute_sha256_digest},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxLimits {
    pub cpu_millicores: u32,
    pub memory_bytes: u64,
    pub max_pids: u32,
    pub timeout: Duration,
    pub privileged: bool,
    pub mount_docker_socket: bool,
    pub inject_production_secrets: bool,
    pub package_proxy_only: bool,
}

impl Default for SandboxLimits {
    fn default() -> Self {
        Self {
            cpu_millicores: 2_000,
            memory_bytes: 2 * 1024 * 1024 * 1024,
            max_pids: 256,
            timeout: Duration::from_secs(300),
            privileged: false,
            mount_docker_socket: false,
            inject_production_secrets: false,
            package_proxy_only: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildRequest {
    pub cache_key: Sha256Digest,
    pub manifest: EnvironmentManifest,
    pub limits: SandboxLimits,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxBuildOutcome {
    pub image_digest: Sha256Digest,
    pub sbom_digest: Sha256Digest,
    pub build_logs: Vec<String>,
    pub smoke_tests_passed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildArtifact {
    pub cache_key: Sha256Digest,
    pub cache_hit: bool,
    pub outcome: SandboxBuildOutcome,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum BuildError {
    #[error("unsafe sandbox policy rejected: {0}")]
    UnsafeSandboxConfig(String),
    #[error("recruiter confirmation required before build")]
    ConfirmationRequired,
    #[error("sandbox execution failed: {0}")]
    SandboxFailed(String),
    #[error("smoke test failed")]
    SmokeTestFailed,
}

#[async_trait]
pub trait BuildSandbox: Send + Sync {
    async fn execute_build(
        &self,
        req: &BuildRequest,
        repo: &UnpackedRepo,
    ) -> Result<SandboxBuildOutcome, BuildError>;
}

#[async_trait]
pub trait BuildCache: Send + Sync {
    async fn get(&self, cache_key: &Sha256Digest) -> Option<SandboxBuildOutcome>;
    async fn put(&self, cache_key: &Sha256Digest, outcome: &SandboxBuildOutcome);
}

#[derive(Default)]
pub struct InMemoryBuildCache {
    entries: Mutex<HashMap<Sha256Digest, SandboxBuildOutcome>>,
}

#[async_trait]
impl BuildCache for InMemoryBuildCache {
    async fn get(&self, cache_key: &Sha256Digest) -> Option<SandboxBuildOutcome> {
        self.entries
            .lock()
            .ok()
            .and_then(|g| g.get(cache_key).cloned())
    }

    async fn put(&self, cache_key: &Sha256Digest, outcome: &SandboxBuildOutcome) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.insert(cache_key.clone(), outcome.clone());
        }
    }
}

pub struct EnvironmentBuildPipeline<S: BuildSandbox, C: BuildCache> {
    sandbox: S,
    cache: C,
}

impl<S: BuildSandbox, C: BuildCache> EnvironmentBuildPipeline<S, C> {
    #[must_use]
    pub const fn new(sandbox: S, cache: C) -> Self {
        Self { sandbox, cache }
    }

    /// Computes a deterministic cache key from manifest + repository digest + sorted lockfiles.
    #[must_use]
    pub fn compute_cache_key(manifest: &EnvironmentManifest, repo: &UnpackedRepo) -> Sha256Digest {
        let mut canonical = Vec::new();
        canonical.extend_from_slice(repo.archive_digest.as_str().as_bytes());
        if let Ok(manifest_json) = serde_json::to_vec(manifest) {
            canonical.extend_from_slice(&manifest_json);
        }
        for (path, bytes) in &repo.files {
            if let Some(name) = path.file_name().and_then(|n| n.to_str())
                && (name.contains("lock") || name == "Cargo.toml" || name == "package.json")
            {
                canonical.extend_from_slice(path.to_string_lossy().as_bytes());
                canonical.extend_from_slice(bytes);
            }
        }
        compute_sha256_digest(&canonical)
    }

    pub async fn build(
        &self,
        manifest: &EnvironmentManifest,
        repo: &UnpackedRepo,
        limits: SandboxLimits,
        recruiter_approved: bool,
        requires_confirmation: bool,
    ) -> Result<BuildArtifact, BuildError> {
        if requires_confirmation && !recruiter_approved {
            return Err(BuildError::ConfirmationRequired);
        }
        if limits.privileged || limits.mount_docker_socket || limits.inject_production_secrets {
            return Err(BuildError::UnsafeSandboxConfig(
                "privileged builds, docker socket mounts, and production secrets are forbidden"
                    .to_string(),
            ));
        }
        if !limits.package_proxy_only {
            return Err(BuildError::UnsafeSandboxConfig(
                "unrestricted build egress is forbidden; use approved package proxy".to_string(),
            ));
        }

        let cache_key = Self::compute_cache_key(manifest, repo);
        if let Some(cached) = self.cache.get(&cache_key).await {
            return Ok(BuildArtifact {
                cache_key,
                cache_hit: true,
                outcome: cached,
            });
        }

        let req = BuildRequest {
            cache_key: cache_key.clone(),
            manifest: manifest.clone(),
            limits,
        };
        let outcome =
            tokio::time::timeout(req.limits.timeout, self.sandbox.execute_build(&req, repo))
                .await
                .map_err(|_| BuildError::SandboxFailed("build timeout exceeded".to_string()))??;

        if !outcome.smoke_tests_passed {
            return Err(BuildError::SmokeTestFailed);
        }

        self.cache.put(&cache_key, &outcome).await;
        Ok(BuildArtifact {
            cache_key,
            cache_hit: false,
            outcome,
        })
    }
}
