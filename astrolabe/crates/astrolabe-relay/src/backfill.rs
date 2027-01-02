//! Terminal -> Chat JSONL transcript backfill (CAM-2365).
//!
//! When a session is handed off to a terminal, the relay snapshots the byte length of the
//! harness's transcript JSONL file (`terminal_handoff_offset`). When the session is handed back
//! to Rich UI, this module reads the newly appended JSONL lines, normalizes them into
//! `RelayEvent`s, and emits them so the chat view catches up on turns run in the terminal.

use crate::adapters::{
    extract_claude_tool_result_output, extract_text_content, is_filtered_claude_user_frame,
    parse_todo_items,
};
use crate::claude_tasks::ClaudeTasks;
use crate::peer_auth::passwd_home_dir;
use crate::sessions::{TrackedSession, is_uuid};
use astrolabe_protocol::{HarnessKind, RelayEvent, TodoItem};
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// Maximum number of bytes read per backfill call (16 MiB from the tail if the delta is larger).
pub const MAX_BACKFILL_BYTES: u64 = 16 * 1024 * 1024;

/// Encodes a working directory the way Claude Code names directories under
/// `<claude_config_dir>/projects/`: every non-ASCII-alphanumeric character becomes `-`.
pub fn encode_claude_project_cwd(cwd: &Path) -> String {
    cwd.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Legacy Claude Code project directory encoding (replaced only `/` with `-`).
/// Returns `None` if the result is empty, `.`, `..`, or not a single normal path segment.
fn encode_claude_project_cwd_legacy(cwd: &Path) -> Option<String> {
    let encoded = cwd.to_string_lossy().replace('/', "-");
    if encoded.is_empty() || matches!(encoded.as_str(), "." | "..") || encoded.contains('\0') {
        return None;
    }
    let mut comps = Path::new(&encoded).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => Some(encoded),
        _ => None,
    }
}

/// Resolves the JSONL transcript file path for `session`.
///
/// - **Pi:** returns `session.session_file`.
/// - **Claude Code:** `<claude_config_dir_or_passwd_home/.claude>/projects/<encoded-cwd>/<uuid>.jsonl`.
///   Refuses any `harness_session_id` that does not pass [`is_uuid`] to prevent path traversal.
pub fn resolve_transcript_path(
    session: &TrackedSession,
    claude_config_dir: Option<&Path>,
) -> Option<PathBuf> {
    match session.harness {
        HarnessKind::Pi => session.session_file.clone(),
        HarnessKind::Codex | HarnessKind::Acp => None,
        HarnessKind::ClaudeCode => {
            let hid = session.harness_session_id.as_deref()?;
            if !is_uuid(hid) {
                return None;
            }
            let base = claude_config_dir
                .map(Path::to_path_buf)
                .or_else(|| passwd_home_dir().map(|h| h.join(".claude")))?;
            let projects = base.join("projects");
            let file_name = format!("{hid}.jsonl");
            let modern = projects
                .join(encode_claude_project_cwd(&session.cwd))
                .join(&file_name);
            if modern.exists() {
                return Some(modern);
            }
            if let Some(legacy_dir) = encode_claude_project_cwd_legacy(&session.cwd) {
                let legacy = projects.join(legacy_dir).join(&file_name);
                if legacy.exists() {
                    return Some(legacy);
                }
            }
            Some(modern)
        }
    }
}

/// Snapshots the current byte length of a transcript file, refusing symlinks and non-regular files.
pub fn snapshot_offset(path: &Path) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    Some(meta.len())
}

/// Reads and normalizes complete JSONL lines appended to `path` since `since_offset`.
///
/// Refuses symlinks (checked via `symlink_metadata` and opened with `O_NOFOLLOW`), requires a
/// regular file, falls back to offset `0` if the file was truncated/compacted
/// (`file_len < since_offset`), caps total bytes read at [`MAX_BACKFILL_BYTES`] from the tail,
/// and skips any trailing incomplete line without `\n`. `plan` is the session's plan before
/// these lines, which Claude's task tools go on from.
pub fn read_backfill_events(
    harness: HarnessKind,
    session_id: &str,
    path: &Path,
    since_offset: u64,
    plan: Vec<TodoItem>,
) -> Vec<RelayEvent> {
    read_backfill_events_with_cap(harness, session_id, path, since_offset, MAX_BACKFILL_BYTES, plan)
}

