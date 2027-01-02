pub mod context;
pub mod desk;
pub mod study_store;

pub use context::{
    ActivationState, BlockKind, CONTEXT_SCHEMA_VERSION, CONTEXT_TRUST_BOUNDARY_NOTE,
    CompileRequest, CompiledBlock, CompiledContext, ContextCapabilities, ContextValidationError,
    ExcludedItem, ExclusionReason, InstructionLayer, LegacyStudyInputs, MAX_CONTEXT_NOTE_BYTES,
    MAX_MEMORY_BYTES, MAX_MEMORY_RECORDS, MAX_MEMORY_TEXT_BYTES, MAX_MODEL_SHIM_BYTES,
    MAX_OPERATOR_PROFILE_BYTES, MAX_PROJECT_INSTRUCTIONS_BYTES, MAX_SCOPE_GLOB_BYTES,
    MAX_SCOPE_GLOBS, MAX_SKILL_DESCRIPTION_BYTES, MAX_SKILLS_BYTES, MAX_SPACE_CHARTER_BYTES,
    MAX_TOTAL_ENVELOPE_BYTES, MemoryAuthor, MemoryAuthorType, MemoryEvidence, MemoryKind,
    MemoryPriority, MemoryRecord, MemoryScope, MemoryStatus, ObservedInstructionFile,
    PinnedInstructionFile, SkillActivation, SkillActivationMode, SkillFileRef, SkillInput,
    SkillManifest, UntrustedBlock, compile_context, compile_context_detailed,
    contains_secret_shape, glob_matches, sha256_prefixed, validate_relative_slug,
    validate_scope_glob, validate_scope_globs,
};

pub use desk::{
    DIGEST_VERSION_V1, DeskActionAttributes, DeskEvaluation, DeskItemKind, DeskItemStatus,
    HumanFloorReason, StandingRule, StandingRuleState, canonical_json_bytes, classify_human_floor,
    compute_input_digest, evaluate_desk_action, is_valid_sha256_digest, normalize_action_kind,
};
pub use study_store::{
    CompositeKey, FolioSummary, NodeHealth, OUTBOX_MAX_ENTRIES, OUTBOX_MAX_FILE_BYTES,
    OUTBOX_MAX_TEXT_BYTES, Outbox, OutboxEntry, OutboxStatus, SearchDocKind, SearchHit,
    StudyProfile, StudyStore,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HarnessKind {
    /// Serialized `claude-code`; `session_new` also accepts `claude`.
    #[serde(alias = "claude")]
    ClaudeCode,
    Pi,
    /// Codex App Server (`codex app-server --listen stdio://`).
    Codex,
    /// Agent Client Protocol v1 over stdio (`agy`, `gemini`, `claude-agent-acp`, `codex-acp`, `pi-acp`, `opencode`).
    Acp,
}

/// The harness an approval item names (`NeedsYouItem::harness`, `approval.resolved`): every
/// [`HarnessKind`] the relay runs, plus agents that only reach it through `hook.sock`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalHarness {
    ClaudeCode,
    Pi,
    /// A Codex App Server or Codex CLI `PermissionRequest` hook item.
    Codex,
    /// An ACP client session (`session/request_permission`).
    Acp,
}

