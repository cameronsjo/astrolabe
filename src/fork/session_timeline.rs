//! FORK(session-timeline): a live list of what the person asked an agent
//! session, read from the session's transcript or Astrolabe Relay event log.
//!
//! Supported sources:
//! - Claude Code: `.../projects/<folder>/<uuid>.jsonl`
//! - Pi: `.../.pi/agent/sessions/<folder>/<ts>_<uuid>.jsonl`
//! - Antigravity (`agy`): `.../antigravity-cli/brain/<uuid>/.system_generated/logs/transcript.jsonl`
//!   or `agy:<uuid>`
//! - Codex: `.../.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`
//! - Astrolabe Relay: `relay:<session_id>` (follows `sessions.json` `sessionFile` /
//!   `harnessSessionId`, or filters `<state_dir>/events.jsonl` by `sessionId`)
//! - Bounded auto-discovery: `auto:<harness>:<cwd>` (scans only that harness's
//!   standard root, no `..`, regular files only)
//!
//! No model runs here. Each row is one thing the person typed (or another
//! session sent), with its time, reply summary, touched files, commits, errors,
//! duration, and the pull requests and issues created during the turn.
//! Compactions get their own row. The facts line says the harness, when it
//! started and how much it did (`session_timeline_view.rs`, `facts_line`).
//!
//! Transcripts grow to tens of megabytes, past what a mod may read, so
//! [`Reader`] keeps its place: each [`Reader::poll`] parses only the bytes
//! written since the last one. A file that got shorter or changed its opening
//! bytes was replaced, so the reader starts over.
//!
//! Every string in a [`Timeline`] is display text from the transcript, which
//! holds what the model and its tools wrote. Control and bidi characters are
//! removed and links are `https://` only, but a reader still shows them as
//! plain text, never as markup or a command.

use std::collections::{HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

/// Most of a row's collapsed headline kept: the first line, cut to this many characters.
pub const ASK_CHARS: usize = 240;
/// Most of an ask's full cleaned text kept for expanded view and copy.
pub const FULL_ASK_CHARS: usize = 4000;
/// Most of an assistant reply summary kept per turn.
pub const REPLY_SUMMARY_CHARS: usize = 240;
/// How many of the latest turns keep their reply for the recap digest, and how much of each. The
/// end is kept: it usually says where a session stands and what waits on the person.
pub const LAST_REPLIES: usize = 5;
pub const LAST_REPLY_CHARS: usize = 4000;
/// Most characters of a commit subject kept.
const SUBJECT_CHARS: usize = 120;
/// Most deduped file basenames kept per ask.
pub const MAX_FILES_TOUCHED: usize = 16;
/// Most commit refs kept per ask.
const MAX_COMMITS_PER_ASK: usize = 32;
/// Most characters of a folder path kept.
const PATH_CHARS: usize = 1024;
/// Most bytes one poll reads. A longer backlog takes several polls, so the
/// first open of a big transcript doesn't stall its thread.
const POLL_BYTES: u64 = 16 * 1024 * 1024;
/// A line longer than this (a huge tool result) is skipped unread.
const LINE_BYTES: usize = 32 * 1024 * 1024;
/// Most bytes read when peeking a registry file (`sessions.json`).
const REGISTRY_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Most bytes read when peeking a candidate transcript during `auto:` discovery.
const PEEK_BYTES: u64 = 64 * 1024;
/// Most directory entries inspected during bounded `auto:` discovery.
const MAX_SCAN_ENTRIES: usize = 512;
/// Maximum UTF-8 byte length of a sanitized recap digest.
pub const DIGEST_BYTES: usize = 48 * 1024;
/// Maximum length of a safe relay session id or sanitized session key.
const MAX_KEY_CHARS: usize = 72;
/// Maximum length of a raw relay session id.
const MAX_RELAY_ID_CHARS: usize = 64;
/// Most unmatched tool calls tracked while waiting for their results.
const MAX_PENDING: usize = 256;
/// How many first bytes identify a file across polls.
const HEAD_BYTES: usize = 256;

/// Envelopes that mark a message from another session or agent, not the person.
const PEER_OPENINGS: &[&str] = &["<hc ", "<hc>", "<relay", "<teammate-message", "<cross-session-message", "<agent-message"];
/// Wrapper tags around a peer's text; only these come off a peer row.
const PEER_TAGS: &[&str] = &["hc", "relay", "teammate-message", "cross-session-message", "agent-message"];
/// Text harnesses write as a user row that nobody typed.
const INJECTED: &[&str] = &[
    "This session is being continued",
    "[Request interrupted",
    "Caveat: The messages below",
    "<system-reminder",
    "<local-command-",
    "<task-notification",
    "<user-prompt-submit-hook",
    "<bash-stdout",
    "<bash-stderr",
    "<environment_context",
    "<user_instructions",
    "<permissions",
    "# AGENTS.md instructions",
];

/// Which agent harness or relay produced a timeline source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceKind {
    ClaudeCode,
    Pi,
    Antigravity,
    Codex,
    Relay,
}

impl SourceKind {
    /// Short display label shown in the facts bar badge.
    pub fn label(self) -> &'static str {
        match self {
            SourceKind::ClaudeCode => "Claude",
            SourceKind::Pi => "Pi",
            SourceKind::Antigravity => "Antigravity",
            SourceKind::Codex => "Codex",
            SourceKind::Relay => "Relay",
        }
    }

    /// Stable lowercase key used for `auto:` session keys and digests.
    pub fn slug(self) -> &'static str {
        match self {
            SourceKind::ClaudeCode => "claude",
            SourceKind::Pi => "pi",
            SourceKind::Antigravity => "antigravity",
            SourceKind::Codex => "codex",
            SourceKind::Relay => "relay",
        }
    }
}

/// A validated transcript file or relay event log source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSource {
    pub kind: SourceKind,
    pub path: PathBuf,
    /// When reading a shared relay `events.jsonl`, keep only events matching this id.
    pub relay_session_id: Option<String>,
    /// Safe filename stem matching `timeline.js` `sessionOf(spec)`.
    pub session_key: String,
    /// True when resolved via `auto:<harness>:<cwd>` (JS only sees the `auto:` spec).
    pub auto_discovered: bool,
}

/// Roots used for `agy:`, `relay:`, and `auto:` discovery (injectable in tests).
#[derive(Clone, Debug, Default)]
pub struct SourceRoots {
    pub home: Option<PathBuf>,
    pub relay_state_dir: Option<PathBuf>,
}

impl SourceRoots {
    pub fn system() -> Self {
        #[cfg(unix)]
        {
            Self {
                home: super::astrolabe::account_home().ok(),
                relay_state_dir: super::astrolabe::state_dir().ok(),
            }
        }
        #[cfg(not(unix))]
        {
            let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
            let relay_state_dir = home.as_ref().map(|h| h.join(".local/state/astrolabe"));
            Self { home, relay_state_dir }
        }
    }
}

/// A git commit observed in tool output during an ask turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitRef {
    pub sha: String,
    pub subject: String,
}

/// The measured facts about a session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// First and last timestamp seen, ms since the Unix epoch.
    pub started_ms: Option<i64>,
    pub last_ms: Option<i64>,
    /// Folder and branch the session started in.
    pub cwd: Option<String>,
    pub branch: Option<String>,
    /// Harness that produced this timeline.
    pub harness: Option<SourceKind>,
    /// Raw or last observed model identifier.
    pub model: Option<String>,
    pub asks: usize,
    pub compactions: usize,
    /// Unique commits observed across the session.
    pub commits: usize,
    /// Unique file basenames touched across the session.
    pub files_touched: usize,
    /// Pull request URLs linked to or opened by the session, first seen first.
    pub prs: Vec<String>,
}

/// Something the session created during a row.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub kind: MadeKind,
    /// A URL or a tracker id such as `CAM-12`.
    pub reference: String,
    /// The title it was created with, when the call named one.
    pub title: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MadeKind {
    PullRequest,
    Issue,
}

/// One row of the timeline.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Ask(Ask),
    Compacted { at_ms: Option<i64> },
}

/// One thing the person typed, or another session sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub at_ms: Option<i64>,
    /// First line, cut to [`ASK_CHARS`]; a slash command shows as `/name args`.
    pub text: String,
    /// Full cleaned prompt text (preserving newlines), cut to [`FULL_ASK_CHARS`].
    pub full_text: String,
    /// Short summary of the assistant's reply for this turn, cut to [`REPLY_SUMMARY_CHARS`].
    pub reply_summary: Option<String>,
    /// Sent by another session or agent, not typed by the person.
    pub from_peer: bool,
    pub made: Vec<Made>,
    pub commits: Vec<CommitRef>,
    /// Deduped basenames of files modified during this turn (at most [`MAX_FILES_TOUCHED`]).
    pub files_touched: Vec<String>,
    pub tool_calls: usize,
    pub errors: usize,
    /// Turn duration in milliseconds when measurable.
    pub duration_ms: Option<i64>,
}

impl Ask {
    /// Creates a minimal `Ask` populated from `text` (used by parsers and tests).
    pub fn new(at_ms: Option<i64>, text: String, full_text: String, from_peer: bool) -> Self {
        Self {
            at_ms,
            text,
            full_text,
            reply_summary: None,
            from_peer,
            made: Vec::new(),
            commits: Vec::new(),
            files_touched: Vec::new(),
            tool_calls: 0,
            errors: 0,
            duration_ms: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub facts: Facts,
    pub entries: Vec<Entry>,
    /// The latest [`LAST_REPLIES`] replies, oldest first: each ask's index in `entries` and the
    /// last [`LAST_REPLY_CHARS`] of all the text written under it. Only the recap digest reads them.
    pub last_replies: Vec<(usize, String)>,
}

/// A tool call waiting for its result.
struct Pending {
    /// Present when the call can create a PR or issue.
    made: Option<(MadeKind, Option<String>, bool)>,
    /// True when the call ran a shell command whose stdout may contain git commits.
    shell: bool,
    /// The ask row the call was made under: a result can arrive after a newer row.
    ask: Option<usize>,
}

/// Reads one transcript or relay event log, a little more on each poll.
pub struct Reader {
    source: ResolvedSource,
    offset: u64,
    partial: Vec<u8>,
    /// Inside a line too long to keep: drop bytes until its newline.
    skipping: bool,
    /// The file's first bytes, to notice it was replaced by one at least as long.
    head: Vec<u8>,
    /// More bytes were waiting than one poll reads.
    behind: bool,
    /// The timeline changed since the last poll.
    dirty: bool,
    pending: VecDeque<(String, Pending)>,
    /// Unique commit SHAs seen across the session.
    seen_commits: HashSet<String>,
    /// Unique file basenames seen across the session.
    seen_files: HashSet<String>,
    /// Accumulated streaming text buffer for relay `turn.delta` events.
    relay_reply_buf: String,
    /// Last user prompt text + timestamp to avoid double-counting Codex `event_msg` + `response_item`.
    last_codex_prompt: Option<(String, Option<i64>)>,
    /// The last agent message Codex wrote: which ask it answers, and its text.
    last_codex_reply: Option<(usize, String)>,
    /// A relay's next text starts a new paragraph: a text block opened or a tool ran since the last.
    relay_new_part: bool,
    timeline: Timeline,
}

impl Reader {
    /// Creates a Claude Code reader for `path` (backward-compatible helper).
    pub fn new(path: PathBuf) -> Self {
        let source = ResolvedSource {
            kind: SourceKind::ClaudeCode,
            path,
            relay_session_id: None,
            session_key: String::new(),
            auto_discovered: false,
        };
        Self::with_source_inner(source, None)
    }

    /// Creates a reader configured for a resolved multi-harness source.
    pub fn for_source(source: ResolvedSource) -> Self {
        let harness = source.kind;
        Self::with_source_inner(source, Some(harness))
    }

    fn with_source_inner(source: ResolvedSource, harness: Option<SourceKind>) -> Self {
        let timeline = Timeline {
            facts: Facts { harness, ..Facts::default() },
            entries: Vec::new(),
            last_replies: Vec::new(),
        };
        Self {
            source,
            offset: 0,
            partial: Vec::new(),
            skipping: false,
            head: Vec::new(),
            behind: false,
            dirty: false,
            pending: VecDeque::new(),
            seen_commits: HashSet::new(),
            seen_files: HashSet::new(),
            relay_reply_buf: String::new(),
            last_codex_prompt: None,
            last_codex_reply: None,
            relay_new_part: false,
            timeline,
        }
    }

    /// The last poll left bytes unread: poll again soon rather than waiting.
    pub fn behind(&self) -> bool {
        self.behind
    }

    pub fn timeline(&self) -> &Timeline {
        &self.timeline
    }

    /// Reads what was written since the last poll. `Ok(true)` when the
    /// timeline changed. A missing file is an empty timeline, not an error;
    /// anything but a regular file (a pipe would block the read) is an error.
    pub fn poll(&mut self) -> std::io::Result<bool> {
        let mut file = match open_regular(&self.source.path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let had = self.offset > 0;
                self.reset();
                return Ok(had);
            }
            Err(e) => return Err(e),
        };
        let len = file.metadata()?.len();
        let mut head = Vec::new();
        (&mut file).take(HEAD_BYTES as u64).read_to_end(&mut head)?;
        // Shorter, or different first bytes: a new file at the same path.
        let replaced = len < self.offset || !(head.starts_with(&self.head) || self.head.starts_with(&head));
        if replaced {
            self.reset();
            self.dirty = true;
        }
        if self.head.len() < head.len() {
            self.head = head;
        }
        if len > self.offset {
            file.seek(SeekFrom::Start(self.offset))?;
            let mut chunk = Vec::new();
            file.take(POLL_BYTES).read_to_end(&mut chunk)?;
            self.offset += chunk.len() as u64;
            self.feed(&chunk);
        }
        self.behind = len > self.offset;
        Ok(std::mem::take(&mut self.dirty))
    }

    fn reset(&mut self) {
        let source = self.source.clone();
        let harness = self.timeline.facts.harness;
        *self = Self::with_source_inner(source, harness);
    }

    /// Parses whole lines from `bytes`, keeping a trailing part line for the next call.
    fn feed(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        while let Some(end) = rest.iter().position(|&b| b == b'\n') {
            let (line, tail) = rest.split_at(end);
            rest = &tail[1..];
            if std::mem::take(&mut self.skipping) {
                continue;
            }
            if self.partial.is_empty() {
                self.line(line);
            } else {
                let mut whole = std::mem::take(&mut self.partial);
                whole.extend_from_slice(line);
                self.line(&whole);
            }
        }
        if self.skipping {
            return;
        }
        if self.partial.len() + rest.len() <= LINE_BYTES {
            self.partial.extend_from_slice(rest);
        } else {
            // Too long to keep: drop it, and the rest of that line when it arrives.
            self.partial.clear();
            self.skipping = true;
        }
    }

    fn line(&mut self, line: &[u8]) {
        if line.len() > LINE_BYTES || line.iter().all(|b| b.is_ascii_whitespace()) {
            return;
        }
        match self.source.kind {
            SourceKind::ClaudeCode => self.line_claude(line),
            SourceKind::Pi => self.line_pi(line),
            SourceKind::Antigravity => self.line_antigravity(line),
            SourceKind::Codex => self.line_codex(line),
            SourceKind::Relay => self.line_relay(line),
        }
    }

    fn touch_time(&mut self, at: Option<i64>) {
        if let Some(at) = at {
            let facts = &mut self.timeline.facts;
            let started = Some(facts.started_ms.map_or(at, |s| s.min(at)));
            let last = Some(facts.last_ms.map_or(at, |l| l.max(at)));
            if (started, last) != (facts.started_ms, facts.last_ms) {
                facts.started_ms = started;
                facts.last_ms = last;
                self.dirty = true;
            }
        }
    }

    fn set_cwd_branch(&mut self, cwd: Option<&str>, branch: Option<&str>) {
        if self.timeline.facts.cwd.is_none()
            && let Some(cwd) = cwd.filter(|c| !c.trim().is_empty())
        {
            self.timeline.facts.cwd = Some(clean(cwd, PATH_CHARS));
            if let Some(b) = branch.filter(|b| !b.trim().is_empty()) {
                self.timeline.facts.branch = Some(clean(b, ASK_CHARS));
            }
            self.dirty = true;
        } else if self.timeline.facts.branch.is_none()
            && let Some(b) = branch.filter(|b| !b.trim().is_empty())
        {
            self.timeline.facts.branch = Some(clean(b, ASK_CHARS));
            self.dirty = true;
        }
    }

    fn set_model(&mut self, model: Option<&str>) {
        let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) else { return };
        let cleaned = clean(m, ASK_CHARS);
        if self.timeline.facts.model.as_deref() != Some(cleaned.as_str()) {
            self.timeline.facts.model = Some(cleaned);
            self.dirty = true;
        }
    }

