//! FORK(astrolabe-session): Wire contract for `astrolabe-relay`'s `session.sock`.
//!
//! Mirrors `astrolabe-protocol`'s request and frame shapes. Event fields keep app-side names
//! where they differ and accept the relay's names as serde aliases (`kind`/`delta` on
//! `turn.delta`, `status` on `session.state`, `phase` on `handoff.state`). Approval operations (`approve`,
//! `deny`, `answer_form`, `session_new`) are intentionally absent: approvals
//! live exclusively on `operator.sock` via `astrolabe_card` / `astrolabe_modal`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The permission modes the session UI can set, in the order it lists them: the relay's own list
/// (`start_policy.rs`). A person picks one from the menu. Bypass and `dontAsk` are never
/// representable or accepted here.
pub const SAFE_PERMISSION_MODES: [&str; 4] = ["manual", "acceptEdits", "auto", "plan"];

/// Supported reasoning effort levels.
pub const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// Returns true iff `mode` is one of the safe permission modes allowed on `session.sock`.
pub fn is_safe_permission_mode(mode: &str) -> bool {
    SAFE_PERMISSION_MODES.contains(&mode)
}

/// What the relay says about one of a session's models.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub resolved: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default, rename = "autoMode")]
    pub auto_mode: Option<bool>,
}

/// How one Claude Code hook ran.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookRun {
    #[serde(default)]
    pub event: String,
    #[serde(default)]
    pub failed: bool,
    #[serde(default, rename = "exitCode")]
    pub exit_code: Option<i64>,
}

/// Client → Relay NDJSON request on `session.sock`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SessionSocketRequest {
    Subscribe {
        session_id: String,
        #[serde(default, alias = "after_seq")]
        last_seq: u64,
    },
    Send {
        session_id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        behavior: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_id: Option<String>,
    },
    Interrupt {
        session_id: String,
        #[serde(default)]
        cancel_queued: bool,
    },
    Stop {
        session_id: String,
    },
    SetModel {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        model: String,
    },
    SetThinking {
        session_id: String,
        level: String,
    },
    SetEffort {
        session_id: String,
        effort: String,
    },
    SetPermissionMode {
        session_id: String,
        mode: String,
    },
    Handoff {
        session_id: String,
        target: String,
    },
    /// The first line on each connection (CAM-2821): the protocol this app speaks.
    Hello {
        protocol: u32,
    },
}

/// Relay → Client NDJSON frame on `session.sock`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
pub enum SessionSocketFrame {
    Seed {
        session_id: String,
        earliest_seq: u64,
        latest_seq: u64,
        #[serde(default)]
        events: Vec<LoggedEvent>,
    },
    Reseed {
        session_id: String,
        #[serde(default)]
        reason: String,
        earliest_seq: u64,
        latest_seq: u64,
        #[serde(default)]
        events: Vec<LoggedEvent>,
    },
    Live {
        session_id: String,
        seq: u64,
    },
    Event {
        event: LoggedEvent,
    },
    Ack {
        op: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<Value>,
    },
    /// The relay's answer to `hello` (CAM-2821).
    Hello {
        protocol: u32,
        #[serde(default)]
        min_client: u32,
        #[serde(default)]
        relay_version: String,
        #[serde(default)]
        features: Vec<String>,
    },
    Error {
        op: String,
        error: String,
        /// The relay's error code (astrolabe `ErrorCode`), read as a string: a newer relay
        /// may send one this build does not know. Absent from an older relay.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        /// What to do next, shown under the error. Absent from an older relay.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hint: Option<String>,
    },
}

/// One sequenced event recorded in `events.jsonl` and streamed over `session.sock`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoggedEvent {
    pub seq: u64,
    #[serde(default, alias = "tsMs")]
    pub ts_ms: u64,
    #[serde(default, alias = "sessionId")]
    pub session_id: String,
    pub event: RelayEvent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "active_form")]
    pub active_form: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlashCommandInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "argument_hint")]
    pub argument_hint: Option<String>,
}

