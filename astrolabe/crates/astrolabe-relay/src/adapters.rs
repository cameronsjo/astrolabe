use astrolabe_protocol::{
    ApprovalKind, ApprovalOption, ApprovalProvenance, ApprovalScope, HarnessKind, HookRun, ModelInfo,
    RelayEvent, SessionMode, SessionStatus, SlashCommandInfo, TodoItem,
};
use crate::approvals::claude_control_response;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

/// Request ids of the settings the relay changes in Claude Code; the effort's ends in `:<level>`,
/// since the answer does not repeat it.
pub const SET_MODEL_ID: &str = "astrolabe_set_model";
pub const SET_MODE_ID: &str = "astrolabe_set_permission_mode";
pub const SET_EFFORT_ID: &str = "astrolabe_set_effort";

/// Which try this is, for an `api_retry` frame.
fn retry_words(subtype: &str, frame: &Value) -> Option<String> {
    let attempt = frame.get("attempt").and_then(Value::as_u64)?;
    (subtype == "api_retry").then(|| format!("attempt {attempt}"))
}

/// What Claude Code's `initialize` answer says about each model.
fn model_info(payload: &Value) -> Vec<ModelInfo> {
    let models = payload.get("models").and_then(Value::as_array);
    let text = |item: &Value, key: &str| item.get(key).and_then(Value::as_str).map(String::from);
    models
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some(ModelInfo {
                value: text(item, "value")?,
                resolved: text(item, "resolvedModel"),
                description: text(item, "description"),
                auto_mode: item.get("supportsAutoMode").and_then(Value::as_bool),
            })
        })
        .collect()
}

/// A session's settings as they are now; the fields left `None` did not change.
pub fn settings_now(session_id: &str, model: Option<String>, effort: Option<String>, permission_mode: Option<String>) -> RelayEvent {
    RelayEvent::SessionCapabilities {
        session_id: session_id.into(),
        model,
        effort,
        permission_mode,
        slash_commands: Vec::new(),
        models: Vec::new(),
        model_info: Vec::new(),
    }
}

/// Claude Code's answer to a change of model, effort or permission mode the relay sent. The mode
/// is left to the `status` frame, which also comes when the agent changes it (leaving plan mode).
fn setting_answer(session_id: &str, req_id: &str, resp: &Value) -> Vec<RelayEvent> {
    let (what, effort) = match req_id {
        SET_MODEL_ID => ("model", None),
        SET_MODE_ID => ("permission mode", None),
        _ => match req_id.strip_prefix(SET_EFFORT_ID).and_then(|rest| rest.strip_prefix(':')) {
            Some(level) => ("effort", Some(level)),
            None => return Vec::new(),
        },
    };
    let text = |v: Option<&Value>| v.and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
    if resp.get("subtype").and_then(Value::as_str) == Some("error") {
        // It names the model it kept, so the panes go back to it.
        let kept = text(resp.get("model")).map(|model| settings_now(session_id, Some(model), None, None));
        let refused = RelayEvent::SystemNotice {
            session_id: session_id.into(),
            subtype: "setting_refused".into(),
            message: format!("Claude Code kept the {what} as it was."),
            detail: text(resp.get("error")),
            hook: None,
        };
        return kept.into_iter().chain([refused]).collect();
    }
    let model = text(resp.pointer("/response/model"));
    if model.is_none() && effort.is_none() {
        return Vec::new();
    }
    vec![settings_now(session_id, model, effort.map(String::from), None)]
}

/// How the hook of a `hook_response` frame ran.
fn hook_run(subtype: &str, frame: &Value) -> Option<HookRun> {
    let event = frame.get("hook_event").and_then(Value::as_str)?;
    let exit_code = frame.get("exit_code").and_then(Value::as_i64);
    let outcome = frame.get("outcome").and_then(Value::as_str);
    (subtype == "hook_response").then(|| HookRun {
        event: event.into(),
        failed: outcome.map_or(exit_code.is_some_and(|code| code != 0), |o| o == "error"),
        exit_code,
    })
}

/// Builds argv for spawning Pi in headless NDJSON RPC mode.
pub fn pi_rpc_args(session_path: Option<&Path>) -> Vec<String> {
    let mut args = vec!["--mode".into(), "rpc".into()];
    if let Some(p) = session_path {
        args.push("--session".into());
        args.push(p.to_string_lossy().into_owned());
    }
    args
}

/// Builds argv for spawning Claude Code in structured NDJSON `stream-json` mode.
pub fn claude_stream_args(resume_session_id: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "-p".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--input-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--include-partial-messages".into(),
        "--permission-prompt-tool=stdio".into(),
    ];
    if let Some(id) = resume_session_id {
        args.push("--resume".into());
        args.push(id.into());
    }
    args
}

/// Claude's original tool `input` on a `can_use_tool` control request. The relay echoes it
/// back as `updatedInput` when the operator allows the call: unchanged, but for a question.
pub fn claude_tool_input(frame: &Value) -> Option<Value> {
    if frame.get("type").and_then(Value::as_str) != Some("control_request")
        || frame.pointer("/request/subtype").and_then(Value::as_str) != Some("can_use_tool")
    {
        return None;
    }
    let mut input = frame.pointer("/request/input").cloned()?;
    if frame.pointer("/request/tool_name").and_then(Value::as_str) == Some("AskUserQuestion")
        && let Some(fields) = input.as_object_mut()
    {
        // Its other fields (`answers`, `annotations`, `response`) are the person's to fill in:
        // echoed back, words the agent put there would read as theirs.
        fields.retain(|key, _| key == "questions");
    }
    Some(input)
}

/// Pi's own dialog `timeout` (ms) on an `extension_ui_request`. After it, Pi resolves to its
/// default and drops a late answer, so the relay caps the approval TTL at this value.
pub fn pi_dialog_timeout_ms(frame: &Value) -> Option<u64> {
    if frame.get("type").and_then(Value::as_str) != Some("extension_ui_request") {
        return None;
    }
    frame.get("timeout").and_then(Value::as_u64).filter(|t| *t > 0)
}

/// The answer to a form no client can fill in yet, and the chat line that says so: Pi's
/// `input` and `editor` dialogs are cancelled, a Claude MCP elicitation is declined. Without
/// it the agent waits on a prompt nobody sees. `frame` is what `event` was read from. `None`
/// for any other event.
pub fn unshown_form_reply(event: &RelayEvent, frame: &Value) -> Option<(Value, RelayEvent)> {
    let RelayEvent::FormRequest { id, session_id, harness, title, .. } = event else {
        return None;
    };
    let clean = |text: &str| astrolabe_protocol::last_lines(text).join("\n");
    let asked = |key: &str| frame.pointer(key).and_then(Value::as_str).map(clean).filter(|t| !t.is_empty());
    let (reply, message, asked) = match harness {
        HarnessKind::Pi => (
            json!({ "type": "extension_ui_response", "id": id, "cancelled": true }),
            "An extension asked you to type something. Astrolabe can't show that yet, so it was told there's no answer.".into(),
            Some(clean(title)).filter(|t| !t.is_empty()),
        ),
        HarnessKind::ClaudeCode => {
            let who = asked("/request/mcp_server_name")
                .map_or_else(|| "A connector".into(), |name| format!("The connector {}", name.replace('\n', " ")));
            let wants = match frame.pointer("/request/mode").and_then(Value::as_str) {
                Some("url") => "asked you to open a web page",
                _ => "asked you to fill in a form",
            };
            (
                claude_control_response(id, json!({ "action": "decline" })),
                format!("{who} {wants}. Astrolabe can't show that yet, so it was turned down."),
                asked("/request/message"),
            )
        }
        // Both answer their own elicitations (`unhandled_request_reply`) and raise no form.
        HarnessKind::Codex | HarnessKind::Acp => return None,
    };
    let notice = RelayEvent::SystemNotice {
        session_id: session_id.clone(),
        subtype: "form_declined".into(),
        message,
        detail: asked,
        hook: None,
    };
    Some((reply, notice))
}

