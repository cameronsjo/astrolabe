//! FORK(astrolabe): the Astrolabe relay's `operator.sock` client. Approvals are
//! sent only by the native approval card (`astrolabe_card.rs`), from a click
//! on a button the card drew itself; no mod JavaScript reaches approval paths.
//! `start_session` sends `session_new` for `session.start` (`fork_session.rs`).
//!
//! Requests are the JSON lines `astrolabe-ctl` writes to the relay's
//! `operator.sock` (astrolabe-protocol `OperatorRequest`, internally tagged by
//! `op`); an approve also carries `shown`, the raw text the card displayed,
//! which the relay compares with its own item before resolving it. Docs:
//! `docs/fork/CHANGES.md` § Astrolabe approvals.

use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::Duration;

/// Starts the line under a relay error that says what to do next. The relay sends that
/// step as `hint` beside `error` (astrolabe `ErrorCode::hint`); an older relay sends none.
pub const HINT_PREFIX: &str = "Next: ";

/// The relay's `hint` in `reply`, when it sent a non-blank one.
pub fn hint_of(reply: &Value) -> Option<&str> {
    reply.get("hint").and_then(Value::as_str).map(str::trim).filter(|h| !h.is_empty())
}

/// `error` with the relay's next step on a second line, when there is one. Text that
/// carries a hint this way is split again for drawing by [`split_hint`]. Line breaks in
/// `error` become spaces, so only a hint the relay sent can start the second line.
pub fn with_hint(error: String, hint: Option<&str>) -> String {
    let error = if error.contains('\n') { error.replace('\n', " ") } else { error };
    match hint {
        Some(hint) => format!("{error}\n{HINT_PREFIX}{hint}"),
        None => error,
    }
}

/// Splits [`with_hint`] text into the error and the hint (without its prefix).
pub fn split_hint(text: &str) -> (&str, Option<&str>) {
    match text.split_once(&format!("\n{HINT_PREFIX}")) {
        Some((error, hint)) => (error, Some(hint)),
        None => (text, None),
    }
}

/// The relay socket protocol this app speaks (astrolabe `PROTOCOL_VERSION`, CAM-2821): the
/// hello on `session.sock`, and `protocol` on every `operator.sock` line.
pub const RELAY_PROTOCOL: u32 = 1;

/// The oldest relay protocol a Chat works with. A relay from before the hello has none.
/// Only the chat pane's hello checks it: `operator.sock` answers are not compared to it,
/// so approvals keep working with an older relay that still reads their lines.
pub const MIN_RELAY_PROTOCOL: u32 = 1;

/// What to do when the app and the relay don't match (astrolabe `version_mismatch` hint).
const MISMATCH_HINT: &str = "Update Herdr and the relay to the same release.";

/// The error for a relay older than [`MIN_RELAY_PROTOCOL`]; `found` is `None` for a relay
/// from before the hello.
pub fn relay_too_old(found: Option<u32>) -> String {
    let what = match found {
        Some(p) => format!("it speaks protocol {p}"),
        None => "it predates the version hello".to_owned(),
    };
    with_hint(
        format!("The Astrolabe relay is older than this app: {what}, and this app needs protocol {MIN_RELAY_PROTOCOL}"),
        Some(MISMATCH_HINT),
    )
}

/// `line` with this app's [`RELAY_PROTOCOL`] added as a top-level `protocol` (CAM-2821).
/// `operator.sock` takes one request per connection, so the version rides on the request.
/// A relay from before the hello ignores the field.
#[cfg(unix)]
fn with_protocol(line: &str) -> String {
    let body = line.trim_end_matches('\n');
    match serde_json::from_str::<Value>(body) {
        Ok(Value::Object(mut map)) => {
            map.insert("protocol".into(), RELAY_PROTOCOL.into());
            format!("{}{}", Value::Object(map), &line[body.len()..])
        }
        _ => line.to_owned(),
    }
}

/// Whether `reply` is a relay from before the hello refusing a line it can't read: it
/// carries no `protocol`, and such a relay words every unreadable line "invalid request".
/// A line this app got wrong reads the same way there; only such an old relay says it.
#[cfg(unix)]
fn older_relay_refused(reply: &Value) -> bool {
    reply.get("protocol").is_none()
        && reply.get("ok").and_then(Value::as_bool) == Some(false)
        && reply.get("error").and_then(Value::as_str).is_some_and(|e| e.starts_with("invalid request"))
}

/// Longest approval or option id the relay is sent.
const ID_MAX: usize = 128;

/// Longest `shown` string sent other than the detail; a longer one is refused, never cut.
pub const SHOWN_MAX: usize = 4096;

/// Longest `shown.detail` sent: all the review modal lays out, so the operator can have
/// read every byte that is approved. A Claude tool's detail is its whole input (a file
/// write's content), so this is well past [`SHOWN_MAX`]. A longer one is refused, never
/// cut. The relay reads request lines up to 1 MiB (astrolabe `REQUEST_LINE_MAX`), which
/// holds this detail even with every byte JSON-escaped to six.
pub const DETAIL_MAX: usize = 64 << 10;

/// Connect, write and read each give up after this long.
#[cfg(unix)]
const IO_TIMEOUT: Duration = Duration::from_secs(2);

/// Read timeout for `session_new`, which spawns a harness child process.
#[cfg(unix)]
const START_IO_TIMEOUT: Duration = Duration::from_secs(10);

/// The relay answers with one short JSON line; anything longer is cut here.
#[cfg(unix)]
const REPLY_MAX: u64 = 64 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Approve,
    Deny,
}

/// What the card displayed when the operator clicked, as it read it from the
/// `state.json` item (before any escaping for display). Field order is the
/// wire order. Contract v2 is six strings, each compared byte for byte; v3
/// (`v: 3`) adds `cwd`, the folder "Runs in" showed (`""` when none). Send v3
/// only when the relay lists 3 in `state.json` `shownVersions`: an older relay
/// refuses the unknown fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Shown {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v: Option<u32>,
    pub title: String,
    pub detail: String,
    pub option_label: String,
    pub session_id: String,
    pub harness: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// The `shown` contract version that carries `cwd` (astrolabe `SHOWN_V3`).
pub const SHOWN_V3: u32 = 3;

impl Shown {
    fn fields(&self) -> [(&'static str, &str); 7] {
        [
            ("title", &self.title),
            ("detail", &self.detail),
            ("option_label", &self.option_label),
            ("session_id", &self.session_id),
            ("harness", &self.harness),
            ("kind", &self.kind),
            ("cwd", self.cwd.as_deref().unwrap_or_default()),
        ]
    }
}

/// ASCII letters and digits, `_ - : .`, 1 to 128 characters: what the relay's
/// ids are made of, and nothing that could leave the JSON string.
fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= ID_MAX && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.'))
}