impl From<HarnessKind> for ApprovalHarness {
    fn from(h: HarnessKind) -> Self {
        match h {
            HarnessKind::ClaudeCode => Self::ClaudeCode,
            HarnessKind::Pi => Self::Pi,
            HarnessKind::Codex => Self::Codex,
            HarnessKind::Acp => Self::Acp,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionMode {
    Ui,
    Terminal,
    Detached,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionStatus {
    Working,
    Blocked,
    Done,
    Idle,
}

/// How far a relay session got, as `sessions.json` records it and `state.json` shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionPhase {
    /// Spawn requested; the child has not answered yet.
    Starting,
    Idle,
    Working,
    /// Waiting on an approval.
    Blocked,
    Done,
    /// The child exited, was killed, failed to spawn, or the relay restarted.
    Exited,
}

impl From<SessionStatus> for SessionPhase {
    fn from(s: SessionStatus) -> Self {
        match s {
            SessionStatus::Working => Self::Working,
            SessionStatus::Blocked => Self::Blocked,
            SessionStatus::Done => Self::Done,
            SessionStatus::Idle => Self::Idle,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    Tool,
    PiConfirm,
    PiSelect,
    TerminalApproval,
    Egress,
    UrlOpen,
    Factory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalScope {
    Once,
    Session,
    Space,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalOption {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<ApprovalScope>,
    /// In `state.json`: the relay answers this option as allow. Set only in the snapshot,
    /// from the same rule the relay answers with, so a client draws Approve from it instead
    /// of guessing from `scope` and the kind. Read only when [`StateSnapshot::option_allow`]
    /// is true; absent means false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalProvenance {
    pub space_id: String,
    pub thread_child: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub punycode_warning: Option<String>,
}

/// Who or what resolved a pending approval. Every non-`Operator` outcome is a deny.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolvedBy {
    /// The approver (the herdr-app GUI) answered and the frame reached the harness.
    Operator,
    /// The awake TTL elapsed; a deny frame was written.
    Timeout,
    /// The harness child exited or was killed while the approval was pending.
    ChildExit,
    /// The operator answered but the frame could not be delivered; recorded as deny.
    WriteFailed,
    /// The requester stopped waiting before an answer. An egress requester that closed its
    /// connection is recorded as deny; a hook's, or a request Claude Code withdrew, as none.
    RequesterGone,
    /// The operator answered and the writer had started the frame, but no write outcome
    /// came within the relay's claimed-write limit. The harness may or may not have read it;
    /// the operator's decision is recorded.
    DeliveryUnknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkPosture {
    Off,
    PkgMgrs,
    Allowlist,
    All,
    /// The relay has no trustworthy source for the posture. The app shows it as unknown,
    /// never as `Off`.
    Unknown,
}

/// One model a session can switch to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// The name a switch is asked for by: an alias such as `opus`, or a full model id.
    pub value: String,
    /// The full id the alias stands for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether the `auto` permission mode works with it; absent when the harness doesn't say.
    #[serde(rename = "autoMode", default, skip_serializing_if = "Option::is_none")]
    pub auto_mode: Option<bool>,
}

/// How one Claude Code hook ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookRun {
    /// The hook event, such as `SessionStart`.
    pub event: String,
    /// Whether it ended in an error, as Claude Code reports it.
    pub failed: bool,
    #[serde(rename = "exitCode", default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
}

/// Server -> Client normalized WebSocket events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayEvent {
    #[serde(rename = "session.state")]
    SessionState {
        #[serde(rename = "sessionId")]
        session_id: String,
        harness: HarnessKind,
        mode: SessionMode,
        status: SessionStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        cwd: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        worktree: Option<String>,
        #[serde(rename = "threadChild", default)]
        thread_child: bool,
    },
    #[serde(rename = "turn.delta")]
    TurnDelta {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "messageId")]
        message_id: String,
        kind: String,
        delta: String,
        #[serde(rename = "blockIndex", default, skip_serializing_if = "Option::is_none")]
        block_index: Option<usize>,
        #[serde(
            rename = "parentToolUseId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        parent_tool_use_id: Option<String>,
    },
    #[serde(rename = "tool.call")]
    ToolCall {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "toolUseId")]
        tool_use_id: String,
        name: String,
        input: Value,
        #[serde(rename = "blockIndex", default, skip_serializing_if = "Option::is_none")]
        block_index: Option<usize>,
        #[serde(
            rename = "parentToolUseId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        parent_tool_use_id: Option<String>,
    },
    #[serde(rename = "tool.result")]
    ToolResult {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "toolUseId")]
        tool_use_id: String,
        #[serde(rename = "isError")]
        is_error: bool,
        output: String,
        #[serde(
            rename = "parentToolUseId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        parent_tool_use_id: Option<String>,
    },
    #[serde(rename = "user.message")]
    UserMessage {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "messageId")]
        message_id: String,
        text: String,
        #[serde(rename = "clientId", default, skip_serializing_if = "Option::is_none")]
        client_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queued: Option<bool>,
    },
    #[serde(rename = "block.start")]
    BlockStart {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "blockIndex")]
        block_index: usize,
        kind: String,
        #[serde(rename = "toolUseId", default, skip_serializing_if = "Option::is_none")]
        tool_use_id: Option<String>,
        #[serde(rename = "toolName", default, skip_serializing_if = "Option::is_none")]
        tool_name: Option<String>,
        #[serde(
            rename = "parentToolUseId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        parent_tool_use_id: Option<String>,
    },
    #[serde(rename = "block.stop")]
    BlockStop {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "blockIndex")]
        block_index: usize,
        #[serde(
            rename = "durationMs",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        duration_ms: Option<u64>,
        #[serde(
            rename = "parentToolUseId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        parent_tool_use_id: Option<String>,
    },
    #[serde(rename = "tool.progress")]
    ToolProgress {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "toolUseId")]
        tool_use_id: String,
        output: String,
        #[serde(
            rename = "elapsedMs",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        elapsed_ms: Option<u64>,
        #[serde(
            rename = "parentToolUseId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        parent_tool_use_id: Option<String>,
    },
    #[serde(rename = "usage.update")]
    UsageUpdate {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "inputTokens")]
        input_tokens: u64,
        #[serde(rename = "outputTokens")]
        output_tokens: u64,
        #[serde(rename = "cacheReadTokens", default)]
        cache_read_tokens: u64,
        #[serde(rename = "cacheCreationTokens", default)]
        cache_creation_tokens: u64,
        #[serde(rename = "costUsd", default, skip_serializing_if = "Option::is_none")]
        cost_usd: Option<f64>,
        #[serde(
            rename = "contextPct",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        context_pct: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    #[serde(rename = "todo.update")]
    TodoUpdate {
        #[serde(rename = "sessionId")]
        session_id: String,
        items: Vec<TodoItem>,
    },
    #[serde(rename = "system.notice")]
    SystemNotice {
        #[serde(rename = "sessionId")]
        session_id: String,
        subtype: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        /// How the hook ran, on a `hook_response` notice.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hook: Option<HookRun>,
    },
    #[serde(rename = "session.capabilities")]
    SessionCapabilities {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
        #[serde(
            rename = "permissionMode",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        permission_mode: Option<String>,
        #[serde(rename = "slashCommands", default)]
        slash_commands: Vec<SlashCommandInfo>,
        #[serde(default)]
        models: Vec<String>,
        /// What the harness says about each of `models`, when it says more than its name.
        #[serde(rename = "modelInfo", default, skip_serializing_if = "Vec::is_empty")]
        model_info: Vec<ModelInfo>,
    },
    #[serde(rename = "prompt.suggestion")]
    PromptSuggestion {
        #[serde(rename = "sessionId")]
        session_id: String,
        suggestions: Vec<String>,
    },
    #[serde(rename = "turn.end")]
    TurnEnd {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(
            rename = "durationMs",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        duration_ms: Option<u64>,
        #[serde(rename = "costUsd", default, skip_serializing_if = "Option::is_none")]
        cost_usd: Option<f64>,
        #[serde(rename = "isError", default)]
        is_error: bool,
    },
    #[serde(rename = "approval.request")]
    ApprovalRequest {
        id: String,
        #[serde(rename = "sessionId")]
        session_id: String,
        harness: HarnessKind,
        kind: ApprovalKind,
        title: String,
        detail: String,
        options: Vec<ApprovalOption>,
        #[serde(rename = "awakeTtlMs")]
        awake_ttl_ms: u64,
        provenance: ApprovalProvenance,
    },
    #[serde(rename = "approval.resolved")]
    ApprovalResolved {
        id: String,
        decision: String,
        #[serde(rename = "resolvedBy")]
        resolved_by: ResolvedBy,
        #[serde(rename = "sessionId")]
        session_id: String,
        harness: ApprovalHarness,
        /// PID of the `operator.sock` peer that resolved it; absent for timeout and child exit.
        #[serde(rename = "peerPid", default, skip_serializing_if = "Option::is_none")]
        peer_pid: Option<u32>,
        /// The relay-listed option an operator Approve resolved with; absent otherwise.
        #[serde(rename = "optionId", default, skip_serializing_if = "Option::is_none")]
        option_id: Option<String>,
        /// The scope the allow was given with (`once` or, for an egress item, `session`), so
        /// an allow-once and an allow-for-session can be told apart later; absent on a deny.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<ApprovalScope>,
    },
    /// An Approve the relay refused without resolving: the item stays pending.
    #[serde(rename = "approval.refused")]
    ApprovalRefused {
        #[serde(rename = "id")]
        approval_id: String,
        /// `shown_missing`, `shown_version`, `shown_mismatch` or `session_in_terminal`.
        reason: String,
        /// `shown` when it was missing; `v` or `cwd` for a version that doesn't fit;
        /// otherwise the first mismatched field (`title`, `detail`, `option_label`,
        /// `session_id`, `harness`, `kind`, or `cwd`).
        field: String,
        #[serde(rename = "peerPid")]
        peer_pid: u32,
    },
    #[serde(rename = "form.request")]
    FormRequest {
        id: String,
        #[serde(rename = "sessionId")]
        session_id: String,
        harness: HarnessKind,
        title: String,
        #[serde(rename = "inputKind")]
        input_kind: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        schema: Option<Map<String, Value>>,
        #[serde(rename = "awakeTtlMs")]
        awake_ttl_ms: u64,
    },
    #[serde(rename = "widget.update")]
    WidgetUpdate {
        #[serde(rename = "sessionId")]
        session_id: String,
        key: String,
        placement: String,
        lines: Option<Vec<String>>,
    },
    #[serde(rename = "turn.summary")]
    TurnSummary {
        #[serde(rename = "sessionId")]
        session_id: String,
        summary: String,
        #[serde(rename = "filesChanged")]
        files_changed: Vec<String>,
    },
    #[serde(rename = "handoff.state")]
    HandoffState {
        #[serde(rename = "sessionId")]
        session_id: String,
        target: String,
        phase: String,
        #[serde(rename = "elapsedMs", skip_serializing_if = "Option::is_none")]
        elapsed_ms: Option<u64>,
    },
}

/// Client -> Server WebSocket commands from the Session SPA.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ClientCommand {
    #[serde(rename = "prompt.send")]
    PromptSend {
        #[serde(rename = "sessionId")]
        session_id: String,
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        behavior: Option<String>,
    },
    #[serde(rename = "turn.abort")]
    TurnAbort {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "cancelQueued", default)]
        cancel_queued: bool,
    },
    #[serde(rename = "session.set_model")]
    SetModel {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        model: String,
    },
    #[serde(rename = "session.set_thinking")]
    SetThinking {
        #[serde(rename = "sessionId")]
        session_id: String,
        level: String,
    },
    #[serde(rename = "session.side_question")]
    SideQuestion {
        #[serde(rename = "sessionId")]
        session_id: String,
        question: String,
    },
    #[serde(rename = "handoff.request")]
    HandoffRequest {
        #[serde(rename = "sessionId")]
        session_id: String,
        target: String,
    },
    #[serde(rename = "session.set_permission_mode")]
    SetPermissionMode {
        #[serde(rename = "sessionId")]
        session_id: String,
        mode: String,
    },
    #[serde(rename = "session.set_effort")]
    SetEffort {
        #[serde(rename = "sessionId")]
        session_id: String,
        effort: String,
    },
    #[serde(rename = "turn.cancel_queued")]
    CancelQueued {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "messageId")]
        message_id: String,
    },
}

/// One todo item extracted from a harness `TodoWrite` tool call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub content: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_form: Option<String>,
}

/// Slash command metadata reported by a harness during initialization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlashCommandInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argument_hint: Option<String>,
}

/// One sequenced, timestamped event recorded in `events.jsonl` and streamed over `session.sock`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoggedEvent {
    pub seq: u64,
    pub ts_ms: u64,
    pub session_id: String,
    pub event: RelayEvent,
}

/// Client -> Relay requests sent over `session.sock` (peer-credential verified to herdr-app GUI).
///
/// Security invariant: `session.sock` **MUST NOT** accept `Approve`, `Deny`, `AnswerForm`, or
/// `SessionNew`; those stay strictly on `operator.sock`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// The app's first line on a connection (CAM-2821): its [`PROTOCOL_VERSION`]. The relay
    /// answers with a `hello` frame, or a `version_mismatch` error and closes. A client that
    /// sends no hello is taken as protocol 0.
    Hello {
        protocol: u32,
    },
}