fn read_backfill_events_with_cap(
    harness: HarnessKind,
    session_id: &str,
    path: &Path,
    since_offset: u64,
    max_bytes: u64,
    plan: Vec<TodoItem>,
) -> Vec<RelayEvent> {
    let Ok(sym_meta) = fs::symlink_metadata(path) else {
        return Vec::new();
    };
    if sym_meta.file_type().is_symlink() || !sym_meta.file_type().is_file() {
        return Vec::new();
    }

    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };
    let Ok(meta) = file.metadata() else {
        return Vec::new();
    };
    if !meta.file_type().is_file() {
        return Vec::new();
    }

    let file_len = meta.len();
    if file_len == 0 || file_len == since_offset {
        return Vec::new();
    }

    // If the file shrank (compacted or rewritten), rescan from offset 0.
    let base_offset = if file_len < since_offset {
        0
    } else {
        since_offset
    };

    let (start_offset, skip_partial_first_line) = if file_len - base_offset > max_bytes {
        (file_len - max_bytes, true)
    } else {
        (base_offset, false)
    };

    if file.seek(SeekFrom::Start(start_offset)).is_err() {
        return Vec::new();
    }

    let to_read = file_len - start_offset;
    // Stream line-by-line via BufReader instead of allocating up to 16 MiB contiguously,
    // and pre-filter ignored record types with a zero-DOM borrowed header before parsing Value.
    use std::io::{BufRead as _, BufReader};
    let mut reader = BufReader::new(file.take(to_read));
    let mut line_buf = Vec::new();
    const MAX_RETAINED_LINE_CAP: usize = 64 * 1024;

    if skip_partial_first_line {
        let Ok(n) = reader.read_until(b'\n', &mut line_buf) else {
            return Vec::new();
        };
        if n == 0 || !line_buf.ends_with(b"\n") {
            return Vec::new();
        }
    }

    #[derive(serde::Deserialize)]
    struct BackfillPeek<'a> {
        #[serde(rename = "type", borrow)]
        typ: Option<std::borrow::Cow<'a, str>>,
        #[serde(borrow)]
        subtype: Option<std::borrow::Cow<'a, str>>,
    }

    let mut out = Vec::new();
    let mut tasks = ClaudeTasks::new(plan);
    loop {
        if line_buf.capacity() > MAX_RETAINED_LINE_CAP {
            line_buf = Vec::new();
        } else {
            line_buf.clear();
        }
        let Ok(n) = reader.read_until(b'\n', &mut line_buf) else {
            break;
        };
        if n == 0 {
            break;
        }
        // Only parse complete `\n`-terminated lines; ignore any trailing incomplete line.
        if !line_buf.ends_with(b"\n") {
            break;
        }
        let Ok(line) = std::str::from_utf8(&line_buf) else {
            continue;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(peek) = serde_json::from_str::<BackfillPeek<'_>>(trimmed) else {
            continue;
        };
        let relevant = match harness {
            HarnessKind::ClaudeCode => matches!(
                (peek.typ.as_deref(), peek.subtype.as_deref()),
                (Some("user" | "assistant"), _) | (Some("system"), Some("compact_boundary"))
            ),
            HarnessKind::Pi => matches!(peek.typ.as_deref(), Some("message" | "compaction")),
            HarnessKind::Codex | HarnessKind::Acp => false,
        };
        if !relevant {
            continue;
        }
        let Ok(frame) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        match harness {
            HarnessKind::ClaudeCode => {
                normalize_claude_transcript_line(session_id, &frame, &mut out);
                if let Some(items) = tasks.observe(&frame) {
                    out.push(RelayEvent::TodoUpdate { session_id: session_id.into(), items });
                }
            }
            HarnessKind::Pi => normalize_pi_transcript_line(session_id, &frame, &mut out),
            HarnessKind::Codex | HarnessKind::Acp => {}
        }
    }
    out
}

