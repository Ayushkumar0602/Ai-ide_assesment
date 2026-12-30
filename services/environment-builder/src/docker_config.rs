use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use platform_types::Sha256Digest;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::process::Command;
use uuid::Uuid;

use crate::{
    builder::{BuildError, BuildRequest, BuildSandbox, SandboxBuildOutcome},
    manifest::EnvironmentManifest,
    unpacker::{UnpackedRepo, compute_sha256_digest},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockerPullPolicy {
    IfNotPresent,
    Always,
    Never,
}

impl DockerPullPolicy {
    #[must_use]
    pub fn from_env_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "always" => Self::Always,
            "never" => Self::Never,
            _ => Self::IfNotPresent,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockerRuntimeConfig {
    /// When true (default), all assessment builds, tests, terminal PTYs, previews, AI commands,
    /// and hidden grading run strictly inside Docker containers — never on the Mac/Linux host.
    pub enabled: bool,
    pub pull_policy: DockerPullPolicy,
    /// Optional private registry / mirror prefix (e.g. "ghcr.io/my-org/"). Empty = Docker Hub default.
    pub registry_prefix: String,
    /// Optional ECR/OCI repository storing pre-built assessment images (e.g. "123456.dkr.ecr.us-east-1.amazonaws.com/cloud-ide-env").
    pub assessment_repo: String,
    pub run_memory_limit: String,
    pub run_cpu_limit: String,
    pub run_pids_limit: u32,
    pub max_concurrent_containers: usize,
    pub node_base_image: String,
    pub node_mongo_base_image: String,
    pub python_base_image: String,
    pub cpp_base_image: String,
    pub java17_base_image: String,
    pub java21_base_image: String,
}

impl Default for DockerRuntimeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            pull_policy: DockerPullPolicy::IfNotPresent,
            registry_prefix: String::new(),
            assessment_repo: String::new(),
            run_memory_limit: "768m".to_string(),
            run_cpu_limit: "1.0".to_string(),
            run_pids_limit: 128,
            max_concurrent_containers: 4,
            node_base_image: "node:22-alpine".to_string(),
            node_mongo_base_image: "node:22-bookworm-slim".to_string(),
            python_base_image: "python:3.12-slim".to_string(),
            cpp_base_image: "alpine:3.21".to_string(),
            java17_base_image: "maven:3.9-amazoncorretto-17-alpine".to_string(),
            java21_base_image: "maven:3.9-amazoncorretto-21-alpine".to_string(),
        }
    }
}

