//! Read/propose-only `study-desk` built-in MCP role (`astrolabe-ctl mcp --role desk`).
//!
//! Exposes strictly `desk_list_pending`, `desk_request_decision`, `desk_post_slate`, and
//! `desk_propose_rule`. Never exposes approve, deny, answer, or rule-activation operations,
//! never connects to `operator.sock`, and never writes to the host-owned `standing-rules.json`.

use crate::mcp::{
    DEFAULT_LIST_ITEMS, MAX_INDEX_ITEMS, MAX_RECORD_BYTES, MAX_ROOM_BYTES, MAX_TITLE_CHARS,
    check_existing_private_subdir, ensure_private_subdir, is_invisible, is_valid_id, now_ms,
    open_private_regular_read, sanitize_single_line, write_atomic_private,
};
use astrolabe_protocol::{
    DIGEST_VERSION_V1, DeskActionAttributes, DeskItemKind, DeskItemStatus, LOCAL_NODE_ID,
    StandingRule, StandingRuleState, classify_human_floor, compute_input_digest, is_valid_node_id,
    normalize_action_kind,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const DESK_DIR_NAME: &str = "desk";
const ITEMS_FILE: &str = "items.json";
const PROPOSED_RULES_FILE: &str = "proposed-rules.json";
const HOST_RULES_FILE: &str = "standing-rules.json";
const LOCK_FILE: &str = ".desk.lock";
const MAX_INDEX_BYTES: usize = 2 * 1024 * 1024;
const MAX_DETAIL_CHARS: usize = 4_000;
const MAX_LABEL_CHARS: usize = 200;
const MAX_OPTIONS: usize = 8;
const MAX_QUESTIONS: usize = 12;
const MAX_SLATE_MIN_OPTIONS: usize = 2;
const DEFAULT_TTL_MS: u64 = 86_400_000;
const MAX_TTL_MS: u64 = 7 * 86_400_000;
const MAX_STATE_JSON_BYTES: usize = 4 * 1024 * 1024;

static DESK_SEQ: AtomicU64 = AtomicU64::new(0);

fn euid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

fn check_private_mode_0700(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("cannot inspect {}: {e}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!("{} must be a regular directory", path.display()));
    }
    if meta.uid() != euid() {
        return Err(format!(
            "{} is owned by uid {}, expected {}",
            path.display(),
            meta.uid(),
            euid()
        ));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(format!(
            "{} must be private (mode 0700), got {:o}",
            path.display(),
            meta.mode() & 0o777
        ));
    }
    Ok(())
}

fn check_private_file_mode_0600(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot inspect {}: {e}", path.display())),
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(format!("{} must be a regular file", path.display()));
            }
            if meta.uid() != euid() {
                return Err(format!(
                    "{} is owned by uid {}, expected {}",
                    path.display(),
                    meta.uid(),
                    euid()
                ));
            }
            if meta.mode() & 0o077 != 0 {
                return Err(format!(
                    "{} must be private (mode 0600), got {:o}",
                    path.display(),
                    meta.mode() & 0o777
                ));
            }
            Ok(())
        }
    }
}

fn check_state_dir_private(state_dir: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(state_dir)
        .map_err(|e| format!("cannot inspect {}: {e}", state_dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "{} must be a non-symlink directory",
            state_dir.display()
        ));
    }
    if meta.uid() != euid() {
        return Err(format!(
            "{} is owned by uid {}, expected {}",
            state_dir.display(),
            meta.uid(),
            euid()
        ));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(format!(
            "{} must not be group/other-writable (mode {:o})",
            state_dir.display(),
            meta.mode() & 0o777
        ));
    }
    Ok(())
}

struct DeskLock(File);

