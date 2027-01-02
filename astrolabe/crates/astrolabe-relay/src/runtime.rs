use crate::acp;
use crate::adapters::{
    claude_stream_args, claude_tool_input, normalize_claude_frame, normalize_pi_frame,
    pi_dialog_timeout_ms, pi_rpc_args, unshown_form_reply,
};
use crate::approvals::ApprovalBinding;
use crate::claude_tasks::ClaudeTasks;
use crate::codex_app;
use crate::event_log::{EventBus, EventLog, emit_event};
use crate::pool::{WarmPool, WarmProcess};
use crate::sessions::{HarnessIdentity, SessionSettings, SessionState};
use astrolabe_protocol::{ClientCommand, HarnessKind, RelayEvent, SessionMode, SessionStatus};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

/// Encode a `ClientCommand` into the harness-specific stdin NDJSON line.
pub fn encode_client_command(harness: HarnessKind, cmd: &ClientCommand) -> Option<String> {
    match (harness, cmd) {
        (HarnessKind::Pi, ClientCommand::PromptSend { text, behavior, .. }) => {
            let msg_type = match behavior.as_deref() {
                Some("steer") => "steer",
                Some("followUp" | "follow_up") => "follow_up",
                _ => "prompt",
            };
            Some(
                json!({
                    "type": msg_type,
                    "message": text,
                })
                .to_string(),
            )
        }
        (HarnessKind::Pi, ClientCommand::TurnAbort { .. }) => {
            Some(json!({ "type": "abort" }).to_string())
        }
        (
            HarnessKind::Pi,
            ClientCommand::SetModel {
                provider, model, ..
            },
        ) => {
            let payload = match provider {
                Some(p) => json!({ "type": "set_model", "provider": p, "modelId": model }),
                None => json!({ "type": "set_model", "modelId": model }),
            };
            Some(payload.to_string())
        }
        (HarnessKind::Pi, ClientCommand::SetThinking { level, .. }) => {
            Some(json!({ "type": "set_thinking_level", "level": level }).to_string())
        }
        (HarnessKind::Pi, ClientCommand::SetEffort { effort, .. }) => {
            Some(json!({ "type": "set_thinking_level", "level": effort }).to_string())
        }
        (HarnessKind::Pi, ClientCommand::CancelQueued { message_id, .. }) => {
            Some(json!({ "type": "abort_queued", "messageId": message_id }).to_string())
        }
        (HarnessKind::ClaudeCode, ClientCommand::PromptSend { text, .. }) => Some(
            json!({
                "type": "user",
                "message": {
                    "role": "user",
                    "content": text,
                }
            })
            .to_string(),
        ),
        (HarnessKind::ClaudeCode, ClientCommand::TurnAbort { .. }) => Some(
            json!({
                "type": "control_request",
                "request_id": "astrolabe_abort",
                "request": { "subtype": "interrupt" }
            })
            .to_string(),
        ),
        (HarnessKind::ClaudeCode, ClientCommand::SetModel { model, .. }) => Some(
            json!({
                "type": "control_request",
                "request_id": crate::adapters::SET_MODEL_ID,
                "request": { "subtype": "set_model", "model": model }
            })
            .to_string(),
        ),
        (HarnessKind::ClaudeCode, ClientCommand::SetThinking { level: effort, .. } | ClientCommand::SetEffort { effort, .. }) => Some(
            json!({
                "type": "control_request",
                "request_id": format!("{}:{effort}", crate::adapters::SET_EFFORT_ID),
                "request": { "subtype": "apply_flag_settings", "settings": { "effortLevel": effort } }
            })
            .to_string(),
        ),
        (HarnessKind::ClaudeCode, ClientCommand::SetPermissionMode { mode, .. }) => Some(
            json!({
                "type": "control_request",
                "request_id": crate::adapters::SET_MODE_ID,
                "request": { "subtype": "set_permission_mode", "mode": mode }
            })
            .to_string(),
        ),
        _ => None,
    }
}

/// Per-session state for JSON-RPC harnesses (Codex App Server and ACP).
#[derive(Debug)]
pub struct RpcSessionState {
    pub remote_session_id: Option<String>,
    /// Remote id sent in a cold `thread/resume` or `session/load` (`id=2`) request; promoted
    /// to `remote_session_id` only after `id=2` returns a `result` without error.
    pub pending_resume_id: Option<String>,
    pub active_turn_id: Option<String>,
    /// Recently completed Codex turn ids so a late `turn/start` response cannot revive them.
    pub completed_turn_ids: VecDeque<String>,
    pub pending_prompts: VecDeque<(String, Option<String>)>,
    /// JSON-RPC request ids for Codex non-turn requests (`turn/steer`, `turn/interrupt`)
    /// whose error responses must not end an active turn or mark the session `Idle`.
    pub non_turn_request_ids: HashSet<u64>,
    /// Optional four-block `<study-context>` preamble prepended once on the first
    /// `session/prompt` of a fresh ACP session (`session/new`). Always `None` on `session/load`.
    pub pending_study_preamble: Option<String>,
    /// The ACP preset's start mode ([`acp::AcpPresetSpec::start_mode`]) until the agent confirms
    /// it. Prompts wait in `pending_prompts` while this is set.
    pub unconfirmed_mode: Option<&'static str>,
    /// The mode the agent last said it is in, while `unconfirmed_mode` is set.
    pub reported_mode: Option<String>,
    /// The agent did not take the start mode: its child is stopped.
    pub start_refused: bool,
    pub next_id: u64,
}

impl Default for RpcSessionState {
    fn default() -> Self {
        Self {
            remote_session_id: None,
            pending_resume_id: None,
            active_turn_id: None,
            completed_turn_ids: VecDeque::new(),
            pending_prompts: VecDeque::new(),
            non_turn_request_ids: HashSet::new(),
            pending_study_preamble: None,
            unconfirmed_mode: None,
            reported_mode: None,
            start_refused: false,
            next_id: 10,
        }
    }
}

impl RpcSessionState {
    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }
}

/// Encodes a `ClientCommand` for JSON-RPC harnesses (Codex App Server or ACP) using their
/// live remote thread/session id and active turn id.
pub fn encode_rpc_command(
    harness: HarnessKind,
    cmd: &ClientCommand,
    rpc: &mut RpcSessionState,
) -> Option<String> {
    match (harness, cmd) {
        (HarnessKind::Codex, ClientCommand::PromptSend { text, behavior, .. }) => {
            let Some(thread_id) = rpc.remote_session_id.clone() else {
                rpc.pending_prompts
                    .push_back((text.clone(), behavior.clone()));
                return None;
            };
            let id = rpc.alloc_id();
            if behavior.as_deref() == Some("steer")
                && let Some(turn_id) = rpc.active_turn_id.clone()
            {
                rpc.non_turn_request_ids.insert(id);
                return Some(codex_app::turn_steer_request(id, &thread_id, &turn_id, text));
            }
            Some(codex_app::turn_start_request(id, &thread_id, text))
        }
        (HarnessKind::Codex, ClientCommand::TurnAbort { .. }) => {
            let thread_id = rpc.remote_session_id.clone()?;
            let turn_id = rpc.active_turn_id.clone()?;
            let id = rpc.alloc_id();
            rpc.non_turn_request_ids.insert(id);
            Some(codex_app::turn_interrupt_request(id, &thread_id, &turn_id))
        }
        (HarnessKind::Acp, ClientCommand::PromptSend { text, behavior, .. }) => {
            let Some(acp_sid) = rpc
                .remote_session_id
                .clone()
                .filter(|_| rpc.unconfirmed_mode.is_none())
            else {
                rpc.pending_prompts
                    .push_back((text.clone(), behavior.clone()));
                return None;
            };
            let id = rpc.alloc_id();
            let prompt_text = match rpc.pending_study_preamble.take() {
                Some(preamble) => format!("{preamble}\n\n{text}"),
                None => text.clone(),
            };
            Some(acp::session_prompt_request(id, &acp_sid, &prompt_text))
        }
        (HarnessKind::Acp, ClientCommand::TurnAbort { .. }) => {
            let acp_sid = rpc.remote_session_id.clone()?;
            Some(acp::session_cancel_notification(&acp_sid))
        }
        _ => None,
    }
}

/// Takes an ACP session through its preset's start mode: asks for the mode once the session is
/// open (`id=2` answered), and clears `unconfirmed_mode` when the agent confirms it. When the
/// agent refuses, or says it is in another mode, returns the error frame to handle in place of
/// its answer; the waiting prompts are dropped and the child is to be stopped.
fn start_mode_step(rpc: &mut RpcSessionState, frame: &Value, out: &mut Vec<String>) -> Option<Value> {
    let mode = rpc.unconfirmed_mode?;
    if let Some(reported) = acp::reported_mode(frame) {
        rpc.reported_mode = Some(reported.to_string());
        return None;
    }
    if frame.get("method").is_some() {
        return None;
    }
    let answered = frame.get("result").is_some();
    match frame.get("id").and_then(Value::as_u64) {
        Some(2) if answered => {
            let acp_sid = rpc.remote_session_id.as_deref()?;
            out.push(acp::set_mode_request(acp::SET_MODE_ID, acp_sid, mode));
            rpc.reported_mode = None;
            None
        }
        Some(acp::SET_MODE_ID) => {
            if answered && rpc.reported_mode.as_deref().is_none_or(|m| m == mode) {
                rpc.unconfirmed_mode = None;
                return None;
            }
            rpc.pending_prompts.clear();
            rpc.start_refused = true;
            Some(json!({ "jsonrpc": "2.0", "id": acp::SET_MODE_ID, "error": {
                "code": -32000,
                "message": "The agent would not start in the mode that asks before it acts, so Astrolabe stopped it before sending it anything.",
            }}))
        }
        _ => None,
    }
}

/// Acknowledges one stdin line: `Ok` once it is written and flushed, `Err` on a write error.
pub type StdinAck = oneshot::Sender<std::io::Result<()>>;
/// Decides, exactly once, whether a queued frame is written or dropped. The writer task
/// claims it immediately before writing; a caller that stopped waiting cancels it. Whichever
/// side moves it off `PENDING` first wins, so a frame recorded as undelivered never reaches
/// the child afterwards.
#[derive(Debug, Clone, Default)]
pub struct FrameGate(Arc<AtomicU8>);

const FRAME_PENDING: u8 = 0;
const FRAME_WRITING: u8 = 1;
const FRAME_CANCELLED: u8 = 2;

