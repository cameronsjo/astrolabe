//! The relay's record of every session it spawns: who it is (the relay's id, topic, space),
//! where it runs (folder, harness, model), how far it got (state), and the harness's own
//! session id, so the window can list, resume, and hand sessions off. The record lives in
//! `sessions.json` next to `state.json` and survives a relay restart.

use crate::adapters::is_session_file_ready_for_handoff;
use crate::lease::{LeaseHolder, LeaseTable, SessionKey};
use crate::phase::{Observed, next_state};
use crate::error::{ErrorCode, RelayError};
use crate::writer::{FileWriter, Part};
use astrolabe_protocol::{HarnessKind, SessionMode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// How far a session got (`astrolabe_protocol::SessionPhase`, which `state.json` shows too).
/// Every session the relay loads from disk at start-up is `Exited`: a harness child does not
/// outlive the relay that piped its stdio.
pub use astrolabe_protocol::SessionPhase as SessionState;

/// One registry row. Unknown keys are ignored on read, so a `sessions.json` written by an
/// earlier build (which also stored a `name`) still loads; the next save drops them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedSession {
    /// The relay's id (`cc-…` for Claude Code, anything else for Pi). Sessions are known
    /// by this id alone.
    pub session_id: String,
    /// First line of the first user message, once there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// The space the session was opened in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    pub harness: HarnessKind,
    /// The folder the harness runs in.
    pub cwd: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Claude Code `--permission-mode` or Codex sandbox mode the session was started with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// A freer permission mode a person asked for that the child has not confirmed yet.
    #[serde(skip)]
    pub asked_mode: Option<String>,
    /// The mode a session in plan mode had before, which its next child goes back to.
    #[serde(skip)]
    pub before_plan: Option<String>,
    /// The running child said it is in plan mode, so a freer mode from it means the plan was approved.
    #[serde(skip)]
    pub planning: bool,
    /// Claude Code's effort, once it was changed from the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Optional ACP preset name (for `harness: "acp"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    pub state: SessionState,
    /// Claude Code's own session id, from its first `system/init` stream event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_session_id: Option<String>,
    /// Pi's session file, from its `get_state` answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_file: Option<PathBuf>,
    /// Byte offset into the session's JSONL transcript when handed off to a terminal,
    /// used to backfill turns written in the terminal when handed back to UI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_handoff_offset: Option<u64>,
    pub mode: SessionMode,
    /// Unix milliseconds.
    #[serde(default)]
    pub created_at_ms: u64,
}

