//! Host-injected stdio JSON-RPC 2.0 MCP servers (`astrolabe-ctl mcp --role <folio|panes|desk>`).
//!
//! Keeping all built-in roles inside `astrolabe-ctl` keeps `Astrolabe.app/Contents/Helpers`
//! strictly to the three signed helper binaries (`astrolabe-relay`, `astrolabe-ctl`,
//! `astrolabe-hook`). None of these roles connects to `operator.sock` or exposes approval or
//! shell-launch operations.

use astrolabe_protocol::{LOCAL_NODE_ID, StudyProfile, is_valid_node_id};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MCP_USAGE: &str = "usage: astrolabe-ctl mcp --role <folio|panes|desk>";
const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_BODY_BYTES: usize = 512 * 1024;
pub(crate) const MAX_RECORD_BYTES: usize = 64 * 1024;
const MAX_INDEX_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_INDEX_ITEMS: usize = 200;
/// What `folio_list` returns without a `limit`: the newest few, so a call lands in an agent's
/// context small. `total` and `truncated` tell it when to ask for more.
pub(crate) const DEFAULT_LIST_ITEMS: usize = 20;
pub(crate) const MAX_TITLE_CHARS: usize = 200;
const MAX_SUMMARY_CHARS: usize = 500;
pub(crate) const MAX_ROOM_BYTES: usize = 128;
const MAX_ID_LEN: usize = 64;
const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26"];
const FOLIO_KINDS: &[&str] = &["brief", "walkthrough", "table", "diagram", "proposal", "note"];
const PANES_SOCKET_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_PANES_REPLY_BYTES: usize = 4 * 1024 * 1024;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpRole {
    Folio,
    Panes,
    Desk,
}

impl McpRole {
    fn server_name(self) -> &'static str {
        match self {
            Self::Folio => "study-folio",
            Self::Panes => "study-panes",
            Self::Desk => "study-desk",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Framing {
    Unknown,
    ContentLength,
    Line,
}

pub fn parse_role(args: &[String]) -> Result<McpRole, String> {
    let mut role: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--role" {
            let Some(val) = args.get(i + 1) else {
                return Err(MCP_USAGE.into());
            };
            if role.is_some() {
                return Err(MCP_USAGE.into());
            }
            role = Some(val.as_str());
            i += 2;
        } else if let Some(val) = args[i].strip_prefix("--role=") {
            if role.is_some() {
                return Err(MCP_USAGE.into());
            }
            role = Some(val);
            i += 1;
        } else {
            return Err(MCP_USAGE.into());
        }
    }
    match role {
        Some("folio") => Ok(McpRole::Folio),
        Some("panes") => Ok(McpRole::Panes),
        Some("desk") => Ok(McpRole::Desk),
        _ => Err(MCP_USAGE.into()),
    }
}

pub fn mcp_main(args: &[String]) -> ExitCode {
    let role = match parse_role(args) {
        Ok(r) => r,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };
    let state_dir = crate::state_dir();
    if !state_dir.is_absolute() {
        eprintln!("[astrolabe-ctl] mcp ({}): state dir must be absolute: {}", role.server_name(), state_dir.display());
        return ExitCode::from(2);
    }
    let app_home = default_app_home();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    if let Err(e) = serve_stdio(role, &state_dir, app_home.as_deref(), &mut reader, &mut writer) {
        eprintln!("[astrolabe-ctl] mcp ({}): {e}", role.server_name());
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn euid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

pub(crate) fn passwd_home() -> Option<PathBuf> {
    // SAFETY: getpwuid_r fills caller-owned buffers; buffer size falls back to 16 KiB.
    unsafe {
        let uid = libc::getuid();
        let mut pwd = std::mem::zeroed::<libc::passwd>();
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        let mut size = libc::sysconf(libc::_SC_GETPW_R_SIZE_MAX);
        if size <= 0 {
            size = 16 * 1024;
        }
        let mut buf = vec![0u8; size as usize];
        let rc = libc::getpwuid_r(
            uid,
            &mut pwd,
            buf.as_mut_ptr().cast::<libc::c_char>(),
            buf.len(),
            &mut result,
        );
        if rc != 0 || result.is_null() || pwd.pw_dir.is_null() {
            return None;
        }
        let bytes = std::ffi::CStr::from_ptr(pwd.pw_dir).to_bytes();
        if bytes.is_empty() {
            return None;
        }
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
    }
}

fn default_app_home() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = env("ASTROLABE_HOME").or_else(|| env("HERDR_APP_HOME")) {
        return Some(dir);
    }
    let home = passwd_home()?;
    if let Some(xdg) = env("XDG_CONFIG_HOME") {
        return Some(xdg.join("astrolabe"));
    }
    Some(home.join(".config/astrolabe"))
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(crate) fn is_invisible(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{061C}'
                | '\u{115F}'
                | '\u{1160}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202F}'
                | '\u{2060}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E007F}'
        )
}

pub(crate) fn sanitize_single_line(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_whitespace() || ch == '\u{2028}' || ch == '\u{2029}' {
            if !prev_space && count < max_chars {
                out.push(' ');
                count += 1;
                prev_space = true;
            }
            continue;
        }
        if is_invisible(ch) {
            continue;
        }
        if count >= max_chars {
            break;
        }
        out.push(ch);
        count += 1;
        prev_space = false;
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

fn ensure_private_dir(path: &Path, strict_0700: bool) -> Result<(), String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(path)
                .map_err(|e| format!("cannot create directory {}: {e}", path.display()))?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("cannot chmod directory {}: {e}", path.display()))?;
            fs::symlink_metadata(path)
                .map_err(|e| format!("cannot inspect directory {}: {e}", path.display()))?
        }
        Err(e) => return Err(format!("cannot inspect directory {}: {e}", path.display())),
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!("{} must be a regular directory", path.display()));
    }
    let uid = euid();
    if meta.uid() != uid {
        return Err(format!(
            "{} is owned by uid {}, expected {uid}",
            path.display(),
            meta.uid()
        ));
    }
    let mode = meta.mode() & 0o777;
    if strict_0700 {
        if mode & 0o077 != 0 {
            return Err(format!(
                "{} must be private (mode 0700), got {mode:o}",
                path.display()
            ));
        }
    } else if mode & 0o022 != 0 {
        return Err(format!(
            "{} must not be group/other-writable (mode {mode:o})",
            path.display()
        ));
    }
    Ok(())
}

pub(crate) fn check_existing_private_subdir(
    state_dir: &Path,
    subdir: &str,
) -> Result<Option<PathBuf>, String> {
    let dir = state_dir.join(subdir);
    match fs::symlink_metadata(&dir) {
        Ok(_) => check_private_subdir(state_dir, subdir).map(Some),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot inspect {}: {e}", dir.display())),
    }
}

