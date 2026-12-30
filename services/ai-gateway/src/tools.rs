use std::{collections::HashMap, future::Future, pin::Pin, task::Poll};

use async_trait::async_trait;
use platform_security::normalize_workspace_relative_path;

use crate::{
    AiAgentStep, AiPolicyMode, AiStreamEvent, AssessmentAiPolicy, ProposedFileEdit,
    is_hidden_or_restricted_path, is_locked_ai_edit_path,
    patch::{apply_surgical_patch, compact_test_output, format_line_numbered_slice},
};

#[async_trait]
pub trait WorkspaceToolExecutor: Send + Sync {
    async fn list_files(&self) -> Vec<String>;
    async fn read_file(&self, relative_path: &str) -> Result<String, String>;
    async fn search_code(&self, query: &str) -> Result<Vec<String>, String>;
    async fn run_public_tests(&self) -> Result<(i32, String), String>;
    async fn edit_file(&self, relative_path: &str, updated_content: &str)
    -> Result<String, String>;

    async fn delete_file(&self, _relative_path: &str) -> Result<String, String> {
        Err("delete_file is not supported in this runtime".to_string())
    }

    async fn run_command(&self, _command: &str) -> Result<(i32, String), String> {
        Err("run_command is not supported in this runtime".to_string())
    }

    /// Optional syntax validation hook executed right after `edit_file`/`write_file` completes.
    /// Returns `None` when no validator is registered or not applicable for the file extension.
    async fn syntax_check(&self, _relative_path: &str) -> Option<Result<(), String>> {
        None
    }

    async fn list_files_with_meta(&self) -> Vec<String> {
        self.list_files().await
    }

    async fn read_file_range(
        &self,
        relative_path: &str,
        start_line: Option<usize>,
        end_line: Option<usize>,
    ) -> Result<String, String> {
        let full = self.read_file(relative_path).await?;
        Ok(format_line_numbered_slice(&full, start_line, end_line))
    }

    async fn search_code_scoped(
        &self,
        query: &str,
        path_prefix: Option<&str>,
    ) -> Result<Vec<String>, String> {
        let mut hits = self.search_code(query).await?;
        if let Some(prefix) = path_prefix.map(str::trim).filter(|p| !p.is_empty()) {
            let norm = prefix.trim_start_matches("./");
            hits.retain(|h| h.starts_with(norm));
        }
        hits.truncate(30);
        Ok(hits)
    }

    async fn patch_file(
        &self,
        relative_path: &str,
        target: &str,
        replacement: &str,
    ) -> Result<(String, String), String> {
        if target.is_empty() {
            return Err(
                "target text must not be empty; use write_file to create or overwrite".to_string(),
            );
        }
        let current = self.read_file(relative_path).await?;
        let updated = apply_surgical_patch(&current, target, replacement, relative_path)?;
        self.edit_file(relative_path, &updated).await?;
        Ok((current, updated))
    }

    async fn patch_file_batch(
        &self,
        relative_path: &str,
        patches: &[(String, String)],
    ) -> Result<(String, String), String> {
        if patches.is_empty() {
            return Err("edits array must not be empty".to_string());
        }
        let original = self.read_file(relative_path).await?;
        let mut working = original.clone();
        for (idx, (tgt, repl)) in patches.iter().enumerate() {
            if tgt.is_empty() {
                return Err(format!("edits[{idx}].target must not be empty"));
            }
            working = apply_surgical_patch(&working, tgt, repl, relative_path)
                .map_err(|e| format!("edits[{idx}] failed: {e}"))?;
        }
        self.edit_file(relative_path, &working).await?;
        Ok((original, working))
    }

    async fn patch_file_lines(
        &self,
        relative_path: &str,
        start_line: usize,
        end_line: usize,
        replacement: &str,
    ) -> Result<(String, String), String> {
        if start_line == 0 || end_line < start_line {
            return Err(format!(
                "invalid line range {start_line}..={end_line} (1-indexed inclusive required)"
            ));
        }
        let original = self.read_file(relative_path).await?;
        let lines: Vec<&str> = original.split('\n').collect();
        let total = lines.len();
        if start_line > total {
            return Err(format!(
                "start_line {start_line} exceeds file line count ({total}) in '{relative_path}'"
            ));
        }
        let clamped_end = end_line.min(total);
        let mut out_lines: Vec<String> = Vec::new();
        for ln in &lines[..(start_line - 1)] {
            out_lines.push((*ln).to_string());
        }
        if !replacement.is_empty() {
            let trimmed_repl = replacement.strip_suffix('\n').unwrap_or(replacement);
            for ln in trimmed_repl.split('\n') {
                out_lines.push(ln.to_string());
            }
        }
        for ln in &lines[clamped_end..] {
            out_lines.push((*ln).to_string());
        }
        let mut updated = out_lines.join("\n");
        if original.ends_with('\n') && !updated.ends_with('\n') {
            updated.push('\n');
        }
        self.edit_file(relative_path, &updated).await?;
        Ok((original, updated))
    }
}