impl TrackedSession {
    /// A new record in state `Starting`.
    pub fn new(session_id: impl Into<String>, harness: HarnessKind, cwd: PathBuf) -> Self {
        Self {
            session_id: session_id.into(),
            topic: None,
            space: None,
            harness,
            cwd,
            model: None,
            permission_mode: None,
            asked_mode: None,
            before_plan: None,
            planning: false,
            effort: None,
            preset: None,
            state: SessionState::Starting,
            harness_session_id: None,
            session_file: None,
            terminal_handoff_offset: None,
            mode: SessionMode::Ui,
            created_at_ms: now_ms(),
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// How much a Claude Code permission mode lets pass without asking.
fn freedom(mode: Option<&str>) -> u8 {
    match mode {
        None | Some("default" | "manual" | "plan") => 0,
        Some("acceptEdits") => 1,
        Some("auto") => 2,
        Some(_) => 3,
    }
}

/// What a person can change in a running session; `None` for what stays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionSettings {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
}

/// What a harness child said about itself: its own session id, session file, or model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HarnessIdentity {
    pub harness_session_id: Option<String>,
    pub session_file: Option<PathBuf>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalHandoffSpec {
    pub argv: Vec<String>,
    pub cwd: String,
}

/// The file as read: rows stay raw so one bad row cannot fail the others.
#[derive(Deserialize)]
struct RawRegistryFile {
    version: u32,
    sessions: Vec<serde_json::Value>,
}

const REGISTRY_VERSION: u32 = 1;

/// What one registry file holds: the rows that parsed, and why each other row did not.
#[derive(Debug, Default)]
pub struct ParsedRegistry {
    pub sessions: Vec<TrackedSession>,
    pub bad_rows: Vec<String>,
}

/// Parses a registry file. `Err` when the file as a whole is not a registry (not JSON, or no
/// `version` and `sessions` array). A row that does not parse, such as one carrying a state
/// or harness this build does not know, goes to `bad_rows` and the other rows are kept. So
/// does a row whose `sessionId` a client could not name ([`crate::relay::is_valid_session_id`]):
/// the id becomes a `state.json` key and a `/session/<id>` pane path, so a loaded row is held
/// to the same check as a live one.
pub fn parse_registry(bytes: &[u8]) -> Result<ParsedRegistry, String> {
    let raw: RawRegistryFile = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if raw.version != REGISTRY_VERSION {
        return Err(format!("unknown version {}", raw.version));
    }
    let mut out = ParsedRegistry::default();
    for (i, row) in raw.sessions.into_iter().enumerate() {
        match serde_json::from_value::<TrackedSession>(row) {
            Ok(s) if crate::relay::is_valid_session_id(&s.session_id) => out.sessions.push(s),
            Ok(s) => out.bad_rows.push(format!(
                "row {i}: invalid sessionId \"{}\"",
                crate::relay::log_text(&s.session_id)
            )),
            Err(e) => out.bad_rows.push(format!("row {i}: {e}")),
        }
    }
    Ok(out)
}

/// The `version` a registry file declares, when it parses far enough to say.
fn registry_version(bytes: &[u8]) -> Option<u32> {
    #[derive(Deserialize)]
    struct Header {
        version: u32,
    }
    serde_json::from_slice::<Header>(bytes).ok().map(|h| h.version)
}

/// True for the 8-4-4-4-12 hex form Claude Code uses for its session ids. Nothing else is
/// recorded as a Claude/Pi harness session id or put in a handoff argv, where a value starting
/// with `-` would be read as a flag.
pub fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Validates a persisted opaque remote session/thread id for ACP and Codex App Server:
/// 1..=128 ASCII chars from `[A-Za-z0-9._:-]`, no leading `-`, no `..`, no control/bidi/whitespace/slashes.
pub(crate) fn is_valid_opaque_remote_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && !id.starts_with('-')
        && !id.contains("..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// Preserves strict UUID validation for Claude Code and Pi, while accepting validated
/// opaque remote session/thread IDs for ACP and Codex App Server.
pub(crate) fn filter_harness_session_id(harness: HarnessKind, id: &str) -> bool {
    match harness {
        HarnessKind::ClaudeCode | HarnessKind::Pi => is_uuid(id),
        HarnessKind::Codex | HarnessKind::Acp => is_valid_opaque_remote_id(id),
    }
}

/// How many set-aside names to try before giving up (they carry the time, so two tries
/// collide only within one millisecond).
const SET_ASIDE_TRIES: u32 = 100;

/// Copies a registry file the relay could not fully read to a new
/// `<name>.corrupt-<unix ms>[-n]` beside it (created exclusively, so an earlier copy is
/// never replaced), then removes the original. Returns the new path.
fn set_aside(path: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let stamp = now_ms();
    for n in 0..SET_ASIDE_TRIES {
        let suffix = if n == 0 {
            format!("corrupt-{stamp}")
        } else {
            format!("corrupt-{stamp}-{n}")
        };
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{suffix}"));
        let aside = path.with_file_name(name);
        let mut f = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&aside)
        {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::remove_file(path)?;
        return Ok(aside);
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("{SET_ASIDE_TRIES} set-aside names already taken"),
    ))
}

#[derive(Debug, Default)]
pub struct SessionManager {
    sessions: HashMap<String, TrackedSession>,
    pub leases: LeaseTable,
    /// Writes the registry on its own thread. `None` keeps it in memory only: unit tests, and
    /// a relay whose registry file it could not read or set aside.
    writer: Option<FileWriter>,
    /// Each row as `sessions.json` holds it, so a save serializes only the rows that changed.
    rows: RegistryRows,
    /// Rows added, changed or dropped since `state.json` last took them
    /// ([`Self::take_changed`]).
    changed_for_state: HashSet<String>,
}

/// The registry file kept row by row: each row's serialized bytes, indented as they sit in
/// the file's `sessions` array, in the file's order (oldest first, ties by id). A save
/// re-serializes the rows marked dirty and hands the writer thread the rest as they are,
/// shared, which gives the same bytes as serializing every row at once.
#[derive(Debug, Default)]
struct RegistryRows {
    /// Each kept row's bytes, from the newline before it, in the file's order.
    order: BTreeMap<(u64, String), Arc<[u8]>>,
    /// Each kept row's key in `order`.
    keys: HashMap<String, (u64, String)>,
    dirty: HashSet<String>,
}

/// Serde's pretty output of `value`, indented `levels` deeper (two spaces each), as it
/// reads nested that deep in a pretty-printed file. A JSON string holds no raw newline, so
/// every newline in the output is formatting.
pub(crate) fn pretty_nested<T: Serialize + ?Sized>(
    value: &T,
    levels: usize,
) -> serde_json::Result<Vec<u8>> {
    let flat = serde_json::to_vec_pretty(value)?;
    let pad = "  ".repeat(levels);
    let mut out = Vec::with_capacity(flat.len() + flat.len() / 8 + pad.len());
    out.extend_from_slice(pad.as_bytes());
    for &b in &flat {
        out.push(b);
        if b == b'\n' {
            out.extend_from_slice(pad.as_bytes());
        }
    }
    Ok(out)
}

impl SessionManager {
    /// Loads the registry from `path` (missing file: empty). Every loaded session is marked
    /// `Exited`, since its child died with the previous relay. A bad file never stops the
    /// relay:
    /// - unreadable (any error but NotFound): starts empty and runs read-only for its whole
    ///   life, so the file is never overwritten;
    /// - not a registry at all: set aside, starts empty;
    /// - some rows unreadable (a state or harness this build does not know): the readable
    ///   rows are kept and the original file is set aside whole;
    /// - set-aside failed: runs read-only, so the file is never overwritten.
    pub fn load(path: PathBuf) -> Self {
        Self::load_with_live(path, &std::collections::HashSet::new())
    }

    /// Loads the registry from `path`, preserving the state of any `Ui`-mode session whose
    /// id is in `live_ids` (re-adopted from a live detached holder socket on startup). All
    /// other loaded sessions (including `Terminal`-mode sessions) are marked `Exited`.
    pub fn load_with_live(path: PathBuf, live_ids: &std::collections::HashSet<String>) -> Self {
        Self::load_with(path, live_ids, set_aside)
    }

    fn load_with(
        path: PathBuf,
        live_ids: &std::collections::HashSet<String>,
        set_aside: impl FnOnce(&Path, &[u8]) -> std::io::Result<PathBuf>,
    ) -> Self {
        let mut mgr = Self::default();
        let mut persistent = true;
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                mgr.writer = Some(FileWriter::start(path, "session registry"));
                return mgr;
            }
            Err(e) => {
                crate::relay_log!(
                    "[astrolabe-relay] session registry unreadable; running read-only, the file is left as it is. Path: {}, Error: {e}",
                    path.display()
                );
                return mgr;
            }
        };
        // A file from a newer build may carry fields this one would drop on save.
        if let Some(v) = registry_version(&bytes)
            && v != REGISTRY_VERSION
        {
            crate::relay_log!(
                "[astrolabe-relay] session registry has a version this build does not know; running read-only, the file is left as it is. Path: {}, Version: {v}, Known: {REGISTRY_VERSION}",
                path.display()
            );
            return mgr;
        }
        let (sessions, problem) = match parse_registry(&bytes) {
            Ok(p) if p.bad_rows.is_empty() => (p.sessions, None),
            Ok(p) => {
                let why = format!(
                    "{} unreadable row(s): {}",
                    p.bad_rows.len(),
                    p.bad_rows.join("; ")
                );
                (p.sessions, Some(why))
            }
            Err(e) => (Vec::new(), Some(format!("not a registry: {e}"))),
        };
        if let Some(problem) = problem {
            match set_aside(&path, &bytes) {
                Ok(aside) => crate::relay_log!(
                    "[astrolabe-relay] session registry partly unreadable; original set aside, readable rows kept. Path: {}, SetAside: {}, KeptRows: {}, Problem: {problem}",
                    path.display(),
                    aside.display(),
                    sessions.len()
                ),
                Err(e) => {
                    crate::relay_log!(
                        "[astrolabe-relay] session registry partly unreadable and could not be set aside; running read-only, the file is left as it is. Path: {}, Error: {e}, Problem: {problem}",
                        path.display()
                    );
                    persistent = false;
                }
            }
        }
        for mut s in sessions {
            if !(s.mode == SessionMode::Ui && live_ids.contains(&s.session_id)) {
                s.state = next_state(s.state, Observed::Restored);
            }
            mgr.touch(&s.session_id);
            mgr.sessions.insert(s.session_id.clone(), s);
        }
        if persistent {
            mgr.writer = Some(FileWriter::start(path, "session registry"));
        }
        mgr
    }

    /// False when this relay will never write the registry file (see [`Self::load`]).
    pub fn is_persistent(&self) -> bool {
        self.writer.is_some()
    }

    /// Queues the registry for its writer thread (mode 0600, atomic rename), so no fsync runs
    /// under the relay's state lock. A failed write is logged, never fatal, and tried again
    /// every second until it works or a newer save replaces it.
    pub fn save(&mut self) {
        self.save_with(None);
    }