pub(crate) fn check_private_subdir(state_dir: &Path, subdir: &str) -> Result<PathBuf, String> {
    let uid = euid();
    let dir = state_dir.join(subdir);
    for leaf in [state_dir, dir.as_path()] {
        let meta = fs::symlink_metadata(leaf)
            .map_err(|e| format!("cannot inspect {}: {e}", leaf.display()))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!("{} must be a non-symlink directory", leaf.display()));
        }
        if meta.uid() != uid {
            return Err(format!(
                "{} is owned by uid {}, expected {uid}",
                leaf.display(),
                meta.uid()
            ));
        }
        if meta.mode() & 0o022 != 0 {
            return Err(format!(
                "{} must not be group/other-writable (mode {:o})",
                leaf.display(),
                meta.mode() & 0o777
            ));
        }
    }
    let resolved = dir
        .canonicalize()
        .map_err(|e| format!("cannot canonicalize {}: {e}", dir.display()))?;
    let mut cur = resolved.as_path();
    loop {
        let meta = fs::symlink_metadata(cur)
            .map_err(|e| format!("cannot inspect {}: {e}", cur.display()))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!("{} must be a non-symlink directory", cur.display()));
        }
        let mode = meta.mode() & 0o777;
        let sticky = meta.mode() & 0o1000 != 0;
        if meta.uid() != uid && meta.uid() != 0 {
            return Err(format!("{} is owned by unexpected uid {}", cur.display(), meta.uid()));
        }
        if mode & 0o022 != 0 && !(sticky && meta.uid() == 0) {
            return Err(format!(
                "{} is writable by other users (mode {mode:o})",
                cur.display()
            ));
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent == cur {
            break;
        }
        cur = parent;
    }
    Ok(resolved)
}

pub(crate) fn ensure_private_subdir(state_dir: &Path, subdir: &str) -> Result<PathBuf, String> {
    ensure_private_dir(state_dir, false)?;
    let dir = state_dir.join(subdir);
    ensure_private_dir(&dir, true)?;
    check_private_subdir(state_dir, subdir)
}

fn check_existing_private_folio_dir(state_dir: &Path) -> Result<Option<PathBuf>, String> {
    check_existing_private_subdir(state_dir, "folio")
}

fn check_private_folio_dir(state_dir: &Path) -> Result<PathBuf, String> {
    check_private_subdir(state_dir, "folio")
}

fn ensure_folio_dir(state_dir: &Path) -> Result<PathBuf, String> {
    ensure_private_subdir(state_dir, "folio")
}

pub(crate) fn open_private_regular_read(path: &Path, max_bytes: usize) -> Result<Option<Vec<u8>>, String> {
    let mut opts = OpenOptions::new();
    opts.read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let mut file = match opts.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) if {
            let raw = e.raw_os_error();
            #[cfg(any(
                target_os = "macos",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd"
            ))]
            let is_symlink = raw == Some(libc::ELOOP) || raw == Some(libc::EFTYPE);
            #[cfg(not(any(
                target_os = "macos",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd"
            )))]
            let is_symlink = raw == Some(libc::ELOOP);
            is_symlink
        } => {
            return Err(format!("{} must not be a symlink", path.display()));
        }
        Err(e) => return Err(format!("cannot open {}: {e}", path.display())),
    };
    let meta = file
        .metadata()
        .map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    let uid = euid();
    if meta.uid() != uid {
        return Err(format!(
            "{} is owned by uid {}, expected {uid}",
            path.display(),
            meta.uid()
        ));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(format!(
            "{} must not be group/other-writable (mode {:o})",
            path.display(),
            meta.mode() & 0o777
        ));
    }
    if meta.len() > max_bytes as u64 {
        return Err(format!(
            "{} exceeds {max_bytes} bytes",
            path.display()
        ));
    }
    let mut buf = Vec::with_capacity(meta.len().min(max_bytes as u64) as usize);
    (&mut file)
        .take((max_bytes as u64) + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if buf.len() > max_bytes {
        return Err(format!("{} exceeds {max_bytes} bytes", path.display()));
    }
    Ok(Some(buf))
}

pub(crate) fn write_atomic_private(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let target = dir.join(name);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".tmp-{}-{seq}-{name}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)
        .map_err(|e| format!("cannot create temp file {}: {e}", tmp.display()))?;
    if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot write {}: {e}", target.display()));
    }
    drop(file);
    if let Err(e) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot replace {}: {e}", target.display()));
    }
    Ok(target)
}