/// Relay -> Client NDJSON frames streamed over `session.sock`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
pub enum SessionSocketFrame {
    Seed {
        session_id: String,
        earliest_seq: u64,
        latest_seq: u64,
        events: Vec<LoggedEvent>,
    },
    Reseed {
        session_id: String,
        reason: String,
        earliest_seq: u64,
        latest_seq: u64,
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
    /// The answer to a `hello` request: what this relay speaks (CAM-2821).
    Hello {
        /// The relay's [`PROTOCOL_VERSION`].
        protocol: u32,
        /// The oldest app protocol the relay serves ([`MIN_CLIENT_PROTOCOL`]).
        min_client: u32,
        /// The relay's crate version, for error text.
        relay_version: String,
        /// What this relay supports ([`FEATURES`]), for an app to check before it relies on one.
        features: Vec<String>,
    },
    Error {
        op: String,
        error: String,
        /// An [`ErrorCode`] string. Absent from an older relay.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        /// [`ErrorCode::hint`] for `code`. Absent from an older relay.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hint: Option<String>,
    },
}

/// The relay's socket protocol version (CAM-2821). Bump it when a change to
/// `session.sock` or `operator.sock` would break an app built for the previous one, and
/// raise the app's floor or [`MIN_CLIENT_PROTOCOL`] to match.
pub const PROTOCOL_VERSION: u32 = 1;

/// The oldest app protocol the relay serves. 0 is an app from before the hello, which
/// sends none.
pub const MIN_CLIENT_PROTOCOL: u32 = 0;

/// What this relay supports, listed in its hello. Add a name when the app needs to tell a
/// relay with a feature from one without it.
pub const FEATURES: &[&str] = &[
    "error_hints",
    "shown_v3",
    "deny_reason",
    "session_new",
    "stop_if_idle",
    "allow_folder",
];

/// Whether an app speaking `protocol` is too old for this relay.
// Always false while the floor is 0; it starts to bite when the floor is raised.
#[allow(clippy::absurd_extreme_comparisons)]
pub fn client_too_old(protocol: u32) -> bool {
    protocol < MIN_CLIENT_PROTOCOL
}

impl SessionSocketFrame {
    /// This relay's `hello` frame.
    pub fn hello() -> Self {
        SessionSocketFrame::Hello {
            protocol: PROTOCOL_VERSION,
            min_client: MIN_CLIENT_PROTOCOL,
            relay_version: env!("CARGO_PKG_VERSION").to_owned(),
            features: FEATURES.iter().map(|f| (*f).to_owned()).collect(),
        }
    }

    /// An `error` frame for `op` with its code and the code's hint.
    pub fn error(op: impl Into<String>, code: ErrorCode, error: impl Into<String>) -> Self {
        SessionSocketFrame::Error {
            op: op.into(),
            error: error.into(),
            code: Some(code.as_str().to_owned()),
            hint: Some(code.hint().to_owned()),
        }
    }
}

/// Operator requests sent over `operator.sock` (peer-credential verified).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum OperatorRequest {
    Status,
    Ps,
    Kill {
        session_id: String,
    },
    Stop,
    /// Stops the relay only when it is idle: zero live sessions and zero pending approvals,
    /// checked under the state lock in the same critical section that sets `stopping`, so no
    /// session can start between the check and the stop. Otherwise refused with
    /// [`ErrorCode::NotIdle`] and the counts. Same peer check as `Stop`. An older relay does
    /// not parse it and refuses; a client checks [`FEATURES`] (`stop_if_idle`, also in the
    /// `status` answer's `features`) before it sends one.
    StopIfIdle,
    Approve {
        id: String,
        option_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        scope: Option<ApprovalScope>,
        /// The raw text the approver displayed for this item. Required: the relay refuses an
        /// Approve without it, or one whose text differs from the relay's own record.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shown: Option<ShownText>,
    },
    Deny {
        id: String,
        /// Why the operator said no, for the agent (CAM-2385). Claude gets it in its deny
        /// `message`; Pi and egress answers carry no text, so there it is dropped and the
        /// reply says `reasonDelivered: false`. Checked by [`deny_reason`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// Answers a `forms` item. For a question (`inputKind` [`FORM_QUESTION`]) `value` is a
    /// [`FormAnswers`]; a Deny of the same id skips it. Gated like Approve.
    AnswerForm {
        id: String,
        value: Value,
    },
    HandoffToTerminal {
        session_id: String,
    },
    HandoffToUi {
        session_id: String,
    },
    MintPaneNonce {
        scope: String,
        target: String,
    },
    /// Starts a new session: the relay picks the id, registers the session,
    /// and spawns the harness. Only `harness` is required.
    SessionNew {
        harness: HarnessKind,
        /// Absolute folder to run in. Default: the relay's default folder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        /// The space the session belongs to (a label; the relay does not read the spaces file).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        space: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// Claude Code `--permission-mode` or Codex sandbox mode (`read-only`, `workspace-write`). Refused for Pi and ACP.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        permission_mode: Option<String>,
        /// Optional named ACP preset (for `harness: "acp"`, e.g. `agy`, `gemini`, `claude-acp`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preset: Option<String>,
        /// Always refused when true: the relay makes no git worktree. A caller that wants one
        /// creates it and passes its folder.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        worktree: bool,
        /// Allows chats in this folder from now on: `data.folder` of the `folder_not_allowed`
        /// refusal the person was asked about. Ignored for a folder already allowed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        allow_folder: Option<String>,
    },
}

/// The raw strings the approver displayed for an item, exactly as read from `state.json`:
/// its title, its detail, the label of the option the operator clicked, and the item's
/// `sessionId`, `harness`, and `kind` (the last two as their serialized strings, e.g.
/// `"claude-code"` and `"tool"`). All six are required.
///
/// Contract v3 ([`SHOWN_V3`], CAM-2611) adds `v: 3` and `cwd`, the item's `cwd` as shown
/// ("Runs in"; `""` when the item has none). Without `v` the text is v2, and a v2 text that
/// carries `cwd` is refused, as is a v2 text for an item that has a `cwd` (every harness
/// approval; only egress items take v2). Unknown fields are refused, so a client can't believe a field
/// was compared when this relay dropped it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShownText {
    /// The contract version: absent for v2, `3` for v3. Any other value is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v: Option<u32>,
    pub title: String,
    pub detail: String,
    pub option_label: String,
    pub session_id: String,
    pub harness: String,
    pub kind: String,
    /// v3 only, and required there: the item's `cwd` as displayed, `""` when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// Longest deny reason, in characters ([`deny_reason`]).
pub const DENY_REASON_MAX: usize = 2000;

/// A Deny's reason as the relay passes it on: trimmed, `None` when empty. Refused when
/// longer than [`DENY_REASON_MAX`] characters, or holding a control character other than
/// a newline or tab, or a character that draws as nothing or reorders text (bidi controls,
/// zero-width characters, line and paragraph separators: the `lastLines` strip list), so
/// no part of it is hidden from someone reading it back.
pub fn deny_reason(raw: Option<&str>) -> Result<Option<String>, String> {
    operator_text(raw, "deny reason")
}

/// What the person typed as an answer to a question, checked as [`deny_reason`] is.
pub fn answer_text(raw: Option<&str>) -> Result<Option<String>, String> {
    operator_text(raw, "answer")
}

fn operator_text(raw: Option<&str>, what: &str) -> Result<Option<String>, String> {
    let Some(text) = raw.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let chars = text.chars().count();
    if chars > DENY_REASON_MAX {
        return Err(format!(
            "{what} is {chars} characters, over the {DENY_REASON_MAX}-character limit"
        ));
    }
    if let Some(c) = text
        .chars()
        .find(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(format!(
            "{what} holds control character U+{:04X}; only newlines and tabs are kept",
            c as u32
        ));
    }
    if let Some(c) = text.chars().find(|&c| invisible(c)) {
        return Err(format!(
            "{what} holds invisible character U+{:04X}",
            c as u32
        ));
    }
    Ok(Some(text.to_owned()))
}

/// The `shown` contract version that compares `cwd`.
pub const SHOWN_V3: u32 = 3;
/// The `shown` versions this relay compares, as `state.json` lists them in `shownVersions`.
pub const SHOWN_VERSIONS: [u32; 2] = [2, SHOWN_V3];

/// What kind of failure a relay error is, so a client can tell the person what to do next.
/// Sent as `code` beside `error`, with the matching [`ErrorCode::hint`] as `hint`. A client
/// shows `hint` as written and reads `code` as a string: a newer relay may send codes this
/// build does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// An Approve's displayed text no longer matches the request.
    StaleCard,
    /// Already answered, timed out, or its agent exited.
    Gone,
    /// The session is handed off to a terminal.
    InTerminal,
    /// The agent never got the answer (recorded as a deny).
    NotDelivered,
    /// The answer may or may not have reached the agent (its write never finished).
    DeliveryUnknown,
    /// A Deny reason the relay refuses (too long, odd characters).
    BadReason,
    /// The relay is shutting down.
    Stopping,
    /// A new session refused (folder, model or mode).
    StartRefused,
    /// Nobody has allowed chats in this folder yet; `data.folder` is the resolved path.
    FolderNotAllowed,
    /// The session is unknown or not running.
    NoSession,
    /// The request did not come from the Herdr app.
    NotAllowed,
    /// The client and the relay disagree on the request format.
    VersionMismatch,
    /// A `stop_if_idle` refused: the relay has live sessions or pending approvals.
    NotIdle,
    /// Anything else.
    Internal,
}

