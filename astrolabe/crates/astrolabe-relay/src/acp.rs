//! Agent Client Protocol (ACP) v1 JSON-RPC 2.0 client lane over stdio.
//!
//! Security boundary:
//! - Presets resolve strictly from a fixed table of executable names searched on `PATH`;
//!   no caller-supplied binary path or shell string is ever executed.
//! - `permission_mode` is refused for ACP sessions (`start_policy.rs`). The `claude-acp` preset
//!   has a mode of its own ([`AcpPresetSpec::start_mode`]): no prompt is sent until the agent
//!   confirms it, and a session whose agent does not is stopped.
//! - `session/request_permission` requests enter the relay's `ApprovalQueue` carrying `cwd`
//!   (requiring `shown` v3 on Approve). Only options with ACP kind `allow_once` resolve to
//!   allow; every Deny, timeout, child exit, hang-up, or unknown option id fails closed with
//!   `{"outcome":{"outcome":"cancelled"}}`.
//! - Every other agent request is refused at once ([`unhandled_request_reply`]), so it
//!   grants nothing and the turn does not wait on an answer that never comes.
//!
//! The `codex-acp` preset is untested: it has not been exercised live.

use astrolabe_protocol::{
    ApprovalKind, ApprovalOption, ApprovalProvenance, ApprovalScope, HarnessKind, RelayEvent,
    SessionMode, SessionStatus, SlashCommandInfo, TodoItem,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Supported ACP agent preset definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcpPresetSpec {
    pub name: &'static str,
    pub bin: &'static str,
    pub args: &'static [&'static str],
    /// The mode the relay sets, and waits to see confirmed, before the session's first prompt.
    /// `None`: the agent's own start mode stands.
    pub start_mode: Option<&'static str>,
}

impl AcpPresetSpec {
    /// The `_meta` of this preset's `session/new` and `session/load`. For `claude-acp`, the
    /// lock on skipping permissions that every direct Claude child gets on its command line:
    /// the adapter reads Claude Code options from here, and without it offers
    /// `bypassPermissions` as a mode. Auto is off too: the adapter picks it before the relay can
    /// set a mode, and a resumed Claude may act on its own before then.
    pub fn session_meta(&self) -> Option<Value> {
        (self.name == CLAUDE_ACP).then(|| {
            let mut settings: Value =
                serde_json::from_str(crate::start_policy::CLAUDE_START_SETTINGS)
                    .expect("the start settings are valid JSON");
            settings["permissions"]["disableAutoMode"] = "disable".into();
            json!({ "claudeCode": { "options": {
                "allowDangerouslySkipPermissions": false,
                "settings": settings,
            }}})
        })
    }
}

/// The preset that runs Claude Code through its ACP adapter.
pub const CLAUDE_ACP: &str = "claude-acp";

/// Fixed preset allowlist searched on `PATH` (never hardcoded absolute home paths).
pub const ACP_PRESETS: &[AcpPresetSpec] = &[
    AcpPresetSpec {
        name: "agy",
        bin: "agy",
        args: &["acp", "--stdio"],
        start_mode: None,
    },
    AcpPresetSpec {
        name: "gemini",
        bin: "gemini",
        args: &["--acp"],
        start_mode: None,
    },
    AcpPresetSpec {
        name: CLAUDE_ACP,
        bin: "claude-agent-acp",
        args: &[],
        // Without a mode the adapter starts in Auto, where Claude acts without asking.
        start_mode: Some(crate::start_policy::CLAUDE_DEFAULT_MODE),
    },
    AcpPresetSpec {
        name: "codex-acp",
        bin: "codex-acp",
        args: &[],
        start_mode: None,
    },
    AcpPresetSpec {
        name: "pi-acp",
        bin: "pi-acp",
        args: &[],
        start_mode: None,
    },
    AcpPresetSpec {
        name: "opencode",
        bin: "opencode",
        args: &["acp"],
        start_mode: None,
    },
];

/// Default ACP preset when none is named.
pub const DEFAULT_ACP_PRESET: &str = "agy";

/// Resolves an optional preset name against [`ACP_PRESETS`].
pub fn resolve_preset(name: Option<&str>) -> Result<AcpPresetSpec, String> {
    let target = name.unwrap_or(DEFAULT_ACP_PRESET);
    ACP_PRESETS
        .iter()
        .copied()
        .find(|p| p.name == target)
        .ok_or_else(|| {
            let names: Vec<&str> = ACP_PRESETS.iter().map(|p| p.name).collect();
            format!(
                "unknown ACP preset {target:?}; allowed: {}",
                names.join(", ")
            )
        })
}