fn mint_folio_id(title: &str, ts_ms: u64) -> String {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut hasher = Sha256::new();
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(ts_ms.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    hasher.update(title.as_bytes());
    let digest = hasher.finalize();
    format!(
        "folio-{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    )
}

fn read_index_items(dir: &Path) -> Result<Vec<Value>, String> {
    let Some(raw) = open_private_regular_read(&dir.join("index.json"), MAX_INDEX_BYTES)? else {
        return Ok(Vec::new());
    };
    let parsed: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("folio index.json invalid JSON: {e}"))?;
    let Some(items) = parsed.get("items").and_then(Value::as_array) else {
        return Err("folio index.json missing items array".into());
    };
    Ok(items.clone())
}

fn write_index_items(dir: &Path, mut items: Vec<Value>) -> Result<(), String> {
    items.sort_by(|a, b| {
        let bu = b.get("updatedAtMs").and_then(Value::as_u64).unwrap_or(0);
        let au = a.get("updatedAtMs").and_then(Value::as_u64).unwrap_or(0);
        bu.cmp(&au)
            .then_with(|| {
                let bi = b.get("id").and_then(Value::as_str).unwrap_or("");
                let ai = a.get("id").and_then(Value::as_str).unwrap_or("");
                ai.cmp(bi)
            })
    });
    if items.len() > MAX_INDEX_ITEMS {
        items.truncate(MAX_INDEX_ITEMS);
    }
    let payload = json!({
        "version": 1,
        "items": items,
    });
    let bytes = serde_json::to_vec_pretty(&payload)
        .map_err(|e| format!("cannot serialize folio index: {e}"))?;
    write_atomic_private(dir, "index.json", &bytes)?;
    Ok(())
}

pub(crate) fn validate_node_id_for_profile(
    node_id: &str,
    profile: StudyProfile,
) -> Result<(), String> {
    if !is_valid_node_id(node_id) {
        return Err("node_id must be 1-64 ASCII letters, digits, '.', '_' or '-'".into());
    }
    if !profile.allows_node_id(node_id) {
        return Err(format!(
            "non-local node_id {node_id:?} is refused under work profile"
        ));
    }
    Ok(())
}

fn call_folio_publish(state_dir: &Path, args: &Value) -> Result<Value, String> {
    let raw_title = args
        .get("title")
        .and_then(Value::as_str)
        .ok_or("title is required")?;
    let title = sanitize_single_line(raw_title, MAX_TITLE_CHARS);
    if title.is_empty() {
        return Err("title must not be empty".into());
    }

    let body = args
        .get("body")
        .and_then(Value::as_str)
        .ok_or("body is required")?;
    if body.len() > MAX_BODY_BYTES {
        return Err(format!("body exceeds {MAX_BODY_BYTES} bytes"));
    }
    if body.contains('\0') {
        return Err("body must not contain NUL bytes".into());
    }

    let kind = match args.get("kind") {
        None | Some(Value::Null) => "note",
        Some(v) => {
            let s = v.as_str().ok_or("kind must be a string")?;
            if !FOLIO_KINDS.contains(&s) {
                return Err(format!(
                    "invalid kind {s:?}; expected one of {}",
                    FOLIO_KINDS.join(", ")
                ));
            }
            s
        }
    };

    let summary = match args.get("summary") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = sanitize_single_line(v.as_str().ok_or("summary must be a string")?, MAX_SUMMARY_CHARS);
            (!s.is_empty()).then_some(s)
        }
    };

    let room = match args.get("room") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = v.as_str().ok_or("room must be a string")?.trim();
            if s.is_empty() {
                None
            } else if s.len() > MAX_ROOM_BYTES || s.chars().any(is_invisible) {
                return Err("room must be at most 128 visible characters".into());
            } else {
                Some(s.to_owned())
            }
        }
    };

    let node_id = match args.get("node_id") {
        None | Some(Value::Null) => LOCAL_NODE_ID.to_owned(),
        Some(v) => {
            let s = v.as_str().ok_or("node_id must be a string")?;
            validate_node_id_for_profile(s, StudyProfile::from_env_or_compiled())?;
            s.to_owned()
        }
    };

    let now = now_ms();
    let id = match args.get("id") {
        None | Some(Value::Null) => mint_folio_id(&title, now),
        Some(v) => {
            let s = v.as_str().ok_or("id must be a string")?;
            if !is_valid_id(s) {
                return Err("id must be 1-64 ASCII letters, digits, '_' or '-' starting with alphanumeric".into());
            }
            s.to_owned()
        }
    };

    let dir = ensure_folio_dir(state_dir)?;
    // A record that can't be read is refused like the index below: written over, it would start
    // again as version 1, made now.
    let existing = open_private_regular_read(&dir.join(format!("{id}.json")), MAX_RECORD_BYTES)?
        .map(|raw| {
            serde_json::from_slice::<serde_json::Map<String, Value>>(&raw)
                .map_err(|e| format!("corrupt folio record for {id:?}: {e}; nothing was published, use another id"))
        })
        .transpose()?;
    let (version, created_at_ms) = match existing {
        Some(prev) => (
            prev.get("version")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .saturating_add(1),
            prev.get("createdAtMs").and_then(Value::as_u64).unwrap_or(now),
        ),
        None => (1, now),
    };

    let mut sha = Sha256::new();
    sha.update(body.as_bytes());
    let body_sha256 = format!("{:x}", sha.finalize());

    let mut record = json!({
        "id": id,
        "kind": kind,
        "title": title,
        "version": version,
        "createdAtMs": created_at_ms,
        "updatedAtMs": now,
        "nodeId": node_id,
        "bodyBytes": body.len(),
        "bodySha256": body_sha256,
        "bodyFile": format!("{id}.md"),
    });
    if let Some(s) = summary {
        record["summary"] = Value::String(s);
    }
    if let Some(r) = room {
        record["room"] = Value::String(r);
    }

    // Read and validate existing index before writing deliverable files so a
    // corrupt or unreadable index never leaves unindexed files behind.
    let mut items = read_index_items(&dir)?;
    write_atomic_private(&dir, &format!("{id}.md"), body.as_bytes())?;
    let record_bytes = serde_json::to_vec_pretty(&record)
        .map_err(|e| format!("cannot serialize folio record: {e}"))?;
    write_atomic_private(&dir, &format!("{id}.json"), &record_bytes)?;

    items.retain(|it| it.get("id").and_then(Value::as_str) != Some(id.as_str()));
    items.push(record.clone());
    write_index_items(&dir, items)?;

    Ok(record)
}

fn call_folio_list(state_dir: &Path, args: &Value) -> Result<Value, String> {
    let Some(dir) = check_existing_private_folio_dir(state_dir)? else {
        return Ok(json!({ "version": 1, "items": [], "total": 0, "truncated": false }));
    };

    let kind_filter = match args.get("kind") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = v.as_str().ok_or("kind must be a string")?;
            if !FOLIO_KINDS.contains(&s) {
                return Err(format!("invalid kind {s:?}"));
            }
            Some(s)
        }
    };
    let room_filter = match args.get("room") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or("room must be a string")?),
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

    // The index is kept newest updated first, so the first `limit` matches are the newest.
    let mut items: Vec<Value> = read_index_items(&dir)?
        .into_iter()
        .filter(|item| {
            kind_filter.is_none_or(|k| item.get("kind").and_then(Value::as_str) == Some(k))
                && room_filter.is_none_or(|r| item.get("room").and_then(Value::as_str) == Some(r))
        })
        .collect();
    let total = items.len();
    items.truncate(limit);
    Ok(json!({
        "version": 1,
        "items": items,
        "total": total,
        "truncated": total > limit,
    }))
}

fn call_folio_get(state_dir: &Path, args: &Value) -> Result<Value, String> {
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .ok_or("id is required")?;
    if !is_valid_id(id) {
        return Err("id must be 1-64 ASCII letters, digits, '_' or '-' starting with alphanumeric".into());
    }
    let Some(dir) = check_existing_private_folio_dir(state_dir)? else {
        return Err(format!("folio item {id:?} not found"));
    };
    let Some(record_bytes) = open_private_regular_read(&dir.join(format!("{id}.json")), MAX_RECORD_BYTES)?
    else {
        return Err(format!("folio item {id:?} not found"));
    };
    let mut record: Value =
        serde_json::from_slice(&record_bytes).map_err(|e| format!("corrupt folio record: {e}"))?;
    let Some(body_bytes) = open_private_regular_read(&dir.join(format!("{id}.md")), MAX_BODY_BYTES)?
    else {
        return Err(format!("folio body for {id:?} not found"));
    };
    let body = String::from_utf8(body_bytes).map_err(|_| "folio body is not valid UTF-8")?;
    record["body"] = Value::String(body);
    Ok(record)
}