impl Drop for DeskLock {
    fn drop(&mut self) {
        // SAFETY: fd is live and held exclusively by this guard.
        unsafe {
            libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

fn acquire_desk_lock(dir: &Path) -> Result<DeskLock, String> {
    let lock_path = dir.join(LOCK_FILE);
    check_private_file_mode_0600(&lock_path)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&lock_path)
        .map_err(|e| format!("cannot open desk lock {}: {e}", lock_path.display()))?;
    // SAFETY: valid file descriptor.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    if rc != 0 {
        return Err(format!(
            "cannot lock {}: {}",
            lock_path.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(DeskLock(file))
}

fn mint_desk_id(prefix: &str, title: &str, ts_ms: u64) -> String {
    let seq = DESK_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut hasher = Sha256::new();
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(ts_ms.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    hasher.update(title.as_bytes());
    let d = hasher.finalize();
    format!("{prefix}-{:02x}{:02x}{:02x}{:02x}", d[0], d[1], d[2], d[3])
}

fn parse_optional_room(args: &Value) -> Result<Option<String>, String> {
    match args.get("room") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let s = v.as_str().ok_or("room must be a string")?.trim();
            if s.is_empty() {
                Ok(None)
            } else if s.len() > MAX_ROOM_BYTES || s.chars().any(is_invisible) {
                Err("room must be at most 128 visible characters".into())
            } else {
                Ok(Some(s.to_owned()))
            }
        }
    }
}

fn parse_optional_node_id(args: &Value) -> Result<String, String> {
    match args.get("node_id") {
        None | Some(Value::Null) => Ok(LOCAL_NODE_ID.to_owned()),
        Some(v) => {
            let s = v.as_str().ok_or("node_id must be a string")?;
            if !is_valid_node_id(s) {
                return Err("node_id must be 1-64 ASCII letters, digits, '.', '_' or '-'".into());
            }
            Ok(s.to_owned())
        }
    }
}

fn parse_ttl_ms(args: &Value) -> Result<u64, String> {
    match args.get("ttl_ms") {
        None | Some(Value::Null) => Ok(DEFAULT_TTL_MS),
        Some(v) => {
            let n = v.as_u64().ok_or("ttl_ms must be a positive integer")?;
            if n == 0 || n > MAX_TTL_MS {
                return Err(format!("ttl_ms must be between 1 and {MAX_TTL_MS}"));
            }
            Ok(n)
        }
    }
}

fn parse_attributes(args: &Value) -> Result<DeskActionAttributes, String> {
    match args.get("attributes") {
        None | Some(Value::Null) => Ok(DeskActionAttributes::default()),
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| format!("invalid attributes: {e}")),
    }
}

fn validate_detail_text(detail: &str) -> Result<(), String> {
    if detail.len() > MAX_DETAIL_CHARS {
        return Err(format!("detail must be at most {MAX_DETAIL_CHARS} bytes"));
    }
    if detail
        .chars()
        .any(|c| c != '\n' && c != '\t' && is_invisible(c))
    {
        return Err("detail must not contain control, escape, bidi, or invisible characters".into());
    }
    Ok(())
}

fn read_list_file(dir: &Path, filename: &str) -> Result<Vec<Value>, String> {
    let path = dir.join(filename);
    check_private_file_mode_0600(&path)?;
    let Some(raw) = open_private_regular_read(&path, MAX_INDEX_BYTES)? else {
        return Ok(Vec::new());
    };
    let parsed: Value = serde_json::from_slice(&raw)
        .map_err(|e| format!("desk {filename} invalid JSON: {e}"))?;
    let Some(items) = parsed.get("items").and_then(Value::as_array) else {
        return Err(format!("desk {filename} missing items array"));
    };
    Ok(items.clone())
}

fn sort_items_newest_first(items: &mut [Value]) {
    items.sort_by(|a, b| {
        let bu = b.get("updatedAtMs").and_then(Value::as_u64).unwrap_or(0);
        let au = a.get("updatedAtMs").and_then(Value::as_u64).unwrap_or(0);
        bu.cmp(&au).then_with(|| {
            let ai = a.get("id").and_then(Value::as_str).unwrap_or("");
            let bi = b.get("id").and_then(Value::as_str).unwrap_or("");
            ai.cmp(bi)
        })
    });
}

fn write_list_file(dir: &Path, filename: &str, mut items: Vec<Value>) -> Result<(), String> {
    for item in &items {
        let item_bytes = serde_json::to_vec(item)
            .map_err(|e| format!("cannot serialize desk record: {e}"))?;
        if item_bytes.len() > MAX_RECORD_BYTES {
            return Err(format!(
                "desk record exceeds {MAX_RECORD_BYTES}-byte limit ({} bytes)",
                item_bytes.len()
            ));
        }
    }
    sort_items_newest_first(&mut items);
    if items.len() > MAX_INDEX_ITEMS {
        items.truncate(MAX_INDEX_ITEMS);
    }
    let payload = json!({ "version": 1, "items": items });
    let bytes = serde_json::to_vec_pretty(&payload)
        .map_err(|e| format!("cannot serialize desk {filename}: {e}"))?;
    if bytes.len() > MAX_INDEX_BYTES {
        return Err(format!(
            "desk {filename} would exceed {MAX_INDEX_BYTES}-byte limit ({} bytes)",
            bytes.len()
        ));
    }
    write_atomic_private(dir, filename, &bytes)?;
    Ok(())
}

/// Validates host-owned `standing-rules.json` read-only if present (fail closed on symlink,
/// wrong uid, non-0600 mode, bad JSON, or invalid `StandingRule` entries). Never writes to it.
fn check_host_standing_rules(dir: &Path) -> Result<usize, String> {
    let path = dir.join(HOST_RULES_FILE);
    check_private_file_mode_0600(&path)?;
    let Some(raw) = open_private_regular_read(&path, MAX_INDEX_BYTES)? else {
        return Ok(0);
    };
    let rules: Vec<StandingRule> = serde_json::from_slice(&raw)
        .map_err(|e| format!("desk {HOST_RULES_FILE} invalid StandingRule array: {e}"))?;
    Ok(rules.len())
}

fn read_needs_you_readonly(state_dir: &Path) -> Result<Vec<Value>, String> {
    check_state_dir_private(state_dir)?;
    let Some(raw) =
        open_private_regular_read(&state_dir.join("state.json"), MAX_STATE_JSON_BYTES)?
    else {
        return Ok(Vec::new());
    };
    let parsed: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("state.json invalid JSON: {e}"))?;
    Ok(parsed
        .get("needsYou")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

fn check_existing_item_update(
    existing: Option<&Value>,
    expected_kind: &str,
    requested_room: Option<&str>,
    now: u64,
) -> Result<u64, String> {
    let Some(prev) = existing else {
        return Ok(1);
    };
    if prev.get("kind").and_then(Value::as_str) != Some(expected_kind) {
        return Err(format!(
            "desk id already exists with a different kind (expected {expected_kind})"
        ));
    }
    if prev.get("status").and_then(Value::as_str) != Some("pending") {
        return Err("cannot overwrite a resolved or expired desk item".into());
    }
    if prev
        .get("expiresAtMs")
        .and_then(Value::as_u64)
        .is_some_and(|exp| now >= exp)
    {
        return Err("cannot overwrite an expired desk item".into());
    }
    if prev.get("room").and_then(Value::as_str) != requested_room {
        return Err("cannot overwrite a desk item from a different room".into());
    }
    Ok(prev
        .get("sourceRevision")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .saturating_add(1))
}

pub(crate) fn call_desk_list_pending(state_dir: &Path, args: &Value) -> Result<Value, String> {
    let room_filter = match args.get("room") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or("room must be a string")?),
    };
    let kind_filter = match args.get("kind") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = v.as_str().ok_or("kind must be a string")?;
            if !matches!(s, "decision" | "slate" | "rule_proposal") {
                return Err(format!("invalid kind {s:?}"));
            }
            Some(s)
        }
    };
    let limit = match args.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIST_ITEMS,
        Some(v) => {
            let n = v.as_u64().ok_or("limit must be a positive integer")?;
            if n == 0 {
                return Err("limit must be >= 1".into());
            }
            n.min(MAX_INDEX_ITEMS as u64) as usize
        }
    };

    let now = now_ms();
    let needs_you = read_needs_you_readonly(state_dir)?;
    let Some(dir) = check_existing_private_subdir(state_dir, DESK_DIR_NAME)? else {
        return Ok(json!({
            "version": 1,
            "items": [],
            "needsYou": needs_you,
            "total": 0,
            "truncated": false,
        }));
    };
    check_private_mode_0700(&dir)?;
    check_host_standing_rules(&dir)?;

    let mut items: Vec<Value> = read_list_file(&dir, ITEMS_FILE)?
        .into_iter()
        .filter(|it| {
            let status = it.get("status").and_then(Value::as_str);
            if status != Some("pending") {
                return false;
            }
            let expired = it
                .get("expiresAtMs")
                .and_then(Value::as_u64)
                .is_some_and(|exp| now >= exp);
            if expired {
                return false;
            }
            kind_filter.is_none_or(|k| it.get("kind").and_then(Value::as_str) == Some(k))
                && room_filter.is_none_or(|r| it.get("room").and_then(Value::as_str) == Some(r))
        })
        .collect();

    if kind_filter.is_none() || kind_filter == Some("rule_proposal") {
        let rules: Vec<Value> = read_list_file(&dir, PROPOSED_RULES_FILE)?
            .into_iter()
            .filter(|r| {
                let expired = r
                    .get("expiresAtMs")
                    .and_then(Value::as_u64)
                    .is_some_and(|exp| now >= exp);
                !expired
                    && r.get("state").and_then(Value::as_str) == Some("proposed")
                    && room_filter
                        .is_none_or(|rm| r.get("scopeSpace").and_then(Value::as_str) == Some(rm))
            })
            .collect();
        items.extend(rules);
    }

    sort_items_newest_first(&mut items);
    let total = items.len();
    items.truncate(limit);
    Ok(json!({
        "version": 1,
        "items": items,
        "needsYou": needs_you,
        "total": total,
        "truncated": total > limit,
    }))
}

