//! FORK(spend): the spend ledger behind the Cost pane's history (#443):
//! one row per agent turn, read from the transcripts agents write anyway, so a
//! session counts whether or not its status line reports anything.
//!
//! - `spendScan(paths)` reads what transcripts gained since the last call and
//!   appends a row for each turn that ended. The background `astrolabe-cost` copy
//!   calls it on a timer; one call reads at most [`SCAN_BYTES`].
//! - `spendHistory({ range, by })` sums the ledger for the pane.
//!
//! Both answer the `astrolabe-cost` mod only, and read files only: nothing here
//! runs a program, opens a socket, or keeps any prompt or reply text.
//!
//! **Sources.** Claude Code (`<config>/projects/<folder>/<session>.jsonl` and the
//! `subagents/` folder beside it) and Pi (`~/.pi/agent/sessions/`). The Claude and
//! Pi sessions the relay runs write the same transcripts, so reading the relay's
//! own log too would count them twice.
//!
//! **Files**, in `<app home>/astrolabe/spend/`: `turns.jsonl`, append-only, the
//! ledger itself; `cursors.jsonl`, how far each transcript was read (a later
//! line for a file replaces an earlier one, and the file is rewritten when most of
//! it is stale); `reading.json`, how far a backlog is read and
//! how many transcripts are missing from the sums; `lock`, held by the one app process
//! that writes. Each row lists hashes of the messages it
//! counted. A message is never counted twice, so a crash between the two writes, a
//! lost `cursors.jsonl`, or a resumed session that copied its history into a new
//! file only costs a re-read. Rows outlive the transcripts, which agents delete.
//!
//! **Cost.** `from` is `agent` when the transcript holds the agent's own figure (Pi),
//! else the version of the [`PRICES`] table the estimate used. A model the table
//! doesn't know leaves the cost empty, never zero.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use herdr_shell::{HostError, HostValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::session_timeline::{MadeKind, SourceRoots, clean, github_url, is_shell_tool, json_ms, open_regular, shell_command, text_of};

/// The one mod that reads and moves the ledger.
const MOD: &str = "astrolabe-cost";
/// Most transcript bytes one scan reads; a longer backlog takes several.
const SCAN_BYTES: u64 = 64 * 1024 * 1024;
/// A longer line (a huge tool result) is skipped unread.
const LINE_BYTES: u64 = 32 * 1024 * 1024;
/// How many first bytes tell a replaced file from a grown one.
const HEAD_BYTES: u64 = 256;
/// A turn whose last message ended it is recorded once its file is this quiet:
/// a harness writes one message as several lines.
const SETTLED_MS: i64 = 10_000;
/// A turn cut off mid-way (the agent was killed) is recorded after this long.
const ABANDONED_MS: i64 = 30 * 60_000;
/// A line read this soon after it was written is on the branch its folder has now.
const FRESH_MS: i64 = 2 * 60_000;
/// Most calls that open a pull request waiting for their result at once.
const MAX_OPENING: usize = 32;
/// Most groups one history answer lists.
const MAX_GROUPS: usize = 200;
/// Most transcripts looked at in one scan: the newest.
const MAX_FILES: usize = 50_000;

/// Stale bytes `cursors.jsonl` may hold, besides as many again as it needs.
const COMPACT_SLACK: u64 = 1024 * 1024;

/// Steady-state `spendScan` re-stats transcripts modified within this window even when their
/// parent project folder's mtime did not move (POSIX file appends update file mtime, not dir mtime).
const RECENT_FILE_MS: i64 = 24 * 3_600_000;

struct ByteCount(u64);

impl Write for ByteCount {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DirState {
    Missing,
    Dir(Option<std::time::SystemTime>),
}

impl DirState {
    fn of(path: &Path) -> Self {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => Self::Dir(meta.modified().ok()),
            _ => Self::Missing,
        }
    }

    fn same(self, other: Self) -> bool {
        matches!((self, other), (Self::Missing, Self::Missing))
            || matches!((self, other), (Self::Dir(Some(a)), Self::Dir(Some(b))) if a == b)
    }
}

#[derive(Clone, Debug)]
struct CachedFile {
    mtime: i64,
    len: u64,
    harness: Harness,
    sub: bool,
}

#[derive(Default)]
struct FolderEntry {
    state: Option<DirState>,
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

#[derive(Default)]
struct DirCache {
    warmed: bool,
    roots: HashMap<PathBuf, (DirState, Vec<PathBuf>)>,
    folders: HashMap<PathBuf, FolderEntry>,
    files: HashMap<PathBuf, CachedFile>,
    #[cfg(test)]
    last_file_stats: usize,
}

/// US dollars per million tokens: input, 5-minute cache write, 1-hour cache write,
/// cache read, output. From https://platform.claude.com/docs/en/about-claude/pricing
/// on [`PRICES_VERSION`]. Change both together: a recorded row keeps the version it
/// was priced with, and is not priced again.
const PRICES: &[(&str, [f64; 5])] = &[
    ("claude-fable-5-2", [8.0, 10.0, 16.0, 0.20, 40.0]),
    ("claude-mythos-5-2", [8.0, 10.0, 16.0, 0.20, 40.0]),
    ("claude-fable-5-1", [10.0, 12.5, 20.0, 0.25, 50.0]),
    ("claude-mythos-5-1", [10.0, 12.5, 20.0, 0.25, 50.0]),
    ("claude-fable-5", [10.0, 12.5, 20.0, 1.0, 50.0]),
    ("claude-mythos-5", [10.0, 12.5, 20.0, 1.0, 50.0]),
    ("claude-opus-5-6", [4.0, 5.0, 8.0, 0.20, 20.0]),
    ("claude-opus-5-5", [4.0, 5.0, 8.0, 0.20, 20.0]),
    ("claude-opus-5", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-opus-4-8", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-opus-4-7", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-opus-4-6", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-opus-4-5", [5.0, 6.25, 10.0, 0.50, 25.0]),
    ("claude-opus-4-1", [15.0, 18.75, 30.0, 1.50, 75.0]),
    ("claude-sonnet-5-6", [2.0, 2.5, 4.0, 0.10, 10.0]),
    ("claude-sonnet-5-5", [2.0, 2.5, 4.0, 0.10, 10.0]),
    ("claude-sonnet-5", [2.0, 2.5, 4.0, 0.20, 10.0]),
    ("claude-sonnet-4-6", [3.0, 3.75, 6.0, 0.30, 15.0]),
    ("claude-sonnet-4-5", [3.0, 3.75, 6.0, 0.30, 15.0]),
    ("claude-haiku-5-5", [0.10, 0.125, 0.20, 0.01, 0.50]),
    ("claude-haiku-4-5", [1.0, 1.25, 2.0, 0.10, 5.0]),
];
pub const PRICES_VERSION: &str = "2026-12-24";
/// Claude Haiku 5.5 costs five times as much for a prompt over this many tokens.
const HAIKU_LONG: (&str, u64, f64) = ("claude-haiku-5-5", 100_000, 5.0);
/// Models with a fast mode, which doubles every token price.
const FAST: &[&str] = &["claude-fable-5-2", "claude-mythos-5-2", "claude-opus-5-6", "claude-opus-5-5", "claude-opus-5"];
/// US-only inference costs this much more.
const US_ONLY: f64 = 1.1;
/// One web search.
const WEB_SEARCH: f64 = 0.01;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Tokens {
    /// New input: neither read from nor written to the prompt cache.
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
}

impl Tokens {
    fn add(&mut self, o: &Tokens) {
        self.input = self.input.saturating_add(o.input);
        self.output = self.output.saturating_add(o.output);
        self.cache_read = self.cache_read.saturating_add(o.cache_read);
        self.cache_write = self.cache_write.saturating_add(o.cache_write);
    }
}

/// One model answer inside a turn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Message {
    model: String,
    tokens: Tokens,
    /// The part of `cache_write` kept for an hour, which costs more.
    hour: u64,
    searches: u64,
    fast: bool,
    us: bool,
    /// The agent's own figure.
    cost: Option<f64>,
}

