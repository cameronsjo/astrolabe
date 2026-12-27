//! Location-transparent `StudyStore` (`CompositeKey`, node health, incremental inverted-token
//! search, all-clear predicate), compile-time/runtime `StudyProfile`, and persistent monotonic
//! `Outbox` (`CAM-3673`).

use crate::{LOCAL_NODE_ID, NeedsYouItem, SessionEntry, is_valid_node_id};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
#[cfg(unix)]
use std::fs::{self, OpenOptions};
#[cfg(unix)]
use std::io::Read;
#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::sync::atomic::{AtomicU64, Ordering};

/// Maximum number of entries retained in an [`Outbox`].
pub const OUTBOX_MAX_ENTRIES: usize = 500;
/// Maximum UTF-8 byte length of a single queued prompt's text.
pub const OUTBOX_MAX_TEXT_BYTES: usize = 64 * 1024;
/// Maximum serialized byte size of an on-disk outbox JSON file.
pub const OUTBOX_MAX_FILE_BYTES: usize = 2 * 1024 * 1024;

const MAX_ENTITY_ID_LEN: usize = 128;
const MAX_SESSION_ID_LEN: usize = 64;
const MAX_CLIENT_ID_LEN: usize = 128;

#[cfg(unix)]
static OUTBOX_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Operating profile constraining topology and external connector exposure.
///
/// A binary compiled with `ASTROLABE_WORK_BUILD=1` **never** downgrades to [`Self::Home`] at
/// runtime. Unknown non-empty `ASTROLABE_PROFILE` values fail closed to [`Self::Work`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StudyProfile {
    Home,
    Work,
}

impl StudyProfile {
    /// Compile-time default from `ASTROLABE_WORK_BUILD`.
    pub fn compiled_default() -> Self {
        if option_env!("ASTROLABE_WORK_BUILD") == Some("1") {
            Self::Work
        } else {
            Self::Home
        }
    }

    /// Resolves the effective profile from the compiled default and optional runtime env vars.
    ///
    /// - Compiled [`Self::Work`] never downgrades.
    /// - `work_build_env == Some("1")` forces [`Self::Work`].
    /// - `profile_env` accepts `"home"` or `"work"` (ASCII case-insensitive, trimmed);
    ///   any other non-empty value fails closed to [`Self::Work`].
    pub fn from_runtime_vars(
        compiled: Self,
        work_build_env: Option<&str>,
        profile_env: Option<&str>,
    ) -> Self {
        if compiled == Self::Work || work_build_env.map(str::trim) == Some("1") {
            return Self::Work;
        }
        match profile_env.map(str::trim).filter(|s| !s.is_empty()) {
            None => Self::Home,
            Some(v) if v.eq_ignore_ascii_case("home") => Self::Home,
            Some(v) if v.eq_ignore_ascii_case("work") => Self::Work,
            Some(_) => Self::Work,
        }
    }

    /// Reads `ASTROLABE_WORK_BUILD` and `ASTROLABE_PROFILE` on top of [`Self::compiled_default`].
    pub fn from_env_or_compiled() -> Self {
        let work_build = std::env::var("ASTROLABE_WORK_BUILD").ok();
        let profile = std::env::var("ASTROLABE_PROFILE").ok();
        Self::from_runtime_vars(
            Self::compiled_default(),
            work_build.as_deref(),
            profile.as_deref(),
        )
    }

    /// Returns `true` when `node_id` is syntactically valid and permitted by this profile.
    /// [`Self::Work`] permits only [`LOCAL_NODE_ID`].
    pub fn allows_node_id(self, node_id: &str) -> bool {
        is_valid_node_id(node_id) && (self == Self::Home || node_id == LOCAL_NODE_ID)
    }
}

/// Location-transparent identifier pairing an owning `node_id` with its node-local `entity_id`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompositeKey {
    pub node_id: String,
    pub entity_id: String,
}

impl CompositeKey {
    pub fn new(node_id: impl Into<String>, entity_id: impl Into<String>) -> Self {
        Self {
            node_id: node_id.into(),
            entity_id: entity_id.into(),
        }
    }
}

/// Lease-backed health status for a registered node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum NodeHealth {
    #[serde(rename_all = "camelCase")]
    Healthy { lease_expires_at_ms: u64 },
    #[serde(rename_all = "camelCase")]
    Stale { last_ok_at_ms: u64 },
    #[serde(rename_all = "camelCase")]
    Unreachable { since_ms: u64, reason: String },
}

/// Searchable metadata summary for a published Folio deliverable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolioSummary {
    pub key: CompositeKey,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    pub updated_at_ms: u64,
}