fn parse_options(raw_opts: Option<&Value>, min_len: usize) -> Result<Vec<Value>, String> {
    let arr = raw_opts
        .and_then(Value::as_array)
        .ok_or("options array is required")?;
    if arr.len() < min_len || arr.len() > MAX_OPTIONS {
        return Err(format!(
            "options must have between {min_len} and {MAX_OPTIONS} entries"
        ));
    }
    let mut out = Vec::with_capacity(arr.len());
    let mut seen = std::collections::HashSet::new();
    for entry in arr {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .ok_or("each option requires id")?;
        if !is_valid_id(id) {
            return Err(format!("invalid option id {id:?}"));
        }
        if !seen.insert(id.to_owned()) {
            return Err(format!("duplicate option id {id:?}"));
        }
        let raw_label = entry
            .get("label")
            .and_then(Value::as_str)
            .ok_or("each option requires label")?;
        let label = sanitize_single_line(raw_label, MAX_LABEL_CHARS);
        if label.is_empty() {
            return Err("option label must not be empty".into());
        }
        out.push(json!({ "id": id, "label": label }));
    }
    Ok(out)
}

pub(crate) fn call_desk_request_decision(state_dir: &Path, args: &Value) -> Result<Value, String> {
    let title = sanitize_single_line(
        args.get("title")
            .and_then(Value::as_str)
            .ok_or("title is required")?,
        MAX_TITLE_CHARS,
    );
    if title.is_empty() {
        return Err("title must not be empty".into());
    }
    let detail = args
        .get("detail")
        .and_then(Value::as_str)
        .ok_or("detail is required")?;
    validate_detail_text(detail)?;
    let options = parse_options(args.get("options"), 1)?;
    let room = parse_optional_room(args)?;
    let node_id = parse_optional_node_id(args)?;
    let ttl_ms = parse_ttl_ms(args)?;
    let attributes = parse_attributes(args)?;
    if attributes.path_traversal_or_revoked_scope {
        return Err("hard-deny decision request refused (path traversal or revoked scope)".into());
    }

    let now = now_ms();
    let id = match args.get("id") {
        None | Some(Value::Null) => mint_desk_id("dec", &title, now),
        Some(v) => {
            let s = v.as_str().ok_or("id must be a string")?;
            if !is_valid_id(s) {
                return Err(
                    "id must be 1-64 ASCII letters, digits, '_' or '-' starting with alphanumeric"
                        .into(),
                );
            }
            s.to_owned()
        }
    };

    let dir = ensure_private_subdir(state_dir, DESK_DIR_NAME)?;
    check_private_mode_0700(&dir)?;
    let _lock = acquire_desk_lock(&dir)?;
    check_host_standing_rules(&dir)?;
    let mut items = read_list_file(&dir, ITEMS_FILE)?;
    let existing = items
        .iter()
        .find(|it| it.get("id").and_then(Value::as_str) == Some(id.as_str()));
    let source_revision =
        check_existing_item_update(existing, DeskItemKind::Decision.as_str(), room.as_deref(), now)?;
    let expires_at_ms = now.saturating_add(ttl_ms);

    let payload = json!({
        "id": id,
        "title": title,
        "detail": detail,
        "options": options,
        "room": room,
        "nodeId": node_id,
        "sourceRevision": source_revision,
        "expiresAtMs": expires_at_ms,
        "attributes": attributes,
    });
    let input_digest = compute_input_digest(DeskItemKind::Decision.as_str(), &payload);
    let human_floor =
        classify_human_floor(&attributes, "decision", Some(expires_at_ms), now, true)
            .map(|r| r.as_str());

    let mut record = json!({
        "id": id,
        "kind": DeskItemKind::Decision,
        "status": DeskItemStatus::Pending,
        "title": title,
        "detail": detail,
        "options": options,
        "nodeId": node_id,
        "inputDigest": input_digest,
        "digestVersion": DIGEST_VERSION_V1,
        "sourceRevision": source_revision,
        "createdAtMs": now,
        "updatedAtMs": now,
        "expiresAtMs": expires_at_ms,
        "attributes": attributes,
    });
    if let Some(r) = room {
        record["room"] = Value::String(r);
    }
    if let Some(floor) = human_floor {
        record["humanFloor"] = Value::String(floor.to_owned());
    }

    items.retain(|it| it.get("id").and_then(Value::as_str) != Some(id.as_str()));
    items.push(record.clone());
    write_list_file(&dir, ITEMS_FILE, items)?;
    Ok(record)
}

