//! Read/propose-only `study-desk` built-in MCP role (`astrolabe-ctl mcp --role desk`).
//!
//! Exposes strictly `desk_list_pending`, `desk_request_decision`, `desk_post_slate`, and
//! `desk_propose_rule`. Never exposes approve, deny, answer, or rule-activation operations,
//! never connects to `operator.sock`, and never writes to the host-owned `standing-rules.json`.

use crate::mcp::{
    DEFAULT_LIST_ITEMS, MAX_INDEX_ITEMS, MAX_RECORD_BYTES, MAX_ROOM_BYTES, MAX_TITLE_CHARS,
    check_existing_private_subdir, check_private_subdir, ensure_private_subdir, is_invisible,
    is_valid_id, now_ms, open_private_regular_read, sanitize_single_line, write_atomic_private,
};
use astrolabe_protocol::{
    DIGEST_VERSION_V1, DeskActionAttributes, DeskItemKind, DeskItemStatus, LOCAL_NODE_ID,
    StandingRuleState, classify_human_floor, compute_input_digest, is_valid_node_id,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const DESK_DIR_NAME: &str = "desk";
const ITEMS_FILE: &str = "items.json";
const PROPOSED_RULES_FILE: &str = "proposed-rules.json";
const HOST_RULES_FILE: &str = "standing-rules.json";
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

fn read_list_file(dir: &Path, filename: &str) -> Result<Vec<Value>, String> {
    let Some(raw) = open_private_regular_read(&dir.join(filename), MAX_INDEX_BYTES)? else {
        return Ok(Vec::new());
    };
    let parsed: Value = serde_json::from_slice(&raw)
        .map_err(|e| format!("desk {filename} invalid JSON: {e}"))?;
    let Some(items) = parsed.get("items").and_then(Value::as_array) else {
        return Err(format!("desk {filename} missing items array"));
    };
    Ok(items.clone())
}

fn write_list_file(dir: &Path, filename: &str, mut items: Vec<Value>) -> Result<(), String> {
    items.sort_by(|a, b| {
        let bu = b.get("updatedAtMs").and_then(Value::as_u64).unwrap_or(0);
        let au = a.get("updatedAtMs").and_then(Value::as_u64).unwrap_or(0);
        bu.cmp(&au).then_with(|| {
            let ai = a.get("id").and_then(Value::as_str).unwrap_or("");
            let bi = b.get("id").and_then(Value::as_str).unwrap_or("");
            ai.cmp(bi)
        })
    });
    if items.len() > MAX_INDEX_ITEMS {
        items.truncate(MAX_INDEX_ITEMS);
    }
    let payload = json!({ "version": 1, "items": items });
    let bytes = serde_json::to_vec_pretty(&payload)
        .map_err(|e| format!("cannot serialize desk {filename}: {e}"))?;
    write_atomic_private(dir, filename, &bytes)?;
    Ok(())
}

/// Validates host-owned `standing-rules.json` read-only if present (fail closed on symlink,
/// group/other-writable, or bad JSON). Never writes to it.
#[cfg(test)]
fn check_host_standing_rules(dir: &Path) -> Result<usize, String> {
    let Some(raw) = open_private_regular_read(&dir.join(HOST_RULES_FILE), MAX_INDEX_BYTES)? else {
        return Ok(0);
    };
    let parsed: Value = serde_json::from_slice(&raw)
        .map_err(|e| format!("desk {HOST_RULES_FILE} invalid JSON: {e}"))?;
    let Some(rules) = parsed.as_array() else {
        return Err(format!("desk {HOST_RULES_FILE} must be a JSON array"));
    };
    Ok(rules.len())
}

fn read_needs_you_readonly(state_dir: &Path) -> Vec<Value> {
    let Ok(Some(raw)) = open_private_regular_read(&state_dir.join("state.json"), MAX_STATE_JSON_BYTES)
    else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&raw) else {
        return Vec::new();
    };
    parsed
        .get("needsYou")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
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
            (n as usize).min(MAX_INDEX_ITEMS)
        }
    };

    let now = now_ms();
    let needs_you = read_needs_you_readonly(state_dir);
    let Some(dir) = check_existing_private_subdir(state_dir, DESK_DIR_NAME)? else {
        return Ok(json!({
            "version": 1,
            "items": [],
            "needsYou": needs_you,
            "total": 0,
            "truncated": false,
        }));
    };

    // Fail closed if host-owned standing-rules.json exists and is unsafe/corrupt.
    if let Some(raw) = open_private_regular_read(&dir.join(HOST_RULES_FILE), MAX_INDEX_BYTES)? {
        let parsed: Value = serde_json::from_slice(&raw)
            .map_err(|e| format!("desk {HOST_RULES_FILE} invalid JSON: {e}"))?;
        if !parsed.is_array() {
            return Err(format!("desk {HOST_RULES_FILE} must be a JSON array"));
        }
    }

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
                r.get("state").and_then(Value::as_str) == Some("proposed")
                    && room_filter
                        .is_none_or(|rm| r.get("scopeSpace").and_then(Value::as_str) == Some(rm))
            })
            .collect();
        items.extend(rules);
    }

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
        return Err(format!("options must have between {min_len} and {MAX_OPTIONS} entries"));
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
    if detail.len() > MAX_DETAIL_CHARS || detail.contains('\0') {
        return Err(format!("detail must be at most {MAX_DETAIL_CHARS} bytes with no NUL"));
    }
    let options = parse_options(args.get("options"), 1)?;
    let room = parse_optional_room(args)?;
    let node_id = parse_optional_node_id(args)?;
    let ttl_ms = parse_ttl_ms(args)?;
    let attributes = parse_attributes(args)?;

    let now = now_ms();
    let id = match args.get("id") {
        None | Some(Value::Null) => mint_desk_id("dec", &title, now),
        Some(v) => {
            let s = v.as_str().ok_or("id must be a string")?;
            if !is_valid_id(s) {
                return Err("id must be 1-64 ASCII letters, digits, '_' or '-' starting with alphanumeric".into());
            }
            s.to_owned()
        }
    };

    let dir = ensure_private_subdir(state_dir, DESK_DIR_NAME)?;
    let mut items = read_list_file(&dir, ITEMS_FILE)?;
    let prev_rev = items
        .iter()
        .find(|it| it.get("id").and_then(Value::as_str) == Some(id.as_str()))
        .and_then(|it| it.get("sourceRevision").and_then(Value::as_u64))
        .unwrap_or(0);
    let source_revision = prev_rev.saturating_add(1);
    let expires_at_ms = now.saturating_add(ttl_ms);

    let payload = json!({
        "id": id,
        "title": title,
        "detail": detail,
        "options": options,
        "room": room,
        "nodeId": node_id,
        "sourceRevision": source_revision,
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
        return Err(format!("questions must have between 1 and {MAX_QUESTIONS} entries"));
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
                return Err("id must be 1-64 ASCII letters, digits, '_' or '-' starting with alphanumeric".into());
            }
            s.to_owned()
        }
    };

    let dir = ensure_private_subdir(state_dir, DESK_DIR_NAME)?;
    let mut items = read_list_file(&dir, ITEMS_FILE)?;
    let prev_rev = items
        .iter()
        .find(|it| it.get("id").and_then(Value::as_str) == Some(id.as_str()))
        .and_then(|it| it.get("sourceRevision").and_then(Value::as_u64))
        .unwrap_or(0);
    let source_revision = prev_rev.saturating_add(1);
    let expires_at_ms = now.saturating_add(ttl_ms);

    let payload = json!({
        "id": id,
        "title": title,
        "questions": questions,
        "room": room,
        "nodeId": node_id,
        "sourceRevision": source_revision,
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
        return Err("action_kind must be 1-64 ASCII letters, digits, '_' or '-' starting with alphanumeric".into());
    }
    let tool_or_surface = args
        .get("tool_or_surface")
        .and_then(Value::as_str)
        .ok_or("tool_or_surface is required")?;
    if !is_valid_id(tool_or_surface) {
        return Err("tool_or_surface must be 1-64 ASCII letters, digits, '_' or '-' starting with alphanumeric".into());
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
    if let Some(floor) = classify_human_floor(&attributes, action_kind, None, now, true) {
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
        "actionKind": action_kind,
        "toolOrSurface": tool_or_surface,
        "scopeSpace": scope_space,
        "expiresAtMs": expires_at_ms,
    });
    let rule_digest = compute_input_digest("standing_rule", &payload);

    let dir = ensure_private_subdir(state_dir, DESK_DIR_NAME)?;
    let mut proposals = read_list_file(&dir, PROPOSED_RULES_FILE)?;

    let mut record = json!({
        "id": rule_id,
        "ruleId": rule_id,
        "kind": DeskItemKind::RuleProposal,
        "title": title,
        "actionKind": action_kind,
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

pub(crate) fn desk_tool_definitions() -> Value {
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
                    "attributes": { "type": "object" }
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
                    "attributes": { "type": "object" }
                },
                "required": ["title", "action_kind", "tool_or_surface"],
                "additionalProperties": false
            }
        }
    ])
}

