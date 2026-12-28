//! Codex App Server JSON-RPC client lane (`codex app-server --listen stdio://`).
//!
//! Safety invariants:
//! - Only `read-only` and `workspace-write` sandbox modes are accepted (`start_policy.rs`).
//! - `approvalPolicy` is ALWAYS `"on-request"`; `danger-full-access`, `never`, and unknown
//!   modes are refused.
//! - Approval requests (`item/commandExecution/requestApproval` and
//!   `item/fileChange/requestApproval`) enter `ApprovalQueue` with `cwd` (`shown` v3).
//!   Allow is strictly single-use `"accept"` (never `acceptForSession` or policy amendments);
//!   Deny, timeout, child exit, hang-up, or unknown option id fails closed with `"decline"`.
//! - Every other server request is refused at once ([`unhandled_request_reply`]), so it
//!   grants nothing and the turn does not wait on an answer that never comes.

use astrolabe_protocol::{
    ApprovalKind, ApprovalOption, ApprovalProvenance, ApprovalScope, HarnessKind, RelayEvent,
    SessionMode, SessionStatus, TodoItem,
};
use serde_json::{Value, json};
use std::path::Path;

/// Safe Codex App Server sandbox modes accepted by the relay.
pub const CODEX_SANDBOX_MODES: &[&str] = &["read-only", "workspace-write"];

/// Default Codex sandbox mode when none is specified.
pub const CODEX_DEFAULT_SANDBOX_MODE: &str = "read-only";

/// Approval policy passed on every Codex `thread/start` and `thread/resume`.
pub const CODEX_APPROVAL_POLICY: &str = "on-request";

/// Validates a Codex sandbox mode against [`CODEX_SANDBOX_MODES`].
pub fn check_sandbox_mode(mode: Option<&str>) -> Result<&'static str, String> {
    let Some(mode) = mode else {
        return Ok(CODEX_DEFAULT_SANDBOX_MODE);
    };
    CODEX_SANDBOX_MODES
        .iter()
        .copied()
        .find(|allowed| *allowed == mode)
        .ok_or_else(|| {
            format!(
                "Codex permission_mode {mode:?} is not allowed; allowed: {}",
                CODEX_SANDBOX_MODES.join(", ")
            )
        })
}

/// Builds argv for spawning Codex App Server over stdio.
pub fn codex_app_server_args() -> Vec<String> {
    vec!["app-server".into(), "--listen".into(), "stdio://".into()]
}

/// Builds the Codex App Server `initialize` JSON-RPC request.
pub fn initialize_request(id: u64) -> String {
    json!({
        "id": id,
        "method": "initialize",
        "params": {
            "clientInfo": {
                "name": "astrolabe-relay",
                "version": env!("CARGO_PKG_VERSION"),
            }
        }
    })
    .to_string()
}

/// Builds the Codex App Server `initialized` notification.
pub fn initialized_notification() -> String {
    json!({ "method": "initialized" }).to_string()
}

/// Builds `thread/start` enforcing `approvalPolicy: "on-request"` and a safe sandbox mode.
pub fn thread_start_request(
    id: u64,
    cwd: &Path,
    model: Option<&str>,
    sandbox_mode: Option<&str>,
) -> Result<String, String> {
    let sandbox = check_sandbox_mode(sandbox_mode)?;
    let mut params = json!({
        "cwd": cwd.to_string_lossy(),
        "sandbox": sandbox,
        "approvalPolicy": CODEX_APPROVAL_POLICY,
    });
    if let Some(m) = model {
        params["model"] = Value::String(m.to_string());
    }
    Ok(json!({ "id": id, "method": "thread/start", "params": params }).to_string())
}

/// Builds `thread/resume` enforcing `approvalPolicy: "on-request"` and a safe sandbox mode.
pub fn thread_resume_request(
    id: u64,
    thread_id: &str,
    cwd: &Path,
    model: Option<&str>,
    sandbox_mode: Option<&str>,
) -> Result<String, String> {
    let sandbox = check_sandbox_mode(sandbox_mode)?;
    let mut params = json!({
        "threadId": thread_id,
        "cwd": cwd.to_string_lossy(),
        "sandbox": sandbox,
        "approvalPolicy": CODEX_APPROVAL_POLICY,
    });
    if let Some(m) = model {
        params["model"] = Value::String(m.to_string());
    }
    Ok(json!({ "id": id, "method": "thread/resume", "params": params }).to_string())
}

