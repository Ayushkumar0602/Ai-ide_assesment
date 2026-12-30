use std::time::Duration;

use async_trait::async_trait;

use crate::{
    AiAgentStep, AiBehaviorProfile, AiPolicyMode, AiStreamEvent, AssessmentAiPolicy,
    ProposedFileEdit,
    tools::{
        AgentLoopState, AgentToolCall, ExecutedToolResult, WorkspaceToolExecutor,
        dispatch_agent_tool, execute_tool_batch,
    },
};

pub(crate) struct AgentLoopOutcome {
    pub(crate) model: String,
    pub(crate) answer: String,
    pub(crate) prompt_tokens: u32,
    pub(crate) completion_tokens: u32,
    pub(crate) usage_reported: bool,
    pub(crate) edits: Vec<ProposedFileEdit>,
    pub(crate) steps: Vec<AiAgentStep>,
}

pub(crate) struct ModelTurnOutput {
    pub(crate) assistant_message: serde_json::Value,
    pub(crate) text_parts: Vec<String>,
    pub(crate) tool_calls: Vec<AgentToolCall>,
    pub(crate) prompt_tokens: Option<u32>,
    pub(crate) completion_tokens: Option<u32>,
}

pub(crate) struct FinalSynthesisOutput {
    pub(crate) text: Option<String>,
    pub(crate) prompt_tokens: Option<u32>,
    pub(crate) completion_tokens: Option<u32>,
}

pub(crate) struct TurnContext<'a> {
    pub(crate) model: &'a str,
    pub(crate) policy: &'a AssessmentAiPolicy,
    pub(crate) system_text: &'a str,
    pub(crate) tools_decl: &'a [serde_json::Value],
    pub(crate) tx: Option<&'a tokio::sync::mpsc::Sender<AiStreamEvent>>,
    pub(crate) turn: u32,
    pub(crate) deadline: tokio::time::Instant,
}

#[async_trait]
pub(crate) trait AgentModelAdapter: Send + Sync {
    fn provider_name(&self) -> &'static str;
    fn resolve_model(&self, policy: &AssessmentAiPolicy) -> String;
    fn init_messages(&self, user_prompt: &str) -> Vec<serde_json::Value>;
    fn compact_history(&self, messages: &mut Vec<serde_json::Value>) -> Vec<String>;

    async fn step_turn(
        &self,
        ctx: &TurnContext<'_>,
        messages: &[serde_json::Value],
    ) -> Result<ModelTurnOutput, String>;

    fn build_tool_declarations(&self, mode: AiPolicyMode) -> Vec<serde_json::Value>;

    fn append_assistant_and_tool_results(
        &self,
        messages: &mut Vec<serde_json::Value>,
        assistant_msg: serde_json::Value,
        results: Vec<ExecutedToolResult>,
        extra_steer: Option<&str>,
    );

    fn append_assistant_and_steer(
        &self,
        messages: &mut Vec<serde_json::Value>,
        assistant_msg: serde_json::Value,
        steer_text: &str,
    );

    fn append_user_note(&self, messages: &mut Vec<serde_json::Value>, text: &str);

    async fn synthesize_final(
        &self,
        model: &str,
        system_text: &str,
        messages: &[serde_json::Value],
        tx: Option<&tokio::sync::mpsc::Sender<AiStreamEvent>>,
        turn: u32,
        deadline: tokio::time::Instant,
    ) -> Result<FinalSynthesisOutput, String>;
}

/// Preserves all completed file edits, tool steps, and test outcomes whenever an agent run hits
/// a timeout, upstream error, or deadline mid-flight rather than discarding progress.
pub(crate) fn format_partial_agent_outcome(
    state: AgentLoopState,
    model: String,
    reason: &str,
) -> Result<AgentLoopOutcome, String> {
    if state.steps.is_empty() && state.edits.is_empty() {
        return Err(reason.to_string());
    }
    let applied: Vec<String> = state
        .edits
        .iter()
        .filter(|e| e.applied)
        .map(|e| format!("- `{}` — {}", e.relative_path, e.summary))
        .collect();
    let step_count = state.steps.len();
    let test_note = state
        .last_test_exit
        .map(|code| format!("- Last test run: `exit {code}`"))
        .unwrap_or_default();
    let edits_section = if applied.is_empty() {
        String::new()
    } else {
        format!(
            "\n\n**Preserved File Edits ({}):**\n{}",
            applied.len(),
            applied.join("\n")
        )
    };
    let last_steps: Vec<String> = state
        .steps
        .iter()
        .rev()
        .take(4)
        .rev()
        .map(|s| format!("- `{}` `{}`: {}", s.tool, s.target, s.summary))
        .collect();
    let steps_section = if last_steps.is_empty() {
        String::new()
    } else {
        format!(
            "\n\n**Recent Executed Steps ({step_count} total):**\n{}",
            last_steps.join("\n")
        )
    };
    let test_line = if test_note.is_empty() {
        String::new()
    } else {
        format!("\n{test_note}")
    };
    let summary = format!(
        "> **Partial Progress Saved** — Stopped early after {step_count} step(s) (`{reason}`). All completed edits and inspection results remain intact below.{edits_section}{steps_section}{test_line}\n\nSend **\"continue\"** or click **Continue** to resume from this exact state."
    );
    Ok(AgentLoopOutcome {
        model,
        answer: summary,
        prompt_tokens: state.total_prompt_tokens,
        completion_tokens: state.total_completion_tokens,
        usage_reported: state.usage_reported,
        edits: state.edits,
        steps: state.steps,
    })
}

