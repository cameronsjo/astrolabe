//! `tests/fixtures/relay-events.jsonl` holds one sample of every `RelayEvent`, with every
//! optional field set. The app keeps its own lenient copy of these types
//! (`src/fork/astrolabe_session/protocol.rs` in the app repo) and its drift test reads this
//! file, so a field or event the relay adds and the app drops fails there.
//!
//! Refresh the file after changing `RelayEvent`:
//! `UPDATE_FIXTURES=1 cargo test -p astrolabe-protocol --test relay_events_fixture`

use astrolabe_protocol::*;
use serde_json::{Map, json};
use std::path::PathBuf;

/// Every variant, named by its wire tag. No wildcard arm: a new variant fails to compile here
/// until it is named.
fn tag(e: &RelayEvent) -> &'static str {
    match e {
        RelayEvent::SessionState { .. } => "session.state",
        RelayEvent::TurnDelta { .. } => "turn.delta",
        RelayEvent::ToolCall { .. } => "tool.call",
        RelayEvent::ToolResult { .. } => "tool.result",
        RelayEvent::UserMessage { .. } => "user.message",
        RelayEvent::BlockStart { .. } => "block.start",
        RelayEvent::BlockStop { .. } => "block.stop",
        RelayEvent::ToolProgress { .. } => "tool.progress",
        RelayEvent::UsageUpdate { .. } => "usage.update",
        RelayEvent::TodoUpdate { .. } => "todo.update",
        RelayEvent::SystemNotice { .. } => "system.notice",
        RelayEvent::SessionCapabilities { .. } => "session.capabilities",
        RelayEvent::PromptSuggestion { .. } => "prompt.suggestion",
        RelayEvent::TurnEnd { .. } => "turn.end",
        RelayEvent::ApprovalRequest { .. } => "approval.request",
        RelayEvent::ApprovalResolved { .. } => "approval.resolved",
        RelayEvent::ApprovalRefused { .. } => "approval.refused",
        RelayEvent::FormRequest { .. } => "form.request",
        RelayEvent::WidgetUpdate { .. } => "widget.update",
        RelayEvent::TurnSummary { .. } => "turn.summary",
        RelayEvent::HandoffState { .. } => "handoff.state",
    }
}

fn s(v: &str) -> String {
    v.to_string()
}