    /// [`Self::save`], held for `hold` ([`FileWriter::post_parts_held`]) when given.
    fn save_with(&mut self, hold: Option<std::time::Duration>) {
        let Some(writer) = &self.writer else { return };
        match self.rows.parts_for(&self.sessions) {
            Ok(parts) => match hold {
                Some(hold) => writer.post_parts_held(parts, hold),
                None => writer.post_parts(parts),
            },
            Err(e) => crate::relay_log!(
                "[astrolabe-relay] session registry not saved: could not serialize it. Path: {}, Error: {e}",
                writer.path().display()
            ),
        }
    }

    /// Marks a row added, changed or dropped, for the next save and `state.json`.
    fn touch(&mut self, session_id: &str) {
        self.rows.dirty.insert(session_id.to_string());
        self.changed_for_state.insert(session_id.to_string());
    }

    /// The ids of rows added, changed or dropped since the last call (every row, the first
    /// time), so `state.json` rebuilds only their entries.
    pub fn take_changed(&mut self) -> HashSet<String> {
        std::mem::take(&mut self.changed_for_state)
    }

    /// The registry's writer, if it has one (for waiting on it without the state lock).
    pub fn writer(&self) -> Option<&FileWriter> {
        self.writer.as_ref()
    }

    /// Drops a record without saving: lets a test put memory back to an earlier state.
    #[cfg(test)]
    pub fn forget_for_test(&mut self, session_id: &str) {
        self.sessions.remove(session_id);
        self.touch(session_id);
    }

    /// Waits up to `timeout` for the last save to reach disk. True once it has, or when the
    /// registry is in memory only.
    pub fn flush(&self, timeout: std::time::Duration) -> bool {
        self.writer.as_ref().is_none_or(|w| w.flush(timeout))
    }

    /// True while the file is behind memory (a save not yet written, or failing).
    pub fn save_pending(&self) -> bool {
        self.writer.as_ref().is_some_and(FileWriter::is_behind)
    }

    /// Adds or replaces a session, keyed by its id. Saves the registry.
    pub fn register(&mut self, session: TrackedSession) -> TrackedSession {
        self.sessions
            .insert(session.session_id.clone(), session.clone());
        self.touch(&session.session_id);
        self.save();
        session
    }

    /// A session id for `harness` that no registered session uses: `cc-<8 hex>` for Claude
    /// Code, `pi-<8 hex>` for Pi, `cx-<8 hex>` for Codex, `acp-<8 hex>` for ACP.
    pub fn mint_session_id(&self, harness: HarnessKind) -> String {
        use std::hash::{BuildHasher, Hasher};
        let prefix = match harness {
            HarnessKind::ClaudeCode => "cc",
            HarnessKind::Pi => "pi",
            HarnessKind::Codex => "cx",
            HarnessKind::Acp => "acp",
        };
        loop {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u64(now_ms());
            let id = format!("{prefix}-{:08x}", h.finish() as u32);
            if !self.sessions.contains_key(&id) {
                return id;
            }
        }
    }

    /// Sets the topic from the first user message, once: later messages leave it alone.
    /// Saves when it changed. False for an unknown id.
    pub fn set_topic_if_unset(&mut self, session_id: &str, prompt: &str) -> bool {
        let Some(s) = self.sessions.get_mut(session_id) else {
            return false;
        };
        if s.topic.is_none()
            && let Some(topic) = topic_from_prompt(prompt)
        {
            s.topic = Some(topic);
            self.touch(session_id);
            self.save();
        }
        true
    }

    pub fn get(&self, session_id: &str) -> Option<&TrackedSession> {
        self.sessions.get(session_id)
    }

    /// Every session, oldest first (ties by id).
    pub fn list(&self) -> Vec<TrackedSession> {
        let mut out: Vec<TrackedSession> = self.sessions.values().cloned().collect();
        out.sort_by(|a, b| {
            a.created_at_ms
                .cmp(&b.created_at_ms)
                .then_with(|| a.session_id.cmp(&b.session_id))
        });
        out
    }

    /// Moves a session to the state `event` leads to (`phase::next_state`, the only writer
    /// of `state`). Saves only when something changed. False for an unknown id.
    pub fn observe(&mut self, session_id: &str, event: Observed) -> bool {
        let Some(s) = self.sessions.get_mut(session_id) else {
            return false;
        };
        // What the last child was asked for says nothing about what the next one may do.
        if matches!(event, Observed::Spawning | Observed::Gone) {
            s.asked_mode = None;
            s.planning = false;
        }
        let next = next_state(s.state, event);
        if s.state != next {
            s.state = next;
            self.touch(session_id);
            // A respawn's `starting` is followed within milliseconds by the prompt's
            // `working`: held, one write usually carries both.
            if event == Observed::Spawning {
                self.save_with(Some(crate::writer::STARTING_HOLD));
            } else {
                self.save();
            }
        }
        true
    }

    /// Records what the harness said about itself; a field it did not report is kept, a
    /// Claude/Pi harness session id must be a UUID, and a Codex/ACP id must satisfy
    /// [`is_valid_opaque_remote_id`]. Saves and returns `true` only when something changed
    /// (returns `false` for an unknown session id or a no-op update).
    pub fn set_identity(&mut self, session_id: &str, id: HarnessIdentity) -> bool {
        let Some(s) = self.sessions.get_mut(session_id) else {
            return false;
        };
        let mut changed = false;
        match id.harness_session_id {
            Some(hid) if filter_harness_session_id(s.harness, &hid) => {
                if s.harness_session_id.as_deref() != Some(hid.as_str()) {
                    s.harness_session_id = Some(hid);
                    changed = true;
                }
            }
            Some(hid) => crate::relay_log!(
                "[astrolabe-relay] harness session id rejected for {:?}; not recorded. SessionId: {session_id}, HarnessSessionId: {}",
                s.harness,
                crate::relay::log_text(&hid)
            ),
            None => {}
        }
        if let Some(file) = id.session_file
            && s.session_file.as_ref() != Some(&file)
        {
            s.session_file = Some(file);
            changed = true;
        }
        if let Some(model) = id.model
            && s.model.as_deref() != Some(model.as_str())
        {
            s.model = Some(model);
            changed = true;
        }
        if changed {
            self.touch(session_id);
            self.save();
        }
        changed
    }

    /// Notes a mode a person asked a running child for. A stricter one is kept at once, so it holds
    /// even if the child ends before it answers; a freer one waits for the child to confirm it.
    pub fn ask_mode(&mut self, session_id: &str, mode: &str) -> bool {
        let Some(s) = self.sessions.get_mut(session_id) else {
            return false;
        };
        if freedom(Some(mode)) > freedom(s.permission_mode.as_deref()) {
            s.asked_mode = Some(mode.into());
            return false;
        }
        // Plan picked again by a child already in it: Claude Code sends no new report for that.
        let again = s.asked_mode.take().is_none() && mode == "plan" && s.permission_mode.as_deref() == Some("plan");
        s.planning &= again;
        self.set_settings(session_id, SessionSettings { permission_mode: Some(mode.into()), ..SessionSettings::default() })
    }

    /// Records settings a person picked while no child runs.
    pub fn pick_settings(&mut self, session_id: &str, new: SessionSettings) {
        if new.permission_mode.is_some() {
            self.forget_ask(session_id);
        }
        self.set_settings(session_id, new);
    }