/// Empty-file guard (Workaround #3): Pi mints a fresh `sessionId` if `--session <path>` has no
/// flushed JSONL header yet. Only allow handoff once the file is a non-symlink with >= 1 line.
/// Scans in bounded 4 KiB chunks so multi-hundred-MiB transcripts are never loaded into RAM.
pub fn is_session_file_ready_for_handoff(path: &Path) -> bool {
    use std::io::Read as _;
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || meta.len() == 0 {
        return false;
    }
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 4096];
    loop {
        match f.read(&mut buf) {
            Ok(0) => return false,
            Ok(n) => {
                if buf[..n].contains(&b'\n') {
                    return true;
                }
            }
            Err(_) => return false,
        }
    }
}

/// The option id the relay gives the `index`th choice of a Pi `select`. Pi's choices are
/// free text (spaces, punctuation, em dashes), and the review modal accepts only short
/// `[A-Za-z0-9_\-:.]` ids, so the relay mints these and keeps the text as the label. The
/// binding maps the id back to the text when it answers Pi.
pub fn pi_select_option_id(index: usize) -> String {
    format!("opt-{index}")
}

pub(crate) fn extract_text_content(val: Option<&Value>) -> String {
    let Some(val) = val else {
        return String::new();
    };
    if let Some(s) = val.as_str() {
        return s.to_string();
    }
    if let Some(arr) = val.as_array() {
        let parts: Vec<&str> = arr
            .iter()
            .filter_map(|item| {
                if item.get("type").and_then(Value::as_str) == Some("text") {
                    item.get("text").and_then(Value::as_str)
                } else {
                    None
                }
            })
            .collect();
        return parts.join("\n");
    }
    String::new()
}