    fn last_ask_index(&self) -> Option<usize> {
        self.timeline.entries.iter().rposition(|e| matches!(e, Entry::Ask(_)))
    }

    fn update_duration(&mut self, ask_idx: Option<usize>, at: Option<i64>) {
        let (Some(idx), Some(at)) = (ask_idx, at) else { return };
        if let Some(Entry::Ask(ask)) = self.timeline.entries.get_mut(idx)
            && let Some(start) = ask.at_ms
            && at >= start
        {
            let dur = at.saturating_sub(start);
            if ask.duration_ms.is_none_or(|old| dur > old) {
                ask.duration_ms = Some(dur);
                self.dirty = true;
            }
        }
    }

    fn set_reply_summary(&mut self, ask_idx: Option<usize>, text: &str) {
        let Some(idx) = ask_idx else { return };
        let summary = first_line_with_limit(text, REPLY_SUMMARY_CHARS);
        if summary.is_empty() {
            return;
        }
        if let Some(Entry::Ask(ask)) = self.timeline.entries.get_mut(idx)
            && ask.reply_summary.as_deref() != Some(summary.as_str())
        {
            ask.reply_summary = Some(summary);
            self.dirty = true;
        }
    }

    /// One whole message of the agent's: the turn's summary line, and more of its reply. The reply
    /// adds up, so a short note after a long report doesn't take the report's place.
    fn add_message(&mut self, ask_idx: Option<usize>, text: &str) {
        self.set_reply_summary(ask_idx, text);
        self.add_reply(ask_idx, "\n\n", &clean_multiline(text, usize::MAX));
    }

    fn add_reply(&mut self, ask_idx: Option<usize>, before: &str, text: &str) {
        let Some(idx) = ask_idx else { return };
        if text.is_empty() {
            return;
        }
        let kept = &mut self.timeline.last_replies;
        if kept.last().is_none_or(|(i, _)| *i != idx) {
            kept.push((idx, String::new()));
            if kept.len() > LAST_REPLIES {
                kept.remove(0);
            }
        }
        let Some((_, reply)) = kept.last_mut() else { return };
        if !reply.is_empty() {
            reply.push_str(before);
        }
        reply.push_str(text);
        if let Some((cut, _)) = reply.char_indices().rev().nth(LAST_REPLY_CHARS) {
            let start = cut + reply[cut..].chars().next().map_or(0, char::len_utf8);
            reply.replace_range(..start, "");
        }
        self.dirty = true;
    }

    fn record_tool_call(&mut self, ask_idx: Option<usize>) {
        if let Some(idx) = ask_idx
            && let Some(Entry::Ask(ask)) = self.timeline.entries.get_mut(idx)
        {
            ask.tool_calls += 1;
            self.dirty = true;
        }
    }

    fn record_error(&mut self, ask_idx: Option<usize>) {
        if let Some(idx) = ask_idx
            && let Some(Entry::Ask(ask)) = self.timeline.entries.get_mut(idx)
        {
            ask.errors += 1;
            self.dirty = true;
        }
    }

    fn record_file(&mut self, ask_idx: Option<usize>, raw_path: &str) {
        let Some(name) = basename(raw_path) else { return };
        let cleaned = clean(&name, 128);
        if cleaned.is_empty() {
            return;
        }
        if self.seen_files.insert(cleaned.clone()) {
            self.timeline.facts.files_touched = self.seen_files.len();
            self.dirty = true;
        }
        if let Some(idx) = ask_idx
            && let Some(Entry::Ask(ask)) = self.timeline.entries.get_mut(idx)
            && ask.files_touched.len() < MAX_FILES_TOUCHED
            && !ask.files_touched.iter().any(|f| f == &cleaned)
        {
            ask.files_touched.push(cleaned);
            self.dirty = true;
        }
    }

    fn record_commits_from_output(&mut self, ask_idx: Option<usize>, output: &str) {
        let commits = parse_commits(output);
        if commits.is_empty() {
            return;
        }
        for c in commits {
            if self.seen_commits.insert(c.sha.clone()) {
                self.timeline.facts.commits = self.seen_commits.len();
                self.dirty = true;
            }
            if let Some(idx) = ask_idx
                && let Some(Entry::Ask(ask)) = self.timeline.entries.get_mut(idx)
                && ask.commits.len() < MAX_COMMITS_PER_ASK
                && !ask.commits.iter().any(|existing| existing.sha == c.sha)
            {
                ask.commits.push(c);
                self.dirty = true;
            }
        }
    }

    fn push_compacted(&mut self, at: Option<i64>) {
        self.timeline.facts.compactions += 1;
        self.timeline.entries.push(Entry::Compacted { at_ms: at });
        self.dirty = true;
    }

    fn push_ask(&mut self, raw: &str, origin: Option<&str>, meta: bool, at: Option<i64>) {
        let raw = raw.trim();
        let command = slash_command(raw);
        let full_command = slash_command_full(raw);
        let peer = origin == Some("peer") || PEER_OPENINGS.iter().any(|p| raw.starts_with(p));
        let typed = match origin {
            Some("human") | Some("peer") => true,
            Some(_) => false,
            None => !meta && (command.is_some() || peer || !injected(raw)),
        };
        let body = if peer { peer_body(raw) } else { raw };
        let text = command.unwrap_or_else(|| first_line(body));
        if !typed || text.is_empty() {
            return;
        }
        let full_text = full_command.unwrap_or_else(|| clean_multiline(body, FULL_ASK_CHARS));
        self.relay_reply_buf.clear();
        self.timeline.facts.asks += 1;
        self.timeline.entries.push(Entry::Ask(Ask::new(at, text, full_text, peer)));
        self.dirty = true;
    }

    fn record_tool_use_common(&mut self, ask: Option<usize>, id: Option<&str>, name: &str, input: &Value) {
        self.record_tool_call(ask);
        for path in tool_files_touched(name, input) {
            self.record_file(ask, &path);
        }
        let shell = is_shell_tool(name);
        let made = if name.ends_with("save_issue") || name.ends_with("create_issue") {
            if input.get("id").is_some_and(|v| !v.is_null()) {
                None
            } else {
                Some((MadeKind::Issue, input["title"].as_str().map(|t| clean(t, ASK_CHARS)), true))
            }
        } else if shell {
            shell_command(input).and_then(|cmd| gh_create(cmd).map(|kind| (kind, flag_title(cmd), false)))
        } else {
            None
        };
        if let Some(id) = id
            && (made.is_some() || shell)
        {
            if let Some(pos) = self.pending.iter().position(|(k, _)| k == id) {
                self.pending.remove(pos);
            }
            if self.pending.len() >= MAX_PENDING {
                self.pending.pop_front();
            }
            self.pending.push_back((id.to_owned(), Pending { made, shell, ask }));
        }
    }

    fn record_tool_result_common(&mut self, id: &str, output: &str, is_error: bool, at: Option<i64>) {
        let Some(pending) = self.pending.iter().position(|(k, _)| k == id).and_then(|pos| self.pending.remove(pos)).map(|(_, p)| p) else {
            if is_error {
                let ask = self.last_ask_index();
                self.record_error(ask);
                self.update_duration(ask, at);
            }
            return;
        };
        self.update_duration(pending.ask, at);
        if is_error {
            self.record_error(pending.ask);
            return;
        }
        if pending.shell {
            self.record_commits_from_output(pending.ask, output);
        }
        let Some((kind, title, tracker)) = pending.made else { return };
        let references: Vec<String> = if tracker {
            tracker_ref(output).into_iter().collect()
        } else {
            output.lines().map(str::trim).filter(|l| github_url(l, kind)).map(str::to_owned).collect()
        };
        if kind == MadeKind::PullRequest {
            for reference in &references {
                if !self.timeline.facts.prs.contains(reference) {
                    self.timeline.facts.prs.push(reference.clone());
                    self.dirty = true;
                }
            }
        }
        let Some(Entry::Ask(ask)) = pending.ask.and_then(|i| self.timeline.entries.get_mut(i)) else { return };
        for reference in references {
            if !ask.made.iter().any(|m| m.reference == reference) {
                ask.made.push(Made { kind, reference, title: title.clone() });
                self.dirty = true;
            }
        }
    }

    // ---- Claude Code ------------------------------------------------------------------------