/// Indexed entity kinds returned by [`StudyStore::search`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchDocKind {
    Session,
    NeedsYou,
    Folio,
}

/// Ranked search hit from [`StudyStore::search`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub kind: SearchDocKind,
    pub key: CompositeKey,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    pub updated_at_ms: u64,
    pub matched_tokens: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct IndexDocKey {
    kind: SearchDocKind,
    key: CompositeKey,
}

#[derive(Debug, Clone)]
struct IndexMeta {
    title: String,
    snippet: Option<String>,
    updated_at_ms: u64,
}

/// Tokenizes text into unique ASCII-lowercased alphanumeric terms.
fn tokenize(texts: &[&str]) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    for text in texts {
        let mut current = String::new();
        for ch in text.chars() {
            if ch.is_ascii_alphanumeric() {
                current.push(ch.to_ascii_lowercase());
            } else if !current.is_empty() {
                tokens.insert(std::mem::take(&mut current));
            }
        }
        if !current.is_empty() {
            tokens.insert(current);
        }
    }
    tokens
}

fn validate_entity_id(entity_id: &str) -> Result<(), String> {
    if entity_id.is_empty() || entity_id.len() > MAX_ENTITY_ID_LEN {
        return Err(format!(
            "entity_id must be 1..={MAX_ENTITY_ID_LEN} bytes"
        ));
    }
    if entity_id.chars().any(char::is_control) {
        return Err("entity_id must not contain control characters".into());
    }
    Ok(())
}

/// In-memory location-transparent index across nodes, sessions, pending approvals, and Folios.
#[derive(Debug, Clone)]
pub struct StudyStore {
    profile: StudyProfile,
    nodes: BTreeMap<String, NodeHealth>,
    sessions: BTreeMap<CompositeKey, SessionEntry>,
    needs_you: BTreeMap<CompositeKey, NeedsYouItem>,
    folios: BTreeMap<CompositeKey, FolioSummary>,
    inverted: HashMap<String, BTreeSet<IndexDocKey>>,
    doc_tokens: HashMap<IndexDocKey, BTreeSet<String>>,
    doc_meta: HashMap<IndexDocKey, IndexMeta>,
}

impl StudyStore {
    pub fn new(profile: StudyProfile) -> Self {
        Self {
            profile,
            nodes: BTreeMap::new(),
            sessions: BTreeMap::new(),
            needs_you: BTreeMap::new(),
            folios: BTreeMap::new(),
            inverted: HashMap::new(),
            doc_tokens: HashMap::new(),
            doc_meta: HashMap::new(),
        }
    }

    pub fn profile(&self) -> StudyProfile {
        self.profile
    }

    pub fn nodes(&self) -> &BTreeMap<String, NodeHealth> {
        &self.nodes
    }

    pub fn sessions(&self) -> &BTreeMap<CompositeKey, SessionEntry> {
        &self.sessions
    }

    pub fn needs_you(&self) -> &BTreeMap<CompositeKey, NeedsYouItem> {
        &self.needs_you
    }

    pub fn folios(&self) -> &BTreeMap<CompositeKey, FolioSummary> {
        &self.folios
    }

    fn check_node(&self, node_id: &str) -> Result<(), String> {
        if !is_valid_node_id(node_id) {
            return Err(format!("invalid node_id {node_id:?}"));
        }
        if !self.profile.allows_node_id(node_id) {
            return Err(format!(
                "non-local node_id {node_id:?} is refused under work profile"
            ));
        }
        Ok(())
    }

    fn remove_doc_index(&mut self, doc: &IndexDocKey) {
        if let Some(old_tokens) = self.doc_tokens.remove(doc) {
            for tok in old_tokens {
                if let Some(set) = self.inverted.get_mut(&tok) {
                    set.remove(doc);
                    if set.is_empty() {
                        self.inverted.remove(&tok);
                    }
                }
            }
        }
        self.doc_meta.remove(doc);
    }

    fn upsert_doc_index(&mut self, doc: IndexDocKey, texts: &[&str], meta: IndexMeta) {
        self.remove_doc_index(&doc);
        let tokens = tokenize(texts);
        for tok in &tokens {
            self.inverted
                .entry(tok.clone())
                .or_default()
                .insert(doc.clone());
        }
        self.doc_tokens.insert(doc.clone(), tokens);
        self.doc_meta.insert(doc, meta);
    }

    pub fn upsert_node(&mut self, node_id: &str, health: NodeHealth) -> Result<(), String> {
        self.check_node(node_id)?;
        self.nodes.insert(node_id.to_owned(), health);
        Ok(())
    }

    pub fn remove_node(&mut self, node_id: &str) -> Option<NodeHealth> {
        self.nodes.remove(node_id)
    }