fn connect_app_socket(app_home: Option<&Path>) -> Result<UnixStream, String> {
    let Some(home) = app_home else {
        return Err("HERDR_APP_HOME could not be resolved".into());
    };
    let sock_path = home.join("herdr-app.sock");
    let meta = fs::symlink_metadata(&sock_path)
        .map_err(|e| format!("cannot inspect control socket {}: {e}", sock_path.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_socket() {
        return Err(format!("{} is not a non-symlink Unix socket", sock_path.display()));
    }
    let uid = euid();
    if meta.uid() != uid {
        return Err(format!(
            "{} is owned by uid {}, expected {uid}",
            sock_path.display(),
            meta.uid()
        ));
    }
    let stream = UnixStream::connect(&sock_path)
        .map_err(|e| format!("cannot connect to {}: {e}", sock_path.display()))?;
    // Verify peer uid matches our own euid where supported.
    verify_peer_euid(&stream, uid)?;
    let _ = stream.set_read_timeout(Some(PANES_SOCKET_TIMEOUT));
    let _ = stream.set_write_timeout(Some(PANES_SOCKET_TIMEOUT));
    Ok(stream)
}

#[cfg(target_os = "macos")]
fn verify_peer_euid(stream: &UnixStream, expected: u32) -> Result<(), String> {
    let mut euid_out: libc::uid_t = 0;
    let mut egid_out: libc::gid_t = 0;
    // SAFETY: valid fd and output pointers.
    let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut euid_out, &mut egid_out) };
    if rc != 0 {
        return Err("cannot verify control socket peer uid".into());
    }
    if euid_out != expected {
        return Err(format!("control socket peer uid {euid_out} != expected {expected}"));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn verify_peer_euid(stream: &UnixStream, expected: u32) -> Result<(), String> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: valid fd and buffer matching socklen.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err("cannot verify control socket peer uid".into());
    }
    if cred.uid != expected {
        return Err(format!("control socket peer uid {} != expected {expected}", cred.uid));
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn verify_peer_euid(_stream: &UnixStream, _expected: u32) -> Result<(), String> {
    Err("control socket peer verification unsupported on this platform".into())
}

fn send_app_command(app_home: Option<&Path>, payload: &Value) -> Result<Value, String> {
    let mut stream = connect_app_socket(app_home)?;
    let mut line = serde_json::to_vec(payload).map_err(|e| format!("serialize failed: {e}"))?;
    line.push(b'\n');
    stream
        .write_all(&line)
        .map_err(|e| format!("control socket write failed: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("control socket flush failed: {e}"))?;
    let mut reply = String::new();
    let mut reader = BufReader::new(stream).take((MAX_PANES_REPLY_BYTES as u64) + 1);
    reader
        .read_line(&mut reply)
        .map_err(|e| format!("control socket read failed: {e}"))?;
    if reply.len() > MAX_PANES_REPLY_BYTES {
        return Err("control socket reply exceeded size limit".into());
    }
    if reply.trim().is_empty() {
        return Err("control socket closed without replying".into());
    }
    serde_json::from_str(reply.trim()).map_err(|e| format!("invalid control socket JSON: {e}"))
}

fn call_panes_list(app_home: Option<&Path>) -> Result<Value, String> {
    send_app_command(app_home, &json!({ "ls": true }))
}

fn call_panes_focus(app_home: Option<&Path>, args: &Value) -> Result<Value, String> {
    let pane = args
        .get("pane")
        .and_then(Value::as_str)
        .ok_or("pane is required")?;
    if !is_valid_id(pane) {
        return Err("pane must be 1-64 ASCII letters, digits, '_' or '-' starting with alphanumeric".into());
    }
    send_app_command(
        app_home,
        &json!({ "do": "pane.focus", "args": { "pane": pane } }),
    )
}

fn find_active_tab_mod_pane(world: &Value, mod_name: &str) -> Option<String> {
    let spaces = world.get("spaces")?.as_array()?;
    let active_space = spaces
        .iter()
        .find(|s| s.get("active").and_then(Value::as_bool) == Some(true))?;
    let tabs = active_space.get("tabs")?.as_array()?;
    let active_tab = tabs
        .iter()
        .find(|t| t.get("active").and_then(Value::as_bool) == Some(true))?;
    let mods = active_tab.get("mods")?.as_array()?;
    for entry in mods {
        if entry.get("mod").and_then(Value::as_str) == Some(mod_name)
            && let Some(pane) = entry.get("pane").and_then(Value::as_str)
            && is_valid_id(pane)
        {
            return Some(pane.to_owned());
        }
    }
    None
}

fn call_panes_open_folio(
    state_dir: &Path,
    app_home: Option<&Path>,
    args: &Value,
) -> Result<Value, String> {
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .ok_or("id is required")?;
    if !is_valid_id(id) {
        return Err("id must be 1-64 ASCII letters, digits, '_' or '-' starting with alphanumeric".into());
    }
    let direction = match args.get("direction") {
        None | Some(Value::Null) => "right",
        Some(v) => match v.as_str() {
            Some("right") => "right",
            Some("down") => "down",
            _ => return Err("direction must be \"right\" or \"down\"".into()),
        },
    };
    let view = match args.get("view") {
        None | Some(Value::Null) => "folio",
        Some(v) => match v.as_str() {
            Some("folio") => "folio",
            Some("doc") => "doc",
            _ => return Err("view must be \"folio\" or \"doc\"".into()),
        },
    };

    let dir = check_private_folio_dir(state_dir)?;
    let md_path = dir.join(format!("{id}.md"));
    let Some(_bytes) = open_private_regular_read(&md_path, MAX_BODY_BYTES)? else {
        return Err(format!("folio item {id:?} does not exist"));
    };

    if view == "doc" {
        let split_args = json!({
            "direction": direction,
            "mod": "astrolabe-doc",
            "props": {
                "file": md_path.to_string_lossy(),
                "untrusted": true,
            }
        });
        return send_app_command(app_home, &json!({ "do": "pane.split", "args": split_args }));
    }

    let prev_seq = open_private_regular_read(&dir.join("open.json"), MAX_RECORD_BYTES)?
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|v| v.get("seq").and_then(Value::as_u64))
        .filter(|&s| s < 9_007_199_254_740_991)
        .unwrap_or(0);
    let seq = now_ms().max(prev_seq.saturating_add(1));
    let open_bytes = serde_json::to_vec(&json!({ "id": id, "seq": seq }))
        .map_err(|e| format!("cannot serialize folio open.json: {e}"))?;
    write_atomic_private(&dir, "open.json", &open_bytes)?;

    let split_args = json!({
        "direction": direction,
        "mod": "astrolabe-folio",
        "props": {
            "id": id,
        }
    });

    if let Ok(world) = call_panes_list(app_home)
        && let Some(pane) = find_active_tab_mod_pane(&world, "astrolabe-folio")
        && let Ok(focused) = send_app_command(
            app_home,
            &json!({ "do": "pane.focus", "args": { "pane": pane } }),
        )
        && focused.get("error").is_none()
    {
        return Ok(focused);
    }

    send_app_command(app_home, &json!({ "do": "pane.split", "args": split_args }))
}

fn tool_definitions(role: McpRole) -> Value {
    match role {
        McpRole::Folio => json!([
            {
                "name": "folio_publish",
                "description": "Publish or update a versioned markdown deliverable on the Study Folio shelf.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Optional slug (1-64 ASCII letters, digits, '_' or '-'). Minted if omitted." },
                        "kind": { "type": "string", "enum": FOLIO_KINDS },
                        "title": { "type": "string" },
                        "summary": { "type": "string" },
                        "room": { "type": "string" },
                        "node_id": { "type": "string" },
                        "body": { "type": "string", "description": "UTF-8 markdown body (max 512 KiB)." }
                    },
                    "required": ["title", "body"],
                    "additionalProperties": false
                }
            },
            {
                "name": "folio_list",
                "description": format!(
                    "List deliverables on the Study Folio shelf, newest updated first. Returns the newest {DEFAULT_LIST_ITEMS} unless `limit` asks for more (up to {MAX_INDEX_ITEMS}); `total` counts every match and `truncated` is true when some were left out."
                ),
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "kind": { "type": "string", "enum": FOLIO_KINDS },
                        "room": { "type": "string" },
                        "limit": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": MAX_INDEX_ITEMS,
                            "default": DEFAULT_LIST_ITEMS,
                            "description": format!("How many to return, newest first (default {DEFAULT_LIST_ITEMS})."),
                        }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "folio_get",
                "description": "Fetch metadata and markdown body for a single Study Folio deliverable by id.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" }
                    },
                    "required": ["id"],
                    "additionalProperties": false
                }
            }
        ]),
        McpRole::Panes => json!([
            {
                "name": "panes_list",
                "description": "List spaces, tabs, and panes in the active Astrolabe window.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            },
            {
                "name": "panes_focus",
                "description": "Focus an existing pane in Astrolabe by pane id.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "pane": { "type": "string" }
                    },
                    "required": ["pane"],
                    "additionalProperties": false
                }
            },
            {
                "name": "panes_open_folio",
                "description": "Open a published Study Folio deliverable alongside the active view (reuses an open Folio pane in the active tab via open.json + pane.focus when view=\"folio\"; untrusted doc mode when view=\"doc\").",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "direction": { "type": "string", "enum": ["right", "down"] },
                        "view": { "type": "string", "enum": ["folio", "doc"] }
                    },
                    "required": ["id"],
                    "additionalProperties": false
                }
            }
        ]),
        McpRole::Desk => crate::desk::desk_tool_definitions(),
    }
}

