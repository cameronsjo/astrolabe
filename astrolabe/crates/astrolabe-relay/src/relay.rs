//! The relay core: state, the `operator.sock` and `egress.sock` request handlers, the
//! approval lifecycle (enqueue, resolve, expire, drain), and the session-command path.
//! `main.rs` keeps only socket binding, timers, and process setup, so integration tests
//! can drive this module in-process.

use crate::approvals::{
    ApprovalBinding, ApprovalQueue, Decision, PendingApproval, approval_response_frame,
    check_shown, deny_reason_delivered, deny_response_frame, deny_response_frame_with,
    question_answer_frame,
};
use crate::auth::{PaneAuthStore, PaneScope};
use crate::backfill;
use crate::egress::{deny_response, egress_operator_response, egress_request_to_needs_you};
use crate::event_log::{EventBus, EventLog, LoggedEvent, ReplayWindow, emit_event as log_and_broadcast};
use crate::network::{ChildKey, NetworkLedger, Revoked, attribute_peer};
use crate::peer_auth::{self, ApproverPolicy, PeerIdentity, decide_approver};
use crate::phase::Observed;
use crate::runtime::{
    FrameGate, HarnessBins, QueuedLine, RuntimeNotice, SessionRuntime, SessionWriter, SpawnPlan,
};
use crate::error::{ErrorCode, RelayError};
use crate::session_sock;
use crate::writer::{FileWriter, write_atomic};
use crate::sessions::{SessionManager, SessionSettings, TerminalHandoffSpec, TrackedSession};
use astrolabe_protocol::{
    ApprovalScope, ClientCommand, EgressRequest, EgressResponse, HarnessKind, HookRequest,
    HookRequester, HookResponse, NeedsYouItem, OperatorRequest, OperatorResponse, RelayEvent,
    ResolvedBy, SessionGrant, SessionMode, SessionStatus, ShownText, StateSnapshot,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{Notify, broadcast, mpsc, oneshot};
use tokio::task::{JoinHandle, JoinSet};

/// How long an operator answer waits for the harness child to take its frame.
pub const OPERATOR_WRITE_ACK_TIMEOUT: Duration = Duration::from_secs(2);
/// How long an answer whose frame the writer already took may wait for the write to finish.
/// Past it the answer is recorded `delivery_unknown` instead of holding the operator
/// connection open for as long as the child's stdin stays blocked. It is longer than the
/// GUI's 2 s `IO_TIMEOUT`, so the app may stop waiting first; the event log still records
/// the outcome.
pub const OPERATOR_WRITE_CLAIMED_LIMIT: Duration = Duration::from_secs(30);
/// How long a kill, stop, or handoff waits for best-effort deny frames before going ahead.
pub const DRAIN_WRITE_BUDGET: Duration = Duration::from_millis(500);
/// Approval sweep cadence while anything is pending, and while nothing is.
pub const APPROVAL_TICK_PENDING: Duration = Duration::from_secs(1);
pub const APPROVAL_TICK_IDLE: Duration = Duration::from_secs(30);

pub struct RelayConfig {
    pub state_dir: PathBuf,
    pub port: u16,
    pub approver_policy: ApproverPolicy,
    /// Caps every approval TTL. Set only by tests and debug builds.
    pub approval_ttl_override: Option<Duration>,
    pub harness_bins: HarnessBins,
    pub default_cwd: PathBuf,
    /// Folders a `session_new` may start in, set by the operator. Empty: only `default_cwd`.
    pub allowed_roots: Vec<PathBuf>,
    /// Spawn the expiry ticker. Always true in the relay binary; tests that need an item
    /// to sit expired-but-unswept turn it off and call [`approval_tick`] themselves.
    pub spawn_approval_ticker: bool,
    /// Keep one idle `pi --mode rpc` process warm so a Terminal to Rich UI handoff of a Pi
    /// session skips Pi's start-up. Always true in the relay binary; off in tests that do not
    /// exercise it, so no extra child is spawned. Even when true, the pool stays off until
    /// the relay has a Pi session: one in `sessions.json` at start, or the first Pi spawn
    /// ([`want_warm_pi_pool`]), so someone who never uses Pi gets no idle Node process.
    pub warm_pi_pool: bool,
    /// Bind `<state_dir>/session.sock` (0600, peer-auth verified). Always true in the relay
    /// binary; off in tests that use long `temp_dir()` paths exceeding `SUN_LEN` and do not
    /// exercise `session.sock`.
    pub bind_session_sock: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventLogState {
    Ok,
    Disabled(String),
}

/// Where the answer to an item with no harness binding goes: its `egress.sock` or
/// `hook.sock` requester, still connected and waiting.
struct EgressWaiter {
    req_id: String,
    tx: WaiterTx,
    /// The child life the relay tied the requester to at accept; `None` when unattributed
    /// (always for a hook requester).
    attribution: Option<ChildKey>,
}

enum WaiterTx {
    Egress(oneshot::Sender<EgressResponse>),
    /// A hook requester, with the hash of the input it asked about.
    Hook(oneshot::Sender<HookResponse>, String),
}

impl EgressWaiter {
    /// Answers with no operator choice (expiry, child exit, shutdown): a deny for egress,
    /// "no decision" for a hook, whose agent's own prompt is still up. False when the
    /// requester is gone.
    fn answer_unchosen(self) -> bool {
        match self.tx {
            WaiterTx::Egress(tx) => tx.send(deny_response(self.req_id)).is_ok(),
            WaiterTx::Hook(tx, sha) => tx
                .send(crate::hook::none_response(&self.req_id, &sha))
                .is_ok(),
        }
    }
}

pub struct RelayState {
    pub approvals: ApprovalQueue,
    pub sessions: SessionManager,
    pub runtime: Arc<Mutex<SessionRuntime>>,
    pub auth: Arc<Mutex<PaneAuthStore>>,
    egress_waiters: HashMap<String, EgressWaiter>,
    /// Set first thing in `shutdown`: from then on a harness approval or egress ask is denied
    /// without being queued.
    pub stopping: bool,
    /// How long `egress.sock` waits for a request line ([`EGRESS_REQUEST_DEADLINE`]; a test
    /// may shorten it).
    pub egress_request_deadline: Duration,
    /// How long `operator.sock` waits for a request line ([`OPERATOR_REQUEST_DEADLINE`]; a
    /// test may shorten it).
    pub operator_request_deadline: Duration,
    /// Session grants the relay delivered, per child life. In memory only.
    pub network: NetworkLedger,
    /// The last snapshot handed to the `state.json` writer, countdowns zeroed. A write that
    /// would change only countdowns is skipped: the file's countdown is stale between writes
    /// anyway.
    /// The last snapshot written, without its `sessions` (kept in `session_entries`) or
    /// countdowns.
    last_state: Option<StateSnapshot>,
    /// `state.json`'s `sessions` map, entry by entry.
    session_entries: crate::state_file::SessionEntries,
    /// An entry changed since `state.json` was last posted.
    entries_unwritten: bool,
    /// Writes `state.json` on its own thread, so no fsync runs under the state lock; it
    /// retries a failed write every second (CAM-2820).
    pub state_writer: FileWriter,
    pub blocked_pids: Arc<Mutex<HashSet<u32>>>,
    pub shutdown_tx: Option<oneshot::Sender<()>>,
    pub last_activity: Instant,
    pub session_sock_path: Option<PathBuf>,
    pub port: u16,
    pub approver_policy: ApproverPolicy,
    pub approval_ttl_override: Option<Duration>,
    /// Lists Claude's questions as forms ([`crate::questions::QUESTION_CARDS`]; a test may
    /// turn it on).
    pub question_cards: bool,
    pub event_log: Option<Arc<Mutex<EventLog>>>,
    pub event_log_state: EventLogState,
    pub fallback_seq: Arc<AtomicU64>,
    pub events_tx: EventBus,
    pub default_cwd: PathBuf,
    pub allowed_roots: Vec<PathBuf>,
    /// Folders the person allowed in the app, resolved (`allowed-folders.json`).
    pub allowed_folders: Vec<PathBuf>,
    allowed_folders_file: PathBuf,
    approval_wake: Arc<Notify>,
    pool_wake: Arc<Notify>,
    /// [`RelayConfig::warm_pi_pool`]: the warm Pi pool may be turned on.
    warm_pi_pool: bool,
    /// Test seam: see [`PreSpawnBarrier`]. Absent from release builds.
    #[cfg(any(test, feature = "test-seams"))]
    pub pre_spawn_barrier: Option<PreSpawnBarrier>,
    /// Test seam: stops `session_new` and the eager respawn of `handoff_to_ui` after the
    /// child is spawned and before the session is marked spawned, so a test can land the
    /// child's own report first. Same `reached` / `release` handshake as
    /// [`PreSpawnBarrier`]. Absent from release builds.
    #[cfg(any(test, feature = "test-seams"))]
    pub post_spawn_barrier: Option<PreSpawnBarrier>,
    /// Test seam: stops `handle_client_command` after a prompt reached the child and the
    /// state lock was let go, before the command returns, so a test can land the child's
    /// turn-end report there. Same handshake as [`PreSpawnBarrier`]. Absent from release
    /// builds.
    #[cfg(any(test, feature = "test-seams"))]
    pub post_prompt_barrier: Option<PreSpawnBarrier>,
}

/// Stops `handle_client_command` after it has planned a spawn and before it takes the locks
/// to spawn, so a test can run an operator handoff in exactly that window. The relay
/// notifies `reached`, then waits for `release`.
///
/// Compiled only with `cfg(test)` or the `test-seams` feature, which only the crate's own
/// dev-dependency enables, so the relay binary has no such field or wait.
#[cfg(any(test, feature = "test-seams"))]
#[derive(Clone, Default)]
pub struct PreSpawnBarrier {
    pub reached: Arc<Notify>,
    pub release: Arc<Notify>,
}

pub type SharedRelay = Arc<Mutex<RelayState>>;

/// Waits at [`RelayState::post_spawn_barrier`], when a test set one.
#[cfg(any(test, feature = "test-seams"))]
async fn post_spawn_barrier(state: &SharedRelay) {
    let barrier = lock(state).post_spawn_barrier.clone();
    if let Some(b) = barrier {
        b.reached.notify_one();
        b.release.notified().await;
    }
}

pub struct RelayHandles {
    pub state: SharedRelay,
    pub shutdown_rx: oneshot::Receiver<()>,
    pub tasks: Vec<JoinHandle<()>>,
    /// Every socket connection's task, so shutdown can wait for them (`ConnTasks::finish`).
    pub conns: ConnTasks,
}

/// The tasks serving socket connections (operator, egress, hook and session). Shutdown
/// aborts them and waits for each to stop before the relay exits and lets go of
/// `relay.lock`, so no in-flight write lands after a new relay has started (Linear CAM-2823).
#[derive(Clone, Default)]
pub struct ConnTasks(Arc<Mutex<JoinSet<()>>>);

impl ConnTasks {
    /// Runs `task` as a connection task. Finished ones are reaped here, so the set holds
    /// only live connections.
    pub fn spawn(&self, task: impl std::future::Future<Output = ()> + Send + 'static) {
        let mut set = self.0.lock().unwrap_or_else(|p| p.into_inner());
        while set.try_join_next().is_some() {}
        set.spawn(task);
    }

    /// Aborts every connection task and returns once each has stopped. A task stops at its
    /// next await, so a write it is in the middle of completes first; none runs after this.
    /// Call it after the listeners are gone, so no new connection task starts.
    pub async fn finish(&self) {
        let mut set = std::mem::take(&mut *self.0.lock().unwrap_or_else(|p| p.into_inner()));
        set.abort_all();
        while set.join_next().await.is_some() {}
    }

    /// Whether no connection task is running.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many connection tasks are running.
    pub fn len(&self) -> usize {
        let mut set = self.0.lock().unwrap_or_else(|p| p.into_inner());
        while set.try_join_next().is_some() {}
        set.len()
    }
}

fn lock_log(log: &Mutex<EventLog>) -> MutexGuard<'_, EventLog> {
    log.lock().unwrap_or_else(|p| p.into_inner())
}

fn lock(state: &SharedRelay) -> MutexGuard<'_, RelayState> {
    match state.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    }
}

impl RelayState {
    /// The one `state.json` builder: pending items from the queue (the snapshot it returns,
    /// whose `sessions` is empty), and a `sessions` entry per registry row from the
    /// registry, the live children, and the grant ledger, brought up to date in
    /// [`Self::session_entries`]: true when an entry changed, an error when one could not be
    /// serialized. Takes the runtime lock itself (state, then runtime), so a caller must not
    /// hold a runtime guard.
    fn build_snapshot(&mut self) -> (StateSnapshot, serde_json::Result<bool>) {
        let mut changed = self.sessions.take_changed();
        let children = {
            let rt = match self.runtime.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            for sid in rt.spawned_sessions() {
                if self.network.note_spawn(sid) {
                    changed.insert(sid.clone());
                }
            }
            rt.live_children()
        };
        let entries_changed =
            self.session_entries
                .update(&self.sessions, changed, &children, &self.network);
        let mut snap = self
            .approvals
            .snapshot(std::process::id(), self.port, Instant::now());
        snap.acp_presets = Some(crate::acp::installed_presets());
        (snap, entries_changed)
    }

    /// Hands the current snapshot to the `state.json` writer thread. Never blocks on disk.
    fn write_state_file(&mut self) {
        self.post_state_file(None);
    }

    /// [`Self::write_state_file`], held for `hold` ([`FileWriter::post_parts_held`]) when
    /// given.
    fn post_state_file(&mut self, hold: Option<Duration>) {
        let (head, entries_changed) = self.build_snapshot();
        // A failed entry counts as changed: the file is behind until it is written.
        self.entries_unwritten |= !matches!(entries_changed, Ok(false));
        let key = without_countdowns(head.clone());
        if !self.entries_unwritten && self.last_state.as_ref() == Some(&key) {
            return;
        }
        let bytes = match entries_changed {
            Ok(_) => self.session_entries.file_parts(&head),
            Err(e) => Err(e.into()),
        };
        match bytes {
            Ok(parts) => {
                match hold {
                    Some(hold) => self.state_writer.post_parts_held(parts, hold),
                    None => self.state_writer.post_parts(parts),
                }
                self.last_state = Some(key);
                self.entries_unwritten = false;
            }
            Err(e) => crate::relay_log!(
                "[astrolabe-relay] state.json not written: could not serialize it. Path: {}, Error: {e}",
                self.state_writer.path().display()
            ),
        }
    }

    /// True while `state.json` or the session registry is behind memory (a write waiting,
    /// in progress, or failing and being retried).
    pub fn writes_behind(&self) -> bool {
        self.sessions.save_pending() || self.state_writer.is_behind()
    }
}

/// The `state.json` and registry writers, for stopping them without the state lock
/// ([`crate::writer::close_all`]) before letting go of `relay.lock`.
pub fn state_writers(state: &SharedRelay) -> Vec<FileWriter> {
    let st = lock(state);
    std::iter::once(st.state_writer.clone())
        .chain(st.sessions.writer().cloned())
        .collect()
}

/// Waits up to `timeout` for `state.json` and the session registry to reach disk, without
/// holding the state lock. True once both have.
pub fn flush_writes(state: &SharedRelay, timeout: Duration) -> bool {
    let (state_writer, registry) = {
        let st = lock(state);
        (st.state_writer.clone(), st.sessions.writer().cloned())
    };
    let deadline = Instant::now() + timeout;
    let state_done = state_writer.flush(timeout);
    let registry_done =
        registry.is_none_or(|w| w.flush(deadline.saturating_duration_since(Instant::now())));
    state_done && registry_done
}

/// `snap` with every item's countdown zeroed: the part of `state.json` a write must change.
fn without_countdowns(mut snap: StateSnapshot) -> StateSnapshot {
    for item in &mut snap.needs_you {
        item.remaining_awake_ms = 0;
    }
    for form in &mut snap.forms {
        form.remaining_awake_ms = None;
    }
    snap
}

/// The relay binary's config. The operator's files in the state dir are read here:
/// `allowed-roots.json` (folders a `session_new` may start in) and, through
/// [`HarnessBins::from_state_dir`], `claude-config-dir.json` (`CLAUDE_CONFIG_DIR` for Claude
/// children, never inherited from whoever started the relay). A refused file is logged and
/// falls back to its safe default. The binary calls this, so tests of it pin the binary's
/// wiring.
pub fn binary_config(
    state_dir: &std::path::Path,
    home: &std::path::Path,
    port: u16,
    approval_ttl_override: Option<Duration>,
    euid: u32,
) -> RelayConfig {
    let (allowed_roots, roots_problem) =
        crate::start_policy::load_allowed_roots(&state_dir.join("allowed-roots.json"), euid);
    if let Some(problem) = roots_problem {
        crate::relay_log!(
            "[astrolabe-relay] allowed-roots refused; session_new accepts only the default folder. Reason: {problem}"
        );
    }
    crate::relay_log!("[astrolabe-relay] session_new allowed roots: {allowed_roots:?}");
    let (harness_bins, ccd_problem) = HarnessBins::from_state_dir(state_dir, euid);
    if let Some(problem) = ccd_problem {
        crate::relay_log!(
            "[astrolabe-relay] claude-config-dir refused; Claude children use the default config dir. Reason: {problem}"
        );
    }
    crate::relay_log!(
        "[astrolabe-relay] Claude children CLAUDE_CONFIG_DIR: {:?}",
        harness_bins.claude_config_dir
    );
    let (study_policy, study_problem) = crate::study_acp::load_study_policy(
        &state_dir.join(crate::study_acp::POLICY_FILE_NAME),
        euid,
    );
    if let Some(problem) = study_problem {
        crate::relay_log!(
            "[astrolabe-relay] acp-study policy refused; ACP sessions start with all Study connectors disabled. Reason: {}",
            log_text(&problem)
        );
    } else if !study_policy.mcp_servers.is_empty() {
        crate::relay_log!(
            "[astrolabe-relay] acp-study policy loaded: {} MCP server(s)",
            study_policy.mcp_servers.len()
        );
    }
    RelayConfig {
        state_dir: state_dir.to_path_buf(),
        port,
        approver_policy: ApproverPolicy::herdr_gui(),
        approval_ttl_override,
        harness_bins,
        default_cwd: home.join("Projects"),
        allowed_roots,
        spawn_approval_ticker: true,
        warm_pi_pool: true,
        bind_session_sock: true,
    }
}