    pub fn upsert_session(
        &mut self,
        node_id: &str,
        entity_id: &str,
        entry: SessionEntry,
    ) -> Result<(), String> {
        self.check_node(node_id)?;
        validate_entity_id(entity_id)?;
        if let Some(ref inner_node) = entry.node_id
            && inner_node != node_id
        {
            return Err(format!(
                "session node_id {inner_node:?} does not match key node_id {node_id:?}"
            ));
        }
        let key = CompositeKey::new(node_id, entity_id);
        let title = entry
            .topic
            .clone()
            .unwrap_or_else(|| entity_id.to_owned());
        let snippet = entry.space.clone();
        let space_str = entry.space.as_deref().unwrap_or("");
        let topic_str = entry.topic.as_deref().unwrap_or("");
        let doc = IndexDocKey {
            kind: SearchDocKind::Session,
            key: key.clone(),
        };
        let meta = IndexMeta {
            title,
            snippet,
            updated_at_ms: entry.created_at_ms,
        };
        self.upsert_doc_index(doc, &[node_id, entity_id, topic_str, space_str], meta);
        self.sessions.insert(key, entry);
        Ok(())
    }

    pub fn remove_session(&mut self, node_id: &str, entity_id: &str) -> Option<SessionEntry> {
        let key = CompositeKey::new(node_id, entity_id);
        let removed = self.sessions.remove(&key);
        if removed.is_some() {
            self.remove_doc_index(&IndexDocKey {
                kind: SearchDocKind::Session,
                key,
            });
        }
        removed
    }

    pub fn upsert_needs_you(
        &mut self,
        node_id: &str,
        item: NeedsYouItem,
    ) -> Result<(), String> {
        self.check_node(node_id)?;
        validate_entity_id(&item.id)?;
        let key = CompositeKey::new(node_id, item.id.clone());
        let doc = IndexDocKey {
            kind: SearchDocKind::NeedsYou,
            key: key.clone(),
        };
        let meta = IndexMeta {
            title: item.title.clone(),
            snippet: Some(item.detail.clone()),
            updated_at_ms: 0,
        };
        self.upsert_doc_index(
            doc,
            &[
                node_id,
                &item.id,
                &item.space_id,
                &item.session_id,
                &item.title,
                &item.detail,
            ],
            meta,
        );
        self.needs_you.insert(key, item);
        Ok(())
    }

    pub fn remove_needs_you(&mut self, node_id: &str, entity_id: &str) -> Option<NeedsYouItem> {
        let key = CompositeKey::new(node_id, entity_id);
        let removed = self.needs_you.remove(&key);
        if removed.is_some() {
            self.remove_doc_index(&IndexDocKey {
                kind: SearchDocKind::NeedsYou,
                key,
            });
        }
        removed
    }

    pub fn upsert_folio(&mut self, folio: FolioSummary) -> Result<(), String> {
        self.check_node(&folio.key.node_id)?;
        validate_entity_id(&folio.key.entity_id)?;
        let doc = IndexDocKey {
            kind: SearchDocKind::Folio,
            key: folio.key.clone(),
        };
        let summary_str = folio.summary.as_deref().unwrap_or("");
        let room_str = folio.room.as_deref().unwrap_or("");
        let meta = IndexMeta {
            title: folio.title.clone(),
            snippet: folio.summary.clone(),
            updated_at_ms: folio.updated_at_ms,
        };
        self.upsert_doc_index(
            doc,
            &[
                &folio.key.node_id,
                &folio.key.entity_id,
                &folio.title,
                summary_str,
                room_str,
            ],
            meta,
        );
        self.folios.insert(folio.key.clone(), folio);
        Ok(())
    }

    pub fn remove_folio(&mut self, node_id: &str, entity_id: &str) -> Option<FolioSummary> {
        let key = CompositeKey::new(node_id, entity_id);
        let removed = self.folios.remove(&key);
        if removed.is_some() {
            self.remove_doc_index(&IndexDocKey {
                kind: SearchDocKind::Folio,
                key,
            });
        }
        removed
    }

    /// Returns `true` only when at least one node is registered, there are no pending
    /// `needs_you` items, and every node holds a [`NodeHealth::Healthy`] lease that has not
    /// expired at `now_ms`.
    pub fn is_all_clear(&self, now_ms: u64) -> bool {
        !self.nodes.is_empty()
            && self.needs_you.is_empty()
            && self.nodes.values().all(|health| {
                matches!(
                    health,
                    NodeHealth::Healthy {
                        lease_expires_at_ms
                    } if now_ms < *lease_expires_at_ms
                )
            })
    }

