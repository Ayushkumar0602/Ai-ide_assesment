use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use ai_gateway::{
    AiAssistRequest, AiBehaviorProfile, AiConversationTurn, AiGatewayService, AiPolicyMode,
    AiStreamEvent, AssessmentAiPolicy, ContextSnippet, LlmProvider, OpenAiCompatibleLlm,
    SanitizedPrompt, WorkspaceToolExecutor, add_gemini_key, list_gemini_keys_masked,
    remove_gemini_key_by_id,
};
use async_trait::async_trait;
use base64::Engine;
use chrono::{Duration as ChronoDuration, Utc};
use control_plane_api_http::{
    AiAgentStepDto, AiKeyStatusDto, AiProposedEditDto, AiQuestionRequest, AiQuestionResponse,
    AiRuntimeConfig, AiStreamChunkDto, AnalyzeRepoRequest, InteractiveRuntimePort, TestRunOutput,
    WorkspaceFileContent, WorkspaceFileEntry, WorkspacePtySession, WorkspaceRuntimeInfo,
    WorkspaceSearchMatch, WorkspaceTestCaseView, WorkspaceTestCasesResponse,
    WriteWorkspaceFileRequest,
};
use control_plane_application::ApplicationError;
use control_plane_domain::{AssessmentVersion, DomainError, WorkspaceMetadata};
use environment_builder::{
    ArchiveLimits, BuildRequest, BuildSandbox, DockerBuildSandbox, DockerRuntimeConfig,
    EnvironmentBuildPipeline, InMemoryBuildCache, RepoAnalyzer, SafeUnpacker, SandboxBuildOutcome,
    SandboxLimits, UnpackedRepo, build_docker_plan, builder::BuildError, load_image_manifest,
    resolve_docker_bin, unpacker::compute_sha256_digest, validate_manifest_value,
};
use grading_worker::{
    EvaluationRun, EvaluationState, HiddenGraderSandbox, SubmissionAndGradingService,
    SubmissionRecord,
};
use platform_security::{AuthContext, is_prod_runtime, normalize_workspace_relative_path};
use platform_types::{IdempotencyKey, RuntimeId, Sha256Digest, WorkspaceId};
use tokio::{
    process::{Child, Command},
    sync::Semaphore,
};
use tracing::{info, warn};
use uuid::Uuid;
use workspace_agent::{
    FileSyncError, FileSyncOperation, ProcessLimits, PtyShellTarget, WorkspaceAgent,
    file_sync::sha256_digest,
};

use crate::sample_repos::{build_template_package, clone_github_repo_to_package};

/// Lightweight host fallback sandbox strictly used only when `DOCKER_EXECUTION_ENABLED=false`.
struct LocalBuildSandbox;

#[async_trait]
impl BuildSandbox for LocalBuildSandbox {
    async fn execute_build(
        &self,
        req: &BuildRequest,
        repo: &UnpackedRepo,
    ) -> Result<SandboxBuildOutcome, BuildError> {
        let out = Command::new("node")
            .arg("--version")
            .env_clear()
            .env("PATH", safe_node_path())
            .output()
            .await
            .map_err(|e| BuildError::SandboxFailed(format!("node runtime check failed: {e}")))?;
        if !out.status.success() {
            return Err(BuildError::SandboxFailed(
                "node runtime check returned non-zero status".to_string(),
            ));
        }
        let node_ver = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok(SandboxBuildOutcome {
            image_digest: compute_sha256_digest(req.cache_key.as_str().as_bytes()),
            sbom_digest: compute_sha256_digest(format!("thin-monaco-{node_ver}").as_bytes()),
            build_logs: vec![
                format!("verified lightweight on-demand Node runtime ({node_ver})"),
                format!(
                    "indexed {} workspace files for CoW cloning",
                    repo.files.len()
                ),
                "configured thin browser Monaco shell (0 MB idle container overhead)".to_string(),
            ],
            smoke_tests_passed: true,
        })
    }
}

fn extract_context_snippet_content<'a>(user_prompt: &'a str, path: &str) -> Option<&'a str> {
    let marker = format!("<UNTRUSTED_REPOSITORY_DATA path=\"{path}\">\n");
    let start = user_prompt.find(&marker)? + marker.len();
    let end = user_prompt[start..].find("\n</UNTRUSTED_REPOSITORY_DATA>")? + start;
    Some(&user_prompt[start..end])
}

/// Configurable assessment LLM engine: delegates to `OpenAiCompatibleLlm` when `LLM_API_KEY`
/// is set, and falls back to workspace-aware read-only / surgical patch generation in offline dev.
struct AssessmentLlmEngine {
    upstream: Option<OpenAiCompatibleLlm>,
}

impl AssessmentLlmEngine {
    fn from_env() -> Self {
        Self {
            upstream: OpenAiCompatibleLlm::from_env(),
        }
    }
}

#[async_trait]
impl LlmProvider for AssessmentLlmEngine {
    async fn complete(
        &self,
        prompt: &SanitizedPrompt,
    ) -> Result<(String, String, u32, u32), String> {
        if let Some(upstream) = &self.upstream {
            return upstream.complete(prompt).await;
        }

        let write_enabled = !prompt.available_tools.is_empty();
        let mut sections = Vec::new();
        let mut edits = Vec::new();
        let lower_q = prompt.user_prompt.to_ascii_lowercase();

        if write_enabled {
            sections.push(
                "I inspected your unlocked workspace files in **AI Agent (Write-Code) mode** and prepared direct code updates (locked tests, schemas, and hidden files remain off-limits)."
                    .to_string(),
            );
        } else {
            sections.push(
                "I inspected your authorized workspace files in **read-only helpful mode** (I cannot edit files directly; review and apply the fixes below)."
                    .to_string(),
            );
        }

        let is_shopsphere = prompt.user_prompt.contains("ShopSphere")
            || prompt.user_prompt.contains("hasUserPurchasedProduct")
            || prompt.user_prompt.contains("createOrder");

        if is_shopsphere {
            if lower_q.contains("review")
                || lower_q.contains("rate")
                || lower_q.contains("405")
                || lower_q.contains("purchase")
                || lower_q.contains("bug")
                || lower_q.contains("fix")
                || lower_q.contains("all")
            {
                sections.push(
                    "### 1. Verified-Purchaser Validation (`src/server.js`)\n\
                     - **Root Cause:** `POST /api/products/:id/reviews` accepts ratings from non-purchasers and skips integer `1..5` rating bounds.\n\
                     - **Fix:** Reject non-purchasers with HTTP `405` `{ message: 'You are not allowed to rate this product without purchasing it' }` and validate integer rating `1..5`."
                        .to_string(),
                );
            }

            if lower_q.contains("health")
                || lower_q.contains("star")
                || lower_q.contains("frontend")
                || lower_q.contains("bug")
                || lower_q.contains("fix")
            {
                sections.push(
                    "### 2. Health Check (`src/server.js`) & 5-Star Widget (`public/app.js`)\n\
                     - Update `GET /api/health` in `src/server.js` to return `200` with `{ status: 'ok', database: 'connected' }`.\n\
                     - Update `renderStars()` in `public/app.js` from `const maxStars = 3;` to `const maxStars = 5;`."
                        .to_string(),
                );
            }

            if lower_q.contains("db")
                || lower_q.contains("order")
                || lower_q.contains("coupon")
                || lower_q.contains("stock")
                || lower_q.contains("filter")
                || lower_q.contains("price")
                || lower_q.contains("bug")
                || lower_q.contains("fix")
            {
                sections.push(
                    "### 3. Catalog Filtering & Atomic Order Transaction (`src/db.js`)\n\
                     - In `listProducts`: filter `p.stock > 0` when `filters.inStock` is true, and compare `p.price_cents > Number(filters.maxPrice) * 100`.\n\
                     - In `createOrder`: reject `product.stock < qty` with `err.status = 409`, compute percentage coupon `Math.round((subtotalCents * coupon.percent_off) / 100)`, and reject missing/inactive coupons with `err.status = 400`."
                        .to_string(),
                );

                if write_enabled
                    && let Some(db_src) =
                        extract_context_snippet_content(&prompt.user_prompt, "src/db.js")
                {
                    let mut patched = db_src.to_string();
                    patched = patched.replace(
                        "// BUG 1: Ignores inStock=true filter and compares maxPrice against cents instead of dollars (maxPrice * 100)\n    if (filters.maxPrice !== undefined && filters.maxPrice !== null && filters.maxPrice !== '') {\n      if (p.price_cents > Number(filters.maxPrice)) {\n        return false;\n      }\n    }",
                        "if (filters.inStock === true || filters.inStock === 'true') {\n      if (p.stock <= 0) return false;\n    }\n    if (filters.maxPrice !== undefined && filters.maxPrice !== null && filters.maxPrice !== '') {\n      if (p.price_cents > Number(filters.maxPrice) * 100) {\n        return false;\n      }\n    }",
                    );
                    patched = patched.replace(
                        "// BUG 2: Missing stock sufficiency check (allows negative stock on over-ordering)",
                        "if (product.stock < qty) {\n      const err = new Error(`Insufficient stock for ${product.name}`);\n      err.status = 409;\n      throw err;\n    }",
                    );
                    patched = patched.replace(
                        "    const coupon = db.prepare('SELECT * FROM coupons WHERE code = ?').get(String(couponCode).trim().toUpperCase());\n    if (coupon && coupon.active === 1) {\n      // BUG 3: Deducts fixed 2000 cents instead of percentage (Math.round(subtotalCents * coupon.percent_off / 100))\n      discountCents = 2000;\n    }\n    // BUG 3b: Silently accepts unknown or inactive coupons instead of throwing 400",
                        "    const coupon = db.prepare('SELECT * FROM coupons WHERE code = ?').get(String(couponCode).trim().toUpperCase());\n    if (!coupon || coupon.active !== 1) {\n      const err = new Error('Invalid or inactive coupon code');\n      err.status = 400;\n      throw err;\n    }\n    discountCents = Math.round((subtotalCents * coupon.percent_off) / 100);",
                    );
                    if patched != db_src {
                        edits.push(("src/db.js", patched));
                    }
                }
            }

            if write_enabled
                && (lower_q.contains("star")
                    || lower_q.contains("frontend")
                    || lower_q.contains("bug")
                    || lower_q.contains("fix"))
                && let Some(app_src) =
                    extract_context_snippet_content(&prompt.user_prompt, "public/app.js")
                && app_src.contains("const maxStars = 3;")
            {
                let patched = app_src.replace("const maxStars = 3;", "const maxStars = 5;");
                edits.push(("public/app.js", patched));
            }
        } else {
            let has_broken_health = prompt.user_prompt.contains("status: 'broken'")
                || prompt.user_prompt.contains("status: \"broken\"")
                || prompt.user_prompt.contains("503");
            let has_todo_bug = prompt.user_prompt.contains("BUG 2")
                || prompt.user_prompt.contains("!parsed.title");

            if has_broken_health {
                sections.push(
                    "### 1. Health Endpoint Bug (`server.js`)\n\
                     - Update `GET /health` to return HTTP `200` with `{ status: 'ok' }`."
                        .to_string(),
                );
            }
            if has_todo_bug {
                sections.push(
                    "### 2. Input Validation (`server.js`)\n\
                     - Reject missing/blank `title` with HTTP `400` before appending to `todos`."
                        .to_string(),
                );
            }
            if write_enabled
                && (has_broken_health || has_todo_bug)
                && let Some(srv_src) =
                    extract_context_snippet_content(&prompt.user_prompt, "server.js")
            {
                let mut patched = srv_src.replace(
                    "res.writeHead(503, { 'Content-Type': 'application/json' });\n      res.end(JSON.stringify({ status: 'broken' }));",
                    "res.writeHead(200, { 'Content-Type': 'application/json' });\n      res.end(JSON.stringify({ status: 'ok' }));",
                );
                patched = patched.replace(
                    "// BUG 2: Missing validation for blank/missing title (should return 400)\n      const item = { id: todos.length + 1, title: parsed.title, done: false };",
                    "if (typeof parsed.title !== 'string' || !parsed.title.trim()) {\n        res.writeHead(400, { 'Content-Type': 'application/json' });\n        res.end(JSON.stringify({ error: 'title is required' }));\n        return;\n      }\n      const item = { id: todos.length + 1, title: parsed.title.trim(), done: false };",
                );
                if patched != srv_src {
                    edits.push(("server.js", patched));
                }
            }
        }

        if sections.len() == 1 {
            sections.push(
                "### Diagnostic Summary\n\
                 - Inspect the active files, attach `@src/db.js` or `@src/server.js` context pills above, and click **Run Tests** or open **Terminal** on demand (`npm test`)."
                    .to_string(),
            );
        }

        for (path, content) in edits {
            sections.push(format!(
                "<EDIT_FILE path=\"{path}\">\n{content}\n</EDIT_FILE>"
            ));
        }

        let answer = sections.join("\n\n");
        let prompt_tokens = u32::try_from((prompt.user_prompt.len() / 4).max(40)).unwrap_or(400);
        let completion_tokens = u32::try_from((answer.len() / 4).max(32)).unwrap_or(200);
        let model_tag = if write_enabled {
            "write-code-agent-v2"
        } else {
            "readonly-helpful-agent-v2"
        };
        Ok((
            model_tag.to_string(),
            answer,
            prompt_tokens,
            completion_tokens,
        ))
    }
}

struct RuntimeWorkspaceTools {
    entry: Arc<WorkspaceEntry>,
    data_root: PathBuf,
    docker_cfg: DockerRuntimeConfig,
}

#[async_trait]
impl WorkspaceToolExecutor for RuntimeWorkspaceTools {
    async fn list_files(&self) -> Vec<String> {
        list_relative_files(&self.entry.ws_dir)
    }

    async fn list_files_with_meta(&self) -> Vec<String> {
        list_relative_files(&self.entry.ws_dir)
            .into_iter()
            .take(120)
            .map(|rel| {
                let path = self.entry.ws_dir.join(&rel);
                let lines = fs::read_to_string(path)
                    .map(|s| s.lines().count())
                    .unwrap_or(0);
                let lock = if is_locked_workspace_file(&rel) {
                    " [locked]"
                } else {
                    ""
                };
                format!("{rel} ({lines}L{lock})")
            })
            .collect()
    }

    async fn read_file(&self, relative_path: &str) -> Result<String, String> {
        let (clean, full) = resolve_safe_workspace_path(&self.entry.ws_dir, relative_path)?;
        let _ = self.entry.agent.files.sync_from_disk();
        match self.entry.agent.files.read(&clean) {
            Ok(read) => Ok(String::from_utf8_lossy(&read.bytes).into_owned()),
            Err(_) => fs::read_to_string(full).map_err(|e| format!("failed reading {clean}: {e}")),
        }
    }

    async fn search_code(&self, query: &str) -> Result<Vec<String>, String> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let mut hits = Vec::new();
        for rel in list_relative_files(&self.entry.ws_dir) {
            if ai_gateway::is_hidden_or_restricted_path(&rel) || rel == "AI_ASSISTANT_RULES.md" {
                continue;
            }
            if let Ok((_, full)) = resolve_safe_workspace_path(&self.entry.ws_dir, &rel)
                && let Ok(text) = fs::read_to_string(full)
            {
                for (idx, line) in text.lines().enumerate() {
                    if line.to_ascii_lowercase().contains(&q) {
                        let snippet: String = line.trim().chars().take(150).collect();
                        hits.push(format!("{}:{}: {}", rel, idx + 1, snippet));
                        if hits.len() >= 30 {
                            return Ok(hits);
                        }
                    }
                }
            }
        }
        Ok(hits)
    }

    async fn run_public_tests(&self) -> Result<(i32, String), String> {
        let _ = overlay_pristine_locked_for_ws(&self.data_root, &self.entry.ws_dir);
        let image_tag = ensure_workspace_image_tag(
            &self.data_root,
            &self.entry.ws_dir,
            &self.docker_cfg,
            Some(&self.entry.image_tag),
        )
        .await?;
        let (code, stdout, stderr) = run_workspace_test_command(
            &self.entry.ws_dir,
            &self.data_root,
            &self.docker_cfg,
            Some(&image_tag),
            120,
        )
        .await?;
        let combined = format!("{stdout}\n{stderr}");
        let mut test_result = TestRunOutput {
            exit_code: code,
            stdout,
            stderr,
            cases: Vec::new(),
            hidden_test_count: self.entry.hidden_test_count,
        };
        test_result.cases = parse_public_test_cases(&self.entry.ws_dir, Some(&test_result));
        if let Ok(mut guard) = self.entry.last_test_run.lock() {
            *guard = Some(test_result);
        }
        Ok((code, combined))
    }

    async fn run_command(&self, command: &str) -> Result<(i32, String), String> {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return Err("command must not be empty".to_string());
        }
        if !self.docker_cfg.enabled {
            return Err(
                "command execution requires isolated Docker execution (DOCKER_EXECUTION_ENABLED=true)"
                    .to_string(),
            );
        }

        let image_tag = ensure_workspace_image_tag(
            &self.data_root,
            &self.entry.ws_dir,
            &self.docker_cfg,
            Some(&self.entry.image_tag),
        )
        .await?;
        let (code, stdout, stderr) = run_docker_ephemeral(
            &self.docker_cfg,
            &self.entry.ws_dir,
            &image_tag,
            trimmed,
            60,
        )
        .await?;

        let combined = if stderr.trim().is_empty() {
            stdout
        } else if stdout.trim().is_empty() {
            stderr
        } else {
            format!("{stdout}\n{stderr}")
        };
        let _ = self.entry.agent.files.sync_from_disk();
        Ok((code, combined))
    }

    async fn edit_file(
        &self,
        relative_path: &str,
        updated_content: &str,
    ) -> Result<String, String> {
        let (clean, _) = resolve_safe_workspace_path(&self.entry.ws_dir, relative_path)?;
        if is_locked_workspace_file(&clean) {
            return Err(format!("'{clean}' is locked read-only"));
        }
        self.entry
            .agent
            .files
            .sync_from_disk()
            .map_err(|e| e.to_string())?;
        let bytes = updated_content.as_bytes().to_vec();
        let digest = sha256_digest(&bytes);
        let op_seq = self.entry.op_seq.fetch_add(1, Ordering::SeqCst);
        let op = match self.entry.agent.files.read(&clean) {
            Ok(curr) => FileSyncOperation::Update {
                relative_path: clean.clone(),
                op_seq,
                expected_revision: curr.revision,
                bytes,
                sha256: digest,
            },
            Err(FileSyncError::NotFound(_)) => FileSyncOperation::Create {
                relative_path: clean.clone(),
                op_seq,
                bytes,
                sha256: digest,
            },
            Err(e) => return Err(e.to_string()),
        };
        self.entry
            .agent
            .files
            .apply(op)
            .map_err(|e| e.to_string())?;
        Ok(format!("Updated {clean}"))
    }

    async fn delete_file(&self, relative_path: &str) -> Result<String, String> {
        let (clean, target) = resolve_safe_workspace_path(&self.entry.ws_dir, relative_path)?;
        if is_locked_workspace_file(&clean) {
            return Err(format!("'{clean}' is locked read-only"));
        }
        if !target.exists() {
            return Err(format!("file '{clean}' does not exist"));
        }
        fs::remove_file(&target).map_err(|e| format!("failed removing {clean}: {e}"))?;
        let _ = self.entry.agent.files.sync_from_disk();
        Ok(format!("Deleted {clean}"))
    }

    async fn syntax_check(&self, relative_path: &str) -> Option<Result<(), String>> {
        let (clean, full) = resolve_safe_workspace_path(&self.entry.ws_dir, relative_path).ok()?;
        let lower = clean.to_ascii_lowercase();
        if lower.ends_with(".json") {
            let content = fs::read_to_string(&full).ok()?;
            return Some(
                serde_json::from_str::<serde_json::Value>(&content)
                    .map(|_| ())
                    .map_err(|e| format!("invalid JSON syntax in {clean}: {e}")),
            );
        }
        if !self.docker_cfg.enabled {
            return None;
        }
        let quoted = format!("'{}'", clean.replace('\'', "'\\''"));
        let cmd = if lower.ends_with(".js") || lower.ends_with(".mjs") || lower.ends_with(".cjs") {
            format!("node --check {quoted}")
        } else if lower.ends_with(".py") {
            format!("python3 -m py_compile {quoted}")
        } else {
            return None;
        };
        let image_tag = ensure_workspace_image_tag(
            &self.data_root,
            &self.entry.ws_dir,
            &self.docker_cfg,
            Some(&self.entry.image_tag),
        )
        .await
        .ok()?;
        match run_docker_ephemeral(&self.docker_cfg, &self.entry.ws_dir, &image_tag, &cmd, 8).await
        {
            Ok((0, _, _)) => Some(Ok(())),
            Ok((_, stdout, stderr)) => {
                let diag = format!("{stdout}\n{stderr}");
                let trimmed: String = diag.trim().chars().take(400).collect();
                Some(Err(trimmed))
            }
            Err(_) => None,
        }
    }
}