    fn line_claude(&mut self, line: &[u8]) {
        // Zero-DOM borrowed header peek: skips full `serde_json::Value` allocation for
        // `isSidechain: true` rows and ignored types (`progress`, `file-history-snapshot`, etc.)
        // while still updating session `started_ms`/`last_ms`/`cwd`/`branch`.
        #[derive(serde::Deserialize)]
        struct RowPeek<'a> {
            #[serde(rename = "isSidechain")]
            is_sidechain: Option<bool>,
            #[serde(rename = "type", borrow)]
            typ: Option<std::borrow::Cow<'a, str>>,
            #[serde(borrow)]
            subtype: Option<std::borrow::Cow<'a, str>>,
            #[serde(borrow)]
            timestamp: Option<std::borrow::Cow<'a, str>>,
            #[serde(borrow)]
            cwd: Option<std::borrow::Cow<'a, str>>,
            #[serde(rename = "gitBranch", borrow)]
            git_branch: Option<std::borrow::Cow<'a, str>>,
        }
        let Ok(peek) = serde_json::from_slice::<RowPeek<'_>>(line) else { return };
        if peek.is_sidechain == Some(true) {
            return;
        }
        let at = peek.timestamp.as_deref().and_then(iso_ms);
        self.touch_time(at);
        self.set_cwd_branch(peek.cwd.as_deref(), peek.git_branch.as_deref());
        match peek.typ.as_deref() {
            Some("system") if peek.subtype.as_deref() == Some("compact_boundary") => {
                self.push_compacted(at);
                return;
            }
            Some("pr-link" | "assistant" | "user" | "attachment") => {}
            _ => return,
        }
        let Ok(row) = serde_json::from_slice::<Value>(line) else { return };
        match peek.typ.as_deref() {
            Some("pr-link") => {
                if let Some(url) = row.get("prUrl").and_then(Value::as_str)
                    && github_url(url, MadeKind::PullRequest)
                    && !self.timeline.facts.prs.iter().any(|p| p == url)
                {
                    self.timeline.facts.prs.push(url.to_owned());
                    self.dirty = true;
                }
            }
            Some("assistant") => self.claude_assistant(&row, at),
            Some("user") => self.claude_user(&row, at),
            Some("attachment") => {
                let a = &row["attachment"];
                if a["type"] == "queued_command"
                    && a["commandMode"] == "prompt"
                    && let Some(text) = a.get("prompt").map(typed_text)
                {
                    let origin = a.get("origin").and_then(|o| o.get("kind")).and_then(Value::as_str);
                    self.push_ask(&text, origin, a["isMeta"] == true, at);
                }
            }
            _ => {}
        }
    }

    fn claude_assistant(&mut self, row: &Value, at: Option<i64>) {
        if let Some(model) = row.pointer("/message/model").and_then(Value::as_str) {
            self.set_model(Some(model));
        }
        let ask = self.last_ask_index();
        self.update_duration(ask, at);
        let Some(parts) = row.pointer("/message/content").and_then(Value::as_array) else { return };
        for part in parts {
            match part["type"].as_str() {
                Some("text") => {
                    if let Some(t) = part["text"].as_str() {
                        self.add_message(ask, t);
                    }
                }
                Some("tool_use") => {
                    let Some(name) = part["name"].as_str() else { continue };
                    let id = part["id"].as_str();
                    self.record_tool_use_common(ask, id, name, &part["input"]);
                }
                _ => {}
            }
        }
    }

    fn claude_user(&mut self, row: &Value, at: Option<i64>) {
        let content = row.pointer("/message/content").unwrap_or(&Value::Null);
        if let Some(parts) = content.as_array()
            && parts.iter().any(|p| p["type"] == "tool_result")
        {
            for part in parts.iter().filter(|p| p["type"] == "tool_result") {
                let Some(id) = part["tool_use_id"].as_str() else { continue };
                let is_error = part["is_error"] == true;
                let output = {
                    let text = text_of(&part["content"]);
                    if text.trim().is_empty() {
                        row.get("toolUseResult").map(stored_text).unwrap_or_default()
                    } else {
                        text
                    }
                };
                self.record_tool_result_common(id, &output, is_error, at);
            }
            return;
        }
        let origin = row.get("origin").and_then(|o| o.get("kind")).and_then(Value::as_str);
        self.push_ask(&typed_text(content), origin, row["isMeta"] == true, at);
    }

    // ---- Pi ---------------------------------------------------------------------------------

    fn line_pi(&mut self, line: &[u8]) {
        let Ok(row) = serde_json::from_slice::<Value>(line) else { return };
        let at = row.get("timestamp").and_then(json_ms);
        self.touch_time(at);
        match row["type"].as_str() {
            Some("session") => {
                self.set_cwd_branch(row["cwd"].as_str(), row["branch"].as_str());
            }
            Some("model_change") => {
                self.set_model(row["modelId"].as_str().or_else(|| row["model"].as_str()));
            }
            Some("compaction") => {
                self.push_compacted(at);
            }
            Some("message") => {
                let msg = &row["message"];
                let role = msg["role"].as_str().unwrap_or_default();
                let content = &msg["content"];
                match role {
                    "user" => {
                        self.push_ask(&typed_text(content), None, false, at);
                    }
                    "assistant" => {
                        self.set_model(msg["model"].as_str().or_else(|| msg["modelId"].as_str()));
                        let ask = self.last_ask_index();
                        self.update_duration(ask, at);
                        if let Some(parts) = content.as_array() {
                            for part in parts {
                                match part["type"].as_str() {
                                    Some("text") => {
                                        if let Some(t) = part["text"].as_str() {
                                            self.add_message(ask, t);
                                        }
                                    }
                                    Some("toolCall" | "tool_use") => {
                                        let Some(name) = part["name"].as_str() else { continue };
                                        let id = part["id"].as_str();
                                        let args = if part.get("arguments").is_some() { &part["arguments"] } else { &part["input"] };
                                        self.record_tool_use_common(ask, id, name, args);
                                    }
                                    _ => {}
                                }
                            }
                        } else if let Some(s) = content.as_str() {
                            self.add_message(ask, s);
                        }
                    }
                    "toolResult" | "tool_result" => {
                        let id = msg["toolCallId"].as_str().or_else(|| msg["tool_use_id"].as_str()).unwrap_or_default();
                        let is_error = msg["isError"] == true || msg["is_error"] == true;
                        let output = text_of(content);
                        if !id.is_empty() {
                            self.record_tool_result_common(id, &output, is_error, at);
                        } else if is_error {
                            let ask = self.last_ask_index();
                            self.record_error(ask);
                            self.update_duration(ask, at);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    // ---- Antigravity (agy) ------------------------------------------------------------------

    fn line_antigravity(&mut self, line: &[u8]) {
        let Ok(row) = serde_json::from_slice::<Value>(line) else { return };
        let at = row
            .get("timestamp")
            .or_else(|| row.get("created_at"))
            .or_else(|| row.get("ts"))
            .and_then(json_ms);
        self.touch_time(at);
        self.set_cwd_branch(row["cwd"].as_str(), row["branch"].as_str());
        self.set_model(row["model"].as_str().or_else(|| row.pointer("/message/model").and_then(Value::as_str)));

        let typ = row["type"].as_str().unwrap_or_default();
        let role = row["role"].as_str().or_else(|| row.pointer("/message/role").and_then(Value::as_str)).unwrap_or_default();

        if typ == "compaction" || typ == "compact_boundary" {
            self.push_compacted(at);
            return;
        }
        if matches!(typ, "tool_call" | "function_call") {
            let ask = self.last_ask_index();
            let name = row["name"].as_str().or_else(|| row["tool_name"].as_str()).unwrap_or_default();
            let id = row["id"].as_str().or_else(|| row["call_id"].as_str());
            let args_val = parse_maybe_json(row.get("arguments").or_else(|| row.get("args")).or_else(|| row.get("input")));
            self.record_tool_use_common(ask, id, name, &args_val);
            return;
        }
        if matches!(typ, "tool_result" | "function_response") {
            let id = row["call_id"].as_str().or_else(|| row["id"].as_str()).or_else(|| row["tool_use_id"].as_str()).unwrap_or_default();
            let is_error = row["is_error"] == true || row["error"].is_string() || row["exit_code"].as_i64().is_some_and(|c| c != 0);
            let output = text_of(row.get("output").or_else(|| row.get("content")).or_else(|| row.get("result")).unwrap_or(&Value::Null));
            if !id.is_empty() {
                self.record_tool_result_common(id, &output, is_error, at);
            } else if is_error {
                let ask = self.last_ask_index();
                self.record_error(ask);
                self.update_duration(ask, at);
            }
            return;
        }

        let is_user = matches!(typ, "user" | "user_message" | "USER_INPUT") || role == "user";
        let is_assistant = matches!(typ, "assistant" | "assistant_message" | "MODEL_RESPONSE") || matches!(role, "assistant" | "model");
        let content_val = row
            .get("content")
            .or_else(|| row.get("text"))
            .or_else(|| row.pointer("/message/content"))
            .unwrap_or(&Value::Null);

        if is_user {
            let raw = typed_text(content_val);
            if self.timeline.facts.cwd.is_none()
                && let Some(ws) = extract_agy_workspace(&raw)
            {
                self.set_cwd_branch(Some(&ws), None);
            }
            let stripped = strip_agy_wrappers(&raw);
            if !stripped.trim().is_empty() {
                self.push_ask(&stripped, None, false, at);
            }
        } else if is_assistant {
            let ask = self.last_ask_index();
            self.update_duration(ask, at);
            let text = text_of(content_val);
            if !text.trim().is_empty() {
                self.add_message(ask, &text);
            }
            if let Some(parts) = content_val.as_array() {
                for part in parts {
                    if matches!(part["type"].as_str(), Some("tool_use" | "tool_call" | "function_call")) {
                        let Some(name) = part["name"].as_str() else { continue };
                        let id = part["id"].as_str().or_else(|| part["call_id"].as_str());
                        let args_val = parse_maybe_json(part.get("input").or_else(|| part.get("arguments")).or_else(|| part.get("args")));
                        self.record_tool_use_common(ask, id, name, &args_val);
                    }
                }
            }
            if let Some(calls) = row.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    let Some(name) = call["name"].as_str().or_else(|| call.pointer("/function/name").and_then(Value::as_str)) else { continue };
                    let id = call["id"].as_str().or_else(|| call["call_id"].as_str());
                    let args_val = parse_maybe_json(
                        call.get("arguments")
                            .or_else(|| call.get("args"))
                            .or_else(|| call.get("input"))
                            .or_else(|| call.pointer("/function/arguments")),
                    );
                    self.record_tool_use_common(ask, id, name, &args_val);
                }
            }
        }
    }

    // ---- Codex ------------------------------------------------------------------------------

    fn line_codex(&mut self, line: &[u8]) {
        let Ok(row) = serde_json::from_slice::<Value>(line) else { return };
        let at = row.get("timestamp").and_then(json_ms);
        self.touch_time(at);
        let payload = &row["payload"];
        match row["type"].as_str() {
            Some("session_meta") => {
                let branch = payload.pointer("/git/branch").and_then(Value::as_str);
                self.set_cwd_branch(payload["cwd"].as_str(), branch);
                self.set_model(payload["model"].as_str());
            }
            Some("turn_context") => {
                self.set_cwd_branch(payload["cwd"].as_str(), None);
                self.set_model(payload["model"].as_str());
            }
            Some("compacted") => {
                self.push_compacted(at);
            }
            Some("event_msg") => match payload["type"].as_str() {
                Some("user_message") => {
                    if let Some(msg) = payload["message"].as_str() {
                        let trimmed = msg.trim();
                        if !trimmed.is_empty() && !self.is_dup_codex_prompt(trimmed, at) {
                            self.last_codex_prompt = Some((trimmed.to_owned(), at));
                            self.push_ask(trimmed, None, false, at);
                        }
                    }
                }
                Some("agent_message") => {
                    let ask = self.last_ask_index();
                    self.update_duration(ask, at);
                    if let Some(msg) = payload["message"].as_str() {
                        self.add_codex_message(ask, msg);
                    }
                }
                Some("context_compacted" | "compacted") => {
                    self.push_compacted(at);
                }
                _ => {}
            },
            Some("response_item") => match payload["type"].as_str() {
                Some("message") => {
                    let role = payload["role"].as_str().unwrap_or_default();
                    let text = typed_text(&payload["content"]);
                    match role {
                        "user" => {
                            let trimmed = text.trim();
                            if !trimmed.is_empty() && !injected(trimmed) && !self.is_dup_codex_prompt(trimmed, at) {
                                self.last_codex_prompt = Some((trimmed.to_owned(), at));
                                self.push_ask(trimmed, None, false, at);
                            }
                        }
                        "assistant" => {
                            let ask = self.last_ask_index();
                            self.update_duration(ask, at);
                            self.add_codex_message(ask, &text);
                        }
                        _ => {}
                    }
                }
                Some("function_call" | "custom_tool_call") => {
                    let ask = self.last_ask_index();
                    let name = payload["name"].as_str().unwrap_or_default();
                    let id = payload["call_id"].as_str().or_else(|| payload["id"].as_str());
                    let raw_args = payload.get("arguments").or_else(|| payload.get("input"));
                    let args_val = parse_maybe_json(raw_args);
                    if name == "apply_patch"
                        && let Some(patch_text) = raw_args.and_then(Value::as_str)
                    {
                        for p in patch_files(patch_text) {
                            self.record_file(ask, &p);
                        }
                    }
                    self.record_tool_use_common(ask, id, name, &args_val);
                }
                Some("function_call_output" | "custom_tool_call_output") => {
                    let id = payload["call_id"].as_str().or_else(|| payload["id"].as_str()).unwrap_or_default();
                    let output = text_of(&payload["output"]);
                    let is_error = payload["is_error"] == true || codex_output_is_error(&output);
                    if !id.is_empty() {
                        self.record_tool_result_common(id, &output, is_error, at);
                    } else if is_error {
                        let ask = self.last_ask_index();
                        self.record_error(ask);
                        self.update_duration(ask, at);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// Codex writes each agent message twice, as an event and as a response item: the second is skipped.
    fn add_codex_message(&mut self, ask_idx: Option<usize>, text: &str) {
        let Some(idx) = ask_idx else { return };
        let trimmed = text.trim();
        if self.last_codex_reply.as_ref().is_some_and(|(i, t)| *i == idx && t == trimmed) {
            return;
        }
        self.last_codex_reply = Some((idx, trimmed.to_owned()));
        self.add_message(ask_idx, text);
    }

    fn is_dup_codex_prompt(&self, text: &str, at: Option<i64>) -> bool {
        let Some((prev, prev_at)) = &self.last_codex_prompt else { return false };
        if prev != text {
            return false;
        }
        match (at, *prev_at) {
            (Some(a), Some(b)) => a.abs_diff(b) <= 5_000,
            _ => true,
        }
    }

    // ---- Astrolabe Relay --------------------------------------------------------------------

    fn line_relay(&mut self, line: &[u8]) {
        let Ok(row) = serde_json::from_slice::<Value>(line) else { return };
        let session_id = row
            .get("sessionId")
            .or_else(|| row.get("session_id"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if let Some(want) = self.source.relay_session_id.as_deref()
            && session_id != want
        {
            return;
        }
        let at = row
            .get("tsMs")
            .or_else(|| row.get("ts_ms"))
            .or_else(|| row.get("timestamp"))
            .and_then(json_ms);
        self.touch_time(at);
        let ev = &row["event"];
        let parent_tool = ev
            .get("parentToolUseId")
            .or_else(|| ev.get("parent_tool_use_id"))
            .and_then(Value::as_str)
            .is_some();
        match ev["type"].as_str() {
            Some("session.state") => {
                self.set_cwd_branch(ev["cwd"].as_str(), ev["branch"].as_str());
                self.set_model(ev["model"].as_str());
            }
            Some("session.capabilities" | "usage.update") => {
                self.set_model(ev["model"].as_str());
            }
            Some("user.message") if !parent_tool => {
                if let Some(text) = ev["text"].as_str() {
                    self.push_ask(text, None, false, at);
                }
            }
            Some("turn.delta") if !parent_tool => {
                let channel = ev.get("kind").or_else(|| ev.get("channel")).and_then(Value::as_str).unwrap_or("text");
                if channel == "text"
                    && let Some(delta) = ev.get("delta").or_else(|| ev.get("text")).and_then(Value::as_str)
                {
                    let used = self.relay_reply_buf.chars().count();
                    let cap = REPLY_SUMMARY_CHARS * 2;
                    let mut appended = false;
                    if used < cap {
                        let end = delta.char_indices().nth(cap - used).map_or(delta.len(), |(idx, _)| idx);
                        if end > 0 {
                            self.relay_reply_buf.push_str(&delta[..end]);
                            appended = true;
                        }
                    }
                    let ask = self.last_ask_index();
                    self.update_duration(ask, at);
                    // Kept as streamed: a chunk's own spaces and newlines are part of the reply.
                    let streamed: String = delta.chars().filter(|c| *c == '\n' || !hidden(*c)).collect();
                    // `messageId` can't say where a message ends: Claude Code's is new on every chunk.
                    if !streamed.is_empty() {
                        let before = if std::mem::take(&mut self.relay_new_part) { "\n\n" } else { "" };
                        self.add_reply(ask, before, &streamed);
                    }
                    if appended {
                        let buf = self.relay_reply_buf.clone();
                        self.set_reply_summary(ask, &buf);
                    }
                }
            }
            Some("turn.summary") => {
                let ask = self.last_ask_index();
                if let Some(summary) = ev["summary"].as_str() {
                    self.set_reply_summary(ask, summary);
                }
                if let Some(files) = ev.get("filesChanged").or_else(|| ev.get("files_changed")).and_then(Value::as_array) {
                    for f in files.iter().filter_map(Value::as_str) {
                        self.record_file(ask, f);
                    }
                }
            }
            Some("block.start") if !parent_tool && ev["kind"] == "text" => self.relay_new_part = true,
            Some("tool.call") if !parent_tool => {
                self.relay_new_part = true;
                let ask = self.last_ask_index();
                let name = ev.get("name").or_else(|| ev.get("toolName")).or_else(|| ev.get("tool_name")).and_then(Value::as_str).unwrap_or_default();
                let id = ev.get("toolUseId").or_else(|| ev.get("tool_use_id")).or_else(|| ev.get("id")).and_then(Value::as_str);
                self.record_tool_use_common(ask, id, name, &ev["input"]);
            }
            Some("tool.result") if !parent_tool => {
                let id = ev.get("toolUseId").or_else(|| ev.get("tool_use_id")).or_else(|| ev.get("id")).and_then(Value::as_str).unwrap_or_default();
                let is_error = ev.get("isError").or_else(|| ev.get("is_error")).and_then(Value::as_bool).unwrap_or(false);
                let output = ev["output"].as_str().unwrap_or_default();
                if !id.is_empty() {
                    self.record_tool_result_common(id, output, is_error, at);
                } else if is_error {
                    let ask = self.last_ask_index();
                    self.record_error(ask);
                }
            }
            Some("turn.end") if !parent_tool => {
                let ask = self.last_ask_index();
                if let Some(dur) = ev.get("durationMs").or_else(|| ev.get("duration_ms")).and_then(Value::as_i64).filter(|&d| d >= 0)
                    && let Some(idx) = ask
                    && let Some(Entry::Ask(a)) = self.timeline.entries.get_mut(idx)
                {
                    a.duration_ms = Some(dur);
                    self.dirty = true;
                }
                if ev.get("isError").or_else(|| ev.get("is_error")).and_then(Value::as_bool).unwrap_or(false) {
                    self.record_error(ask);
                }
                self.relay_reply_buf.clear();
            }
            Some("system.notice") => {
                if ev["subtype"].as_str().is_some_and(|s| s.contains("compact")) {
                    self.push_compacted(at);
                }
            }
            _ => {}
        }
    }
}

// ---- Source resolution ----------------------------------------------------------------------

/// The transcript a terminal's `transcript_path` label names, if it looks like
/// a Claude Code transcript: absolute, `.../projects/<folder>/<uuid>.jsonl`, with no `..`.
/// Kept backward-compatible; multi-harness callers should use [`resolve_source`].
pub fn transcript_from_label(label: &str) -> Option<PathBuf> {
    let path = Path::new(label.trim());
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let stem = path.file_name()?.to_str()?.strip_suffix(".jsonl")?;
    if !is_uuid(stem) {
        return None;
    }
    let folder = path.parent()?;
    folder.file_name()?;
    (folder.parent()?.file_name()? == "projects").then(|| path.to_path_buf())
}

/// Resolves a transcript path or source spec (`relay:<id>`, `agy:<uuid>`,
/// `auto:<harness>:<cwd>`) against the system's standard harness roots.
pub fn resolve_source(spec: &str) -> Option<ResolvedSource> {
    resolve_source_with_roots(spec, &SourceRoots::system())
}

/// Resolves a source spec using explicit `roots` (used by [`resolve_source`] and tests).
pub fn resolve_source_with_roots(spec: &str, roots: &SourceRoots) -> Option<ResolvedSource> {
    let spec = spec.trim();
    if spec.is_empty() || spec.chars().any(hidden) {
        return None;
    }
    if let Some(id) = spec.strip_prefix("relay:") {
        return resolve_relay(id, roots);
    }
    if let Some(id) = spec.strip_prefix("agy:") {
        if !is_uuid(id) {
            return None;
        }
        let home = roots.home.as_ref()?;
        let uuid = id.to_ascii_lowercase();
        let path = home.join(".gemini/antigravity-cli/brain").join(&uuid).join(".system_generated/logs/transcript.jsonl");
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return None;
        }
        return Some(ResolvedSource {
            kind: SourceKind::Antigravity,
            path,
            relay_session_id: None,
            session_key: uuid,
            auto_discovered: false,
        });
    }
    if let Some(rest) = spec.strip_prefix("auto:") {
        return resolve_auto(rest, roots);
    }
    classify_transcript_path(spec)
}

/// Validates an absolute path against recognized harness transcript directory shapes.
fn classify_transcript_path(spec: &str) -> Option<ResolvedSource> {
    let path = Path::new(spec);
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let file_name = path.file_name()?.to_str()?;

    // Antigravity: .../antigravity-cli/brain/<uuid>/.system_generated/logs/transcript.jsonl
    if file_name == "transcript.jsonl"
        && let Some(logs) = path.parent()
        && logs.file_name().and_then(|n| n.to_str()) == Some("logs")
        && let Some(sysgen) = logs.parent()
        && sysgen.file_name().and_then(|n| n.to_str()) == Some(".system_generated")
        && let Some(uuid_dir) = sysgen.parent()
        && let Some(uuid) = uuid_dir.file_name().and_then(|n| n.to_str())
        && is_uuid(uuid)
        && let Some(brain) = uuid_dir.parent()
        && brain.file_name().and_then(|n| n.to_str()) == Some("brain")
        && let Some(cli) = brain.parent()
        && cli.file_name().and_then(|n| n.to_str()) == Some("antigravity-cli")
    {
        return Some(ResolvedSource {
            kind: SourceKind::Antigravity,
            path: path.to_path_buf(),
            relay_session_id: None,
            session_key: uuid.to_ascii_lowercase(),
            auto_discovered: false,
        });
    }

    let stem = file_name.strip_suffix(".jsonl")?;

    // Codex: .../.codex/sessions/YYYY/MM/DD/rollout-*.jsonl
    if let Some(rest) = stem.strip_prefix("rollout-")
        && !rest.is_empty()
        && is_safe_filename_stem(stem)
        && let Some(day_dir) = path.parent()
        && let Some(day) = day_dir.file_name().and_then(|n| n.to_str())
        && is_digits_in(day, 2, 1..=31)
        && let Some(month_dir) = day_dir.parent()
        && let Some(month) = month_dir.file_name().and_then(|n| n.to_str())
        && is_digits_in(month, 2, 1..=12)
        && let Some(year_dir) = month_dir.parent()
        && let Some(year) = year_dir.file_name().and_then(|n| n.to_str())
        && is_digits_in(year, 4, 1970..=2999)
        && let Some(sessions_dir) = year_dir.parent()
        && sessions_dir.file_name().and_then(|n| n.to_str()) == Some("sessions")
        && let Some(codex_dir) = sessions_dir.parent()
        && codex_dir.file_name().and_then(|n| n.to_str()) == Some(".codex")
    {
        return Some(ResolvedSource {
            kind: SourceKind::Codex,
            path: path.to_path_buf(),
            relay_session_id: None,
            session_key: sanitize_key(stem),
            auto_discovered: false,
        });
    }

    // Pi: .../.pi/agent/sessions/<folder>/<ts>_<uuid>.jsonl (or <uuid>.jsonl)
    if let Some(uuid) = pi_session_uuid(stem)
        && let Some(folder) = path.parent()
        && folder.file_name().is_some()
        && let Some(sessions_dir) = folder.parent()
        && sessions_dir.file_name().and_then(|n| n.to_str()) == Some("sessions")
        && let Some(agent_dir) = sessions_dir.parent()
        && agent_dir.file_name().and_then(|n| n.to_str()) == Some("agent")
        && let Some(pi_dir) = agent_dir.parent()
        && pi_dir.file_name().and_then(|n| n.to_str()) == Some(".pi")
    {
        return Some(ResolvedSource {
            kind: SourceKind::Pi,
            path: path.to_path_buf(),
            relay_session_id: None,
            session_key: uuid.to_ascii_lowercase(),
            auto_discovered: false,
        });
    }

    // Claude Code: .../projects/<folder>/<uuid>.jsonl
    if is_uuid(stem)
        && let Some(folder) = path.parent()
        && folder.file_name().is_some()
        && let Some(projects) = folder.parent()
        && projects.file_name().and_then(|n| n.to_str()) == Some("projects")
    {
        return Some(ResolvedSource {
            kind: SourceKind::ClaudeCode,
            path: path.to_path_buf(),
            relay_session_id: None,
            session_key: stem.to_ascii_lowercase(),
            auto_discovered: false,
        });
    }

    None
}

fn resolve_relay(id: &str, roots: &SourceRoots) -> Option<ResolvedSource> {
    if !is_relay_session_id(id) {
        return None;
    }
    let state_dir = roots.relay_state_dir.as_ref()?;
    let session_key = format!("relay_{id}");

    // Try following `sessions.json` to the underlying harness transcript when it exists and validates.
    if let Some(sessions) = read_relay_sessions(state_dir)
        && let Some(entry) = sessions.iter().find(|v| v["sessionId"].as_str() == Some(id))
    {
        if let Some(sf) = entry["sessionFile"].as_str()
            && let Some(mut resolved) = classify_transcript_path(sf)
            && is_regular_file(&resolved.path)
        {
            resolved.session_key = session_key;
            return Some(resolved);
        }
        if let Some(hid) = entry["harnessSessionId"].as_str()
            && is_uuid(hid)
            && let Some(home) = roots.home.as_ref()
            && let Some(path) = find_claude_uuid(home, hid)
        {
            return Some(ResolvedSource {
                kind: SourceKind::ClaudeCode,
                path,
                relay_session_id: None,
                session_key,
                auto_discovered: false,
            });
        }
    }

    Some(ResolvedSource {
        kind: SourceKind::Relay,
        path: state_dir.join("events.jsonl"),
        relay_session_id: Some(id.to_owned()),
        session_key,
        auto_discovered: false,
    })
}

fn resolve_auto(rest: &str, roots: &SourceRoots) -> Option<ResolvedSource> {
    let (harness_raw, cwd_raw) = rest.split_once(':')?;
    let kind = match harness_raw.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" | "claude_code" => SourceKind::ClaudeCode,
        "pi" => SourceKind::Pi,
        "antigravity" | "agy" => SourceKind::Antigravity,
        "codex" => SourceKind::Codex,
        "relay" => SourceKind::Relay,
        _ => return None,
    };
    let cwd = cwd_raw.trim();
    let cwd_path = Path::new(cwd);
    if cwd.is_empty() || !cwd_path.is_absolute() || cwd_path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let cwd_norm = normalize_cwd(cwd);
    let key = auto_session_key(kind, cwd);

    let found = match kind {
        SourceKind::ClaudeCode => roots.home.as_deref().and_then(|h| find_auto_claude(h, &cwd_norm)),
        SourceKind::Pi => roots.home.as_deref().and_then(|h| find_auto_pi(h, &cwd_norm)),
        SourceKind::Antigravity => roots.home.as_deref().and_then(|h| find_auto_agy(h, &cwd_norm)),
        SourceKind::Codex => roots.home.as_deref().and_then(|h| find_auto_codex(h, &cwd_norm)),
        SourceKind::Relay => roots.relay_state_dir.as_deref().and_then(|s| find_auto_relay(s, &cwd_norm, roots)),
    }?;
    Some(ResolvedSource {
        session_key: key,
        auto_discovered: true,
        ..found
    })
}

/// Deterministic key shared with `defaults/mods/astrolabe-timeline/timeline.js`.
/// Uses two 32-bit FNV-1a hashes so JS matches with plain `Math.imul`.
pub fn auto_session_key(kind: SourceKind, cwd: &str) -> String {
    let input = format!("{}:{}", kind.slug(), normalize_cwd(cwd));
    let (h1, h2) = dual_hash32(input.as_bytes());
    format!("auto_{}_{h1:08x}{h2:08x}", kind.slug())
}

fn dual_hash32(bytes: &[u8]) -> (u32, u32) {
    let mut h1: u32 = 0x811c_9dc5;
    let mut h2: u32 = 0x050c_5d1f;
    for &b in bytes {
        h1 ^= u32::from(b);
        h1 = h1.wrapping_mul(0x0100_0193);
        h2 ^= u32::from(b.wrapping_add(0x9e));
        h2 = h2.wrapping_mul(0x0100_0193);
    }
    (h1, h2)
}

fn normalize_cwd(cwd: &str) -> String {
    let trimmed = cwd.trim();
    if trimmed == "/" {
        "/".to_owned()
    } else {
        trimmed.trim_end_matches('/').to_owned()
    }
}

fn read_relay_sessions(state_dir: &Path) -> Option<Vec<Value>> {
    let path = state_dir.join("sessions.json");
    let file = open_regular(&path).ok()?;
    let mut raw = String::new();
    file.take(REGISTRY_MAX_BYTES).read_to_string(&mut raw).ok()?;
    let doc: Value = serde_json::from_str(&raw).ok()?;
    match doc.get("sessions") {
        Some(Value::Array(arr)) => Some(arr.clone()),
        Some(Value::Object(map)) => Some(
            map.iter()
                .map(|(k, v)| {
                    let mut row = v.clone();
                    if let Value::Object(ref mut obj) = row {
                        obj.entry("sessionId".to_owned()).or_insert_with(|| Value::String(k.clone()));
                    }
                    row
                })
                .collect(),
        ),
        _ => None,
    }
}

fn find_claude_uuid(home: &Path, uuid: &str) -> Option<PathBuf> {
    let root = home.join(".claude/projects");
    let mut scanned = 0usize;
    for entry in fs::read_dir(&root).ok()?.flatten() {
        scanned += 1;
        if scanned > MAX_SCAN_ENTRIES {
            break;
        }
        let candidate = entry.path().join(format!("{uuid}.jsonl"));
        if is_regular_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn find_auto_claude(home: &Path, cwd_norm: &str) -> Option<ResolvedSource> {
    let root = home.join(".claude/projects");
    let encoded: String = cwd_norm.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let encoded_alt = cwd_norm.replace('/', "-");
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut dirs: Vec<PathBuf> = Vec::new();
    for candidate_dir in [root.join(&encoded), root.join(&encoded_alt)] {
        if candidate_dir.is_dir() && !dirs.contains(&candidate_dir) {
            dirs.push(candidate_dir);
        }
    }
    if dirs.is_empty() {
        let mut scanned = 0usize;
        for entry in fs::read_dir(&root).ok()?.flatten() {
            scanned += 1;
            if scanned > MAX_SCAN_ENTRIES {
                break;
            }
            if entry.file_type().ok().is_some_and(|ft| ft.is_dir()) {
                dirs.push(entry.path());
            }
        }
    }
    let mut scanned_files = 0usize;
    'outer: for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            scanned_files += 1;
            if scanned_files > MAX_SCAN_ENTRIES {
                break 'outer;
            }
            let path = entry.path();
            if !entry.file_type().ok().is_some_and(|ft| ft.is_file()) {
                continue;
            }
            let Some(stem) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".jsonl")) else { continue };
            if !is_uuid(stem) {
                continue;
            }
            let matches_dir = dir.file_name().and_then(|n| n.to_str()).is_some_and(|n| n == encoded || n == encoded_alt);
            if !matches_dir && !peek_matches_cwd(&path, cwd_norm) {
                continue;
            }
            let mtime = entry.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(t, _)| mtime > *t) {
                best = Some((mtime, path));
            }
        }
    }
    best.map(|(_, path)| ResolvedSource {
        kind: SourceKind::ClaudeCode,
        path,
        relay_session_id: None,
        session_key: String::new(),
        auto_discovered: true,
    })
}

fn find_auto_pi(home: &Path, cwd_norm: &str) -> Option<ResolvedSource> {
    let root = home.join(".pi/agent/sessions");
    let encoded = format!("--{}--", cwd_norm.trim_matches('/').replace('/', "-"));
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut dirs: Vec<PathBuf> = Vec::new();
    let exact = root.join(&encoded);
    if exact.is_dir() {
        dirs.push(exact);
    } else {
        let mut scanned = 0usize;
        for entry in fs::read_dir(&root).ok()?.flatten() {
            scanned += 1;
            if scanned > MAX_SCAN_ENTRIES {
                break;
            }
            if entry.file_type().ok().is_some_and(|ft| ft.is_dir()) {
                dirs.push(entry.path());
            }
        }
    }
    let mut scanned_files = 0usize;
    'outer: for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            scanned_files += 1;
            if scanned_files > MAX_SCAN_ENTRIES {
                break 'outer;
            }
            let path = entry.path();
            if !entry.file_type().ok().is_some_and(|ft| ft.is_file()) {
                continue;
            }
            let Some(stem) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".jsonl")) else { continue };
            if pi_session_uuid(stem).is_none() {
                continue;
            }
            let matches_dir = dir.file_name().and_then(|n| n.to_str()) == Some(encoded.as_str());
            if !matches_dir && !peek_matches_cwd(&path, cwd_norm) {
                continue;
            }
            let mtime = entry.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(t, _)| mtime > *t) {
                best = Some((mtime, path));
            }
        }
    }
    best.map(|(_, path)| ResolvedSource {
        kind: SourceKind::Pi,
        path,
        relay_session_id: None,
        session_key: String::new(),
        auto_discovered: true,
    })
}