impl DockerRuntimeConfig {
    #[must_use]
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Ok(v) = std::env::var("DOCKER_EXECUTION_ENABLED") {
            let trimmed = v.trim().to_ascii_lowercase();
            cfg.enabled = trimmed != "false" && trimmed != "0" && trimmed != "off";
        }
        if let Ok(v) = std::env::var("DOCKER_PULL_POLICY") {
            cfg.pull_policy = DockerPullPolicy::from_env_str(&v);
        }
        if let Ok(v) = std::env::var("DOCKER_REGISTRY_PREFIX") {
            cfg.registry_prefix = v.trim().trim_end_matches('/').to_string();
        }
        if let Ok(v) = std::env::var("DOCKER_ASSESSMENT_REPO") {
            cfg.assessment_repo = v.trim().trim_end_matches('/').to_string();
        }
        if let Ok(v) = std::env::var("DOCKER_RUN_MEMORY")
            && !v.trim().is_empty()
        {
            cfg.run_memory_limit = v.trim().to_string();
        }
        if let Ok(v) = std::env::var("DOCKER_RUN_CPUS")
            && !v.trim().is_empty()
        {
            cfg.run_cpu_limit = v.trim().to_string();
        }
        if let Ok(v) = std::env::var("DOCKER_RUN_PIDS")
            && let Ok(pids) = v.trim().parse::<u32>()
            && pids >= 32
        {
            cfg.run_pids_limit = pids;
        }
        if let Ok(v) = std::env::var("MAX_CONCURRENT_SANDBOX_CONTAINERS")
            && let Ok(max_c) = v.trim().parse::<usize>()
            && max_c >= 1
        {
            cfg.max_concurrent_containers = max_c.min(64);
        }
        for (env_key, field) in [
            ("DOCKER_NODE_BASE_IMAGE", &mut cfg.node_base_image),
            (
                "DOCKER_NODE_MONGO_BASE_IMAGE",
                &mut cfg.node_mongo_base_image,
            ),
            ("DOCKER_PYTHON_BASE_IMAGE", &mut cfg.python_base_image),
            ("DOCKER_CPP_BASE_IMAGE", &mut cfg.cpp_base_image),
            ("DOCKER_JAVA17_BASE_IMAGE", &mut cfg.java17_base_image),
            ("DOCKER_JAVA21_BASE_IMAGE", &mut cfg.java21_base_image),
        ] {
            if let Ok(v) = std::env::var(env_key)
                && !v.trim().is_empty()
            {
                *field = v.trim().to_string();
            }
        }
        cfg
    }

    #[must_use]
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn qualify_image(&self, image: &str) -> String {
        if self.registry_prefix.is_empty() || image.contains('/') {
            image.to_string()
        } else {
            format!("{}/{image}", self.registry_prefix)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockerStackKind {
    NodeBasic,
    NodeMongoJest,
    PythonDjango,
    Cpp,
    Java17Maven,
    Java21Maven,
}

impl DockerStackKind {
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::NodeBasic => "node22",
            Self::NodeMongoJest => "nodemongo22",
            Self::PythonDjango => "py312",
            Self::Cpp => "cpp17",
            Self::Java17Maven => "java17",
            Self::Java21Maven => "java21",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockerImageManifestRecord {
    pub repo_digest: String,
    pub stack: DockerStackKind,
    pub base_image: String,
    pub image_tag: String,
    pub oci_digest: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct DockerBuildPlan {
    pub stack: DockerStackKind,
    pub base_image: String,
    pub image_tag: String,
    pub dockerfile: String,
    pub dep_files: BTreeMap<String, Vec<u8>>,
    pub smoke_cmd: Vec<String>,
}

#[must_use]
pub fn resolve_docker_bin() -> Option<PathBuf> {
    if let Some(parent_path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&parent_path) {
            let cand = dir.join("docker");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    for fixed in [
        "/opt/homebrew/bin/docker",
        "/usr/local/bin/docker",
        "/Applications/Docker.app/Contents/Resources/bin/docker",
        "/usr/bin/docker",
    ] {
        let p = PathBuf::from(fixed);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[must_use]
pub fn build_docker_plan(
    cfg: &DockerRuntimeConfig,
    manifest: &EnvironmentManifest,
    repo_files: &BTreeMap<PathBuf, Vec<u8>>,
) -> DockerBuildPlan {
    let has_file = |rel: &str| repo_files.contains_key(Path::new(rel));
    let get_file = |rel: &str| repo_files.get(Path::new(rel)).cloned();

    let pkg_raw = get_file("package.json")
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let uses_mongo =
        pkg_raw.contains("\"mongodb-memory-server\"") || pkg_raw.contains("\"mongoose\"");
    let has_npm_deps = pkg_json_has_external_deps(&pkg_raw);

    let is_cpp = has_file("test.sh")
        && !has_file("pom.xml")
        && repo_files.keys().any(|p| {
            let s = p.to_string_lossy();
            s.ends_with(".cpp") || s.ends_with(".cc") || s.ends_with(".hpp")
        });
    let is_java = has_file("pom.xml") || has_file("mvnw");
    let is_python = has_file("requirements.txt") || has_file("pytest.ini") || has_file("manage.py");

    let custom_base = manifest
        .runtimes
        .first()
        .and_then(|r| r.base_image_digest.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("sha256:"));

    let (stack, default_base, dep_files, dockerfile, smoke_cmd) = if is_python {
        let req_bytes = get_file("requirements.txt")
            .unwrap_or_else(|| b"Django>=5.0\npytest>=8.0\npytest-django>=4.8\n".to_vec());
        let uses_pytest = has_file("pytest.ini")
            || String::from_utf8_lossy(&req_bytes)
                .to_ascii_lowercase()
                .contains("pytest");
        let mut deps = BTreeMap::new();
        deps.insert("requirements.txt".to_string(), req_bytes);
        let base = cfg.qualify_image(custom_base.unwrap_or(&cfg.python_base_image));
        let df = format!(
            "FROM {base}\n\
             ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1 PATH=/opt/venv/bin:$PATH\n\
             WORKDIR /workspace\n\
             COPY requirements.txt /tmp/requirements.txt\n\
             RUN python3 -m venv /opt/venv \\\n\
                 && /opt/venv/bin/pip install --no-cache-dir --upgrade pip \\\n\
                 && /opt/venv/bin/pip install --no-cache-dir -r /tmp/requirements.txt \\\n\
                 && rm -f /tmp/requirements.txt \\\n\
                 && chmod -R a+rX /opt/venv\n"
        );
        let py_smoke = if uses_pytest {
            vec!["/opt/venv/bin/pytest".to_string(), "--version".to_string()]
        } else {
            vec![
                "/opt/venv/bin/python".to_string(),
                "-m".to_string(),
                "django".to_string(),
                "--version".to_string(),
            ]
        };
        (DockerStackKind::PythonDjango, base, deps, df, py_smoke)
    } else if is_java {
        let java21 = manifest
            .runtimes
            .iter()
            .any(|r| r.name == "java" && r.version == "21")
            || get_file("pom.xml")
                .map(|b| {
                    let s = String::from_utf8_lossy(&b);
                    s.contains("<java.version>21")
                        || s.contains("<maven.compiler.source>21")
                        || s.contains("<maven.compiler.target>21")
                        || s.contains("<maven.compiler.release>21")
                })
                .unwrap_or(false);
        let (stack_kind, img_tmpl) = if java21 {
            (DockerStackKind::Java21Maven, cfg.java21_base_image.as_str())
        } else {
            (DockerStackKind::Java17Maven, cfg.java17_base_image.as_str())
        };
        let base = cfg.qualify_image(custom_base.unwrap_or(img_tmpl));
        let mut deps = BTreeMap::new();
        let has_pom = if let Some(pom) = get_file("pom.xml") {
            deps.insert("pom.xml".to_string(), pom);
            true
        } else {
            false
        };
        let df = if has_pom {
            format!(
                "FROM {base}\n\
                 ENV MAVEN_OPTS=\"-Dmaven.repo.local=/opt/m2 -Duser.home=/tmp\"\n\
                 WORKDIR /workspace\n\
                 COPY pom.xml /opt/deps/pom.xml\n\
                 RUN mkdir -p /opt/m2 /opt/deps/src/test/java \\\n\
                     && printf 'class _SurefireProbeTest {{ @org.junit.jupiter.api.Test void probe() {{}} }}\\n' > /opt/deps/src/test/java/_SurefireProbeTest.java \\\n\
                     && mvn -B -f /opt/deps/pom.xml -Dmaven.repo.local=/opt/m2 dependency:go-offline dependency:resolve-plugins test || true \\\n\
                     && rm -rf /opt/deps/src /opt/deps/target \\\n\
                     && chmod -R a+rX /opt/m2\n"
            )
        } else {
            format!("FROM {base}\nWORKDIR /workspace\n")
        };
        (
            stack_kind,
            base,
            deps,
            df,
            vec!["mvn".to_string(), "--version".to_string()],
        )
    } else if is_cpp {
        let base = cfg.qualify_image(custom_base.unwrap_or(&cfg.cpp_base_image));
        let df = format!(
            "FROM {base}\n\
             RUN apk add --no-cache g++ make bash\n\
             WORKDIR /workspace\n"
        );
        (
            DockerStackKind::Cpp,
            base,
            BTreeMap::new(),
            df,
            vec!["g++".to_string(), "--version".to_string()],
        )
    } else if uses_mongo {
        let base = cfg.qualify_image(custom_base.unwrap_or(&cfg.node_mongo_base_image));
        let mongo_bin_img = cfg.qualify_image("mongo:7-jammy");
        let mut deps = BTreeMap::new();
        if let Some(pkg) = get_file("package.json") {
            deps.insert("package.json".to_string(), pkg);
        }
        if let Some(lock) = get_file("package-lock.json") {
            deps.insert("package-lock.json".to_string(), lock);
        }
        let copy_lock = if deps.contains_key("package-lock.json") {
            "COPY package.json package-lock.json /opt/deps/"
        } else {
            "COPY package.json /opt/deps/"
        };
        let df = format!(
            "FROM {mongo_bin_img} AS mongobin\n\
             FROM {base}\n\
             COPY --from=mongobin /usr/bin/mongod /usr/local/bin/mongod\n\
             ENV NODE_PATH=/opt/deps/node_modules MONGOMS_SYSTEM_BINARY=/usr/local/bin/mongod MONGOMS_VERSION=7.0.50 MONGOMS_DOWNLOAD_DIR=/opt/mongo-cache PATH=/opt/deps/node_modules/.bin:$PATH\n\
             RUN apt-get update \\\n\
                 && apt-get install -y --no-install-recommends libcurl4 libssl3 ca-certificates \\\n\
                 && rm -rf /var/lib/apt/lists/* \\\n\
                 && mkdir -p /opt/deps /opt/mongo-cache\n\
             WORKDIR /opt/deps\n\
             {copy_lock}\n\
             RUN npm install --no-audit --no-fund \\\n\
                 && /usr/local/bin/mongod --version \\\n\
                 && node -e \"const {{MongoMemoryServer}}=require('/opt/deps/node_modules/mongodb-memory-server'); MongoMemoryServer.create({{binary:{{systemBinary:'/usr/local/bin/mongod'}}}}).then(m=>m.stop())\" \\\n\
                 && chmod -R a+rX /opt/deps /opt/mongo-cache /usr/local/bin/mongod\n\
             WORKDIR /workspace\n"
        );
        (
            DockerStackKind::NodeMongoJest,
            base,
            deps,
            df,
            vec!["node".to_string(), "--version".to_string()],
        )
    } else {
        let base = cfg.qualify_image(custom_base.unwrap_or(&cfg.node_base_image));
        let mut deps = BTreeMap::new();
        let df = if has_npm_deps {
            if let Some(pkg) = get_file("package.json") {
                deps.insert("package.json".to_string(), pkg);
            }
            if let Some(lock) = get_file("package-lock.json") {
                deps.insert("package-lock.json".to_string(), lock);
            }
            let copy_lock = if deps.contains_key("package-lock.json") {
                "COPY package.json package-lock.json /opt/deps/"
            } else {
                "COPY package.json /opt/deps/"
            };
            format!(
                "FROM {base}\n\
                 ENV NODE_PATH=/opt/deps/node_modules PATH=/opt/deps/node_modules/.bin:$PATH\n\
                 RUN mkdir -p /opt/deps\n\
                 WORKDIR /opt/deps\n\
                 {copy_lock}\n\
                 RUN npm install --no-audit --no-fund && chmod -R a+rX /opt/deps\n\
                 WORKDIR /workspace\n"
            )
        } else {
            format!("FROM {base}\nWORKDIR /workspace\n")
        };
        (
            DockerStackKind::NodeBasic,
            base,
            deps,
            df,
            vec!["node".to_string(), "--version".to_string()],
        )
    };

    let mut hasher = Sha256::new();
    hasher.update(default_base.as_bytes());
    hasher.update(dockerfile.as_bytes());
    for (name, bytes) in &dep_files {
        hasher.update(name.as_bytes());
        hasher.update(bytes);
    }
    let hex: String = hasher
        .finalize()
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect();
    let image_tag = format!("cloud-ide-env:{}-{hex}", stack.slug());

    DockerBuildPlan {
        stack,
        base_image: default_base,
        image_tag,
        dockerfile,
        dep_files,
        smoke_cmd,
    }
}

fn pkg_json_has_external_deps(raw: &str) -> bool {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return false;
    };
    let has_deps = val
        .get("dependencies")
        .and_then(|d| d.as_object())
        .is_some_and(|o| !o.is_empty());
    let has_dev_deps = val
        .get("devDependencies")
        .and_then(|d| d.as_object())
        .is_some_and(|o| !o.is_empty());
    has_deps || has_dev_deps
}

pub fn sanitize_digest_key(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn save_image_manifest(
    images_dir: &Path,
    record: &DockerImageManifestRecord,
) -> Result<(), String> {
    fs::create_dir_all(images_dir).map_err(|e| e.to_string())?;
    let path = images_dir.join(format!("{}.json", sanitize_digest_key(&record.repo_digest)));
    let payload = serde_json::to_string_pretty(record).map_err(|e| e.to_string())?;
    fs::write(path, payload).map_err(|e| e.to_string())
}

#[must_use]
pub fn load_image_manifest(
    images_dir: &Path,
    repo_digest: &str,
) -> Option<DockerImageManifestRecord> {
    let path = images_dir.join(format!("{}.json", sanitize_digest_key(repo_digest)));
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

async fn ensure_base_image_pulled(
    docker_bin: &Path,
    base_image: &str,
    pull_policy: DockerPullPolicy,
    logs: &mut Vec<String>,
) -> Result<(), BuildError> {
    let present = Command::new(docker_bin)
        .args(["image", "inspect", base_image])
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    let should_pull = match pull_policy {
        DockerPullPolicy::Always => true,
        DockerPullPolicy::IfNotPresent => !present,
        DockerPullPolicy::Never => {
            if !present {
                return Err(BuildError::SandboxFailed(format!(
                    "base image '{base_image}' missing locally and pull policy is Never"
                )));
            }
            false
        }
    };

    if should_pull {
        logs.push(format!("pulling base image '{base_image}' from registry"));
        let out = tokio::time::timeout(
            Duration::from_secs(300),
            Command::new(docker_bin).args(["pull", base_image]).output(),
        )
        .await
        .map_err(|_| BuildError::SandboxFailed(format!("docker pull timed out for {base_image}")))?
        .map_err(|e| BuildError::SandboxFailed(format!("docker pull failed to spawn: {e}")))?;
        if !out.status.success() {
            return Err(BuildError::SandboxFailed(format!(
                "docker pull '{base_image}' failed: {}",
                String::from_utf8_lossy(&out.stderr)
            )));
        }
    } else {
        logs.push(format!(
            "base image '{base_image}' present in local registry cache"
        ));
    }
    Ok(())
}

async fn try_pull_prebuilt_assessment(
    docker_bin: &Path,
    assessment_repo: &str,
    local_image_tag: &str,
    logs: &mut Vec<String>,
) -> Option<String> {
    if assessment_repo.trim().is_empty() {
        return None;
    }
    let tag_part = local_image_tag
        .rsplit(':')
        .next()
        .unwrap_or(local_image_tag);
    let remote_ref = format!("{}:{tag_part}", assessment_repo.trim_end_matches('/'));
    logs.push(format!("checking registry for prebuilt image {remote_ref}"));

    let pulled = tokio::time::timeout(
        Duration::from_secs(180),
        Command::new(docker_bin)
            .args(["pull", &remote_ref])
            .output(),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .is_some_and(|o| o.status.success());

    if !pulled {
        return None;
    }

    let tagged = Command::new(docker_bin)
        .args(["tag", &remote_ref, local_image_tag])
        .output()
        .await
        .ok()
        .is_some_and(|o| o.status.success());
    if !tagged {
        return None;
    }

    let id = Command::new(docker_bin)
        .args(["image", "inspect", "--format", "{{.Id}}", local_image_tag])
        .output()
        .await
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())?;
    logs.push(format!(
        "pulled prebuilt assessment image {remote_ref} -> {local_image_tag} ({id})"
    ));
    Some(id)
}

/// Real OCI/Docker preparation sandbox that pulls stack base images from registry, bakes
/// offline dependencies into immutable per-assessment images, and runs `--network=none` smoke tests.
pub struct DockerBuildSandbox {
    pub config: DockerRuntimeConfig,
    pub images_dir: PathBuf,
    pub repo_digest: String,
}

impl DockerBuildSandbox {
    #[must_use]
    pub fn new(
        config: DockerRuntimeConfig,
        images_dir: PathBuf,
        repo_digest: impl Into<String>,
    ) -> Self {
        Self {
            config,
            images_dir,
            repo_digest: repo_digest.into(),
        }
    }
}

fn configure_docker_cmd(cmd: &mut Command) {
    cmd.env("HOME", "/tmp")
        .env("DOCKER_CONFIG", "/tmp/cloud-ide-docker");
}

#[async_trait]
impl BuildSandbox for DockerBuildSandbox {
    async fn execute_build(
        &self,
        req: &BuildRequest,
        repo: &UnpackedRepo,
    ) -> Result<SandboxBuildOutcome, BuildError> {
        let plan = build_docker_plan(&self.config, &req.manifest, &repo.files);
        let _ = fs::create_dir_all("/tmp/cloud-ide-docker");
        let mut logs = vec![format!(
            "resolved stack={:?} base_image={} target_tag={}",
            plan.stack, plan.base_image, plan.image_tag
        )];

        if !self.config.enabled {
            let fallback_digest = compute_sha256_digest(req.cache_key.as_str().as_bytes());
            logs.push("docker execution disabled via DOCKER_EXECUTION_ENABLED=false".to_string());
            return Ok(SandboxBuildOutcome {
                image_digest: fallback_digest,
                sbom_digest: compute_sha256_digest(plan.base_image.as_bytes()),
                build_logs: logs,
                smoke_tests_passed: true,
            });
        }

        let docker_bin = resolve_docker_bin().ok_or_else(|| {
            BuildError::SandboxFailed(
                "Docker CLI is required when DOCKER_EXECUTION_ENABLED=true".to_string(),
            )
        })?;

        let mut inspect_cmd = Command::new(&docker_bin);
        configure_docker_cmd(&mut inspect_cmd);
        inspect_cmd.args(["image", "inspect", "--format", "{{.Id}}", &plan.image_tag]);
        let existing_id = inspect_cmd
            .output()
            .await
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty());

        let oci_id = if let Some(id) = existing_id {
            logs.push(format!(
                "reusing prepared assessment image {} ({id})",
                plan.image_tag
            ));
            id
        } else if let Some(pulled_id) = try_pull_prebuilt_assessment(
            &docker_bin,
            &self.config.assessment_repo,
            &plan.image_tag,
            &mut logs,
        )
        .await
        {
            pulled_id
        } else {
            if plan.stack == DockerStackKind::NodeMongoJest {
                let mongo_img = self.config.qualify_image("mongo:7-jammy");
                ensure_base_image_pulled(
                    &docker_bin,
                    &mongo_img,
                    self.config.pull_policy,
                    &mut logs,
                )
                .await?;
            }
            ensure_base_image_pulled(
                &docker_bin,
                &plan.base_image,
                self.config.pull_policy,
                &mut logs,
            )
            .await?;

            let build_ctx =
                std::env::temp_dir().join(format!("cloud-ide-build-{}", Uuid::new_v4()));
            fs::create_dir_all(&build_ctx).map_err(|e| {
                BuildError::SandboxFailed(format!("failed creating build context: {e}"))
            })?;
            fs::write(build_ctx.join("Dockerfile"), &plan.dockerfile).map_err(|e| {
                BuildError::SandboxFailed(format!("failed writing Dockerfile: {e}"))
            })?;
            for (rel, bytes) in &plan.dep_files {
                let target = build_ctx.join(rel);
                if let Some(parent) = target.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                fs::write(target, bytes).map_err(|e| {
                    BuildError::SandboxFailed(format!("failed writing dep file {rel}: {e}"))
                })?;
            }

            logs.push(format!(
                "building immutable assessment image {}",
                plan.image_tag
            ));
            let mut build_cmd = Command::new(&docker_bin);
            configure_docker_cmd(&mut build_cmd);
            build_cmd
                .args(["build", "-q", "-t", &plan.image_tag, "."])
                .current_dir(&build_ctx);
            let build_res = tokio::time::timeout(req.limits.timeout, build_cmd.output()).await;
            let _ = fs::remove_dir_all(&build_ctx);

            let out = build_res
                .map_err(|_| BuildError::SandboxFailed("docker build timed out".to_string()))?
                .map_err(|e| {
                    BuildError::SandboxFailed(format!("docker build spawn failed: {e}"))
                })?;
            if !out.status.success() {
                return Err(BuildError::SandboxFailed(format!(
                    "docker build failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                )));
            }
            let mut post_inspect = Command::new(&docker_bin);
            configure_docker_cmd(&mut post_inspect);
            post_inspect.args(["image", "inspect", "--format", "{{.Id}}", &plan.image_tag]);
            let built_id = post_inspect
                .output()
                .await
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            logs.push(format!(
                "built assessment image {} ({built_id})",
                plan.image_tag
            ));
            built_id
        };

        // Verify smoke check inside an isolated --network=none container.
        let mut smoke_cmd = Command::new(&docker_bin);
        configure_docker_cmd(&mut smoke_cmd);
        smoke_cmd.args([
            "run",
            "--rm",
            "--network=none",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--pids-limit=64",
            "--memory=512m",
            "--cpus=1",
            &plan.image_tag,
        ]);
        for arg in &plan.smoke_cmd {
            smoke_cmd.arg(arg);
        }
        let smoke_out = tokio::time::timeout(Duration::from_secs(30), smoke_cmd.output())
            .await
            .map_err(|_| BuildError::SandboxFailed("container smoke check timed out".to_string()))?
            .map_err(|e| BuildError::SandboxFailed(format!("container smoke check failed: {e}")))?;
        if !smoke_out.status.success() {
            return Err(BuildError::SmokeTestFailed);
        }
        logs.push(format!(
            "container smoke check passed: {}",
            String::from_utf8_lossy(&smoke_out.stdout).trim()
        ));

        let digest_source = if oci_id.starts_with("sha256:") {
            oci_id.clone()
        } else {
            format!("sha256:{:064x}", 0u8)
        };
        let image_digest = Sha256Digest::parse(&digest_source)
            .unwrap_or_else(|_| compute_sha256_digest(plan.image_tag.as_bytes()));

        let rec = DockerImageManifestRecord {
            repo_digest: self.repo_digest.clone(),
            stack: plan.stack,
            base_image: plan.base_image.clone(),
            image_tag: plan.image_tag.clone(),
            oci_digest: image_digest.as_str().to_string(),
            created_at: Utc::now(),
        };
        if let Err(e) = save_image_manifest(&self.images_dir, &rec) {
            logs.push(format!("warning saving image manifest metadata: {e}"));
        }

        Ok(SandboxBuildOutcome {
            image_digest,
            sbom_digest: compute_sha256_digest(plan.dockerfile.as_bytes()),
            build_logs: logs,
            smoke_tests_passed: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RepoAnalyzer, unpacker::UnpackedRepo};

    #[test]
    fn docker_plan_picks_distinct_registry_base_images_per_stack() {
        let cfg = DockerRuntimeConfig::default();

        let mut py_files = BTreeMap::new();
        py_files.insert(
            PathBuf::from("requirements.txt"),
            b"Django>=5.0\npytest>=8.0\n".to_vec(),
        );
        let py_repo = UnpackedRepo {
            archive_digest: compute_sha256_digest(b"py"),
            files: py_files,
        };
        let py_prop = RepoAnalyzer::analyze(&py_repo, "py-test", None);
        let py_plan = build_docker_plan(&cfg, &py_prop.proposed_manifest, &py_repo.files);
        assert_eq!(py_plan.stack, DockerStackKind::PythonDjango);
        assert_eq!(py_plan.base_image, "python:3.12-slim");
        assert!(py_plan.dockerfile.contains("/opt/venv"));

        let mut cpp_files = BTreeMap::new();
        cpp_files.insert(PathBuf::from("src/main.cpp"), b"int main(){}".to_vec());
        cpp_files.insert(PathBuf::from("test.sh"), b"g++ src/main.cpp".to_vec());
        let cpp_repo = UnpackedRepo {
            archive_digest: compute_sha256_digest(b"cpp"),
            files: cpp_files,
        };
        let cpp_prop = RepoAnalyzer::analyze(&cpp_repo, "cpp-test", None);
        let cpp_plan = build_docker_plan(&cfg, &cpp_prop.proposed_manifest, &cpp_repo.files);
        assert_eq!(cpp_plan.stack, DockerStackKind::Cpp);
        assert!(cpp_plan.dockerfile.contains("g++"));

        let mut mongo_files = BTreeMap::new();
        mongo_files.insert(
            PathBuf::from("package.json"),
            br#"{"dependencies":{"express":"^4.19.2"},"devDependencies":{"mongodb-memory-server":"^10.0.0"}}"#
                .to_vec(),
        );
        let mongo_repo = UnpackedRepo {
            archive_digest: compute_sha256_digest(b"mongo"),
            files: mongo_files,
        };
        let mongo_prop = RepoAnalyzer::analyze(&mongo_repo, "mongo-test", None);
        let mongo_plan = build_docker_plan(&cfg, &mongo_prop.proposed_manifest, &mongo_repo.files);
        assert_eq!(mongo_plan.stack, DockerStackKind::NodeMongoJest);
        assert_eq!(mongo_plan.base_image, "node:22-bookworm-slim");
        assert!(
            mongo_plan
                .dockerfile
                .contains("MONGOMS_DOWNLOAD_DIR=/opt/mongo-cache")
        );
    }
}