/// Builds the relay core and spawns its approval tasks (runtime notices and the expiry
/// ticker). Must be called inside a tokio runtime.
pub fn start(config: RelayConfig) -> std::io::Result<RelayHandles> {
    let log_path = config.state_dir.join("events.jsonl");
    let (event_log, event_log_state) = match EventLog::open(&log_path) {
        Ok(l) => (Some(Arc::new(Mutex::new(l))), EventLogState::Ok),
        Err(e) => {
            crate::relay_log!(
                "[astrolabe-relay] event log disabled: open failed. Path: {}, Error: {e}",
                log_path.display()
            );
            (None, EventLogState::Disabled(e.to_string()))
        }
    };
    let events_tx = EventBus::new(2048);
    let initial_seq = event_log
        .as_ref()
        .map(|l| l.lock().unwrap().latest_seq())
        .unwrap_or(0);
    let fallback_seq = Arc::new(AtomicU64::new(initial_seq));
    let (notice_tx, notice_rx) = mpsc::unbounded_channel();
    let mut session_runtime = SessionRuntime::new(config.harness_bins, notice_tx);
    session_runtime.set_state_dir(config.state_dir.clone());
    let runtime = Arc::new(Mutex::new(session_runtime));
    let blocked_pids = Arc::new(Mutex::new(HashSet::from([std::process::id()])));
    let (shutdown_tx, shutdown_rx) = oneshot::channel();

    let session_sock = if config.bind_session_sock {
        Some(session_sock::bind_session_socket(&config.state_dir)?)
    } else {
        None
    };
    let (session_sock_path, session_listener) = match session_sock {
        Some((p, l)) => (Some(p), Some(l)),
        None => (None, None),
    };

    let live_holders = crate::holder::probe_live_holders_sync(&config.state_dir);
    let live_ids: HashSet<String> = live_holders
        .iter()
        .map(|h| h.session_id.clone())
        .collect();
    let sessions = SessionManager::load_with_live(config.state_dir.join("sessions.json"), &live_ids);
    for h in &live_holders {
        if let Some(sess) = sessions.get(&h.session_id)
            && sess.mode == SessionMode::Ui
        {
            let mut rt = match runtime.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let remote_id = sess
                .harness_session_id
                .clone()
                .filter(|id| crate::sessions::filter_harness_session_id(sess.harness, id));
            if let Err(e) = rt.adopt_holder(
                &h.session_id,
                sess.cwd.clone(),
                h.pid,
                h.socket_path.clone(),
                remote_id,
                events_tx.clone(),
                event_log.clone(),
                Arc::clone(&fallback_seq),
                Arc::clone(&blocked_pids),
            ) {
                crate::relay_log!(
                    "[astrolabe-relay] failed to re-adopt live holder. SessionId: {}, Error: {e}",
                    h.session_id
                );
            }
        }
    }
    let allowed_folders_file = config
        .state_dir
        .join(crate::start_policy::ALLOWED_FOLDERS_FILE);
    // SAFETY: geteuid has no preconditions and cannot fail.
    let (allowed_folders, folders_problem) =
        crate::start_policy::load_allowed_roots(&allowed_folders_file, unsafe { libc::geteuid() });
    if let Some(problem) = folders_problem {
        crate::relay_log!(
            "[astrolabe-relay] allowed-folders refused; no folder allowed in the app counts. Reason: {}",
            log_text(&problem)
        );
    }
    // Rows an earlier relay registered: their grant lists are unknown until respawned here.
    let network = NetworkLedger::new(
        sessions.list().into_iter().map(|s| s.session_id),
    );
    let state = Arc::new(Mutex::new(RelayState {
        approvals: ApprovalQueue::default(),
        sessions,
        network,
        last_state: None,
        session_entries: Default::default(),
        entries_unwritten: false,
        state_writer: FileWriter::start(config.state_dir.join("state.json"), "state.json"),
        runtime,
        auth: Arc::new(Mutex::new(PaneAuthStore::default())),
        egress_waiters: HashMap::new(),
        stopping: false,
        egress_request_deadline: EGRESS_REQUEST_DEADLINE,
        operator_request_deadline: OPERATOR_REQUEST_DEADLINE,
        blocked_pids,
        shutdown_tx: Some(shutdown_tx),
        last_activity: Instant::now(),
        session_sock_path,
        port: config.port,
        approver_policy: config.approver_policy,
        approval_ttl_override: config.approval_ttl_override,
        question_cards: crate::questions::QUESTION_CARDS,
        event_log,
        event_log_state,
        fallback_seq,
        events_tx,
        default_cwd: config.default_cwd,
        allowed_roots: config.allowed_roots,
        allowed_folders,
        allowed_folders_file,
        approval_wake: Arc::new(Notify::new()),
        pool_wake: Arc::new(Notify::new()),
        warm_pi_pool: config.warm_pi_pool,
        #[cfg(any(test, feature = "test-seams"))]
        pre_spawn_barrier: None,
        #[cfg(any(test, feature = "test-seams"))]
        post_spawn_barrier: None,
        #[cfg(any(test, feature = "test-seams"))]
        post_prompt_barrier: None,
    }));
    // The first write is direct (nothing else holds the state yet), so a relay that cannot
    // write `state.json` at all fails to start.
    let (first_path, first_bytes) = {
        let mut st = lock(&state);
        let (snap, entries) = st.build_snapshot();
        entries?;
        let bytes = crate::writer::concat(&st.session_entries.file_parts(&snap)?);
        st.last_state = Some(without_countdowns(snap));
        (st.state_writer.path().to_path_buf(), bytes)
    };
    write_atomic(&first_path, &first_bytes)?;
    {
        let st = lock(&state);
        if st.sessions.list().iter().any(|s| s.harness == HarnessKind::Pi) {
            want_warm_pi_pool(&st);
        }
    }

    let conns = ConnTasks::default();
    let mut tasks = vec![
        tokio::spawn(run_notice_loop(notice_rx, Arc::clone(&state))),
    ];
    let event_log = lock(&state).event_log.clone();
    if let Some(log) = event_log {
        let wake = Arc::new(Notify::new());
        lock_log(&log).set_flush_wake(Arc::clone(&wake));
        tasks.push(tokio::spawn(crate::event_log::run_flusher(log, wake)));
    }
    if let Some(listener) = session_listener {
        tasks.push(tokio::spawn(run_session_sock_loop(
            listener,
            Arc::clone(&state),
            conns.clone(),
        )));
    }
    if config.spawn_approval_ticker {
        tasks.push(tokio::spawn(run_approval_ticker(Arc::clone(&state))));
    }
    if config.warm_pi_pool {
        tasks.push(tokio::spawn(run_pool_maintainer(Arc::clone(&state))));
    }
    Ok(RelayHandles {
        state,
        shutdown_rx,
        tasks,
        conns,
    })
}

async fn run_session_sock_loop(
    listener: tokio::net::UnixListener,
    state: SharedRelay,
    conns: ConnTasks,
) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let st = Arc::clone(&state);
                conns.spawn(async move {
                    if let Err(e) = session_sock::handle_session_conn(stream, st).await {
                        crate::relay_log!("[astrolabe-relay] session.sock conn error: {e}");
                    }
                });
            }
            Err(e) => {
                if accept_error_is_fatal(&e) {
                    crate::relay_log!(
                        "[astrolabe-relay] accept on session.sock failed fatally; stopping listener. Error: {e}"
                    );
                    break;
                }
                crate::relay_log!(
                    "[astrolabe-relay] accept on session.sock failed; retrying in 100 ms. Error: {e}"
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

/// Returns a copy of the relay's [`ApproverPolicy`].
pub fn approver_policy(state: &SharedRelay) -> ApproverPolicy {
    lock(state).approver_policy.clone()
}

/// Subscribes to the live broadcast channel BEFORE snapshotting [`EventLog::replay_window`]
/// so no event emitted concurrently can be missed between seed and live streaming.
pub fn subscribe_and_replay(
    state: &SharedRelay,
    session_id: &str,
    last_seq: u64,
) -> (broadcast::Receiver<Arc<LoggedEvent>>, ReplayWindow) {
    let st = lock(state);
    let rx = st.events_tx.subscribe(session_id);
    let window = match &st.event_log {
        Some(log) => {
            let guard = match log.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.replay_window(session_id, last_seq)
        }
        None => ReplayWindow::disabled(st.fallback_seq.load(Ordering::Relaxed), last_seq > 0),
    };
    (rx, window)
}

/// Snapshots [`EventLog::replay_window`] for lag catch-up.
pub fn replay_window(state: &SharedRelay, session_id: &str, last_seq: u64) -> ReplayWindow {
    let (log, fallback_seq) = {
        let st = lock(state);
        (st.event_log.clone(), Arc::clone(&st.fallback_seq))
    };
    match log {
        Some(log) => {
            let guard = match log.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.replay_window(session_id, last_seq)
        }
        None => ReplayWindow::disabled(fallback_seq.load(Ordering::Relaxed), true),
    }
}

/// Emits one [`RelayEvent`] through the shared [`EventLog`] and broadcast bus.
pub fn emit_event(state: &SharedRelay, session_id: &str, event: RelayEvent) -> LoggedEvent {
    let (log, fallback_seq, events_tx) = {
        let st = lock(state);
        (
            st.event_log.clone(),
            Arc::clone(&st.fallback_seq),
            st.events_tx.clone(),
        )
    };
    log_and_broadcast(&log, &fallback_seq, &events_tx, session_id, event)
}

fn emit_event_locked(st: &RelayState, session_id: &str, event: RelayEvent) -> LoggedEvent {
    log_and_broadcast(
        &st.event_log,
        &st.fallback_seq,
        &st.events_tx,
        session_id,
        event,
    )
}

// ---------------------------------------------------------------------------------------
// Writing frames to harness children
// ---------------------------------------------------------------------------------------

/// One frame for a child's stdin.
struct OutFrame {
    writer: Option<SessionWriter>,
    line: String,
    /// Cancel the frame if its ack misses the deadline, so a frame recorded as undelivered
    /// can never be written later. Set for operator allow frames. Deny frames are left to
    /// land late: a late deny matches what was recorded and unblocks the child.
    cancel_on_timeout: bool,
}

type AckRx = oneshot::Receiver<std::io::Result<()>>;

fn queue_frame(frame: OutFrame) -> Result<(AckRx, Option<FrameGate>), String> {
    let writer = frame
        .writer
        .ok_or_else(|| "session child is not running".to_string())?;
    let (tx, rx) = oneshot::channel();
    let gate = frame.cancel_on_timeout.then(FrameGate::new);
    writer
        .send(QueuedLine {
            line: frame.line,
            ack: Some(tx),
            gate: gate.clone(),
        })
        .map_err(|_| "session stdin writer is closed".to_string())?;
    Ok((rx, gate))
}

/// Why a frame's write did not succeed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WriteError {
    message: String,
    /// The writer took the frame but its outcome never came: it may have reached the child.
    delivery_unknown: bool,
}

impl WriteError {
    fn failed(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            delivery_unknown: false,
        }
    }
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn ack_result(
    res: Result<std::io::Result<()>, oneshot::error::RecvError>,
) -> Result<(), WriteError> {
    match res {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(WriteError::failed(format!("stdin write failed: {e}"))),
        Err(_) => Err(WriteError::failed(
            "stdin writer stopped before writing the frame",
        )),
    }
}

async fn await_ack(
    mut rx: AckRx,
    deadline: tokio::time::Instant,
    gate: Option<FrameGate>,
    claimed_limit: Duration,
) -> Result<(), WriteError> {
    match tokio::time::timeout_at(deadline, &mut rx).await {
        Ok(res) => ack_result(res),
        Err(_) => match gate {
            Some(gate) if gate.cancel() => Err(WriteError::failed(
                "no write ack before the deadline; frame cancelled, never written",
            )),
            Some(_) => {
                // The writer claimed the frame before the deadline and is mid-write, so it
                // may reach the child; report what actually happens rather than a deny, but
                // only for so long: a child whose stdin never drains would hold this forever.
                crate::relay_log!(
                    "[astrolabe-relay] write ack late but the frame is already being written; waiting for the outcome"
                );
                match tokio::time::timeout(claimed_limit, rx).await {
                    Ok(res) => ack_result(res),
                    Err(_) => Err(WriteError {
                        message: format!(
                            "frame taken by the writer but no outcome within {}s; delivery unknown",
                            claimed_limit.as_secs()
                        ),
                        delivery_unknown: true,
                    }),
                }
            }
            None => Err(WriteError::failed("no write ack before the deadline")),
        },
    }
}

/// Queues every frame first, then waits for each ack against one shared deadline.
async fn write_frames(frames: Vec<OutFrame>, budget: Duration) -> Vec<Result<(), WriteError>> {
    write_frames_with(frames, budget, OPERATOR_WRITE_CLAIMED_LIMIT).await
}

async fn write_frames_with(
    frames: Vec<OutFrame>,
    budget: Duration,
    claimed_limit: Duration,
) -> Vec<Result<(), WriteError>> {
    let deadline = tokio::time::Instant::now() + budget;
    let queued: Vec<_> = frames.into_iter().map(queue_frame).collect();
    let mut out = Vec::with_capacity(queued.len());
    for q in queued {
        out.push(match q {
            Ok((rx, gate)) => await_ack(rx, deadline, gate, claimed_limit).await,
            Err(e) => Err(WriteError::failed(e)),
        });
    }
    out
}

fn deny_frame(writer: Option<SessionWriter>, binding: &ApprovalBinding) -> OutFrame {
    OutFrame {
        writer,
        line: deny_response_frame(binding),
        cancel_on_timeout: false,
    }
}

/// Smallest TTL a harness dialog timeout can cap an approval to.
pub const HARNESS_TTL_FLOOR: Duration = Duration::from_millis(250);

/// The awake TTL of a harness approval. A harness dialog timeout (Pi's `timeout`) caps it
/// at that timeout minus the write-ack window, so an approve claimed just before expiry is
/// written (or recorded undelivered) before the harness gives up on the dialog and drops
/// late answers. Floored at [`HARNESS_TTL_FLOOR`]; `cap` (tests, debug builds) applies last.
/// Under the floor the ack window no longer fits, so the answer path also cuts its write
/// budget to the harness deadline ([`ApprovalBinding::write_budget`]).
pub fn approval_ttl(
    awake_ttl_ms: u64,
    harness_timeout_ms: Option<u64>,
    cap: Option<Duration>,
) -> Duration {
    let mut ttl = Duration::from_millis(awake_ttl_ms);
    if let Some(t) = harness_timeout_ms {
        let harness_cap = Duration::from_millis(t)
            .saturating_sub(OPERATOR_WRITE_ACK_TIMEOUT)
            .max(HARNESS_TTL_FLOOR);
        ttl = ttl.min(harness_cap);
    }
    if let Some(c) = cap {
        ttl = ttl.min(c);
    }
    ttl
}

/// Whether an `accept()` error means the listener is unusable. Per-connection and
/// resource-pressure errors are transient: log, back off briefly, keep serving.
pub fn accept_error_is_fatal(err: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    if matches!(
        err.kind(),
        ErrorKind::ConnectionAborted
            | ErrorKind::ConnectionReset
            | ErrorKind::Interrupted
            | ErrorKind::WouldBlock
            | ErrorKind::TimedOut
    ) {
        return false;
    }
    !matches!(
        err.raw_os_error(),
        Some(libc::EMFILE | libc::ENFILE | libc::ENOBUFS | libc::ENOMEM | libc::EPROTO)
    )
}

fn writer_for_binding(st: &RelayState, binding: &ApprovalBinding) -> Option<SessionWriter> {
    let rt = match st.runtime.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    rt.writer_for(&binding.session_id, binding.generation)
}

/// Appends `approval.resolved`, broadcasts it, then rewrites `state.json`.
fn record_resolution(
    state: &SharedRelay,
    pending: &PendingApproval,
    decision: Decision,
    resolved_by: ResolvedBy,
    peer_pid: Option<u32>,
) {
    record_resolution_with(state, pending, decision, resolved_by, peer_pid, None);
}

/// An approval taken off the queue whose resolution is not recorded yet. If the task
/// holding it is cancelled first (shutdown aborts connection and background tasks while an
/// ack is awaited), dropping it records the item `child_exit` with its unchosen answer
/// (deny, or `none` for a hook item), as shutdown records every other item: the answer may already have reached the child, which shutdown kills.
/// So every item that leaves the queue gets exactly one `approval.resolved` (Linear
/// CAM-2844). `settle` hands the item back for the normal record.
struct ClaimedApproval {
    state: SharedRelay,
    pending: Option<PendingApproval>,
}

impl ClaimedApproval {
    fn new(state: &SharedRelay, pending: PendingApproval) -> Self {
        Self {
            state: Arc::clone(state),
            pending: Some(pending),
        }
    }

    fn settle(mut self) -> PendingApproval {
        self.pending.take().expect("a claim is settled once")
    }
}

impl std::ops::Deref for ClaimedApproval {
    type Target = PendingApproval;
    fn deref(&self) -> &PendingApproval {
        self.pending.as_ref().expect("a claim is settled once")
    }
}

impl Drop for ClaimedApproval {
    fn drop(&mut self) {
        if let Some(p) = self.pending.take() {
            crate::relay_log!(
                "[astrolabe-relay] approval task stopped before its resolution was recorded; recording child_exit. ApprovalId: {}, SessionId: {}",
                log_text(&p.item.id),
                p.item.session_id
            );
            record_resolution(&self.state, &p, p.unchosen(), ResolvedBy::ChildExit, None);
        }
    }
}

/// `record_resolution` for an operator answer: `option_id` is the option the Approve named.
/// The event then carries it, and on an allow the scope that option gives (its own scope,
/// `once` when it lists none, as `egress_operator_response` and harness frames use).
fn record_resolution_with(
    state: &SharedRelay,
    pending: &PendingApproval,
    decision: Decision,
    resolved_by: ResolvedBy,
    peer_pid: Option<u32>,
    option_id: Option<&str>,
) {
    let listed = option_id.and_then(|o| pending.item.options.iter().find(|x| x.id == o));
    let scope = listed
        .filter(|_| decision == Decision::Allow)
        .map(|o| o.scope.unwrap_or(ApprovalScope::Once));
    let ev = RelayEvent::ApprovalResolved {
        id: pending.item.id.clone(),
        decision: decision.as_str().into(),
        resolved_by,
        session_id: pending.item.session_id.clone(),
        harness: pending.item.harness,
        peer_pid,
        option_id: listed.map(|o| o.id.clone()),
        scope,
    };
    emit_event(state, &pending.item.session_id, ev);
    {
        let mut st = lock(state);
        // An answered approval unblocks the turn once nothing else for the session is
        // pending; a child that exited is recorded by `Ended`. Set before the write, so
        // `state.json` never shows an answered session as still blocked.
        if resolved_by != ResolvedBy::ChildExit
            && !st.approvals.has_pending_for(&pending.item.session_id)
        {
            st.sessions
                .observe(&pending.item.session_id, Observed::ApprovalsCleared);
        }
        st.write_state_file();
    }
    crate::relay_log!(
        "[astrolabe-relay] approval resolved. ApprovalId: {}, SessionId: {}, Decision: {}, ResolvedBy: {resolved_by:?}, PeerPid: {peer_pid:?}",
        log_text(&pending.item.id),
        pending.item.session_id,
        decision.as_str()
    );
}

// ---------------------------------------------------------------------------------------
// Approval lifecycle
// ---------------------------------------------------------------------------------------

async fn run_notice_loop(mut rx: mpsc::UnboundedReceiver<RuntimeNotice>, state: SharedRelay) {
    while let Some(notice) = rx.recv().await {
        match notice {
            RuntimeNotice::Approval {
                binding,
                event,
                harness_timeout_ms,
                cwd,
                last_lines,
            } => enqueue_harness_approval(
                &state,
                *binding,
                *event,
                harness_timeout_ms,
                ApprovalContext { cwd, last_lines },
            ),
            RuntimeNotice::Withdrawn {
                session_id,
                generation,
                harness_request_id,
            } => {
                let withdrawn =
                    lock(&state)
                        .approvals
                        .withdraw(&session_id, generation, &harness_request_id);
                // Nothing is written: the child ignores an answer to a request it withdrew. Not a
                // deny: a hook or another client may have answered it, and the tool ran.
                if let Some(p) = withdrawn {
                    record_resolution(&state, &p, Decision::None, ResolvedBy::RequesterGone, None);
                }
            }
            RuntimeNotice::Ended {
                session_id,
                generation,
            } => {
                let drained = lock(&state)
                    .approvals
                    .drain_generation(&session_id, generation);
                for p in &drained {
                    record_resolution(&state, p, Decision::Deny, ResolvedBy::ChildExit, None);
                }
                end_child_network(&state, &(session_id.clone(), generation));
                let mut st = lock(&state);
                if is_current_child(&st, &session_id, generation, true) {
                    st.sessions.observe(&session_id, Observed::Gone);
                    st.write_state_file();
                }
            }
            RuntimeNotice::State {
                session_id,
                generation,
                state: next,
            } => {
                let mut st = lock(&state);
                if is_current_child(&st, &session_id, generation, false) {
                    st.sessions.observe(&session_id, Observed::Reported(next));
                    st.write_state_file();
                }
            }
            RuntimeNotice::ModeRefused {
                session_id,
                generation,
            } => {
                let mut st = lock(&state);
                if is_current_child(&st, &session_id, generation, false) {
                    st.sessions.forget_ask(&session_id);
                }
            }
            RuntimeNotice::Settings {
                session_id,
                generation,
                settings,
            } => {
                let mut st = lock(&state);
                if is_current_child(&st, &session_id, generation, false)
                    && st.sessions.child_settings(&session_id, settings)
                {
                    st.write_state_file();
                }
            }
            RuntimeNotice::Identity {
                session_id,
                generation,
                identity,
            } => {
                let mut st = lock(&state);
                if is_current_child(&st, &session_id, generation, false)
                    && st.sessions.set_identity(&session_id, identity)
                {
                    st.write_state_file();
                }
            }
        }
    }
}

/// One child life ended: its grants go, later grants for it are refused, and every egress
/// ask the relay attributed to it is denied as `child_exit` (the requester was that child).
/// Under the state lock the ledger is updated and the items removed with their waiters;
/// the denies are sent and recorded after.
fn end_child_network(state: &SharedRelay, key: &ChildKey) {
    let ended: Vec<(PendingApproval, Option<EgressWaiter>)> = {
        let mut st = lock(state);
        st.network.end(key);
        let registry_ids: HashSet<String> = st
            .sessions
            .list()
            .into_iter()
            .map(|s| s.session_id)
            .collect();
        st.network
            .prune(&registry_ids.iter().map(String::as_str).collect());
        let ids: Vec<String> = st
            .egress_waiters
            .iter()
            .filter(|(_, w)| w.attribution.as_ref() == Some(key))
            .map(|(id, _)| id.clone())
            .collect();
        let out = ids
            .into_iter()
            .filter_map(|id| {
                let pending = st.approvals.remove(&id)?;
                Some((pending, st.egress_waiters.remove(&id)))
            })
            .collect();
        st.write_state_file();
        out
    };
    for (pending, waiter) in ended {
        if let Some(w) = waiter {
            w.answer_unchosen();
        }
        record_resolution(state, &pending, Decision::Deny, ResolvedBy::ChildExit, None);
    }
}

/// True when `generation` is the child serving `session_id` now: a notice from a replaced
/// child must not overwrite the record of the current one. With no child in the runtime
/// (killed by a handoff or shutdown), only an `Ended` notice counts (`missing_is_current`);
/// a State or Identity notice already queued from the killed child is dropped.
/// `ensure_session` inserts the child under the runtime lock before any notice from it can
/// be read here, so a new child is never missing.
/// The caller keeps the state lock while it writes: a replacement's settings are read and its
/// asks recorded under that lock.
fn is_current_child(
    st: &RelayState,
    session_id: &str,
    generation: u64,
    missing_is_current: bool,
) -> bool {
    let current = lock_runtime(&st.runtime).generation_of(session_id);
    match current {
        Some(g) => g == generation,
        None => missing_is_current,
    }
}

/// What a harness approval's card shows beside the request: where the child runs and what
/// it last said. Display only; neither is compared by `shown`.
#[derive(Debug, Clone, Default)]
struct ApprovalContext {
    cwd: String,
    last_lines: Vec<String>,
}

fn enqueue_harness_approval(
    state: &SharedRelay,
    mut binding: ApprovalBinding,
    mut event: RelayEvent,
    harness_timeout_ms: Option<u64>,
    context: ApprovalContext,
) {
    let RelayEvent::ApprovalRequest {
        id,
        session_id,
        harness,
        kind,
        title,
        detail,
        options,
        awake_ttl_ms,
        provenance,
    } = &mut event
    else {
        crate::relay_log!("[astrolabe-relay] runtime sent a non-approval event as an approval; ignored");
        return;
    };
    let sid = session_id.clone();
    let mut st = lock(state);
    let questions = std::mem::take(&mut binding.questions);
    let asks = st.question_cards && !questions.is_empty();
    if asks {
        *title = questions[0].question.clone();
        detail.clear();
        options.clear();
        binding.ask(questions);
    }
    // A session handed off to a terminal, or any session once the relay is stopping, raises
    // nothing here. Its child is answered with a deny at once, so a child that is still
    // running (it is being killed) fails closed instead of waiting on an answer that never
    // comes, and nothing is queued after shutdown's drain.
    let in_terminal = st
        .sessions
        .get(&sid)
        .is_some_and(|s| s.mode == SessionMode::Terminal);
    if in_terminal || st.stopping {
        let writer = writer_for_binding(&st, &binding);
        let queued = queue_frame(deny_frame(writer, &binding)).map(|_| ());
        let why = if in_terminal {
            "from a session handed off to a terminal"
        } else {
            "during relay shutdown"
        };
        crate::relay_log!(
            "[astrolabe-relay] approval request {why}; denied without queueing. SessionId: {sid}, HarnessRequestId: {}, DenyQueued: {queued:?}",
            log_text(&binding.harness_request_id)
        );
        return;
    }
    let ttl = approval_ttl(*awake_ttl_ms, harness_timeout_ms, st.approval_ttl_override);
    {
        let item = NeedsYouItem {
            id: String::new(),
            space_id: provenance.space_id.clone(),
            session_id: session_id.clone(),
            session_attributed: true,
            claimed_session_id: None,
            harness: (*harness).into(),
            kind: *kind,
            title: title.clone(),
            detail: detail.clone(),
            options: options.clone(),
            remaining_awake_ms: ttl.as_millis() as u64,
            cwd: Some(context.cwd).filter(|c| !c.is_empty()),
            last_lines: context.last_lines,
            hook: None,
        };
        let harness_request_id = binding.harness_request_id.clone();
        match st
            .approvals
            .enqueue(item, Some(binding), ttl, Instant::now())
        {
            Ok(minted) => {
                *id = minted;
                *awake_ttl_ms = ttl.as_millis() as u64;
            }
            Err(dup) => {
                crate::relay_log!(
                    "[astrolabe-relay] refusing duplicate approval request. SessionId: {session_id}, HarnessRequestId: {}, PendingId: {}",
                    log_text(&harness_request_id),
                    dup.existing_id
                );
                return;
            }
        }
    }
    if asks {
        // Says only that one waits, as `approval.request` does for a client that answers from
        // `state.json`, where the choices are.
        event = RelayEvent::FormRequest {
            id: id.clone(),
            session_id: sid.clone(),
            harness: *harness,
            title: title.clone(),
            input_kind: astrolabe_protocol::FORM_QUESTION.into(),
            placeholder: None,
            schema: None,
            awake_ttl_ms: *awake_ttl_ms,
        };
    }
    st.sessions.observe(&sid, Observed::ApprovalAsked);
    st.write_state_file();
    // Logged and broadcast while the state lock is still held: an Approve needs that lock
    // to claim the item, so approval.request always precedes its approval.resolved.
    emit_event_locked(&st, &sid, event);
    st.approval_wake.notify_one();
}

/// One expiry pass: removes every expired item, writes its deny (harness frame or egress
/// waiter), and records `timeout`. This is the only place approvals expire.
pub async fn approval_tick(state: &SharedRelay) {
    let swept: Vec<(PendingApproval, Option<SessionWriter>, Option<EgressWaiter>)> = {
        let mut st = lock(state);
        let swept = st.approvals.sweep_expired(Instant::now());
        swept
            .into_iter()
            .map(|p| {
                let writer = p.binding.as_ref().and_then(|b| writer_for_binding(&st, b));
                let waiter = if p.binding.is_none() {
                    st.egress_waiters.remove(&p.item.id)
                } else {
                    None
                };
                (p, writer, waiter)
            })
            .collect()
    };
    // Wrapped once the state lock is released: a guard dropped while it is held would
    // deadlock recording itself.
    let expired: Vec<(ClaimedApproval, Option<SessionWriter>, Option<EgressWaiter>)> = swept
        .into_iter()
        .map(|(p, w, waiter)| (ClaimedApproval::new(state, p), w, waiter))
        .collect();
    if expired.is_empty() {
        return;
    }
    let frames: Vec<OutFrame> = expired
        .iter()
        .filter_map(|(p, w, _)| p.binding.as_ref().map(|b| deny_frame(w.clone(), b)))
        .collect();
    let mut results = write_frames(frames, OPERATOR_WRITE_ACK_TIMEOUT)
        .await
        .into_iter();
    for (claimed, _, waiter) in expired {
        let p = claimed.settle();
        if p.binding.is_some() {
            if let Some(Err(e)) = results.next() {
                crate::relay_log!(
                    "[astrolabe-relay] timeout deny frame not delivered. ApprovalId: {}, SessionId: {}, Error: {e}",
                    log_text(&p.item.id),
                    p.item.session_id
                );
            }
        } else if let Some(w) = waiter
            && !w.answer_unchosen()
        {
            crate::relay_log!(
                "[astrolabe-relay] requester gone at timeout. ApprovalId: {}",
                log_text(&p.item.id)
            );
        }
        record_resolution(state, &p, p.unchosen(), ResolvedBy::Timeout, None);
    }
}

async fn run_approval_ticker(state: SharedRelay) {
    loop {
        approval_tick(&state).await;
        let (wake, delay) = {
            let st = lock(&state);
            let delay = st
                .approvals
                .next_expiry(Instant::now())
                .map(|d| d.min(APPROVAL_TICK_PENDING))
                .unwrap_or(APPROVAL_TICK_IDLE);
            (Arc::clone(&st.approval_wake), delay)
        };
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = wake.notified() => {}
        }
    }
}