fn normalize_claude_transcript_line(session_id: &str, frame: &Value, out: &mut Vec<RelayEvent>) {
    let Some(typ) = frame.get("type").and_then(Value::as_str) else {
        return;
    };
    let parent_tool_use_id = frame
        .get("parent_tool_use_id")
        .or_else(|| frame.get("parentToolUseId"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);

    match typ {
        "user" => {
            // Always extract tool_result blocks regardless of synthetic/meta flags.
            if let Some(blocks) = frame.pointer("/message/content").and_then(Value::as_array) {
                for block in blocks {
                    if block.get("type").and_then(Value::as_str) == Some("tool_result")
                        && let Some(tool_use_id) =
                            block.get("tool_use_id").and_then(Value::as_str)
                    {
                        let is_error = block
                            .get("is_error")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let output = extract_claude_tool_result_output(block.get("content"));
                        out.push(RelayEvent::ToolResult {
                            session_id: session_id.into(),
                            tool_use_id: tool_use_id.to_string(),
                            is_error,
                            output,
                            parent_tool_use_id: parent_tool_use_id.clone(),
                        });
                    }
                }
            }
            if parent_tool_use_id.is_none() && !is_filtered_claude_user_frame(frame) {
                let text = extract_text_content(frame.pointer("/message/content"));
                if !text.is_empty() {
                    let message_id = frame
                        .get("uuid")
                        .or_else(|| frame.pointer("/message/id"))
                        .and_then(Value::as_str)
                        .unwrap_or("claude-user")
                        .to_string();
                    out.push(RelayEvent::UserMessage {
                        session_id: session_id.into(),
                        message_id,
                        text,
                        client_id: None,
                        queued: None,
                    });
                }
            }
        }
        "assistant" => {
            let message_id = frame
                .get("uuid")
                .or_else(|| frame.pointer("/message/id"))
                .and_then(Value::as_str)
                .unwrap_or("claude-backfill")
                .to_string();
            if let Some(blocks) = frame.pointer("/message/content").and_then(Value::as_array) {
                for (idx, block) in blocks.iter().enumerate() {
                    let Some(kind) = block.get("type").and_then(Value::as_str) else {
                        continue;
                    };
                    match kind {
                        "text" => {
                            if let Some(text) = block.get("text").and_then(Value::as_str)
                                && !text.is_empty()
                            {
                                out.push(RelayEvent::TurnDelta {
                                    session_id: session_id.into(),
                                    message_id: message_id.clone(),
                                    kind: "text".into(),
                                    delta: text.into(),
                                    block_index: Some(idx),
                                    parent_tool_use_id: parent_tool_use_id.clone(),
                                });
                            }
                        }
                        "thinking" => {
                            if let Some(thinking) = block
                                .get("thinking")
                                .or_else(|| block.get("text"))
                                .and_then(Value::as_str)
                                && !thinking.is_empty()
                            {
                                out.push(RelayEvent::TurnDelta {
                                    session_id: session_id.into(),
                                    message_id: message_id.clone(),
                                    kind: "thinking".into(),
                                    delta: thinking.into(),
                                    block_index: Some(idx),
                                    parent_tool_use_id: parent_tool_use_id.clone(),
                                });
                            }
                        }
                        "tool_use" => {
                            if let Some(tool_use_id) = block.get("id").and_then(Value::as_str) {
                                let name = block
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("tool")
                                    .to_string();
                                let input = block.get("input").cloned().unwrap_or(Value::Null);
                                let todo_items = (name == "TodoWrite"
                                    && parent_tool_use_id.is_none())
                                .then(|| parse_todo_items(&input));
                                out.push(RelayEvent::ToolCall {
                                    session_id: session_id.into(),
                                    tool_use_id: tool_use_id.to_string(),
                                    name,
                                    input,
                                    block_index: Some(idx),
                                    parent_tool_use_id: parent_tool_use_id.clone(),
                                });
                                if let Some(items) = todo_items {
                                    out.push(RelayEvent::TodoUpdate {
                                        session_id: session_id.into(),
                                        items,
                                    });
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        "system"
            if frame.get("subtype").and_then(Value::as_str) == Some("compact_boundary") =>
        {
            let message = frame
                .get("message")
                .or_else(|| frame.get("summary"))
                .or_else(|| frame.get("reason"))
                .and_then(Value::as_str)
                .unwrap_or("compact_boundary")
                .to_string();
            let detail = frame
                .get("detail")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(String::from);
            out.push(RelayEvent::SystemNotice {
                session_id: session_id.into(),
                subtype: "compact_boundary".into(),
                message,
                detail,
                hook: None,
            });
        }
        _ => {}
    }
}

fn normalize_pi_transcript_line(session_id: &str, frame: &Value, out: &mut Vec<RelayEvent>) {
    let Some(typ) = frame.get("type").and_then(Value::as_str) else {
        return;
    };
    match typ {
        "message" => {
            let Some(msg) = frame.get("message") else {
                return;
            };
            let Some(role) = msg.get("role").and_then(Value::as_str) else {
                return;
            };
            let message_id = frame
                .get("id")
                .or_else(|| msg.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("pi-backfill")
                .to_string();
            match role {
                "user" => {
                    let text = extract_text_content(msg.get("content"));
                    if !text.is_empty() {
                        out.push(RelayEvent::UserMessage {
                            session_id: session_id.into(),
                            message_id,
                            text,
                            client_id: None,
                            queued: None,
                        });
                    }
                }
                "assistant" => {
                    if let Some(blocks) = msg.get("content").and_then(Value::as_array) {
                        for (idx, block) in blocks.iter().enumerate() {
                            let Some(kind) = block.get("type").and_then(Value::as_str) else {
                                continue;
                            };
                            match kind {
                                "text" => {
                                    if let Some(text) = block.get("text").and_then(Value::as_str)
                                        && !text.is_empty()
                                    {
                                        out.push(RelayEvent::TurnDelta {
                                            session_id: session_id.into(),
                                            message_id: message_id.clone(),
                                            kind: "text".into(),
                                            delta: text.into(),
                                            block_index: Some(idx),
                                            parent_tool_use_id: None,
                                        });
                                    }
                                }
                                "thinking" => {
                                    if let Some(thinking) = block
                                        .get("thinking")
                                        .or_else(|| block.get("text"))
                                        .and_then(Value::as_str)
                                        && !thinking.is_empty()
                                    {
                                        out.push(RelayEvent::TurnDelta {
                                            session_id: session_id.into(),
                                            message_id: message_id.clone(),
                                            kind: "thinking".into(),
                                            delta: thinking.into(),
                                            block_index: Some(idx),
                                            parent_tool_use_id: None,
                                        });
                                    }
                                }
                                "toolCall" | "tool_use" => {
                                    if let Some(tool_use_id) =
                                        block.get("id").and_then(Value::as_str)
                                    {
                                        let name = block
                                            .get("name")
                                            .and_then(Value::as_str)
                                            .unwrap_or("tool")
                                            .to_string();
                                        let input = block
                                            .get("arguments")
                                            .or_else(|| block.get("input"))
                                            .or_else(|| block.get("args"))
                                            .cloned()
                                            .unwrap_or(Value::Null);
                                        out.push(RelayEvent::ToolCall {
                                            session_id: session_id.into(),
                                            tool_use_id: tool_use_id.to_string(),
                                            name,
                                            input,
                                            block_index: Some(idx),
                                            parent_tool_use_id: None,
                                        });
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                "toolResult" => {
                    if let Some(tool_use_id) = msg
                        .get("toolCallId")
                        .or_else(|| msg.get("tool_use_id"))
                        .and_then(Value::as_str)
                    {
                        let is_error = msg
                            .get("isError")
                            .or_else(|| msg.get("is_error"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let output = extract_claude_tool_result_output(msg.get("content"));
                        out.push(RelayEvent::ToolResult {
                            session_id: session_id.into(),
                            tool_use_id: tool_use_id.to_string(),
                            is_error,
                            output,
                            parent_tool_use_id: None,
                        });
                    }
                }
                _ => {}
            }
        }
        "compaction" => {
            let message = frame
                .get("reason")
                .or_else(|| frame.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("Conversation compacted")
                .to_string();
            let detail = frame
                .get("summary")
                .or_else(|| frame.get("detail"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(String::from);
            out.push(RelayEvent::SystemNotice {
                session_id: session_id.into(),
                subtype: "compact_boundary".into(),
                message,
                detail,
                hook: None,
            });
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_CASE: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = NEXT_CASE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "astrolabe-backfill-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_jsonl(path: &Path, lines: &[Value]) {
        let mut f = fs::File::create(path).unwrap();
        for v in lines {
            writeln!(f, "{}", serde_json::to_string(v).unwrap()).unwrap();
        }
    }

    #[test]
    fn resolves_claude_and_pi_transcript_paths_and_rejects_non_uuid() {
        let dir = temp_dir("resolve");
        let cfg = dir.join("claude-cfg");
        let uuid = "11111111-2222-3333-4444-555555555555";
        let cwd = PathBuf::from("/Users/op/Projects/github.com/foo/.claude");
        let encoded = encode_claude_project_cwd(&cwd);
        assert_eq!(encoded, "-Users-op-Projects-github-com-foo--claude");

        let mut cc = TrackedSession::new("cc-1", HarnessKind::ClaudeCode, cwd.clone());
        cc.harness_session_id = Some(uuid.into());
        let resolved = resolve_transcript_path(&cc, Some(&cfg)).unwrap();
        assert_eq!(
            resolved,
            cfg.join("projects")
                .join(&encoded)
                .join(format!("{uuid}.jsonl"))
        );

        // Path traversal / non-UUID harness_session_id MUST be refused.
        cc.harness_session_id = Some("../../../etc/passwd".into());
        assert_eq!(resolve_transcript_path(&cc, Some(&cfg)), None);

        // Pi returns session_file directly.
        let pi_path = dir.join("pi.jsonl");
        let mut pi = TrackedSession::new("pi-1", HarnessKind::Pi, cwd);
        pi.session_file = Some(pi_path.clone());
        assert_eq!(resolve_transcript_path(&pi, Some(&cfg)), Some(pi_path));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backfills_claude_jsonl_with_filters_subagents_todos_and_compaction() {
        let dir = temp_dir("claude");
        let path = dir.join("transcript.jsonl");
        write_jsonl(
            &path,
            &[
                // Filtered meta/synthetic user messages must NOT emit UserMessage.
                json!({
                    "type": "user",
                    "uuid": "u-meta",
                    "isMeta": true,
                    "message": { "content": "hidden meta" }
                }),
                json!({
                    "type": "user",
                    "uuid": "u-synth",
                    "isSynthetic": true,
                    "message": { "content": "hidden synthetic" }
                }),
                json!({
                    "type": "user",
                    "uuid": "u-peer",
                    "origin": { "kind": "peer" },
                    "message": { "content": "hidden peer" }
                }),
                // Real user prompt.
                json!({
                    "type": "user",
                    "uuid": "u-1",
                    "message": { "content": "Run the tests" }
                }),
                // Assistant with thinking, text, tool_use, and top-level TodoWrite.
                json!({
                    "type": "assistant",
                    "uuid": "a-1",
                    "message": {
                        "content": [
                            { "type": "thinking", "thinking": "Let me check tests" },
                            { "type": "text", "text": "Running cargo test now." },
                            { "type": "tool_use", "id": "tu_1", "name": "Bash", "input": { "command": "cargo test" } },
                            {
                                "type": "tool_use",
                                "id": "tu_todo",
                                "name": "TodoWrite",
                                "input": { "todos": [{ "id": "1", "content": "Run tests", "status": "in_progress" }] }
                            }
                        ]
                    }
                }),
                // Synthetic user frame carrying tool_result: suppresses UserMessage, emits ToolResult.
                json!({
                    "type": "user",
                    "isSynthetic": true,
                    "message": {
                        "content": [
                            { "type": "tool_result", "tool_use_id": "tu_1", "is_error": false, "content": "ok" },
                            { "type": "text", "text": "synthetic wrapper" }
                        ]
                    }
                }),
                // Subagent assistant & tool_result preserve parent_tool_use_id; subagent TodoWrite does NOT emit TodoUpdate.
                json!({
                    "type": "assistant",
                    "uuid": "a-sub",
                    "parent_tool_use_id": "task-7",
                    "message": {
                        "content": [
                            { "type": "text", "text": "subagent reply" },
                            {
                                "type": "tool_use",
                                "id": "tu_sub_todo",
                                "name": "TodoWrite",
                                "input": { "todos": [{ "id": "1", "content": "sub", "status": "pending" }] }
                            }
                        ]
                    }
                }),
                json!({
                    "type": "user",
                    "parent_tool_use_id": "task-7",
                    "message": {
                        "content": [
                            { "type": "tool_result", "tool_use_id": "tu_sub_todo", "is_error": true, "content": "boom" }
                        ]
                    }
                }),
                // Compact boundary.
                json!({
                    "type": "system",
                    "subtype": "compact_boundary",
                    "message": "Context compacted",
                    "detail": "summary text"
                }),
            ],
        );

        let evs = read_backfill_events(HarnessKind::ClaudeCode, "cc-1", &path, 0, Vec::new());
        assert_eq!(evs.len(), 11, "events: {evs:#?}");

        assert!(matches!(
            &evs[0],
            RelayEvent::UserMessage { message_id, text, .. }
            if message_id == "u-1" && text == "Run the tests"
        ));
        assert!(matches!(
            &evs[1],
            RelayEvent::TurnDelta { kind, delta, block_index: Some(0), parent_tool_use_id: None, .. }
            if kind == "thinking" && delta == "Let me check tests"
        ));
        assert!(matches!(
            &evs[2],
            RelayEvent::TurnDelta { kind, delta, block_index: Some(1), parent_tool_use_id: None, .. }
            if kind == "text" && delta == "Running cargo test now."
        ));
        assert!(matches!(
            &evs[3],
            RelayEvent::ToolCall { tool_use_id, name, parent_tool_use_id: None, .. }
            if tool_use_id == "tu_1" && name == "Bash"
        ));
        assert!(matches!(
            &evs[4],
            RelayEvent::ToolCall { tool_use_id, name, parent_tool_use_id: None, .. }
            if tool_use_id == "tu_todo" && name == "TodoWrite"
        ));
        assert!(matches!(
            &evs[5],
            RelayEvent::TodoUpdate { items, .. } if items.len() == 1 && items[0].content == "Run tests"
        ));
        assert!(matches!(
            &evs[6],
            RelayEvent::ToolResult { tool_use_id, is_error: false, output, parent_tool_use_id: None, .. }
            if tool_use_id == "tu_1" && output == "ok"
        ));
        assert!(matches!(
            &evs[7],
            RelayEvent::TurnDelta { kind, delta, parent_tool_use_id: Some(p), .. }
            if kind == "text" && delta == "subagent reply" && p == "task-7"
        ));
        assert!(matches!(
            &evs[8],
            RelayEvent::ToolCall { tool_use_id, name, parent_tool_use_id: Some(p), .. }
            if tool_use_id == "tu_sub_todo" && name == "TodoWrite" && p == "task-7"
        ));
        assert!(matches!(
            &evs[9],
            RelayEvent::ToolResult { tool_use_id, is_error: true, output, parent_tool_use_id: Some(p), .. }
            if tool_use_id == "tu_sub_todo" && output == "boom" && p == "task-7"
        ));
        assert!(matches!(
            &evs[10],
            RelayEvent::SystemNotice { subtype, message, detail: Some(d), .. }
            if subtype == "compact_boundary" && message == "Context compacted" && d == "summary text"
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backfills_pi_jsonl_messages_tools_and_compaction() {
        let dir = temp_dir("pi");
        let path = dir.join("pi.jsonl");
        write_jsonl(
            &path,
            &[
                json!({ "type": "session", "version": 3, "id": "s1", "cwd": "/tmp" }),
                json!({
                    "type": "message",
                    "id": "m-user",
                    "message": {
                        "role": "user",
                        "content": [{ "type": "text", "text": "Check git status" }]
                    }
                }),
                json!({
                    "type": "message",
                    "id": "m-asst",
                    "message": {
                        "role": "assistant",
                        "content": [
                            { "type": "thinking", "thinking": "Checking status" },
                            { "type": "text", "text": "Running git status." },
                            { "type": "toolCall", "id": "tc_1", "name": "bash", "arguments": { "command": "git status" } }
                        ]
                    }
                }),
                json!({
                    "type": "message",
                    "id": "m-tr",
                    "message": {
                        "role": "toolResult",
                        "toolCallId": "tc_1",
                        "toolName": "bash",
                        "isError": false,
                        "content": [{ "type": "text", "text": "nothing to commit" }]
                    }
                }),
                json!({
                    "type": "compaction",
                    "id": "c-1",
                    "summary": "Compacted older turns"
                }),
            ],
        );

        let evs = read_backfill_events(HarnessKind::Pi, "pi-1", &path, 0, Vec::new());
        assert_eq!(evs.len(), 6, "events: {evs:#?}");
        assert!(matches!(
            &evs[0],
            RelayEvent::UserMessage { message_id, text, .. }
            if message_id == "m-user" && text == "Check git status"
        ));
        assert!(matches!(
            &evs[1],
            RelayEvent::TurnDelta { kind, delta, block_index: Some(0), .. }
            if kind == "thinking" && delta == "Checking status"
        ));
        assert!(matches!(
            &evs[2],
            RelayEvent::TurnDelta { kind, delta, block_index: Some(1), .. }
            if kind == "text" && delta == "Running git status."
        ));
        assert!(matches!(
            &evs[3],
            RelayEvent::ToolCall { tool_use_id, name, input, .. }
            if tool_use_id == "tc_1" && name == "bash" && input == &json!({ "command": "git status" })
        ));
        assert!(matches!(
            &evs[4],
            RelayEvent::ToolResult { tool_use_id, is_error: false, output, .. }
            if tool_use_id == "tc_1" && output == "nothing to commit"
        ));
        assert!(matches!(
            &evs[5],
            RelayEvent::SystemNotice { subtype, detail: Some(d), .. }
            if subtype == "compact_boundary" && d == "Compacted older turns"
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn honors_offset_watermark_truncation_incomplete_line_cap_and_symlink_refusal() {
        let dir = temp_dir("watermark");
        let path = dir.join("pi.jsonl");
        write_jsonl(
            &path,
            &[
                json!({ "type": "session", "version": 3, "id": "s1" }),
                json!({
                    "type": "message",
                    "id": "m-old",
                    "message": { "role": "user", "content": "old turn" }
                }),
            ],
        );
        let offset = snapshot_offset(&path).unwrap();
        assert!(offset > 0);

        // Append a new complete turn + an incomplete trailing line (no newline).
        {
            let mut f = OpenOptions::new().append(true).open(&path).unwrap();
            writeln!(
                f,
                "{}",
                serde_json::to_string(&json!({
                    "type": "message",
                    "id": "m-new",
                    "message": { "role": "user", "content": "new turn from terminal" }
                }))
                .unwrap()
            )
            .unwrap();
            write!(
                f,
                "{{\"type\":\"message\",\"id\":\"m-partial\",\"message\":{{\"role\":\"user\",\"content\":\"incomplete"
            )
            .unwrap();
        }

        // Only the complete line after `offset` is returned; old turn and incomplete trailing line are skipped.
        let evs = read_backfill_events(HarnessKind::Pi, "pi-1", &path, offset, Vec::new());
        assert_eq!(evs.len(), 1, "events: {evs:#?}");
        assert!(matches!(
            &evs[0],
            RelayEvent::UserMessage { message_id, text, .. }
            if message_id == "m-new" && text == "new turn from terminal"
        ));

        // Truncation/compaction fallback: file_len < since_offset -> reads from 0.
        write_jsonl(
            &path,
            &[json!({
                "type": "message",
                "id": "m-after-compact",
                "message": { "role": "user", "content": "post-compact" }
            })],
        );
        let after_compact = read_backfill_events(HarnessKind::Pi, "pi-1", &path, offset + 500, Vec::new());
        assert_eq!(after_compact.len(), 1);
        assert!(matches!(
            &after_compact[0],
            RelayEvent::UserMessage { message_id, .. } if message_id == "m-after-compact"
        ));

        // Symlink MUST be refused by both snapshot_offset and read_backfill_events.
        let link = dir.join("link.jsonl");
        symlink(&path, &link).unwrap();
        assert_eq!(snapshot_offset(&link), None);
        assert!(read_backfill_events(HarnessKind::Pi, "pi-1", &link, 0, Vec::new()).is_empty());

        // Byte cap: when delta exceeds cap, reads from tail and skips partial first line cleanly.
        let line1 = serde_json::to_string(&json!({
            "type": "message",
            "id": "m-1",
            "message": { "role": "user", "content": "first message padding padding padding" }
        }))
        .unwrap();
        let line2 = serde_json::to_string(&json!({
            "type": "message",
            "id": "m-2",
            "message": { "role": "user", "content": "second message kept" }
        }))
        .unwrap();
        fs::write(&path, format!("{line1}\n{line2}\n")).unwrap();
        let cap = (line2.len() + 10) as u64;
        let capped = read_backfill_events_with_cap(HarnessKind::Pi, "pi-1", &path, 0, cap, Vec::new());
        assert_eq!(capped.len(), 1);
        assert!(matches!(
            &capped[0],
            RelayEvent::UserMessage { message_id, .. } if message_id == "m-2"
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    /// Lines as Claude Code 2.1.358 writes them: the result's structured part is `toolUseResult`.
    #[test]
    fn backfills_the_plan_from_claude_task_tools() {
        let dir = temp_dir("claude-tasks");
        let path = dir.join("transcript.jsonl");
        let call = |id: &str, name: &str, input: Value| {
            json!({ "type": "assistant", "message": { "content": [
                { "type": "tool_use", "id": id, "name": name, "input": input }] } })
        };
        let result = |id: &str, result: Value| {
            json!({ "type": "user", "toolUseResult": result, "message": { "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": id, "content": "ok" }] } })
        };
        write_jsonl(
            &path,
            &[
                call("t1", "TaskCreate", json!({ "subject": "Write tests", "activeForm": "Writing tests" })),
                result("t1", json!({ "task": { "id": "1", "subject": "Write tests" } })),
                call("t2", "TaskUpdate", json!({ "taskId": "1", "status": "completed" })),
                result("t2", json!({ "success": true, "taskId": "1", "updatedFields": ["status"],
                    "statusChange": { "from": "pending", "to": "completed" } })),
            ],
        );
        let plans: Vec<_> = read_backfill_events(HarnessKind::ClaudeCode, "cc-1", &path, 0, Vec::new())
            .into_iter()
            .filter_map(|e| match e {
                RelayEvent::TodoUpdate { items, .. } => Some(items),
                _ => None,
            })
            .collect();
        assert_eq!(plans.len(), 2, "{plans:?}");
        assert_eq!((plans[1][0].content.as_str(), plans[1][0].status.as_str()), ("Write tests", "completed"));
        assert_eq!(plans[1][0].active_form.as_deref(), Some("Writing tests"));

        // Read from past the create, the update still finds the step in the plan it is given.
        let create_len = fs::read_to_string(&path).unwrap().lines().take(2).map(|l| l.len() as u64 + 1).sum();
        let later = read_backfill_events(HarnessKind::ClaudeCode, "cc-1", &path, create_len, plans[0].clone());
        assert!(
            matches!(later.last(), Some(RelayEvent::TodoUpdate { items, .. }) if *items == plans[1]),
            "{later:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