#[allow(dead_code)]
fn _check_record_cap() -> usize {
    let _ = check_private_subdir as fn(&Path, &str) -> Result<std::path::PathBuf, String>;
    MAX_RECORD_BYTES
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::{McpRole, parse_role, serve_stdio};
    use std::fs;
    use std::io::{BufReader, Cursor};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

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

        // Human-floor rule proposals refused outright.
        assert_eq!(lines[5]["result"]["isError"], true);
        assert_eq!(lines[6]["result"]["isError"], true);

        let listed: Value = serde_json::from_str(lines[7]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(listed["total"], 3);
        assert_eq!(listed["needsYou"].as_array().unwrap().len(), 1);

        // Mutation tools do not exist (-32602).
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
    fn desk_fails_closed_on_symlink_and_group_writable_host_rules() {
        let dir = temp_dir("hostrules");
        let ddir = ensure_private_subdir(&dir, DESK_DIR_NAME).unwrap();
        let outside = dir.join("outside.json");
        fs::write(&outside, "[]").unwrap();
        let host_path = ddir.join(HOST_RULES_FILE);
        std::os::unix::fs::symlink(&outside, &host_path).unwrap();
        assert!(call_desk_list_pending(&dir, &json!({})).is_err());

        fs::remove_file(&host_path).unwrap();
        fs::write(&host_path, "[]").unwrap();
        fs::set_permissions(&host_path, fs::Permissions::from_mode(0o664)).unwrap();
        assert!(call_desk_list_pending(&dir, &json!({})).is_err());

        fs::set_permissions(&host_path, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(check_host_standing_rules(&ddir).unwrap(), 0);
        assert!(call_desk_list_pending(&dir, &json!({})).is_ok());

        let _ = fs::remove_dir_all(&dir);
    }
}