    /// Searches sessions, pending approvals, and Folios using the incremental inverted token
    /// index. Results rank by distinct matched query token count descending, then
    /// `updated_at_ms` descending, then `(key, kind)` ascending.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        if limit == 0 {
            return Vec::new();
        }
        let query_tokens = tokenize(&[query]);
        if query_tokens.is_empty() {
            return Vec::new();
        }
        let mut scores: HashMap<&IndexDocKey, usize> = HashMap::new();
        for tok in &query_tokens {
            if let Some(docs) = self.inverted.get(tok) {
                for doc in docs {
                    *scores.entry(doc).or_insert(0) += 1;
                }
            }
        }
        let mut hits: Vec<SearchHit> = scores
            .into_iter()
            .filter_map(|(doc, matched_tokens)| {
                let meta = self.doc_meta.get(doc)?;
                Some(SearchHit {
                    kind: doc.kind,
                    key: doc.key.clone(),
                    title: meta.title.clone(),
                    snippet: meta.snippet.clone(),
                    updated_at_ms: meta.updated_at_ms,
                    matched_tokens,
                })
            })
            .collect();
        hits.sort_by(|a, b| {
            b.matched_tokens
                .cmp(&a.matched_tokens)
                .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
                .then_with(|| a.key.cmp(&b.key))
                .then_with(|| a.kind.cmp(&b.kind))
        });
        hits.truncate(limit);
        hits
    }

    #[cfg(test)]
    fn inverted_token_count(&self) -> usize {
        self.inverted.len()
    }
}

/// Delivery state of a queued prompt in [`Outbox`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutboxStatus {
    Queued,
    Delivered,
    Cancelled,
}

/// One durable, sequenced prompt queued for a target `(node_id, session_id)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct OutboxEntry {
    pub seq: u64,
    pub client_id: String,
    pub node_id: String,
    pub session_id: String,
    pub text: String,
    pub queued_at_ms: u64,
    pub status: OutboxStatus,
}

/// Monotonic, idempotent prompt queue safe to persist across restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Outbox {
    pub next_seq: u64,
    pub entries: Vec<OutboxEntry>,
}

impl Default for Outbox {
    fn default() -> Self {
        Self {
            next_seq: 1,
            entries: Vec::new(),
        }
    }
}