fn find_auto_codex(home: &Path, cwd_norm: &str) -> Option<ResolvedSource> {
    let root = home.join(".codex/sessions");
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut scanned = 0usize;
    let mut years = sorted_subdirs_desc(&root);
    years.truncate(16);
    'outer: for year in years {
        scanned += 1;
        if scanned > MAX_SCAN_ENTRIES {
            break 'outer;
        }
        for month in sorted_subdirs_desc(&year) {
            scanned += 1;
            if scanned > MAX_SCAN_ENTRIES {
                break 'outer;
            }
            for day in sorted_subdirs_desc(&month) {
                scanned += 1;
                if scanned > MAX_SCAN_ENTRIES {
                    break 'outer;
                }
                let Ok(rd) = fs::read_dir(&day) else { continue };
                for entry in rd.flatten() {
                    scanned += 1;
                    if scanned > MAX_SCAN_ENTRIES {
                        break 'outer;
                    }
                    let path = entry.path();
                    if !entry.file_type().ok().is_some_and(|ft| ft.is_file()) {
                        continue;
                    }
                    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
                    if !name.starts_with("rollout-") || !name.ends_with(".jsonl") {
                        continue;
                    }
                    if !peek_matches_cwd(&path, cwd_norm) {
                        continue;
                    }
                    let mtime = entry.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                    if best.as_ref().is_none_or(|(t, _)| mtime > *t) {
                        best = Some((mtime, path));
                    }
                }
            }
        }
    }
    best.map(|(_, path)| ResolvedSource {
        kind: SourceKind::Codex,
        path,
        relay_session_id: None,
        session_key: String::new(),
        auto_discovered: true,
    })
}