impl ErrorCode {
    pub const ALL: [ErrorCode; 14] = [
        ErrorCode::StaleCard,
        ErrorCode::Gone,
        ErrorCode::InTerminal,
        ErrorCode::NotDelivered,
        ErrorCode::DeliveryUnknown,
        ErrorCode::BadReason,
        ErrorCode::Stopping,
        ErrorCode::StartRefused,
        ErrorCode::FolderNotAllowed,
        ErrorCode::NoSession,
        ErrorCode::NotAllowed,
        ErrorCode::VersionMismatch,
        ErrorCode::NotIdle,
        ErrorCode::Internal,
    ];

    /// The code as it goes on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::StaleCard => "stale_card",
            ErrorCode::Gone => "gone",
            ErrorCode::InTerminal => "in_terminal",
            ErrorCode::NotDelivered => "not_delivered",
            ErrorCode::DeliveryUnknown => "delivery_unknown",
            ErrorCode::BadReason => "bad_reason",
            ErrorCode::Stopping => "stopping",
            ErrorCode::StartRefused => "start_refused",
            ErrorCode::FolderNotAllowed => "folder_not_allowed",
            ErrorCode::NoSession => "no_session",
            ErrorCode::NotAllowed => "not_allowed",
            ErrorCode::VersionMismatch => "version_mismatch",
            ErrorCode::NotIdle => "not_idle",
            ErrorCode::Internal => "internal",
        }
    }

    /// What the person can do next, in one sentence.
    pub fn hint(self) -> &'static str {
        match self {
            ErrorCode::StaleCard => "Reopen it and decide again. The request is still waiting.",
            ErrorCode::Gone => "Nothing to do: it was already settled.",
            ErrorCode::InTerminal => {
                "Answer in the terminal, or hand the session back to the app."
            }
            ErrorCode::NotDelivered => "Ask the agent to try again.",
            ErrorCode::DeliveryUnknown => {
                "Check what the agent did before asking again: it may already have the answer."
            }
            ErrorCode::BadReason => {
                "Shorten the text or remove special characters, then send it again."
            }
            ErrorCode::Stopping => "Try again in a few seconds.",
            ErrorCode::StartRefused => {
                "Pick a folder under an allowed root, or check the model and mode."
            }
            ErrorCode::FolderNotAllowed => "Allow chats in this folder, or pick another one.",
            ErrorCode::NoSession => "Start a new chat from the palette.",
            ErrorCode::NotAllowed => "Use the button in the Herdr app.",
            ErrorCode::VersionMismatch => "Update Herdr and the relay to the same release.",
            ErrorCode::NotIdle => "Wait for its sessions and approvals to end, then try again.",
            ErrorCode::Internal => {
                "Try again. If it keeps failing, restart the relay; your chats are kept."
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct OperatorResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// An [`ErrorCode`] string, set with `error`. Absent from an older relay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// [`ErrorCode::hint`] for `code`. Absent from an older relay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// The relay's [`PROTOCOL_VERSION`], on every answer (CAM-2821). `operator.sock` takes
    /// one request per connection, so the version rides on the request and the answer
    /// instead of a separate hello line. Absent from a relay older than the hello.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<u32>,
}

impl OperatorResponse {
    /// A failure: `ok: false`, the message, its code and the code's hint.
    pub fn failed(code: ErrorCode, error: impl Into<String>, data: Option<Value>) -> Self {
        Self {
            ok: false,
            data,
            error: Some(error.into()),
            code: Some(code.as_str().to_owned()),
            hint: Some(code.hint().to_owned()),
            protocol: None,
        }
    }

    /// A success carrying `data`.
    pub fn success(data: Option<Value>) -> Self {
        Self {
            ok: true,
            data,
            ..Self::default()
        }
    }
}

/// `pi-sandbox` <-> `astrolabe-relay` IPC over `egress.sock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EgressRequest {
    pub req_id: String,
    pub session_id: String,
    pub space_id: String,
    pub hostname: String,
    pub port: u16,
    pub process: String,
    pub thread_child: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EgressResponse {
    pub req_id: String,
    pub decision: String,
    pub scope: ApprovalScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl_ms: Option<u64>,
}

/// Compact atomic snapshot written to `~/.local/state/astrolabe/state.json`
/// for `herdr-app` GPUI `watchFolder` mods.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeedsYouItem {
    pub id: String,
    pub space_id: String,
    /// The relay's session id, or [`UNATTRIBUTED_SESSION_ID`] for an egress ask the relay
    /// could not tie to one of its own Pi children.
    pub session_id: String,
    /// True for every harness approval and for an egress ask from exactly a live Pi child of
    /// this relay. The app places an item on a session only when this is true.
    pub session_attributed: bool,
    /// The session id an unattributed egress requester claimed (requester-supplied text),
    /// or an attributed requester's claim when it differs from `session_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_session_id: Option<String>,
    pub harness: ApprovalHarness,
    pub kind: ApprovalKind,
    pub title: String,
    pub detail: String,
    pub options: Vec<ApprovalOption>,
    pub remaining_awake_ms: u64,
    /// The folder the asking harness runs in, as the relay spawned it (harness
    /// approvals only; absent on egress items). Shown as "Runs in"; not compared by `shown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Up to [`LAST_LINES_MAX`] lines of the harness's latest assistant text before it asked,
    /// each at most [`LAST_LINE_CHARS`] characters, with escape sequences, control characters,
    /// bidi controls and common zero-width characters removed ([`last_lines`]). Clients must
    /// still escape it. Agent-written
    /// text: a client draws it as untrusted, never as markdown or a link. Not compared by
    /// `shown`, because it is not what gets approved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_lines: Vec<String>,
    /// Present only on an item a `PermissionRequest` hook asked for over `hook.sock`: who
    /// asked, as the relay saw the connecting process, and what it claimed. Such an item is
    /// never tied to a relay session (`session_attributed` is false); the app decides which
    /// terminal it came from (CAM-2611 H2). Not compared by `shown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook: Option<HookRequester>,
}

/// Most lines in [`NeedsYouItem::last_lines`].
pub const LAST_LINES_MAX: usize = 3;
/// Most characters in one of [`NeedsYouItem::last_lines`].
pub const LAST_LINE_CHARS: usize = 200;

/// The last lines of an assistant's text, as [`NeedsYouItem::last_lines`] carries them: escape
/// sequences, control characters, bidi controls and common zero-width characters removed, blank lines skipped, at most
/// [`LAST_LINES_MAX`] lines of at most [`LAST_LINE_CHARS`] characters (a cut line ends in `…`).
pub fn last_lines(text: &str) -> Vec<String> {
    // Stripped before splitting, so a string sequence that spans a newline goes whole.
    let clean = strip_controls(text);
    let mut lines: Vec<String> = clean
        .lines()
        .rev()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .take(LAST_LINES_MAX)
        .map(|l| {
            if l.chars().count() > LAST_LINE_CHARS {
                let mut cut: String = l.chars().take(LAST_LINE_CHARS - 1).collect();
                cut.push('…');
                cut
            } else {
                l
            }
        })
        .collect();
    lines.reverse();
    lines
}

/// `line` without ANSI escape sequences (CSI `ESC [ … final`; OSC, DCS, SOS, PM and APC
/// strings up to BEL or ST; two-byte `ESC x`), their C1 forms, any other control character
/// (tabs become spaces; newlines are kept), or an [`invisible`] character.
fn strip_controls(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.next() {
                Some('[') => {
                    for n in it.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&n) {
                            break;
                        }
                    }
                }
                // OSC, DCS, SOS, PM, APC: a string up to its terminator.
                Some(']' | 'P' | 'X' | '^' | '_') => skip_osc(&mut it),
                _ => {}
            },
            '\u{9b}' => {
                for n in it.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&n) {
                        break;
                    }
                }
            }
            '\u{9d}' | '\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}' => skip_osc(&mut it),
            '\t' => out.push(' '),
            '\n' => out.push('\n'),
            c if c.is_control() || invisible(c) => {}
            c => out.push(c),
        }
    }
    out
}