/// Builds `turn/start` with one text input item.
pub fn turn_start_request(id: u64, thread_id: &str, text: &str) -> String {
    json!({
        "id": id,
        "method": "turn/start",
        "params": {
            "threadId": thread_id,
            "input": [{ "type": "text", "text": text }],
        }
    })
    .to_string()
}

/// Builds `turn/steer` for steering an active Codex turn.
pub fn turn_steer_request(id: u64, thread_id: &str, expected_turn_id: &str, text: &str) -> String {
    json!({
        "id": id,
        "method": "turn/steer",
        "params": {
            "threadId": thread_id,
            "expectedTurnId": expected_turn_id,
            "input": [{ "type": "text", "text": text }],
        }
    })
    .to_string()
}

/// Builds `turn/interrupt` for stopping an active Codex turn.
pub fn turn_interrupt_request(id: u64, thread_id: &str, turn_id: &str) -> String {
    json!({
        "id": id,
        "method": "turn/interrupt",
        "params": {
            "threadId": thread_id,
            "turnId": turn_id,
        }
    })
    .to_string()
}

/// Builds a single-use `"accept"` response for a Codex approval request.
pub fn approval_accept_response(rpc_id: &Value) -> Value {
    json!({
        "id": rpc_id,
        "result": { "decision": "accept" }
    })
}

/// Builds a fail-closed `"decline"` response for a Codex approval request.
pub fn approval_decline_response(rpc_id: &Value) -> Value {
    json!({
        "id": rpc_id,
        "result": { "decision": "decline" }
    })
}

/// True when `method` is a Codex App Server approval request supported by the relay.
pub fn is_approval_method(method: &str) -> bool {
    matches!(
        method,
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval"
    )
}

/// Extracts the JSON-RPC `id` from a Codex approval request.
pub fn approval_rpc_id(frame: &Value) -> Option<Value> {
    let method = frame.get("method").and_then(Value::as_str)?;
    if !is_approval_method(method) {
        return None;
    }
    frame.get("id").filter(|v| !v.is_null()).cloned()
}

/// The refusal for a server request (`id` + `method`) the relay does not queue for the
/// operator: the method's own decline where Codex App Server 0.174.0 defines one, otherwise
/// JSON-RPC `-32601`. `None` for responses, notifications, and queued approval requests.
pub fn unhandled_request_reply(frame: &Value) -> Option<Value> {
    let method = frame.get("method").and_then(Value::as_str)?;
    let id = frame.get("id").filter(|v| !v.is_null())?;
    let result = match method {
        // Queued for the operator, unless its id is one the queue cannot key.
        _ if is_approval_method(method) => {
            return rpc_id_key(id)
                .is_none()
                .then(|| approval_decline_response(id));
        }
        // No decline variant: an empty profile grants none of what was asked.
        "item/permissions/requestApproval" => json!({ "permissions": {}, "scope": "turn" }),
        "mcpServer/elicitation/request" => json!({ "action": "decline" }),
        "applyPatchApproval" | "execCommandApproval" => json!({
            "decision": { "denied": { "rejection": "Not supported by Astrolabe" } }
        }),
        _ => {
            return Some(json!({
                "id": id,
                "error": { "code": -32601, "message": "Method not supported by Astrolabe" }
            }));
        }
    };
    Some(json!({ "id": id, "result": result }))
}