pub(crate) fn canonical_tool_definitions(mode: AiPolicyMode) -> Vec<serde_json::Value> {
    let mut defs = vec![
        serde_json::json!({
            "name": "list_files",
            "description": "List workspace files with line counts and lock status.",
            "parameters": {
                "type": "object",
                "properties": {
                    "prefix": { "type": "string" },
                    "pattern": { "type": "string" }
                }
            }
        }),
        serde_json::json!({
            "name": "read_file",
            "description": "Read a single file with L<n> line numbers (up to 220 lines per call). Prefer read_files when reading multiple files.",
            "parameters": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "start_line": { "type": "integer" },
                    "end_line": { "type": "integer" }
                },
                "required": ["path"]
            }
        }),
        serde_json::json!({
            "name": "read_files",
            "description": "Batch-read up to 8 files concurrently in ONE turn with L<n> line numbers. Always prefer this over multiple separate turns.",
            "parameters": {
                "type": "object",
                "properties": {
                    "items": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string" },
                                "start_line": { "type": "integer" },
                                "end_line": { "type": "integer" }
                            },
                            "required": ["path"]
                        }
                    }
                },
                "required": ["items"]
            }
        }),
        serde_json::json!({
            "name": "search_code",
            "description": "Case-insensitive grep across workspace returning path:line: snippet (up to 30 hits).",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "path_prefix": { "type": "string" }
                },
                "required": ["query"]
            }
        }),
        serde_json::json!({
            "name": "run_public_tests",
            "description": "Run the public test suite and return exit_code and failure details.",
            "parameters": {
                "type": "object",
                "properties": {}
            }
        }),
    ];
    if mode == AiPolicyMode::WriteCode {
        defs.push(serde_json::json!({
            "name": "edit_file",
            "description": "Edit an unlocked file using (1) target+replacement, (2) edits:[{target,replacement}] batch, (3) start_line+end_line+replacement (1-indexed inclusive), or (4) updated_content.",
            "parameters": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "target": { "type": "string" },
                    "replacement": { "type": "string" },
                    "start_line": { "type": "integer" },
                    "end_line": { "type": "integer" },
                    "edits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string" },
                                "replacement": { "type": "string" }
                            },
                            "required": ["target", "replacement"]
                        }
                    },
                    "updated_content": { "type": "string" }
                },
                "required": ["path"]
            }
        }));
        defs.push(serde_json::json!({
            "name": "write_file",
            "description": "Create or overwrite an unlocked file (auto-creates parent folders).",
            "parameters": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "updated_content": { "type": "string" }
                },
                "required": ["path", "updated_content"]
            }
        }));
        defs.push(serde_json::json!({
            "name": "delete_file",
            "description": "Delete an unlocked workspace file.",
            "parameters": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" }
                },
                "required": ["path"]
            }
        }));
        defs.push(serde_json::json!({
            "name": "run_command",
            "description": "Execute a shell command in workspace root (node, npm, python, pytest, mvn, git, ls, etc.).",
            "parameters": {
                "type": "object",
                "properties": { "command": { "type": "string" } },
                "required": ["command"]
            }
        }));
    }
    defs
}

fn uppercase_gemini_schema_types(val: &mut serde_json::Value) {
    if let Some(obj) = val.as_object_mut() {
        if let Some(serde_json::Value::String(t)) = obj.get_mut("type") {
            *t = t.to_ascii_uppercase();
        }
        for (_, child) in obj.iter_mut() {
            uppercase_gemini_schema_types(child);
        }
    } else if let Some(arr) = val.as_array_mut() {
        for item in arr {
            uppercase_gemini_schema_types(item);
        }
    }
}

pub(crate) fn to_gemini_tool_declarations(mode: AiPolicyMode) -> Vec<serde_json::Value> {
    canonical_tool_definitions(mode)
        .into_iter()
        .map(|mut spec| {
            if spec["name"].as_str() == Some("run_public_tests")
                && let Some(obj) = spec.as_object_mut()
            {
                obj.remove("parameters");
            } else if let Some(params) = spec.get_mut("parameters") {
                uppercase_gemini_schema_types(params);
            }
            spec
        })
        .collect()
}

pub(crate) fn to_openai_tool_declarations(mode: AiPolicyMode) -> Vec<serde_json::Value> {
    canonical_tool_definitions(mode)
        .into_iter()
        .map(|spec| {
            serde_json::json!({
                "type": "function",
                "function": spec
            })
        })
        .collect()
}