struct IsolatedHiddenGrader {
    data_root: PathBuf,
    docker_cfg: DockerRuntimeConfig,
    sandbox_permits: Arc<Semaphore>,
}

#[async_trait]
impl HiddenGraderSandbox for IsolatedHiddenGrader {
    async fn run_hidden_tests(
        &self,
        submission: &SubmissionRecord,
        hidden_suite_digest: &Sha256Digest,
        timeout: Duration,
    ) -> Result<EvaluationRun, String> {
        let start = std::time::Instant::now();
        let ws_dir = self
            .data_root
            .join("workspaces")
            .join(submission.workspace_id.to_string());
        let grading_dir = self
            .data_root
            .join("grading")
            .join(submission.submission_id.to_string());
        let suite_dir = self
            .data_root
            .join("hidden-suites")
            .join(sanitize_digest(hidden_suite_digest.as_str()));

        // Acquire container permit BEFORE staging workspace on disk so bursts don't copy N*100MB concurrently.
        let _permit = self
            .sandbox_permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "sandbox concurrency limiter closed".to_string())?;

        let data_root_clone = self.data_root.clone();
        let ws_dir_clone = ws_dir.clone();
        let grading_dir_clone = grading_dir.clone();
        let suite_dir_clone = suite_dir.clone();
        let hidden_files = tokio::task::spawn_blocking(move || -> Result<Vec<String>, String> {
            fs::create_dir_all(&grading_dir_clone).map_err(|e| e.to_string())?;
            copy_dir_recursive(&ws_dir_clone, &grading_dir_clone).map_err(|e| e.to_string())?;
            // Restore pristine locked files from base-repos before grading so tampered locked tests cannot pass.
            if let Ok(meta_raw) = fs::read_to_string(ws_dir_clone.join(".ws_meta.json"))
                && let Ok(meta) = serde_json::from_str::<serde_json::Value>(&meta_raw)
                && let Some(dig) = meta["repository_digest"].as_str()
            {
                let _ = overlay_pristine_locked_files(&data_root_clone, dig, &grading_dir_clone);
            }
            enforce_locked_os_permissions(&grading_dir_clone);

            let mut files = Vec::new();
            if suite_dir_clone.exists()
                && let Ok(entries) = fs::read_dir(&suite_dir_clone)
            {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.symlink_metadata()
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(true)
                    {
                        continue;
                    }
                    let ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(str::to_ascii_lowercase);
                    if matches!(
                        ext.as_deref(),
                        Some(
                            "js" | "mjs" | "ts" | "py" | "java" | "cpp" | "cc" | "h" | "hpp" | "sh"
                        )
                    ) && let Some(fname) = p.file_name().and_then(|n| n.to_str())
                    {
                        let dst = if ext.as_deref() == Some("java")
                            && grading_dir_clone.join("src/test/java").exists()
                        {
                            grading_dir_clone.join("src/test/java").join(fname)
                        } else {
                            grading_dir_clone.join(fname)
                        };
                        fs::copy(&p, &dst).map_err(|e| e.to_string())?;
                        files.push(fname.to_string());
                    }
                }
            }
            files.sort();
            Ok(files)
        })
        .await
        .map_err(|e| format!("grading staging panicked: {e}"))??;

        let image_tag =
            ensure_workspace_image_tag(&self.data_root, &ws_dir, &self.docker_cfg, None).await?;

        let (exit_code_opt, combined) = if hidden_files.is_empty() {
            if is_prod_runtime() && !self.docker_cfg.enabled {
                return Err("sandbox Docker execution is required in production".to_string());
            }
            let (code, stdout, stderr) = run_workspace_test_command(
                &grading_dir,
                &self.data_root,
                &self.docker_cfg,
                Some(&image_tag),
                timeout.as_secs().max(120),
            )
            .await?;
            (Some(code), format!("{stdout}\n{stderr}"))
        } else if self.docker_cfg.enabled {
            let has_py = hidden_files.iter().any(|f| f.ends_with(".py"));
            let has_java = hidden_files.iter().any(|f| f.ends_with(".java"));
            let has_cpp = hidden_files
                .iter()
                .any(|f| f.ends_with(".cpp") || f.ends_with(".cc"));
            let has_sh = hidden_files.iter().any(|f| f.ends_with(".sh"));
            let shell_cmd = if has_py {
                let mut cmd =
                    String::from("/opt/venv/bin/pytest -v -o cache_dir=/tmp/.pytest_cache");
                for f in hidden_files.iter().filter(|f| f.ends_with(".py")) {
                    cmd.push(' ');
                    cmd.push_str(&shell_escape_single(f));
                }
                cmd
            } else if has_sh {
                let script = hidden_files
                    .iter()
                    .find(|f| f.ends_with(".sh"))
                    .cloned()
                    .unwrap_or_default();
                format!("sh {}", shell_escape_single(&script))
            } else if has_java {
                "mvn -o -Dmaven.repo.local=/opt/m2 test".to_string()
            } else if has_cpp {
                if grading_dir.join("test.sh").exists() {
                    "sh test.sh".to_string()
                } else if grading_dir.join("CMakeLists.txt").exists() {
                    "cmake -B /tmp/build && cmake --build /tmp/build && ctest --test-dir /tmp/build --output-on-failure".to_string()
                } else {
                    let cpp_list: String = hidden_files
                        .iter()
                        .filter(|f| f.ends_with(".cpp") || f.ends_with(".cc"))
                        .map(|f| shell_escape_single(f))
                        .collect::<Vec<_>>()
                        .join(" ");
                    format!(
                        "g++ -std=c++17 -O2 {cpp_list} -o /tmp/hidden_runner && /tmp/hidden_runner"
                    )
                }
            } else {
                let mut cmd = String::from("node --no-warnings --test");
                for f in &hidden_files {
                    cmd.push(' ');
                    cmd.push_str(&shell_escape_single(f));
                }
                cmd
            };
            let (code, stdout, stderr) = run_docker_ephemeral(
                &self.docker_cfg,
                &grading_dir,
                &image_tag,
                &shell_cmd,
                timeout.as_secs().max(60),
            )
            .await?;
            (Some(code), format!("{stdout}\n{stderr}"))
        } else if is_prod_runtime() {
            return Err(
                "hidden grading requires DOCKER_EXECUTION_ENABLED=true in production".to_string(),
            );
        } else {
            let mut cmd = Command::new("node");
            cmd.arg("--no-warnings").arg("--test");
            for f in &hidden_files {
                cmd.arg(f);
            }
            cmd.current_dir(&grading_dir)
                .env_clear()
                .env("PATH", safe_node_path())
                .kill_on_drop(true);

            let output = tokio::time::timeout(timeout, cmd.output())
                .await
                .map_err(|_| "hidden grader timed out".to_string())?
                .map_err(|e| e.to_string())?;
            let txt = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            (output.status.code(), txt)
        };

        let succeeded = exit_code_opt == Some(0);
        let grading_cleanup = grading_dir.clone();
        let has_hidden_files = !hidden_files.is_empty();
        let expected_total = tokio::task::spawn_blocking(move || {
            let count = if hidden_files.is_empty() {
                collect_public_case_items(&grading_cleanup).len()
            } else {
                hidden_files
                    .iter()
                    .filter_map(|f| {
                        fs::read_to_string(grading_cleanup.join(f))
                            .ok()
                            .map(|src| LightweightOnDemandRuntime::count_tests_in_file(f, &src))
                    })
                    .sum::<usize>()
            };
            restore_writable_permissions(&grading_cleanup);
            let _ = fs::remove_dir_all(&grading_cleanup);
            count
        })
        .await
        .unwrap_or(0);

        let (passed, total) = parse_multi_stack_test_counts(&combined, expected_total, succeeded);
        let summary = if !has_hidden_files {
            if succeeded {
                format!(
                    "All {passed}/{total} public grading checks passed (no separate hidden tests configured)."
                )
            } else {
                format!(
                    "{passed}/{total} public grading checks passed (exit {exit_code_opt:?}; no separate hidden tests configured)."
                )
            }
        } else if succeeded {
            format!("All {passed}/{total} grading checks passed.")
        } else {
            format!(
                "{passed}/{total} grading checks passed (exit {exit_code_opt:?}). Review failing checks and invariants."
            )
        };

        Ok(EvaluationRun {
            submission_id: submission.submission_id,
            state: EvaluationState::Completed,
            exit_code: exit_code_opt,
            passed_tests: u32::try_from(passed).unwrap_or(0),
            total_tests: u32::try_from(total).unwrap_or(1),
            duration_ms: u64::try_from(start.elapsed().as_millis()).unwrap_or(0),
            grader_version: "multi-stack-grader-v3".to_string(),
            candidate_visible_summary: summary,
        })
    }
}

struct PreviewProcess {
    port: u16,
    container_name: Option<String>,
    child: Option<Child>,
}

async fn stop_preview_proc(mut proc: PreviewProcess) {
    if let Some(cname) = proc.container_name.take()
        && let Some(docker_bin) = resolve_docker_bin()
    {
        let _ = Command::new(docker_bin)
            .args(["rm", "-f", &cname])
            .output()
            .await;
    }
    if let Some(mut ch) = proc.child.take() {
        let _ = ch.kill().await;
        let _ = ch.wait().await;
    }
}

struct WorkspaceEntry {
    workspace_id: WorkspaceId,
    organization_id: platform_types::OrganizationId,
    candidate_id: platform_types::CandidateId,
    ws_dir: PathBuf,
    image_tag: String,
    preview_token: String,
    agent: Arc<WorkspaceAgent>,
    op_seq: AtomicU64,
    active_terminals: AtomicUsize,
    hidden_test_count: usize,
    assessment_title: Option<String>,
    preview: Mutex<Option<PreviewProcess>>,
    last_test_run: Mutex<Option<TestRunOutput>>,
    recent_ai_turns: Mutex<Vec<String>>,
}

struct WorkspaceEntryPtySession {
    entry: Arc<WorkspaceEntry>,
    pty_id: Uuid,
    closed: AtomicBool,
}

impl WorkspaceEntryPtySession {
    fn cleanup_sync(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            let _ = self.entry.agent.ptys.close_pty(self.pty_id);
            self.entry.active_terminals.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl Drop for WorkspaceEntryPtySession {
    fn drop(&mut self) {
        self.cleanup_sync();
    }
}

#[async_trait]
impl WorkspacePtySession for WorkspaceEntryPtySession {
    async fn write_input(&self, bytes: &[u8]) -> Result<(), ApplicationError> {
        self.entry
            .agent
            .ptys
            .write_input(self.pty_id, bytes)
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))
    }

    async fn resize(&self, rows: u16, cols: u16) -> Result<(), ApplicationError> {
        self.entry
            .agent
            .ptys
            .resize(self.pty_id, rows, cols)
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))
    }

    async fn poll_output(&self, cursor: u64) -> Result<(u64, Vec<u8>), ApplicationError> {
        let slice = self
            .entry
            .agent
            .ptys
            .read_since(self.pty_id, cursor)
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;
        Ok((slice.next_cursor, slice.data))
    }

    fn output_notify(&self) -> Option<Arc<tokio::sync::Notify>> {
        self.entry.agent.ptys.output_notify(self.pty_id)
    }

    async fn close(&self) -> Result<(), ApplicationError> {
        self.cleanup_sync();
        Ok(())
    }
}

/// Zero-idle-container runtime using browser Monaco IDE + Copy-on-Write files + on-demand Docker sandboxes.
pub struct LightweightOnDemandRuntime {
    data_root: PathBuf,
    gateway_url: String,
    docker_cfg: DockerRuntimeConfig,
    sandbox_permits: Arc<Semaphore>,
    http: reqwest::Client,
    repos: Mutex<HashMap<String, UnpackedRepo>>,
    workspaces: Mutex<HashMap<WorkspaceId, Arc<WorkspaceEntry>>>,
    ai_gateway: AiGatewayService<AssessmentLlmEngine>,
    grading: SubmissionAndGradingService<IsolatedHiddenGrader>,
}

impl LightweightOnDemandRuntime {
    pub fn new(data_root: PathBuf, gateway_url: impl Into<String>) -> Result<Self, String> {
        Self::new_with_docker(data_root, gateway_url, DockerRuntimeConfig::from_env())
    }