fn find_auto_agy(home: &Path, cwd_norm: &str) -> Option<ResolvedSource> {
    let root = home.join(".gemini/antigravity-cli/brain");
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut scanned = 0usize;
    for entry in fs::read_dir(&root).ok()?.flatten() {
        scanned += 1;
        if scanned > MAX_SCAN_ENTRIES {
            break;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
        if !is_uuid(&name) {
            continue;
        }
        let path = entry.path().join(".system_generated/logs/transcript.jsonl");
        if !is_regular_file(&path) {
            continue;
        }
        if !peek_matches_cwd(&path, cwd_norm) {
            continue;
        }
        let mtime = fs::metadata(&path).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        if best.as_ref().is_none_or(|(t, _)| mtime > *t) {
            best = Some((mtime, path));
        }
    }
    best.map(|(_, path)| ResolvedSource {
        kind: SourceKind::Antigravity,
        path,
        relay_session_id: None,
        session_key: String::new(),
        auto_discovered: true,
    })
}

fn find_auto_relay(state_dir: &Path, cwd_norm: &str, roots: &SourceRoots) -> Option<ResolvedSource> {
    let sessions = read_relay_sessions(state_dir)?;
    let best = sessions
        .into_iter()
        .filter(|v| v["cwd"].as_str().is_some_and(|c| normalize_cwd(c) == cwd_norm))
        .filter_map(|v| {
            let id = v["sessionId"].as_str()?.to_owned();
            if !is_relay_session_id(&id) {
                return None;
            }
            let created = v["createdAtMs"].as_i64().unwrap_or(0);
            Some((created, id))
        })
        .max_by_key(|(ts, _)| *ts)?;
    resolve_relay(&best.1, roots)
}

fn sorted_subdirs_desc(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .take(MAX_SCAN_ENTRIES)
        .filter(|e| e.file_type().ok().is_some_and(|ft| ft.is_dir()))
        .map(|e| e.path())
        .collect();
    dirs.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    dirs
}

fn peek_matches_cwd(path: &Path, cwd_norm: &str) -> bool {
    let Ok(file) = open_regular(path) else { return false };
    let mut buf = Vec::new();
    if file.take(PEEK_BYTES).read_to_end(&mut buf).is_err() {
        return false;
    }
    let text = String::from_utf8_lossy(&buf);
    for line in text.lines().take(20) {
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            for candidate in [
                v.get("cwd").and_then(Value::as_str),
                v.pointer("/payload/cwd").and_then(Value::as_str),
            ]
            .into_iter()
            .flatten()
            {
                if normalize_cwd(candidate) == cwd_norm {
                    return true;
                }
            }
            if let Some(content) = v.get("content").or_else(|| v.pointer("/message/content")) {
                let raw = typed_text(content);
                if extract_agy_workspace(&raw).is_some_and(|ws| normalize_cwd(&ws) == cwd_norm) {
                    return true;
                }
            }
        }
    }
    false
}

// ---- Display helpers ------------------------------------------------------------------------

/// Context label for the facts bar: returns `branch` when set and not bare `"HEAD"`,
/// otherwise falls back to the basename of `cwd`.
pub fn context_label(branch: Option<&str>, cwd: Option<&str>) -> Option<String> {
    if let Some(b) = branch.map(str::trim).filter(|b| !b.is_empty() && *b != "HEAD") {
        return Some(b.to_owned());
    }
    cwd.and_then(basename)
}

/// Shortens model identifiers for the facts bar (strips provider prefixes, date stamps,
/// and `claude-` prefix, turning `claude-opus-4-6` into `opus-4.6`).
pub fn short_model(model: &str) -> String {
    let mut s = clean(model.trim(), 120);
    for prefix in ["anthropic/", "openai/", "google/", "vertex/", "bedrock/"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_owned();
            break;
        }
    }
    // Strip trailing `-YYYYMMDD` or `-YYYY-MM-DD` snapshot suffix without panicking on UTF-8.
    let bytes = s.as_bytes();
    if bytes.len() > 9 && bytes[bytes.len() - 9] == b'-' && bytes[bytes.len() - 8..].iter().all(u8::is_ascii_digit) {
        s.truncate(bytes.len() - 9);
    } else if bytes.len() > 11
        && bytes[bytes.len() - 11] == b'-'
        && bytes[bytes.len() - 10..bytes.len() - 6].iter().all(u8::is_ascii_digit)
        && bytes[bytes.len() - 6] == b'-'
        && bytes[bytes.len() - 5..bytes.len() - 3].iter().all(u8::is_ascii_digit)
        && bytes[bytes.len() - 3] == b'-'
        && bytes[bytes.len() - 2..].iter().all(u8::is_ascii_digit)
    {
        s.truncate(bytes.len() - 11);
    }
    if let Some(rest) = s.strip_prefix("claude-") {
        let parts: Vec<&str> = rest.split('-').collect();
        s = match parts.as_slice() {
            [family, major, minor]
                if (*family == "opus" || *family == "sonnet" || *family == "haiku")
                    && major.bytes().all(|b| b.is_ascii_digit())
                    && minor.bytes().all(|b| b.is_ascii_digit()) =>
            {
                format!("{family}-{major}.{minor}")
            }
            [major, minor, family]
                if (*family == "opus" || *family == "sonnet" || *family == "haiku")
                    && major.bytes().all(|b| b.is_ascii_digit())
                    && minor.bytes().all(|b| b.is_ascii_digit()) =>
            {
                format!("{family}-{major}.{minor}")
            }
            _ => rest.to_owned(),
        };
    }
    clean(&s, 32)
}

/// Formats a compact human duration (`45s`, `4m`, `1h 5m`) for turn outcomes.
pub fn format_duration(ms: i64) -> Option<String> {
    if ms < 1_000 {
        return None;
    }
    let total_secs = ms / 1_000;
    if total_secs < 60 {
        return Some(format!("{total_secs}s"));
    }
    let mins = total_secs / 60;
    if mins < 60 {
        return Some(format!("{mins}m"));
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    if rem_mins == 0 {
        Some(format!("{hours}h"))
    } else {
        Some(format!("{hours}h {rem_mins}m"))
    }
}

/// Builds a bounded, sanitized plain-text digest of `timeline` for the recap's stdin: every turn
/// in short, and the latest ones with their replies ([`Timeline::last_replies`]).
/// Always valid UTF-8 and at most `max_bytes` bytes.
pub fn build_digest(timeline: &Timeline, max_bytes: usize) -> String {
    if max_bytes == 0 {
        return String::new();
    }
    let facts = &timeline.facts;
    let mut header_parts = Vec::new();
    if let Some(h) = facts.harness {
        header_parts.push(format!("Harness: {}", h.label()));
    }
    if let Some(m) = facts.model.as_deref() {
        header_parts.push(format!("Model: {}", short_model(m)));
    }
    if let Some(ctx) = context_label(facts.branch.as_deref(), facts.cwd.as_deref()) {
        header_parts.push(format!("Context: {ctx}"));
    }
    header_parts.push(format!("Asks: {}", facts.asks));
    if facts.compactions > 0 {
        header_parts.push(format!("Compactions: {}", facts.compactions));
    }
    if facts.commits > 0 {
        header_parts.push(format!("Commits: {}", facts.commits));
    }
    if facts.files_touched > 0 {
        header_parts.push(format!("Files: {}", facts.files_touched));
    }
    if !facts.prs.is_empty() {
        header_parts.push(format!("PRs: {}", facts.prs.join(", ")));
    }
    let header = wide_at(&format!("Session Digest\n{}\n\n", header_parts.join(" | ")));
    let reply = |i: usize| timeline.last_replies.iter().find(|(at, _)| *at == i).map(|(_, r)| r.as_str());
    let blocks: Vec<String> = timeline.entries.iter().enumerate().map(|(i, e)| wide_at(&format_digest_entry(e, reply(i)))).collect();
    let full = format!("{header}{}", blocks.join("\n"));
    if full.len() <= max_bytes {
        return full;
    }

    // Over budget: keep header, first turn (original goal), and as many latest turns as fit.
    let mut head = truncate_utf8(&header, max_bytes).to_owned();
    let mut remaining = max_bytes.saturating_sub(head.len());
    if let Some(first) = blocks.first() {
        let first_line = truncate_utf8(first, remaining.min(2048));
        if blocks.len() == 1 {
            head.push_str(first_line);
            return truncate_utf8(&head, max_bytes).to_owned();
        }
        let sep = "\n... (earlier turns omitted) ...\n\n";
        let needed = first_line.len() + sep.len();
        if needed <= remaining {
            head.push_str(first_line);
            head.push_str(sep);
            remaining -= needed;
        }
        let mut tail: Vec<&str> = Vec::new();
        for block in blocks[1..].iter().rev() {
            let cost = block.len() + usize::from(!tail.is_empty());
            if cost <= remaining {
                tail.push(block.as_str());
                remaining -= cost;
            } else {
                break;
            }
        }
        tail.reverse();
        if !tail.is_empty() {
            head.push_str(&tail.join("\n"));
        } else if let Some(last) = blocks.last() {
            head.push_str(truncate_utf8(last, remaining));
        }
    }
    truncate_utf8(&head, max_bytes).to_owned()
}

/// `@` as the wide `＠`: Claude Code attaches a file its input names as `@path`. The mod does the same
/// to what it reads; done here too so the longer character counts toward the budget and the mod's
/// clamp doesn't cut the newest reply.
fn wide_at(text: &str) -> String {
    text.replace('@', "＠")
}

fn format_digest_entry(entry: &Entry, reply: Option<&str>) -> String {
    match entry {
        Entry::Compacted { .. } => "[compacted]\n".to_owned(),
        Entry::Ask(ask) => {
            let role = if ask.from_peer { "Peer" } else { "User" };
            let prompt = if ask.full_text.is_empty() { &ask.text } else { &ask.full_text };
            let mut out = format!("{role}: {}\n", clean_multiline(prompt, 1200));
            if let Some(reply) = reply {
                out.push_str(&format!("Reply: {reply}\n"));
            } else if let Some(reply) = ask.reply_summary.as_deref() {
                out.push_str(&format!("Reply: {}\n", clean(reply, REPLY_SUMMARY_CHARS)));
            }
            if !ask.files_touched.is_empty() {
                out.push_str(&format!("Files: {}\n", ask.files_touched.join(", ")));
            }
            if !ask.commits.is_empty() {
                let commits: Vec<String> = ask.commits.iter().map(|c| format!("{} {}", c.sha, c.subject)).collect();
                out.push_str(&format!("Commits: {}\n", commits.join("; ")));
            }
            if !ask.made.is_empty() {
                let made: Vec<String> = ask.made.iter().map(|m| m.reference.clone()).collect();
                out.push_str(&format!("Made: {}\n", made.join(", ")));
            }
            if ask.errors > 0 {
                out.push_str(&format!("Errors: {}\n", ask.errors));
            }
            out
        }
    }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

// ---- Parsing helpers ------------------------------------------------------------------------

fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.char_indices().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() })
}

fn pi_session_uuid(stem: &str) -> Option<&str> {
    if is_uuid(stem) {
        return Some(stem);
    }
    let (prefix, uuid) = stem.rsplit_once('_')?;
    if !is_uuid(uuid) || prefix.is_empty() {
        return None;
    }
    prefix
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b':' | b'.' | b'T' | b'Z' | b'_'))
        .then_some(uuid)
}

fn is_relay_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_RELAY_ID_CHARS
        && id != "unattributed"
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn is_safe_filename_stem(s: &str) -> bool {
    !s.is_empty() && s.len() <= 160 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_digits_in(s: &str, len: usize, range: std::ops::RangeInclusive<u32>) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u32>().is_ok_and(|n| range.contains(&n))
}

pub fn is_safe_session_key(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_KEY_CHARS && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn sanitize_key(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') { c } else { '-' })
        .take(MAX_KEY_CHARS)
        .collect()
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

/// Opens `path` only when it is a regular file, without blocking on a pipe.
pub(super) fn open_regular(path: &Path) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    Ok(file)
}

/// Strips `<USER_REQUEST>...</USER_REQUEST>` wrapper and removes `<ADDITIONAL_METADATA>...</ADDITIONAL_METADATA>`.
fn strip_agy_wrappers(raw: &str) -> String {
    let mut s = raw.to_owned();
    while let Some(start) = s.find("<ADDITIONAL_METADATA>") {
        if let Some(rel_end) = s[start..].find("</ADDITIONAL_METADATA>") {
            let end = start + rel_end + "</ADDITIONAL_METADATA>".len();
            s.replace_range(start..end, "");
        } else {
            s.truncate(start);
            break;
        }
    }
    if let Some(inner) = between(&s, "<USER_REQUEST>", "</USER_REQUEST>") {
        return inner.trim().to_owned();
    }
    s.trim().to_owned()
}

fn extract_agy_workspace(raw: &str) -> Option<String> {
    let idx = raw.find("Active Workspaces:")?;
    let after = &raw[idx + "Active Workspaces:".len()..];
    for line in after.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let item = trimmed.strip_prefix("- ")?;
        let candidate = item.trim();
        let is_abs = candidate.starts_with('/') || Path::new(candidate).is_absolute();
        let has_parent = candidate.split(['/', '\\']).any(|seg| seg == "..")
            || Path::new(candidate).components().any(|c| matches!(c, Component::ParentDir));
        if is_abs && !has_parent {
            return Some(candidate.to_owned());
        }
        break;
    }
    None
}

fn parse_maybe_json(val: Option<&Value>) -> Value {
    match val {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| Value::String(s.clone())),
        Some(other) => other.clone(),
        None => Value::Null,
    }
}

pub(super) fn is_shell_tool(name: &str) -> bool {
    matches!(name, "Bash" | "bash" | "run_command" | "shell" | "shell_command" | "exec_command" | "local_shell")
}

pub(super) fn shell_command(input: &Value) -> Option<&str> {
    input["command"]
        .as_str()
        .or_else(|| input["CommandLine"].as_str())
        .or_else(|| input["cmd"].as_str())
        .or_else(|| input.as_str())
}

fn tool_files_touched(name: &str, input: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let is_file_tool = matches!(
        name,
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "edit" | "write" | "edit_file" | "write_file" | "replace_file_content" | "write_to_file"
    );
    if is_file_tool {
        for key in ["file_path", "path", "Path", "TargetFile", "notebook_path"] {
            if let Some(p) = input.get(key).and_then(Value::as_str) {
                out.push(p.to_owned());
            }
        }
    }
    if name == "apply_patch"
        && let Some(patch) = input.as_str().or_else(|| input["patch"].as_str()).or_else(|| input["input"].as_str())
    {
        out.extend(patch_files(patch));
    }
    out
}

fn patch_files(patch: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in patch.lines() {
        for prefix in ["*** Update File: ", "*** Add File: ", "*** Delete File: ", "*** Move to: "] {
            if let Some(path) = line.strip_prefix(prefix) {
                let trimmed = path.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_owned());
                }
            }
        }
    }
    out
}

fn codex_output_is_error(output: &str) -> bool {
    output.lines().any(|line| {
        let t = line.trim();
        t.strip_prefix("Exit code:")
            .or_else(|| t.strip_prefix("exit_code:"))
            .and_then(|rest| rest.trim().parse::<i64>().ok())
            .is_some_and(|code| code != 0)
    })
}

fn basename(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    let name = trimmed.rsplit(['/', '\\']).next()?;
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    Some(clean(name, 128))
}

/// Parses `[branch abc1234] subject` lines from git commit tool output.
fn parse_commits(output: &str) -> Vec<CommitRef> {
    let mut commits = Vec::new();
    for line in output.lines() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix('[') else { continue };
        let Some((head, subject_raw)) = rest.split_once(']') else { continue };
        let Some(sha) = head.split_whitespace().last() else { continue };
        if !(7..=12).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let subject = clean(subject_raw.trim(), SUBJECT_CHARS);
        if subject.is_empty() {
            continue;
        }
        let sha_low = sha.to_ascii_lowercase();
        if !commits.iter().any(|c: &CommitRef| c.sha == sha_low) {
            commits.push(CommitRef { sha: sha_low, subject });
        }
    }
    commits
}

