pub use astrolabe_protocol::LoggedEvent;
use astrolabe_protocol::{RelayEvent, TodoItem};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{Notify, broadcast};

/// Longest a streamed delta waits in the append buffer before it reaches `events.jsonl`.
/// The app watches the state folder and pays for each write there (~0.76 ms of its main
/// thread), and a model streams tens of deltas a second per session; batching them caps
/// those writes near 10 a second however many sessions stream. Subscribers get every event
/// at once whatever this is: it delays only the file.
pub const DELTA_FLUSH_INTERVAL: Duration = Duration::from_millis(100);
/// The append buffer's size: room for a batch of deltas, so a batch is one write.
const APPEND_BUFFER: usize = 64 * 1024;
/// How far past the persisted head a log opened after an unclean stop starts its seqs: past
/// every seq the stopped relay could have handed subscribers without writing it. That is at
/// most one per line in the append buffer (every line is at least a byte), with room to spare
/// for lines the OS had not put on disk when the machine itself went down.
const UNCLEAN_SEQ_SKIP: u64 = 1 << 20;
const _: () = assert!(APPEND_BUFFER as u64 <= UNCLEAN_SEQ_SKIP);

/// Whether `event` may wait in the append buffer: a streamed text, thinking or tool-input
/// delta. Every other event (approvals, state changes, errors, turn ends) is written at once,
/// and writes any waiting deltas before it, in order.
fn batches(event: &RelayEvent) -> bool {
    matches!(event, RelayEvent::TurnDelta { kind, .. } if matches!(kind.as_str(), "text" | "thinking" | "input_json"))
}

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
/// Lines older than the retention window are removed from the file only once they are more than
/// this share of its lines, or more than [`STALE_REWRITE_BYTES`], so a start does not rewrite
/// and fsync the whole log to drop the day or so that aged out since the last one.
const STALE_REWRITE_PERCENT: u64 = 25;
const STALE_REWRITE_BYTES: u64 = 64 * 1024 * 1024;

/// The two fields of an `events.jsonl` line the open scan needs; the rest is skipped unparsed.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LineHeader {
    seq: u64,
    ts_ms: u64,
}

/// What the open scan saw of lines older than the retention window.
#[derive(Debug, Default)]
struct StaleScan {
    lines: u64,
    stale_lines: u64,
    stale_bytes: u64,
}

impl StaleScan {
    fn worth_rewriting(&self) -> bool {
        self.stale_lines > 0
            && (self.stale_lines * 100 > self.lines * STALE_REWRITE_PERCENT
                || self.stale_bytes > STALE_REWRITE_BYTES)
    }
}

fn is_stale_line(line: &[u8], cutoff_ms: u64) -> bool {
    serde_json::from_slice::<LineHeader>(line).is_ok_and(|h| h.ts_ms < cutoff_ms)
}