/// A hand-kept list of characters that draw as nothing or reorder text: bidi controls and
/// marks, common zero-width characters, line and paragraph separators, variation selectors,
/// tags and fillers. Not every format (Cf), private-use or unassigned character: a client
/// must still escape what it draws (herdr-app's `visible()` matches by category).
fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'
            | '\u{1160}'
            | '\u{17b4}'
            | '\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e007f}'
            | '\u{e0100}'..='\u{e01ef}'
    )
}

/// Skips an OSC (or DCS, SOS, PM, APC) body up to and including its BEL, ST (`\u{9c}`) or `ESC \\` end.
fn skip_osc(it: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while let Some(n) = it.next() {
        match n {
            '\u{7}' | '\u{9c}' => break,
            '\u{1b}' => {
                if it.peek() == Some(&'\\') {
                    it.next();
                }
                break;
            }
            _ => {}
        }
    }
}

/// Who asked for a hook item (`NeedsYouItem::hook`). The pids are what the relay read from
/// the socket at accept; every other field is the requester's claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookRequester {
    /// The process that connected to `hook.sock` (`astrolabe-hook`), or 0 when unread.
    pub pid: u32,
    /// That process's own executable path, where the platform tells it (macOS): a client can
    /// check it is `astrolabe-hook` and not some other child of the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe: Option<String>,
    /// Its parent: the agent when the agent ran the hook itself (the P0 probe found Claude
    /// Code runs it with no shell between).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_pid: Option<u32>,
    /// The parent's executable path, where the platform tells it (macOS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_exe: Option<String>,
    /// The agent's own session id, as the hook payload gave it. Claimed.
    pub agent_session_id: String,
    /// The subagent type when a subagent asked (payload `agent_type`). Claimed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
    /// `$HC_TERMINAL_ID` in the hook's environment. Claimed, and inherited from wherever the
    /// agent started, so it is a hint for the app's own check, never the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_claim: Option<String>,
}

/// Which agent's hook sent a [`HookRequest`]: `claude` or `codex` (CAM-2611 H6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HookHarness {
    Claude,
    Codex,
}

/// `astrolabe-hook` <-> `astrolabe-relay` over `hook.sock`: one request line, one answer
/// line, then the connection closes. The socket takes requests only; nothing sent on it can
/// answer an item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HookRequest {
    /// The hook's own id for this request, echoed in the answer.
    pub req_id: String,
    pub harness: HookHarness,
    pub tool_name: String,
    /// The tool's exact input, as the hook payload gave it.
    pub tool_input: Value,
    pub cwd: String,
    pub agent_session_id: String,
    #[serde(default)]
    pub agent_type: Option<String>,
    #[serde(default)]
    pub terminal_claim: Option<String>,
    /// The agent's latest assistant text before it asked, as the hook read it from the
    /// transcript. Cleaned and cut by [`last_lines`] before it reaches `state.json`.
    #[serde(default)]
    pub transcript_tail: Vec<String>,
}

/// The relay's answer on `hook.sock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookResponse {
    pub req_id: String,
    /// [`HOOK_ALLOW`], [`HOOK_DENY`], or [`HOOK_NONE`].
    pub decision: String,
    /// [`tool_input_sha256`] of the input this answer is for; the hook checks it against
    /// the input it sent.
    pub input_sha256: String,
    /// The operator's reason, on a deny only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The tools a `PermissionRequest` hook asks about (CAM-2611 pick 4). The relay queues no
/// other, and `astrolabe-hook` stays out for any other.
pub const HOOK_TOOLS: &[&str] = &[
    "Bash",
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "WebFetch",
];

/// The tools a Codex `PermissionRequest` hook asks about (CAM-2611 H6). The probe saw only
/// `Bash` reach the hook, so Codex gates nothing else.
pub const HOOK_TOOLS_CODEX: &[&str] = &["Bash"];

/// The gated tools for `harness`: [`HOOK_TOOLS`] for Claude, [`HOOK_TOOLS_CODEX`] for Codex.
pub fn hook_tools(harness: HookHarness) -> &'static [&'static str] {
    match harness {
        HookHarness::Claude => HOOK_TOOLS,
        HookHarness::Codex => HOOK_TOOLS_CODEX,
    }
}

/// The operator allowed this one call.
pub const HOOK_ALLOW: &str = "allow";
/// The operator denied it; `reason` may say why.
pub const HOOK_DENY: &str = "deny";
/// No decision (timeout, refusal, shutdown): the hook prints nothing, so the agent's own
/// prompt, which shows alongside the hook, stays the place to answer.
pub const HOOK_NONE: &str = "none";

/// SHA-256 (lowercase hex) of `input` as `serde_json` writes it compactly. Both ends use
/// this, so a reordered or reformatted copy of the same input hashes the same.
pub fn tool_input_sha256(input: &Value) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(input.to_string().as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// `sessionId` of an egress item the relay could not attribute. Never a real session id.
pub const UNATTRIBUTED_SESSION_ID: &str = "unattributed";

/// `inputKind` of a form that is an agent's question with choices ([`FormQuestion`]).
pub const FORM_QUESTION: &str = "question";
/// Most questions in one form.
pub const QUESTIONS_MAX: usize = 4;
/// Most choices a question lists. Claude Code sends 2 to 4.
pub const QUESTION_OPTIONS_MAX: usize = 8;
/// Longest question, label or description, in characters. A longer one can't be shown whole,
/// so the relay lists it as an ordinary approval instead.
pub const QUESTION_TEXT_MAX: usize = 2000;

/// One question of a form, as the agent wrote it: untrusted text, which a client escapes and
/// never draws as markdown or a link. A client also offers a typed answer to every question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormQuestion {
    pub question: String,
    /// A word or two naming what it is about.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub header: String,
    /// Several choices may be picked.
    #[serde(default)]
    pub multi_select: bool,
    pub options: Vec<FormOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// An `answer_form` value for a question: one answer for each, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormAnswers {
    pub answers: Vec<FormAnswer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormAnswer {
    /// The question's raw text as `state.json` has it. The relay refuses one that differs.
    pub question: String,
    /// The labels picked, each exactly as listed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// What the person typed instead of a choice, or beside them when several may be picked.
    /// Checked by [`answer_text`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingFormItem {
    pub id: String,
    pub space_id: String,
    pub session_id: String,
    pub title: String,
    pub input_kind: String,
    /// What is asked, when `input_kind` is [`FORM_QUESTION`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<FormQuestion>,
    /// Awake time left before the agent is told there is no answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_awake_ms: Option<u64>,
    /// As on [`NeedsYouItem`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// As on [`NeedsYouItem`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_lines: Vec<String>,
}

/// One host the operator allowed with the `session` option, whose allow the relay delivered
/// to the session's own Pi child. What the relay granted, not what the sandbox enforces now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionGrant {
    /// Requester-supplied text (at most 253 bytes); show it through display cleanup.
    pub host: String,
    pub approval_id: String,
    pub granted_at_ms: u64,
}

