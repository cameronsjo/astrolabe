pub use astrolabe_protocol::LoggedEvent;
use astrolabe_protocol::RelayEvent;
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{Notify, broadcast};

/// Per-session broadcast bus so subscribers only wake for their own session, share
/// `Arc<LoggedEvent>` without cloning payloads per subscriber, and never suffer cross-session
/// `RecvError::Lagged` storms. Channels with zero receivers are pruned on send.
#[derive(Clone, Debug)]
pub struct EventBus {
    channels: Arc<Mutex<HashMap<String, broadcast::Sender<Arc<LoggedEvent>>>>>,
    capacity: usize,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        Self {
            channels: Arc::new(Mutex::new(HashMap::new())),
            capacity: capacity.max(16),
        }
    }

    pub fn subscribe(&self, session_id: &str) -> broadcast::Receiver<Arc<LoggedEvent>> {
        let mut map = self.channels.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(tx) = map.get(session_id) {
            return tx.subscribe();
        }
        let (tx, rx) = broadcast::channel(self.capacity);
        map.insert(session_id.to_string(), tx);
        rx
    }

    pub fn send(&self, event: LoggedEvent) {
        let mut map = self.channels.lock().unwrap_or_else(|p| p.into_inner());
        let Some(tx) = map.get(&event.session_id) else {
            return;
        };
        if tx.receiver_count() == 0 {
            map.remove(&event.session_id);
            return;
        }
        let _ = tx.send(Arc::new(event));
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(2048)
    }
}

const THIRTY_DAYS_MS: u64 = 30 * 24 * 60 * 60 * 1000;
/// Maximum number of events retained in RAM by [`EventLog`] before oldest entries are evicted.
pub const DEFAULT_MAX_IN_MEMORY_EVENTS: usize = 50_000;
/// Longest a streamed delta waits in the append buffer before it reaches `events.jsonl`.
/// The app watches the state folder and pays for each write there (~0.76 ms of its main
/// thread), and a model streams tens of deltas a second per session; batching them caps
/// those writes near 10 a second however many sessions stream. Subscribers get every event
/// at once whatever this is: it delays only the file.
pub const DELTA_FLUSH_INTERVAL: Duration = Duration::from_millis(100);
/// The append buffer's size: room for a batch of deltas, so a batch is one write.
const APPEND_BUFFER: usize = 64 * 1024;

/// Whether `event` may wait in the append buffer: a streamed text, thinking or tool-input
/// delta. Every other event (approvals, state changes, errors, turn ends) is written at once,
/// and writes any waiting deltas before it, in order.
fn batches(event: &RelayEvent) -> bool {
    matches!(event, RelayEvent::TurnDelta { kind, .. } if matches!(kind.as_str(), "text" | "thinking" | "input_json"))
}

/// Result of a session replay query against [`EventLog`].
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayWindow {
    /// Non-`None` when the client's `last_seq` cannot be satisfied incrementally (e.g.
    /// `"behind_retention"` or `"seq_ahead_of_head"`), so the client must reseed from `events`.
    pub needs_reseed: Option<&'static str>,
    pub earliest_seq: u64,
    pub latest_seq: u64,
    pub events: Vec<LoggedEvent>,
}

impl ReplayWindow {
    pub fn empty() -> Self {
        Self {
            needs_reseed: None,
            earliest_seq: 0,
            latest_seq: 0,
            events: Vec::new(),
        }
    }

    pub fn disabled(latest_seq: u64, needs_reseed: bool) -> Self {
        Self {
            needs_reseed: needs_reseed.then_some("event_log_disabled"),
            earliest_seq: 0,
            latest_seq,
            events: Vec::new(),
        }
    }
}

/// Durable append-only event log with monotonic sequence numbers, 30-day rolling retention,
/// bounded in-memory retention, persistent buffered append handle, and O(session_events)
/// `replay_since` / `replay_window`.
pub struct EventLog {
    path: PathBuf,
    next_seq: u64,
    max_entries: usize,
    entries: VecDeque<LoggedEvent>,
    /// Monotonic logical offset of `entries[0]`, so `by_session` indices remain valid across
    /// front evictions without rebuilding the index.
    base_offset: usize,
    /// Per-session logical indices into `entries` (sorted by ascending `seq`).
    by_session: HashMap<String, VecDeque<usize>>,
    /// Persistent buffered append handle, opened lazily on first append and reset on rewrite.
    writer: Option<BufWriter<File>>,
    /// When the oldest delta still in the append buffer was appended ([`batches`]).
    unflushed_since: Option<Instant>,
    /// The highest `seq` still in the append buffer.
    unflushed_seq: u64,
    /// Woken when a delta starts waiting in the buffer, so [`run_flusher`] writes it out
    /// within [`DELTA_FLUSH_INTERVAL`]. Without one (a log no relay runs), a waiting delta
    /// is written by the next append past the interval, the next other event, a
    /// [`EventLog::flush_pending`] or the log's drop.
    flush_wake: Option<Arc<Notify>>,
    /// Highest sequence number lost due to a failed `append` I/O error. Any reconnecting
    /// client whose `last_seq < gap` must reseed instead of assuming contiguous replay.
    last_gap_seq: Option<u64>,
}