    pub fn new_with_docker(
        data_root: PathBuf,
        gateway_url: impl Into<String>,
        docker_cfg: DockerRuntimeConfig,
    ) -> Result<Self, String> {
        fs::create_dir_all(data_root.join("base-repos")).map_err(|e| e.to_string())?;
        fs::create_dir_all(data_root.join("hidden-suites")).map_err(|e| e.to_string())?;
        fs::create_dir_all(data_root.join("workspaces")).map_err(|e| e.to_string())?;
        fs::create_dir_all(data_root.join("grading")).map_err(|e| e.to_string())?;
        fs::create_dir_all(data_root.join("images")).map_err(|e| e.to_string())?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| e.to_string())?;
        let sandbox_permits = Arc::new(Semaphore::new(docker_cfg.max_concurrent_containers.max(1)));
        Ok(Self {
            data_root: data_root.clone(),
            gateway_url: gateway_url.into(),
            docker_cfg: docker_cfg.clone(),
            sandbox_permits: Arc::clone(&sandbox_permits),
            http,
            repos: Mutex::new(HashMap::new()),
            workspaces: Mutex::new(HashMap::new()),
            ai_gateway: AiGatewayService::new(AssessmentLlmEngine::from_env()),
            grading: SubmissionAndGradingService::new(IsolatedHiddenGrader {
                data_root,
                docker_cfg,
                sandbox_permits,
            }),
        })
    }

    fn count_tests_in_file(path_or_name: &str, content: &str) -> usize {
        let lower = path_or_name.to_ascii_lowercase();
        if lower.ends_with(".py") {
            let defs = content
                .lines()
                .filter(|line| {
                    let t = line.trim_start();
                    t.starts_with("def test_") || t.starts_with("async def test_")
                })
                .count();
            return defs.max(1);
        }
        if lower.ends_with(".java") {
            return content.matches("@Test").count()
                + content.matches("@ParameterizedTest").count();
        }
        extract_test_names_from_js(content).len()
    }

    fn extract_hidden_files_from_unpacked(
        unpacked: &mut UnpackedRepo,
        hidden_tests: &mut Vec<(String, String)>,
    ) {
        let hidden_keys: Vec<PathBuf> = unpacked
            .files
            .keys()
            .filter(|rel| {
                let norm = rel
                    .to_string_lossy()
                    .replace('\\', "/")
                    .to_ascii_lowercase();
                let base = norm.rsplit('/').next().unwrap_or(&norm);
                norm.starts_with("hidden/")
                    || norm.contains("/hidden/")
                    || base == "test_hidden.py"
                    || base == "hidden_test.py"
            })
            .cloned()
            .collect();
        for key in hidden_keys {
            if let Some(bytes) = unpacked.files.remove(&key)
                && let Some(fname) = key.file_name().and_then(|s| s.to_str())
                && let Ok(text) = String::from_utf8(bytes)
                && !hidden_tests.iter().any(|(existing, _)| existing == fname)
            {
                hidden_tests.push((fname.to_string(), text));
            }
        }
    }

    fn persist_repo_and_hidden(
        &self,
        digest: &str,
        unpacked: &UnpackedRepo,
        hidden_tests: &[(String, String)],
    ) -> Result<PathBuf, ApplicationError> {
        let safe_name = sanitize_digest(digest);
        let base_dir = self.data_root.join("base-repos").join(&safe_name);
        if !base_dir.exists() {
            fs::create_dir_all(&base_dir).map_err(|e| {
                ApplicationError::Infrastructure(format!("base repo mkdir failed: {e}"))
            })?;
            for (rel_path, bytes) in &unpacked.files {
                let target = base_dir.join(rel_path);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;
                }
                fs::write(&target, bytes)
                    .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;
            }
        }

        let hidden_dir = self.data_root.join("hidden-suites").join(&safe_name);
        if !hidden_dir.exists() {
            fs::create_dir_all(&hidden_dir)
                .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;
            for (fname, content) in hidden_tests {
                fs::write(hidden_dir.join(fname), content)
                    .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;
            }
        }
        restrict_hidden_dir_permissions(&self.data_root.join("hidden-suites"));
        restrict_hidden_dir_permissions(&hidden_dir);
        Ok(base_dir)
    }

    fn hidden_test_count_for_digest(&self, digest: &str) -> usize {
        let suite_dir = self
            .data_root
            .join("hidden-suites")
            .join(sanitize_digest(digest));
        if !suite_dir.exists() {
            return 0;
        }
        fs::read_dir(suite_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                let ext = p.extension().and_then(|s| s.to_str())?.to_ascii_lowercase();
                if !matches!(ext.as_str(), "js" | "mjs" | "ts" | "py" | "java") {
                    return None;
                }
                let fname = p.file_name().and_then(|s| s.to_str())?.to_string();
                let src = fs::read_to_string(&p).ok()?;
                Some(Self::count_tests_in_file(&fname, &src))
            })
            .sum()
    }

    fn ensure_workspace_entry(
        &self,
        workspace_id: WorkspaceId,
        org_hint: Option<platform_types::OrganizationId>,
        cand_hint: Option<platform_types::CandidateId>,
        hidden_count_hint: Option<usize>,
        title_hint: Option<String>,
    ) -> Result<Arc<WorkspaceEntry>, ApplicationError> {
        let ws_dir = self
            .data_root
            .join("workspaces")
            .join(workspace_id.to_string());
        if !ws_dir.exists() {
            return Err(ApplicationError::Infrastructure(
                "workspace directory does not exist yet".to_string(),
            ));
        }

        let meta_path = ws_dir.join(".ws_meta.json");
        let saved_meta = fs::read_to_string(&meta_path)
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());

        let meta_org = saved_meta
            .as_ref()
            .and_then(|m| m["organization_id"].as_str())
            .and_then(|s| Uuid::parse_str(s).ok())
            .map(platform_types::OrganizationId::from_uuid);
        let meta_cand = saved_meta
            .as_ref()
            .and_then(|m| m["candidate_id"].as_str())
            .and_then(|s| Uuid::parse_str(s).ok())
            .map(platform_types::CandidateId::from_uuid);

        if let Ok(guard) = self.workspaces.lock()
            && let Some(entry) = guard.get(&workspace_id)
        {
            let org_matches = org_hint.is_none_or(|o| o == entry.organization_id);
            let cand_matches = cand_hint.is_none_or(|c| c == entry.candidate_id);
            if org_matches && cand_matches {
                return Ok(entry.clone());
            }
        }

        let hidden_test_count = hidden_count_hint
            .or_else(|| {
                saved_meta
                    .as_ref()
                    .and_then(|m| m["hidden_test_count"].as_u64())
                    .and_then(|v| usize::try_from(v).ok())
            })
            .unwrap_or(0);
        let assessment_title = title_hint.or_else(|| {
            saved_meta
                .as_ref()
                .and_then(|m| m["title"].as_str())
                .map(ToString::to_string)
        });

        let org_id = org_hint
            .or(meta_org)
            .unwrap_or_else(platform_types::OrganizationId::new_v4);
        let cand_id = cand_hint
            .or(meta_cand)
            .unwrap_or_else(platform_types::CandidateId::new_v4);

        // Persist resolved organization_id and candidate_id back to .ws_meta.json if missing.
        if (org_hint.is_some() || cand_hint.is_some())
            && (meta_org != Some(org_id) || meta_cand != Some(cand_id))
        {
            let mut updated_meta = saved_meta.clone().unwrap_or_else(|| serde_json::json!({}));
            if let Some(obj) = updated_meta.as_object_mut() {
                obj.insert(
                    "organization_id".to_string(),
                    serde_json::json!(org_id.to_string()),
                );
                obj.insert(
                    "candidate_id".to_string(),
                    serde_json::json!(cand_id.to_string()),
                );
                let _ = fs::write(&meta_path, updated_meta.to_string());
            }
        }

        let agent = Arc::new(
            WorkspaceAgent::new(
                workspace_id,
                org_id,
                cand_id,
                RuntimeId::new_v4(),
                ws_dir.clone(),
                ProcessLimits::default(),
            )
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?,
        );
        agent
            .files
            .sync_from_disk()
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;

        let image_tag = saved_meta
            .as_ref()
            .and_then(|m| m["image_tag"].as_str())
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                saved_meta
                    .as_ref()
                    .and_then(|m| m["repository_digest"].as_str())
                    .and_then(|dig| load_image_manifest(&self.data_root.join("images"), dig))
                    .map(|rec| rec.image_tag)
            })
            .unwrap_or_else(|| resolve_workspace_fallback_image(&self.docker_cfg, &ws_dir));

        if self.docker_cfg.enabled {
            agent
                .ptys
                .set_shell_target(PtyShellTarget::DockerContainer {
                    image_tag: image_tag.clone(),
                    memory_limit: self.docker_cfg.run_memory_limit.clone(),
                    cpu_limit: self.docker_cfg.run_cpu_limit.clone(),
                    pids_limit: self.docker_cfg.run_pids_limit,
                });
        } else {
            agent.ptys.set_shell_target(PtyShellTarget::HostShell);
        }

        let mut guard = self.workspaces.lock().map_err(|_| {
            ApplicationError::Infrastructure("workspaces lock poisoned".to_string())
        })?;
        // Preserve running preview proc or test run if we are rebinding authoritative org/cand IDs.
        let prev_entry = guard.remove(&workspace_id);
        let (prev_preview, prev_tests) = match prev_entry {
            Some(old) => (
                old.preview.lock().ok().and_then(|mut g| g.take()),
                old.last_test_run.lock().ok().and_then(|g| g.clone()),
            ),
            None => (None, None),
        };

        let entry = Arc::new(WorkspaceEntry {
            workspace_id,
            organization_id: org_id,
            candidate_id: cand_id,
            ws_dir,
            image_tag,
            preview_token: format!(
                "pv-{}",
                workspace_id
                    .to_string()
                    .split('-')
                    .next()
                    .unwrap_or("local")
            ),
            op_seq: AtomicU64::new(agent.files.high_water_seq() + 1),
            agent,
            active_terminals: AtomicUsize::new(0),
            hidden_test_count,
            assessment_title,
            preview: Mutex::new(prev_preview),
            last_test_run: Mutex::new(prev_tests),
            recent_ai_turns: Mutex::new(Vec::new()),
        });

        let inserted = guard.entry(workspace_id).or_insert_with(|| entry.clone());
        Ok(inserted.clone())
    }

    fn build_runtime_info(&self, entry: &WorkspaceEntry) -> WorkspaceRuntimeInfo {
        let _ = entry.agent.files.sync_from_disk();
        let files: Vec<String> = entry
            .agent
            .files
            .list_all_sorted()
            .map(|list| {
                list.into_iter()
                    .map(|f| f.relative_path)
                    .filter(|p| p != ".ws_meta.json" && p != ".preview.log")
                    .collect()
            })
            .unwrap_or_else(|_| list_relative_files(&entry.ws_dir));
        let instructions = fs::read_to_string(entry.ws_dir.join("README.md"))
            .unwrap_or_else(|_| "Inspect the repository and fix the failing tests.".to_string());
        let derived_title = entry.assessment_title.clone().or_else(|| {
            instructions
                .lines()
                .find_map(|l| l.trim().strip_prefix("# "))
                .map(ToString::to_string)
        });
        let preview_active = entry
            .preview
            .lock()
            .ok()
            .and_then(|mut g| {
                if let Some(proc) = g.as_mut() {
                    if let Some(ch) = proc.child.as_mut()
                        && ch.try_wait().ok().flatten().is_some()
                    {
                        *g = None;
                        return None;
                    }
                    return Some(proc.port);
                }
                None
            })
            .is_some();
        let terminal_active = entry.active_terminals.load(Ordering::SeqCst) > 0;
        let preview_url = preview_active.then(|| {
            format!(
                "{}/preview/{}/",
                self.gateway_url.trim_end_matches('/'),
                entry.preview_token
            )
        });

        let preview_logs = read_preview_log_tail(&entry.ws_dir);
        let preview_supported = supports_live_preview(&entry.ws_dir);
        let arch_mode = if self.docker_cfg.enabled {
            format!("docker-on-demand ({})", entry.image_tag)
        } else {
            "thin-browser-ide-on-demand".to_string()
        };

        WorkspaceRuntimeInfo {
            workspace_id: entry.workspace_id.as_uuid(),
            ide_gateway_url: String::new(),
            preview_url,
            files,
            instructions,
            container_running: preview_active || terminal_active,
            terminal_active,
            preview_active,
            preview_supported,
            hidden_test_count: entry.hidden_test_count,
            architecture_mode: arch_mode,
            assessment_title: derived_title,
            preview_logs,
        }
    }

    async fn register_preview_route(
        &self,
        entry: &WorkspaceEntry,
        app_port: u16,
    ) -> Result<(), ApplicationError> {
        let preview_payload = serde_json::json!({
            "preview_token": entry.preview_token,
            "organization_id": entry.organization_id.as_uuid(),
            "candidate_id": entry.candidate_id.as_uuid(),
            "workspace_id": entry.workspace_id.as_uuid(),
            "service_name": "app",
            "upstream_host": "127.0.0.1",
            "internal_port": app_port,
            "healthy": true,
            "expires_at": Utc::now() + ChronoDuration::hours(4)
        });
        let gateway_secret = std::env::var("INTERNAL_GATEWAY_SECRET")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "local-dev-gateway-secret".to_string());
        let res = self
            .http
            .post(format!(
                "{}/internal/preview-routes",
                self.gateway_url.trim_end_matches('/')
            ))
            .header("x-internal-gateway-secret", &gateway_secret)
            .json(&preview_payload)
            .send()
            .await
            .map_err(|e| {
                ApplicationError::Infrastructure(format!("gateway register preview failed: {e}"))
            })?;
        if !res.status().is_success() {
            return Err(ApplicationError::Infrastructure(format!(
                "edge-gateway rejected preview route ({})",
                res.status()
            )));
        }
        Ok(())
    }

    async fn deregister_preview_route(&self, workspace_id: WorkspaceId, app_port: u16) {
        let gateway_secret = std::env::var("INTERNAL_GATEWAY_SECRET")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "local-dev-gateway-secret".to_string());
        let _ = self
            .http
            .delete(format!(
                "{}/internal/preview-routes/{}/{}",
                self.gateway_url.trim_end_matches('/'),
                workspace_id,
                app_port
            ))
            .header("x-internal-gateway-secret", &gateway_secret)
            .send()
            .await;
    }

    async fn wait_for_tcp(port: u16, max_wait: Duration) -> Result<(), ApplicationError> {
        let attempts = (max_wait.as_millis() / 100).max(1);
        for _ in 0..attempts {
            if tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_ok()
            {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(ApplicationError::Infrastructure(format!(
            "preview server on port {port} did not become ready in time"
        )))
    }

    async fn wait_for_docker_preview(
        docker_bin: &Path,
        container_name: &str,
        port: u16,
        http: &reqwest::Client,
        max_wait: Duration,
    ) -> Result<(), ApplicationError> {
        let url = format!("http://127.0.0.1:{port}/");
        let attempts = (max_wait.as_millis() / 200).max(1);
        for attempt_idx in 0..attempts {
            if http
                .get(&url)
                .timeout(Duration::from_millis(450))
                .send()
                .await
                .is_ok()
            {
                return Ok(());
            }
            if attempt_idx % 5 == 4 {
                let running = Command::new(docker_bin)
                    .args(["inspect", "--format", "{{.State.Running}}", container_name])
                    .output()
                    .await
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "true")
                    .unwrap_or(false);
                if !running {
                    let logs_out = Command::new(docker_bin)
                        .args(["logs", "--tail", "40", container_name])
                        .output()
                        .await
                        .ok()
                        .map(|o| {
                            format!(
                                "{}{}",
                                String::from_utf8_lossy(&o.stdout),
                                String::from_utf8_lossy(&o.stderr)
                            )
                        })
                        .unwrap_or_default();
                    return Err(ApplicationError::Infrastructure(format!(
                        "preview container exited unexpectedly:\n{}",
                        logs_out.trim()
                    )));
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let logs_out = Command::new(docker_bin)
            .args(["logs", "--tail", "40", container_name])
            .output()
            .await
            .ok()
            .map(|o| {
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                )
            })
            .unwrap_or_default();
        Err(ApplicationError::Infrastructure(format!(
            "preview container on port {port} timed out waiting for HTTP readiness.\n{}",
            logs_out.trim()
        )))
    }

    async fn run_ai_internal(
        &self,
        auth: &AuthContext,
        workspace_id: WorkspaceId,
        ai_cfg: AiRuntimeConfig,
        req: AiQuestionRequest,
        stream_tx: Option<tokio::sync::mpsc::Sender<AiStreamChunkDto>>,
    ) -> Result<AiQuestionResponse, ApplicationError> {
        let mode = if ai_cfg.mode.eq_ignore_ascii_case("disabled") {
            AiPolicyMode::Disabled
        } else if ai_cfg.mode.eq_ignore_ascii_case("write_code")
            || ai_cfg.mode.eq_ignore_ascii_case("write-code")
        {
            AiPolicyMode::WriteCode
        } else {
            AiPolicyMode::ReadOnly
        };
        let behavior_profile = if ai_cfg
            .behavior_profile
            .eq_ignore_ascii_case("subtle_misdirection")
            || ai_cfg.behavior_profile.eq_ignore_ascii_case("misleading")
        {
            AiBehaviorProfile::SubtleMisdirection
        } else if ai_cfg.behavior_profile.eq_ignore_ascii_case("socratic") {
            AiBehaviorProfile::Socratic
        } else {
            AiBehaviorProfile::Helpful
        };
        let custom_instructions = if mode == AiPolicyMode::WriteCode
            && (ai_cfg.custom_instructions.contains("AI assistant rules")
                || ai_cfg
                    .custom_instructions
                    .contains("Never edit, create or delete files"))
        {
            String::new()
        } else {
            ai_cfg.custom_instructions
        };
        let (max_requests, max_tokens) = if mode == AiPolicyMode::WriteCode {
            (150, 3_000_000)
        } else {
            (100, 1_500_000)
        };
        let policy = AssessmentAiPolicy {
            mode,
            behavior_profile,
            preferred_model: ai_cfg.model,
            custom_instructions,
            max_requests_per_candidate: max_requests,
            max_total_tokens_per_candidate: max_tokens,
            provider_timeout: Duration::from_secs(180),
            ..AssessmentAiPolicy::default()
        };
        let entry = self.ensure_workspace_entry(
            workspace_id,
            Some(auth.organization_id),
            auth.candidate_id,
            None,
            None,
        )?;
        let active_tab_note = req
            .active_file
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .filter(|s| !(mode == AiPolicyMode::WriteCode && *s == "AI_ASSISTANT_RULES.md"))
            .map(str::to_string);

        // Attach ONLY explicitly @-selected context files (capped at 3 files, <= 90 lines each);
        // unattached files stay on disk so search_code/read_file pull only needed slices.
        let mut requested_paths = Vec::new();
        for p in req.context_files {
            if !p.trim().is_empty()
                && !(mode == AiPolicyMode::WriteCode && p.trim() == "AI_ASSISTANT_RULES.md")
                && !requested_paths.iter().any(|existing| existing == &p)
            {
                requested_paths.push(p);
            }
        }

        let mut snippets = Vec::new();
        for rel in requested_paths.into_iter().take(3) {
            if let Ok(read) = entry.agent.files.read(&rel) {
                let raw = String::from_utf8_lossy(&read.bytes);
                let mut bounded: Vec<String> = raw
                    .lines()
                    .take(90)
                    .enumerate()
                    .map(|(i, ln)| format!("L{}: {ln}", i + 1))
                    .collect();
                let total_lines = raw.lines().count();
                if total_lines > 90 {
                    bounded.push(format!(
                        "...[1..90/{total_lines}L; use read_file(\"{}\", 91, 180)]",
                        read.relative_path
                    ));
                }
                snippets.push(ContextSnippet {
                    relative_path: read.relative_path,
                    content: bounded.join("\n"),
                });
            }
        }

        let tools = RuntimeWorkspaceTools {
            entry: entry.clone(),
            data_root: self.data_root.clone(),
            docker_cfg: self.docker_cfg.clone(),
        };
        let trimmed_q = req.question.trim().to_ascii_lowercase();
        let trivial_greeting = snippets.is_empty()
            && matches!(
                trimmed_q.trim_end_matches(['!', '.', '?']),
                "hi" | "hello" | "hey" | "thanks" | "thank you" | "ok" | "okay" | "yo"
            );

        let instructions = if trivial_greeting {
            "Conversational greeting. Reply briefly in 1 sentence without calling tools."
                .to_string()
        } else {
            let mut index_entries = tools.list_files_with_meta().await;
            if mode == AiPolicyMode::WriteCode {
                index_entries.retain(|e| !e.starts_with("AI_ASSISTANT_RULES.md"));
            }
            let file_index = index_entries.join(", ");

            let readme_raw = fs::read_to_string(entry.ws_dir.join("README.md")).unwrap_or_default();
            let readme_budget = 4500usize;
            let readme_head: String = readme_raw.chars().take(readme_budget).collect();
            let active_line = active_tab_note
                .map(|p| format!("\nActive Tab: {p}"))
                .unwrap_or_default();
            let history_note = if req.history.is_some() {
                String::new()
            } else {
                entry
                    .recent_ai_turns
                    .lock()
                    .ok()
                    .map(|g| {
                        if g.is_empty() {
                            String::new()
                        } else {
                            let tail = &g[g.len().saturating_sub(3)..];
                            format!("\nRecent Chat:\n{}", tail.join("\n"))
                        }
                    })
                    .unwrap_or_default()
            };
            if readme_raw.chars().count() > readme_budget {
                format!(
                    "Files: [{file_index}]{active_line}{history_note}\nSpecification (README.md, first {readme_budget} chars; use read_file(\"README.md\") if more rules exist):\n{readme_head}..."
                )
            } else {
                format!(
                    "Files: [{file_index}]{active_line}{history_note}\nSpecification (README.md):\n{readme_head}"
                )
            }
        };

        let allowed_test_logs = if trivial_greeting {
            Vec::new()
        } else {
            entry
                .last_test_run
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .map(|r| {
                    let combined = format!("{}\n{}", r.stdout, r.stderr);
                    let mut key_lines: Vec<&str> = combined
                        .lines()
                        .filter(|ln| {
                            let l = ln.trim();
                            l.starts_with("FAILED")
                                || l.starts_with("ERROR")
                                || l.contains("AssertionError")
                                || l.contains("Tests run:")
                                || l.contains("failed")
                                || l.contains("passed")
                                || l.contains("FAIL ")
                                || l.starts_with("E   ")
                                || l.starts_with(">   ")
                        })
                        .take(36)
                        .collect();
                    if key_lines.is_empty() {
                        let all: Vec<&str> = combined.lines().collect();
                        key_lines = all[all.len().saturating_sub(24)..].to_vec();
                    }
                    let joined: String = key_lines.join("\n").chars().take(1800).collect();
                    let passed_ct = r.cases.iter().filter(|c| c.status == "passed").count();
                    let total_ct = r.cases.len();
                    vec![format!(
                        "last_test exit={} ({passed_ct}/{total_ct} passed)\n{}",
                        r.exit_code, joined
                    )]
                })
                .unwrap_or_default()
        };

        let (gw_tx, forwarder) = if let Some(dto_tx) = stream_tx {
            let (tx, mut rx) = tokio::sync::mpsc::channel::<AiStreamEvent>(64);
            let jh = tokio::spawn(async move {
                while let Some(ev) = rx.recv().await {
                    let mapped = match ev {
                        AiStreamEvent::Status { phase, message } => {
                            AiStreamChunkDto::Status { phase, message }
                        }
                        AiStreamEvent::ToolStart { step, tool, target } => {
                            AiStreamChunkDto::ToolStart { step, tool, target }
                        }
                        AiStreamEvent::ToolResult {
                            step,
                            tool,
                            target,
                            summary,
                            ok,
                            edit,
                            detail,
                        } => AiStreamChunkDto::ToolResult {
                            step,
                            tool,
                            target,
                            summary,
                            ok,
                            detail,
                            edit: edit.map(|ed| AiProposedEditDto {
                                relative_path: ed.relative_path,
                                summary: ed.summary,
                                applied: ed.applied,
                                previous_content: ed.previous_content,
                                updated_content: Some(ed.updated_content),
                            }),
                        },
                    };
                    if dto_tx.send(mapped).await.is_err() {
                        break;
                    }
                }
            });
            (Some(tx), Some(jh))
        } else {
            (None, None)
        };

        let conversation_history: Vec<AiConversationTurn> =
            if let Some(client_turns) = req.history.clone() {
                client_turns
                    .into_iter()
                    .map(|t| AiConversationTurn {
                        role: t.role,
                        text: t.text,
                        steps_summary: t.steps_summary,
                        edited_files: t.edited_files,
                    })
                    .collect()
            } else {
                entry
                    .recent_ai_turns
                    .lock()
                    .ok()
                    .map(|g| {
                        g.iter()
                            .map(|raw| AiConversationTurn {
                                role: "assistant".to_string(),
                                text: raw.clone(),
                                steps_summary: None,
                                edited_files: Vec::new(),
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            };

        let question_for_hist = req.question.clone();
        let res = self
            .ai_gateway
            .run_agent_with_progress(
                auth,
                &policy,
                AiAssistRequest {
                    organization_id: auth.organization_id,
                    candidate_id: auth.candidate_id.unwrap_or_else(|| auth.actor_id.into()),
                    workspace_id,
                    question: req.question,
                    problem_summary: instructions,
                    context_files: snippets,
                    allowed_test_logs,
                    conversation_history,
                },
                &tools,
                Utc::now(),
                gw_tx,
            )
            .await
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;

        if let Some(jh) = forwarder {
            let _ = jh.await;
        }

        let mut applied_edits = Vec::new();
        for edit in res.proposed_edits {
            if is_locked_workspace_file(&edit.relative_path) {
                continue;
            }
            let updated_content = edit.updated_content;
            let mut prev_content = edit.previous_content;
            let applied = if edit.applied {
                true
            } else if mode == AiPolicyMode::WriteCode {
                if prev_content.is_none() {
                    prev_content = entry
                        .agent
                        .files
                        .read(&edit.relative_path)
                        .ok()
                        .map(|r| String::from_utf8_lossy(&r.bytes).into_owned());
                }
                self.write_file(
                    workspace_id,
                    WriteWorkspaceFileRequest {
                        relative_path: edit.relative_path.clone(),
                        content: updated_content.clone(),
                        expected_revision: None,
                    },
                )
                .await
                .is_ok()
            } else {
                false
            };
            applied_edits.push(AiProposedEditDto {
                relative_path: edit.relative_path,
                summary: edit.summary,
                applied,
                previous_content: prev_content,
                updated_content: if applied { Some(updated_content) } else { None },
            });
        }

        let agent_steps: Vec<AiAgentStepDto> = res
            .agent_steps
            .into_iter()
            .map(|s| AiAgentStepDto {
                step: s.step,
                tool: s.tool,
                target: s.target,
                summary: s.summary,
                ok: s.ok,
                detail: s.detail,
            })
            .collect();

        let mode_label = match res.policy_mode {
            AiPolicyMode::Disabled => "disabled",
            AiPolicyMode::ReadOnly => "read_only",
            AiPolicyMode::WriteCode => "write_code",
        };

        if let Ok(mut turns) = entry.recent_ai_turns.lock() {
            let short_q: String = question_for_hist.chars().take(160).collect();
            let short_a: String = res.answer.chars().take(420).collect();
            let edited: Vec<&str> = applied_edits
                .iter()
                .filter(|e| e.applied)
                .map(|e| e.relative_path.as_str())
                .collect();
            let step_names: Vec<String> = agent_steps
                .iter()
                .map(|s| format!("{}({})", s.tool, s.target))
                .collect();
            turns.push(format!(
                "U: {short_q}\nTools: [{}]\nA (edited={edited:?}): {short_a}",
                step_names.join(", ")
            ));
            if turns.len() > 6 {
                let drop_n = turns.len() - 6;
                turns.drain(0..drop_n);
            }
        }

        Ok(AiQuestionResponse {
            answer: res.answer,
            model: res.model,
            total_tokens: res.prompt_tokens + res.completion_tokens,
            usage_reported: res.usage_reported,
            excluded_hidden_paths: res.excluded_hidden_paths,
            mode: mode_label.to_string(),
            proposed_edits: applied_edits,
            agent_steps,
        })
    }
}

#[async_trait]
impl InteractiveRuntimePort for LightweightOnDemandRuntime {
    async fn analyze_repository(
        &self,
        req: AnalyzeRepoRequest,
    ) -> Result<serde_json::Value, ApplicationError> {
        let mut hidden_tests: Vec<(String, String)> = Vec::new();
        let zip_bytes = if let Some(ref gh_url) = req.github_url
            && !gh_url.trim().is_empty()
        {
            let pkg = clone_github_repo_to_package(gh_url).await?;
            hidden_tests = pkg.hidden_tests;
            pkg.workspace_zip
        } else if !req.use_sample_repo.unwrap_or(false)
            && let Some(ref b64) = req.archive_base64
            && !b64.trim().is_empty()
        {
            base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .map_err(|e| ApplicationError::Infrastructure(format!("invalid base64 zip: {e}")))?
        } else {
            let tpl = req
                .template_id
                .as_deref()
                .unwrap_or("shopsphere-fullstack-sqlite");
            let pkg = build_template_package(tpl);
            hidden_tests = pkg.hidden_tests;
            pkg.workspace_zip
        };

        let mut unpacked = SafeUnpacker::unpack_zip(&zip_bytes, None, ArchiveLimits::default())
            .map_err(|e| ApplicationError::Infrastructure(format!("unsafe archive: {e}")))?;
        Self::extract_hidden_files_from_unpacked(&mut unpacked, &mut hidden_tests);
        let proposal = RepoAnalyzer::analyze(&unpacked, req.name, None);
        let digest = unpacked.archive_digest.to_string();

        let _ = self.persist_repo_and_hidden(&digest, &unpacked, &hidden_tests)?;
        let public_cases = parse_public_cases_from_map(&unpacked.files);
        let hidden_count: usize = hidden_tests
            .iter()
            .map(|(fname, s)| Self::count_tests_in_file(fname, s))
            .sum();
        let file_paths: Vec<String> = unpacked
            .files
            .keys()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();

        if let Ok(mut repos) = self.repos.lock() {
            repos.insert(digest.clone(), unpacked);
        }

        Ok(serde_json::json!({
            "repository_digest": digest,
            "detected_languages": proposal.detected_languages,
            "lockfiles": proposal.lockfiles,
            "lockfile_mismatch": proposal.lockfile_mismatch,
            "confidence_score": proposal.confidence_score,
            "requires_recruiter_confirmation": proposal.requires_recruiter_confirmation,
            "warnings": proposal.warnings,
            "questions": proposal.questions,
            "proposed_manifest": proposal.proposed_manifest,
            "file_count": file_paths.len(),
            "files": file_paths,
            "public_test_count": public_cases.len(),
            "hidden_test_count": hidden_count,
        }))
    }

    async fn build_and_validate(
        &self,
        repository_digest: &str,
        environment_definition: &serde_json::Value,
    ) -> Result<Sha256Digest, ApplicationError> {
        let manifest = validate_manifest_value(environment_definition.clone())
            .map_err(|e| ApplicationError::Infrastructure(format!("manifest invalid: {e}")))?;
        let repo = self
            .repos
            .lock()
            .ok()
            .and_then(|g| g.get(repository_digest).cloned())
            .unwrap_or_else(|| {
                let safe_name = sanitize_digest(repository_digest);
                let base_dir = self.data_root.join("base-repos").join(&safe_name);
                if base_dir.exists()
                    && let Ok(unpacked) = load_unpacked_from_dir(&base_dir, repository_digest)
                {
                    return unpacked;
                }
                let pkg = build_template_package("shopsphere-fullstack-sqlite");
                SafeUnpacker::unpack_zip(&pkg.workspace_zip, None, ArchiveLimits::default())
                    .unwrap_or_else(|_| unreachable!())
            });

        let outcome = if self.docker_cfg.enabled {
            let pipeline = EnvironmentBuildPipeline::new(
                DockerBuildSandbox::new(
                    self.docker_cfg.clone(),
                    self.data_root.join("images"),
                    repository_digest,
                ),
                InMemoryBuildCache::default(),
            );
            pipeline
                .build(&manifest, &repo, SandboxLimits::default(), true, false)
                .await
                .map_err(|e| {
                    ApplicationError::Infrastructure(format!("docker build failed: {e}"))
                })?
        } else {
            let pipeline =
                EnvironmentBuildPipeline::new(LocalBuildSandbox, InMemoryBuildCache::default());
            pipeline
                .build(&manifest, &repo, SandboxLimits::default(), true, false)
                .await
                .map_err(|e| ApplicationError::Infrastructure(format!("build failed: {e}")))?
        };
        Ok(outcome.outcome.image_digest)
    }

    async fn provision_workspace(
        &self,
        ws: &WorkspaceMetadata,
        ver: &AssessmentVersion,
    ) -> Result<WorkspaceRuntimeInfo, ApplicationError> {
        let ws_dir = self
            .data_root
            .join("workspaces")
            .join(ws.workspace_id.to_string());
        let digest_str = ver.repository_digest.to_string();
        let safe_name = sanitize_digest(&digest_str);
        let base_dir = self.data_root.join("base-repos").join(&safe_name);

        if !ws_dir.exists() {
            let source_dir = if base_dir.exists() {
                base_dir
            } else {
                let pkg = build_template_package("shopsphere-fullstack-sqlite");
                let mut unpacked =
                    SafeUnpacker::unpack_zip(&pkg.workspace_zip, None, ArchiveLimits::default())
                        .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;
                let mut hidden_tests = pkg.hidden_tests;
                Self::extract_hidden_files_from_unpacked(&mut unpacked, &mut hidden_tests);
                self.persist_repo_and_hidden(&digest_str, &unpacked, &hidden_tests)?
            };
            cow_link_or_copy_dir(&source_dir, &ws_dir).map_err(|e| {
                ApplicationError::Infrastructure(format!("CoW workspace init failed: {e}"))
            })?;
        }

        let image_tag = ensure_workspace_image_tag(
            &self.data_root,
            &ws_dir,
            &self.docker_cfg,
            load_image_manifest(&self.data_root.join("images"), &digest_str)
                .map(|r| r.image_tag)
                .as_deref(),
        )
        .await
        .map_err(ApplicationError::Infrastructure)?;

        let hidden_count = self.hidden_test_count_for_digest(&digest_str);
        let title_from_readme = fs::read_to_string(ws_dir.join("README.md"))
            .ok()
            .and_then(|r| {
                r.lines()
                    .find_map(|l| l.trim().strip_prefix("# "))
                    .map(ToString::to_string)
            });
        let _ = fs::write(
            ws_dir.join(".ws_meta.json"),
            serde_json::json!({
                "repository_digest": digest_str,
                "image_tag": image_tag,
                "hidden_test_count": hidden_count,
                "title": title_from_readme,
                "organization_id": ws.organization_id.to_string(),
                "candidate_id": ws.candidate_id.to_string(),
            })
            .to_string(),
        );

        let entry = self.ensure_workspace_entry(
            ws.workspace_id,
            Some(ws.organization_id),
            Some(ws.candidate_id),
            Some(hidden_count),
            title_from_readme,
        )?;
        enforce_locked_os_permissions(&ws_dir);
        info!(
            workspace_id = %ws.workspace_id,
            hidden_tests = hidden_count,
            image_tag = %entry.image_tag,
            "provisioned CoW workspace paired with immutable Docker base image (0 containers running until run/preview/terminal)"
        );
        Ok(self.build_runtime_info(&entry))
    }

    async fn get_workspace_runtime(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<WorkspaceRuntimeInfo, ApplicationError> {
        let entry = self.ensure_workspace_entry(workspace_id, None, None, None, None)?;
        Ok(self.build_runtime_info(&entry))
    }

    async fn reconnect_workspace(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<WorkspaceRuntimeInfo, ApplicationError> {
        self.get_workspace_runtime(workspace_id).await
    }

    async fn list_files(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<WorkspaceFileEntry>, ApplicationError> {
        let entry = self.ensure_workspace_entry(workspace_id, None, None, None, None)?;
        entry
            .agent
            .files
            .sync_from_disk()
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;
        let entries = entry
            .agent
            .files
            .list_all_sorted()
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;
        let mut out = Vec::with_capacity(entries.len());
        for f in entries {
            if f.relative_path == ".ws_meta.json" || f.relative_path == ".preview.log" {
                continue;
            }
            let content_res = entry.agent.files.read(&f.relative_path);
            let sha = content_res
                .as_ref()
                .map(|r| r.sha256.to_string())
                .unwrap_or_default();
            out.push(WorkspaceFileEntry {
                readonly: is_locked_workspace_file(&f.relative_path),
                relative_path: f.relative_path,
                revision: f.revision,
                size_bytes: usize::try_from(f.size_bytes).unwrap_or(0),
                sha256: sha,
            });
        }
        Ok(out)
    }

    async fn read_file(
        &self,
        workspace_id: WorkspaceId,
        relative_path: &str,
    ) -> Result<WorkspaceFileContent, ApplicationError> {
        let entry = self.ensure_workspace_entry(workspace_id, None, None, None, None)?;
        let (clean_path, _) = resolve_safe_workspace_path(&entry.ws_dir, relative_path)
            .map_err(|e| ApplicationError::Domain(DomainError::Forbidden(e)))?;
        let res = entry.agent.files.read(&clean_path).map_err(|e| match e {
            FileSyncError::NotFound(p) => ApplicationError::Domain(DomainError::NotFound(format!(
                "workspace file not found: {p}"
            ))),
            other => ApplicationError::Infrastructure(other.to_string()),
        })?;
        let content = String::from_utf8(res.bytes).map_err(|_| {
            ApplicationError::Domain(DomainError::Validation(
                "file is binary or invalid UTF-8".to_string(),
            ))
        })?;
        Ok(WorkspaceFileContent {
            readonly: is_locked_workspace_file(&res.relative_path),
            relative_path: res.relative_path,
            content,
            revision: res.revision,
            sha256: res.sha256.to_string(),
        })
    }

    async fn write_file(
        &self,
        workspace_id: WorkspaceId,
        req: WriteWorkspaceFileRequest,
    ) -> Result<WorkspaceFileContent, ApplicationError> {
        let entry = self.ensure_workspace_entry(workspace_id, None, None, None, None)?;
        let (clean_path, _) = resolve_safe_workspace_path(&entry.ws_dir, &req.relative_path)
            .map_err(|e| ApplicationError::Domain(DomainError::Forbidden(e)))?;
        if is_locked_workspace_file(&clean_path) {
            return Err(ApplicationError::Domain(DomainError::Forbidden(format!(
                "file '{}' is locked read-only and cannot be modified",
                clean_path
            ))));
        }
        entry
            .agent
            .files
            .sync_from_disk()
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;
        let bytes = req.content.into_bytes();
        let digest = sha256_digest(&bytes);
        let op_seq = entry.op_seq.fetch_add(1, Ordering::SeqCst);

        let existing = entry.agent.files.read(&clean_path);
        let op = match existing {
            Ok(curr) => FileSyncOperation::Update {
                relative_path: clean_path.clone(),
                op_seq,
                expected_revision: req.expected_revision.unwrap_or(curr.revision),
                bytes: bytes.clone(),
                sha256: digest.clone(),
            },
            Err(FileSyncError::NotFound(_)) => FileSyncOperation::Create {
                relative_path: clean_path.clone(),
                op_seq,
                bytes: bytes.clone(),
                sha256: digest.clone(),
            },
            Err(e) => return Err(ApplicationError::Infrastructure(e.to_string())),
        };

        let outcome = entry.agent.files.apply(op).map_err(|e| match e {
            FileSyncError::Frozen(_) => ApplicationError::Domain(DomainError::Forbidden(
                "workspace is frozen after submission".to_string(),
            )),
            FileSyncError::VersionConflict {
                expected, current, ..
            } => ApplicationError::Domain(DomainError::ConcurrencyConflict {
                expected,
                actual: current,
            }),
            FileSyncError::UnsafePath(p) => {
                ApplicationError::Domain(DomainError::Forbidden(format!("invalid path: {p}")))
            }
            other => ApplicationError::Infrastructure(other.to_string()),
        })?;

        Ok(WorkspaceFileContent {
            readonly: is_locked_workspace_file(&clean_path),
            relative_path: clean_path,
            content: String::from_utf8_lossy(&bytes).into_owned(),
            revision: outcome.revision,
            sha256: digest.to_string(),
        })
    }

    async fn get_test_cases(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<WorkspaceTestCasesResponse, ApplicationError> {
        let entry = self.ensure_workspace_entry(workspace_id, None, None, None, None)?;
        let last = entry.last_test_run.lock().ok().and_then(|g| g.clone());
        let public_cases = parse_public_test_cases(&entry.ws_dir, last.as_ref());
        Ok(WorkspaceTestCasesResponse {
            public_cases,
            hidden_test_count: entry.hidden_test_count,
            last_run_exit_code: last.as_ref().map(|r| r.exit_code),
            last_run_stdout: last.as_ref().map(|r| r.stdout.clone()).unwrap_or_default(),
            last_run_stderr: last.as_ref().map(|r| r.stderr.clone()).unwrap_or_default(),
        })
    }

    async fn run_tests(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<TestRunOutput, ApplicationError> {
        let entry = self.ensure_workspace_entry(workspace_id, None, None, None, None)?;
        let _ = overlay_pristine_locked_for_ws(&self.data_root, &entry.ws_dir);
        enforce_locked_os_permissions(&entry.ws_dir);
        let _permit = self
            .sandbox_permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| {
                ApplicationError::Infrastructure("sandbox concurrency limiter closed".to_string())
            })?;
        let image_tag = ensure_workspace_image_tag(
            &self.data_root,
            &entry.ws_dir,
            &self.docker_cfg,
            Some(&entry.image_tag),
        )
        .await
        .map_err(ApplicationError::Infrastructure)?;
        let (exit_code, stdout, stderr) = run_workspace_test_command(
            &entry.ws_dir,
            &self.data_root,
            &self.docker_cfg,
            Some(&image_tag),
            120,
        )
        .await
        .map_err(ApplicationError::Infrastructure)?;

        let mut result = TestRunOutput {
            exit_code,
            stdout,
            stderr,
            cases: Vec::new(),
            hidden_test_count: entry.hidden_test_count,
        };
        result.cases = parse_public_test_cases(&entry.ws_dir, Some(&result));

        if let Ok(mut guard) = entry.last_test_run.lock() {
            *guard = Some(result.clone());
        }
        Ok(result)
    }

    async fn start_preview(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<WorkspaceRuntimeInfo, ApplicationError> {
        let entry = self.ensure_workspace_entry(workspace_id, None, None, None, None)?;

        let existing_port = entry.preview.lock().ok().and_then(|mut g| {
            if let Some(proc) = g.as_mut() {
                if let Some(ch) = proc.child.as_mut()
                    && ch.try_wait().ok().flatten().is_some()
                {
                    *g = None;
                    return None;
                }
                return Some(proc.port);
            }
            None
        });
        if let Some(port) = existing_port {
            let _ = self.register_preview_route(&entry, port).await;
            return Ok(self.build_runtime_info(&entry));
        }

        if !supports_live_preview(&entry.ws_dir) {
            return Err(ApplicationError::Infrastructure(
                "This assessment is a unit-test / CLI project with no live HTTP web server — preview mode is not required. Use Run Tests or Terminal instead."
                    .to_string(),
            ));
        }

        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .map_err(|e| ApplicationError::Infrastructure(format!("ephemeral port failed: {e}")))?;
        let app_port = listener
            .local_addr()
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?
            .port();
        drop(listener);

        if self.docker_cfg.enabled {
            let _permit = self
                .sandbox_permits
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| {
                    ApplicationError::Infrastructure(
                        "sandbox concurrency limiter closed".to_string(),
                    )
                })?;
            let image_tag = ensure_workspace_image_tag(
                &self.data_root,
                &entry.ws_dir,
                &self.docker_cfg,
                Some(&entry.image_tag),
            )
            .await
            .map_err(ApplicationError::Infrastructure)?;

            let docker_bin = resolve_docker_bin().ok_or_else(|| {
                ApplicationError::Infrastructure("docker CLI not found in PATH".to_string())
            })?;

            let mut wait_budget = Duration::from_secs(12);
            let preview_cmd = if entry.ws_dir.join("backend/manage.py").exists() {
                wait_budget = Duration::from_secs(15);
                format!(
                    "/opt/venv/bin/python backend/manage.py migrate --run-syncdb --noinput >/dev/null 2>&1 || true; exec /opt/venv/bin/python backend/manage.py runserver 0.0.0.0:{app_port} --noreload"
                )
            } else if entry.ws_dir.join("app.py").exists() {
                wait_budget = Duration::from_secs(15);
                format!(
                    "export HOST=0.0.0.0 PORT={app_port} FLASK_RUN_PORT={app_port}; exec /opt/venv/bin/python app.py"
                )
            } else if entry.ws_dir.join("mvnw").exists() || entry.ws_dir.join("pom.xml").exists() {
                wait_budget = Duration::from_secs(50);
                format!(
                    "exec mvn -o -Dmaven.repo.local=/opt/m2 spring-boot:run -Dspring-boot.run.arguments=\"--server.port={app_port} --server.address=0.0.0.0\""
                )
            } else {
                let entry_file = if entry.ws_dir.join("server.js").exists() {
                    "server.js"
                } else if entry.ws_dir.join("src/server.js").exists() {
                    "src/server.js"
                } else {
                    return Err(ApplicationError::Infrastructure(
                        "No web server entrypoint detected for this project (expected server.js, src/server.js, backend/manage.py, or pom.xml)."
                            .to_string(),
                    ));
                };
                let pkg_raw =
                    fs::read_to_string(entry.ws_dir.join("package.json")).unwrap_or_default();
                let bind0_setup = "cat >/tmp/_bind0.js <<'B0EOF'\nconst n=require('node:net'),o=n.Server.prototype.listen;n.Server.prototype.listen=function(...a){if(a[0]&&typeof a[0]==='object'&&(a[0].host==='127.0.0.1'||a[0].host==='localhost'))a[0]={...a[0],host:'0.0.0.0'};else if(typeof a[1]==='string'&&(a[1]==='127.0.0.1'||a[1]==='localhost'))a[1]='0.0.0.0';return o.apply(this,a);};\nB0EOF";
                if pkg_raw.contains("\"mongodb-memory-server\"") {
                    wait_budget = Duration::from_secs(25);
                    format!(
                        "{bind0_setup}\nexport HOST=0.0.0.0 PORT={app_port} PREVIEW_ENTRY={entry_file}; exec node --no-warnings --require=/tmp/_bind0.js -e 'const {{MongoMemoryServer}}=require(\"/opt/deps/node_modules/mongodb-memory-server\");(async()=>{{const bin=process.env.MONGOMS_SYSTEM_BINARY?{{systemBinary:process.env.MONGOMS_SYSTEM_BINARY}}:{{downloadDir:process.env.MONGOMS_DOWNLOAD_DIR||\"/opt/mongo-cache\"}};const m=await MongoMemoryServer.create({{binary:bin}});process.env.MONGODB_URI=m.getUri();process.env.MONGO_URI=process.env.MONGODB_URI;require(\"./\"+process.env.PREVIEW_ENTRY);const c=async()=>{{try{{await m.stop()}}catch{{}}process.exit(0)}};process.on(\"SIGTERM\",c);process.on(\"SIGINT\",c);}})();'"
                    )
                } else {
                    format!(
                        "{bind0_setup}\nexport HOST=0.0.0.0 PORT={app_port}; exec node --no-warnings --require=/tmp/_bind0.js {entry_file}"
                    )
                }
            };

            let abs_ws = abs_data_root(&entry.ws_dir);
            let cname = format!(
                "ws-preview-{}-{}",
                workspace_id.as_uuid().simple(),
                app_port
            );
            let _ = Command::new(&docker_bin)
                .args(["rm", "-f", &cname])
                .output()
                .await;

            let ws_label = format!("cloud-ide.workspace={workspace_id}");
            let mut dargs: Vec<String> = vec![
                "run".into(),
                "-d".into(),
                "--init".into(),
                "--name".into(),
                cname.clone(),
                "--label".into(),
                ws_label,
                "--user".into(),
                "65532:65532".into(),
                "--read-only".into(),
                "--tmpfs".into(),
                "/tmp:rw,nosuid,nodev,size=256m".into(),
                "--add-host=metadata.google.internal:127.0.0.1".into(),
                "--cap-drop=ALL".into(),
                "--security-opt=no-new-privileges".into(),
                "--pids-limit".into(),
                self.docker_cfg.run_pids_limit.to_string(),
                "--memory".into(),
                self.docker_cfg.run_memory_limit.clone(),
                "--cpus".into(),
                self.docker_cfg.run_cpu_limit.clone(),
                "-p".into(),
                format!("127.0.0.1:{app_port}:{app_port}"),
            ];
            if let Ok(net) = std::env::var("DOCKER_PREVIEW_NETWORK")
                && !net.trim().is_empty()
            {
                dargs.push("--network".into());
                dargs.push(net.trim().to_string());
            }
            dargs.extend([
                "-e".into(),
                "HOME=/tmp".into(),
                "-e".into(),
                "HOST=0.0.0.0".into(),
                "-e".into(),
                format!("PORT={app_port}"),
                "-e".into(),
                "NODE_PATH=/opt/deps/node_modules".into(),
                "-e".into(),
                "MONGOMS_DOWNLOAD_DIR=/opt/mongo-cache".into(),
                "-e".into(),
                "MAVEN_OPTS=-Dmaven.repo.local=/opt/m2".into(),
                "-e".into(),
                "PATH=/opt/venv/bin:/opt/deps/node_modules/.bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into(),
                "-v".into(),
                format!("{}:/workspace", abs_ws.display()),
                "-w".into(),
                "/workspace".into(),
                image_tag.clone(),
                "/bin/sh".into(),
                "-c".into(),
                preview_cmd.clone(),
            ]);

            let out = Command::new(&docker_bin)
                .args(&dargs)
                .output()
                .await
                .map_err(|e| {
                    ApplicationError::Infrastructure(format!(
                        "failed starting preview container: {e}"
                    ))
                })?;
            if !out.status.success() {
                return Err(ApplicationError::Infrastructure(format!(
                    "docker run preview failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                )));
            }

            if let Err(err) = Self::wait_for_docker_preview(
                &docker_bin,
                &cname,
                app_port,
                &self.http,
                wait_budget,
            )
            .await
            {
                let _ = Command::new(&docker_bin)
                    .args(["rm", "-f", &cname])
                    .output()
                    .await;
                return Err(err);
            }

            if let Err(err) = self.register_preview_route(&entry, app_port).await {
                let _ = Command::new(&docker_bin)
                    .args(["rm", "-f", &cname])
                    .output()
                    .await;
                return Err(err);
            }

            if let Ok(mut guard) = entry.preview.lock() {
                *guard = Some(PreviewProcess {
                    port: app_port,
                    container_name: Some(cname),
                    child: None,
                });
            }

            info!(workspace_id = %workspace_id, port = app_port, image_tag = %image_tag, "started on-demand Docker preview container");
            return Ok(self.build_runtime_info(&entry));
        }

        let log_path = entry.ws_dir.join(".preview.log");
        let stdout_log = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&log_path)
            .ok()
            .map(std::process::Stdio::from);
        let stderr_log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .ok()
            .map(std::process::Stdio::from);

        let mut wait_budget = Duration::from_secs(6);
        let mut cmd = if entry.ws_dir.join("backend/manage.py").exists() {
            let req_path = entry.ws_dir.join("requirements.txt");
            let pytest_bin = ensure_python_pytest(&self.data_root, &req_path)
                .await
                .map_err(ApplicationError::Infrastructure)?;
            let python_bin = pytest_bin
                .parent()
                .map(|p| p.join("python"))
                .unwrap_or_else(|| PathBuf::from("python3"));
            let _ = Command::new(&python_bin)
                .args(["backend/manage.py", "migrate", "--run-syncdb", "--noinput"])
                .current_dir(&entry.ws_dir)
                .env_clear()
                .env("PATH", safe_node_path())
                .output()
                .await;
            wait_budget = Duration::from_secs(10);
            let mut c = Command::new(python_bin);
            c.args([
                "backend/manage.py",
                "runserver",
                &format!("127.0.0.1:{app_port}"),
                "--noreload",
            ])
            .env_clear()
            .env("PATH", safe_node_path());
            c
        } else if entry.ws_dir.join("app.py").exists() {
            let req_path = entry.ws_dir.join("requirements.txt");
            let pytest_bin = ensure_python_pytest(&self.data_root, &req_path)
                .await
                .map_err(ApplicationError::Infrastructure)?;
            let python_bin = pytest_bin
                .parent()
                .map(|p| p.join("python"))
                .unwrap_or_else(|| PathBuf::from("python3"));
            wait_budget = Duration::from_secs(12);
            let mut c = Command::new(python_bin);
            c.args(["app.py"])
                .env_clear()
                .env("HOST", "127.0.0.1")
                .env("PORT", app_port.to_string())
                .env("FLASK_RUN_PORT", app_port.to_string())
                .env("PATH", safe_node_path());
            c
        } else if entry.ws_dir.join("mvnw").exists() || entry.ws_dir.join("pom.xml").exists() {
            wait_budget = Duration::from_secs(45);
            let home_dir = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
            let mut c = if entry.ws_dir.join("mvnw").exists() {
                let mut m = Command::new("sh");
                m.args([
                    "mvnw",
                    "spring-boot:run",
                    &format!("-Dspring-boot.run.arguments=--server.port={app_port}"),
                ]);
                m
            } else {
                let mut m = Command::new("mvn");
                m.args([
                    "spring-boot:run",
                    &format!("-Dspring-boot.run.arguments=--server.port={app_port}"),
                ]);
                m
            };
            c.env_clear()
                .env("PATH", safe_node_path())
                .env("HOME", home_dir);
            c
        } else {
            let entry_file = if entry.ws_dir.join("server.js").exists() {
                "server.js"
            } else if entry.ws_dir.join("src/server.js").exists() {
                "src/server.js"
            } else {
                return Err(ApplicationError::Infrastructure(
                    "No web server entrypoint detected for this project (expected server.js, src/server.js, backend/manage.py, or pom.xml)."
                        .to_string(),
                ));
            };

            let pkg_raw = fs::read_to_string(entry.ws_dir.join("package.json")).unwrap_or_default();
            let uses_mongo_mem =
                pkg_raw.contains("\"mongodb-memory-server\"") || pkg_raw.contains("\"mongoose\"");
            if uses_mongo_mem {
                ensure_node_jest_modules(&entry.ws_dir, &self.data_root)
                    .await
                    .map_err(ApplicationError::Infrastructure)?;
            }

            let abs_root = abs_data_root(&self.data_root);
            let mongo_cache = abs_root.join("toolchains").join("mongodb-cache");
            let _ = fs::create_dir_all(&mongo_cache);
            let home_dir = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());

            if pkg_raw.contains("\"mongodb-memory-server\"") {
                wait_budget = Duration::from_secs(20);
                let mut c = Command::new("node");
                c.args([
                    "--no-warnings",
                    "-e",
                    r#"
const { MongoMemoryServer } = require("mongodb-memory-server");
(async () => {
  const mongod = await MongoMemoryServer.create();
  process.env.MONGODB_URI = mongod.getUri();
  process.env.MONGO_URI = process.env.MONGODB_URI;
  require("./" + process.env.PREVIEW_ENTRY);
  const cleanup = async () => { try { await mongod.stop(); } catch {} process.exit(0); };
  process.on("SIGTERM", cleanup);
  process.on("SIGINT", cleanup);
})();
"#,
                ])
                .env_clear()
                .env("PATH", safe_node_path())
                .env("HOME", home_dir)
                .env("MONGOMS_DOWNLOAD_DIR", mongo_cache)
                .env("PREVIEW_ENTRY", entry_file)
                .env("PORT", app_port.to_string());
                c
            } else {
                let mut c = Command::new("node");
                c.arg("--no-warnings")
                    .arg(entry_file)
                    .env_clear()
                    .env("PATH", safe_node_path())
                    .env("HOME", home_dir)
                    .env("PORT", app_port.to_string());
                c
            }
        };

        cmd.current_dir(&entry.ws_dir).kill_on_drop(true);
        if let Some(s) = stdout_log {
            cmd.stdout(s);
        }
        if let Some(s) = stderr_log {
            cmd.stderr(s);
        }

        let mut child = cmd.spawn().map_err(|e| {
            ApplicationError::Infrastructure(format!("failed starting preview: {e}"))
        })?;

        if let Err(err) = Self::wait_for_tcp(app_port, wait_budget).await {
            let _ = child.kill().await;
            let _ = child.wait().await;
            if let Some(trace) = read_preview_log_tail(&entry.ws_dir) {
                return Err(ApplicationError::Infrastructure(format!(
                    "preview server failed to start:\n{trace}"
                )));
            }
            return Err(err);
        }

        if let Err(err) = self.register_preview_route(&entry, app_port).await {
            let _ = child.kill().await;
            return Err(err);
        }

        if let Ok(mut guard) = entry.preview.lock() {
            *guard = Some(PreviewProcess {
                port: app_port,
                container_name: None,
                child: Some(child),
            });
        }

        info!(workspace_id = %workspace_id, port = app_port, "started on-demand preview server");
        Ok(self.build_runtime_info(&entry))
    }

    async fn stop_preview(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<WorkspaceRuntimeInfo, ApplicationError> {
        let entry = self.ensure_workspace_entry(workspace_id, None, None, None, None)?;
        let prev = entry.preview.lock().ok().and_then(|mut g| g.take());
        if let Some(proc) = prev {
            let port = proc.port;
            stop_preview_proc(proc).await;
            self.deregister_preview_route(workspace_id, port).await;
            info!(workspace_id = %workspace_id, port = port, "stopped on-demand preview server");
        }
        Ok(self.build_runtime_info(&entry))
    }

    async fn open_terminal(
        &self,
        workspace_id: WorkspaceId,
        rows: u16,
        cols: u16,
    ) -> Result<Box<dyn WorkspacePtySession>, ApplicationError> {
        let entry = self.ensure_workspace_entry(workspace_id, None, None, None, None)?;
        let pty_id = entry
            .agent
            .ptys
            .open_pty(rows, cols)
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;
        entry.active_terminals.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(WorkspaceEntryPtySession {
            entry,
            pty_id,
            closed: AtomicBool::new(false),
        }))
    }

    async fn ask_ai(
        &self,
        auth: &AuthContext,
        workspace_id: WorkspaceId,
        ai_cfg: AiRuntimeConfig,
        req: AiQuestionRequest,
    ) -> Result<AiQuestionResponse, ApplicationError> {
        self.run_ai_internal(auth, workspace_id, ai_cfg, req, None)
            .await
    }

    async fn ask_ai_stream(
        &self,
        auth: &AuthContext,
        workspace_id: WorkspaceId,
        ai_cfg: AiRuntimeConfig,
        req: AiQuestionRequest,
        tx: tokio::sync::mpsc::Sender<AiStreamChunkDto>,
    ) -> Result<AiQuestionResponse, ApplicationError> {
        self.run_ai_internal(auth, workspace_id, ai_cfg, req, Some(tx))
            .await
    }

    async fn finalize_and_grade(
        &self,
        auth: &AuthContext,
        ws: &WorkspaceMetadata,
        ver: &AssessmentVersion,
        idempotency_key: IdempotencyKey,
    ) -> Result<serde_json::Value, ApplicationError> {
        let entry = self.ensure_workspace_entry(
            ws.workspace_id,
            Some(ws.organization_id),
            Some(ws.candidate_id),
            None,
            None,
        )?;

        let prev = entry.preview.lock().ok().and_then(|mut g| g.take());
        if let Some(proc) = prev {
            let port = proc.port;
            stop_preview_proc(proc).await;
            self.deregister_preview_route(ws.workspace_id, port).await;
        }

        let (sub, created) = self
            .grading
            .finalize_submission(
                auth,
                &entry.agent,
                ws.session_id,
                ws.assessment_version_id,
                ver.repository_digest.clone(),
                idempotency_key,
                Utc::now(),
            )
            .await
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;

        let eval = self
            .grading
            .evaluate_submission(
                sub.submission_id,
                &ver.repository_digest,
                Duration::from_secs(30),
            )
            .await
            .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;

        warn!(
            workspace_id = %ws.workspace_id,
            submission_id = %sub.submission_id,
            passed = eval.passed_tests,
            total = eval.total_tests,
            "workspace frozen and hidden evaluation completed"
        );

        Ok(serde_json::json!({
            "created": created,
            "submission": sub,
            "evaluation": eval,
        }))
    }

    async fn reset_workspace(&self, workspace_id: WorkspaceId) -> Result<(), ApplicationError> {
        let removed = self
            .workspaces
            .lock()
            .ok()
            .and_then(|mut g| g.remove(&workspace_id));
        if let Some(entry) = removed {
            let prev = entry.preview.lock().ok().and_then(|mut g| g.take());
            if let Some(proc) = prev {
                let port = proc.port;
                stop_preview_proc(proc).await;
                self.deregister_preview_route(workspace_id, port).await;
            }
        }
        let ws_dir = self
            .data_root
            .join("workspaces")
            .join(workspace_id.to_string());
        if ws_dir.exists() {
            restore_writable_permissions(&ws_dir);
            if fs::remove_dir_all(&ws_dir).is_err() && self.docker_cfg.enabled {
                let abs_ws = abs_data_root(&ws_dir);
                if let Some(docker_bin) = resolve_docker_bin() {
                    let cleanup_img = self
                        .docker_cfg
                        .qualify_image(&self.docker_cfg.cpp_base_image);
                    let _ = Command::new(docker_bin)
                        .args([
                            "run",
                            "--rm",
                            "--user",
                            "65532:65532",
                            "--network=none",
                            "--cap-drop=ALL",
                            "--security-opt=no-new-privileges",
                            "-v",
                            &format!("{}:/workspace", abs_ws.display()),
                            &cleanup_img,
                            "/bin/sh",
                            "-c",
                            "chmod -R u+rwX /workspace 2>/dev/null || true; rm -rf /workspace/* /workspace/.[!.]* /workspace/..?* 2>/dev/null || true",
                        ])
                        .output()
                        .await;
                    restore_writable_permissions(&ws_dir);
                }
            }
            if ws_dir.exists() {
                fs::remove_dir_all(&ws_dir).map_err(|e| {
                    ApplicationError::Infrastructure(format!("failed removing workspace dir: {e}"))
                })?;
            }
        }
        Ok(())
    }

    async fn purge_workspace(&self, workspace_id: WorkspaceId) -> Result<(), ApplicationError> {
        if self.docker_cfg.enabled
            && let Some(docker_bin) = resolve_docker_bin()
        {
            let prefix = workspace_id.as_uuid().simple().to_string();
            let mut ids: Vec<String> = Vec::new();
            for filter_arg in [
                format!("label=cloud-ide.workspace={workspace_id}"),
                format!("name={prefix}"),
            ] {
                if let Ok(out) = Command::new(&docker_bin)
                    .args(["ps", "-a", "-q", "--filter", &filter_arg])
                    .output()
                    .await
                {
                    for id in std::str::from_utf8(&out.stdout)
                        .unwrap_or_default()
                        .lines()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        if !ids.iter().any(|existing| existing == id) {
                            ids.push(id.to_string());
                        }
                    }
                }
            }
            if !ids.is_empty() {
                let mut rm_cmd = Command::new(&docker_bin);
                rm_cmd.args(["rm", "-f"]);
                for id in &ids {
                    rm_cmd.arg(id);
                }
                match rm_cmd.output().await {
                    Ok(out) if !out.status.success() => {
                        warn!(
                            workspace_id = %workspace_id,
                            stderr = %String::from_utf8_lossy(&out.stderr),
                            "docker container cleanup reported non-zero status"
                        );
                    }
                    Err(err) => {
                        warn!(workspace_id = %workspace_id, error = %err, "docker container cleanup failed");
                    }
                    _ => {}
                }
            }
        }
        self.reset_workspace(workspace_id).await
    }

    async fn reset_workspace_code(
        &self,
        workspace_id: WorkspaceId,
        ver: &AssessmentVersion,
    ) -> Result<WorkspaceRuntimeInfo, ApplicationError> {
        let old_entry = self.ensure_workspace_entry(workspace_id, None, None, None, None)?;
        let org_id = old_entry.organization_id;
        let cand_id = old_entry.candidate_id;
        drop(old_entry);

        self.reset_workspace(workspace_id).await?;

        let ws_dir = self
            .data_root
            .join("workspaces")
            .join(workspace_id.to_string());
        let digest_str = ver.repository_digest.to_string();
        let safe_name = sanitize_digest(&digest_str);
        let base_dir = self.data_root.join("base-repos").join(&safe_name);
        let source_dir = if base_dir.exists() {
            base_dir
        } else {
            let pkg = build_template_package("shopsphere-fullstack-sqlite");
            let unpacked =
                SafeUnpacker::unpack_zip(&pkg.workspace_zip, None, ArchiveLimits::default())
                    .map_err(|e| ApplicationError::Infrastructure(e.to_string()))?;
            self.persist_repo_and_hidden(&digest_str, &unpacked, &pkg.hidden_tests)?
        };
        cow_link_or_copy_dir(&source_dir, &ws_dir)
            .map_err(|e| ApplicationError::Infrastructure(format!("CoW reset failed: {e}")))?;

        let hidden_count = self.hidden_test_count_for_digest(&digest_str);
        let title_from_readme = fs::read_to_string(ws_dir.join("README.md"))
            .ok()
            .and_then(|r| {
                r.lines()
                    .find_map(|l| l.trim().strip_prefix("# "))
                    .map(ToString::to_string)
            });
        let _ = fs::write(
            ws_dir.join(".ws_meta.json"),
            serde_json::json!({
                "repository_digest": digest_str,
                "hidden_test_count": hidden_count,
                "title": title_from_readme,
                "organization_id": org_id.to_string(),
                "candidate_id": cand_id.to_string(),
            })
            .to_string(),
        );

        let fresh_entry = self.ensure_workspace_entry(
            workspace_id,
            Some(org_id),
            Some(cand_id),
            Some(hidden_count),
            title_from_readme,
        )?;
        enforce_locked_os_permissions(&ws_dir);
        Ok(self.build_runtime_info(&fresh_entry))
    }

    async fn compute_workspace_code_diff(
        &self,
        workspace_id: WorkspaceId,
        ver: &AssessmentVersion,
    ) -> Result<serde_json::Value, ApplicationError> {
        let safe_name = sanitize_digest(ver.repository_digest.as_str());
        let base_dir = self.data_root.join("base-repos").join(&safe_name);
        let ws_dir = self
            .data_root
            .join("workspaces")
            .join(workspace_id.to_string());

        let base_files: HashMap<String, String> = if base_dir.exists() {
            list_relative_files(&base_dir)
                .into_iter()
                .filter(|p| {
                    p != ".ws_meta.json" && !p.starts_with("data/") && !p.ends_with(".sqlite")
                })
                .filter_map(|p| fs::read_to_string(base_dir.join(&p)).ok().map(|c| (p, c)))
                .collect()
        } else {
            HashMap::new()
        };

        let curr_files: HashMap<String, String> = if ws_dir.exists() {
            list_relative_files(&ws_dir)
                .into_iter()
                .filter(|p| {
                    p != ".ws_meta.json" && !p.starts_with("data/") && !p.ends_with(".sqlite")
                })
                .filter_map(|p| fs::read_to_string(ws_dir.join(&p)).ok().map(|c| (p, c)))
                .collect()
        } else {
            HashMap::new()
        };

        let mut all_paths: Vec<String> = base_files
            .keys()
            .chain(curr_files.keys())
            .cloned()
            .collect();
        all_paths.sort();
        all_paths.dedup();

        let mut modified_files = Vec::new();
        let mut unchanged_count = 0usize;

        for rel in all_paths {
            match (base_files.get(&rel), curr_files.get(&rel)) {
                (Some(starter), Some(current)) if starter == current => {
                    unchanged_count += 1;
                }
                (Some(starter), Some(current)) => {
                    modified_files.push(serde_json::json!({
                        "relative_path": rel,
                        "status": "modified",
                        "starter_content": starter,
                        "current_content": current,
                    }));
                }
                (None, Some(current)) => {
                    modified_files.push(serde_json::json!({
                        "relative_path": rel,
                        "status": "added",
                        "starter_content": "",
                        "current_content": current,
                    }));
                }
                (Some(starter), None) => {
                    modified_files.push(serde_json::json!({
                        "relative_path": rel,
                        "status": "deleted",
                        "starter_content": starter,
                        "current_content": "",
                    }));
                }
                (None, None) => {}
            }
        }

        Ok(serde_json::json!({
            "modified_files": modified_files,
            "unchanged_count": unchanged_count,
        }))
    }

    async fn evaluate_hidden(
        &self,
        _auth: &AuthContext,
        ws: &WorkspaceMetadata,
        ver: &AssessmentVersion,
    ) -> Result<serde_json::Value, ApplicationError> {
        let entry = self.ensure_workspace_entry(
            ws.workspace_id,
            Some(ws.organization_id),
            Some(ws.candidate_id),
            None,
            None,
        )?;
        let temp_sub = SubmissionRecord {
            submission_id: platform_types::SubmissionId::new_v4(),
            organization_id: ws.organization_id,
            candidate_id: ws.candidate_id,
            session_id: ws.session_id,
            workspace_id: ws.workspace_id,
            assessment_version_id: ws.assessment_version_id,
            repository_digest: ver.repository_digest.clone(),
            final_high_water_mark: entry.op_seq.load(Ordering::SeqCst),
            content_digest: ver.repository_digest.clone(),
            idempotency_key: IdempotencyKey::parse(format!("check-{}", Uuid::new_v4()))
                .unwrap_or_else(|_| unreachable!()),
            immutable: false,
            created_at: Utc::now(),
        };
        let grader = IsolatedHiddenGrader {
            data_root: self.data_root.clone(),
            docker_cfg: self.docker_cfg.clone(),
            sandbox_permits: Arc::clone(&self.sandbox_permits),
        };
        let eval = grader
            .run_hidden_tests(&temp_sub, &ver.repository_digest, Duration::from_secs(30))
            .await
            .map_err(ApplicationError::Infrastructure)?;

        Ok(serde_json::json!({
            "closed": false,
            "evaluation": eval,
        }))
    }

    async fn search_workspace_files(
        &self,
        workspace_id: WorkspaceId,
        query: &str,
    ) -> Result<Vec<WorkspaceSearchMatch>, ApplicationError> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let entry = self.ensure_workspace_entry(workspace_id, None, None, None, None)?;
        let mut hits = Vec::new();
        for rel in list_relative_files(&entry.ws_dir) {
            if hits.len() >= 60 {
                break;
            }
            if let Ok(text) = fs::read_to_string(entry.ws_dir.join(&rel)) {
                for (idx, line) in text.lines().enumerate() {
                    if line.to_ascii_lowercase().contains(&q) {
                        hits.push(WorkspaceSearchMatch {
                            path: rel.clone(),
                            line: idx + 1,
                            text: line.trim().to_string(),
                        });
                        if hits.len() >= 60 {
                            break;
                        }
                    }
                }
            }
        }
        Ok(hits)
    }

    async fn list_ai_keys(&self) -> Result<Vec<AiKeyStatusDto>, ApplicationError> {
        Ok(list_gemini_keys_masked()
            .into_iter()
            .map(|k| AiKeyStatusDto {
                id: k.id,
                masked: k.masked,
                cooled_down_secs: k.cooled_down_secs,
            })
            .collect())
    }

    async fn add_ai_key(&self, raw_key: &str) -> Result<AiKeyStatusDto, ApplicationError> {
        let added = add_gemini_key(raw_key).map_err(ApplicationError::Infrastructure)?;
        Ok(AiKeyStatusDto {
            id: added.id,
            masked: added.masked,
            cooled_down_secs: added.cooled_down_secs,
        })
    }

    async fn remove_ai_key(&self, key_id: &str) -> Result<bool, ApplicationError> {
        remove_gemini_key_by_id(key_id).map_err(ApplicationError::Infrastructure)
    }
}

fn read_preview_log_tail(ws_dir: &Path) -> Option<String> {
    let raw = fs::read_to_string(ws_dir.join(".preview.log")).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let len = trimmed.len();
    let tail = if len > 4096 {
        &trimmed[len.saturating_sub(4096)..]
    } else {
        trimmed
    };
    Some(tail.to_string())
}

fn sanitize_digest(digest: &str) -> String {
    digest
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn discover_public_test_files(ws_dir: &Path) -> Vec<String> {
    list_relative_files(ws_dir)
        .into_iter()
        .filter(|rel| {
            !rel.contains("hidden")
                && !rel.starts_with(".platform")
                && !rel.starts_with("frontend/")
                && (rel.ends_with(".test.js")
                    || rel.ends_with(".spec.js")
                    || (rel.ends_with(".py")
                        && (rel.contains("tests/")
                            || rel.ends_with("_test.py")
                            || rel.ends_with("/tests.py")
                            || rel == "tests.py"))
                    || rel.ends_with("Test.java")
                    || rel.ends_with("Tests.java")
                    || (rel.starts_with("tests/") && rel.ends_with(".cpp")))
        })
        .collect()
}

fn extract_test_names_from_source(rel_path: &str, source: &str) -> Vec<(usize, String)> {
    if rel_path.ends_with(".js") || rel_path.ends_with(".mjs") {
        return extract_test_names_from_js(source);
    }
    let mut names = Vec::new();
    if rel_path.ends_with(".py") {
        for line in source.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed
                .strip_prefix("def test_")
                .or_else(|| trimmed.strip_prefix("async def test_"))
                && let Some(end) = rest.find('(')
            {
                names.push((names.len(), format!("test_{}", &rest[..end])));
            }
        }
        return names;
    }
    if rel_path.ends_with(".cpp") {
        for line in source.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("void test_")
                && let Some(end) = rest.find('(')
            {
                names.push((names.len(), format!("test_{}", &rest[..end])));
            }
        }
        return names;
    }
    if rel_path.ends_with(".java") {
        let lines: Vec<&str> = source.lines().collect();
        for (idx, line) in lines.iter().enumerate() {
            if line.trim().starts_with("@Test")
                && let Some(sig) = lines.get(idx + 1)
                && let Some(void_idx) = sig.find("void ")
                && let Some(paren_idx) = sig[void_idx + 5..].find('(')
            {
                let name = sig[void_idx + 5..void_idx + 5 + paren_idx].trim();
                if !name.is_empty() {
                    names.push((names.len(), name.to_string()));
                }
            }
        }
    }
    names
}

fn extract_test_names_from_js(source: &str) -> Vec<(usize, String)> {
    let mut names = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim();
        let after_fn = trimmed
            .strip_prefix("test(")
            .or_else(|| trimmed.strip_prefix("it("));
        if let Some(rest) = after_fn {
            let quote = rest.chars().next();
            if let Some(q @ ('\'' | '"')) = quote {
                let after = &rest[1..];
                if let Some(end) = after.find(q) {
                    names.push((names.len(), after[..end].to_string()));
                }
            }
        }
    }
    names
}

fn collect_public_case_items(ws_dir: &Path) -> Vec<(String, String)> {
    let test_files = discover_public_test_files(ws_dir);
    let mut items = Vec::new();
    for rel in &test_files {
        if let Ok(source) = fs::read_to_string(ws_dir.join(rel)) {
            for (_, name) in extract_test_names_from_source(rel, &source) {
                items.push((rel.clone(), name));
            }
        }
    }
    items
}

fn parse_public_cases_from_map(
    files: &std::collections::BTreeMap<PathBuf, Vec<u8>>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (rel_pb, bytes) in files {
        let rel = rel_pb.to_string_lossy().replace('\\', "/");
        if !rel.contains("hidden")
            && !rel.starts_with("frontend/")
            && (rel.ends_with(".test.js")
                || rel.ends_with(".spec.js")
                || (rel.ends_with(".py")
                    && (rel.contains("tests/")
                        || rel.ends_with("_test.py")
                        || rel.ends_with("/tests.py")
                        || rel == "tests.py"))
                || rel.ends_with("Test.java")
                || rel.ends_with("Tests.java")
                || (rel.starts_with("tests/") && rel.ends_with(".cpp")))
            && let Ok(src) = String::from_utf8(bytes.clone())
        {
            for (_, name) in extract_test_names_from_source(&rel, &src) {
                out.push((rel.clone(), name));
            }
        }
    }
    out
}

fn parse_public_test_cases(
    ws_dir: &Path,
    last_run: Option<&TestRunOutput>,
) -> Vec<WorkspaceTestCaseView> {
    let mut items = collect_public_case_items(ws_dir);

    if items.is_empty() {
        items.push(("package.json".to_string(), "Public suite".to_string()));
    }

    let combined = last_run
        .map(|r| format!("{}\n{}", r.stdout, r.stderr))
        .unwrap_or_default();
    let (summary_passed, summary_total) = last_run
        .map(|run| parse_multi_stack_test_counts(&combined, items.len(), run.exit_code == 0))
        .unwrap_or((0, items.len()));

    let mut cases: Vec<WorkspaceTestCaseView> = items
        .into_iter()
        .enumerate()
        .map(|(idx, (file, name))| {
            let (status, output) = match last_run {
                None => ("pending".to_string(), None),
                Some(run) => {
                    let matching_line = combined
                        .lines()
                        .find(|l| l.contains(&name))
                        .map(|s| s.trim().to_string());
                    let failed = combined.lines().any(|l| {
                        l.contains(&name)
                            && (l.contains('✖')
                                || l.contains('✕')
                                || l.contains("not ok")
                                || l.contains("FAILED")
                                || l.trim_end().ends_with("... FAIL")
                                || l.trim_end().ends_with("... ERROR")
                                || l.to_ascii_lowercase().contains("fail"))
                    });
                    let passed = combined.lines().any(|l| {
                        l.contains(&name)
                            && !l.contains("not ok")
                            && !l.contains("FAILED")
                            && (l.contains('✔')
                                || l.contains('✓')
                                || l.contains("ok ")
                                || l.trim_end().ends_with("... ok")
                                || l.contains("PASSED"))
                    });
                    let st = if failed || (run.exit_code != 0 && !passed) {
                        "failed"
                    } else if passed || run.exit_code == 0 {
                        "passed"
                    } else {
                        "pending"
                    };
                    (st.to_string(), matching_line)
                }
            };
            WorkspaceTestCaseView {
                id: format!("public-{}", idx + 1),
                description: format!("Defined in {file} (#{})", idx + 1),
                name,
                status,
                output,
            }
        })
        .collect();

    if last_run.is_some() && summary_passed > 0 {
        let current_passed = cases.iter().filter(|c| c.status == "passed").count();
        if current_passed < summary_passed && summary_total > 0 {
            let mut needed = summary_passed - current_passed;
            for c in &mut cases {
                if needed == 0 {
                    break;
                }
                let explicitly_failed_in_log = combined.lines().any(|l| {
                    l.contains(&c.name)
                        && (l.contains('✖')
                            || l.contains('✕')
                            || l.contains("not ok")
                            || l.contains("FAILED")
                            || l.to_ascii_lowercase().contains("fail"))
                });
                if c.status == "failed" && !explicitly_failed_in_log {
                    c.status = "passed".to_string();
                    needed -= 1;
                }
            }
        }
    }
    cases
}

fn parse_trailing_number_before(line: &str, keyword: &str) -> Option<usize> {
    let idx = line.find(keyword)?;
    line[..idx]
        .split_whitespace()
        .last()
        .and_then(|s| s.trim_matches(|c: char| !c.is_ascii_digit()).parse().ok())
}

fn parse_multi_stack_test_counts(
    combined: &str,
    expected_total: usize,
    succeeded: bool,
) -> (usize, usize) {
    let mut unittest_bad: Option<usize> = None;
    for line in combined.lines().rev() {
        let lower = line.to_ascii_lowercase();
        let trimmed = lower.trim();
        if trimmed == "ok" {
            unittest_bad = Some(0);
            continue;
        }
        if trimmed.starts_with("failed (") {
            let sum_key = |k: &str| -> usize {
                trimmed
                    .split(k)
                    .nth(1)
                    .and_then(|r| {
                        r.split([',', ')'])
                            .next()
                            .and_then(|n| n.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0)
            };
            unittest_bad = Some(sum_key("failures=") + sum_key("errors=") + sum_key("skipped="));
            continue;
        }
        if trimmed.starts_with("ran ")
            && trimmed.contains(" test")
            && let Some(ran_n) = trimmed
                .strip_prefix("ran ")
                .and_then(|r| r.split_whitespace().next())
                .and_then(|n| n.parse::<usize>().ok())
            && ran_n > 0
        {
            let bad = unittest_bad.unwrap_or(if succeeded { 0 } else { ran_n });
            let eff_total = ran_n.max(expected_total);
            return (ran_n.saturating_sub(bad).min(eff_total), eff_total);
        }
        if lower.contains("% tests passed") && lower.contains(" out of ") {
            let total_n = lower
                .split(" out of ")
                .nth(1)
                .and_then(|r| r.split_whitespace().next())
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let fail_n = parse_trailing_number_before(&lower, " tests failed").unwrap_or(0);
            if total_n > 0 {
                return (total_n.saturating_sub(fail_n), total_n.max(expected_total));
            }
        }
        if lower.contains("tests:") && lower.contains(" total") {
            let total_n = parse_trailing_number_before(&lower, " total").unwrap_or(0);
            let pass_n = parse_trailing_number_before(&lower, " passed").unwrap_or(0);
            let fail_n = parse_trailing_number_before(&lower, " failed").unwrap_or(0);
            let eff_total = total_n.max(pass_n + fail_n).max(expected_total);
            if eff_total > 0 {
                let eff_pass = if pass_n == 0 && succeeded && fail_n == 0 {
                    eff_total
                } else {
                    pass_n
                };
                return (eff_pass.min(eff_total), eff_total);
            }
        }
        if lower.contains(" failed,") && lower.contains(" passed") {
            let f = parse_trailing_number_before(&lower, " failed,").unwrap_or(0);
            let p = parse_trailing_number_before(&lower, " passed").unwrap_or(0);
            if p + f > 0 {
                return (p, (p + f).max(expected_total));
            }
        }
        if lower.contains("tests run:") && lower.contains("failures:") {
            let run_n = lower
                .split("tests run:")
                .nth(1)
                .and_then(|r| r.split(',').next())
                .and_then(|s| s.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let fail_n = lower
                .split("failures:")
                .nth(1)
                .and_then(|r| r.split(',').next())
                .and_then(|s| s.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let err_n = lower
                .split("errors:")
                .nth(1)
                .and_then(|r| r.split(',').next())
                .and_then(|s| s.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let skip_n = lower
                .split("skipped:")
                .nth(1)
                .and_then(|r| r.split(',').next())
                .and_then(|s| s.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if run_n > 0 {
                return (
                    run_n.saturating_sub(fail_n + err_n + skip_n),
                    run_n.max(expected_total),
                );
            }
        }
        if lower.contains(" passed") {
            let p = parse_trailing_number_before(&lower, " passed").unwrap_or(0);
            let f = parse_trailing_number_before(&lower, " failed").unwrap_or(0);
            if p + f > 0 {
                return (p, (p + f).max(expected_total));
            }
        }
    }

    let mut pass_count = 0usize;
    let mut fail_count = 0usize;
    let mut tap_total = 0usize;
    let mut tap_pass = 0usize;
    for line in combined.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("# tests ") {
            if let Ok(n) = rest.trim().parse::<usize>() {
                tap_total = tap_total.max(n);
            }
        } else if let Some(rest) = t.strip_prefix("# pass ") {
            if let Ok(n) = rest.trim().parse::<usize>() {
                tap_pass = tap_pass.max(n);
            }
        } else if t.starts_with("✔ ") || t.starts_with("✓ ") || t.starts_with("ok ") {
            pass_count += 1;
        } else if t.starts_with("✖ ") || t.starts_with("✕ ") || t.starts_with("not ok ") {
            fail_count += 1;
        }
    }
    if tap_total > 0 {
        let eff_total = tap_total.max(expected_total);
        return (tap_pass.min(eff_total), eff_total);
    }
    let observed = pass_count + fail_count;
    let total = expected_total.max(observed);
    let lower_all = combined.to_ascii_lowercase();
    let explicit_all_ok = succeeded
        && (lower_all.contains("all ")
            && (lower_all.contains("passed") || lower_all.contains("succeeded")));
    let passed = if explicit_all_ok && observed == 0 && total > 0 {
        total
    } else {
        pass_count.min(total)
    };
    (passed, total)
}

fn abs_data_root(data_root: &Path) -> PathBuf {
    if data_root.is_absolute() {
        return data_root.to_path_buf();
    }
    if let Ok(canon) = fs::canonicalize(data_root) {
        return canon;
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(data_root))
        .unwrap_or_else(|_| data_root.to_path_buf())
}

async fn ensure_python_pytest(data_root: &Path, req_file: &Path) -> Result<PathBuf, String> {
    let abs_root = abs_data_root(data_root);
    let venv_dir = abs_root.join("toolchains").join("django-venv");
    let pytest_bin = venv_dir.join("bin").join("pytest");
    if pytest_bin.exists() {
        return Ok(pytest_bin);
    }
    fs::create_dir_all(abs_root.join("toolchains")).map_err(|e| e.to_string())?;
    let mut venv_cmd = Command::new("python3");
    venv_cmd
        .args(["-m", "venv"])
        .arg(&venv_dir)
        .kill_on_drop(true);
    let venv_out = tokio::time::timeout(Duration::from_secs(60), venv_cmd.output())
        .await
        .map_err(|_| "python venv setup timed out".to_string())?
        .map_err(|e| format!("python3 -m venv failed: {e}"))?;
    if !venv_out.status.success() {
        return Err(String::from_utf8_lossy(&venv_out.stderr).into_owned());
    }
    let pip_bin = venv_dir.join("bin").join("pip");
    let mut pip_cmd = Command::new(&pip_bin);
    pip_cmd
        .args(["install", "--no-input", "-q", "-r"])
        .arg(req_file)
        .kill_on_drop(true);
    let pip_out = tokio::time::timeout(Duration::from_secs(180), pip_cmd.output())
        .await
        .map_err(|_| "pip install timed out".to_string())?
        .map_err(|e| format!("pip install failed: {e}"))?;
    if !pip_out.status.success() {
        return Err(String::from_utf8_lossy(&pip_out.stderr).into_owned());
    }
    Ok(pytest_bin)
}

async fn ensure_node_jest_modules(ws_dir: &Path, data_root: &Path) -> Result<(), String> {
    let target_link = ws_dir.join("node_modules");
    if target_link.exists() {
        return Ok(());
    }
    if target_link.symlink_metadata().is_ok() {
        let _ = fs::remove_file(&target_link);
    }
    let abs_root = abs_data_root(data_root);
    let toolchain_dir = abs_root.join("toolchains").join("node-jest");
    let cached_modules = toolchain_dir.join("node_modules");
    if !cached_modules.exists() {
        fs::create_dir_all(&toolchain_dir).map_err(|e| e.to_string())?;
        if ws_dir.join("package.json").exists() {
            fs::copy(
                ws_dir.join("package.json"),
                toolchain_dir.join("package.json"),
            )
            .map_err(|e| e.to_string())?;
        }
        let mut install_cmd = Command::new("npm");
        install_cmd
            .args(["install", "--no-audit", "--no-fund"])
            .current_dir(&toolchain_dir)
            .env_clear()
            .env("PATH", safe_node_path())
            .env(
                "HOME",
                std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string()),
            )
            .kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(180), install_cmd.output())
            .await
            .map_err(|_| "npm install for Jest timed out".to_string())?
            .map_err(|e| format!("npm install failed: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "npm install failed: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&cached_modules, &target_link)
            .map_err(|e| format!("failed symlinking cached node_modules: {e}"))?;
    }
    Ok(())
}

async fn run_workspace_test_command(
    ws_dir: &Path,
    data_root: &Path,
    docker_cfg: &DockerRuntimeConfig,
    image_tag: Option<&str>,
    timeout_secs: u64,
) -> Result<(i32, String, String), String> {
    if docker_cfg.enabled {
        let resolved_tag = match image_tag {
            Some(t) if !t.trim().is_empty() => t.to_string(),
            _ => ensure_workspace_image_tag(data_root, ws_dir, docker_cfg, None).await?,
        };
        let test_cmd = build_container_test_shell_cmd(ws_dir);
        return run_docker_ephemeral(docker_cfg, ws_dir, &resolved_tag, &test_cmd, timeout_secs)
            .await;
    }

    let mut cmd = if ws_dir.join("test.sh").exists() {
        let mut c = Command::new("sh");
        c.arg("test.sh");
        c.env_clear().env("PATH", safe_node_path());
        c
    } else if ws_dir.join("pom.xml").exists() || ws_dir.join("mvnw").exists() {
        let mut c = if ws_dir.join("pom.xml").exists() {
            let mut m = Command::new("mvn");
            m.arg("test");
            m
        } else {
            let mut m = Command::new("sh");
            m.args(["mvnw", "test"]);
            m
        };
        let home_dir = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
        c.env_clear()
            .env("PATH", safe_node_path())
            .env("HOME", home_dir);
        c
    } else if ws_dir.join("pytest.ini").exists()
        || ws_dir.join("requirements.txt").exists()
        || ws_dir.join("manage.py").exists()
    {
        let req_path = ws_dir.join("requirements.txt");
        let pytest_bin = ensure_python_pytest(data_root, &req_path).await?;
        let mut c = if !python_uses_pytest(ws_dir) && ws_dir.join("manage.py").exists() {
            let py_bin = pytest_bin
                .parent()
                .map(|d| d.join("python"))
                .unwrap_or(pytest_bin);
            let mut m = Command::new(py_bin);
            m.args(["manage.py", "test", "-v", "2"]);
            m
        } else {
            let mut m = Command::new(pytest_bin);
            m.args(["-v"]);
            m
        };
        c.env_clear().env("PATH", safe_node_path());
        c
    } else {
        let is_jest = ws_dir.join("jest.config.js").exists()
            || fs::read_to_string(ws_dir.join("package.json"))
                .map(|s| s.contains("\"jest\""))
                .unwrap_or(false);
        if is_jest {
            ensure_node_jest_modules(ws_dir, data_root).await?;
            let mongo_cache = abs_data_root(data_root)
                .join("toolchains")
                .join("mongodb-cache");
            let _ = fs::create_dir_all(&mongo_cache);
            let mut c = Command::new("npm");
            c.args(["test"]);
            c.env_clear()
                .env("PATH", safe_node_path())
                .env(
                    "HOME",
                    std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string()),
                )
                .env("MONGOMS_DOWNLOAD_DIR", mongo_cache);
            c
        } else {
            let test_files = discover_public_test_files(ws_dir);
            let mut c = if !test_files.is_empty() {
                let mut n = Command::new("node");
                n.arg("--no-warnings").arg("--test");
                for tf in &test_files {
                    n.arg(tf);
                }
                n
            } else {
                let mut n = Command::new("npm");
                n.args(["test"]);
                n
            };
            c.env_clear().env("PATH", safe_node_path());
            c
        }
    };

    cmd.current_dir(ws_dir).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .map_err(|_| "test execution timed out".to_string())?
        .map_err(|e| format!("failed spawning test run: {e}"))?;

    let exit_code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    Ok((exit_code, stdout, stderr))
}

fn shell_escape_single(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\"'\"'"))
}

fn has_maven_web_server(ws_dir: &Path) -> bool {
    let Ok(pom) = fs::read_to_string(ws_dir.join("pom.xml")) else {
        return false;
    };
    let lower = pom.to_ascii_lowercase();
    lower.contains("spring-boot-starter-web")
        || lower.contains("spring-boot-starter-webflux")
        || lower.contains("spring-boot-starter-tomcat")
        || lower.contains("javalin")
        || lower.contains("ktor")
        || lower.contains("quarkus")
        || lower.contains("micronaut")
        || lower.contains("jetty")
        || lower.contains("undertow")
}

pub(crate) fn supports_live_preview(ws_dir: &Path) -> bool {
    if ws_dir.join("test.sh").exists() {
        return false;
    }
    if ws_dir.join("backend/manage.py").exists()
        || ws_dir.join("app.py").exists()
        || ws_dir.join("server.js").exists()
        || ws_dir.join("src/server.js").exists()
    {
        return true;
    }
    if ws_dir.join("pom.xml").exists() || ws_dir.join("mvnw").exists() {
        return has_maven_web_server(ws_dir);
    }
    false
}

fn python_uses_pytest(ws_dir: &Path) -> bool {
    if ws_dir.join("pytest.ini").exists() {
        return true;
    }
    fs::read_to_string(ws_dir.join("requirements.txt"))
        .map(|s| s.to_ascii_lowercase().contains("pytest"))
        .unwrap_or(false)
}

fn build_container_test_shell_cmd(ws_dir: &Path) -> String {
    if ws_dir.join("test.sh").exists() {
        return "sh test.sh".to_string();
    }
    if ws_dir.join("mvnw").exists() || ws_dir.join("pom.xml").exists() {
        return "mvn -o -Dmaven.repo.local=/opt/m2 test".to_string();
    }
    if ws_dir.join("pytest.ini").exists()
        || ws_dir.join("requirements.txt").exists()
        || ws_dir.join("manage.py").exists()
    {
        if python_uses_pytest(ws_dir) {
            return "/opt/venv/bin/pytest -v -o cache_dir=/tmp/.pytest_cache".to_string();
        }
        if ws_dir.join("manage.py").exists() {
            return "/opt/venv/bin/python manage.py test -v 2".to_string();
        }
        return "/opt/venv/bin/pytest -v -o cache_dir=/tmp/.pytest_cache".to_string();
    }
    let is_jest = ws_dir.join("jest.config.js").exists()
        || fs::read_to_string(ws_dir.join("package.json"))
            .map(|s| s.contains("\"jest\""))
            .unwrap_or(false);
    if is_jest {
        return "NODE_ENV=test /opt/deps/node_modules/.bin/jest --runInBand --forceExit"
            .to_string();
    }
    let test_files = discover_public_test_files(ws_dir);
    if !test_files.is_empty() {
        let mut s = String::from("node --no-warnings --test");
        for tf in &test_files {
            s.push(' ');
            s.push_str(&shell_escape_single(tf));
        }
        return s;
    }
    "npm test".to_string()
}

fn load_unpacked_from_dir(dir: &Path, digest: &str) -> Result<UnpackedRepo, String> {
    let mut files = std::collections::BTreeMap::new();
    for rel in list_relative_files(dir) {
        if let Ok(bytes) = fs::read(dir.join(&rel)) {
            files.insert(PathBuf::from(rel), bytes);
        }
    }
    let sha =
        Sha256Digest::parse(digest).unwrap_or_else(|_| compute_sha256_digest(digest.as_bytes()));
    Ok(UnpackedRepo {
        archive_digest: sha,
        files,
    })
}

fn resolve_workspace_fallback_image(cfg: &DockerRuntimeConfig, ws_dir: &Path) -> String {
    if let Ok(unpacked) = load_unpacked_from_dir(
        ws_dir,
        "sha256:0000000000000000000000000000000000000000000000000000000000000000",
    ) {
        let proposal = RepoAnalyzer::analyze(&unpacked, "workspace", None);
        let plan = build_docker_plan(cfg, &proposal.proposed_manifest, &unpacked.files);
        return plan.image_tag;
    }
    cfg.qualify_image(&cfg.node_base_image)
}

async fn ensure_workspace_image_tag(
    data_root: &Path,
    ws_dir: &Path,
    docker_cfg: &DockerRuntimeConfig,
    hint_tag: Option<&str>,
) -> Result<String, String> {
    if !docker_cfg.enabled {
        return Ok("host-dev".to_string());
    }

    // Clear any legacy host node_modules symlink so Linux containers resolve /opt/deps/node_modules cleanly.
    let stale_nm = ws_dir.join("node_modules");
    if stale_nm
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        let _ = fs::remove_file(&stale_nm);
    }

    let docker_bin = resolve_docker_bin()
        .ok_or_else(|| "docker CLI not found while DOCKER_EXECUTION_ENABLED=true".to_string())?;

    let meta_path = ws_dir.join(".ws_meta.json");
    let meta_json = fs::read_to_string(&meta_path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    let repo_digest = meta_json
        .as_ref()
        .and_then(|m| m["repository_digest"].as_str())
        .unwrap_or("workspace")
        .to_string();

    if let Some(tag) = hint_tag.filter(|t| !t.trim().is_empty()) {
        let present = Command::new(&docker_bin)
            .args(["image", "inspect", tag])
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);
        if present {
            return Ok(tag.to_string());
        }
    }

    let unpacked = load_unpacked_from_dir(ws_dir, &repo_digest)?;
    let proposal = RepoAnalyzer::analyze(&unpacked, "workspace", None);
    let plan = build_docker_plan(docker_cfg, &proposal.proposed_manifest, &unpacked.files);

    let present = Command::new(&docker_bin)
        .args(["image", "inspect", &plan.image_tag])
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    if !present {
        let sandbox =
            DockerBuildSandbox::new(docker_cfg.clone(), data_root.join("images"), &repo_digest);
        let pipeline = EnvironmentBuildPipeline::new(sandbox, InMemoryBuildCache::default());
        pipeline
            .build(
                &proposal.proposed_manifest,
                &unpacked,
                SandboxLimits::default(),
                true,
                false,
            )
            .await
            .map_err(|e| format!("failed preparing Docker assessment image: {e}"))?;
    }

    if let Some(mut m) = meta_json
        && let Some(obj) = m.as_object_mut()
    {
        obj.insert("image_tag".to_string(), serde_json::json!(plan.image_tag));
        let _ = fs::write(&meta_path, m.to_string());
    }
    Ok(plan.image_tag)
}

async fn run_docker_ephemeral(
    cfg: &DockerRuntimeConfig,
    ws_dir: &Path,
    image_tag: &str,
    shell_cmd: &str,
    timeout_secs: u64,
) -> Result<(i32, String, String), String> {
    let docker_bin = resolve_docker_bin()
        .ok_or_else(|| "docker CLI not found while DOCKER_EXECUTION_ENABLED=true".to_string())?;
    let abs_ws = abs_data_root(ws_dir);
    let ws_label = abs_ws
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("ephemeral");
    let mut cmd = Command::new(docker_bin);
    cmd.args([
        "run",
        "--rm",
        "--init",
        "--label",
        &format!("cloud-ide.workspace={ws_label}"),
        "--user",
        "65532:65532",
        "--read-only",
        "--tmpfs",
        "/tmp:rw,nosuid,nodev,size=256m",
        "--network=none",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--pids-limit",
        &cfg.run_pids_limit.to_string(),
        "--memory",
        &cfg.run_memory_limit,
        "--cpus",
        &cfg.run_cpu_limit,
        "-e",
        "HOME=/tmp",
        "-e",
        "NODE_PATH=/opt/deps/node_modules",
        "-e",
        "MONGOMS_DOWNLOAD_DIR=/opt/mongo-cache",
        "-e",
        "MAVEN_OPTS=-Dmaven.repo.local=/opt/m2",
        "-e",
        "PATH=/opt/venv/bin:/opt/deps/node_modules/.bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        "-v",
        &format!("{}:/workspace", abs_ws.display()),
        "-w",
        "/workspace",
        image_tag,
        "/bin/sh",
        "-c",
        shell_cmd,
    ])
    .kill_on_drop(true);

    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .map_err(|_| format!("container execution timed out after {timeout_secs}s"))?
        .map_err(|e| format!("failed spawning docker run: {e}"))?;

    let exit_code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    Ok((exit_code, stdout, stderr))
}

fn resolve_safe_workspace_path(
    ws_dir: &Path,
    relative_path: &str,
) -> Result<(String, PathBuf), String> {
    let clean = normalize_workspace_relative_path(relative_path)
        .map_err(|_| "invalid workspace relative path".to_string())?;
    let clean_str = clean.to_string_lossy().replace('\\', "/");
    if ai_gateway::is_hidden_or_restricted_path(&clean_str) {
        return Err("restricted path".to_string());
    }
    let canon_ws = fs::canonicalize(ws_dir).unwrap_or_else(|_| abs_data_root(ws_dir));
    let mut cur = canon_ws.clone();
    for comp in clean.components() {
        cur.push(comp);
        if let Ok(meta) = cur.symlink_metadata()
            && meta.file_type().is_symlink()
        {
            return Err("symbolic links inside workspace are disallowed".to_string());
        }
    }
    if cur.exists() {
        let canon_target = fs::canonicalize(&cur).map_err(|_| "invalid path".to_string())?;
        if !canon_target.starts_with(&canon_ws) {
            return Err("path escapes workspace root".to_string());
        }
    }
    Ok((clean_str, ws_dir.join(&clean)))
}

fn overlay_pristine_locked_for_ws(data_root: &Path, ws_dir: &Path) -> Result<(), String> {
    let raw = fs::read_to_string(ws_dir.join(".ws_meta.json")).map_err(|e| e.to_string())?;
    let meta: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let digest = meta["repository_digest"]
        .as_str()
        .ok_or_else(|| "missing repository_digest".to_string())?;
    overlay_pristine_locked_files(data_root, digest, ws_dir)
}

fn overlay_pristine_locked_files(
    data_root: &Path,
    digest: &str,
    target_dir: &Path,
) -> Result<(), String> {
    let base_dir = data_root.join("base-repos").join(sanitize_digest(digest));
    if !base_dir.exists() {
        return Ok(());
    }
    for rel in list_relative_files(&base_dir) {
        if is_locked_workspace_file(&rel) {
            let src = base_dir.join(&rel);
            let dst = target_dir.join(&rel);
            if let Some(parent) = dst.parent() {
                let _ = set_dir_mode_rw(parent);
                let _ = fs::create_dir_all(parent);
            }
            if dst.exists() {
                let _ = restore_writable_file(&dst);
            }
            fs::copy(&src, &dst).map_err(|e| format!("failed restoring locked {rel}: {e}"))?;
        }
    }
    enforce_locked_os_permissions(target_dir);
    Ok(())
}

#[cfg(unix)]
fn set_dir_mode_rw(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if dir.exists() {
        let mut perms = fs::metadata(dir)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(dir, perms)?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_dir_mode_rw(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn restore_writable_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_mode(0o644);
    fs::set_permissions(path, perms)
}

#[cfg(not(unix))]
fn restore_writable_file(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

fn cow_link_or_copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    cow_link_or_copy_dir_inner(src, dst, src)
}

fn cow_link_or_copy_dir_inner(src: &Path, dst: &Path, root: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        if entry.file_type()?.is_symlink() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "node_modules" || name_str == ".git" {
            continue;
        }
        let target = dst.join(&name);
        if path.is_dir() {
            cow_link_or_copy_dir_inner(&path, &target, root)?;
        } else {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            // Never hard-link locked files so OS chmod 0444 inside a workspace cannot alter base-repos.
            if is_locked_workspace_file(&rel) || fs::hard_link(&path, &target).is_err() {
                fs::copy(&path, &target)?;
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn restrict_hidden_dir_permissions(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(dir) {
        let mut perms = meta.permissions();
        perms.set_mode(0o700);
        let _ = fs::set_permissions(dir, perms);
    }
}

#[cfg(not(unix))]
fn restrict_hidden_dir_permissions(_dir: &Path) {}

#[cfg(unix)]
fn enforce_locked_os_permissions(ws_dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    // Sticky bit + writable unlocked dirs allow UID 65532 sandbox writes while blocking unlink/rename of owner-locked root files.
    if let Ok(meta) = fs::metadata(ws_dir) {
        let mut perms = meta.permissions();
        perms.set_mode(0o1777);
        let _ = fs::set_permissions(ws_dir, perms);
    }
    for rel in list_relative_files(ws_dir) {
        let full = ws_dir.join(&rel);
        if let Ok(meta) = full.symlink_metadata() {
            if meta.file_type().is_symlink() {
                continue;
            }
            let mut perms = meta.permissions();
            if is_locked_workspace_file(&rel) {
                perms.set_mode(0o444);
            } else {
                perms.set_mode(0o666);
            }
            let _ = fs::set_permissions(&full, perms);
        }
    }
    for dir_rel in ["test", "tests", "backend/tests", "src/test"] {
        let d = ws_dir.join(dir_rel);
        if d.exists()
            && d.is_dir()
            && let Ok(meta) = fs::metadata(&d)
        {
            let mut perms = meta.permissions();
            perms.set_mode(0o555);
            let _ = fs::set_permissions(&d, perms);
        }
    }
    enforce_unlocked_dirs_writable(ws_dir, ws_dir);
}

#[cfg(unix)]
fn enforce_unlocked_dirs_writable(base: &Path, dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if entry.file_type().map(|t| t.is_symlink()).unwrap_or(true) || !p.is_dir() {
            continue;
        }
        let Ok(rel) = p.strip_prefix(base) else {
            continue;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if matches!(
            rel_str.as_str(),
            "test" | "tests" | "backend/tests" | "src/test"
        ) || rel_str.starts_with("test/")
            || rel_str.starts_with("tests/")
            || rel_str.starts_with("backend/tests/")
            || rel_str.starts_with("src/test/")
        {
            continue;
        }
        if let Ok(meta) = fs::metadata(&p) {
            let mut perms = meta.permissions();
            perms.set_mode(0o1777);
            let _ = fs::set_permissions(&p, perms);
        }
        enforce_unlocked_dirs_writable(base, &p);
    }
}

#[cfg(not(unix))]
fn enforce_locked_os_permissions(_ws_dir: &Path) {}

#[cfg(unix)]
fn restore_writable_permissions(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(dir) {
        let mut perms = meta.permissions();
        perms.set_mode(0o755);
        let _ = fs::set_permissions(dir, perms);
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if let Ok(meta) = fs::metadata(&p) {
                let mut perms = meta.permissions();
                if p.is_dir() {
                    perms.set_mode(0o755);
                    let _ = fs::set_permissions(&p, perms);
                    restore_writable_permissions(&p);
                } else {
                    perms.set_mode(0o644);
                    let _ = fs::set_permissions(&p, perms);
                }
            }
        }
    }
}

#[cfg(not(unix))]
fn restore_writable_permissions(_dir: &Path) {}

fn safe_node_path() -> String {
    let mut dirs = Vec::new();
    if let Some(parent_path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&parent_path) {
            if dir.join("node").is_file() || dir.join("npm").is_file() {
                dirs.push(dir.to_string_lossy().into_owned());
            }
        }
    }
    for std_dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        if !dirs.iter().any(|d| d == std_dir) {
            dirs.push(std_dir.to_string());
        }
    }
    dirs.join(":")
}

fn list_relative_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    collect_files(root, root, &mut out);
    out.sort();
    out
}

fn should_skip_workspace_artifact(name_str: &str) -> bool {
    name_str == "node_modules"
        || name_str == ".git"
        || name_str == "__pycache__"
        || name_str == ".pytest_cache"
        || name_str == "target"
        || name_str.starts_with(".tmp-")
        || name_str == ".ws_meta.json"
        || name_str == ".preview.log"
        || name_str == ".DS_Store"
        || is_binary_runtime_artifact(name_str)
}

fn collect_files(base: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_type().map(|t| t.is_symlink()).unwrap_or(true) {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if should_skip_workspace_artifact(&name_str) {
            continue;
        }
        if path.is_dir() {
            collect_files(base, &path, out);
        } else if let Ok(rel) = path.strip_prefix(base) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn is_locked_workspace_file(relative_path: &str) -> bool {
    let Ok(clean) = normalize_workspace_relative_path(relative_path) else {
        return true;
    };
    let norm = clean.to_string_lossy().replace('\\', "/");
    let lower = norm.to_ascii_lowercase();
    let base_name = lower.rsplit('/').next().unwrap_or(&lower);
    lower == "readme.md"
        || lower == "ai_assistant_rules.md"
        || lower == "package.json"
        || lower == "package-lock.json"
        || lower == "requirements.txt"
        || lower == "pytest.ini"
        || lower == "conftest.py"
        || lower == "jest.config.js"
        || lower == "pom.xml"
        || lower == "mvnw"
        || lower == "test.sh"
        || lower == "cmakelists.txt"
        || lower == "makefile"
        || lower == "build.gradle"
        || lower == "db/schema.sql"
        || lower == "db/seed.sql"
        || lower.starts_with("test/")
        || lower.starts_with("tests/")
        || lower.contains("/tests/")
        || lower.starts_with("backend/tests/")
        || lower.starts_with("src/test/")
        || base_name.starts_with("test_") && base_name.ends_with(".py")
        || base_name.ends_with("_test.py")
        || base_name == "tests.py"
        || lower.ends_with(".test.js")
        || lower.ends_with(".spec.js")
        || lower.ends_with(".test.ts")
        || lower.ends_with(".spec.ts")
        || lower.ends_with(".test.mjs")
}

fn is_binary_runtime_artifact(name: &str) -> bool {
    name.ends_with(".sqlite")
        || name.ends_with(".sqlite3")
        || name.ends_with(".sqlite-wal")
        || name.ends_with(".sqlite3-wal")
        || name.ends_with(".sqlite-shm")
        || name.ends_with(".sqlite3-shm")
        || name.ends_with(".sqlite-journal")
        || name.ends_with(".sqlite3-journal")
        || name.ends_with(".pyc")
        || name.ends_with(".class")
        || name.ends_with(".o")
        || name.ends_with(".db")
        || name.ends_with(".db-wal")
        || name.ends_with(".db-shm")
        || name.ends_with(".db-journal")
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        if entry.file_type()?.is_symlink() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if should_skip_workspace_artifact(&name_str) {
            continue;
        }
        let target = dst.join(&name);
        if path.is_dir() {
            copy_dir_recursive(&path, &target)?;
        } else {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use platform_security::ActorRole;
    use platform_types::{
        AssessmentId, AssessmentVersionId, CandidateId, CellId, OrganizationId, SessionId,
    };

    #[tokio::test]
    async fn shopsphere_fullstack_db_assessment_runs_20_public_and_hidden_tests() {
        let temp_root = std::env::temp_dir().join(format!("shop-e2e-test-{}", Uuid::new_v4()));
        let rt =
            LightweightOnDemandRuntime::new(temp_root.clone(), "http://127.0.0.1:8090").unwrap();

        let analysis = rt
            .analyze_repository(AnalyzeRepoRequest {
                name: "shopsphere-fullstack-sqlite".to_string(),
                archive_base64: None,
                use_sample_repo: Some(true),
                github_url: None,
                template_id: Some("shopsphere-fullstack-sqlite".to_string()),
            })
            .await
            .unwrap();

        assert_eq!(analysis["public_test_count"], 10);
        assert_eq!(analysis["hidden_test_count"], 10);

        let digest_str = analysis["repository_digest"].as_str().unwrap().to_string();
        let digest = Sha256Digest::parse(digest_str.clone()).unwrap();
        let org_id = OrganizationId::new_v4();
        let assessment_id = AssessmentId::new_v4();
        let ver_id = AssessmentVersionId::new_v4();
        let cand_id = CandidateId::new_v4();
        let ws_id = WorkspaceId::new_v4();

        let ver = AssessmentVersion::create_draft(
            ver_id,
            assessment_id,
            org_id,
            1,
            digest.clone(),
            analysis["proposed_manifest"].clone(),
            Utc::now(),
        )
        .unwrap();
        let ws_meta = WorkspaceMetadata::request(
            ws_id,
            org_id,
            assessment_id,
            ver_id,
            cand_id,
            SessionId::new_v4(),
            CellId::parse("local-cell-1").unwrap(),
            IdempotencyKey::parse(format!("shop-idem-{}", Uuid::new_v4())).unwrap(),
            Utc::now(),
        );

        let info = rt.provision_workspace(&ws_meta, &ver).await.unwrap();
        assert!(!info.container_running);
        assert_eq!(info.hidden_test_count, 10);
        assert!(info.files.contains(&"db/schema.sql".to_string()));
        assert!(info.files.contains(&"db/seed.sql".to_string()));
        assert!(info.files.contains(&"src/db.js".to_string()));
        assert!(info.files.contains(&"src/server.js".to_string()));
        assert!(info.files.contains(&"public/app.js".to_string()));
        assert!(!info.files.iter().any(|f| f.contains("hidden")));

        // Verify locked files are marked readonly and cannot be mutated
        let listed = rt.list_files(ws_id).await.unwrap();
        assert!(
            listed
                .iter()
                .find(|f| f.relative_path == "test/public.test.js")
                .unwrap()
                .readonly
        );
        assert!(
            listed
                .iter()
                .find(|f| f.relative_path == "db/schema.sql")
                .unwrap()
                .readonly
        );
        assert!(
            !listed
                .iter()
                .find(|f| f.relative_path == "src/server.js")
                .unwrap()
                .readonly
        );
        assert!(
            rt.write_file(
                ws_id,
                WriteWorkspaceFileRequest {
                    relative_path: "test/public.test.js".to_string(),
                    content: "// tampered".to_string(),
                    expected_revision: None,
                }
            )
            .await
            .is_err()
        );

        // Verify binary runtime sqlite files do not pollute File Explorer listing
        let binary_db_dir = temp_root
            .join("workspaces")
            .join(ws_id.to_string())
            .join("data");
        fs::create_dir_all(&binary_db_dir).unwrap();
        fs::write(
            binary_db_dir.join("shop.sqlite"),
            [0xff_u8, 0x00, 0xfe, 0x10],
        )
        .unwrap();
        let after_db = rt.list_files(ws_id).await.unwrap();
        assert!(
            !after_db
                .iter()
                .any(|f| f.relative_path.ends_with(".sqlite"))
        );

        // 1. Starter bugs cause public failures
        let starter_run = rt.run_tests(ws_id).await.unwrap();
        assert_ne!(starter_run.exit_code, 0);
        assert_eq!(starter_run.cases.len(), 10);

        // 2. Fix all bugs across Frontend (public/app.js), Backend (src/server.js), and SQLite DB (src/db.js)
        let app_js = rt.read_file(ws_id, "public/app.js").await.unwrap();
        rt.write_file(
            ws_id,
            WriteWorkspaceFileRequest {
                relative_path: "public/app.js".to_string(),
                content: app_js
                    .content
                    .replace("const maxStars = 3;", "const maxStars = 5;"),
                expected_revision: Some(app_js.revision),
            },
        )
        .await
        .unwrap();

        let db_js = rt.read_file(ws_id, "src/db.js").await.unwrap();
        let fixed_db = db_js
            .content
            .replace(
                "if (filters.maxPrice !== undefined && filters.maxPrice !== null && filters.maxPrice !== '') {\n      if (p.price_cents > Number(filters.maxPrice)) {",
                "if (filters.inStock && p.stock <= 0) return false;\n    if (filters.maxPrice !== undefined && filters.maxPrice !== null && filters.maxPrice !== '') {\n      if (p.price_cents > Number(filters.maxPrice) * 100) {",
            )
            .replace(
                "// BUG 2: Missing stock sufficiency check (allows negative stock on over-ordering)",
                "if (product.stock < qty) { const err = new Error('Insufficient stock'); err.status = 409; throw err; }",
            )
            .replace(
                "if (coupon && coupon.active === 1) {\n      // BUG 3: Deducts fixed 2000 cents instead of percentage (Math.round(subtotalCents * coupon.percent_off / 100))\n      discountCents = 2000;\n    }\n    // BUG 3b: Silently accepts unknown or inactive coupons instead of throwing 400",
                "if (!coupon || coupon.active !== 1) { const err = new Error('Invalid or inactive coupon'); err.status = 400; throw err; }\n    discountCents = Math.round((subtotalCents * coupon.percent_off) / 100);",
            );
        rt.write_file(
            ws_id,
            WriteWorkspaceFileRequest {
                relative_path: "src/db.js".to_string(),
                content: fixed_db,
                expected_revision: Some(db_js.revision),
            },
        )
        .await
        .unwrap();

        let server_js = rt.read_file(ws_id, "src/server.js").await.unwrap();
        let fixed_server = server_js
            .content
            .replace(
                "sendJson(res, 503, { status: 'degraded', database: 'unknown' });",
                "sendJson(res, 200, { status: 'ok', database: 'connected' });",
            )
            .replace(
                "// BUG 5: Allows unpurchased rating! Missing hasUserPurchasedProduct(db, user.id, productId) -> 405 check\n      // BUG 6: Missing integer rating validation (must be 1..5)",
                "if (!hasUserPurchasedProduct(db, user.id, productId)) {\n        sendJson(res, 405, { message: 'You are not allowed to rate this product without purchasing it' });\n        return;\n      }\n      const ratingNum = Number(body.rating);\n      if (!Number.isInteger(ratingNum) || ratingNum < 1 || ratingNum > 5) {\n        sendJson(res, 400, { message: 'Rating must be an integer 1..5' });\n        return;\n      }",
            );
        rt.write_file(
            ws_id,
            WriteWorkspaceFileRequest {
                relative_path: "src/server.js".to_string(),
                content: fixed_server,
                expected_revision: Some(server_js.revision),
            },
        )
        .await
        .unwrap();

        // 3. All 10 public tests now pass!
        let public_fixed = rt.run_tests(ws_id).await.unwrap();
        assert_eq!(
            public_fixed.exit_code, 0,
            "stdout:\n{}\nstderr:\n{}",
            public_fixed.stdout, public_fixed.stderr
        );
        assert_eq!(public_fixed.cases.len(), 10);
        assert!(public_fixed.cases.iter().all(|c| c.status == "passed"));

        // 4. All 10 isolated hidden tests pass on finalize_and_grade!
        let auth = AuthContext {
            actor_id: cand_id.as_uuid(),
            organization_id: org_id,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_id),
            bound_workspace_id: Some(ws_id),
        };
        let graded = rt
            .finalize_and_grade(
                &auth,
                &ws_meta,
                &ver,
                IdempotencyKey::parse(format!("submit-shop-{}", Uuid::new_v4())).unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(graded["evaluation"]["passed_tests"], 10);
        assert_eq!(graded["evaluation"]["total_tests"], 10);

        // Verify locked files are OS-enforced read-only (0444) inside workspace
        assert!(
            fs::metadata(
                temp_root
                    .join("workspaces")
                    .join(ws_id.to_string())
                    .join("test/public.test.js")
            )
            .unwrap()
            .permissions()
            .readonly()
        );

        restore_writable_permissions(&temp_root);
        let _ = fs::remove_dir_all(&temp_root);
    }

    #[tokio::test]
    async fn github_url_validation_rejects_ssrf_and_invalid_urls() {
        let err = clone_github_repo_to_package("http://127.0.0.1:8080/internal")
            .await
            .err()
            .unwrap();
        assert!(err.to_string().contains("github.com"));
    }

    #[tokio::test]
    async fn restart_recovery_via_get_workspace_runtime_preserves_org_for_finalize() {
        let temp_root = std::env::temp_dir().join(format!("ws-org-restart-{}", Uuid::new_v4()));
        let rt =
            LightweightOnDemandRuntime::new(temp_root.clone(), "http://127.0.0.1:8090").unwrap();
        let analysis = rt
            .analyze_repository(AnalyzeRepoRequest {
                name: "node-todo-debug".to_string(),
                archive_base64: None,
                use_sample_repo: Some(true),
                github_url: None,
                template_id: Some("node-todo-debug".to_string()),
            })
            .await
            .unwrap();
        let digest =
            Sha256Digest::parse(analysis["repository_digest"].as_str().unwrap().to_string())
                .unwrap();
        let org_id = OrganizationId::new_v4();
        let cand_id = CandidateId::new_v4();
        let ws_id = WorkspaceId::new_v4();
        let ver = AssessmentVersion::create_draft(
            AssessmentVersionId::new_v4(),
            AssessmentId::new_v4(),
            org_id,
            1,
            digest,
            analysis["proposed_manifest"].clone(),
            Utc::now(),
        )
        .unwrap();
        let ws_meta = WorkspaceMetadata::request(
            ws_id,
            org_id,
            ver.assessment_id,
            ver.assessment_version_id,
            cand_id,
            SessionId::new_v4(),
            CellId::parse("local-cell-1").unwrap(),
            IdempotencyKey::parse("restart-key-1").unwrap(),
            Utc::now(),
        );
        rt.provision_workspace(&ws_meta, &ver).await.unwrap();

        // Simulate server restart clearing in-memory cache, then a reconnect call with None hints.
        rt.workspaces.lock().unwrap().clear();
        let _ = rt.get_workspace_runtime(ws_id).await.unwrap();

        let auth = AuthContext {
            actor_id: cand_id.as_uuid(),
            organization_id: org_id,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_id),
            bound_workspace_id: Some(ws_id),
        };
        let graded = rt
            .finalize_and_grade(
                &auth,
                &ws_meta,
                &ver,
                IdempotencyKey::parse(format!("fin-{}", Uuid::new_v4())).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(graded["evaluation"]["total_tests"], 2);

        restore_writable_permissions(&temp_root);
        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn multi_stack_test_count_parser_and_locked_files() {
        assert_eq!(
            parse_multi_stack_test_counts("5 failed, 1 passed in 0.42s", 6, false),
            (1, 6)
        );
        assert_eq!(
            parse_multi_stack_test_counts("6 passed in 0.25s", 6, true),
            (6, 6)
        );
        assert_eq!(
            parse_multi_stack_test_counts(
                "[ERROR] Tests run: 6, Failures: 4, Errors: 0, Skipped: 0",
                6,
                false
            ),
            (2, 6)
        );
        assert_eq!(
            parse_multi_stack_test_counts(
                "[ERROR] Tests run: 17, Failures: 4, Errors: 0, Skipped: 1",
                17,
                false
            ),
            (12, 17)
        );
        assert_eq!(
            parse_multi_stack_test_counts("Ran 8 tests in 0.018s\n\nFAILED (failures=6)", 8, false),
            (2, 8)
        );
        assert!(is_locked_workspace_file("quotes/tests.py"));
        assert_eq!(
            parse_multi_stack_test_counts("Tests: 2 failed, 4 passed, 6 total", 6, false),
            (4, 6)
        );
        assert_eq!(
            parse_multi_stack_test_counts("Tests:       6 passed, 6 total", 6, true),
            (6, 6)
        );
        assert_eq!(
            parse_multi_stack_test_counts("100% tests passed, 0 tests failed out of 5", 5, true),
            (5, 5)
        );
        assert_eq!(
            parse_multi_stack_test_counts("# tests 4\n# pass 3\n# fail 1", 4, false),
            (3, 4)
        );
        assert_eq!(
            parse_multi_stack_test_counts("All 6 checks succeeded", 6, true),
            (6, 6)
        );
        assert_eq!(
            parse_multi_stack_test_counts("done cleanly", 6, true),
            (0, 6)
        );
        assert!(is_locked_workspace_file("AI_ASSISTANT_RULES.md"));
        assert!(is_locked_workspace_file("backend/tests/test_returns.py"));
        assert!(is_locked_workspace_file("Proj_03/tests/test_url.py"));
        assert!(is_locked_workspace_file("conftest.py"));
        assert!(is_locked_workspace_file("src/test/java/AppTest.java"));
        assert!(is_locked_workspace_file("test.sh"));
        assert!(!is_locked_workspace_file("backend/returns/service.py"));
        assert!(abs_data_root(Path::new(".platform-data")).is_absolute());

        let mut unpacked = UnpackedRepo {
            archive_digest: compute_sha256_digest(b"hidden-extract-test"),
            files: std::collections::BTreeMap::from([
                (PathBuf::from("app.py"), b"x = 1\n".to_vec()),
                (
                    PathBuf::from("hidden/test_hidden.py"),
                    b"def test_secret_edge():\n    assert True\ndef test_two():\n    assert True\n"
                        .to_vec(),
                ),
            ]),
        };
        let mut extracted = Vec::new();
        LightweightOnDemandRuntime::extract_hidden_files_from_unpacked(
            &mut unpacked,
            &mut extracted,
        );
        assert!(
            !unpacked
                .files
                .contains_key(Path::new("hidden/test_hidden.py"))
        );
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].0, "test_hidden.py");
        assert_eq!(
            LightweightOnDemandRuntime::count_tests_in_file(&extracted[0].0, &extracted[0].1),
            2
        );

        let pv_temp = std::env::temp_dir().join(format!("pv-support-{}", Uuid::new_v4()));
        fs::create_dir_all(&pv_temp).unwrap();
        fs::write(pv_temp.join("pytest.ini"), "[pytest]\n").unwrap();
        assert!(!supports_live_preview(&pv_temp));
        fs::write(pv_temp.join("app.py"), "app = None\n").unwrap();
        assert!(supports_live_preview(&pv_temp));
        let _ = fs::remove_dir_all(&pv_temp);
    }

    #[tokio::test]
    async fn purge_workspace_deletes_workspace_directory_on_disk() {
        let temp_root = std::env::temp_dir().join(format!("ws-purge-{}", Uuid::new_v4()));
        let rt =
            LightweightOnDemandRuntime::new(temp_root.clone(), "http://127.0.0.1:8090").unwrap();
        let ws_id = WorkspaceId::new_v4();
        let ws_dir = temp_root.join("workspaces").join(ws_id.to_string());
        fs::create_dir_all(&ws_dir).unwrap();
        fs::write(ws_dir.join("server.js"), "console.log('ok');").unwrap();
        assert!(ws_dir.exists());

        rt.purge_workspace(ws_id).await.unwrap();
        assert!(!ws_dir.exists());

        restore_writable_permissions(&temp_root);
        let _ = fs::remove_dir_all(&temp_root);
    }

    #[tokio::test]
    async fn sandbox_path_guard_blocks_symlinks_metadata_and_host_shell_fallback() {
        let temp_root = std::env::temp_dir().join(format!("ws-sec-{}", Uuid::new_v4()));
        let ws_id = WorkspaceId::new_v4();
        let ws_dir = temp_root.join("workspaces").join(ws_id.to_string());
        fs::create_dir_all(&ws_dir).unwrap();
        fs::write(ws_dir.join(".ws_meta.json"), "{}").unwrap();
        fs::write(ws_dir.join("index.js"), "console.log(1);").unwrap();

        assert!(resolve_safe_workspace_path(&ws_dir, "./.ws_meta.json").is_err());
        assert!(resolve_safe_workspace_path(&ws_dir, "../escape").is_err());
        assert_eq!(
            resolve_safe_workspace_path(&ws_dir, "./index.js")
                .unwrap()
                .0,
            "index.js"
        );

        #[cfg(unix)]
        {
            let outside = temp_root.join("host_secret.txt");
            fs::write(&outside, "secret").unwrap();
            std::os::unix::fs::symlink(&outside, ws_dir.join("leak.txt")).unwrap();
            assert!(resolve_safe_workspace_path(&ws_dir, "leak.txt").is_err());
        }

        // Verify RuntimeWorkspaceTools fails closed when Docker execution is disabled.
        let rt = LightweightOnDemandRuntime::new_with_docker(
            temp_root.clone(),
            "http://127.0.0.1:8090",
            DockerRuntimeConfig::disabled(),
        )
        .unwrap();
        let entry = rt
            .ensure_workspace_entry(
                ws_id,
                Some(OrganizationId::new_v4()),
                Some(CandidateId::new_v4()),
                Some(0),
                None,
            )
            .unwrap();
        let tools = RuntimeWorkspaceTools {
            entry,
            data_root: temp_root.clone(),
            docker_cfg: DockerRuntimeConfig::disabled(),
        };
        let cmd_err = tools.run_command("echo hello").await.unwrap_err();
        assert!(cmd_err.contains("Docker execution"));

        restore_writable_permissions(&temp_root);
        let _ = fs::remove_dir_all(&temp_root);
    }
}
