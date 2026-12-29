#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod analyzer;
pub mod builder;
pub mod docker_config;
pub mod manifest;
pub mod unpacker;

pub use analyzer::{AnalysisProposal, DetectedLanguage, RepoAnalyzer};
pub use builder::{
    BuildArtifact, BuildCache, BuildRequest, BuildSandbox, EnvironmentBuildPipeline,
    InMemoryBuildCache, SandboxBuildOutcome, SandboxLimits,
};
pub use docker_config::{
    DockerBuildPlan, DockerBuildSandbox, DockerImageManifestRecord, DockerPullPolicy,
    DockerRuntimeConfig, DockerStackKind, build_docker_plan, load_image_manifest,
    resolve_docker_bin, sanitize_digest_key, save_image_manifest,
};
pub use manifest::{EnvironmentManifest, RuntimeSpec, ServiceSpec, validate_manifest_value};
pub use unpacker::{ArchiveLimits, SafeUnpacker, UnpackError, UnpackedFile, UnpackedRepo};