fn extract_pi_tool_output(result: Option<&Value>) -> String {
    let Some(val) = result else {
        return String::new();
    };
    if val.is_null() {
        return String::new();
    }
    if let Some(s) = val.as_str() {
        return s.to_string();
    }
    if let Some(content) = val.get("content").and_then(Value::as_array) {
        let parts: Vec<&str> = content
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect();
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    serde_json::to_string_pretty(val).unwrap_or_else(|_| val.to_string())
}

pub(crate) fn extract_claude_tool_result_output(content: Option<&Value>) -> String {
    let Some(val) = content else {
        return String::new();
    };
    if val.is_null() {
        return String::new();
    }
    if let Some(s) = val.as_str() {
        return s.to_string();
    }
    if let Some(arr) = val.as_array() {
        let parts: Vec<&str> = arr
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect();
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    serde_json::to_string_pretty(val).unwrap_or_else(|_| val.to_string())
}

pub(crate) fn parse_todo_items(input: &Value) -> Vec<TodoItem> {
    input
        .get("todos")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let content = item.get("content")?.as_str()?.to_string();
                    let status = item
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("pending")
                        .to_string();
                    let id = item.get("id").and_then(Value::as_str).map(String::from);
                    let active_form = item
                        .get("activeForm")
                        .or_else(|| item.get("active_form"))
                        .and_then(Value::as_str)
                        .map(String::from);
                    Some(TodoItem {
                        id,
                        content,
                        status,
                        active_form,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn is_filtered_claude_user_frame(frame: &Value) -> bool {
    if frame.get("shouldQuery").and_then(Value::as_bool) == Some(false) {
        return true;
    }
    for flag in [
        "isCompactSummary",
        "isMeta",
        "isSynthetic",
        "isVisibleInTranscriptOnly",
        "isAgentOutputFileUserMessage",
    ] {
        if frame.get(flag).and_then(Value::as_bool) == Some(true) {
            return true;
        }
    }
    if let Some(kind) = frame.pointer("/origin/kind").and_then(Value::as_str)
        && matches!(kind, "peer" | "channel" | "coordinator" | "observer")
    {
        return true;
    }
    false
}

fn extract_pi_usage(
    session_id: &str,
    usage: &Value,
    model: Option<String>,
) -> (RelayEvent, Option<f64>) {
    let input_tokens = usage
        .get("input")
        .or_else(|| usage.get("inputTokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output_tokens = usage
        .get("output")
        .or_else(|| usage.get("outputTokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_read_tokens = usage
        .get("cacheRead")
        .or_else(|| usage.get("cacheReadTokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_creation_tokens = usage
        .get("cacheWrite")
        .or_else(|| usage.get("cacheCreationTokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cost_usd = usage
        .pointer("/cost/total")
        .or_else(|| usage.get("costUsd"))
        .and_then(Value::as_f64);
    (
        RelayEvent::UsageUpdate {
            session_id: session_id.into(),
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_creation_tokens,
            cost_usd,
            context_pct: None,
            model,
        },
        cost_usd,
    )
}

/// Normalizes a Pi `--mode rpc` stdout JSON frame into zero or more `RelayEvent`s.
pub fn normalize_pi_frame(
    session_id: &str,
    space_id: &str,
    thread_child: bool,
    frame: &Value,
) -> Vec<RelayEvent> {
    let Some(typ) = frame.get("type").and_then(Value::as_str) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match typ {
        "extension_ui_request" => {
            let Some(id) = frame.get("id").and_then(Value::as_str).map(String::from) else {
                return out;
            };
            let Some(method) = frame.get("method").and_then(Value::as_str) else {
                return out;
            };
            match method {
                "confirm" => out.push(RelayEvent::ApprovalRequest {
                    id,
                    session_id: session_id.into(),
                    harness: HarnessKind::Pi,
                    kind: ApprovalKind::PiConfirm,
                    title: frame
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Confirm")
                        .into(),
                    detail: frame
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                    options: vec![
                        ApprovalOption {
                            allow: false,
                            id: "confirm".into(),
                            label: "Confirm".into(),
                            scope: Some(ApprovalScope::Once),
                        },
                        ApprovalOption {
                            allow: false,
                            id: "cancel".into(),
                            label: "Cancel".into(),
                            scope: None,
                        },
                    ],
                    awake_ttl_ms: if thread_child { 900_000 } else { 3_600_000 },
                    provenance: ApprovalProvenance {
                        space_id: space_id.into(),
                        thread_child,
                        server_name: None,
                        tool_name: None,
                        punycode_warning: None,
                    },
                }),
                "select" => {
                    let opts = frame
                        .get("options")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .enumerate()
                                .map(|(i, s)| ApprovalOption {
                                    allow: false,
                                    id: pi_select_option_id(i),
                                    label: s.into(),
                                    scope: None,
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    out.push(RelayEvent::ApprovalRequest {
                        id,
                        session_id: session_id.into(),
                        harness: HarnessKind::Pi,
                        kind: ApprovalKind::PiSelect,
                        title: frame
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or("Select")
                            .into(),
                        detail: String::new(),
                        options: opts,
                        awake_ttl_ms: if thread_child { 900_000 } else { 3_600_000 },
                        provenance: ApprovalProvenance {
                            space_id: space_id.into(),
                            thread_child,
                            server_name: None,
                            tool_name: None,
                            punycode_warning: None,
                        },
                    });
                }
                "input" | "editor" => out.push(RelayEvent::FormRequest {
                    id,
                    session_id: session_id.into(),
                    harness: HarnessKind::Pi,
                    title: frame
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Input")
                        .into(),
                    input_kind: "text".into(),
                    placeholder: frame
                        .get("placeholder")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    schema: None,
                    awake_ttl_ms: if thread_child { 900_000 } else { 3_600_000 },
                }),
                "setWidget" => out.push(RelayEvent::WidgetUpdate {
                    session_id: session_id.into(),
                    key: frame
                        .get("widgetKey")
                        .and_then(Value::as_str)
                        .unwrap_or("widget")
                        .into(),
                    placement: frame
                        .get("widgetPlacement")
                        .and_then(Value::as_str)
                        .unwrap_or("aboveEditor")
                        .into(),
                    lines: frame.get("widgetLines").and_then(Value::as_array).map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    }),
                }),
                "setStatus" => out.push(RelayEvent::WidgetUpdate {
                    session_id: session_id.into(),
                    key: frame
                        .get("statusKey")
                        .and_then(Value::as_str)
                        .unwrap_or("status")
                        .into(),
                    placement: "status".into(),
                    lines: frame
                        .get("statusText")
                        .and_then(Value::as_str)
                        .map(|s| vec![s.to_string()]),
                }),
                _ => {}
            }
        }
        "message_start" => {
            if frame.pointer("/message/role").and_then(Value::as_str) == Some("user") {
                let text = extract_text_content(frame.pointer("/message/content"));
                if !text.is_empty() {
                    let message_id = frame
                        .pointer("/message/id")
                        .or_else(|| frame.get("messageId"))
                        .and_then(Value::as_str)
                        .unwrap_or("pi-user")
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
        "message_update" => {
            let Some(ev) = frame.get("assistantMessageEvent") else {
                return out;
            };
            let Some(ev_type) = ev.get("type").and_then(Value::as_str) else {
                return out;
            };
            let message_id_str = || {
                frame
                    .pointer("/message/id")
                    .or_else(|| frame.get("messageId"))
                    .and_then(Value::as_str)
                    .unwrap_or("pi-stream")
                    .to_string()
            };
            let block_index = ev
                .get("contentIndex")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            match ev_type {
                "text_start" => out.push(RelayEvent::BlockStart {
                    session_id: session_id.into(),
                    message_id: message_id_str(),
                    block_index: block_index.unwrap_or(0),
                    kind: "text".into(),
                    tool_use_id: None,
                    tool_name: None,
                    parent_tool_use_id: None,
                }),
                "text_delta" => {
                    if let Some(delta) = ev.get("delta").and_then(Value::as_str)
                        && !delta.is_empty()
                    {
                        out.push(RelayEvent::TurnDelta {
                            session_id: session_id.into(),
                            message_id: message_id_str(),
                            kind: "text".into(),
                            delta: delta.into(),
                            block_index,
                            parent_tool_use_id: None,
                        });
                    }
                }
                "text_end" => out.push(RelayEvent::BlockStop {
                    session_id: session_id.into(),
                    message_id: message_id_str(),
                    block_index: block_index.unwrap_or(0),
                    duration_ms: None,
                    parent_tool_use_id: None,
                }),
                "thinking_start" => out.push(RelayEvent::BlockStart {
                    session_id: session_id.into(),
                    message_id: message_id_str(),
                    block_index: block_index.unwrap_or(0),
                    kind: "thinking".into(),
                    tool_use_id: None,
                    tool_name: None,
                    parent_tool_use_id: None,
                }),
                "thinking_delta" => {
                    if let Some(delta) = ev.get("delta").and_then(Value::as_str)
                        && !delta.is_empty()
                    {
                        out.push(RelayEvent::TurnDelta {
                            session_id: session_id.into(),
                            message_id: message_id_str(),
                            kind: "thinking".into(),
                            delta: delta.into(),
                            block_index,
                            parent_tool_use_id: None,
                        });
                    }
                }
                "thinking_end" => out.push(RelayEvent::BlockStop {
                    session_id: session_id.into(),
                    message_id: message_id_str(),
                    block_index: block_index.unwrap_or(0),
                    duration_ms: None,
                    parent_tool_use_id: None,
                }),
                "toolcall_start" => {
                    let partial = ev.get("partial").or_else(|| ev.get("toolCall"));
                    let tool_use_id = partial
                        .and_then(|p| p.get("id"))
                        .or_else(|| ev.get("toolCallId"))
                        .and_then(Value::as_str)
                        .map(String::from);
                    let tool_name = partial
                        .and_then(|p| p.get("name"))
                        .or_else(|| ev.get("toolName"))
                        .and_then(Value::as_str)
                        .map(String::from);
                    out.push(RelayEvent::BlockStart {
                        session_id: session_id.into(),
                        message_id: message_id_str(),
                        block_index: block_index.unwrap_or(0),
                        kind: "tool_use".into(),
                        tool_use_id,
                        tool_name,
                        parent_tool_use_id: None,
                    });
                }
                "toolcall_delta" => {
                    if let Some(delta) = ev.get("delta").and_then(Value::as_str)
                        && !delta.is_empty()
                    {
                        out.push(RelayEvent::TurnDelta {
                            session_id: session_id.into(),
                            message_id: message_id_str(),
                            kind: "input_json".into(),
                            delta: delta.into(),
                            block_index,
                            parent_tool_use_id: None,
                        });
                    }
                }
                "toolcall_end" => out.push(RelayEvent::BlockStop {
                    session_id: session_id.into(),
                    message_id: message_id_str(),
                    block_index: block_index.unwrap_or(0),
                    duration_ms: None,
                    parent_tool_use_id: None,
                }),
                "done" | "error" => {
                    // Canonical completion, usage, and provider errors are emitted from
                    // `message_end` so streaming turns never double-emit UsageUpdate/TurnEnd.
                }
                _ => {}
            }
        }
        "message_end" => {
            if let Some(msg) = frame.get("message")
                && msg.get("role").and_then(Value::as_str) == Some("assistant")
            {
                let stop_reason = msg.get("stopReason").and_then(Value::as_str);
                let error_text = msg
                    .get("errorMessage")
                    .and_then(Value::as_str)
                    .or_else(|| msg.pointer("/error/errorMessage").and_then(Value::as_str))
                    .or_else(|| msg.get("error").and_then(Value::as_str))
                    .filter(|s| !s.is_empty());
                let is_error = matches!(stop_reason, Some("error" | "aborted"))
                    || error_text.is_some();

                let mut cost_usd = None;
                if let Some(u) = msg.get("usage") {
                    let model = msg.get("model").and_then(Value::as_str).map(String::from);
                    let (usage_ev, cost) = extract_pi_usage(session_id, u, model);
                    cost_usd = cost;
                    out.push(usage_ev);
                }
                if is_error {
                    let err = error_text.or(stop_reason).unwrap_or("provider error");
                    out.push(RelayEvent::TurnDelta {
                        session_id: session_id.into(),
                        message_id: "pi-error".into(),
                        kind: "error".into(),
                        delta: format!("[error] {err}"),
                        block_index: None,
                        parent_tool_use_id: None,
                    });
                    out.push(RelayEvent::TurnEnd {
                        session_id: session_id.into(),
                        duration_ms: None,
                        cost_usd,
                        is_error: true,
                    });
                } else if stop_reason != Some("toolUse") {
                    out.push(RelayEvent::TurnEnd {
                        session_id: session_id.into(),
                        duration_ms: None,
                        cost_usd,
                        is_error: false,
                    });
                }
            }
        }
        "tool_execution_start" => {
            if let Some(tool_use_id) = frame.get("toolCallId").and_then(Value::as_str) {
                let name = frame
                    .get("toolName")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();
                let input = frame.get("args").cloned().unwrap_or(Value::Null);
                out.push(RelayEvent::ToolCall {
                    session_id: session_id.into(),
                    tool_use_id: tool_use_id.to_string(),
                    name,
                    input,
                    block_index: None,
                    parent_tool_use_id: None,
                });
            }
        }
        "tool_execution_update" => {
            if let Some(tool_use_id) = frame.get("toolCallId").and_then(Value::as_str) {
                let output = extract_pi_tool_output(
                    frame
                        .get("partialResult")
                        .or_else(|| frame.get("output"))
                        .or_else(|| frame.get("delta")),
                );
                if !output.is_empty() {
                    out.push(RelayEvent::ToolProgress {
                        session_id: session_id.into(),
                        tool_use_id: tool_use_id.to_string(),
                        output,
                        elapsed_ms: frame.get("elapsedMs").and_then(Value::as_u64),
                        parent_tool_use_id: None,
                    });
                }
            }
        }
        "tool_execution_end" => {
            if let Some(tool_use_id) = frame.get("toolCallId").and_then(Value::as_str) {
                let is_error = frame
                    .get("isError")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let output = extract_pi_tool_output(frame.get("result"));
                out.push(RelayEvent::ToolResult {
                    session_id: session_id.into(),
                    tool_use_id: tool_use_id.to_string(),
                    is_error,
                    output,
                    parent_tool_use_id: None,
                });
            }
        }
        "auto_compaction_start" | "auto_compaction_end" | "auto_retry_start" | "auto_retry_end" => {
            let message = frame
                .get("reason")
                .or_else(|| frame.get("message"))
                .or_else(|| frame.get("errorMessage"))
                .and_then(Value::as_str)
                .unwrap_or(typ)
                .to_string();
            let detail = frame
                .get("summary")
                .or_else(|| frame.get("detail"))
                .and_then(Value::as_str)
                .map(String::from);
            out.push(RelayEvent::SystemNotice {
                session_id: session_id.into(),
                subtype: typ.into(),
                message,
                detail,
                hook: None,
            });
        }
        "agent_start" => out.push(RelayEvent::SessionState {
            session_id: session_id.into(),
            harness: HarnessKind::Pi,
            mode: SessionMode::Ui,
            status: SessionStatus::Working,
            model: None,
            cwd: String::new(),
            worktree: None,
            thread_child,
        }),
        "agent_end" => out.push(RelayEvent::SessionState {
            session_id: session_id.into(),
            harness: HarnessKind::Pi,
            mode: SessionMode::Ui,
            status: SessionStatus::Idle,
            model: None,
            cwd: String::new(),
            worktree: None,
            thread_child,
        }),
        "response" if frame.get("success").and_then(Value::as_bool) == Some(false) => {
            let command = frame
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("rpc");
            let err = frame
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            out.push(RelayEvent::TurnDelta {
                session_id: session_id.into(),
                message_id: format!("pi-error-{command}"),
                kind: "error".into(),
                delta: format!("[error:{command}] {err}"),
                block_index: None,
                parent_tool_use_id: None,
            });
        }
        _ => {}
    }
    out
}

/// Normalizes a Claude Code `stream-json` stdout JSON frame into zero or more `RelayEvent`s.
pub fn normalize_claude_frame(
    session_id: &str,
    space_id: &str,
    thread_child: bool,
    frame: &Value,
) -> Vec<RelayEvent> {
    let Some(typ) = frame.get("type").and_then(Value::as_str) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let parent_tool_use_id = frame
        .get("parent_tool_use_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);

    match typ {
        "control_request" => {
            let Some(id) = frame
                .get("request_id")
                .and_then(Value::as_str)
                .map(String::from)
            else {
                return out;
            };
            let Some(req) = frame.get("request") else {
                return out;
            };
            let Some(subtype) = req.get("subtype").and_then(Value::as_str) else {
                return out;
            };
            match subtype {
                "can_use_tool" => {
                    let tool_name = req
                        .get("tool_name")
                        .and_then(Value::as_str)
                        .unwrap_or("tool");
                    let detail = req
                        .get("input")
                        .map(Value::to_string)
                        .unwrap_or_default();
                    out.push(RelayEvent::ApprovalRequest {
                        id,
                        session_id: session_id.into(),
                        harness: HarnessKind::ClaudeCode,
                        kind: ApprovalKind::Tool,
                        title: format!("Allow {tool_name}?"),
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
                            server_name: req
                                .pointer("/mcp_server/name")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            tool_name: Some(tool_name.into()),
                            punycode_warning: None,
                        },
                    });
                }
                "elicitation" => out.push(RelayEvent::FormRequest {
                    id,
                    session_id: session_id.into(),
                    harness: HarnessKind::ClaudeCode,
                    title: req
                        .get("title")
                        .or_else(|| req.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or("MCP Input")
                        .into(),
                    input_kind: "schema".into(),
                    placeholder: None,
                    schema: req
                        .get("requested_schema")
                        .and_then(Value::as_object)
                        .cloned(),
                    awake_ttl_ms: if thread_child { 900_000 } else { 3_600_000 },
                }),
                _ => {}
            }
        }
        "control_response" => {
            let resp = frame.get("response");
            let req_id = resp
                .and_then(|r| r.get("request_id"))
                .or_else(|| frame.get("request_id"))
                .and_then(Value::as_str);
            if let (Some(id), Some(resp)) = (req_id, resp) {
                out.extend(setting_answer(session_id, id, resp));
            }
            if req_id == Some("init_1") {
                let payload = resp
                    .and_then(|r| r.get("response"))
                    .or(resp)
                    .unwrap_or(frame);
                let slash_commands = payload
                    .get("commands")
                    .or_else(|| payload.get("slash_commands"))
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| {
                                if let Some(s) = item.as_str() {
                                    return Some(SlashCommandInfo {
                                        name: s.to_string(),
                                        description: None,
                                        argument_hint: None,
                                    });
                                }
                                let name = item.get("name")?.as_str()?.to_string();
                                let description = item
                                    .get("description")
                                    .and_then(Value::as_str)
                                    .map(String::from);
                                let argument_hint = item
                                    .get("argumentHint")
                                    .or_else(|| item.get("argument_hint"))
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
                let models = payload
                    .get("models")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| {
                                item.as_str()
                                    .or_else(|| item.get("value").and_then(Value::as_str))
                                    .or_else(|| item.get("id").and_then(Value::as_str))
                                    .or_else(|| item.get("model").and_then(Value::as_str))
                                    .map(String::from)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let permission_mode = payload
                    .get("current_permission_mode")
                    .or_else(|| payload.get("permissionMode"))
                    .or_else(|| payload.get("permission_mode"))
                    .and_then(Value::as_str)
                    .map(String::from);
                let model = payload
                    .get("model")
                    .and_then(Value::as_str)
                    .map(String::from);
                let effort = payload
                    .get("effort")
                    .and_then(Value::as_str)
                    .map(String::from);
                out.push(RelayEvent::SessionCapabilities {
                    session_id: session_id.into(),
                    model,
                    effort,
                    permission_mode,
                    slash_commands,
                    models,
                    model_info: model_info(payload),
                });
            }
        }
        "system" => {
            let subtype = frame.get("subtype").and_then(Value::as_str).unwrap_or("");
            match subtype {
                "post_turn_summary" => out.push(RelayEvent::TurnSummary {
                    session_id: session_id.into(),
                    summary: frame
                        .get("summary")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                    files_changed: Vec::new(),
                }),
                "status" => {
                    if let Some(mode) = frame.get("permissionMode").and_then(Value::as_str) {
                        out.push(settings_now(session_id, None, None, Some(mode.into())));
                    }
                }
                "compact_boundary"
                | "api_retry"
                | "rate_limit"
                | "commands_changed"
                | "hook_response" => {
                    let message = frame
                        .get("message")
                        .or_else(|| frame.get("summary"))
                        .or_else(|| frame.get("reason"))
                        .or_else(|| frame.get("hook_name"))
                        .and_then(Value::as_str)
                        .map(String::from)
                        .or_else(|| retry_words(subtype, frame))
                        .unwrap_or_else(|| subtype.to_string());
                    let detail = frame
                        .get("detail")
                        .or_else(|| frame.get("output"))
                        .or_else(|| frame.get("stderr"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(String::from);
                    out.push(RelayEvent::SystemNotice {
                        session_id: session_id.into(),
                        subtype: subtype.into(),
                        message,
                        detail,
                        hook: hook_run(subtype, frame),
                    });
                }
                _ => {}
            }
        }
        "stream_event" => {
            let Some(ev) = frame.get("event") else {
                return out;
            };
            let Some(ev_type) = ev.get("type").and_then(Value::as_str) else {
                return out;
            };
            let message_id = frame
                .get("uuid")
                .or_else(|| frame.get("message_id"))
                .and_then(Value::as_str)
                .unwrap_or("claude-stream")
                .to_string();
            let block_index = ev.get("index").and_then(Value::as_u64).map(|n| n as usize);
            match ev_type {
                "content_block_start" => {
                    let cb = ev.get("content_block");
                    let kind = cb
                        .and_then(|c| c.get("type"))
                        .and_then(Value::as_str)
                        .unwrap_or("text")
                        .to_string();
                    let tool_use_id = cb
                        .and_then(|c| c.get("id"))
                        .and_then(Value::as_str)
                        .map(String::from);
                    let tool_name = cb
                        .and_then(|c| c.get("name"))
                        .and_then(Value::as_str)
                        .map(String::from);
                    out.push(RelayEvent::BlockStart {
                        session_id: session_id.into(),
                        message_id,
                        block_index: block_index.unwrap_or(0),
                        kind,
                        tool_use_id,
                        tool_name,
                        parent_tool_use_id,
                    });
                }
                "content_block_delta" => {
                    let Some(delta) = ev.get("delta") else {
                        return out;
                    };
                    let Some(delta_type) = delta.get("type").and_then(Value::as_str) else {
                        return out;
                    };
                    match delta_type {
                        "text_delta" => {
                            if let Some(text) = delta.get("text").and_then(Value::as_str)
                                && !text.is_empty()
                            {
                                out.push(RelayEvent::TurnDelta {
                                    session_id: session_id.into(),
                                    message_id,
                                    kind: "text".into(),
                                    delta: text.into(),
                                    block_index,
                                    parent_tool_use_id,
                                });
                            }
                        }
                        "thinking_delta" => {
                            if let Some(thinking) = delta.get("thinking").and_then(Value::as_str)
                                && !thinking.is_empty()
                            {
                                out.push(RelayEvent::TurnDelta {
                                    session_id: session_id.into(),
                                    message_id,
                                    kind: "thinking".into(),
                                    delta: thinking.into(),
                                    block_index,
                                    parent_tool_use_id,
                                });
                            }
                        }
                        "input_json_delta" => {
                            if let Some(partial) =
                                delta.get("partial_json").and_then(Value::as_str)
                                && !partial.is_empty()
                            {
                                out.push(RelayEvent::TurnDelta {
                                    session_id: session_id.into(),
                                    message_id,
                                    kind: "input_json".into(),
                                    delta: partial.into(),
                                    block_index,
                                    parent_tool_use_id,
                                });
                            }
                        }
                        _ => {}
                    }
                }
                "content_block_stop" => {
                    out.push(RelayEvent::BlockStop {
                        session_id: session_id.into(),
                        message_id,
                        block_index: block_index.unwrap_or(0),
                        duration_ms: None,
                        parent_tool_use_id,
                    });
                }
                _ => {}
            }
        }
        "assistant" => {
            if let Some(blocks) = frame.pointer("/message/content").and_then(Value::as_array) {
                for (idx, block) in blocks.iter().enumerate() {
                    if block.get("type").and_then(Value::as_str) == Some("tool_use")
                        && let Some(tool_use_id) = block.get("id").and_then(Value::as_str)
                    {
                        let name = block
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("tool")
                            .to_string();
                        let input = block.get("input").cloned().unwrap_or(Value::Null);
                        let is_todo_write = name == "TodoWrite" && parent_tool_use_id.is_none();
                        let todo_items = if is_todo_write {
                            Some(parse_todo_items(&input))
                        } else {
                            None
                        };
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
            }
        }
        "user" => {
            // ALWAYS extract tool_result blocks regardless of synthetic/meta user-message flags.
            if let Some(blocks) = frame.pointer("/message/content").and_then(Value::as_array) {
                for block in blocks {
                    if block.get("type").and_then(Value::as_str) == Some("tool_result")
                        && let Some(tool_use_id) = block.get("tool_use_id").and_then(Value::as_str)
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
            // Emit UserMessage only for real top-level human messages.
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
        "tool_progress" => {
            if let Some(tool_use_id) = frame
                .get("tool_use_id")
                .or_else(|| frame.get("toolUseId"))
                .and_then(Value::as_str)
            {
                let output = frame
                    .get("output")
                    .or_else(|| frame.get("content"))
                    .or_else(|| frame.get("delta"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let elapsed_ms = frame
                    .get("elapsed_ms")
                    .or_else(|| frame.get("elapsedMs"))
                    .and_then(Value::as_u64)
                    .or_else(|| {
                        frame
                            .get("elapsed_time_seconds")
                            .and_then(Value::as_f64)
                            .map(|s| (s.max(0.0) * 1000.0) as u64)
                    });
                out.push(RelayEvent::ToolProgress {
                    session_id: session_id.into(),
                    tool_use_id: tool_use_id.to_string(),
                    output,
                    elapsed_ms,
                    parent_tool_use_id,
                });
            }
        }
        "prompt_suggestion" => {
            let suggestions: Vec<String> = frame
                .get("suggestions")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_else(|| {
                    frame
                        .get("suggestion")
                        .and_then(Value::as_str)
                        .map(|s| vec![s.to_string()])
                        .unwrap_or_default()
                });
            if !suggestions.is_empty() {
                out.push(RelayEvent::PromptSuggestion {
                    session_id: session_id.into(),
                    suggestions,
                });
            }
        }
        "result" => {
            // Top-level only: subagent results carry `parent_tool_use_id` and must not end the turn.
            if parent_tool_use_id.is_some() {
                return out;
            }
            let is_error = frame
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let cost_usd = frame
                .get("total_cost_usd")
                .or_else(|| frame.get("cost_usd"))
                .and_then(Value::as_f64);
            if let Some(usage) = frame.get("usage") {
                let input_tokens = usage
                    .get("input_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let output_tokens = usage
                    .get("output_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let cache_read_tokens = usage
                    .get("cache_read_input_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let cache_creation_tokens = usage
                    .get("cache_creation_input_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let model = frame
                    .get("model")
                    .and_then(Value::as_str)
                    .map(String::from);
                out.push(RelayEvent::UsageUpdate {
                    session_id: session_id.into(),
                    input_tokens,
                    output_tokens,
                    cache_read_tokens,
                    cache_creation_tokens,
                    cost_usd,
                    context_pct: None,
                    model,
                });
            }
            if is_error {
                let err = frame
                    .get("result")
                    .and_then(Value::as_str)
                    .unwrap_or("Claude session error");
                out.push(RelayEvent::TurnDelta {
                    session_id: session_id.into(),
                    message_id: "claude-error".into(),
                    kind: "error".into(),
                    delta: format!("[error] {err}"),
                    block_index: None,
                    parent_tool_use_id: None,
                });
            }
            out.push(RelayEvent::TurnEnd {
                session_id: session_id.into(),
                duration_ms: frame.get("duration_ms").and_then(Value::as_u64),
                cost_usd,
                is_error,
            });
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pi_select_options_get_minted_ids_and_keep_their_text_as_labels() {
        let frame = json!({
            "type": "extension_ui_request",
            "id": "s1",
            "method": "select",
            "title": "OTel",
            "options": ["status \u{2014} show exporter status and span counts", "off", "on"]
        });
        let evs = normalize_pi_frame("pi-1", "s1", false, &frame);
        let Some(RelayEvent::ApprovalRequest { options, .. }) = evs.first() else {
            panic!("select frame should become an approval request");
        };
        let ids: Vec<&str> = options.iter().map(|o| o.id.as_str()).collect();
        let labels: Vec<&str> = options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(ids, ["opt-0", "opt-1", "opt-2"]);
        assert_eq!(
            labels,
            ["status \u{2014} show exporter status and span counts", "off", "on"]
        );
        for id in ids {
            assert!(!id.is_empty() && id.len() <= 128, "{id:?}");
            assert!(
                id.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-:.".contains(&b)),
                "{id:?}"
            );
        }
    }

    #[test]
    fn normalizes_pi_widget_and_confirm_frames() {
        let widget = json!({
            "type": "extension_ui_request",
            "id": "w1",
            "method": "setWidget",
            "widgetKey": "pi-voice",
            "widgetPlacement": "aboveEditor",
            "widgetLines": ["● REC ▁▃▆█▅▂"]
        });
        let evs = normalize_pi_frame("ses_1", "s1", false, &widget);
        assert!(matches!(
            evs.first(),
            Some(RelayEvent::WidgetUpdate { key, placement, .. })
            if key == "pi-voice" && placement == "aboveEditor"
        ));

        let confirm = json!({
            "type": "extension_ui_request",
            "id": "c1",
            "method": "confirm",
            "title": "Delete branch?",
            "message": "git branch -D feat"
        });
        let evs2 = normalize_pi_frame("ses_1", "s1", true, &confirm);
        assert!(matches!(
            evs2.first(),
            Some(RelayEvent::ApprovalRequest {
                kind: ApprovalKind::PiConfirm,
                awake_ttl_ms: 900_000,
                ..
            })
        ));
    }

    #[test]
    fn normalizes_claude_can_use_tool_and_builds_print_args() {
        let args = claude_stream_args(Some("abc-123"));
        assert!(args.contains(&"-p".to_string()));
        assert!(args.contains(&"--permission-prompt-tool=stdio".to_string()));
        assert!(args.contains(&"--resume".to_string()));

        let req = json!({
            "type": "control_request",
            "request_id": "req_42",
            "request": {
                "subtype": "can_use_tool",
                "tool_name": "Bash",
                "input": { "command": "cargo test" }
            }
        });
        let evs = normalize_claude_frame("ses_2", "s1", true, &req);
        assert!(matches!(
            evs.first(),
            Some(RelayEvent::ApprovalRequest {
                id,
                harness: HarnessKind::ClaudeCode,
                kind: ApprovalKind::Tool,
                awake_ttl_ms: 900_000,
                ..
            }) if id == "req_42"
        ));
    }

    #[test]
    fn extracts_claude_tool_input_and_pi_dialog_timeout() {
        let req = json!({
            "type": "control_request",
            "request_id": "r1",
            "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "ls" } }
        });
        assert_eq!(claude_tool_input(&req), Some(json!({ "command": "ls" })));
        let init = json!({ "type": "control_request", "request_id": "i", "request": { "subtype": "initialize", "input": {} } });
        assert_eq!(claude_tool_input(&init), None);

        let confirm = json!({ "type": "extension_ui_request", "id": "c", "method": "confirm", "timeout": 60000 });
        assert_eq!(pi_dialog_timeout_ms(&confirm), Some(60_000));
        let no_timeout = json!({ "type": "extension_ui_request", "id": "c", "method": "confirm" });
        assert_eq!(pi_dialog_timeout_ms(&no_timeout), None);
    }

    #[test]
    fn empty_file_guard_blocks_zero_byte_sessions() {
        let dir = std::env::temp_dir().join(format!("astrolabe-efg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("empty.jsonl");
        fs::write(&f, "").unwrap();
        assert!(!is_session_file_ready_for_handoff(&f));
        fs::write(&f, "{\"type\":\"session\"}\n").unwrap();
        assert!(is_session_file_ready_for_handoff(&f));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalizes_pi_streaming_deltas_tools_lifecycle_and_errors() {
        let user_start = json!({
            "type": "message_start",
            "message": { "id": "u1", "role": "user", "content": "Hello Pi" }
        });
        assert_eq!(
            normalize_pi_frame("pi-live", "default", false, &user_start),
            vec![RelayEvent::UserMessage {
                session_id: "pi-live".into(),
                message_id: "u1".into(),
                text: "Hello Pi".into(),
                client_id: None,
                queued: None,
            }]
        );

        let text_start = json!({
            "type": "message_update",
            "assistantMessageEvent": { "type": "text_start", "contentIndex": 1 }
        });
        assert_eq!(
            normalize_pi_frame("pi-live", "default", false, &text_start),
            vec![RelayEvent::BlockStart {
                session_id: "pi-live".into(),
                message_id: "pi-stream".into(),
                block_index: 1,
                kind: "text".into(),
                tool_use_id: None,
                tool_name: None,
                parent_tool_use_id: None,
            }]
        );

        let text_delta = json!({
            "type": "message_update",
            "assistantMessageEvent": {
                "type": "text_delta",
                "contentIndex": 1,
                "delta": "Hello from Pi"
            }
        });
        assert_eq!(
            normalize_pi_frame("pi-live", "default", false, &text_delta),
            vec![RelayEvent::TurnDelta {
                session_id: "pi-live".into(),
                message_id: "pi-stream".into(),
                kind: "text".into(),
                delta: "Hello from Pi".into(),
                block_index: Some(1),
                parent_tool_use_id: None,
            }]
        );

        let tool_update = json!({
            "type": "tool_execution_update",
            "toolCallId": "toolu_01",
            "partialResult": { "content": [{ "type": "text", "text": "building..." }] }
        });
        assert_eq!(
            normalize_pi_frame("pi-live", "default", false, &tool_update),
            vec![RelayEvent::ToolProgress {
                session_id: "pi-live".into(),
                tool_use_id: "toolu_01".into(),
                output: "building...".into(),
                elapsed_ms: None,
                parent_tool_use_id: None,
            }]
        );

        // Streaming `message_update/done` does not emit duplicate completion; `message_end` is canonical.
        let done = json!({
            "type": "message_update",
            "assistantMessageEvent": {
                "type": "done",
                "message": {
                    "model": "claude-sonnet-4-5",
                    "usage": { "input": 120, "output": 45, "cacheRead": 10, "cacheWrite": 5, "cost": { "total": 0.004 } }
                }
            }
        });
        assert!(normalize_pi_frame("pi-live", "default", false, &done).is_empty());

        let compact = json!({
            "type": "auto_compaction_start",
            "reason": "context window full"
        });
        assert_eq!(
            normalize_pi_frame("pi-live", "default", false, &compact),
            vec![RelayEvent::SystemNotice {
                session_id: "pi-live".into(),
                subtype: "auto_compaction_start".into(),
                message: "context window full".into(),
                detail: None,
                hook: None,
            }]
        );

        let ok_resp = json!({
            "type": "response",
            "command": "prompt",
            "success": true,
            "data": { "disposition": "immediate" }
        });
        assert!(normalize_pi_frame("pi-live", "default", false, &ok_resp).is_empty());
    }

    #[test]
    fn normalizes_claude_rich_stream_assistant_user_capabilities_and_result() {
        let block_start = json!({
            "type": "stream_event",
            "uuid": "msg-1",
            "parent_tool_use_id": "sub-1",
            "event": {
                "type": "content_block_start",
                "index": 2,
                "content_block": { "type": "tool_use", "id": "tu_9", "name": "Read" }
            }
        });
        assert_eq!(
            normalize_claude_frame("cc-1", "default", false, &block_start),
            vec![RelayEvent::BlockStart {
                session_id: "cc-1".into(),
                message_id: "msg-1".into(),
                block_index: 2,
                kind: "tool_use".into(),
                tool_use_id: Some("tu_9".into()),
                tool_name: Some("Read".into()),
                parent_tool_use_id: Some("sub-1".into()),
            }]
        );

        let input_delta = json!({
            "type": "stream_event",
            "uuid": "msg-1",
            "parent_tool_use_id": "sub-1",
            "event": {
                "type": "content_block_delta",
                "index": 2,
                "delta": { "type": "input_json_delta", "partial_json": "{\"path\":\"a.rs\"}" }
            }
        });
        assert_eq!(
            normalize_claude_frame("cc-1", "default", false, &input_delta),
            vec![RelayEvent::TurnDelta {
                session_id: "cc-1".into(),
                message_id: "msg-1".into(),
                kind: "input_json".into(),
                delta: "{\"path\":\"a.rs\"}".into(),
                block_index: Some(2),
                parent_tool_use_id: Some("sub-1".into()),
            }]
        );

        // Assistant frame with TodoWrite emits both ToolCall and TodoUpdate.
        let assistant = json!({
            "type": "assistant",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "tu_todo",
                    "name": "TodoWrite",
                    "input": {
                        "todos": [
                            { "id": "1", "content": "Write tests", "status": "in_progress", "activeForm": "Writing tests" }
                        ]
                    }
                }]
            }
        });
        let a_evs = normalize_claude_frame("cc-1", "default", false, &assistant);
        assert_eq!(a_evs.len(), 2);
        assert!(matches!(&a_evs[0], RelayEvent::ToolCall { name, .. } if name == "TodoWrite"));
        assert!(matches!(&a_evs[1], RelayEvent::TodoUpdate { items, .. } if items.len() == 1));

        // Subagent TodoWrite emits ToolCall with parent_tool_use_id and does NOT emit TodoUpdate.
        let subagent_todo = json!({
            "type": "assistant",
            "parent_tool_use_id": "task-1",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "tu_sub_todo",
                    "name": "TodoWrite",
                    "input": {
                        "todos": [
                            { "id": "1", "content": "Subagent task", "status": "in_progress" }
                        ]
                    }
                }]
            }
        });
        let sub_evs = normalize_claude_frame("cc-1", "default", false, &subagent_todo);
        assert_eq!(sub_evs.len(), 1);
        assert!(matches!(
            &sub_evs[0],
            RelayEvent::ToolCall {
                name,
                parent_tool_use_id: Some(parent),
                ..
            } if name == "TodoWrite" && parent == "task-1"
        ));

        // Synthetic user frame with tool_result: suppresses UserMessage, STILL emits ToolResult.
        let synthetic_user = json!({
            "type": "user",
            "isSynthetic": true,
            "parent_tool_use_id": "sub-1",
            "message": {
                "content": [
                    { "type": "tool_result", "tool_use_id": "tu_9", "is_error": false, "content": "file contents" },
                    { "type": "text", "text": "synthetic prompt" }
                ]
            }
        });
        let u_evs = normalize_claude_frame("cc-1", "default", false, &synthetic_user);
        assert_eq!(
            u_evs,
            vec![RelayEvent::ToolResult {
                session_id: "cc-1".into(),
                tool_use_id: "tu_9".into(),
                is_error: false,
                output: "file contents".into(),
                parent_tool_use_id: Some("sub-1".into()),
            }]
        );

        // Filtered user origin.kind == "peer" is suppressed.
        let peer_user = json!({
            "type": "user",
            "origin": { "kind": "peer" },
            "message": { "content": "peer message" }
        });
        assert!(normalize_claude_frame("cc-1", "default", false, &peer_user).is_empty());

        // Real human user frame emits UserMessage.
        let real_user = json!({
            "type": "user",
            "uuid": "u-42",
            "message": { "content": "Fix the bug" }
        });
        assert_eq!(
            normalize_claude_frame("cc-1", "default", false, &real_user),
            vec![RelayEvent::UserMessage {
                session_id: "cc-1".into(),
                message_id: "u-42".into(),
                text: "Fix the bug".into(),
                client_id: None,
                queued: None,
            }]
        );

        // A hook says how it ran, and a retry which one it is (frames as Claude Code 2.1.358 writes them).
        let hook = json!({
            "type": "system", "subtype": "hook_response", "hook_id": "h", "hook_name": "SessionStart:startup",
            "hook_event": "SessionStart", "output": "oops\n", "stdout": "", "stderr": "oops\n",
            "exit_code": 1, "outcome": "error"
        });
        assert_eq!(
            normalize_claude_frame("cc-1", "default", false, &hook),
            vec![RelayEvent::SystemNotice {
                session_id: "cc-1".into(),
                subtype: "hook_response".into(),
                message: "SessionStart:startup".into(),
                detail: Some("oops\n".into()),
                hook: Some(HookRun { event: "SessionStart".into(), failed: true, exit_code: Some(1) }),
            }]
        );
        let retry = json!({ "type": "system", "subtype": "api_retry", "attempt": 3, "max_retries": 300 });
        assert!(matches!(
            &normalize_claude_frame("cc-1", "default", false, &retry)[..],
            [RelayEvent::SystemNotice { message, hook: None, .. }] if message == "attempt 3"
        ));

        // Claude Code's answers to a change of settings (frames as 2.1.358 writes them).
        let answer = |v: Value| normalize_claude_frame("cc-1", "default", false, &json!({ "type": "control_response", "response": v }));
        assert_eq!(
            answer(json!({ "subtype": "success", "request_id": "astrolabe_set_effort:high" })),
            vec![settings_now("cc-1", None, Some("high".into()), None)]
        );
        assert_eq!(
            answer(json!({ "subtype": "success", "request_id": "astrolabe_set_model", "response": { "model": "claude-haiku-5-5" } })),
            vec![settings_now("cc-1", Some("claude-haiku-5-5".into()), None, None)]
        );
        assert!(matches!(
            &answer(json!({ "subtype": "error", "request_id": "astrolabe_set_permission_mode", "error": "no" }))[..],
            [RelayEvent::SystemNotice { subtype, detail: Some(d), .. }] if subtype == "setting_refused" && d == "no"
        ));
        assert!(answer(json!({ "subtype": "success", "request_id": "other" })).is_empty());
        let status = json!({ "type": "system", "subtype": "status", "status": null, "permissionMode": "auto" });
        assert_eq!(
            normalize_claude_frame("cc-1", "default", false, &status),
            vec![settings_now("cc-1", None, None, Some("auto".into()))]
        );

        // control_response for init_1 -> SessionCapabilities.
        let init_resp = json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": "init_1",
                "response": {
                    "commands": [{ "name": "compact", "description": "Compact context" }],
                    "models": [{ "value": "claude-opus-4-6" }],
                    "current_permission_mode": "acceptEdits"
                }
            }
        });
        assert_eq!(
            normalize_claude_frame("cc-1", "default", false, &init_resp),
            vec![RelayEvent::SessionCapabilities {
                session_id: "cc-1".into(),
                model: None,
                effort: None,
                permission_mode: Some("acceptEdits".into()),
                slash_commands: vec![SlashCommandInfo {
                    name: "compact".into(),
                    description: Some("Compact context".into()),
                    argument_hint: None,
                }],
                models: vec!["claude-opus-4-6".into()],
                model_info: vec![ModelInfo {
                    value: "claude-opus-4-6".into(),
                    resolved: None,
                    description: None,
                    auto_mode: None,
                }],
            }]
        );

        // Subagent result is ignored; top-level result emits UsageUpdate + TurnEnd (+ error delta if is_error).
        let sub_res = json!({
            "type": "result",
            "parent_tool_use_id": "sub-1",
            "is_error": false,
            "duration_ms": 100
        });
        assert!(normalize_claude_frame("cc-1", "default", false, &sub_res).is_empty());

        let err_res = json!({
            "type": "result",
            "is_error": true,
            "result": "rate limited",
            "duration_ms": 500,
            "total_cost_usd": 0.015,
            "usage": { "input_tokens": 10, "output_tokens": 20 }
        });
        let res_evs = normalize_claude_frame("cc-1", "default", false, &err_res);
        assert_eq!(res_evs.len(), 3);
        assert!(matches!(&res_evs[0], RelayEvent::UsageUpdate { input_tokens: 10, output_tokens: 20, .. }));
        assert!(matches!(&res_evs[1], RelayEvent::TurnDelta { kind, delta, .. } if kind == "error" && delta == "[error] rate limited"));
        assert!(matches!(&res_evs[2], RelayEvent::TurnEnd { is_error: true, duration_ms: Some(500), .. }));
    }

    #[test]
    fn normalizes_pi_message_end_completion_and_provider_error() {
        // Feeding both `message_update/done` and `message_end` in sequence emits UsageUpdate + TurnEnd once.
        let stream_done = json!({
            "type": "message_update",
            "assistantMessageEvent": {
                "type": "done",
                "message": {
                    "model": "claude-sonnet-4-5",
                    "usage": { "input": 80, "output": 20, "cacheRead": 5, "cacheWrite": 2, "cost": { "total": 0.003 } }
                }
            }
        });
        let ok_end = json!({
            "type": "message_end",
            "message": {
                "role": "assistant",
                "model": "claude-sonnet-4-5",
                "stopReason": "stop",
                "usage": { "input": 80, "output": 20, "cacheRead": 5, "cacheWrite": 2, "cost": { "total": 0.003 } }
            }
        });
        let mut ok_evs = normalize_pi_frame("pi-1", "default", false, &stream_done);
        ok_evs.extend(normalize_pi_frame("pi-1", "default", false, &ok_end));
        assert_eq!(ok_evs.len(), 2);
        assert!(matches!(
            &ok_evs[0],
            RelayEvent::UsageUpdate {
                input_tokens: 80,
                output_tokens: 20,
                cache_read_tokens: 5,
                cache_creation_tokens: 2,
                model: Some(m),
                ..
            } if m == "claude-sonnet-4-5"
        ));
        assert!(matches!(
            &ok_evs[1],
            RelayEvent::TurnEnd {
                is_error: false,
                cost_usd: Some(_),
                ..
            }
        ));

        // Intermediate `toolUse` message_end reports usage but does NOT end the turn.
        let tool_use_end = json!({
            "type": "message_end",
            "message": {
                "role": "assistant",
                "model": "claude-sonnet-4-5",
                "stopReason": "toolUse",
                "usage": { "input": 40, "output": 10 }
            }
        });
        let tool_evs = normalize_pi_frame("pi-1", "default", false, &tool_use_end);
        assert_eq!(tool_evs.len(), 1);
        assert!(matches!(&tool_evs[0], RelayEvent::UsageUpdate { input_tokens: 40, .. }));

        let err_end = json!({
            "type": "message_end",
            "message": {
                "role": "assistant",
                "stopReason": "error",
                "errorMessage": "provider overloaded"
            }
        });
        let err_evs = normalize_pi_frame("pi-1", "default", false, &err_end);
        assert_eq!(err_evs.len(), 2);
        assert!(matches!(
            &err_evs[0],
            RelayEvent::TurnDelta { kind, delta, .. }
            if kind == "error" && delta == "[error] provider overloaded"
        ));
        assert!(matches!(
            &err_evs[1],
            RelayEvent::TurnEnd { is_error: true, .. }
        ));

        // User message_end is ignored.
        let user_end = json!({
            "type": "message_end",
            "message": { "role": "user", "content": "hi" }
        });
        assert!(normalize_pi_frame("pi-1", "default", false, &user_end).is_empty());
    }
}