fn samples() -> Vec<RelayEvent> {
    let sid = s("cc-1");
    let mut schema = Map::new();
    schema.insert(s("type"), json!("string"));
    vec![
        RelayEvent::SessionState {
            session_id: sid.clone(),
            harness: HarnessKind::ClaudeCode,
            mode: SessionMode::Ui,
            status: SessionStatus::Working,
            model: Some(s("opus")),
            cwd: s("/work/app"),
            worktree: Some(s("/work/app-wt")),
            thread_child: true,
        },
        RelayEvent::TurnDelta {
            session_id: sid.clone(),
            message_id: s("m-1"),
            kind: s("text"),
            delta: s("hello"),
            block_index: Some(0),
            parent_tool_use_id: Some(s("tu-0")),
        },
        RelayEvent::ToolCall {
            session_id: sid.clone(),
            tool_use_id: s("tu-1"),
            name: s("Bash"),
            input: json!({"command": "ls"}),
            block_index: Some(1),
            parent_tool_use_id: Some(s("tu-0")),
        },
        RelayEvent::ToolResult {
            session_id: sid.clone(),
            tool_use_id: s("tu-1"),
            is_error: true,
            output: s("ok"),
            parent_tool_use_id: Some(s("tu-0")),
        },
        RelayEvent::UserMessage {
            session_id: sid.clone(),
            message_id: s("m-0"),
            text: s("hi"),
            client_id: Some(s("c-1")),
            queued: Some(true),
        },
        RelayEvent::BlockStart {
            session_id: sid.clone(),
            message_id: s("m-1"),
            block_index: 1,
            kind: s("tool_use"),
            tool_use_id: Some(s("tu-1")),
            tool_name: Some(s("Bash")),
            parent_tool_use_id: Some(s("tu-0")),
        },
        RelayEvent::BlockStop {
            session_id: sid.clone(),
            message_id: s("m-1"),
            block_index: 1,
            duration_ms: Some(120),
            parent_tool_use_id: Some(s("tu-0")),
        },
        RelayEvent::ToolProgress {
            session_id: sid.clone(),
            tool_use_id: s("tu-1"),
            output: s("partial"),
            elapsed_ms: Some(50),
            parent_tool_use_id: Some(s("tu-0")),
        },
        RelayEvent::UsageUpdate {
            session_id: sid.clone(),
            input_tokens: 10,
            output_tokens: 20,
            cache_read_tokens: 30,
            cache_creation_tokens: 40,
            cost_usd: Some(0.5),
            context_pct: Some(12.5),
            model: Some(s("opus")),
        },
        RelayEvent::TodoUpdate {
            session_id: sid.clone(),
            items: vec![TodoItem {
                id: Some(s("t-1")),
                content: s("write tests"),
                status: s("in_progress"),
                active_form: Some(s("Writing tests")),
            }],
        },
        RelayEvent::SystemNotice {
            session_id: sid.clone(),
            subtype: s("compact"),
            message: s("compacted"),
            detail: Some(s("saved 10k tokens")),
            hook: Some(HookRun { event: s("SessionStart"), failed: true, exit_code: Some(1) }),
        },
        RelayEvent::SessionCapabilities {
            session_id: sid.clone(),
            model: Some(s("opus")),
            effort: Some(s("high")),
            permission_mode: Some(s("plan")),
            slash_commands: vec![SlashCommandInfo {
                name: s("review"),
                description: Some(s("Review the diff")),
                argument_hint: Some(s("[target]")),
            }],
            models: vec![s("opus"), s("sonnet")],
            model_info: vec![ModelInfo {
                value: s("opus"),
                resolved: Some(s("claude-opus-5-6")),
                description: Some(s("Opus 5.6 · For complex work")),
                auto_mode: Some(true),
            }],
        },
        RelayEvent::PromptSuggestion { session_id: sid.clone(), suggestions: vec![s("run the tests")] },
        RelayEvent::TurnEnd { session_id: sid.clone(), duration_ms: Some(900), cost_usd: Some(0.25), is_error: true },
        RelayEvent::ApprovalRequest {
            id: s("ap-1"),
            session_id: sid.clone(),
            harness: HarnessKind::ClaudeCode,
            kind: ApprovalKind::Tool,
            title: s("Run Bash?"),
            detail: s("ls"),
            options: vec![ApprovalOption { id: s("allow"), label: s("Allow"), scope: Some(ApprovalScope::Once), allow: false }],
            awake_ttl_ms: 60000,
            provenance: ApprovalProvenance {
                space_id: s("demo"),
                thread_child: true,
                server_name: Some(s("files")),
                tool_name: Some(s("Bash")),
                punycode_warning: Some(s("xn--")),
            },
        },
        RelayEvent::ApprovalResolved {
            id: s("ap-1"),
            decision: s("allow"),
            resolved_by: ResolvedBy::Operator,
            session_id: sid.clone(),
            harness: ApprovalHarness::ClaudeCode,
            peer_pid: Some(4242),
            option_id: Some(s("allow")),
            scope: Some(ApprovalScope::Session),
        },
        RelayEvent::ApprovalRefused { approval_id: s("ap-1"), reason: s("stale"), field: s("cwd"), peer_pid: 4242 },
        RelayEvent::FormRequest {
            id: s("f-1"),
            session_id: sid.clone(),
            harness: HarnessKind::Pi,
            title: s("Name?"),
            input_kind: s("text"),
            placeholder: Some(s("name")),
            schema: Some(schema),
            awake_ttl_ms: 60000,
        },
        RelayEvent::WidgetUpdate {
            session_id: sid.clone(),
            key: s("status"),
            placement: s("footer"),
            lines: Some(vec![s("line")]),
        },
        RelayEvent::TurnSummary { session_id: sid.clone(), summary: s("did it"), files_changed: vec![s("a.rs")] },
        RelayEvent::HandoffState { session_id: sid, target: s("terminal"), phase: s("done"), elapsed_ms: Some(10) },
    ]
}

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/relay-events.jsonl")
}

fn render() -> String {
    let mut out = String::new();
    for e in samples() {
        out.push_str(&serde_json::to_string(&e).expect("serializes"));
        out.push('\n');
    }
    out
}

/// Every wire tag serde knows, read from its "unknown variant" error, which lists them all.
fn all_tags() -> Vec<String> {
    let err = serde_json::from_str::<RelayEvent>(r#"{"type":"no.such.event"}"#).unwrap_err().to_string();
    let list = err.split("expected one of").nth(1).expect("serde lists the variants");
    list.split('`').skip(1).step_by(2).map(str::to_string).collect()
}

#[test]
fn every_variant_has_a_sample() {
    let mut tags: Vec<String> = Vec::new();
    for e in samples() {
        let wire = serde_json::to_value(&e).unwrap()["type"].as_str().unwrap().to_string();
        assert_eq!(tag(&e), wire, "`tag` names {wire} wrong");
        tags.push(wire);
    }
    tags.sort_unstable();
    let n = tags.len();
    tags.dedup();
    assert_eq!(tags.len(), n, "two samples share a variant");
    let mut want = all_tags();
    want.sort_unstable();
    assert_eq!(tags, want, "add a sample for each RelayEvent variant");
}

#[test]
fn samples_round_trip() {
    for e in samples() {
        let text = serde_json::to_string(&e).unwrap();
        let back: RelayEvent = serde_json::from_str(&text).unwrap();
        assert_eq!(back, e, "{text}");
    }
}

#[test]
fn fixture_is_current() {
    let want = render();
    let path = fixture_path();
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, &want).expect("write fixture");
        return;
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        have == want,
        "{} is out of date. Run: UPDATE_FIXTURES=1 cargo test -p astrolabe-protocol --test relay_events_fixture",
        path.display()
    );
}