/// String key for a Codex JSON-RPC request `id`.
pub fn rpc_id_key(id_val: &Value) -> Option<String> {
    match id_val {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Extracts a Codex `threadId` from lifecycle frames (`thread/start` / `thread/resume`
/// results, or `thread/started` notifications) rather than streaming `item/*` deltas.
pub fn extract_thread_id(frame: &Value) -> Option<String> {
    let candidate = frame
        .pointer("/result/thread/id")
        .or_else(|| frame.pointer("/result/threadId"))
        .or_else(|| {
            (frame.get("method").and_then(Value::as_str) == Some("thread/started"))
                .then(|| {
                    frame
                        .pointer("/params/thread/id")
                        .or_else(|| frame.pointer("/params/threadId"))
                })
                .flatten()
        });
    candidate
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// Extracts an active Codex `turnId` from `turn/started` or `turn/start` response.
pub fn extract_turn_id(frame: &Value) -> Option<String> {
    frame
        .pointer("/result/turn/id")
        .or_else(|| frame.pointer("/params/turn/id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn non_empty_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn command_execution_detail(params: &Value) -> String {
    if let Some(cmd) = params.get("command") {
        if let Some(s) = cmd.as_str() {
            if !s.is_empty() {
                return s.to_string();
            }
        } else if let Some(arr) = cmd.as_array() {
            let parts: Vec<&str> = arr
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .collect();
            if !parts.is_empty() {
                return parts.join(" ");
            }
            let raw = cmd.to_string();
            if !raw.is_empty() && raw != "[]" {
                return raw;
            }
        } else if !cmd.is_null() {
            let raw = cmd.to_string();
            if !raw.is_empty() {
                return raw;
            }
        }
    }
    non_empty_str(params.get("reason"))
        .or_else(|| non_empty_str(params.get("cwd")))
        .unwrap_or_else(|| params.to_string())
}

fn file_change_detail(params: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(reason) = non_empty_str(params.get("reason")) {
        parts.push(reason);
    }
    if let Some(grant_root) = non_empty_str(params.get("grantRoot")) {
        parts.push(format!("grantRoot: {grant_root}"));
    }
    if let Some(changes) = params.get("changes") {
        let mut paths = Vec::new();
        if let Some(arr) = changes.as_array() {
            for entry in arr {
                if let Some(p) = non_empty_str(entry.get("path"))
                    .or_else(|| non_empty_str(entry.get("filePath")))
                {
                    paths.push(p);
                }
            }
        } else if let Some(obj) = changes.as_object() {
            for (k, v) in obj {
                if let Some(p) = non_empty_str(v.get("path"))
                    .or_else(|| non_empty_str(v.get("filePath")))
                {
                    paths.push(p);
                } else if !k.is_empty() {
                    paths.push(k.clone());
                }
            }
        }
        if !paths.is_empty() {
            parts.push(paths.join(", "));
        }
    }
    if parts.is_empty() {
        params.to_string()
    } else {
        parts.join(" — ")
    }
}

/// Normalizes a Codex App Server JSON-RPC frame into zero or more [`RelayEvent`]s.
pub fn normalize_codex_frame(
    session_id: &str,
    space_id: &str,
    thread_child: bool,
    frame: &Value,
) -> Vec<RelayEvent> {
    let mut out = Vec::new();
    let Some(method) = frame.get("method").and_then(Value::as_str) else {
        if let Some(err) = frame.get("error") {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Codex error");
            out.push(RelayEvent::TurnDelta {
                session_id: session_id.into(),
                message_id: "codex-error".into(),
                kind: "error".into(),
                delta: format!("[error] {msg}"),
                block_index: None,
                parent_tool_use_id: None,
            });
            out.push(RelayEvent::TurnEnd {
                session_id: session_id.into(),
                duration_ms: None,
                cost_usd: None,
                is_error: true,
            });
            out.push(RelayEvent::SessionState {
                session_id: session_id.into(),
                harness: HarnessKind::Codex,
                mode: SessionMode::Ui,
                status: SessionStatus::Idle,
                model: None,
                cwd: String::new(),
                worktree: None,
                thread_child,
            });
        }
        return out;
    };
    let params = frame.get("params").unwrap_or(&Value::Null);
    match method {
        "turn/started" => {
            out.push(RelayEvent::SessionState {
                session_id: session_id.into(),
                harness: HarnessKind::Codex,
                mode: SessionMode::Ui,
                status: SessionStatus::Working,
                model: None,
                cwd: String::new(),
                worktree: None,
                thread_child,
            });
        }
        "turn/completed" => {
            let status = params
                .pointer("/turn/status")
                .and_then(Value::as_str)
                .unwrap_or("completed");
            let is_error = matches!(status, "failed" | "interrupted");
            out.push(RelayEvent::TurnEnd {
                session_id: session_id.into(),
                duration_ms: None,
                cost_usd: None,
                is_error,
            });
            out.push(RelayEvent::SessionState {
                session_id: session_id.into(),
                harness: HarnessKind::Codex,
                mode: SessionMode::Ui,
                status: SessionStatus::Idle,
                model: None,
                cwd: String::new(),
                worktree: None,
                thread_child,
            });
        }
        "item/agentMessage/delta" => {
            if let Some(delta) = params.get("delta").and_then(Value::as_str)
                && !delta.is_empty()
            {
                let message_id = params
                    .get("itemId")
                    .and_then(Value::as_str)
                    .unwrap_or("codex-stream")
                    .to_string();
                out.push(RelayEvent::TurnDelta {
                    session_id: session_id.into(),
                    message_id,
                    kind: "text".into(),
                    delta: delta.into(),
                    block_index: None,
                    parent_tool_use_id: None,
                });
            }
        }
        "item/reasoning/textDelta" | "item/reasoning/summaryTextDelta" => {
            if let Some(delta) = params.get("delta").and_then(Value::as_str)
                && !delta.is_empty()
            {
                let message_id = params
                    .get("itemId")
                    .and_then(Value::as_str)
                    .unwrap_or("codex-thinking")
                    .to_string();
                out.push(RelayEvent::TurnDelta {
                    session_id: session_id.into(),
                    message_id,
                    kind: "thinking".into(),
                    delta: delta.into(),
                    block_index: None,
                    parent_tool_use_id: None,
                });
            }
        }
        "item/started" => {
            if let Some(item) = params.get("item")
                && let Some(item_id) = item.get("id").and_then(Value::as_str)
            {
                let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
                if matches!(item_type, "commandExecution" | "fileChange" | "mcpToolCall") {
                    let name = match item_type {
                        "commandExecution" => "Bash".to_string(),
                        "fileChange" => "Edit".to_string(),
                        _ => item
                            .get("tool")
                            .or_else(|| item.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or("mcp")
                            .to_string(),
                    };
                    out.push(RelayEvent::ToolCall {
                        session_id: session_id.into(),
                        tool_use_id: item_id.to_string(),
                        name,
                        input: item.clone(),
                        block_index: None,
                        parent_tool_use_id: None,
                    });
                }
            }
        }
        "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => {
            if let (Some(item_id), Some(delta)) = (
                params.get("itemId").and_then(Value::as_str),
                params.get("delta").and_then(Value::as_str),
            ) && !delta.is_empty()
            {
                out.push(RelayEvent::ToolProgress {
                    session_id: session_id.into(),
                    tool_use_id: item_id.to_string(),
                    output: delta.to_string(),
                    elapsed_ms: None,
                    parent_tool_use_id: None,
                });
            }
        }
        "item/completed" => {
            if let Some(item) = params.get("item")
                && let Some(item_id) = item.get("id").and_then(Value::as_str)
            {
                let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
                if matches!(item_type, "commandExecution" | "fileChange" | "mcpToolCall") {
                    let status = item.get("status").and_then(Value::as_str).unwrap_or("");
                    let is_error = matches!(status, "failed" | "declined");
                    let output = item
                        .get("aggregatedOutput")
                        .or_else(|| item.get("output"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    out.push(RelayEvent::ToolResult {
                        session_id: session_id.into(),
                        tool_use_id: item_id.to_string(),
                        is_error,
                        output,
                        parent_tool_use_id: None,
                    });
                }
            }
        }
        "turn/diff/updated" => {
            if let Some(diff) = params.get("diff").and_then(Value::as_str)
                && !diff.is_empty()
            {
                out.push(RelayEvent::SystemNotice {
                    session_id: session_id.into(),
                    subtype: "turn_diff".into(),
                    message: "Aggregated diff updated".into(),
                    detail: Some(diff.to_string()),
                    hook: None,
                });
            }
        }
        "turn/plan/updated" => {
            let items = params
                .get("plan")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|step| {
                            let content = step
                                .get("step")
                                .or_else(|| step.get("content"))?
                                .as_str()?
                                .to_string();
                            let status = step
                                .get("status")
                                .and_then(Value::as_str)
                                .unwrap_or("pending")
                                .to_string();
                            Some(TodoItem {
                                id: None,
                                content,
                                status,
                                active_form: None,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.push(RelayEvent::TodoUpdate {
                session_id: session_id.into(),
                items,
            });
        }
        "thread/tokenUsage/updated" => {
            let usage = params.pointer("/tokenUsage/total").unwrap_or(&Value::Null);
            let input_tokens = usage
                .get("inputTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let output_tokens = usage
                .get("outputTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let cache_read_tokens = usage
                .get("cachedInputTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            out.push(RelayEvent::UsageUpdate {
                session_id: session_id.into(),
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_creation_tokens: 0,
                cost_usd: None,
                context_pct: None,
                model: None,
            });
        }
        "item/commandExecution/requestApproval" => {
            let Some(id) = frame.get("id").and_then(rpc_id_key) else {
                return out;
            };
            let detail = command_execution_detail(params);
            out.push(RelayEvent::ApprovalRequest {
                id,
                session_id: session_id.into(),
                harness: HarnessKind::Codex,
                kind: ApprovalKind::Tool,
                title: "Allow command?".into(),
                detail,
                options: vec![
                    ApprovalOption {
                        allow: false,
                        id: "allow".into(),
                        label: "Allow once".into(),
                        scope: Some(ApprovalScope::Once),
                    },
                    ApprovalOption {
                        allow: false,
                        id: "deny".into(),
                        label: "Deny".into(),
                        scope: None,
                    },
                ],
                awake_ttl_ms: if thread_child { 900_000 } else { 3_600_000 },
                provenance: ApprovalProvenance {
                    space_id: space_id.into(),
                    thread_child,
                    server_name: None,
                    tool_name: Some("commandExecution".into()),
                    punycode_warning: None,
                },
            });
        }
        "item/fileChange/requestApproval" => {
            let Some(id) = frame.get("id").and_then(rpc_id_key) else {
                return out;
            };
            let detail = file_change_detail(params);
            out.push(RelayEvent::ApprovalRequest {
                id,
                session_id: session_id.into(),
                harness: HarnessKind::Codex,
                kind: ApprovalKind::Tool,
                title: "Allow file change?".into(),
                detail,
                options: vec![
                    ApprovalOption {
                        allow: false,
                        id: "allow".into(),
                        label: "Allow once".into(),
                        scope: Some(ApprovalScope::Once),
                    },
                    ApprovalOption {
                        allow: false,
                        id: "deny".into(),
                        label: "Deny".into(),
                        scope: None,
                    },
                ],
                awake_ttl_ms: if thread_child { 900_000 } else { 3_600_000 },
                provenance: ApprovalProvenance {
                    space_id: space_id.into(),
                    thread_child,
                    server_name: None,
                    tool_name: Some("fileChange".into()),
                    punycode_warning: None,
                },
            });
        }
        "error" => {
            let msg = params
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Codex error");
            out.push(RelayEvent::TurnDelta {
                session_id: session_id.into(),
                message_id: "codex-error".into(),
                kind: "error".into(),
                delta: format!("[error] {msg}"),
                block_index: None,
                parent_tool_use_id: None,
            });
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::process::Command;

    #[test]
    fn enforces_safe_codex_modes_only() {
        assert_eq!(check_sandbox_mode(None), Ok("read-only"));
        assert_eq!(check_sandbox_mode(Some("read-only")), Ok("read-only"));
        assert_eq!(check_sandbox_mode(Some("workspace-write")), Ok("workspace-write"));
        for bad in ["danger-full-access", "never", "bypassPermissions", "acceptEdits", ""] {
            assert!(check_sandbox_mode(Some(bad)).is_err(), "{bad:?} must be refused");
        }
        let req: Value = serde_json::from_str(
            &thread_start_request(2, Path::new("/w"), Some("gpt-5"), Some("workspace-write")).unwrap(),
        )
        .unwrap();
        assert_eq!(req["params"]["sandbox"], "workspace-write");
        assert_eq!(req["params"]["approvalPolicy"], "on-request");
        assert!(thread_start_request(2, Path::new("/w"), None, Some("danger-full-access")).is_err());
        assert!(thread_resume_request(3, "th-1", Path::new("/w"), None, Some("never")).is_err());
    }

    #[test]
    fn normalizes_streaming_deltas_diffs_and_approvals() {
        let delta = json!({
            "method": "item/agentMessage/delta",
            "params": { "itemId": "i1", "threadId": "t1", "turnId": "u1", "delta": "hello" }
        });
        assert_eq!(extract_thread_id(&delta), None);
        assert_eq!(
            extract_thread_id(&json!({ "id": 2, "result": { "thread": { "id": "t1" } } })),
            Some("t1".into())
        );
        assert_eq!(
            extract_thread_id(&json!({ "id": 2, "result": { "threadId": "t2" } })),
            Some("t2".into())
        );
        assert_eq!(
            extract_thread_id(&json!({ "method": "thread/started", "params": { "thread": { "id": "t3" } } })),
            Some("t3".into())
        );
        assert!(matches!(
            normalize_codex_frame("cx-1", "w", false, &delta).as_slice(),
            [RelayEvent::TurnDelta { kind, delta, .. }] if kind == "text" && delta == "hello"
        ));

        let diff = json!({
            "method": "turn/diff/updated",
            "params": { "threadId": "t1", "turnId": "u1", "diff": "--- a\n+++ b\n" }
        });
        assert!(matches!(
            normalize_codex_frame("cx-1", "w", false, &diff).as_slice(),
            [RelayEvent::SystemNotice { subtype, detail: Some(d), .. }] if subtype == "turn_diff" && d.contains("+++ b")
        ));

        let cmd_apr = json!({
            "id": 11,
            "method": "item/commandExecution/requestApproval",
            "params": { "itemId": "i2", "threadId": "t1", "turnId": "u1", "startedAtMs": 1, "command": "rm -rf build" }
        });
        assert_eq!(approval_rpc_id(&cmd_apr), Some(json!(11)));
        assert!(matches!(
            normalize_codex_frame("cx-1", "w", false, &cmd_apr).as_slice(),
            [RelayEvent::ApprovalRequest { id, harness: HarnessKind::Codex, title, detail, .. }]
                if id == "11" && title == "Allow command?" && detail == "rm -rf build"
        ));

        let file_apr = json!({
            "id": 12,
            "method": "item/fileChange/requestApproval",
            "params": { "itemId": "i3", "threadId": "t1", "turnId": "u1", "startedAtMs": 1, "reason": "update README" }
        });
        assert!(matches!(
            normalize_codex_frame("cx-1", "w", false, &file_apr).as_slice(),
            [RelayEvent::ApprovalRequest { id, harness: HarnessKind::Codex, title, detail, .. }]
                if id == "12" && title == "Allow file change?" && detail == "update README"
        ));

        assert_eq!(
            approval_accept_response(&json!(11)),
            json!({ "id": 11, "result": { "decision": "accept" } })
        );
        assert_eq!(
            approval_decline_response(&json!(11)),
            json!({ "id": 11, "result": { "decision": "decline" } })
        );

        let err_resp = json!({
            "id": 9,
            "error": { "code": -32000, "message": "boom" }
        });
        let err_evs = normalize_codex_frame("cx-1", "w", false, &err_resp);
        assert!(matches!(
            err_evs.as_slice(),
            [
                RelayEvent::TurnDelta { kind, delta, .. },
                RelayEvent::TurnEnd { is_error: true, .. },
                RelayEvent::SessionState { harness: HarnessKind::Codex, status: SessionStatus::Idle, .. },
            ] if kind == "error" && delta.contains("boom")
        ));
    }

    #[test]
    fn unhandled_server_requests_are_refused_and_grant_nothing() {
        let reply = |id: Value, method: &str| {
            unhandled_request_reply(&json!({ "id": id, "method": method, "params": {} }))
        };
        assert_eq!(
            reply(json!(1), "item/permissions/requestApproval"),
            Some(json!({ "id": 1, "result": { "permissions": {}, "scope": "turn" } }))
        );
        assert_eq!(
            reply(json!("e1"), "mcpServer/elicitation/request"),
            Some(json!({ "id": "e1", "result": { "action": "decline" } }))
        );
        for legacy in ["applyPatchApproval", "execCommandApproval"] {
            let r = reply(json!(2), legacy).unwrap();
            assert!(r["result"]["decision"]["denied"]["rejection"].is_string(), "{legacy}: {r}");
        }
        for other in [
            "item/tool/requestUserInput",
            "item/tool/call",
            "account/chatgptAuthTokens/refresh",
            "attestation/generate",
            "some/future/method",
        ] {
            let r = reply(json!(3), other).unwrap();
            assert_eq!(r["id"], 3, "{other}");
            assert_eq!(r["error"]["code"], -32601, "{other}");
            assert!(r.get("result").is_none(), "{other}");
        }

        // Queued approvals are the operator's to answer; an id the queue cannot key is declined.
        for queued in ["item/commandExecution/requestApproval", "item/fileChange/requestApproval"] {
            assert_eq!(reply(json!(4), queued), None);
            assert_eq!(reply(json!(""), queued), Some(approval_decline_response(&json!(""))));
        }
        // Notifications and responses get no answer.
        assert_eq!(unhandled_request_reply(&json!({ "method": "turn/started" })), None);
        assert_eq!(reply(Value::Null, "turn/started"), None);
        assert_eq!(unhandled_request_reply(&json!({ "id": 5, "result": {} })), None);
    }

    #[test]
    fn approval_details_are_never_empty_for_command_and_file_change() {
        let argv_cmd = json!({
            "id": 21,
            "method": "item/commandExecution/requestApproval",
            "params": { "command": ["git", "status", "--short"] }
        });
        assert!(matches!(
            normalize_codex_frame("cx-1", "w", false, &argv_cmd).as_slice(),
            [RelayEvent::ApprovalRequest { detail, .. }] if detail == "git status --short"
        ));

        let missing_cmd = json!({
            "id": 22,
            "method": "item/commandExecution/requestApproval",
            "params": { "cwd": "/w/repo" }
        });
        assert!(matches!(
            normalize_codex_frame("cx-1", "w", false, &missing_cmd).as_slice(),
            [RelayEvent::ApprovalRequest { detail, .. }] if detail == "/w/repo"
        ));

        let empty_cmd_params = json!({
            "id": 23,
            "method": "item/commandExecution/requestApproval",
            "params": { "itemId": "i9" }
        });
        assert!(matches!(
            normalize_codex_frame("cx-1", "w", false, &empty_cmd_params).as_slice(),
            [RelayEvent::ApprovalRequest { detail, .. }] if !detail.is_empty() && detail.contains("i9")
        ));

        let file_arr = json!({
            "id": 24,
            "method": "item/fileChange/requestApproval",
            "params": { "changes": [{ "path": "src/a.rs" }, { "filePath": "src/b.rs" }] }
        });
        assert!(matches!(
            normalize_codex_frame("cx-1", "w", false, &file_arr).as_slice(),
            [RelayEvent::ApprovalRequest { detail, .. }] if detail == "src/a.rs, src/b.rs"
        ));

        let file_obj = json!({
            "id": 25,
            "method": "item/fileChange/requestApproval",
            "params": { "changes": { "README.md": { "kind": "update" } } }
        });
        assert!(matches!(
            normalize_codex_frame("cx-1", "w", false, &file_obj).as_slice(),
            [RelayEvent::ApprovalRequest { detail, .. }] if detail == "README.md"
        ));

        let file_empty = json!({
            "id": 26,
            "method": "item/fileChange/requestApproval",
            "params": { "itemId": "f1" }
        });
        assert!(matches!(
            normalize_codex_frame("cx-1", "w", false, &file_empty).as_slice(),
            [RelayEvent::ApprovalRequest { detail, .. }] if !detail.is_empty() && detail.contains("f1")
        ));
    }

    #[tokio::test]
    async fn mock_codex_app_server_round_trips_handshake_steer_interrupt_and_approval() {
        let script = r#"
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    m = msg.get("method")
    if m == "initialize":
        print(json.dumps({"id":mid,"result":{"userAgent":"mock"}}), flush=True)
    elif m == "initialized":
        continue
    elif m == "thread/start":
        assert msg["params"]["approvalPolicy"] == "on-request"
        assert msg["params"]["sandbox"] in ("read-only", "workspace-write")
        print(json.dumps({"id":mid,"result":{"thread":{"id":"th-1"}}}), flush=True)
    elif m == "turn/start":
        print(json.dumps({"method":"turn/started","params":{"threadId":"th-1","turn":{"id":"turn-1"}}}), flush=True)
        print(json.dumps({"method":"item/agentMessage/delta","params":{"threadId":"th-1","turnId":"turn-1","itemId":"m1","delta":"working"}}), flush=True)
        print(json.dumps({"method":"turn/diff/updated","params":{"threadId":"th-1","turnId":"turn-1","diff":"@@ -1 +1 @@\n-a\n+b\n"}}), flush=True)
        print(json.dumps({"id":21,"method":"item/commandExecution/requestApproval","params":{"threadId":"th-1","turnId":"turn-1","itemId":"c1","startedAtMs":1,"command":"echo hi"}}), flush=True)
        ans = json.loads(sys.stdin.readline())
        assert ans["result"]["decision"] == "decline", ans
        print(json.dumps({"method":"turn/completed","params":{"threadId":"th-1","turn":{"id":"turn-1","status":"completed"}}}), flush=True)
        print(json.dumps({"id":mid,"result":{"turn":{"id":"turn-1"}}}), flush=True)
    elif m == "turn/steer":
        print(json.dumps({"id":mid,"result":{"turnId":msg["params"]["expectedTurnId"]}}), flush=True)
    elif m == "turn/interrupt":
        print(json.dumps({"id":mid,"result":{}}), flush=True)
"#;
        let mut child = Command::new("python3")
            .args(["-u", "-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn mock codex app-server");
        let mut stdin = child.stdin.take().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap()).lines();

        stdin.write_all(format!("{}\n", initialize_request(1)).as_bytes()).await.unwrap();
        let _: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        stdin.write_all(format!("{}\n", initialized_notification()).as_bytes()).await.unwrap();

        stdin
            .write_all(format!("{}\n", thread_start_request(2, Path::new("."), None, Some("read-only")).unwrap()).as_bytes())
            .await
            .unwrap();
        let th: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        let tid = extract_thread_id(&th).unwrap();
        assert_eq!(tid, "th-1");

        stdin.write_all(format!("{}\n", turn_start_request(3, &tid, "go")).as_bytes()).await.unwrap();
        let started: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        let turn_id = extract_turn_id(&started).unwrap();
        assert_eq!(turn_id, "turn-1");

        let delta: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        assert!(normalize_codex_frame("cx-1", "w", false, &delta)
            .iter()
            .any(|e| matches!(e, RelayEvent::TurnDelta { kind, delta, .. } if kind == "text" && delta == "working")));

        let diff: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        assert!(normalize_codex_frame("cx-1", "w", false, &diff)
            .iter()
            .any(|e| matches!(e, RelayEvent::SystemNotice { subtype, .. } if subtype == "turn_diff")));

        let apr: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        let rpc_id = approval_rpc_id(&apr).unwrap();
        stdin.write_all(format!("{}\n", approval_decline_response(&rpc_id)).as_bytes()).await.unwrap();

        let completed: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        assert!(normalize_codex_frame("cx-1", "w", false, &completed)
            .iter()
            .any(|e| matches!(e, RelayEvent::TurnEnd { is_error: false, .. })));
        let _turn_resp: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();

        stdin.write_all(format!("{}\n", turn_steer_request(4, &tid, &turn_id, "pivot")).as_bytes()).await.unwrap();
        let steer_resp: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(steer_resp["result"]["turnId"], "turn-1");

        stdin.write_all(format!("{}\n", turn_interrupt_request(5, &tid, &turn_id)).as_bytes()).await.unwrap();
        let int_resp: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        assert!(int_resp.get("result").is_some());

        drop(stdin);
        let status = child.wait().await.unwrap();
        assert!(status.success());
    }
}
