use platform_security::normalize_workspace_relative_path;

use crate::{ProposedFileEdit, is_locked_ai_edit_path};

pub(crate) fn apply_surgical_patch(
    current: &str,
    target: &str,
    replacement: &str,
    relative_path: &str,
) -> Result<String, String> {
    let matches = current.match_indices(target).count();
    if matches == 1 {
        return Ok(current.replacen(target, replacement, 1));
    }
    if matches > 1 {
        return Err(format!(
            "target block matched {matches} occurrences in '{relative_path}'. Include 2-3 surrounding lines or pass start_line/end_line."
        ));
    }

    // Fallback: line-by-line trimmed match (tolerates minor indentation / CRLF differences).
    let norm_current = current.replace("\r\n", "\n");
    let norm_target = target.replace("\r\n", "\n");
    let cur_lines: Vec<&str> = norm_current.split('\n').collect();
    let tgt_lines: Vec<&str> = norm_target
        .trim_end_matches('\n')
        .split('\n')
        .map(str::trim)
        .collect();
    if !tgt_lines.is_empty() && cur_lines.len() >= tgt_lines.len() {
        let mut found_starts = Vec::new();
        for i in 0..=(cur_lines.len() - tgt_lines.len()) {
            let window_matches = cur_lines[i..(i + tgt_lines.len())]
                .iter()
                .zip(tgt_lines.iter())
                .all(|(c, t)| c.trim() == *t);
            if window_matches {
                found_starts.push(i);
            }
        }
        if found_starts.len() == 1 {
            let start = found_starts[0];
            let end = start + tgt_lines.len();
            let mut merged: Vec<String> = cur_lines[..start]
                .iter()
                .map(|s| (*s).to_string())
                .collect();
            let repl_norm = replacement.replace("\r\n", "\n");
            let repl_body = repl_norm.strip_suffix('\n').unwrap_or(&repl_norm);
            merged.push(repl_body.to_string());
            for s in &cur_lines[end..] {
                merged.push((*s).to_string());
            }
            return Ok(merged.join("\n"));
        }
        if found_starts.len() > 1 {
            return Err(format!(
                "normalized target matched {} blocks in '{relative_path}'. Include surrounding lines or pass start_line/end_line.",
                found_starts.len()
            ));
        }
    }

    Err(format!(
        "target block not found verbatim in '{relative_path}'. Pass start_line and end_line from read_file, or exact lines."
    ))
}

pub(crate) fn format_line_numbered_slice(
    content: &str,
    start_line: Option<usize>,
    end_line: Option<usize>,
) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len();
    if total == 0 {
        return "[empty file]".to_string();
    }
    let start = start_line.unwrap_or(1).max(1).min(total);
    let max_window = 220usize;
    let requested_end = end_line.unwrap_or(start + max_window - 1).min(total);
    let clamped_end = requested_end
        .max(start)
        .min(start + max_window - 1)
        .min(total);

    let mut out = format!("[lines {start}..{clamped_end} of {total}]\n");
    let byte_budget = 14 * 1024;
    for (offset, line) in lines[(start - 1)..clamped_end].iter().enumerate() {
        let ln = start + offset;
        let formatted = format!("L{ln}: {line}\n");
        if out.len() + formatted.len() > byte_budget {
            out.push_str(&format!(
                "...[truncated at byte limit; read next window starting at L{}]",
                ln
            ));
            break;
        }
        out.push_str(&formatted);
    }
    if clamped_end < total && !out.contains("truncated at byte limit") {
        out.push_str(&format!(
            "[more lines available: pass start_line={} end_line={}]",
            clamped_end + 1,
            (clamped_end + max_window).min(total)
        ));
    }
    out
}