impl std::fmt::Debug for EventLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventLog")
            .field("path", &self.path)
            .field("next_seq", &self.next_seq)
            .field("entries_len", &self.entries.len())
            .field("sessions", &self.by_session.len())
            .finish()
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn build_session_index(
    entries: &VecDeque<LoggedEvent>,
    base_offset: usize,
) -> HashMap<String, VecDeque<usize>> {
    let mut by_session: HashMap<String, VecDeque<usize>> = HashMap::new();
    for (idx, ev) in entries.iter().enumerate() {
        by_session
            .entry(ev.session_id.clone())
            .or_default()
            .push_back(base_offset + idx);
    }
    by_session
}

/// The fields of one log line that opening the log needs from every line. `sessionId` and
/// `event` must be present (as for a full [`LoggedEvent`]) but are skipped, not built.
#[derive(serde::Deserialize)]
struct LineHead {
    seq: u64,
    #[serde(rename = "tsMs")]
    ts_ms: u64,
    #[serde(rename = "sessionId")]
    _session_id: serde::de::IgnoredAny,
    #[serde(rename = "event")]
    _event: serde::de::IgnoredAny,
}

/// What one pass over the log file found.
#[derive(Default)]
struct LoadedTail {
    /// The newest `max_entries` lines inside the retention window, oldest first.
    tail: VecDeque<String>,
    /// How many lines were inside the retention window.
    kept: usize,
    /// The highest `seq` on any line, inside the window or not.
    max_seq: u64,
    /// Some line is older than the window: the file must be rewritten without it.
    stale: bool,
    /// One bit per line of the file, set for a line the rewrite keeps (an entry inside the
    /// window), so the rewrite need not parse the file again.
    keep: Vec<u64>,
}

impl LoadedTail {
    fn mark(&mut self, line_no: usize, keep: bool) {
        let (word, bit) = (line_no / 64, line_no % 64);
        if self.keep.len() <= word {
            self.keep.push(0);
        }
        if keep {
            self.keep[word] |= 1 << bit;
        }
    }

    fn kept_line(&self, line_no: usize) -> bool {
        self.keep
            .get(line_no / 64)
            .is_some_and(|w| w & (1 << (line_no % 64)) != 0)
    }
}

/// Reads the log once, keeping at most `max_entries` raw lines in memory, so opening a log
/// of millions of events neither builds every event nor holds them all (it once did both:
/// ~1.2 s and ~470 MiB per million events, kept after start-up).
fn read_tail(path: &Path, cutoff_ms: u64, max_entries: usize) -> std::io::Result<LoadedTail> {
    let mut out = LoadedTail::default();
    for (line_no, line) in BufReader::new(File::open(path)?).lines().enumerate() {
        let line = line?;
        let head = if line.trim().is_empty() {
            None
        } else {
            serde_json::from_str::<LineHead>(&line).ok()
        };
        let Some(head) = head else {
            out.mark(line_no, false);
            continue;
        };
        out.max_seq = out.max_seq.max(head.seq);
        if head.ts_ms < cutoff_ms {
            out.stale = true;
            out.mark(line_no, false);
            continue;
        }
        out.mark(line_no, true);
        out.kept += 1;
        if out.tail.len() == max_entries {
            out.tail.pop_front();
        }
        out.tail.push_back(line);
    }
    Ok(out)
}

/// Rewrites the log with only the lines [`read_tail`] marked kept (temp file, fsync,
/// rename), streaming it, so memory stays flat whatever the file's size. Kept lines are
/// copied as they are; stale lines and lines that are not log entries are dropped.
fn rewrite_without_stale(path: &Path, loaded: &LoadedTail) -> std::io::Result<()> {
    let tmp = path.with_extension("jsonl.tmp");
    let f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    let mut w = BufWriter::new(f);
    for (line_no, line) in BufReader::new(File::open(path)?).lines().enumerate() {
        let line = line?;
        if loaded.kept_line(line_no) {
            w.write_all(line.as_bytes())?;
            w.write_all(b"\n")?;
        }
    }
    w.flush()?;
    let f = w.into_inner().map_err(|e| e.into_error())?;
    f.sync_all()?;
    fs::rename(&tmp, path)
}