/// The line written to `operator.sock`, newline included: `astrolabe-ctl`'s
/// approve line plus `shown`, or its deny line unchanged.
pub fn request_line(decision: Decision, id: &str, option_id: Option<&str>, shown: Option<&Shown>) -> Result<String, String> {
    if !valid_id(id) {
        return Err(format!("approval id {id:?} is not 1-{ID_MAX} characters of A-Z a-z 0-9 _ - : ."));
    }
    match decision {
        Decision::Approve => {
            let option = option_id.ok_or("approve needs the option id that was clicked")?;
            if !valid_id(option) {
                return Err(format!("option id {option:?} is not 1-{ID_MAX} characters of A-Z a-z 0-9 _ - : ."));
            }
            let shown = shown.ok_or("approve needs shown: {title, detail, option_label, session_id, harness, kind}")?;
            if let Some((key, text, max)) = shown
                .fields()
                .into_iter()
                .map(|(key, text)| (key, text, if key == "detail" { DETAIL_MAX } else { SHOWN_MAX }))
                .find(|(_, text, max)| text.len() > *max)
            {
                return Err(format!("shown.{key} is {} bytes, over the {max}-byte limit", text.len()));
            }
            let shown = serde_json::to_string(shown).map_err(|e| e.to_string())?;
            // Field order as serde writes `OperatorRequest::Approve`: tag, id, option_id, then shown.
            Ok(format!("{{\"op\":\"approve\",\"id\":{},\"option_id\":{},\"shown\":{shown}}}\n", Value::from(id), Value::from(option)))
        }
        Decision::Deny => Ok(format!("{{\"op\":\"deny\",\"id\":{}}}\n", Value::from(id))),
    }
}

/// Longest deny reason sent, in characters (astrolabe `DENY_REASON_MAX`).
pub const DENY_REASON_MAX: usize = 2000;

/// The Deny line with the operator's `reason` for the agent (CAM-2385): the
/// plain deny line when the reason is empty after trimming. Over
/// [`DENY_REASON_MAX`] characters is refused here, never cut; the relay
/// checks the rest (control and invisible characters) and says why.
pub fn deny_line(id: &str, reason: Option<&str>) -> Result<String, String> {
    let plain = request_line(Decision::Deny, id, None, None)?;
    let Some(reason) = reason.map(str::trim).filter(|r| !r.is_empty()) else {
        return Ok(plain);
    };
    let chars = reason.chars().count();
    if chars > DENY_REASON_MAX {
        return Err(format!("the reason is {chars} characters, over the {DENY_REASON_MAX}-character limit"));
    }
    // Field order as serde writes `OperatorRequest::Deny`: tag, id, then reason.
    Ok(format!("{{\"op\":\"deny\",\"id\":{},\"reason\":{}}}\n", Value::from(id), Value::from(reason)))
}

/// This account's home directory, from the password database, never `$HOME`:
/// an environment variable would let whatever started this app point the card
/// at another `state.json` or approvals at another socket.
#[cfg(unix)]
pub fn account_home() -> Result<PathBuf, String> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;
    let mut size = 4096;
    loop {
        let mut buf = vec![0u8; size];
        // SAFETY: an all-zero passwd is a valid value for the out-parameter;
        // getpwuid_r fills it with pointers into buf.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call and buf.len() is its true size.
        let rc = unsafe { libc::getpwuid_r(libc::getuid(), &mut pwd, buf.as_mut_ptr().cast(), buf.len(), &mut found) };
        if rc == libc::ERANGE && size < (1 << 20) {
            size *= 4;
            continue;
        }
        if rc != 0 || found.is_null() || pwd.pw_dir.is_null() {
            return Err(format!("could not read this account's home directory (getpwuid_r returned {rc})"));
        }
        // SAFETY: pw_dir is non-null and points at a NUL-terminated string inside buf, which lives until the end of this scope.
        let home = PathBuf::from(OsStr::from_bytes(unsafe { CStr::from_ptr(pwd.pw_dir) }.to_bytes()));
        if !home.is_absolute() {
            return Err(format!("this account's home directory {} is not absolute", home.display()));
        }
        return Ok(home);
    }
}

/// The relay's default state dir, `<home>/.local/state/astrolabe`, never
/// `ASTROLABE_STATE_DIR`.
#[cfg(unix)]
pub fn state_dir() -> Result<PathBuf, String> {
    account_home().map(|home| home.join(".local/state/astrolabe"))
}

/// The relay's `operator.sock`.
#[cfg(unix)]
pub fn operator_socket_path() -> Result<PathBuf, String> {
    state_dir().map(|dir| dir.join("operator.sock"))
}

#[cfg(unix)]
/// Connects to `sock`; on failure, the message and whether no relay was listening
/// (no socket, or refused).
fn connect_unix(sock: &Path) -> Result<std::os::unix::net::UnixStream, (String, bool)> {
    // std has no connect timeout for Unix sockets; a full backlog can block, so connect on a helper thread.
    let (tx, rx) = std::sync::mpsc::channel();
    let path = sock.to_owned();
    std::thread::spawn(move || {
        let _ = tx.send(std::os::unix::net::UnixStream::connect(path));
    });
    match rx.recv_timeout(IO_TIMEOUT) {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(e)) => Err((
            format!("could not connect to the Astrolabe relay at {}: {e}", sock.display()),
            matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused),
        )),
        Err(_) => Err((format!("connecting to the Astrolabe relay at {} timed out after {}s", sock.display(), IO_TIMEOUT.as_secs()), false)),
    }
}

/// The relay's executable, the only process approvals may be written to:
/// `<home>/.local/bin/astrolabe-relay`.
#[cfg(unix)]
pub fn relay_exe() -> Result<PathBuf, String> {
    account_home().map(|home| home.join(".local/bin/astrolabe-relay"))
}

#[cfg(target_os = "macos")]
mod ffi {
    /// `audit_token_t` from <bsm/audit.h>: eight 32-bit words (the relay's own shape).
    #[repr(C)]
    #[derive(Debug, Clone, Copy, Default)]
    pub struct AuditToken {
        pub val: [u32; 8],
    }

    unsafe extern "C" {
        /// libproc (libSystem): path of the process the token names, or <= 0
        /// when that exact process (pid + pidversion) no longer exists.
        pub fn proc_pidpath_audittoken(token: *mut AuditToken, buffer: *mut libc::c_void, buffersize: u32) -> libc::c_int;
    }
}

/// The executable of the process listening on the other end of `stream`, by
/// its audit token (`LOCAL_PEERTOKEN`), so a pid reused after the listener
/// exited is not mistaken for it.
#[cfg(target_os = "macos")]
pub fn peer_exe(stream: &std::os::unix::net::UnixStream) -> Result<PathBuf, String> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStringExt;
    let mut token = ffi::AuditToken::default();
    let mut len = std::mem::size_of::<ffi::AuditToken>() as libc::socklen_t;
    // SAFETY: token is a valid 32-byte audit_token_t and len holds its exact
    // size, which is what LOCAL_PEERTOKEN writes; the fd is a live socket.
    let rc = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERTOKEN, (&mut token as *mut ffi::AuditToken).cast(), &mut len) };
    if rc != 0 {
        return Err(format!("getsockopt(LOCAL_PEERTOKEN) failed: {}", std::io::Error::last_os_error()));
    }
    if len as usize != std::mem::size_of::<ffi::AuditToken>() {
        return Err(format!("getsockopt(LOCAL_PEERTOKEN) returned {len} bytes"));
    }
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: token is a valid audit token and buf is writable for the length passed.
    let n = unsafe { ffi::proc_pidpath_audittoken(&mut token, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return Err(format!("proc_pidpath_audittoken failed: {}", std::io::Error::last_os_error()));
    }
    buf.truncate(n as usize);
    Ok(PathBuf::from(std::ffi::OsString::from_vec(buf)))
}