pub(crate) fn call_desk_post_slate(state_dir: &Path, args: &Value) -> Result<Value, String> {
    let title = sanitize_single_line(
        args.get("title")
            .and_then(Value::as_str)
            .ok_or("title is required")?,
        MAX_TITLE_CHARS,
    );
    if title.is_empty() {
        return Err("title must not be empty".into());
    }
    let raw_questions = args
        .get("questions")
        .and_then(Value::as_array)
        .ok_or("questions array is required")?;
    if raw_questions.is_empty() || raw_questions.len() > MAX_QUESTIONS {
        return Err(format!(
            "questions must have between 1 and {MAX_QUESTIONS} entries"
        ));
    }
    let mut questions = Vec::with_capacity(raw_questions.len());
    let mut seen_q = std::collections::HashSet::new();
    for q in raw_questions {
        let qid = q
            .get("id")
            .and_then(Value::as_str)
            .ok_or("each question requires id")?;
        if !is_valid_id(qid) || !seen_q.insert(qid.to_owned()) {
            return Err(format!("invalid or duplicate question id {qid:?}"));
        }
        let prompt = sanitize_single_line(
            q.get("prompt")
                .and_then(Value::as_str)
                .ok_or("each question requires prompt")?,
            MAX_DETAIL_CHARS,
        );
        if prompt.is_empty() {
            return Err("question prompt must not be empty".into());
        }
        let options = parse_options(q.get("options"), MAX_SLATE_MIN_OPTIONS)?;
        questions.push(json!({ "id": qid, "prompt": prompt, "options": options }));
    }

    let room = parse_optional_room(args)?;
    let node_id = parse_optional_node_id(args)?;
    let ttl_ms = parse_ttl_ms(args)?;
    let now = now_ms();
    let id = match args.get("id") {
        None | Some(Value::Null) => mint_desk_id("slate", &title, now),
        Some(v) => {
            let s = v.as_str().ok_or("id must be a string")?;
            if !is_valid_id(s) {
                return Err(
                    "id must be 1-64 ASCII letters, digits, '_' or '-' starting with alphanumeric"
                        .into(),
                );
            }
            s.to_owned()
        }
    };

    let dir = ensure_private_subdir(state_dir, DESK_DIR_NAME)?;
    check_private_mode_0700(&dir)?;
    let _lock = acquire_desk_lock(&dir)?;
    check_host_standing_rules(&dir)?;
    let mut items = read_list_file(&dir, ITEMS_FILE)?;
    let existing = items
        .iter()
        .find(|it| it.get("id").and_then(Value::as_str) == Some(id.as_str()));
    let source_revision =
        check_existing_item_update(existing, DeskItemKind::Slate.as_str(), room.as_deref(), now)?;
    let expires_at_ms = now.saturating_add(ttl_ms);

    let payload = json!({
        "id": id,
        "title": title,
        "questions": questions,
        "room": room,
        "nodeId": node_id,
        "sourceRevision": source_revision,
        "expiresAtMs": expires_at_ms,
    });
    let input_digest = compute_input_digest(DeskItemKind::Slate.as_str(), &payload);

    let mut record = json!({
        "id": id,
        "kind": DeskItemKind::Slate,
        "status": DeskItemStatus::Pending,
        "title": title,
        "questions": questions,
        "nodeId": node_id,
        "inputDigest": input_digest,
        "digestVersion": DIGEST_VERSION_V1,
        "sourceRevision": source_revision,
        "createdAtMs": now,
        "updatedAtMs": now,
        "expiresAtMs": expires_at_ms,
    });
    if let Some(r) = room {
        record["room"] = Value::String(r);
    }

    items.retain(|it| it.get("id").and_then(Value::as_str) != Some(id.as_str()));
    items.push(record.clone());
    write_list_file(&dir, ITEMS_FILE, items)?;
    Ok(record)
}