impl Message {
    /// The message's cost at list price, or `None` for a price this table lacks.
    fn estimate(&self) -> Option<f64> {
        let name = price_name(&self.model);
        let (_, [input, write, write_hour, read, output]) = PRICES.iter().find(|(m, _)| *m == name)?;
        if self.fast && !FAST.contains(&name) {
            return None;
        }
        let t = &self.tokens;
        let hour = self.hour.min(t.cache_write);
        let sum = t.input as f64 * input + (t.cache_write - hour) as f64 * write + hour as f64 * write_hour + t.cache_read as f64 * read + t.output as f64 * output;
        let long = name == HAIKU_LONG.0 && t.input.saturating_add(t.cache_read).saturating_add(t.cache_write) > HAIKU_LONG.1;
        let times = if long { HAIKU_LONG.2 } else { 1.0 } * if self.fast { 2.0 } else { 1.0 } * if self.us { US_ONLY } else { 1.0 };
        Some(sum / 1e6 * times + self.searches as f64 * WEB_SEARCH)
    }

    /// A later line of the same message: usage only grows as it streams.
    fn grow(&mut self, o: Message) {
        let (a, b) = (&mut self.tokens, &o.tokens);
        a.input = a.input.max(b.input);
        a.output = a.output.max(b.output);
        a.cache_read = a.cache_read.max(b.cache_read);
        a.cache_write = a.cache_write.max(b.cache_write);
        self.hour = self.hour.max(o.hour);
        self.searches = self.searches.max(o.searches);
        self.cost = o.cost.or(self.cost);
    }
}

/// `claude-opus-5-6[1m]` and `claude-haiku-4-5-20251001` as the table names them.
fn price_name(model: &str) -> &str {
    let name = model.split('[').next().unwrap_or(model);
    match name.rsplit_once('-') {
        Some((rest, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => rest,
        _ => name,
    }
}

/// One ended turn: a line of `turns.jsonl`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Row {
    /// When its last message was written, ms since the Unix epoch.
    at: i64,
    session: String,
    harness: String,
    /// The repository's main checkout, else the folder; `project` is its name.
    root: String,
    project: String,
    branch: Option<String>,
    /// The pull requests this turn opened, each on the branch it was opened from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    opened: Vec<Opened>,
    model: String,
    #[serde(flatten)]
    tokens: Tokens,
    /// US dollars, or `None` when nobody could say.
    cost: Option<f64>,
    /// `agent`, or the price table's version; empty without a cost.
    from: String,
    /// A subagent's: its spend counts, but it is not a turn of the session's own.
    #[serde(default)]
    sub: bool,
    /// The rest of a turn whose start was recorded when it went quiet: not a turn more.
    #[serde(default)]
    rest: bool,
    /// Without a cost: what an estimate needs, for when the table learns the model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unpriced: Vec<Message>,
    /// Hashes of the messages counted here. Kept on disk, not in memory.
    #[serde(default)]
    ids: Vec<String>,
}

impl Row {
    /// Prices a row recorded before the table knew its model.
    fn price_late(&mut self) {
        if self.cost.is_none()
            && !self.unpriced.is_empty()
            && let Some(cost) = self.unpriced.iter().map(|m| m.cost.or_else(|| m.estimate())).sum::<Option<f64>>()
        {
            (self.cost, self.from) = (Some(cost), PRICES_VERSION.to_owned());
            self.unpriced.clear();
        }
    }
}

/// The turn being read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Open {
    at: i64,
    cwd: String,
    branch: Option<String>,
    messages: BTreeMap<String, Message>,
    /// The last message ended the turn (it asked for no tool).
    ended: bool,
}

/// A pull request and the branch it was opened from. Only the call that opened it says so:
/// Claude Code's own `pr-link` lines name the branch the session happened to be on, for pull
/// requests it only looked at too.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Opened {
    root: String,
    branch: String,
    url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Opening {
    root: String,
    branch: String,
    /// The call named a repository, or went where this can't follow: the folder taken for it
    /// must have the repository's name.
    named: bool,
}

/// One line of `cursors.jsonl`; no cursor when the transcript is gone.
#[derive(Serialize, Deserialize)]
struct Place<'a> {
    path: std::borrow::Cow<'a, str>,
    cursor: Option<std::borrow::Cow<'a, Cursor>>,
}

/// How far one transcript was read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Cursor {
    offset: u64,
    /// Its length when last read to the end.
    size: u64,
    /// Hash of its first bytes, and how many.
    head: String,
    head_len: u64,
    /// Inside a line too long to read.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    skipping: bool,
    session: String,
    cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    /// Calls that open a pull request, waiting for the result that names it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    opening: BTreeMap<String, Opening>,
    /// Pull requests opened since the last row.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    opened: Vec<Opened>,
    #[serde(skip_serializing_if = "Option::is_none")]
    open: Option<Open>,
    /// The last row was recorded because the file went quiet; no prompt came since.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    quieted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Harness {
    Claude,
    Pi,
}

impl Harness {
    fn slug(self) -> &'static str {
        match self {
            Harness::Claude => "claude",
            Harness::Pi => "pi",
        }
    }
}

struct Source {
    path: PathBuf,
    harness: Harness,
    sub: bool,
}

impl Source {
    /// The source a cursor's path was read as.
    fn known(path: PathBuf) -> Self {
        let harness = if path.components().any(|c| c.as_os_str() == ".pi") { Harness::Pi } else { Harness::Claude };
        let sub = is_sub(&path);
        Self { path, harness, sub }
    }
}

/// `reading.json`: what the last scan says of the sums, for the next start and for a
/// process that only reads.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Reading {
    /// How far the transcripts are read, in percent; `None` when to the end.
    percent: Option<u8>,
    /// Transcripts past [`MAX_FILES`] that were never read to their end.
    skipped: usize,
    /// Transcripts that could not be read: their spend is missing.
    unreadable: usize,
}

impl Reading {
    /// Nothing said yet is nothing read.
    const NONE: Self = Self { percent: Some(0), skipped: 0, unreadable: 0 };

    /// The file held the percent alone at first; the next scan writes it whole.
    fn parse(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok().or_else(|| Some(Self { percent: serde_json::from_slice(bytes).ok()?, ..Self::NONE }))
    }
}

struct Ledger {
    dir: PathBuf,
    /// Held while this process writes; `None` when another one does.
    lock: Option<File>,
    rows: Vec<Row>,
    seen: HashSet<String>,
    cursors: BTreeMap<String, Cursor>,
    /// Rows not on disk yet.
    unsaved: Vec<Row>,
    /// Transcripts whose cursors moved since they were last saved.
    changed: BTreeSet<String>,
    /// Length of `cursors.jsonl`, and what it was when last rewritten whole.
    places_len: u64,
    compact_len: u64,
    reading: Reading,
    saved_reading: Option<Reading>,
    max_files: usize,
    /// Transcripts this process's last scan could not read, so each is logged once.
    unreadable: BTreeSet<String>,
    /// Length of the ledger file these rows were read from.
    read_len: u64,
    /// When the running scan started.
    now: i64,
    roots: HashMap<String, String>,
    home: Option<PathBuf>,
    dir_cache: DirCache,
}

/// What one scan did.
#[derive(Debug, Default, PartialEq)]
struct Scan {
    added: usize,
    /// More is waiting to be read: scan again soon.
    behind: bool,
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// The branches many tasks share, so one task's pull request says nothing about the rest.
fn shared_branch(branch: &str) -> bool {
    matches!(branch, "main" | "master" | "trunk" | "develop")
}

impl Ledger {
    fn open(dir: PathBuf) -> std::io::Result<Self> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        let mut ledger = Self { dir, lock: None, rows: Vec::new(), seen: HashSet::new(), cursors: BTreeMap::new(), unsaved: Vec::new(), changed: BTreeSet::new(), places_len: 0, compact_len: 0, reading: Reading::NONE, saved_reading: None, max_files: MAX_FILES, unreadable: BTreeSet::new(), read_len: 0, now: 0, roots: HashMap::new(), home: SourceRoots::system().home, dir_cache: DirCache::default() };
        ledger.take_lock()?;
        ledger.load()?;
        Ok(ledger)
    }

    fn turns(&self) -> PathBuf {
        self.dir.join("turns.jsonl")
    }

    fn places(&self) -> PathBuf {
        self.dir.join("cursors.jsonl")
    }

    fn take_lock(&mut self) -> std::io::Result<()> {
        let file = private().write(true).create(true).truncate(false).open(self.dir.join("lock"))?;
        self.lock = match file.try_lock() {
            Ok(()) => Some(file),
            Err(fs::TryLockError::WouldBlock) => None,
            Err(fs::TryLockError::Error(e)) => return Err(e),
        };
        Ok(())
    }