impl EventLog {
    pub fn open(path: impl Into<PathBuf>) -> std::io::Result<Self> {
        Self::open_with_max_entries(path, DEFAULT_MAX_IN_MEMORY_EVENTS)
    }

    pub fn open_with_max_entries(
        path: impl Into<PathBuf>,
        max_entries: usize,
    ) -> std::io::Result<Self> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let max_entries = max_entries.max(1);
        let cutoff = now_ms().saturating_sub(THIRTY_DAYS_MS);
        let mut loaded = LoadedTail::default();
        if path.exists() {
            // The log holds approval records and tool input; keep it owner-only even if an
            // earlier build created it with the default umask.
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            loaded = read_tail(&path, cutoff, max_entries)?;
            if loaded.stale
                && let Err(e) = rewrite_without_stale(&path, &loaded)
            {
                crate::relay_log!(
                    "[astrolabe-relay] event log prune failed; keeping all entries. Path: {}, Error: {e}",
                    path.display()
                );
            }
        }

        // Only the newest `max_entries` lines are parsed in full; the rest were read for
        // their `seq` and `tsMs` alone. What stays in memory is what the cap below would
        // have kept of the whole file (`enforce_memory_cap`'s batch included).
        let mut entries: VecDeque<LoggedEvent> = VecDeque::with_capacity(loaded.tail.len());
        while let Some(line) = loaded.tail.pop_front() {
            if let Ok(ev) = serde_json::from_str::<LoggedEvent>(&line) {
                entries.push_back(ev);
            }
        }
        let kept = loaded.kept;
        if kept > max_entries {
            let to_drop = (kept - max_entries)
                .max((max_entries / 10).max(1))
                .min(kept - 1);
            while entries.len() > kept - to_drop {
                entries.pop_front();
            }
        }