    /// The child refused the mode it was asked for.
    pub fn forget_ask(&mut self, session_id: &str) {
        if let Some(s) = self.sessions.get_mut(session_id) {
            s.asked_mode = None;
        }
    }

    /// Records what a child says it runs with. A mode freer than the one kept is recorded only when
    /// a person asked for it: a hook or an approved plan frees the child it ran in, not the next.
    pub fn child_settings(&mut self, session_id: &str, mut new: SessionSettings) -> bool {
        let Some(s) = self.sessions.get_mut(session_id) else {
            return false;
        };
        let reported = new.permission_mode.clone();
        if new.permission_mode.is_some() && new.permission_mode == s.asked_mode {
            s.asked_mode = None;
        } else if freedom(new.permission_mode.as_deref()) > freedom(s.permission_mode.as_deref()) {
            // An approved plan ends plan mode for the next child too, in the mode from before it.
            // Never a freer mode than the child now runs in.
            let planned = s.planning && s.permission_mode.as_deref() == Some("plan");
            let before = s.before_plan.clone().unwrap_or_else(|| "manual".into());
            let stricter = if freedom(Some(&before)) <= freedom(new.permission_mode.as_deref()) { Some(before) } else { new.permission_mode.take() };
            new.permission_mode = if planned { stricter } else { None };
        }
        if let Some(mode) = &reported {
            s.planning = mode == "plan";
        }
        self.set_settings(session_id, new)
    }

    /// Records changed settings, so the session's next child starts with them. A value the start
    /// policy would refuse is left out: the row keeps what it had. True when something changed.
    pub fn set_settings(&mut self, session_id: &str, new: SessionSettings) -> bool {
        let Some(s) = self.sessions.get_mut(session_id) else {
            return false;
        };
        let harness = s.harness;
        let kept = [
            (&mut s.model, new.model.filter(|m| crate::start_policy::check_model(Some(m)).is_ok())),
            (&mut s.effort, new.effort.filter(|e| crate::start_policy::is_effort(e))),
            (
                &mut s.permission_mode,
                new.permission_mode.filter(|m| crate::start_policy::check_permission_mode(harness, Some(m)).is_ok()),
            ),
        ];
        if let (was, Some(now)) = (&*kept[2].0, &kept[2].1)
            && now == "plan"
            && was.as_deref() != Some("plan")
        {
            s.before_plan.clone_from(was);
        }
        let mut changed = false;
        for (was, now) in kept {
            if now.is_some() && *was != now {
                *was = now;
                changed = true;
            }
        }
        if changed {
            self.touch(session_id);
            self.save();
        }
        changed
    }

    /// Records or clears the transcript byte watermark for terminal-to-UI backfill.
    /// Saves only when it changed. False for an unknown id.
    pub fn set_terminal_handoff_offset(
        &mut self,
        session_id: &str,
        offset: Option<u64>,
    ) -> bool {
        let Some(s) = self.sessions.get_mut(session_id) else {
            return false;
        };
        if s.terminal_handoff_offset != offset {
            s.terminal_handoff_offset = offset;
            self.touch(session_id);
            self.save();
        }
        true
    }

    pub fn active_lease_count(&self) -> usize {
        self.leases.len()
    }

    /// Transitions a session from Rich UI (RPC) to a Ghostty Terminal pane, enforcing
    /// Pi's empty-file guard and releasing the RPC lease before returning the terminal argv.
    pub fn handoff_to_terminal(
        &mut self,
        session_id: &str,
        terminal_id: String,
    ) -> Result<TerminalHandoffSpec, RelayError> {
        let sess = self
            .sessions
            .get_mut(session_id)
            .ok_or_else(|| {
                RelayError::new(ErrorCode::NoSession, format!("unknown session {session_id}"))
            })?;

        let argv = match sess.harness {
            HarnessKind::Pi => {
                let path = sess
                    .session_file
                    .as_ref()
                    .ok_or_else(|| "pi session has no session_file".to_string())?;
                if !is_session_file_ready_for_handoff(path) {
                    return Err(
                        "pi session file is empty or missing header; wait for first flushed entry"
                            .into(),
                    );
                }
                vec![
                    "pi".into(),
                    "--session".into(),
                    path.to_string_lossy().into_owned(),
                ]
            }
            HarnessKind::ClaudeCode => {
                let id = sess.harness_session_id.as_ref().ok_or_else(|| {
                    "claude session has no harness session id yet; wait for its first turn"
                        .to_string()
                })?;
                // The registry file is same-user writable: check again what it loaded.
                if !is_uuid(id) {
                    return Err(format!(
                        "claude session's harness session id {id:?} is not a UUID; refusing to put it in a resume argv"
                    )
                    .into());
                }
                vec!["claude".into(), "--resume".into(), id.clone()]
            }
            HarnessKind::Codex | HarnessKind::Acp => {
                return Err(format!(
                    "terminal handoff is not yet supported for {:?}",
                    sess.harness
                )
                .into());
            }
        };

        let key = SessionKey {
            harness: sess.harness,
            session_id: sess.session_id.clone(),
        };
        self.leases.release(&key);
        self.leases
            .acquire(key, LeaseHolder::Terminal { terminal_id })
            .map_err(|h| format!("lease held by {h:?}"))?;
        sess.mode = SessionMode::Terminal;
        let cwd = sess.cwd.to_string_lossy().into_owned();
        self.touch(session_id);
        self.save();

        Ok(TerminalHandoffSpec { argv, cwd })
    }

    /// Marks a session as handed off to a terminal without building a resume argv: the
    /// client's own handoff (`handoff.request`), where the client starts the terminal.
    /// Saves when the mode changed. False for an unknown id.
    pub fn mark_terminal(&mut self, session_id: &str) -> bool {
        let Some(s) = self.sessions.get_mut(session_id) else {
            return false;
        };
        if s.mode != SessionMode::Terminal {
            s.mode = SessionMode::Terminal;
            self.touch(session_id);
            self.save();
        }
        true
    }

    /// Transitions a session back to Rich UI, acquiring the exclusive RPC lease.
    pub fn handoff_to_ui(
        &mut self,
        session_id: &str,
        relay_pid: u32,
    ) -> Result<TrackedSession, RelayError> {
        let sess = self
            .sessions
            .get_mut(session_id)
            .ok_or_else(|| {
                RelayError::new(ErrorCode::NoSession, format!("unknown session {session_id}"))
            })?;

        let key = SessionKey {
            harness: sess.harness,
            session_id: sess.session_id.clone(),
        };
        self.leases.release(&key);
        self.leases
            .acquire(key, LeaseHolder::RelayRpc { pid: relay_pid })
            .map_err(|h| format!("lease held by {h:?}"))?;
        sess.mode = SessionMode::Ui;
        let out = sess.clone();
        self.touch(session_id);
        self.save();
        Ok(out)
    }
}