fn record_usage(state: &mut AgentLoopState, prompt: Option<u32>, completion: Option<u32>) {
    if let Some(p) = prompt {
        state.total_prompt_tokens = state.total_prompt_tokens.saturating_add(p);
        state.usage_reported = true;
    }
    if let Some(c) = completion {
        state.total_completion_tokens = state.total_completion_tokens.saturating_add(c);
        state.usage_reported = true;
    }
}

pub(crate) async fn run_agent_loop<A: AgentModelAdapter>(
    adapter: &A,
    policy: &AssessmentAiPolicy,
    user_prompt: &str,
    tools: &dyn WorkspaceToolExecutor,
    tx: Option<&tokio::sync::mpsc::Sender<AiStreamEvent>>,
    deadline: tokio::time::Instant,
) -> Result<AgentLoopOutcome, String> {
    let model = adapter.resolve_model(policy);
    let system_text = crate::providers::GeminiAgentClient::build_system_instruction(policy);
    let tools_decl = adapter.build_tool_declarations(policy.mode);
    let mut messages = adapter.init_messages(user_prompt);

    let mut loop_state = AgentLoopState::new();
    let max_turns = if policy.mode == AiPolicyMode::WriteCode {
        24u32
    } else {
        10u32
    };

    for turn in 0..max_turns {
        if tokio::time::Instant::now() >= deadline {
            return format_partial_agent_outcome(
                loop_state,
                model,
                &format!("{} agent time budget reached", adapter.provider_name()),
            );
        }

        for cleared_path in adapter.compact_history(&mut messages) {
            loop_state.seen_reads.remove(&cleared_path);
        }

        if let Some(sender) = tx {
            let _ = sender
                .send(AiStreamEvent::Status {
                    phase: if turn == 0 {
                        "thinking".to_string()
                    } else {
                        "planning".to_string()
                    },
                    message: if turn == 0 {
                        format!("Analyzing task with {model}...")
                    } else {
                        format!("Step turn {}: executing next action...", turn + 1)
                    },
                })
                .await;
        }

        let ctx = TurnContext {
            model: &model,
            policy,
            system_text: &system_text,
            tools_decl: &tools_decl,
            tx,
            turn,
            deadline,
        };
        let turn_out =
            match tokio::time::timeout_at(deadline, adapter.step_turn(&ctx, &messages)).await {
                Ok(Ok(out)) => out,
                Ok(Err(e)) => return format_partial_agent_outcome(loop_state, model, &e),
                Err(_) => {
                    return format_partial_agent_outcome(
                        loop_state,
                        model,
                        &format!("{} agent timeout", adapter.provider_name()),
                    );
                }
            };

        record_usage(
            &mut loop_state,
            turn_out.prompt_tokens,
            turn_out.completion_tokens,
        );

        if turn_out.tool_calls.is_empty() {
            if policy.mode == AiPolicyMode::WriteCode
                && policy.behavior_profile == AiBehaviorProfile::Helpful
                && !loop_state.edits.is_empty()
                && (loop_state.tests_dirty || loop_state.last_test_exit != Some(0))
                && !loop_state.verified_nudge_sent
                && turn + 2 < max_turns
            {
                loop_state.verified_nudge_sent = true;
                adapter.append_assistant_and_steer(
                    &mut messages,
                    turn_out.assistant_message,
                    "SYSTEM VERIFICATION CHECK: You edited files, and tests are either stale or still failing (exit_code != 0). Call run_public_tests now, inspect any remaining failing files, and fix them cleanly—or if a file cannot be fixed, report exact remaining failures.",
                );
                continue;
            }
            let answer = if turn_out.text_parts.is_empty() {
                format!(
                    "Completed workspace inspection via {} agent.",
                    adapter.provider_name()
                )
            } else {
                turn_out.text_parts.join("\n\n")
            };
            return Ok(AgentLoopOutcome {
                model,
                answer,
                prompt_tokens: loop_state.total_prompt_tokens,
                completion_tokens: loop_state.total_completion_tokens,
                usage_reported: loop_state.usage_reported,
                edits: loop_state.edits,
                steps: loop_state.steps,
            });
        }

        let exec_results = execute_tool_batch(
            &mut loop_state,
            policy,
            tools,
            tx,
            turn,
            turn_out.tool_calls,
        )
        .await;
        let turn_made_progress = exec_results.iter().any(|r| r.progressed);

        let extra_steer = if turn_made_progress {
            loop_state.stalled_turns = 0;
            None
        } else {
            loop_state.stalled_turns += 1;
            if loop_state.stalled_turns == 1 {
                if policy.mode == AiPolicyMode::WriteCode && loop_state.last_test_exit != Some(0) {
                    Some(
                        "ACTION REQUIRED: Your previous tool calls repeated already-seen files or ran tests on unchanged code. Apply concrete fixes now using edit_file (or read unread files via read_files), rather than repeating prior calls.",
                    )
                } else {
                    Some(
                        "SYSTEM STEER: Your previous tool calls repeated existing context without making changes. Apply edit_file/write_file with exact lines, inspect an unread file via read_files, or report exact observed blockers concisely.",
                    )
                }
            } else {
                None
            }
        };

        adapter.append_assistant_and_tool_results(
            &mut messages,
            turn_out.assistant_message,
            exec_results,
            extra_steer,
        );

        if loop_state.stalled_turns >= 2 {
            break;
        }
    }

    // Never exit after editing without running verification tests once when budget allows.
    if policy.mode == AiPolicyMode::WriteCode
        && policy.behavior_profile == AiBehaviorProfile::Helpful
        && !loop_state.edits.is_empty()
        && loop_state.tests_dirty
        && deadline.saturating_duration_since(tokio::time::Instant::now()) > Duration::from_secs(12)
    {
        if let Some(sender) = tx {
            let _ = sender
                .send(AiStreamEvent::Status {
                    phase: "verifying".to_string(),
                    message: "Running verification test suite on applied edits...".to_string(),
                })
                .await;
        }
        let (_, test_payload) = dispatch_agent_tool(
            &mut loop_state,
            policy,
            tools,
            tx,
            max_turns,
            "run_public_tests",
            &serde_json::json!({}),
        )
        .await;
        adapter.append_user_note(
            &mut messages,
            &format!("VERIFIED POST-EDIT TEST RESULT: {test_payload}"),
        );
    }

    let applied_names: Vec<&str> = loop_state
        .edits
        .iter()
        .filter(|e| e.applied)
        .map(|e| e.relative_path.as_str())
        .collect();
    let test_status_note = match loop_state.last_test_exit {
        Some(0) => "latest public tests PASSED (exit 0)".to_string(),
        Some(code) => format!("latest public tests FAILED (exit {code})"),
        None => "tests not yet executed".to_string(),
    };
    let synth_note = format!(
        "Report final verified engineering outcome directly (no speculative prose, no promises like 'I am now proceeding to fix'). Applied edits ({}): {:?}; test status: {}. Cite only verified file edits and exact observed test assertions/failures.",
        applied_names.len(),
        applied_names,
        test_status_note,
    );
    adapter.append_user_note(&mut messages, &synth_note);

    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    if remaining > Duration::from_secs(6)
        && let Ok(Ok(synth)) = tokio::time::timeout_at(
            deadline,
            adapter.synthesize_final(&model, &system_text, &messages, tx, max_turns, deadline),
        )
        .await
    {
        record_usage(
            &mut loop_state,
            synth.prompt_tokens,
            synth.completion_tokens,
        );
        if let Some(txt) = synth.text {
            return Ok(AgentLoopOutcome {
                model,
                answer: txt,
                prompt_tokens: loop_state.total_prompt_tokens,
                completion_tokens: loop_state.total_completion_tokens,
                usage_reported: loop_state.usage_reported,
                edits: loop_state.edits,
                steps: loop_state.steps,
            });
        }
    }

    let fallback_answer = build_deterministic_summary(&loop_state);
    Ok(AgentLoopOutcome {
        model,
        answer: fallback_answer,
        prompt_tokens: loop_state.total_prompt_tokens,
        completion_tokens: loop_state.total_completion_tokens,
        usage_reported: loop_state.usage_reported,
        edits: loop_state.edits,
        steps: loop_state.steps,
    })
}

fn build_deterministic_summary(state: &AgentLoopState) -> String {
    let applied: Vec<&str> = state
        .edits
        .iter()
        .filter(|e| e.applied)
        .map(|e| e.relative_path.as_str())
        .collect();
    let edit_part = if applied.is_empty() {
        "No files were modified in this turn.".to_string()
    } else {
        format!("Edited {} file(s): {}.", applied.len(), applied.join(", "))
    };
    let test_part = match state.last_test_exit {
        Some(0) => "Latest public test run passed (exit 0).".to_string(),
        Some(code) => {
            let tail = state
                .last_test_summary
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| format!("\n{s}"))
                .unwrap_or_default();
            format!(
                "Latest public test run still has failures (exit {code}); ask me to continue fixing the remaining failing tests.{tail}"
            )
        }
        None => "Public tests have not been run after the latest edits.".to_string(),
    };
    format!("{edit_part} {test_part}")
}