        let by_session = build_session_index(&entries, 0);
        Ok(Self {
            path,
            next_seq: loaded.max_seq + 1,
            max_entries,
            entries,
            base_offset: 0,
            by_session,
            writer: None,
            unflushed_since: None,
            unflushed_seq: 0,
            flush_wake: None,
            last_gap_seq: None,
        })
    }

    fn enforce_memory_cap(&mut self) {
        if self.entries.len() <= self.max_entries {
            return;
        }
        let excess = self.entries.len().saturating_sub(self.max_entries);
        let drop_batch = (self.max_entries / 10).max(1);
        let to_drop = excess
            .max(drop_batch)
            .min(self.entries.len().saturating_sub(1));
        for _ in 0..to_drop {
            if let Some(ev) = self.entries.pop_front() {
                let dropped_offset = self.base_offset;
                self.base_offset += 1;
                if let Some(indices) = self.by_session.get_mut(&ev.session_id) {
                    if indices.front() == Some(&dropped_offset) {
                        indices.pop_front();
                    }
                    if indices.is_empty() {
                        self.by_session.remove(&ev.session_id);
                    }
                }
            }
        }
    }

    pub fn append(
        &mut self,
        session_id: impl Into<String>,
        event: RelayEvent,
    ) -> std::io::Result<LoggedEvent> {
        let entry = LoggedEvent {
            seq: self.next_seq,
            ts_ms: now_ms(),
            session_id: session_id.into(),
            event,
        };
        self.next_seq += 1;

        if self.writer.is_none() {
            let f = match OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(&self.path)
            {
                Ok(f) => f,
                Err(e) => {
                    self.record_gap(entry.seq);
                    return Err(e);
                }
            };
            self.writer = Some(BufWriter::with_capacity(APPEND_BUFFER, f));
        }
        let line = serde_json::to_string(&entry).unwrap_or_default();
        let wait = batches(&entry.event)
            && self
                .unflushed_since
                .is_none_or(|t| t.elapsed() < DELTA_FLUSH_INTERVAL);
        if let Some(w) = self.writer.as_mut() {
            let written = writeln!(w, "{line}").and_then(|()| if wait { Ok(()) } else { w.flush() });
            if let Err(e) = written {
                // Drop broken handle so the next append tries to reopen cleanly. Deltas that
                // were waiting in it may be lost too; the gap covers them (it is the highest
                // seq lost).
                self.writer = None;
                self.unflushed_since = None;
                self.record_gap(entry.seq);
                return Err(e);
            }
        }
        if wait {
            self.unflushed_seq = entry.seq;
            if self.unflushed_since.is_none() {
                self.unflushed_since = Some(Instant::now());
                if let Some(wake) = &self.flush_wake {
                    wake.notify_one();
                }
            }
        } else {
            self.unflushed_since = None;
        }
        let logical_idx = self.base_offset + self.entries.len();
        self.by_session
            .entry(entry.session_id.clone())
            .or_default()
            .push_back(logical_idx);
        self.entries.push_back(entry.clone());
        self.enforce_memory_cap();
        Ok(entry)
    }

    /// Lets [`run_flusher`] write waiting deltas out on time; see [`Self::flush_wake`].
    pub fn set_flush_wake(&mut self, wake: Arc<Notify>) {
        self.flush_wake = Some(wake);
    }

    /// When the deltas waiting in the append buffer are due on disk, if any wait.
    pub fn flush_due(&self) -> Option<Instant> {
        self.unflushed_since.map(|t| t + DELTA_FLUSH_INTERVAL)
    }

    /// Writes any deltas waiting in the append buffer to the file. A failed write drops the
    /// handle and marks the gap, as a failed append does.
    pub fn flush_pending(&mut self) -> std::io::Result<()> {
        if self.unflushed_since.take().is_none() {
            return Ok(());
        }
        let Some(w) = self.writer.as_mut() else {
            return Ok(());
        };
        if let Err(e) = w.flush() {
            self.writer = None;
            self.record_gap(self.unflushed_seq);
            return Err(e);
        }
        Ok(())
    }

    fn record_gap(&mut self, seq: u64) {
        self.last_gap_seq = Some(self.last_gap_seq.map_or(seq, |g| g.max(seq)));
    }

    pub fn last_gap_seq(&self) -> Option<u64> {
        self.last_gap_seq
    }

    pub fn earliest_seq(&self) -> u64 {
        self.entries.front().map(|e| e.seq).unwrap_or(0)
    }

    pub fn latest_seq(&self) -> u64 {
        self.entries.back().map(|e| e.seq).unwrap_or(0)
    }

    pub fn replay_since(&self, session_id: &str, last_seq: u64) -> Vec<LoggedEvent> {
        let Some(indices) = self.by_session.get(session_id) else {
            return Vec::new();
        };
        let base = self.base_offset;
        let start = indices.partition_point(|&logical| self.entries[logical - base].seq <= last_seq);
        indices
            .iter()
            .skip(start)
            .map(|&logical| self.entries[logical - base].clone())
            .collect()
    }

    /// Computes a [`ReplayWindow`] for `session_id` starting after `last_seq`.
    ///
    /// - `last_seq == 0`: normal full seed (`needs_reseed: None`).
    /// - `last_seq > latest_seq`: client is ahead of relay head -> `needs_reseed: Some("seq_ahead_of_head")`
    ///   with all retained events for `session_id`.
    /// - `earliest_seq > 0 && last_seq + 1 < earliest_seq`: client fell behind retention ->
    ///   `needs_reseed: Some("behind_retention")` with all retained events for `session_id`.
    /// - Otherwise: normal incremental replay (`needs_reseed: None`) of events with `seq > last_seq`.
    pub fn replay_window(&self, session_id: &str, last_seq: u64) -> ReplayWindow {
        let earliest_seq = self.earliest_seq();
        let latest_seq = self.latest_seq().max(self.last_gap_seq.unwrap_or(0));

        let needs_reseed = if last_seq == 0 {
            None
        } else if last_seq > latest_seq {
            Some("seq_ahead_of_head")
        } else if earliest_seq > 0 && last_seq.saturating_add(1) < earliest_seq {
            Some("behind_retention")
        } else if self.last_gap_seq.is_some_and(|gap| last_seq < gap) {
            Some("append_gap")
        } else {
            None
        };

        let events = if needs_reseed.is_some() {
            self.replay_since(session_id, 0)
        } else {
            self.replay_since(session_id, last_seq)
        };

        ReplayWindow {
            needs_reseed,
            earliest_seq,
            latest_seq,
            events,
        }
    }

    pub fn prune_older_than(&mut self, cutoff_ms: u64) -> std::io::Result<usize> {
        let before = self.entries.len();
        self.entries.retain(|e| e.ts_ms >= cutoff_ms);
        let removed = before.saturating_sub(self.entries.len());
        if removed > 0 {
            self.base_offset = 0;
            self.by_session = build_session_index(&self.entries, 0);
            // Dropping the handle writes out any waiting deltas; the rewrite then replaces
            // the file from memory.
            self.writer = None;
            self.unflushed_since = None;
            self.rewrite_file()?;
        }
        Ok(removed)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn rewrite_file(&self) -> std::io::Result<()> {
        let tmp = self.path.with_extension("jsonl.tmp");
        let f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        let mut w = BufWriter::new(f);
        for entry in &self.entries {
            let line = serde_json::to_string(entry).unwrap_or_default();
            writeln!(w, "{line}")?;
        }
        w.flush()?;
        let f = w.into_inner().map_err(|e| e.into_error())?;
        f.sync_all()?;
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

/// Writes waiting deltas out within [`DELTA_FLUSH_INTERVAL`] of the first one: wakes when
/// one starts waiting (`wake`, set on the log with [`EventLog::set_flush_wake`]) and sleeps
/// until it is due. Runs for the relay's life; idle, it only waits.
pub async fn run_flusher(log: Arc<Mutex<EventLog>>, wake: Arc<Notify>) {
    loop {
        wake.notified().await;
        loop {
            let due = log.lock().unwrap_or_else(|p| p.into_inner()).flush_due();
            let Some(due) = due else { break };
            if due > Instant::now() {
                tokio::time::sleep_until(due.into()).await;
                continue;
            }
            let mut guard = log.lock().unwrap_or_else(|p| p.into_inner());
            if let Err(e) = guard.flush_pending() {
                crate::relay_log!(
                    "[astrolabe-relay] event log append failed. Path: {}, Error: {e}",
                    guard.path().display()
                );
            }
            break;
        }
    }
}

/// Appends `event` to the shared log (or falls back to `fallback_seq` when the log is disabled or
/// fails to write) and broadcasts the resulting [`LoggedEvent`] with its exact sequence number.
pub fn emit_event(
    log: &Option<Arc<Mutex<EventLog>>>,
    fallback_seq: &AtomicU64,
    events_tx: &EventBus,
    session_id: &str,
    event: RelayEvent,
) -> LoggedEvent {
    // Seq assignment and broadcast happen under one lock, so subscribers see seqs in order.
    // Without it, two emitters could send seq 6 before seq 5, and a subscriber that drops
    // `seq <= last_sent` would lose 5 for good.
    static EMIT_ORDER: Mutex<()> = Mutex::new(());
    let _order = EMIT_ORDER.lock().unwrap_or_else(|p| p.into_inner());
    let logged = if let Some(log) = log {
        let mut guard = match log.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        match guard.append(session_id, event.clone()) {
            Ok(entry) => {
                fallback_seq.fetch_max(entry.seq, Ordering::Relaxed);
                entry
            }
            Err(e) => {
                crate::relay_log!(
                    "[astrolabe-relay] event log append failed. Path: {}, SessionId: {session_id}, Error: {e}",
                    guard.path().display()
                );
                let seq = guard
                    .last_gap_seq()
                    .unwrap_or_else(|| fallback_seq.fetch_add(1, Ordering::Relaxed) + 1);
                fallback_seq.fetch_max(seq, Ordering::Relaxed);
                LoggedEvent {
                    seq,
                    ts_ms: now_ms(),
                    session_id: session_id.to_string(),
                    event,
                }
            }
        }
    } else {
        let seq = fallback_seq.fetch_add(1, Ordering::Relaxed) + 1;
        LoggedEvent {
            seq,
            ts_ms: now_ms(),
            session_id: session_id.to_string(),
            event,
        }
    };
    events_tx.send(logged.clone());
    logged
}

#[cfg(test)]
mod tests {
    use super::*;
    use astrolabe_protocol::{HarnessKind, SessionMode, SessionStatus};

    fn delta(sid: &str, text: &str) -> RelayEvent {
        RelayEvent::TurnDelta {
            session_id: sid.into(),
            message_id: "m".into(),
            kind: "text".into(),
            delta: text.into(),
            block_index: None,
            parent_tool_use_id: None,
        }
    }

    #[test]
    fn log_file_is_owner_only_on_create_and_on_reopen() {
        let path =
            std::env::temp_dir().join(format!("astrolabe-evlog-mode-{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&path);
        fs::write(&path, "").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let mut log = EventLog::open(&path).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::remove_file(&path).unwrap();
        log.append("ses_1", delta("ses_1", "x")).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn appends_replays_since_last_seq_and_prunes_old_entries() {
        let path =
            std::env::temp_dir().join(format!("astrolabe-evlog-{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&path);

        let mut log = EventLog::open(&path).unwrap();
        let e1 = log
            .append(
                "ses_1",
                RelayEvent::SessionState {
                    session_id: "ses_1".into(),
                    harness: HarnessKind::Pi,
                    mode: SessionMode::Ui,
                    status: SessionStatus::Working,
                    model: None,
                    cwd: "/tmp".into(),
                    worktree: None,
                    thread_child: false,
                },
            )
            .unwrap();
        let e2 = log.append("ses_1", delta("ses_1", "hello")).unwrap();
        let _other = log.append("ses_2", delta("ses_2", "other")).unwrap();

        assert_eq!(e1.seq, 1);
        assert_eq!(e2.seq, 2);
        assert_eq!(log.earliest_seq(), 1);
        assert_eq!(log.latest_seq(), 3);

        let replayed = log.replay_since("ses_1", 1);
        assert_eq!(replayed.len(), 1);
        assert_eq!(replayed[0].seq, 2);

        // Reopen from disk and verify persistence + pruning (streamed deltas wait in the
        // append buffer until flushed).
        log.flush_pending().unwrap();
        let mut reopened = EventLog::open(&path).unwrap();
        assert_eq!(reopened.replay_since("ses_1", 0).len(), 2);
        let pruned = reopened.prune_older_than(u64::MAX).unwrap();
        assert_eq!(pruned, 3);
        assert_eq!(reopened.replay_since("ses_1", 0).len(), 0);
        assert_eq!(reopened.earliest_seq(), 0);
        assert_eq!(reopened.latest_seq(), 0);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn replay_window_detects_behind_retention_and_ahead_of_head() {
        let path = std::env::temp_dir()
            .join(format!("astrolabe-evlog-win-{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&path);

        // Write synthetic entries starting at seq 10 (simulating pruned 1..9).
        let e10 = LoggedEvent {
            seq: 10,
            ts_ms: now_ms(),
            session_id: "cc-1".into(),
            event: delta("cc-1", "a"),
        };
        let e11 = LoggedEvent {
            seq: 11,
            ts_ms: now_ms(),
            session_id: "cc-2".into(),
            event: delta("cc-2", "b"),
        };
        let e12 = LoggedEvent {
            seq: 12,
            ts_ms: now_ms(),
            session_id: "cc-1".into(),
            event: delta("cc-1", "c"),
        };
        let raw = format!(
            "{}\n{}\n{}\n",
            serde_json::to_string(&e10).unwrap(),
            serde_json::to_string(&e11).unwrap(),
            serde_json::to_string(&e12).unwrap(),
        );
        fs::write(&path, raw).unwrap();

        let log = EventLog::open(&path).unwrap();
        assert_eq!(log.earliest_seq(), 10);
        assert_eq!(log.latest_seq(), 12);

        // Initial connect (last_seq=0) -> normal Seed with all cc-1 events.
        let w0 = log.replay_window("cc-1", 0);
        assert_eq!(w0.needs_reseed, None);
        assert_eq!(w0.events.len(), 2);
        assert_eq!(w0.events[0].seq, 10);
        assert_eq!(w0.events[1].seq, 12);

        // Incremental (last_seq=10) -> only seq 12, no reseed.
        let w10 = log.replay_window("cc-1", 10);
        assert_eq!(w10.needs_reseed, None);
        assert_eq!(w10.events.len(), 1);
        assert_eq!(w10.events[0].seq, 12);

        // Exact boundary (last_seq=9, earliest=10 -> 9+1 == 10) -> no gap, no reseed.
        let w9 = log.replay_window("cc-1", 9);
        assert_eq!(w9.needs_reseed, None);
        assert_eq!(w9.events.len(), 2);

        // Behind retention (last_seq=5, earliest=10) -> reseed with full retained cc-1 history.
        let w5 = log.replay_window("cc-1", 5);
        assert_eq!(w5.needs_reseed, Some("behind_retention"));
        assert_eq!(w5.events.len(), 2);

        // Ahead of head (last_seq=99, latest=12) -> reseed with full retained cc-1 history.
        let w99 = log.replay_window("cc-1", 99);
        assert_eq!(w99.needs_reseed, Some("seq_ahead_of_head"));
        assert_eq!(w99.events.len(), 2);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn in_memory_cap_evicts_oldest_entries_and_triggers_behind_retention() {
        let path = std::env::temp_dir()
            .join(format!("astrolabe-evlog-cap-{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&path);

        let mut log = EventLog::open_with_max_entries(&path, 5).unwrap();
        for i in 1..=10 {
            let sid = if i % 2 == 0 { "ses_2" } else { "ses_1" };
            log.append(sid, delta(sid, &format!("ev-{i}"))).unwrap();
        }

        assert!(log.entries.len() <= 5);
        assert_eq!(log.earliest_seq(), 6);
        assert_eq!(log.latest_seq(), 10);

        // Client behind evicted sequence gets behind_retention reseed with retained session events.
        let behind = log.replay_window("ses_1", 2);
        assert_eq!(behind.needs_reseed, Some("behind_retention"));
        assert_eq!(behind.earliest_seq, 6);
        assert_eq!(behind.latest_seq, 10);
        let seqs: Vec<u64> = behind.events.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, vec![7, 9]);

        // Client right at the retention boundary (5 + 1 == 6) replays incrementally without reseed.
        let boundary = log.replay_window("ses_1", 5);
        assert_eq!(boundary.needs_reseed, None);
        let boundary_seqs: Vec<u64> = boundary.events.iter().map(|e| e.seq).collect();
        assert_eq!(boundary_seqs, vec![7, 9]);

        // Reopening with a cap also bounds in-memory entries from disk.
        log.flush_pending().unwrap();
        let reopened = EventLog::open_with_max_entries(&path, 4).unwrap();
        assert_eq!(reopened.entries.len(), 4);
        assert_eq!(reopened.earliest_seq(), 7);
        assert_eq!(reopened.latest_seq(), 10);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn open_keeps_only_the_capped_tail_in_memory_and_streams_out_stale_lines() {
        let path = std::env::temp_dir()
            .join(format!("astrolabe-evlog-tail-{}.jsonl", std::process::id()));
        let line = |seq: u64, ts_ms: u64| {
            serde_json::to_string(&LoggedEvent {
                seq,
                ts_ms,
                session_id: "cc-1".into(),
                event: delta("cc-1", &format!("ev-{seq}")),
            })
            .unwrap()
        };
        let now = now_ms();
        let old = now - THIRTY_DAYS_MS - 1000;
        let mut raw = String::new();
        // Three stale lines (one with the highest seq), garbage, then twenty fresh lines.
        for seq in [1, 2, 99] {
            raw.push_str(&line(seq, old));
            raw.push('\n');
        }
        raw.push_str("not json\n\n");
        for seq in 10..30 {
            raw.push_str(&line(seq, now));
            raw.push('\n');
        }
        fs::write(&path, &raw).unwrap();

        let mut log = EventLog::open_with_max_entries(&path, 5).unwrap();
        let seqs: Vec<u64> = log.entries.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, vec![25, 26, 27, 28, 29], "the newest five fresh entries");
        assert_eq!(log.append("cc-1", delta("cc-1", "next")).unwrap().seq, 100);
        log.flush_pending().unwrap();

        let on_disk = fs::read_to_string(&path).unwrap();
        let disk_seqs: Vec<u64> = on_disk
            .lines()
            .map(|l| serde_json::from_str::<LoggedEvent>(l).unwrap().seq)
            .collect();
        assert_eq!(disk_seqs, (10..30).chain([100]).collect::<Vec<_>>());
        assert!(on_disk.starts_with(&line(10, now)), "fresh lines are copied as they were");

        // Nothing stale: the file is left alone and is not rewritten.
        let before = fs::read_to_string(&path).unwrap();
        let reopened = EventLog::open_with_max_entries(&path, 50).unwrap();
        assert_eq!(reopened.entries.len(), 21);
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        let _ = fs::remove_file(&path);
    }

    fn disk_seqs(path: &Path) -> Vec<u64> {
        fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str::<LoggedEvent>(l).unwrap().seq)
            .collect()
    }

    fn turn_end(sid: &str) -> RelayEvent {
        RelayEvent::TurnEnd {
            session_id: sid.into(),
            duration_ms: None,
            cost_usd: None,
            is_error: false,
        }
    }

    #[test]
    fn streamed_deltas_wait_in_the_buffer_and_any_other_event_writes_them_in_order() {
        let path = std::env::temp_dir()
            .join(format!("astrolabe-evlog-batch-{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&path);
        let mut log = EventLog::open(&path).unwrap();
        for i in 0..5 {
            log.append("cc-1", delta("cc-1", &format!("d{i}"))).unwrap();
        }
        assert_eq!(log.replay_since("cc-1", 0).len(), 5, "memory has them at once");
        assert!(disk_seqs(&path).is_empty(), "the deltas wait in the buffer");
        assert!(log.flush_due().is_some());

        // An error delta is not a streamed one: it goes out at once, with the five before it.
        let err = RelayEvent::TurnDelta {
            session_id: "cc-1".into(),
            message_id: "m".into(),
            kind: "error".into(),
            delta: "boom".into(),
            block_index: None,
            parent_tool_use_id: None,
        };
        log.append("cc-1", err).unwrap();
        assert_eq!(disk_seqs(&path), vec![1, 2, 3, 4, 5, 6]);
        assert!(log.flush_due().is_none());

        log.append("cc-1", delta("cc-1", "late")).unwrap();
        log.append("cc-1", turn_end("cc-1")).unwrap();
        assert_eq!(disk_seqs(&path), (1..=8).collect::<Vec<_>>());

        // Past the interval, the next delta writes the batch itself.
        log.append("cc-1", delta("cc-1", "a")).unwrap();
        std::thread::sleep(DELTA_FLUSH_INTERVAL + Duration::from_millis(20));
        log.append("cc-1", delta("cc-1", "b")).unwrap();
        assert_eq!(disk_seqs(&path), (1..=10).collect::<Vec<_>>());

        // flush_pending and drop write whatever waits.
        log.append("cc-1", delta("cc-1", "c")).unwrap();
        log.flush_pending().unwrap();
        assert_eq!(disk_seqs(&path).last(), Some(&11));
        log.append("cc-1", delta("cc-1", "d")).unwrap();
        drop(log);
        assert_eq!(disk_seqs(&path).last(), Some(&12));
        let _ = fs::remove_file(&path);
    }

    #[tokio::test]
    async fn the_flusher_writes_a_waiting_delta_within_the_interval() {
        let path = std::env::temp_dir()
            .join(format!("astrolabe-evlog-flusher-{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&path);
        let log = Arc::new(Mutex::new(EventLog::open(&path).unwrap()));
        let wake = Arc::new(Notify::new());
        log.lock().unwrap().set_flush_wake(Arc::clone(&wake));
        let task = tokio::spawn(run_flusher(Arc::clone(&log), wake));
        for round in 0..2u64 {
            let start = Instant::now();
            log.lock()
                .unwrap()
                .append("cc-1", delta("cc-1", "x"))
                .unwrap();
            assert!(disk_seqs(&path).len() as u64 == round, "not written yet");
            while disk_seqs(&path).len() as u64 == round {
                assert!(start.elapsed() < Duration::from_secs(2), "the flusher never wrote it");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let took = start.elapsed();
            assert!(
                took >= DELTA_FLUSH_INTERVAL - Duration::from_millis(5),
                "written after {took:?}, before the interval"
            );
        }
        task.abort();
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn emit_event_falls_back_to_atomic_seq_when_log_is_disabled() {
        let bus = EventBus::new(16);
        let mut rx = bus.subscribe("cc-1");
        let mut rx_other = bus.subscribe("cc-2");
        let fallback = AtomicU64::new(0);
        let e1 = emit_event(&None, &fallback, &bus, "cc-1", delta("cc-1", "one"));
        let e2 = emit_event(&None, &fallback, &bus, "cc-1", delta("cc-1", "two"));
        assert_eq!(e1.seq, 1);
        assert_eq!(e2.seq, 2);
        assert_eq!(rx.try_recv().unwrap().seq, 1);
        assert_eq!(rx.try_recv().unwrap().seq, 2);
        // Other session's subscriber receives nothing (per-session isolation).
        assert!(rx_other.try_recv().is_err());
    }

    #[test]
    fn failed_append_marks_gap_so_reconnecting_clients_reseed() {
        let dir = std::env::temp_dir().join(format!(
            "astrolabe-evlog-gap-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("events.jsonl");

        let mut log = EventLog::open(&path).unwrap();
        let e1 = log.append("s1", delta("s1", "one")).unwrap();
        assert_eq!(e1.seq, 1);

        // Force the next append to fail by closing the writer and replacing the file with a directory.
        log.writer = None;
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();

        assert!(log.append("s1", delta("s1", "lost")).is_err());
        assert_eq!(log.last_gap_seq(), Some(2));

        // Restore the path and append event 3.
        fs::remove_dir(&path).unwrap();
        let e3 = log.append("s1", delta("s1", "three")).unwrap();
        assert_eq!(e3.seq, 3);

        // Client reconnecting at seq 1 is behind the gap -> must reseed with "append_gap".
        let behind = log.replay_window("s1", 1);
        assert_eq!(behind.needs_reseed, Some("append_gap"));
        assert_eq!(behind.latest_seq, 3);

        // Client already at seq 3 is past the gap -> incremental (no reseed).
        let caught_up = log.replay_window("s1", 3);
        assert_eq!(caught_up.needs_reseed, None);
        assert!(caught_up.events.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