/// Off macOS there is no audit token: the listener can't be identified.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn peer_exe(_stream: &std::os::unix::net::UnixStream) -> Result<PathBuf, String> {
    Err("Astrolabe approvals check the relay by its macOS audit token; this platform has none".into())
}

/// Whether the listener `got` is the relay `want` names. Both are resolved
/// first (a symlinked `~/.local`); a path that doesn't resolve is compared as given.
pub fn peer_allowed(got: &Path, want: &Path) -> Result<(), String> {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    if real(got) == real(want) {
        Ok(())
    } else {
        Err(format!("refused: operator.sock is held by {}, not the Astrolabe relay ({})", got.display(), want.display()))
    }
}

/// Writes `line` to the relay at `sock` and returns its one-line JSON answer.
/// With `relay`, the listener must be that executable, checked before
/// anything is written. Blocking: call it off the UI thread.
#[cfg(unix)]
pub fn send(sock: &Path, line: &str, relay: Option<&Path>) -> Result<Value, String> {
    send_with_timeout(sock, line, relay, IO_TIMEOUT)
}

#[cfg(unix)]
fn send_with_timeout(
    sock: &Path,
    line: &str,
    relay: Option<&Path>,
    read_timeout: Duration,
) -> Result<Value, String> {
    exchange(sock, line, relay, read_timeout).map_err(|e| e.message)
}

/// A request that got no answer, and whether it may be sent again. A refused peer,
/// a timeout or a bad answer is never sent again (`cut_off: None`).
#[cfg(unix)]
struct NoAnswer {
    message: String,
    cut_off: Option<Cut>,
}

/// How the relay cut a request off.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cut {
    /// No relay was listening, or the write failed: the relay never read the request.
    Unsent,
    /// The relay closed the connection after the request was written. An idle exit
    /// racing the request does this, but so could a relay that started the session and
    /// then failed, so it is sent again only once that relay is gone.
    Unanswered,
}

#[cfg(unix)]
fn exchange(sock: &Path, line: &str, relay: Option<&Path>, read_timeout: Duration) -> Result<Value, NoAnswer> {
    use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
    let other = |message: String| NoAnswer { message, cut_off: None };
    let cut = |message: String, how: Cut| NoAnswer { message, cut_off: Some(how) };
    let closed = |e: &std::io::Error| matches!(e.kind(), ErrorKind::ConnectionReset | ErrorKind::BrokenPipe | ErrorKind::UnexpectedEof);
    let stream = connect_unix(sock).map_err(|(message, refused)| NoAnswer { message, cut_off: refused.then_some(Cut::Unsent) })?;
    if let Some(want) = relay {
        peer_allowed(&peer_exe(&stream).map_err(other)?, want).map_err(other)?;
    }
    stream.set_read_timeout(Some(read_timeout)).map_err(|e| other(e.to_string()))?;
    stream.set_write_timeout(Some(IO_TIMEOUT)).map_err(|e| other(e.to_string()))?;
    (&stream).write_all(with_protocol(line).as_bytes()).map_err(|e| {
        let message = format!("writing to the Astrolabe relay failed: {e}");
        if closed(&e) { cut(message, Cut::Unsent) } else { other(message) }
    })?;
    let mut reply = String::new();
    BufReader::new((&stream).take(REPLY_MAX)).read_line(&mut reply).map_err(|e| {
        let message = format!("reading the Astrolabe relay's answer failed: {e}");
        if closed(&e) { cut(message, Cut::Unanswered) } else { other(message) }
    })?;
    if reply.trim().is_empty() {
        return Err(cut("the Astrolabe relay closed the connection without answering".into(), Cut::Unanswered));
    }
    let reply: Value =
        serde_json::from_str(reply.trim()).map_err(|e| other(format!("the Astrolabe relay's answer is not JSON: {e}")))?;
    if older_relay_refused(&reply) {
        return Err(other(relay_too_old(None)));
    }
    Ok(reply)
}

#[cfg(not(unix))]
pub fn send(_sock: &Path, _line: &str, _relay: Option<&Path>) -> Result<Value, String> {
    Err("Astrolabe approvals need a Unix socket (macOS or Linux)".into())
}

#[cfg(not(unix))]
fn send_with_timeout(
    sock: &Path,
    line: &str,
    relay: Option<&Path>,
    _read_timeout: std::time::Duration,
) -> Result<Value, String> {
    send(sock, line, relay)
}

/// Sends `line` to this account's relay. Blocking: call it off the UI thread.
/// Tests never call it: the card records its lines instead.
#[cfg_attr(test, allow(dead_code))]
pub fn send_to_relay(line: &str) -> Result<Value, String> {
    #[cfg(unix)]
    return operator_socket_path().and_then(|sock| send(&sock, line, Some(&relay_exe()?)));
    #[cfg(not(unix))]
    return send(Path::new(""), line, None);
}

/// Safe Claude Code `--permission-mode` values `session.start` may request.
/// Matches `astrolabe-relay`'s safe subset; permission-skipping modes
/// (`bypassPermissions`, `dontAsk`) are never allowed.
pub const SAFE_PERMISSION_MODES: &[&str] = &["default", "manual", "plan", "acceptEdits"];

/// Safe Codex App Server sandbox modes `session.start` may request.
/// `danger-full-access` and `never` are never allowed.
pub const SAFE_CODEX_MODES: &[&str] = &["read-only", "workspace-write"];

/// Allowed ACP preset names `session.start` may request (searched on `PATH`).
pub const SAFE_ACP_PRESETS: &[&str] = &["agy", "gemini", "claude-acp", "codex-acp", "pi-acp", "opencode"];

/// Shared-state key publishing installed ACP preset availability for the command palette.
pub const ACP_PRESETS_SHARED_KEY: &str = "astrolabe.acp_presets";

/// Fixed `(preset_name, executable_name)` table matching `astrolabe-relay`'s `ACP_PRESETS`.
pub const ACP_PRESET_BINS: &[(&str, &str)] = &[
    ("agy", "agy"),
    ("gemini", "gemini"),
    ("claude-acp", "claude-agent-acp"),
    ("codex-acp", "codex-acp"),
    ("pi-acp", "pi-acp"),
    ("opencode", "opencode"),
];

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Scans `path_var` (absolute directories only) for executable ACP preset binaries.
pub fn acp_presets_value_for_path(path_var: &std::ffi::OsStr) -> Value {
    let dirs: Vec<PathBuf> = std::env::split_paths(path_var)
        .filter(|d| !d.as_os_str().is_empty() && d.is_absolute())
        .collect();
    let mut installed = Vec::new();
    let mut presets = Vec::with_capacity(ACP_PRESET_BINS.len());
    for &(name, bin) in ACP_PRESET_BINS {
        let found = dirs.iter().any(|dir| {
            is_executable_file(&dir.join(bin))
                || (cfg!(windows)
                    && (is_executable_file(&dir.join(format!("{bin}.exe")))
                        || is_executable_file(&dir.join(format!("{bin}.cmd")))))
        });
        if found {
            installed.push(name);
        }
        presets.push(serde_json::json!({
            "name": name,
            "bin": bin,
            "installed": found,
        }));
    }
    serde_json::json!({
        "installed": installed,
        "presets": presets,
    })
}