fn is_valid_session_key(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id.len() <= MAX_SESSION_ID_LEN
        && session_id != "unattributed"
        && session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn validate_outbox_entry_fields(
    node_id: &str,
    session_id: &str,
    client_id: &str,
    text: &str,
) -> Result<(), String> {
    if !is_valid_node_id(node_id) {
        return Err(format!("invalid node_id {node_id:?}"));
    }
    if !is_valid_session_key(session_id) {
        return Err(format!("invalid session_id {session_id:?}"));
    }
    if client_id.is_empty()
        || client_id.len() > MAX_CLIENT_ID_LEN
        || client_id.chars().any(char::is_control)
    {
        return Err(format!(
            "client_id must be 1..={MAX_CLIENT_ID_LEN} bytes without control characters"
        ));
    }
    if text.len() > OUTBOX_MAX_TEXT_BYTES {
        return Err(format!(
            "prompt text exceeds {OUTBOX_MAX_TEXT_BYTES}-byte limit"
        ));
    }
    if text.contains('\0') {
        return Err("prompt text must not contain NUL bytes".into());
    }
    Ok(())
}

impl Outbox {
    /// Queues a prompt with `(node_id, session_id, client_id)` idempotency deduplication.
    /// Returns the existing entry unchanged when that tuple is already present.
    pub fn enqueue(
        &mut self,
        profile: StudyProfile,
        node_id: &str,
        session_id: &str,
        client_id: &str,
        text: &str,
        queued_at_ms: u64,
    ) -> Result<OutboxEntry, String> {
        validate_outbox_entry_fields(node_id, session_id, client_id, text)?;
        if !profile.allows_node_id(node_id) {
            return Err(format!(
                "non-local node_id {node_id:?} is refused under work profile"
            ));
        }
        if let Some(existing) = self.entries.iter().find(|e| {
            e.node_id == node_id && e.session_id == session_id && e.client_id == client_id
        }) {
            return Ok(existing.clone());
        }
        if self.entries.len() >= OUTBOX_MAX_ENTRIES {
            return Err(format!(
                "outbox is full ({OUTBOX_MAX_ENTRIES} entries limit)"
            ));
        }
        let seq = self.next_seq;
        self.next_seq = seq
            .checked_add(1)
            .ok_or_else(|| "outbox sequence exhausted".to_owned())?;
        let entry = OutboxEntry {
            seq,
            client_id: client_id.to_owned(),
            node_id: node_id.to_owned(),
            session_id: session_id.to_owned(),
            text: text.to_owned(),
            queued_at_ms,
            status: OutboxStatus::Queued,
        };
        self.entries.push(entry.clone());
        Ok(entry)
    }

    /// Transitions a [`OutboxStatus::Queued`] entry to `status`. Returns `false` when not
    /// found or already settled.
    pub fn mark_status(&mut self, seq: u64, status: OutboxStatus) -> bool {
        if status == OutboxStatus::Queued {
            return false;
        }
        let Some(entry) = self.entries.iter_mut().find(|e| e.seq == seq) else {
            return false;
        };
        if entry.status != OutboxStatus::Queued {
            return false;
        }
        entry.status = status;
        true
    }

    /// Validates all structural, uniqueness, size, and monotonicity invariants.
    pub fn validate(&self) -> Result<(), String> {
        if self.next_seq == 0 {
            return Err("outbox next_seq must be >= 1".into());
        }
        if self.entries.len() > OUTBOX_MAX_ENTRIES {
            return Err(format!(
                "outbox exceeds {OUTBOX_MAX_ENTRIES} entries limit"
            ));
        }
        let mut seen_seq = HashSet::new();
        let mut seen_keys = HashSet::new();
        let mut max_seq = 0u64;
        for entry in &self.entries {
            if entry.seq == 0 {
                return Err("outbox entry seq must be >= 1".into());
            }
            if !seen_seq.insert(entry.seq) {
                return Err(format!("duplicate outbox seq {}", entry.seq));
            }
            max_seq = max_seq.max(entry.seq);
            validate_outbox_entry_fields(
                &entry.node_id,
                &entry.session_id,
                &entry.client_id,
                &entry.text,
            )?;
            if !seen_keys.insert((
                entry.node_id.as_str(),
                entry.session_id.as_str(),
                entry.client_id.as_str(),
            )) {
                return Err(format!(
                    "duplicate outbox idempotency key ({}, {}, {})",
                    entry.node_id, entry.session_id, entry.client_id
                ));
            }
        }
        if self.next_seq <= max_seq {
            return Err(format!(
                "outbox next_seq {} must be greater than max entry seq {max_seq}",
                self.next_seq
            ));
        }
        Ok(())
    }

    /// Loads an outbox from `path`, refusing symlinks, wrong owner uid, group/other access
    /// bits (`mode & 0o077 != 0`), oversized files, invalid JSON, or invariant violations.
    /// Returns an empty [`Outbox`] when `path` does not exist.
    #[cfg(unix)]
    pub fn load_strict(path: &Path, expected_uid: u32) -> Result<Self, String> {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

        if !path.is_absolute() {
            return Err(format!("outbox path must be absolute: {}", path.display()));
        }
        let link_meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("cannot inspect {}: {e}", path.display())),
        };
        if link_meta.file_type().is_symlink() || !link_meta.is_file() {
            return Err(format!(
                "outbox {} must be a regular non-symlink file",
                path.display()
            ));
        }
        let mut opts = OpenOptions::new();
        opts.read(true)
            .custom_flags(UNIX_O_NOFOLLOW | UNIX_O_NONBLOCK);
        let mut file = opts
            .open(path)
            .map_err(|e| format!("cannot open outbox {}: {e}", path.display()))?;
        let meta = file
            .metadata()
            .map_err(|e| format!("cannot stat outbox {}: {e}", path.display()))?;
        if !meta.is_file() {
            return Err(format!(
                "outbox {} must be a regular file",
                path.display()
            ));
        }
        if meta.dev() != link_meta.dev() || meta.ino() != link_meta.ino() {
            return Err(format!(
                "outbox {} changed during open (possible symlink swap)",
                path.display()
            ));
        }
        if meta.uid() != expected_uid {
            return Err(format!(
                "outbox {} is owned by uid {}, expected {expected_uid}",
                path.display(),
                meta.uid()
            ));
        }
        if meta.mode() & 0o077 != 0 {
            return Err(format!(
                "outbox {} must be private (mode 0600), got {:o}",
                path.display(),
                meta.mode() & 0o777
            ));
        }
        if meta.len() > OUTBOX_MAX_FILE_BYTES as u64 {
            return Err(format!(
                "outbox {} exceeds {OUTBOX_MAX_FILE_BYTES}-byte limit",
                path.display()
            ));
        }
        let mut buf = Vec::with_capacity(meta.len() as usize);
        (&mut file)
            .take((OUTBOX_MAX_FILE_BYTES as u64) + 1)
            .read_to_end(&mut buf)
            .map_err(|e| format!("cannot read outbox {}: {e}", path.display()))?;
        if buf.len() > OUTBOX_MAX_FILE_BYTES {
            return Err(format!(
                "outbox {} exceeds {OUTBOX_MAX_FILE_BYTES}-byte limit",
                path.display()
            ));
        }
        let outbox: Self = serde_json::from_slice(&buf)
            .map_err(|e| format!("outbox {} invalid JSON: {e}", path.display()))?;
        outbox.validate()?;
        Ok(outbox)
    }

    /// Atomically persists the outbox to `path` with mode `0600` (`O_NOFOLLOW`, `sync_all`,
    /// rename). Refuses symlinked or non-private targets and non-private parent directories.
    #[cfg(unix)]
    pub fn save_atomic(&self, path: &Path, expected_uid: u32) -> Result<(), String> {
        use std::io::Write;
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

        self.validate()?;
        if !path.is_absolute() {
            return Err(format!("outbox path must be absolute: {}", path.display()));
        }
        let parent = path
            .parent()
            .ok_or_else(|| format!("outbox path has no parent: {}", path.display()))?;
        let file_name = path
            .file_name()
            .ok_or_else(|| format!("outbox path has no file name: {}", path.display()))?;
        let parent_meta = fs::symlink_metadata(parent)
            .map_err(|e| format!("cannot inspect {}: {e}", parent.display()))?;
        if parent_meta.file_type().is_symlink() || !parent_meta.is_dir() {
            return Err(format!(
                "outbox parent {} must be a regular non-symlink directory",
                parent.display()
            ));
        }
        if parent_meta.uid() != expected_uid {
            return Err(format!(
                "outbox parent {} is owned by uid {}, expected {expected_uid}",
                parent.display(),
                parent_meta.uid()
            ));
        }
        if parent_meta.mode() & 0o022 != 0 {
            return Err(format!(
                "outbox parent {} must not be group/other-writable (mode {:o})",
                parent.display(),
                parent_meta.mode() & 0o777
            ));
        }
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot inspect {}: {e}", path.display())),
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(format!(
                        "outbox {} must be a regular non-symlink file",
                        path.display()
                    ));
                }
                if meta.uid() != expected_uid {
                    return Err(format!(
                        "outbox {} is owned by uid {}, expected {expected_uid}",
                        path.display(),
                        meta.uid()
                    ));
                }
                if meta.mode() & 0o077 != 0 {
                    return Err(format!(
                        "outbox {} must be private (mode 0600), got {:o}",
                        path.display(),
                        meta.mode() & 0o777
                    ));
                }
            }
        }
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| format!("cannot serialize outbox: {e}"))?;
        if bytes.len() > OUTBOX_MAX_FILE_BYTES {
            return Err(format!(
                "serialized outbox exceeds {OUTBOX_MAX_FILE_BYTES}-byte limit"
            ));
        }
        let seq = OUTBOX_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(
            ".tmp-outbox-{}-{seq}-{}",
            std::process::id(),
            file_name.to_string_lossy()
        ));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(UNIX_O_NOFOLLOW)
            .open(&tmp)
            .map_err(|e| format!("cannot create temp outbox {}: {e}", tmp.display()))?;
        if let Err(e) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("cannot write outbox {}: {e}", path.display()));
        }
        drop(file);
        if let Err(e) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("cannot replace outbox {}: {e}", path.display()));
        }
        Ok(())
    }
}