fn tool_result_ok(data: Value) -> Value {
    let text = serde_json::to_string(&data).unwrap_or_else(|_| "{}".into());
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    })
}

fn tool_result_err(msg: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": msg }],
        "isError": true
    })
}

fn handle_request(
    role: McpRole,
    state_dir: &Path,
    app_home: Option<&Path>,
    req: &Value,
) -> Option<Value> {
    let obj = req.as_object()?;
    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return id.map(|id| {
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32600, "message": "Invalid Request: missing method" }
            })
        });
    };

    // Notifications carry no `id` and never emit a response frame.
    let id = id?;
    let params = obj.get("params").unwrap_or(&Value::Null);

    let result = match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_PROTOCOL_VERSION);
            let version = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
                requested
            } else {
                DEFAULT_PROTOCOL_VERSION
            };
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": role.server_name(),
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions(role) })),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32602, "message": "Invalid params: missing tool name" }
                }));
            };
            let args = params.get("arguments").unwrap_or(&Value::Null);
            let empty_obj = json!({});
            let args_obj = if args.is_null() { &empty_obj } else { args };
            if !args_obj.is_object() {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32602, "message": "Invalid params: arguments must be an object" }
                }));
            }
            let outcome = match (role, name) {
                (McpRole::Folio, "folio_publish") => call_folio_publish(state_dir, args_obj),
                (McpRole::Folio, "folio_list") => call_folio_list(state_dir, args_obj),
                (McpRole::Folio, "folio_get") => call_folio_get(state_dir, args_obj),
                (McpRole::Panes, "panes_list") => call_panes_list(app_home),
                (McpRole::Panes, "panes_focus") => call_panes_focus(app_home, args_obj),
                (McpRole::Panes, "panes_open_folio") => {
                    call_panes_open_folio(state_dir, app_home, args_obj)
                }
                (McpRole::Desk, "desk_list_pending") => {
                    crate::desk::call_desk_list_pending(state_dir, args_obj)
                }
                (McpRole::Desk, "desk_request_decision") => {
                    crate::desk::call_desk_request_decision(state_dir, args_obj)
                }
                (McpRole::Desk, "desk_post_slate") => {
                    crate::desk::call_desk_post_slate(state_dir, args_obj)
                }
                (McpRole::Desk, "desk_propose_rule") => {
                    crate::desk::call_desk_propose_rule(state_dir, args_obj)
                }
                _ => {
                    return Some(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": format!("Unknown tool {name:?}") }
                    }));
                }
            };
            Ok(match outcome {
                Ok(data) => tool_result_ok(data),
                Err(msg) => tool_result_err(msg),
            })
        }
        _ => Err((-32601, format!("Method not found: {method}"))),
    };

    Some(match result {
        Ok(res) => json!({ "jsonrpc": "2.0", "id": id, "result": res }),
        Err((code, message)) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
        }
    })
}