/// Publishes installed ACP preset availability to `shared("astrolabe.acp_presets")` using the
/// same `PATH` the app passes when starting `astrolabe-relay`.
pub fn publish_acp_presets() {
    #[cfg(unix)]
    let path_var = account_home()
        .ok()
        .map(|home| std::ffi::OsString::from(super::astrolabe_autostart::relay_path(&home)));
    #[cfg(not(unix))]
    let path_var = std::env::var_os("PATH");
    let value = acp_presets_value_for_path(path_var.as_deref().unwrap_or_default());
    crate::mods::set_shared(ACP_PRESETS_SHARED_KEY.to_owned(), value);
}

/// Longest model name `session.start` accepts, in bytes (matches relay `MODEL_MAX_LEN`).
const MODEL_MAX_LEN: usize = 128;

/// Whether `mode` is a safe Claude Code permission mode (never bypass/dontAsk).
pub fn is_safe_permission_mode(mode: &str) -> bool {
    SAFE_PERMISSION_MODES.contains(&mode)
}

/// Parameters for starting a new Astrolabe relay session via `operator.sock` (`session_new`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartSessionRequest {
    pub harness: String,
    pub folder: String,
    pub space: Option<String>,
    pub model: Option<String>,
    pub permission_mode: Option<String>,
    pub preset: Option<String>,
    /// The folder the person just allowed chats in, as [`StartError::not_allowed`] named it.
    pub allow_folder: Option<String>,
}

/// Why a start failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartError {
    /// The reason, with the relay's hint when it sent one ([`split_hint`]).
    pub text: String,
    /// The relay only wants the person's word for this folder (`folder_not_allowed`): its
    /// resolved path, to send back as `allow_folder` once they give it.
    pub not_allowed: Option<String>,
}

impl From<String> for StartError {
    fn from(text: String) -> Self {
        Self { text, not_allowed: None }
    }
}

/// Relay reply from a successful `session_new` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartedSession {
    pub session_id: String,
    pub harness: Option<String>,
    pub cwd: Option<String>,
}

#[derive(Serialize)]
struct WireSessionNew<'a> {
    op: &'static str,
    harness: &'a str,
    folder: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    space: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    permission_mode: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preset: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    allow_folder: Option<&'a str>,
}

/// Validates a `StartSessionRequest` before it reaches `operator.sock`.
pub fn validate_start_request(req: &StartSessionRequest) -> Result<(), String> {
    if !matches!(req.harness.as_str(), "claude-code" | "pi" | "codex" | "acp") {
        return Err(format!(
            "unsupported harness {:?}; expected \"claude-code\", \"pi\", \"codex\", or \"acp\"",
            req.harness
        ));
    }
    if req.folder.trim().is_empty()
        || !Path::new(&req.folder).is_absolute()
        || req.folder.chars().any(|c| c.is_control())
    {
        return Err(format!("folder {:?} must be a non-empty absolute path", req.folder));
    }
    if let Some(model) = req.model.as_deref() {
        let ok = !model.is_empty()
            && model.len() <= MODEL_MAX_LEN
            && model.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
            && model.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:/[]".contains(c));
        if !ok {
            return Err(format!("model {model:?} is not a valid model name"));
        }
    }
    if let Some(mode) = req.permission_mode.as_deref() {
        match req.harness.as_str() {
            "pi" => return Err("permission_mode is not allowed for pi".into()),
            "acp" => return Err("permission_mode is not allowed for acp".into()),
            "codex" if !SAFE_CODEX_MODES.contains(&mode) => {
                return Err(format!(
                    "permission_mode {mode:?} is not allowed for codex; allowed: {}",
                    SAFE_CODEX_MODES.join(", ")
                ));
            }
            "claude-code" if !is_safe_permission_mode(mode) => {
                return Err(format!(
                    "permission_mode {mode:?} is not allowed; allowed: {}",
                    SAFE_PERMISSION_MODES.join(", ")
                ));
            }
            _ => {}
        }
    }
    if let Some(preset) = req.preset.as_deref() {
        if req.harness != "acp" {
            return Err("preset is only allowed for acp".into());
        }
        if !SAFE_ACP_PRESETS.contains(&preset) {
            return Err(format!(
                "preset {preset:?} is not allowed; allowed: {}",
                SAFE_ACP_PRESETS.join(", ")
            ));
        }
    }
    Ok(())
}

/// Serializes a validated `StartSessionRequest` to the `operator.sock` JSON line
/// matching `astrolabe_protocol::OperatorRequest::SessionNew`.
pub fn start_session_line(req: &StartSessionRequest) -> Result<String, String> {
    validate_start_request(req)?;
    let wire = WireSessionNew {
        op: "session_new",
        harness: &req.harness,
        folder: &req.folder,
        space: req.space.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        model: req.model.as_deref(),
        permission_mode: req.permission_mode.as_deref(),
        preset: req.preset.as_deref(),
        allow_folder: req.allow_folder.as_deref(),
    };
    let mut line = serde_json::to_string(&wire).map_err(|e| e.to_string())?;
    line.push('\n');
    Ok(line)
}