pub(crate) fn format_agent_tool_target(name: &str, args: &serde_json::Value) -> String {
    match name {
        "list_files" => args["prefix"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| args["pattern"].as_str().filter(|s| !s.trim().is_empty()))
            .unwrap_or("workspace")
            .to_string(),
        "read_file" => {
            let p = args["path"].as_str().unwrap_or("");
            match (args["start_line"].as_u64(), args["end_line"].as_u64()) {
                (Some(s), Some(e)) => format!("{p}:{s}-{e}"),
                (Some(s), None) => format!("{p}:{s}+"),
                _ => p.to_string(),
            }
        }
        "read_files" => {
            let items = args["items"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.get("path").and_then(|p| p.as_str()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if items.is_empty() {
                "0 files".to_string()
            } else if items.len() <= 2 {
                items.join(", ")
            } else {
                format!("{}, {} (+{})", items[0], items[1], items.len() - 2)
            }
        }
        "edit_file" | "write_file" | "delete_file" => {
            args["path"].as_str().unwrap_or("").to_string()
        }
        "search_code" => args["query"].as_str().unwrap_or("").to_string(),
        "run_command" => args["command"].as_str().unwrap_or("").to_string(),
        "run_public_tests" => "public tests".to_string(),
        other => other.to_string(),
    }
}

pub(crate) struct AgentLoopState {
    pub(crate) steps: Vec<AiAgentStep>,
    pub(crate) edits: Vec<ProposedFileEdit>,
    pub(crate) seen_reads: HashMap<String, Vec<(usize, usize)>>,
    pub(crate) seen_calls: HashMap<String, u32>,
    pub(crate) tests_dirty: bool,
    pub(crate) last_test_exit: Option<i32>,
    pub(crate) last_test_summary: Option<String>,
    pub(crate) verified_nudge_sent: bool,
    pub(crate) stalled_turns: u32,
    pub(crate) total_prompt_tokens: u32,
    pub(crate) total_completion_tokens: u32,
    pub(crate) usage_reported: bool,
}

impl AgentLoopState {
    pub(crate) fn new() -> Self {
        Self {
            steps: Vec::new(),
            edits: Vec::new(),
            seen_reads: HashMap::new(),
            seen_calls: HashMap::new(),
            tests_dirty: true,
            last_test_exit: None,
            last_test_summary: None,
            verified_nudge_sent: false,
            stalled_turns: 0,
            total_prompt_tokens: 0,
            total_completion_tokens: 0,
            usage_reported: false,
        }
    }
}

pub(crate) struct AgentToolCall {
    pub(crate) call_id: Option<String>,
    pub(crate) name: String,
    pub(crate) args: serde_json::Value,
}

pub(crate) struct ExecutedToolResult {
    pub(crate) call_id: Option<String>,
    pub(crate) name: String,
    pub(crate) progressed: bool,
    pub(crate) payload: serde_json::Value,
}

pub(crate) fn is_read_only_tool(name: &str) -> bool {
    matches!(
        name,
        "list_files" | "read_file" | "read_files" | "search_code"
    )
}

async fn apply_post_edit_syntax_gate(
    tools: &dyn WorkspaceToolExecutor,
    rel: &str,
    summary: &mut String,
    detail: &mut Option<String>,
    payload: &mut serde_json::Value,
) {
    if let Some(Err(diag)) = tools.syntax_check(rel).await {
        summary.push_str(" (syntax warning)");
        if let Some(existing) = detail.as_mut() {
            existing.push_str(&format!("\nSyntax check warning: {diag}"));
        }
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("syntax_warning".to_string(), serde_json::json!(diag));
        }
    }
}

pub(crate) async fn dispatch_agent_tool(
    state: &mut AgentLoopState,
    policy: &AssessmentAiPolicy,
    tools: &dyn WorkspaceToolExecutor,
    tx: Option<&tokio::sync::mpsc::Sender<AiStreamEvent>>,
    turn: u32,
    name: &str,
    args: &serde_json::Value,
) -> (bool, serde_json::Value) {
    let step_num = u32::try_from(state.steps.len() + 1).unwrap_or(1);
    let pre_target = format_agent_tool_target(name, args);
    if let Some(sender) = tx {
        let _ = sender
            .send(AiStreamEvent::ToolStart {
                step: step_num,
                tool: name.to_string(),
                target: pre_target.clone(),
            })
            .await;
    }
    let call_sig = format!("{name}:{args}");
    let mut turn_made_progress = false;
    let mut latest_edit: Option<ProposedFileEdit> = None;

    let (target, mut summary, ok, mut detail, mut payload) = match name {
        "list_files" => {
            let prefix = args["prefix"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let pattern = args["pattern"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase);
            if let std::collections::hash_map::Entry::Vacant(e) = state.seen_calls.entry(call_sig) {
                e.insert(turn);
                turn_made_progress = true;
                let mut files = tools.list_files_with_meta().await;
                if policy.mode == AiPolicyMode::WriteCode {
                    files.retain(|f| !f.starts_with("AI_ASSISTANT_RULES.md"));
                }
                if let Some(px) = prefix {
                    let norm = px.trim_start_matches("./");
                    files.retain(|f| f.starts_with(norm));
                }
                if let Some(pat) = pattern {
                    files.retain(|f| f.to_ascii_lowercase().contains(&pat));
                }
                let count = files.len();
                let detail_txt = files
                    .iter()
                    .take(60)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n");
                (
                    pre_target,
                    format!("Listed {count} workspace files"),
                    true,
                    Some(detail_txt),
                    serde_json::json!({ "files": files }),
                )
            } else {
                (
                    pre_target,
                    "Already listed files".to_string(),
                    true,
                    Some("File list already in context above".to_string()),
                    serde_json::json!({
                        "already_listed": true,
                        "note": "Workspace file list already in context above."
                    }),
                )
            }
        }
        "read_file" => {
            let p = args["path"].as_str().unwrap_or("");
            let norm_p = p.trim_start_matches("./").to_string();
            let req_start = args["start_line"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(1)
                .max(1);
            let req_end = args["end_line"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(req_start + 219);
            let already_covered = state
                .seen_reads
                .get(&norm_p)
                .is_some_and(|ranges| ranges.iter().any(|(s, e)| *s <= req_start && req_end <= *e));
            if is_hidden_or_restricted_path(p)
                || (policy.mode == AiPolicyMode::WriteCode && norm_p == "AI_ASSISTANT_RULES.md")
            {
                (
                    pre_target,
                    "Skipped restricted file".to_string(),
                    false,
                    Some("Restricted assessment file".to_string()),
                    serde_json::json!({ "error": "path is restricted; inspect application source files instead" }),
                )
            } else if already_covered {
                (
                    pre_target,
                    format!("Skipped duplicate read of {p}"),
                    true,
                    Some("Already read in context (unchanged)".to_string()),
                    serde_json::json!({
                        "path": p,
                        "already_read": true,
                        "note": "Lines already in context above and unchanged. Proceed directly to edit_file, another file, or answer."
                    }),
                )
            } else {
                match tools
                    .read_file_range(p, Some(req_start), Some(req_end))
                    .await
                {
                    Ok(c) => {
                        state
                            .seen_reads
                            .entry(norm_p)
                            .or_default()
                            .push((req_start, req_end));
                        turn_made_progress = true;
                        let preview: String = c.chars().take(1200).collect();
                        (
                            pre_target,
                            format!("Read {} ({} bytes)", p, c.len()),
                            true,
                            Some(preview),
                            serde_json::json!({
                                "path": p,
                                "start_line": req_start,
                                "end_line": req_end,
                                "content": c
                            }),
                        )
                    }
                    Err(e) => (
                        pre_target,
                        format!("Read failed: {e}"),
                        false,
                        Some(e.clone()),
                        serde_json::json!({ "error": e }),
                    ),
                }
            }
        }
        "read_files" => {
            return dispatch_read_files_batch(state, policy, tools, tx, step_num, pre_target, args)
                .await;
        }
        "search_code" => {
            let q = args["query"].as_str().unwrap_or("");
            let prefix = args["path_prefix"].as_str();
            if let std::collections::hash_map::Entry::Vacant(e) = state.seen_calls.entry(call_sig) {
                e.insert(turn);
                match tools.search_code_scoped(q, prefix).await {
                    Ok(hits) => {
                        if !hits.is_empty() {
                            turn_made_progress = true;
                        }
                        (
                            q.to_string(),
                            format!("Found {} matches for '{}'", hits.len(), q),
                            true,
                            if hits.is_empty() {
                                Some("No matches".to_string())
                            } else {
                                Some(hits.iter().take(30).cloned().collect::<Vec<_>>().join("\n"))
                            },
                            serde_json::json!({ "matches": hits }),
                        )
                    }
                    Err(e) => (
                        q.to_string(),
                        format!("Search failed: {e}"),
                        false,
                        Some(e.clone()),
                        serde_json::json!({ "error": e }),
                    ),
                }
            } else {
                (
                    q.to_string(),
                    format!("Skipped duplicate search '{q}'"),
                    true,
                    Some("Search results already in context above".to_string()),
                    serde_json::json!({
                        "already_searched": true,
                        "note": "Identical search already returned above; try a different query or inspect/edit matching files."
                    }),
                )
            }
        }
        "run_command" if policy.mode == AiPolicyMode::WriteCode => {
            let cmd_str = args["command"].as_str().unwrap_or("");
            match tools.run_command(cmd_str).await {
                Ok((code, out)) => {
                    turn_made_progress = true;
                    state.tests_dirty = true;
                    state
                        .seen_calls
                        .retain(|k, _| !k.starts_with("search_code:"));
                    let compact = compact_test_output(&out, 2200);
                    (
                        cmd_str.to_string(),
                        format!("Command exited {code}"),
                        code == 0,
                        Some(format!("$ {cmd_str}\nexit {code}\n{compact}")),
                        serde_json::json!({ "exit_code": code, "output": compact }),
                    )
                }
                Err(e) => (
                    cmd_str.to_string(),
                    format!("Command blocked/failed: {e}"),
                    false,
                    Some(format!("$ {cmd_str}\nerror: {e}")),
                    serde_json::json!({ "error": e }),
                ),
            }
        }
        "run_public_tests" => {
            if !state.tests_dirty {
                let code = state.last_test_exit.unwrap_or(1);
                let note = if code == 0 {
                    "All public tests already passed (exit 0) on current workspace state. Summarize your verified fix cleanly without calling more tools."
                } else {
                    "Public tests already ran and FAILED on the exact current files. Call edit_file on the failing module before re-running run_public_tests."
                };
                (
                    "public tests".to_string(),
                    "Tests already ran on current code".to_string(),
                    state.last_test_exit == Some(0),
                    Some("Workspace unchanged since last test run".to_string()),
                    serde_json::json!({
                        "already_ran": true,
                        "exit_code": code,
                        "note": note
                    }),
                )
            } else {
                match tools.run_public_tests().await {
                    Ok((code, out)) => {
                        state.tests_dirty = false;
                        state.last_test_exit = Some(code);
                        turn_made_progress = true;
                        let compact = compact_test_output(&out, 4500);
                        state.last_test_summary = Some(compact_test_output(&out, 420));
                        let ui_detail = compact_test_output(&out, 1800);
                        let status_label = if code == 0 {
                            "ALL_TESTS_PASSED"
                        } else {
                            "TESTS_FAILED"
                        };
                        (
                            "public tests".to_string(),
                            format!("Ran public tests (exit {code})"),
                            code == 0,
                            Some(ui_detail),
                            serde_json::json!({
                                "exit_code": code,
                                "status": status_label,
                                "output": compact
                            }),
                        )
                    }
                    Err(e) => (
                        "public tests".to_string(),
                        format!("Test run failed: {e}"),
                        false,
                        Some(e.clone()),
                        serde_json::json!({ "error": e }),
                    ),
                }
            }
        }
        "edit_file" if policy.mode == AiPolicyMode::WriteCode => {
            let p = args["path"].as_str().unwrap_or("");
            let target_snippet = args["target"].as_str();
            let replacement = args["replacement"].as_str();
            let updated_full = args["updated_content"].as_str();
            let start_ln = args["start_line"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok());
            let end_ln = args["end_line"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok());
            let batch_pairs: Option<Vec<(String, String)>> = args["edits"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            Some((
                                item.get("target")?.as_str()?.to_string(),
                                item.get("replacement")?.as_str()?.to_string(),
                            ))
                        })
                        .collect()
                })
                .filter(|v: &Vec<(String, String)>| !v.is_empty());

            match normalize_workspace_relative_path(p) {
                Ok(norm) => {
                    let rel = norm.to_string_lossy().replace('\\', "/");
                    if is_locked_ai_edit_path(&rel) {
                        let ed = ProposedFileEdit {
                            relative_path: rel.clone(),
                            summary: "Blocked locked file edit".to_string(),
                            updated_content: String::new(),
                            previous_content: None,
                            applied: false,
                        };
                        latest_edit = Some(ed.clone());
                        state.edits.push(ed);
                        (
                            rel,
                            "Blocked edit to locked file".to_string(),
                            false,
                            Some("Locked read-only assessment file".to_string()),
                            serde_json::json!({ "error": "file is locked read-only" }),
                        )
                    } else if let Some(pairs) = batch_pairs {
                        match tools.patch_file_batch(&rel, &pairs).await {
                            Ok((prev, updated)) => {
                                state.seen_reads.remove(&rel);
                                state
                                    .seen_calls
                                    .retain(|k, _| !k.starts_with("search_code:"));
                                state.tests_dirty = true;
                                turn_made_progress = true;
                                let count = pairs.len();
                                let ed = ProposedFileEdit {
                                    relative_path: rel.clone(),
                                    summary: format!("Applied {count} surgical edits"),
                                    updated_content: updated,
                                    previous_content: Some(prev),
                                    applied: true,
                                };
                                latest_edit = Some(ed.clone());
                                state.edits.push(ed);
                                (
                                    rel.clone(),
                                    format!("Patched {rel} ({count} edits)"),
                                    true,
                                    Some(format!("Applied {count} batch replacements in {rel}")),
                                    serde_json::json!({
                                        "ok": true,
                                        "path": rel,
                                        "edits_applied": count,
                                        "hint": "Proceed to next file edit or call run_public_tests."
                                    }),
                                )
                            }
                            Err(e) => (
                                rel,
                                format!("Batch patch rejected: {e}"),
                                false,
                                Some(e.clone()),
                                serde_json::json!({ "error": e }),
                            ),
                        }
                    } else if let (Some(s), Some(e), Some(repl)) = (start_ln, end_ln, replacement) {
                        match tools.patch_file_lines(&rel, s, e, repl).await {
                            Ok((prev, updated)) => {
                                state.seen_reads.remove(&rel);
                                state
                                    .seen_calls
                                    .retain(|k, _| !k.starts_with("search_code:"));
                                state.tests_dirty = true;
                                turn_made_progress = true;
                                let ed = ProposedFileEdit {
                                    relative_path: rel.clone(),
                                    summary: format!("Replaced lines {s}..={e}"),
                                    updated_content: updated,
                                    previous_content: Some(prev),
                                    applied: true,
                                };
                                latest_edit = Some(ed.clone());
                                state.edits.push(ed);
                                (
                                    rel.clone(),
                                    format!("Patched {rel} L{s}-L{e}"),
                                    true,
                                    Some(format!("Replaced lines {s}..={e} in {rel}")),
                                    serde_json::json!({
                                        "ok": true,
                                        "path": rel,
                                        "hint": "Proceed to next edit or call run_public_tests."
                                    }),
                                )
                            }
                            Err(err) => (
                                rel,
                                format!("Line patch rejected: {err}"),
                                false,
                                Some(err.clone()),
                                serde_json::json!({ "error": err }),
                            ),
                        }
                    } else if let (Some(tgt), Some(repl)) = (target_snippet, replacement) {
                        match tools.patch_file(&rel, tgt, repl).await {
                            Ok((prev, updated)) => {
                                state.seen_reads.remove(&rel);
                                state
                                    .seen_calls
                                    .retain(|k, _| !k.starts_with("search_code:"));
                                state.tests_dirty = true;
                                turn_made_progress = true;
                                let ed = ProposedFileEdit {
                                    relative_path: rel.clone(),
                                    summary: "Applied surgical patch".to_string(),
                                    updated_content: updated,
                                    previous_content: Some(prev),
                                    applied: true,
                                };
                                latest_edit = Some(ed.clone());
                                state.edits.push(ed);
                                (
                                    rel.clone(),
                                    format!("Patched {rel}"),
                                    true,
                                    Some(format!(
                                        "Replaced target block with {} chars in {rel}",
                                        repl.len()
                                    )),
                                    serde_json::json!({
                                        "ok": true,
                                        "path": rel,
                                        "hint": "Proceed to next edit or call run_public_tests."
                                    }),
                                )
                            }
                            Err(e) => (
                                rel,
                                format!("Patch rejected: {e}"),
                                false,
                                Some(e.clone()),
                                serde_json::json!({ "error": e }),
                            ),
                        }
                    } else if let Some(full) = updated_full {
                        let prev = tools.read_file(&rel).await.ok();
                        match tools.edit_file(&rel, full).await {
                            Ok(msg) => {
                                state.seen_reads.remove(&rel);
                                state
                                    .seen_calls
                                    .retain(|k, _| !k.starts_with("search_code:"));
                                state.tests_dirty = true;
                                turn_made_progress = true;
                                let ed = ProposedFileEdit {
                                    relative_path: rel.clone(),
                                    summary: "Updated file content".to_string(),
                                    updated_content: full.to_string(),
                                    previous_content: prev,
                                    applied: true,
                                };
                                latest_edit = Some(ed.clone());
                                state.edits.push(ed);
                                (
                                    rel,
                                    msg.clone(),
                                    true,
                                    Some(msg),
                                    serde_json::json!({ "ok": true }),
                                )
                            }
                            Err(e) => (
                                rel,
                                format!("Edit failed: {e}"),
                                false,
                                Some(e.clone()),
                                serde_json::json!({ "error": e }),
                            ),
                        }
                    } else {
                        (
                            rel,
                            "Missing edit parameters".to_string(),
                            false,
                            Some("Pass target+replacement, edits:[...], start_line+end_line+replacement, or updated_content".to_string()),
                            serde_json::json!({ "error": "pass target+replacement, edits:[...], start_line+end_line+replacement, or updated_content" }),
                        )
                    }
                }
                Err(e) => (
                    p.to_string(),
                    format!("Invalid path: {e}"),
                    false,
                    Some(e.to_string()),
                    serde_json::json!({ "error": e.to_string() }),
                ),
            }
        }
        "write_file" if policy.mode == AiPolicyMode::WriteCode => {
            let p = args["path"].as_str().unwrap_or("");
            let updated = args["updated_content"].as_str().unwrap_or("");
            match normalize_workspace_relative_path(p) {
                Ok(norm) => {
                    let rel = norm.to_string_lossy().replace('\\', "/");
                    if is_locked_ai_edit_path(&rel) {
                        (
                            rel,
                            "Blocked locked file write".to_string(),
                            false,
                            Some("Locked read-only assessment file".to_string()),
                            serde_json::json!({ "error": "file is locked read-only" }),
                        )
                    } else {
                        let prev = tools.read_file(&rel).await.ok();
                        match tools.edit_file(&rel, updated).await {
                            Ok(msg) => {
                                state.seen_reads.remove(&rel);
                                state
                                    .seen_calls
                                    .retain(|k, _| !k.starts_with("search_code:"));
                                state.tests_dirty = true;
                                turn_made_progress = true;
                                let ed = ProposedFileEdit {
                                    relative_path: rel.clone(),
                                    summary: "Wrote file content".to_string(),
                                    updated_content: updated.to_string(),
                                    previous_content: prev,
                                    applied: true,
                                };
                                latest_edit = Some(ed.clone());
                                state.edits.push(ed);
                                (
                                    rel,
                                    msg.clone(),
                                    true,
                                    Some(msg),
                                    serde_json::json!({ "ok": true }),
                                )
                            }
                            Err(e) => (
                                rel,
                                format!("Write failed: {e}"),
                                false,
                                Some(e.clone()),
                                serde_json::json!({ "error": e }),
                            ),
                        }
                    }
                }
                Err(e) => (
                    p.to_string(),
                    format!("Invalid path: {e}"),
                    false,
                    Some(e.to_string()),
                    serde_json::json!({ "error": e.to_string() }),
                ),
            }
        }
        "delete_file" if policy.mode == AiPolicyMode::WriteCode => {
            let p = args["path"].as_str().unwrap_or("");
            match normalize_workspace_relative_path(p) {
                Ok(norm) => {
                    let rel = norm.to_string_lossy().replace('\\', "/");
                    if is_locked_ai_edit_path(&rel) {
                        (
                            rel,
                            "Blocked locked file deletion".to_string(),
                            false,
                            Some("Locked read-only assessment file".to_string()),
                            serde_json::json!({ "error": "file is locked read-only" }),
                        )
                    } else {
                        match tools.delete_file(&rel).await {
                            Ok(msg) => {
                                state.seen_reads.remove(&rel);
                                state
                                    .seen_calls
                                    .retain(|k, _| !k.starts_with("search_code:"));
                                state.tests_dirty = true;
                                turn_made_progress = true;
                                (
                                    rel,
                                    msg.clone(),
                                    true,
                                    Some(msg),
                                    serde_json::json!({ "ok": true }),
                                )
                            }
                            Err(e) => (
                                rel,
                                format!("Delete failed: {e}"),
                                false,
                                Some(e.clone()),
                                serde_json::json!({ "error": e }),
                            ),
                        }
                    }
                }
                Err(e) => (
                    p.to_string(),
                    format!("Invalid path: {e}"),
                    false,
                    Some(e.to_string()),
                    serde_json::json!({ "error": e.to_string() }),
                ),
            }
        }
        other => (
            other.to_string(),
            "Tool disallowed in current policy".to_string(),
            false,
            Some("Disabled in current AI mode".to_string()),
            serde_json::json!({ "error": "tool disallowed" }),
        ),
    };

    if ok && matches!(name, "edit_file" | "write_file") {
        apply_post_edit_syntax_gate(tools, &target, &mut summary, &mut detail, &mut payload).await;
    }

    if let Some(sender) = tx {
        let _ = sender
            .send(AiStreamEvent::ToolResult {
                step: step_num,
                tool: name.to_string(),
                target: target.clone(),
                summary: summary.clone(),
                ok,
                edit: latest_edit,
                detail: detail.clone(),
            })
            .await;
    }

    state.steps.push(AiAgentStep {
        step: step_num,
        tool: name.to_string(),
        target,
        summary,
        ok,
        detail,
    });
    (turn_made_progress, payload)
}

type BoxedIoFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Safe zero-unsafe concurrent future joiner for borrowed trait objects (`&dyn WorkspaceToolExecutor`).
async fn poll_all_concurrently<'a, T>(futs: Vec<BoxedIoFut<'a, T>>) -> Vec<T> {
    if futs.is_empty() {
        return Vec::new();
    }
    let mut slots: Vec<Option<BoxedIoFut<'a, T>>> = futs.into_iter().map(Some).collect();
    let mut results: Vec<Option<T>> = (0..slots.len()).map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut all_done = true;
        for (idx, slot) in slots.iter_mut().enumerate() {
            if let Some(fut) = slot.as_mut() {
                match fut.as_mut().poll(cx) {
                    Poll::Ready(val) => {
                        results[idx] = Some(val);
                        *slot = None;
                    }
                    Poll::Pending => {
                        all_done = false;
                    }
                }
            }
        }
        if all_done {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    results.into_iter().flatten().collect()
}

enum PreparedReadTask {
    Cached {
        target: String,
        summary: String,
        ok: bool,
        detail: Option<String>,
        payload: serde_json::Value,
    },
    ListFiles {
        call_sig: String,
        pre_target: String,
        prefix: Option<String>,
        pattern: Option<String>,
        result_idx: usize,
    },
    ReadFile {
        path: String,
        norm_p: String,
        req_start: usize,
        req_end: usize,
        pre_target: String,
        result_idx: usize,
    },
    SearchCode {
        call_sig: String,
        query: String,
        result_idx: usize,
    },
}

enum ReadIoOutcome {
    Files(Vec<String>),
    Content(Result<String, String>),
    Hits(Result<Vec<String>, String>),
}

/// Dispatches a turn's tool calls, executing contiguous runs of >=2 read-only inspections
/// (`list_files`, `read_file`, `search_code`) concurrently while keeping mutations strictly serial.
pub(crate) async fn execute_tool_batch(
    state: &mut AgentLoopState,
    policy: &AssessmentAiPolicy,
    tools: &dyn WorkspaceToolExecutor,
    tx: Option<&tokio::sync::mpsc::Sender<AiStreamEvent>>,
    turn: u32,
    calls: Vec<AgentToolCall>,
) -> Vec<ExecutedToolResult> {
    let mut results = Vec::with_capacity(calls.len());
    let mut idx = 0usize;
    while idx < calls.len() {
        if is_read_only_tool(&calls[idx].name) {
            let start = idx;
            while idx < calls.len() && is_read_only_tool(&calls[idx].name) {
                idx += 1;
            }
            if idx - start >= 2 {
                let slice = &calls[start..idx];
                let batch_out =
                    execute_parallel_read_slice(state, policy, tools, tx, turn, slice).await;
                results.extend(batch_out);
                continue;
            }
            let call = &calls[start];
            let (progressed, payload) =
                dispatch_agent_tool(state, policy, tools, tx, turn, &call.name, &call.args).await;
            results.push(ExecutedToolResult {
                call_id: call.call_id.clone(),
                name: call.name.clone(),
                progressed,
                payload,
            });
        } else {
            let call = &calls[idx];
            let (progressed, payload) =
                dispatch_agent_tool(state, policy, tools, tx, turn, &call.name, &call.args).await;
            results.push(ExecutedToolResult {
                call_id: call.call_id.clone(),
                name: call.name.clone(),
                progressed,
                payload,
            });
            idx += 1;
        }
    }
    results
}

async fn execute_parallel_read_slice(
    state: &mut AgentLoopState,
    policy: &AssessmentAiPolicy,
    tools: &dyn WorkspaceToolExecutor,
    tx: Option<&tokio::sync::mpsc::Sender<AiStreamEvent>>,
    turn: u32,
    slice: &[AgentToolCall],
) -> Vec<ExecutedToolResult> {
    let base_step = state.steps.len() + 1;
    let mut prepared: Vec<PreparedReadTask> = Vec::with_capacity(slice.len());
    let mut futs: Vec<BoxedIoFut<'_, ReadIoOutcome>> = Vec::new();
    // Deduplicate identical read/search requests within the very same parallel batch.
    let mut batch_seen_calls: HashMap<String, bool> = HashMap::new();
    let mut batch_seen_reads: HashMap<String, Vec<(usize, usize)>> = HashMap::new();

    for (offset, call) in slice.iter().enumerate() {
        let step_num = u32::try_from(base_step + offset).unwrap_or(1);
        let pre_target = format_agent_tool_target(&call.name, &call.args);
        if let Some(sender) = tx {
            let _ = sender
                .send(AiStreamEvent::ToolStart {
                    step: step_num,
                    tool: call.name.clone(),
                    target: pre_target.clone(),
                })
                .await;
        }
        let call_sig = format!("{}:{}", call.name, call.args);
        match call.name.as_str() {
            "list_files" => {
                if state.seen_calls.contains_key(&call_sig)
                    || batch_seen_calls.contains_key(&call_sig)
                {
                    prepared.push(PreparedReadTask::Cached {
                        target: pre_target,
                        summary: "Already listed files".to_string(),
                        ok: true,
                        detail: Some("File list already in context above".to_string()),
                        payload: serde_json::json!({
                            "already_listed": true,
                            "note": "Workspace file list already in context above."
                        }),
                    });
                } else {
                    batch_seen_calls.insert(call_sig.clone(), true);
                    let prefix = call.args["prefix"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let pattern = call.args["pattern"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_ascii_lowercase);
                    let ridx = futs.len();
                    futs.push(Box::pin(async move {
                        ReadIoOutcome::Files(tools.list_files_with_meta().await)
                    }));
                    prepared.push(PreparedReadTask::ListFiles {
                        call_sig,
                        pre_target,
                        prefix,
                        pattern,
                        result_idx: ridx,
                    });
                }
            }
            "read_file" => {
                let p = call.args["path"].as_str().unwrap_or("").to_string();
                let norm_p = p.trim_start_matches("./").to_string();
                let req_start = call.args["start_line"]
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .unwrap_or(1)
                    .max(1);
                let req_end = call.args["end_line"]
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .unwrap_or(req_start + 219);
                let covered = state
                    .seen_reads
                    .get(&norm_p)
                    .into_iter()
                    .chain(batch_seen_reads.get(&norm_p))
                    .flatten()
                    .any(|(s, e)| *s <= req_start && req_end <= *e);

                if is_hidden_or_restricted_path(&p)
                    || (policy.mode == AiPolicyMode::WriteCode && norm_p == "AI_ASSISTANT_RULES.md")
                {
                    prepared.push(PreparedReadTask::Cached {
                        target: pre_target,
                        summary: "Skipped restricted file".to_string(),
                        ok: false,
                        detail: Some("Restricted assessment file".to_string()),
                        payload: serde_json::json!({
                            "error": "path is restricted; inspect application source files instead"
                        }),
                    });
                } else if covered {
                    prepared.push(PreparedReadTask::Cached {
                        target: pre_target,
                        summary: format!("Skipped duplicate read of {p}"),
                        ok: true,
                        detail: Some("Already read in context (unchanged)".to_string()),
                        payload: serde_json::json!({
                            "path": p,
                            "already_read": true,
                            "note": "Lines already in context above and unchanged. Proceed directly to edit_file, another file, or answer."
                        }),
                    });
                } else {
                    batch_seen_reads
                        .entry(norm_p.clone())
                        .or_default()
                        .push((req_start, req_end));
                    let ridx = futs.len();
                    let p_clone = p.clone();
                    futs.push(Box::pin(async move {
                        ReadIoOutcome::Content(
                            tools
                                .read_file_range(&p_clone, Some(req_start), Some(req_end))
                                .await,
                        )
                    }));
                    prepared.push(PreparedReadTask::ReadFile {
                        path: p,
                        norm_p,
                        req_start,
                        req_end,
                        pre_target,
                        result_idx: ridx,
                    });
                }
            }
            _ => {
                // search_code
                let q = call.args["query"].as_str().unwrap_or("").to_string();
                let prefix = call.args["path_prefix"].as_str().map(str::to_string);
                if state.seen_calls.contains_key(&call_sig)
                    || batch_seen_calls.contains_key(&call_sig)
                {
                    prepared.push(PreparedReadTask::Cached {
                        target: q.clone(),
                        summary: format!("Skipped duplicate search '{q}'"),
                        ok: true,
                        detail: Some("Search results already in context above".to_string()),
                        payload: serde_json::json!({
                            "already_searched": true,
                            "note": "Identical search already returned above; try a different query or inspect/edit matching files."
                        }),
                    });
                } else {
                    batch_seen_calls.insert(call_sig.clone(), true);
                    let ridx = futs.len();
                    let q_clone = q.clone();
                    futs.push(Box::pin(async move {
                        ReadIoOutcome::Hits(
                            tools.search_code_scoped(&q_clone, prefix.as_deref()).await,
                        )
                    }));
                    prepared.push(PreparedReadTask::SearchCode {
                        call_sig,
                        query: q,
                        result_idx: ridx,
                    });
                }
            }
        }
    }

    let io_outcomes = poll_all_concurrently(futs).await;
    let mut out = Vec::with_capacity(slice.len());

    for (offset, (call, prep)) in slice.iter().zip(prepared).enumerate() {
        let step_num = u32::try_from(base_step + offset).unwrap_or(1);
        let (target, summary, ok, detail, payload, progressed) = match prep {
            PreparedReadTask::Cached {
                target,
                summary,
                ok,
                detail,
                payload,
            } => (target, summary, ok, detail, payload, false),
            PreparedReadTask::ListFiles {
                call_sig,
                pre_target,
                prefix,
                pattern,
                result_idx,
            } => {
                state.seen_calls.entry(call_sig).or_insert(turn);
                let mut files = match io_outcomes.get(result_idx) {
                    Some(ReadIoOutcome::Files(f)) => f.clone(),
                    _ => Vec::new(),
                };
                if policy.mode == AiPolicyMode::WriteCode {
                    files.retain(|f| !f.starts_with("AI_ASSISTANT_RULES.md"));
                }
                if let Some(px) = prefix {
                    let norm = px.trim_start_matches("./");
                    files.retain(|f| f.starts_with(norm));
                }
                if let Some(pat) = pattern {
                    files.retain(|f| f.to_ascii_lowercase().contains(&pat));
                }
                let count = files.len();
                let detail_txt = files
                    .iter()
                    .take(60)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n");
                (
                    pre_target,
                    format!("Listed {count} workspace files"),
                    true,
                    Some(detail_txt),
                    serde_json::json!({ "files": files }),
                    true,
                )
            }
            PreparedReadTask::ReadFile {
                path,
                norm_p,
                req_start,
                req_end,
                pre_target,
                result_idx,
            } => match io_outcomes.get(result_idx) {
                Some(ReadIoOutcome::Content(Ok(c))) => {
                    state
                        .seen_reads
                        .entry(norm_p)
                        .or_default()
                        .push((req_start, req_end));
                    let preview: String = c.chars().take(1200).collect();
                    (
                        pre_target,
                        format!("Read {} ({} bytes)", path, c.len()),
                        true,
                        Some(preview),
                        serde_json::json!({
                            "path": path,
                            "start_line": req_start,
                            "end_line": req_end,
                            "content": c
                        }),
                        true,
                    )
                }
                Some(ReadIoOutcome::Content(Err(e))) => (
                    pre_target,
                    format!("Read failed: {e}"),
                    false,
                    Some(e.clone()),
                    serde_json::json!({ "error": e }),
                    false,
                ),
                _ => (
                    pre_target,
                    "Read failed: internal dispatch error".to_string(),
                    false,
                    None,
                    serde_json::json!({ "error": "internal dispatch error" }),
                    false,
                ),
            },
            PreparedReadTask::SearchCode {
                call_sig,
                query,
                result_idx,
            } => {
                state.seen_calls.entry(call_sig).or_insert(turn);
                match io_outcomes.get(result_idx) {
                    Some(ReadIoOutcome::Hits(Ok(hits))) => {
                        let progressed = !hits.is_empty();
                        (
                            query.clone(),
                            format!("Found {} matches for '{}'", hits.len(), query),
                            true,
                            if hits.is_empty() {
                                Some("No matches".to_string())
                            } else {
                                Some(hits.iter().take(30).cloned().collect::<Vec<_>>().join("\n"))
                            },
                            serde_json::json!({ "matches": hits }),
                            progressed,
                        )
                    }
                    Some(ReadIoOutcome::Hits(Err(e))) => (
                        query,
                        format!("Search failed: {e}"),
                        false,
                        Some(e.clone()),
                        serde_json::json!({ "error": e }),
                        false,
                    ),
                    _ => (
                        query,
                        "Search failed: internal dispatch error".to_string(),
                        false,
                        None,
                        serde_json::json!({ "error": "internal dispatch error" }),
                        false,
                    ),
                }
            }
        };

        if let Some(sender) = tx {
            let _ = sender
                .send(AiStreamEvent::ToolResult {
                    step: step_num,
                    tool: call.name.clone(),
                    target: target.clone(),
                    summary: summary.clone(),
                    ok,
                    edit: None,
                    detail: detail.clone(),
                })
                .await;
        }
        state.steps.push(AiAgentStep {
            step: step_num,
            tool: call.name.clone(),
            target,
            summary,
            ok,
            detail,
        });
        out.push(ExecutedToolResult {
            call_id: call.call_id.clone(),
            name: call.name.clone(),
            progressed,
            payload,
        });
    }
    out
}

async fn dispatch_read_files_batch(
    state: &mut AgentLoopState,
    policy: &AssessmentAiPolicy,
    tools: &dyn WorkspaceToolExecutor,
    tx: Option<&tokio::sync::mpsc::Sender<AiStreamEvent>>,
    step_num: u32,
    pre_target: String,
    args: &serde_json::Value,
) -> (bool, serde_json::Value) {
    let raw_items = args["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .take(8)
        .collect::<Vec<_>>();
    if raw_items.is_empty() {
        let err = "items array must contain 1..=8 objects with path".to_string();
        if let Some(sender) = tx {
            let _ = sender
                .send(AiStreamEvent::ToolResult {
                    step: step_num,
                    tool: "read_files".to_string(),
                    target: pre_target.clone(),
                    summary: "Invalid read_files arguments".to_string(),
                    ok: false,
                    edit: None,
                    detail: Some(err.clone()),
                })
                .await;
        }
        state.steps.push(AiAgentStep {
            step: step_num,
            tool: "read_files".to_string(),
            target: pre_target,
            summary: "Invalid read_files arguments".to_string(),
            ok: false,
            detail: Some(err.clone()),
        });
        return (false, serde_json::json!({ "error": err }));
    }

    enum BatchItemPlan {
        Ready(serde_json::Value),
        Pending {
            path: String,
            norm_p: String,
            req_start: usize,
            req_end: usize,
            io_idx: usize,
        },
    }

    let mut plans = Vec::with_capacity(raw_items.len());
    let mut futs: Vec<BoxedIoFut<'_, Result<String, String>>> = Vec::new();
    let mut local_seen: HashMap<String, Vec<(usize, usize)>> = HashMap::new();

    for item in raw_items {
        let p = item["path"].as_str().unwrap_or("").to_string();
        let norm_p = p.trim_start_matches("./").to_string();
        let req_start = item["start_line"]
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(1)
            .max(1);
        let req_end = item["end_line"]
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(req_start + 219);
        if p.trim().is_empty() {
            continue;
        }
        let covered = state
            .seen_reads
            .get(&norm_p)
            .into_iter()
            .chain(local_seen.get(&norm_p))
            .flatten()
            .any(|(s, e)| *s <= req_start && req_end <= *e);

        if is_hidden_or_restricted_path(&p)
            || (policy.mode == AiPolicyMode::WriteCode && norm_p == "AI_ASSISTANT_RULES.md")
        {
            plans.push(BatchItemPlan::Ready(serde_json::json!({
                "path": p,
                "error": "path is restricted"
            })));
        } else if covered {
            plans.push(BatchItemPlan::Ready(serde_json::json!({
                "path": p,
                "already_read": true,
                "note": "Already read in this turn and unchanged — do NOT re-read; call edit_file, search_code, or run_public_tests next."
            })));
        } else {
            local_seen
                .entry(norm_p.clone())
                .or_default()
                .push((req_start, req_end));
            let io_idx = futs.len();
            let p_clone = p.clone();
            futs.push(Box::pin(async move {
                tools
                    .read_file_range(&p_clone, Some(req_start), Some(req_end))
                    .await
            }));
            plans.push(BatchItemPlan::Pending {
                path: p,
                norm_p,
                req_start,
                req_end,
                io_idx,
            });
        }
    }

    let io_results = poll_all_concurrently(futs).await;
    let mut files_out = Vec::with_capacity(plans.len());
    let mut read_count = 0usize;
    let mut total_bytes = 0usize;
    let mut progressed = false;

    for plan in plans {
        match plan {
            BatchItemPlan::Ready(v) => files_out.push(v),
            BatchItemPlan::Pending {
                path,
                norm_p,
                req_start,
                req_end,
                io_idx,
            } => match io_results.get(io_idx) {
                Some(Ok(c)) => {
                    read_count += 1;
                    total_bytes += c.len();
                    progressed = true;
                    state
                        .seen_reads
                        .entry(norm_p)
                        .or_default()
                        .push((req_start, req_end));
                    files_out.push(serde_json::json!({
                        "path": path,
                        "start_line": req_start,
                        "end_line": req_end,
                        "content": c
                    }));
                }
                Some(Err(e)) => {
                    files_out.push(serde_json::json!({ "path": path, "error": e }));
                }
                None => {
                    files_out.push(serde_json::json!({ "path": path, "error": "internal error" }));
                }
            },
        }
    }

    let summary = if read_count > 0 {
        format!("Batch read {read_count} file(s) ({total_bytes} bytes)")
    } else {
        "Skipped duplicate/restricted batch reads".to_string()
    };
    let ok = read_count > 0 || !files_out.is_empty();
    let detail = files_out
        .iter()
        .filter_map(|f| f.get("path").and_then(|p| p.as_str()))
        .collect::<Vec<_>>()
        .join("\n");
    if let Some(sender) = tx {
        let _ = sender
            .send(AiStreamEvent::ToolResult {
                step: step_num,
                tool: "read_files".to_string(),
                target: pre_target.clone(),
                summary: summary.clone(),
                ok,
                edit: None,
                detail: Some(detail.clone()),
            })
            .await;
    }
    state.steps.push(AiAgentStep {
        step: step_num,
        tool: "read_files".to_string(),
        target: pre_target,
        summary,
        ok,
        detail: Some(detail),
    });
    (progressed, serde_json::json!({ "files": files_out }))
}