/// Text a harness put in a user row that nobody typed.
fn injected(text: &str) -> bool {
    INJECTED.iter().any(|p| text.starts_with(p))
}

/// What the sender wrote in a user row: a string, or the text blocks of a
/// list, leaving out blocks the harness added (a reminder before the prompt).
fn typed_text(content: &Value) -> String {
    match content {
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| match p {
                Value::String(s) => Some(s.as_str()),
                Value::Object(_) if matches!(p["type"].as_str(), Some("text" | "input_text")) => p["text"].as_str(),
                _ => None,
            })
            .filter(|t| !injected(t.trim_start()))
            .collect::<Vec<_>>()
            .join("\n"),
        other => text_of(other),
    }
}

/// The text of a message's content: a string, or the text blocks of a list.
pub(super) fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| match p {
                Value::String(s) => Some(s.as_str()),
                Value::Object(_) if matches!(p["type"].as_str(), Some("text" | "input_text" | "output_text")) => p["text"].as_str(),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

/// A tool's output as Claude Code stored it beside the row.
fn stored_text(stored: &Value) -> String {
    match stored {
        Value::Object(_) => stored["stdout"].as_str().map(str::to_owned).unwrap_or_else(|| stored.to_string()),
        other => text_of(other),
    }
}

/// `/name args` (first line, cut to [`ASK_CHARS`]) for a slash command row.
fn slash_command(raw: &str) -> Option<String> {
    let name = between(raw, "<command-name>", "</command-name>")?.trim();
    if !name.starts_with('/') {
        return None;
    }
    let args = between(raw, "<command-args>", "</command-args>").map(str::trim).unwrap_or("");
    Some(cut(format!("{name} {}", first_line(args)).trim_end()))
}

fn slash_command_full(raw: &str) -> Option<String> {
    let name = between(raw, "<command-name>", "</command-name>")?.trim();
    if !name.starts_with('/') {
        return None;
    }
    let args = between(raw, "<command-args>", "</command-args>").map(str::trim).unwrap_or("");
    Some(clean_multiline(format!("{name} {args}").trim_end(), FULL_ASK_CHARS))
}

fn between<'a>(s: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = s.find(open)? + open.len();
    let len = s[start..].find(close)?;
    Some(&s[start..start + len])
}

/// A peer message's text inside its wrapper (`<hc from="t3">text</hc>` → `text`, up to the
/// first `</hc>`), or the message as it is when its opening tag doesn't end on its first line.
fn peer_body(raw: &str) -> &str {
    let Some(rest) = raw.strip_prefix('<') else { return raw };
    let first = rest.split('\n').next().unwrap_or_default();
    let Some(end) = first.find('>') else { return raw };
    let name = &first[..first.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(end)];
    if !PEER_TAGS.contains(&name) {
        return raw;
    }
    let open = &rest[end + 1..];
    let body = match open.find(&format!("</{name}>")) {
        Some(i) if !name.is_empty() => &open[..i],
        _ => open,
    };
    if body.trim().is_empty() { raw } else { body }
}

fn first_line(s: &str) -> String {
    first_line_with_limit(s, ASK_CHARS)
}

fn first_line_with_limit(s: &str, max: usize) -> String {
    s.lines().map(|l| clean(l.trim(), max)).map(|l| l.trim().to_owned()).find(|l| !l.is_empty()).unwrap_or_default()
}

fn cut(s: &str) -> String {
    clean(s, ASK_CHARS)
}

/// `s` without control, format or bidi characters (terminal escapes, a
/// right-to-left override), cut to `max` characters with an ellipsis.
pub fn clean(s: &str, max: usize) -> String {
    let mut out = String::new();
    for (n, c) in s.chars().filter(|c| !hidden(*c)).enumerate() {
        if n == max {
            out.push('…');
            break;
        }
        out.push(c);
    }
    out
}

/// Like [`clean`], preserving newlines (`\r\n` and `\r` normalized to `\n`) and
/// collapsing runs of more than two blank lines.
pub fn clean_multiline(s: &str, max: usize) -> String {
    let norm = s.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::new();
    let mut count = 0usize;
    let mut newlines = 0usize;
    for c in norm.chars() {
        if c == '\n' {
            newlines += 1;
            if newlines > 2 {
                continue;
            }
        } else if hidden(c) {
            continue;
        } else {
            newlines = 0;
        }
        if count == max {
            out.push('…');
            break;
        }
        out.push(c);
        count += 1;
    }
    out.trim().to_owned()
}

fn hidden(c: char) -> bool {
    c.is_control()
        || unicode_properties::UnicodeGeneralCategory::general_category(c) == unicode_properties::GeneralCategory::Format
        || matches!(c, '\u{2028}' | '\u{2029}')
}

/// `gh pr create` or `gh issue create` run as a command (not quoted in a search).
/// `gh -R o/r pr create` and `gh --repo=o/r issue create` count too.
fn gh_create(command: &str) -> Option<MadeKind> {
    let words: Vec<&str> = command.split_whitespace().collect();
    (0..words.len()).filter(|&i| words[i] == "gh").find_map(|i| {
        let mut rest = &words[i + 1..];
        while let [flag, tail @ ..] = rest {
            rest = match *flag {
                "-R" | "--repo" => tail.get(1..).unwrap_or(&[]),
                f if f.starts_with("--repo=") => tail,
                _ => break,
            };
        }
        match rest {
            ["pr", "create", ..] => Some(MadeKind::PullRequest),
            ["issue", "create", ..] => Some(MadeKind::Issue),
            _ => None,
        }
    })
}

/// The `--title "…"` / `-t '…'` a gh command passed: best effort, the first
/// quoted one up to its next quote (an escaped quote ends it early).
fn flag_title(command: &str) -> Option<String> {
    for flag in [" --title ", " --title=", " -t "] {
        let Some(at) = command.find(flag) else { continue };
        let rest = command[at + flag.len()..].trim_start();
        let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else { continue };
        let body = &rest[1..];
        let Some(end) = body.find(quote) else { continue };
        let title = body[..end].trim();
        if !title.is_empty() {
            return Some(cut(title));
        }
    }
    None
}

/// A line that is exactly a GitHub pull request or issue URL of `kind`.
pub(super) fn github_url(line: &str, kind: MadeKind) -> bool {
    let Some(rest) = line.strip_prefix("https://github.com/") else { return false };
    let parts: Vec<&str> = rest.split('/').collect();
    let want = match kind {
        MadeKind::PullRequest => "pull",
        MadeKind::Issue => "issues",
    };
    let name = |p: &str, max: usize| !p.is_empty() && p != "." && p != ".." && p.len() <= max && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    parts.len() == 4
        && name(parts[0], 39)
        && !parts[0].starts_with('.')
        && name(parts[1], 100)
        && parts[2] == want
        && parts[3].len() <= 9
        && !parts[3].is_empty()
        && parts[3].bytes().all(|b| b.is_ascii_digit())
}

/// The id (`ABC-123`) or URL a tracker tool's result names for the new item.
fn tracker_ref(output: &str) -> Option<String> {
    let made: Value = serde_json::from_str(output.trim()).ok()?;
    let id = [&made["identifier"], &made["id"]].into_iter().filter_map(Value::as_str).find(|id| is_tracker_id(id));
    let url = made["url"].as_str().filter(|u| u.starts_with("https://") && u.len() <= 2048 && !u.chars().any(|c| hidden(c) || c.is_whitespace()));
    id.or(url).map(str::to_owned)
}

/// `TEAM-123`: a team key (an uppercase letter, then uppercase letters or digits) and a number.
fn is_tracker_id(id: &str) -> bool {
    let Some((team, number)) = id.split_once('-') else { return false };
    team.len() <= 10
        && team.starts_with(|c: char| c.is_ascii_uppercase())
        && team.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && !number.is_empty()
        && number.len() <= 9
        && number.bytes().all(|b| b.is_ascii_digit())
}

