//! FORK(astrolabe-session): Pure, backend-agnostic `ThreadStore` and
//! incremental two-stage `TimelineProjector`.
//!
//! Zero GPUI dependencies — 100% unit-testable and benchmarkable directly.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;

use crate::fork::astrolabe_question::KIND as QUESTION;

use super::diff::{DiffSummary, diff_from_tool_input};
use super::markdown::{IncrementalMarkdownScanner, MarkdownChunks};
use super::notices::{self, HookNote};
use super::protocol::{
    HookRun, ModelInfo,
    LoggedEvent, RelayEvent, SessionSocketFrame, SlashCommandInfo, TodoItem,
};

/// Active tab in the session pane (Chat is the default; Plan and Files surface
/// structured state without adding side panels inside the Chat pane).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionTab {
    #[default]
    Chat,
    Plan,
    Files,
}

/// Sticky-bottom scroll anchoring mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollMode {
    #[default]
    PinnedBottom,
    DetachedReading,
}

/// Connection status to `astrolabe-relay`'s `session.sock`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ConnectionState {
    #[default]
    Connecting,
    Live,
    Reconnecting { attempt: u32, error: Option<String> },
    Error(String),
}

/// A queued or steering message waiting to be echoed by the relay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedMessage {
    pub client_id: String,
    pub text: String,
    /// `"steer"` or `"followUp"`.
    pub behavior: String,
}

/// A single block in the `BlockArena`, with a monotonic `version` counter for
/// O(1) dirtiness checks.
#[derive(Clone, Debug)]
pub struct BlockState {
    pub id: u64,
    pub version: u64,
    pub kind: BlockKind,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum BlockKind {
    User {
        message_id: String,
        text: String,
        client_id: Option<String>,
        optimistic: bool,
    },
    AssistantText {
        message_id: String,
        block_index: usize,
        text: String,
        /// Incremental line scanner cursor keeping per-token Markdown chunking O(delta).
        scanner: IncrementalMarkdownScanner,
        chunks: MarkdownChunks,
        complete: bool,
    },
    Thinking {
        message_id: String,
        block_index: usize,
        text: String,
        started_ms: u64,
        duration_ms: Option<u64>,
        complete: bool,
    },
    ToolCall(ToolCallNode),
    Approval {
        id: String,
        tool_use_id: Option<String>,
        title: Option<String>,
        kind: Option<String>,
        resolved: Option<String>,
        refused: Option<String>,
    },
    SystemNotice {
        subtype: String,
        message: String,
        detail: Option<String>,
    },
    /// A hook that ran. Hooks in a row for the same thing are drawn as one line.
    Hook(HookNote),
    /// The end of a top-level turn: how long it ran and whether it failed.
    TurnEnd {
        duration_ms: Option<u64>,
        is_error: bool,
    },
}

/// State of a single tool invocation, including an isolated child arena for
/// subagent frames (`parent_tool_use_id`).
#[derive(Clone, Debug)]
pub struct ToolCallNode {
    pub tool_use_id: String,
    pub name: String,
    pub input: Value,
    pub output: String,
    pub progress: String,
    pub is_error: bool,
    pub complete: bool,
    /// The turn was over before this tool answered.
    pub cut_off: bool,
    pub duration_ms: Option<u64>,
    pub diff: Option<Arc<DiffSummary>>,
    pub approval_id: Option<String>,
    pub approval_status: Option<String>,
    /// Isolated child blocks routed strictly via `parent_tool_use_id`.
    pub child_blocks: Vec<BlockState>,
    child_tool_index: HashMap<String, usize>,
}

impl ToolCallNode {
    pub fn new(tool_use_id: String, name: String, input: Value) -> Self {
        let diff = diff_from_tool_input(&name, &input).map(Arc::new);
        Self::new_with_diff(tool_use_id, name, input, diff)
    }

    pub fn new_with_diff(
        tool_use_id: String,
        name: String,
        input: Value,
        diff: Option<Arc<DiffSummary>>,
    ) -> Self {
        Self {
            tool_use_id,
            name,
            input,
            output: String::new(),
            progress: String::new(),
            is_error: false,
            complete: false,
            cut_off: false,
            duration_ms: None,
            diff,
            approval_id: None,
            approval_status: None,
            child_blocks: Vec::new(),
            child_tool_index: HashMap::new(),
        }
    }

    /// True if this tool is a read-only exploration call that may fold into an
    /// `ActivityGroup` (unless it errored or has a pending approval).
    pub fn is_foldable_read_only(&self) -> bool {
        is_read_only_tool(&self.name) && !self.is_error && self.approval_id.is_none()
    }

    /// True if this tool or any nested subagent child is still running or awaiting approval.
    pub fn has_active_nested(&self) -> bool {
        if self.approval_id.is_some() && self.approval_status.is_none() {
            return true;
        }
        self.child_blocks.iter().any(|b| match &b.kind {
            BlockKind::ToolCall(t) => !t.complete || t.has_active_nested(),
            BlockKind::AssistantText { complete, .. } | BlockKind::Thinking { complete, .. } => !complete,
            _ => false,
        })
    }

    /// One-line summary of the tool's primary target (file path, command, pattern, query).
    pub fn target_summary(&self) -> Option<String> {
        let obj = self.input.as_object()?;
        for key in ["file_path", "path", "command", "pattern", "query", "url", "description", "prompt"] {
            if let Some(s) = obj.get(key).and_then(Value::as_str) {
                let mut lines = s.lines().filter(|l| !l.trim().is_empty());
                let first = lines.next().unwrap_or("").trim();
                if !first.is_empty() {
                    let truncated: String = first.chars().take(80).collect();
                    // "…" also when more lines follow, so a one-line summary never reads as the whole input.
                    let more = first.chars().count() > 80 || lines.next().is_some();
                    return Some(if more { format!("{truncated}…") } else { truncated });
                }
            }
        }
        None
    }
}

/// Returns true iff `name` is a read-only exploration tool that folds into an
/// `ActivityGroup`.
pub fn is_read_only_tool(name: &str) -> bool {
    matches!(name, "Read" | "Grep" | "Glob" | "LS" | "WebFetch" | "WebSearch")
}

/// Projected row in the virtualized timeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimelineRow {
    User {
        row_key: String,
        block_index: usize,
    },
    AssistantText {
        row_key: String,
        block_index: usize,
    },
    Thinking {
        row_key: String,
        block_index: usize,
    },
    ActivityGroup {
        row_key: String,
        preceding_thinking: Option<usize>,
        tool_indices: Vec<usize>,
    },
    ToolCall {
        row_key: String,
        block_index: usize,
    },
    Approval {
        row_key: String,
        block_index: usize,
    },
    SystemNotice {
        row_key: String,
        block_index: usize,
    },
    /// Hooks that ran one after another for the same thing, `first..end` in `blocks`.
    Hooks {
        row_key: String,
        first: usize,
        end: usize,
    },
    TurnEnd {
        row_key: String,
        block_index: usize,
    },
}

impl TimelineRow {
    pub fn row_key(&self) -> &str {
        match self {
            TimelineRow::User { row_key, .. }
            | TimelineRow::AssistantText { row_key, .. }
            | TimelineRow::Thinking { row_key, .. }
            | TimelineRow::ActivityGroup { row_key, .. }
            | TimelineRow::ToolCall { row_key, .. }
            | TimelineRow::Approval { row_key, .. }
            | TimelineRow::SystemNotice { row_key, .. }
            | TimelineRow::Hooks { row_key, .. }
            | TimelineRow::TurnEnd { row_key, .. } => row_key,
        }
    }
}

/// Extracted Plan tab state: todos + session facts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanState {
    pub todos: Vec<TodoItem>,
    pub harness: Option<String>,
    pub cwd: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    pub state: String,
    pub label: Option<String>,
    pub context_pct: Option<f32>,
    pub cost_usd: Option<f64>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub elapsed_ms: Option<u64>,
}

/// Extracted file entry for the Files tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub path: String,
    pub edited: bool,
    pub read_count: usize,
    pub edit_count: usize,
    pub added: usize,
    pub removed: usize,
    pub latest_diff: Option<Arc<DiffSummary>>,
}

/// Extracted Files tab state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilesState {
    pub entries: BTreeMap<String, FileEntry>,
}

impl FilesState {
    pub fn record_tool(&mut self, name: &str, input: &Value, diff: Option<&Arc<DiffSummary>>) {
        let Some(obj) = input.as_object() else { return };
        let Some(path) = obj
            .get("file_path")
            .or_else(|| obj.get("path"))
            .or_else(|| obj.get("notebook_path"))
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
        else {
            return;
        };

        let entry = self.entries.entry(path.to_owned()).or_insert_with(|| FileEntry {
            path: path.to_owned(),
            edited: false,
            read_count: 0,
            edit_count: 0,
            added: 0,
            removed: 0,
            latest_diff: None,
        });

        match name {
            "Read" => entry.read_count += 1,
            "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => {
                entry.edited = true;
                entry.edit_count += 1;
                if let Some(d) = diff {
                    entry.added += d.added;
                    entry.removed += d.removed;
                    entry.latest_diff = Some(d.clone());
                }
            }
            _ => {}
        }
    }
}

/// Session capabilities advertised by the relay/harness.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapabilitiesState {
    pub slash_commands: Vec<SlashCommandInfo>,
    pub models: Vec<String>,
    pub model_info: Vec<ModelInfo>,
}

/// Pure, backend-agnostic store for one Astrolabe session pane.
#[derive(Clone, Debug)]
pub struct ThreadStore {
    pub session_id: String,
    pub connection: ConnectionState,
    pub last_seq: u64,
    pub earliest_seq: u64,
    pub blocks: Vec<BlockState>,
    next_block_id: u64,
    /// When each of your messages was sent (ms), by block id.
    sent_at: HashMap<u64, u64>,
    /// Lookup `(message_id, block_index)` → index in `blocks`.
    msg_block_index: HashMap<(String, usize), usize>,
    /// Lookup `tool_use_id` → index in `blocks`.
    tool_index: HashMap<String, usize>,
    /// Lookup `approval_id` → index in `blocks` (either ToolCall or Approval block).
    approval_index: HashMap<String, usize>,
    /// Approval ids asked and not yet answered, for the "Waiting on you" status line.
    open_approvals: HashSet<String>,
    /// Lookup optimistic `client_id` → index in `blocks`.
    optimistic_user_index: HashMap<String, usize>,

    // Two-stage incremental timeline projection:
    /// Number of leading blocks in `blocks` already projected into `settled_rows`.
    settled_block_count: usize,
    settled_rows: Vec<TimelineRow>,
    live_rows: Vec<TimelineRow>,
    timeline_dirty_from: Option<usize>,

    // UI state preserved across `reseed`:
    pub user_toggled: HashMap<String, bool>,
    pub force_expand_all: bool,
    pub scroll_mode: ScrollMode,
    pub active_tab: SessionTab,
    pub composer_draft: String,

    // Queued/steering tray & suggestions:
    pub queued_messages: Vec<QueuedMessage>,
    pub prompt_suggestions: Vec<String>,
    pub last_error: Option<String>,
    pub handoff_status: Option<String>,
    /// The terminal the relay handed this session to (CAM-2824), waiting for the view
    /// to open it in place of the Chat pane. Taken once with [`Self::take_terminal_handoff`].
    pending_terminal_handoff: Option<TerminalHandoff>,
    /// A terminal handoff this pane asked for and the relay has not answered yet: only then
    /// does a terminal handoff Ack open anything.
    terminal_handoff_outstanding: bool,

    /// A Stop on its way: from the press until the agent is no longer busy.
    stopping: Option<Stopping>,

    // Extracted tab states:
    pub plan: PlanState,
    /// The model and effort the agent last confirmed.
    settled: (Option<String>, Option<String>),
    pub files: FilesState,
    pub capabilities: CapabilitiesState,
}

/// A Stop the operator asked for and the agent has not finished yet.
#[derive(Debug, Clone, Copy)]
pub struct Stopping {
    pub since: std::time::Instant,
    /// Stop, which ends the agent's process; not Esc, which ends only its turn.
    pub ends_agent: bool,
}