/// Searches `PATH` for an executable matching `bin_name` without hardcoding home directories.
pub fn find_on_path(bin_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    find_in_path_env(bin_name, &path_var)
}

fn find_in_path_env(bin_name: &str, path_var: &std::ffi::OsStr) -> Option<PathBuf> {
    if bin_name.is_empty() || bin_name.contains('/') || bin_name.contains('\\') {
        return None;
    }
    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() || !dir.is_absolute() {
            continue;
        }
        let candidate = dir.join(bin_name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Resolves an ACP preset and locates its executable on `PATH`.
pub fn resolve_preset_on_path(name: Option<&str>) -> Result<(PathBuf, Vec<String>), String> {
    let spec = resolve_preset(name)?;
    let bin = find_on_path(spec.bin)
        .ok_or_else(|| format!("ACP preset {:?} binary {:?} was not found on PATH", spec.name, spec.bin))?;
    let args = spec.args.iter().map(|s| (*s).to_string()).collect();
    Ok((bin, args))
}

/// Returns ordered [`ACP_PRESETS`] names whose binary is executable in `path_var`.
pub fn installed_presets_in_path(path_var: Option<&std::ffi::OsStr>) -> Vec<String> {
    let Some(path_var) = path_var else {
        return Vec::new();
    };
    ACP_PRESETS
        .iter()
        .filter(|spec| find_in_path_env(spec.bin, path_var).is_some())
        .map(|spec| spec.name.to_owned())
        .collect()
}

/// Returns ordered [`ACP_PRESETS`] names whose binary is executable on the current `PATH`.
pub fn installed_presets() -> Vec<String> {
    let path_var = std::env::var_os("PATH");
    installed_presets_in_path(path_var.as_deref())
}

/// Builds the ACP v1 `initialize` JSON-RPC request.
pub fn initialize_request(id: u64) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "protocolVersion": 1,
            "clientCapabilities": {},
        }
    })
    .to_string()
}

/// Builds the ACP v1 `session/new` JSON-RPC request with an empty `mcpServers` list.
pub fn session_new_request(id: u64, cwd: &Path) -> String {
    session_new_request_with_mcp(id, cwd, &[], None)
}

/// Adds `_meta` to a request's `params`, when there is one.
fn with_meta(mut request: Value, meta: Option<Value>) -> String {
    if let Some(meta) = meta {
        request["params"]["_meta"] = meta;
    }
    request.to_string()
}

/// Builds the ACP v1 `session/new` JSON-RPC request carrying host-injected `mcpServers` and
/// the preset's `_meta` ([`AcpPresetSpec::session_meta`]).
pub fn session_new_request_with_mcp(
    id: u64,
    cwd: &Path,
    mcp_servers: &[Value],
    meta: Option<Value>,
) -> String {
    let request = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "session/new",
        "params": {
            "cwd": cwd.to_string_lossy(),
            "mcpServers": mcp_servers,
        }
    });
    with_meta(request, meta)
}

/// Builds the ACP v1 `session/load` JSON-RPC request for resuming a persisted session
/// with an empty `mcpServers` list.
pub fn session_load_request(id: u64, acp_session_id: &str, cwd: &Path) -> String {
    session_load_request_with_mcp(id, acp_session_id, cwd, &[], None)
}

/// Builds the ACP v1 `session/load` JSON-RPC request for resuming a persisted session
/// carrying host-injected `mcpServers` and the preset's `_meta` ([`AcpPresetSpec::session_meta`]).
pub fn session_load_request_with_mcp(
    id: u64,
    acp_session_id: &str,
    cwd: &Path,
    mcp_servers: &[Value],
    meta: Option<Value>,
) -> String {
    let request = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "session/load",
        "params": {
            "sessionId": acp_session_id,
            "cwd": cwd.to_string_lossy(),
            "mcpServers": mcp_servers,
        }
    });
    with_meta(request, meta)
}

/// Request id of the [`set_mode_request`] sent once the session is open.
pub const SET_MODE_ID: u64 = 3;

/// Builds the ACP v1 `session/set_mode` JSON-RPC request.
pub fn set_mode_request(id: u64, acp_session_id: &str, mode: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "session/set_mode",
        "params": {
            "sessionId": acp_session_id,
            "modeId": mode,
        }
    })
    .to_string()
}