    /// Reads both files anew. A row that doesn't read is logged and left out. When it was the
    /// last one, cut off by a crash, its transcript's cursor had not moved: it is made again.
    fn load(&mut self) -> std::io::Result<()> {
        self.rows.clear();
        self.seen.clear();
        self.read_len = 0;
        match File::open(self.turns()) {
            Ok(file) => {
                self.read_len = file.metadata()?.len();
                let mut bad = 0;
                for line in BufReader::new(file).split(b'\n') {
                    let line = line?;
                    if line.is_empty() {
                        continue;
                    }
                    let Ok(mut row) = serde_json::from_slice::<Row>(&line) else {
                        bad += 1;
                        continue;
                    };
                    // Written twice: an append that failed part way was tried again.
                    if row.ids.iter().any(|id| self.seen.contains(id)) {
                        continue;
                    }
                    self.seen.extend(std::mem::take(&mut row.ids));
                    row.price_late();
                    self.rows.push(row);
                }
                if bad > 0 {
                    tracing::warn!("spend ledger: {bad} lines of turns.jsonl don't read; their spend may be missing");
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        self.load_cursors()?;
        self.load_reading();
        // Whoever writes starts over when the cursors are gone.
        if self.lock.is_some() && self.cursors.is_empty() {
            self.reading.percent = Some(0);
        }
        Ok(())
    }

    /// Without the lock, another process writes: takes in what it added.
    fn catch_up(&mut self) -> std::io::Result<()> {
        if self.lock.is_some() {
            return Ok(());
        }
        if fs::metadata(self.turns()).map_or(0, |m| m.len()) != self.read_len {
            return self.load();
        }
        self.load_reading();
        Ok(())
    }

    /// What the writer last said.
    fn load_reading(&mut self) {
        self.saved_reading = fs::read(self.dir.join("reading.json")).ok().and_then(|b| Reading::parse(&b));
        self.reading = self.saved_reading.unwrap_or(Reading::NONE);
    }

    /// A line that doesn't read costs a re-read of that transcript, so it is logged.
    fn load_cursors(&mut self) -> std::io::Result<()> {
        self.cursors.clear();
        self.changed.clear();
        self.dir_cache = DirCache::default();
        (self.places_len, self.compact_len) = (0, 0);
        let file = match File::open(self.places()) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        self.places_len = file.metadata()?.len();
        let (mut lines, mut bad) = (0, 0);
        for line in BufReader::new(file).split(b'\n') {
            let line = line?;
            if line.is_empty() {
                continue;
            }
            lines += 1;
            match serde_json::from_slice::<Place>(&line) {
                Ok(Place { path, cursor: Some(cursor) }) => {
                    self.cursors.insert(path.into_owned(), cursor.into_owned());
                }
                Ok(Place { path, cursor: None }) => {
                    self.cursors.remove(&*path);
                }
                Err(_) => bad += 1,
            }
        }
        if bad > 0 {
            tracing::warn!("spend ledger: {bad} of {lines} lines of cursors.jsonl don't read; those transcripts are read again");
        }
        // Compute the true serialized byte size of live cursors: open turns carry multi-KB
        // rows, so a line-count heuristic ratchets `compact_len` up across restarts.
        let mut compact = ByteCount(0);
        for (path, cursor) in &self.cursors {
            serde_json::to_writer(&mut compact, &Place { path: path.as_str().into(), cursor: Some(std::borrow::Cow::Borrowed(cursor)) })?;
            compact.0 += 1;
        }
        self.compact_len = compact.0;
        Ok(())
    }

    /// Reads what transcripts under `roots` (plus `labels` and known cursors) gained,
    /// skipping unchanged directory walks and >24h closed file stats after warm-up.
    fn scan_roots(&mut self, roots: &SourceRoots, labels: &[String], now: i64, budget: u64) -> std::io::Result<Scan> {
        if self.lock.is_none() {
            self.take_lock()?;
            if self.lock.is_none() {
                self.load_reading();
                return Ok(Scan::default()); // Another app process keeps this ledger.
            }
            self.load()?;
        }
        let full = !self.dir_cache.warmed;
        let dirty = collect_dirty_sources(&mut self.dir_cache, roots, labels, &self.cursors, &self.unreadable, now, full);
        if full {
            self.dir_cache.files.clear();
        }
        #[cfg(test)]
        {
            self.dir_cache.last_file_stats = dirty.len();
        }
        let mut deleted = Vec::new();
        let mut unreadable = if full { BTreeSet::new() } else { self.unreadable.clone() };
        for (path, source) in dirty {
            let key = path.to_string_lossy().into_owned();
            if !full {
                unreadable.remove(&key);
            }
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_file() => {
                    self.dir_cache.files.insert(path, CachedFile { mtime: mtime(&meta), len: meta.len(), harness: source.harness, sub: source.sub });
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    self.dir_cache.files.remove(&path);
                    deleted.push(key);
                }
                Err(_) => {
                    self.dir_cache.files.remove(&path);
                    unreadable.insert(key);
                }
                Ok(_) => {
                    self.dir_cache.files.remove(&path);
                }
            }
        }
        let found: Vec<(i64, u64, Source)> = self
            .dir_cache
            .files
            .iter()
            .map(|(path, cf)| (cf.mtime, cf.len, Source { path: path.clone(), harness: cf.harness, sub: cf.sub }))
            .collect();
        let res = self.scan_found(found, deleted, unreadable, now, budget)?;
        if !res.behind {
            self.dir_cache.warmed = true;
        }
        Ok(res)
    }

    /// Reads what `sources` gained, at most `budget` bytes, and saves it.
    #[cfg(test)]
    fn scan(&mut self, mut sources: Vec<Source>, now: i64, budget: u64) -> std::io::Result<Scan> {
        if self.lock.is_none() {
            self.take_lock()?;
            if self.lock.is_none() {
                self.load_reading();
                return Ok(Scan::default()); // Another app process keeps this ledger.
            }
            self.load()?;
        }
        // A transcript known only from a label is still read once its terminal closed.
        let listed: HashSet<PathBuf> = sources.iter().map(|s| s.path.clone()).collect();
        sources.extend(self.cursors.keys().map(PathBuf::from).filter(|p| !listed.contains(p)).map(Source::known));
        let (mut found, mut deleted, mut unreadable) = (Vec::new(), Vec::new(), BTreeSet::new());
        for source in sources.drain(..) {
            match fs::symlink_metadata(&source.path) {
                Ok(meta) if meta.is_file() => found.push((mtime(&meta), meta.len(), source)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => deleted.push(source.path.to_string_lossy().into_owned()),
                Err(_) => {
                    unreadable.insert(source.path.to_string_lossy().into_owned());
                }
                Ok(_) => {}
            }
        }
        self.scan_found(found, deleted, unreadable, now, budget)
    }

    fn scan_found(&mut self, mut found: Vec<(i64, u64, Source)>, deleted: Vec<String>, mut unreadable: BTreeSet<String>, now: i64, mut budget: u64) -> std::io::Result<Scan> {
        self.now = now;
        let rows = self.rows.len();
        // Oldest first: a resumed copy of a session never claims the original's turns.
        found.sort_by(|a, b| (a.0, &a.2.path).cmp(&(b.0, &b.2.path)));
        let unread = |cursors: &BTreeMap<String, Cursor>, len: u64, source: &Source| {
            cursors.get(&*source.path.to_string_lossy()).map_or(len, |c| if c.size == len { 0 } else { len.saturating_sub(c.offset) })
        };
        let over = found.len().saturating_sub(self.max_files);
        let skipped = found.drain(..over).filter(|(_, len, source)| unread(&self.cursors, *len, source) > 0).count();
        let mut behind = false;
        for (changed, len, source) in &found {
            let key = source.path.to_string_lossy().into_owned();
            let known = self.cursors.get(&key);
            if known.is_some_and(|c| c.size == *len && c.offset <= *len && c.open.is_none()) {
                continue;
            }
            if budget == 0 {
                behind = true;
                break;
            }
            let mut cursor = known.cloned().unwrap_or_default();
            // One unreadable transcript must not stop the rest.
            let Ok(done) = self.read(source, &mut cursor, *changed, &mut budget) else {
                unreadable.insert(key);
                continue;
            };
            behind |= !done;
            let quiet = now - changed;
            if done && cursor.open.as_ref().is_some_and(|o| quiet >= if o.ended { SETTLED_MS } else { ABANDONED_MS }) {
                self.close(source, &mut cursor);
                cursor.quieted = true;
            }
            if self.cursors.get(&key) != Some(&cursor) {
                self.changed.insert(key.clone());
                self.cursors.insert(key, cursor);
            }
        }
        let new = unreadable.difference(&self.unreadable).count();
        if new > 0 {
            tracing::warn!("spend ledger: {new} transcripts can't be read; their spend is missing");
        }
        self.unreadable = unreadable;
        let percent = behind.then(|| {
            let total: u64 = found.iter().map(|f| f.1).sum();
            let left: u64 = found.iter().map(|(_, len, source)| unread(&self.cursors, *len, source)).sum();
            ((total - left.min(total)) as f64 / total.max(1) as f64 * 100.0).min(99.0) as u8
        });
        self.reading = Reading { percent, skipped, unreadable: self.unreadable.len() };
        self.forget(deleted);
        self.save()?;
        Ok(Scan { added: self.rows.len() - rows, behind })
    }

    /// Drops the cursors of deleted transcripts, recording a turn left open in one.
    fn forget(&mut self, deleted: Vec<String>) {
        for key in deleted {
            let Some(mut cursor) = self.cursors.remove(&key) else { continue };
            self.close(&Source::known(PathBuf::from(&key)), &mut cursor);
            self.changed.insert(key);
        }
    }

    /// Appends the new rows, then notes how far the transcripts were read. In that
    /// order: a crash between the two re-reads messages the ledger already lists.
    fn save(&mut self) -> std::io::Result<()> {
        if !self.unsaved.is_empty() {
            let mut text = Vec::new();
            for row in &self.unsaved {
                serde_json::to_writer(&mut text, row)?;
                text.push(b'\n');
            }
            let file = append(&self.turns(), text)?;
            file.sync_data()?;
            self.unsaved.clear();
            self.read_len = file.metadata()?.len();
        }
        if self.saved_reading != Some(self.reading) {
            let tmp = self.dir.join("reading.json.tmp");
            private().write(true).create(true).truncate(true).open(&tmp)?.write_all(&serde_json::to_vec(&self.reading)?)?;
            fs::rename(tmp, self.dir.join("reading.json"))?;
            self.saved_reading = Some(self.reading);
        }
        let needs_compact = self.places_len > self.compact_len.saturating_mul(2).saturating_add(COMPACT_SLACK);
        if self.changed.is_empty() && !needs_compact {
            return Ok(());
        }
        // There can be tens of thousands of transcripts and one that grew: write that one.
        let line = |text: &mut Vec<u8>, path: &str| {
            serde_json::to_writer(&mut *text, &Place { path: path.into(), cursor: self.cursors.get(path).map(std::borrow::Cow::Borrowed) })?;
            text.push(b'\n');
            std::io::Result::Ok(())
        };
        let mut text = Vec::new();
        if needs_compact {
            for path in self.cursors.keys() {
                line(&mut text, path)?;
            }
            let tmp = self.dir.join("cursors.jsonl.tmp");
            let mut file = private().write(true).create(true).truncate(true).open(&tmp)?;
            file.write_all(&text)?;
            file.sync_data()?;
            fs::rename(tmp, self.places())?;
            self.places_len = text.len() as u64;
            self.compact_len = self.places_len;
        } else {
            for path in &self.changed {
                line(&mut text, path)?;
            }
            let new = self.places_len == 0;
            self.places_len = append(&self.places(), text)?.metadata()?.len();
            if new {
                self.compact_len = self.places_len; // Nothing in it is stale.
            }
        }
        self.changed.clear();
        Ok(())
    }

    /// Reads whole lines from the cursor on. `Ok(true)`: nothing whole is left.
    fn read(&mut self, source: &Source, cursor: &mut Cursor, changed: i64, budget: &mut u64) -> std::io::Result<bool> {
        let mut file = open_regular(&source.path)?;
        let len = file.metadata()?.len();
        let mut head = Vec::new();
        (&mut file).take(HEAD_BYTES).read_to_end(&mut head)?;
        let same = head.get(..cursor.head_len as usize).is_some_and(|h| hash(h) == cursor.head);
        if cursor.head_len > 0 && (len < cursor.offset || !same) {
            // Another file at the same path.
            self.close(source, cursor);
            *cursor = Cursor::default();
        }
        if head.len() as u64 > cursor.head_len {
            (cursor.head, cursor.head_len) = (hash(&head), head.len() as u64);
        }
        file.seek(SeekFrom::Start(cursor.offset))?;
        let mut reader = BufReader::with_capacity(256 * 1024, file);
        let mut line = Vec::new();
        while *budget > 0 {
            line.clear();
            let n = (&mut reader).take(LINE_BYTES).read_until(b'\n', &mut line)? as u64;
            let whole = line.last() == Some(&b'\n');
            if !whole && n < LINE_BYTES {
                cursor.size = len; // The end, or a line still being written.
                return Ok(true);
            }
            cursor.offset += n;
            *budget = budget.saturating_sub(n);
            if !whole {
                cursor.skipping = true;
            } else if !std::mem::take(&mut cursor.skipping) {
                match source.harness {
                    Harness::Claude => self.claude(source, cursor, &line, changed),
                    Harness::Pi => self.pi(source, cursor, &line, changed),
                }
            }
        }
        Ok(cursor.offset >= len)
    }

    fn claude(&mut self, source: &Source, cursor: &mut Cursor, line: &[u8], changed: i64) {
        // Most of a transcript is tool output: look at the row's own fields first.
        #[derive(Deserialize)]
        struct Peek<'a> {
            #[serde(rename = "type", borrow)]
            kind: Option<std::borrow::Cow<'a, str>>,
        }
        let Ok(Peek { kind: Some(kind) }) = serde_json::from_slice(line) else { return };
        if !matches!(&*kind, "assistant" | "user") {
            return;
        }
        let Ok(row) = serde_json::from_slice::<Value>(line) else { return };
        let text = |k: &str| row[k].as_str().filter(|s| !s.trim().is_empty());
        if let Some(s) = text("sessionId") {
            cursor.session = clean(s, 72);
        }
        if let Some(cwd) = text("cwd") {
            cursor.cwd = clean(cwd, 1024);
            cursor.branch = if source.sub {
                // In a worktree of its own, a subagent's `gitBranch` can be a sibling's.
                self.branch_now(&cursor.cwd, json_ms(&row["timestamp"]).unwrap_or(changed))
            } else {
                text("gitBranch").filter(|b| *b != "HEAD").map(|b| clean(b, 240))
            };
        }
        match &*kind {
            // A person's (or another agent's) message starts a turn, so the one before has
            // ended. Tool results, injected notes and a compaction's summary are inside one.
            "user" => {
                let mut result = false;
                for part in row["message"]["content"].as_array().into_iter().flatten().filter(|p| p["type"] == "tool_result") {
                    result = true;
                    opened(cursor, part["tool_use_id"].as_str().unwrap_or_default(), &part["content"], part["is_error"] == true);
                }
                let inside = result || row["isMeta"] == true || row["isCompactSummary"] == true || (row["isSidechain"] == true && !source.sub);
                if !inside {
                    self.close(source, cursor);
                    cursor.quieted = false;
                }
            }
            _ => {
                let (message, usage) = (&row["message"], &row["message"]["usage"]);
                let Some(id) = message["id"].as_str().or_else(|| text("uuid")) else { return };
                let n = |v: &Value| v.as_u64().unwrap_or(0);
                let counted = Message {
                    model: clean(message["model"].as_str().unwrap_or_default(), 100),
                    tokens: Tokens { input: n(&usage["input_tokens"]), output: n(&usage["output_tokens"]), cache_read: n(&usage["cache_read_input_tokens"]), cache_write: n(&usage["cache_creation_input_tokens"]) },
                    hour: n(&usage["cache_creation"]["ephemeral_1h_input_tokens"]),
                    searches: n(&usage["server_tool_use"]["web_search_requests"]),
                    fast: usage["speed"] == "fast",
                    us: usage["inference_geo"] == "us",
                    cost: dollars(&row["costUSD"]),
                };
                let ended = message["stop_reason"].as_str().is_some_and(|s| !matches!(s, "tool_use" | "pause_turn"));
                let at = json_ms(&row["timestamp"]).unwrap_or(changed);
                if !self.count(cursor, id, counted, at, ended) {
                    return;
                }
                for part in message["content"].as_array().into_iter().flatten().filter(|p| p["type"] == "tool_use") {
                    self.opening(cursor, &part["id"], &part["name"], &part["input"], at);
                }
            }
        }
    }

    fn pi(&mut self, source: &Source, cursor: &mut Cursor, line: &[u8], changed: i64) {
        let Ok(row) = serde_json::from_slice::<Value>(line) else { return };
        let message = &row["message"];
        match (row["type"].as_str(), message["role"].as_str()) {
            (Some("session"), _) => {
                cursor.session = clean(row["id"].as_str().unwrap_or_default(), 72);
                cursor.cwd = clean(row["cwd"].as_str().unwrap_or_default(), 1024);
            }
            (Some("message"), Some("user")) => {
                self.close(source, cursor);
                cursor.quieted = false;
            }
            (Some("message"), Some("toolResult")) => opened(cursor, message["toolCallId"].as_str().unwrap_or_default(), &message["content"], message["isError"] == true),
            (Some("message"), Some("assistant")) => {
                let Some(id) = row["id"].as_str() else { return };
                // An entry id is short and unique only in its session; a fork keeps both parts.
                let id = format!("pi:{id}:{}", row["timestamp"]);
                let usage = &message["usage"];
                let n = |k: &str| usage[k].as_u64().unwrap_or(0);
                let counted = Message {
                    model: clean(message["model"].as_str().unwrap_or_default(), 100),
                    tokens: Tokens { input: n("input"), output: n("output"), cache_read: n("cacheRead"), cache_write: n("cacheWrite") },
                    cost: dollars(&usage["cost"]["total"]),
                    ..Message::default()
                };
                let ended = message["stopReason"].as_str().is_some_and(|s| s != "toolUse");
                let at = json_ms(&row["timestamp"]).unwrap_or(changed);
                cursor.branch = self.branch_now(&cursor.cwd, at); // Pi names none.
                if !self.count(cursor, &id, counted, at, ended) {
                    return;
                }
                for part in message["content"].as_array().into_iter().flatten().filter(|p| p["type"] == "toolCall") {
                    self.opening(cursor, &part["id"], &part["name"], &part["arguments"], at);
                }
            }
            _ => {}
        }
    }

    /// The branch of `dir` for a line written at `at`: the one checked out now when the line is
    /// fresh. The folder may have moved on since an older one, so that stays unknown.
    fn branch_now(&self, dir: &str, at: i64) -> Option<String> {
        if (self.now - at).abs() <= FRESH_MS { head_branch(dir) } else { None }
    }

    /// Notes a tool call that opens a pull request, when it says from which branch.
    fn opening(&mut self, cursor: &mut Cursor, id: &Value, name: &Value, input: &Value, at: i64) {
        let (Some(id), Some(name)) = (id.as_str(), name.as_str()) else { return };
        let create = if is_shell_tool(name) {
            shell_command(input).and_then(pr_create)
        } else if name.ends_with("create_pull_request") {
            input["head"].as_str().map(|h| Create { head: Some(h.to_owned()), named: true, ..Create::default() })
        } else {
            None
        };
        let Some(create) = create else { return };
        let dir = match create.dir {
            Some(dir) => match (dir.strip_prefix("~/"), &self.home) {
                (Some(rest), Some(home)) => home.join(rest).to_string_lossy().into_owned(),
                _ => dir,
            },
            None => cursor.cwd.clone(),
        };
        let branch = match create.head {
            // `owner:branch` names a fork's.
            Some(head) => Some(head.rsplit(':').next().unwrap_or_default().to_owned()),
            None if create.switched || create.lost => None,
            None if dir == cursor.cwd => cursor.branch.clone(),
            None => self.branch_now(&dir, at),
        };
        let plain = |b: &String| !b.is_empty() && !shared_branch(b) && !b.contains(['$', '`']);
        if let Some(branch) = branch.filter(plain)
            && cursor.opening.len() < MAX_OPENING
        {
            let opening = Opening { root: self.root(&dir), branch: clean(&branch, 240), named: create.named || create.lost };
            cursor.opening.insert(id.to_owned(), opening);
        }
    }

    /// Adds a message to the open turn, unless an earlier row counted it.
    /// Whether it is new here: a resumed session's file starts with copies.
    fn count(&mut self, cursor: &mut Cursor, id: &str, message: Message, at: i64, ended: bool) -> bool {
        let id = hash(id.as_bytes());
        if self.seen.contains(&id) {
            return false;
        }
        // An error the harness wrote itself is an answer nobody billed.
        if message.tokens == Tokens::default() && message.cost.is_none_or(|c| c == 0.0) {
            if let Some(open) = &mut cursor.open {
                open.ended = ended;
            }
            return true;
        }
        let open = cursor.open.get_or_insert_default();
        open.at = open.at.max(at);
        open.cwd.clone_from(&cursor.cwd);
        open.branch.clone_from(&cursor.branch);
        open.ended = ended;
        match open.messages.entry(id) {
            std::collections::btree_map::Entry::Occupied(mut e) => e.get_mut().grow(message),
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert(message);
            }
        }
        true
    }

    /// Records the open turn, if there is one.
    fn close(&mut self, source: &Source, cursor: &mut Cursor) {
        let Some(open) = cursor.open.take() else { return };
        // A resumed copy can hold the same open turn: whichever closes first has it.
        let messages: Vec<(String, Message)> = open.messages.into_iter().filter(|(id, _)| !self.seen.contains(id)).collect();
        if messages.is_empty() {
            cursor.opened.clear(); // Copies too: the first file's row has them.
            return;
        }
        let mut tokens = Tokens::default();
        let (mut cost, mut own) = (Some(0.0), true);
        // The turn's model is the one that wrote most of it.
        let mut wrote: BTreeMap<&str, u64> = BTreeMap::new();
        for (_, m) in &messages {
            tokens.add(&m.tokens);
            own &= m.cost.is_some();
            cost = cost.zip(m.cost.or_else(|| m.estimate())).map(|(a, b)| a + b);
            *wrote.entry(&m.model).or_default() += m.tokens.output;
        }
        let model = wrote.into_iter().max_by_key(|(_, n)| *n).map(|(m, _)| m.to_owned()).unwrap_or_default();
        let root = self.root(&open.cwd);
        let project = Path::new(&root).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let session = if cursor.session.is_empty() { clean(&source.path.file_stem().unwrap_or_default().to_string_lossy(), 72) } else { cursor.session.clone() };
        let row = Row {
            at: open.at,
            session,
            harness: source.harness.slug().to_owned(),
            root,
            project,
            opened: std::mem::take(&mut cursor.opened),
            branch: open.branch,
            model,
            tokens,
            cost,
            from: match (cost, own) {
                (None, _) => String::new(),
                (_, true) => "agent".to_owned(),
                _ => PRICES_VERSION.to_owned(),
            },
            sub: source.sub,
            rest: cursor.quieted,
            unpriced: if cost.is_none() { messages.iter().map(|(_, m)| m.clone()).collect() } else { Vec::new() },
            ids: messages.into_iter().map(|(id, _)| id).collect(),
        };
        self.seen.extend(row.ids.iter().cloned());
        self.rows.push(Row { ids: Vec::new(), ..row.clone() });
        self.unsaved.push(row);
    }

    /// The main checkout of the repository `cwd` is in, or `cwd` itself.
    fn root(&mut self, cwd: &str) -> String {
        if let Some(root) = self.roots.get(cwd) {
            return root.clone();
        }
        let root = repo_root(cwd);
        self.roots.insert(cwd.to_owned(), root.clone());
        root
    }

    /// The ledger since `since` (ms), summed by `by`.
    fn history(&self, since: i64, by: By) -> Value {
        // A turn belongs to the pull request its session opened last on its branch, else to the
        // next one opened there (it was not open yet), else to the last one before it.
        let mut prs: HashMap<(&str, &str), Vec<(i64, &str, &str)>> = HashMap::new();
        for r in &self.rows {
            for o in &r.opened {
                prs.entry((&o.root, &o.branch)).or_default().push((r.at, &r.session, &o.url));
            }
        }
        prs.values_mut().for_each(|list| list.sort_unstable());
        let of_branch = |r: &Row| {
            let list = prs.get(&(r.root.as_str(), r.branch.as_deref()?))?;
            let own = list.iter().rfind(|p| p.0 <= r.at && p.1 == r.session);
            own.or_else(|| list.iter().find(|p| p.0 >= r.at)).or(list.last()).map(|p| p.2)
        };
        let mut groups: HashMap<String, Sum> = HashMap::new();
        let mut total = Sum::default();
        for r in self.rows.iter().filter(|r| r.at >= since) {
            let place = |rest: &str| if r.project.is_empty() { rest.to_owned() } else { format!("{} · {rest}", r.project) };
            let (key, label) = match by {
                By::Project => (r.root.clone(), if r.project.is_empty() { "No folder".to_owned() } else { r.project.clone() }),
                By::Session => (r.session.clone(), {
                    let id: String = r.session.chars().take(8).collect();
                    place(&r.branch.as_ref().map_or(id.clone(), |b| format!("{b} · {id}")))
                }),
                By::Model => (r.model.clone(), if r.model.is_empty() { "Unknown model".to_owned() } else { r.model.clone() }),
                By::Day => {
                    let day = local_day(r.at);
                    (day.clone(), day)
                }
                By::Pr => {
                    let pr = of_branch(r);
                    match (pr, &r.branch) {
                        (Some(url), _) => (url.to_owned(), pr_label(url)),
                        (None, Some(b)) => (format!("{}\n{b}", r.root), place(b)),
                        (None, None) => (r.root.clone(), place("no branch")),
                    }
                }
            };
            total.add(r);
            let sum = groups.entry(key).or_default();
            if r.at >= sum.last {
                sum.label = label;
            }
            sum.add(r);
        }
        let mut list: Vec<(String, Sum)> = groups.into_iter().collect();
        list.sort_by(|(ka, a), (kb, b)| match by {
            By::Day => kb.cmp(ka),
            _ => b.cost.total_cmp(&a.cost).then(b.last.cmp(&a.last)).then(ka.cmp(kb)),
        });
        let more = list.len().saturating_sub(MAX_GROUPS);
        list.truncate(MAX_GROUPS);
        json!({
            "groups": list.iter().map(|(key, s)| s.json(key)).collect::<Vec<_>>(),
            "total": total.json(""),
            "more": more,
            "prices": PRICES_VERSION,
            "reading": self.reading.percent,
            "skipped": self.reading.skipped,
            "unreadable": self.reading.unreadable,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Session,
    Project,
    Pr,
    Day,
    Model,
}

#[derive(Default)]
struct Sum {
    label: String,
    last: i64,
    turns: u64,
    tokens: Tokens,
    cost: f64,
    priced: u64,
    unpriced: u64,
    estimated: bool,
}

impl Sum {
    fn add(&mut self, r: &Row) {
        self.last = self.last.max(r.at);
        self.turns += u64::from(!r.sub && !r.rest);
        self.tokens.add(&r.tokens);
        match r.cost {
            Some(c) => {
                self.cost += c;
                self.priced += 1;
                self.estimated |= r.from != "agent";
            }
            None => self.unpriced += 1,
        }
    }

    fn json(&self, key: &str) -> Value {
        json!({
            "key": hash(key.as_bytes()),
            "label": self.label,
            "turns": self.turns,
            "input": self.tokens.input,
            "output": self.tokens.output,
            "cacheRead": self.tokens.cache_read,
            "cacheWrite": self.tokens.cache_write,
            "cost": (self.priced > 0).then_some(self.cost),
            "estimated": self.estimated,
            "unpriced": self.unpriced,
        })
    }
}

/// The result of a call [`Ledger::opening`] noted: the one pull request it names.
fn opened(cursor: &mut Cursor, id: &str, content: &Value, failed: bool) {
    let Some(Opening { root, branch, named }) = cursor.opening.remove(id) else { return };
    if failed {
        return;
    }
    let text = text_of(content);
    let mut urls: Vec<&str> = text.split(|c: char| c.is_whitespace() || matches!(c, '"' | ',')).filter(|w| github_url(w, MadeKind::PullRequest)).collect();
    urls.sort_unstable();
    urls.dedup();
    let [url] = urls[..] else { return };
    let here = url.split('/').nth(4).is_some_and(|repo| Path::new(&root).file_name().is_some_and(|n| n.eq_ignore_ascii_case(repo)));
    if here || !named {
        cursor.opened.push(Opened { root, branch, url: url.to_owned() });
    }
}

/// What a shell command says about the pull request it opens.
#[derive(Debug, Default, PartialEq)]
struct Create {
    head: Option<String>,
    /// The folder it went to first.
    dir: Option<String>,
    /// It changed branch first.
    switched: bool,
    /// It went to a folder this can't tell: only a `--head` says the branch then.
    lost: bool,
    named: bool,
}

/// Reads a command with one `gh pr create`. `None` when there is none, or when it says
/// something this can't follow: a wrong branch is worse than none.
fn pr_create(command: &str) -> Option<Create> {
    let mut create = Create::default();
    let mut found = None;
    for (at, _) in command.match_indices("gh ") {
        if command[..at].chars().next_back().is_some_and(|c| !c.is_whitespace() && !matches!(c, ';' | '&' | '|' | '(')) {
            continue;
        }
        let mut rest = command[at + 3..].trim_start();
        let mut named = false;
        while let Some(tail) = rest.strip_prefix("-R ").or_else(|| rest.strip_prefix("--repo ")).or_else(|| rest.strip_prefix("--repo=")) {
            rest = tail.trim_start().split_once(char::is_whitespace)?.1.trim_start();
            named = true;
        }
        let Some(flags) = rest.strip_prefix("pr").and_then(|r| r.trim_start().strip_prefix("create")) else { continue };
        if flags.starts_with(|c: char| c.is_alphanumeric() || c == '-') {
            continue; // Another word.
        }
        if found.is_some() {
            return None;
        }
        found = Some((&command[..at], flags));
        create.named = named;
    }
    let (before, flags) = found?;

    create.switched = ["git checkout", "git switch", "git worktree", "git branch"].iter().any(|g| before.contains(g));
    create.lost = [" -C ", "pushd", "popd", "GH_REPO"].iter().any(|g| before.contains(g));
    let words: Vec<&str> = before.split_whitespace().collect();
    let mut cds = words.iter().enumerate().filter(|(_, w)| w.trim_start_matches('(') == "cd");
    if let Some((at, _)) = cds.next() {
        let to = words.get(at + 1).map_or("", |w| w.trim_end_matches(';'));
        let to = to.strip_prefix('"').and_then(|t| t.strip_suffix('"')).or_else(|| to.strip_prefix('\'').and_then(|t| t.strip_suffix('\''))).unwrap_or(to);
        let quoted = words.get(at + 1).is_some_and(|w| w.starts_with(['"', '\'']));
        let home = to.starts_with("~/") && !quoted;
        if cds.next().is_some() || !(home || to.starts_with('/') || Path::new(to).is_absolute()) || !local(Path::new(to)) || to.contains(['"', '\'', '$', '`', '\\']) {
            create.lost = true;
        } else {
            let to = if to.len() > 1 { to.trim_end_matches('/') } else { to };
            // Windows: Git Bash goes to `C:/app`, which transcripts write as `C:\app`.
            create.dir = Some(if cfg!(windows) && !home && !to.starts_with('/') { to.replace('/', "\\") } else { to.to_owned() });
        }
    }

    let (flags, rest) = flag_words(flags);
    let mut flags = flags.into_iter();
    while let Some(flag) = flags.next() {
        let (name, value) = flag.split_once('=').map_or((flag.as_str(), None), |(n, v)| (n, Some(v.to_owned())));
        match name {
            "--head" | "-H" => create.head = Some(value.or_else(|| flags.next())?),
            "--repo" | "-R" => {
                create.named = true;
                if value.is_none() {
                    flags.next()?;
                }
            }
            _ => {}
        }
    }
    // Past the body, quotes nest too freely to tell a flag from the text.
    if ["--head", "-H ", "--repo", "-R "].iter().any(|f| rest.contains(f)) {
        return None;
    }
    Some(create)
}

/// The words of a command up to its end or its `--body`, quotes taken off, and what follows.
fn flag_words(command: &str) -> (Vec<String>, &str) {
    let (mut words, mut word, mut quote, mut any) = (Vec::new(), String::new(), None, false);
    let mut chars = command.char_indices();
    while let Some((at, c)) = chars.next() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (None, '"' | '\'') => (quote, any) = (Some(c), true),
            (None | Some('"'), '\\') => {
                // A backslash at a line's end joins the lines.
                if let Some((_, next)) = chars.next().filter(|n| n.1 != '\n') {
                    word.push(next);
                }
            }
            (None, _) if c.is_whitespace() || matches!(c, ';' | '&' | '|' | ')') => {
                if any || !word.is_empty() {
                    let body = matches!(word.split('=').next(), Some("--body" | "-b" | "--body-file" | "-F"));
                    if body {
                        return (words, &command[at..]);
                    }
                    words.push(std::mem::take(&mut word));
                    any = false;
                }
                if c == '\n' || !c.is_whitespace() {
                    return (words, "");
                }
            }
            _ => word.push(c),
        }
    }
    if any || !word.is_empty() {
        words.push(word);
    }
    (words, "")
}

/// `https://github.com/o/r/pull/12` as `r #12`.
fn pr_label(url: &str) -> String {
    let parts: Vec<&str> = url.split('/').collect();
    match parts[..] {
        [.., repo, "pull", number] => format!("{repo} #{number}"),
        _ => url.to_owned(),
    }
}

/// Dollars an agent may report, else `None`.
fn dollars(v: &Value) -> Option<f64> {
    v.as_f64().filter(|c| c.is_finite() && (0.0..1e7).contains(c))
}

fn private() -> fs::OpenOptions {
    #[allow(unused_mut)]
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

/// Appends whole lines, first ending one that a cut-off write left open.
fn append(path: &Path, mut text: Vec<u8>) -> std::io::Result<File> {
    let mut file = private().read(true).append(true).create(true).open(path)?;
    if file.metadata()?.len() > 0 {
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0];
        file.read_exact(&mut last)?;
        if last != *b"\n" {
            text.insert(0, b'\n');
        }
    }
    file.write_all(&text)?;
    Ok(file)
}

fn mtime(meta: &fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// The day `ms` falls on by this machine's clock, `YYYY-MM-DD`.
#[cfg(unix)]
fn local_day(ms: i64) -> String {
    let secs = ms.div_euclid(1000) as libc::time_t;
    // SAFETY: an all-zero tm is a valid value, and both pointers live for the call.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: as above; a null result leaves `tm` as it was.
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return utc_day(ms);
    }
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}

/// Windows builds don't link `libc`: days there are UTC days.
#[cfg(not(unix))]
fn local_day(ms: i64) -> String {
    utc_day(ms)
}

fn utc_day(ms: i64) -> String {
    // Howard Hinnant's civil_from_days.
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", yoe + era * 400 + i64::from(month <= 2), month, doy - (153 * mp + 2) / 5 + 1)
}

/// Not a network path (`//host/share`): on Windows even a look at one connects to its host, and
/// these paths come from transcripts, where anything an agent read can put text.
fn local(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let mut chars = text.chars();
    let two = [chars.next(), chars.next()].iter().all(|c| matches!(c, Some('/' | '\\')));
    !two || (text.starts_with(r"\\?\") && text.as_bytes().get(5) == Some(&b':'))
}

/// The branch checked out in the repository or worktree `cwd` is in.
fn head_branch(cwd: &str) -> Option<String> {
    let read = |path: &Path| {
        let mut text = String::new();
        open_regular(path).and_then(|f| f.take(4096).read_to_string(&mut text)).ok().map(|_| text)
    };
    let path = Path::new(cwd);
    let git = (path.is_absolute() && local(path)).then(|| path.ancestors().map(|d| d.join(".git")).find(|g| fs::symlink_metadata(g).is_ok()))??;
    let dir = if git.is_file() { git.parent()?.join(read(&git)?.strip_prefix("gitdir:")?.trim()) } else { git };
    let head = local(&dir).then(|| read(&dir.join("HEAD")))??;
    // A reftable repository writes `.invalid` here; its branch stays unknown.
    let branch = head.strip_prefix("ref: refs/heads/")?.trim();
    (!branch.is_empty() && branch != ".invalid").then(|| clean(branch, 240))
}

fn repo_root(cwd: &str) -> String {
    let path = Path::new(cwd);
    if path.is_absolute() && local(path) {
        for dir in path.ancestors() {
            let git = dir.join(".git");
            let Ok(meta) = fs::symlink_metadata(&git) else { continue };
            if meta.is_file() {
                // A worktree's `.git` names `<main>/.git/worktrees/<name>`.
                let mut text = String::new();
                let read = open_regular(&git).and_then(|f| f.take(4096).read_to_string(&mut text));
                let main = read.ok().and_then(|_| {
                    let named = PathBuf::from(text.strip_prefix("gitdir:")?.trim());
                    let common = named.parent().filter(|p| p.ends_with(".git/worktrees"))?;
                    Some(common.parent()?.parent()?.to_owned())
                });
                if let Some(main) = main.filter(|m| m.is_absolute()) {
                    return clean(&main.to_string_lossy(), 1024);
                }
            }
            return clean(&dir.to_string_lossy(), 1024);
        }
    }
    // Gone by now, as Claude Code's own worktrees are once their branch merges.
    cwd.split_once("/.claude/worktrees/").map_or(cwd, |(main, _)| main).trim_end_matches('/').to_owned()
}

/// Whether a Claude Code transcript is a subagent's.
fn is_sub(path: &Path) -> bool {
    path.parent().is_some_and(|p| p.components().any(|c| c.as_os_str() == "subagents"))
}

/// Entries of a folder that are not symlinks, split into folders and `.jsonl` files.
fn list(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() {
            dirs.push(path);
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "jsonl") {
            files.push(path);
        }
    }
    (dirs, files)
}

/// The subagent transcripts beside a session's own.
#[cfg(test)]
fn subagents(session: &Path, out: &mut Vec<Source>) {
    let mut left = vec![(session.join("subagents"), 0)];
    while let Some((dir, depth)) = left.pop() {
        let (dirs, files) = list(&dir);
        out.extend(files.into_iter().map(|path| Source { path, harness: Harness::Claude, sub: true }));
        if depth < 3 {
            left.extend(dirs.into_iter().map(|d| (d, depth + 1)));
        }
    }
}

/// Whether a `transcript_path` label names a Claude Code transcript.
fn labeled(path: &str) -> Option<PathBuf> {
    let path = Path::new(path);
    let parts: Vec<_> = path.components().collect();
    let plain = path.is_absolute() && local(path) && !parts.contains(&std::path::Component::ParentDir);
    let projects = path.parent()?.parent()?.file_name()? == "projects";
    (plain && projects && path.extension()? == "jsonl").then(|| path.to_owned())
}

/// Claude config folders to look under.
fn configs_of(roots: &SourceRoots, include_env: bool) -> Vec<PathBuf> {
    let mut configs: Vec<PathBuf> = roots.home.iter().map(|h| h.join(".claude")).collect();
    if include_env {
        configs.extend(std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).filter(|p| p.is_absolute()));
    }
    // Where the relay's Claude sessions write (astrolabe/AGENTS.md).
    if let Some(file) = roots.relay_state_dir.as_ref().map(|d| d.join("claude-config-dir.json")) {
        let mut text = String::new();
        if open_regular(&file).and_then(|f| f.take(4096).read_to_string(&mut text)).is_ok() {
            configs.extend(serde_json::from_str::<PathBuf>(&text).ok().filter(|p| p.is_absolute()));
        }
    }
    configs
}

fn mark_dirty(dirty: &mut HashMap<PathBuf, Source>, cache: &DirCache, path: PathBuf, known: Option<Source>) {
    dirty.entry(path.clone()).or_insert_with(|| {
        known.unwrap_or_else(|| {
            cache
                .files
                .get(&path)
                .map(|c| Source { path: path.clone(), harness: c.harness, sub: c.sub })
                .unwrap_or_else(|| Source::known(path))
        })
    });
}

fn sync_root(cache: &mut DirCache, root: &Path, full: bool) -> Vec<PathBuf> {
    let state = DirState::of(root);
    if !full
        && let Some((prev, dirs)) = cache.roots.get(root)
        && prev.same(state)
    {
        return dirs.clone();
    }
    if matches!(state, DirState::Missing) {
        return cache.roots.remove(root).map_or_else(Vec::new, |(_, old)| old);
    }
    let (dirs, _) = list(root);
    let mut visit = dirs.clone();
    if let Some((_, old)) = cache.roots.insert(root.to_owned(), (state, dirs)) {
        for dir in old {
            if !visit.contains(&dir) {
                visit.push(dir);
            }
        }
    }
    visit
}

fn sync_folder(cache: &mut DirCache, folder: &Path, harness: Harness, sub: bool, full: bool, dirty: &mut HashMap<PathBuf, Source>) -> (bool, Vec<PathBuf>) {
    let state = DirState::of(folder);
    if !full
        && let Some(entry) = cache.folders.get(folder)
        && entry.state.is_some_and(|s| s.same(state))
    {
        return (false, entry.dirs.clone());
    }
    if matches!(state, DirState::Missing) {
        if let Some(old) = cache.folders.remove(folder) {
            for f in old.files {
                mark_dirty(dirty, cache, f.clone(), Some(Source { path: f, harness, sub }));
            }
            return (true, old.dirs);
        }
        return (false, Vec::new());
    }
    let (dirs, files) = list(folder);
    let mut visit_dirs = dirs.clone();
    if let Some(old) = cache.folders.get(folder) {
        for f in &old.files {
            mark_dirty(dirty, cache, f.clone(), Some(Source { path: f.clone(), harness, sub }));
        }
        for d in &old.dirs {
            if !visit_dirs.contains(d) {
                visit_dirs.push(d.clone());
            }
        }
    }
    for f in &files {
        mark_dirty(dirty, cache, f.clone(), Some(Source { path: f.clone(), harness, sub }));
    }
    cache.folders.insert(folder.to_owned(), FolderEntry { state: Some(state), dirs, files });
    (true, visit_dirs)
}

fn sync_subagents(cache: &mut DirCache, session: &Path, full: bool, dirty: &mut HashMap<PathBuf, Source>) {
    let mut left = vec![(session.join("subagents"), 0)];
    while let Some((dir, depth)) = left.pop() {
        let (_, dirs) = sync_folder(cache, &dir, Harness::Claude, true, full, dirty);
        if depth < 3 {
            left.extend(dirs.into_iter().map(|d| (d, depth + 1)));
        }
    }
}

/// Discovers transcripts that need `symlink_metadata` on this scan pass.
/// On steady state (`!full`), only walks project/Pi directories whose `mtime` changed,
/// plus live `transcript_path` labels, open-turn cursors, and recent (`<24h`) files.
fn collect_dirty_sources(
    cache: &mut DirCache,
    roots: &SourceRoots,
    labels: &[String],
    cursors: &BTreeMap<String, Cursor>,
    unreadable: &BTreeSet<String>,
    now: i64,
    full: bool,
) -> HashMap<PathBuf, Source> {
    let mut dirty = HashMap::new();
    let include_env = !cfg!(test) || roots.relay_state_dir.is_some();
    for config in configs_of(roots, include_env) {
        for folder in sync_root(cache, &config.join("projects"), full) {
            let (changed, sessions) = sync_folder(cache, &folder, Harness::Claude, false, full, &mut dirty);
            if full || changed {
                for session in sessions {
                    sync_subagents(cache, &session, full, &mut dirty);
                }
            }
        }
    }
    let mut sub_roots = HashSet::new();
    for path in labels.iter().filter_map(|l| labeled(l)) {
        sub_roots.insert(path.with_extension(""));
        mark_dirty(&mut dirty, cache, path.clone(), Some(Source { path, harness: Harness::Claude, sub: false }));
    }
    if let Some(home) = &roots.home {
        for folder in sync_root(cache, &home.join(".pi/agent/sessions"), full) {
            let _ = sync_folder(cache, &folder, Harness::Pi, false, full, &mut dirty);
        }
    }
    if full {
        for key in cursors.keys() {
            mark_dirty(&mut dirty, cache, PathBuf::from(key), None);
        }
    } else {
        for (key, cursor) in cursors {
            let path = Path::new(key);
            let check = cursor.open.is_some()
                || unreadable.contains(key)
                || cache.files.get(path).is_none_or(|cf| {
                    now.saturating_sub(cf.mtime) < RECENT_FILE_MS || cursor.size != cf.len || cursor.offset > cf.len
                });
            if check {
                let p = path.to_path_buf();
                if cache.files.get(path).is_some_and(|cf| cf.harness == Harness::Claude && !cf.sub) {
                    sub_roots.insert(p.with_extension(""));
                }
                mark_dirty(&mut dirty, cache, p, None);
            }
        }
        let recent_uncached: Vec<(PathBuf, Source)> = cache
            .files
            .iter()
            .filter(|(p, cf)| now.saturating_sub(cf.mtime) < RECENT_FILE_MS && !cursors.contains_key(&*p.to_string_lossy()))
            .map(|(p, cf)| (p.clone(), Source { path: p.clone(), harness: cf.harness, sub: cf.sub }))
            .collect();
        for (p, src) in recent_uncached {
            if src.harness == Harness::Claude && !src.sub {
                sub_roots.insert(p.with_extension(""));
            }
            mark_dirty(&mut dirty, cache, p, Some(src));
        }
    }
    for session in sub_roots {
        sync_subagents(cache, &session, full, &mut dirty);
    }
    dirty
}

/// Every transcript to read. `labels` are the paths status lines published: a session
/// started with another `CLAUDE_CONFIG_DIR` is found only that way.
#[cfg(test)]
fn sources(roots: &SourceRoots, labels: &[String]) -> Vec<Source> {
    let mut out = Vec::new();
    for config in configs_of(roots, true) {
        for folder in list(&config.join("projects")).0 {
            let (sessions, files) = list(&folder);
            out.extend(files.into_iter().map(|path| Source { path, harness: Harness::Claude, sub: false }));
            for session in sessions {
                subagents(&session, &mut out);
            }
        }
    }
    for path in labels.iter().filter_map(|l| labeled(l)) {
        subagents(&path.with_extension(""), &mut out);
        out.push(Source { path, harness: Harness::Claude, sub: false });
    }
    if let Some(home) = &roots.home {
        for folder in list(&home.join(".pi/agent/sessions")).0 {
            out.extend(list(&folder).1.into_iter().map(|path| Source { path, harness: Harness::Pi, sub: false }));
        }
    }
    let mut seen = HashSet::new();
    out.retain(|s| seen.insert(s.path.clone()));
    out
}

/// The ledger this process keeps, opened by the first call.
static LEDGER: Mutex<Option<Ledger>> = Mutex::new(None);

fn with_ledger<T>(work: impl FnOnce(&mut Ledger) -> std::io::Result<T>) -> Result<T, String> {
    let mut slot = LEDGER.lock().unwrap_or_else(|e| e.into_inner());
    let ledger = match &mut *slot {
        Some(ledger) => ledger,
        none => none.insert(Ledger::open(crate::mods::app_dir().join("astrolabe/spend")).map_err(|e| format!("the spend ledger can't be opened: {e}"))?),
    };
    work(ledger).map_err(|e| format!("the spend ledger: {e}"))
}

fn off_thread(caller: String, work: impl FnOnce() -> Result<Value, String> + Send + 'static) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    let (tx, rx) = async_channel::bounded(1);
    super::mod_threads::spawn(move || {
        let _ = tx.send_blocking(if caller == MOD { work() } else { Err(format!("only {MOD} reads the spend ledger")) });
    });
    async move {
        let value = rx.recv().await.map_err(|_| HostError::new("the spend ledger's answer was lost"))?;
        value.map(|v| crate::mods::to_host(&v)).map_err(HostError::new)
    }
}

/// `spendScan(paths)`.
pub fn scan_future(caller: String, labels: Vec<String>) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    off_thread(caller, move || {
        let roots = SourceRoots::system();
        let scan = with_ledger(|l| l.scan_roots(&roots, &labels, now_ms(), SCAN_BYTES))?;
        Ok(json!({ "added": scan.added, "behind": scan.behind }))
    })
}

/// `spendHistory({ range, by })`.
pub fn history_future(caller: String, query: Value) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    off_thread(caller, move || {
        let hours = match query["range"].as_str() {
            Some("24h") => Some(24),
            Some("7d") => Some(7 * 24),
            Some("30d") => Some(30 * 24),
            Some("all") => None,
            _ => return Err("range is 24h, 7d, 30d or all".into()),
        };
        let by = match query["by"].as_str() {
            Some("session") => By::Session,
            Some("project") => By::Project,
            Some("pr") => By::Pr,
            Some("day") => By::Day,
            Some("model") => By::Model,
            _ => return Err("by is session, project, pr, day or model".into()),
        };
        with_ledger(|l| {
            l.catch_up()?;
            Ok(l.history(hours.map_or(i64::MIN, |h| now_ms() - h * 3_600_000), by))
        })
    })
}

#[cfg(test)]
#[path = "spend_tests.rs"]
mod tests;