fn read_bounded_line<R: BufRead>(reader: &mut R, limit: usize) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let n = reader.take((limit as u64) + 1).read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame exceeds {limit} bytes"),
        ));
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn read_next_message<R: BufRead>(
    reader: &mut R,
    framing: &mut Framing,
) -> Result<Option<String>, String> {
    loop {
        let Some(line) = read_bounded_line(reader, MAX_FRAME_BYTES)
            .map_err(|e| format!("read error: {e}"))?
        else {
            return Ok(None);
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let is_header = trimmed.len() >= 15
            && trimmed.as_bytes()[..15].eq_ignore_ascii_case(b"content-length:");
        if *framing == Framing::Unknown {
            *framing = if is_header {
                Framing::ContentLength
            } else {
                Framing::Line
            };
        }
        if *framing == Framing::Line {
            return Ok(Some(trimmed.to_owned()));
        }
        if !is_header {
            return Err("expected Content-Length header".into());
        }
        let mut content_length: Option<usize> = Some(
            trimmed[15..]
                .trim()
                .parse::<usize>()
                .map_err(|_| "invalid Content-Length value")?,
        );
        let mut header_count = 1usize;
        loop {
            let Some(hdr) = read_bounded_line(reader, 16 * 1024)
                .map_err(|e| format!("header read error: {e}"))?
            else {
                return Err("unexpected EOF while reading headers".into());
            };
            if hdr.trim().is_empty() {
                break;
            }
            header_count += 1;
            if header_count > MAX_HEADERS {
                return Err(format!("too many headers (max {MAX_HEADERS})"));
            }
            if hdr.len() >= 15
                && hdr.as_bytes()[..15].eq_ignore_ascii_case(b"content-length:")
            {
                content_length = Some(
                    hdr[15..]
                        .trim()
                        .parse::<usize>()
                        .map_err(|_| "invalid Content-Length value")?,
                );
            }
        }
        let len = content_length.ok_or("missing Content-Length header")?;
        if len > MAX_FRAME_BYTES {
            return Err(format!("Content-Length {len} exceeds {MAX_FRAME_BYTES} bytes"));
        }
        let mut body = vec![0u8; len];
        reader
            .read_exact(&mut body)
            .map_err(|e| format!("body read error: {e}"))?;
        let text = String::from_utf8(body).map_err(|_| "message body is not valid UTF-8")?;
        return Ok(Some(text));
    }
}

fn write_message<W: Write>(writer: &mut W, framing: Framing, msg: &Value) -> Result<(), String> {
    let body = serde_json::to_vec(msg).map_err(|e| format!("serialize error: {e}"))?;
    match framing {
        Framing::ContentLength => {
            write!(writer, "Content-Length: {}\r\n\r\n", body.len())
                .and_then(|()| writer.write_all(&body))
                .and_then(|()| writer.flush())
                .map_err(|e| format!("write error: {e}"))
        }
        Framing::Line | Framing::Unknown => writer
            .write_all(&body)
            .and_then(|()| writer.write_all(b"\n"))
            .and_then(|()| writer.flush())
            .map_err(|e| format!("write error: {e}")),
    }
}

pub fn serve_stdio<R: BufRead, W: Write>(
    role: McpRole,
    state_dir: &Path,
    app_home: Option<&Path>,
    reader: &mut R,
    writer: &mut W,
) -> Result<(), String> {
    let mut framing = Framing::Unknown;
    while let Some(raw) = read_next_message(reader, &mut framing)? {
        let req: Value = match serde_json::from_str(&raw) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                write_message(writer, framing, &err)?;
                continue;
            }
        };
        if let Some(resp) = handle_request(role, state_dir, app_home, &req) {
            write_message(writer, framing, &resp)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::os::unix::net::UnixListener;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "am-mcp-{tag}-{}-{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    #[test]
    fn parses_role_flags() {
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        assert_eq!(parse_role(&s(&["--role", "folio"])).unwrap(), McpRole::Folio);
        assert_eq!(parse_role(&s(&["--role=panes"])).unwrap(), McpRole::Panes);
        for bad in [
            &[][..],
            &["--role"],
            &["--role", "other"],
            &["--role", "folio", "--role", "panes"],
            &["--bogus"],
        ] {
            assert!(parse_role(&s(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn folio_round_trip_versioning_and_validation() {
        let dir = temp_dir("folio");
        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}).to_string(),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}).to_string(),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"folio_publish","arguments":{"id":"brief-1","kind":"brief","title":"Morning\u{202e} Brief","summary":"Summary","room":"desk","node_id":"compute-east","body":"# Hello\n\nWorld."}}}).to_string(),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"folio_publish","arguments":{"id":"brief-1","kind":"brief","title":"Morning Brief v2","body":"# Updated"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"folio_list","arguments":{"kind":"brief"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"folio_get","arguments":{"id":"brief-1"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"folio_get","arguments":{"id":"../secret"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"folio_publish","arguments":{"id":"bad-node","title":"X","node_id":"../bad","body":"x"}}}).to_string(),
        ]
        .join("\n");
        let mut reader = BufReader::new(Cursor::new(input.into_bytes()));
        let mut out = Vec::new();
        serve_stdio(McpRole::Folio, &dir, None, &mut reader, &mut out).unwrap();

        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        // Notification produced no response.
        assert_eq!(lines.len(), 8);
        assert_eq!(lines[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(lines[0]["result"]["serverInfo"]["name"], "study-folio");
        assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 3);

        let v1: Value = serde_json::from_str(lines[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(v1["version"], 1);
        assert_eq!(v1["title"], "Morning Brief");
        assert_eq!(v1["nodeId"], "compute-east");

        let v2: Value = serde_json::from_str(lines[3]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(v2["version"], 2);
        assert_eq!(v2["createdAtMs"], v1["createdAtMs"]);
        assert_eq!(v2["nodeId"], "local");

        let listed: Value = serde_json::from_str(lines[4]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(listed["items"].as_array().unwrap().len(), 1);
        assert_eq!(listed["items"][0]["id"], "brief-1");
        assert_eq!(listed["total"], 1);
        assert_eq!(listed["truncated"], false);

        let got: Value = serde_json::from_str(lines[5]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(got["body"], "# Updated");

        assert_eq!(lines[6]["result"]["isError"], true);
        assert_eq!(lines[7]["result"]["isError"], true);

        let fdir = dir.join("folio");
        assert_eq!(fs::symlink_metadata(&fdir).unwrap().mode() & 0o777, 0o700);
        assert_eq!(fs::symlink_metadata(fdir.join("brief-1.md")).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::symlink_metadata(fdir.join("brief-1.json")).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::symlink_metadata(fdir.join("index.json")).unwrap().mode() & 0o777, 0o600);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn folio_list_returns_the_newest_twenty_unless_asked_for_more() {
        let dir = temp_dir("folio-list");
        for i in 0..MAX_INDEX_ITEMS {
            let args = json!({
                "id": format!("item-{i:03}"),
                "kind": if i % 2 == 0 { "brief" } else { "note" },
                "title": format!("Deliverable number {i} for the morning review"),
                "summary": "A short summary of what this deliverable covers and why it matters.",
                "room": "desk",
                "body": "# Body\n\nText.",
            });
            call_folio_publish(&dir, &args).unwrap();
        }
        let list = |args: Value| call_folio_list(&dir, &args).unwrap();
        let ids = |v: &Value| -> Vec<String> {
            v["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|it| it["id"].as_str().unwrap().to_string())
                .collect()
        };

        let default = list(json!({}));
        assert_eq!(
            default["items"].as_array().unwrap().len(),
            DEFAULT_LIST_ITEMS
        );
        assert_eq!(default["total"], MAX_INDEX_ITEMS);
        assert_eq!(default["truncated"], true);
        let all = list(json!({ "limit": MAX_INDEX_ITEMS }));
        assert_eq!(all["items"].as_array().unwrap().len(), MAX_INDEX_ITEMS);
        assert_eq!(all["truncated"], false);
        // The default is the newest slice of the full list.
        assert_eq!(ids(&default), ids(&all)[..DEFAULT_LIST_ITEMS].to_vec());

        // `total` counts matches after the filters, before the limit.
        let briefs = list(json!({ "kind": "brief", "limit": 5 }));
        assert_eq!(briefs["items"].as_array().unwrap().len(), 5);
        assert_eq!(briefs["total"], MAX_INDEX_ITEMS / 2);
        assert_eq!(briefs["truncated"], true);
        let exact = list(json!({ "kind": "brief", "limit": MAX_INDEX_ITEMS / 2 }));
        assert_eq!(exact["truncated"], false);

        let bytes = |v: &Value| tool_result_ok(v.clone()).to_string().len();
        eprintln!(
            "folio_list result bytes, {MAX_INDEX_ITEMS}-item shelf: default {} (was {} with no limit)",
            bytes(&default),
            bytes(&all)
        );
        assert!(bytes(&default) * 5 < bytes(&all));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn content_length_framing_round_trips() {
        let dir = temp_dir("cl");
        let req = json!({"jsonrpc":"2.0","id":"a","method":"ping"}).to_string();
        let framed = format!("Content-Length: {}\r\n\r\n{req}", req.len());
        let mut reader = BufReader::new(Cursor::new(framed.into_bytes()));
        let mut out = Vec::new();
        serve_stdio(McpRole::Folio, &dir, None, &mut reader, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("Content-Length: "), "{text:?}");
        assert!(text.contains("\"id\":\"a\""), "{text:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn panes_server_lists_focuses_and_opens_existing_folio_untrusted() {
        let dir = temp_dir("panes");
        let sock_dir = temp_dir("sock");
        let sock_path = sock_dir.join("herdr-app.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600)).unwrap();
        listener.set_nonblocking(true).unwrap();

        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while seen.len() < 3 && std::time::Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let mut line = String::new();
                        BufReader::new(&stream).read_line(&mut line).unwrap();
                        let parsed: Value = serde_json::from_str(line.trim()).unwrap();
                        seen.push(parsed);
                        stream.write_all(b"{\"ok\":true}\n").unwrap();
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("mock listener accept failed: {e}"),
                }
            }
            seen
        });

        let published = call_folio_publish(
            &dir,
            &json!({"id":"note-1","title":"Plan","body":"Body"}),
        )
        .unwrap();
        assert_eq!(published["id"], "note-1");

        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"panes_list","arguments":{}}}).to_string(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"panes_focus","arguments":{"pane":"p1"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"panes_open_folio","arguments":{"id":"note-1","direction":"down","view":"doc"}}}).to_string(),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"panes_open_folio","arguments":{"id":"missing-1"}}}).to_string(),
        ]
        .join("\n");
        let mut reader = BufReader::new(Cursor::new(input.into_bytes()));
        let mut out = Vec::new();
        serve_stdio(McpRole::Panes, &dir, Some(&sock_dir), &mut reader, &mut out).unwrap();

        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines[0]["result"]["isError"], false, "panes_list failed: {:?}", lines[0]);
        assert_eq!(lines[1]["result"]["isError"], false, "panes_focus failed: {:?}", lines[1]);
        assert_eq!(lines[2]["result"]["isError"], false, "panes_open_folio failed: {:?}", lines[2]);
        assert_eq!(lines[3]["result"]["isError"], true, "missing folio should fail: {:?}", lines[3]);

        let seen = server.join().unwrap();
        assert_eq!(seen.len(), 3, "expected 3 mock socket requests, got {seen:?}");
        assert_eq!(seen[0], json!({"ls": true}));
        assert_eq!(seen[1], json!({"do": "pane.focus", "args": {"pane": "p1"}}));
        assert_eq!(seen[2]["do"], "pane.split");
        assert_eq!(seen[2]["args"]["direction"], "down");
        assert_eq!(seen[2]["args"]["mod"], "astrolabe-doc");
        assert_eq!(seen[2]["args"]["props"]["untrusted"], true);

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&sock_dir);
    }

    #[test]
    fn panes_open_folio_writes_monotonic_open_json_and_reuses_active_tab_folio_pane() {
        let dir = temp_dir("open-reuse");
        let sock_dir = temp_dir("open-sock");
        let sock_path = sock_dir.join("herdr-app.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600)).unwrap();
        listener.set_nonblocking(true).unwrap();

        let ls_replies = std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from([
            // 1st call: Folio only on an inactive tab -> must split, not steal focus.
            json!({
                "spaces": [{
                    "active": true,
                    "tabs": [
                        { "active": false, "mods": [{ "pane": "p-old", "mod": "astrolabe-folio" }] },
                        { "active": true, "mods": [{ "pane": "p-doc", "mod": "astrolabe-doc" }] }
                    ]
                }]
            }),
            // 2nd call: Folio already open in the active tab -> must focus p9.
            json!({
                "spaces": [{
                    "active": true,
                    "tabs": [
                        { "active": true, "mods": [{ "pane": "p9", "mod": "astrolabe-folio" }] }
                    ]
                }]
            }),
            // 3rd call: Folio appears open, then pane.focus returns error -> falls back to split.
            json!({
                "spaces": [{
                    "active": true,
                    "tabs": [
                        { "active": true, "mods": [{ "pane": "p-gone", "mod": "astrolabe-folio" }] }
                    ]
                }]
            }),
        ])));
        let replies_clone = std::sync::Arc::clone(&ls_replies);

        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while seen.len() < 7 && std::time::Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let mut line = String::new();
                        BufReader::new(&stream).read_line(&mut line).unwrap();
                        let parsed: Value = serde_json::from_str(line.trim()).unwrap();
                        let reply = if parsed.get("ls").is_some() {
                            replies_clone.lock().unwrap().pop_front().unwrap_or(json!({"spaces":[]}))
                        } else if parsed.pointer("/args/pane").and_then(Value::as_str) == Some("p-gone") {
                            json!({"error": "no such pane"})
                        } else {
                            json!({"ok": true})
                        };
                        seen.push(parsed);
                        stream.write_all(format!("{reply}\n").as_bytes()).unwrap();
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("mock listener accept failed: {e}"),
                }
            }
            seen
        });

        call_folio_publish(&dir, &json!({"id":"note-a","title":"A","body":"Body A"})).unwrap();
        call_folio_publish(&dir, &json!({"id":"note-b","title":"B","body":"Body B"})).unwrap();

        let open_path = dir.join("folio/open.json");
        let read_open = || -> Value {
            serde_json::from_slice(&fs::read(&open_path).unwrap()).unwrap()
        };

        // 1st open: splits because inactive tab is ignored.
        let r1 = call_panes_open_folio(&dir, Some(&sock_dir), &json!({"id":"note-a"})).unwrap();
        assert_eq!(r1["ok"], true);
        let o1 = read_open();
        assert_eq!(o1["id"], "note-a");
        assert_eq!(fs::symlink_metadata(&open_path).unwrap().mode() & 0o777, 0o600);
        let seq1 = o1["seq"].as_u64().unwrap();
        assert!(seq1 > 0);

        // 2nd open: reuses p9 via pane.focus and bumps seq monotonically.
        let r2 = call_panes_open_folio(&dir, Some(&sock_dir), &json!({"id":"note-b"})).unwrap();
        assert_eq!(r2["ok"], true);
        let o2 = read_open();
        assert_eq!(o2["id"], "note-b");
        assert!(o2["seq"].as_u64().unwrap() > seq1);

        // 3rd open: focus fails -> falls back to pane.split.
        let r3 = call_panes_open_folio(&dir, Some(&sock_dir), &json!({"id":"note-a","direction":"down"})).unwrap();
        assert_eq!(r3["ok"], true);
        let o3 = read_open();
        assert_eq!(o3["id"], "note-a");
        assert!(o3["seq"].as_u64().unwrap() > o2["seq"].as_u64().unwrap());

        let seen = server.join().unwrap();
        assert_eq!(seen.len(), 7, "got {seen:?}");
        assert_eq!(seen[0], json!({"ls": true}));
        assert_eq!(seen[1]["do"], "pane.split");
        assert_eq!(seen[1]["args"]["mod"], "astrolabe-folio");
        assert_eq!(seen[2], json!({"ls": true}));
        assert_eq!(seen[3], json!({"do": "pane.focus", "args": {"pane": "p9"}}));
        assert_eq!(seen[4], json!({"ls": true}));
        assert_eq!(seen[5], json!({"do": "pane.focus", "args": {"pane": "p-gone"}}));
        assert_eq!(seen[6]["do"], "pane.split");
        assert_eq!(seen[6]["args"]["direction"], "down");

        // Symlinked open.json fails closed before sending any socket command.
        let outside = dir.join("outside.json");
        fs::write(&outside, r#"{"id":"x","seq":1}"#).unwrap();
        fs::remove_file(&open_path).unwrap();
        std::os::unix::fs::symlink(&outside, &open_path).unwrap();
        let sym_err = call_panes_open_folio(&dir, Some(&sock_dir), &json!({"id":"note-a"})).unwrap_err();
        assert!(sym_err.contains("symlink"), "expected symlink error, got: {sym_err}");

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&sock_dir);
    }

    #[test]
    fn folio_refuses_symlink_record() {
        let dir = temp_dir("symlink");
        let fdir = ensure_folio_dir(&dir).unwrap();
        let target = dir.join("outside.md");
        fs::write(&target, "secret").unwrap();
        std::os::unix::fs::symlink(&target, fdir.join("sym.md")).unwrap();
        assert!(open_private_regular_read(&fdir.join("sym.md"), MAX_BODY_BYTES).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn folio_refuses_group_writable_file_and_corrupt_index_overwrite() {
        let dir = temp_dir("hardening");
        let fdir = ensure_folio_dir(&dir).unwrap();
        let writable = fdir.join("gw.md");
        fs::write(&writable, "body").unwrap();
        fs::set_permissions(&writable, fs::Permissions::from_mode(0o620)).unwrap();
        assert!(open_private_regular_read(&writable, MAX_BODY_BYTES).is_err());

        fs::write(fdir.join("index.json"), "{not-json").unwrap();
        fs::set_permissions(fdir.join("index.json"), fs::Permissions::from_mode(0o600)).unwrap();
        let err = call_folio_publish(&dir, &json!({"id":"keep","title":"Keep","body":"x"}))
            .unwrap_err();
        assert!(err.contains("corrupt") || err.contains("index"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn folio_publish_refuses_a_corrupt_record_and_changes_nothing() {
        let dir = temp_dir("corrupt-record");
        call_folio_publish(&dir, &json!({"id":"keep","title":"Keep","body":"first"})).unwrap();
        let fdir = dir.join("folio");
        let index = fs::read(fdir.join("index.json")).unwrap();
        for bad in ["{\"version\": 4, \"createdAt", "", "[]"] {
            fs::write(fdir.join("keep.json"), bad).unwrap();
            let err = call_folio_publish(&dir, &json!({"id":"keep","title":"Keep","body":"second"})).unwrap_err();
            assert!(err.contains("corrupt folio record for \"keep\""), "{err}");
            assert_eq!(fs::read_to_string(fdir.join("keep.json")).unwrap(), bad);
            assert_eq!(fs::read_to_string(fdir.join("keep.md")).unwrap(), "first");
            assert_eq!(fs::read(fdir.join("index.json")).unwrap(), index);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn folio_ensure_refuses_non_0700_dir() {
        let dir = temp_dir("mode755");
        let fdir = dir.join("folio");
        fs::create_dir_all(&fdir).unwrap();
        fs::set_permissions(&fdir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(ensure_folio_dir(&dir).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn framing_handles_multibyte_utf8_and_caps_headers() {
        // Multi-byte UTF-8 line where byte index 15 splits a codepoint must not panic.
        let line = "éééééééééééééé\n";
        let mut reader = BufReader::new(Cursor::new(line.as_bytes()));
        let mut framing = Framing::Unknown;
        assert_eq!(read_next_message(&mut reader, &mut framing).unwrap().as_deref(), Some("éééééééééééééé"));

        let mut flood = String::from("Content-Length: 2\r\n");
        for i in 0..70 {
            flood.push_str(&format!("X-H{i}: v\r\n"));
        }
        flood.push_str("\r\n{}");
        let mut reader2 = BufReader::new(Cursor::new(flood.into_bytes()));
        let mut framing2 = Framing::Unknown;
        assert!(read_next_message(&mut reader2, &mut framing2).unwrap_err().contains("too many headers"));
    }

    #[test]
    fn validate_node_id_enforces_study_profile() {
        assert!(validate_node_id_for_profile("local", StudyProfile::Home).is_ok());
        assert!(validate_node_id_for_profile("compute-east", StudyProfile::Home).is_ok());
        assert!(validate_node_id_for_profile("local", StudyProfile::Work).is_ok());
        assert!(
            validate_node_id_for_profile("compute-east", StudyProfile::Work)
                .unwrap_err()
                .contains("work profile")
        );
        assert!(validate_node_id_for_profile("../bad", StudyProfile::Home).is_err());
    }
}