/// The mode an agent says its session is in now (`current_mode_update`).
pub fn reported_mode(frame: &Value) -> Option<&str> {
    let update = frame.pointer("/params/update")?;
    (update.get("sessionUpdate")?.as_str()? == "current_mode_update")
        .then(|| update.get("currentModeId")?.as_str())?
}

/// Builds the ACP v1 `session/prompt` JSON-RPC request.
pub fn session_prompt_request(id: u64, acp_session_id: &str, text: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "session/prompt",
        "params": {
            "sessionId": acp_session_id,
            "prompt": [
                {
                    "type": "text",
                    "text": text,
                }
            ]
        }
    })
    .to_string()
}

/// Builds the ACP v1 `session/cancel` JSON-RPC notification.
pub fn session_cancel_notification(acp_session_id: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "method": "session/cancel",
        "params": {
            "sessionId": acp_session_id,
        }
    })
    .to_string()
}

/// Builds the ACP v1 allow-once response for `session/request_permission`.
pub fn permission_allow_response(rpc_id: &Value, option_id: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": rpc_id,
        "result": {
            "outcome": {
                "outcome": "selected",
                "optionId": option_id,
            }
        }
    })
}

/// Builds the fail-closed cancelled response for `session/request_permission`.
pub fn permission_cancel_response(rpc_id: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": rpc_id,
        "result": {
            "outcome": {
                "outcome": "cancelled",
            }
        }
    })
}

/// String key for a JSON-RPC request `id` (integer or string).
pub fn rpc_id_key(id_val: &Value) -> Option<String> {
    match id_val {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Extracts the JSON-RPC `id` value from an ACP `session/request_permission` request.
pub fn permission_rpc_id(frame: &Value) -> Option<Value> {
    if frame.get("method").and_then(Value::as_str) != Some("session/request_permission") {
        return None;
    }
    frame.get("id").filter(|v| !v.is_null()).cloned()
}

/// The refusal for an agent request (`id` + `method`) the relay does not queue for the
/// operator: `decline` for an elicitation, otherwise JSON-RPC `-32601` (the relay advertises
/// no `fs` or `terminal` capability). `None` for responses, notifications, and queued
/// permission requests.
pub fn unhandled_request_reply(frame: &Value) -> Option<Value> {
    let method = frame.get("method").and_then(Value::as_str)?;
    let id = frame.get("id").filter(|v| !v.is_null())?;
    match method {
        // Queued for the operator, unless its id is one the queue cannot key.
        "session/request_permission" => rpc_id_key(id)
            .is_none()
            .then(|| permission_cancel_response(id)),
        "elicitation/create" => {
            Some(json!({ "jsonrpc": "2.0", "id": id, "result": { "action": "decline" } }))
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": "Method not supported by Astrolabe" }
        })),
    }
}

/// Parses ACP `session/request_permission` options, skipping empty `optionId` strings
/// and excluding any `optionId` that appears multiple times with conflicting `kind`s
/// (fail-closed: a conflicting option id is neither listed nor allowed).
fn parse_permission_options(frame: &Value) -> Vec<(String, String, Option<String>)> {
    let Some(options) = frame.pointer("/params/options").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut kinds: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    let mut conflicting: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut raw = Vec::new();
    for o in options {
        let Some(opt_id) = o
            .get("optionId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let kind = o.get("kind").and_then(Value::as_str).map(String::from);
        if let Some(prev) = kinds.get(opt_id) {
            if *prev != kind {
                conflicting.insert(opt_id.to_string());
            }
            continue;
        }
        let label = o
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(opt_id)
            .to_string();
        kinds.insert(opt_id.to_string(), kind.clone());
        raw.push((opt_id.to_string(), label, kind));
    }
    raw.into_iter()
        .filter(|(id, _, _)| !conflicting.contains(id))
        .collect()
}

/// Returns the only option ids that resolve to allow for an ACP `session/request_permission`:
/// strictly options whose ACP `kind` is `"allow_once"`. `allow_always`, `reject_once`,
/// `reject_always`, unknown kinds, empty ids, and conflicting duplicate ids never resolve
/// to allow (harness scope is always once).
pub fn allow_option_ids(frame: &Value) -> Vec<String> {
    parse_permission_options(frame)
        .into_iter()
        .filter(|(_, _, kind)| kind.as_deref() == Some("allow_once"))
        .map(|(id, _, _)| id)
        .collect()
}

fn extract_content_text(val: Option<&Value>) -> String {
    let Some(val) = val else {
        return String::new();
    };
    if let Some(s) = val.as_str() {
        return s.to_string();
    }
    if let Some(s) = val.get("text").and_then(Value::as_str) {
        return s.to_string();
    }
    if let Some(arr) = val.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            if let Some(t) = item.get("text").and_then(Value::as_str) {
                parts.push(t);
            } else if let Some(t) = item.pointer("/content/text").and_then(Value::as_str) {
                parts.push(t);
            }
        }
        return parts.join("\n");
    }
    String::new()
}