/// Denies and removes the pending approvals of `session_id` (or of every session), writing a
/// best-effort deny frame to each child before it is killed or handed off. Records
/// `child_exit`. Returns how many it drained.
pub async fn deny_and_drain(
    state: &SharedRelay,
    session_id: Option<&str>,
    peer_pid: Option<u32>,
) -> usize {
    let drained: Vec<(PendingApproval, Option<SessionWriter>)> = {
        let mut st = lock(state);
        let items = match session_id {
            Some(sid) => st.approvals.drain_session(sid),
            None => st.approvals.drain_all_bound(),
        };
        items
            .into_iter()
            .map(|p| {
                let w = p.binding.as_ref().and_then(|b| writer_for_binding(&st, b));
                (p, w)
            })
            .collect()
    };
    let frames: Vec<OutFrame> = drained
        .iter()
        .filter_map(|(p, w)| p.binding.as_ref().map(|b| deny_frame(w.clone(), b)))
        .collect();
    let results = write_frames(frames, DRAIN_WRITE_BUDGET).await;
    for ((p, _), res) in drained.iter().zip(results) {
        if let Err(e) = res {
            crate::relay_log!(
                "[astrolabe-relay] best-effort deny before kill/handoff not delivered. ApprovalId: {}, SessionId: {}, Error: {e}",
                log_text(&p.item.id),
                p.item.session_id
            );
        }
        record_resolution(state, p, Decision::Deny, ResolvedBy::ChildExit, peer_pid);
    }
    drained.len()
}

/// Operator handoff of `session_id` to a terminal. Marks the session `Terminal` under the
/// state lock, so from then on its prompts are refused and its approval requests dropped;
/// then denies its pending approvals as `child_exit` (the deny frames reach the still-live
/// child) and kills its relay child. Returns the argv and folder the terminal runs.
pub async fn handoff_to_terminal(
    state: &SharedRelay,
    session_id: &str,
    peer_pid: Option<u32>,
) -> Result<TerminalHandoffSpec, RelayError> {
    let started = Instant::now();
    let spec = lock(state)
        .sessions
        .handoff_to_terminal(session_id, "pending".into())?;
    let drained = deny_and_drain(state, Some(session_id), peer_pid).await;
    let runtime = Arc::clone(&lock(state).runtime);
    let (killed, claude_config_dir) = {
        let mut rt = lock_runtime(&runtime);
        (rt.kill_session(session_id), rt.claude_config_dir())
    };
    let session_meta = {
        let mut st = lock(state);
        st.sessions.observe(session_id, Observed::Gone);
        let offset = st
            .sessions
            .get(session_id)
            .and_then(|s| backfill::resolve_transcript_path(s, claude_config_dir.as_deref()))
            .and_then(|p| backfill::snapshot_offset(&p));
        st.sessions.set_terminal_handoff_offset(session_id, offset);
        st.write_state_file();
        st.sessions.get(session_id).cloned()
    };
    let elapsed_ms = started.elapsed().as_millis() as u64;
    emit_event(
        state,
        session_id,
        RelayEvent::HandoffState {
            session_id: session_id.to_string(),
            target: "terminal".into(),
            phase: "completed".into(),
            elapsed_ms: Some(elapsed_ms),
        },
    );
    if let Some(sess) = session_meta {
        emit_event(
            state,
            session_id,
            RelayEvent::SessionState {
                session_id: session_id.to_string(),
                harness: sess.harness,
                mode: SessionMode::Terminal,
                status: SessionStatus::Idle,
                model: sess.model,
                cwd: sess.cwd.display().to_string(),
                worktree: None,
                thread_child: false,
            },
        );
    }
    crate::relay_log!(
        "[astrolabe-relay] session handed off to a terminal. SessionId: {session_id}, ChildKilled: {killed}, ApprovalsDenied: {drained}, PeerPid: {peer_pid:?}"
    );
    Ok(spec)
}

/// Hands `session_id` back from a terminal to Rich UI, emitting `handoff.state` and
/// `session.state`. When `eager_resume` is true (used by `session.sock`), spawns/resumes the
/// harness child immediately so the UI pane is live without waiting for the next prompt.
pub async fn handoff_to_ui(
    state: &SharedRelay,
    session_id: &str,
    eager_resume: bool,
) -> Result<TrackedSession, RelayError> {
    let started = Instant::now();
    let (sess, runtime, events_tx, log, fallback_seq, blocked) = {
        let mut st = lock(state);
        let sess = st.sessions.handoff_to_ui(session_id, std::process::id())?;
        st.write_state_file();
        (
            sess,
            Arc::clone(&st.runtime),
            st.events_tx.clone(),
            st.event_log.clone(),
            Arc::clone(&st.fallback_seq),
            Arc::clone(&st.blocked_pids),
        )
    };
    // Backfill any turns written to the harness transcript while the session ran in a terminal,
    // emitting them BEFORE `HandoffState { target: "ui", phase: "ready" }`.
    // Only run backfill when `terminal_handoff_offset` is `Some` so an idempotent repeat
    // `handoff_to_ui` never replays the entire transcript from byte 0.
    let claude_config_dir = lock_runtime(&runtime).claude_config_dir();
    if let Some(since_offset) = sess.terminal_handoff_offset {
        if let Some(transcript_path) =
            backfill::resolve_transcript_path(&sess, claude_config_dir.as_deref())
        {
            let harness = sess.harness;
            let sid = session_id.to_string();
            let plan = lock(state)
                .event_log
                .as_ref()
                .map(|l| l.lock().unwrap_or_else(|p| p.into_inner()).last_plan(&sid))
                .unwrap_or_default();
            let events = tokio::task::spawn_blocking(move || {
                backfill::read_backfill_events(harness, &sid, &transcript_path, since_offset, plan)
            })
            .await
            .unwrap_or_default();
            for ev in events {
                emit_event(state, session_id, ev);
            }
        }
        // Clear watermark immediately after emitting backfilled turns (BEFORE `ensure_session`)
        // so a failed resume retry cannot emit duplicate backfilled events.
        let mut st = lock(state);
        st.sessions.set_terminal_handoff_offset(session_id, None);
        st.write_state_file();
    }
    if eager_resume {
        let (default_cwd, allowed_roots, allowed_folders) = {
            let st = lock(state);
            (st.default_cwd.clone(), st.allowed_roots.clone(), st.allowed_folders.clone())
        };
        // SAFETY: geteuid has no preconditions and cannot fail.
        let euid = unsafe { libc::geteuid() };
        if let Err(e) =
            crate::start_policy::check_folder(&sess.cwd, &default_cwd, &allowed_roots, &allowed_folders, euid)
        {
            crate::relay_log!(
                "[astrolabe-relay] handoff_to_ui respawn refused by folder policy. SessionId: {session_id}, Reason: {}",
                log_text(&e.message)
            );
            {
                let mut st = lock(state);
                st.sessions.observe(session_id, Observed::Gone);
                st.write_state_file();
            }
            emit_event(
                state,
                session_id,
                RelayEvent::HandoffState {
                    session_id: session_id.to_string(),
                    target: "ui".into(),
                    phase: "failed".into(),
                    elapsed_ms: Some(started.elapsed().as_millis() as u64),
                },
            );
            return Err(RelayError::new(
                ErrorCode::StartRefused,
                format!("handoff_to_ui: {e}"),
            ));
        }
        emit_event(
            state,
            session_id,
            RelayEvent::HandoffState {
                session_id: session_id.to_string(),
                target: "ui".into(),
                phase: "resuming".into(),
                elapsed_ms: None,
            },
        );
        let mut plan = spawn_plan_for(state, &runtime, session_id).await;
        let spawn_res = {
            let st = lock(state);
            if st
                .sessions
                .get(session_id)
                .is_some_and(|s| s.mode == SessionMode::Terminal)
            {
                Err(format!(
                    "session {session_id} was handed back to terminal during resume"
                ))
            } else if st.stopping {
                // Shutdown's `kill_all` may already have run: start no child (CAM-2823).
                Err(format!("session {session_id} not resumed: the relay is stopping"))
            } else {
                refresh_settings(&st, session_id, &mut plan);
                let mut rt = lock_runtime(&runtime);
                rt.ensure_session(
                    session_id,
                    sess.cwd.clone(),
                    plan,
                    events_tx,
                    log,
                    fallback_seq,
                    blocked,
                )
                .map(|_| ())
                .map_err(|e| format!("failed to resume session {session_id}: {e}"))
            }
        };
        if let Err(e) = spawn_res {
            {
                let mut st = lock(state);
                st.sessions.observe(session_id, Observed::Gone);
                st.write_state_file();
            }
            emit_event(
                state,
                session_id,
                RelayEvent::HandoffState {
                    session_id: session_id.to_string(),
                    target: "ui".into(),
                    phase: "failed".into(),
                    elapsed_ms: Some(started.elapsed().as_millis() as u64),
                },
            );
            return Err(e.into());
        }
        #[cfg(any(test, feature = "test-seams"))]
        post_spawn_barrier(state).await;
        {
            // Only a session still `Exited` (or `Starting`) becomes `Idle`: a report the new
            // child already made stands (`phase::next_state`).
            let mut st = lock(state);
            st.sessions
                .observe(session_id, Observed::Spawned { after_handoff: true });
            st.write_state_file();
        }
    }
    emit_event(
        state,
        session_id,
        RelayEvent::HandoffState {
            session_id: session_id.to_string(),
            target: "ui".into(),
            phase: "ready".into(),
            elapsed_ms: Some(started.elapsed().as_millis() as u64),
        },
    );
    emit_event(
        state,
        session_id,
        RelayEvent::SessionState {
            session_id: session_id.to_string(),
            harness: sess.harness,
            mode: SessionMode::Ui,
            status: SessionStatus::Idle,
            model: sess.model.clone(),
            cwd: sess.cwd.display().to_string(),
            worktree: None,
            thread_child: false,
        },
    );
    Ok(sess)
}

/// Writes `state.json` after a stop and, when a child was `killed`, tells its chats it is
/// idle: that child reports nothing more, so the log would end on `working`, and a chat
/// opened later replays it and would show the agent busy for good.
fn show_stopped(state: &SharedRelay, session_id: &str, killed: bool) {
    let runtime = Arc::clone(&lock(state).runtime);
    let mut st = lock(state);
    st.write_state_file();
    // A message sent since the kill may have started the next child: its reports stand.
    if !killed || lock_runtime(&runtime).is_live(session_id) {
        return;
    }
    let Some(sess) = st.sessions.get(session_id).cloned() else {
        return;
    };
    emit_event_locked(
        &st,
        session_id,
        RelayEvent::SessionState {
            session_id: session_id.to_string(),
            harness: sess.harness,
            mode: sess.mode,
            status: SessionStatus::Idle,
            model: sess.model,
            cwd: sess.cwd.display().to_string(),
            worktree: None,
            thread_child: false,
        },
    );
}

/// Drains pending approvals and stops `session_id`'s live child (used by `session.sock` `stop`).
pub async fn stop_session(state: &SharedRelay, session_id: &str, peer_pid: Option<u32>) -> bool {
    deny_and_drain(state, Some(session_id), peer_pid).await;
    let runtime = Arc::clone(&lock(state).runtime);
    let killed = lock_runtime(&runtime).kill_session(session_id);
    show_stopped(state, session_id, killed);
    killed
}

/// Handles a `session.sock` `send` request: validates the session id and mode, emits a
/// `user.message` event with any caller-supplied `client_id` for optimistic reconciliation,
/// and dispatches `ClientCommand::PromptSend`.
pub async fn handle_session_send(
    state: &SharedRelay,
    session_id: &str,
    text: String,
    behavior: Option<String>,
    client_id: Option<String>,
) -> Result<serde_json::Value, RelayError> {
    if !is_valid_session_id(session_id) {
        return Err(RelayError::new(
            ErrorCode::NoSession,
            format!("invalid session_id: {}", log_text(session_id)),
        ));
    }
    let message_id = client_id
        .clone()
        .unwrap_or_else(|| format!("usr-{}", now_ms()));
    let queued = matches!(behavior.as_deref(), Some("followUp" | "follow_up"));
    let user_msg = RelayEvent::UserMessage {
        session_id: session_id.to_string(),
        message_id: message_id.clone(),
        text: text.clone(),
        client_id,
        queued: Some(queued),
    };
    dispatch_client_command(
        state,
        ClientCommand::PromptSend {
            session_id: session_id.to_string(),
            text,
            behavior,
        },
        Some(user_msg),
    )
    .await?;
    Ok(serde_json::json!({
        "sessionId": session_id,
        "messageId": message_id,
    }))
}