/// Rewrites `path` without its lines older than `cutoff_ms`, copying every other line byte for
/// byte from the file itself. It never writes from the in-memory window, which holds only the
/// newest entries: the file keeps every line inside the retention window, `approval.resolved`
/// audit records included, and lines this build cannot read. Blank lines are dropped. Returns
/// how many lines were removed; with none, the file is left as it is.
fn rewrite_without_stale(path: &Path, cutoff_ms: u64) -> std::io::Result<usize> {
    let src = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let tmp = path.with_extension("jsonl.tmp");
    let f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    let mut w = BufWriter::new(f);
    let mut reader = BufReader::new(src);
    let mut buf = Vec::new();
    let mut removed = 0usize;
    let copied = (|| -> std::io::Result<()> {
        loop {
            buf.clear();
            if reader.read_until(b'\n', &mut buf)? == 0 {
                return Ok(());
            }
            let line = buf.strip_suffix(b"\n").unwrap_or(&buf);
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.trim_ascii().is_empty() {
                continue;
            }
            if is_stale_line(line, cutoff_ms) {
                removed += 1;
                continue;
            }
            w.write_all(line)?;
            w.write_all(b"\n")?;
        }
    })();
    if let Err(e) = copied {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if removed == 0 {
        drop(w);
        let _ = fs::remove_file(&tmp);
        return Ok(0);
    }
    w.flush()?;
    let f = w.into_inner().map_err(|e| e.into_error())?;
    f.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(removed)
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

/// Durable append-only event log with monotonic sequence numbers, 30-day retention (older lines
/// leave the file in batches, see [`STALE_REWRITE_PERCENT`]),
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
    /// Each session's last plan, kept past the eviction of its event from `entries`.
    plans: HashMap<String, Vec<TodoItem>>,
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
    /// After an unclean stop, `(persisted head, last skipped seq)`: seqs the stopped relay may
    /// have handed out and never written. A client whose `last_seq` is in that range saw
    /// events the log does not have, so it reseeds ([`Self::take_clean_marker`]).
    restart_gap: Option<(u64, u64)>,
    /// The clean-stop marker ([`Self::mark_clean`]) may be on disk, so the next append must
    /// remove it and write through before its seq goes out.
    marker_on_disk: bool,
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
        let cutoff_ms = now_ms().saturating_sub(THIRTY_DAYS_MS);
        // One pass that reads only each line's `seq` and `tsMs`: the relay keeps just the
        // newest `max_entries` in memory, so only those lines are parsed in full. This runs
        // before the sockets bind, so it is the wait before the first Chat after the relay
        // starts.
        let mut tail: VecDeque<String> = VecDeque::new();
        let mut max_seq = 0u64;
        let mut scan = StaleScan::default();
        let mut plans = HashMap::new();
        if path.exists() {
            // The log holds approval records and tool input; keep it owner-only even if an
            // earlier build created it with the default umask.
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            let file = fs::File::open(&path)?;
            for line in BufReader::new(file).lines() {
                let line = line?;
                if line.trim().is_empty() {
                    continue;
                }
                scan.lines += 1;
                let Ok(header) = serde_json::from_str::<LineHeader>(&line) else {
                    continue;
                };
                max_seq = max_seq.max(header.seq);
                if header.ts_ms < cutoff_ms {
                    scan.stale_lines += 1;
                    scan.stale_bytes += line.len() as u64 + 1;
                    continue;
                }
                if tail.len() == max_entries
                    && let Some(old) = tail.pop_front()
                    && old.contains("\"todo.update\"")
                    && let Ok(entry) = serde_json::from_str::<LoggedEvent>(&old)
                {
                    Self::note_plan(&mut plans, &entry);
                }
                tail.push_back(line);
            }
        }
        let entries: VecDeque<LoggedEvent> = tail
            .iter()
            .filter_map(|line| serde_json::from_str::<LoggedEvent>(line).ok())
            .collect();
        drop(tail);
        for entry in &entries {
            Self::note_plan(&mut plans, entry);
        }

        let by_session = build_session_index(&entries, 0);
        let mut log = Self {
            path,
            next_seq: max_seq + 1,
            max_entries,
            entries,
            base_offset: 0,
            by_session,
            plans,
            writer: None,
            unflushed_since: None,
            unflushed_seq: 0,
            flush_wake: None,
            last_gap_seq: None,
            restart_gap: None,
            marker_on_disk: false,
        };
        if scan.worth_rewriting()
            && let Err(e) = rewrite_without_stale(&log.path, cutoff_ms)
        {
            crate::relay_log!(
                "[astrolabe-relay] event log prune failed; keeping all entries. Path: {}, Error: {e}",
                log.path.display()
            );
        }
        log.enforce_memory_cap();
        log.take_clean_marker();
        Ok(log)
    }

    fn marker_path(&self) -> PathBuf {
        let mut p = self.path.clone().into_os_string();
        p.push(".clean");
        PathBuf::from(p)
    }

    /// Reads and removes the marker the last relay left at a clean stop. Without one that
    /// names the persisted head (killed, crashed, or a build older than the marker), streamed
    /// deltas that relay handed subscribers may never have reached the file, and their seqs
    /// would be handed out again for other events: a client that saw one would skip those.
    /// So seqs start [`UNCLEAN_SEQ_SKIP`] past the head and the skipped range is a gap.
    fn take_clean_marker(&mut self) {
        let marker = self.marker_path();
        let marked = fs::read_to_string(&marker)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());
        if let Err(e) = fs::remove_file(&marker)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            // It could vouch for this run's stop too: the first append retries the removal.
            self.marker_on_disk = true;
        }
        let head = self.next_seq - 1;
        if !self.path.exists() || (marked == Some(head) && !self.marker_on_disk) {
            return;
        }
        let skipped = head + UNCLEAN_SEQ_SKIP;
        crate::relay_log!(
            "[astrolabe-relay] event log was not closed cleanly; seqs {} to {skipped} are skipped. Path: {}",
            head + 1,
            self.path.display()
        );
        self.restart_gap = Some((head, skipped));
        self.next_seq = skipped + 1;
    }

    /// Writes what waits in the append buffer, syncs the file, and leaves a marker naming
    /// the last seq handed out, so the next open knows every one of them is on disk. The
    /// relay's shutdown and the log's drop call it; an append after it removes the marker.
    pub fn mark_clean(&mut self) -> std::io::Result<()> {
        self.flush_pending()?;
        match &self.writer {
            Some(w) => w.get_ref().sync_data()?,
            None if self.path.exists() => File::open(&self.path)?.sync_data()?,
            None => {}
        }
        let marker = self.marker_path();
        let mut tmp = marker.clone().into_os_string();
        tmp.push(".tmp");
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        writeln!(f, "{}", self.next_seq - 1)?;
        self.marker_on_disk = true;
        fs::rename(&tmp, &marker)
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
        // Past a clean-stop marker this seq is new: the marker goes, and the line is written
        // at once, so the file's head passes the marker's seq even if the removal failed.
        let write_through = std::mem::take(&mut self.marker_on_disk);
        if write_through
            && let Err(e) = fs::remove_file(self.marker_path())
            && e.kind() != std::io::ErrorKind::NotFound
        {
            self.marker_on_disk = true;
        }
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
        let mut line = serde_json::to_string(&entry).unwrap_or_default();
        line.push('\n');
        let wait = !write_through
            && batches(&entry.event)
            && self
                .unflushed_since
                .is_none_or(|t| t.elapsed() < DELTA_FLUSH_INTERVAL);
        if let Some(w) = self.writer.as_mut() {
            // One `write_all` per line: a buffer that fills is written out before the line,
            // so the file never ends mid-line while the rest of it waits.
            let written = w
                .write_all(line.as_bytes())
                .and_then(|()| if wait { Ok(()) } else { w.flush() });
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
        Self::note_plan(&mut self.plans, &entry);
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

    /// The plan `session_id` last reported (`todo.update`); empty when it reported none.
    pub fn last_plan(&self, session_id: &str) -> Vec<TodoItem> {
        self.plans.get(session_id).cloned().unwrap_or_default()
    }

    fn note_plan(plans: &mut HashMap<String, Vec<TodoItem>>, entry: &LoggedEvent) {
        if let RelayEvent::TodoUpdate { items, .. } = &entry.event {
            plans.insert(entry.session_id.clone(), items.clone());
        }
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
        } else if self
            .restart_gap
            .is_some_and(|(head, skipped)| last_seq > head && last_seq <= skipped)
        {
            Some("unclean_restart")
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

    /// Drops entries older than `cutoff_ms` from memory and their lines from the file (every
    /// other line on disk is kept, including those older than the in-memory window). Returns
    /// how many lines were removed from the file.
    pub fn prune_older_than(&mut self, cutoff_ms: u64) -> std::io::Result<usize> {
        let before = self.entries.len();
        self.entries.retain(|e| e.ts_ms >= cutoff_ms);
        if self.entries.len() != before {
            self.base_offset = 0;
            self.by_session = build_session_index(&self.entries, 0);
        }
        // The rewrite replaces the file, so the append handle must reopen it.
        self.writer = None;
        rewrite_without_stale(&self.path, cutoff_ms)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for EventLog {
    fn drop(&mut self) {
        if let Err(e) = self.mark_clean() {
            crate::relay_log!(
                "[astrolabe-relay] event log not closed cleanly. Path: {}, Error: {e}",
                self.path.display()
            );
        }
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

    fn raw_line(seq: u64, ts_ms: u64, sid: &str) -> String {
        serde_json::to_string(&LoggedEvent {
            seq,
            ts_ms,
            session_id: sid.into(),
            event: delta(sid, &format!("ev-{seq}")),
        })
        .unwrap()
    }

    fn file_lines(path: &Path) -> Vec<String> {
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn open_prune_keeps_every_fresh_line_on_disk_beyond_the_memory_cap() {
        let path =
            std::env::temp_dir().join(format!("astrolabe-evlog-keep-{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&path);
        let now = now_ms();
        let stale_ts = now - THIRTY_DAYS_MS - 60_000;
        // 6 stale of 17 lines (35%) is over the rewrite threshold.
        let mut lines: Vec<String> = (1..=6).map(|s| raw_line(s, stale_ts, "cc-1")).collect();
        let mut fresh: Vec<String> = (7..=16)
            .map(|s| raw_line(s, now, if s % 2 == 0 { "cc-2" } else { "cc-1" }))
            .collect();
        // A line this build cannot read stays where it was.
        fresh.insert(
            3,
            r#"{"seq":"not-a-number","note":"from another build"}"#.to_string(),
        );
        lines.extend(fresh.iter().cloned());
        fs::write(&path, lines.join("\n") + "\n").unwrap();
        // A clean stop's marker names the head, so seqs carry on with no restart gap.
        fs::write(format!("{}.clean", path.display()), "16\n").unwrap();

        let log = EventLog::open_with_max_entries(&path, 4).unwrap();
        assert_eq!(log.entries.len(), 4);
        assert_eq!(log.earliest_seq(), 13);
        assert_eq!(log.latest_seq(), 16);
        assert_eq!(log.next_seq, 17);
        // The stale lines are gone, and every fresh line is still there, byte for byte, even
        // though only the newest 4 are in memory.
        assert_eq!(file_lines(&path), fresh);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        drop(log);

        let reopened = EventLog::open_with_max_entries(&path, 50).unwrap();
        let seqs: Vec<u64> = reopened.entries.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, (7..=16).collect::<Vec<_>>());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn open_leaves_the_file_alone_below_the_stale_threshold() {
        use std::os::unix::fs::MetadataExt;
        let path = std::env::temp_dir().join(format!(
            "astrolabe-evlog-thresh-{}.jsonl",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        let now = now_ms();
        let stale_ts = now - THIRTY_DAYS_MS - 60_000;
        // 2 stale of 10 lines (20%) is under the threshold.
        let mut lines: Vec<String> = (1..=2).map(|s| raw_line(s, stale_ts, "cc-1")).collect();
        lines.extend((3..=10).map(|s| raw_line(s, now, "cc-1")));
        let raw = lines.join("\n") + "\n";
        fs::write(&path, &raw).unwrap();
        let ino = fs::metadata(&path).unwrap().ino();

        let log = EventLog::open(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().ino(), ino);
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        // Stale entries are still kept out of memory.
        assert_eq!(log.earliest_seq(), 3);
        assert_eq!(log.latest_seq(), 10);
        assert_eq!(log.replay_since("cc-1", 0).len(), 8);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn prune_older_than_rewrites_from_disk_not_from_the_memory_window() {
        let path = std::env::temp_dir().join(format!(
            "astrolabe-evlog-prune-{}.jsonl",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        let now = now_ms();
        let lines: Vec<String> = (1..=10).map(|s| raw_line(s, now + s, "cc-1")).collect();
        fs::write(&path, lines.join("\n") + "\n").unwrap();
        // A clean stop's marker names the head, so seqs carry on with no restart gap.
        fs::write(format!("{}.clean", path.display()), "10\n").unwrap();

        let mut log = EventLog::open_with_max_entries(&path, 4).unwrap();
        assert_eq!(log.entries.len(), 4);
        assert_eq!(log.prune_older_than(now + 4).unwrap(), 3);
        assert_eq!(file_lines(&path), lines[3..].to_vec());
        // Appends after the rewrite land in the new file.
        let e = log.append("cc-1", delta("cc-1", "after")).unwrap();
        assert_eq!(e.seq, 11);
        log.flush_pending().unwrap();
        assert_eq!(file_lines(&path).len(), 8);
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

    fn scratch_log(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("astrolabe-evlog-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("events.jsonl");
        (dir, path)
    }

    #[test]
    fn a_clean_close_keeps_seqs_contiguous_across_a_reopen() {
        let (dir, path) = scratch_log("clean");
        let marker = dir.join("events.jsonl.clean");
        // A stray marker with no log is ignored: a first run starts at 1, with no gap.
        fs::write(&marker, "7\n").unwrap();
        let mut log = EventLog::open(&path).unwrap();
        assert!(!marker.exists(), "open takes the marker");
        assert_eq!(log.append("cc-1", turn_end("cc-1")).unwrap().seq, 1);
        log.append("cc-1", delta("cc-1", "a")).unwrap();
        log.append("cc-1", delta("cc-1", "b")).unwrap();
        drop(log);
        assert_eq!(fs::read_to_string(&marker).unwrap(), "3\n");
        assert_eq!(disk_seqs(&path), vec![1, 2, 3]);

        let mut log = EventLog::open(&path).unwrap();
        assert!(!marker.exists());
        assert_eq!(log.append("cc-1", delta("cc-1", "c")).unwrap().seq, 4);
        let w = log.replay_window("cc-1", 3);
        assert_eq!(w.needs_reseed, None);
        assert_eq!(w.events.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![4]);
        drop(log);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unclean_stop_skips_the_seqs_it_may_have_lost_and_marks_them_a_gap() {
        let (dir, path) = scratch_log("unclean");
        let mut log = EventLog::open(&path).unwrap();
        log.append("cc-1", turn_end("cc-1")).unwrap();
        log.append("cc-1", delta("cc-1", "lost-2")).unwrap();
        log.append("cc-1", delta("cc-1", "lost-3")).unwrap();
        // Killed: the two deltas were sent to subscribers but never reached the file.
        std::mem::forget(log);
        assert_eq!(disk_seqs(&path), vec![1]);

        let mut log = EventLog::open(&path).unwrap();
        // Until the new relay writes anything, a client that saw seq 3 is ahead of the head.
        assert_eq!(log.replay_window("cc-1", 3).needs_reseed, Some("seq_ahead_of_head"));
        let first = log.append("cc-1", delta("cc-1", "new-a")).unwrap().seq;
        assert_eq!(first, 1 + UNCLEAN_SEQ_SKIP + 1, "no seq the old relay handed out is reused");
        log.append("cc-1", turn_end("cc-1")).unwrap();

        // A client that saw a lost delta has events the log does not: it reseeds, and the
        // reseed holds the new events.
        for last_seq in [2, 3, 1 + UNCLEAN_SEQ_SKIP] {
            let w = log.replay_window("cc-1", last_seq);
            assert_eq!(w.needs_reseed, Some("unclean_restart"), "last_seq {last_seq}");
            assert_eq!(w.events.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![1, first, first + 1]);
        }
        // A client at the persisted head missed nothing: it replays the new events in full.
        let w = log.replay_window("cc-1", 1);
        assert_eq!(w.needs_reseed, None);
        assert_eq!(w.events.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![first, first + 1]);
        let w = log.replay_window("cc-1", first);
        assert_eq!(w.needs_reseed, None);
        assert_eq!(w.events.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![first + 1]);

        // A clean close of this run then reopens contiguously.
        drop(log);
        let mut log = EventLog::open(&path).unwrap();
        assert_eq!(log.append("cc-1", turn_end("cc-1")).unwrap().seq, first + 2);
        assert_eq!(log.replay_window("cc-1", 2).needs_reseed, None, "the gap lasts one run; a client from then still skips nothing");
        drop(log);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_log_with_no_marker_from_an_older_relay_reads_as_unclean() {
        let (dir, path) = scratch_log("nomarker");
        let e = LoggedEvent {
            seq: 41,
            ts_ms: now_ms(),
            session_id: "cc-1".into(),
            event: turn_end("cc-1"),
        };
        fs::write(&path, format!("{}\n", serde_json::to_string(&e).unwrap())).unwrap();
        let mut log = EventLog::open(&path).unwrap();
        assert_eq!(log.append("cc-1", turn_end("cc-1")).unwrap().seq, 41 + UNCLEAN_SEQ_SKIP + 1);
        // Every line reached that relay's file, so a client at its head just catches up.
        assert_eq!(log.replay_window("cc-1", 41).needs_reseed, None);
        drop(log);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_append_after_the_marker_removes_it_and_writes_through() {
        let (dir, path) = scratch_log("after-mark");
        let marker = dir.join("events.jsonl.clean");
        let mut log = EventLog::open(&path).unwrap();
        log.append("cc-1", delta("cc-1", "a")).unwrap();
        log.mark_clean().unwrap();
        assert_eq!(fs::read_to_string(&marker).unwrap(), "1\n");
        // An event recorded after shutdown's mark: the marker no longer vouches for the file.
        log.append("cc-1", delta("cc-1", "b")).unwrap();
        assert!(!marker.exists());
        assert_eq!(disk_seqs(&path), vec![1, 2], "the first line past the mark is not batched");
        log.append("cc-1", delta("cc-1", "c")).unwrap();
        assert_eq!(disk_seqs(&path), vec![1, 2], "later deltas batch again");
        std::mem::forget(log);

        let mut log = EventLog::open(&path).unwrap();
        assert_eq!(log.append("cc-1", turn_end("cc-1")).unwrap().seq, 2 + UNCLEAN_SEQ_SKIP + 1);
        assert_eq!(log.replay_window("cc-1", 3).needs_reseed, Some("unclean_restart"));
        drop(log);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plan_outlives_its_event_in_memory() {
        let dir = std::env::temp_dir().join(format!("astrolabe-last-plan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("events.jsonl");
        let plan = |content: &str| {
            vec![TodoItem { id: Some("1".into()), content: content.into(), status: "pending".into(), active_form: None }]
        };
        let report = |log: &mut EventLog, items: Vec<TodoItem>| {
            log.append("cc-1", RelayEvent::TodoUpdate { session_id: "cc-1".into(), items }).unwrap();
        };
        let mut log = EventLog::open_with_max_entries(&path, 2).unwrap();
        report(&mut log, plan("first"));
        report(&mut log, plan("last"));
        for _ in 0..5 {
            let other = RelayEvent::TurnEnd { session_id: "cc-2".into(), duration_ms: None, cost_usd: None, is_error: false };
            log.append("cc-2", other).unwrap();
        }
        assert!(log.replay_since("cc-1", 0).is_empty(), "evicted");
        assert_eq!(log.last_plan("cc-1"), plan("last"));
        drop(log);

        let log = EventLog::open_with_max_entries(&path, 2).unwrap();
        assert_eq!(log.last_plan("cc-1"), plan("last"));
        assert!(log.last_plan("cc-2").is_empty());
        drop(log);
        let _ = fs::remove_dir_all(&dir);
    }
}