impl FrameGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// Writer side: true when the frame may be written (it was not cancelled first).
    pub fn begin_write(&self) -> bool {
        self.0
            .compare_exchange(
                FRAME_PENDING,
                FRAME_WRITING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    /// Caller side: true when the frame is now cancelled and will never be written; false
    /// when the writer already started writing it.
    pub fn cancel(&self) -> bool {
        self.0
            .compare_exchange(
                FRAME_PENDING,
                FRAME_CANCELLED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }
}

/// One NDJSON line (no trailing newline) for a child's stdin.
#[derive(Debug)]
pub struct QueuedLine {
    pub line: String,
    pub ack: Option<StdinAck>,
    /// Present when the sender may cancel the frame if its ack does not arrive in time.
    pub gate: Option<FrameGate>,
}

impl QueuedLine {
    pub fn fire_and_forget(line: String) -> Self {
        Self {
            line,
            ack: None,
            gate: None,
        }
    }
}

/// Sends lines to a child's stdin, in order.
pub type SessionWriter = mpsc::UnboundedSender<QueuedLine>;

/// What a session's reader tells the relay core.
#[derive(Debug)]
pub enum RuntimeNotice {
    /// The child asked for an approval. The relay mints the id, queues it, and only then
    /// logs and broadcasts `event` (with the minted id).
    Approval {
        binding: Box<ApprovalBinding>,
        event: Box<RelayEvent>,
        /// Pi's own dialog timeout, which caps the approval TTL.
        harness_timeout_ms: Option<u64>,
        /// The folder the child runs in, as resolved at spawn ("Runs in" on the card).
        cwd: String,
        /// The last lines of the child's latest assistant text ([`astrolabe_protocol::last_lines`]).
        last_lines: Vec<String>,
    },
    /// The child no longer wants an answer to one of its own requests (Claude's
    /// `control_cancel_request`, as when its turn was interrupted).
    Withdrawn {
        session_id: String,
        generation: u64,
        harness_request_id: String,
    },
    /// The child's stdout closed or failed, or it was killed: its pending approvals are dead.
    Ended { session_id: String, generation: u64 },
    /// The child reported a state change (working, idle, …) for the session registry.
    State {
        session_id: String,
        generation: u64,
        state: SessionState,
    },
    /// The child said who it is: Claude's own session id, Pi's session file, the model.
    Identity {
        session_id: String,
        generation: u64,
        identity: HarnessIdentity,
    },
    /// The child refused the permission mode it was asked for.
    ModeRefused { session_id: String, generation: u64 },
    /// The child's model, effort or permission mode changed; `None` for what did not.
    Settings {
        session_id: String,
        generation: u64,
        settings: SessionSettings,
    },
}

/// True when `frame` carries a non-empty `parent_tool_use_id` (subagent stream).
/// Treats absent, `null`, and `""` as `None` consistently with `adapters.rs`.
fn has_parent_tool_use_id(frame: &Value) -> bool {
    frame
        .get("parent_tool_use_id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
}

/// True for a Claude `stream_event` whose event is an assistant `message_start` (the top-level
/// Pi shape is matched where `turn_seq` is counted). A subagent's stream is not counted.
fn starts_assistant_message(frame: &Value) -> bool {
    frame.get("type").and_then(Value::as_str) == Some("stream_event")
        && frame.pointer("/event/type").and_then(Value::as_str) == Some("message_start")
        && frame
            .pointer("/event/message/role")
            .is_none_or(|r| r.as_str() == Some("assistant"))
        && !has_parent_tool_use_id(frame)
}

/// How much of a child's latest assistant text the reader keeps for the card's last lines.
const LAST_TEXT_KEEP: usize = 8 * 1024;

/// Appends `delta` to `text`, then keeps only its last [`LAST_TEXT_KEEP`] bytes (cut at a
/// character boundary).
fn keep_tail(text: &mut String, delta: &str) {
    text.push_str(delta);
    if text.len() > LAST_TEXT_KEEP {
        let mut start = text.len() - LAST_TEXT_KEEP;
        while !text.is_char_boundary(start) {
            start += 1;
        }
        text.drain(..start);
    }
}

/// Request id of the `get_state` the relay sends every Pi child at spawn, to learn its
/// session file.
pub const PI_STATE_REQ_ID: &str = "astrolabe_get_state";

/// How long a session's reader task waits for its killed child to be reaped.
pub const CHILD_REAP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// What a raw harness frame says about the harness itself, if anything: Claude's
/// `system/init` carries its session id and model; the answer to the relay's Pi `get_state`
/// carries the session file and model.
pub fn harness_identity(harness: HarnessKind, frame: &Value) -> Option<HarnessIdentity> {
    let s = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .filter(|x| !x.is_empty())
            .map(String::from)
    };
    match harness {
        HarnessKind::ClaudeCode => {
            if frame.get("type").and_then(Value::as_str) != Some("system")
                || frame.get("subtype").and_then(Value::as_str) != Some("init")
            {
                return None;
            }
            let id = HarnessIdentity {
                harness_session_id: s(frame.get("session_id")),
                session_file: None,
                model: s(frame.get("model")),
            };
            (id != HarnessIdentity::default()).then_some(id)
        }
        HarnessKind::Pi => {
            if frame.get("type").and_then(Value::as_str) != Some("response")
                || frame.get("id").and_then(Value::as_str) != Some(PI_STATE_REQ_ID)
                || frame.get("success").and_then(Value::as_bool) != Some(true)
            {
                return None;
            }
            let id = HarnessIdentity {
                harness_session_id: None,
                session_file: s(frame.pointer("/data/sessionFile")).map(PathBuf::from),
                model: s(frame.pointer("/data/model/id")),
            };
            (id != HarnessIdentity::default()).then_some(id)
        }
        HarnessKind::Codex => {
            let tid = codex_app::extract_thread_id(frame)?;
            Some(HarnessIdentity {
                harness_session_id: Some(tid),
                session_file: None,
                model: None,
            })
        }
        HarnessKind::Acp => {
            let sid = acp::extract_session_id(frame)?;
            Some(HarnessIdentity {
                harness_session_id: Some(sid),
                session_file: None,
                model: None,
            })
        }
    }
}

/// Harness executables. Injectable so tests can run a fake child.
#[derive(Debug, Clone)]
pub struct HarnessBins {
    pub pi: PathBuf,
    pub claude: PathBuf,
    /// `CLAUDE_CONFIG_DIR` for Claude children, from relay config only (the relay binary
    /// reads `<state dir>/claude-config-dir.json`). `None`: the variable
    /// is removed from the child's environment, so Claude uses its default config dir and
    /// never one inherited from whoever started the relay.
    pub claude_config_dir: Option<PathBuf>,
}

impl HarnessBins {
    /// The relay binary's harness settings: the default executables, and Claude's
    /// `CLAUDE_CONFIG_DIR` from `<state_dir>/claude-config-dir.json` (see
    /// [`crate::start_policy::load_claude_config_dir`]). The second value is why that file
    /// was refused, for the log.
    pub fn from_state_dir(state_dir: &std::path::Path, euid: u32) -> (Self, Option<String>) {
        let (claude_config_dir, problem) = crate::start_policy::load_claude_config_dir(
            &state_dir.join("claude-config-dir.json"),
            euid,
        );
        (
            Self {
                claude_config_dir,
                ..Self::default()
            },
            problem,
        )
    }
}

impl Default for HarnessBins {
    fn default() -> Self {
        Self {
            pi: PathBuf::from("pi"),
            claude: PathBuf::from("claude"),
            claude_config_dir: None,
        }
    }
}

/// How a session's child came to exist. Logged at spawn and readable by tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnPath {
    /// A warm `pi --mode rpc` process that had already taken over the session file.
    Warm,
    /// A fresh spawn; `reason` says why the warm pool was not used (when it was tried).
    Cold { reason: Option<String> },
}

/// What the relay learned before spawning a session: the Pi session file to resume, Claude's
/// UUID session id to `--resume`, a warm process that already switched to it, or why there is none.
#[derive(Default)]
pub struct SpawnPlan {
    pub session_file: Option<PathBuf>,
    /// Claude Code's UUID session id for `--resume` (validated with `sessions::is_uuid`).
    pub harness_session_id: Option<String>,
    pub warm: Option<WarmProcess>,
    pub cold_reason: Option<String>,
    /// `--model` for a cold spawn (both harnesses).
    pub model: Option<String>,
    /// Claude Code `--permission-mode` or Codex sandbox mode for a cold spawn.
    pub permission_mode: Option<String>,
    /// Claude Code `--effort` for a cold spawn.
    pub effort: Option<String>,
    /// Optional ACP preset name (for `HarnessKind::Acp`).
    pub preset: Option<String>,
    /// Session space name used to filter Study ACP `mcpServers` and room charters.
    pub space: Option<String>,
}

/// The environment changes for a cold spawn of `harness`: for Claude, `CLAUDE_CONFIG_DIR`
/// is set from relay config or removed (`None`). The rest of the relay's environment is
/// inherited.
pub fn harness_env(
    harness: HarnessKind,
    bins: &HarnessBins,
) -> Vec<(&'static str, Option<PathBuf>)> {
    match harness {
        HarnessKind::ClaudeCode => vec![("CLAUDE_CONFIG_DIR", bins.claude_config_dir.clone())],
        HarnessKind::Pi | HarnessKind::Codex | HarnessKind::Acp => Vec::new(),
    }
}

/// The argv for a cold spawn of `harness` under `plan`. The model, permission mode, and
/// preset are checked again here (`start_policy`), so a respawn from a registry row gets
/// the same refusals as a new start; each value goes as its own argument after its flag.
pub fn cold_spawn_args(harness: HarnessKind, plan: &SpawnPlan) -> Result<Vec<String>, String> {
    crate::start_policy::check_start(
        harness,
        plan.model.as_deref(),
        plan.permission_mode.as_deref(),
    )?;
    crate::start_policy::check_preset(harness, plan.preset.as_deref())?;
    let mut args = match harness {
        HarnessKind::Pi => pi_rpc_args(plan.session_file.as_deref()),
        HarnessKind::ClaudeCode => {
            let resume = plan
                .harness_session_id
                .as_deref()
                .filter(|id| crate::sessions::is_uuid(id));
            claude_stream_args(resume)
        }
        HarnessKind::Codex => codex_app::codex_app_server_args(),
        HarnessKind::Acp => acp::resolve_preset(plan.preset.as_deref())?
            .args
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
    };
    if matches!(harness, HarnessKind::ClaudeCode | HarnessKind::Pi)
        && let Some(model) = &plan.model
    {
        args.push("--model".into());
        args.push(model.clone());
    }
    if harness == HarnessKind::ClaudeCode {
        // Always a mode, so none is inherited from a settings file, and bypass disabled
        // outright whatever any settings file says.
        let mode = plan
            .permission_mode
            .as_deref()
            .unwrap_or(crate::start_policy::CLAUDE_DEFAULT_MODE);
        args.push("--permission-mode".into());
        args.push(mode.into());
        args.push("--settings".into());
        args.push(crate::start_policy::CLAUDE_START_SETTINGS.into());
        if let Some(effort) = plan.effort.as_deref().filter(|e| crate::start_policy::is_effort(e)) {
            args.push("--effort".into());
            args.push(effort.into());
        }
    }
    Ok(args)
}

pub struct LiveSessionHandle {
    pub harness: HarnessKind,
    pub spawn_path: SpawnPath,
    pub pid: Option<u32>,
    pub generation: u64,
    pub stdin_tx: SessionWriter,
    pub kill_tx: Option<oneshot::Sender<()>>,
    /// Set by the reader task when the child ends (kill, stdout EOF, read error), before it
    /// kills and reaps it. A killed handle is removed from `live` before its kill is sent.
    /// Until the reap the pid cannot be reused (an exited child stays a zombie), so egress
    /// attribution by pid is sound only while this is false.
    pub exited: Arc<AtomicBool>,
    /// Set by the reader task once the killed child was reaped (or its reap timed out).
    pub reaped: Arc<AtomicBool>,
    /// Shared JSON-RPC state for Codex App Server and ACP sessions.
    pub rpc: Arc<Mutex<RpcSessionState>>,
}

impl LiveSessionHandle {
    /// Whether this child can still take a line: its writer is open and the reader has not
    /// seen it end. The writer alone is not enough: it stays open after a child exits on its
    /// own until a write to it fails, so a closed-writer check would call a dead child live.
    fn running(&self) -> bool {
        !self.stdin_tx.is_closed() && !self.exited.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSessionInfo {
    pub session_id: String,
    pub harness: HarnessKind,
    pub pid: Option<u32>,
}

/// Per-child stdout line processor shared between direct spawns (`ensure_session`)
/// and re-adopted detached holders (`adopt_holder`).
struct LineProcessor {
    harness: HarnessKind,
    sid: String,
    cwd_str: String,
    generation: u64,
    events_tx: EventBus,
    event_log: Option<Arc<Mutex<EventLog>>>,
    fallback_seq: Arc<AtomicU64>,
    notice_tx: mpsc::UnboundedSender<RuntimeNotice>,
    rpc: Arc<Mutex<RpcSessionState>>,
    stdin_tx: SessionWriter,
    turn_seq: u64,
    /// The child's latest assistant text, for the approval card's last lines. A new
    /// assistant message replaces it once that message has text of its own.
    last_text: String,
    fresh_message: bool,
    /// Set when ACP finishes a turn so the next ACP chunk bumps `turn_seq` and clears `last_text`.
    acp_after_turn_end: bool,
    last_reported_remote_id: Option<String>,
    /// Each running Codex turn's latest aggregated diff, by turn id (a subagent's turns share
    /// this stream). Codex resends the whole diff on every change, so it is held and emitted
    /// once, when the turn or the child ends.
    held_turn_diffs: Vec<(String, RelayEvent)>,
    /// The plan a Claude child keeps with its task tools. Started from the plan last logged at
    /// the child's first frame, when a backfill before it has been logged too.
    claude_tasks: Option<ClaudeTasks>,
}

impl LineProcessor {
    /// Refuses a JSON-RPC server request the relay does not queue as an approval.
    fn refuse_unhandled_request(&self, frame: &Value) {
        let reply = match self.harness {
            HarnessKind::Codex => codex_app::unhandled_request_reply(frame),
            HarnessKind::Acp => acp::unhandled_request_reply(frame),
            _ => None,
        };
        let Some(reply) = reply else {
            return;
        };
        let method = frame["method"].as_str().unwrap_or_default();
        crate::relay_log!(
            "[astrolabe-relay] refused an unsupported harness request. SessionId: {}, Method: {}",
            self.sid,
            crate::relay::log_text(&method.chars().take(128).collect::<String>())
        );
        if self
            .stdin_tx
            .send(QueuedLine::fire_and_forget(reply.to_string()))
            .is_err()
        {
            crate::relay_log!(
                "[astrolabe-relay] session writer closed; refusal dropped. SessionId: {}",
                self.sid
            );
        }
    }

    /// The child would not take its start mode, so it must not run on.
    fn start_refused(&self) -> bool {
        self.rpc.lock().unwrap_or_else(|p| p.into_inner()).start_refused
    }

    /// Emits the diff held for `turn_id`, or every held diff when it is `None`.
    fn flush_turn_diffs(&mut self, turn_id: Option<&str>) {
        let (flush, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held_turn_diffs)
            .into_iter()
            .partition(|(id, _)| turn_id.is_none_or(|t| t == id));
        self.held_turn_diffs = keep;
        for (_, ev) in flush {
            emit_event(
                &self.event_log,
                &self.fallback_seq,
                &self.events_tx,
                &self.sid,
                ev,
            );
        }
    }

    fn handle_line(&mut self, line: &str) {
        let Ok(mut frame) = serde_json::from_str::<Value>(line.trim()) else {
            return;
        };
        self.refuse_unhandled_request(&frame);
        let mut suppress_turn_end = false;
        // A session whose start mode is not confirmed has had no prompt, so the agent may have
        // nothing saved to load: its id is reported only once the mode is.
        let mut identity_waits = false;
        let mut confirmed_id = None;
        if self.harness == HarnessKind::Codex {
            let flush_prompts = {
                let mut rpc = self.rpc.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(id) = frame.get("id").and_then(Value::as_u64)
                    && frame.get("method").is_none()
                {
                    if frame.get("error").is_some() {
                        if matches!(id, 1 | 2) {
                            rpc.pending_resume_id = None;
                            rpc.pending_prompts.clear();
                        }
                        if rpc.non_turn_request_ids.remove(&id) {
                            suppress_turn_end = true;
                        }
                    } else if frame.get("result").is_some() {
                        rpc.non_turn_request_ids.remove(&id);
                        if id == 2 {
                            let resumed = rpc.pending_resume_id.take();
                            if rpc.remote_session_id.is_none()
                                && let Some(rid) =
                                    resumed.filter(|r| crate::sessions::is_valid_opaque_remote_id(r))
                            {
                                rpc.remote_session_id = Some(rid);
                            }
                        }
                    }
                }
                if let Some(tid) = codex_app::extract_thread_id(&frame) {
                    if crate::sessions::is_valid_opaque_remote_id(&tid) {
                        rpc.pending_resume_id = None;
                        rpc.remote_session_id = Some(tid);
                    } else {
                        crate::relay_log!(
                            "[astrolabe-relay] ignoring invalid Codex thread id. SessionId: {}, ThreadId: {}",
                            self.sid,
                            crate::relay::log_text(&tid)
                        );
                    }
                }
                if frame.get("method").and_then(Value::as_str) == Some("turn/completed") {
                    if let Some(done_id) = frame
                        .pointer("/params/turn/id")
                        .or_else(|| frame.pointer("/params/turnId"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        && !rpc.completed_turn_ids.iter().any(|c| c == done_id)
                    {
                        if rpc.completed_turn_ids.len() >= 64 {
                            rpc.completed_turn_ids.pop_front();
                        }
                        rpc.completed_turn_ids.push_back(done_id.to_string());
                    }
                    rpc.active_turn_id = None;
                }
                if let Some(turn_id) = codex_app::extract_turn_id(&frame)
                    && !rpc.completed_turn_ids.iter().any(|c| c == &turn_id)
                {
                    rpc.active_turn_id = Some(turn_id);
                }
                let mut out = Vec::new();
                if let Some(tid) = rpc.remote_session_id.clone() {
                    while let Some((text, behavior)) = rpc.pending_prompts.pop_front() {
                        let id = rpc.alloc_id();
                        let encoded = if behavior.as_deref() == Some("steer")
                            && let Some(turn_id) = rpc.active_turn_id.clone()
                        {
                            rpc.non_turn_request_ids.insert(id);
                            codex_app::turn_steer_request(id, &tid, &turn_id, &text)
                        } else {
                            codex_app::turn_start_request(id, &tid, &text)
                        };
                        out.push(encoded);
                    }
                }
                out
            };
            for line in flush_prompts {
                if self.stdin_tx.send(QueuedLine::fire_and_forget(line)).is_err() {
                    crate::relay_log!(
                        "[astrolabe-relay] session writer closed; queued prompt dropped. SessionId: {}",
                        self.sid
                    );
                }
            }
            if frame.get("method").and_then(Value::as_str) == Some("turn/started") {
                self.turn_seq += 1;
                self.fresh_message = true;
            }
        } else if self.harness == HarnessKind::Acp {
            let flush_prompts = {
                let mut rpc = self.rpc.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(id) = frame.get("id").and_then(Value::as_u64)
                    && frame.get("method").is_none()
                {
                    if frame.get("error").is_some() {
                        if matches!(id, 1 | 2) {
                            rpc.pending_resume_id = None;
                            rpc.pending_prompts.clear();
                        }
                        if rpc.non_turn_request_ids.remove(&id) {
                            suppress_turn_end = true;
                        }
                    } else if frame.get("result").is_some() {
                        rpc.non_turn_request_ids.remove(&id);
                        if id == 2 {
                            let resumed = rpc.pending_resume_id.take();
                            if rpc.remote_session_id.is_none()
                                && let Some(rid) =
                                    resumed.filter(|r| crate::sessions::is_valid_opaque_remote_id(r))
                            {
                                rpc.remote_session_id = Some(rid);
                            }
                        }
                    }
                }
                if let Some(acp_sid) = acp::extract_session_id(&frame) {
                    if crate::sessions::is_valid_opaque_remote_id(&acp_sid) {
                        rpc.pending_resume_id = None;
                        rpc.remote_session_id = Some(acp_sid);
                    } else {
                        crate::relay_log!(
                            "[astrolabe-relay] ignoring invalid ACP session id. SessionId: {}, AcpSessionId: {}",
                            self.sid,
                            crate::relay::log_text(&acp_sid)
                        );
                    }
                }
                let mut out = Vec::new();
                let unconfirmed = rpc.unconfirmed_mode.is_some();
                if let Some(refusal) = start_mode_step(&mut rpc, &frame, &mut out) {
                    crate::relay_log!(
                        "[astrolabe-relay] ACP agent did not take the start mode; stopping it. SessionId: {}, Answer: {}",
                        self.sid,
                        crate::relay::log_text(&frame.to_string().chars().take(512).collect::<String>())
                    );
                    frame = refusal;
                }
                identity_waits = rpc.unconfirmed_mode.is_some();
                if unconfirmed && !identity_waits {
                    confirmed_id = rpc.remote_session_id.clone();
                }
                if let Some(acp_sid) = rpc.remote_session_id.clone().filter(|_| rpc.unconfirmed_mode.is_none()) {
                    while let Some((text, _)) = rpc.pending_prompts.pop_front() {
                        let id = rpc.alloc_id();
                        let prompt_text = match rpc.pending_study_preamble.take() {
                            Some(preamble) => format!("{preamble}\n\n{text}"),
                            None => text,
                        };
                        out.push(acp::session_prompt_request(id, &acp_sid, &prompt_text));
                    }
                }
                out
            };
            for line in flush_prompts {
                if self.stdin_tx.send(QueuedLine::fire_and_forget(line)).is_err() {
                    crate::relay_log!(
                        "[astrolabe-relay] session writer closed; queued prompt dropped. SessionId: {}",
                        self.sid
                    );
                }
            }
        }
        let identity = confirmed_id
            .map(|id| HarnessIdentity { harness_session_id: Some(id), session_file: None, model: None })
            .or_else(|| harness_identity(self.harness, &frame))
            .filter(|_| !identity_waits);
        if let Some(identity) = identity {
            let remote_id_unchanged = identity.harness_session_id.is_some()
                && identity.harness_session_id == self.last_reported_remote_id
                && identity.session_file.is_none()
                && identity.model.is_none();
            if !remote_id_unchanged {
                if let Some(rid) = &identity.harness_session_id {
                    self.last_reported_remote_id = Some(rid.clone());
                }
                let _ = self.notice_tx.send(RuntimeNotice::Identity {
                    session_id: self.sid.clone(),
                    generation: self.generation,
                    identity,
                });
            }
        }
        if self.harness == HarnessKind::ClaudeCode
            && frame.get("type").and_then(Value::as_str) == Some("result")
            && !has_parent_tool_use_id(&frame)
        {
            let _ = self.notice_tx.send(RuntimeNotice::State {
                session_id: self.sid.clone(),
                generation: self.generation,
                state: SessionState::Idle,
            });
        }
        if self.harness == HarnessKind::ClaudeCode
            && frame.get("type").and_then(Value::as_str) == Some("control_cancel_request")
            && let Some(id) = frame.get("request_id").and_then(Value::as_str)
        {
            let _ = self.notice_tx.send(RuntimeNotice::Withdrawn {
                session_id: self.sid.clone(),
                generation: self.generation,
                harness_request_id: id.to_string(),
            });
            return;
        }
        if frame.get("type").and_then(Value::as_str) == Some("message_start")
            && frame.pointer("/message/role").and_then(Value::as_str) == Some("assistant")
        {
            self.turn_seq += 1;
            self.fresh_message = true;
        } else if frame.get("type").and_then(Value::as_str) == Some("extension_error") {
            crate::relay_log!("[astrolabe-relay] [{} extension_error] {frame}", self.sid);
        }
        // Claude streams its message_start inside a stream_event.
        if starts_assistant_message(&frame) {
            self.turn_seq += 1;
            self.fresh_message = true;
        }
        // A subagent's stream (Claude's parent_tool_use_id) is not
        // what the session's own agent last said.
        let own_text = !has_parent_tool_use_id(&frame);
        let mut normalized = match self.harness {
            HarnessKind::Pi => normalize_pi_frame(&self.sid, "default", false, &frame),
            HarnessKind::ClaudeCode => normalize_claude_frame(&self.sid, "default", false, &frame),
            HarnessKind::Codex => {
                codex_app::normalize_codex_frame(&self.sid, "default", false, &frame)
            }
            HarnessKind::Acp => acp::normalize_acp_frame(&self.sid, "default", false, &frame),
        };
        if self.harness == HarnessKind::ClaudeCode {
            let tasks = self.claude_tasks.get_or_insert_with(|| {
                let log = self.event_log.as_ref().map(|l| l.lock().unwrap_or_else(|p| p.into_inner()));
                ClaudeTasks::new(log.map(|l| l.last_plan(&self.sid)).unwrap_or_default())
            });
            if let Some(items) = tasks.observe(&frame) {
                normalized.push(RelayEvent::TodoUpdate { session_id: self.sid.clone(), items });
            }
        }
        if self.harness == HarnessKind::Codex
            && frame.get("method").and_then(Value::as_str) == Some("turn/diff/updated")
        {
            // An empty diff (the turn undid its changes) normalizes to nothing and clears it.
            let turn_id = frame
                .pointer("/params/turnId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            self.held_turn_diffs.retain(|(id, _)| id != turn_id);
            if let Some(ev) = normalized.into_iter().next() {
                self.held_turn_diffs.push((turn_id.to_string(), ev));
            }
            return;
        }
        for mut ev in normalized {
            if suppress_turn_end
                && matches!(
                    ev,
                    RelayEvent::TurnEnd { .. }
                        | RelayEvent::SessionState {
                            status: SessionStatus::Idle,
                            ..
                        }
                )
            {
                continue;
            }
            if let RelayEvent::ApprovalRequest {
                id, kind, options, ..
            } = &ev
            {
                let tool_input = match self.harness {
                    HarnessKind::ClaudeCode => claude_tool_input(&frame),
                    _ => None,
                };
                let harness_timeout_ms = match self.harness {
                    HarnessKind::Pi => pi_dialog_timeout_ms(&frame),
                    _ => None,
                };
                let (rpc_id, explicit_allow) = match self.harness {
                    HarnessKind::Codex => (codex_app::approval_rpc_id(&frame), None),
                    HarnessKind::Acp => (
                        acp::permission_rpc_id(&frame),
                        Some(acp::allow_option_ids(&frame)),
                    ),
                    _ => (None, None),
                };
                let mut binding = ApprovalBinding::with_rpc(
                    &self.sid,
                    self.harness,
                    self.generation,
                    id,
                    *kind,
                    options,
                    tool_input,
                    rpc_id,
                    explicit_allow,
                );
                if self.harness == HarnessKind::ClaudeCode {
                    binding.questions = crate::questions::claude_questions(&frame).unwrap_or_default();
                }
                // Counted from here, as close to Pi's own clock start as the relay sees.
                binding.harness_deadline = crate::approvals::harness_deadline(
                    std::time::Instant::now(),
                    harness_timeout_ms,
                );
                let id = id.clone();
                if self
                    .notice_tx
                    .send(RuntimeNotice::Approval {
                        binding: Box::new(binding),
                        event: Box::new(ev),
                        harness_timeout_ms,
                        cwd: self.cwd_str.clone(),
                        last_lines: astrolabe_protocol::last_lines(&self.last_text),
                    })
                    .is_err()
                {
                    crate::relay_log!(
                        "[astrolabe-relay] relay core gone; approval request dropped (harness waits, fail closed). SessionId: {}, HarnessRequestId: {}",
                        self.sid,
                        crate::relay::log_text(&id)
                    );
                }
                continue;
            }
            if let Some((reply, notice)) = unshown_form_reply(&ev, &frame) {
                if self
                    .stdin_tx
                    .send(QueuedLine::fire_and_forget(reply.to_string()))
                    .is_err()
                {
                    crate::relay_log!(
                        "[astrolabe-relay] session writer closed; form decline dropped. SessionId: {}",
                        self.sid
                    );
                }
                ev = notice;
            }
            if let RelayEvent::SessionState { status, .. } = &ev {
                let _ = self.notice_tx.send(RuntimeNotice::State {
                    session_id: self.sid.clone(),
                    generation: self.generation,
                    state: (*status).into(),
                });
            }
            if let RelayEvent::SystemNotice { subtype, message, .. } = &ev
                && subtype == "setting_refused"
                && message.contains("permission mode")
            {
                let _ = self.notice_tx.send(RuntimeNotice::ModeRefused {
                    session_id: self.sid.clone(),
                    generation: self.generation,
                });
            }
            if let RelayEvent::SessionCapabilities { model, effort, permission_mode, .. } = &ev
                && self.harness == HarnessKind::ClaudeCode
            {
                let _ = self.notice_tx.send(RuntimeNotice::Settings {
                    session_id: self.sid.clone(),
                    generation: self.generation,
                    settings: SessionSettings {
                        model: model.clone(),
                        effort: effort.clone(),
                        permission_mode: permission_mode.clone(),
                    },
                });
            }
            if let RelayEvent::TurnDelta { kind, delta, .. } = &ev
                && (kind == "text" || kind == "thinking")
            {
                if self.harness == HarnessKind::Acp && self.acp_after_turn_end {
                    self.turn_seq += 1;
                    self.fresh_message = true;
                    self.acp_after_turn_end = false;
                }
                if kind == "text" && own_text {
                    if self.fresh_message {
                        self.last_text.clear();
                        self.fresh_message = false;
                    }
                    keep_tail(&mut self.last_text, delta);
                }
            }
            if matches!(ev, RelayEvent::TurnEnd { .. }) {
                self.flush_turn_diffs(frame.pointer("/params/turn/id").and_then(Value::as_str));
            }
            if self.harness == HarnessKind::Acp && matches!(ev, RelayEvent::TurnEnd { .. }) {
                self.acp_after_turn_end = true;
            }
            match &mut ev {
                RelayEvent::TurnDelta { message_id, .. }
                | RelayEvent::BlockStart { message_id, .. }
                | RelayEvent::BlockStop { message_id, .. }
                    if message_id == "pi-stream"
                        || message_id == "claude-stream"
                        || message_id == "acp-stream" =>
                {
                    *message_id = format!("{message_id}-{}", self.turn_seq);
                }
                RelayEvent::SessionState { cwd, .. } if cwd.is_empty() => {
                    *cwd = self.cwd_str.clone();
                }
                _ => {}
            }
            emit_event(
                &self.event_log,
                &self.fallback_seq,
                &self.events_tx,
                &self.sid,
                ev,
            );
        }
    }
}

pub struct SessionRuntime {
    live: HashMap<String, LiveSessionHandle>,
    /// Every session this runtime has started a child for, in this relay's life.
    spawned: HashSet<String>,
    bins: HarnessBins,
    /// Relay state directory, used to reload `<state dir>/acp-study.json` at ACP spawn.
    state_dir: Option<PathBuf>,
    /// Test seam: overrides the ACP binary and argv in cold spawns without mutating `PATH`.
    /// Absent from release builds.
    #[cfg(any(test, feature = "test-seams"))]
    acp_test_cmd: Option<(PathBuf, Vec<String>)>,
    notice_tx: mpsc::UnboundedSender<RuntimeNotice>,
    next_generation: u64,
    pool: WarmPool,
}

impl SessionRuntime {
    pub fn new(bins: HarnessBins, notice_tx: mpsc::UnboundedSender<RuntimeNotice>) -> Self {
        Self {
            live: HashMap::new(),
            spawned: HashSet::new(),
            bins,
            state_dir: None,
            #[cfg(any(test, feature = "test-seams"))]
            acp_test_cmd: None,
            notice_tx,
            next_generation: 1,
            pool: WarmPool::new(false),
        }
    }

    /// Configures the private relay state directory so ACP spawns reload `acp-study.json`.
    pub fn set_state_dir(&mut self, dir: PathBuf) {
        self.state_dir = Some(dir);
    }

    /// Test seam: replaces the ACP executable lookup with `(bin, args)` for cold spawns.
    /// Absent from release builds.
    #[cfg(any(test, feature = "test-seams"))]
    pub fn set_acp_test_cmd(&mut self, bin: PathBuf, args: Vec<String>) {
        self.acp_test_cmd = Some((bin, args));
    }

    /// True when the test seam overrides ACP executable lookup.
    pub fn has_acp_test_cmd(&self) -> bool {
        #[cfg(any(test, feature = "test-seams"))]
        {
            self.acp_test_cmd.is_some()
        }
        #[cfg(not(any(test, feature = "test-seams")))]
        {
            false
        }
    }

    /// Turns on the single warm `pi --mode rpc` process the relay keeps for handoffs. Returns
    /// false when it was already on (the pool, and any warm process, is left as it is).
    pub fn enable_warm_pool(&mut self) -> bool {
        if self.pool.is_enabled() {
            return false;
        }
        self.pool = WarmPool::new(true);
        true
    }

    pub fn pool(&self) -> &WarmPool {
        &self.pool
    }

    pub fn pool_mut(&mut self) -> &mut WarmPool {
        &mut self.pool
    }

    /// `CLAUDE_CONFIG_DIR` configured for Claude children, if any.
    pub fn claude_config_dir(&self) -> Option<PathBuf> {
        self.bins.claude_config_dir.clone()
    }

    /// The Pi executable, for refilling the pool.
    pub fn pi_bin(&self) -> PathBuf {
        self.bins.pi.clone()
    }

    /// Test seam: the channel children report on, so a test can queue a notice as a child
    /// that is already gone would have. Absent from release builds.
    #[cfg(any(test, feature = "test-seams"))]
    pub fn notice_sender(&self) -> mpsc::UnboundedSender<RuntimeNotice> {
        self.notice_tx.clone()
    }

    /// The generation of `session_id`'s current child, if it has one.
    pub fn generation_of(&self, session_id: &str) -> Option<u64> {
        self.live.get(session_id).map(|h| h.generation)
    }

    /// True when `session_id` already has a live child: one the reader has not seen end.
    pub fn is_live(&self, session_id: &str) -> bool {
        self.live
            .get(session_id)
            .is_some_and(LiveSessionHandle::running)
    }

    /// How `session_id`'s current child was spawned.
    pub fn spawn_path(&self, session_id: &str) -> Option<SpawnPath> {
        self.live.get(session_id).map(|h| h.spawn_path.clone())
    }

    /// The stdin writer of `session_id`'s child, only if it is still the child of
    /// `generation` (a respawned child never receives an answer meant for its predecessor).
    pub fn writer_for(&self, session_id: &str, generation: u64) -> Option<SessionWriter> {
        self.live
            .get(session_id)
            .filter(|h| h.generation == generation && h.running())
            .map(|h| h.stdin_tx.clone())
    }

    pub fn list_sessions(&self) -> Vec<LiveSessionInfo> {
        let mut out: Vec<LiveSessionInfo> = self
            .live
            .iter()
            .filter(|(_, h)| h.running())
            .map(|(sid, h)| LiveSessionInfo {
                session_id: sid.clone(),
                harness: h.harness,
                pid: h.pid,
            })
            .collect();
        out.sort_by(|a, b| a.session_id.cmp(&b.session_id));
        out
    }

    /// The children that may be an egress requester: in the live map, not yet seen to exit,
    /// with a known non-zero pid. Also what `state.json` reports as `live`.
    pub fn live_children(&self) -> Vec<crate::network::LiveChild> {
        self.live
            .iter()
            .filter(|(_, h)| !h.exited.load(Ordering::SeqCst))
            .filter_map(|(sid, h)| {
                let pid = h.pid.filter(|p| *p != 0)?;
                Some(crate::network::LiveChild {
                    session_id: sid.clone(),
                    generation: h.generation,
                    harness: h.harness,
                    pid,
                })
            })
            .collect()
    }

    /// The reaped flags of every child in the live map, taken before `kill_all` so a caller
    /// can wait until each killed child is really gone.
    pub fn reaped_flags(&self) -> Vec<Arc<AtomicBool>> {
        self.live.values().map(|h| Arc::clone(&h.reaped)).collect()
    }

    /// Every session this runtime has started a child for, in this relay's life.
    pub fn spawned_sessions(&self) -> &HashSet<String> {
        &self.spawned
    }

    pub fn active_count(&self) -> usize {
        self.live
            .values()
            .filter(|h| h.running())
            .count()
    }

    pub fn kill_session(&mut self, session_id: &str) -> bool {
        if let Some(mut handle) = self.live.remove(session_id) {
            if let Some(kill) = handle.kill_tx.take() {
                let _ = kill.send(());
            }
            return true;
        }
        false
    }

    pub fn kill_all(&mut self) -> usize {
        self.pool.close();
        let keys: Vec<String> = self.live.keys().cloned().collect();
        let mut count = 0;
        for k in keys {
            if self.kill_session(&k) {
                count += 1;
            }
        }
        count
    }

    pub fn infer_harness(session_id: &str) -> HarnessKind {
        if session_id.starts_with("claude") || session_id.starts_with("cc-") {
            HarnessKind::ClaudeCode
        } else if session_id.starts_with("codex") || session_id.starts_with("cx-") {
            HarnessKind::Codex
        } else if session_id.starts_with("acp-") {
            HarnessKind::Acp
        } else {
            HarnessKind::Pi
        }
    }

    /// Make `session_id` live if it is not already: adopt `plan.warm` (a warm Pi process
    /// that already switched to the session file), else spawn cold. Either way the session's
    /// stdin writer, kill switch, and exit notice belong to the process actually serving it.
    #[allow(clippy::too_many_arguments)]
    pub fn ensure_session(
        &mut self,
        session_id: &str,
        cwd: PathBuf,
        plan: SpawnPlan,
        events_tx: EventBus,
        event_log: Option<Arc<Mutex<EventLog>>>,
        fallback_seq: Arc<AtomicU64>,
        blocked_pids: Arc<Mutex<HashSet<u32>>>,
    ) -> std::io::Result<SessionWriter> {
        if let Some(existing) = self.live.get(session_id)
            && existing.running()
        {
            if plan.warm.is_some() {
                crate::relay_log!(
                    "[astrolabe-relay] session already live; unused warm pi process discarded. SessionId: {session_id}"
                );
            }
            return Ok(existing.stdin_tx.clone());
        }

        let harness = Self::infer_harness(session_id);
        // Checked before the warm/cold split, so a warm Pi respawn is refused alike.
        crate::start_policy::check_start(
            harness,
            plan.model.as_deref(),
            plan.permission_mode.as_deref(),
        )
        .and_then(|()| crate::start_policy::check_preset(harness, plan.preset.as_deref()))
        .map_err(|e| {
            crate::relay_log!("[astrolabe-relay] spawn refused. SessionId: {session_id}, Reason: {e}");
            std::io::Error::other(e)
        })?;
        // A Pi child resumed from a known session file is not asked for it again.
        let ask_pi_state = harness == HarnessKind::Pi && plan.session_file.is_none();
        let rpc_init_model = plan.model.clone();
        let rpc_init_mode = plan.permission_mode.clone();
        let rpc_resume_id = plan.harness_session_id.clone();
        let generation = self.next_generation;
        self.next_generation += 1;

        let (mut child, mut child_stdin, child_stdout, spawn_path) = match plan.warm {
            Some(mut warm) if harness == HarnessKind::Pi => {
                if let Some(guard) = warm.pid_guard.as_mut() {
                    guard.disarm();
                }
                let WarmProcess {
                    child,
                    stdin,
                    stdout,
                    ..
                } = warm;
                (child, stdin, stdout, SpawnPath::Warm)
            }
            _ => {
                #[cfg(any(test, feature = "test-seams"))]
                let acp_override = if harness == HarnessKind::Acp {
                    self.acp_test_cmd.clone()
                } else {
                    None
                };
                #[cfg(not(any(test, feature = "test-seams")))]
                let acp_override: Option<(PathBuf, Vec<String>)> = None;
                let (bin, args) = if let Some((override_bin, override_args)) = acp_override {
                    (override_bin, override_args)
                } else {
                    let bin = match harness {
                        HarnessKind::Pi => self.bins.pi.clone(),
                        HarnessKind::ClaudeCode => self.bins.claude.clone(),
                        HarnessKind::Codex => PathBuf::from("codex"),
                        HarnessKind::Acp => {
                            let (p, _) = acp::resolve_preset_on_path(plan.preset.as_deref())
                                .map_err(std::io::Error::other)?;
                            p
                        }
                    };
                    let args = cold_spawn_args(harness, &plan).map_err(|e| {
                        crate::relay_log!(
                            "[astrolabe-relay] spawn refused. SessionId: {session_id}, Reason: {e}"
                        );
                        std::io::Error::other(e)
                    })?;
                    (bin, args)
                };
                let mut cmd = Command::new(&bin);
                for (key, mut value) in harness_env(harness, &self.bins) {
                    // The config dir was checked at relay start; it is checked again at each
                    // spawn, since its owner or modes can change while the relay runs.
                    if key == "CLAUDE_CONFIG_DIR"
                        && let Some(dir) = &value
                    {
                        // SAFETY: geteuid has no preconditions and cannot fail.
                        let euid = unsafe { libc::geteuid() };
                        value = match crate::start_policy::check_private_dir(dir, euid) {
                            Ok(resolved) => Some(resolved),
                            Err(e) => {
                                crate::relay_log!(
                                    "[astrolabe-relay] CLAUDE_CONFIG_DIR refused at spawn; removed. SessionId: {session_id}, Reason: {e}"
                                );
                                None
                            }
                        };
                    }
                    match value {
                        Some(v) => cmd.env(key, v),
                        None => cmd.env_remove(key),
                    };
                }
                let mut child = cmd
                    .args(&args)
                    .current_dir(&cwd)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()?;
                let stdin = child
                    .stdin
                    .take()
                    .ok_or_else(|| std::io::Error::other("missing child stdin"))?;
                let stdout = child
                    .stdout
                    .take()
                    .ok_or_else(|| std::io::Error::other("missing child stdout"))?;
                (
                    child,
                    stdin,
                    BufReader::new(stdout),
                    SpawnPath::Cold {
                        reason: plan.cold_reason,
                    },
                )
            }
        };

        let pid = child.id();
        if let Some(p) = pid {
            blocked_pids.lock().unwrap().insert(p);
        }
        match &spawn_path {
            SpawnPath::Warm => crate::relay_log!(
                "[astrolabe-relay] session spawn path=warm. SessionId: {session_id}, Pid: {}",
                pid.unwrap_or(0)
            ),
            SpawnPath::Cold { reason } => crate::relay_log!(
                "[astrolabe-relay] session spawn path=cold. SessionId: {session_id}, Pid: {}, FallbackReason: {}",
                pid.unwrap_or(0),
                reason.as_deref().unwrap_or("none")
            ),
        }
        let child_stderr = child.stderr.take();

        if let Some(stderr) = child_stderr {
            let stderr_sid = session_id.to_string();
            tokio::spawn(async move {
                let mut err_reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = err_reader.next_line().await {
                    let trimmed = line.trim_end();
                    if !trimmed.is_empty() {
                        crate::relay_log!("[astrolabe-relay] [{stderr_sid} stderr] {trimmed}");
                    }
                }
            });
        }

        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<QueuedLine>();
        let (kill_tx, mut kill_rx) = oneshot::channel::<()>();

        // Stdin writer task: one whole line per write, acked after flush. A cancelled frame
        // (its sender stopped waiting and recorded it as undelivered) is skipped. On the first
        // write error it acks that error and stops; dropping the receiver then fails every
        // queued ack, so no caller mistakes an unwritten frame for a delivered one.
        let writer_sid = session_id.to_string();
        tokio::spawn(async move {
            while let Some(QueuedLine {
                mut line,
                ack,
                gate,
            }) = stdin_rx.recv().await
            {
                if let Some(gate) = &gate
                    && !gate.begin_write()
                {
                    crate::relay_log!(
                        "[astrolabe-relay] skipping cancelled stdin frame; its sender already recorded it as undelivered. SessionId: {writer_sid}"
                    );
                    if let Some(ack) = ack {
                        let _ =
                            ack.send(Err(std::io::Error::other("frame cancelled before write")));
                    }
                    continue;
                }
                line.push('\n');
                let res = match child_stdin.write_all(line.as_bytes()).await {
                    Ok(()) => child_stdin.flush().await,
                    Err(e) => Err(e),
                };
                let failed = res.is_err();
                if let Err(e) = &res {
                    crate::relay_log!(
                        "[astrolabe-relay] stdin write to session child failed; closing writer. SessionId: {writer_sid}, Error: {e}"
                    );
                }
                if let Some(ack) = ack {
                    // The ack receiver may have given up (2 s timeout); nothing else to do.
                    let _ = ack.send(res);
                }
                if failed {
                    break;
                }
            }
        });

        // Stdout reader + lifecycle task
        let sid = session_id.to_string();
        let cwd_str = cwd.display().to_string();
        let ev_tx = events_tx.clone();
        let log_clone = event_log.clone();
        let pids_clone = Arc::clone(&blocked_pids);
        let notice_tx = self.notice_tx.clone();
        let exited = Arc::new(AtomicBool::new(false));
        let exited_flag = Arc::clone(&exited);
        let reaped = Arc::new(AtomicBool::new(false));
        let reaped_flag = Arc::clone(&reaped);

        // Emit initial session.state so UI sees the live harness immediately.
        let init_ev = RelayEvent::SessionState {
            session_id: sid.clone(),
            harness,
            mode: SessionMode::Ui,
            status: SessionStatus::Idle,
            model: None,
            cwd: cwd_str.clone(),
            worktree: None,
            thread_child: false,
        };
        emit_event(&log_clone, &fallback_seq, &ev_tx, &sid, init_ev);

        let (acp_mcp_servers, acp_preamble) = if harness == HarnessKind::Acp {
            if let Some(state_dir) = &self.state_dir {
                // SAFETY: geteuid has no preconditions and cannot fail.
                let euid = unsafe { libc::geteuid() };
                let policy_path = state_dir.join(crate::study_acp::POLICY_FILE_NAME);
                let (policy, err) = crate::study_acp::load_study_policy(&policy_path, euid);
                if let Some(reason) = err {
                    crate::relay_log!(
                        "[astrolabe-relay] acp-study policy refused; all Study connectors disabled. SessionId: {session_id}, Reason: {}",
                        crate::relay::log_text(&reason)
                    );
                }
                let ctl_bin = if !policy.effective_builtin_connectors().is_empty() {
                    let candidate = std::env::var_os("ASTROLABE_CTL_BIN")
                        .filter(|v| !v.is_empty())
                        .map(PathBuf::from)
                        .or_else(|| {
                            std::env::current_exe()
                                .ok()
                                .and_then(|exe| exe.parent().map(|d| d.join("astrolabe-ctl")))
                        });
                    match candidate {
                        Some(path) => match crate::start_policy::check_private_executable(&path, euid) {
                            Ok(resolved) => Some(resolved),
                            Err(reason) => {
                                crate::relay_log!(
                                    "[astrolabe-relay] builtin_connectors skipped: astrolabe-ctl failed check. SessionId: {session_id}, Reason: {}",
                                    crate::relay::log_text(&reason)
                                );
                                None
                            }
                        },
                        None => {
                            crate::relay_log!(
                                "[astrolabe-relay] builtin_connectors skipped: astrolabe-ctl path unavailable. SessionId: {session_id}"
                            );
                            None
                        }
                    }
                } else {
                    None
                };
                let servers = policy.mcp_servers_for_session_with_builtins(
                    plan.space.as_deref(),
                    ctl_bin.as_deref(),
                    Some(state_dir.as_path()),
                );
                let preamble = if rpc_resume_id.is_none() {
                    match policy.compile_preamble(
                        plan.space.as_deref(),
                        plan.model.as_deref(),
                        plan.preset.as_deref(),
                        euid,
                    ) {
                        Ok(p) => p,
                        Err(reason) => {
                            crate::relay_log!(
                                "[astrolabe-relay] acp-study preamble refused; continuing without preamble. SessionId: {session_id}, Reason: {}",
                                crate::relay::log_text(&reason)
                            );
                            None
                        }
                    }
                } else {
                    None
                };
                (servers, preamble)
            } else {
                (Vec::new(), None)
            }
        } else {
            (Vec::new(), None)
        };

        // Checked with the plan above, so a preset that does not resolve never gets here.
        let acp_preset = (harness == HarnessKind::Acp)
            .then(|| acp::resolve_preset(plan.preset.as_deref()))
            .and_then(Result::ok);
        let fallback_seq_clone = Arc::clone(&fallback_seq);
        let rpc_state = Arc::new(Mutex::new(RpcSessionState {
            pending_resume_id: rpc_resume_id.clone(),
            pending_study_preamble: acp_preamble,
            unconfirmed_mode: acp_preset.and_then(|p| p.start_mode),
            ..RpcSessionState::default()
        }));
        let rpc_for_reader = Arc::clone(&rpc_state);
        let stdin_for_reader = stdin_tx.clone();
        let mut processor = LineProcessor {
            harness,
            sid: sid.clone(),
            cwd_str,
            generation,
            events_tx: ev_tx,
            event_log: log_clone,
            fallback_seq: fallback_seq_clone,
            notice_tx: notice_tx.clone(),
            rpc: rpc_for_reader,
            stdin_tx: stdin_for_reader,
            turn_seq: 1,
            last_text: String::new(),
            fresh_message: false,
            acp_after_turn_end: false,
            last_reported_remote_id: None,
            held_turn_diffs: Vec::new(),
            claude_tasks: None,
        };
        tokio::spawn(async move {
            let mut reader = child_stdout.lines();
            loop {
                tokio::select! {
                    _ = &mut kill_rx => break,
                    line_res = reader.next_line() => {
                        match line_res {
                            Ok(Some(line)) => {
                                processor.handle_line(&line);
                                if processor.start_refused() {
                                    break;
                                }
                            }
                            Ok(None) => {
                                crate::relay_log!("[astrolabe-relay] session {sid} child stdout closed");
                                break;
                            }
                            Err(e) => {
                                crate::relay_log!("[astrolabe-relay] session {sid} stdout read error: {e}");
                                break;
                            }
                        }
                    }
                }
            }
            processor.flush_turn_diffs(None);
            // Every way out (kill, stdout EOF, a read error): mark the child exited before it is
            // reaped, since from the reap on its pid may be reused; then make sure it is gone,
            // so a child whose stdout closed cannot run on with grants the relay shows as none.
            exited_flag.store(true, Ordering::SeqCst);
            let _ = child.start_kill();
            if tokio::time::timeout(CHILD_REAP_TIMEOUT, child.wait())
                .await
                .is_err()
            {
                crate::relay_log!(
                    "[astrolabe-relay] session child not reaped within {} ms of its kill. SessionId: {sid}",
                    CHILD_REAP_TIMEOUT.as_millis()
                );
            }
            reaped_flag.store(true, Ordering::SeqCst);
            if let Some(p) = pid {
                pids_clone.lock().unwrap().remove(&p);
            }
            if notice_tx
                .send(RuntimeNotice::Ended {
                    session_id: sid.clone(),
                    generation,
                })
                .is_err()
            {
                crate::relay_log!(
                    "[astrolabe-relay] relay core gone; session end not reported. SessionId: {sid}"
                );
            }
        });

        // If Claude Code, send initial `initialize` handshake frame right away.
        if harness == HarnessKind::ClaudeCode {
            let init_frame = json!({
                "type": "control_request",
                "request_id": "init_1",
                "request": { "subtype": "initialize" }
            })
            .to_string();
            let _ = stdin_tx.send(QueuedLine::fire_and_forget(init_frame));
        }
        // A new Pi session: ask for its state; the answer names the session file it writes.
        if ask_pi_state {
            let state_req = json!({ "id": PI_STATE_REQ_ID, "type": "get_state" }).to_string();
            let _ = stdin_tx.send(QueuedLine::fire_and_forget(state_req));
        }
        // Codex App Server handshake: initialize -> initialized -> thread/start|thread/resume.
        if harness == HarnessKind::Codex {
            let _ = stdin_tx.send(QueuedLine::fire_and_forget(codex_app::initialize_request(1)));
            let _ = stdin_tx.send(QueuedLine::fire_and_forget(codex_app::initialized_notification()));
            let thread_req = match rpc_resume_id.as_deref() {
                Some(tid) => codex_app::thread_resume_request(
                    2,
                    tid,
                    &cwd,
                    rpc_init_model.as_deref(),
                    rpc_init_mode.as_deref(),
                ),
                None => codex_app::thread_start_request(
                    2,
                    &cwd,
                    rpc_init_model.as_deref(),
                    rpc_init_mode.as_deref(),
                ),
            };
            if let Ok(line) = thread_req {
                let _ = stdin_tx.send(QueuedLine::fire_and_forget(line));
            }
        }
        // ACP v1 handshake: initialize -> session/new|session/load.
        if harness == HarnessKind::Acp {
            let _ = stdin_tx.send(QueuedLine::fire_and_forget(acp::initialize_request(1)));
            let meta = acp_preset.and_then(|p| p.session_meta());
            let sess_req = match rpc_resume_id.as_deref() {
                Some(acp_sid) => acp::session_load_request_with_mcp(
                    2,
                    acp_sid,
                    &cwd,
                    &acp_mcp_servers,
                    meta,
                ),
                None => acp::session_new_request_with_mcp(2, &cwd, &acp_mcp_servers, meta),
            };
            let _ = stdin_tx.send(QueuedLine::fire_and_forget(sess_req));
        }

        self.live.insert(
            session_id.to_string(),
            LiveSessionHandle {
                harness,
                spawn_path,
                pid,
                generation,
                stdin_tx: stdin_tx.clone(),
                kill_tx: Some(kill_tx),
                exited,
                reaped,
                rpc: rpc_state,
            },
        );
        self.spawned.insert(session_id.to_string());
        Ok(stdin_tx)
    }

    /// Re-adopts a live session hosted by a detached `astrolabe-relay __hold` socket so it
    /// keeps streaming after a relay restart instead of being marked `Exited`.
    #[allow(clippy::too_many_arguments)]
    pub fn adopt_holder(
        &mut self,
        session_id: &str,
        cwd: PathBuf,
        pid: Option<u32>,
        socket_path: PathBuf,
        remote_session_id: Option<String>,
        events_tx: EventBus,
        event_log: Option<Arc<Mutex<EventLog>>>,
        fallback_seq: Arc<AtomicU64>,
        blocked_pids: Arc<Mutex<HashSet<u32>>>,
    ) -> std::io::Result<SessionWriter> {
        let harness = Self::infer_harness(session_id);
        let generation = self.next_generation;
        self.next_generation += 1;
        if let Some(p) = pid {
            blocked_pids
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(p);
        }
        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<QueuedLine>();
        let (kill_tx, mut kill_rx) = oneshot::channel::<()>();
        let exited = Arc::new(AtomicBool::new(false));
        let exited_flag = Arc::clone(&exited);
        let reaped = Arc::new(AtomicBool::new(false));
        let reaped_flag = Arc::clone(&reaped);
        let pids_clone = Arc::clone(&blocked_pids);
        let notice_tx = self.notice_tx.clone();
        let sid = session_id.to_string();
        let rpc_state = Arc::new(Mutex::new(RpcSessionState {
            remote_session_id,
            ..RpcSessionState::default()
        }));
        let mut processor = LineProcessor {
            harness,
            sid: sid.clone(),
            cwd_str: cwd.display().to_string(),
            generation,
            events_tx,
            event_log,
            fallback_seq,
            notice_tx: notice_tx.clone(),
            rpc: Arc::clone(&rpc_state),
            stdin_tx: stdin_tx.clone(),
            turn_seq: 1,
            last_text: String::new(),
            fresh_message: false,
            acp_after_turn_end: false,
            last_reported_remote_id: None,
            held_turn_diffs: Vec::new(),
            claude_tasks: None,
        };

        tokio::spawn(async move {
            let stream = match tokio::net::UnixStream::connect(&socket_path)
                .await
                .and_then(|s| crate::holder::verify_same_uid(&s).map(|()| s))
            {
                Ok(s) => s,
                Err(e) => {
                    crate::relay_log!(
                        "[astrolabe-relay] holder connect or peer uid check failed; marking ended. SessionId: {sid}, Error: {e}"
                    );
                    exited_flag.store(true, Ordering::SeqCst);
                    reaped_flag.store(true, Ordering::SeqCst);
                    if let Some(p) = pid {
                        pids_clone
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&p);
                    }
                    let _ = notice_tx.send(RuntimeNotice::Ended {
                        session_id: sid,
                        generation,
                    });
                    return;
                }
            };
            let (r, mut w) = stream.into_split();
            let attach = serde_json::to_string(&crate::holder::HolderRequest::Attach)
                .unwrap_or_else(|_| "{\"op\":\"attach\"}".into());
            let _ = w.write_all(format!("{attach}\n").as_bytes()).await;
            let _ = w.flush().await;
            let mut lines = BufReader::new(r).lines();
            let mut pending_acks: VecDeque<Option<StdinAck>> = VecDeque::new();
            loop {
                tokio::select! {
                    _ = &mut kill_rx => {
                        let kill = serde_json::to_string(&crate::holder::HolderRequest::Kill)
                            .unwrap_or_else(|_| "{\"op\":\"kill\"}".into());
                        let _ = w.write_all(format!("{kill}\n").as_bytes()).await;
                        let _ = w.flush().await;
                        break;
                    }
                    queued = stdin_rx.recv() => match queued {
                        Some(QueuedLine { line, ack, gate }) => {
                            if let Some(gate) = &gate && !gate.begin_write() {
                                if let Some(ack) = ack {
                                    let _ = ack.send(Err(std::io::Error::other("frame cancelled")));
                                }
                                continue;
                            }
                            let req = serde_json::to_string(&crate::holder::HolderRequest::Stdin { line });
                            let res = match req {
                                Ok(raw) => match w.write_all(format!("{raw}\n").as_bytes()).await {
                                    Ok(()) => w.flush().await,
                                    Err(e) => Err(e),
                                },
                                Err(e) => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
                            };
                            match res {
                                Ok(()) => pending_acks.push_back(ack),
                                Err(e) => {
                                    if let Some(ack) = ack {
                                        let _ = ack.send(Err(e));
                                    }
                                    break;
                                }
                            }
                        }
                        None => break,
                    },
                    next = lines.next_line() => match next {
                        Ok(Some(raw)) => match serde_json::from_str::<crate::holder::HolderEvent>(raw.trim()) {
                            Ok(crate::holder::HolderEvent::Line { line }) => {
                                processor.handle_line(&line);
                            }
                            Ok(crate::holder::HolderEvent::Ack { ok, error }) => {
                                if let Some(Some(ack)) = pending_acks.pop_front() {
                                    let res = if ok {
                                        Ok(())
                                    } else {
                                        Err(std::io::Error::other(
                                            error.unwrap_or_else(|| "holder write failed".into()),
                                        ))
                                    };
                                    let _ = ack.send(res);
                                }
                            }
                            Ok(crate::holder::HolderEvent::Error { error }) => {
                                crate::relay_log!(
                                    "[astrolabe-relay] session {sid} holder error: {}",
                                    crate::relay::log_text(&error)
                                );
                            }
                            Ok(crate::holder::HolderEvent::Exited { .. }) => break,
                            Ok(crate::holder::HolderEvent::Live { .. })
                            | Ok(crate::holder::HolderEvent::Status { .. })
                            | Err(_) => {}
                        },
                        Ok(None) | Err(_) => break,
                    }
                }
            }
            processor.flush_turn_diffs(None);
            exited_flag.store(true, Ordering::SeqCst);
            reaped_flag.store(true, Ordering::SeqCst);
            if let Some(p) = pid {
                pids_clone
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&p);
            }
            let _ = notice_tx.send(RuntimeNotice::Ended {
                session_id: sid,
                generation,
            });
        });

        self.live.insert(
            session_id.to_string(),
            LiveSessionHandle {
                harness,
                spawn_path: SpawnPath::Cold {
                    reason: Some("adopted-holder".into()),
                },
                pid,
                generation,
                stdin_tx: stdin_tx.clone(),
                kill_tx: Some(kill_tx),
                exited,
                reaped,
                rpc: rpc_state,
            },
        );
        self.spawned.insert(session_id.to_string());
        Ok(stdin_tx)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle_command(
        &mut self,
        cmd: &ClientCommand,
        default_cwd: PathBuf,
        events_tx: EventBus,
        event_log: Option<Arc<Mutex<EventLog>>>,
        fallback_seq: Arc<AtomicU64>,
        blocked_pids: Arc<Mutex<HashSet<u32>>>,
        plan: SpawnPlan,
        pre_write_event: Option<RelayEvent>,
    ) -> Result<(), String> {
        match cmd {
            ClientCommand::HandoffRequest { session_id, target } if target == "terminal" => {
                if let Some(mut handle) = self.live.remove(session_id)
                    && let Some(kill) = handle.kill_tx.take()
                {
                    let _ = kill.send(());
                }
                let ev = RelayEvent::SessionState {
                    session_id: session_id.clone(),
                    harness: Self::infer_harness(session_id),
                    mode: SessionMode::Terminal,
                    status: SessionStatus::Idle,
                    model: None,
                    cwd: default_cwd.display().to_string(),
                    worktree: None,
                    thread_child: false,
                };
                emit_event(&event_log, &fallback_seq, &events_tx, session_id, ev);
                Ok(())
            }
            ClientCommand::PromptSend { session_id, .. } => {
                let harness = Self::infer_harness(session_id);
                let is_rpc = matches!(harness, HarnessKind::Codex | HarnessKind::Acp);
                let encoded = if is_rpc {
                    None
                } else {
                    Some(encode_client_command(harness, cmd).ok_or_else(|| {
                        format!("could not encode prompt for session {session_id}")
                    })?)
                };
                match self.ensure_session(
                    session_id,
                    default_cwd,
                    plan,
                    events_tx.clone(),
                    event_log.clone(),
                    Arc::clone(&fallback_seq),
                    blocked_pids,
                ) {
                    Ok(tx) => {
                        if tx.is_closed() {
                            let msg = format!(
                                "session writer closed; prompt dropped for {session_id}"
                            );
                            crate::relay_log!(
                                "[astrolabe-relay] session writer closed; command dropped. SessionId: {session_id}"
                            );
                            return Err(msg);
                        }
                        if let Some(ev) = pre_write_event {
                            emit_event(&event_log, &fallback_seq, &events_tx, session_id, ev);
                        }
                        let to_send = if is_rpc {
                            self.live.get(session_id).and_then(|h| {
                                let mut rpc = h.rpc.lock().unwrap_or_else(|p| p.into_inner());
                                encode_rpc_command(harness, cmd, &mut rpc)
                            })
                        } else {
                            encoded
                        };
                        if let Some(line) = to_send
                            && tx.send(QueuedLine::fire_and_forget(line)).is_err()
                        {
                            let msg = format!(
                                "session writer closed; prompt dropped for {session_id}"
                            );
                            crate::relay_log!(
                                "[astrolabe-relay] session writer closed; command dropped. SessionId: {session_id}"
                            );
                            return Err(msg);
                        }
                        Ok(())
                    }
                    Err(e) => {
                        let msg = format!("failed to spawn session {session_id}: {e}");
                        crate::relay_log!("[astrolabe-relay] {msg}");
                        let err_ev = RelayEvent::TurnDelta {
                            session_id: session_id.clone(),
                            message_id: "relay-spawn-error".into(),
                            kind: "error".into(),
                            delta: format!("[error] {msg}"),
                            block_index: None,
                            parent_tool_use_id: None,
                        };
                        emit_event(&event_log, &fallback_seq, &events_tx, session_id, err_ev);
                        Err(msg)
                    }
                }
            }
            ClientCommand::TurnAbort { session_id, .. } => {
                // Never cold-spawn a harness child just to service an abort/interrupt:
                // only forward to an already-live child.
                let harness = Self::infer_harness(session_id);
                if let Some(existing) = self.live.get(session_id) {
                    let encoded = if matches!(harness, HarnessKind::Codex | HarnessKind::Acp) {
                        let mut rpc = existing.rpc.lock().unwrap_or_else(|p| p.into_inner());
                        encode_rpc_command(harness, cmd, &mut rpc)
                    } else {
                        encode_client_command(harness, cmd)
                    };
                    if let Some(encoded) = encoded
                        && existing
                            .stdin_tx
                            .send(QueuedLine::fire_and_forget(encoded))
                            .is_err()
                    {
                        crate::relay_log!(
                            "[astrolabe-relay] session writer closed; abort dropped. SessionId: {session_id}"
                        );
                    }
                }
                Ok(())
            }
            ClientCommand::SetModel {
                session_id, model, ..
            } => {
                if let Err(e) = crate::start_policy::check_model(Some(model)) {
                    crate::relay_log!("[astrolabe-relay] set_model refused. SessionId: {session_id}, Reason: {e}");
                    return Err(e);
                }
                let harness = Self::infer_harness(session_id);
                if let Some(encoded) = encode_client_command(harness, cmd)
                    && let Some(existing) = self.live.get(session_id)
                {
                    let _ = existing.stdin_tx.send(QueuedLine::fire_and_forget(encoded));
                }
                Ok(())
            }
            ClientCommand::SetPermissionMode { session_id, mode } => {
                let harness = Self::infer_harness(session_id);
                if let Err(e) = crate::start_policy::check_permission_mode(harness, Some(mode)) {
                    crate::relay_log!(
                        "[astrolabe-relay] set_permission_mode refused. SessionId: {session_id}, Reason: {e}"
                    );
                    return Err(e);
                }
                if let Some(encoded) = encode_client_command(harness, cmd)
                    && let Some(existing) = self.live.get(session_id)
                {
                    let _ = existing.stdin_tx.send(QueuedLine::fire_and_forget(encoded));
                }
                Ok(())
            }
            ClientCommand::SetThinking { session_id, .. }
            | ClientCommand::SetEffort { session_id, .. }
            | ClientCommand::CancelQueued { session_id, .. } => {
                let harness = Self::infer_harness(session_id);
                if let Some(encoded) = encode_client_command(harness, cmd)
                    && let Some(existing) = self.live.get(session_id)
                {
                    let _ = existing.stdin_tx.send(QueuedLine::fire_and_forget(encoded));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claude_stream_event_message_start_starts_a_message() {
        let nested = |extra: Value| {
            let mut f = serde_json::json!({"type":"stream_event","event":{"type":"message_start","message":{"role":"assistant"}}});
            if let (Some(o), Some(e)) = (f.as_object_mut(), extra.as_object()) {
                o.extend(e.clone());
            }
            f
        };
        assert!(starts_assistant_message(&nested(serde_json::json!({}))));
        assert!(starts_assistant_message(&nested(
            serde_json::json!({"parent_tool_use_id": null})
        )));
        assert!(starts_assistant_message(&nested(
            serde_json::json!({"parent_tool_use_id": ""})
        )));
        assert!(!starts_assistant_message(&nested(
            serde_json::json!({"parent_tool_use_id": "toolu_1"})
        )));
        assert!(!starts_assistant_message(
            &serde_json::json!({"type":"stream_event","event":{"type":"content_block_delta"}})
        ));
    }

    #[test]
    fn keep_tail_keeps_the_last_bytes_on_a_char_boundary() {
        let mut t = String::new();
        keep_tail(&mut t, &"é".repeat(LAST_TEXT_KEEP));
        keep_tail(&mut t, "end");
        assert!(t.len() <= LAST_TEXT_KEEP && t.ends_with("end"));
        assert!(t.starts_with('é'));
    }

    #[test]
    fn frame_gate_lets_exactly_one_side_win() {
        let written = FrameGate::new();
        assert!(written.begin_write());
        assert!(
            !written.cancel(),
            "a frame being written cannot be cancelled"
        );
        assert!(!written.begin_write(), "a frame is written once");

        let cancelled = FrameGate::new();
        assert!(cancelled.cancel());
        assert!(
            !cancelled.begin_write(),
            "a cancelled frame is never written"
        );
        assert!(!cancelled.cancel());

        let shared = FrameGate::new();
        let writer_side = shared.clone();
        assert!(shared.cancel());
        assert!(!writer_side.begin_write(), "clones share one state");
    }

    #[test]
    fn encodes_pi_and_claude_prompt_and_abort_commands() {
        let prompt = ClientCommand::PromptSend {
            session_id: "pi-1".into(),
            text: "hello world".into(),
            behavior: None,
        };
        let pi_line = encode_client_command(HarnessKind::Pi, &prompt).unwrap();
        let pi_val: Value = serde_json::from_str(&pi_line).unwrap();
        assert_eq!(pi_val["type"], "prompt");
        assert_eq!(pi_val["message"], "hello world");

        let cc_line = encode_client_command(HarnessKind::ClaudeCode, &prompt).unwrap();
        let cc_val: Value = serde_json::from_str(&cc_line).unwrap();
        assert_eq!(cc_val["type"], "user");
        assert_eq!(cc_val["message"]["content"], "hello world");

        let abort = ClientCommand::TurnAbort {
            session_id: "pi-1".into(),
            cancel_queued: false,
        };
        assert!(
            encode_client_command(HarnessKind::Pi, &abort)
                .unwrap()
                .contains("abort")
        );
        assert!(
            encode_client_command(HarnessKind::ClaudeCode, &abort)
                .unwrap()
                .contains("interrupt")
        );

        let steer = ClientCommand::PromptSend {
            session_id: "pi-1".into(),
            text: "pivot".into(),
            behavior: Some("steer".into()),
        };
        let steer_val: Value =
            serde_json::from_str(&encode_client_command(HarnessKind::Pi, &steer).unwrap()).unwrap();
        assert_eq!(steer_val["type"], "steer");

        let follow = ClientCommand::PromptSend {
            session_id: "pi-1".into(),
            text: "next".into(),
            behavior: Some("followUp".into()),
        };
        let follow_val: Value =
            serde_json::from_str(&encode_client_command(HarnessKind::Pi, &follow).unwrap())
                .unwrap();
        assert_eq!(follow_val["type"], "follow_up");

        let perm = ClientCommand::SetPermissionMode {
            session_id: "cc-1".into(),
            mode: "plan".into(),
        };
        let perm_val: Value =
            serde_json::from_str(&encode_client_command(HarnessKind::ClaudeCode, &perm).unwrap())
                .unwrap();
        assert_eq!(perm_val["request"]["subtype"], "set_permission_mode");
        assert_eq!(perm_val["request"]["mode"], "plan");
        assert!(encode_client_command(HarnessKind::Pi, &perm).is_none());

        let effort = ClientCommand::SetEffort {
            session_id: "cc-1".into(),
            effort: "high".into(),
        };
        let effort: Value =
            serde_json::from_str(&encode_client_command(HarnessKind::ClaudeCode, &effort).unwrap())
                .unwrap();
        // Claude Code has no `set_effort` request: it answers "Unsupported control request subtype".
        assert_eq!(effort["request"]["subtype"], "apply_flag_settings");
        assert_eq!(effort["request"]["settings"]["effortLevel"], "high");
        assert_eq!(effort["request_id"], "astrolabe_set_effort:high");
    }

    #[test]
    fn cold_spawn_args_carry_an_effort_claude_knows() {
        let args = |effort: &str| {
            let plan = SpawnPlan { effort: Some(effort.into()), ..SpawnPlan::default() };
            cold_spawn_args(HarnessKind::ClaudeCode, &plan).unwrap()
        };
        assert!(args("max").windows(2).any(|w| w == ["--effort", "max"]));
        assert!(!args("--resume").contains(&"--effort".to_string()));
    }

    #[test]
    fn cold_spawn_args_passes_resume_for_valid_claude_uuid_only() {
        let valid = "11111111-2222-3333-4444-555555555555";
        let plan = SpawnPlan {
            harness_session_id: Some(valid.into()),
            ..SpawnPlan::default()
        };
        let args = cold_spawn_args(HarnessKind::ClaudeCode, &plan).unwrap();
        assert!(
            args.windows(2).any(|w| w == ["--resume", valid]),
            "{args:?}"
        );

        let bad_plan = SpawnPlan {
            harness_session_id: Some("--dangerously-skip-permissions".into()),
            ..SpawnPlan::default()
        };
        let bad_args = cold_spawn_args(HarnessKind::ClaudeCode, &bad_plan).unwrap();
        assert!(!bad_args.iter().any(|a| a == "--resume"), "{bad_args:?}");
    }

    #[test]
    fn reads_harness_identity_from_claude_init_and_pi_get_state() {
        let init = json!({"type":"system","subtype":"init","session_id":"uuid-1","model":"claude-opus","cwd":"/w"});
        let id = harness_identity(HarnessKind::ClaudeCode, &init).unwrap();
        assert_eq!(id.harness_session_id.as_deref(), Some("uuid-1"));
        assert_eq!(id.model.as_deref(), Some("claude-opus"));
        let other = json!({"type":"system","subtype":"post_turn_summary","session_id":"uuid-1"});
        assert_eq!(harness_identity(HarnessKind::ClaudeCode, &other), None);

        let state = json!({"type":"response","id":PI_STATE_REQ_ID,"command":"get_state","success":true,
            "data":{"sessionFile":"/s/pi.jsonl","sessionId":"abc","model":{"id":"sonnet","provider":"anthropic"}}});
        let id = harness_identity(HarnessKind::Pi, &state).unwrap();
        assert_eq!(id.session_file, Some(PathBuf::from("/s/pi.jsonl")));
        assert_eq!(id.model.as_deref(), Some("sonnet"));
        // Someone else's response, or a failed one, says nothing.
        let foreign = json!({"type":"response","id":"x","command":"get_state","success":true,"data":{"sessionFile":"/s"}});
        assert_eq!(harness_identity(HarnessKind::Pi, &foreign), None);
        let failed = json!({"type":"response","id":PI_STATE_REQ_ID,"success":false});
        assert_eq!(harness_identity(HarnessKind::Pi, &failed), None);
    }

    #[test]
    fn cold_spawn_args_carry_model_and_claude_permission_mode() {
        let plan = SpawnPlan {
            model: Some("opus".into()),
            permission_mode: Some("acceptEdits".into()),
            ..SpawnPlan::default()
        };
        let cc = cold_spawn_args(HarnessKind::ClaudeCode, &plan).unwrap();
        assert!(cc.windows(2).any(|w| w == ["--model", "opus"]), "{cc:?}");
        assert!(
            cc.windows(2)
                .any(|w| w == ["--permission-mode", "acceptEdits"]),
            "{cc:?}"
        );
        let pi_plan = SpawnPlan {
            permission_mode: None,
            ..plan
        };
        let pi = cold_spawn_args(HarnessKind::Pi, &pi_plan).unwrap();
        assert!(pi.windows(2).any(|w| w == ["--model", "opus"]), "{pi:?}");
        assert!(!pi.iter().any(|a| a == "--permission-mode"), "{pi:?}");
        assert_eq!(
            cold_spawn_args(HarnessKind::Pi, &SpawnPlan::default()).unwrap(),
            ["--mode", "rpc"]
        );
    }

    /// A respawn from a registry row gets the same refusals as a new start.
    #[test]
    fn cold_spawn_args_refuse_a_skipping_mode_or_a_flag_shaped_model() {
        let bad = [
            (HarnessKind::ClaudeCode, None, Some("bypassPermissions")),
            (HarnessKind::ClaudeCode, None, Some("dontAsk")),
            (
                HarnessKind::ClaudeCode,
                Some("--dangerously-skip-permissions"),
                None,
            ),
            (HarnessKind::Pi, Some("-x"), None),
            (HarnessKind::Pi, None, Some("plan")),
        ];
        for (harness, model, mode) in bad {
            let plan = SpawnPlan {
                model: model.map(Into::into),
                permission_mode: mode.map(Into::into),
                ..SpawnPlan::default()
            };
            assert!(
                cold_spawn_args(harness, &plan).is_err(),
                "{harness:?} {model:?} {mode:?} built an argv"
            );
        }
    }

    /// For every accepted start, the argv has no permission-skipping flag, and each
    /// caller-supplied value is its own argument directly after its flag.
    #[test]
    fn no_accepted_start_argv_skips_permissions() {
        use crate::start_policy::{
            CLAUDE_DEFAULT_MODE, CLAUDE_PERMISSION_MODES, CLAUDE_START_SETTINGS,
            PERMISSION_SKIPPING_FLAGS,
        };
        let models = [
            None,
            Some("opus"),
            Some("claude-opus-5-5[1m]"),
            Some("a/b:c_d.e"),
        ];
        let mut checked = 0;
        for harness in [HarnessKind::ClaudeCode, HarnessKind::Pi] {
            let modes: Vec<Option<&str>> = match harness {
                HarnessKind::ClaudeCode => std::iter::once(None)
                    .chain(CLAUDE_PERMISSION_MODES.iter().copied().map(Some))
                    .collect(),
                HarnessKind::Pi => vec![None],
                HarnessKind::Codex | HarnessKind::Acp => vec![None],
            };
            for model in models {
                for mode in &modes {
                    let plan = SpawnPlan {
                        model: model.map(Into::into),
                        permission_mode: mode.map(Into::into),
                        ..SpawnPlan::default()
                    };
                    let argv = cold_spawn_args(harness, &plan).unwrap();
                    for flag in PERMISSION_SKIPPING_FLAGS {
                        assert!(!argv.iter().any(|a| a.contains(flag)), "{flag} in {argv:?}");
                    }
                    if let Some(m) = model {
                        assert!(argv.windows(2).any(|w| w == ["--model", m]), "{argv:?}");
                    }
                    if harness == HarnessKind::ClaudeCode {
                        // A mode is always passed (never inherited), and bypass is disabled.
                        let want = mode.unwrap_or(CLAUDE_DEFAULT_MODE);
                        let modes: Vec<_> =
                            argv.iter().filter(|a| *a == "--permission-mode").collect();
                        assert_eq!(modes.len(), 1, "{argv:?}");
                        assert!(
                            argv.windows(2).any(|w| w == ["--permission-mode", want]),
                            "{argv:?}"
                        );
                        assert!(
                            argv.windows(2)
                                .any(|w| w == ["--settings", CLAUDE_START_SETTINGS]),
                            "{argv:?}"
                        );
                    } else {
                        assert!(
                            !argv
                                .iter()
                                .any(|a| a == "--permission-mode" || a == "--settings")
                        );
                    }
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, models.len() * (CLAUDE_PERMISSION_MODES.len() + 2));
    }

    #[test]
    fn the_start_settings_disable_bypass() {
        let v: serde_json::Value =
            serde_json::from_str(crate::start_policy::CLAUDE_START_SETTINGS).unwrap();
        assert_eq!(v["permissions"]["disableBypassPermissionsMode"], "disable");
    }

    #[test]
    fn claude_config_dir_comes_only_from_relay_config() {
        let bins = HarnessBins::default();
        assert_eq!(
            harness_env(HarnessKind::ClaudeCode, &bins),
            [("CLAUDE_CONFIG_DIR", None)],
            "no relay config: the inherited value is removed"
        );
        let bins = HarnessBins {
            claude_config_dir: Some("/cfg".into()),
            ..HarnessBins::default()
        };
        assert_eq!(
            harness_env(HarnessKind::ClaudeCode, &bins),
            [("CLAUDE_CONFIG_DIR", Some(PathBuf::from("/cfg")))]
        );
        assert!(harness_env(HarnessKind::Pi, &bins).is_empty());
    }
}

#[cfg(test)]
mod from_state_dir_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_relay_binarys_harness_bins_carry_the_state_dir_config_dir() {
        // SAFETY: geteuid has no preconditions and cannot fail.
        let euid = unsafe { libc::geteuid() };
        let dir =
            crate::start_policy::test_base().join(format!("astro-bins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let (bins, problem) = HarnessBins::from_state_dir(&dir, euid);
        assert_eq!(
            (bins.claude_config_dir, problem),
            (None, None),
            "no file: none"
        );

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let cfg = dir.join("claude-cfg");
        std::fs::create_dir(&cfg).unwrap();
        std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o700)).unwrap();
        let file = dir.join("claude-config-dir.json");
        std::fs::write(&file, serde_json::to_string(&cfg).unwrap()).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let (bins, problem) = HarnessBins::from_state_dir(&dir, euid);
        assert_eq!(problem, None);
        assert_eq!(bins.claude_config_dir, Some(cfg.canonicalize().unwrap()));
        assert_eq!(bins.claude, PathBuf::from("claude"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn turn_abort_does_not_cold_spawn_when_no_child_is_live() {
        let (notice_tx, _notice_rx) = mpsc::unbounded_channel();
        let mut rt = SessionRuntime::new(
            HarnessBins {
                claude: PathBuf::from("/nonexistent/claude-must-not-spawn"),
                pi: PathBuf::from("/nonexistent/pi-must-not-spawn"),
                claude_config_dir: None,
            },
            notice_tx,
        );
        let events_tx = EventBus::new(16);
        let res = rt.handle_command(
            &ClientCommand::TurnAbort {
                session_id: "cc-idle".into(),
                cancel_queued: false,
            },
            std::env::temp_dir(),
            events_tx,
            None,
            Arc::new(AtomicU64::new(0)),
            Arc::new(Mutex::new(HashSet::new())),
            SpawnPlan::default(),
            None,
        );
        assert!(res.is_ok());
        assert!(!rt.is_live("cc-idle"));
        assert!(rt.spawned_sessions().is_empty());
    }

    #[tokio::test]
    async fn adopt_holder_feeds_streamed_lines_into_line_processor() {
        let dir = PathBuf::from(format!("/tmp/ah-rt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (ready_tx, ready_rx) = oneshot::channel();
        let line_text = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "acp-s1",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "from-holder" }
                }
            }
        })
        .to_string();
        let line_perm = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 42,
            "method": "session/request_permission",
            "params": {
                "sessionId": "acp-s1",
                "toolCall": { "title": "Bash", "rawInput": { "command": "echo hi" } },
                "options": [
                    { "optionId": "allow-1", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "deny-1", "name": "Reject", "kind": "reject_once" }
                ]
            }
        })
        .to_string();
        let script = format!(
            "import sys\nprint({line_text:?}, flush=True)\nprint({line_perm:?}, flush=True)\nsys.stdin.read()\n"
        );
        let spec = crate::holder::HolderLaunchSpec {
            program: "python3".into(),
            args: vec!["-u".into(), "-c".into(), script],
            cwd: dir.clone(),
            env_changes: Vec::new(),
        };
        let d = dir.clone();
        let holder_task = tokio::spawn(async move {
            let _ = crate::holder::run_holder("acp-adp", &d, spec, Some(ready_tx)).await;
        });
        let sock = tokio::time::timeout(std::time::Duration::from_secs(5), ready_rx)
            .await
            .unwrap()
            .unwrap();

        let (notice_tx, mut notice_rx) = mpsc::unbounded_channel();
        let mut rt = SessionRuntime::new(HarnessBins::default(), notice_tx);
        let events_tx = EventBus::new(16);
        let mut ev_rx = events_tx.subscribe("acp-adp");
        let _writer = rt
            .adopt_holder(
                "acp-adp",
                dir.clone(),
                Some(99999),
                sock.clone(),
                Some("acp-s1".into()),
                events_tx,
                None,
                Arc::new(AtomicU64::new(0)),
                Arc::new(Mutex::new(HashSet::new())),
            )
            .unwrap();

        let ev = tokio::time::timeout(std::time::Duration::from_secs(5), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            &ev.event,
            RelayEvent::TurnDelta { kind, delta, .. } if kind == "text" && delta == "from-holder"
        ));
        let notice = tokio::time::timeout(std::time::Duration::from_secs(5), notice_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            notice,
            RuntimeNotice::Approval { ref binding, .. }
                if binding.session_id == "acp-adp" && binding.harness == HarnessKind::Acp
        ));

        rt.kill_session("acp-adp");
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), holder_task).await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_pending_prompts_flush_fifo_and_preserve_steer_and_clear_on_handshake_error() {
        let (notice_tx, _notice_rx) = mpsc::unbounded_channel();
        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<QueuedLine>();
        let events_tx = EventBus::new(16);
        let rpc = Arc::new(Mutex::new(RpcSessionState::default()));

        {
            let mut r = rpc.lock().unwrap();
            assert!(
                encode_rpc_command(
                    HarnessKind::Codex,
                    &ClientCommand::PromptSend {
                        session_id: "cx-fifo".into(),
                        text: "first".into(),
                        behavior: None,
                    },
                    &mut r,
                )
                .is_none()
            );
            assert!(
                encode_rpc_command(
                    HarnessKind::Codex,
                    &ClientCommand::PromptSend {
                        session_id: "cx-fifo".into(),
                        text: "second".into(),
                        behavior: Some("steer".into()),
                    },
                    &mut r,
                )
                .is_none()
            );
            assert_eq!(r.pending_prompts.len(), 2);
        }

        let mut proc = LineProcessor {
            harness: HarnessKind::Codex,
            sid: "cx-fifo".into(),
            cwd_str: "/w".into(),
            generation: 1,
            events_tx,
            event_log: None,
            fallback_seq: Arc::new(AtomicU64::new(0)),
            notice_tx,
            rpc: Arc::clone(&rpc),
            stdin_tx,
            turn_seq: 1,
            last_text: String::new(),
            fresh_message: false,
            acp_after_turn_end: false,
            last_reported_remote_id: None,
            held_turn_diffs: Vec::new(),
            claude_tasks: None,
        };

        // Invalid thread id must be ignored.
        proc.handle_line(&json!({ "id": 2, "result": { "thread": { "id": "../bad" } } }).to_string());
        assert!(rpc.lock().unwrap().remote_session_id.is_none());
        assert_eq!(rpc.lock().unwrap().pending_prompts.len(), 2);

        // Valid thread id + active turn id flushes FIFO, preserving steer on the second prompt.
        rpc.lock().unwrap().active_turn_id = Some("turn-1".into());
        proc.handle_line(&json!({ "id": 2, "result": { "thread": { "id": "thr-1" } } }).to_string());
        let first: Value = serde_json::from_str(&stdin_rx.try_recv().unwrap().line).unwrap();
        let second: Value = serde_json::from_str(&stdin_rx.try_recv().unwrap().line).unwrap();
        assert!(stdin_rx.try_recv().is_err());
        assert_eq!(first["method"], "turn/start");
        assert_eq!(first["params"]["input"][0]["text"], "first");
        assert_eq!(second["method"], "turn/steer");
        assert_eq!(second["params"]["expectedTurnId"], "turn-1");
        assert_eq!(second["params"]["input"][0]["text"], "second");
        let steer_id = second["id"].as_u64().unwrap();
        assert!(rpc.lock().unwrap().non_turn_request_ids.contains(&steer_id));

        // Handshake error clears queued prompts.
        {
            let mut r = rpc.lock().unwrap();
            r.remote_session_id = None;
            r.pending_prompts.push_back(("dropped".into(), None));
        }
        proc.handle_line(
            &json!({ "id": 2, "error": { "code": -32000, "message": "init failed" } }).to_string(),
        );
        assert!(rpc.lock().unwrap().pending_prompts.is_empty());
    }

    #[test]
    fn failed_codex_turn_steer_and_interrupt_do_not_emit_turn_end_or_idle() {
        let (notice_tx, mut notice_rx) = mpsc::unbounded_channel();
        let (stdin_tx, _stdin_rx) = mpsc::unbounded_channel::<QueuedLine>();
        let events_tx = EventBus::new(16);
        let mut ev_rx = events_tx.subscribe("cx-err");
        let rpc = Arc::new(Mutex::new(RpcSessionState {
            remote_session_id: Some("thr-1".into()),
            active_turn_id: Some("turn-1".into()),
            ..RpcSessionState::default()
        }));

        let steer_id = {
            let mut r = rpc.lock().unwrap();
            let line = encode_rpc_command(
                HarnessKind::Codex,
                &ClientCommand::PromptSend {
                    session_id: "cx-err".into(),
                    text: "pivot".into(),
                    behavior: Some("steer".into()),
                },
                &mut r,
            )
            .unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            v["id"].as_u64().unwrap()
        };
        let interrupt_id = {
            let mut r = rpc.lock().unwrap();
            let line = encode_rpc_command(
                HarnessKind::Codex,
                &ClientCommand::TurnAbort {
                    session_id: "cx-err".into(),
                    cancel_queued: false,
                },
                &mut r,
            )
            .unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            v["id"].as_u64().unwrap()
        };

        let mut proc = LineProcessor {
            harness: HarnessKind::Codex,
            sid: "cx-err".into(),
            cwd_str: "/w".into(),
            generation: 1,
            events_tx,
            event_log: None,
            fallback_seq: Arc::new(AtomicU64::new(0)),
            notice_tx,
            rpc: Arc::clone(&rpc),
            stdin_tx,
            turn_seq: 1,
            last_text: String::new(),
            fresh_message: false,
            acp_after_turn_end: false,
            last_reported_remote_id: None,
            held_turn_diffs: Vec::new(),
            claude_tasks: None,
        };

        // Failed steer error must keep error delta, suppress TurnEnd & Idle, and remove id.
        proc.handle_line(
            &json!({ "id": steer_id, "error": { "code": -32000, "message": "cannot steer" } })
                .to_string(),
        );
        assert!(!rpc.lock().unwrap().non_turn_request_ids.contains(&steer_id));
        let ev = ev_rx.try_recv().unwrap();
        assert!(matches!(&ev.event, RelayEvent::TurnDelta { kind, delta, .. } if kind == "error" && delta.contains("cannot steer")));
        assert!(ev_rx.try_recv().is_err());
        assert!(notice_rx.try_recv().is_err());

        // Failed interrupt behaves identically.
        proc.handle_line(
            &json!({ "id": interrupt_id, "error": { "code": -32000, "message": "cannot interrupt" } })
                .to_string(),
        );
        assert!(
            !rpc.lock()
                .unwrap()
                .non_turn_request_ids
                .contains(&interrupt_id)
        );
        let ev = ev_rx.try_recv().unwrap();
        assert!(matches!(&ev.event, RelayEvent::TurnDelta { kind, delta, .. } if kind == "error" && delta.contains("cannot interrupt")));
        assert!(ev_rx.try_recv().is_err());
        assert!(notice_rx.try_recv().is_err());

        // Unknown / turn/start error still emits TurnEnd { is_error: true } + Idle.
        proc.handle_line(
            &json!({ "id": 999, "error": { "code": -32000, "message": "turn failed" } })
                .to_string(),
        );
        assert!(matches!(&ev_rx.try_recv().unwrap().event, RelayEvent::TurnDelta { kind, .. } if kind == "error"));
        assert!(matches!(ev_rx.try_recv().unwrap().event, RelayEvent::TurnEnd { is_error: true, .. }));
        assert!(matches!(ev_rx.try_recv().unwrap().event, RelayEvent::SessionState { status: SessionStatus::Idle, .. }));
    }

    fn rpc_processor(
        harness: HarnessKind,
        sid: &str,
        events_tx: EventBus,
    ) -> (
        LineProcessor,
        mpsc::UnboundedReceiver<QueuedLine>,
        mpsc::UnboundedReceiver<RuntimeNotice>,
    ) {
        let (notice_tx, notice_rx) = mpsc::unbounded_channel();
        let (stdin_tx, stdin_rx) = mpsc::unbounded_channel::<QueuedLine>();
        let proc = LineProcessor {
            harness,
            sid: sid.into(),
            cwd_str: "/w".into(),
            generation: 1,
            events_tx,
            event_log: None,
            fallback_seq: Arc::new(AtomicU64::new(0)),
            notice_tx,
            rpc: Arc::new(Mutex::new(RpcSessionState::default())),
            stdin_tx,
            turn_seq: 1,
            last_text: String::new(),
            fresh_message: false,
            acp_after_turn_end: false,
            last_reported_remote_id: None,
            held_turn_diffs: Vec::new(),
            claude_tasks: None,
        };
        (proc, stdin_rx, notice_rx)
    }

    #[test]
    fn unhandled_rpc_requests_are_answered_and_approvals_still_queue() {
        for (harness, sid, unhandled, approval) in [
            (
                HarnessKind::Codex,
                "cx-req",
                "item/tool/requestUserInput",
                "item/commandExecution/requestApproval",
            ),
            (
                HarnessKind::Acp,
                "acp-req",
                "fs/read_text_file",
                "session/request_permission",
            ),
        ] {
            let (mut proc, mut stdin_rx, mut notice_rx) =
                rpc_processor(harness, sid, EventBus::new(16));
            proc.handle_line(&json!({ "id": 7, "method": unhandled, "params": {} }).to_string());
            let sent: Value = serde_json::from_str(&stdin_rx.try_recv().unwrap().line).unwrap();
            assert_eq!(sent["id"], 7, "{sent}");
            assert_eq!(sent["error"]["code"], -32601, "{sent}");
            assert!(notice_rx.try_recv().is_err(), "{unhandled} must not queue");

            // The operator answers this one, so the relay writes nothing yet.
            proc.handle_line(&json!({ "id": 8, "method": approval, "params": {} }).to_string());
            assert!(stdin_rx.try_recv().is_err());
            assert!(matches!(
                notice_rx.try_recv(),
                Ok(RuntimeNotice::Approval { .. })
            ));
        }
    }

    #[test]
    fn a_form_nobody_can_fill_in_is_answered_and_noted() {
        let dialog = |method: &str| json!({ "type": "extension_ui_request", "id": "d-1", "method": method, "title": "Branch\u{202e} name?" });
        let cancelled = json!({ "type": "extension_ui_response", "id": "d-1", "cancelled": true });
        let elicitation = json!({
            "type": "control_request",
            "request_id": "e-1",
            "request": { "subtype": "elicitation", "mcp_server_name": "tracker", "message": "Which project?", "requested_schema": { "type": "object" } }
        });
        let sign_in = json!({
            "type": "control_request",
            "request_id": "e-1",
            "request": { "subtype": "elicitation", "mcp_server_name": "tracker", "message": "Sign in first", "mode": "url", "url": "https://example.com/in" }
        });
        let declined = json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": "e-1", "response": { "action": "decline" } }
        });
        for (harness, sid, frame, reply, said, asked) in [
            (HarnessKind::Pi, "pi-in", dialog("input"), &cancelled, "An extension asked you to type", "Branch name?"),
            (HarnessKind::Pi, "pi-ed", dialog("editor"), &cancelled, "An extension asked you to type", "Branch name?"),
            (HarnessKind::ClaudeCode, "cc-el", elicitation, &declined, "The connector tracker asked you to fill in a form.", "Which project?"),
            (HarnessKind::ClaudeCode, "cc-url", sign_in, &declined, "The connector tracker asked you to open a web page.", "Sign in first"),
        ] {
            let events_tx = EventBus::new(16);
            let mut ev_rx = events_tx.subscribe(sid);
            let (mut proc, mut stdin_rx, mut notice_rx) = rpc_processor(harness, sid, events_tx);
            proc.handle_line(&frame.to_string());
            let sent: Value = serde_json::from_str(&stdin_rx.try_recv().unwrap().line).unwrap();
            assert_eq!(&sent, reply);
            assert!(stdin_rx.try_recv().is_err(), "answered once");
            assert!(notice_rx.try_recv().is_err(), "nothing queues");
            assert!(matches!(
                &ev_rx.try_recv().unwrap().event,
                RelayEvent::SystemNotice { subtype, message, detail: Some(d), .. }
                    if subtype == "form_declined" && message.starts_with(said) && d == asked
            ));
            assert!(ev_rx.try_recv().is_err(), "no form event nobody can answer");
        }
    }

    #[test]
    fn codex_turn_diffs_become_one_notice_before_the_turn_ends() {
        let events_tx = EventBus::new(16);
        let mut ev_rx = events_tx.subscribe("cx-diff");
        let (mut proc, _stdin_rx, _notice_rx) =
            rpc_processor(HarnessKind::Codex, "cx-diff", events_tx);
        let diff = |turn: &str, d: &str| {
            json!({ "method": "turn/diff/updated", "params": { "turnId": turn, "diff": d } })
                .to_string()
        };
        let completed = |turn: &str| {
            json!({
                "method": "turn/completed",
                "params": { "turn": { "id": turn, "status": "completed" } }
            })
            .to_string()
        };
        let mut drain = || {
            let mut seen = Vec::new();
            while let Ok(ev) = ev_rx.try_recv() {
                match &ev.event {
                    RelayEvent::SystemNotice {
                        subtype,
                        detail: Some(d),
                        ..
                    } if subtype == "turn_diff" => seen.push(d.clone()),
                    RelayEvent::TurnEnd { .. } => seen.push("end".into()),
                    _ => {}
                }
            }
            seen
        };

        for d in ["+one", "+one\n+two", "+one\n+two\n+three"] {
            proc.handle_line(&diff("parent", d));
        }
        assert!(drain().is_empty(), "no notice while the turn runs");
        // A subagent's turn on the same stream posts its own diff and leaves the parent's held.
        proc.handle_line(&diff("child", "+child"));
        proc.handle_line(&completed("child"));
        assert_eq!(drain(), ["+child", "end"]);
        proc.handle_line(&completed("parent"));
        assert_eq!(drain(), ["+one\n+two\n+three", "end"]);

        // A turn that undid its changes reports no diff.
        proc.handle_line(&diff("undone", "+gone"));
        proc.handle_line(&diff("undone", ""));
        proc.handle_line(&completed("undone"));
        assert_eq!(drain(), ["end"]);
    }

    #[tokio::test]
    async fn a_held_turn_diff_is_emitted_when_the_child_exits_mid_turn() {
        let dir = PathBuf::from(format!("/tmp/ah-df-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let line = json!({ "method": "turn/diff/updated", "params": { "diff": "+kept" } });
        let spec = crate::holder::HolderLaunchSpec {
            program: "python3".into(),
            args: vec![
                "-c".into(),
                // Exits only on the line sent after adoption, so the socket is still there.
                format!("print({:?}, flush=True)\ninput()", line.to_string()),
            ],
            cwd: dir.clone(),
            env_changes: Vec::new(),
        };
        let (ready_tx, ready_rx) = oneshot::channel();
        let d = dir.clone();
        let holder_task = tokio::spawn(async move {
            let _ = crate::holder::run_holder("cx-adp", &d, spec, Some(ready_tx)).await;
        });
        let wait = std::time::Duration::from_secs(5);
        let sock = tokio::time::timeout(wait, ready_rx).await.unwrap().unwrap();
        let (notice_tx, _notice_rx) = mpsc::unbounded_channel();
        let mut rt = SessionRuntime::new(HarnessBins::default(), notice_tx);
        let events_tx = EventBus::new(16);
        let mut ev_rx = events_tx.subscribe("cx-adp");
        let writer = rt
            .adopt_holder(
                "cx-adp",
                dir.clone(),
                None,
                sock,
                Some("thr-1".into()),
                events_tx,
                None,
                Arc::new(AtomicU64::new(0)),
                Arc::new(Mutex::new(HashSet::new())),
            )
            .unwrap();
        assert!(writer.send(QueuedLine::fire_and_forget("go".into())).is_ok());
        let ev = tokio::time::timeout(wait, ev_rx.recv()).await.unwrap().unwrap();
        assert!(matches!(
            &ev.event,
            RelayEvent::SystemNotice { subtype, detail: Some(d), .. }
                if subtype == "turn_diff" && d == "+kept"
        ));
        rt.kill_session("cx-adp");
        let _ = tokio::time::timeout(wait, holder_task).await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn acp_stream_message_id_and_turn_seq_bump_after_turn_end() {
        let (notice_tx, _notice_rx) = mpsc::unbounded_channel();
        let (stdin_tx, _stdin_rx) = mpsc::unbounded_channel::<QueuedLine>();
        let events_tx = EventBus::new(16);
        let mut ev_rx = events_tx.subscribe("acp-seq");
        let mut proc = LineProcessor {
            harness: HarnessKind::Acp,
            sid: "acp-seq".into(),
            cwd_str: "/w".into(),
            generation: 1,
            events_tx,
            event_log: None,
            fallback_seq: Arc::new(AtomicU64::new(0)),
            notice_tx,
            rpc: Arc::new(Mutex::new(RpcSessionState::default())),
            stdin_tx,
            turn_seq: 1,
            last_text: String::new(),
            fresh_message: false,
            acp_after_turn_end: false,
            last_reported_remote_id: None,
            held_turn_diffs: Vec::new(),
            claude_tasks: None,
        };

        let chunk = |text: &str| {
            json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": text }
                    }
                }
            })
            .to_string()
        };
        proc.handle_line(&chunk("first"));
        assert!(matches!(
            &ev_rx.try_recv().unwrap().event,
            RelayEvent::TurnDelta { message_id, delta, .. } if message_id == "acp-stream-1" && delta == "first"
        ));
        proc.handle_line(
            &json!({ "jsonrpc": "2.0", "id": 10, "result": { "stopReason": "end_turn" } })
                .to_string(),
        );
        assert!(matches!(ev_rx.try_recv().unwrap().event, RelayEvent::TurnEnd { .. }));
        assert!(matches!(ev_rx.try_recv().unwrap().event, RelayEvent::SessionState { status: SessionStatus::Idle, .. }));

        proc.handle_line(&chunk("second"));
        assert!(matches!(
            &ev_rx.try_recv().unwrap().event,
            RelayEvent::TurnDelta { message_id, delta, .. } if message_id == "acp-stream-2" && delta == "second"
        ));
        assert_eq!(proc.last_text, "second");
    }

    #[test]
    fn cold_resume_waits_for_id2_response_and_late_turn_start_does_not_revive_completed_turn() {
        let (notice_tx, _notice_rx) = mpsc::unbounded_channel();
        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<QueuedLine>();
        let events_tx = EventBus::new(16);
        let rpc = Arc::new(Mutex::new(RpcSessionState {
            pending_resume_id: Some("acp-res-1".into()),
            ..RpcSessionState::default()
        }));
        {
            let mut g = rpc.lock().unwrap();
            assert!(
                encode_rpc_command(
                    HarnessKind::Acp,
                    &ClientCommand::PromptSend {
                        session_id: "acp-r".into(),
                        text: "queued-before-resume".into(),
                        behavior: None,
                    },
                    &mut g,
                )
                .is_none()
            );
            assert_eq!(g.pending_prompts.len(), 1);
            assert!(g.remote_session_id.is_none());
        }
        let mut acp_proc = LineProcessor {
            harness: HarnessKind::Acp,
            sid: "acp-r".into(),
            cwd_str: "/w".into(),
            generation: 1,
            events_tx: events_tx.clone(),
            event_log: None,
            fallback_seq: Arc::new(AtomicU64::new(0)),
            notice_tx: notice_tx.clone(),
            rpc: Arc::clone(&rpc),
            stdin_tx: stdin_tx.clone(),
            turn_seq: 1,
            last_text: String::new(),
            fresh_message: false,
            acp_after_turn_end: false,
            last_reported_remote_id: None,
            held_turn_diffs: Vec::new(),
            claude_tasks: None,
        };
        acp_proc.handle_line(&json!({ "jsonrpc": "2.0", "id": 2, "result": {} }).to_string());
        assert_eq!(
            rpc.lock().unwrap().remote_session_id.as_deref(),
            Some("acp-res-1")
        );
        let sent = stdin_rx.try_recv().unwrap();
        assert!(sent.line.contains("\"session/prompt\""));
        assert!(sent.line.contains("\"queued-before-resume\""));

        // An id=2 error on cold resume clears pending_prompts and keeps remote_session_id None.
        let err_rpc = Arc::new(Mutex::new(RpcSessionState {
            pending_resume_id: Some("acp-res-2".into()),
            ..RpcSessionState::default()
        }));
        err_rpc
            .lock()
            .unwrap()
            .pending_prompts
            .push_back(("drop-me".into(), None));
        let mut err_proc = LineProcessor {
            harness: HarnessKind::Acp,
            sid: "acp-r2".into(),
            cwd_str: "/w".into(),
            generation: 1,
            events_tx: events_tx.clone(),
            event_log: None,
            fallback_seq: Arc::new(AtomicU64::new(0)),
            notice_tx: notice_tx.clone(),
            rpc: Arc::clone(&err_rpc),
            stdin_tx: stdin_tx.clone(),
            turn_seq: 1,
            last_text: String::new(),
            fresh_message: false,
            acp_after_turn_end: false,
            last_reported_remote_id: None,
            held_turn_diffs: Vec::new(),
            claude_tasks: None,
        };
        err_proc.handle_line(
            &json!({ "jsonrpc": "2.0", "id": 2, "error": { "code": -32000, "message": "not found" } })
                .to_string(),
        );
        assert!(err_rpc.lock().unwrap().pending_prompts.is_empty());
        assert!(err_rpc.lock().unwrap().remote_session_id.is_none());

        // Late Codex turn/start response arriving after turn/completed must not revive active_turn_id.
        let cx_rpc = Arc::new(Mutex::new(RpcSessionState {
            remote_session_id: Some("thr-1".into()),
            ..RpcSessionState::default()
        }));
        let mut cx_proc = LineProcessor {
            harness: HarnessKind::Codex,
            sid: "cx-r".into(),
            cwd_str: "/w".into(),
            generation: 1,
            events_tx,
            event_log: None,
            fallback_seq: Arc::new(AtomicU64::new(0)),
            notice_tx,
            rpc: Arc::clone(&cx_rpc),
            stdin_tx,
            turn_seq: 1,
            last_text: String::new(),
            fresh_message: false,
            acp_after_turn_end: false,
            last_reported_remote_id: None,
            held_turn_diffs: Vec::new(),
            claude_tasks: None,
        };
        cx_proc.handle_line(
            &json!({
                "jsonrpc": "2.0",
                "method": "turn/completed",
                "params": { "turn": { "id": "turn-done-1", "status": "completed" } }
            })
            .to_string(),
        );
        cx_proc.handle_line(
            &json!({
                "jsonrpc": "2.0",
                "id": 10,
                "result": { "turn": { "id": "turn-done-1" } }
            })
            .to_string(),
        );
        assert!(cx_rpc.lock().unwrap().active_turn_id.is_none());
    }

    #[test]
    fn study_preamble_injects_once_on_fresh_turn1_and_skips_turn2_and_resume() {
        // Fresh session with queued turn 1 + immediate turn 2.
        let (notice_tx, _notice_rx) = mpsc::unbounded_channel();
        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<QueuedLine>();
        let events_tx = EventBus::new(16);
        let preamble = "<study-context>\n## Voice Core\nBe warm and concise.\n</study-context>";
        let rpc = Arc::new(Mutex::new(RpcSessionState {
            pending_study_preamble: Some(preamble.into()),
            ..RpcSessionState::default()
        }));
        {
            let mut g = rpc.lock().unwrap();
            assert!(
                encode_rpc_command(
                    HarnessKind::Acp,
                    &ClientCommand::PromptSend {
                        session_id: "acp-s1".into(),
                        text: "first user prompt".into(),
                        behavior: None,
                    },
                    &mut g,
                )
                .is_none()
            );
        }
        let mut proc = LineProcessor {
            harness: HarnessKind::Acp,
            sid: "acp-s1".into(),
            cwd_str: "/w".into(),
            generation: 1,
            events_tx,
            event_log: None,
            fallback_seq: Arc::new(AtomicU64::new(0)),
            notice_tx,
            rpc: Arc::clone(&rpc),
            stdin_tx,
            turn_seq: 1,
            last_text: String::new(),
            fresh_message: false,
            acp_after_turn_end: false,
            last_reported_remote_id: None,
            held_turn_diffs: Vec::new(),
            claude_tasks: None,
        };
        proc.handle_line(
            &json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "acp-live-1" } })
                .to_string(),
        );
        let turn1: Value = serde_json::from_str(&stdin_rx.try_recv().unwrap().line).unwrap();
        let t1_text = turn1["params"]["prompt"][0]["text"].as_str().unwrap();
        assert_eq!(t1_text, format!("{preamble}\n\nfirst user prompt"));

        let turn2_raw = {
            let mut g = rpc.lock().unwrap();
            assert!(g.pending_study_preamble.is_none());
            encode_rpc_command(
                HarnessKind::Acp,
                &ClientCommand::PromptSend {
                    session_id: "acp-s1".into(),
                    text: "second user prompt".into(),
                    behavior: None,
                },
                &mut g,
            )
            .unwrap()
        };
        let turn2: Value = serde_json::from_str(&turn2_raw).unwrap();
        let t2_text = turn2["params"]["prompt"][0]["text"].as_str().unwrap();
        assert_eq!(t2_text, "second user prompt");

        // Resumed session has no preamble attached, so turn 1 stays raw.
        let mut resume_rpc = RpcSessionState {
            remote_session_id: Some("acp-res-9".into()),
            pending_resume_id: None,
            pending_study_preamble: None,
            ..RpcSessionState::default()
        };
        let resumed_raw = encode_rpc_command(
            HarnessKind::Acp,
            &ClientCommand::PromptSend {
                session_id: "acp-s2".into(),
                text: "resumed prompt".into(),
                behavior: None,
            },
            &mut resume_rpc,
        )
        .unwrap();
        let resumed: Value = serde_json::from_str(&resumed_raw).unwrap();
        assert_eq!(
            resumed["params"]["prompt"][0]["text"].as_str().unwrap(),
            "resumed prompt"
        );
    }

    #[tokio::test]
    async fn study_acp_end_to_end_injects_mcp_and_single_shot_preamble_without_polluting_topic() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, Instant};

        let dir = crate::start_policy::test_base().join(format!(
            "study-e2e-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        let voice_path = dir.join("voice.md");
        std::fs::write(&voice_path, "Be warm and direct.").unwrap();
        std::fs::set_permissions(&voice_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        let policy_json = json!({
            "builtin_connectors": [],
            "mcp_servers": [
                {
                    "name": "desk",
                    "command": "study-desk",
                    "args": ["--stdio"],
                    "env": { "STUDY_ROLE": "desk" }
                },
                {
                    "name": "ops",
                    "transport": "http",
                    "url": "http://127.0.0.1:8123/mcp",
                    "headers": { "X-Study-Role": "ops" },
                    "tier": "privileged",
                    "allowed_spaces": ["ops-room"]
                }
            ],
            "prompt": {
                "voice_core_file": voice_path,
                "default_charter": "Default charter.",
                "rooms": { "ops-room": "Ops charter." },
                "memory_index": "- queue: active",
                "model_shims": {
                    "model-": "Keep it short.",
                    "model-pro": "Be crisp on ops."
                }
            }
        });
        let policy_path = dir.join(crate::study_acp::POLICY_FILE_NAME);
        std::fs::write(&policy_path, policy_json.to_string()).unwrap();
        std::fs::set_permissions(&policy_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        let capture_path = dir.join("capture.jsonl");
        let script = r#"
import json, sys
cap_path = sys.argv[1]
tag = sys.argv[2]
def record(obj):
    with open(cap_path, "a", encoding="utf-8") as f:
        f.write(json.dumps({"tag": tag, "msg": obj}) + "\n")
for line in sys.stdin:
    msg = json.loads(line)
    record(msg)
    mid = msg.get("id")
    m = msg.get("method")
    if m == "initialize":
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"protocolVersion":1,"agentCapabilities":{}}}), flush=True)
    elif m == "session/new":
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"sessionId":"remote-" + tag}}), flush=True)
    elif m == "session/load":
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"sessionId":msg["params"]["sessionId"]}}), flush=True)
    elif m == "session/prompt":
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"stopReason":"end_turn"}}), flush=True)
"#;

        let wait_for = |tag: &'static str, method: &'static str, count: usize| {
            let path = capture_path.clone();
            async move {
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    let raw = std::fs::read_to_string(&path).unwrap_or_default();
                    let matches: Vec<Value> = raw
                        .lines()
                        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                        .filter(|v| {
                            v.get("tag").and_then(Value::as_str) == Some(tag)
                                && v.pointer("/msg/method").and_then(Value::as_str) == Some(method)
                        })
                        .map(|v| v["msg"].clone())
                        .collect();
                    if matches.len() >= count {
                        return matches;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "timed out waiting for {count} {method} frame(s) for {tag}; got {matches:?}"
                    );
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        };

        let handles = crate::relay::start(crate::relay::RelayConfig {
            state_dir: dir.clone(),
            port: 0,
            approver_policy: crate::peer_auth::ApproverPolicy::herdr_gui(),
            approval_ttl_override: None,
            harness_bins: HarnessBins::default(),
            default_cwd: dir.clone(),
            allowed_roots: vec![dir.clone()],
            spawn_approval_ticker: false,
            warm_pi_pool: false,
            bind_session_sock: false,
        })
        .unwrap();

        let register_and_set_cmd = |sid: &str,
                                    space: &str,
                                    model: Option<&str>,
                                    resume_id: Option<&str>,
                                    tag: &str| {
            let mut st = handles.state.lock().unwrap();
            let mut tracked = crate::sessions::TrackedSession::new(sid, HarnessKind::Acp, dir.clone());
            tracked.space = Some(space.into());
            tracked.model = model.map(String::from);
            tracked.preset = Some("agy".into());
            tracked.harness_session_id = resume_id.map(String::from);
            st.sessions.register(tracked);
            st.runtime.lock().unwrap().set_acp_test_cmd(
                PathBuf::from("python3"),
                vec![
                    "-u".into(),
                    "-c".into(),
                    script.into(),
                    capture_path.to_string_lossy().into_owned(),
                    tag.into(),
                ],
            );
        };

        // 1. Fresh ops-room session: both desk and ops injected; preamble once on turn 1; clean topic; raw turn 2.
        register_and_set_cmd("acp-ops1", "ops-room", Some("model-pro"), None, "ops1");
        crate::relay::handle_client_command(
            &handles.state,
            ClientCommand::PromptSend {
                session_id: "acp-ops1".into(),
                text: "inspect queue".into(),
                behavior: None,
            },
        )
        .await;
        let ops_new = wait_for("ops1", "session/new", 1).await;
        let ops_arr = ops_new[0]["params"]["mcpServers"].as_array().unwrap();
        let ops_servers: Vec<&str> = ops_arr
            .iter()
            .filter_map(|v| v.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(ops_servers, vec!["desk", "ops"]);
        assert_eq!(
            ops_arr[0]["env"],
            json!([{ "name": "STUDY_ROLE", "value": "desk" }])
        );
        assert_eq!(
            ops_arr[1]["headers"],
            json!([{ "name": "X-Study-Role", "value": "ops" }])
        );

        let ops_p1 = wait_for("ops1", "session/prompt", 1).await;
        let expected_preamble = "<study-context>\n## Voice Core\nBe warm and direct.\n\n## Room Charter\nOps charter.\n\n## Memory Index\n- queue: active\n\n## Model Calibration\nBe crisp on ops.\n</study-context>";
        assert_eq!(
            ops_p1[0]["params"]["prompt"][0]["text"].as_str().unwrap(),
            format!("{expected_preamble}\n\ninspect queue")
        );
        assert_eq!(
            handles
                .state
                .lock()
                .unwrap()
                .sessions
                .get("acp-ops1")
                .and_then(|s| s.topic.clone()),
            Some("inspect queue".into())
        );

        crate::relay::handle_client_command(
            &handles.state,
            ClientCommand::PromptSend {
                session_id: "acp-ops1".into(),
                text: "follow up".into(),
                behavior: None,
            },
        )
        .await;
        let ops_p2 = wait_for("ops1", "session/prompt", 2).await;
        assert_eq!(
            ops_p2[1]["params"]["prompt"][0]["text"].as_str().unwrap(),
            "follow up"
        );

        // 2. Fresh docs-room session: privileged ops connector withheld.
        register_and_set_cmd("acp-doc1", "docs-room", None, None, "doc1");
        crate::relay::handle_client_command(
            &handles.state,
            ClientCommand::PromptSend {
                session_id: "acp-doc1".into(),
                text: "draft notes".into(),
                behavior: None,
            },
        )
        .await;
        let doc_new = wait_for("doc1", "session/new", 1).await;
        let doc_servers: Vec<&str> = doc_new[0]["params"]["mcpServers"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(doc_servers, vec!["desk"]);

        // 3. Cold-resumed ops-room session: session/load carries mcpServers, turn 1 skips preamble.
        register_and_set_cmd("acp-res1", "ops-room", None, Some("acp-remote-42"), "res1");
        crate::relay::handle_client_command(
            &handles.state,
            ClientCommand::PromptSend {
                session_id: "acp-res1".into(),
                text: "resumed turn".into(),
                behavior: None,
            },
        )
        .await;
        let res_load = wait_for("res1", "session/load", 1).await;
        assert_eq!(res_load[0]["params"]["sessionId"], "acp-remote-42");
        let res_servers: Vec<&str> = res_load[0]["params"]["mcpServers"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(res_servers, vec!["desk", "ops"]);

        let res_p1 = wait_for("res1", "session/prompt", 1).await;
        assert_eq!(
            res_p1[0]["params"]["prompt"][0]["text"].as_str().unwrap(),
            "resumed turn"
        );

        let _ = handles.state.lock().unwrap().runtime.lock().unwrap().kill_all();
        for task in handles.tasks {
            task.abort();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Frames as Claude Code 2.1.358 sends them with its task tools on.
    #[test]
    fn claude_task_tools_keep_the_plan_across_a_new_child() {
        let dir = crate::start_policy::test_base().join(format!("claude-tasks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = Arc::new(Mutex::new(EventLog::open(dir.join("events.jsonl")).unwrap()));
        let child = || {
            let (notice_tx, _) = mpsc::unbounded_channel();
            let (stdin_tx, _) = mpsc::unbounded_channel::<QueuedLine>();
            LineProcessor {
                harness: HarnessKind::ClaudeCode,
                sid: "cc-plan".into(),
                cwd_str: "/w".into(),
                generation: 1,
                events_tx: EventBus::new(64),
                event_log: Some(Arc::clone(&log)),
                fallback_seq: Arc::new(AtomicU64::new(0)),
                notice_tx,
                rpc: Arc::new(Mutex::new(RpcSessionState::default())),
                stdin_tx,
                turn_seq: 1,
                last_text: String::new(),
                fresh_message: false,
                acp_after_turn_end: false,
                last_reported_remote_id: None,
                held_turn_diffs: Vec::new(),
                claude_tasks: None,
            }
        };
        let run = |proc: &mut LineProcessor, name: &str, input: Value, result: Value| {
            for frame in [
                json!({ "type": "assistant", "message": { "content": [
                    { "type": "tool_use", "id": "tu_1", "name": name, "input": input }] } }),
                json!({ "type": "user", "tool_use_result": result, "message": { "role": "user", "content": [
                    { "type": "tool_result", "tool_use_id": "tu_1", "content": "ok" }] } }),
            ] {
                proc.handle_line(&frame.to_string());
            }
        };
        let plans = || -> Vec<Vec<(String, String)>> {
            log.lock()
                .unwrap()
                .replay_since("cc-plan", 0)
                .into_iter()
                .filter_map(|e| match e.event {
                    RelayEvent::TodoUpdate { items, .. } => {
                        Some(items.into_iter().map(|t| (t.content, t.status)).collect())
                    }
                    _ => None,
                })
                .collect()
        };
        let step = |content: &str, status: &str| (content.to_string(), status.to_string());

        let mut first = child();
        run(&mut first, "TaskCreate", json!({ "subject": "Write tests", "description": "d" }),
            json!({ "task": { "id": "1", "subject": "Write tests", "description": "d" } }));
        run(&mut first, "TaskUpdate", json!({ "taskId": "1", "status": "in_progress" }),
            json!({ "success": true, "taskId": "1", "updatedFields": ["status"],
                    "statusChange": { "from": "pending", "to": "in_progress" } }));
        assert_eq!(
            plans(),
            [vec![step("Write tests", "pending")], vec![step("Write tests", "in_progress")]]
        );

        // The next child resumes the conversation, which still has task 1.
        let mut second = child();
        run(&mut second, "TaskCreate", json!({ "subject": "Ship it", "description": "d" }),
            json!({ "task": { "id": "2", "subject": "Ship it", "description": "d" } }));
        assert_eq!(
            plans().last().unwrap(),
            &[step("Write tests", "in_progress"), step("Ship it", "pending")]
        );

        drop((first, second));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stand-in for `claude-agent-acp`, which starts in Auto when the Claude settings name no
    /// mode: what it is asked, and the mode it is in at the time, go to a file.
    #[tokio::test]
    async fn claude_acp_gets_no_prompt_before_it_is_in_the_asking_mode() {
        use std::time::{Duration, Instant};

        const AGENT: &str = r#"
import json, sys
capture, tag = sys.argv[1:3]
mode = "auto"
def send(**frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)
for line in sys.stdin:
    msg = json.loads(line)
    with open(capture, "a") as f:
        f.write(json.dumps({"tag": tag, "mode": mode, "msg": msg}) + "\n")
    mid, method = msg.get("id"), msg.get("method")
    if method == "initialize":
        send(id=mid, result={"protocolVersion": 1})
    elif method == "session/new":
        send(id=mid, result={"sessionId": "remote-" + tag, "modes": {"currentModeId": mode}})
    elif method == "session/load":
        send(id=mid, result={"modes": {"currentModeId": mode}})
    elif method == "session/set_mode" and tag == "refuses":
        send(id=mid, error={"code": -32602, "message": "Mode default is not available"})
    elif method == "session/set_mode":
        mode = "acceptEdits" if tag == "drifts" else msg["params"]["modeId"]
        send(method="session/update", params={"sessionId": "remote-" + tag, "update":
            {"sessionUpdate": "current_mode_update", "currentModeId": mode}})
        send(id=mid, result={})
    elif method == "session/prompt":
        send(id=mid, result={"stopReason": "end_turn"})
"#;

        let dir = crate::start_policy::test_base().join(format!(
            "claude-acp-mode-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let capture = dir.join("capture.jsonl");
        let handles = crate::relay::start(crate::relay::RelayConfig {
            state_dir: dir.clone(),
            port: 0,
            approver_policy: crate::peer_auth::ApproverPolicy::herdr_gui(),
            approval_ttl_override: None,
            harness_bins: HarnessBins::default(),
            default_cwd: dir.clone(),
            allowed_roots: vec![dir.clone()],
            spawn_approval_ticker: false,
            warm_pi_pool: false,
            bind_session_sock: false,
        })
        .unwrap();

        for (tag, resume, starts) in [
            ("new", None, true),
            ("loads", Some("remote-loads"), true),
            ("refuses", None, false),
            ("drifts", None, false),
        ] {
            let sid = format!("acp-{tag}");
            let runtime = {
                let mut st = handles.state.lock().unwrap();
                let mut tracked =
                    crate::sessions::TrackedSession::new(&sid, HarnessKind::Acp, dir.clone());
                tracked.preset = Some("claude-acp".into());
                tracked.harness_session_id = resume.map(String::from);
                st.sessions.register(tracked);
                st.runtime.lock().unwrap().set_acp_test_cmd(
                    PathBuf::from("python3"),
                    vec![
                        "-c".into(),
                        AGENT.into(),
                        capture.to_string_lossy().into_owned(),
                        tag.into(),
                    ],
                );
                Arc::clone(&st.runtime)
            };
            crate::relay::handle_client_command(
                &handles.state,
                ClientCommand::PromptSend {
                    session_id: sid.clone(),
                    text: "go".into(),
                    behavior: None,
                },
            )
            .await;

            let asked = |method: &str| -> Option<Value> {
                std::fs::read_to_string(&capture)
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                    .find(|v| v["tag"] == tag && v["msg"]["method"] == method)
            };
            let deadline = Instant::now() + Duration::from_secs(10);
            while asked("session/prompt").is_none() && runtime.lock().unwrap().is_live(&sid) {
                assert!(Instant::now() < deadline, "{tag}: neither prompted nor stopped");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }

            let prompted = asked("session/prompt");
            if starts {
                assert_eq!(prompted.expect(tag)["mode"], "default", "{tag}");
            } else {
                assert_eq!(prompted, None, "{tag}");
                let log = handles.state.lock().unwrap().event_log.clone().unwrap();
                let said = log.lock().unwrap().replay_since(&sid, 0).into_iter().any(|e| {
                    matches!(e.event, RelayEvent::TurnDelta { kind, delta, .. }
                        if kind == "error" && delta.contains("asks before it acts"))
                });
                assert!(said, "{tag}: the chat does not say why it stopped");
                // So the next prompt opens a new session, not one the agent never saved.
                let row = handles.state.lock().unwrap().sessions.get(&sid).cloned().unwrap();
                assert_eq!(row.harness_session_id, None, "{tag}");
            }

            let opened = asked(if resume.is_some() { "session/load" } else { "session/new" }).unwrap();
            assert_eq!(
                opened["msg"]["params"]["_meta"]["claudeCode"]["options"],
                json!({
                    "allowDangerouslySkipPermissions": false,
                    "settings": { "permissions": {
                        "disableBypassPermissionsMode": "disable",
                        "disableAutoMode": "disable",
                    } },
                }),
                "{tag}"
            );
        }

        let _ = handles.state.lock().unwrap().runtime.lock().unwrap().kill_all();
        for task in handles.tasks {
            task.abort();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prompts_and_the_session_id_wait_for_the_start_mode() {
        let prompt = |text: &str| ClientCommand::PromptSend {
            session_id: "acp-m".into(),
            text: text.into(),
            behavior: None,
        };
        let (notice_tx, mut notices) = mpsc::unbounded_channel();
        let (stdin_tx, mut stdin) = mpsc::unbounded_channel::<QueuedLine>();
        let rpc = Arc::new(Mutex::new(RpcSessionState {
            unconfirmed_mode: Some("default"),
            ..RpcSessionState::default()
        }));
        let mut proc = LineProcessor {
            harness: HarnessKind::Acp,
            sid: "acp-m".into(),
            cwd_str: "/w".into(),
            generation: 1,
            events_tx: EventBus::new(16),
            event_log: None,
            fallback_seq: Arc::new(AtomicU64::new(0)),
            notice_tx,
            rpc: Arc::clone(&rpc),
            stdin_tx,
            turn_seq: 1,
            last_text: String::new(),
            fresh_message: false,
            acp_after_turn_end: false,
            last_reported_remote_id: None,
            held_turn_diffs: Vec::new(),
            claude_tasks: None,
        };
        let mut sent = || stdin.try_recv().ok().map(|l| serde_json::from_str::<Value>(&l.line).unwrap());

        assert_eq!(encode_rpc_command(HarnessKind::Acp, &prompt("one"), &mut rpc.lock().unwrap()), None);
        proc.handle_line(&json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "r-1" } }).to_string());
        let asked = sent().unwrap();
        assert_eq!((&asked["method"], &asked["params"]["modeId"]), (&json!("session/set_mode"), &json!("default")));
        assert_eq!(sent(), None, "the prompt waits");
        assert_eq!(encode_rpc_command(HarnessKind::Acp, &prompt("two"), &mut rpc.lock().unwrap()), None);
        assert!(notices.try_recv().is_err(), "the id waits");

        proc.handle_line(&json!({ "jsonrpc": "2.0", "id": 3, "result": {} }).to_string());
        for text in ["one", "two"] {
            assert_eq!(sent().unwrap()["params"]["prompt"][0]["text"], text);
        }
        assert!(matches!(
            notices.try_recv(),
            Ok(RuntimeNotice::Identity { identity, .. }) if identity.harness_session_id.as_deref() == Some("r-1")
        ));
    }

    #[test]
    fn only_claude_acp_has_a_start_mode() {
        for preset in acp::ACP_PRESETS {
            let claude = preset.name == "claude-acp";
            assert_eq!(preset.start_mode.is_some(), claude, "{}", preset.name);
            assert_eq!(preset.session_meta().is_some(), claude, "{}", preset.name);
        }
    }
}