/// Parses the `OperatorResponse` JSON returned by `astrolabe-relay` for `session_new`.
pub fn parse_start_response(reply: &Value) -> Result<StartedSession, StartError> {
    if reply.get("ok").and_then(Value::as_bool) != Some(true) {
        let msg = reply
            .get("error")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("the Astrolabe relay refused session_new");
        let not_allowed = (reply.get("code").and_then(Value::as_str) == Some("folder_not_allowed"))
            .then(|| reply.get("data")?.get("folder")?.as_str())
            .flatten()
            .filter(|f| Path::new(f).is_absolute())
            .map(str::to_owned);
        return Err(StartError { text: with_hint(msg.to_owned(), hint_of(reply)), not_allowed });
    }
    let data = reply
        .get("data")
        .and_then(Value::as_object)
        .ok_or_else(|| "the Astrolabe relay returned no data for session_new".to_owned())?;
    let session_id = data
        .get("sessionId")
        .or_else(|| data.get("session_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "the Astrolabe relay returned no sessionId for session_new".to_owned())?;
    if !crate::fork::astrolabe_session::is_valid_session_id(session_id) {
        return Err(format!("the Astrolabe relay returned an invalid session id {session_id:?}").into());
    }
    Ok(StartedSession {
        session_id: session_id.to_owned(),
        harness: data.get("harness").and_then(Value::as_str).map(str::to_owned),
        cwd: data.get("cwd").and_then(Value::as_str).map(str::to_owned),
    })
}

/// Sends `session_new` to `sock` (verifying `relay` when given) and parses the reply.
/// Uses a longer read timeout because `session_new` spawns a harness child process.
/// A request the relay cut off (see [`NoAnswer`]) is sent once more.
/// Blocking: call it off the UI thread.
pub fn start_session_on(
    sock: &Path,
    req: &StartSessionRequest,
    relay: Option<&Path>,
) -> Result<StartedSession, StartError> {
    #[cfg(unix)]
    return start_session_retrying(sock, req, relay, || Ok(()));
    #[cfg(not(unix))]
    {
        let line = start_session_line(req)?;
        let reply = send_with_timeout(sock, &line, relay, std::time::Duration::from_secs(10))?;
        parse_start_response(&reply)
    }
}

/// How long a relay that cut a written request off gets to go away before the
/// request is resent (an exiting relay removes its sockets first).
#[cfg(unix)]
const GONE_WAIT: Duration = Duration::from_secs(2);

/// `start_session_on`, running `before_retry` (start the relay again) before the one
/// resend. Herdr core's client does the same for a call an exiting core cut off.
/// A request the relay read and then dropped is resent only when that relay is gone
/// within [`GONE_WAIT`]: a relay that is still there may have started the session.
#[cfg(unix)]
fn start_session_retrying(
    sock: &Path,
    req: &StartSessionRequest,
    relay: Option<&Path>,
    before_retry: impl FnOnce() -> Result<(), String>,
) -> Result<StartedSession, StartError> {
    let line = start_session_line(req)?;
    let reply = match exchange(sock, &line, relay, START_IO_TIMEOUT) {
        Ok(reply) => reply,
        Err(NoAnswer { message, cut_off: Some(how) }) => {
            if how == Cut::Unanswered && !relay_gone(sock, GONE_WAIT) {
                return Err(format!("{message}. The relay is still running, so the start was not sent again; check Chat for the session before starting another").into());
            }
            tracing::info!("astrolabe: session_new got no answer ({message}); starting the relay and sending once more");
            before_retry()?;
            // The resend's own failure is the answer: no third try.
            send_with_timeout(sock, &line, relay, START_IO_TIMEOUT)?
        }
        Err(NoAnswer { message, cut_off: None }) => return Err(message.into()),
    };
    parse_start_response(&reply)
}

/// Whether nothing listens on `sock` within `wait`.
#[cfg(unix)]
fn relay_gone(sock: &Path, wait: Duration) -> bool {
    let until = std::time::Instant::now() + wait;
    loop {
        if super::astrolabe_autostart::is_down(sock) {
            return true;
        }
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Starts a new Astrolabe relay session on this account's `operator.sock`,
/// verifying the listener is `<passwd_home>/.local/bin/astrolabe-relay` on macOS.
/// A relay that is not running (it idle-exits) is started first
/// (`astrolabe_autostart`). A request the relay cut off (an idle exit racing it)
/// starts the relay again and is sent once more, never more (see `start_session_retrying`).
/// Blocking: call it off the UI thread.
pub fn start_session(req: &StartSessionRequest) -> Result<StartedSession, StartError> {
    #[cfg(unix)]
    return operator_socket_path().map_err(StartError::from).and_then(|sock| {
        validate_start_request(req)?;
        // Off macOS the peer check refuses every start, so a started relay would only idle.
        #[cfg(target_os = "macos")]
        let installer_ran = std::cell::Cell::new(false);
        #[cfg(target_os = "macos")]
        super::astrolabe_autostart::ensure_running(&sock, &installer_ran)?;
        let restart = || {
            #[cfg(target_os = "macos")]
            super::astrolabe_autostart::ensure_running(&sock, &installer_ran)?;
            Ok(())
        };
        start_session_retrying(&sock, req, Some(&relay_exe()?), restart)
    });
    #[cfg(not(unix))]
    return start_session_on(Path::new(""), req, None);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    /// A fresh, empty directory. Short, because a socket path must fit in 104 bytes on macOS.
    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hca-{tag}-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn shown(title: &str, detail: &str, label: &str) -> Shown {
        Shown { v: None, title: title.into(), detail: detail.into(), option_label: label.into(), session_id: "cc-1".into(), harness: "claude-code".into(), kind: "tool".into(), cwd: None }
    }

    #[test]
    fn request_lines_match_the_wire_contract() {
        assert_eq!(
            request_line(Decision::Approve, "apr_x", Some("allow"), Some(&shown("Bash", "rm -rf build", "Allow once"))).unwrap(),
            "{\"op\":\"approve\",\"id\":\"apr_x\",\"option_id\":\"allow\",\"shown\":{\"title\":\"Bash\",\"detail\":\"rm -rf build\",\"option_label\":\"Allow once\",\"session_id\":\"cc-1\",\"harness\":\"claude-code\",\"kind\":\"tool\"}}\n"
        );
        assert_eq!(request_line(Decision::Deny, "apr_1", Some("deny"), None).unwrap(), "{\"op\":\"deny\",\"id\":\"apr_1\"}\n");
        // v3: `v` first and `cwd` last, as the relay's `ShownText` writes them.
        let v3 = Shown { v: Some(SHOWN_V3), cwd: Some("/w/app".into()), ..shown("Bash", "ls", "Allow once") };
        assert_eq!(
            request_line(Decision::Approve, "apr_x", Some("allow"), Some(&v3)).unwrap(),
            "{\"op\":\"approve\",\"id\":\"apr_x\",\"option_id\":\"allow\",\"shown\":{\"v\":3,\"title\":\"Bash\",\"detail\":\"ls\",\"option_label\":\"Allow once\",\"session_id\":\"cc-1\",\"harness\":\"claude-code\",\"kind\":\"tool\",\"cwd\":\"/w/app\"}}\n"
        );
        let long_cwd = Shown { v: Some(SHOWN_V3), cwd: Some("/".repeat(SHOWN_MAX + 1)), ..shown("t", "d", "l") };
        assert!(request_line(Decision::Approve, "apr_x", Some("allow"), Some(&long_cwd)).unwrap_err().contains("shown.cwd"));
        assert_eq!(deny_line("apr_1", None).unwrap(), "{\"op\":\"deny\",\"id\":\"apr_1\"}\n");
        assert_eq!(deny_line("apr_1", Some("  \n")).unwrap(), "{\"op\":\"deny\",\"id\":\"apr_1\"}\n");
        assert_eq!(deny_line("apr_1", Some(" use \"test\" db ")).unwrap(), "{\"op\":\"deny\",\"id\":\"apr_1\",\"reason\":\"use \\\"test\\\" db\"}\n");
        assert!(deny_line("apr_1", Some(&"é".repeat(DENY_REASON_MAX))).is_ok());
        assert!(deny_line("apr_1", Some(&"é".repeat(DENY_REASON_MAX + 1))).unwrap_err().contains("2000"));
        assert!(deny_line("bad id", Some("x")).is_err());
        // A deny never carries shown, even when one is passed.
        assert_eq!(request_line(Decision::Deny, "eg:1.a-b", None, Some(&shown("t", "d", "l"))).unwrap(), "{\"op\":\"deny\",\"id\":\"eg:1.a-b\"}\n");
    }

    #[test]
    fn shown_text_is_quoted_by_serde_and_kept_raw() {
        let raw = shown("Bash \"x\"\n\tend", "line1\nline2 </script> \u{202e}rtl é", "Allow \\ once");
        let line = request_line(Decision::Approve, "apr_1", Some("once"), Some(&raw)).unwrap();
        assert!(line.ends_with("}\n") && line.matches('\n').count() == 1, "one line: {line:?}");
        let parsed: Value = serde_json::from_str(line.trim_end()).unwrap();
        assert_eq!(parsed["shown"]["title"], raw.title);
        assert_eq!(parsed["shown"]["detail"], raw.detail);
        assert_eq!(parsed["shown"]["option_label"], raw.option_label);
    }

    #[test]
    fn bad_ids_and_oversized_or_missing_shown_are_refused() {
        let ok = shown("t", "d", "l");
        let long = "a".repeat(ID_MAX + 1);
        for bad in ["", "a b", "a\"b", "a\\b", "a/b", "a\nb", "é", "a}", long.as_str()] {
            assert!(request_line(Decision::Deny, bad, None, None).is_err(), "id {bad:?} was accepted");
            assert!(request_line(Decision::Approve, "apr_1", Some(bad), Some(&ok)).is_err(), "option {bad:?} was accepted");
        }
        assert!(request_line(Decision::Deny, &"a".repeat(ID_MAX), None, None).is_ok());
        assert!(request_line(Decision::Approve, "apr_1", None, Some(&ok)).is_err(), "approve without an option");
        assert!(request_line(Decision::Approve, "apr_1", Some("once"), None).is_err(), "approve without shown");
        let at_limit = "é".repeat(SHOWN_MAX / 2);
        assert!(request_line(Decision::Approve, "apr_1", Some("once"), Some(&shown(&at_limit, "", ""))).is_ok());
        let over = "x".repeat(SHOWN_MAX + 1);
        for i in [0, 2, 3, 4, 5] {
            let mut s = shown("", "", "");
            *[&mut s.title, &mut s.detail, &mut s.option_label, &mut s.session_id, &mut s.harness, &mut s.kind][i] = over.clone();
            assert!(request_line(Decision::Approve, "apr_1", Some("once"), Some(&s)).is_err(), "{s:?}");
        }
        // The detail has its own, larger limit.
        let detail_at_limit = "é".repeat(DETAIL_MAX / 2);
        assert!(request_line(Decision::Approve, "apr_1", Some("once"), Some(&shown("", &detail_at_limit, ""))).is_ok());
        let detail_over = "x".repeat(DETAIL_MAX + 1);
        let err = request_line(Decision::Approve, "apr_1", Some("once"), Some(&shown("", &detail_over, ""))).unwrap_err();
        assert!(err.contains("shown.detail") && err.contains(&DETAIL_MAX.to_string()), "{err}");
    }

    #[test]
    fn a_round_trip_sends_one_line_and_returns_the_answer() {
        let sock = scratch("sock").join("op.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            (&stream).write_all(b"{\"ok\":true,\"data\":{\"resolved\":true}}\n").unwrap();
            line
        });
        let line = request_line(Decision::Approve, "apr_1", Some("once"), Some(&shown("T", "D", "Allow once"))).unwrap();
        let answer = send(&sock, &line, None).unwrap();
        assert_eq!(answer, serde_json::json!({"ok": true, "data": {"resolved": true}}));
        // The relay gets the line with this app's protocol added (CAM-2821).
        assert_eq!(server.join().unwrap(), with_protocol(&line));
    }

    #[test]
    fn no_relay_is_an_error_naming_the_socket() {
        let sock = scratch("dsock").join("op.sock");
        let line = request_line(Decision::Deny, "apr_1", None, None).unwrap();
        let err = send(&sock, &line, None).unwrap_err();
        assert!(err.contains("op.sock"), "{err}");
    }

    #[test]
    fn the_socket_and_state_are_under_the_accounts_home() {
        let sock = operator_socket_path().unwrap();
        assert!(sock.is_absolute());
        assert!(sock.ends_with(".local/state/astrolabe/operator.sock"), "{}", sock.display());
        assert!(state_dir().unwrap().ends_with(".local/state/astrolabe"));
    }
    /// The listener is read from its audit token: here it is this test binary.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_listener_is_identified_by_its_audit_token() {
        let sock = scratch("peer").join("op.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || listener.accept().map(|(s, _)| s));
        let stream = std::os::unix::net::UnixStream::connect(&sock).unwrap();
        let got = peer_exe(&stream).unwrap();
        drop(server.join());
        let me = std::env::current_exe().unwrap().canonicalize().unwrap();
        assert_eq!(got.canonicalize().unwrap(), me);
        assert!(peer_allowed(&got, &got).is_ok());
    }

    /// A socket held by anything but the relay gets nothing: refused before the line is written.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_listener_that_is_not_the_relay_is_refused_before_writing() {
        let sock = scratch("fake").join("op.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            let _ = BufReader::new(&stream).read_line(&mut line);
            line
        });
        let line = request_line(Decision::Deny, "apr_1", None, None).unwrap();
        let err = send(&sock, &line, Some(Path::new("/nonexistent/.local/bin/astrolabe-relay"))).unwrap_err();
        assert!(err.contains("refused") && err.contains("not the Astrolabe relay"), "{err}");
        assert_eq!(server.join().unwrap(), "", "the line reached a listener that is not the relay");
        assert!(relay_exe().unwrap().ends_with(".local/bin/astrolabe-relay"));
    }
    /// Both sides are resolved: a symlink to the relay is the relay.
    #[test]
    fn the_relay_path_compare_resolves_symlinks() {
        let dir = scratch("link");
        let exe = dir.join("astrolabe-relay");
        std::fs::write(&exe, b"").unwrap();
        let link = dir.join("link-relay");
        std::os::unix::fs::symlink(&exe, &link).unwrap();
        assert!(peer_allowed(&exe, &link).is_ok());
        assert!(peer_allowed(&link, &exe).is_ok());
        assert!(peer_allowed(&exe, &dir.join("other")).is_err());
    }

    #[test]
    fn start_session_line_matches_operator_request_wire_contract() {
        let req = StartSessionRequest {
            harness: "claude-code".into(),
            folder: "/tmp/project".into(),
            space: Some("sp1".into()),
            model: Some("opus".into()),
            permission_mode: Some("plan".into()),
            preset: None,
            allow_folder: None,
        };
        let line = start_session_line(&req).unwrap();
        assert_eq!(
            line,
            "{\"op\":\"session_new\",\"harness\":\"claude-code\",\"folder\":\"/tmp/project\",\"space\":\"sp1\",\"model\":\"opus\",\"permission_mode\":\"plan\"}\n"
        );

        let pi = StartSessionRequest {
            harness: "pi".into(),
            folder: "/tmp/project".into(),
            space: None,
            model: None,
            permission_mode: None,
            preset: None,
            allow_folder: None,
        };
        assert_eq!(
            start_session_line(&pi).unwrap(),
            "{\"op\":\"session_new\",\"harness\":\"pi\",\"folder\":\"/tmp/project\"}\n"
        );
    }

    #[test]
    fn start_session_rejects_unsafe_modes_and_invalid_inputs() {
        let base = |harness: &str, folder: &str, mode: Option<&str>| StartSessionRequest {
            harness: harness.into(),
            folder: folder.into(),
            space: None,
            model: None,
            permission_mode: mode.map(str::to_owned),
            preset: None,
            allow_folder: None,
        };
        for ok_mode in ["default", "manual", "plan", "acceptEdits"] {
            assert!(is_safe_permission_mode(ok_mode));
            assert!(start_session_line(&base("claude-code", "/tmp/a", Some(ok_mode))).is_ok());
        }
        for bad_mode in ["bypassPermissions", "dontAsk", "auto", "read-only", ""] {
            assert!(!is_safe_permission_mode(bad_mode));
            let err = start_session_line(&base("claude-code", "/tmp/a", Some(bad_mode))).unwrap_err();
            assert!(err.contains("permission_mode"), "{err}");
        }
        // Pi takes no permission mode at all.
        let pi_err = start_session_line(&base("pi", "/tmp/a", Some("manual"))).unwrap_err();
        assert!(pi_err.contains("pi"), "{pi_err}");

        // Codex accepts only safe sandbox modes (read-only, workspace-write).
        assert!(start_session_line(&base("codex", "/tmp/a", None)).is_ok());
        assert!(start_session_line(&base("codex", "/tmp/a", Some("read-only"))).is_ok());
        assert!(start_session_line(&base("codex", "/tmp/a", Some("workspace-write"))).is_ok());
        for bad_mode in ["danger-full-access", "never", "acceptEdits", ""] {
            assert!(start_session_line(&base("codex", "/tmp/a", Some(bad_mode))).is_err());
        }

        // ACP accepts only allowlisted presets and no permission_mode.
        let mut acp_ok = base("acp", "/tmp/a", None);
        acp_ok.preset = Some("agy".into());
        assert!(start_session_line(&acp_ok).is_ok());
        assert!(start_session_line(&base("acp", "/tmp/a", Some("manual"))).is_err());
        let mut acp_bad = base("acp", "/tmp/a", None);
        acp_bad.preset = Some("/bin/sh".into());
        assert!(start_session_line(&acp_bad).is_err());

        // Unsupported harnesses.
        for bad_harness in ["claude", "", "bash"] {
            assert!(start_session_line(&base(bad_harness, "/tmp/a", None)).is_err());
        }
        // Relative or empty folders.
        for bad_folder in ["", "   ", "relative/path", "~/tilde/unexpanded", "/tmp/a\nb"] {
            assert!(start_session_line(&base("claude-code", bad_folder, None)).is_err());
        }
        // Flag-like model names.
        let mut bad_model = base("claude-code", "/tmp/a", None);
        bad_model.model = Some("--dangerously-skip-permissions".into());
        assert!(start_session_line(&bad_model).is_err());
    }

    #[test]
    fn acp_presets_value_for_path_matches_safe_list_and_checks_executable_bit() {
        let names: Vec<&str> = ACP_PRESET_BINS.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, SAFE_ACP_PRESETS);

        let dir = scratch("acppresets");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let agy = dir.join("agy");
            std::fs::write(&agy, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(0o755)).unwrap();
            let claude_acp = dir.join("claude-agent-acp");
            std::fs::write(&claude_acp, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&claude_acp, std::fs::Permissions::from_mode(0o755)).unwrap();
            let gemini = dir.join("gemini");
            std::fs::write(&gemini, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&gemini, std::fs::Permissions::from_mode(0o644)).unwrap();
            let opencode_dir = dir.join("opencode");
            std::fs::create_dir(&opencode_dir).unwrap();
            std::fs::set_permissions(&opencode_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

            let val = acp_presets_value_for_path(dir.as_os_str());
            assert_eq!(val["installed"], serde_json::json!(["agy", "claude-acp"]));
            let presets = val["presets"].as_array().unwrap();
            assert_eq!(presets.len(), ACP_PRESET_BINS.len());
            assert_eq!(presets[0], serde_json::json!({ "name": "agy", "bin": "agy", "installed": true }));
            assert_eq!(presets[1], serde_json::json!({ "name": "gemini", "bin": "gemini", "installed": false }));
            assert_eq!(presets[5], serde_json::json!({ "name": "opencode", "bin": "opencode", "installed": false }));
        }
        let empty = acp_presets_value_for_path(std::ffi::OsStr::new(""));
        assert_eq!(empty["installed"], serde_json::json!([]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_session_round_trips_over_mock_unix_socket() {
        let sock = scratch("snew").join("op.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            (&stream)
                .write_all(b"{\"ok\":true,\"data\":{\"sessionId\":\"cc-42\",\"harness\":\"claude-code\",\"cwd\":\"/tmp/app\",\"space\":\"sp1\"}}\n")
                .unwrap();
            line
        });
        let req = StartSessionRequest {
            harness: "claude-code".into(),
            folder: "/tmp/app".into(),
            space: Some("sp1".into()),
            model: Some("sonnet".into()),
            permission_mode: Some("acceptEdits".into()),
            preset: None,
            allow_folder: None,
        };
        let started = start_session_on(&sock, &req, None).unwrap();
        assert_eq!(started.session_id, "cc-42");
        assert_eq!(started.harness.as_deref(), Some("claude-code"));
        assert_eq!(started.cwd.as_deref(), Some("/tmp/app"));
        let received: Value = serde_json::from_str(server.join().unwrap().trim()).unwrap();
        assert_eq!(received["op"], "session_new");
        assert_eq!(received["harness"], "claude-code");
        assert_eq!(received["folder"], "/tmp/app");
        assert_eq!(received["permission_mode"], "acceptEdits");
        assert!(received.get("allow_folder").is_none(), "only the person's answer sends it");
        let allowed = StartSessionRequest { allow_folder: Some("/tmp/app".into()), ..req };
        assert!(start_session_line(&allowed).unwrap().contains(r#""allow_folder":"/tmp/app""#));

        // Also accept snake_case `session_id` and surface relay errors.
        let snake = parse_start_response(&serde_json::json!({"ok": true, "data": {"session_id": "pi-7"}})).unwrap();
        assert_eq!(snake.session_id, "pi-7");
        let hinted = parse_start_response(&serde_json::json!({"ok": false, "error": "folder not allowed", "code": "start_refused", "hint": "Pick a folder."})).unwrap_err().text;
        assert_eq!(split_hint(&hinted), ("folder not allowed", Some("Pick a folder.")));
        let refused = parse_start_response(&serde_json::json!({"ok": false, "error": "folder not allowed"})).unwrap_err();
        assert_eq!(refused, StartError::from("folder not allowed".to_owned()));
        // Only a refusal with its own code and an absolute folder is one to ask the person about.
        let asked = |code: &str, folder: &str| parse_start_response(&serde_json::json!({"ok": false, "error": "no", "code": code, "data": {"folder": folder}})).unwrap_err().not_allowed;
        assert_eq!(asked("folder_not_allowed", "/tmp/app").as_deref(), Some("/tmp/app"));
        assert_eq!(asked("folder_not_allowed", "app"), None);
        assert_eq!(asked("start_refused", "/tmp/app"), None);
    }

    fn pi_request() -> StartSessionRequest {
        StartSessionRequest { harness: "pi".into(), folder: "/tmp/app".into(), space: None, model: None, permission_mode: None, preset: None, allow_folder: None }
    }

    /// CAM-2821: every `operator.sock` line names this app's protocol, and a relay from
    /// before the hello refusing a line it can't read reads as "relay too old".
    #[test]
    fn operator_lines_carry_the_protocol_and_an_older_relays_refusal_is_a_mismatch() {
        assert_eq!(with_protocol("{\"op\":\"status\"}\n"), format!("{{\"op\":\"status\",\"protocol\":{RELAY_PROTOCOL}}}\n"));
        assert_eq!(with_protocol("not json"), "not json");
        let answer = |reply: &'static str| {
            let dir = scratch("proto");
            let sock = dir.join("operator.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            let server = std::thread::spawn(move || {
                let (s, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&s).read_line(&mut line).unwrap();
                (&s).write_all(reply.as_bytes()).unwrap();
                line
            });
            let got = send(&sock, "{\"op\":\"brand_new\"}\n", None);
            (server.join().unwrap(), got)
        };
        let (line, got) = answer("{\"ok\":false,\"error\":\"invalid request: unknown variant `brand_new`\"}\n");
        assert!(line.contains("\"protocol\":1"), "{line}");
        let err = got.unwrap_err();
        assert_eq!(split_hint(&err).1, Some(MISMATCH_HINT), "{err}");
        assert!(err.contains("older than this app"), "{err}");
        // A current relay's refusal stands as it is.
        let (_, got) = answer("{\"ok\":false,\"error\":\"invalid request: x\",\"protocol\":1}\n");
        assert_eq!(got.unwrap()["error"], "invalid request: x");
    }

    /// Reads one request on `listener` and closes without answering.
    fn read_and_drop(listener: &UnixListener) -> String {
        let (s, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&s).read_line(&mut line).unwrap();
        line
    }

    /// CAM-2819: a relay that exits after reading `session_new` without answering (an
    /// idle exit racing the request) is started again and sent the request once more.
    #[test]
    fn a_session_start_cut_off_by_an_exiting_relay_is_sent_once_more() {
        let dir = scratch("cut");
        let sock = dir.join("operator.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        // restart: the client asks for the relay (after its gone-check); bound: it is up.
        let (restart_tx, restart_rx) = std::sync::mpsc::channel::<()>();
        let (bound_tx, bound_rx) = std::sync::mpsc::channel::<()>();
        let server = {
            let sock = sock.clone();
            std::thread::spawn(move || {
                let first = read_and_drop(&listener);
                // The relay exits: its socket goes, and a new one comes up on restart.
                drop(listener);
                std::fs::remove_file(&sock).unwrap();
                // Bound only once asked (the gone-check must not see it), and before
                // the restart returns, so the resend finds it.
                restart_rx.recv().unwrap();
                let listener = UnixListener::bind(&sock).unwrap();
                bound_tx.send(()).unwrap();
                let (second, _) = listener.accept().unwrap();
                let mut again = String::new();
                BufReader::new(&second).read_line(&mut again).unwrap();
                (&second).write_all(b"{\"ok\":true,\"data\":{\"sessionId\":\"cc-9\"}}\n").unwrap();
                (first, again)
            })
        };
        let restarts = AtomicUsize::new(0);
        let started = start_session_retrying(&sock, &pi_request(), None, || {
            restarts.fetch_add(1, Ordering::Relaxed);
            restart_tx.send(()).unwrap();
            bound_rx.recv().unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(started.session_id, "cc-9");
        assert_eq!(restarts.load(Ordering::Relaxed), 1, "the relay is started again before the resend");
        let (first, again) = server.join().unwrap();
        assert_eq!(first, again, "the same request is sent twice");
    }

    #[test]
    fn a_relay_that_dropped_a_start_but_still_runs_is_not_sent_it_again() {
        // It may have started the session: the error says so, and nothing is resent.
        let dir = scratch("live");
        let sock = dir.join("operator.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            read_and_drop(&listener);
            // Every later connect is a liveness probe; none carries a request.
            listener.set_nonblocking(true).unwrap();
            let until = std::time::Instant::now() + GONE_WAIT + std::time::Duration::from_millis(300);
            let mut requests = 0;
            while std::time::Instant::now() < until {
                if let Ok((s, _)) = listener.accept() {
                    // macOS refuses socket options (EINVAL) on a probe that already hung up.
                    if s.set_nonblocking(false).is_err() || s.set_read_timeout(Some(std::time::Duration::from_millis(50))).is_err() {
                        continue;
                    }
                    let mut line = String::new();
                    if BufReader::new(&s).read_line(&mut line).is_ok() && !line.is_empty() {
                        requests += 1;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            requests
        });
        let restarts = AtomicUsize::new(0);
        let err = start_session_retrying(&sock, &pi_request(), None, || {
            restarts.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })
        .unwrap_err();
        assert!(err.text.contains("still running"), "{err:?}");
        assert_eq!(restarts.load(Ordering::Relaxed), 0);
        assert_eq!(server.join().unwrap(), 0, "no second request");
    }

    #[test]
    fn a_session_start_is_resent_at_most_once_and_never_after_an_answer() {
        let req = pi_request();
        // No relay at all: started again; the resend's own failure stands, with no third try.
        let dir = scratch("gone");
        let restarts = AtomicUsize::new(0);
        let err = start_session_retrying(&dir.join("operator.sock"), &req, None, || {
            restarts.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })
        .unwrap_err();
        assert!(err.text.contains("could not connect"), "{err:?}");
        assert_eq!(restarts.load(Ordering::Relaxed), 1);
        // A relay that does not start: its error stands, and nothing is resent.
        let err = start_session_retrying(&dir.join("operator.sock"), &req, None, || Err("the relay did not start".into())).unwrap_err();
        assert_eq!(err.text, "the relay did not start");

        // A refusal is an answer: never resent.
        let dir = scratch("refused");
        let sock = dir.join("operator.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&s).read_line(&mut line).unwrap();
            (&s).write_all(b"{\"ok\":false,\"error\":\"folder not allowed\"}\n").unwrap();
        });
        let restarts = AtomicUsize::new(0);
        let err = start_session_retrying(&sock, &req, None, || {
            restarts.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })
        .unwrap_err();
        server.join().unwrap();
        assert_eq!(err.text, "folder not allowed");
        assert_eq!(restarts.load(Ordering::Relaxed), 0);
    }
}