/// Relay shutdown: deny every pending harness approval and every pending egress ask, answer
/// every hook item "no decision", clear the grant ledger, kill every child, then write
/// `state.json` once more, so a stopped relay
/// shows no pending item, no grant, and no live session.
pub async fn shutdown(state: &SharedRelay) -> usize {
    // Set first: from here no harness approval, egress ask or hook item is queued, so nothing can land
    // after the drains below and outlive the final write unresolved.
    lock(state).stopping = true;
    let drained = deny_and_drain(state, None, None).await;
    let egress: Vec<(PendingApproval, Option<EgressWaiter>)> = {
        let mut st = lock(state);
        let items = st.approvals.drain_egress();
        items
            .into_iter()
            .map(|p| {
                let waiter = st.egress_waiters.remove(&p.item.id);
                (p, waiter)
            })
            .collect()
    };
    let egress_denied = egress.len();
    for (pending, waiter) in egress {
        if let Some(w) = waiter {
            w.answer_unchosen();
        }
        record_resolution(
            state,
            &pending,
            pending.unchosen(),
            ResolvedBy::ChildExit,
            None,
        );
    }
    crate::relay_log!(
        "[astrolabe-relay] shutdown: resolved {drained} harness approval(s) and {egress_denied} egress or hook ask(s) as child_exit"
    );
    let runtime = Arc::clone(&lock(state).runtime);
    let (killed, reaped) = {
        let mut rt = lock_runtime(&runtime);
        let reaped = rt.reaped_flags();
        (rt.kill_all(), reaped)
    };
    // The final state.json says no session is live and none holds a grant: wait (bounded)
    // until every killed child is really gone, so that is true when it is written.
    let deadline = Instant::now() + crate::runtime::CHILD_REAP_TIMEOUT + Duration::from_millis(500);
    while !reaped
        .iter()
        .all(|r| r.load(std::sync::atomic::Ordering::SeqCst))
    {
        if Instant::now() >= deadline {
            let left = reaped
                .iter()
                .filter(|r| !r.load(std::sync::atomic::Ordering::SeqCst))
                .count();
            crate::relay_log!(
                "[astrolabe-relay] shutdown: {left} session child(ren) not confirmed reaped; state.json may show them stopped early"
            );
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    {
        let mut st = lock(state);
        st.network.clear_all();
        st.write_state_file();
        if let Some(path) = &st.session_sock_path {
            let _ = std::fs::remove_file(path);
        }
        // Streamed deltas still waiting in the event log's buffer go to disk now.
        mark_event_log_clean(&st);
    }
    // Wait, bounded, for the last write (the one that says nothing is live) to reach disk;
    // the writer threads retry a failed one meanwhile.
    let flushing = Arc::clone(state);
    let flushed = tokio::task::spawn_blocking(move || flush_writes(&flushing, SHUTDOWN_FLUSH))
        .await
        .unwrap_or(false);
    if !flushed {
        crate::relay_log!(
            "[astrolabe-relay] shutdown: state.json or sessions.json still not written after {SHUTDOWN_FLUSH:?}"
        );
    }
    killed
}

/// Writes the event log's waiting deltas and its clean-stop marker
/// ([`EventLog::mark_clean`]). [`shutdown`] calls it, and the relay again once its tasks
/// have stopped, since an approval task aborted after shutdown still records its end.
pub fn mark_event_log_clean(st: &RelayState) {
    if let Some(log) = &st.event_log
        && let Err(e) = lock_log(log).mark_clean()
    {
        crate::relay_log!("[astrolabe-relay] shutdown: event log not flushed. Error: {e}");
    }
}

/// How long shutdown waits for the last state writes to reach disk.
const SHUTDOWN_FLUSH: Duration = Duration::from_secs(1);

// ---------------------------------------------------------------------------------------
// Session commands (HTTP/WS -> runtime)
// ---------------------------------------------------------------------------------------

fn lock_runtime(runtime: &Mutex<SessionRuntime>) -> MutexGuard<'_, SessionRuntime> {
    match runtime.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Turns the warm Pi pool on, once, when the config allows it and the relay is not stopping,
/// and wakes the maintainer to fill it. Called at start when `sessions.json` has a Pi row and
/// before every Pi spawn, so a relay that never runs Pi never spawns a warm process.
pub fn want_warm_pi_pool(st: &RelayState) {
    if !st.warm_pi_pool || st.stopping {
        return;
    }
    if lock_runtime(&st.runtime).enable_warm_pool() {
        st.pool_wake.notify_one();
    }
}

/// Keeps one warm `pi --mode rpc` process ready: fills the pool at start and refills it
/// after a handoff consumed it. A failed spawn, a dead process, or a failed switch backs the
/// next attempt off (see `pool::refill_backoff`) rather than respawning every tick.
/// Sleeps until the exact `WARM_IDLE_TTL` / `retry_at` deadline or a `pool_wake` notice
/// instead of polling at 1 Hz when idle.
async fn run_pool_maintainer(state: SharedRelay) {
    let (runtime, cwd, blocked, pool_wake) = {
        let st = lock(&state);
        (
            Arc::clone(&st.runtime),
            st.default_cwd.clone(),
            Arc::clone(&st.blocked_pids),
            Arc::clone(&st.pool_wake),
        )
    };
    loop {
        let now = Instant::now();
        let (bin, wake_delay) = {
            let mut rt = lock_runtime(&runtime);
            rt.pool_mut().sweep(now);
            if rt.pool().wants_refill(now) {
                rt.pool_mut().begin_refill();
                (Some(rt.pi_bin()), None)
            } else {
                (None, rt.pool().next_wake_delay(now))
            }
        };
        if let Some(bin) = bin {
            let mut res = crate::pool::spawn_warm_pi(&bin, &cwd).await;
            if let Ok(wp) = res.as_mut() {
                wp.block_pid(&blocked);
            }
            let delay = {
                let mut rt = lock_runtime(&runtime);
                let after = Instant::now();
                rt.pool_mut().finish_refill(res, after);
                rt.pool().next_wake_delay(after)
            };
            match delay {
                Some(d) if d.is_zero() => continue,
                Some(d) => {
                    tokio::select! {
                        () = pool_wake.notified() => {}
                        () = tokio::time::sleep(d) => {}
                    }
                }
                None => pool_wake.notified().await,
            }
            continue;
        }
        match wake_delay {
            Some(d) if d.is_zero() => continue,
            Some(d) => {
                tokio::select! {
                    () = pool_wake.notified() => {}
                    () = tokio::time::sleep(d) => {}
                }
            }
            None => pool_wake.notified().await,
        }
    }
}

/// Before a Pi session's child is spawned: if the session file is known and the pool holds a
/// warm process, switch it to that file (outside the runtime lock, since it waits on Pi).
/// A miss or a failed switch is logged with its reason and the caller spawns cold.
async fn plan_spawn(
    state: &SharedRelay,
    runtime: &Arc<Mutex<SessionRuntime>>,
    cmd: &ClientCommand,
) -> SpawnPlan {
    let ClientCommand::PromptSend { session_id, .. } = cmd else {
        return SpawnPlan::default();
    };
    spawn_plan_for(state, runtime, session_id).await
}

/// The spawn plan for `session_id`: its model, permission mode, and validated remote session
/// id from the registry, and for a Pi session with a known session file (and matching cwd), a
/// warm process already switched to that file.
async fn spawn_plan_for(
    state: &SharedRelay,
    runtime: &Arc<Mutex<SessionRuntime>>,
    session_id: &str,
) -> SpawnPlan {
    let (session_file, harness_session_id, model, permission_mode, effort, preset, space, session_cwd) = {
        let st = lock(state);
        match st.sessions.get(session_id) {
            Some(s) => (
                s.session_file.clone(),
                s.harness_session_id
                    .clone()
                    .filter(|id| crate::sessions::filter_harness_session_id(s.harness, id)),
                s.model.clone(),
                s.permission_mode.clone(),
                s.effort.clone(),
                s.preset.clone(),
                s.space.clone(),
                s.cwd.clone(),
            ),
            None => (None, None, None, None, None, None, None, st.default_cwd.clone()),
        }
    };
    let mut plan = SpawnPlan {
        session_file: session_file.clone(),
        harness_session_id,
        model,
        permission_mode,
        effort,
        preset,
        space,
        ..SpawnPlan::default()
    };
    if SessionRuntime::infer_harness(session_id) != HarnessKind::Pi {
        return plan;
    }
    // The first Pi spawn of this relay runs cold; it turns the pool on for the next one.
    want_warm_pi_pool(&lock(state));
    // A row the start policy refuses never takes the warm process: `ensure_session` refuses
    // it anyway, and the warm process would be spent switching to it.
    if let Err(e) = crate::start_policy::check_start(
        HarnessKind::Pi,
        plan.model.as_deref(),
        plan.permission_mode.as_deref(),
    ) {
        plan.cold_reason = Some(format!("start policy: {e}"));
        return plan;
    }
    let miss = |reason: String| {
        crate::relay_log!(
            "[astrolabe-relay] warm pi not used; spawning cold. SessionId: {session_id}, Reason: {reason}"
        );
        Some(reason)
    };
    // Decide under the lock, then release it before waiting on Pi.
    let (path, mut wp) = {
        let mut rt = lock_runtime(runtime);
        if rt.is_live(session_id) {
            return plan;
        }
        let Some(path) = session_file else {
            drop(rt);
            plan.cold_reason = miss("session has no session file".into());
            return plan;
        };
        if plan.model.is_some() {
            drop(rt);
            plan.cold_reason = miss("session asks for a model; the warm process has none".into());
            return plan;
        }
        if let Some(warm_cwd) = rt.pool().warm_cwd() {
            let warm_canon =
                std::fs::canonicalize(warm_cwd).unwrap_or_else(|_| warm_cwd.to_path_buf());
            let session_canon =
                std::fs::canonicalize(&session_cwd).unwrap_or_else(|_| session_cwd.clone());
            if warm_canon != session_canon {
                let msg = format!(
                    "warm process cwd ({}) does not match session cwd ({})",
                    warm_cwd.display(),
                    session_cwd.display()
                );
                drop(rt);
                plan.cold_reason = miss(msg);
                return plan;
            }
        }
        match rt.pool_mut().take(Instant::now()) {
            Ok(wp) => (path, wp),
            Err(reason) => {
                drop(rt);
                lock(state).pool_wake.notify_one();
                plan.cold_reason = miss(reason);
                return plan;
            }
        }
    };
    match wp.switch_session(&path, crate::pool::SWITCH_TIMEOUT).await {
        Ok(()) => {
            lock_runtime(runtime).pool_mut().note_success();
            lock(state).pool_wake.notify_one();
            plan.warm = Some(wp);
        }
        Err(reason) => {
            // `wp` is dropped at the end of this arm, which kills the process that failed.
            lock_runtime(runtime)
                .pool_mut()
                .note_failure(Instant::now());
            lock(state).pool_wake.notify_one();
            plan.cold_reason = miss(reason);
        }
    }
    plan
}

pub async fn handle_client_command(state: &SharedRelay, cmd: ClientCommand) {
    let _ = dispatch_client_command(state, cmd, None).await;
}

async fn dispatch_client_command(
    state: &SharedRelay,
    cmd: ClientCommand,
    pre_write_event: Option<RelayEvent>,
) -> Result<(), RelayError> {
    if let Some(sid) = command_session_id(&cmd).filter(|sid| !is_valid_session_id(sid)) {
        let msg = format!(
            "command refused: session id must be 1-{SESSION_ID_MAX} letters, digits, '-' or '_', and not {}",
            astrolabe_protocol::UNATTRIBUTED_SESSION_ID
        );
        crate::relay_log!("[astrolabe-relay] {msg}. SessionId: {sid:?}");
        return Err(RelayError::new(ErrorCode::NoSession, msg));
    }
    let (runtime, default_cwd, events_tx, log, fallback_seq, blocked) = {
        let mut st = lock(state);
        st.last_activity = Instant::now();
        (
            Arc::clone(&st.runtime),
            st.default_cwd.clone(),
            st.events_tx.clone(),
            st.event_log.clone(),
            Arc::clone(&st.fallback_seq),
            Arc::clone(&st.blocked_pids),
        )
    };
    if let ClientCommand::HandoffRequest { session_id, target } = &cmd
        && target == "terminal"
    {
        // Marked first, under the state lock, so prompts and approvals racing the handoff
        // are refused, as on the operator path.
        {
            let mut st = lock(state);
            st.sessions.mark_terminal(session_id);
            st.write_state_file();
        }
        deny_and_drain(state, Some(session_id), None).await;
    }
    // A session handed off to a terminal runs there; the relay starts no child for it until
    // it is handed back (`handoff to-ui`). Checked here to skip the spawn planning, and
    // again under the state lock across the spawn itself.
    if let Some(sid) = terminal_bound(&lock(state), &cmd) {
        refuse_terminal_command(&log, &fallback_seq, &events_tx, &sid);
        return Err(RelayError::new(
            ErrorCode::InTerminal,
            format!("session {sid} is handed off to a terminal; hand it back to the UI first"),
        ));
    }
    let spawning = match &cmd {
        ClientCommand::PromptSend { session_id, .. } => Some(session_id.clone()),
        _ => None,
    }
    .filter(|sid| !lock_runtime(&runtime).is_live(sid));
    // A session the relay is about to spawn is registered first (or marked starting again),
    // and its child runs in the folder the registry holds for it.
    let (is_respawn, cwd) = match &spawning {
        Some(sid) => {
            let existed = lock(state).sessions.get(sid).is_some();
            (existed, track_spawn(state, sid, &default_cwd))
        }
        None => {
            let sid = command_session_id(&cmd);
            let dir = sid
                .and_then(|sid| lock(state).sessions.get(sid).map(|s| s.cwd.clone()))
                .unwrap_or(default_cwd.clone());
            (false, dir)
        }
    };
    // Re-check folder policy whenever respawning an existing registered session so a changed
    // allowed-roots file, symlink swap, or loosened permission cannot slip past start_policy.
    if is_respawn && let Some(sid) = &spawning {
        let (allowed_roots, allowed_folders) = {
            let st = lock(state);
            (st.allowed_roots.clone(), st.allowed_folders.clone())
        };
        // SAFETY: geteuid has no preconditions and cannot fail.
        let euid = unsafe { libc::geteuid() };
        if let Err(e) =
            crate::start_policy::check_folder(&cwd, &default_cwd, &allowed_roots, &allowed_folders, euid)
        {
            let msg = format!("respawn refused by folder policy: {e}");
            crate::relay_log!(
                "[astrolabe-relay] respawn refused by folder policy: {}. SessionId: {sid}",
                log_text(&e.message)
            );
            {
                let mut st = lock(state);
                st.sessions.observe(sid, Observed::Gone);
                st.write_state_file();
            }
            let err_ev = RelayEvent::TurnDelta {
                session_id: sid.clone(),
                message_id: "relay-spawn-error".into(),
                kind: "error".into(),
                delta: format!("[error] {msg}"),
                block_index: None,
                parent_tool_use_id: None,
            };
            log_and_broadcast(&log, &fallback_seq, &events_tx, sid, err_ev);
            return Err(RelayError::new(ErrorCode::StartRefused, msg));
        }
    }
    let mut plan = plan_spawn(state, &runtime, &cmd).await;
    #[cfg(any(test, feature = "test-seams"))]
    {
        let barrier = lock(state).pre_spawn_barrier.clone();
        if let Some(b) = barrier {
            b.reached.notify_one();
            b.release.notified().await;
        }
    }
    // The state lock is held from the mode check through the spawn (state, then runtime:
    // the order every other nested take uses), so a handoff either runs before and the
    // command is refused, or after and kills the child spawned here.
    let cmd_res = {
        let mut st = lock(state);
        if let Some(sid) = terminal_bound(&st, &cmd) {
            drop(st);
            refuse_terminal_command(&log, &fallback_seq, &events_tx, &sid);
            return Err(RelayError::new(
                ErrorCode::InTerminal,
                format!("session {sid} is handed off to a terminal; hand it back to the UI first"),
            ));
        }
        // A stopping relay takes no prompt: `spawning` was read before this lock, and a
        // session live then may since have been killed by `kill_all` (CAM-2823).
        if st.stopping && matches!(cmd, ClientCommand::PromptSend { .. }) {
            // `track_spawn` marked a session it was about to start `Starting`: undo that.
            if let Some(sid) = &spawning {
                st.sessions.observe(sid, Observed::Gone);
                st.write_state_file();
            }
            return Err(RelayError::new(
                ErrorCode::Stopping,
                "the relay is stopping; send the message again",
            ));
        }
        if let Some(sid) = &spawning {
            refresh_settings(&st, sid, &mut plan);
        }
        let mut rt = lock_runtime(&runtime);
        let res = rt.handle_command(
            &cmd,
            cwd,
            events_tx,
            log,
            fallback_seq,
            blocked,
            plan,
            pre_write_event,
        );
        let claude_config_dir = rt.claude_config_dir();
        let live = command_session_id(&cmd).map(|sid| (sid.to_string(), rt.is_live(sid)));
        drop(rt);
        // Snapshot the transcript watermark on client-initiated terminal handoffs too
        // (after the child has been killed in `handle_command`).
        if let ClientCommand::HandoffRequest { session_id, target } = &cmd
            && target == "terminal"
        {
            let offset = st
                .sessions
                .get(session_id)
                .and_then(|s| backfill::resolve_transcript_path(s, claude_config_dir.as_deref()))
                .and_then(|p| backfill::snapshot_offset(&p));
            st.sessions.set_terminal_handoff_offset(session_id, offset);
        }
        // Recorded in the same hold as the prompt's write: the child's own reports (a turn's
        // end, its exit) take this lock too, so a fast child's report lands after `Working`
        // and stands, never before it and overwritten.
        if let Some((sid, live)) = &live {
            if res.is_ok()
                && let ClientCommand::PromptSend { text, .. } = &cmd
            {
                st.sessions.set_topic_if_unset(sid, text);
            }
            match (&cmd, *live) {
                (_, false) if spawning.is_some() => {
                    st.sessions.observe(sid, Observed::Gone);
                }
                (ClientCommand::PromptSend { .. }, true) => {
                    // `live` was read in this hold, so the child is still the runtime's.
                    let event = Observed::PromptSent {
                        alive: true,
                        spawned: spawning.is_some(),
                        approval_pending: st.approvals.has_pending_for(sid),
                    };
                    st.sessions.observe(sid, event);
                }
                (ClientCommand::SetPermissionMode { mode, .. }, true)
                    if res.is_ok() && SessionRuntime::infer_harness(sid) == HarnessKind::ClaudeCode =>
                {
                    st.sessions.ask_mode(sid, mode);
                }
                // No child to ask: the next one starts with it, and the panes hear it now.
                (_, false) if res.is_ok() => {
                    if let Some(new) = settings_of(&cmd)
                        && SessionRuntime::infer_harness(sid) == HarnessKind::ClaudeCode
                        && st.sessions.get(sid).is_some()
                    {
                        st.sessions.pick_settings(sid, new.clone());
                        // What the row holds now: a value the start policy refuses was not kept.
                        if let Some(row) = st.sessions.get(sid) {
                            let event = crate::adapters::settings_now(
                                sid,
                                new.model.and(row.model.clone()),
                                new.effort.and(row.effort.clone()),
                                new.permission_mode.and(row.permission_mode.clone()),
                            );
                            emit_event_locked(&st, sid, event);
                        }
                    }
                }
                _ => {}
            }
            st.write_state_file();
        }
        res
    };
    #[cfg(any(test, feature = "test-seams"))]
    {
        let barrier = lock(state).post_prompt_barrier.clone();
        if let Some(b) = barrier
            && matches!(cmd, ClientCommand::PromptSend { .. })
        {
            b.reached.notify_one();
            b.release.notified().await;
        }
    }
    cmd_res.map_err(RelayError::from)
}

/// Puts the settings as they are now in a plan made before the state lock was taken: one picked
/// since then has been announced, so the child must start with it.
fn refresh_settings(st: &RelayState, session_id: &str, plan: &mut SpawnPlan) {
    if let Some(s) = st.sessions.get(session_id) {
        plan.model.clone_from(&s.model);
        plan.permission_mode.clone_from(&s.permission_mode);
        plan.effort.clone_from(&s.effort);
    }
}

/// The settings a command changes, if that is what it does.
fn settings_of(cmd: &ClientCommand) -> Option<SessionSettings> {
    let none = SessionSettings::default();
    match cmd {
        ClientCommand::SetModel { model, .. } => Some(SessionSettings { model: Some(model.clone()), ..none }),
        ClientCommand::SetEffort { effort, .. } => Some(SessionSettings { effort: Some(effort.clone()), ..none }),
        ClientCommand::SetPermissionMode { mode, .. } => Some(SessionSettings { permission_mode: Some(mode.clone()), ..none }),
        _ => None,
    }
}

/// The session id of a prompt or abort aimed at a session handed off to a terminal.
fn terminal_bound(st: &RelayState, cmd: &ClientCommand) -> Option<String> {
    match cmd {
        ClientCommand::PromptSend { session_id, .. }
        | ClientCommand::TurnAbort { session_id, .. }
            if st
                .sessions
                .get(session_id)
                .is_some_and(|s| s.mode == SessionMode::Terminal) =>
        {
            Some(session_id.clone())
        }
        _ => None,
    }
}

/// Logs and broadcasts why a command for a handed-off session did nothing.
fn refuse_terminal_command(
    log: &Option<Arc<Mutex<EventLog>>>,
    fallback_seq: &AtomicU64,
    events_tx: &EventBus,
    session_id: &str,
) {
    crate::relay_log!(
        "[astrolabe-relay] command refused: session is handed off to a terminal. SessionId: {session_id}"
    );
    let ev = RelayEvent::TurnDelta {
        session_id: session_id.to_string(),
        message_id: "relay-session-in-terminal".into(),
        kind: "error".into(),
        delta: format!(
            "[error] session {session_id} is handed off to a terminal; hand it back to the UI first"
        ),
        block_index: None,
        parent_tool_use_id: None,
    };
    log_and_broadcast(log, fallback_seq, events_tx, session_id, ev);
}

/// Longest session id a client may name.
pub const SESSION_ID_MAX: usize = 64;

/// Whether a client may name `id` as a session. The id becomes a `state.json` key and the
/// `/session/<id>` pane path, so it is held to 1-64 ASCII letters, digits, `-` or `_`:
/// nothing a URL parser would split or normalize onto another session's path. It is never
/// `unattributed`, the `sessionId` of egress asks the relay could not tie to a session.
pub fn is_valid_session_id(id: &str) -> bool {
    (1..=SESSION_ID_MAX).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && id != astrolabe_protocol::UNATTRIBUTED_SESSION_ID
}

fn command_session_id(cmd: &ClientCommand) -> Option<&str> {
    match cmd {
        ClientCommand::PromptSend { session_id, .. }
        | ClientCommand::TurnAbort { session_id, .. }
        | ClientCommand::SetModel { session_id, .. }
        | ClientCommand::SetThinking { session_id, .. }
        | ClientCommand::SetEffort { session_id, .. }
        | ClientCommand::SetPermissionMode { session_id, .. }
        | ClientCommand::CancelQueued { session_id, .. }
        | ClientCommand::SideQuestion { session_id, .. }
        | ClientCommand::HandoffRequest { session_id, .. } => Some(session_id),
    }
}

/// Registers `session_id` before its child is spawned, or marks a known one starting
/// again. Returns the folder the child runs in.
fn track_spawn(state: &SharedRelay, session_id: &str, default_cwd: &std::path::Path) -> PathBuf {
    let mut st = lock(state);
    if let Some(known) = st.sessions.get(session_id) {
        let cwd = known.cwd.clone();
        st.sessions.observe(session_id, Observed::Spawning);
        // The prompt's `working` follows once the child is spawned: held, one write usually
        // carries both (the app draws `starting` as working too).
        st.post_state_file(Some(crate::writer::STARTING_HOLD));
        return cwd;
    }
    let tracked = st.sessions.register(TrackedSession::new(
        session_id,
        SessionRuntime::infer_harness(session_id),
        default_cwd.to_path_buf(),
    ));
    crate::relay_log!(
        "[astrolabe-relay] session registered. SessionId: {session_id}, Harness: {:?}, Cwd: {}",
        tracked.harness,
        tracked.cwd.display()
    );
    st.write_state_file();
    tracked.cwd
}

// ---------------------------------------------------------------------------------------
// Request lines
// ---------------------------------------------------------------------------------------

/// Longest request line `operator.sock` or `egress.sock` reads. An Approve carries the
/// detail the GUI showed, up to 64 KiB there (herdr-app `DETAIL_MAX`) and up to six times
/// that once JSON-escaped, so 1 MiB leaves room; a longer line is refused, never parsed.
pub const REQUEST_LINE_MAX: u64 = 1 << 20;

/// What one bounded read of a request line found.
#[derive(Debug, PartialEq, Eq)]
pub enum RequestLine {
    /// The peer closed before sending a byte.
    Closed,
    /// One line, at most [`REQUEST_LINE_MAX`] bytes.
    Line(String),
    /// More than [`REQUEST_LINE_MAX`] bytes with no newline; nothing past the limit is read.
    TooLong,
}

/// Reads one request line, never buffering more than `max` + 1 bytes of it.
///
/// The length is checked on raw bytes before UTF-8, so a cut at the limit that lands inside a
/// multi-byte character is still `TooLong` and gets its refusal. A line within the limit that
/// is not UTF-8 is an `InvalidData` error.
pub async fn read_request_line<R: AsyncBufRead + Unpin>(
    reader: R,
    max: u64,
) -> std::io::Result<RequestLine> {
    let mut buf = Vec::new();
    let n = reader.take(max + 1).read_until(b'\n', &mut buf).await?;
    match n {
        0 => Ok(RequestLine::Closed),
        n if n as u64 > max => Ok(RequestLine::TooLong),
        _ => String::from_utf8(buf).map(RequestLine::Line).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "request line is not valid UTF-8",
            )
        }),
    }
}