/// Why a session's grant list cannot be known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownReason {
    /// Handed off to a terminal: its asks cannot be attributed.
    InTerminal,
    /// A Claude Code session: `pi-sandbox` does not wrap it.
    NotSandboxed,
    /// Loaded from an earlier relay's registry and not spawned since.
    RelayRestarted,
    /// A live Pi child whose sandbox the relay has not seen working: no ask from that child
    /// life has reached the relay yet, and pi-sandbox may be off.
    SandboxUnconfirmed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionNetwork {
    pub posture: NetworkPosture,
    pub session_grants: Vec<SessionGrant>,
    pub grants_known: bool,
    pub unknown_reason: Option<UnknownReason>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneKind {
    /// A browser pane on the relay's `/session/<id>` page; match on the URL path only.
    SessionPage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneHandle {
    pub kind: PaneKind,
    pub path: String,
}

/// Default node identifier for sessions running on the local machine.
pub const LOCAL_NODE_ID: &str = "local";

/// Validates a location-transparent node identifier (`1..=64` ASCII letters, digits, `.`, `_`,
/// or `-`, starting with an ASCII letter or digit).
pub fn is_valid_node_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

/// One registry session as `state.json` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEntry {
    pub harness: HarnessKind,
    /// The caller-supplied space label, unchecked by the relay.
    pub space: Option<String>,
    pub mode: SessionMode,
    pub live: bool,
    pub pane: Option<PaneHandle>,
    pub network: SessionNetwork,
    /// The first line of the session's first prompt (at most 200 characters), once there is
    /// one. The person's own text, unsanitized: a client escapes it before drawing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// How far the session got. Absent in a `state.json` from a relay before this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<SessionPhase>,
    /// When the relay registered the session, in Unix milliseconds (0 when unknown).
    #[serde(default)]
    pub created_at_ms: u64,
    /// Location-transparent node identifier owning this session. Absent values represent
    /// [`LOCAL_NODE_ID`] (`"local"`), preserving backward compatibility with existing snapshots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
}

impl SessionEntry {
    /// Returns the explicit `node_id` if present and non-empty, otherwise [`LOCAL_NODE_ID`].
    pub fn effective_node_id(&self) -> &str {
        self.node_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(LOCAL_NODE_ID)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateSnapshot {
    pub version: u32,
    pub relay_pid: u32,
    pub port: u16,
    pub pending_count: usize,
    pub needs_you: Vec<NeedsYouItem>,
    pub forms: Vec<PendingFormItem>,
    pub sessions: BTreeMap<String, SessionEntry>,
    /// The `shown` contract versions this relay compares ([`SHOWN_VERSIONS`]). A client sends
    /// v3 (with `cwd`) only when this lists 3; a relay that lists nothing compares v2 only and
    /// would drop `cwd` unchecked. A client that falls back to v2 can't approve a harness
    /// item on a relay that lists 3 (those need v3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown_versions: Vec<u32>,
    /// This relay passes a Deny's `reason` on (CAM-2385). An older relay drops it unread,
    /// so a client offers a reason field only when this is true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deny_reason: bool,
    /// This relay marks each option it answers as allow with `allow: true`. An older relay
    /// lists no flags, so a client falls back to its own rule only when this is false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub option_allow: bool,
    /// ACP preset names from the fixed allowlist whose binaries are currently executable on
    /// the relay's `PATH`. Omitted by older relays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_presets: Option<Vec<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CAM-2821: the hello is a request any relay can parse, and an older relay, which reads
    /// requests with this same serde shape, ignores the `protocol` an app adds to a line.
    #[test]
    fn the_hello_round_trips_and_an_added_protocol_field_is_ignored() {
        let req: SessionSocketRequest = serde_json::from_str(r#"{"op":"hello","protocol":1}"#).unwrap();
        assert_eq!(req, SessionSocketRequest::Hello { protocol: 1 });
        let frame = serde_json::to_value(SessionSocketFrame::hello()).unwrap();
        assert_eq!(frame["frame"], "hello");
        assert_eq!(frame["protocol"], PROTOCOL_VERSION);
        assert_eq!(frame["min_client"], MIN_CLIENT_PROTOCOL);
        assert!(frame["features"].as_array().is_some_and(|f| !f.is_empty()));
        for line in [
            r#"{"op":"status","protocol":1}"#,
            r#"{"op":"kill","session_id":"pi-1","protocol":1}"#,
        ] {
            serde_json::from_str::<OperatorRequest>(line).unwrap_or_else(|e| panic!("{line}: {e}"));
        }
        assert!(!client_too_old(0), "an app from before the hello is still served");
        let answer: OperatorResponse = serde_json::from_str(r#"{"ok":true}"#).unwrap();
        assert_eq!(answer.protocol, None, "an older relay's answer has no protocol");
    }

    #[test]
    fn every_error_code_has_a_hint_and_its_wire_name() {
        for code in ErrorCode::ALL {
            assert_eq!(
                serde_json::to_value(code).unwrap(),
                serde_json::Value::String(code.as_str().into())
            );
            assert!(code.hint().ends_with('.'), "{code:?}");
        }
        let resp = OperatorResponse::failed(ErrorCode::Gone, "approval apr_x not found", None);
        let v = serde_json::to_value(&resp).unwrap();
        assert_eq!(v["code"], "gone");
        assert_eq!(v["hint"], ErrorCode::Gone.hint());
        // An older relay's response, with neither field, still parses.
        let old: OperatorResponse = serde_json::from_str(r#"{"ok":false,"error":"x"}"#).unwrap();
        assert_eq!((old.code, old.hint), (None, None));
    }

    #[test]
    fn an_item_harness_serializes_as_the_session_harness() {
        for h in [
            HarnessKind::ClaudeCode,
            HarnessKind::Pi,
            HarnessKind::Codex,
            HarnessKind::Acp,
        ] {
            assert_eq!(
                serde_json::to_value(ApprovalHarness::from(h)).unwrap(),
                serde_json::to_value(h).unwrap()
            );
        }
        assert_eq!(serde_json::to_value(HarnessKind::Codex).unwrap(), "codex");
        assert_eq!(serde_json::to_value(HarnessKind::Acp).unwrap(), "acp");
        assert_eq!(
            serde_json::from_str::<HookHarness>("\"codex\"").unwrap(),
            HookHarness::Codex
        );
        assert_eq!(hook_tools(HookHarness::Codex), ["Bash"]);
        assert_eq!(hook_tools(HookHarness::Claude), HOOK_TOOLS);
    }

    #[test]
    fn deny_reasons_are_trimmed_capped_and_plain() {
        assert_eq!(deny_reason(None), Ok(None));
        assert_eq!(deny_reason(Some("  \n ")), Ok(None));
        assert_eq!(
            deny_reason(Some(" use the test db\n\tthen retry ")),
            Ok(Some("use the test db\n\tthen retry".into()))
        );
        let at_max = "é".repeat(DENY_REASON_MAX);
        assert_eq!(deny_reason(Some(&at_max)), Ok(Some(at_max.clone())));
        assert!(
            deny_reason(Some(&format!("{at_max}x")))
                .unwrap_err()
                .contains("2000")
        );
        for bad in ["a\u{202e}b", "a\u{200b}b", "a\u{2028}b", "a\u{feff}b"] {
            assert!(
                deny_reason(Some(bad)).unwrap_err().contains("invisible"),
                "{bad:?}"
            );
        }
        for bad in ["a\u{1b}[31mb", "a\rb", "a\u{7f}b", "a\u{85}b"] {
            assert!(
                deny_reason(Some(bad)).unwrap_err().contains("control"),
                "{bad:?}"
            );
        }
        // The field is optional on the wire both ways.
        let plain: OperatorRequest = serde_json::from_str(r#"{"op":"deny","id":"apr_1"}"#).unwrap();
        assert_eq!(
            plain,
            OperatorRequest::Deny {
                id: "apr_1".into(),
                reason: None
            }
        );
        assert_eq!(
            serde_json::to_string(&plain).unwrap(),
            r#"{"op":"deny","id":"apr_1"}"#
        );
    }

    #[test]
    fn last_lines_keeps_the_last_three_clean_lines() {
        let text = "one\n\ntwo\n\u{1b}[31mthree\u{1b}[0m\n\u{1b}]8;;https://x.example\u{7}four\u{1b}]8;;\u{1b}\\\n  \t\n";
        assert_eq!(last_lines(text), ["two", "three", "four"]);
        // Controls never reach a line; tabs read as spaces.
        assert_eq!(last_lines("a\u{0}b\u{9b}2Jc\td"), ["abc d"]);
        // Nor do bidi overrides, zero-width or separator characters, or tags.
        assert_eq!(
            last_lines("rm\u{202e}fr-\u{2066} \u{200b}x\u{2028}y\u{feff}\u{e0041}z"),
            ["rmfr- xyz"]
        );
        // A DCS or APC string goes with its body.
        assert_eq!(
            last_lines("a\u{1b}Pq#0\u{1b}\\b\u{1b}_hidden\u{7}c"),
            ["abc"]
        );
        assert_eq!(last_lines("a\u{9d}0;title\u{9c}b"), ["ab"]);
        // Even across a newline; an unterminated one swallows the rest.
        assert_eq!(last_lines("a\u{1b}]8;;\nhttps://x\u{7}b"), ["ab"]);
        assert_eq!(last_lines("keep\nx\u{1b}Pnever ends"), ["keep", "x"]);
        // A long line is cut to the cap, ending in an ellipsis.
        let long = "x".repeat(LAST_LINE_CHARS + 50);
        let got = last_lines(&long);
        assert_eq!(got[0].chars().count(), LAST_LINE_CHARS);
        assert!(got[0].ends_with('…'));
        assert!(last_lines("").is_empty() && last_lines("\n \n").is_empty());
    }

    #[test]
    fn an_item_without_cwd_or_last_lines_reads_and_writes_as_before() {
        let old = r#"{"id":"apr_1","spaceId":"s","sessionId":"cc-1","sessionAttributed":true,"harness":"claude-code","kind":"tool","title":"Bash","detail":"ls","options":[],"remainingAwakeMs":1}"#;
        let item: NeedsYouItem = serde_json::from_str(old).unwrap();
        assert_eq!((item.cwd.as_deref(), item.last_lines.len()), (None, 0));
        let back = serde_json::to_value(&item).unwrap();
        assert!(back.get("cwd").is_none() && back.get("lastLines").is_none());
        let with = NeedsYouItem {
            cwd: Some("/w".into()),
            last_lines: vec!["hi".into()],
            hook: None,
            ..item
        };
        let v = serde_json::to_value(&with).unwrap();
        assert_eq!(
            (v["cwd"].as_str(), v["lastLines"][0].as_str()),
            (Some("/w"), Some("hi"))
        );
    }

    #[test]
    fn round_trips_approval_and_state_snapshot() {
        let ev = RelayEvent::ApprovalRequest {
            id: "apr_1".into(),
            session_id: "ses_1".into(),
            harness: HarnessKind::Pi,
            kind: ApprovalKind::Egress,
            title: "Blocked: registry.npmjs.org".into(),
            detail: "npm install".into(),
            options: vec![
                ApprovalOption {
                    allow: false,
                    id: "once".into(),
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
            awake_ttl_ms: 900_000,
            provenance: ApprovalProvenance {
                space_id: "s1".into(),
                thread_child: true,
                server_name: None,
                tool_name: Some("bash".into()),
                punycode_warning: None,
            },
        };
        let raw = serde_json::to_string(&ev).expect("serialize");
        let back: RelayEvent = serde_json::from_str(&raw).expect("deserialize");
        assert_eq!(ev, back);

        let resolved = RelayEvent::ApprovalResolved {
            id: "apr_1".into(),
            decision: "deny".into(),
            resolved_by: ResolvedBy::WriteFailed,
            session_id: "ses_1".into(),
            harness: ApprovalHarness::ClaudeCode,
            peer_pid: Some(4242),
            option_id: None,
            scope: None,
        };
        let raw = serde_json::to_string(&resolved).expect("serialize");
        assert!(raw.contains(r#""resolvedBy":"write_failed""#), "{raw}");
        assert!(raw.contains(r#""peerPid":4242"#), "{raw}");
        assert!(raw.contains(r#""sessionId":"ses_1""#), "{raw}");
        let back: RelayEvent = serde_json::from_str(&raw).expect("deserialize");
        assert_eq!(resolved, back);

        let child_exit = serde_json::to_string(&ResolvedBy::ChildExit).expect("serialize");
        assert_eq!(child_exit, r#""child_exit""#);
    }

    #[test]
    fn round_trips_egress_and_operator_contracts() {
        let req = EgressRequest {
            req_id: "eg_1".into(),
            session_id: "ses_2".into(),
            space_id: "s1".into(),
            hostname: "api.github.com".into(),
            port: 443,
            process: "gh".into(),
            thread_child: true,
        };
        let raw = serde_json::to_string(&req).expect("serialize");
        let back: EgressRequest = serde_json::from_str(&raw).expect("deserialize");
        assert_eq!(req, back);

        let op = OperatorRequest::Approve {
            id: "apr_1".into(),
            option_id: "once".into(),
            scope: Some(ApprovalScope::Once),
            shown: Some(ShownText {
                v: None,
                cwd: None,
                title: "Bash".into(),
                detail: "rm -rf build".into(),
                option_label: "Allow once".into(),
                session_id: "ses_2".into(),
                harness: "pi".into(),
                kind: "egress".into(),
            }),
        };
        let op_raw = serde_json::to_string(&op).expect("serialize");
        let op_back: OperatorRequest = serde_json::from_str(&op_raw).expect("deserialize");
        assert_eq!(op, op_back);

        // The wire line the herdr-app GUI sends, verbatim from the contract.
        let line = r#"{"op":"approve","id":"apr_x","option_id":"allow","shown":{"title":"Bash","detail":"rm -rf build","option_label":"Allow once","session_id":"cc-1","harness":"claude-code","kind":"tool"}}"#;
        assert_eq!(
            serde_json::from_str::<OperatorRequest>(line).expect("contract line parses"),
            OperatorRequest::Approve {
                id: "apr_x".into(),
                option_id: "allow".into(),
                scope: None,
                shown: Some(ShownText {
                    v: None,
                    cwd: None,
                    title: "Bash".into(),
                    detail: "rm -rf build".into(),
                    option_label: "Allow once".into(),
                    session_id: "cc-1".into(),
                    harness: "claude-code".into(),
                    kind: "tool".into(),
                }),
            }
        );
        // The harness and kind strings the card shows are the ones state.json serializes.
        assert_eq!(
            serde_json::to_value(HarnessKind::ClaudeCode).unwrap(),
            "claude-code"
        );
        assert_eq!(serde_json::to_value(ApprovalKind::Tool).unwrap(), "tool");
        // A v1 "shown" (no session_id, harness, kind) no longer parses.
        let v1 = r#"{"op":"approve","id":"apr_x","option_id":"allow","shown":{"title":"Bash","detail":"rm -rf build","option_label":"Allow once"}}"#;
        assert!(serde_json::from_str::<OperatorRequest>(v1).is_err());
        // Missing "shown" still parses, so the relay can refuse it with a reason.
        let bare = r#"{"op":"approve","id":"apr_x","option_id":"allow"}"#;
        assert!(matches!(
            serde_json::from_str::<OperatorRequest>(bare).expect("parses"),
            OperatorRequest::Approve { shown: None, .. }
        ));

        let refused = RelayEvent::ApprovalRefused {
            approval_id: "apr_x".into(),
            reason: "shown_mismatch".into(),
            field: "detail".into(),
            peer_pid: 10762,
        };
        let raw = serde_json::to_string(&refused).expect("serialize");
        assert_eq!(
            raw,
            r#"{"type":"approval.refused","id":"apr_x","reason":"shown_mismatch","field":"detail","peerPid":10762}"#
        );
    }

    #[test]
    fn set_space_network_is_not_a_request() {
        let line = r#"{"op":"set_space_network","space_id":"s","posture":"all"}"#;
        assert!(serde_json::from_str::<OperatorRequest>(line).is_err());
    }

    /// herdr-app tests its mods against this fixture, so the fixture must show every value a
    /// client has to draw. A new variant fails to compile in the `match` until it is listed
    /// here, then fails this test until the fixture shows it.
    #[test]
    fn the_state_fixture_shows_every_session_phase_and_harness() {
        let raw = include_str!("../../../tests/fixtures/state-sessions.json");
        let snap: StateSnapshot = serde_json::from_str(raw).expect("fixture is a StateSnapshot");
        let entries: Vec<&SessionEntry> = snap.sessions.values().collect();
        let phases = [
            SessionPhase::Starting,
            SessionPhase::Idle,
            SessionPhase::Working,
            SessionPhase::Blocked,
            SessionPhase::Done,
            SessionPhase::Exited,
        ];
        for phase in phases {
            match phase {
                SessionPhase::Starting
                | SessionPhase::Idle
                | SessionPhase::Working
                | SessionPhase::Blocked
                | SessionPhase::Done
                | SessionPhase::Exited => {}
            }
            assert!(
                entries.iter().any(|e| e.state == Some(phase)),
                "fixture has no session in state {phase:?}"
            );
        }
        for harness in [
            HarnessKind::ClaudeCode,
            HarnessKind::Pi,
            HarnessKind::Codex,
            HarnessKind::Acp,
        ] {
            match harness {
                HarnessKind::ClaudeCode
                | HarnessKind::Pi
                | HarnessKind::Codex
                | HarnessKind::Acp => {}
            }
            assert!(
                entries.iter().any(|e| e.harness == harness),
                "fixture has no {harness:?} session"
            );
        }
        assert!(entries.iter().any(|e| e.live) && entries.iter().any(|e| !e.live));
        assert!(!snap.needs_you.is_empty() && !snap.forms.is_empty());
    }

    #[test]
    fn state_with_session_entries_round_trips() {
        let raw = include_str!("../../../tests/fixtures/state-sessions.json");
        let want: Value = serde_json::from_str(raw).expect("fixture is JSON");
        let snap: StateSnapshot = serde_json::from_str(raw).expect("fixture is a StateSnapshot");
        assert_eq!(serde_json::to_value(&snap).unwrap(), want);
        assert_eq!(
            serde_json::to_value(NetworkPosture::Unknown).unwrap(),
            "unknown"
        );
        assert_eq!(
            serde_json::to_value(ResolvedBy::RequesterGone).unwrap(),
            "requester_gone"
        );
        assert_eq!(
            serde_json::to_value(ResolvedBy::DeliveryUnknown).unwrap(),
            "delivery_unknown"
        );
        assert_eq!(
            snap.sessions["pi-3c4d5e6f"].network.unknown_reason,
            Some(UnknownReason::SandboxUnconfirmed)
        );
        let cc = &snap.sessions["cc-5e6f7a8b"];
        assert_eq!(cc.topic.as_deref(), Some("Fix the login test"));
        assert_eq!(cc.state, Some(SessionPhase::Working));
        assert_eq!(cc.created_at_ms, 1764880000000);
        assert_eq!(snap.sessions["pi-9f8e7d6c"].topic, None);
        // A state.json from a relay before topic, state and createdAtMs still parses.
        let old: SessionEntry = serde_json::from_value(serde_json::json!({
            "harness": "pi", "space": null, "mode": "ui", "live": true, "pane": null,
            "network": {"posture": "unknown", "sessionGrants": [], "grantsKnown": true, "unknownReason": null}
        }))
        .expect("an entry without the new fields");
        assert_eq!((old.topic, old.state, old.created_at_ms), (None, None, 0));
        let item = &snap.needs_you[0];
        assert!(!item.session_attributed);
        assert_eq!(item.claimed_session_id.as_deref(), Some("local"));
        // A harness item carries no claim: the key is left out, not written as null.
        let mut attributed = item.clone();
        attributed.claimed_session_id = None;
        attributed.session_attributed = true;
        let v = serde_json::to_value(&attributed).unwrap();
        assert!(v.get("claimedSessionId").is_none(), "{v}");
        assert_eq!(v["sessionAttributed"], true);
    }

    #[test]
    fn session_socket_request_rejects_approval_and_session_new_ops() {
        for forbidden in [
            r#"{"op":"approve","id":"apr_1","option_id":"allow"}"#,
            r#"{"op":"deny","id":"apr_1"}"#,
            r#"{"op":"answer_form","id":"f_1","value":"yes"}"#,
            r#"{"op":"session_new","harness":"claude"}"#,
            r#"{"op":"unknown_op","session_id":"cc-1"}"#,
        ] {
            assert!(
                serde_json::from_str::<SessionSocketRequest>(forbidden).is_err(),
                "session.sock must reject {forbidden}"
            );
        }

        let sub: SessionSocketRequest =
            serde_json::from_str(r#"{"op":"subscribe","session_id":"cc-1","last_seq":42}"#)
                .expect("subscribe parses");
        assert_eq!(
            sub,
            SessionSocketRequest::Subscribe {
                session_id: "cc-1".into(),
                last_seq: 42,
            }
        );

        let sub_alias: SessionSocketRequest =
            serde_json::from_str(r#"{"op":"subscribe","session_id":"cc-1","after_seq":42}"#)
                .expect("subscribe with after_seq parses");
        assert_eq!(
            sub_alias,
            SessionSocketRequest::Subscribe {
                session_id: "cc-1".into(),
                last_seq: 42,
            }
        );

        let send: SessionSocketRequest = serde_json::from_str(
            r#"{"op":"send","session_id":"cc-1","text":"hi","behavior":"steer","client_id":"c1"}"#,
        )
        .expect("send parses");
        assert_eq!(
            send,
            SessionSocketRequest::Send {
                session_id: "cc-1".into(),
                text: "hi".into(),
                behavior: Some("steer".into()),
                client_id: Some("c1".into()),
            }
        );
    }

    #[test]
    fn new_relay_events_and_session_frames_round_trip_with_backwards_compat() {
        // Legacy turn.delta without blockIndex / parentToolUseId still parses.
        let legacy = r#"{"type":"turn.delta","sessionId":"cc-1","messageId":"m1","kind":"text","delta":"hi"}"#;
        let parsed: RelayEvent = serde_json::from_str(legacy).expect("legacy turn.delta parses");
        assert_eq!(
            parsed,
            RelayEvent::TurnDelta {
                session_id: "cc-1".into(),
                message_id: "m1".into(),
                kind: "text".into(),
                delta: "hi".into(),
                block_index: None,
                parent_tool_use_id: None,
            }
        );

        let events = vec![
            RelayEvent::UserMessage {
                session_id: "cc-1".into(),
                message_id: "u1".into(),
                text: "hello".into(),
                client_id: Some("cid-1".into()),
                queued: Some(false),
            },
            RelayEvent::BlockStart {
                session_id: "cc-1".into(),
                message_id: "m1".into(),
                block_index: 0,
                kind: "tool_use".into(),
                tool_use_id: Some("tu_1".into()),
                tool_name: Some("Read".into()),
                parent_tool_use_id: Some("pt_1".into()),
            },
            RelayEvent::BlockStop {
                session_id: "cc-1".into(),
                message_id: "m1".into(),
                block_index: 0,
                duration_ms: Some(120),
                parent_tool_use_id: Some("pt_1".into()),
            },
            RelayEvent::ToolProgress {
                session_id: "cc-1".into(),
                tool_use_id: "tu_1".into(),
                output: "running...".into(),
                elapsed_ms: Some(500),
                parent_tool_use_id: None,
            },
            RelayEvent::UsageUpdate {
                session_id: "cc-1".into(),
                input_tokens: 100,
                output_tokens: 50,
                cache_read_tokens: 20,
                cache_creation_tokens: 10,
                cost_usd: Some(0.01),
                context_pct: Some(12.5),
                model: Some("claude-opus-4-6".into()),
            },
            RelayEvent::TodoUpdate {
                session_id: "cc-1".into(),
                items: vec![TodoItem {
                    id: Some("1".into()),
                    content: "Ship session.sock".into(),
                    status: "in_progress".into(),
                    active_form: Some("Shipping session.sock".into()),
                }],
            },
            RelayEvent::SystemNotice {
                session_id: "cc-1".into(),
                subtype: "compact_boundary".into(),
                message: "Conversation compacted".into(),
                detail: None,
                hook: None,
            },
            RelayEvent::SessionCapabilities {
                session_id: "cc-1".into(),
                model: Some("claude-opus-4-6".into()),
                effort: Some("high".into()),
                permission_mode: Some("acceptEdits".into()),
                slash_commands: vec![SlashCommandInfo {
                    name: "compact".into(),
                    description: Some("Compact history".into()),
                    argument_hint: None,
                }],
                models: vec!["claude-opus-4-6".into()],
                model_info: Vec::new(),
            },
            RelayEvent::PromptSuggestion {
                session_id: "cc-1".into(),
                suggestions: vec!["Run tests".into()],
            },
            RelayEvent::TurnEnd {
                session_id: "cc-1".into(),
                duration_ms: Some(1234),
                cost_usd: Some(0.02),
                is_error: false,
            },
        ];

        for ev in events {
            let raw = serde_json::to_string(&ev).expect("serialize");
            let back: RelayEvent = serde_json::from_str(&raw).expect("deserialize");
            assert_eq!(ev, back);
        }

        let logged = LoggedEvent {
            seq: 7,
            ts_ms: 1_700_000_000_000,
            session_id: "cc-1".into(),
            event: parsed,
        };
        let frame = SessionSocketFrame::Seed {
            session_id: "cc-1".into(),
            earliest_seq: 1,
            latest_seq: 7,
            events: vec![logged],
        };
        let raw = serde_json::to_string(&frame).expect("serialize frame");
        assert!(raw.contains(r#""frame":"seed""#), "{raw}");
        let back: SessionSocketFrame = serde_json::from_str(&raw).expect("deserialize frame");
        assert_eq!(frame, back);
    }

    #[test]
    fn node_id_validation_and_backward_compatible_session_entry() {
        assert_eq!(LOCAL_NODE_ID, "local");
        for ok in ["local", "node-1", "compute_east.0", "A9"] {
            assert!(is_valid_node_id(ok), "{ok:?}");
        }
        for bad in ["", "-lead", ".hidden", "../evil", "a/b", "a b", &"x".repeat(65)] {
            assert!(!is_valid_node_id(bad), "{bad:?}");
        }

        let legacy = serde_json::json!({
            "harness": "acp",
            "space": "desk",
            "mode": "ui",
            "live": true,
            "pane": null,
            "network": {
                "posture": "unknown",
                "sessionGrants": [],
                "grantsKnown": false,
                "unknownReason": "not_sandboxed"
            },
            "createdAtMs": 1
        });
        let entry: SessionEntry = serde_json::from_value(legacy).unwrap();
        assert_eq!(entry.node_id, None);
        assert_eq!(entry.effective_node_id(), LOCAL_NODE_ID);
        let serialized = serde_json::to_value(&entry).unwrap();
        assert!(serialized.get("nodeId").is_none());

        let mut remote = entry;
        remote.node_id = Some("compute-east".into());
        assert_eq!(remote.effective_node_id(), "compute-east");
        assert_eq!(serde_json::to_value(&remote).unwrap()["nodeId"], "compute-east");
    }
}