/// Longest topic kept, in characters. A UI shortens it further as it needs.
pub const TOPIC_MAX_CHARS: usize = 200;

/// A session topic from a user message: its first non-blank line, trimmed, at most
/// [`TOPIC_MAX_CHARS`] characters. No model call.
pub fn topic_from_prompt(prompt: &str) -> Option<String> {
    let line = prompt.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(line.chars().take(TOPIC_MAX_CHARS).collect())
}

#[cfg(test)]
#[derive(Serialize)]
struct RegistryFileRef<'a> {
    version: u32,
    sessions: &'a [TrackedSession],
}

/// The registry file for `sessions`, serialized whole: what [`RegistryRows::bytes_for`]
/// must equal byte for byte.
#[cfg(test)]
fn registry_bytes(sessions: &[TrackedSession]) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec_pretty(&RegistryFileRef {
        version: REGISTRY_VERSION,
        sessions,
    })
}

impl RegistryRows {
    /// Re-serializes the dirty rows, then lists the whole file's pieces. A row that fails to
    /// serialize stays dirty, and the save fails as a whole save did.
    fn parts_for(
        &mut self,
        sessions: &HashMap<String, TrackedSession>,
    ) -> serde_json::Result<Vec<Part>> {
        let mut failed = None;
        let dirty: Vec<String> = self.dirty.drain().collect();
        for id in dirty {
            if let Some(key) = self.keys.remove(&id) {
                self.order.remove(&key);
            }
            let Some(row) = sessions.get(&id) else {
                continue;
            };
            match pretty_nested(row, 2) {
                Ok(bytes) => {
                    let mut line = Vec::with_capacity(bytes.len() + 1);
                    line.push(b'\n');
                    line.extend_from_slice(&bytes);
                    let key = (row.created_at_ms, id.clone());
                    self.order.insert(key.clone(), line.into());
                    self.keys.insert(id, key);
                }
                Err(e) => {
                    self.dirty.insert(id);
                    failed = Some(e);
                }
            }
        }
        if let Some(e) = failed {
            return Err(e);
        }
        let mut parts = Vec::with_capacity(self.order.len() * 2 + 2);
        parts.push(Part::Owned(
            format!("{{\n  \"version\": {REGISTRY_VERSION},\n  \"sessions\": [").into_bytes(),
        ));
        if self.order.is_empty() {
            parts.push(Part::Static(b"]\n}"));
            return Ok(parts);
        }
        for (i, row) in self.order.values().enumerate() {
            if i > 0 {
                parts.push(Part::Static(b","));
            }
            parts.push(Part::Shared(Arc::clone(row)));
        }
        parts.push(Part::Static(b"\n  ]\n}"));
        Ok(parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;

    #[test]
    fn a_child_frees_the_next_one_only_when_a_person_asked() {
        let mut m = SessionManager::default();
        m.register(TrackedSession::new("cc-1", HarnessKind::ClaudeCode, "/tmp".into()));
        let says = |m: &mut SessionManager, mode: &str| {
            m.child_settings("cc-1", SessionSettings { permission_mode: Some(mode.into()), ..SessionSettings::default() });
            m.get("cc-1").unwrap().permission_mode.clone()
        };
        assert_eq!(says(&mut m, "auto"), None, "nobody asked");
        m.ask_mode("cc-1", "auto");
        assert_eq!(m.get("cc-1").unwrap().permission_mode, None, "not confirmed yet");
        assert_eq!(says(&mut m, "auto").as_deref(), Some("auto"));
        m.ask_mode("cc-1", "manual");
        assert_eq!(m.get("cc-1").unwrap().permission_mode.as_deref(), Some("manual"), "stricter holds at once");
        assert_eq!(says(&mut m, "auto").as_deref(), Some("manual"), "a late answer to the first ask");

        m.ask_mode("cc-1", "acceptEdits");
        assert_eq!(says(&mut m, "acceptEdits").as_deref(), Some("acceptEdits"));
        m.ask_mode("cc-1", "plan");
        assert_eq!(says(&mut m, "auto").as_deref(), Some("plan"), "a late answer from before the child planned");
        assert_eq!(says(&mut m, "plan").as_deref(), Some("plan"));
        m.ask_mode("cc-1", "plan");
        assert_eq!(says(&mut m, "auto").as_deref(), Some("acceptEdits"), "an approved plan goes back to the mode before it");
        m.ask_mode("cc-1", "manual");

        for forget in [
            |m: &mut SessionManager| m.forget_ask("cc-1"),
            |m: &mut SessionManager| m.pick_settings("cc-1", SessionSettings { permission_mode: Some("manual".into()), ..SessionSettings::default() }),
            |m: &mut SessionManager| drop(m.observe("cc-1", Observed::Gone)),
            |m: &mut SessionManager| drop(m.observe("cc-1", Observed::Spawning)),
        ] {
            m.ask_mode("cc-1", "auto");
            forget(&mut m);
            assert_eq!(says(&mut m, "auto").as_deref(), Some("manual"), "the ask is over");
        }
    }

    #[test]
    fn changed_settings_are_kept_and_refused_ones_are_not() {
        let mut m = SessionManager::default();
        m.register(TrackedSession::new("cc-1", HarnessKind::ClaudeCode, "/tmp".into()));
        let set = |m: &mut SessionManager, effort: &str, mode: &str| {
            m.set_settings("cc-1", SessionSettings { model: None, effort: Some(effort.into()), permission_mode: Some(mode.into()) })
        };
        assert!(set(&mut m, "high", "acceptEdits"));
        assert!(!set(&mut m, "huge", "bypassPermissions"));
        let s = m.get("cc-1").unwrap();
        assert_eq!((s.effort.as_deref(), s.permission_mode.as_deref()), (Some("high"), Some("acceptEdits")));
        assert!(!m.set_settings("cc-2", SessionSettings::default()));
    }

    /// The registry kept row by row gives exactly the bytes of every row serialized at
    /// once, through adds, changes, a replaced row with another start time, and a drop.
    #[test]
    fn the_registry_file_is_byte_for_byte_every_row_serialized_at_once() {
        let mut mgr = SessionManager::default();
        let check = |mgr: &mut SessionManager| {
            let got = crate::writer::concat(&mgr.rows.parts_for(&mgr.sessions).unwrap());
            assert_eq!(
                String::from_utf8(got).unwrap(),
                String::from_utf8(registry_bytes(&mgr.list()).unwrap()).unwrap()
            );
        };
        check(&mut mgr);
        let mut a = TrackedSession::new("cc-a", HarnessKind::ClaudeCode, PathBuf::from("/w"));
        a.created_at_ms = 5;
        a.topic = Some("quote \" backslash \\ newline \n tab \t ✓".into());
        let mut b = TrackedSession::new("pi-b", HarnessKind::Pi, PathBuf::from("/w/ü"));
        b.created_at_ms = 5;
        let mut c = TrackedSession::new("cc-c", HarnessKind::ClaudeCode, PathBuf::from("/w"));
        c.created_at_ms = 1;
        for s in [a, b, c.clone()] {
            mgr.register(s);
        }
        check(&mut mgr);
        mgr.observe("pi-b", Observed::Spawning);
        mgr.set_topic_if_unset("pi-b", "a topic");
        check(&mut mgr);
        c.created_at_ms = 9;
        mgr.register(c);
        check(&mut mgr);
        mgr.forget_for_test("cc-a");
        check(&mut mgr);
    }

    #[test]
    fn a_failed_save_is_retried_until_it_works() {
        let dir = std::env::temp_dir().join(format!("astrolabe-sess-retry-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let blocker = dir.join("state");
        let path = blocker.join("sessions.json");
        let mut mgr = SessionManager::load(path.clone());
        // A file where the registry's folder should be: every save fails until it is gone.
        fs::write(&blocker, b"").unwrap();
        mgr.register(TrackedSession::new("cc-1", HarnessKind::ClaudeCode, "/w".into()));
        assert!(!mgr.flush(Duration::from_millis(300)), "the save cannot land yet");
        assert!(!path.exists());
        assert!(mgr.save_pending(), "the failed save is still pending");

        fs::remove_file(&blocker).unwrap();
        assert!(mgr.flush(Duration::from_secs(5)), "the writer's retry lands");
        assert!(!mgr.save_pending(), "a retry that works clears it");
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("cc-1"), "{saved}");
        assert!(!mgr.save_pending(), "nothing left to retry");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforces_empty_file_guard_and_switches_leases_on_handoff() {
        let dir = std::env::temp_dir().join(format!("astrolabe-sess-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let sf = dir.join("pi.jsonl");
        fs::write(&sf, "").unwrap();

        let mut mgr = SessionManager::default();
        mgr.register(TrackedSession {
            session_file: Some(sf.clone()),
            ..TrackedSession::new("ses_pi", HarnessKind::Pi, dir.clone())
        });

        // Empty file MUST block handoff.
        assert!(mgr.handoff_to_terminal("ses_pi", "t1".into()).is_err());

        // Once flushed, handoff succeeds and flips lease to Terminal.
        fs::write(&sf, "{\"type\":\"session\"}\n").unwrap();
        let spec = mgr.handoff_to_terminal("ses_pi", "t1".into()).unwrap();
        assert_eq!(spec.argv[0], "pi");
        assert_eq!(spec.argv[1], "--session");
        assert_eq!(mgr.get("ses_pi").unwrap().mode, SessionMode::Terminal);

        // Handoff back to UI re-acquires RelayRpc lease.
        let back = mgr.handoff_to_ui("ses_pi", 42).unwrap();
        assert_eq!(back.mode, SessionMode::Ui);

        let _ = fs::remove_dir_all(&dir);
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("astrolabe-reg-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn register_keys_sessions_by_the_relay_id_and_stores_no_name() {
        let mut mgr = SessionManager::default();
        mgr.register(TrackedSession::new(
            "cc-a",
            HarnessKind::ClaudeCode,
            "/w".into(),
        ));
        mgr.register(TrackedSession::new("pi-b", HarnessKind::Pi, "/w".into()));
        // Re-registering an id replaces that row; it never adds a second one.
        mgr.register(TrackedSession {
            topic: Some("again".into()),
            ..TrackedSession::new("cc-a", HarnessKind::ClaudeCode, "/w".into())
        });
        let ids: Vec<String> = mgr.list().into_iter().map(|s| s.session_id).collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&"cc-a".to_string()) && ids.contains(&"pi-b".to_string()));
        assert_eq!(mgr.get("cc-a").unwrap().topic.as_deref(), Some("again"));

        let row = serde_json::to_value(mgr.get("cc-a").unwrap()).unwrap();
        assert_eq!(row["sessionId"], "cc-a");
        assert!(row.get("name").is_none(), "no name field: {row}");
    }

    #[test]
    fn unknown_row_keys_are_ignored_on_load_and_dropped_on_save() {
        let dir = scratch("old-names");
        let path = dir.join("sessions.json");
        // A row key this build does not know (`name` here) does not make the row unreadable.
        // No released build wrote this key; the test pins tolerance of unknown keys only.
        let old = r#"{"version":1,"sessions":[
            {"sessionId":"cc-1","name":"Vega","topic":"fix export","harness":"claude-code",
             "cwd":"/w","state":"working","harnessSessionId":"0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f01","mode":"ui","createdAtMs":5},
            {"sessionId":"pi-2","name":"Deneb","harness":"pi","cwd":"/w","state":"idle",
             "sessionFile":"/s/pi.jsonl","mode":"ui","createdAtMs":6}]}"#;
        fs::write(&path, old).unwrap();

        let mut mgr = SessionManager::load(path.clone());
        assert!(set_asides(&dir).is_empty(), "an old file is not corrupt");
        assert!(mgr.is_persistent());
        let cc = mgr.get("cc-1").expect("old row loaded").clone();
        assert_eq!(cc.topic.as_deref(), Some("fix export"));
        assert_eq!(cc.harness_session_id.as_deref(), Some("0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f01"));
        assert_eq!(cc.state, SessionState::Exited);
        let pi = mgr.get("pi-2").expect("old row loaded");
        assert_eq!(pi.session_file, Some(PathBuf::from("/s/pi.jsonl")));

        // The next save rewrites the file without the old field.
        mgr.observe("cc-1", Observed::Reported(SessionState::Idle));
        assert!(mgr.flush(Duration::from_secs(5)));
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("\"cc-1\"") && saved.contains("\"pi-2\""));
        assert!(
            !saved.contains("\"name\""),
            "saved file kept a name: {saved}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn state_and_identity_changes_are_recorded() {
        let mut mgr = SessionManager::default();
        mgr.register(TrackedSession::new(
            "cc-1",
            HarnessKind::ClaudeCode,
            "/w".into(),
        ));
        assert_eq!(mgr.get("cc-1").unwrap().state, SessionState::Starting);
        assert!(mgr.observe("cc-1", Observed::Reported(SessionState::Working)));
        assert_eq!(mgr.get("cc-1").unwrap().state, SessionState::Working);
        assert!(!mgr.observe("nope", Observed::Reported(SessionState::Idle)));

        assert!(mgr.set_identity(
            "cc-1",
            HarnessIdentity {
                harness_session_id: Some("0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f01".into()),
                model: Some("opus".into()),
                ..Default::default()
            }
        ));
        // A later report without the id keeps the id it already has.
        mgr.set_identity(
            "cc-1",
            HarnessIdentity {
                model: Some("sonnet".into()),
                ..Default::default()
            },
        );
        let s = mgr.get("cc-1").unwrap();
        assert_eq!(s.harness_session_id.as_deref(), Some("0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f01"));
        assert_eq!(s.model.as_deref(), Some("sonnet"));
    }

    #[test]
    fn registry_survives_a_restart_with_every_session_exited() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("restart");
        let path = dir.join("sessions.json");
        {
            let mut mgr = SessionManager::load(path.clone());
            mgr.register(TrackedSession {
                topic: Some("fix export".into()),
                space: Some("demo".into()),
                ..TrackedSession::new("cc-1", HarnessKind::ClaudeCode, "/w".into())
            });
            mgr.observe("cc-1", Observed::Reported(SessionState::Working));
            mgr.set_identity(
                "cc-1",
                HarnessIdentity {
                    harness_session_id: Some("0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f01".into()),
                    ..Default::default()
                },
            );
            assert!(mgr.flush(Duration::from_secs(5)));
        }
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let mgr = SessionManager::load(path.clone());
        let s = mgr.get("cc-1").unwrap().clone();
        assert_eq!(s.topic.as_deref(), Some("fix export"));
        assert_eq!(s.space.as_deref(), Some("demo"));
        assert_eq!(s.harness_session_id.as_deref(), Some("0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f01"));
        assert_eq!(
            s.state,
            SessionState::Exited,
            "no child survives a relay restart"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Contents of every `sessions.json.corrupt*` file in `dir`, sorted.
    fn set_asides(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("sessions.json.corrupt")
            })
            .map(|e| fs::read_to_string(e.path()).unwrap())
            .collect();
        out.sort();
        out
    }

    #[test]
    fn a_corrupt_registry_is_set_aside_under_a_new_name_each_time() {
        let dir = scratch("corrupt");
        let path = dir.join("sessions.json");
        // An earlier build's fixed set-aside name, already taken.
        fs::write(dir.join("sessions.json.corrupt"), "earlier").unwrap();

        fs::write(&path, "{not json").unwrap();
        let mgr = SessionManager::load(path.clone());
        assert!(mgr.list().is_empty());
        assert!(mgr.is_persistent(), "a set-aside file leaves the registry writable");
        assert!(!path.exists(), "the corrupt file was moved, not left in place");

        // A second corruption in the same millisecond still gets its own name.
        fs::write(&path, "{also bad").unwrap();
        let _ = SessionManager::load(path.clone());
        assert_eq!(
            set_asides(&dir),
            vec!["earlier", "{also bad", "{not json"],
            "every set-aside copy is kept"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_registry_runs_read_only_and_is_never_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("unreadable");
        let path = dir.join("sessions.json");
        let original = r#"{"version":1,"sessions":[]}"#;
        fs::write(&path, original).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&path).is_ok() {
            // Running as root: mode 000 does not stop reads, so there is nothing to test.
            crate::relay_log!("skipped: mode 000 file is still readable (running as root?)");
            let _ = fs::remove_dir_all(&dir);
            return;
        }

        let mut mgr = SessionManager::load(path.clone());
        assert!(!mgr.is_persistent());
        mgr.register(TrackedSession::new(
            "cc-1",
            HarnessKind::ClaudeCode,
            "/w".into(),
        ));
        mgr.observe("cc-1", Observed::Reported(SessionState::Working));

        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert!(set_asides(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_registry_from_a_newer_version_runs_read_only_and_is_left_as_is() {
        let dir = scratch("newer");
        let path = dir.join("sessions.json");
        let newer = r#"{"version":2,"sessions":[{"sessionId":"cc-1","future":true}]}"#;
        fs::write(&path, newer).unwrap();
        let mut mgr = SessionManager::load(path.clone());
        assert!(!mgr.is_persistent());
        assert!(mgr.list().is_empty());
        mgr.register(TrackedSession::new("pi-1", HarnessKind::Pi, "/w".into()));
        assert_eq!(fs::read_to_string(&path).unwrap(), newer);
        assert!(set_asides(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_set_aside_means_the_registry_is_never_saved() {
        let dir = scratch("aside-fails");
        let path = dir.join("sessions.json");
        fs::write(&path, "{not json").unwrap();
        let mut mgr = SessionManager::load_with(
            path.clone(),
            &std::collections::HashSet::new(),
            |_, _| Err(std::io::Error::other("disk full")),
        );
        assert!(!mgr.is_persistent());
        mgr.register(TrackedSession::new("pi-1", HarnessKind::Pi, "/w".into()));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{not json");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unknown_row_is_skipped_and_the_original_file_set_aside() {
        let dir = scratch("unknown-row");
        let path = dir.join("sessions.json");
        // Row 1 carries a state a newer build might write.
        let original = r#"{"version":1,"sessions":[
            {"sessionId":"cc-1","harness":"claude-code","cwd":"/w","state":"idle","mode":"ui","createdAtMs":1},
            {"sessionId":"pi-2","harness":"pi","cwd":"/w","state":"hibernating","mode":"ui","createdAtMs":2}]}"#;
        fs::write(&path, original).unwrap();

        let mut mgr = SessionManager::load(path.clone());
        assert!(mgr.get("cc-1").is_some(), "the readable row is kept");
        assert!(mgr.get("pi-2").is_none());
        assert!(mgr.is_persistent());
        assert_eq!(set_asides(&dir), vec![original.to_string()]);

        mgr.observe("cc-1", Observed::Reported(SessionState::Working));
        assert!(mgr.flush(Duration::from_secs(5)));
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("\"cc-1\"") && !saved.contains("\"pi-2\""));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_loaded_row_with_an_invalid_session_id_is_dropped_and_the_file_set_aside() {
        let dir = scratch("bad-id-row");
        let path = dir.join("sessions.json");
        // Rows 1-3 name ids no client may name: a path separator, the reserved
        // `unattributed`, and an empty id. Row 0 is fine and must survive.
        let original = r#"{"version":1,"sessions":[
            {"sessionId":"cc-1","harness":"claude-code","cwd":"/w","state":"idle","mode":"ui","createdAtMs":1},
            {"sessionId":"pi/../x","harness":"pi","cwd":"/w","state":"idle","mode":"ui","createdAtMs":2},
            {"sessionId":"unattributed","harness":"pi","cwd":"/w","state":"idle","mode":"ui","createdAtMs":3},
            {"sessionId":"","harness":"pi","cwd":"/w","state":"idle","mode":"ui","createdAtMs":4}]}"#;
        fs::write(&path, original).unwrap();

        let parsed = parse_registry(original.as_bytes()).unwrap();
        assert_eq!(parsed.bad_rows.len(), 3, "{:?}", parsed.bad_rows);
        assert!(parsed.bad_rows[0].starts_with("row 1: invalid sessionId"));

        let mut mgr = SessionManager::load(path.clone());
        let ids: Vec<String> = mgr.list().into_iter().map(|s| s.session_id).collect();
        assert_eq!(ids, vec!["cc-1".to_string()], "only the valid row is loaded");
        assert!(mgr.is_persistent(), "bad rows do not fail the whole load");
        assert_eq!(set_asides(&dir), vec![original.to_string()]);

        mgr.observe("cc-1", Observed::Reported(SessionState::Working));
        assert!(mgr.flush(Duration::from_secs(5)));
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("\"cc-1\"") && !saved.contains("unattributed") && !saved.contains("pi/../x"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_harness_session_id_must_be_a_uuid_to_be_recorded_or_resumed() {
        assert!(is_uuid("0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f01"));
        for bad in [
            "",
            "uuid-1",
            "--dangerously-skip-permissions",
            "0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f0",
            "0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f0g",
            "0b9e1c7a4d2f-4e8a-9c3b-5f6a7d8e9f01-",
        ] {
            assert!(!is_uuid(bad), "{bad:?}");
        }

        let mut mgr = SessionManager::default();
        mgr.register(TrackedSession::new(
            "cc-1",
            HarnessKind::ClaudeCode,
            "/w".into(),
        ));
        mgr.set_identity(
            "cc-1",
            HarnessIdentity {
                harness_session_id: Some("--dangerously-skip-permissions".into()),
                ..Default::default()
            },
        );
        assert_eq!(mgr.get("cc-1").unwrap().harness_session_id, None);

        // A value that arrived through the same-user-writable file is checked at handoff.
        mgr.register(TrackedSession {
            harness_session_id: Some("--dangerously-skip-permissions".into()),
            ..TrackedSession::new("cc-2", HarnessKind::ClaudeCode, "/w".into())
        });
        let err = mgr.handoff_to_terminal("cc-2", "t".into()).unwrap_err();
        assert!(err.message.contains("not a UUID"), "{err}");
        assert_eq!(mgr.get("cc-2").unwrap().mode, SessionMode::Ui);
    }

    #[test]
    fn set_identity_accepts_valid_opaque_ids_for_acp_and_codex_only() {
        let mut mgr = SessionManager::default();
        mgr.register(TrackedSession::new("acp-1", HarnessKind::Acp, "/w".into()));
        mgr.register(TrackedSession::new("cx-1", HarnessKind::Codex, "/w".into()));
        mgr.register(TrackedSession::new("cc-1", HarnessKind::ClaudeCode, "/w".into()));
        mgr.register(TrackedSession::new("pi-1", HarnessKind::Pi, "/w".into()));

        assert!(!mgr.set_identity(
            "unknown",
            HarnessIdentity {
                harness_session_id: Some("acp-sess-1".into()),
                ..Default::default()
            },
        ));
        assert!(mgr.set_identity(
            "acp-1",
            HarnessIdentity {
                harness_session_id: Some("acp-sess-1".into()),
                ..Default::default()
            },
        ));
        assert_eq!(mgr.get("acp-1").unwrap().harness_session_id.as_deref(), Some("acp-sess-1"));
        assert!(!mgr.set_identity(
            "acp-1",
            HarnessIdentity {
                harness_session_id: Some("acp-sess-1".into()),
                ..Default::default()
            },
        ));

        assert!(mgr.set_identity(
            "cx-1",
            HarnessIdentity {
                harness_session_id: Some("thr_abc-1".into()),
                ..Default::default()
            },
        ));
        assert_eq!(mgr.get("cx-1").unwrap().harness_session_id.as_deref(), Some("thr_abc-1"));

        for bad in ["../bad", "bad\nid", "\n", "-flag", "a..b"] {
            crate::logline::capture::start();
            assert!(!mgr.set_identity(
                "acp-1",
                HarnessIdentity {
                    harness_session_id: Some(bad.into()),
                    ..Default::default()
                },
            ));
            let logged = crate::logline::capture::take();
            assert!(
                logged.iter().all(|l| !l.contains('\n')),
                "rejected id must be escaped in logs: {logged:?}"
            );
            assert!(!mgr.set_identity(
                "cx-1",
                HarnessIdentity {
                    harness_session_id: Some(bad.into()),
                    ..Default::default()
                },
            ));
        }
        assert_eq!(mgr.get("acp-1").unwrap().harness_session_id.as_deref(), Some("acp-sess-1"));
        assert_eq!(mgr.get("cx-1").unwrap().harness_session_id.as_deref(), Some("thr_abc-1"));

        assert!(!mgr.set_identity(
            "cc-1",
            HarnessIdentity {
                harness_session_id: Some("acp-sess-1".into()),
                ..Default::default()
            },
        ));
        assert!(!mgr.set_identity(
            "pi-1",
            HarnessIdentity {
                harness_session_id: Some("thr_abc-1".into()),
                ..Default::default()
            },
        ));
        assert_eq!(mgr.get("cc-1").unwrap().harness_session_id, None);
        assert_eq!(mgr.get("pi-1").unwrap().harness_session_id, None);
    }

    #[test]
    fn claude_handoff_resumes_the_harness_session_id() {
        let mut mgr = SessionManager::default();
        mgr.register(TrackedSession::new(
            "cc-1",
            HarnessKind::ClaudeCode,
            "/w".into(),
        ));
        assert!(
            mgr.handoff_to_terminal("cc-1", "t".into()).is_err(),
            "no harness id yet"
        );
        mgr.set_identity(
            "cc-1",
            HarnessIdentity {
                harness_session_id: Some("0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f01".into()),
                ..Default::default()
            },
        );
        let spec = mgr.handoff_to_terminal("cc-1", "t".into()).unwrap();
        assert_eq!(spec.argv, vec!["claude", "--resume", "0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f01"]);
    }

    #[test]
    fn minted_ids_carry_the_harness_prefix() {
        let mgr = SessionManager::default();
        let cc = mgr.mint_session_id(HarnessKind::ClaudeCode);
        let pi = mgr.mint_session_id(HarnessKind::Pi);
        assert!(cc.starts_with("cc-") && cc.len() == 11, "{cc}");
        assert!(pi.starts_with("pi-") && pi.len() == 11, "{pi}");
        assert_eq!(
            crate::runtime::SessionRuntime::infer_harness(&cc),
            HarnessKind::ClaudeCode
        );
        assert_eq!(crate::runtime::SessionRuntime::infer_harness(&pi), HarnessKind::Pi);
    }

    #[test]
    fn topic_is_the_first_line_of_the_first_message_only() {
        assert_eq!(
            topic_from_prompt("\n  fix the export button  \nit does nothing on Safari"),
            Some("fix the export button".into())
        );
        assert_eq!(topic_from_prompt("   \n\t"), None);
        let long = "x".repeat(TOPIC_MAX_CHARS + 50);
        assert_eq!(topic_from_prompt(&long).unwrap().chars().count(), TOPIC_MAX_CHARS);

        let mut mgr = SessionManager::default();
        mgr.register(TrackedSession::new("cc-1", HarnessKind::ClaudeCode, "/w".into()));
        assert!(mgr.set_topic_if_unset("cc-1", "   "));
        assert_eq!(mgr.get("cc-1").unwrap().topic, None, "a blank message sets nothing");
        mgr.set_topic_if_unset("cc-1", "first ask\nmore");
        mgr.set_topic_if_unset("cc-1", "second ask");
        assert_eq!(mgr.get("cc-1").unwrap().topic.as_deref(), Some("first ask"));
    }
}