// ---------------------------------------------------------------------------------------
// egress.sock
// ---------------------------------------------------------------------------------------

/// The connecting process's pid, read from the socket at accept, before any request byte.
/// `None` when it cannot be read (and outside macOS/Linux): the ask is unattributed.
fn read_egress_peer(stream: &UnixStream) -> Option<EgressPeer> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        match peer_auth::egress_peer(stream) {
            Ok(peer) => Some(peer),
            Err(e) => {
                crate::relay_log!(
                    "[astrolabe-relay] egress peer unidentified; the ask will be unattributed. Error: {e}"
                );
                None
            }
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = stream;
        None
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
use peer_auth::EgressPeer;

/// Outside macOS/Linux no egress peer can be identified, so every ask is unattributed.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[derive(Debug, Clone, Copy)]
struct EgressPeer;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
impl EgressPeer {
    fn pid(&self) -> u32 {
        0
    }
    fn still_alive(&self) -> bool {
        false
    }
}

/// How long `egress.sock` waits for a request line. `pi-sandbox` writes it on connect; a
/// connection that sends nothing is closed rather than held while pids move on.
pub const EGRESS_REQUEST_DEADLINE: Duration = Duration::from_secs(5);

/// How long `operator.sock` waits for a request line. The app and `astrolabe-ctl` write it
/// on connect; an idle same-user connection is closed rather than held with up to
/// [`REQUEST_LINE_MAX`] bytes buffered.
pub const OPERATOR_REQUEST_DEADLINE: Duration = Duration::from_secs(10);

/// The session life an egress ask belongs to, decided under the state lock: the connecting
/// pid must be exactly an un-exited Pi child of this relay (`attribute_peer`), and the
/// exact process that connected (its audit token) must still exist. An un-exited child's
/// pid cannot be reused, so a live connector holding that pid is that child; a connector
/// that exited before a child took its pid fails the second check.
///
/// Generic over [`EgressConnector`] only so a test can pass a connector whose pid matches a
/// live Pi child but which is gone; the relay always passes the [`EgressPeer`] read at accept.
/// `still_alive` runs only after the pid matched. Crate-private, with [`EgressConnector`], so
/// no caller outside the crate can pass a connector of its own; the integration tests reach it
/// through [`egress_test_seam`], compiled only for tests.
pub(crate) fn attribute_egress<P: EgressConnector>(
    st: &RelayState,
    peer: Option<P>,
) -> Option<ChildKey> {
    let peer_pid = peer.as_ref().map(EgressConnector::pid);
    let children = lock_runtime(&st.runtime).live_children();
    let key = attribute_peer(peer_pid, &children, st.network.ended())?;
    if peer.is_some_and(|p| p.still_alive()) {
        Some(key)
    } else {
        crate::relay_log!(
            "[astrolabe-relay] egress ask not attributed: the connecting process is gone though its pid matches a child. SessionId: {}, PeerPid: {peer_pid:?}",
            key.0
        );
        None
    }
}

/// What attribution needs from the process that connected to `egress.sock`.
pub(crate) trait EgressConnector {
    /// The connecting process's pid, as read at accept.
    fn pid(&self) -> u32;
    /// True while the exact process that connected still exists.
    fn still_alive(&self) -> bool;
}

impl EgressConnector for EgressPeer {
    fn pid(&self) -> u32 {
        EgressPeer::pid(self)
    }
    fn still_alive(&self) -> bool {
        EgressPeer::still_alive(self)
    }
}

/// [`attribute_egress`] for the integration tests, with a connector whose pid and liveness the
/// test sets. Compiled only with `cfg(test)` or the `test-seams` feature, which only the
/// crate's own dev-dependency enables, so a release build has no way to pass one.
#[cfg(any(test, feature = "test-seams"))]
pub mod egress_test_seam {
    use super::{ChildKey, EgressConnector, RelayState};

    /// A stand-in for the process that connected to `egress.sock`.
    pub struct FakeConnector {
        pub pid: u32,
        pub alive: bool,
    }

    impl EgressConnector for FakeConnector {
        fn pid(&self) -> u32 {
            self.pid
        }
        fn still_alive(&self) -> bool {
            self.alive
        }
    }

    pub fn attribute_egress(st: &RelayState, peer: Option<FakeConnector>) -> Option<ChildKey> {
        super::attribute_egress(st, peer)
    }
}

/// Requester-supplied text for a log line, with control characters escaped, so a value
/// carrying a newline cannot forge a second log line.
pub fn log_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// Waits until the requester closes its end (or the read fails). Bytes it sends after its
/// request line are read and dropped, never buffered.
async fn requester_gone<R: tokio::io::AsyncRead + Unpin>(mut reader: R) {
    let mut sink = [0u8; 256];
    loop {
        match reader.read(&mut sink).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
    }
}

pub async fn handle_egress_conn(stream: UnixStream, state: SharedRelay) -> std::io::Result<()> {
    let peer = read_egress_peer(&stream);
    let peer_pid = peer.as_ref().map(|p| p.pid());
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let deadline = lock(&state).egress_request_deadline;
    let read =
        tokio::time::timeout(deadline, read_request_line(&mut reader, REQUEST_LINE_MAX)).await;
    let Ok(read) = read else {
        crate::relay_log!(
            "[astrolabe-relay] egress request line not sent within {} ms; closing. PeerPid: {peer_pid:?}",
            deadline.as_millis()
        );
        return Ok(());
    };
    let line = match read? {
        RequestLine::Closed => return Ok(()),
        RequestLine::Line(line) => line,
        RequestLine::TooLong => {
            crate::relay_log!(
                "[astrolabe-relay] egress request over {REQUEST_LINE_MAX} bytes; denying unread"
            );
            let out = serde_json::to_string(&deny_response("too_long".into()))? + "\n";
            write_half.write_all(out.as_bytes()).await?;
            return Ok(());
        }
    };

    let req: EgressRequest = match serde_json::from_str(line.trim()) {
        Ok(r) => r,
        Err(e) => {
            crate::relay_log!(
                "[astrolabe-relay] invalid egress request; denying. Error: {}",
                log_text(&e.to_string())
            );
            let out = serde_json::to_string(&deny_response("invalid".into()))? + "\n";
            write_half.write_all(out.as_bytes()).await?;
            return Ok(());
        }
    };

    if req.hostname.len() > crate::egress::HOSTNAME_MAX {
        crate::relay_log!(
            "[astrolabe-relay] egress hostname over {} bytes; denying unqueued. ReqId: {}, PeerPid: {peer_pid:?}",
            crate::egress::HOSTNAME_MAX,
            log_text(&req.req_id)
        );
        let out = serde_json::to_string(&deny_response(req.req_id.clone()))? + "\n";
        write_half.write_all(out.as_bytes()).await?;
        return Ok(());
    }

    let (tx, mut rx) = oneshot::channel();
    // Attributed, enqueued and given its waiter under one state lock, so an `Ended` for the
    // child either ran before (the life is in `ended`: unattributed) or runs after and finds
    // this item's waiter to deny.
    let enqueued = {
        let mut st = lock(&state);
        if st.stopping {
            crate::relay_log!(
                "[astrolabe-relay] egress ask during shutdown; denying unqueued. ReqId: {}, PeerPid: {peer_pid:?}",
                log_text(&req.req_id)
            );
            None
        } else {
            let attribution = attribute_egress(&st, peer);
            // An ask from this exact child life clears `sandbox_unconfirmed`. It shows only
            // that the child reached `egress.sock`, not that its sandbox enforces anything.
            if let Some(key) = &attribution {
                st.network.confirm(key);
            }
            match &attribution {
                Some((sid, generation)) => crate::relay_log!(
                    "[astrolabe-relay] egress ask attributed by peer. ClaimedSessionId: {}, SessionId: {sid}, Generation: {generation}, PeerPid: {peer_pid:?}",
                    log_text(&req.session_id)
                ),
                None => crate::relay_log!(
                    "[astrolabe-relay] egress ask unattributed: the peer is not a live Pi child of this relay. ClaimedSessionId: {}, PeerPid: {peer_pid:?}",
                    log_text(&req.session_id)
                ),
            }
            let (item, ttl) = egress_request_to_needs_you(
                &req,
                attribution.as_ref().map(|(sid, _)| sid.as_str()),
            );
            let ttl = st.approval_ttl_override.map_or(ttl, |cap| ttl.min(cap));
            match st.approvals.enqueue(item, None, ttl, Instant::now()) {
                Ok(id) => {
                    st.egress_waiters.insert(
                        id.clone(),
                        EgressWaiter {
                            req_id: req.req_id.clone(),
                            tx: WaiterTx::Egress(tx),
                            attribution: attribution.clone(),
                        },
                    );
                    st.write_state_file();
                    st.approval_wake.notify_one();
                    Some((id, attribution))
                }
                Err(dup) => {
                    crate::relay_log!(
                        "[astrolabe-relay] egress enqueue refused; denying. ReqId: {}, PendingId: {}",
                        log_text(&req.req_id),
                        log_text(&dup.existing_id)
                    );
                    // The confirmation above may have changed the session's entry.
                    st.write_state_file();
                    None
                }
            }
        }
    };
    let Some((id, attribution)) = enqueued else {
        let out = serde_json::to_string(&deny_response(req.req_id.clone()))? + "\n";
        write_half.write_all(out.as_bytes()).await?;
        return Ok(());
    };

    // The approval tick is the only expiry path: it sends the deny through the waiter. While
    // waiting, a requester that hangs up (pi-sandbox gives up after its own timeout) resolves
    // the item as `requester_gone`, unless an answer already claimed it.
    let resp = tokio::select! {
        r = &mut rx => r.unwrap_or_else(|_| deny_response(req.req_id.clone())),
        () = requester_gone(&mut reader) => {
            let gone = {
                let mut st = lock(&state);
                let removed = st.approvals.remove(&id);
                if removed.is_some() {
                    st.egress_waiters.remove(&id);
                }
                removed
            };
            match gone {
                Some(pending) => {
                    record_resolution(&state, &pending, Decision::Deny, ResolvedBy::RequesterGone, None);
                    return Ok(());
                }
                // Already claimed: its answer is on the way through the waiter.
                None => rx.await.unwrap_or_else(|_| deny_response(req.req_id.clone())),
            }
        }
    };

    deliver_egress_answer(&state, &mut write_half, &id, attribution, req.hostname, &resp).await
}

/// How long an egress answer that carries a session grant waits for `state.json` to list
/// that grant before it is written to the requester anyway.
const GRANT_LISTED_WAIT: Duration = Duration::from_secs(1);

/// Writes an egress answer to its requester. A session-scope allow is recorded first: the
/// grant goes into the ledger and `state.json` (waiting up to [`GRANT_LISTED_WAIT`] for the
/// file to land) before the allow is written, since the requester's sandbox may enforce
/// the host as soon as it reads the line. If the write fails, this answer is taken back;
/// a host another delivered answer also allowed stays listed. A grant the ledger refuses
/// (the child life ended or is no longer current) is not listed, and the allow still goes:
/// that life's sandbox is gone or going, and the session's list shows its current child.
async fn deliver_egress_answer<W: tokio::io::AsyncWrite + Unpin>(
    state: &SharedRelay,
    write_half: &mut W,
    id: &str,
    attribution: Option<ChildKey>,
    hostname: String,
    resp: &EgressResponse,
) -> std::io::Result<()> {
    let mut listed = None;
    if resp.decision == "allow" && resp.scope == ApprovalScope::Session {
        match attribution {
            Some(key) => {
                if record_session_grant(state, id, key.clone(), hostname) {
                    listed = Some(key);
                }
                let writer = lock(state).state_writer.clone();
                let landed = tokio::task::spawn_blocking(move || writer.flush(GRANT_LISTED_WAIT))
                    .await
                    .unwrap_or(false);
                if !landed {
                    crate::relay_log!(
                        "[astrolabe-relay] state.json not yet written with a session grant; answering anyway, the writer keeps trying. ApprovalId: {}",
                        log_text(id)
                    );
                }
            }
            None => crate::relay_log!(
                "[astrolabe-relay] session allow for an unattributed requester; no grant. ApprovalId: {}",
                log_text(id)
            ),
        }
    }
    let out = serde_json::to_string(resp)? + "\n";
    let written = write_half.write_all(out.as_bytes()).await;
    let Some(key) = listed else {
        return written;
    };
    let mut st = lock(state);
    let Err(e) = &written else {
        if st.network.delivered(&key, id) {
            st.write_state_file();
        }
        return written;
    };
    let outcome = st.network.revoke(&key, id);
    if matches!(outcome, Revoked::Removed | Revoked::HandedOver) {
        st.write_state_file();
    }
    crate::relay_log!(
        "[astrolabe-relay] session allow not delivered; answer taken back. ApprovalId: {}, SessionId: {}, Generation: {}, Grant: {outcome:?}, Error: {e}",
        log_text(id),
        key.0,
        key.1
    );
    drop(st);
    written
}

// ---------------------------------------------------------------------------------------
// hook.sock
// ---------------------------------------------------------------------------------------

/// Who connected to `hook.sock`, read at accept before any request byte: its pid, its own
/// program, its parent's pid and the parent's program. Each is `None` where it can't be
/// read (and on every non-macOS build).
#[derive(Default)]
struct HookPeer {
    pid: Option<u32>,
    exe: Option<String>,
    parent_pid: Option<u32>,
    parent_exe: Option<String>,
}

fn read_hook_peer(stream: &UnixStream) -> HookPeer {
    #[cfg(target_os = "macos")]
    {
        match peer_auth::peer_pid(stream) {
            Ok(pid) => {
                let parent = peer_auth::parent_pid(pid);
                HookPeer {
                    pid: Some(pid),
                    exe: peer_auth::pid_exe(pid),
                    parent_pid: parent,
                    parent_exe: parent.and_then(peer_auth::pid_exe),
                }
            }
            Err(e) => {
                crate::relay_log!("[astrolabe-relay] hook peer pid unread. Error: {e}");
                HookPeer::default()
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = stream;
        HookPeer::default()
    }
}

async fn write_hook_line<W: tokio::io::AsyncWrite + Unpin>(
    w: &mut W,
    resp: &HookResponse,
) -> std::io::Result<()> {
    let out = serde_json::to_string(resp)? + "\n";
    w.write_all(out.as_bytes()).await
}

/// One `hook.sock` connection: read one request, queue one item, hold the connection until
/// the operator answers, the item expires, or the requester hangs up (the agent's own prompt
/// was answered, or the hook was killed). Nothing read here can answer an item.
pub async fn handle_hook_conn(stream: UnixStream, state: SharedRelay) -> std::io::Result<()> {
    let HookPeer {
        pid,
        exe,
        parent_pid,
        parent_exe,
    } = read_hook_peer(&stream);
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let read = tokio::time::timeout(
        crate::hook::HOOK_REQUEST_DEADLINE,
        read_request_line(&mut reader, REQUEST_LINE_MAX),
    )
    .await;
    let line = match read {
        Err(_) => {
            crate::relay_log!(
                "[astrolabe-relay] hook request line not sent in time; closing. PeerPid: {pid:?}"
            );
            return Ok(());
        }
        // A line that is not UTF-8 is malformed: answered `none` like any other.
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::InvalidData => {
            crate::relay_log!(
                "[astrolabe-relay] hook request is not UTF-8; no decision. PeerPid: {pid:?}"
            );
            return write_hook_line(&mut write_half, &crate::hook::none_response("", "")).await;
        }
        Ok(r) => match r? {
            RequestLine::Closed => return Ok(()),
            RequestLine::Line(line) => line,
            RequestLine::TooLong => {
                crate::relay_log!(
                    "[astrolabe-relay] hook request over {REQUEST_LINE_MAX} bytes; no decision. PeerPid: {pid:?}"
                );
                return write_hook_line(&mut write_half, &crate::hook::none_response("", "")).await;
            }
        },
    };
    let req: HookRequest = match serde_json::from_str(line.trim()) {
        Ok(r) => r,
        Err(e) => {
            crate::relay_log!(
                "[astrolabe-relay] invalid hook request; no decision. PeerPid: {pid:?}, Error: {}",
                log_text(&e.to_string())
            );
            return write_hook_line(&mut write_half, &crate::hook::none_response("", "")).await;
        }
    };
    let sha = crate::hook::input_sha256(&req);
    if let Some(why) = crate::hook::refuse_reason(&req) {
        crate::relay_log!(
            "[astrolabe-relay] hook request not queued; no decision. ReqId: {}, Tool: {}, Reason: {why}, PeerPid: {pid:?}",
            log_text(&req.req_id),
            log_text(&req.tool_name)
        );
        return write_hook_line(
            &mut write_half,
            &crate::hook::none_response(&req.req_id, &sha),
        )
        .await;
    }

    let requester = HookRequester {
        pid: pid.unwrap_or(0),
        exe,
        parent_pid,
        parent_exe,
        agent_session_id: req.agent_session_id.clone(),
        agent_type: req.agent_type.clone(),
        terminal_claim: req.terminal_claim.clone(),
    };
    let (tx, mut rx) = oneshot::channel();
    let enqueued = {
        let mut st = lock(&state);
        let pending_hooks = st
            .egress_waiters
            .values()
            .filter(|w| matches!(w.tx, WaiterTx::Hook(..)))
            .count();
        if st.stopping {
            None
        } else if pending_hooks >= crate::hook::HOOK_PENDING_MAX {
            crate::relay_log!(
                "[astrolabe-relay] {pending_hooks} hook items pending; no decision for one more. ReqId: {}, PeerPid: {pid:?}",
                log_text(&req.req_id)
            );
            None
        } else {
            let item = crate::hook::hook_request_to_needs_you(&req, requester);
            let ttl = crate::hook::HOOK_AWAKE_TTL;
            let ttl = st.approval_ttl_override.map_or(ttl, |cap| ttl.min(cap));
            match st.approvals.enqueue(item, None, ttl, Instant::now()) {
                Ok(id) => {
                    st.egress_waiters.insert(
                        id.clone(),
                        EgressWaiter {
                            req_id: req.req_id.clone(),
                            tx: WaiterTx::Hook(tx, sha.clone()),
                            attribution: None,
                        },
                    );
                    st.last_activity = Instant::now();
                    st.write_state_file();
                    st.approval_wake.notify_one();
                    crate::relay_log!(
                        "[astrolabe-relay] hook item queued. ApprovalId: {id}, Tool: {}, PeerPid: {pid:?}, ParentPid: {parent_pid:?}",
                        req.tool_name
                    );
                    Some(id)
                }
                Err(dup) => {
                    crate::relay_log!(
                        "[astrolabe-relay] hook enqueue refused; no decision. PendingId: {}",
                        log_text(&dup.existing_id)
                    );
                    None
                }
            }
        }
    };
    let Some(id) = enqueued else {
        return write_hook_line(
            &mut write_half,
            &crate::hook::none_response(&req.req_id, &sha),
        )
        .await;
    };

    let resp = tokio::select! {
        r = &mut rx => r.unwrap_or_else(|_| crate::hook::none_response(&req.req_id, &sha)),
        () = requester_gone(&mut reader) => {
            let gone = {
                let mut st = lock(&state);
                let removed = st.approvals.remove(&id);
                if removed.is_some() {
                    st.egress_waiters.remove(&id);
                }
                removed
            };
            match gone {
                Some(pending) => {
                    record_resolution(&state, &pending, Decision::None, ResolvedBy::RequesterGone, None);
                    return Ok(());
                }
                // Already claimed: its answer is on the way through the waiter.
                None => rx.await.unwrap_or_else(|_| crate::hook::none_response(&req.req_id, &sha)),
            }
        }
    };
    write_hook_line(&mut write_half, &resp).await
}

/// Before an allow with scope `session` is written to its requester: record the grant for
/// the child life the relay attributed the ask to, if that life is still the session's
/// current one and has not ended. The host is the one the relay stored at enqueue. An
/// unattributed ask never gets here with a session scope (it is not offered), and records
/// nothing if it did. True when the ledger took this answer, as a new grant or a backer of
/// one already listed ([`NetworkLedger::grant`]), so a failed write must take it back.
fn record_session_grant(state: &SharedRelay, approval_id: &str, key: ChildKey, hostname: String) -> bool {
    let approval_log = log_text(approval_id);
    let mut st = lock(state);
    let current = lock_runtime(&st.runtime).generation_of(&key.0);
    let grant = SessionGrant {
        host: hostname,
        approval_id: approval_id.to_string(),
        granted_at_ms: now_ms(),
    };
    match st.network.grant(&key, current, grant) {
        Ok(_) => {
            crate::relay_log!(
                "[astrolabe-relay] session grant recorded. ApprovalId: {approval_log}, SessionId: {}, Generation: {}",
                key.0, key.1
            );
            st.write_state_file();
            true
        }
        Err(refused) => {
            crate::relay_log!(
                "[astrolabe-relay] session grant refused. ApprovalId: {approval_log}, SessionId: {}, Generation: {}, Reason: {}",
                key.0,
                key.1,
                refused.as_str()
            );
            false
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------------------
// operator.sock
// ---------------------------------------------------------------------------------------

fn refusal(code: ErrorCode, error: impl Into<String>) -> OperatorResponse {
    OperatorResponse::failed(code, error, None)
}

pub async fn handle_operator_conn(stream: UnixStream, state: SharedRelay) -> std::io::Result<()> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let peer = peer_auth::peer_pid(&stream)?;
    // No peer pid here: every request but Approve/Deny (refused by the approver check) is
    // refused below.
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let peer = 0u32;
    // Taken at connect time from the socket's audit token, before any request is read.
    let identity = peer_auth::peer_identity(&stream);

    let (read_half, mut write_half) = stream.into_split();
    let deadline = lock(&state).operator_request_deadline;
    let read = tokio::time::timeout(
        deadline,
        read_request_line(BufReader::new(read_half), REQUEST_LINE_MAX),
    )
    .await;
    let Ok(read) = read else {
        crate::relay_log!(
            "[astrolabe-relay] operator request line not sent within {} ms; closing. PeerPid: {peer}",
            deadline.as_millis()
        );
        return Ok(());
    };
    let mut resp = match read? {
        RequestLine::Closed => return Ok(()),
        RequestLine::TooLong => {
            crate::relay_log!(
                "[astrolabe-relay] operator request over {REQUEST_LINE_MAX} bytes from peer {peer}; refused unread"
            );
            refusal(ErrorCode::VersionMismatch, format!(
                "request over {REQUEST_LINE_MAX} bytes; nothing was resolved"
            ))
        }
        RequestLine::Line(line) => match parse_operator_line(line.trim()) {
            Ok((protocol, _)) if astrolabe_protocol::client_too_old(protocol) => {
                refusal(ErrorCode::VersionMismatch, format!(
                    "this app speaks protocol {protocol}; the relay needs {} or newer",
                    astrolabe_protocol::MIN_CLIENT_PROTOCOL
                ))
            }
            Ok((_, req)) => handle_operator_request(&state, peer, identity, req).await,
            Err(e) => refusal(ErrorCode::VersionMismatch, format!("invalid request: {e}")),
        },
    };
    resp.protocol = Some(astrolabe_protocol::PROTOCOL_VERSION);

    let out = serde_json::to_string(&resp)? + "\n";
    write_half.write_all(out.as_bytes()).await?;
    Ok(())
}

/// An `operator.sock` request line and the app protocol it names (CAM-2821): a top-level
/// `protocol` number next to `op`, 0 when absent (an app from before the hello).
/// The request is parsed straight from the line, as before the hello: serde ignores the
/// extra key and still refuses duplicate keys.
pub fn parse_operator_line(line: &str) -> Result<(u32, OperatorRequest), serde_json::Error> {
    let req: OperatorRequest = serde_json::from_str(line)?;
    #[derive(serde::Deserialize)]
    struct Version {
        #[serde(default)]
        protocol: serde_json::Value,
    }
    // A line the second parse can't read (a repeated `protocol`) counts as protocol 0.
    let protocol = serde_json::from_str::<Version>(line)
        .ok()
        .and_then(|v| v.protocol.as_u64())
        .map_or(0, |p| u32::try_from(p).unwrap_or(u32::MAX));
    Ok((protocol, req))
}

/// Verifies that `peer_pid` is not the relay itself, any active agent, or a descendant of one.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn check_not_agent_descendant(state: &SharedRelay, peer_pid: u32) -> Result<(), String> {
    let st = lock(state);
    let blocked = match st.blocked_pids.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    peer_auth::verify_not_agent_descendant(peer_pid, &blocked, peer_auth::parent_pid)
}

/// One `operator.sock` request from a peer identified at connect time.
pub async fn handle_operator_request(
    state: &SharedRelay,
    peer: u32,
    identity: Result<PeerIdentity, String>,
    req: OperatorRequest,
) -> OperatorResponse {
    match req {
        // A start is a grant: gated by the same exact-executable check as Approve, so only
        // the herdr-app GUI may start a session. Off macOS/Linux no peer can be identified, so
        // every start is refused, as every approval is.
        req @ OperatorRequest::SessionNew { .. } => {
            let policy = lock(state).approver_policy.clone();
            if let Err(reason) = identity.and_then(|p| peer_auth::decide_starter(&p, &policy)) {
                crate::relay_log!(
                    "[astrolabe-relay] session_new refused. PeerPid: {peer}, Reason: {reason}"
                );
                return refusal(ErrorCode::NotAllowed, reason);
            }
            #[cfg(target_os = "linux")]
            if let Err(reason) = check_not_agent_descendant(state, peer) {
                crate::relay_log!(
                    "[astrolabe-relay] session_new refused. PeerPid: {peer}, Reason: {reason}"
                );
                return refusal(ErrorCode::NotAllowed, reason);
            }
            handle_other_request(state, peer, req).await
        }
        // Approve, Deny and AnswerForm: the approver check, and nothing else, decides who may
        // resolve.
        // The operator-supplied scope is ignored; scope comes from the relay's own options.
        OperatorRequest::Approve {
            id,
            option_id,
            shown,
            ..
        } => resolve_by_operator(state, identity, id, Given::Choice { option_id, shown }).await,
        OperatorRequest::Deny { id, reason } => {
            resolve_by_operator(state, identity, id, Given::Deny { reason }).await
        }
        // What the person picked or typed goes to the agent as theirs, so only the app may
        // send it, as with an Approve.
        OperatorRequest::AnswerForm { id, value } => {
            resolve_by_operator(state, identity, id, Given::Answer(value)).await
        }
        other => {
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            {
                let reason = "operator requests need a peer pid check, which this platform lacks";
                crate::relay_log!("[astrolabe-relay] operator request refused. Reason: {reason}");
                return refusal(ErrorCode::NotAllowed, reason.to_string());
            }
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            {
                if let Err(reason) = check_not_agent_descendant(state, peer) {
                    crate::relay_log!(
                        "[astrolabe-relay] operator request refused. PeerPid: {peer}, Reason: {reason}"
                    );
                    return refusal(ErrorCode::NotAllowed, reason);
                }
            }
            handle_other_request(state, peer, other).await
        }
    }
}

/// What an operator request resolves an item with.
enum Given {
    Choice {
        option_id: String,
        shown: Option<ShownText>,
    },
    Deny {
        reason: Option<String>,
    },
    /// An `answer_form` value.
    Answer(serde_json::Value),
}

/// Approve, Deny or AnswerForm from `operator.sock`. Order: approver check, claim (removes the item so
/// it resolves once; an expired or unknown id writes nothing), build the frame, release the
/// lock, write and await the child's ack, then record the outcome.
async fn resolve_by_operator(
    state: &SharedRelay,
    identity: Result<PeerIdentity, String>,
    id: String,
    given: Given,
) -> OperatorResponse {
    let (verb, requested, shown, reason, value) = match given {
        Given::Choice { option_id, shown } => ("approve", Some(option_id), shown, None, None),
        Given::Deny { reason } => ("deny", None, None, reason, None),
        Given::Answer(value) => ("answer", None, None, None, Some(value)),
    };
    // The id is the peer's own text; every log line below shows it escaped.
    let id_log = log_text(&id);

    // 1. Approver check.
    let policy = lock(state).approver_policy.clone();
    let peer = match identity.and_then(|p| decide_approver(&p, &policy).map(|()| p)) {
        Ok(p) => p,
        Err(reason) => {
            crate::relay_log!("[astrolabe-relay] {verb} refused. ApprovalId: {id_log}, Reason: {reason}");
            return refusal(ErrorCode::NotAllowed, reason);
        }
    };
    #[cfg(target_os = "linux")]
    if let Err(reason) = check_not_agent_descendant(state, peer.pid) {
        crate::relay_log!("[astrolabe-relay] {verb} refused. ApprovalId: {id_log}, Reason: {reason}");
        return refusal(ErrorCode::NotAllowed, reason);
    }
    // A Deny's reason, checked here and refused under the lock below (before the claim), so
    // a bad one leaves the item pending.
    let reason = astrolabe_protocol::deny_reason(reason.as_deref());

    // 2. For an Approve, the text the approver displayed must be the relay's own record
    //    (state.json is same-user writable, so the card may have been forged). A refusal
    //    leaves the item pending and writes nothing. Then claim, and look up where the
    //    answer goes, all under one lock.
    let now = Instant::now();
    let mut answers = None;
    let claimed = {
        let mut st = lock(state);
        st.last_activity = now;
        if let Some(option_id) = &requested {
            let Some(pending) = st.approvals.get(&id) else {
                return refusal(ErrorCode::Gone, format!("approval {id} not found or already resolved"));
            };
            if let Err(refused) = check_shown(&pending.item, option_id, shown.as_ref()) {
                let session_id = pending.item.session_id.clone();
                let ev = RelayEvent::ApprovalRefused {
                    approval_id: id.clone(),
                    reason: refused.reason.into(),
                    field: refused.field.into(),
                    peer_pid: peer.pid,
                };
                emit_event_locked(&st, &session_id, ev);
                crate::relay_log!(
                    "[astrolabe-relay] approve refused; item stays pending. ApprovalId: {id_log}, Reason: {}, Field: {}, PeerPid: {}",
                    refused.reason, refused.field, peer.pid
                );
                let code = if refused.reason == "shown_version" {
                    ErrorCode::VersionMismatch
                } else {
                    ErrorCode::StaleCard
                };
                return refusal(code, match refused.reason {
                    "shown_missing" => format!(
                        "approval {id} refused (shown_missing): the Approve carried no \"shown\" text; the item stays pending"
                    ),
                    "shown_version" => format!(
                        "approval {id} refused (shown_version): {}; this relay compares v3 (v 3 with cwd), and v2 (no v, no cwd) only for an item without a folder; the item stays pending",
                        if refused.field == "v" { "\"shown\" names a version this relay does not compare, or is v2 for an item with a folder (only v3 compares cwd)" } else { "\"shown\" mixes versions: cwd needs v 3, and v 3 needs cwd" }
                    ),
                    _ => format!(
                        "approval {id} refused (shown_mismatch): displayed \"{}\" does not match the relay's record; the item stays pending",
                        refused.field
                    ),
                });
            }
            if let Some(refused) = refuse_in_terminal(&st, &id, peer.pid, verb) {
                return refused;
            }
        } else if let Some(value) = &value {
            let Some(pending) = st.approvals.get(&id) else {
                return refusal(ErrorCode::Gone, format!("question {id} not found or already resolved"));
            };
            let asked = pending.binding.as_ref().map(|b| b.questions.as_slice()).unwrap_or_default();
            match crate::questions::claude_answers(asked, value) {
                Ok(given) => answers = Some(given),
                Err(crate::questions::AnswerRefusal { code, field, message: why }) => {
                    let session_id = pending.item.session_id.clone();
                    let ev = RelayEvent::ApprovalRefused {
                        approval_id: id.clone(),
                        reason: "form_answer".into(),
                        field: field.into(),
                        peer_pid: peer.pid,
                    };
                    emit_event_locked(&st, &session_id, ev);
                    crate::relay_log!(
                        "[astrolabe-relay] answer refused; question stays pending. ApprovalId: {id_log}, Field: {field}, PeerPid: {}",
                        peer.pid
                    );
                    return refusal(code, format!(
                        "answer to {id} refused (form_answer): {}; the question stays pending",
                        log_text(&why)
                    ));
                }
            }
            if let Some(refused) = refuse_in_terminal(&st, &id, peer.pid, verb) {
                return refused;
            }
        } else if let Err(e) = &reason {
            let Some(pending) = st.approvals.get(&id) else {
                return refusal(ErrorCode::Gone, format!("approval {id} not found or already resolved"));
            };
            let session_id = pending.item.session_id.clone();
            let ev = RelayEvent::ApprovalRefused {
                approval_id: id.clone(),
                reason: "deny_reason".into(),
                field: "reason".into(),
                peer_pid: peer.pid,
            };
            emit_event_locked(&st, &session_id, ev);
            crate::relay_log!(
                "[astrolabe-relay] deny refused; item stays pending. ApprovalId: {id_log}, Reason: {e}, PeerPid: {}",
                peer.pid
            );
            return refusal(ErrorCode::BadReason, format!(
                "approval {id} refused (deny_reason): {e}; the item stays pending"
            ));
        }
        st.approvals.claim(&id, now).map(|p| {
            let writer = p.binding.as_ref().and_then(|b| writer_for_binding(&st, b));
            let waiter = if p.binding.is_none() {
                st.egress_waiters.remove(&id)
            } else {
                None
            };
            (p, writer, waiter)
        })
    };
    let Some((pending, writer, waiter)) = claimed else {
        return refusal(ErrorCode::Gone, format!("approval {id} not found or already resolved"));
    };
    // Recorded `child_exit` if this task is cancelled before step 7.
    let pending = ClaimedApproval::new(state, pending);
    // Refused above when it was an Err.
    let reason = reason.ok().flatten();

    // 3-6. Build the frame (lock already released), deliver it, and await the ack.
    let mut reason_delivered = false;
    let (decision, resolved_by, error) = match &pending.binding {
        Some(binding) => {
            let (line, decision) = match (&requested, answers) {
                (Some(option_id), _) => approval_response_frame(binding, option_id),
                (None, Some(answers)) => (question_answer_frame(binding, answers), Decision::Allow),
                (None, None) => (
                    deny_response_frame_with(binding, reason.as_deref()),
                    Decision::Deny,
                ),
            };
            reason_delivered = reason.is_some() && deny_reason_delivered(binding);
            // Never past the harness deadline: an allow written after Pi gave up on its
            // dialog would be recorded `allow` while Pi already applied its default.
            let budget = binding.write_budget(OPERATOR_WRITE_ACK_TIMEOUT, Instant::now());
            // Past the deadline already: queue nothing, or the stdin writer could still
            // deliver the frame before the ack wait notices the deadline.
            let result = if budget.is_zero() {
                reason_delivered = false;
                Err(WriteError::failed("the harness dialog already timed out"))
            } else {
                write_frames(
                    vec![OutFrame {
                        writer,
                        line,
                        cancel_on_timeout: decision == Decision::Allow,
                    }],
                    budget,
                )
                .await
                .pop()
                .unwrap_or_else(|| Err(WriteError::failed("no write result")))
            };
            if let Err(e) = &result {
                let what = if e.delivery_unknown {
                    "delivery unknown; recorded as answered"
                } else {
                    "not delivered; recorded as deny"
                };
                crate::relay_log!(
                    "[astrolabe-relay] {verb} {what}. ApprovalId: {id_log}, SessionId: {}, Error: {e}",
                    binding.session_id
                );
            }
            let (decision, resolved_by) = operator_write_outcome(decision, result.as_ref());
            (
                decision,
                resolved_by,
                result.err().map(|e| format!("approval {id}: {e}")),
            )
        }
        None => match waiter {
            Some(EgressWaiter {
                req_id,
                tx: WaiterTx::Egress(tx),
                ..
            }) => {
                let (resp, decision) =
                    egress_operator_response(&pending.item, &req_id, requested.as_deref());
                if tx.send(resp).is_ok() {
                    (decision, ResolvedBy::Operator, None)
                } else {
                    crate::relay_log!(
                        "[astrolabe-relay] egress waiter gone; recorded as deny. ApprovalId: {id_log}"
                    );
                    (
                        Decision::Deny,
                        ResolvedBy::WriteFailed,
                        Some(format!("approval {id}: egress requester disconnected")),
                    )
                }
            }
            Some(EgressWaiter {
                req_id,
                tx: WaiterTx::Hook(tx, sha),
                ..
            }) => {
                let (resp, decision) = crate::hook::hook_operator_response(
                    &pending.item,
                    &req_id,
                    &sha,
                    requested.as_deref(),
                    reason.as_deref(),
                );
                let carries_reason = resp.reason.is_some();
                if tx.send(resp).is_ok() {
                    reason_delivered = carries_reason;
                    (decision, ResolvedBy::Operator, None)
                } else {
                    crate::relay_log!(
                        "[astrolabe-relay] hook requester gone; recorded as deny. ApprovalId: {id_log}"
                    );
                    (
                        Decision::Deny,
                        ResolvedBy::WriteFailed,
                        Some(format!("approval {id}: hook requester disconnected")),
                    )
                }
            }
            None => (
                Decision::Deny,
                ResolvedBy::WriteFailed,
                Some(format!("approval {id}: no egress requester waiting")),
            ),
        },
    };

    // 7. Record.
    let pending = pending.settle();
    record_resolution_with(
        state,
        &pending,
        decision,
        resolved_by,
        Some(peer.pid),
        requested.as_deref(),
    );
    let data = Some(serde_json::json!({
        "id": pending.item.id,
        "decision": decision.as_str(),
        "resolvedBy": resolved_by,
        "reasonDelivered": reason_delivered && error.is_none(),
    }));
    match error {
        // The answer never reached the requester: recorded as a deny.
        Some(error) => OperatorResponse::failed(operator_error_code(resolved_by), error, data),
        None => OperatorResponse::success(data),
    }
}

/// The refusal of an Approve or an answer for an item whose session is handed off to a
/// terminal, which allows nothing. Called under the lock a handoff marks the session under,
/// so one landing between the mark and the handoff's drain is refused here, and the drain
/// denies the item.
fn refuse_in_terminal(st: &RelayState, id: &str, peer_pid: u32, verb: &str) -> Option<OperatorResponse> {
    let session_id = st.approvals.get(id)?.item.session_id.clone();
    let in_terminal = |s: &crate::sessions::TrackedSession| s.mode == SessionMode::Terminal;
    if !st.sessions.get(&session_id).is_some_and(in_terminal) {
        return None;
    }
    let ev = RelayEvent::ApprovalRefused {
        approval_id: id.into(),
        reason: "session_in_terminal".into(),
        field: "session_id".into(),
        peer_pid,
    };
    emit_event_locked(st, &session_id, ev);
    crate::relay_log!(
        "[astrolabe-relay] {verb} refused: session is handed off to a terminal. ApprovalId: {}, SessionId: {session_id}, PeerPid: {peer_pid}",
        log_text(id)
    );
    Some(refusal(ErrorCode::InTerminal, format!(
        "approval {id} refused (session_in_terminal): session {session_id} is handed off to a terminal; nothing was allowed"
    )))
}

/// What an operator answer is recorded as, from its frame's write result. A frame never
/// written is a deny. A frame whose write never finished may have reached the harness, so
/// the operator's own decision stands, marked `delivery_unknown`.
fn operator_write_outcome(
    decision: Decision,
    result: Result<&(), &WriteError>,
) -> (Decision, ResolvedBy) {
    match result {
        Ok(()) => (decision, ResolvedBy::Operator),
        Err(e) if e.delivery_unknown => (decision, ResolvedBy::DeliveryUnknown),
        Err(_) => (Decision::Deny, ResolvedBy::WriteFailed),
    }
}

/// The error code for an operator answer that did not cleanly reach its requester. A
/// `delivery_unknown` answer gets its own code, so a client does not advise a retry that
/// could repeat the tool call.
fn operator_error_code(resolved_by: ResolvedBy) -> ErrorCode {
    match resolved_by {
        ResolvedBy::DeliveryUnknown => ErrorCode::DeliveryUnknown,
        _ => ErrorCode::NotDelivered,
    }
}

async fn handle_other_request(
    state: &SharedRelay,
    peer: u32,
    req: OperatorRequest,
) -> OperatorResponse {
    // A session id is checked as on `session.sock` before any op acts on it, and the
    // refusal escapes it: the raw id would reach the reply and the relay log.
    if let OperatorRequest::Kill { session_id }
    | OperatorRequest::HandoffToTerminal { session_id }
    | OperatorRequest::HandoffToUi { session_id } = &req
        && !is_valid_session_id(session_id)
    {
        return refusal(
            ErrorCode::NoSession,
            format!("invalid session_id: {}", log_text(session_id)),
        );
    }
    match req {
        OperatorRequest::Kill { session_id } => {
            deny_and_drain(state, Some(&session_id), Some(peer)).await;
            let runtime = Arc::clone(&lock(state).runtime);
            let killed = match runtime.lock() {
                Ok(mut g) => g.kill_session(&session_id),
                Err(poisoned) => poisoned.into_inner().kill_session(&session_id),
            };
            // The killed child left `live` before its kill was sent; show that now rather
            // than after its reap, which can take up to `CHILD_REAP_TIMEOUT`.
            show_stopped(state, &session_id, killed);
            let data = Some(serde_json::json!({ "sessionId": session_id, "killed": killed }));
            if killed {
                OperatorResponse::success(data)
            } else {
                OperatorResponse::failed(
                    ErrorCode::NoSession,
                    format!("session {} not running", log_text(&session_id)),
                    data,
                )
            }
        }
        OperatorRequest::Stop => {
            deny_and_drain(state, None, Some(peer)).await;
            let mut st = lock(state);
            let killed = match st.runtime.lock() {
                Ok(mut g) => g.kill_all(),
                Err(poisoned) => poisoned.into_inner().kill_all(),
            };
            if let Some(tx) = st.shutdown_tx.take() {
                let _ = tx.send(());
            }
            OperatorResponse {
                ok: true,
                data: Some(serde_json::json!({ "stopping": true, "killedSessions": killed })),
                error: None,
                ..Default::default()
            }
        }
        OperatorRequest::StopIfIdle => stop_if_idle(state),
        OperatorRequest::HandoffToTerminal { session_id } => {
            match handoff_to_terminal(state, &session_id, Some(peer)).await {
                Ok(spec) => OperatorResponse {
                    ok: true,
                    data: Some(serde_json::json!({ "argv": spec.argv, "cwd": spec.cwd })),
                    error: None,
                    ..Default::default()
                },
                Err(e) => refusal(e.code, e.message),
            }
        }
        OperatorRequest::HandoffToUi { session_id } => {
            match handoff_to_ui(state, &session_id, false).await {
                Ok(sess) => {
                    let (port, nonce_res) = {
                        let st = lock(state);
                        let res = st.auth.lock().unwrap().mint_nonce(
                            PaneScope::Session,
                            sess.session_id.clone(),
                            Instant::now(),
                        );
                        (st.port, res)
                    };
                    match nonce_res {
                        Ok(nonce) => OperatorResponse {
                            ok: true,
                            data: Some(serde_json::json!({
                                "sessionId": sess.session_id,
                                "url": format!("http://127.0.0.1:{}/session/{}?nonce={}", port, sess.session_id, nonce),
                            })),
                            error: None,
                            ..Default::default()
                        },
                        Err(e) => refusal(ErrorCode::Internal, format!("mint nonce failed: {e}")),
                    }
                }
                Err(e) => refusal(e.code, e.message),
            }
        }
        OperatorRequest::SessionNew {
            harness,
            folder,
            space,
            model,
            permission_mode,
            preset,
            worktree,
            allow_folder,
        } => {
            let req = NewSession {
                harness,
                folder,
                space,
                model,
                permission_mode,
                preset,
                worktree,
                allow_folder,
            };
            match session_new(state, req).await {
                Ok(data) => OperatorResponse {
                    ok: true,
                    data: Some(data),
                    error: None,
                    ..Default::default()
                },
                Err(e) => OperatorResponse::failed(e.code, e.message, e.data),
            }
        }
        other => handle_sync_request(&mut lock(state), peer, other),
    }
}

/// `stop_if_idle`: stops the relay only when no session is live and no approval is pending.
/// The counts are read and `stopping` is set under one hold of the state lock; every session
/// start and every queued approval checks `stopping` under that lock, so nothing can begin
/// between the check and the stop. Nothing is drained or killed: there is nothing to.
fn stop_if_idle(state: &SharedRelay) -> OperatorResponse {
    let mut st = lock(state);
    let live = match st.runtime.lock() {
        Ok(g) => g.active_count(),
        Err(poisoned) => poisoned.into_inner().active_count(),
    };
    let pending = st.approvals.pending_count();
    if st.stopping {
        return refusal(
            ErrorCode::Stopping,
            "stop_if_idle: the relay is already stopping",
        );
    }
    if live > 0 || pending > 0 {
        return OperatorResponse::failed(
            ErrorCode::NotIdle,
            format!(
                "stop_if_idle: the relay has {live} live session(s) and {pending} pending approval(s)"
            ),
            Some(serde_json::json!({ "liveSessions": live, "pendingApprovals": pending })),
        );
    }
    st.stopping = true;
    if let Some(tx) = st.shutdown_tx.take() {
        let _ = tx.send(());
    }
    OperatorResponse::success(Some(
        serde_json::json!({ "stopping": true, "killedSessions": 0 }),
    ))
}

/// A `session_new` request, unpacked.
pub struct NewSession {
    pub harness: HarnessKind,
    pub folder: Option<String>,
    pub space: Option<String>,
    pub model: Option<String>,
    pub permission_mode: Option<String>,
    pub preset: Option<String>,
    pub worktree: bool,
    /// The resolved folder the person allowed for chats, as the refusal named it.
    pub allow_folder: Option<String>,
}

fn non_empty(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// `session_new`'s answer while the relay is stopping: the app starts a new relay and tries
/// once more, and the new relay waits for this one's `relay.lock`.
const STOPPING_START: &str = "session_new: the relay is stopping; start the session again";

/// Starts a new session: checks the request (start policy and folder grant), picks the id,
/// registers the session, and spawns its harness. Returns the reply `data` (`sessionId`,
/// `harness`, `cwd`, `space`). The relay makes no git worktree: a caller that wants one
/// creates it and passes its folder.
pub async fn session_new(
    state: &SharedRelay,
    req: NewSession,
) -> Result<serde_json::Value, RelayError> {
    let refused = |e: String| RelayError::new(ErrorCode::StartRefused, format!("session_new: {e}"));
    if req.worktree {
        return Err(refused(
            "worktree is not supported; the relay makes no git worktree. Create it and pass its folder".into(),
        ));
    }
    // Checked first so a start during shutdown is told so, then again at registration and
    // across the spawn, where it decides.
    if lock(state).stopping {
        return Err(RelayError::new(ErrorCode::Stopping, STOPPING_START));
    }
    // Model and mode go to the policy exactly as sent: an empty or padded value is refused
    // by name, never read as "none". Omit a field to get the default.
    let model = req.model;
    let permission_mode = req.permission_mode;
    let preset = req.preset;
    let space = non_empty(req.space);
    crate::start_policy::check_start(req.harness, model.as_deref(), permission_mode.as_deref())
        .and_then(|()| crate::start_policy::check_preset(req.harness, preset.as_deref()))
        .map_err(refused)?;
    if req.harness == HarnessKind::Acp {
        let has_test_override = {
            let rt = lock(state).runtime.clone();
            lock_runtime(&rt).has_acp_test_cmd()
        };
        if !has_test_override {
            crate::acp::resolve_preset_on_path(preset.as_deref()).map_err(refused)?;
        }
    }
    let (default_cwd, allowed_roots, allowed_folders) = {
        let st = lock(state);
        (st.default_cwd.clone(), st.allowed_roots.clone(), st.allowed_folders.clone())
    };
    // An absent or blank folder means the default; any other value is checked as sent.
    let requested = match req.folder {
        Some(f) if !f.trim().is_empty() => PathBuf::from(f),
        _ => default_cwd.clone(),
    };
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    let cwd = match crate::start_policy::check_folder(
        &requested,
        &default_cwd,
        &allowed_roots,
        &allowed_folders,
        euid,
    ) {
        Ok(cwd) => cwd,
        Err(e) => match e.could_allow {
            // The person allowed exactly the folder this resolves to now, so a link moved
            // since they were asked allows nothing.
            Some(folder) if req.allow_folder.as_deref().is_some_and(|a| std::path::Path::new(a) == folder) => {
                // Written without the state lock: no fsync runs under it.
                let file = lock(state).allowed_folders_file.clone();
                let folders = crate::start_policy::allow_folder(&file, &folder, euid)
                    .map_err(refused)?;
                {
                    let mut st = lock(state);
                    for f in folders {
                        if !st.allowed_folders.contains(&f) {
                            st.allowed_folders.push(f);
                        }
                    }
                }
                crate::relay_log!(
                    "[astrolabe-relay] the operator allowed a folder for chats. Folder: {}",
                    log_text(&folder.display().to_string())
                );
                folder
            }
            Some(folder) => {
                return Err(RelayError {
                    data: Some(serde_json::json!({ "folder": folder })),
                    ..RelayError::new(
                        ErrorCode::FolderNotAllowed,
                        format!("session_new: {}", e.message),
                    )
                });
            }
            None => return Err(refused(e.message)),
        },
    };

    let (session_id, tracked) = {
        let mut st = lock(state);
        if st.stopping {
            return Err(RelayError::new(ErrorCode::Stopping, STOPPING_START));
        }
        st.last_activity = Instant::now();
        let session_id = st.sessions.mint_session_id(req.harness);
        let tracked = st.sessions.register(TrackedSession {
            space: space.clone(),
            model,
            permission_mode,
            preset,
            ..TrackedSession::new(&session_id, req.harness, cwd.clone())
        });
        st.write_state_file();
        (session_id, tracked)
    };
    crate::relay_log!(
        "[astrolabe-relay] session_new registered. SessionId: {session_id}, Harness: {:?}, Cwd: {}",
        tracked.harness,
        cwd.display()
    );

    let (runtime, events_tx, log, fallback_seq, blocked) = {
        let st = lock(state);
        (
            Arc::clone(&st.runtime),
            st.events_tx.clone(),
            st.event_log.clone(),
            Arc::clone(&st.fallback_seq),
            Arc::clone(&st.blocked_pids),
        )
    };
    let plan = spawn_plan_for(state, &runtime, &session_id).await;
    // The state lock is held from the stopping check through the spawn (state, then runtime,
    // as every nested take), so shutdown either sets `stopping` first and the start is
    // refused, or after, and its `kill_all` ends the child spawned here.
    let spawned = {
        let mut st = lock(state);
        if st.stopping {
            st.sessions.observe(&session_id, Observed::Gone);
            st.write_state_file();
            return Err(RelayError::new(ErrorCode::Stopping, STOPPING_START));
        }
        let spawned = lock_runtime(&runtime).ensure_session(
            &session_id,
            cwd.clone(),
            plan,
            events_tx,
            log,
            fallback_seq,
            blocked,
        );
        drop(st);
        spawned
    };
    if let Err(e) = spawned {
        let mut st = lock(state);
        st.sessions.observe(&session_id, Observed::Gone);
        st.write_state_file();
        return Err(format!(
            "session_new: {session_id} registered but its harness failed to start: {e}"
        )
        .into());
    }
    #[cfg(any(test, feature = "test-seams"))]
    post_spawn_barrier(state).await;
    {
        // Only a session still `Starting` becomes `Idle` (`phase::next_state`).
        let mut st = lock(state);
        st.sessions
            .observe(&session_id, Observed::Spawned { after_handoff: false });
        st.write_state_file();
    }

    Ok(serde_json::json!({
        "sessionId": session_id,
        "harness": tracked.harness,
        "cwd": cwd,
        "space": space,
    }))
}

/// The `ps` reply: every registered session, oldest first, each with `live` and `pid` from
/// the runtime.
pub fn ps_data(st: &RelayState) -> serde_json::Value {
    let live = match st.runtime.lock() {
        Ok(g) => g.list_sessions(),
        Err(poisoned) => poisoned.into_inner().list_sessions(),
    };
    let sessions: Vec<serde_json::Value> = st
        .sessions
        .list()
        .into_iter()
        .map(|s| {
            let running = live.iter().find(|l| l.session_id == s.session_id);
            let mut v = serde_json::to_value(&s).unwrap_or_default();
            v["live"] = serde_json::json!(running.is_some());
            v["pid"] = serde_json::json!(running.and_then(|l| l.pid));
            v
        })
        .collect();
    serde_json::json!({
        "relayPid": std::process::id(),
        "port": st.port,
        "registry": if st.sessions.is_persistent() { "ok" } else { "read-only" },
        "sessions": sessions,
    })
}

fn handle_sync_request(st: &mut RelayState, peer: u32, req: OperatorRequest) -> OperatorResponse {
    let now = Instant::now();
    st.last_activity = now;
    match req {
        OperatorRequest::Status => {
            let live_sessions = match st.runtime.lock() {
                Ok(g) => g.active_count(),
                Err(poisoned) => poisoned.into_inner().active_count(),
            };
            let event_log = match &st.event_log_state {
                EventLogState::Ok => "ok",
                EventLogState::Disabled(_) => "disabled",
            };
            OperatorResponse {
                ok: true,
                data: Some(serde_json::json!({
                    "relayPid": std::process::id(),
                    "peerPid": peer,
                    "activeLeases": st.sessions.active_lease_count(),
                    "liveSessions": live_sessions,
                    "pendingApprovals": st.approvals.pending_count(),
                    "eventLog": event_log,
                    "features": astrolabe_protocol::FEATURES,
                    "acpPresets": crate::acp::installed_presets(),
                })),
                error: None,
                ..Default::default()
            }
        }
        OperatorRequest::Ps => OperatorResponse {
            ok: true,
            data: Some(ps_data(st)),
            error: None,
            ..Default::default()
        },
        OperatorRequest::HandoffToUi { session_id } => {
            match st.sessions.handoff_to_ui(&session_id, std::process::id()) {
                Ok(sess) => {
                    st.write_state_file();
                    match st.auth.lock().unwrap().mint_nonce(
                        PaneScope::Session,
                        sess.session_id.clone(),
                        now,
                    ) {
                        Ok(nonce) => OperatorResponse {
                            ok: true,
                            data: Some(serde_json::json!({
                                "sessionId": sess.session_id,
                                "url": format!("http://127.0.0.1:{}/session/{}?nonce={}", st.port, sess.session_id, nonce),
                            })),
                            error: None,
                            ..Default::default()
                        },
                        Err(e) => refusal(ErrorCode::Internal, format!("mint nonce failed: {e}")),
                    }
                }
                Err(e) => refusal(e.code, e.message),
            }
        }
        OperatorRequest::MintPaneNonce { scope, target } => {
            let parsed = match scope.as_str() {
                "session" => Some(PaneScope::Session),
                "doc" => Some(PaneScope::Doc),
                _ => None,
            };
            match parsed {
                Some(ps) => match st.auth.lock().unwrap().mint_nonce(ps, target.clone(), now) {
                    Ok(nonce) => {
                        let url = format!(
                            "http://127.0.0.1:{}{}{}?nonce={}",
                            st.port,
                            ps.cookie_path(),
                            target,
                            nonce
                        );
                        OperatorResponse {
                            ok: true,
                            data: Some(serde_json::json!({ "url": url, "scope": scope })),
                            error: None,
                            ..Default::default()
                        }
                    }
                    Err(e) => refusal(ErrorCode::Internal, format!("mint nonce failed: {e}")),
                },
                None => refusal(ErrorCode::VersionMismatch, format!(
                    "invalid pane scope: {scope} (expected session|doc)"
                )),
            }
        }
        other => refusal(ErrorCode::VersionMismatch, format!("operation not yet wired: {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_operator_line_names_its_protocol_or_is_taken_as_zero() {
        use astrolabe_protocol::OperatorRequest;
        let (p, req) = super::parse_operator_line(r#"{"op":"status","protocol":1}"#).unwrap();
        assert_eq!((p, req), (1, OperatorRequest::Status));
        let (p, _) = super::parse_operator_line(r#"{"op":"status"}"#).unwrap();
        assert_eq!(p, 0, "an app from before the hello");
        let (p, _) = super::parse_operator_line(r#"{"op":"status","protocol":"x"}"#).unwrap();
        assert_eq!(p, 0, "a protocol that is not a number counts as none");
        assert!(super::parse_operator_line(r#"{"op":"hello"}"#).is_err());
        assert!(
            super::parse_operator_line(r#"{"op":"kill","session_id":"a","session_id":"b"}"#).is_err(),
            "a duplicate key is still refused"
        );
    }

    #[test]
    fn a_write_result_maps_to_its_recorded_outcome_and_error_code() {
        use super::{WriteError, operator_error_code, operator_write_outcome};
        let unknown = WriteError {
            message: "x".into(),
            delivery_unknown: true,
        };
        let failed = WriteError::failed("x");
        let cases = [
            (Ok(&()), (Decision::Allow, ResolvedBy::Operator)),
            (Err(&unknown), (Decision::Allow, ResolvedBy::DeliveryUnknown)),
            (Err(&failed), (Decision::Deny, ResolvedBy::WriteFailed)),
        ];
        for (result, want) in cases {
            assert_eq!(operator_write_outcome(Decision::Allow, result), want);
        }
        assert_eq!(
            operator_write_outcome(Decision::Deny, Err(&unknown)),
            (Decision::Deny, ResolvedBy::DeliveryUnknown)
        );
        assert_eq!(
            operator_error_code(ResolvedBy::DeliveryUnknown),
            ErrorCode::DeliveryUnknown
        );
        assert_eq!(
            operator_error_code(ResolvedBy::WriteFailed),
            ErrorCode::NotDelivered
        );
    }

    #[tokio::test]
    async fn a_claimed_frame_that_never_finishes_is_delivery_unknown() {
        use crate::runtime::FrameGate;
        use std::time::Duration;
        use tokio::sync::oneshot;
        // The writer took the frame (begin_write) and then never reports an outcome.
        let (tx, rx) = oneshot::channel::<std::io::Result<()>>();
        let gate = FrameGate::new();
        assert!(gate.begin_write());
        let deadline = tokio::time::Instant::now() + Duration::from_millis(20);
        let err = super::await_ack(rx, deadline, Some(gate), Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(err.delivery_unknown, "{err}");
        assert!(err.to_string().contains("delivery unknown"), "{err}");
        drop(tx);

        // A claimed frame whose write finishes inside the limit still reports success.
        let (tx, rx) = oneshot::channel::<std::io::Result<()>>();
        let gate = FrameGate::new();
        assert!(gate.begin_write());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            let _ = tx.send(Ok(()));
        });
        let deadline = tokio::time::Instant::now() + Duration::from_millis(10);
        assert_eq!(
            super::await_ack(rx, deadline, Some(gate), Duration::from_secs(5)).await,
            Ok(())
        );

        // An unclaimed frame past the deadline is cancelled: a plain failure, not unknown.
        let (_tx, rx) = oneshot::channel::<std::io::Result<()>>();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(10);
        let err = super::await_ack(rx, deadline, Some(FrameGate::new()), Duration::from_secs(5))
            .await
            .unwrap_err();
        assert!(!err.delivery_unknown, "{err}");
    }

    #[tokio::test]
    async fn a_failed_state_write_is_retried_until_it_works() {
        let dir = std::env::temp_dir().join(format!("astrolabe-state-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let handles = start(RelayConfig {
            state_dir: dir.clone(),
            port: 0,
            approver_policy: ApproverPolicy::herdr_gui(),
            approval_ttl_override: None,
            harness_bins: HarnessBins::default(),
            default_cwd: dir.clone(),
            allowed_roots: Vec::new(),
            spawn_approval_ticker: false,
            warm_pi_pool: false,
            bind_session_sock: false,
        })
        .unwrap();
        // A file where state.json's folder should be: writes fail until it is gone.
        let blocker = dir.join("blocked");
        std::fs::write(&blocker, b"").unwrap();
        let path = blocker.join("state.json");
        {
            let mut st = lock(&handles.state);
            st.state_writer = FileWriter::start(path.clone(), "state.json");
            st.sessions.register(TrackedSession::new(
                "cc-1",
                astrolabe_protocol::HarnessKind::ClaudeCode,
                dir.clone(),
            ));
            st.write_state_file();
        }
        assert!(
            !flush_writes(&handles.state, Duration::from_millis(300)),
            "the write cannot land yet"
        );
        assert!(lock(&handles.state).writes_behind(), "the failed write is still pending");
        assert!(!path.exists());

        std::fs::remove_file(&blocker).unwrap();
        assert!(
            flush_writes(&handles.state, Duration::from_secs(5)),
            "the writer's retry lands once the folder can exist"
        );
        assert!(!lock(&handles.state).writes_behind(), "a retry that works clears it");
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.contains("cc-1"), "{written}");
        for task in handles.tasks {
            task.abort();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A relay that stops through `shutdown` leaves the event log's clean-stop marker, so the
    /// next relay on the folder carries on at the next seq with no gap.
    #[tokio::test]
    async fn a_relay_restart_after_shutdown_continues_the_event_seqs() {
        let dir = std::env::temp_dir().join(format!("astrolabe-clean-stop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config = || RelayConfig {
            state_dir: dir.clone(),
            port: 0,
            approver_policy: ApproverPolicy::herdr_gui(),
            approval_ttl_override: None,
            harness_bins: HarnessBins::default(),
            default_cwd: dir.clone(),
            allowed_roots: Vec::new(),
            spawn_approval_ticker: false,
            warm_pi_pool: false,
            bind_session_sock: false,
        };
        let delta = |text: &str| RelayEvent::TurnDelta {
            session_id: "cc-1".into(),
            message_id: "m".into(),
            kind: "text".into(),
            delta: text.into(),
            block_index: None,
            parent_tool_use_id: None,
        };
        let handles = start(config()).unwrap();
        emit_event(&handles.state, "cc-1", delta("a"));
        let last = emit_event(&handles.state, "cc-1", delta("b")).seq;
        shutdown(&handles.state).await;
        for t in handles.tasks {
            t.abort();
        }
        assert_eq!(
            std::fs::read_to_string(dir.join("events.jsonl.clean")).unwrap(),
            format!("{last}\n")
        );

        let handles = start(config()).unwrap();
        assert_eq!(emit_event(&handles.state, "cc-1", delta("c")).seq, last + 1);
        let (_rx, w) = subscribe_and_replay(&handles.state, "cc-1", last);
        assert_eq!(w.needs_reseed, None);
        shutdown(&handles.state).await;
        for t in handles.tasks {
            t.abort();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn disabled_event_log_signals_reseed_on_replay_and_lag_catchup() {
        let dir = std::env::temp_dir()
            .join(format!("astrolabe-disabled-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let handles = start(RelayConfig {
            state_dir: dir.clone(),
            port: 0,
            approver_policy: ApproverPolicy::herdr_gui(),
            approval_ttl_override: None,
            harness_bins: HarnessBins::default(),
            default_cwd: dir.clone(),
            allowed_roots: Vec::new(),
            spawn_approval_ticker: false,
            warm_pi_pool: false,
            bind_session_sock: false,
        })
        .unwrap();

        {
            let mut st = lock(&handles.state);
            st.event_log = None;
            st.event_log_state = EventLogState::Disabled("test".into());
            st.fallback_seq.store(7, Ordering::Relaxed);
        }

        // Initial subscribe (last_seq = 0): no reseed, reports latest_seq from fallback_seq.
        let (_rx0, w0) = subscribe_and_replay(&handles.state, "cc-1", 0);
        assert_eq!(w0.needs_reseed, None);
        assert_eq!(w0.earliest_seq, 0);
        assert_eq!(w0.latest_seq, 7);
        assert!(w0.events.is_empty());

        // Reconnect subscribe (last_seq > 0): explicit event_log_disabled reseed.
        let (_rx5, w5) = subscribe_and_replay(&handles.state, "cc-1", 5);
        assert_eq!(w5.needs_reseed, Some("event_log_disabled"));
        assert_eq!(w5.earliest_seq, 0);
        assert_eq!(w5.latest_seq, 7);
        assert!(w5.events.is_empty());

        // Lag catch-up (replay_window, even if last_seq == 0): explicit event_log_disabled reseed.
        let lag = replay_window(&handles.state, "cc-1", 0);
        assert_eq!(lag.needs_reseed, Some("event_log_disabled"));
        assert_eq!(lag.earliest_seq, 0);
        assert_eq!(lag.latest_seq, 7);
        assert!(lag.events.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn requester_text_cannot_forge_a_log_line() {
        use super::log_text;
        let forged = "local\n[astrolabe-relay] egress ask attributed by peer. SessionId: pi-x";
        let logged = log_text(forged);
        assert!(!logged.contains('\n'), "{logged}");
        assert!(logged.starts_with(r"local\n[astrolabe-relay]"), "{logged}");
        assert_eq!(log_text("a\r\tb\u{1b}[31m"), r"a\r\tb\u{1b}[31m");
        // Ordinary text, including non-ASCII, is left as it is.
        assert_eq!(log_text("pi-a café.example"), "pi-a café.example");
    }

    /// CAM-2594: a real call site, not just `log_text`, keeps requester text on one line. An
    /// egress ask whose hostname is too long is denied unqueued and logs its `req_id`; a
    /// `req_id` carrying a newline and an escape must come out escaped.
    #[tokio::test]
    async fn a_logged_requester_id_with_control_characters_is_escaped() {
        let dir = std::env::temp_dir().join(format!("astrolabe-log-ctl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let handles = start(RelayConfig {
            state_dir: dir.clone(),
            port: 0,
            approver_policy: ApproverPolicy::herdr_gui(),
            approval_ttl_override: None,
            harness_bins: HarnessBins::default(),
            default_cwd: dir.clone(),
            allowed_roots: Vec::new(),
            spawn_approval_ticker: false,
            warm_pi_pool: false,
            bind_session_sock: false,
        })
        .unwrap();
        let req = astrolabe_protocol::EgressRequest {
            req_id: "r1\n[astrolabe-relay] forged\u{1b}[31m".into(),
            session_id: "pi-a".into(),
            space_id: String::new(),
            hostname: "a".repeat(crate::egress::HOSTNAME_MAX + 1),
            port: 443,
            process: "curl".into(),
            thread_child: false,
        };
        let (mut client, server) = UnixStream::pair().unwrap();
        client
            .write_all((serde_json::to_string(&req).unwrap() + "\n").as_bytes())
            .await
            .unwrap();
        crate::logline::capture::start();
        handle_egress_conn(server, Arc::clone(&handles.state))
            .await
            .unwrap();
        let lines = crate::logline::capture::take();
        let mut answer = String::new();
        BufReader::new(client).read_line(&mut answer).await.unwrap();
        assert!(answer.contains(r#""decision":"deny""#), "{answer}");

        let line = lines
            .iter()
            .find(|l| l.contains("egress hostname over"))
            .unwrap_or_else(|| panic!("the call site logged nothing: {lines:?}"));
        let expected_prefix = format!(
            r"ReqId: r1\n[astrolabe-relay] forged\u{{1b}}[31m, PeerPid: {:?}",
            Some(std::process::id())
        );
        assert!(
            line.ends_with(&expected_prefix)
                || line.ends_with(r"ReqId: r1\n[astrolabe-relay] forged\u{1b}[31m, PeerPid: None"),
            "{line:?}"
        );
        assert!(!line.contains(['\n', '\u{1b}']), "{line:?}");

        shutdown(&handles.state).await;
        for t in handles.tasks {
            t.abort();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The connector attribution gets in production is the audit-token peer read at accept,
    /// and through `EgressConnector` it reports an exited process as gone.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn the_production_connector_reports_an_exited_process_as_gone() {
        use super::{EgressConnector, EgressPeer, read_egress_peer};
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("astro-conn-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let mut child = std::process::Command::new("/usr/bin/perl")
            .args([
                "-MIO::Socket::UNIX",
                "-e",
                r#"my $c = IO::Socket::UNIX->new(Peer => $ARGV[0]) or die; <STDIN>;"#,
            ])
            .arg(&path)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let peer: EgressPeer = read_egress_peer(&stream).expect("peer read at accept");
        assert_eq!(EgressConnector::pid(&peer), child.id());
        assert!(EgressConnector::still_alive(&peer));
        child.stdin.take().unwrap().write_all(b"\n").unwrap();
        child.wait().unwrap();
        assert!(!EgressConnector::still_alive(&peer));
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn request_lines_are_read_up_to_the_limit_and_refused_past_it() {
        use super::{RequestLine, read_request_line};
        let read =
            |bytes: Vec<u8>| async move { read_request_line(bytes.as_slice(), 8).await.unwrap() };
        assert_eq!(read(Vec::new()).await, RequestLine::Closed);
        assert_eq!(
            read(b"1234567\n".to_vec()).await,
            RequestLine::Line("1234567\n".into())
        );
        assert_eq!(
            read(b"12345678".to_vec()).await,
            RequestLine::Line("12345678".into())
        );
        assert_eq!(read(b"123456789".to_vec()).await, RequestLine::TooLong);
        assert_eq!(read(b"12345678\n".to_vec()).await, RequestLine::TooLong);
        // The limit falls inside a multi-byte character: still TooLong, not a UTF-8 error.
        let mut cut = b"1234567".to_vec();
        cut.extend_from_slice("é".as_bytes());
        cut.push(b'\n');
        assert_eq!(read(cut).await, RequestLine::TooLong);
        // A short line that is not UTF-8 is an InvalidData error.
        let err = read_request_line(&b"\xff\xfe\n"[..], 8).await.unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(
            read(b"ab\ncd".to_vec()).await,
            RequestLine::Line("ab\n".into())
        );
    }
    use super::*;

    #[test]
    fn harness_timeout_caps_ttl_below_the_write_ack_window() {
        let ack = OPERATOR_WRITE_ACK_TIMEOUT;
        // No harness timeout: the relay's own TTL.
        assert_eq!(
            approval_ttl(3_600_000, None, None),
            Duration::from_secs(3600)
        );
        // Pi timeout of 60 s: expire 2 s early so a just-in-time claim still lands in time.
        assert_eq!(
            approval_ttl(3_600_000, Some(60_000), None),
            Duration::from_secs(60) - ack
        );
        // The cap never raises a TTL that was already shorter.
        assert_eq!(
            approval_ttl(10_000, Some(60_000), None),
            Duration::from_secs(10)
        );
        // A timeout at or under the ack window floors at a small positive TTL.
        assert_eq!(
            approval_ttl(3_600_000, Some(2_000), None),
            HARNESS_TTL_FLOOR
        );
        assert_eq!(approval_ttl(3_600_000, Some(500), None), HARNESS_TTL_FLOOR);
        assert_eq!(
            approval_ttl(3_600_000, Some(2_100), None),
            HARNESS_TTL_FLOOR,
            "100 ms left after the ack window is under the floor"
        );
        // The test/debug cap applies last.
        assert_eq!(
            approval_ttl(3_600_000, Some(60_000), Some(Duration::from_millis(200))),
            Duration::from_millis(200)
        );
        // Every result leaves the ack window inside the harness timeout when it can.
        for t in [2_300u64, 5_000, 60_000] {
            let ttl = approval_ttl(3_600_000, Some(t), None);
            assert!(
                ttl + ack <= Duration::from_millis(t),
                "timeout {t}: ttl {ttl:?}"
            );
        }
    }

    #[test]
    fn accept_errors_split_into_transient_and_fatal() {
        use std::io::{Error, ErrorKind};
        for transient in [
            Error::from(ErrorKind::ConnectionAborted),
            Error::from(ErrorKind::Interrupted),
            Error::from(ErrorKind::WouldBlock),
            Error::from_raw_os_error(libc::EMFILE),
            Error::from_raw_os_error(libc::ENFILE),
            Error::from_raw_os_error(libc::ENOBUFS),
        ] {
            assert!(!accept_error_is_fatal(&transient), "{transient:?}");
        }
        for fatal in [
            Error::from_raw_os_error(libc::EBADF),
            Error::from_raw_os_error(libc::EINVAL),
            Error::from_raw_os_error(libc::ENOTSOCK),
        ] {
            assert!(accept_error_is_fatal(&fatal), "{fatal:?}");
        }
    }

    /// The relay binary builds its config with `binary_config`: the operator's files in
    /// the state dir reach the relay config.
    #[test]
    fn the_binary_config_carries_the_state_dir_files() {
        use super::binary_config;
        use std::os::unix::fs::PermissionsExt;
        use std::path::{Path, PathBuf};
        let private = |p: &Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap()
        };
        // SAFETY: geteuid has no preconditions and cannot fail.
        let euid = unsafe { libc::geteuid() };
        let state = crate::start_policy::test_base()
            .join(format!("astrolabe-binary-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        private(&state, 0o700);
        let state = state.canonicalize().unwrap();
        let cfg = state.join("claude-cfg");
        std::fs::create_dir(&cfg).unwrap();
        private(&cfg, 0o700);
        let files = [
            (
                "claude-config-dir.json",
                serde_json::to_string(&cfg).unwrap(),
            ),
            (
                "allowed-roots.json",
                serde_json::to_string(&[&state]).unwrap(),
            ),
        ];
        for (name, body) in files {
            std::fs::write(state.join(name), body).unwrap();
            private(&state.join(name), 0o600);
        }

        let config = binary_config(&state, Path::new("/home/op"), 4242, None, euid);
        assert_eq!(config.harness_bins.claude_config_dir, Some(cfg.clone()));
        assert_eq!(config.allowed_roots, vec![state.clone()]);
        assert_eq!(config.state_dir, state);
        assert_eq!(config.default_cwd, PathBuf::from("/home/op/Projects"));
        assert_eq!(config.port, 4242);
        assert!(config.spawn_approval_ticker && config.warm_pi_pool);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[tokio::test]
    async fn handle_session_send_returns_error_on_spawn_failure_without_emitting_user_message() {
        let dir = std::env::temp_dir().join(format!(
            "astrolabe-send-fail-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let handles = start(RelayConfig {
            state_dir: dir.clone(),
            port: 0,
            approver_policy: ApproverPolicy::exact_for_tests(Vec::new()),
            approval_ttl_override: None,
            harness_bins: HarnessBins {
                claude: PathBuf::from("/nonexistent/claude-binary-for-test"),
                pi: PathBuf::from("/nonexistent/pi-binary-for-test"),
                claude_config_dir: None,
            },
            default_cwd: dir.clone(),
            allowed_roots: vec![dir.clone()],
            spawn_approval_ticker: false,
            warm_pi_pool: false,
            bind_session_sock: false,
        })
        .unwrap();

        let res = handle_session_send(
            &handles.state,
            "cc-fail",
            "hello".into(),
            None,
            Some("cid-fail".into()),
        )
        .await;
        assert!(res.is_err(), "expected spawn failure error, got {res:?}");

        let window = replay_window(&handles.state, "cc-fail", 0);
        assert!(
            !window
                .events
                .iter()
                .any(|e| matches!(e.event, RelayEvent::UserMessage { .. })),
            "failed send must not emit a phantom UserMessage: {:?}",
            window.events
        );

        shutdown(&handles.state).await;
        for t in handles.tasks {
            t.abort();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// CAM-2823: `finish` returns only once every connection task has stopped. Work a task
    /// is in the middle of completes first; work after its next await never runs.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn conn_tasks_finish_waits_for_in_flight_work_and_cancels_the_rest() {
        let dir = std::env::temp_dir().join(format!("astrolabe-conns-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let conns = ConnTasks::default();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let in_flight = dir.join("in-flight");
        // Mid-write when shutdown comes: a blocking stretch with no await, then the write.
        conns.spawn({
            let path = in_flight.clone();
            async move {
                started_tx.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(200));
                std::fs::write(&path, "done").unwrap();
            }
        });
        let late = dir.join("late");
        // Waiting at an await when shutdown comes: its write must never happen.
        conns.spawn({
            let path = late.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(300)).await;
                std::fs::write(&path, "late").unwrap();
            }
        });
        started_rx.recv().unwrap();
        assert_eq!(conns.len(), 2);
        conns.finish().await;
        assert!(
            in_flight.exists(),
            "the write in progress finished before finish returned"
        );
        assert!(conns.is_empty());
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!late.exists(), "no write landed after finish returned");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A writer that, when the answer is first written, reads `state.json` from disk (no
    /// flush: what a client would see that instant) and records it; then succeeds or fails.
    struct StateAtWrite {
        path: PathBuf,
        seen: Option<String>,
        fail: bool,
    }

    impl tokio::io::AsyncWrite for StateAtWrite {
        fn poll_write(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<std::io::Result<usize>> {
            if self.seen.is_none() {
                self.seen = Some(std::fs::read_to_string(&self.path).unwrap_or_default());
            }
            std::task::Poll::Ready(if self.fail {
                Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
            } else {
                Ok(buf.len())
            })
        }
        fn poll_flush(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
        fn poll_shutdown(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
    }

    /// A relay with a live fake Pi child for `pi-a`, and that child's key.
    async fn relay_with_live_pi(tag: &str) -> (PathBuf, RelayHandles, ChildKey) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("astro-grant-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("frames.jsonl"), "").unwrap();
        std::fs::write(dir.join("stdin.log"), "").unwrap();
        let harness = dir.join("harness.sh");
        let fake = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/fake-harness.sh")
            .canonicalize()
            .unwrap();
        std::fs::write(
            &harness,
            format!(
                "#!/bin/bash\nexport FAKE_FRAMES='{}' FAKE_STDIN_LOG='{}' FAKE_MODE=serve\nexec '{}' \"$@\"\n",
                dir.join("frames.jsonl").display(),
                dir.join("stdin.log").display(),
                fake.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&harness, std::fs::Permissions::from_mode(0o755)).unwrap();
        let handles = start(RelayConfig {
            state_dir: dir.clone(),
            port: 0,
            approver_policy: ApproverPolicy::exact_for_tests(Vec::new()),
            approval_ttl_override: None,
            harness_bins: HarnessBins {
                claude: harness.clone(),
                pi: harness,
                claude_config_dir: None,
            },
            default_cwd: dir.clone(),
            allowed_roots: vec![dir.clone()],
            spawn_approval_ticker: false,
            warm_pi_pool: false,
            bind_session_sock: false,
        })
        .unwrap();
        handle_client_command(
            &handles.state,
            ClientCommand::PromptSend {
                session_id: "pi-a".into(),
                text: "hi".into(),
                behavior: None,
            },
        )
        .await;
        let deadline = Instant::now() + Duration::from_secs(5);
        let generation = loop {
            let runtime = Arc::clone(&lock(&handles.state).runtime);
            if let Some(g) = lock_runtime(&runtime).generation_of("pi-a") {
                break g;
            }
            assert!(Instant::now() < deadline, "pi-a never went live");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        let key = ("pi-a".to_string(), generation);
        // As an attributed ask from this child would: its grants are then shown.
        lock(&handles.state).network.confirm(&key);
        (dir, handles, key)
    }

    fn session_allow() -> EgressResponse {
        EgressResponse {
            req_id: "r1".into(),
            decision: "allow".into(),
            scope: ApprovalScope::Session,
            ttl_ms: None,
        }
    }

    async fn finish_relay(dir: PathBuf, handles: RelayHandles) {
        shutdown(&handles.state).await;
        for t in handles.tasks {
            t.abort();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// CAM-2594: the requester's sandbox may enforce a session-scope host as soon as it reads
    /// the allow, so `state.json` on disk lists the grant before the allow is written.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_session_grant_is_in_state_json_before_the_allow_is_written() {
        let (dir, handles, key) = relay_with_live_pi("listed").await;
        let mut w = StateAtWrite {
            path: dir.join("state.json"),
            seen: None,
            fail: false,
        };
        deliver_egress_answer(
            &handles.state,
            &mut w,
            "eg_1",
            Some(key),
            "a.example.invalid".into(),
            &session_allow(),
        )
        .await
        .unwrap();
        let seen: serde_json::Value = serde_json::from_str(w.seen.as_deref().unwrap()).unwrap();
        let grants = &seen["sessions"]["pi-a"]["network"]["sessionGrants"];
        assert_eq!(grants[0]["host"], "a.example.invalid", "state.json at write: {seen}");
        assert_eq!(grants[0]["approvalId"], "eg_1");
        finish_relay(dir, handles).await;
    }

    /// An allow that could not be written grants nothing: the grant listed for it is taken
    /// back, and `state.json` no longer shows it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_session_grant_whose_allow_was_not_written_is_taken_back() {
        let (dir, handles, key) = relay_with_live_pi("undelivered").await;
        let mut w = StateAtWrite {
            path: dir.join("state.json"),
            seen: None,
            fail: true,
        };
        let res = deliver_egress_answer(
            &handles.state,
            &mut w,
            "eg_2",
            Some(key),
            "b.example.invalid".into(),
            &session_allow(),
        )
        .await;
        assert!(res.is_err());
        assert_eq!(lock(&handles.state).network.held_for("pi-a"), 0);
        assert!(flush_writes(&handles.state, Duration::from_secs(5)));
        let after: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap())
                .unwrap();
        assert_eq!(
            after["sessions"]["pi-a"]["network"]["sessionGrants"],
            serde_json::json!([]),
            "{after}"
        );
        finish_relay(dir, handles).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn spawn_plan_for_preserves_valid_opaque_ids_for_acp_and_codex_only() {
        let (dir, handles, _key) = relay_with_live_pi("opaque-ids").await;
        let runtime = Arc::clone(&lock(&handles.state).runtime);
        {
            let mut st = lock(&handles.state);
            st.sessions.register(TrackedSession {
                harness_session_id: Some("acp-sess-1".into()),
                ..TrackedSession::new("acp-1", HarnessKind::Acp, dir.clone())
            });
            st.sessions.register(TrackedSession {
                harness_session_id: Some("codex_thread:1.2".into()),
                ..TrackedSession::new("cx-1", HarnessKind::Codex, dir.clone())
            });
            st.sessions.register(TrackedSession {
                harness_session_id: Some("../bad".into()),
                ..TrackedSession::new("acp-bad1", HarnessKind::Acp, dir.clone())
            });
            st.sessions.register(TrackedSession {
                harness_session_id: Some("bad\nid".into()),
                ..TrackedSession::new("cx-bad1", HarnessKind::Codex, dir.clone())
            });
            st.sessions.register(TrackedSession {
                harness_session_id: Some("acp-sess-1".into()),
                ..TrackedSession::new("cc-nonuuid", HarnessKind::ClaudeCode, dir.clone())
            });
            let uuid = "0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f01".to_string();
            st.sessions.register(TrackedSession {
                harness_session_id: Some(uuid),
                ..TrackedSession::new("cc-uuid", HarnessKind::ClaudeCode, dir.clone())
            });
        }
        assert_eq!(
            spawn_plan_for(&handles.state, &runtime, "acp-1")
                .await
                .harness_session_id
                .as_deref(),
            Some("acp-sess-1")
        );
        assert_eq!(
            spawn_plan_for(&handles.state, &runtime, "cx-1")
                .await
                .harness_session_id
                .as_deref(),
            Some("codex_thread:1.2")
        );
        assert_eq!(
            spawn_plan_for(&handles.state, &runtime, "acp-bad1")
                .await
                .harness_session_id,
            None
        );
        assert_eq!(
            spawn_plan_for(&handles.state, &runtime, "cx-bad1")
                .await
                .harness_session_id,
            None
        );
        assert_eq!(
            spawn_plan_for(&handles.state, &runtime, "cc-nonuuid")
                .await
                .harness_session_id,
            None
        );
        assert_eq!(
            spawn_plan_for(&handles.state, &runtime, "cc-uuid")
                .await
                .harness_session_id
                .as_deref(),
            Some("0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f01")
        );
        assert!(!crate::sessions::is_valid_opaque_remote_id(""));
        assert!(!crate::sessions::is_valid_opaque_remote_id("-flag"));
        assert!(!crate::sessions::is_valid_opaque_remote_id("a..b"));
        assert!(!crate::sessions::is_valid_opaque_remote_id("a b"));
        assert!(!crate::sessions::is_valid_opaque_remote_id(&"a".repeat(129)));
        finish_relay(dir, handles).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn session_new_fails_fast_for_missing_acp_preset_without_registering() {
        // Only meaningful if `codex-acp` is absent on this machine's PATH; skip otherwise.
        if crate::acp::find_on_path("codex-acp").is_some() {
            return;
        }
        let (dir, handles, _key) = relay_with_live_pi("acp-missing-preset").await;
        let before = lock(&handles.state).sessions.list().len();
        let err = session_new(
            &handles.state,
            NewSession {
                harness: HarnessKind::Acp,
                folder: None,
                space: Some("desk".into()),
                model: None,
                permission_mode: None,
                preset: Some("codex-acp".into()),
                worktree: false,
                allow_folder: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::StartRefused);
        assert!(err.message.contains("codex-acp"), "{}", err.message);
        assert_eq!(lock(&handles.state).sessions.list().len(), before);
        finish_relay(dir, handles).await;
    }
}