pub(super) fn json_ms(v: &Value) -> Option<i64> {
    match v {
        Value::String(s) => iso_ms(s),
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}

/// Milliseconds since the Unix epoch for `YYYY-MM-DDTHH:MM:SS[.fff]Z`, the
/// form harnesses write. Anything else is `None`.
fn iso_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || *b.last()? != b'Z' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> { s.get(r).filter(|d| d.bytes().all(|c| c.is_ascii_digit()))?.parse().ok() };
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let frac = &s[19..s.len() - 1];
    let ms = match frac.strip_prefix('.') {
        Some(digits) if !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()) => {
            let db = digits.as_bytes();
            let d0 = i64::from(db[0] - b'0');
            let d1 = db.get(1).map_or(0, |&c| i64::from(c - b'0'));
            let d2 = db.get(2).map_or(0, |&c| i64::from(c - b'0'));
            d0 * 100 + d1 * 10 + d2
        }
        None if frac.is_empty() => 0,
        _ => return None,
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let month_days = match mo {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if !(1..=12).contains(&mo) || !(1..=month_days).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000 + ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write as _;

    fn lines(rows: &[Value]) -> String {
        rows.iter().map(|r| format!("{r}\n")).collect()
    }

    fn read(rows: &[Value]) -> Timeline {
        let mut reader = Reader::new(PathBuf::new());
        reader.feed(lines(rows).as_bytes());
        reader.timeline
    }

    fn read_kind(kind: SourceKind, relay_session_id: Option<&str>, rows: &[Value]) -> Timeline {
        let source = ResolvedSource {
            kind,
            path: PathBuf::new(),
            relay_session_id: relay_session_id.map(str::to_owned),
            session_key: "test".into(),
            auto_discovered: false,
        };
        let mut reader = Reader::for_source(source);
        reader.feed(lines(rows).as_bytes());
        reader.timeline
    }

    fn user(text: &str, at: &str) -> Value {
        json!({"type": "user", "timestamp": at, "cwd": "/w/app", "gitBranch": "main", "message": {"role": "user", "content": text}})
    }

    fn asks(t: &Timeline) -> Vec<&Ask> {
        t.entries.iter().filter_map(|e| if let Entry::Ask(a) = e { Some(a) } else { None }).collect()
    }

    #[test]
    fn typed_rows_become_asks_with_facts() {
        let t = read(&[
            user("Add issue trailers\nto PR bodies", "2026-12-11T13:05:00.000Z"),
            json!({"type": "assistant", "timestamp": "2026-12-11T13:06:00Z", "message": {"model": "claude-opus-4-6-20260101", "content": [{"type": "text", "text": "Added trailers to PR bodies."}]}}),
            user("go", "2026-12-11T13:22:00.500Z"),
        ]);
        let a = asks(&t);
        assert_eq!(a.iter().map(|a| a.text.as_str()).collect::<Vec<_>>(), ["Add issue trailers", "go"]);
        assert_eq!(a[0].full_text, "Add issue trailers\nto PR bodies");
        assert_eq!(a[0].reply_summary.as_deref(), Some("Added trailers to PR bodies."));
        assert_eq!(a[0].duration_ms, Some(60_000));
        assert_eq!(t.facts.model.as_deref(), Some("claude-opus-4-6-20260101"));
        assert_eq!(t.facts.asks, 2);
        assert_eq!(t.facts.cwd.as_deref(), Some("/w/app"));
        assert_eq!(t.facts.branch.as_deref(), Some("main"));
        assert_eq!(t.facts.started_ms, iso_ms("2026-12-11T13:05:00Z"));
        assert_eq!(t.facts.last_ms, Some(iso_ms("2026-12-11T13:22:00Z").unwrap() + 500));
    }

    #[test]
    fn injected_meta_sidechain_and_tool_results_are_not_asks() {
        let t = read(&[
            json!({"type": "user", "isMeta": true, "message": {"content": "skill text"}}),
            json!({"type": "user", "isSidechain": true, "message": {"content": "subagent prompt"}}),
            user("<system-reminder>x</system-reminder>", "2026-12-11T13:00:00Z"),
            user("This session is being continued from a previous conversation", "2026-12-11T13:00:00Z"),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "out"}]}}),
            json!({"type": "user", "origin": {"kind": "auto-continuation"}, "message": {"content": "plan"}}),
        ]);
        assert!(t.entries.is_empty());
        assert_eq!(t.facts.asks, 0);
    }

    #[test]
    fn slash_commands_peers_and_queued_prompts() {
        let t = read(&[
            user("<command-message>timeline</command-message>\n<command-name>/go:timeline</command-name>\n<command-args>last hour</command-args>", "2026-12-11T13:00:00Z"),
            user("<hc from=\"t3\">review findings</hc>", "2026-12-11T13:01:00Z"),
            json!({"type": "user", "origin": {"kind": "peer"}, "message": {"content": "from a teammate"}}),
            json!({"type": "attachment", "timestamp": "2026-12-11T13:02:00Z", "attachment": {"type": "queued_command", "commandMode": "prompt", "prompt": "also fix the test"}}),
        ]);
        let a = asks(&t);
        assert_eq!(a[0].text, "/go:timeline last hour");
        assert!(!a[0].from_peer);
        assert!(a[1].from_peer && a[2].from_peer);
        assert_eq!(a[1].text, "review findings");
        assert_eq!(a[3].text, "also fix the test");
        assert!(!a[3].from_peer);
        let t = read(&[json!({"type": "user", "origin": {"kind": "peer"}, "message": {"content": "<Button disabled> remains clickable"}})]);
        assert_eq!(asks(&t)[0].text, "<Button disabled> remains clickable");
    }

    #[test]
    fn created_prs_and_issues_land_on_the_ask_before_them() {
        let t = read(&[
            user("ship it", "2026-12-11T13:00:00Z"),
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "a", "name": "Bash", "input": {"command": "gh pr create --title \"Add issue trailers\" --body x"}},
                {"type": "tool_use", "id": "b", "name": "mcp__linear__save_issue", "input": {"title": "Toast link", "team": "CAM"}},
                {"type": "tool_use", "id": "c", "name": "mcp__linear__save_issue", "input": {"id": "CAM-1", "title": "update"}},
                {"type": "tool_use", "id": "d", "name": "Bash", "input": {"command": "gh search issues 'gh issue create'"}},
                {"type": "tool_use", "id": "e", "name": "Bash", "input": {"command": "gh issue create -t 'Broken' -b x"}},
            ]}}),
            json!({"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": "a", "content": "Creating pull request\nhttps://github.com/o/r/pull/12\n"},
                {"type": "tool_result", "tool_use_id": "b", "content": "{\"identifier\": \"CAM-2731\", \"url\": \"https://linear.app/x\"}"},
                {"type": "tool_result", "tool_use_id": "c", "content": "{\"identifier\": \"CAM-1\"}"},
                {"type": "tool_result", "tool_use_id": "d", "content": "https://github.com/o/r/issues/9"},
                {"type": "tool_result", "tool_use_id": "e", "is_error": true, "content": "https://github.com/o/r/issues/10"},
            ]}}),
        ]);
        let ask = asks(&t)[0];
        let made = &ask.made;
        assert_eq!(made.len(), 2, "{made:?}");
        assert_eq!(made[0], Made { kind: MadeKind::PullRequest, reference: "https://github.com/o/r/pull/12".into(), title: Some("Add issue trailers".into()) });
        assert_eq!(made[1], Made { kind: MadeKind::Issue, reference: "CAM-2731".into(), title: Some("Toast link".into()) });
        assert_eq!(ask.tool_calls, 5);
        assert_eq!(ask.errors, 1);
    }

    #[test]
    fn commits_and_files_touched_are_extracted_and_deduped() {
        let t = read(&[
            user("fix parser", "2026-12-11T13:00:00Z"),
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "e1", "name": "Edit", "input": {"file_path": "/w/app/src/parser.rs"}},
                {"type": "tool_use", "id": "e2", "name": "Write", "input": {"file_path": "/w/app/src/parser.rs"}},
                {"type": "tool_use", "id": "e3", "name": "Edit", "input": {"file_path": "/w/app/src/view.rs"}},
                {"type": "tool_use", "id": "c1", "name": "Bash", "input": {"command": "git commit -m 'fix parser'"}},
            ]}}),
            json!({"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": "c1", "content": "[main abc1234] fix parser\n 2 files changed\n"},
            ]}}),
        ]);
        let a = asks(&t)[0];
        assert_eq!(a.files_touched, ["parser.rs", "view.rs"]);
        assert_eq!(a.commits, [CommitRef { sha: "abc1234".into(), subject: "fix parser".into() }]);
        assert_eq!(t.facts.files_touched, 2);
        assert_eq!(t.facts.commits, 1);
    }

    #[test]
    fn output_stored_beside_the_row_counts() {
        let t = read(&[
            user("open the pr", "2026-12-11T13:00:00Z"),
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "a", "name": "Bash", "input": {"command": "cd x && gh pr create --fill"}}]}}),
            json!({"type": "user", "toolUseResult": {"stdout": "https://github.com/o/r/pull/3"}, "message": {"content": [{"type": "tool_result", "tool_use_id": "a", "content": ""}]}}),
        ]);
        assert_eq!(asks(&t)[0].made[0].reference, "https://github.com/o/r/pull/3");
        assert_eq!(asks(&t)[0].made[0].title, None);
        assert_eq!(t.facts.prs, ["https://github.com/o/r/pull/3"], "an opened PR counts in the facts");
        let early = read(&[
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "a", "name": "Bash", "input": {"command": "gh pr create --fill"}}]}}),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "a", "content": "https://github.com/o/r/pull/4"}]}}),
        ]);
        assert_eq!(early.facts.prs, ["https://github.com/o/r/pull/4"], "with no row before it too");
    }

    #[test]
    fn peer_wrappers_come_off() {
        assert_eq!(peer_body("<hc from=\"t3\">review found a gap</hc>"), "review found a gap");
        assert_eq!(peer_body("<relay session=\"x\">\nline one\nline two\n</relay>"), "\nline one\nline two\n");
        assert_eq!(peer_body("<hc>open only"), "open only");
        assert_eq!(peer_body("<hc from=t3"), "<hc from=t3");
        assert_eq!(peer_body("<hc></hc>"), "<hc></hc>");
        assert_eq!(peer_body("<hc>a</hc>\n<hc>b</hc>"), "a");
        assert_eq!(peer_body("<hc>use <b>x</b></hc>"), "use <b>x</b>");
        assert_eq!(peer_body("<hc>日本語</hc>"), "日本語");
        assert_eq!(peer_body("<hc from=t3 long\ntext > more"), "<hc from=t3 long\ntext > more");
        assert_eq!(peer_body("<Button disabled> remains clickable"), "<Button disabled> remains clickable");
        assert_eq!(peer_body("<b>bold</b> text"), "<b>bold</b> text");
    }

    #[test]
    fn compactions_and_pr_links() {
        let t = read(&[
            user("a", "2026-12-11T13:00:00Z"),
            json!({"type": "system", "subtype": "compact_boundary", "timestamp": "2026-12-11T14:10:00Z"}),
            json!({"type": "pr-link", "prUrl": "https://github.com/o/r/pull/12"}),
            json!({"type": "pr-link", "prUrl": "https://github.com/o/r/pull/12"}),
            user("b", "2026-12-11T14:12:00Z"),
        ]);
        assert!(matches!(t.entries[1], Entry::Compacted { at_ms: Some(_) }));
        assert_eq!(t.facts.compactions, 1);
        assert_eq!(t.facts.prs, ["https://github.com/o/r/pull/12"]);
    }

    #[test]
    fn long_text_is_cut_and_bad_lines_are_skipped() {
        let long = "x".repeat(500);
        let mut reader = Reader::new(PathBuf::new());
        reader.feed(format!("not json\n{}\n", user(&long, "2026-12-11T13:00:00Z")).as_bytes());
        let a = asks(&reader.timeline);
        assert_eq!(a[0].text.chars().count(), ASK_CHARS + 1);
        assert!(a[0].text.ends_with('…'));
        assert_eq!(a[0].full_text.chars().count(), 500);
    }

    #[test]
    fn polls_read_only_new_bytes_and_restart_on_a_shorter_file() {
        let dir = std::env::temp_dir().join(format!("st-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        let first = lines(&[user("one", "2026-12-11T13:00:00Z")]);
        let second = format!("{}", user("two", "2026-12-11T13:01:00Z"));
        std::fs::write(&path, &first).unwrap();
        let mut reader = Reader::new(path.clone());
        assert!(reader.poll().unwrap());
        assert!(!reader.poll().unwrap(), "nothing new");

        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        let (head, tail) = second.split_at(20);
        f.write_all(head.as_bytes()).unwrap();
        assert!(!reader.poll().unwrap());
        f.write_all(format!("{tail}\n").as_bytes()).unwrap();
        assert!(reader.poll().unwrap());
        assert_eq!(asks(reader.timeline()).len(), 2);

        std::fs::write(&path, lines(&[user("fresh", "2026-12-11T15:00:00Z")])).unwrap();
        assert!(reader.poll().unwrap());
        assert_eq!(asks(reader.timeline()).iter().map(|a| a.text.as_str()).collect::<Vec<_>>(), ["fresh"]);

        std::fs::remove_file(&path).unwrap();
        assert!(reader.poll().unwrap(), "gone: empty again");
        assert!(reader.timeline().entries.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn label_must_name_a_transcript() {
        let ok = std::env::temp_dir().join(".claude/projects/-app/0b6f2a4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b.jsonl");
        let ok = ok.to_str().unwrap();
        assert_eq!(transcript_from_label(ok), Some(PathBuf::from(ok)));
        assert_eq!(transcript_from_label(&format!(" {ok}\n")), Some(PathBuf::from(ok)));
        for bad in [
            "",
            "relative/projects/x/0b6f2a4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b.jsonl",
            "/tmp/a/.claude/projects/x/notes.jsonl",
            "/tmp/a/.claude/projects/x/0b6f2a4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b.json",
            "/tmp/a/.claude/other/x/0b6f2a4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b.jsonl",
            "/tmp/a/.claude/projects/0b6f2a4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b.jsonl",
            "/tmp/a/.claude/projects/x/../../../etc/0b6f2a4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b.jsonl",
        ] {
            assert_eq!(transcript_from_label(bad), None, "{bad}");
        }
    }

    #[test]
    fn resolve_source_recognizes_all_five_harnesses_and_rejects_traversal() {
        let base = std::env::temp_dir().join(format!("st-resolve-{}", std::process::id()));
        let home = base.join("home");
        let state = base.join("state");
        fs::create_dir_all(&state).unwrap();
        let uuid = "0b6f2a4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b";

        let claude = home.join(format!(".claude/projects/-w-app/{uuid}.jsonl"));
        let pi = home.join(format!(".pi/agent/sessions/--w-app--/2026-12-21T10-00-00_{uuid}.jsonl"));
        let agy = home.join(format!(".gemini/antigravity-cli/brain/{uuid}/.system_generated/logs/transcript.jsonl"));
        let codex = home.join(".codex/sessions/2026/12/21/rollout-2026-12-21T10-00-00-abc.jsonl");
        let roots = SourceRoots { home: Some(home.clone()), relay_state_dir: Some(state.clone()) };

        assert_eq!(resolve_source_with_roots(claude.to_str().unwrap(), &roots).unwrap().kind, SourceKind::ClaudeCode);
        assert_eq!(resolve_source_with_roots(pi.to_str().unwrap(), &roots).unwrap().kind, SourceKind::Pi);
        assert_eq!(resolve_source_with_roots(agy.to_str().unwrap(), &roots).unwrap().kind, SourceKind::Antigravity);
        assert_eq!(resolve_source_with_roots(codex.to_str().unwrap(), &roots).unwrap().kind, SourceKind::Codex);
        assert_eq!(resolve_source_with_roots(&format!("agy:{uuid}"), &roots).unwrap().path, agy);

        let relay = resolve_source_with_roots("relay:pi-1a2b3c4d", &roots).unwrap();
        assert_eq!(relay.kind, SourceKind::Relay);
        assert_eq!(relay.relay_session_id.as_deref(), Some("pi-1a2b3c4d"));
        assert_eq!(relay.session_key, "relay_pi-1a2b3c4d");

        // Follow sessions.json sessionFile when it points to a valid regular transcript.
        fs::create_dir_all(pi.parent().unwrap()).unwrap();
        fs::write(&pi, "").unwrap();
        fs::write(
            state.join("sessions.json"),
            json!({"version": 1, "sessions": [{"sessionId": "pi-linked", "sessionFile": pi.to_str().unwrap(), "cwd": "/w/app", "createdAtMs": 10}]}).to_string(),
        )
        .unwrap();
        let followed = resolve_source_with_roots("relay:pi-linked", &roots).unwrap();
        assert_eq!(followed.kind, SourceKind::Pi);
        assert_eq!(followed.path, pi);
        assert_eq!(followed.session_key, "relay_pi-linked");

        for bad in [
            "relay:unattributed",
            "relay:../bad",
            "relay:",
            "agy:not-a-uuid",
            "auto:claude:relative/path",
            "auto:claude:/w/../etc",
            "auto:unknown:/w/app",
            "/etc/passwd",
            "/tmp/evil.jsonl",
            "/tmp/.codex/sessions/2026/13/01/rollout-x.jsonl",
            "/tmp/.pi/agent/sessions/../x/0b6f2a4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b.jsonl",
        ] {
            assert_eq!(resolve_source_with_roots(bad, &roots), None, "{bad}");
        }
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn parses_pi_antigravity_codex_and_relay_rows() {
        let pi = read_kind(
            SourceKind::Pi,
            None,
            &[
                json!({"type": "session", "cwd": "/w/pi-app", "timestamp": "2026-12-21T10:00:00Z"}),
                json!({"type": "model_change", "modelId": "anthropic/claude-sonnet-4-5"}),
                json!({"type": "message", "timestamp": "2026-12-21T10:01:00Z", "message": {"role": "user", "content": [{"type": "text", "text": "Fix bug"}]}}),
                json!({"type": "message", "timestamp": "2026-12-21T10:01:30Z", "message": {"role": "assistant", "content": [{"type": "toolCall", "id": "tc1", "name": "edit", "arguments": {"path": "/w/pi-app/main.ts"}}, {"type": "text", "text": "Patched main.ts"}]}}),
                json!({"type": "message", "timestamp": "2026-12-21T10:01:40Z", "message": {"role": "toolResult", "toolCallId": "tc1", "content": "ok", "isError": false}}),
                json!({"type": "compaction", "timestamp": "2026-12-21T10:02:00Z"}),
            ],
        );
        assert_eq!(pi.facts.harness, Some(SourceKind::Pi));
        assert_eq!(pi.facts.model.as_deref(), Some("anthropic/claude-sonnet-4-5"));
        assert_eq!(pi.facts.compactions, 1);
        assert_eq!(asks(&pi)[0].files_touched, ["main.ts"]);
        assert_eq!(asks(&pi)[0].reply_summary.as_deref(), Some("Patched main.ts"));

        let agy = read_kind(
            SourceKind::Antigravity,
            None,
            &[
                json!({"type": "user", "timestamp": "2026-12-21T10:00:00Z", "content": "<USER_REQUEST>\nBuild feature\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nActive Workspaces:\n- /w/agy-app\n</ADDITIONAL_METADATA>"}),
                json!({"type": "assistant", "timestamp": "2026-12-21T10:02:00Z", "model": "gemini-2.5-pro", "content": "Done building.", "tool_calls": [{"id": "a1", "name": "edit_file", "arguments": {"Path": "/w/agy-app/lib.rs"}}]}),
            ],
        );
        assert_eq!(agy.facts.cwd.as_deref(), Some("/w/agy-app"));
        assert_eq!(asks(&agy)[0].text, "Build feature");
        assert!(!asks(&agy)[0].full_text.contains("ADDITIONAL_METADATA"));
        assert_eq!(asks(&agy)[0].files_touched, ["lib.rs"]);
        assert_eq!(asks(&agy)[0].reply_summary.as_deref(), Some("Done building."));

        let codex = read_kind(
            SourceKind::Codex,
            None,
            &[
                json!({"type": "session_meta", "timestamp": "2026-12-21T10:00:00Z", "payload": {"cwd": "/w/codex", "git": {"branch": "HEAD"}}}),
                json!({"type": "turn_context", "payload": {"model": "gpt-5-codex"}}),
                json!({"type": "event_msg", "timestamp": "2026-12-21T10:00:10Z", "payload": {"type": "user_message", "message": "Ship tests"}}),
                json!({"type": "response_item", "timestamp": "2026-12-21T10:00:10Z", "payload": {"type": "message", "role": "user", "content": "Ship tests"}}),
                json!({"type": "response_item", "timestamp": "2026-12-21T10:00:20Z", "payload": {"type": "function_call", "call_id": "fc1", "name": "shell", "arguments": "{\"command\":\"git commit -m test\"}"}}),
                json!({"type": "response_item", "timestamp": "2026-12-21T10:00:25Z", "payload": {"type": "function_call_output", "call_id": "fc1", "output": "[main deadbeef] ship tests"}}),
                json!({"type": "event_msg", "timestamp": "2026-12-21T10:00:30Z", "payload": {"type": "agent_message", "message": "All green."}}),
                json!({"type": "response_item", "timestamp": "2026-12-21T10:00:30Z", "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "All green."}]}}),
            ],
        );
        assert_eq!(asks(&codex).len(), 1, "dedups event_msg + response_item");
        assert_eq!(codex.last_replies, [(0, "All green.".to_owned())], "one message, written twice");
        assert_eq!(asks(&codex)[0].commits[0].sha, "deadbeef");
        assert_eq!(context_label(codex.facts.branch.as_deref(), codex.facts.cwd.as_deref()).as_deref(), Some("codex"));

        let relay = read_kind(
            SourceKind::Relay,
            Some("cc-1"),
            &[
                json!({"seq": 1, "tsMs": 1000, "sessionId": "other", "event": {"type": "user.message", "text": "wrong session"}}),
                json!({"seq": 2, "tsMs": 2000, "sessionId": "cc-1", "event": {"type": "session.state", "cwd": "/w/relay", "model": "claude-opus-4-6"}}),
                json!({"seq": 3, "tsMs": 3000, "sessionId": "cc-1", "event": {"type": "user.message", "text": "Run check"}}),
                json!({"seq": 4, "tsMs": 4000, "sessionId": "cc-1", "event": {"type": "block.start", "messageId": "u-1", "blockIndex": 0, "kind": "text"}}),
                json!({"seq": 4, "tsMs": 4000, "sessionId": "cc-1", "event": {"type": "turn.delta", "messageId": "u-2", "kind": "text", "delta": "Runn"}}),
                json!({"seq": 4, "tsMs": 4000, "sessionId": "cc-1", "event": {"type": "turn.delta", "messageId": "u-3", "kind": "text", "delta": "ing now."}}),
                json!({"seq": 4, "tsMs": 4000, "sessionId": "cc-1", "event": {"type": "tool.call", "toolUseId": "t1", "name": "Bash", "input": {"command": "ls"}}}),
                json!({"seq": 4, "tsMs": 4000, "sessionId": "cc-1", "event": {"type": "turn.delta", "messageId": "u-4", "kind": "text", "delta": "All pass."}}),
                json!({"seq": 5, "tsMs": 5000, "sessionId": "cc-1", "event": {"type": "turn.summary", "summary": "Checks passed", "filesChanged": ["src/a.rs"]}}),
                json!({"seq": 6, "tsMs": 6000, "sessionId": "cc-1", "event": {"type": "turn.end", "durationMs": 3000, "isError": false}}),
            ],
        );
        assert_eq!(asks(&relay).len(), 1);
        assert_eq!(asks(&relay)[0].text, "Run check");
        assert_eq!(asks(&relay)[0].reply_summary.as_deref(), Some("Checks passed"));
        assert_eq!(relay.last_replies, [(0, "Running now.\n\nAll pass.".to_owned())]);
        assert_eq!(asks(&relay)[0].files_touched, ["a.rs"]);
        assert_eq!(asks(&relay)[0].duration_ms, Some(3000));
    }

    #[test]
    fn a_full_digest_counts_its_wide_ats_and_keeps_the_newest_reply() {
        let mut rows = Vec::new();
        for i in 0..200 {
            rows.push(json!({"type": "user", "message": {"content": format!("ask {i} {}", "a@b ".repeat(100))}}));
            rows.push(json!({"type": "assistant", "message": {"content": [{"type": "text", "text": format!("{} waiting {i}", "@x/y ".repeat(50))}]}}));
        }
        let t = read_kind(SourceKind::ClaudeCode, None, &rows);
        let digest = build_digest(&t, DIGEST_BYTES);
        assert!(digest.len() <= DIGEST_BYTES && digest.len() > DIGEST_BYTES / 2, "{}", digest.len());
        assert!(!digest.contains('@'));
        assert!(digest.trim_end().ends_with("waiting 199"), "{}", &digest[digest.len() - 80..]);
    }

    #[test]
    fn relay_turn_delta_truncates_before_pushing_to_buffer() {
        let source = ResolvedSource {
            kind: SourceKind::Relay,
            path: PathBuf::new(),
            relay_session_id: Some("r-big".into()),
            session_key: "relay_r-big".into(),
            auto_discovered: false,
        };
        let mut reader = Reader::for_source(source);
        let huge = "é".repeat(REPLY_SUMMARY_CHARS * 10);
        let rows = [
            json!({"seq": 1, "tsMs": 1000, "sessionId": "r-big", "event": {"type": "user.message", "text": "go"}}),
            json!({"seq": 2, "tsMs": 2000, "sessionId": "r-big", "event": {"type": "turn.delta", "kind": "text", "delta": huge}}),
            json!({"seq": 3, "tsMs": 3000, "sessionId": "r-big", "event": {"type": "turn.delta", "kind": "text", "delta": "ignored"}}),
        ];
        reader.feed(lines(&rows).as_bytes());
        assert_eq!(reader.relay_reply_buf.chars().count(), REPLY_SUMMARY_CHARS * 2);
        let summary = asks(reader.timeline())[0].reply_summary.as_deref().unwrap();
        assert_eq!(summary.chars().count(), REPLY_SUMMARY_CHARS + 1);
        assert!(summary.ends_with('…'));
    }

    #[test]
    fn context_label_short_model_and_digest_stay_clean() {
        assert_eq!(context_label(Some("HEAD"), Some("/w/worktrees/swarm-timeline/")).as_deref(), Some("swarm-timeline"));
        assert_eq!(context_label(None, Some("/w/app")).as_deref(), Some("app"));
        assert_eq!(context_label(Some("feat/x"), Some("/w/app")).as_deref(), Some("feat/x"));
        assert_eq!(short_model("anthropic/claude-opus-4-6-20260101"), "opus-4.6");
        assert_eq!(short_model("claude-3-5-sonnet-20241022"), "sonnet-3.5");
        assert_eq!(short_model("openai/gpt-5-codex"), "gpt-5-codex");
        assert_eq!(auto_session_key(SourceKind::Pi, "/w/app/"), auto_session_key(SourceKind::Pi, "/w/app"));
        assert_eq!(auto_session_key(SourceKind::Pi, "/w/app"), "auto_pi_29af9eeebc224c62");
        assert_eq!(auto_session_key(SourceKind::ClaudeCode, "/tmp/café"), "auto_claude_15f1b3789d93c16c");
        assert!(is_safe_session_key(&auto_session_key(SourceKind::Codex, "/w/app")));
        assert_eq!(format_duration(900), None);
        assert_eq!(format_duration(12_000).as_deref(), Some("12s"));
        assert_eq!(format_duration(240_000).as_deref(), Some("4m"));
        assert_eq!(format_duration(3_900_000).as_deref(), Some("1h 5m"));

        let mut t = Timeline::default();
        t.facts.harness = Some(SourceKind::Pi);
        t.facts.model = Some("anthropic/claude-opus-4-6".into());
        for i in 0..40 {
            t.facts.asks += 1;
            t.entries.push(Entry::Ask(Ask::new(Some(i * 1000), format!("ask {i}"), "word ".repeat(300), false)));
        }
        let d = build_digest(&t, 4096);
        assert!(d.len() <= 4096);
        assert!(d.contains("Harness: Pi"));
        assert!(d.contains("earlier turns omitted"));
    }

    #[test]
    fn a_streamed_reply_keeps_its_spaces_and_breaks() {
        let ev = |seq: u64, event: Value| json!({"seq": seq, "tsMs": seq * 1000, "sessionId": "r-1", "event": event});
        let mut rows = vec![ev(1, json!({"type": "user.message", "text": "go"}))];
        for (i, delta) in ["Waiting", " on", " ", "you.", "\n\n", "- merge\u{202e} it"].into_iter().enumerate() {
            rows.push(ev(i as u64 + 2, json!({"type": "turn.delta", "kind": "text", "delta": delta})));
        }
        let t = read_kind(SourceKind::Relay, Some("r-1"), &rows);
        assert_eq!(t.last_replies.last().map(|(_, r)| r.as_str()), Some("Waiting on you.\n\n- merge it"), "{:?}", t.entries);
    }

    #[test]
    fn the_digest_keeps_the_latest_replies_and_a_line_of_the_older_ones() {
        let mut rows = Vec::new();
        for i in 0..LAST_REPLIES + 2 {
            rows.push(user(&format!("ask {i}"), "2026-12-11T13:00:00Z"));
            rows.push(json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Looking."}]}}));
            rows.push(json!({"type": "assistant", "message": {"content": [{"type": "text", "text": format!("Did {i}.\n\nNext {i}: approve it.")}]}}));
        }
        let t = read(&rows);
        assert_eq!(t.last_replies.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [2, 3, 4, 5, 6]);
        let d = build_digest(&t, DIGEST_BYTES);
        assert!(d.contains("Reply: Did 1.\n") && !d.contains("Next 1:"), "{d}");
        assert!(d.contains("Reply: Looking.\n\nDid 2.\n\nNext 2: approve it.\n") && d.contains("Next 6: approve it."), "{d}");

        // A long report keeps its end, and a short note after it doesn't take its place.
        rows.push(json!({"type": "assistant", "message": {"content": [{"type": "text", "text": format!("Start. {}\nWaiting on you: merge it.", "é".repeat(LAST_REPLY_CHARS))}]}}));
        rows.push(json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Noted."}]}}));
        let t = read(&rows);
        let last = &t.last_replies.last().unwrap().1;
        assert_eq!(last.chars().count(), LAST_REPLY_CHARS);
        assert!(last.ends_with("Waiting on you: merge it.\n\nNoted.") && !last.contains("Start."), "{last}");
    }

    #[test]
    fn a_reminder_block_before_the_prompt_is_left_out() {
        let t = read(&[
            json!({"type": "user", "message": {"content": [
                {"type": "text", "text": "<system-reminder>ctx</system-reminder>"},
                {"type": "text", "text": "the real prompt"},
            ]}}),
            user("<div> why is this broken", "2026-12-11T13:00:00Z"),
            json!({"type": "user", "message": {"content": [{"type": "text", "text": "<system-reminder>only</system-reminder>"}]}}),
        ]);
        assert_eq!(asks(&t).iter().map(|a| a.text.as_str()).collect::<Vec<_>>(), ["the real prompt", "<div> why is this broken"]);
    }

    #[test]
    fn a_result_after_a_queued_prompt_stays_on_the_row_that_made_it() {
        let t = read(&[
            user("first", "2026-12-11T13:00:00Z"),
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "a", "name": "Bash", "input": {"command": "gh -R o/r pr create --title 'One'"}}]}}),
            json!({"type": "attachment", "attachment": {"type": "queued_command", "commandMode": "prompt", "prompt": "queued"}}),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "a", "content": "https://github.com/o/r/pull/7"}]}}),
        ]);
        let a = asks(&t);
        assert_eq!(a[0].made.len(), 1);
        assert_eq!(a[0].made[0].title.as_deref(), Some("One"));
        assert!(a[1].made.is_empty());
    }

    #[test]
    fn gh_commands_and_titles() {
        assert_eq!(gh_create("gh --repo=o/r issue create -t x"), Some(MadeKind::Issue));
        assert_eq!(gh_create("cd a && gh --repo o/r pr create"), Some(MadeKind::PullRequest));
        assert_eq!(gh_create("gh pr view 3"), None);
        assert_eq!(flag_title("gh pr create --title foo --title=\"Bar\""), Some("Bar".into()));
        assert_eq!(flag_title("gh pr create --fill-first"), None);
    }

    #[test]
    fn tracker_ids_and_urls() {
        assert_eq!(tracker_ref(r#"{"identifier": "T3-12"}"#), Some("T3-12".into()));
        assert_eq!(tracker_ref(r#"{"identifier": "nope", "id": "CAM-4"}"#), Some("CAM-4".into()));
        assert_eq!(tracker_ref(r#"{"id": "uuid", "url": "https://linear.app/x"}"#), Some("https://linear.app/x".into()));
        assert_eq!(tracker_ref(r#"{"url": "javascript:alert(1)"}"#), None);
        let t = read(&[json!({"type": "pr-link", "prUrl": "javascript:x"})]);
        assert!(t.facts.prs.is_empty());
    }

    #[test]
    fn control_and_bidi_characters_are_removed() {
        let t = read(&[json!({"type": "user", "cwd": "/a\u{1b}]8;;x\u{7}", "message": {"content": "hi\u{1b}[2J\u{202e}evil"}})]);
        assert_eq!(asks(&t)[0].text, "hi[2Jevil");
        assert_eq!(t.facts.cwd.as_deref(), Some("/a]8;;x"));
    }

    #[test]
    fn the_rest_of_a_dropped_line_is_skipped() {
        let mut reader = Reader::new(PathBuf::new());
        reader.feed(&vec![b'x'; LINE_BYTES + 1]);
        reader.feed(format!("{}\n{}\n", user("tail", "2026-12-11T13:00:00Z"), user("next", "2026-12-11T13:01:00Z")).as_bytes());
        assert_eq!(asks(&reader.timeline).iter().map(|a| a.text.as_str()).collect::<Vec<_>>(), ["next"]);
    }

    #[test]
    fn a_replaced_file_as_long_as_the_old_one_starts_over() {
        let dir = std::env::temp_dir().join(format!("st-r-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        std::fs::write(&path, lines(&[user("old", "2026-12-11T13:00:00Z")])).unwrap();
        let mut reader = Reader::new(path.clone());
        assert!(reader.poll().unwrap());
        std::fs::write(&path, lines(&[user("new one", "2026-12-11T15:00:00Z"), user("and more", "2026-12-11T15:01:00Z")])).unwrap();
        assert!(reader.poll().unwrap());
        assert_eq!(asks(reader.timeline()).iter().map(|a| a.text.as_str()).collect::<Vec<_>>(), ["new one", "and more"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_is_refused_without_blocking() {
        let dir = std::env::temp_dir().join(format!("st-p-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.jsonl");
        let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(Reader::new(path).poll().is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn github_urls_need_plain_names_and_format_characters_go() {
        assert!(github_url("https://github.com/o-1/r.x_y/pull/12", MadeKind::PullRequest));
        assert!(!github_url("https://github.com/o\u{1b}[2J/r/pull/1", MadeKind::PullRequest));
        assert!(!github_url(&format!("https://github.com/{}/r/pull/1", "a".repeat(40)), MadeKind::PullRequest));
        assert!(!github_url("https://github.com/../../pull/1", MadeKind::PullRequest));
        assert!(github_url("https://github.com/org/.github/issues/4", MadeKind::Issue));
        assert!(!github_url("https://github.com/.org/r/issues/4", MadeKind::Issue));
        assert_eq!(first_line("\u{200b}\nreal"), "real");
        assert_eq!(clean("a\u{2028}b\u{061c}c\u{e0041}d\u{ad}e", 10), "abcde");
    }

    #[test]
    fn pending_is_capped_and_drops_oldest() {
        let mut reader = Reader::new(PathBuf::new());
        for i in 0..(MAX_PENDING + 20) {
            reader.record_tool_use_common(None, Some(&format!("t-{i}")), "Bash", &json!({"command": "echo ok"}));
        }
        assert_eq!(reader.pending.len(), MAX_PENDING);
        assert!(!reader.pending.iter().any(|(k, _)| k == "t-0"));
        assert!(!reader.pending.iter().any(|(k, _)| k == "t-19"));
        assert!(reader.pending.iter().any(|(k, _)| k == "t-20"));
        assert!(reader.pending.iter().any(|(k, _)| k == &format!("t-{}", MAX_PENDING + 19)));
    }

    #[test]
    fn iso_times() {
        assert_eq!(iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_ms("2026-12-11T14:46:25.123Z"), Some(1_797_000_385_123));
        assert_eq!(iso_ms("2024-02-29T00:00:00.5Z"), Some(1_709_164_800_500));
        for bad in ["", "2026-12-11 14:46:25Z", "2026-13-11T14:46:25Z", "2026-12-11T14:46:25+01:00", "2026-12-11T14:46:25.Z", "2026-02-31T00:00:00Z", "+026-12-11T14:46:25Z"] {
            assert_eq!(iso_ms(bad), None, "{bad}");
        }
    }

    #[test]
    fn extreme_timestamps_do_not_overflow_or_falsely_dedup() {
        let mut reader = Reader::new(PathBuf::new());
        reader.push_ask("first", None, false, Some(i64::MIN));
        reader.update_duration(Some(0), Some(i64::MAX));
        match &reader.timeline.entries[0] {
            Entry::Ask(ask) => assert_eq!(ask.duration_ms, Some(i64::MAX)),
            other => panic!("expected ask, got {other:?}"),
        }
        reader.last_codex_prompt = Some(("repeat".into(), Some(i64::MIN)));
        assert!(!reader.is_dup_codex_prompt("repeat", Some(i64::MAX)));
        assert!(!reader.is_dup_codex_prompt("repeat", Some(i64::MIN + 5_001)));
        assert!(reader.is_dup_codex_prompt("repeat", Some(i64::MIN + 5_000)));
        reader.line_relay(br#"{"sessionId":"s1","event":{"type":"turn.end","durationMs":-42}}"#);
        match &reader.timeline.entries[0] {
            Entry::Ask(ask) => assert_eq!(ask.duration_ms, Some(i64::MAX)),
            other => panic!("expected ask, got {other:?}"),
        }
    }
}