pub(crate) fn compact_test_output(output: &str, max_chars: usize) -> String {
    let trimmed = output.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let lines: Vec<&str> = trimmed.lines().collect();
    let total = lines.len();
    let mut keep = vec![false; total];
    for (idx, line) in lines.iter().enumerate() {
        let lower = line.to_ascii_lowercase();
        let is_diag = lower.contains("not ok")
            || lower.contains("fail")
            || lower.contains("error")
            || lower.contains("assertion")
            || lower.contains("expected")
            || lower.contains("actual")
            || lower.contains("traceback")
            || lower.contains("exception")
            || lower.contains("# tests")
            || lower.contains("# pass")
            || lower.contains("# fail");
        if is_diag {
            let start = idx.saturating_sub(1);
            let end = (idx + 3).min(total);
            for slot in &mut keep[start..end] {
                *slot = true;
            }
        }
    }
    for slot in &mut keep[total.saturating_sub(10)..] {
        *slot = true;
    }

    let mut out = String::new();
    let mut skipped = 0usize;
    for (idx, line) in lines.iter().enumerate() {
        if !keep[idx] {
            skipped += 1;
            continue;
        }
        if skipped > 0 {
            out.push_str(&format!(
                "... [{skipped} passing/noise lines omitted] ...\n"
            ));
            skipped = 0;
        }
        let next = format!("{line}\n");
        if out.len() + next.len() > max_chars {
            out.push_str("...[output truncated]...");
            break;
        }
        out.push_str(&next);
    }
    if out.trim().is_empty() {
        let tail_start = trimmed.len().saturating_sub(max_chars);
        format!("...{}", &trimmed[tail_start..])
    } else {
        out
    }
}

/// Extracts compact top-level symbol declarations from large trimmed files so older context
/// retains structural anchors without keeping >16 KB raw file bodies.
pub(crate) fn extract_symbol_summary(content: &str, max_symbols: usize) -> Vec<String> {
    let prefixes = [
        "def ",
        "async def ",
        "class ",
        "fn ",
        "pub fn ",
        "async fn ",
        "pub async fn ",
        "function ",
        "async function ",
        "export function ",
        "export async function ",
        "export const ",
        "export class ",
        "export default ",
        "module.exports",
        "router.",
        "app.",
        "CREATE TABLE",
    ];
    let mut out = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if prefixes.iter().any(|p| trimmed.starts_with(p)) {
            let sig: String = trimmed.chars().take(90).collect();
            out.push(sig);
            if out.len() >= max_symbols {
                break;
            }
        }
    }
    out
}

pub(crate) fn compact_tool_response_payload(
    tool: &str,
    resp: &serde_json::Value,
) -> Option<(Vec<String>, serde_json::Value)> {
    if tool == "read_file"
        && let Some(content) = resp.get("content").and_then(|c| c.as_str())
        && content.len() > 16_000
    {
        let path = resp
            .get("path")
            .and_then(|p| p.as_str())
            .unwrap_or("file")
            .to_string();
        let symbols = extract_symbol_summary(content, 20);
        return Some((
            vec![path.trim_start_matches("./").to_string()],
            serde_json::json!({
                "path": path,
                "symbols": symbols,
                "note": "[large read trimmed from older history; symbols preserved above — call read_file on narrow line range if needed again]"
            }),
        ));
    }
    if tool == "read_files"
        && let Some(files) = resp.get("files").and_then(|f| f.as_array())
    {
        let total_chars: usize = files
            .iter()
            .filter_map(|f| f.get("content").and_then(|c| c.as_str()).map(str::len))
            .sum();
        if total_chars > 18_000 {
            let mut cleared = Vec::new();
            let mut compacted_items = Vec::with_capacity(files.len());
            for item in files {
                let path = item
                    .get("path")
                    .and_then(|p| p.as_str())
                    .unwrap_or("file")
                    .to_string();
                if let Some(content) = item.get("content").and_then(|c| c.as_str())
                    && content.len() > 4_000
                {
                    cleared.push(path.trim_start_matches("./").to_string());
                    compacted_items.push(serde_json::json!({
                        "path": path,
                        "symbols": extract_symbol_summary(content, 16),
                        "note": "[compacted from older batch read; call read_file on narrow line range if needed again]"
                    }));
                } else {
                    compacted_items.push(item.clone());
                }
            }
            if !cleared.is_empty() {
                return Some((
                    cleared,
                    serde_json::json!({
                        "files": compacted_items,
                        "note": "[large reads in older batch compacted to symbols]"
                    }),
                ));
            }
        }
    }
    if tool == "search_code"
        && let Some(matches) = resp.get("matches").and_then(|m| m.as_array())
        && matches.len() > 8
    {
        let head: Vec<serde_json::Value> = matches.iter().take(6).cloned().collect();
        return Some((
            Vec::new(),
            serde_json::json!({
                "matches_sample": head,
                "total_matches": matches.len(),
                "note": "[older search truncated]"
            }),
        ));
    }
    if (tool == "run_public_tests" || tool == "run_command")
        && let Some(output) = resp.get("output").and_then(|o| o.as_str())
        && output.len() > 900
    {
        let exit_code = resp.get("exit_code").and_then(|c| c.as_i64()).unwrap_or(1);
        return Some((
            Vec::new(),
            serde_json::json!({
                "exit_code": exit_code,
                "output_tail": compact_test_output(output, 500),
                "note": "[older test log compacted]"
            }),
        ));
    }
    None
}