/// Normalized relay event streamed over `session.sock`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum RelayEvent {
    #[serde(rename = "session.state", rename_all = "camelCase")]
    SessionState {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "status")]
        state: String,
        #[serde(default)]
        harness: Option<String>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
        #[serde(default, alias = "permission_mode")]
        permission_mode: Option<String>,
        #[serde(default)]
        label: Option<String>,
    },

    #[serde(rename = "user.message", rename_all = "camelCase")]
    UserMessage {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "message_id")]
        message_id: String,
        #[serde(default)]
        text: String,
        #[serde(default, alias = "client_id")]
        client_id: Option<String>,
        #[serde(default)]
        queued: bool,
        #[serde(default)]
        behavior: Option<String>,
    },

    #[serde(rename = "block.start", rename_all = "camelCase")]
    BlockStart {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "message_id")]
        message_id: String,
        #[serde(default, alias = "block_index")]
        block_index: usize,
        #[serde(default)]
        kind: String,
        #[serde(default, alias = "tool_use_id")]
        tool_use_id: Option<String>,
        #[serde(default, alias = "tool_name")]
        tool_name: Option<String>,
        #[serde(default, alias = "parent_tool_use_id")]
        parent_tool_use_id: Option<String>,
    },

    #[serde(rename = "block.stop", rename_all = "camelCase")]
    BlockStop {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "message_id")]
        message_id: String,
        #[serde(default, alias = "block_index")]
        block_index: usize,
        #[serde(default, alias = "duration_ms")]
        duration_ms: Option<u64>,
        #[serde(default, alias = "parent_tool_use_id")]
        parent_tool_use_id: Option<String>,
    },

    #[serde(rename = "turn.delta", rename_all = "camelCase")]
    TurnDelta {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "message_id")]
        message_id: Option<String>,
        #[serde(default, alias = "kind")]
        channel: String,
        #[serde(default, alias = "delta")]
        text: String,
        #[serde(default, alias = "block_index")]
        block_index: Option<usize>,
        #[serde(default, alias = "parent_tool_use_id")]
        parent_tool_use_id: Option<String>,
    },

    #[serde(rename = "tool.call", rename_all = "camelCase")]
    ToolCall {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "tool_use_id", alias = "id")]
        tool_use_id: String,
        #[serde(default, alias = "tool_name")]
        name: String,
        #[serde(default)]
        input: Value,
        #[serde(default, alias = "block_index")]
        block_index: Option<usize>,
        #[serde(default, alias = "parent_tool_use_id")]
        parent_tool_use_id: Option<String>,
    },

    #[serde(rename = "tool.progress", rename_all = "camelCase")]
    ToolProgress {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "tool_use_id")]
        tool_use_id: String,
        #[serde(default)]
        output: String,
        #[serde(default, alias = "elapsed_ms")]
        elapsed_ms: Option<u64>,
        #[serde(default, alias = "parent_tool_use_id")]
        parent_tool_use_id: Option<String>,
    },

    #[serde(rename = "tool.result", rename_all = "camelCase")]
    ToolResult {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "tool_use_id", alias = "id")]
        tool_use_id: String,
        #[serde(default)]
        output: String,
        #[serde(default, alias = "is_error")]
        is_error: bool,
        #[serde(default, alias = "duration_ms")]
        duration_ms: Option<u64>,
        #[serde(default, alias = "parent_tool_use_id")]
        parent_tool_use_id: Option<String>,
    },

    #[serde(rename = "approval.request", rename_all = "camelCase")]
    ApprovalRequest {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "approval_id")]
        id: String,
        #[serde(default, alias = "tool_use_id")]
        tool_use_id: Option<String>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        kind: Option<String>,
    },

    #[serde(rename = "approval.resolved", rename_all = "camelCase")]
    ApprovalResolved {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "approval_id")]
        id: String,
        #[serde(default)]
        decision: String,
    },

    #[serde(rename = "approval.refused", rename_all = "camelCase")]
    ApprovalRefused {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "approval_id")]
        id: String,
        #[serde(default)]
        reason: String,
    },

    #[serde(rename = "form.request", rename_all = "camelCase")]
    FormRequest {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default)]
        id: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default, alias = "input_kind")]
        input_kind: Option<String>,
    },

    #[serde(rename = "widget.update", rename_all = "camelCase")]
    WidgetUpdate {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default)]
        id: String,
        #[serde(default)]
        data: Value,
    },

    #[serde(rename = "usage.update", rename_all = "camelCase")]
    UsageUpdate {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "input_tokens")]
        input_tokens: u64,
        #[serde(default, alias = "output_tokens")]
        output_tokens: u64,
        #[serde(default, alias = "cache_read_tokens")]
        cache_read_tokens: u64,
        #[serde(default, alias = "cache_creation_tokens")]
        cache_creation_tokens: u64,
        #[serde(default, alias = "cost_usd")]
        cost_usd: Option<f64>,
        #[serde(default, alias = "context_pct")]
        context_pct: Option<f32>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default, alias = "parent_tool_use_id")]
        parent_tool_use_id: Option<String>,
    },

    #[serde(rename = "todo.update", rename_all = "camelCase")]
    TodoUpdate {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default)]
        items: Vec<TodoItem>,
    },

    #[serde(rename = "system.notice", rename_all = "camelCase")]
    SystemNotice {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default)]
        subtype: String,
        #[serde(default)]
        message: String,
        #[serde(default)]
        detail: Option<String>,
        /// How the hook ran, on a `hook_response`. A relay from before it sends none.
        #[serde(default)]
        hook: Option<HookRun>,
    },

    #[serde(rename = "session.capabilities", rename_all = "camelCase")]
    SessionCapabilities {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
        #[serde(default, alias = "permission_mode")]
        permission_mode: Option<String>,
        #[serde(default, alias = "slash_commands")]
        slash_commands: Vec<SlashCommandInfo>,
        #[serde(default)]
        models: Vec<String>,
        /// A relay from before it sends none.
        #[serde(default, rename = "modelInfo")]
        model_info: Vec<ModelInfo>,
    },

    #[serde(rename = "prompt.suggestion", rename_all = "camelCase")]
    PromptSuggestion {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default)]
        suggestions: Vec<String>,
    },

    #[serde(rename = "turn.summary", rename_all = "camelCase")]
    TurnSummary {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default)]
        summary: String,
    },

    #[serde(rename = "turn.end", rename_all = "camelCase")]
    TurnEnd {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default, alias = "duration_ms")]
        duration_ms: Option<u64>,
        #[serde(default, alias = "cost_usd")]
        cost_usd: Option<f64>,
        #[serde(default, alias = "is_error")]
        is_error: bool,
        #[serde(default, alias = "parent_tool_use_id")]
        parent_tool_use_id: Option<String>,
    },

    #[serde(rename = "handoff.state", rename_all = "camelCase")]
    HandoffState {
        #[serde(default, alias = "session_id")]
        session_id: String,
        #[serde(default)]
        target: String,
        #[serde(default, alias = "phase")]
        status: String,
    },

    /// Forward-compatible fallback for unrecognized relay event types.
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_socket_requests_serialize_with_exact_op_tags() {
        let sub = SessionSocketRequest::Subscribe { session_id: "s1".into(), last_seq: 42 };
        assert_eq!(serde_json::to_value(&sub).unwrap(), serde_json::json!({"op": "subscribe", "session_id": "s1", "last_seq": 42}));
        let sub_alias: SessionSocketRequest =
            serde_json::from_str(r#"{"op":"subscribe","session_id":"s1","after_seq":42}"#).unwrap();
        assert_eq!(sub_alias, sub);

        let send = SessionSocketRequest::Send {
            session_id: "s1".into(),
            text: "hi".into(),
            behavior: Some("steer".into()),
            client_id: Some("c1".into()),
        };
        assert_eq!(
            serde_json::to_value(&send).unwrap(),
            serde_json::json!({"op": "send", "session_id": "s1", "text": "hi", "behavior": "steer", "client_id": "c1"})
        );

        let mode = SessionSocketRequest::SetPermissionMode { session_id: "s1".into(), mode: "plan".into() };
        assert_eq!(serde_json::to_value(&mode).unwrap(), serde_json::json!({"op": "set_permission_mode", "session_id": "s1", "mode": "plan"}));
    }

    #[test]
    fn relay_field_names_parse() {
        // Shapes as `astrolabe-protocol` serializes them (camelCase, relay field names).
        let delta: RelayEvent = serde_json::from_str(
            r#"{"type":"turn.delta","sessionId":"cc-1","messageId":"m-1","kind":"text","delta":"hi","blockIndex":0}"#,
        )
        .unwrap();
        match delta {
            RelayEvent::TurnDelta { channel, text, .. } => {
                assert_eq!(channel, "text");
                assert_eq!(text, "hi");
            }
            other => panic!("unexpected {other:?}"),
        }
        let state: RelayEvent = serde_json::from_str(
            r#"{"type":"session.state","sessionId":"cc-1","harness":"claude-code","mode":"pane","status":"working","cwd":"/tmp"}"#,
        )
        .unwrap();
        match state {
            RelayEvent::SessionState { state, .. } => assert_eq!(state, "working"),
            other => panic!("unexpected {other:?}"),
        }
        let handoff: RelayEvent =
            serde_json::from_str(r#"{"type":"handoff.state","sessionId":"cc-1","target":"terminal","phase":"done"}"#).unwrap();
        match handoff {
            RelayEvent::HandoffState { status, .. } => assert_eq!(status, "done"),
            other => panic!("unexpected {other:?}"),
        }
    }

    /// Drift test against the relay. `astrolabe/tests/fixtures/relay-events.jsonl` holds one
    /// sample of every event the relay sends, every optional field set (the relay's own test
    /// keeps it current). Each sample must parse into a known variant, and each field it carries
    /// must come back out of this copy with the same value, unless `RENAMED` or `IGNORED` names
    /// it. A field or event the relay adds and this copy drops fails here. It covers events
    /// only, relay to app: a field only this copy reads, and the request shapes, are not checked.
    #[test]
    fn relay_events_fixture_matches_this_copy() {
        const FIXTURE: &str =
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/astrolabe/tests/fixtures/relay-events.jsonl"));
        // (event type, relay field, this copy's field), where this copy keeps its own name.
        const RENAMED: &[(&str, &str, &str)] = &[
            ("session.state", "status", "state"),
            ("turn.delta", "kind", "channel"),
            ("turn.delta", "delta", "text"),
            ("handoff.state", "phase", "status"),
        ];
        // (event type, relay field) this copy does not read. Drop a row when the pane starts
        // using that field.
        const IGNORED: &[(&str, &str)] = &[
            // Session facts the Chat pane does not draw.
            ("session.state", "mode"),
            ("session.state", "threadChild"),
            ("session.state", "worktree"),
            // Approvals are answered from `state.json` over `operator.sock` (`astrolabe_card`),
            // so the stream's copy only marks that one is pending or done.
            ("approval.request", "awakeTtlMs"),
            ("approval.request", "detail"),
            ("approval.request", "harness"),
            ("approval.request", "options"),
            ("approval.request", "provenance"),
            ("approval.resolved", "harness"),
            ("approval.resolved", "optionId"),
            ("approval.resolved", "peerPid"),
            ("approval.resolved", "resolvedBy"),
            ("approval.resolved", "scope"),
            ("approval.refused", "field"),
            ("approval.refused", "peerPid"),
            ("form.request", "awakeTtlMs"),
            ("form.request", "harness"),
            ("form.request", "placeholder"),
            ("form.request", "schema"),
            // Not drawn yet.
            ("widget.update", "key"),
            ("widget.update", "lines"),
            ("widget.update", "placement"),
            ("turn.summary", "filesChanged"),
            ("handoff.state", "elapsedMs"),
        ];

        fn norm(key: &str) -> String {
            key.chars().filter(|c| *c != '_').flat_map(char::to_lowercase).collect()
        }
        // Object keys compared case- and underscore-blind, so `active_form` meets `activeForm`.
        fn canon(v: &Value) -> Value {
            match v {
                Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (norm(k), canon(v))).collect()),
                Value::Array(a) => Value::Array(a.iter().map(canon).collect()),
                Value::Number(n) => serde_json::json!(n.as_f64()),
                other => other.clone(),
            }
        }

        let mut problems = Vec::new();
        let mut seen: Vec<(String, String)> = Vec::new();
        for line in FIXTURE.lines().filter(|l| !l.trim().is_empty()) {
            let relay: Value = serde_json::from_str(line).expect("fixture line is JSON");
            let ty = relay["type"].as_str().expect("fixture line has a type").to_string();
            let parsed: RelayEvent = match serde_json::from_str(line) {
                Ok(e) => e,
                Err(err) => {
                    problems.push(format!("{ty}: does not parse: {err}"));
                    continue;
                }
            };
            if parsed == RelayEvent::Unknown {
                problems.push(format!("{ty}: this copy has no variant for it"));
                continue;
            }
            let ours = canon(&serde_json::to_value(&parsed).unwrap());
            for (key, value) in relay.as_object().unwrap() {
                seen.push((ty.clone(), key.clone()));
                if key == "type" {
                    continue;
                }
                if IGNORED.contains(&(ty.as_str(), key.as_str())) {
                    if ours.get(&norm(key)).is_some() {
                        problems.push(format!("{ty}: `{key}` is read now; drop its IGNORED row"));
                    }
                    continue;
                }
                let ours_key = RENAMED
                    .iter()
                    .find(|(t, k, _)| *t == ty && *k == key)
                    .map_or_else(|| norm(key), |(_, _, mine)| norm(mine));
                match ours.get(&ours_key) {
                    None => problems.push(format!("{ty}: drops `{key}`")),
                    Some(got) if *got != canon(value) => {
                        problems.push(format!("{ty}: `{key}` reads as {got}, relay sent {}", canon(value)))
                    }
                    Some(_) => {}
                }
            }
        }
        let known = |t: &str, k: &str| seen.iter().any(|(st, sk)| st == t && sk == k);
        for (t, k) in IGNORED {
            if !known(t, k) {
                problems.push(format!("IGNORED row ({t}, {k}): the relay no longer sends it"));
            }
        }
        for (t, k, _) in RENAMED {
            if !known(t, k) {
                problems.push(format!("RENAMED row ({t}, {k}): the relay no longer sends it"));
            }
        }
        assert!(
            problems.is_empty(),
            "this copy disagrees with the relay's events (read the field, or list it in RENAMED or IGNORED):\n{}",
            problems.join("\n")
        );
    }

    #[test]
    fn permission_mode_guard_rejects_bypass_modes() {
        for safe in SAFE_PERMISSION_MODES {
            assert!(is_safe_permission_mode(safe));
        }
        for unsafe_mode in ["bypassPermissions", "dontAsk", "yolo", "read-only", ""] {
            assert!(!is_safe_permission_mode(unsafe_mode));
        }
    }

    #[test]
    fn unknown_relay_event_deserializes_gracefully() {
        let json = r#"{"frame":"event","event":{"seq":1,"ts_ms":100,"session_id":"s1","event":{"type":"future.event","foo":1}}}"#;
        let frame: SessionSocketFrame = serde_json::from_str(json).unwrap();
        match frame {
            SessionSocketFrame::Event { event } => assert_eq!(event.event, RelayEvent::Unknown),
            other => panic!("unexpected frame: {other:?}"),
        }
    }
}