pub(crate) fn call_desk_propose_rule(state_dir: &Path, args: &Value) -> Result<Value, String> {
    let title = sanitize_single_line(
        args.get("title")
            .and_then(Value::as_str)
            .ok_or("title is required")?,
        MAX_TITLE_CHARS,
    );
    if title.is_empty() {
        return Err("title must not be empty".into());
    }
    let action_kind = args
        .get("action_kind")
        .and_then(Value::as_str)
        .ok_or("action_kind is required")?;
    if !is_valid_id(action_kind) {
        return Err(
            "action_kind must be 1-64 ASCII letters, digits, '_' or '-' starting with alphanumeric"
                .into(),
        );
    }
    let normalized_action_kind = normalize_action_kind(action_kind);
    if action_kind != normalized_action_kind {
        return Err("action_kind must be canonical lowercase snake_case (no uppercase or '-')".into());
    }
    let tool_or_surface = args
        .get("tool_or_surface")
        .and_then(Value::as_str)
        .ok_or("tool_or_surface is required")?;
    if !is_valid_id(tool_or_surface) {
        return Err(
            "tool_or_surface must be 1-64 ASCII letters, digits, '_' or '-' starting with alphanumeric"
                .into(),
        );
    }
    let scope_space = match args.get("scope_space") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = v.as_str().ok_or("scope_space must be a string")?.trim();
            if s.is_empty() {
                None
            } else if s.len() > MAX_ROOM_BYTES || s.chars().any(is_invisible) {
                return Err("scope_space must be at most 128 visible characters".into());
            } else {
                Some(s.to_owned())
            }
        }
    };
    let ttl_ms = parse_ttl_ms(args)?;
    let attributes = parse_attributes(args)?;

    // Refuse hard-deny or un-waivable human-floor rules outright.
    if attributes.path_traversal_or_revoked_scope {
        return Err("cannot propose a Standing Rule for path-traversal or revoked scopes".into());
    }
    let now = now_ms();
    if let Some(floor) = classify_human_floor(&attributes, &normalized_action_kind, None, now, true)
    {
        return Err(format!(
            "cannot propose a Standing Rule over un-waivable human floor {:?}",
            floor.as_str()
        ));
    }

    let rule_id = mint_desk_id("rule", &title, now);
    let expires_at_ms = now.saturating_add(ttl_ms);
    let payload = json!({
        "ruleId": rule_id,
        "title": title,
        "actionKind": normalized_action_kind,
        "toolOrSurface": tool_or_surface,
        "scopeSpace": scope_space,
        "expiresAtMs": expires_at_ms,
    });
    let rule_digest = compute_input_digest("standing_rule", &payload);

    let dir = ensure_private_subdir(state_dir, DESK_DIR_NAME)?;
    check_private_mode_0700(&dir)?;
    let _lock = acquire_desk_lock(&dir)?;
    check_host_standing_rules(&dir)?;
    let mut proposals = read_list_file(&dir, PROPOSED_RULES_FILE)?;

    let mut record = json!({
        "id": rule_id,
        "ruleId": rule_id,
        "kind": DeskItemKind::RuleProposal,
        "title": title,
        "actionKind": normalized_action_kind,
        "toolOrSurface": tool_or_surface,
        "state": StandingRuleState::Proposed,
        "approvedByHuman": false,
        "ruleDigest": rule_digest,
        "digestVersion": DIGEST_VERSION_V1,
        "createdAtMs": now,
        "updatedAtMs": now,
        "expiresAtMs": expires_at_ms,
    });
    if let Some(s) = scope_space {
        record["scopeSpace"] = Value::String(s);
    }

    proposals.push(record.clone());
    write_list_file(&dir, PROPOSED_RULES_FILE, proposals)?;
    Ok(record)
}