pub(crate) fn compact_stale_tool_responses(contents: &mut [serde_json::Value]) -> Vec<String> {
    // Keep initial prompt + most recent 4 model/tool exchanges intact, and NEVER erase
    // normal-sized source reads (<= 16KB) so the agent never hits a read/compact deadlock.
    let mut cleared_paths = Vec::new();
    if contents.len() <= 9 {
        return cleared_paths;
    }
    let cutoff = contents.len().saturating_sub(8);
    for msg in &mut contents[1..cutoff] {
        let Some(parts) = msg.get_mut("parts").and_then(|p| p.as_array_mut()) else {
            continue;
        };
        for part in parts {
            let Some(fr) = part.get_mut("functionResponse") else {
                continue;
            };
            let tool = fr
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string();
            let Some(resp) = fr.get_mut("response") else {
                continue;
            };
            if let Some((cleared, replacement)) = compact_tool_response_payload(&tool, resp) {
                cleared_paths.extend(cleared);
                *resp = replacement;
            }
        }
    }
    cleared_paths
}

pub(crate) fn compact_stale_openai_tool_responses(
    messages: &mut [serde_json::Value],
) -> Vec<String> {
    let mut cleared_paths = Vec::new();
    if messages.len() <= 11 {
        return cleared_paths;
    }
    let cutoff = messages.len().saturating_sub(8);
    for msg in &mut messages[2..cutoff] {
        if msg.get("role").and_then(|r| r.as_str()) != Some("tool") {
            continue;
        }
        let tool = msg
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_string();
        let Some(raw) = msg.get("content").and_then(|c| c.as_str()) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw) else {
            continue;
        };
        if let Some((cleared, replacement)) = compact_tool_response_payload(&tool, &parsed) {
            cleared_paths.extend(cleared);
            msg["content"] = serde_json::json!(replacement.to_string());
        }
    }
    cleared_paths
}

pub(crate) fn extract_proposed_edits(raw_answer: &str) -> (String, Vec<ProposedFileEdit>) {
    const START_PREFIX: &str = "<EDIT_FILE path=\"";
    const END_TAG: &str = "</EDIT_FILE>";

    let mut clean_parts = Vec::new();
    let mut edits = Vec::new();
    let mut cursor = 0usize;

    while let Some(rel_start) = raw_answer[cursor..].find(START_PREFIX) {
        let abs_start = cursor + rel_start;
        clean_parts.push(raw_answer[cursor..abs_start].trim_end());

        let path_start = abs_start + START_PREFIX.len();
        let Some(quote_end) = raw_answer[path_start..].find("\">") else {
            break;
        };
        let abs_quote_end = path_start + quote_end;
        let raw_path = raw_answer[path_start..abs_quote_end].trim();
        let content_start = abs_quote_end + 2;

        let Some(rel_end) = raw_answer[content_start..].find(END_TAG) else {
            break;
        };
        let abs_end = content_start + rel_end;
        let updated_content = raw_answer[content_start..abs_end]
            .trim_start_matches('\n')
            .to_string();

        if let Ok(normalized) = normalize_workspace_relative_path(raw_path) {
            let rel_str = normalized.to_string_lossy().replace('\\', "/");
            if !is_locked_ai_edit_path(&rel_str) {
                edits.push(ProposedFileEdit {
                    relative_path: rel_str,
                    summary: "AI agent proposed update".to_string(),
                    updated_content,
                    previous_content: None,
                    applied: false,
                });
            }
        }

        cursor = abs_end + END_TAG.len();
    }

    if cursor < raw_answer.len() {
        clean_parts.push(raw_answer[cursor..].trim_start());
    }

    let cleaned = clean_parts
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let final_answer = if cleaned.is_empty() {
        raw_answer.to_string()
    } else {
        cleaned
    };

    (final_answer, edits)
}