/// Normalizes an ACP JSON-RPC stdout frame into zero or more [`RelayEvent`]s.
pub fn normalize_acp_frame(
    session_id: &str,
    space_id: &str,
    thread_child: bool,
    frame: &Value,
) -> Vec<RelayEvent> {
    let mut out = Vec::new();
    if let Some(method) = frame.get("method").and_then(Value::as_str) {
        match method {
            "session/update" => {
                let Some(update) = frame.pointer("/params/update") else {
                    return out;
                };
                let Some(kind) = update.get("sessionUpdate").and_then(Value::as_str) else {
                    return out;
                };
                match kind {
                    "agent_message_chunk" => {
                        let delta = extract_content_text(update.get("content"));
                        if !delta.is_empty() {
                            out.push(RelayEvent::TurnDelta {
                                session_id: session_id.into(),
                                message_id: "acp-stream".into(),
                                kind: "text".into(),
                                delta,
                                block_index: None,
                                parent_tool_use_id: None,
                            });
                        }
                    }
                    "agent_thought_chunk" => {
                        let delta = extract_content_text(update.get("content"));
                        if !delta.is_empty() {
                            out.push(RelayEvent::TurnDelta {
                                session_id: session_id.into(),
                                message_id: "acp-stream".into(),
                                kind: "thinking".into(),
                                delta,
                                block_index: None,
                                parent_tool_use_id: None,
                            });
                        }
                    }
                    "tool_call" => {
                        let Some(tool_use_id) = update
                            .get("toolCallId")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        else {
                            return out;
                        };
                        let name = update
                            .get("title")
                            .or_else(|| update.get("kind"))
                            .and_then(Value::as_str)
                            .unwrap_or("tool")
                            .to_string();
                        let input = update.get("rawInput").cloned().unwrap_or(Value::Null);
                        out.push(RelayEvent::ToolCall {
                            session_id: session_id.into(),
                            tool_use_id: tool_use_id.to_string(),
                            name,
                            input,
                            block_index: None,
                            parent_tool_use_id: None,
                        });
                    }
                    "tool_call_update" => {
                        let Some(tool_use_id) = update
                            .get("toolCallId")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        else {
                            return out;
                        };
                        let status = update.get("status").and_then(Value::as_str);
                        let output = {
                            let from_content = extract_content_text(update.get("content"));
                            if !from_content.is_empty() {
                                from_content
                            } else if let Some(raw) = update.get("rawOutput") {
                                if let Some(s) = raw.as_str() {
                                    s.to_string()
                                } else if raw.is_null() {
                                    String::new()
                                } else {
                                    raw.to_string()
                                }
                            } else {
                                String::new()
                            }
                        };
                        match status {
                            Some("completed") => out.push(RelayEvent::ToolResult {
                                session_id: session_id.into(),
                                tool_use_id: tool_use_id.to_string(),
                                is_error: false,
                                output,
                                parent_tool_use_id: None,
                            }),
                            Some("failed") => out.push(RelayEvent::ToolResult {
                                session_id: session_id.into(),
                                tool_use_id: tool_use_id.to_string(),
                                is_error: true,
                                output,
                                parent_tool_use_id: None,
                            }),
                            _ if !output.is_empty() => out.push(RelayEvent::ToolProgress {
                                session_id: session_id.into(),
                                tool_use_id: tool_use_id.to_string(),
                                output,
                                elapsed_ms: None,
                                parent_tool_use_id: None,
                            }),
                            _ => {}
                        }
                    }
                    "plan" => {
                        let items = update
                            .get("entries")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|e| {
                                        let content = e.get("content")?.as_str()?.to_string();
                                        let status = e
                                            .get("status")
                                            .and_then(Value::as_str)
                                            .unwrap_or("pending")
                                            .to_string();
                                        let id = e.get("id").and_then(Value::as_str).map(String::from);
                                        Some(TodoItem {
                                            id,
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
                    "available_commands_update" => {
                        let slash_commands = update
                            .get("availableCommands")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|c| {
                                        let name = c.get("name")?.as_str()?.to_string();
                                        let description = c
                                            .get("description")
                                            .and_then(Value::as_str)
                                            .map(String::from);
                                        let argument_hint = c
                                            .pointer("/input/hint")
                                            .and_then(Value::as_str)
                                            .map(String::from);
                                        Some(SlashCommandInfo {
                                            name,
                                            description,
                                            argument_hint,
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        out.push(RelayEvent::SessionCapabilities {
                            session_id: session_id.into(),
                            model: None,
                            effort: None,
                            permission_mode: None,
                            slash_commands,
                            models: Vec::new(),
                            model_info: Vec::new(),
                        });
                    }
                    _ => {}
                }
            }
            "session/request_permission" => {
                let Some(id) = frame.get("id").and_then(rpc_id_key) else {
                    return out;
                };
                let tool_call = frame.pointer("/params/toolCall");
                let title = tool_call
                    .and_then(|t| t.get("title"))
                    .and_then(Value::as_str)
                    .map(|t| format!("Allow {t}?"))
                    .unwrap_or_else(|| "Allow ACP tool?".into());
                let detail = tool_call
                    .and_then(|t| t.get("rawInput"))
                    .map(|v| {
                        if let Some(s) = v.as_str() {
                            s.to_string()
                        } else {
                            v.to_string()
                        }
                    })
                    .unwrap_or_default();
                let tool_name = tool_call
                    .and_then(|t| t.get("title").or_else(|| t.get("kind")))
                    .and_then(Value::as_str)
                    .map(String::from);
                let options = parse_permission_options(frame)
                    .into_iter()
                    .map(|(opt_id, label, kind)| {
                        let scope =
                            (kind.as_deref() == Some("allow_once")).then_some(ApprovalScope::Once);
                        ApprovalOption {
                            allow: false,
                            id: opt_id,
                            label,
                            scope,
                        }
                    })
                    .collect();
                out.push(RelayEvent::ApprovalRequest {
                    id,
                    session_id: session_id.into(),
                    harness: HarnessKind::Acp,
                    kind: ApprovalKind::Tool,
                    title,
                    detail,
                    options,
                    awake_ttl_ms: if thread_child { 900_000 } else { 3_600_000 },
                    provenance: ApprovalProvenance {
                        space_id: space_id.into(),
                        thread_child,
                        server_name: None,
                        tool_name,
                        punycode_warning: None,
                    },
                });
            }
            _ => {}
        }
        return out;
    }

    // Handle JSON-RPC responses for `session/prompt` (stopReason) and errors.
    if let Some(err) = frame.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("ACP error");
        out.push(RelayEvent::TurnDelta {
            session_id: session_id.into(),
            message_id: "acp-error".into(),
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
            harness: HarnessKind::Acp,
            mode: SessionMode::Ui,
            status: SessionStatus::Idle,
            model: None,
            cwd: String::new(),
            worktree: None,
            thread_child,
        });
    } else if let Some(stop_reason) = frame.pointer("/result/stopReason").and_then(Value::as_str) {
        let is_error = matches!(stop_reason, "refusal" | "error");
        out.push(RelayEvent::TurnEnd {
            session_id: session_id.into(),
            duration_ms: None,
            cost_usd: None,
            is_error,
        });
        out.push(RelayEvent::SessionState {
            session_id: session_id.into(),
            harness: HarnessKind::Acp,
            mode: SessionMode::Ui,
            status: SessionStatus::Idle,
            model: None,
            cwd: String::new(),
            worktree: None,
            thread_child,
        });
    }
    out
}

/// Extracts the ACP `sessionId` from a `session/new` or `session/load` JSON-RPC result.
pub fn extract_session_id(frame: &Value) -> Option<String> {
    frame
        .pointer("/result/sessionId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::process::Command;

    #[test]
    fn resolves_only_known_presets() {
        assert_eq!(resolve_preset(None).unwrap().bin, "agy");
        assert_eq!(resolve_preset(Some("agy")).unwrap().args, ["acp", "--stdio"]);
        assert_eq!(resolve_preset(Some("gemini")).unwrap().args, ["--acp"]);
        assert_eq!(resolve_preset(Some("claude-acp")).unwrap().bin, "claude-agent-acp");
        assert_eq!(resolve_preset(Some("codex-acp")).unwrap().bin, "codex-acp");
        assert_eq!(resolve_preset(Some("pi-acp")).unwrap().bin, "pi-acp");
        assert_eq!(resolve_preset(Some("opencode")).unwrap().args, ["acp"]);
        assert!(resolve_preset(Some("/bin/sh")).is_err());
        assert!(resolve_preset(Some("unknown")).is_err());
        assert!(find_in_path_env("../sh", std::ffi::OsStr::new("/bin")).is_none());
    }

    #[test]
    fn installed_presets_in_path_filters_to_executables_in_order() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "am-acp-presets-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let write_bin = |name: &str, mode: u32| {
            let path = dir.join(name);
            std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        write_bin("claude-agent-acp", 0o755);
        write_bin("agy", 0o755);
        write_bin("gemini", 0o644);
        assert_eq!(
            installed_presets_in_path(Some(dir.as_os_str())),
            vec!["agy", "claude-acp"]
        );
        assert!(installed_presets_in_path(None).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unhandled_agent_requests_are_refused_and_grant_nothing() {
        let reply = |id: Value, method: &str| {
            unhandled_request_reply(
                &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": {} }),
            )
        };
        assert_eq!(
            reply(json!("e1"), "elicitation/create"),
            Some(json!({ "jsonrpc": "2.0", "id": "e1", "result": { "action": "decline" } }))
        );
        for other in ["fs/read_text_file", "fs/write_text_file", "terminal/create", "_vendor/ask"] {
            let r = reply(json!(3), other).unwrap();
            assert_eq!(r["jsonrpc"], "2.0", "{other}");
            assert_eq!(r["id"], 3, "{other}");
            assert_eq!(r["error"]["code"], -32601, "{other}");
            assert!(r.get("result").is_none(), "{other}");
        }

        // A queued permission is the operator's to answer; an id the queue cannot key is cancelled.
        assert_eq!(reply(json!(4), "session/request_permission"), None);
        assert_eq!(
            reply(json!(""), "session/request_permission"),
            Some(permission_cancel_response(&json!("")))
        );
        // Notifications and responses get no answer.
        assert_eq!(unhandled_request_reply(&json!({ "method": "session/update" })), None);
        assert_eq!(reply(Value::Null, "session/update"), None);
        assert_eq!(unhandled_request_reply(&json!({ "id": 5, "result": {} })), None);
    }

    #[test]
    fn normalizes_all_session_update_variants() {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s1",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "hello " }
                }
            }
        });
        assert!(matches!(
            normalize_acp_frame("acp-1", "w", false, &msg).as_slice(),
            [RelayEvent::TurnDelta { kind, delta, .. }] if kind == "text" && delta == "hello "
        ));

        let thought = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s1",
                "update": {
                    "sessionUpdate": "agent_thought_chunk",
                    "content": { "type": "text", "text": "pondering" }
                }
            }
        });
        assert!(matches!(
            normalize_acp_frame("acp-1", "w", false, &thought).as_slice(),
            [RelayEvent::TurnDelta { kind, delta, .. }] if kind == "thinking" && delta == "pondering"
        ));

        let call = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "tc-1",
                    "title": "Read file",
                    "rawInput": { "path": "Cargo.toml" }
                }
            }
        });
        assert!(matches!(
            normalize_acp_frame("acp-1", "w", false, &call).as_slice(),
            [RelayEvent::ToolCall { tool_use_id, name, .. }] if tool_use_id == "tc-1" && name == "Read file"
        ));

        let prog = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc-1",
                    "status": "in_progress",
                    "content": [{ "type": "text", "text": "reading..." }]
                }
            }
        });
        assert!(matches!(
            normalize_acp_frame("acp-1", "w", false, &prog).as_slice(),
            [RelayEvent::ToolProgress { output, .. }] if output == "reading..."
        ));

        let done = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc-1",
                    "status": "completed",
                    "rawOutput": "ok"
                }
            }
        });
        assert!(matches!(
            normalize_acp_frame("acp-1", "w", false, &done).as_slice(),
            [RelayEvent::ToolResult { is_error: false, output, .. }] if output == "ok"
        ));

        let plan = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "update": {
                    "sessionUpdate": "plan",
                    "entries": [{ "content": "check tests", "status": "in_progress" }]
                }
            }
        });
        assert!(matches!(
            normalize_acp_frame("acp-1", "w", false, &plan).as_slice(),
            [RelayEvent::TodoUpdate { items, .. }] if items.len() == 1 && items[0].content == "check tests"
        ));

        let cmds = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "update": {
                    "sessionUpdate": "available_commands_update",
                    "availableCommands": [{ "name": "review", "description": "Review diff", "input": { "hint": "branch" } }]
                }
            }
        });
        assert!(matches!(
            normalize_acp_frame("acp-1", "w", false, &cmds).as_slice(),
            [RelayEvent::SessionCapabilities { slash_commands, .. }] if slash_commands.len() == 1 && slash_commands[0].name == "review"
        ));
    }

    #[test]
    fn find_in_path_env_skips_empty_and_relative_entries() {
        let dir = std::env::temp_dir().join(format!("astro-acp-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("mock-acp-bin");
        std::fs::write(&bin, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let canon_dir = std::fs::canonicalize(&dir).unwrap();
        let canon_cwd = std::fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
        let mut rel_to_dir = PathBuf::new();
        for _ in canon_cwd.components().skip(1) {
            rel_to_dir.push("..");
        }
        for c in canon_dir.components().skip(1) {
            rel_to_dir.push(c);
        }
        assert!(rel_to_dir.is_relative());
        assert!(
            is_executable_file(&rel_to_dir.join("mock-acp-bin")),
            "relative path must actually resolve to executable so the test proves it was skipped"
        );
        let rel_only = std::env::join_paths([
            Path::new(""),
            Path::new("."),
            rel_to_dir.as_path(),
        ])
        .unwrap();
        assert_eq!(find_in_path_env("mock-acp-bin", &rel_only), None);

        let with_abs = std::env::join_paths([
            Path::new(""),
            Path::new("."),
            rel_to_dir.as_path(),
            canon_dir.as_path(),
        ])
        .unwrap();
        assert_eq!(
            find_in_path_env("mock-acp-bin", &with_abs),
            Some(canon_dir.join("mock-acp-bin"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn permission_request_skips_empty_and_conflicting_duplicate_option_ids() {
        let req = json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "session/request_permission",
            "params": {
                "toolCall": { "title": "Bash", "rawInput": { "command": "ls" } },
                "options": [
                    { "optionId": "", "name": "Empty", "kind": "allow_once" },
                    { "optionId": "dup-conflict", "name": "Allow", "kind": "allow_once" },
                    { "optionId": "dup-conflict", "name": "Reject", "kind": "reject_once" },
                    { "optionId": "dup-same", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "dup-same", "name": "Allow once again", "kind": "allow_once" },
                    { "optionId": "reject-1", "name": "Reject", "kind": "reject_once" }
                ]
            }
        });
        assert_eq!(allow_option_ids(&req), vec!["dup-same"]);
        let evs = normalize_acp_frame("acp-1", "work", false, &req);
        match evs.as_slice() {
            [RelayEvent::ApprovalRequest { options, .. }] => {
                let ids: Vec<&str> = options.iter().map(|o| o.id.as_str()).collect();
                assert_eq!(ids, vec!["dup-same", "reject-1"]);
            }
            other => panic!("unexpected events: {other:?}"),
        }
    }

    #[test]
    fn permission_request_allows_only_allow_once_and_cancels_on_deny() {
        let req = json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s1",
                "toolCall": {
                    "toolCallId": "tc-7",
                    "title": "Bash",
                    "rawInput": { "command": "ls" }
                },
                "options": [
                    { "optionId": "opt-allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "opt-allow-always", "name": "Allow always", "kind": "allow_always" },
                    { "optionId": "opt-reject", "name": "Reject", "kind": "reject_once" }
                ]
            }
        });
        assert_eq!(allow_option_ids(&req), vec!["opt-allow-once"]);
        assert_eq!(permission_rpc_id(&req), Some(json!(7)));
        let evs = normalize_acp_frame("acp-1", "work", false, &req);
        assert!(matches!(
            evs.as_slice(),
            [RelayEvent::ApprovalRequest { id, harness: HarnessKind::Acp, title, options, .. }]
                if id == "7" && title == "Allow Bash?" && options.len() == 3
        ));
        assert_eq!(
            permission_allow_response(&json!(7), "opt-allow-once"),
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "result": { "outcome": { "outcome": "selected", "optionId": "opt-allow-once" } }
            })
        );
        assert_eq!(
            permission_cancel_response(&json!(7)),
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "result": { "outcome": { "outcome": "cancelled" } }
            })
        );
    }

    #[tokio::test]
    async fn mock_acp_subprocess_round_trips_initialize_session_prompt_and_cancel() {
        let script = r#"
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    m = msg.get("method")
    if m == "initialize":
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"protocolVersion":1,"agentCapabilities":{}}}), flush=True)
    elif m == "session/new":
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"sessionId":"acp-sess-1"}}), flush=True)
    elif m == "session/prompt":
        print(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-sess-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hi"}}}}), flush=True)
        print(json.dumps({"jsonrpc":"2.0","id":9,"method":"session/request_permission","params":{"sessionId":"acp-sess-1","toolCall":{"title":"Bash","rawInput":{"command":"true"}},"options":[{"optionId":"a1","name":"Allow once","kind":"allow_once"},{"optionId":"r1","name":"Reject","kind":"reject_once"}]}}), flush=True)
        ans = json.loads(sys.stdin.readline())
        assert ans["result"]["outcome"]["outcome"] == "cancelled", ans
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"stopReason":"end_turn"}}), flush=True)
"#;
        let mut child = Command::new("python3")
            .args(["-u", "-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn mock acp subprocess");
        let mut stdin = child.stdin.take().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap()).lines();

        stdin.write_all(format!("{}\n", initialize_request(1)).as_bytes()).await.unwrap();
        let init_resp: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(init_resp["result"]["protocolVersion"], 1);

        stdin.write_all(format!("{}\n", session_new_request(2, Path::new("."))).as_bytes()).await.unwrap();
        let sess_resp: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        let acp_sid = extract_session_id(&sess_resp).unwrap();
        assert_eq!(acp_sid, "acp-sess-1");

        // Verify wire serialization of host-injected mcpServers on session/new and session/load.
        let injected = vec![json!({
            "name": "study-desk",
            "command": "study-desk",
            "args": ["--stdio"],
            "env": [{"name": "STUDY_ROLE", "value": "desk"}],
        })];
        let new_with_mcp: Value =
            serde_json::from_str(&session_new_request_with_mcp(2, Path::new("/w"), &injected, None))
                .unwrap();
        assert_eq!(new_with_mcp["params"]["mcpServers"], json!(injected));
        let load_with_mcp: Value = serde_json::from_str(&session_load_request_with_mcp(
            2,
            "acp-sess-1",
            Path::new("/w"),
            &injected,
            None,
        ))
        .unwrap();
        assert_eq!(load_with_mcp["params"]["mcpServers"], json!(injected));

        stdin.write_all(format!("{}\n", session_prompt_request(3, &acp_sid, "hello")).as_bytes()).await.unwrap();
        let delta: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        assert!(matches!(
            normalize_acp_frame("acp-1", "w", false, &delta).as_slice(),
            [RelayEvent::TurnDelta { kind, delta, .. }] if kind == "text" && delta == "hi"
        ));
        let perm: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        let rpc_id = permission_rpc_id(&perm).unwrap();
        stdin.write_all(format!("{}\n", permission_cancel_response(&rpc_id)).as_bytes()).await.unwrap();
        let done: Value = serde_json::from_str(&reader.next_line().await.unwrap().unwrap()).unwrap();
        assert!(normalize_acp_frame("acp-1", "w", false, &done)
            .iter()
            .any(|e| matches!(e, RelayEvent::TurnEnd { is_error: false, .. })));
        drop(stdin);
        let status = child.wait().await.unwrap();
        assert!(status.success());
    }

    #[tokio::test]
    async fn optional_agy_acp_probe_skips_when_absent() {
        let Ok((bin, args)) = resolve_preset_on_path(Some("agy")) else {
            eprintln!("skipping agy ACP probe: agy not found on PATH");
            return;
        };
        let mut child = match Command::new(&bin)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                eprintln!("skipping agy ACP probe: spawn failed ({e})");
                return;
            }
        };
        let mut stdin = child.stdin.take().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap()).lines();
        let _ = stdin.write_all(format!("{}\n", initialize_request(1)).as_bytes()).await;
        let _ = stdin.flush().await;
        if let Ok(Ok(Some(line))) =
            tokio::time::timeout(std::time::Duration::from_secs(5), reader.next_line()).await
        {
            let v: Value = serde_json::from_str(line.trim()).unwrap_or(Value::Null);
            assert!(v.get("id").is_some(), "expected JSON-RPC response, got {v}");
        }
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}