fn attributes_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "touches_credentials_or_sudo": { "type": "boolean" },
            "destructive": { "type": "boolean" },
            "writes_unowned_or_external": { "type": "boolean" },
            "sends_external_message": { "type": "boolean" },
            "mutates_standing_rules": { "type": "boolean" },
            "factory_human_go": { "type": "boolean" },
            "path_traversal_or_revoked_scope": { "type": "boolean" }
        },
        "additionalProperties": false
    })
}

pub(crate) fn desk_tool_definitions() -> Value {
    let attrs = attributes_schema();
    json!([
        {
            "name": "desk_list_pending",
            "description": "List pending Desk decisions, slates, proposed rules, and read-only relay needsYou items.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "room": { "type": "string" },
                    "kind": { "type": "string", "enum": ["decision", "slate", "rule_proposal"] },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_INDEX_ITEMS, "default": DEFAULT_LIST_ITEMS }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "desk_request_decision",
            "description": "Queue a digest-bound decision card on The Desk for human approval (never approves anything).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "title": { "type": "string" },
                    "detail": { "type": "string" },
                    "options": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_OPTIONS,
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "label": { "type": "string" }
                            },
                            "required": ["id", "label"],
                            "additionalProperties": false
                        }
                    },
                    "room": { "type": "string" },
                    "node_id": { "type": "string" },
                    "ttl_ms": { "type": "integer", "minimum": 1, "maximum": MAX_TTL_MS },
                    "attributes": attrs
                },
                "required": ["title", "detail", "options"],
                "additionalProperties": false
            }
        },
        {
            "name": "desk_post_slate",
            "description": "Post a digest-bound multi-question decision slate on The Desk for human answers.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "title": { "type": "string" },
                    "questions": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_QUESTIONS,
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "prompt": { "type": "string" },
                                "options": {
                                    "type": "array",
                                    "minItems": MAX_SLATE_MIN_OPTIONS,
                                    "maxItems": MAX_OPTIONS,
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "id": { "type": "string" },
                                            "label": { "type": "string" }
                                        },
                                        "required": ["id", "label"],
                                        "additionalProperties": false
                                    }
                                }
                            },
                            "required": ["id", "prompt", "options"],
                            "additionalProperties": false
                        }
                    },
                    "room": { "type": "string" },
                    "node_id": { "type": "string" },
                    "ttl_ms": { "type": "integer", "minimum": 1, "maximum": MAX_TTL_MS }
                },
                "required": ["title", "questions"],
                "additionalProperties": false
            }
        },
        {
            "name": "desk_propose_rule",
            "description": "Propose a Standing Rule for human approval; refuses un-waivable human-floor categories outright.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "action_kind": { "type": "string" },
                    "tool_or_surface": { "type": "string" },
                    "scope_space": { "type": "string" },
                    "ttl_ms": { "type": "integer", "minimum": 1, "maximum": MAX_TTL_MS },
                    "attributes": attributes_schema()
                },
                "required": ["title", "action_kind", "tool_or_surface"],
                "additionalProperties": false
            }
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::{McpRole, parse_role, serve_stdio};
    use std::io::{BufReader, Cursor};
    use std::os::unix::fs::PermissionsExt;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "am-desk-{tag}-{}-{}",
            std::process::id(),
            DESK_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    #[test]
    fn desk_role_is_strictly_read_propose_only_and_persists_privately() {
        assert_eq!(parse_role(&["--role".into(), "desk".into()]).unwrap(), McpRole::Desk);
        let dir = temp_dir("stdio");
        fs::write(
            dir.join("state.json"),
            r#"{"needsYou":[{"id":"apr_1","title":"Bash"}]}"#,
        )
        .unwrap();
        fs::set_permissions(dir.join("state.json"), fs::Permissions::from_mode(0o600)).unwrap();

        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}).to_string(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}).to_string(),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"desk_request_decision","arguments":{"id":"dec-1","title":"Deploy preview","detail":"Ship staging?","room":"desk","options":[{"id":"yes","label":"Yes"},{"id":"no","label":"No"}]}}}).to_string(),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"desk_post_slate","arguments":{"id":"slate-1","title":"Morning choices","questions":[{"id":"q1","prompt":"Order?","options":[{"id":"a","label":"A"},{"id":"b","label":"B"}]}]}}}).to_string(),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"desk_propose_rule","arguments":{"title":"Allow status reads","action_kind":"read_status","tool_or_surface":"study-desk","scope_space":"desk"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"desk_propose_rule","arguments":{"title":"Allow sudo","action_kind":"sudo","tool_or_surface":"shell"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"desk_propose_rule","arguments":{"title":"Allow rule edit","action_kind":"note","tool_or_surface":"study-desk","attributes":{"mutates_standing_rules":true}}}}).to_string(),
            json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"desk_list_pending","arguments":{}}}).to_string(),
            json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"desk_approve","arguments":{"id":"dec-1"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"desk_deny","arguments":{"id":"dec-1"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"desk_answer","arguments":{"id":"slate-1"}}}).to_string(),
        ]
        .join("\n");

        let mut reader = BufReader::new(Cursor::new(input.into_bytes()));
        let mut out = Vec::new();
        serve_stdio(McpRole::Desk, &dir, None, &mut reader, &mut out).unwrap();

        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines[0]["result"]["serverInfo"]["name"], "study-desk");
        assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 4);

        let dec: Value = serde_json::from_str(lines[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(dec["inputDigest"].as_str().unwrap().starts_with("sha256:"));
        assert_eq!(dec["digestVersion"], 1);
        assert_eq!(dec["status"], "pending");

        let slate: Value = serde_json::from_str(lines[3]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(slate["inputDigest"].as_str().unwrap().starts_with("sha256:"));
        assert_eq!(slate["kind"], "slate");

        let rule: Value = serde_json::from_str(lines[4]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(rule["state"], "proposed");
        assert_eq!(rule["approvedByHuman"], false);
        assert!(rule["ruleDigest"].as_str().unwrap().starts_with("sha256:"));

        assert_eq!(lines[5]["result"]["isError"], true);
        assert_eq!(lines[6]["result"]["isError"], true);

        let listed: Value = serde_json::from_str(lines[7]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(listed["total"], 3);
        assert_eq!(listed["needsYou"].as_array().unwrap().len(), 1);

        for idx in [8, 9, 10] {
            assert_eq!(lines[idx]["error"]["code"], -32602, "expected unknown tool error at {idx}");
        }

        let ddir = dir.join("desk");
        assert_eq!(fs::symlink_metadata(&ddir).unwrap().mode() & 0o777, 0o700);
        assert_eq!(fs::symlink_metadata(ddir.join(ITEMS_FILE)).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::symlink_metadata(ddir.join(PROPOSED_RULES_FILE)).unwrap().mode() & 0o777, 0o600);
        assert!(!ddir.join(HOST_RULES_FILE).exists(), "desk must never create host standing-rules.json");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn desk_fails_closed_on_symlink_bad_mode_and_corrupt_files() {
        let dir = temp_dir("hostrules");
        let ddir = ensure_private_subdir(&dir, DESK_DIR_NAME).unwrap();
        let outside = dir.join("outside.json");
        fs::write(&outside, "[]").unwrap();
        let host_path = ddir.join(HOST_RULES_FILE);
        std::os::unix::fs::symlink(&outside, &host_path).unwrap();
        assert!(call_desk_list_pending(&dir, &json!({})).is_err());

        fs::remove_file(&host_path).unwrap();
        fs::write(&host_path, "[]").unwrap();
        fs::set_permissions(&host_path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(call_desk_list_pending(&dir, &json!({})).is_err());

        fs::set_permissions(&host_path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&host_path, r#"[{"bad":true}]"#).unwrap();
        assert!(call_desk_list_pending(&dir, &json!({})).is_err());

        fs::write(&host_path, "[]").unwrap();
        assert_eq!(check_host_standing_rules(&ddir).unwrap(), 0);
        assert!(call_desk_list_pending(&dir, &json!({})).is_ok());

        // Corrupt state.json must fail closed instead of returning empty needsYou.
        fs::write(dir.join("state.json"), "{corrupt").unwrap();
        fs::set_permissions(dir.join("state.json"), fs::Permissions::from_mode(0o600)).unwrap();
        assert!(call_desk_list_pending(&dir, &json!({})).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn desk_rejects_noncanonical_action_kind_unknown_attrs_spoof_detail_and_collisions() {
        let dir = temp_dir("hardening");

        // Uppercase or hyphenated action_kind rejected.
        for bad_kind in ["Sudo", "force-push", "READ_STATUS"] {
            let err = call_desk_propose_rule(
                &dir,
                &json!({"title":"Bad","action_kind":bad_kind,"tool_or_surface":"shell"}),
            )
            .unwrap_err();
            assert!(err.contains("canonical"), "{bad_kind}: {err}");
        }

        // Unknown attribute key rejected.
        assert!(
            call_desk_propose_rule(
                &dir,
                &json!({"title":"Bad attr","action_kind":"read_status","tool_or_surface":"shell","attributes":{"is_destructive":true}})
            )
            .is_err()
        );

        // Bidi / escape control chars rejected in detail; newline/tab allowed.
        assert!(
            call_desk_request_decision(
                &dir,
                &json!({"title":"Spoof","detail":"ok\u{202e}spoof","options":[{"id":"y","label":"Y"}]})
            )
            .is_err()
        );
        assert!(
            call_desk_request_decision(
                &dir,
                &json!({"title":"Esc","detail":"ok\x1b[31mred","options":[{"id":"y","label":"Y"}]})
            )
            .is_err()
        );
        let ok = call_desk_request_decision(
            &dir,
            &json!({"id":"shared-1","title":"OK","detail":"line1\n\tline2","room":"r1","options":[{"id":"y","label":"Y"}]}),
        )
        .unwrap();
        assert!(ok.get("expiresAtMs").is_some());

        // Cross-kind and cross-room overwrites refused.
        assert!(
            call_desk_post_slate(
                &dir,
                &json!({"id":"shared-1","title":"Collide","room":"r1","questions":[{"id":"q1","prompt":"?","options":[{"id":"a","label":"A"},{"id":"b","label":"B"}]}]})
            )
            .is_err()
        );
        assert!(
            call_desk_request_decision(
                &dir,
                &json!({"id":"shared-1","title":"Wrong room","room":"r2","options":[{"id":"y","label":"Y"}]})
            )
            .is_err()
        );

        // Hard-deny attribute refused on decision creation.
        assert!(
            call_desk_request_decision(
                &dir,
                &json!({"title":"Deny","detail":"bad","options":[{"id":"y","label":"Y"}],"attributes":{"path_traversal_or_revoked_scope":true}})
            )
            .is_err()
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_list_file_enforces_record_and_index_byte_caps() {
        let dir = temp_dir("caps");
        let ddir = ensure_private_subdir(&dir, DESK_DIR_NAME).unwrap();
        let big = json!({ "id": "big", "updatedAtMs": 1, "detail": "x".repeat(MAX_RECORD_BYTES) });
        assert!(write_list_file(&ddir, ITEMS_FILE, vec![big]).is_err());

        // Many valid-sized items near 60 KiB each must fail index cap before corrupting disk.
        let chunk = "y".repeat(60 * 1024);
        let items: Vec<Value> = (0..40)
            .map(|i| json!({ "id": format!("i-{i}"), "updatedAtMs": i, "detail": chunk }))
            .collect();
        assert!(write_list_file(&ddir, ITEMS_FILE, items).is_err());
        assert!(!ddir.join(ITEMS_FILE).exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