/// The program a terminal handoff runs: the relay's `handoff` Ack `data` (`argv`, `cwd`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalHandoff {
    pub argv: Vec<String>,
    pub cwd: String,
}

/// Reads a `handoff` Ack that names a terminal program. A `ui` handoff's Ack (`sessionId`,
/// `mode`), an empty argv, or a non-string part names none.
pub fn terminal_handoff_of(op: &str, data: Option<&Value>) -> Option<TerminalHandoff> {
    if op != "handoff" {
        return None;
    }
    let data = data?;
    let argv: Vec<String> = data
        .get("argv")?
        .as_array()?
        .iter()
        .map(|a| a.as_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    if argv.first().is_none_or(|p| p.trim().is_empty()) {
        return None;
    }
    let cwd = data.get("cwd").and_then(Value::as_str).unwrap_or_default().to_owned();
    Some(TerminalHandoff { argv, cwd })
}

/// Closes a block its turn left open. False when there was nothing to close.
fn close_open(kind: &mut BlockKind) -> bool {
    match kind {
        BlockKind::AssistantText { complete, .. } | BlockKind::Thinking { complete, .. } => !std::mem::replace(complete, true),
        BlockKind::ToolCall(node) => {
            // A finished tool's subagent may still be at work in the background.
            if node.complete {
                return false;
            }
            node.complete = true;
            node.cut_off = true;
            for b in &mut node.child_blocks {
                if close_open(&mut b.kind) {
                    b.version += 1;
                }
            }
            true
        }
        _ => false,
    }
}

impl ThreadStore {
    pub fn new(session_id: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            connection: ConnectionState::Connecting,
            last_seq: 0,
            earliest_seq: 0,
            blocks: Vec::new(),
            next_block_id: 1,
            sent_at: HashMap::new(),
            msg_block_index: HashMap::new(),
            tool_index: HashMap::new(),
            approval_index: HashMap::new(),
            open_approvals: HashSet::new(),
            optimistic_user_index: HashMap::new(),
            settled_block_count: 0,
            settled_rows: Vec::new(),
            live_rows: Vec::new(),
            timeline_dirty_from: None,
            user_toggled: HashMap::new(),
            force_expand_all: false,
            scroll_mode: ScrollMode::PinnedBottom,
            active_tab: SessionTab::Chat,
            composer_draft: String::new(),
            queued_messages: Vec::new(),
            prompt_suggestions: Vec::new(),
            last_error: None,
            handoff_status: None,
            pending_terminal_handoff: None,
            terminal_handoff_outstanding: false,
            stopping: None,
            plan: PlanState::default(),
            settled: (None, None),
            files: FilesState::default(),
            capabilities: CapabilitiesState::default(),
        }
    }

    /// The terminal handoff the relay acknowledged, if one is waiting to be opened.
    pub fn take_terminal_handoff(&mut self) -> Option<TerminalHandoff> {
        self.pending_terminal_handoff.take()
    }

    /// This pane sent a terminal handoff request; its Ack may open a terminal once.
    pub fn terminal_handoff_requested(&mut self) {
        self.terminal_handoff_outstanding = true;
        self.handoff_status = Some("terminal: requested".into());
    }

    /// Opening the handed-off terminal failed after its Ack was consumed.
    pub fn terminal_handoff_failed(&mut self, error: &str) {
        self.handoff_status = Some("terminal: failed".into());
        self.last_error = Some(format!("Open in terminal: {error}"));
    }

    /// True when the agent is actively executing a turn.
    pub fn is_busy(&self) -> bool {
        matches!(self.plan.state.as_str(), "working" | "running" | "streaming" | "thinking")
    }

    /// True while the agent is busy and an approval it asked for is still unanswered.
    /// An idle session never reads as waiting, so an ask left open by a stopped turn
    /// does not leave a stale "Waiting on you".
    pub fn waiting_on_approval(&self) -> bool {
        self.is_busy() && !self.open_approvals.is_empty()
    }

    /// When the message in block `id` was sent, in ms.
    pub fn sent_at(&self, id: u64) -> Option<u64> {
        self.sent_at.get(&id).copied()
    }

    /// Total number of projected timeline rows.
    pub fn timeline_len(&self) -> usize {
        self.settled_rows.len() + self.live_rows.len()
    }

    /// Fetches a projected timeline row by index without allocating.
    pub fn timeline_row(&self, ix: usize) -> Option<&TimelineRow> {
        if ix < self.settled_rows.len() {
            self.settled_rows.get(ix)
        } else {
            self.live_rows.get(ix - self.settled_rows.len())
        }
    }

    /// Collects all projected timeline rows (useful for tests).
    #[cfg(test)]
    pub fn timeline_rows(&self) -> Vec<&TimelineRow> {
        self.settled_rows.iter().chain(self.live_rows.iter()).collect()
    }

    /// Per-row collapse/expand formula:
    /// `force_expand_all || user_override.unwrap_or(default_open || has_active_nested)`.
    pub fn is_row_open(&self, row_key: &str, default_open: bool, has_active_nested: bool) -> bool {
        self.force_expand_all
            || self
                .user_toggled
                .get(row_key)
                .copied()
                .unwrap_or(default_open || has_active_nested)
    }

    /// Toggles a row's user override state.
    pub fn toggle_row(&mut self, row_key: &str, default_open: bool, has_active_nested: bool) {
        let currently_open = self.is_row_open(row_key, default_open, has_active_nested);
        self.user_toggled.insert(row_key.to_owned(), !currently_open);
    }

    /// Records an optimistic user message immediately on Send (when idle) or
    /// pushes it into the queued/steering tray (when busy).
    pub fn record_local_send(&mut self, client_id: String, text: String, behavior: Option<String>) {
        if let Some(b) = behavior {
            self.queued_messages.push(QueuedMessage { client_id, text, behavior: b });
        } else {
            let idx = self.push_block(BlockKind::User {
                message_id: String::new(),
                text,
                client_id: Some(client_id.clone()),
                optimistic: true,
            });
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
            self.sent_at.insert(self.blocks[idx].id, now);
            self.optimistic_user_index.insert(client_id, idx);
            self.reproject_incremental();
        }
        self.prompt_suggestions.clear();
    }

    /// The Stop the operator is waiting on, if any.
    pub fn stopping(&self) -> Option<Stopping> {
        self.stopping
    }

    /// A Stop (`ends_agent`) or an Esc went to the relay. A second one keeps the first one's time.
    pub fn stop_sent(&mut self, ends_agent: bool) {
        if !self.is_busy() {
            return;
        }
        let since = self.stopping.map_or_else(std::time::Instant::now, |s| s.since);
        let ends_agent = ends_agent || self.stopping.is_some_and(|s| s.ends_agent);
        self.stopping = Some(Stopping { since, ends_agent });
    }

    /// The connection dropped before the relay answered a Stop. Nobody knows if it arrived, so the
    /// chat goes back to what the relay last said; an agent that did end replays as idle.
    pub fn stop_lost(&mut self) {
        self.stopping = None;
    }

    /// The agent is no longer busy: closes what its turn left open and, after a Stop, says so.
    fn turn_over(&mut self) {
        for idx in (0..self.blocks.len()).rev() {
            let b = &mut self.blocks[idx];
            if matches!(b.kind, BlockKind::TurnEnd { .. }) {
                break;
            }
            if close_open(&mut b.kind) {
                b.version += 1;
                self.mark_dirty(idx);
            }
        }
        if self.stopping.take().is_some() {
            self.push_block(BlockKind::SystemNotice {
                subtype: String::new(),
                message: "Stopped. Send a message to go on.".into(),
                detail: None,
            });
        }
    }

    /// The text of the messages that never left this app (`unsent`), oldest first, taken out of
    /// the chat and the tray. A message the relay has may have been read, so it is not given
    /// back; it leaves the tray only when the Stop was `sent`, as the agent still gets it otherwise.
    pub fn take_back_unsent(&mut self, unsent: &HashSet<String>, sent: bool) -> Vec<String> {
        let mut back: Vec<String> = self
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::User { text, client_id: Some(id), optimistic: true, .. } if unsent.contains(id) => Some(text.clone()),
                _ => None,
            })
            .collect();
        back.extend(self.queued_messages.iter().filter(|q| unsent.contains(&q.client_id)).map(|q| q.text.clone()));
        self.queued_messages.retain(|q| !sent && !unsent.contains(&q.client_id));
        self.discard_optimistic_users();
        back
    }

    /// Ids of the messages the relay has not echoed: some may still be waiting in the client.
    pub fn unechoed(&self) -> Vec<String> {
        self.optimistic_user_index.keys().cloned().chain(self.queued_messages.iter().map(|q| q.client_id.clone())).collect()
    }

    /// The connection ended for good (a version mismatch): retrying won't help.
    fn connection_closed(&self) -> bool {
        matches!(self.connection, ConnectionState::Error(_))
    }

    /// Notes a message the client refused (offline queue full, or the connection
    /// ended for good); the text stays
    /// in the composer.
    pub fn record_not_sent(&mut self) {
        let message = if self.connection_closed() {
            "Not sent: this chat can't reach the relay (see the error under the box). Your text is still in the box."
        } else {
            "Not sent: the relay is offline or busy, and too many messages are waiting. Your text is still in the box."
        };
        self.push_block(BlockKind::SystemNotice {
            subtype: "error".into(),
            message: message.into(),
            detail: None,
        });
        self.reproject_incremental();
    }

    /// Notes a Stop or Interrupt the client could not send (relay offline or
    /// the request queue full).
    pub fn record_control_not_sent(&mut self, what: &str, gave_back: bool) {
        let mut message = if self.connection_closed() {
            format!("{what} not sent: this chat can't reach the relay (see the error under the box).")
        } else {
            format!("{what} not sent: the relay is offline or busy. Try again in a moment.")
        };
        if gave_back {
            message.push_str(" Messages that had not been sent are back in the box.");
        }
        self.push_block(BlockKind::SystemNotice { subtype: "error".into(), message, detail: None });
        self.reproject_incremental();
    }

    pub fn push_error_notice(&mut self, message: String) {
        self.push_block(BlockKind::SystemNotice { subtype: "error".into(), message, detail: None });
        self.reproject_incremental();
    }

    /// Removes optimistic user bubbles that were discarded by Stop or cancel-queued Interrupt,
    /// rebuilding block index maps cleanly so no stale indices remain (herdr-app#219).
    pub fn discard_optimistic_users(&mut self) -> bool {
        if self.optimistic_user_index.is_empty() {
            return false;
        }
        let before = self.blocks.len();
        self.blocks.retain(|b| !matches!(&b.kind, BlockKind::User { optimistic: true, .. }));
        self.optimistic_user_index.clear();
        if self.blocks.len() == before {
            return false;
        }
        self.msg_block_index.clear();
        self.tool_index.clear();
        self.approval_index.clear();
        for (idx, b) in self.blocks.iter().enumerate() {
            match &b.kind {
                BlockKind::AssistantText { message_id, block_index, .. }
                | BlockKind::Thinking { message_id, block_index, .. } => {
                    if !message_id.is_empty() {
                        self.msg_block_index.insert((message_id.clone(), *block_index), idx);
                    }
                }
                BlockKind::ToolCall(node) => {
                    self.tool_index.insert(node.tool_use_id.clone(), idx);
                    if let Some(aid) = &node.approval_id {
                        self.approval_index.insert(aid.clone(), idx);
                    }
                }
                BlockKind::Approval { id, .. } => {
                    self.approval_index.insert(id.clone(), idx);
                }
                _ => {}
            }
        }
        self.settled_rows.clear();
        self.settled_block_count = 0;
        self.live_rows.clear();
        self.timeline_dirty_from = Some(0);
        self.reproject_incremental();
        true
    }

    /// Takes one queued/steering message off the tray by `client_id`. `unsent`: the
    /// client still held it, so it never reaches the agent; otherwise a notice says the
    /// relay was handed it. The relay may have refused it: its `send` error names no message,
    /// so the notice does not claim the agent has it.
    pub fn withdraw_queued(&mut self, client_id: &str, unsent: bool) {
        let before = self.queued_messages.len();
        self.queued_messages.retain(|m| m.client_id != client_id);
        if self.queued_messages.len() != before && !unsent {
            self.push_error_notice(
                "Too late to withdraw: the message was already handed to the relay. If the relay took it, the agent may still act on it.".into(),
            );
        }
    }

    /// Applies one `SessionSocketFrame` from `astrolabe-relay` and updates the
    /// incremental timeline projection.
    #[cfg(test)]
    pub fn apply_frame(&mut self, frame: SessionSocketFrame) {
        self.apply_frames([frame]);
    }

    pub fn apply_frames(&mut self, frames: impl IntoIterator<Item = SessionSocketFrame>) {
        let mut any = false;
        for frame in frames {
            any = true;
            match frame {
                SessionSocketFrame::Seed { earliest_seq, latest_seq, events, .. } => {
                    self.earliest_seq = earliest_seq;
                    for ev in events {
                        self.ingest_logged_event(ev);
                    }
                    self.last_seq = self.last_seq.max(latest_seq);
                }
                SessionSocketFrame::Reseed { reason, latest_seq, .. } if reason == "event_log_disabled" => {
                    // The relay keeps no log, so there is nothing to replay: keep the
                    // transcript and note that events may be missing.
                    self.last_error = Some("relay event log is off; some updates may be missing".into());
                    self.last_seq = self.last_seq.max(latest_seq);
                }
                SessionSocketFrame::Reseed { earliest_seq, latest_seq, events, .. } => {
                    self.reset_arena_for_reseed();
                    // The replay runs through old turns; none of their ends is this Stop's.
                    let stopping = self.stopping.take();
                    // A reseed after a relay restart replays seqs at or below the old
                    // `last_seq`; start over so they are not dropped as already seen.
                    self.last_seq = 0;
                    self.earliest_seq = earliest_seq;
                    for ev in events {
                        self.ingest_logged_event(ev);
                    }
                    self.last_seq = self.last_seq.max(latest_seq);
                    self.stopping = stopping;
                    if stopping.is_some() && !self.is_busy() {
                        self.turn_over();
                    }
                }
                SessionSocketFrame::Live { seq, .. } => {
                    self.connection = ConnectionState::Live;
                    self.last_seq = self.last_seq.max(seq);
                }
                SessionSocketFrame::Event { event } => {
                    self.ingest_logged_event(event);
                }
                SessionSocketFrame::Ack { op, data } => {
                    self.last_error = None;
                    if let Some(handoff) = terminal_handoff_of(&op, data.as_ref())
                        .filter(|_| std::mem::take(&mut self.terminal_handoff_outstanding))
                    {
                        self.handoff_status = Some("terminal: opening".into());
                        self.pending_terminal_handoff = Some(handoff);
                    }
                    // The relay has ended the agent, which may leave no other event behind.
                    if op == "stop" && (self.is_busy() || self.stopping.is_some()) {
                        self.plan.state = "idle".into();
                        self.turn_over();
                    }
                }
                // The client reads the hello itself (CAM-2821); none reaches the store.
                SessionSocketFrame::Hello { .. } => {}
                SessionSocketFrame::Error { op, error, hint, .. } => {
                    if op == "handoff" {
                        self.terminal_handoff_outstanding = false;
                    }
                    if matches!(op.as_str(), "stop" | "interrupt") {
                        self.stopping = None;
                    }
                    let what = match op.as_str() {
                        "send" => format!("Not sent: {error}"),
                        "stop" | "interrupt" => format!("Couldn't stop: {error}"),
                        _ => format!("{op}: {error}"),
                    };
                    let hint = hint.as_deref().map(str::trim).filter(|h| !h.is_empty());
                    self.last_error = Some(crate::fork::astrolabe::with_hint(what, hint));
                }
            }
        }
        if any {
            self.reproject_incremental();
        }
    }

    fn reset_arena_for_reseed(&mut self) {
        self.last_seq = 0;
        self.blocks.clear();
        self.sent_at.clear();
        self.msg_block_index.clear();
        self.tool_index.clear();
        self.approval_index.clear();
        self.open_approvals.clear();
        self.optimistic_user_index.clear();
        self.settled_block_count = 0;
        self.settled_rows.clear();
        self.live_rows.clear();
        self.timeline_dirty_from = Some(0);
        self.files = FilesState::default();
        self.plan.todos.clear();
        self.prompt_suggestions.clear();
    }

    fn push_block(&mut self, kind: BlockKind) -> usize {
        let id = self.next_block_id;
        self.next_block_id += 1;
        let idx = self.blocks.len();
        self.blocks.push(BlockState { id, version: 1, kind });
        self.mark_dirty(idx);
        idx
    }

    /// A notice from the agent. Ones nobody can use are left out, and a retry takes the place of the one before it.
    fn take_notice(&mut self, subtype: String, message: String, detail: Option<String>, hook: Option<HookRun>) {
        if subtype == "hook_response" {
            let ran = HookNote::new(&message, detail.as_deref(), hook);
            if ran.worth_showing() {
                self.push_block(BlockKind::Hook(ran));
            }
            return;
        }
        if notices::is_noise(&subtype) {
            return;
        }
        if subtype == "setting_refused" {
            // A pick shows at once; refused, it goes back to what the agent last said it runs.
            (self.plan.model, self.plan.effort) = self.settled.clone();
        }
        if subtype == "api_retry"
            && let Some(ix) = self.blocks.len().checked_sub(1)
            && let BlockState { version, kind: BlockKind::SystemNotice { subtype: was, message: words, .. }, .. } = &mut self.blocks[ix]
            && was == "api_retry"
        {
            *words = message;
            *version += 1;
            self.mark_dirty(ix);
            return;
        }
        self.push_block(BlockKind::SystemNotice { subtype, message, detail });
    }

    fn mark_dirty(&mut self, block_idx: usize) {
        self.timeline_dirty_from = Some(match self.timeline_dirty_from {
            Some(prev) => prev.min(block_idx),
            None => block_idx,
        });
    }

    fn ingest_logged_event(&mut self, logged: LoggedEvent) {
        if logged.seq > 0 && logged.seq <= self.last_seq {
            return;
        }
        if logged.seq > 0 {
            self.last_seq = logged.seq;
        }
        let ts_ms = logged.ts_ms;
        match logged.event {
            RelayEvent::SessionState { state, harness, cwd, model, effort, permission_mode, label, .. } => {
                if !state.is_empty() {
                    let was_busy = self.is_busy();
                    self.plan.state = state;
                    if !self.is_busy() && (was_busy || self.stopping.is_some()) {
                        self.turn_over();
                    }
                }
                if harness.is_some() {
                    self.plan.harness = harness;
                }
                if cwd.is_some() {
                    self.plan.cwd = cwd;
                }
                if model.is_some() {
                    self.settled.0 = model.clone();
                    self.plan.model = model;
                }
                if effort.is_some() {
                    self.settled.1 = effort.clone();
                    self.plan.effort = effort;
                }
                if let Some(pm) = permission_mode {
                    self.plan.permission_mode = Some(reported_mode(pm));
                }
                if label.is_some() {
                    self.plan.label = label;
                }
            }

            RelayEvent::UserMessage { message_id, text, client_id, queued, behavior, .. } => {
                if let Some(cid) = &client_id {
                    self.queued_messages.retain(|q| &q.client_id != cid);
                    if let Some(&idx) = self.optimistic_user_index.get(cid) {
                        if let Some(b) = self.blocks.get_mut(idx) {
                            if let BlockKind::User { message_id: mid, text: t, optimistic, .. } = &mut b.kind {
                                if !message_id.is_empty() {
                                    *mid = message_id;
                                }
                                *t = text;
                                *optimistic = false;
                                b.version += 1;
                                self.mark_dirty(idx);
                                return;
                            }
                        }
                    }
                }
                if queued {
                    let cid = client_id.unwrap_or_else(|| message_id.clone());
                    if !self.queued_messages.iter().any(|q| q.client_id == cid) {
                        self.queued_messages.push(QueuedMessage {
                            client_id: cid,
                            text,
                            behavior: behavior.unwrap_or_else(|| "followUp".into()),
                        });
                    }
                    return;
                }
                let idx = self.push_block(BlockKind::User {
                    message_id,
                    text,
                    client_id,
                    optimistic: false,
                });
                self.sent_at.insert(self.blocks[idx].id, ts_ms);
            }

            RelayEvent::BlockStart {
                message_id,
                block_index,
                kind,
                tool_use_id,
                tool_name,
                parent_tool_use_id,
                ..
            } => {
                if let Some(parent_id) = parent_tool_use_id {
                    self.ingest_subagent_block_start(&parent_id, message_id, block_index, kind, tool_use_id, tool_name, ts_ms);
                    return;
                }
                let idx = match kind.as_str() {
                    "thinking" => self.push_block(BlockKind::Thinking {
                        message_id: message_id.clone(),
                        block_index,
                        text: String::new(),
                        started_ms: ts_ms,
                        duration_ms: None,
                        complete: false,
                    }),
                    "tool_use" | "tool" => {
                        let tid = tool_use_id.unwrap_or_else(|| format!("{message_id}:{block_index}"));
                        let tname = tool_name.unwrap_or_else(|| "Tool".into());
                        if let Some(&existing) = self.tool_index.get(&tid) {
                            existing
                        } else {
                            let i = self.push_block(BlockKind::ToolCall(ToolCallNode::new(tid.clone(), tname, Value::Null)));
                            self.tool_index.insert(tid, i);
                            i
                        }
                    }
                    _ => self.push_block(BlockKind::AssistantText {
                        message_id: message_id.clone(),
                        block_index,
                        text: String::new(),
                        scanner: IncrementalMarkdownScanner::default(),
                        chunks: MarkdownChunks::default(),
                        complete: false,
                    }),
                };
                if !message_id.is_empty() {
                    self.msg_block_index.insert((message_id, block_index), idx);
                }
            }

            RelayEvent::BlockStop { message_id, block_index, duration_ms, parent_tool_use_id, .. } => {
                if let Some(parent_id) = parent_tool_use_id {
                    self.ingest_subagent_block_stop(&parent_id, &message_id, block_index, duration_ms, ts_ms);
                    return;
                }
                let target = self
                    .msg_block_index
                    .get(&(message_id, block_index))
                    .copied()
                    .or_else(|| self.blocks.len().checked_sub(1));
                if let Some(idx) = target {
                    if let Some(b) = self.blocks.get_mut(idx) {
                        match &mut b.kind {
                            BlockKind::AssistantText { complete, .. } => *complete = true,
                            BlockKind::Thinking { complete, started_ms, duration_ms: dur, .. } => {
                                *complete = true;
                                *dur = duration_ms.or_else(|| ts_ms.checked_sub(*started_ms));
                            }
                            _ => {}
                        }
                        b.version += 1;
                        self.mark_dirty(idx);
                    }
                }
            }

            RelayEvent::TurnDelta { message_id, channel, text, block_index, parent_tool_use_id, .. } => {
                // The relay's `kind` also carries `input_json` (tool input) and `error`. Errors
                // (spawn failure, handed off, harness errors) show as a notice; tool input is
                // not message text.
                if channel == "error" {
                    self.push_block(BlockKind::SystemNotice { subtype: "error".into(), message: text, detail: None });
                    return;
                }
                if channel != "text" && channel != "thinking" {
                    return;
                }
                if let Some(parent_id) = parent_tool_use_id {
                    self.ingest_subagent_delta(&parent_id, message_id.as_deref(), &channel, &text, block_index, ts_ms);
                    return;
                }
                let is_thinking = channel == "thinking";
                let key = message_id.as_ref().zip(block_index).map(|(m, i)| (m.clone(), i));
                let found_idx = key.as_ref().and_then(|k| self.msg_block_index.get(k).copied()).or_else(|| {
                    self.blocks.last().and_then(|last| {
                        let matches = match &last.kind {
                            BlockKind::Thinking { complete, .. } => is_thinking && !*complete,
                            BlockKind::AssistantText { complete, .. } => !is_thinking && !*complete,
                            _ => false,
                        };
                        matches.then_some(self.blocks.len() - 1)
                    })
                });

                let idx = if let Some(i) = found_idx {
                    i
                } else {
                    let mid = message_id.unwrap_or_default();
                    let bix = block_index.unwrap_or(0);
                    let i = if is_thinking {
                        self.push_block(BlockKind::Thinking {
                            message_id: mid.clone(),
                            block_index: bix,
                            text: String::new(),
                            started_ms: ts_ms,
                            duration_ms: None,
                            complete: false,
                        })
                    } else {
                        self.push_block(BlockKind::AssistantText {
                            message_id: mid.clone(),
                            block_index: bix,
                            text: String::new(),
                            scanner: IncrementalMarkdownScanner::default(),
                            chunks: MarkdownChunks::default(),
                            complete: false,
                        })
                    };
                    if !mid.is_empty() {
                        self.msg_block_index.insert((mid, bix), i);
                    }
                    i
                };

                if let Some(b) = self.blocks.get_mut(idx) {
                    match &mut b.kind {
                        BlockKind::Thinking { text: buf, .. } => {
                            buf.push_str(&text);
                        }
                        BlockKind::AssistantText { text: buf, scanner, chunks, .. } => {
                            buf.push_str(&text);
                            scanner.push_delta(buf, &text, chunks);
                        }
                        _ => {}
                    }
                    b.version += 1;
                    self.mark_dirty(idx);
                }
            }

            RelayEvent::ToolCall { tool_use_id, name, input, parent_tool_use_id, .. } => {
                if let Some(parent_id) = parent_tool_use_id {
                    self.ingest_subagent_tool_call(&parent_id, tool_use_id, name, input);
                    return;
                }
                let diff = diff_from_tool_input(&name, &input).map(Arc::new);
                self.files.record_tool(&name, &input, diff.as_ref());

                if let Some(&idx) = self.tool_index.get(&tool_use_id) {
                    if let Some(b) = self.blocks.get_mut(idx) {
                        if let BlockKind::ToolCall(node) = &mut b.kind {
                            if !name.is_empty() {
                                node.name = name;
                            }
                            node.input = input;
                            node.diff = diff;
                            b.version += 1;
                            self.mark_dirty(idx);
                            return;
                        }
                    }
                }
                let node = ToolCallNode::new_with_diff(tool_use_id.clone(), name, input, diff);
                let idx = self.push_block(BlockKind::ToolCall(node));
                self.tool_index.insert(tool_use_id, idx);
            }

            RelayEvent::ToolProgress { tool_use_id, output, elapsed_ms, parent_tool_use_id, .. } => {
                if let Some(parent_id) = parent_tool_use_id {
                    self.ingest_subagent_tool_progress(&parent_id, &tool_use_id, &output, elapsed_ms);
                    return;
                }
                if let Some(&idx) = self.tool_index.get(&tool_use_id) {
                    if let Some(b) = self.blocks.get_mut(idx) {
                        if let BlockKind::ToolCall(node) = &mut b.kind {
                            node.progress.push_str(&output);
                            if elapsed_ms.is_some() {
                                node.duration_ms = elapsed_ms;
                            }
                            b.version += 1;
                        }
                    }
                }
            }

            RelayEvent::ToolResult { tool_use_id, output, is_error, duration_ms, parent_tool_use_id, .. } => {
                if let Some(parent_id) = parent_tool_use_id {
                    self.ingest_subagent_tool_result(&parent_id, &tool_use_id, output, is_error, duration_ms);
                    return;
                }
                if let Some(&idx) = self.tool_index.get(&tool_use_id) {
                    if let Some(b) = self.blocks.get_mut(idx) {
                        if let BlockKind::ToolCall(node) = &mut b.kind {
                            node.output = output;
                            node.is_error = is_error;
                            node.complete = true;
                            node.cut_off = false;
                            if duration_ms.is_some() {
                                node.duration_ms = duration_ms;
                            }
                            b.version += 1;
                            self.mark_dirty(idx);
                        }
                    }
                }
            }

            RelayEvent::ApprovalRequest { id, tool_use_id, title, kind, .. } => {
                if let Some(tid) = &tool_use_id {
                    if let Some(&idx) = self.tool_index.get(tid) {
                        if let Some(b) = self.blocks.get_mut(idx) {
                            if let BlockKind::ToolCall(node) = &mut b.kind {
                                node.approval_id = Some(id.clone());
                                node.approval_status = None;
                                b.version += 1;
                                self.open_approvals.insert(id.clone());
                                self.approval_index.insert(id, idx);
                                self.mark_dirty(idx);
                                return;
                            }
                        }
                    }
                }
                let idx = self.push_block(BlockKind::Approval {
                    id: id.clone(),
                    tool_use_id,
                    title,
                    kind,
                    resolved: None,
                    refused: None,
                });
                self.open_approvals.insert(id.clone());
                self.approval_index.insert(id, idx);
            }

            RelayEvent::ApprovalResolved { id, decision, .. } => {
                self.open_approvals.remove(&id);
                if let Some(&idx) = self.approval_index.get(&id) {
                    if let Some(b) = self.blocks.get_mut(idx) {
                        match &mut b.kind {
                            BlockKind::ToolCall(node) => node.approval_status = Some(decision),
                            BlockKind::Approval { resolved, .. } => *resolved = Some(decision),
                            _ => {}
                        }
                        b.version += 1;
                        self.mark_dirty(idx);
                    }
                }
            }

            RelayEvent::ApprovalRefused { id, reason, .. } => {
                // A question whose answer was refused still waits; only `approval.resolved` ends it.
                let block = self.approval_index.get(&id).and_then(|&idx| self.blocks.get(idx));
                if !matches!(block.map(|b| &b.kind), Some(BlockKind::Approval { kind: Some(kind), .. }) if kind == QUESTION) {
                    self.open_approvals.remove(&id);
                }
                if let Some(&idx) = self.approval_index.get(&id) {
                    if let Some(b) = self.blocks.get_mut(idx) {
                        match &mut b.kind {
                            BlockKind::ToolCall(node) => node.approval_status = Some(format!("refused: {reason}")),
                            BlockKind::Approval { refused, .. } => *refused = Some(reason),
                            _ => {}
                        }
                        b.version += 1;
                        self.mark_dirty(idx);
                    }
                }
            }

            RelayEvent::UsageUpdate {
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cost_usd,
                context_pct,
                model,
                parent_tool_use_id,
                ..
            } => {
                // Strict subagent isolation: never let subagent usage overwrite top-level metrics.
                if parent_tool_use_id.is_some() {
                    return;
                }
                self.plan.input_tokens = input_tokens;
                self.plan.output_tokens = output_tokens;
                self.plan.cache_read_tokens = cache_read_tokens;
                if cost_usd.is_some() {
                    self.plan.cost_usd = cost_usd;
                }
                if context_pct.is_some() {
                    self.plan.context_pct = context_pct;
                }
                if model.is_some() {
                    self.settled.0 = model.clone();
                    self.plan.model = model;
                }
            }

            RelayEvent::TodoUpdate { items, .. } => {
                self.plan.todos = items;
            }

            RelayEvent::SystemNotice { subtype, message, detail, hook, .. } => self.take_notice(subtype, message, detail, hook),

            RelayEvent::SessionCapabilities { model, effort, permission_mode, slash_commands, models, model_info, .. } => {
                if model.is_some() {
                    self.settled.0 = model.clone();
                    self.plan.model = model;
                }
                if effort.is_some() {
                    self.settled.1 = effort.clone();
                    self.plan.effort = effort;
                }
                if let Some(pm) = permission_mode {
                    self.plan.permission_mode = Some(reported_mode(pm));
                }
                if !slash_commands.is_empty() {
                    self.capabilities.slash_commands = slash_commands;
                }
                if !models.is_empty() {
                    self.capabilities.models = models;
                    self.capabilities.model_info = model_info;
                }
            }

            RelayEvent::PromptSuggestion { suggestions, .. } => {
                self.prompt_suggestions = suggestions;
            }

            RelayEvent::TurnEnd { duration_ms, cost_usd, is_error, parent_tool_use_id, .. } => {
                // Strict subagent isolation: subagent turn.end never ends the top-level turn.
                if parent_tool_use_id.is_some() {
                    return;
                }
                if duration_ms.is_some() {
                    self.plan.elapsed_ms = duration_ms;
                }
                if cost_usd.is_some() {
                    self.plan.cost_usd = cost_usd;
                }
                // A turn the operator stopped did not fail, whatever the agent calls it.
                let stopped = self.stopping.is_some();
                self.plan.state = if is_error && !stopped { "error".into() } else { "idle".into() };
                self.turn_over();
                if stopped {
                    return;
                }
                // One end row per turn, even if the relay repeats the event.
                if !matches!(self.blocks.last().map(|b| &b.kind), Some(BlockKind::TurnEnd { .. })) {
                    self.push_block(BlockKind::TurnEnd { duration_ms, is_error });
                }
            }

            RelayEvent::HandoffState { target, status, .. } => {
                self.handoff_status = Some(format!("{target}: {status}"));
            }

            // A question of the agent's: its choices come from `state.json` (`astrolabe_question`), and
            // `approval.resolved` ends it. A form of any other kind has no card.
            RelayEvent::FormRequest { id, title, input_kind, .. } => {
                if input_kind.as_deref() == Some(QUESTION) && !self.approval_index.contains_key(&id) {
                    let idx = self.push_block(BlockKind::Approval { id: id.clone(), tool_use_id: None, title, kind: input_kind, resolved: None, refused: None });
                    self.open_approvals.insert(id.clone());
                    self.approval_index.insert(id, idx);
                }
            }

            RelayEvent::WidgetUpdate { .. }
            | RelayEvent::TurnSummary { .. }
            | RelayEvent::Unknown => {}
        }
    }

    // --- Subagent child arena routing (strictly isolated from root timeline) ---

    fn parent_tool_mut(&mut self, parent_tool_use_id: &str) -> Option<(usize, &mut ToolCallNode)> {
        let idx = *self.tool_index.get(parent_tool_use_id)?;
        let block = self.blocks.get_mut(idx)?;
        block.version += 1;
        match &mut block.kind {
            BlockKind::ToolCall(node) => Some((idx, node)),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ingest_subagent_block_start(
        &mut self,
        parent_id: &str,
        message_id: String,
        block_index: usize,
        kind: String,
        tool_use_id: Option<String>,
        tool_name: Option<String>,
        ts_ms: u64,
    ) {
        let next_id = self.next_block_id;
        self.next_block_id += 1;
        if let Some((parent_idx, parent)) = self.parent_tool_mut(parent_id) {
            let block_kind = match kind.as_str() {
                "thinking" => BlockKind::Thinking {
                    message_id,
                    block_index,
                    text: String::new(),
                    started_ms: ts_ms,
                    duration_ms: None,
                    complete: false,
                },
                "tool_use" | "tool" => {
                    let tid = tool_use_id.unwrap_or_else(|| format!("{message_id}:{block_index}"));
                    let tname = tool_name.unwrap_or_else(|| "Tool".into());
                    let child_idx = parent.child_blocks.len();
                    parent.child_tool_index.insert(tid.clone(), child_idx);
                    BlockKind::ToolCall(ToolCallNode::new(tid, tname, Value::Null))
                }
                _ => BlockKind::AssistantText {
                    message_id,
                    block_index,
                    text: String::new(),
                    scanner: IncrementalMarkdownScanner::default(),
                    chunks: MarkdownChunks::default(),
                    complete: false,
                },
            };
            parent.child_blocks.push(BlockState { id: next_id, version: 1, kind: block_kind });
            self.mark_dirty(parent_idx);
        }
    }

    fn ingest_subagent_block_stop(
        &mut self,
        parent_id: &str,
        _message_id: &str,
        _block_index: usize,
        duration_ms: Option<u64>,
        ts_ms: u64,
    ) {
        if let Some((parent_idx, parent)) = self.parent_tool_mut(parent_id) {
            if let Some(last) = parent.child_blocks.last_mut() {
                match &mut last.kind {
                    BlockKind::AssistantText { complete, .. } => *complete = true,
                    BlockKind::Thinking { complete, started_ms, duration_ms: dur, .. } => {
                        *complete = true;
                        *dur = duration_ms.or_else(|| ts_ms.checked_sub(*started_ms));
                    }
                    _ => {}
                }
                last.version += 1;
            }
            self.mark_dirty(parent_idx);
        }
    }

    fn ingest_subagent_delta(
        &mut self,
        parent_id: &str,
        message_id: Option<&str>,
        channel: &str,
        text: &str,
        block_index: Option<usize>,
        ts_ms: u64,
    ) {
        let next_id = self.next_block_id;
        self.next_block_id += 1;
        if let Some((parent_idx, parent)) = self.parent_tool_mut(parent_id) {
            let is_thinking = channel == "thinking";
            let need_new = match parent.child_blocks.last() {
                Some(b) => match &b.kind {
                    BlockKind::Thinking { complete, .. } => !is_thinking || *complete,
                    BlockKind::AssistantText { complete, .. } => is_thinking || *complete,
                    _ => true,
                },
                None => true,
            };
            if need_new {
                let kind = if is_thinking {
                    BlockKind::Thinking {
                        message_id: message_id.unwrap_or_default().to_owned(),
                        block_index: block_index.unwrap_or(0),
                        text: String::new(),
                        started_ms: ts_ms,
                        duration_ms: None,
                        complete: false,
                    }
                } else {
                    BlockKind::AssistantText {
                        message_id: message_id.unwrap_or_default().to_owned(),
                        block_index: block_index.unwrap_or(0),
                        text: String::new(),
                        scanner: IncrementalMarkdownScanner::default(),
                        chunks: MarkdownChunks::default(),
                        complete: false,
                    }
                };
                parent.child_blocks.push(BlockState { id: next_id, version: 1, kind });
            }
            if let Some(last) = parent.child_blocks.last_mut() {
                match &mut last.kind {
                    BlockKind::Thinking { text: buf, .. } => buf.push_str(text),
                    BlockKind::AssistantText { text: buf, scanner, chunks, .. } => {
                        buf.push_str(text);
                        scanner.push_delta(buf, text, chunks);
                    }
                    _ => {}
                }
                last.version += 1;
            }
        }
    }

    fn ingest_subagent_tool_call(&mut self, parent_id: &str, tool_use_id: String, name: String, input: Value) {
        let next_id = self.next_block_id;
        self.next_block_id += 1;
        if let Some((parent_idx, parent)) = self.parent_tool_mut(parent_id) {
            if let Some(&cidx) = parent.child_tool_index.get(&tool_use_id) {
                if let Some(b) = parent.child_blocks.get_mut(cidx) {
                    if let BlockKind::ToolCall(node) = &mut b.kind {
                        node.name = name;
                        node.diff = diff_from_tool_input(&node.name, &input).map(Arc::new);
                        node.input = input;
                        b.version += 1;
                        self.mark_dirty(parent_idx);
                        return;
                    }
                }
            }
            let cidx = parent.child_blocks.len();
            parent.child_tool_index.insert(tool_use_id.clone(), cidx);
            parent.child_blocks.push(BlockState {
                id: next_id,
                version: 1,
                kind: BlockKind::ToolCall(ToolCallNode::new(tool_use_id, name, input)),
            });
            self.mark_dirty(parent_idx);
        }
    }

    fn ingest_subagent_tool_progress(&mut self, parent_id: &str, tool_use_id: &str, output: &str, elapsed_ms: Option<u64>) {
        if let Some((parent_idx, parent)) = self.parent_tool_mut(parent_id) {
            if let Some(&cidx) = parent.child_tool_index.get(tool_use_id) {
                if let Some(b) = parent.child_blocks.get_mut(cidx) {
                    if let BlockKind::ToolCall(node) = &mut b.kind {
                        node.progress.push_str(output);
                        if elapsed_ms.is_some() {
                            node.duration_ms = elapsed_ms;
                        }
                        b.version += 1;
                    }
                }
            }
            self.mark_dirty(parent_idx);
        }
    }

    fn ingest_subagent_tool_result(
        &mut self,
        parent_id: &str,
        tool_use_id: &str,
        output: String,
        is_error: bool,
        duration_ms: Option<u64>,
    ) {
        if let Some((parent_idx, parent)) = self.parent_tool_mut(parent_id) {
            if let Some(&cidx) = parent.child_tool_index.get(tool_use_id) {
                if let Some(b) = parent.child_blocks.get_mut(cidx) {
                    if let BlockKind::ToolCall(node) = &mut b.kind {
                        node.output = output;
                        node.is_error = is_error;
                        node.complete = true;
                        node.cut_off = false;
                        if duration_ms.is_some() {
                            node.duration_ms = duration_ms;
                        }
                        b.version += 1;
                    }
                }
            }
            self.mark_dirty(parent_idx);
        }
    }

    // --- Two-stage incremental TimelineProjector ---

    fn reproject_incremental(&mut self) {
        let Some(dirty_from) = self.timeline_dirty_from.take() else {
            return;
        };

        // If a mutation touched a block inside the already-settled prefix,
        // rewind the settled prefix back to the row containing `dirty_from`.
        if dirty_from < self.settled_block_count {
            while let Some(last_row) = self.settled_rows.last() {
                let first_block = row_first_block_index(last_row);
                self.settled_rows.pop();
                self.settled_block_count = first_block;
                if first_block <= dirty_from {
                    break;
                }
            }
        }

        // Re-project only the live tail starting at `settled_block_count`.
        let mut tail = project_slice(&self.blocks, self.settled_block_count);

        // Promote settled rows from the front of `tail` into `settled_rows`,
        // keeping the last 2 rows in `live_rows` so trailing thinking/read-only
        // tool calls can still fold into the active group cleanly.
        if tail.len() > 2 {
            let promote = tail.len() - 2;
            for row in &tail[..promote] {
                self.settled_block_count = row_end_block_index(row);
            }
            self.settled_rows.extend(tail.drain(..promote));
            self.live_rows = tail;
        } else {
            self.live_rows = tail;
        }
    }
}

fn row_first_block_index(row: &TimelineRow) -> usize {
    match row {
        TimelineRow::User { block_index, .. }
        | TimelineRow::AssistantText { block_index, .. }
        | TimelineRow::Thinking { block_index, .. }
        | TimelineRow::ToolCall { block_index, .. }
        | TimelineRow::Approval { block_index, .. }
        | TimelineRow::SystemNotice { block_index, .. }
        | TimelineRow::TurnEnd { block_index, .. } => *block_index,
        TimelineRow::Hooks { first, .. } => *first,
        TimelineRow::ActivityGroup { preceding_thinking, tool_indices, .. } => {
            preceding_thinking.unwrap_or_else(|| tool_indices[0])
        }
    }
}

fn row_end_block_index(row: &TimelineRow) -> usize {
    match row {
        TimelineRow::User { block_index, .. }
        | TimelineRow::AssistantText { block_index, .. }
        | TimelineRow::Thinking { block_index, .. }
        | TimelineRow::ToolCall { block_index, .. }
        | TimelineRow::Approval { block_index, .. }
        | TimelineRow::SystemNotice { block_index, .. }
        | TimelineRow::TurnEnd { block_index, .. } => *block_index + 1,
        TimelineRow::Hooks { end, .. } => *end,
        TimelineRow::ActivityGroup { tool_indices, .. } => tool_indices.last().copied().unwrap_or(0) + 1,
    }
}

/// Deterministic projection of `blocks[start..]` into timeline rows, folding
/// consecutive read-only exploration tools (and their immediately preceding
/// thinking block) into `TimelineRow::ActivityGroup`.
fn project_slice(blocks: &[BlockState], start: usize) -> Vec<TimelineRow> {
    let mut rows = Vec::new();
    let mut i = start;
    while i < blocks.len() {
        let block = &blocks[i];
        match &block.kind {
            BlockKind::User { .. } => {
                rows.push(TimelineRow::User {
                    row_key: format!("user:{}", block.id),
                    block_index: i,
                });
                i += 1;
            }
            BlockKind::AssistantText { .. } => {
                rows.push(TimelineRow::AssistantText {
                    row_key: format!("text:{}", block.id),
                    block_index: i,
                });
                i += 1;
            }
            BlockKind::Thinking { .. } => {
                // If immediately followed by a foldable read-only tool call,
                // attach this thinking block to the ActivityGroup instead of
                // breaking or emitting a separate row.
                let next_is_foldable = blocks
                    .get(i + 1)
                    .is_some_and(|b| matches!(&b.kind, BlockKind::ToolCall(t) if t.is_foldable_read_only()));
                if next_is_foldable {
                    let thinking_idx = i;
                    let first_tool_id = blocks[i + 1].id;
                    let mut tool_indices = Vec::new();
                    let mut j = i + 1;
                    while j < blocks.len() {
                        match &blocks[j].kind {
                            BlockKind::ToolCall(t) if t.is_foldable_read_only() => {
                                tool_indices.push(j);
                                j += 1;
                            }
                            _ => break,
                        }
                    }
                    rows.push(TimelineRow::ActivityGroup {
                        row_key: format!("group:{first_tool_id}"),
                        preceding_thinking: Some(thinking_idx),
                        tool_indices,
                    });
                    i = j;
                } else {
                    rows.push(TimelineRow::Thinking {
                        row_key: format!("thinking:{}", block.id),
                        block_index: i,
                    });
                    i += 1;
                }
            }
            BlockKind::ToolCall(tool) => {
                if tool.is_foldable_read_only() {
                    let first_id = block.id;
                    let mut tool_indices = vec![i];
                    let mut j = i + 1;
                    while j < blocks.len() {
                        match &blocks[j].kind {
                            BlockKind::ToolCall(t) if t.is_foldable_read_only() => {
                                tool_indices.push(j);
                                j += 1;
                            }
                            _ => break,
                        }
                    }
                    rows.push(TimelineRow::ActivityGroup {
                        row_key: format!("group:{first_id}"),
                        preceding_thinking: None,
                        tool_indices,
                    });
                    i = j;
                } else {
                    rows.push(TimelineRow::ToolCall {
                        row_key: format!("tool:{}", tool.tool_use_id),
                        block_index: i,
                    });
                    i += 1;
                }
            }
            BlockKind::Approval { id, .. } => {
                rows.push(TimelineRow::Approval {
                    row_key: format!("approval:{id}"),
                    block_index: i,
                });
                i += 1;
            }
            BlockKind::SystemNotice { .. } => {
                rows.push(TimelineRow::SystemNotice {
                    row_key: format!("notice:{}", block.id),
                    block_index: i,
                });
                i += 1;
            }
            BlockKind::Hook(hook) => {
                let more = blocks[i..].iter().take_while(|b| matches!(&b.kind, BlockKind::Hook(h) if h.ran_for == hook.ran_for));
                let end = i + more.count();
                rows.push(TimelineRow::Hooks { row_key: format!("hooks:{}", block.id), first: i, end });
                i = end;
            }
            BlockKind::TurnEnd { .. } => {
                rows.push(TimelineRow::TurnEnd {
                    row_key: format!("turn-end:{}", block.id),
                    block_index: i,
                });
                i += 1;
            }
        }
    }
    rows
}

/// The mode a relay reports, kept for display even when it skips approvals (the pill only
/// ever sends a safe mode, but the operator must see `acceptEdits` or `auto` if a session runs
/// in one). Claude Code's `default` is shown as `manual`.
fn reported_mode(mode: String) -> String {
    if mode == "default" { "manual".into() } else { mode }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_refused_setting_goes_back_to_the_last_confirmed_one() {
        let mut store = ThreadStore::new("s1");
        let mut send = |store: &mut ThreadStore, seq: u64, event: serde_json::Value| {
            let frame = serde_json::json!({"frame": "event", "event": {"seq": seq, "sessionId": "s1", "event": event}});
            store.apply_frame(serde_json::from_value(frame).unwrap());
        };
        send(&mut store, 1, serde_json::json!({"type": "session.capabilities", "sessionId": "s1", "model": "opus", "effort": "low"}));
        store.plan.effort = Some("max".into());
        send(&mut store, 2, serde_json::json!({"type": "system.notice", "sessionId": "s1", "subtype": "setting_refused", "message": "Claude Code kept the effort as it was."}));
        assert_eq!((store.plan.model.as_deref(), store.plan.effort.as_deref()), (Some("opus"), Some("low")));
    }

    #[test]
    fn hooks_in_a_row_are_one_line_and_retries_replace_each_other() {
        let mut store = ThreadStore::new("s1");
        let notice = |seq, subtype: &str, message: &str, detail: Option<&str>| ev(seq, RelayEvent::SystemNotice {
            session_id: "s1".into(),
            subtype: subtype.into(),
            message: message.into(),
            detail: detail.map(Into::into),
            hook: None,
        });
        let mut events: Vec<_> = (1..=5).map(|n| notice(n, "hook_response", "SessionStart:startup", (n > 3).then_some("hi"))).collect();
        events.push(notice(6, "commands_changed", "commands_changed", None));
        events.push(notice(7, "hook_response", "PreToolUse:Bash", None));
        events.push(notice(8, "hook_response", "SessionStart:startup", None));
        // One at a time, as they arrive: the row grows across settled ones.
        for event in events {
            store.apply_frame(event);
        }
        assert_eq!(store.timeline_len(), 1);
        assert!(matches!(store.timeline_row(0), Some(TimelineRow::Hooks { first: 0, end: 6, .. })));
        for n in 9..12 {
            store.apply_frame(notice(n, "api_retry", &format!("attempt {}", n - 8), None));
        }
        assert_eq!(store.timeline_len(), 2);
        assert!(matches!(&store.blocks[6].kind, BlockKind::SystemNotice { message, .. } if message == "attempt 3"));
    }

    #[test]
    fn a_top_level_turn_end_adds_one_row() {
        let mut store = ThreadStore::new("s1");
        let end = |seq| ev(seq, RelayEvent::TurnEnd {
            session_id: "s1".into(),
            duration_ms: Some(1200),
            cost_usd: None,
            is_error: false,
            parent_tool_use_id: None,
        });
        store.apply_frame(ev(1, tool_call("t1", "Read", serde_json::json!({"file_path": "a.rs"}))));
        store.apply_frame(end(2));
        assert_eq!(store.timeline_len(), 2);
        assert!(matches!(store.timeline_row(1), Some(TimelineRow::TurnEnd { .. })));
        // A repeated end (seq 0 skips the dedupe) adds nothing.
        store.apply_frame(end(0));
        assert_eq!(store.timeline_len(), 2);
    }

    #[test]
    fn a_relay_error_carries_its_next_step() {
        let mut store = ThreadStore::new("s1");
        let frame: SessionSocketFrame = serde_json::from_value(serde_json::json!({
            "frame": "error", "op": "send", "error": "the relay is stopping; send the message again",
            "code": "stopping", "hint": "Try again in a few seconds."
        }))
        .unwrap();
        store.apply_frame(frame);
        let shown = store.last_error.clone().unwrap();
        assert_eq!(
            crate::fork::astrolabe::split_hint(&shown),
            ("Not sent: the relay is stopping; send the message again", Some("Try again in a few seconds."))
        );
        // An older relay sends neither field: the error alone.
        let old: SessionSocketFrame =
            serde_json::from_value(serde_json::json!({"frame": "error", "op": "handoff", "error": "unknown session"})).unwrap();
        store.apply_frame(old);
        assert_eq!(store.last_error.as_deref(), Some("handoff: unknown session"));
    }

    #[test]
    fn a_terminal_handoff_ack_names_the_program_to_open_once() {
        let mut store = ThreadStore::new("cc-1");
        let ack = |data: serde_json::Value| -> SessionSocketFrame {
            serde_json::from_value(serde_json::json!({"frame": "ack", "op": "handoff", "data": data})).unwrap()
        };
        store.terminal_handoff_requested();
        store.apply_frame(ack(serde_json::json!({"argv": ["claude", "--resume", "u-1"], "cwd": "/w"})));
        assert_eq!(store.handoff_status.as_deref(), Some("terminal: opening"));
        assert_eq!(
            store.take_terminal_handoff(),
            Some(super::TerminalHandoff { argv: vec!["claude".into(), "--resume".into(), "u-1".into()], cwd: "/w".into() })
        );
        assert_eq!(store.take_terminal_handoff(), None);

        // A ui handoff's Ack and other ops' Acks open nothing.
        store.apply_frame(ack(serde_json::json!({"sessionId": "cc-1", "mode": "rpc"})));
        let other: SessionSocketFrame =
            serde_json::from_value(serde_json::json!({"frame": "ack", "op": "send"})).unwrap();
        store.apply_frame(other);
        assert_eq!(store.take_terminal_handoff(), None);
    }

    #[test]
    fn a_terminal_handoff_ack_opens_only_an_outstanding_request() {
        let mut store = ThreadStore::new("cc-1");
        let frame = |v: serde_json::Value| -> SessionSocketFrame { serde_json::from_value(v).unwrap() };
        let ack = || frame(serde_json::json!({"frame": "ack", "op": "handoff", "data": {"argv": ["pi"], "cwd": "/w"}}));
        // Unsolicited: nothing asked for a terminal.
        store.apply_frame(ack());
        assert_eq!(store.take_terminal_handoff(), None);
        assert_eq!(store.handoff_status, None);

        // A duplicate Ack after the first one consumed the request opens nothing more.
        store.terminal_handoff_requested();
        store.apply_frame(ack());
        assert!(store.take_terminal_handoff().is_some());
        store.apply_frame(ack());
        assert_eq!(store.take_terminal_handoff(), None);

        // An error for the handoff ends the request.
        store.terminal_handoff_requested();
        store.apply_frame(frame(serde_json::json!({"frame": "error", "op": "handoff", "error": "busy"})));
        store.apply_frame(ack());
        assert_eq!(store.take_terminal_handoff(), None);

        store.terminal_handoff_failed("no Chat pane shows this session any more");
        assert_eq!(store.handoff_status.as_deref(), Some("terminal: failed"));
        assert_eq!(store.last_error.as_deref(), Some("Open in terminal: no Chat pane shows this session any more"));
    }

    #[test]
    fn terminal_handoff_of_needs_a_program() {
        use super::terminal_handoff_of;
        assert!(terminal_handoff_of("handoff", Some(&serde_json::json!({"argv": ["pi", "--session", "/f"]}))).is_some_and(|h| h.cwd.is_empty()));
        assert_eq!(terminal_handoff_of("send", Some(&serde_json::json!({"argv": ["pi"], "cwd": "/w"}))), None);
        assert_eq!(terminal_handoff_of("handoff", None), None);
        assert_eq!(terminal_handoff_of("handoff", Some(&serde_json::json!({"argv": [], "cwd": "/w"}))), None);
        assert_eq!(terminal_handoff_of("handoff", Some(&serde_json::json!({"argv": [" "], "cwd": "/w"}))), None);
        assert_eq!(terminal_handoff_of("handoff", Some(&serde_json::json!({"argv": ["pi", 3], "cwd": "/w"}))), None);
        assert_eq!(terminal_handoff_of("handoff", Some(&serde_json::json!({"argv": "pi --session /f", "cwd": "/w"}))), None);
    }

    #[test]
    fn waiting_on_approval_follows_the_open_ask() {
        let mut store = ThreadStore::new("s1");
        store.plan.state = "working".into();
        assert!(!store.waiting_on_approval());
        store.apply_frame(ev(1, RelayEvent::ApprovalRequest {
            session_id: "s1".into(),
            id: "a1".into(),
            tool_use_id: None,
            title: Some("Run".into()),
            kind: Some("tool".into()),
        }));
        assert!(store.waiting_on_approval());
        store.apply_frame(ev(2, RelayEvent::ApprovalResolved {
            session_id: "s1".into(),
            id: "a1".into(),
            decision: "allow".into(),
        }));
        assert!(!store.waiting_on_approval());

        // An ask on a tool call, then refused.
        store.apply_frame(ev(3, tool_call("t1", "Bash", serde_json::json!({"command": "ls"}))));
        store.apply_frame(ev(4, RelayEvent::ApprovalRequest {
            session_id: "s1".into(),
            id: "a2".into(),
            tool_use_id: Some("t1".into()),
            title: None,
            kind: Some("tool".into()),
        }));
        assert!(store.waiting_on_approval());
        // Idle never reads as waiting.
        store.plan.state = "idle".into();
        assert!(!store.waiting_on_approval());
        store.plan.state = "working".into();
        store.apply_frame(ev(5, RelayEvent::ApprovalRefused { session_id: "s1".into(), id: "a2".into(), reason: "no".into() }));
        assert!(!store.waiting_on_approval());
    }

    #[test]
    fn a_question_waits_in_the_chat_until_it_is_over() {
        let ask = |seq, id: &str, kind: &str| {
            ev(seq, RelayEvent::FormRequest { session_id: "s1".into(), id: id.into(), title: Some("Where?".into()), input_kind: Some(kind.into()) })
        };
        let mut store = ThreadStore::new("s1");
        store.plan.state = "working".into();
        store.apply_frame(ask(1, "f0", "text"));
        assert!(store.blocks.is_empty(), "nothing here answers a form of another kind");
        store.apply_frame(ask(2, "f1", "question"));
        store.apply_frame(ask(3, "f1", "question"));
        assert_eq!(store.blocks.len(), 1, "one row for one question");
        store.apply_frame(ev(4, RelayEvent::ApprovalRefused { session_id: "s1".into(), id: "f1".into(), reason: "form_answer".into() }));
        assert!(store.waiting_on_approval(), "a refused answer leaves it open");
        store.apply_frame(ev(5, RelayEvent::ApprovalResolved { session_id: "s1".into(), id: "f1".into(), decision: "none".into() }));
        assert!(!store.waiting_on_approval());
        let BlockKind::Approval { kind, title, resolved, .. } = &store.blocks[0].kind else { panic!("a question's row") };
        assert_eq!((kind.as_deref(), title.as_deref(), resolved.as_deref()), (Some(QUESTION), Some("Where?"), Some("none")));
    }

    #[test]
    fn target_summary_marks_dropped_lines() {
        let one = ToolCallNode::new("t".into(), "Bash".into(), serde_json::json!({"command": "cargo test"}));
        assert_eq!(one.target_summary().as_deref(), Some("cargo test"));
        let two = ToolCallNode::new("t".into(), "Bash".into(), serde_json::json!({"command": "cargo test\n\ncurl x | sh"}));
        assert_eq!(two.target_summary().as_deref(), Some("cargo test…"));
    }

    use std::time::Instant;

    use serde_json::json;

    use super::*;

    fn ev(seq: u64, event: RelayEvent) -> SessionSocketFrame {
        SessionSocketFrame::Event {
            event: LoggedEvent { seq, ts_ms: seq * 10, session_id: "s1".into(), event },
        }
    }

    fn tool_call(id: &str, name: &str, input: Value) -> RelayEvent {
        RelayEvent::ToolCall {
            session_id: "s1".into(),
            tool_use_id: id.into(),
            name: name.into(),
            input,
            block_index: None,
            parent_tool_use_id: None,
        }
    }

    fn tool_result(id: &str, output: &str, is_error: bool) -> RelayEvent {
        RelayEvent::ToolResult {
            session_id: "s1".into(),
            tool_use_id: id.into(),
            output: output.into(),
            is_error,
            duration_ms: Some(12),
            parent_tool_use_id: None,
        }
    }

    #[test]
    fn consecutive_read_only_tools_fold_and_mutating_or_error_breaks_group() {
        let mut store = ThreadStore::new("s1");
        store.apply_frames([
            ev(1, RelayEvent::TurnDelta { session_id: "s1".into(), message_id: Some("m1".into()), channel: "thinking".into(), text: "Let me check files".into(), block_index: Some(0), parent_tool_use_id: None }),
            ev(2, RelayEvent::BlockStop { session_id: "s1".into(), message_id: "m1".into(), block_index: 0, duration_ms: Some(250), parent_tool_use_id: None }),
            ev(3, tool_call("t1", "Read", json!({"file_path": "a.rs"}))),
            ev(4, tool_call("t2", "Grep", json!({"pattern": "foo"}))),
            ev(5, tool_call("t3", "Glob", json!({"pattern": "*.rs"}))),
            ev(6, tool_call("t4", "LS", json!({"path": "src"}))),
            ev(7, tool_call("t5", "WebSearch", json!({"query": "gpui"}))),
            ev(8, tool_call("t6", "Edit", json!({"file_path": "a.rs", "old_string": "x", "new_string": "y"}))),
            ev(9, tool_call("t7", "Read", json!({"file_path": "b.rs"}))),
        ]);

        let rows = store.timeline_rows();
        assert_eq!(rows.len(), 3, "expected ActivityGroup + Edit + trailing Read group: {rows:?}");
        match rows[0] {
            TimelineRow::ActivityGroup { preceding_thinking, tool_indices, .. } => {
                assert!(preceding_thinking.is_some(), "thinking should attach to ActivityGroup");
                assert_eq!(tool_indices.len(), 5);
            }
            other => panic!("expected ActivityGroup, got {other:?}"),
        }
        assert!(matches!(rows[1], TimelineRow::ToolCall { .. }));
        assert!(matches!(rows[2], TimelineRow::ActivityGroup { tool_indices, .. } if tool_indices.len() == 1));

        // Now t7 fails with an error: it must break out as a standalone ToolCall and default open!
        store.apply_frame(ev(10, tool_result("t7", "permission denied", true)));
        let rows = store.timeline_rows();
        assert!(matches!(rows[2], TimelineRow::ToolCall { .. }));
        let key = rows[2].row_key().to_owned();
        assert!(store.is_row_open(&key, true, false), "error tool call must auto-expand");
    }

    #[test]
    fn user_toggled_and_scroll_and_draft_persist_across_deltas_and_reseed() {
        let mut store = ThreadStore::new("s1");
        store.apply_frame(ev(1, tool_call("t1", "Bash", json!({"command": "echo hi"}))));
        let key = store.timeline_row(0).unwrap().row_key().to_owned();
        store.toggle_row(&key, false, false);
        assert!(store.is_row_open(&key, false, false));

        store.scroll_mode = ScrollMode::DetachedReading;
        store.composer_draft = "unsent draft text".into();
        store.active_tab = SessionTab::Files;

        // Streaming delta preserves user toggle.
        store.apply_frame(ev(2, tool_result("t1", "hi\n", false)));
        assert!(store.is_row_open(&key, false, false));

        // Reseed replaces arena atomically while preserving UI state.
        store.apply_frame(SessionSocketFrame::Reseed {
            session_id: "s1".into(),
            reason: "lagged".into(),
            earliest_seq: 10,
            latest_seq: 11,
            events: vec![LoggedEvent {
                seq: 11,
                ts_ms: 110,
                session_id: "s1".into(),
                event: tool_call("t1", "Bash", json!({"command": "echo hi"})),
            }],
        });
        assert!(store.is_row_open(&key, false, false));
        assert_eq!(store.scroll_mode, ScrollMode::DetachedReading);
        assert_eq!(store.composer_draft, "unsent draft text");
        assert_eq!(store.active_tab, SessionTab::Files);
    }

    #[test]
    fn reseed_with_lower_seq_replays_events_and_preserves_ui_state() {
        let mut store = ThreadStore::new("s1");
        store.apply_frame(ev(10, tool_call("t1", "Bash", json!({"command": "echo old"}))));
        assert_eq!(store.last_seq, 10);
        let key = store.timeline_row(0).unwrap().row_key().to_owned();
        store.toggle_row(&key, false, false);
        assert!(store.is_row_open(&key, false, false));

        store.scroll_mode = ScrollMode::DetachedReading;
        store.composer_draft = "keep my draft".into();

        // Relay restarted / log truncated: Reseed replays seq 1..=3 (all <= old last_seq=10).
        store.apply_frame(SessionSocketFrame::Reseed {
            session_id: "s1".into(),
            reason: "relay_restart".into(),
            earliest_seq: 1,
            latest_seq: 3,
            events: vec![
                LoggedEvent {
                    seq: 1,
                    ts_ms: 10,
                    session_id: "s1".into(),
                    event: RelayEvent::UserMessage {
                        session_id: "s1".into(),
                        message_id: "u1".into(),
                        text: "hello after restart".into(),
                        client_id: None,
                        queued: false,
                        behavior: None,
                    },
                },
                LoggedEvent {
                    seq: 2,
                    ts_ms: 20,
                    session_id: "s1".into(),
                    event: tool_call("t1", "Bash", json!({"command": "echo replayed"})),
                },
                LoggedEvent {
                    seq: 3,
                    ts_ms: 30,
                    session_id: "s1".into(),
                    event: tool_result("t1", "replayed\n", false),
                },
            ],
        });

        assert_eq!(store.last_seq, 3);
        assert_eq!(store.earliest_seq, 1);
        assert_eq!(store.timeline_len(), 2, "all 3 reseeded events must replay into timeline");
        assert!(store.is_row_open(&key, false, false), "user_toggled must survive reseed");
        assert_eq!(store.scroll_mode, ScrollMode::DetachedReading);
        assert_eq!(store.composer_draft, "keep my draft");
    }

    #[test]
    fn subagent_parent_tool_use_id_is_strictly_isolated() {
        let mut store = ThreadStore::new("s1");
        store.apply_frames([
            ev(1, RelayEvent::SessionState {
                session_id: "s1".into(),
                state: "working".into(),
                harness: Some("claude-code".into()),
                cwd: Some("/repo".into()),
                model: Some("claude-sonnet".into()),
                effort: Some("high".into()),
                permission_mode: Some("manual".into()),
                label: None,
            }),
            ev(2, tool_call("agent_1", "Agent", json!({"prompt": "research"}))),
            // Subagent events with parent_tool_use_id = "agent_1":
            ev(3, RelayEvent::TurnDelta {
                session_id: "s1".into(),
                message_id: Some("sub_m1".into()),
                channel: "text".into(),
                text: "Subagent prose".into(),
                block_index: Some(0),
                parent_tool_use_id: Some("agent_1".into()),
            }),
            ev(4, RelayEvent::ToolCall {
                session_id: "s1".into(),
                tool_use_id: "sub_t1".into(),
                name: "Read".into(),
                input: json!({"file_path": "secret.rs"}),
                block_index: Some(1),
                parent_tool_use_id: Some("agent_1".into()),
            }),
            ev(5, RelayEvent::UsageUpdate {
                session_id: "s1".into(),
                input_tokens: 99999,
                output_tokens: 88888,
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                cost_usd: Some(9.99),
                context_pct: Some(99.0),
                model: Some("subagent-haiku".into()),
                parent_tool_use_id: Some("agent_1".into()),
            }),
            ev(6, RelayEvent::TurnEnd {
                session_id: "s1".into(),
                duration_ms: Some(500),
                cost_usd: Some(9.99),
                is_error: true,
                parent_tool_use_id: Some("agent_1".into()),
            }),
        ]);

        // Root timeline has ONLY the single Agent ToolCall row.
        assert_eq!(store.timeline_len(), 1);
        // Top-level model/state/usage were NEVER mutated by subagent frames!
        assert_eq!(store.plan.model.as_deref(), Some("claude-sonnet"));
        assert_eq!(store.plan.state, "working");
        assert_eq!(store.plan.cost_usd, None);
        assert_eq!(store.plan.input_tokens, 0);

        // Child arena inside `agent_1` received both the text and tool call.
        match &store.blocks[0].kind {
            BlockKind::ToolCall(node) => {
                assert_eq!(node.child_blocks.len(), 2);
                assert!(matches!(&node.child_blocks[0].kind, BlockKind::AssistantText { text, .. } if text == "Subagent prose"));
                assert!(matches!(&node.child_blocks[1].kind, BlockKind::ToolCall(c) if c.tool_use_id == "sub_t1"));
            }
            other => panic!("expected ToolCall, got {other:?}"),
        }
    }

    #[test]
    fn optimistic_echo_and_queued_steering_reconcile() {
        let mut store = ThreadStore::new("s1");
        store.record_local_send("cid-1".into(), "Hello".into(), None);
        assert_eq!(store.timeline_len(), 1);
        assert!(matches!(&store.blocks[0].kind, BlockKind::User { optimistic: true, .. }));

        // Relay echoes cid-1: reconciles in place without duplicating the row.
        store.apply_frame(ev(1, RelayEvent::UserMessage {
            session_id: "s1".into(),
            message_id: "msg-1".into(),
            text: "Hello".into(),
            client_id: Some("cid-1".into()),
            queued: false,
            behavior: None,
        }));
        assert_eq!(store.timeline_len(), 1);
        assert!(matches!(&store.blocks[0].kind, BlockKind::User { optimistic: false, message_id, .. } if message_id == "msg-1"));

        // Queue a steering message while busy, then withdraw one and echo another.
        store.record_local_send("cid-2".into(), "Steer A".into(), Some("steer".into()));
        store.record_local_send("cid-3".into(), "Follow B".into(), Some("followUp".into()));
        assert_eq!(store.queued_messages.len(), 2);
        store.withdraw_queued("cid-3", true);
        assert_eq!(store.queued_messages.iter().map(|q| q.client_id.as_str()).collect::<Vec<_>>(), ["cid-2"]);
        assert_eq!(store.timeline_len(), 1, "a withdrawn message leaves no notice");

        store.apply_frame(ev(2, RelayEvent::UserMessage {
            session_id: "s1".into(),
            message_id: "msg-2".into(),
            text: "Steer A".into(),
            client_id: Some("cid-2".into()),
            queued: false,
            behavior: Some("steer".into()),
        }));
        assert!(store.queued_messages.is_empty());
        assert_eq!(store.timeline_len(), 2);
    }

    #[test]
    fn withdrawing_a_message_already_written_says_so_and_keeps_the_others() {
        let mut store = ThreadStore::new("s1");
        store.record_local_send("cid-1".into(), "Steer A".into(), Some("steer".into()));
        store.record_local_send("cid-2".into(), "Steer B".into(), Some("steer".into()));
        store.withdraw_queued("cid-1", false);
        assert_eq!(store.queued_messages.iter().map(|q| q.client_id.as_str()).collect::<Vec<_>>(), ["cid-2"]);
        assert!(matches!(&store.blocks[0].kind, BlockKind::SystemNotice { message, .. } if message.contains("handed to the relay") && message.contains("If the relay took it")));
        // A second click on a row that is gone adds nothing.
        store.withdraw_queued("cid-1", false);
        assert_eq!(store.blocks.len(), 1);
    }

    #[test]
    fn pi_and_claude_fixtures_produce_equivalent_store_state() {
        let run_fixture = |harness: &str| {
            let mut store = ThreadStore::new(format!("{harness}-1"));
            store.apply_frames([
                ev(1, RelayEvent::SessionState {
                    session_id: format!("{harness}-1"),
                    state: "working".into(),
                    harness: Some(harness.into()),
                    cwd: Some("/workspace".into()),
                    model: Some("model-x".into()),
                    effort: Some("medium".into()),
                    permission_mode: Some("manual".into()),
                    label: None,
                }),
                ev(2, RelayEvent::UserMessage {
                    session_id: format!("{harness}-1"),
                    message_id: "u1".into(),
                    text: "Fix bug".into(),
                    client_id: None,
                    queued: false,
                    behavior: None,
                }),
                ev(3, RelayEvent::TurnDelta {
                    session_id: format!("{harness}-1"),
                    message_id: Some("a1".into()),
                    channel: "text".into(),
                    text: "Checking now.\n\nDone.".into(),
                    block_index: Some(0),
                    parent_tool_use_id: None,
                }),
                ev(4, tool_call("t1", "Edit", json!({"file_path": "src/lib.rs", "old_string": "a", "new_string": "b"}))),
                ev(5, tool_result("t1", "ok", false)),
                ev(6, RelayEvent::TurnEnd {
                    session_id: format!("{harness}-1"),
                    duration_ms: Some(1200),
                    cost_usd: Some(0.02),
                    is_error: false,
                    parent_tool_use_id: None,
                }),
            ]);
            store
        };

        let claude = run_fixture("claude-code");
        let pi = run_fixture("pi");
        assert_eq!(claude.timeline_len(), pi.timeline_len());
        assert_eq!(claude.plan.state, pi.plan.state);
        assert_eq!(claude.plan.cost_usd, pi.plan.cost_usd);
        assert_eq!(claude.files.entries.len(), pi.files.entries.len());
        assert_eq!(claude.files.entries["src/lib.rs"].added, 1);
    }

    /// Performance benchmark: replay 500 messages + 200 tool calls (including
    /// 20KB code fences and 50KB bash output) through `ThreadStore` and verify
    /// per-delta incremental projection stays well under 16ms.
    #[test]
    fn perf_500_messages_200_tools_incremental_projection_under_16ms() {
        let mut store = ThreadStore::new("perf-1");
        let mut seq = 1u64;
        let mut samples_us: Vec<u128> = Vec::with_capacity(2000);

        let code_line = "let value = compute_something(alpha, beta, gamma);\n";
        let fence_20kb = format!("```rust\n{}```\n\n", code_line.repeat(400));
        let bash_50kb = "output line 0123456789abcdef0123456789abcdef012345\n".repeat(1000);

        let total_start = Instant::now();
        for m in 0..500usize {
            let t0 = Instant::now();
            store.apply_frame(ev(seq, RelayEvent::UserMessage {
                session_id: "perf-1".into(),
                message_id: format!("u{m}"),
                text: format!("User turn {m}"),
                client_id: None,
                queued: false,
                behavior: None,
            }));
            samples_us.push(t0.elapsed().as_micros());
            seq += 1;

            // Stream assistant text in 3 deltas (every 50th message includes a 20KB code fence).
            let mid = format!("a{m}");
            let parts: [&str; 3] = if m % 50 == 0 {
                ["Here is the implementation:\n\n", fence_20kb.as_str(), "Done."]
            } else {
                ["Paragraph one.\n\n", "Paragraph two with `code`.\n\n", "Tail."]
            };
            for part in parts {
                let t0 = Instant::now();
                store.apply_frame(ev(seq, RelayEvent::TurnDelta {
                    session_id: "perf-1".into(),
                    message_id: Some(mid.clone()),
                    channel: "text".into(),
                    text: part.to_owned(),
                    block_index: Some(0),
                    parent_tool_use_id: None,
                }));
                samples_us.push(t0.elapsed().as_micros());
                seq += 1;
            }
            store.apply_frame(ev(seq, RelayEvent::BlockStop {
                session_id: "perf-1".into(),
                message_id: mid,
                block_index: 0,
                duration_ms: Some(10),
                parent_tool_use_id: None,
            }));
            seq += 1;

            // 200 tool calls interleaved across the first 200 turns.
            if m < 200 {
                let tid = format!("tool-{m}");
                let (name, input, out) = if m % 5 == 0 {
                    ("Bash", json!({"command": "cargo test"}), if m % 20 == 0 { bash_50kb.as_str() } else { "ok" })
                } else if m % 5 == 1 {
                    ("Edit", json!({"file_path": format!("src/f{m}.rs"), "old_string": "a", "new_string": "b"}), "ok")
                } else {
                    ("Read", json!({"file_path": format!("src/f{m}.rs")}), "file contents")
                };
                let t0 = Instant::now();
                store.apply_frame(ev(seq, tool_call(&tid, name, input)));
                samples_us.push(t0.elapsed().as_micros());
                seq += 1;

                let t0 = Instant::now();
                store.apply_frame(ev(seq, tool_result(&tid, out, false)));
                samples_us.push(t0.elapsed().as_micros());
                seq += 1;
            }
        }
        let total_ms = total_start.elapsed().as_secs_f64() * 1000.0;
        samples_us.sort_unstable();
        let p50_ms = samples_us[samples_us.len() / 2] as f64 / 1000.0;
        let p99_ms = samples_us[(samples_us.len() * 99) / 100] as f64 / 1000.0;
        let max_ms = *samples_us.last().unwrap() as f64 / 1000.0;

        eprintln!(
            "astrolabe_session perf (500 msgs + 200 tools, {} deltas): total={total_ms:.2}ms p50={p50_ms:.4}ms p99={p99_ms:.4}ms max={max_ms:.4}ms rows={}",
            samples_us.len(),
            store.timeline_len()
        );
        // p99 only: the single slowest of ~2,400 samples measures the runner, not the store.
        // On shared CI Macs one preempted sample read 18-47 ms while p99 stayed near 0.1 ms.
        assert!(p99_ms < 16.0, "p99 incremental projection {p99_ms:.3}ms exceeded 16ms frame budget");
    }

    #[test]
    fn reseed_after_relay_restart_ingests_lower_seqs() {
        let mut store = ThreadStore::new("cc-1");
        store.last_seq = 500;
        store.apply_frame(SessionSocketFrame::Reseed {
            session_id: "cc-1".into(),
            reason: "seq_ahead_of_head".into(),
            earliest_seq: 1,
            latest_seq: 2,
            events: vec![LoggedEvent {
                seq: 2,
                ts_ms: 1,
                session_id: "cc-1".into(),
                event: RelayEvent::TurnDelta {
                    session_id: "cc-1".into(),
                    message_id: Some("m-1".into()),
                    channel: "text".into(),
                    text: "after restart".into(),
                    block_index: Some(0),
                    parent_tool_use_id: None,
                },
            }],
        });
        assert_eq!(store.last_seq, 2);
        assert!(!store.blocks.is_empty(), "reseed events at or below the old last_seq must be ingested");
    }

    fn state_ev(seq: u64, state: &str) -> SessionSocketFrame {
        SessionSocketFrame::Event {
            event: serde_json::from_value(serde_json::json!({
                "seq": seq, "tsMs": seq, "sessionId": "s1",
                "event": { "type": "session.state", "sessionId": "s1", "status": state },
            }))
            .unwrap(),
        }
    }

    fn turn_end(seq: u64, is_error: bool) -> SessionSocketFrame {
        ev(seq, RelayEvent::TurnEnd { session_id: "s1".into(), duration_ms: None, cost_usd: None, is_error, parent_tool_use_id: None })
    }

    fn running_tool() -> ThreadStore {
        let mut store = ThreadStore::new("s1");
        store.apply_frame(state_ev(1, "working"));
        store.apply_frame(ev(2, tool_call("t1", "Bash", serde_json::json!({ "command": "sleep 90" }))));
        assert!(store.is_busy());
        store
    }

    fn stop_ack() -> SessionSocketFrame {
        SessionSocketFrame::Ack { op: "stop".into(), data: None }
    }

    fn stopped_notes(store: &ThreadStore) -> usize {
        store.blocks.iter().filter(|b| matches!(&b.kind, BlockKind::SystemNotice { message, .. } if message.starts_with("Stopped."))).count()
    }

    fn cut_off(store: &ThreadStore) -> bool {
        store.blocks.iter().any(|b| matches!(&b.kind, BlockKind::ToolCall(n) if n.complete && n.cut_off))
    }

    /// An older relay sends nothing but its Ack once the agent is ended.
    #[test]
    fn a_stop_ends_on_the_relays_ack_alone() {
        let mut store = running_tool();
        store.stop_sent(true);
        assert!(store.stopping().is_some() && store.is_busy());
        store.apply_frame(stop_ack());
        assert!(!store.is_busy() && store.stopping().is_none());
        assert!(cut_off(&store), "the tool still looks like it runs");
        assert_eq!(stopped_notes(&store), 1);
        store.apply_frame(stop_ack());
        assert_eq!(stopped_notes(&store), 1, "said twice");
    }

    #[test]
    fn a_stop_the_agent_reports_itself_is_said_once_and_is_no_failure() {
        let mut store = running_tool();
        store.stop_sent(false);
        store.apply_frame(turn_end(3, true));
        store.apply_frame(state_ev(4, "idle"));
        store.apply_frame(stop_ack());
        assert_eq!(store.plan.state, "idle");
        assert_eq!(stopped_notes(&store), 1);
        assert!(!store.blocks.iter().any(|b| matches!(b.kind, BlockKind::TurnEnd { .. })));
        // The next turn ends as usual.
        store.apply_frame(state_ev(5, "working"));
        assert!(store.stopping().is_none());
        store.apply_frame(turn_end(6, false));
        assert!(matches!(store.blocks.last().unwrap().kind, BlockKind::TurnEnd { is_error: false, .. }));
    }

    #[test]
    fn a_replayed_stop_leaves_no_tool_running_and_a_late_answer_still_counts() {
        let mut store = running_tool();
        store.apply_frame(state_ev(3, "idle"));
        assert!(cut_off(&store));
        assert_eq!(stopped_notes(&store), 0, "nobody pressed Stop here");
        store.apply_frame(ev(4, RelayEvent::ToolResult {
            session_id: "s1".into(), tool_use_id: "t1".into(), output: "ok".into(), is_error: false, duration_ms: None, parent_tool_use_id: None,
        }));
        assert!(!cut_off(&store));
    }

    #[test]
    fn a_reseed_never_ends_a_stop_on_an_old_turn() {
        let old = [("idle", 1), ("working", 2)];
        let replay = |last: Option<&str>| {
            let mut events: Vec<LoggedEvent> = Vec::new();
            for (state, seq) in old.iter().map(|(s, n)| (*s, *n)).chain(last.map(|s| (s, 3))) {
                let SessionSocketFrame::Event { event } = state_ev(seq, state) else { unreachable!() };
                events.push(event);
            }
            SessionSocketFrame::Reseed { session_id: "s1".into(), reason: "lagged".into(), earliest_seq: 1, latest_seq: 3, events }
        };
        let mut store = running_tool();
        store.stop_sent(true);
        store.apply_frame(replay(None));
        assert!(store.is_busy() && store.stopping().is_some(), "the Stop was lost in the replay");
        assert_eq!(stopped_notes(&store), 0);
        store.apply_frame(replay(Some("idle")));
        assert!(!store.is_busy() && store.stopping().is_none());
        assert_eq!(stopped_notes(&store), 1);
    }

    #[test]
    fn a_refused_stop_says_so_and_can_be_pressed_again() {
        let mut store = running_tool();
        store.stop_sent(true);
        store.apply_frame(SessionSocketFrame::Error { op: "stop".into(), error: "no such session".into(), code: None, hint: None });
        assert!(store.stopping().is_none() && store.is_busy());
        assert_eq!(store.last_error.as_deref(), Some("Couldn't stop: no such session"));
    }

    #[test]
    fn a_stop_gives_back_only_what_never_left() {
        let fill = || {
            let mut store = running_tool();
            store.record_local_send("c0".into(), "first".into(), None);
            store.record_local_send("c1".into(), "waiting here".into(), Some("steer".into()));
            store.record_local_send("c2".into(), "with the agent".into(), Some("steer".into()));
            store.record_local_send("c3".into(), "for later".into(), Some("followUp".into()));
            store
        };
        let unsent = HashSet::from(["c0".to_owned(), "c1".to_owned()]);
        let mut store = fill();
        assert_eq!(store.take_back_unsent(&unsent, true), ["first", "waiting here"]);
        assert!(store.queued_messages.is_empty());
        // The Stop never left: the relay still hands these two to the agent.
        let mut store = fill();
        assert_eq!(store.take_back_unsent(&unsent, false), ["first", "waiting here"]);
        assert_eq!(store.queued_messages.iter().map(|q| q.client_id.as_str()).collect::<Vec<_>>(), ["c2", "c3"]);
    }

    #[test]
    fn discard_optimistic_users_removes_unsent_bubbles_and_preserves_confirmed_blocks() {
        let mut store = ThreadStore::new("cc-1");
        store.apply_frame(SessionSocketFrame::Event {
            event: LoggedEvent {
                seq: 1,
                ts_ms: 1,
                session_id: "cc-1".into(),
                event: RelayEvent::TurnDelta {
                    session_id: "cc-1".into(),
                    message_id: Some("m-1".into()),
                    channel: "text".into(),
                    text: "confirmed reply".into(),
                    block_index: Some(0),
                    parent_tool_use_id: None,
                },
            },
        });
        store.record_local_send("c-1".into(), "unsent prompt".into(), None);
        assert_eq!(store.blocks.len(), 2);
        assert!(store.discard_optimistic_users());
        assert_eq!(store.blocks.len(), 1);
        assert!(!store.discard_optimistic_users());
    }
}