#[cfg(target_vendor = "apple")]
const UNIX_O_NOFOLLOW: i32 = 0x0100;
#[cfg(target_vendor = "apple")]
const UNIX_O_NONBLOCK: i32 = 0x0004;

#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "x86")))]
const UNIX_O_NOFOLLOW: i32 = 0o0_400_000;
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const UNIX_O_NOFOLLOW: i32 = 0o0_100_000;
#[cfg(all(
    target_os = "linux",
    not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))
))]
const UNIX_O_NOFOLLOW: i32 = 0o0_400_000;
#[cfg(target_os = "linux")]
const UNIX_O_NONBLOCK: i32 = 0o0_004_000;

#[cfg(all(unix, not(any(target_vendor = "apple", target_os = "linux"))))]
const UNIX_O_NOFOLLOW: i32 = 0;
#[cfg(all(unix, not(any(target_vendor = "apple", target_os = "linux"))))]
const UNIX_O_NONBLOCK: i32 = 0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ApprovalHarness, ApprovalKind, HarnessKind, NetworkPosture, SessionMode, SessionNetwork,
    };

    fn sample_session(topic: Option<&str>, space: Option<&str>, created_at_ms: u64, node_id: Option<&str>) -> SessionEntry {
        SessionEntry {
            harness: HarnessKind::Acp,
            space: space.map(str::to_owned),
            mode: SessionMode::Ui,
            live: true,
            pane: None,
            network: SessionNetwork {
                posture: NetworkPosture::Unknown,
                session_grants: Vec::new(),
                grants_known: false,
                unknown_reason: None,
            },
            topic: topic.map(str::to_owned),
            state: None,
            created_at_ms,
            node_id: node_id.map(str::to_owned),
        }
    }

    fn sample_needs_you(id: &str, title: &str, detail: &str) -> NeedsYouItem {
        NeedsYouItem {
            id: id.to_owned(),
            space_id: "study".to_owned(),
            session_id: "cc-1".to_owned(),
            session_attributed: true,
            claimed_session_id: None,
            harness: ApprovalHarness::ClaudeCode,
            kind: ApprovalKind::Tool,
            title: title.to_owned(),
            detail: detail.to_owned(),
            options: Vec::new(),
            remaining_awake_ms: 1000,
            cwd: None,
            last_lines: Vec::new(),
            hook: None,
        }
    }

    #[test]
    fn study_profile_never_downgrades_and_fails_closed_on_unknown() {
        assert_eq!(
            StudyProfile::from_runtime_vars(StudyProfile::Work, None, Some("home")),
            StudyProfile::Work
        );
        assert_eq!(
            StudyProfile::from_runtime_vars(StudyProfile::Work, Some("0"), Some("home")),
            StudyProfile::Work
        );
        assert_eq!(
            StudyProfile::from_runtime_vars(StudyProfile::Home, Some("1"), Some("home")),
            StudyProfile::Work
        );
        assert_eq!(
            StudyProfile::from_runtime_vars(StudyProfile::Home, None, Some("WORK")),
            StudyProfile::Work
        );
        assert_eq!(
            StudyProfile::from_runtime_vars(StudyProfile::Home, None, Some("staging")),
            StudyProfile::Work
        );
        assert_eq!(
            StudyProfile::from_runtime_vars(StudyProfile::Home, None, None),
            StudyProfile::Home
        );
        assert_eq!(
            StudyProfile::from_runtime_vars(StudyProfile::Home, None, Some("home")),
            StudyProfile::Home
        );

        assert!(StudyProfile::Home.allows_node_id("local"));
        assert!(StudyProfile::Home.allows_node_id("compute-east"));
        assert!(!StudyProfile::Home.allows_node_id("../bad"));
        assert!(StudyProfile::Work.allows_node_id("local"));
        assert!(!StudyProfile::Work.allows_node_id("compute-east"));
    }

    #[test]
    fn study_store_is_all_clear_and_profile_enforced() {
        let mut store = StudyStore::new(StudyProfile::Work);
        assert!(!store.is_all_clear(100));
        assert!(store.upsert_node("compute-east", NodeHealth::Healthy { lease_expires_at_ms: 500 }).is_err());
        assert!(
            store
                .upsert_node("local", NodeHealth::Healthy { lease_expires_at_ms: 500 })
                .is_ok()
        );
        assert!(store.is_all_clear(499));
        assert!(!store.is_all_clear(500));

        store
            .upsert_needs_you("local", sample_needs_you("apr_1", "Allow Bash?", "ls"))
            .unwrap();
        assert!(!store.is_all_clear(100));
        store.remove_needs_you("local", "apr_1");
        assert!(store.is_all_clear(100));

        store
            .upsert_node("local", NodeHealth::Stale { last_ok_at_ms: 90 })
            .unwrap();
        assert!(!store.is_all_clear(100));
        store
            .upsert_node(
                "local",
                NodeHealth::Unreachable {
                    since_ms: 95,
                    reason: "timeout".into(),
                },
            )
            .unwrap();
        assert!(!store.is_all_clear(100));

        assert!(
            store
                .upsert_session(
                    "compute-east",
                    "cc-1",
                    sample_session(Some("hi"), Some("desk"), 1, Some("compute-east"))
                )
                .is_err()
        );
        assert!(
            store
                .upsert_folio(FolioSummary {
                    key: CompositeKey::new("compute-east", "f1"),
                    title: "Remote".into(),
                    summary: None,
                    room: None,
                    updated_at_ms: 1,
                })
                .is_err()
        );
    }

    #[test]
    fn study_store_incremental_search_ranks_and_cleans_up_tokens() {
        let mut store = StudyStore::new(StudyProfile::Home);
        store
            .upsert_session(
                "local",
                "cc-1",
                sample_session(Some("Relay Topology Proof"), Some("desk"), 10, None),
            )
            .unwrap();
        store
            .upsert_session(
                "compute-east",
                "cc-2",
                sample_session(Some("Relay Build"), Some("ops"), 20, Some("compute-east")),
            )
            .unwrap();
        store
            .upsert_folio(FolioSummary {
                key: CompositeKey::new("compute-east", "folio-1"),
                title: "Topology Blueprint".into(),
                summary: Some("Relay attenuation notes".into()),
                room: Some("study".into()),
                updated_at_ms: 30,
            })
            .unwrap();
        store
            .upsert_needs_you(
                "local",
                sample_needs_you("apr_9", "Approve topology migration", "relay config"),
            )
            .unwrap();

        let hits = store.search("relay topology", 10);
        assert_eq!(hits.len(), 4);
        assert_eq!(hits[0].matched_tokens, 2);
        // Updated-at descending among 2-token matches: folio (30) > session cc-1 (10) > needs_you (0).
        assert_eq!(hits[0].kind, SearchDocKind::Folio);
        assert_eq!(hits[1].kind, SearchDocKind::Session);
        assert_eq!(hits[1].key.entity_id, "cc-1");
        assert_eq!(hits[2].kind, SearchDocKind::NeedsYou);
        assert_eq!(hits[3].matched_tokens, 1);

        assert_eq!(store.search("relay topology", 2).len(), 2);
        assert!(store.search("   !!!  ", 10).is_empty());

        // Updating a session removes stale tokens from the inverted index.
        store
            .upsert_session(
                "local",
                "cc-1",
                sample_session(Some("Zebra"), Some("desk"), 40, None),
            )
            .unwrap();
        assert!(store.search("proof", 10).is_empty());
        assert_eq!(store.search("zebra", 10)[0].key.entity_id, "cc-1");

        // Removing everything drops all tokens.
        store.remove_session("local", "cc-1");
        store.remove_session("compute-east", "cc-2");
        store.remove_folio("compute-east", "folio-1");
        store.remove_needs_you("local", "apr_9");
        assert_eq!(store.inverted_token_count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn outbox_persists_monotonic_idempotent_and_refuses_symlinks_and_bad_mode() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let base = std::env::temp_dir().join(format!("astro-outbox-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
        let uid = fs::metadata(&base).unwrap().uid();
        let path = base.join("outbox.json");

        let mut box1 = Outbox::default();
        let e1 = box1
            .enqueue(StudyProfile::Home, "local", "cc-1", "cid-1", "hello", 100)
            .unwrap();
        assert_eq!(e1.seq, 1);
        // Duplicate (node, session, client_id) returns the original entry without advancing seq.
        let dup = box1
            .enqueue(StudyProfile::Home, "local", "cc-1", "cid-1", "hello", 101)
            .unwrap();
        assert_eq!(dup, e1);
        assert_eq!(box1.next_seq, 2);

        // Work profile refuses non-local node_id.
        assert!(
            box1.enqueue(StudyProfile::Work, "compute-east", "cc-1", "cid-2", "hi", 102)
                .is_err()
        );
        // NUL byte rejected.
        assert!(
            box1.enqueue(StudyProfile::Home, "local", "cc-1", "cid-nul", "a\0b", 102)
                .is_err()
        );
        assert!(box1.mark_status(e1.seq, OutboxStatus::Delivered));
        assert!(!box1.mark_status(e1.seq, OutboxStatus::Cancelled));

        box1.save_atomic(&path, uid).unwrap();
        assert_eq!(fs::symlink_metadata(&path).unwrap().mode() & 0o777, 0o600);

        let mut reloaded = Outbox::load_strict(&path, uid).unwrap();
        assert_eq!(reloaded, box1);
        let e2 = reloaded
            .enqueue(StudyProfile::Home, "compute-east", "cc-2", "cid-1", "world", 200)
            .unwrap();
        assert_eq!(e2.seq, 2);

        // Wrong uid refused.
        assert!(Outbox::load_strict(&path, uid + 1).is_err());

        // Group-readable file refused.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        assert!(Outbox::load_strict(&path, uid).is_err());
        assert!(reloaded.save_atomic(&path, uid).is_err());

        // Symlink refused on both load and save.
        let outside = base.join("outside.json");
        fs::write(&outside, "{}").unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o600)).unwrap();
        let link = base.join("link.json");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(Outbox::load_strict(&link, uid).is_err());
        assert!(reloaded.save_atomic(&link, uid).is_err());

        // Non-monotonic persisted file refused.
        let bad = base.join("bad.json");
        fs::write(
            &bad,
            r#"{"nextSeq":1,"entries":[{"seq":1,"clientId":"c","nodeId":"local","sessionId":"cc-1","text":"x","queuedAtMs":1,"status":"queued"}]}"#,
        )
        .unwrap();
        fs::set_permissions(&bad, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(Outbox::load_strict(&bad, uid).is_err());

        let _ = fs::remove_dir_all(&base);
    }
}
