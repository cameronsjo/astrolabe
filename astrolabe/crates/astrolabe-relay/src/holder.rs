//! Detached child-holder mode (`astrolabe-relay __hold --session <id> --state-dir <dir>`).
//!
//! Keeps a harness child alive across relay restarts/crashes by owning its stdin/stdout
//! pipes inside a detached `setsid()` process listening on
//! `<state_dir>/holders/<session_id>.sock` (dir `0700`, socket `0600`, peer-UID checked).
//! While no relay is attached, stdout lines are captured in a bounded ring buffer
//! ([`MAX_BUFFER_LINES`] lines / [`MAX_BUFFER_BYTES`] bytes) and replayed on re-attach.

use crate::peer_auth;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::Command;
use tokio::sync::{Mutex, broadcast, oneshot};

/// Subdirectory under `<state_dir>` containing holder Unix sockets.
pub const HOLDERS_DIR: &str = "holders";

/// Maximum number of lines retained while detached.
pub const MAX_BUFFER_LINES: usize = 256;

/// Maximum total bytes retained while detached (1 MiB).
pub const MAX_BUFFER_BYTES: usize = 1024 * 1024;

/// Path to a session's detached holder socket.
pub fn holder_socket_path(state_dir: &Path, session_id: &str) -> PathBuf {
    state_dir.join(HOLDERS_DIR).join(format!("{session_id}.sock"))
}

/// Launch specification passed to `__hold` as one JSON line on stdin before detaching.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HolderLaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    #[serde(default)]
    pub env_changes: Vec<(String, Option<String>)>,
}

/// Client -> Holder NDJSON request.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HolderRequest {
    Attach,
    Stdin { line: String },
    Status,
    Kill,
}

/// Holder -> Client NDJSON event.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum HolderEvent {
    Line { line: String },
    Live { pid: Option<u32>, alive: bool },
    Status {
        pid: Option<u32>,
        alive: bool,
        buffered: usize,
    },
    Ack {
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    Exited {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<i32>,
    },
    Error { error: String },
}

/// Bounded FIFO ring buffer enforcing both line-count and byte-size caps,
/// assigning a monotonic sequence number to every pushed line / event.
#[derive(Debug)]
pub struct RingBuffer {
    lines: VecDeque<(u64, String)>,
    bytes: usize,
    max_lines: usize,
    max_bytes: usize,
    last_seq: u64,
}

impl Default for RingBuffer {
    fn default() -> Self {
        Self::new(MAX_BUFFER_LINES, MAX_BUFFER_BYTES)
    }
}

impl RingBuffer {
    pub fn new(max_lines: usize, max_bytes: usize) -> Self {
        Self {
            lines: VecDeque::new(),
            bytes: 0,
            max_lines,
            max_bytes,
            last_seq: 0,
        }
    }

    pub fn alloc_seq(&mut self) -> u64 {
        self.last_seq = self.last_seq.saturating_add(1);
        self.last_seq
    }

    pub fn push_sequenced(&mut self, mut line: String) -> u64 {
        let seq = self.alloc_seq();
        if self.max_lines == 0 || self.max_bytes == 0 {
            return seq;
        }
        if line.len() > self.max_bytes {
            let mut end = self.max_bytes;
            while end > 0 && !line.is_char_boundary(end) {
                end -= 1;
            }
            line.truncate(end);
        }
        while !self.lines.is_empty()
            && (self.lines.len() >= self.max_lines || self.bytes + line.len() > self.max_bytes)
        {
            if let Some((_, old)) = self.lines.pop_front() {
                self.bytes = self.bytes.saturating_sub(old.len());
            }
        }
        self.bytes += line.len();
        self.lines.push_back((seq, line));
        seq
    }

    pub fn push(&mut self, line: String) {
        let _ = self.push_sequenced(line);
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.lines.iter().map(|(_, line)| line.clone()).collect()
    }

    pub fn snapshot_with_seq(&self) -> (u64, Vec<String>) {
        (self.last_seq, self.snapshot())
    }

    /// Drains all buffered lines and resets byte accounting while keeping `last_seq` monotonic.
    pub fn drain_with_seq(&mut self) -> (u64, Vec<String>) {
        let lines = self.lines.drain(..).map(|(_, line)| line).collect();
        self.bytes = 0;
        (self.last_seq, lines)
    }

    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn byte_len(&self) -> usize {
        self.bytes
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

/// Reads the peer's effective UID from a connected Unix domain socket.
#[cfg(target_os = "macos")]
pub fn peer_uid<T: AsRawFd>(stream: &T) -> std::io::Result<u32> {
    let mut euid: libc::uid_t = 0;
    let mut egid: libc::gid_t = 0;
    // SAFETY: `euid` and `egid` are valid writable out-parameters and `stream` owns a live fd.
    let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut euid, &mut egid) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(euid)
}

#[cfg(target_os = "linux")]
pub fn peer_uid<T: AsRawFd>(stream: &T) -> std::io::Result<u32> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` is a valid ucred and `len` is its exact size.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast::<libc::c_void>(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(cred.uid)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn peer_uid<T: AsRawFd>(_stream: &T) -> std::io::Result<u32> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "peer uid check is not supported on this platform",
    ))
}

pub(crate) fn verify_same_uid<T: AsRawFd>(stream: &T) -> std::io::Result<()> {
    let got = peer_uid(stream)?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let want = unsafe { libc::geteuid() };
    if got != want {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("holder peer uid {got} does not match holder uid {want}"),
        ));
    }
    Ok(())
}

fn verify_private_holders_dir(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    // SAFETY: geteuid has no preconditions and cannot fail.
    let want_uid = unsafe { libc::geteuid() };
    meta.uid() == want_uid && (meta.mode() & 0o077 == 0)
}

/// Information returned when probing a live holder socket on relay startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveHolderInfo {
    pub session_id: String,
    pub socket_path: PathBuf,
    pub pid: Option<u32>,
    pub buffered: usize,
}

/// Synchronous variant of [`probe_live_holders`] for relay startup (`relay::start`).
pub fn probe_live_holders_sync(state_dir: &Path) -> Vec<LiveHolderInfo> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream as StdUnixStream;
    use std::time::Duration;

    let dir = state_dir.join(HOLDERS_DIR);
    if !verify_private_holders_dir(&dir) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut live = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("sock") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !crate::relay::is_valid_session_id(stem) {
            continue;
        }
        let Ok(mut stream) = StdUnixStream::connect(&path) else {
            continue;
        };
        let Ok(got_uid) = peer_uid(&stream) else {
            continue;
        };
        // SAFETY: geteuid has no preconditions and cannot fail.
        let want_uid = unsafe { libc::geteuid() };
        if got_uid != want_uid {
            continue;
        }
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
        let Ok(req) = serde_json::to_string(&HolderRequest::Status) else {
            continue;
        };
        if stream.write_all(format!("{req}\n").as_bytes()).is_err() {
            continue;
        }
        let mut line = String::new();
        if BufReader::new(stream).read_line(&mut line).is_err() {
            continue;
        }
        if let Ok(HolderEvent::Status {
            pid,
            alive: true,
            buffered,
        }) = serde_json::from_str::<HolderEvent>(line.trim())
        {
            live.push(LiveHolderInfo {
                session_id: stem.to_string(),
                socket_path: path,
                pid,
                buffered,
            });
        }
    }
    live.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    live
}

/// Scans `<state_dir>/holders/*.sock` and returns sockets whose holder reports `alive: true`.
pub async fn probe_live_holders(state_dir: &Path) -> Vec<LiveHolderInfo> {
    let dir = state_dir.join(HOLDERS_DIR);
    if !verify_private_holders_dir(&dir) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut live = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("sock") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !crate::relay::is_valid_session_id(stem) {
            continue;
        }
        if let Ok(HolderEvent::Status {
            pid,
            alive: true,
            buffered,
        }) = query_holder_status(&path).await
        {
            live.push(LiveHolderInfo {
                session_id: stem.to_string(),
                socket_path: path,
                pid,
                buffered,
            });
        }
    }
    live.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    live
}

/// Sends a single `status` request to a holder socket.
pub async fn query_holder_status(sock_path: &Path) -> std::io::Result<HolderEvent> {
    let mut stream = UnixStream::connect(sock_path).await?;
    verify_same_uid(&stream)?;
    write_event(&mut stream, &serde_json::to_value(HolderRequest::Status)?).await?;
    let mut reader = BufReader::new(stream).lines();
    let line = reader
        .next_line()
        .await?
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "holder closed"))?;
    serde_json::from_str(line.trim())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Sends a single `kill` request to a holder socket.
pub async fn kill_holder(sock_path: &Path) -> std::io::Result<()> {
    let mut stream = UnixStream::connect(sock_path).await?;
    verify_same_uid(&stream)?;
    write_event(&mut stream, &serde_json::to_value(HolderRequest::Kill)?).await?;
    let mut reader = BufReader::new(stream).lines();
    let _ = reader.next_line().await?;
    Ok(())
}

async fn write_event<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    value: &serde_json::Value,
) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await
}

async fn write_holder_event<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    event: &HolderEvent,
) -> std::io::Result<()> {
    let mut line = serde_json::to_string(event)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await
}

struct HolderShared {
    buffer: RingBuffer,
    pid: Option<u32>,
    alive: bool,
    exit_code: Option<i32>,
}

struct AttachGuard(Arc<AtomicUsize>);

impl Drop for AttachGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Entrypoint for `astrolabe-relay __hold --session <id> --state-dir <dir>`.
/// Reads one JSON [`HolderLaunchSpec`] line from stdin, calls `setsid()`, binds
/// `<state_dir>/holders/<session_id>.sock` (0600 inside 0700 dir), and serves until killed.
pub async fn run_holder_cli(session_id: &str, state_dir: &Path) -> std::io::Result<()> {
    if !crate::relay::is_valid_session_id(session_id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid session id: {}", crate::relay::log_text(session_id)),
        ));
    }
    let mut stdin_lines = BufReader::new(tokio::io::stdin()).lines();
    let spec_line = stdin_lines.next_line().await?.ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "holder expected a launch spec JSON line on stdin",
        )
    })?;
    let spec: HolderLaunchSpec = serde_json::from_str(spec_line.trim())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    // Detach into a new session so closing or restarting the parent relay does not signal us.
    // SAFETY: setsid has no preconditions; EPERM merely means we are already a session leader.
    unsafe {
        libc::setsid();
    }
    run_holder(session_id, state_dir, spec, None).await
}

fn ensure_private_holders_dir(holders_dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    match fs::symlink_metadata(holders_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("holders dir {} must not be a symlink", holders_dir.display()),
                ));
            }
            if !meta.is_dir() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("holders path {} is not a directory", holders_dir.display()),
                ));
            }
            // SAFETY: geteuid has no preconditions and cannot fail.
            let want_uid = unsafe { libc::geteuid() };
            if meta.uid() != want_uid {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "holders dir {} owned by uid {}, expected {want_uid}",
                        holders_dir.display(),
                        meta.uid()
                    ),
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(holders_dir)?;
            let meta = fs::symlink_metadata(holders_dir)?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "holders path {} must be a real directory",
                        holders_dir.display()
                    ),
                ));
            }
            // SAFETY: geteuid has no preconditions and cannot fail.
            let want_uid = unsafe { libc::geteuid() };
            if meta.uid() != want_uid {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "holders dir {} owned by uid {}, expected {want_uid}",
                        holders_dir.display(),
                        meta.uid()
                    ),
                ));
            }
        }
        Err(e) => return Err(e),
    }
    fs::set_permissions(holders_dir, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn prepare_holder_socket(sock_path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(sock_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "holder socket path {} must not be a symlink",
                        sock_path.display()
                    ),
                ));
            }
            match std::os::unix::net::UnixStream::connect(sock_path) {
                Ok(mut stream) => {
                    use std::io::{BufRead, BufReader, Read, Write};
                    use std::time::Duration;
                    // On macOS, a dropped listener fd briefly inherited across a concurrent fork
                    // can still accept connect() until exec closes it; confirm a live peer answers
                    // status (and fail closed on foreign UID or timeout).
                    verify_same_uid(&stream)?;
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
                    let dead = match stream.write_all(b"{\"op\":\"status\"}\n") {
                        Ok(()) => {
                            let mut line = String::new();
                            match BufReader::new(stream.take(4096)).read_line(&mut line) {
                                Ok(0) => true,
                                Ok(_) => false,
                                Err(e)
                                    if matches!(
                                        e.kind(),
                                        std::io::ErrorKind::UnexpectedEof
                                            | std::io::ErrorKind::ConnectionReset
                                            | std::io::ErrorKind::BrokenPipe
                                    ) =>
                                {
                                    true
                                }
                                Err(_) => false,
                            }
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::BrokenPipe
                                    | std::io::ErrorKind::ConnectionReset
                            ) =>
                        {
                            true
                        }
                        Err(_) => false,
                    };
                    if dead {
                        let _ = fs::remove_file(sock_path);
                    } else {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::AddrInUse,
                            format!("holder socket already live: {}", sock_path.display()),
                        ));
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                    ) =>
                {
                    let _ = fs::remove_file(sock_path);
                }
                Err(e) => {
                    return Err(std::io::Error::new(
                        e.kind(),
                        format!(
                            "cannot probe existing holder socket {}: {e}",
                            sock_path.display()
                        ),
                    ));
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    Ok(())
}

/// Runs the holder loop directly (also called by integration tests).
/// When `ready_tx` is provided, sends the bound socket path once listening.
pub async fn run_holder(
    session_id: &str,
    state_dir: &Path,
    spec: HolderLaunchSpec,
    ready_tx: Option<oneshot::Sender<PathBuf>>,
) -> std::io::Result<()> {
    if !crate::relay::is_valid_session_id(session_id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid session id",
        ));
    }
    let holders_dir = state_dir.join(HOLDERS_DIR);
    ensure_private_holders_dir(&holders_dir)?;
    let sock_path = holder_socket_path(state_dir, session_id);
    prepare_holder_socket(&sock_path)?;
    let listener = UnixListener::bind(&sock_path)?;
    fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600))?;
    peer_auth::verify_private_socket(&sock_path)?;

    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .current_dir(&spec.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (k, v) in &spec.env_changes {
        match v {
            Some(val) => {
                cmd.env(k, val);
            }
            None => {
                cmd.env_remove(k);
            }
        }
    }
    let mut child = cmd.spawn()?;
    let pid = child.id();
    let mut child_stdin = child
        .stdin
        .take()
        .ok_or_else(|| std::io::Error::other("missing child stdin"))?;
    let child_stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("missing child stdout"))?;

    let shared = Arc::new(Mutex::new(HolderShared {
        buffer: RingBuffer::default(),
        pid,
        alive: true,
        exit_code: None,
    }));
    let attached = Arc::new(AtomicUsize::new(0));
    // Carry a monotonic sequence number internally so Attach deduplicates replay vs live
    // without changing the NDJSON wire format of HolderEvent.
    let (ev_tx, _) = broadcast::channel::<(u64, HolderEvent)>(MAX_BUFFER_LINES);
    let (stdin_tx, mut stdin_rx) =
        tokio::sync::mpsc::unbounded_channel::<(String, oneshot::Sender<Result<(), String>>)>();
    let (kill_tx, mut kill_rx) = oneshot::channel::<()>();
    let kill_tx = Arc::new(Mutex::new(Some(kill_tx)));

    let writer_task = tokio::spawn(async move {
        while let Some((mut line, ack)) = stdin_rx.recv().await {
            line.push('\n');
            let res = match child_stdin.write_all(line.as_bytes()).await {
                Ok(()) => child_stdin.flush().await.map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let failed = res.is_err();
            let _ = ack.send(res);
            if failed {
                break;
            }
        }
    });

    let shared_for_reader = Arc::clone(&shared);
    let attached_for_reader = Arc::clone(&attached);
    let ev_tx_for_reader = ev_tx.clone();
    let (done_tx, mut done_rx) = oneshot::channel::<()>();
    let reader_task = tokio::spawn(async move {
        let mut lines = BufReader::new(child_stdout).lines();
        loop {
            tokio::select! {
                _ = &mut kill_rx => {
                    let _ = child.start_kill();
                    break;
                }
                next = lines.next_line() => match next {
                    Ok(Some(line)) => {
                        let mut st = shared_for_reader.lock().await;
                        let seq = if attached_for_reader.load(Ordering::SeqCst) == 0 {
                            st.buffer.push_sequenced(line.clone())
                        } else {
                            st.buffer.alloc_seq()
                        };
                        let _ = ev_tx_for_reader.send((seq, HolderEvent::Line { line }));
                    }
                    Ok(None) | Err(_) => break,
                }
            }
        }
        let code = child.wait().await.ok().and_then(|s| s.code());
        {
            let mut st = shared_for_reader.lock().await;
            st.alive = false;
            st.exit_code = code;
            let seq = st.buffer.alloc_seq();
            let _ = ev_tx_for_reader.send((seq, HolderEvent::Exited { code }));
        }
        let _ = done_tx.send(());
    });

    if let Some(tx) = ready_tx {
        let _ = tx.send(sock_path.clone());
    }

    loop {
        tokio::select! {
            _ = &mut done_rx => {
                // Child exited or was killed; remove the socket and stop cleanly.
                break;
            }
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else { continue };
                if verify_same_uid(&stream).is_err() {
                    continue;
                }
                let shared = Arc::clone(&shared);
                let attached = Arc::clone(&attached);
                let ev_tx = ev_tx.clone();
                let stdin_tx = stdin_tx.clone();
                let kill_tx = Arc::clone(&kill_tx);
                tokio::spawn(async move {
                    let (r, mut w) = stream.into_split();
                    let mut lines = BufReader::new(r).lines();
                    while let Ok(Some(raw)) = lines.next_line().await {
                        let Ok(req) = serde_json::from_str::<HolderRequest>(raw.trim()) else {
                            let _ = write_holder_event(&mut w, &HolderEvent::Error { error: "invalid request".into() }).await;
                            continue;
                        };
                        match req {
                            HolderRequest::Status => {
                                let st = shared.lock().await;
                                let _ = write_holder_event(
                                    &mut w,
                                    &HolderEvent::Status {
                                        pid: st.pid,
                                        alive: st.alive,
                                        buffered: st.buffer.len(),
                                    },
                                ).await;
                                break;
                            }
                            HolderRequest::Stdin { line } => {
                                let (tx, rx) = oneshot::channel();
                                if stdin_tx.send((line, tx)).is_err() {
                                    let _ = write_holder_event(&mut w, &HolderEvent::Ack { ok: false, error: Some("child stdin closed".into()) }).await;
                                } else {
                                    match rx.await {
                                        Ok(Ok(())) => {
                                            let _ = write_holder_event(&mut w, &HolderEvent::Ack { ok: true, error: None }).await;
                                        }
                                        Ok(Err(e)) => {
                                            let _ = write_holder_event(&mut w, &HolderEvent::Ack { ok: false, error: Some(e) }).await;
                                        }
                                        Err(_) => {
                                            let _ = write_holder_event(&mut w, &HolderEvent::Ack { ok: false, error: Some("holder writer dropped".into()) }).await;
                                        }
                                    }
                                }
                            }
                            HolderRequest::Kill => {
                                if let Some(tx) = kill_tx.lock().await.take() {
                                    let _ = tx.send(());
                                }
                                let _ = write_holder_event(&mut w, &HolderEvent::Ack { ok: true, error: None }).await;
                                break;
                            }
                            HolderRequest::Attach => {
                                // Subscribe before draining the buffer so no event is missed,
                                // mark attached under the same lock so subsequent lines stream
                                // live without re-entering the buffer, and skip any broadcast
                                // event with seq <= last_seq to prevent duplicates.
                                let mut rx = ev_tx.subscribe();
                                let ((last_seq, replay), pid, alive, code) = {
                                    let mut st = shared.lock().await;
                                    let drained = st.buffer.drain_with_seq();
                                    attached.fetch_add(1, Ordering::SeqCst);
                                    (drained, st.pid, st.alive, st.exit_code)
                                };
                                let _attach_guard = AttachGuard(Arc::clone(&attached));
                                for line in replay {
                                    if write_holder_event(&mut w, &HolderEvent::Line { line }).await.is_err() {
                                        return;
                                    }
                                }
                                if write_holder_event(&mut w, &HolderEvent::Live { pid, alive }).await.is_err() {
                                    return;
                                }
                                if !alive {
                                    let _ = write_holder_event(&mut w, &HolderEvent::Exited { code }).await;
                                    return;
                                }
                                loop {
                                    tokio::select! {
                                        ev = rx.recv() => match ev {
                                            Ok((seq, _)) if seq <= last_seq => continue,
                                            Ok((_, event @ HolderEvent::Exited { .. })) => {
                                                let _ = write_holder_event(&mut w, &event).await;
                                                return;
                                            }
                                            Ok((_, event)) => {
                                                if write_holder_event(&mut w, &event).await.is_err() {
                                                    return;
                                                }
                                            }
                                            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                                let _ = write_holder_event(
                                                    &mut w,
                                                    &HolderEvent::Error {
                                                        error: format!(
                                                            "holder stream lagged: skipped {skipped} event(s)"
                                                        ),
                                                    },
                                                )
                                                .await;
                                                return;
                                            }
                                            Err(broadcast::error::RecvError::Closed) => return,
                                        },
                                        cmd = lines.next_line() => match cmd {
                                            Ok(Some(raw)) => match serde_json::from_str::<HolderRequest>(raw.trim()) {
                                                Ok(HolderRequest::Stdin { line }) => {
                                                    let (tx, ack_rx) = oneshot::channel();
                                                    let ok_err = if stdin_tx.send((line, tx)).is_err() {
                                                        Err("child stdin closed".into())
                                                    } else {
                                                        ack_rx.await.unwrap_or_else(|_| Err("holder writer dropped".into()))
                                                    };
                                                    let ev = match ok_err {
                                                        Ok(()) => HolderEvent::Ack { ok: true, error: None },
                                                        Err(e) => HolderEvent::Ack { ok: false, error: Some(e) },
                                                    };
                                                    if write_holder_event(&mut w, &ev).await.is_err() {
                                                        return;
                                                    }
                                                }
                                                Ok(HolderRequest::Kill) => {
                                                    if let Some(tx) = kill_tx.lock().await.take() {
                                                        let _ = tx.send(());
                                                    }
                                                    let _ = write_holder_event(&mut w, &HolderEvent::Ack { ok: true, error: None }).await;
                                                    return;
                                                }
                                                _ => {}
                                            },
                                            Ok(None) | Err(_) => return,
                                        }
                                    }
                                }
                            }
                        }
                    }
                });
            }
        }
    }

    let _ = fs::remove_file(&sock_path);
    writer_task.abort();
    let _ = reader_task.await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn ring_buffer_caps_lines_and_bytes() {
        let mut rb = RingBuffer::new(3, 10);
        rb.push("aaaa".into());
        rb.push("bbbb".into());
        rb.push("cc".into());
        assert_eq!(rb.snapshot(), vec!["aaaa", "bbbb", "cc"]);
        assert_eq!(rb.byte_len(), 10);
        // Adding "ddd" drops "aaaa" to stay within byte cap and line cap.
        rb.push("ddd".into());
        assert_eq!(rb.snapshot(), vec!["bbbb", "cc", "ddd"]);
        // A line longer than max_bytes is truncated on a UTF-8 char boundary.
        rb.push("éééééé".into()); // 12 bytes
        assert!(rb.byte_len() <= 10);
        assert_eq!(rb.len(), 1);
    }

    #[tokio::test]
    async fn holder_buffers_while_detached_replays_on_reconnect_and_kills_cleanly() {
        let dir = PathBuf::from(format!("/tmp/astro-hold-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (ready_tx, ready_rx) = oneshot::channel();
        let spec = HolderLaunchSpec {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "echo boot; while IFS= read -r l; do echo \"echo:$l\"; done".into(),
            ],
            cwd: dir.clone(),
            env_changes: Vec::new(),
        };
        let state_dir = dir.clone();
        let holder_task = tokio::spawn(async move {
            let _ = run_holder("cc-hold1", &state_dir, spec, Some(ready_tx)).await;
        });
        let sock = tokio::time::timeout(Duration::from_secs(5), ready_rx)
            .await
            .unwrap()
            .unwrap();

        let status = query_holder_status(&sock).await.unwrap();
        assert!(matches!(status, HolderEvent::Status { alive: true, .. }));
        let found = probe_live_holders(&dir).await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].session_id, "cc-hold1");

        // Send stdin while detached, disconnect, wait for output to buffer, then reconnect.
        {
            let mut s = UnixStream::connect(&sock).await.unwrap();
            write_event(
                &mut s,
                &serde_json::to_value(HolderRequest::Stdin { line: "one".into() }).unwrap(),
            )
            .await
            .unwrap();
            let mut lines = BufReader::new(s).lines();
            let ack: HolderEvent = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert!(matches!(ack, HolderEvent::Ack { ok: true, .. }));
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            if let Ok(HolderEvent::Status { buffered, .. }) = query_holder_status(&sock).await
                && buffered >= 2
            {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        // Attach and verify replay contains both "boot" and "echo:one".
        let mut s = UnixStream::connect(&sock).await.unwrap();
        write_event(&mut s, &serde_json::to_value(HolderRequest::Attach).unwrap())
            .await
            .unwrap();
        let mut lines = BufReader::new(s).lines();
        let mut replayed = Vec::new();
        loop {
            let ev: HolderEvent =
                serde_json::from_str(&tokio::time::timeout(Duration::from_secs(5), lines.next_line()).await.unwrap().unwrap().unwrap()).unwrap();
            match ev {
                HolderEvent::Line { line } => replayed.push(line),
                HolderEvent::Live { alive: true, .. } => break,
                other => panic!("unexpected event during replay: {other:?}"),
            }
        }
        assert!(replayed.contains(&"boot".to_string()), "{replayed:?}");
        assert!(replayed.contains(&"echo:one".to_string()), "{replayed:?}");

        // Clean kill removes the socket and ends the holder task.
        kill_holder(&sock).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), holder_task)
            .await
            .unwrap()
            .unwrap();
        assert!(!sock.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn holder_refuses_symlink_holders_dir() {
        let dir = PathBuf::from(format!("/tmp/ah-sym-{}", std::process::id()));
        let real = PathBuf::from(format!("/tmp/ah-symr-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&real);
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, dir.join(HOLDERS_DIR)).unwrap();

        let spec = HolderLaunchSpec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "exit 0".into()],
            cwd: dir.clone(),
            env_changes: Vec::new(),
        };
        let err = run_holder("cc-sym", &dir, spec, None).await.unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(err.to_string().contains("symlink"), "{err}");

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&real);
    }

    #[tokio::test]
    async fn holder_refuses_live_socket_and_replaces_stale_socket() {
        let dir = PathBuf::from(format!("/tmp/ah-live-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (ready_tx, ready_rx) = oneshot::channel();
        let spec = HolderLaunchSpec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "cat".into()],
            cwd: dir.clone(),
            env_changes: Vec::new(),
        };
        let d1 = dir.clone();
        let holder_task = tokio::spawn(async move {
            let _ = run_holder("cc-live", &d1, spec, Some(ready_tx)).await;
        });
        let sock = tokio::time::timeout(Duration::from_secs(5), ready_rx)
            .await
            .unwrap()
            .unwrap();

        // Attempting to start a second holder on the same live socket must fail without clobbering.
        let spec2 = HolderLaunchSpec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "cat".into()],
            cwd: dir.clone(),
            env_changes: Vec::new(),
        };
        let err = run_holder("cc-live", &dir, spec2, None).await.unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AddrInUse);
        assert!(err.to_string().contains("already live"), "{err}");
        assert!(matches!(
            query_holder_status(&sock).await.unwrap(),
            HolderEvent::Status { alive: true, .. }
        ));

        kill_holder(&sock).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), holder_task)
            .await
            .unwrap()
            .unwrap();

        // Create a stale socket file by binding and dropping a listener without unlinking.
        let stale_path = holder_socket_path(&dir, "cc-stale");
        {
            let _l = std::os::unix::net::UnixListener::bind(&stale_path).unwrap();
        }
        assert!(stale_path.exists());
        let (ready_tx, ready_rx) = oneshot::channel();
        let spec3 = HolderLaunchSpec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "cat".into()],
            cwd: dir.clone(),
            env_changes: Vec::new(),
        };
        let d3 = dir.clone();
        let stale_task = tokio::spawn(async move {
            run_holder("cc-stale", &d3, spec3, Some(ready_tx)).await
        });
        let new_sock = match tokio::time::timeout(Duration::from_secs(5), ready_rx).await {
            Ok(Ok(s)) => s,
            other => {
                let task_res = stale_task.await;
                panic!("stale holder failed before ready ({other:?}): {task_res:?}");
            }
        };
        kill_holder(&new_sock).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), stale_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn holder_attach_replay_is_duplicate_free_with_concurrent_output() {
        let dir = PathBuf::from(format!("/tmp/ah-dup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (ready_tx, ready_rx) = oneshot::channel();
        let spec = HolderLaunchSpec {
            program: "python3".into(),
            args: vec![
                "-u".into(),
                "-c".into(),
                "import time\nfor i in range(1, 61):\n    print(f'n:{i}', flush=True)\n    time.sleep(0.005)\n".into(),
            ],
            cwd: dir.clone(),
            env_changes: Vec::new(),
        };
        let d1 = dir.clone();
        let holder_task = tokio::spawn(async move {
            let _ = run_holder("cc-dup", &d1, spec, Some(ready_tx)).await;
        });
        let sock = tokio::time::timeout(Duration::from_secs(5), ready_rx)
            .await
            .unwrap()
            .unwrap();

        // Wait briefly so some lines are already in the ring buffer while more are still emitted.
        tokio::time::sleep(Duration::from_millis(80)).await;
        let mut s = UnixStream::connect(&sock).await.unwrap();
        write_event(&mut s, &serde_json::to_value(HolderRequest::Attach).unwrap())
            .await
            .unwrap();
        let mut lines = BufReader::new(s).lines();
        let mut seen = Vec::new();
        while let Ok(Some(raw)) =
            tokio::time::timeout(Duration::from_secs(5), lines.next_line())
                .await
                .unwrap()
        {
            match serde_json::from_str::<HolderEvent>(raw.trim()).unwrap() {
                HolderEvent::Line { line } => seen.push(line),
                HolderEvent::Live { .. } => continue,
                HolderEvent::Exited { .. } => break,
                other => panic!("unexpected event during duplicate-free attach: {other:?}"),
            }
        }
        let expected: Vec<String> = (1..=60).map(|i| format!("n:{i}")).collect();
        assert_eq!(seen, expected, "replay + live stream must be exact and duplicate-free");
        tokio::time::timeout(Duration::from_secs(5), holder_task)
            .await
            .unwrap()
            .unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn holder_replays_only_lines_emitted_while_detached() {
        let dir = PathBuf::from(format!("/tmp/ah-det-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (ready_tx, ready_rx) = oneshot::channel();
        let spec = HolderLaunchSpec {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "while IFS= read -r l; do echo \"$l\"; done".into(),
            ],
            cwd: dir.clone(),
            env_changes: Vec::new(),
        };
        let d1 = dir.clone();
        let holder_task = tokio::spawn(async move {
            let _ = run_holder("cc-det", &d1, spec, Some(ready_tx)).await;
        });
        let sock = tokio::time::timeout(Duration::from_secs(5), ready_rx)
            .await
            .unwrap()
            .unwrap();

        // First attach: receives line "a" live, which must not be buffered.
        let mut s1 = UnixStream::connect(&sock).await.unwrap();
        write_event(&mut s1, &serde_json::to_value(HolderRequest::Attach).unwrap())
            .await
            .unwrap();
        let mut lines1 = BufReader::new(s1).lines();
        let live_ev: HolderEvent = serde_json::from_str(
            &tokio::time::timeout(Duration::from_secs(5), lines1.next_line())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert!(matches!(live_ev, HolderEvent::Live { alive: true, .. }));

        {
            let mut tx = UnixStream::connect(&sock).await.unwrap();
            write_event(
                &mut tx,
                &serde_json::to_value(HolderRequest::Stdin { line: "a".into() }).unwrap(),
            )
            .await
            .unwrap();
            let mut ack_lines = BufReader::new(tx).lines();
            let ack: HolderEvent =
                serde_json::from_str(&ack_lines.next_line().await.unwrap().unwrap()).unwrap();
            assert!(matches!(ack, HolderEvent::Ack { ok: true, .. }));
        }
        let got_a: HolderEvent = serde_json::from_str(
            &tokio::time::timeout(Duration::from_secs(5), lines1.next_line())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert!(matches!(got_a, HolderEvent::Line { ref line } if line == "a"), "{got_a:?}");

        // Disconnect client 1, then emit line "b" while detached.
        drop(lines1);
        tokio::time::sleep(Duration::from_millis(150)).await;
        {
            let mut tx = UnixStream::connect(&sock).await.unwrap();
            write_event(
                &mut tx,
                &serde_json::to_value(HolderRequest::Stdin { line: "b".into() }).unwrap(),
            )
            .await
            .unwrap();
            let mut ack_lines = BufReader::new(tx).lines();
            let ack: HolderEvent =
                serde_json::from_str(&ack_lines.next_line().await.unwrap().unwrap()).unwrap();
            assert!(matches!(ack, HolderEvent::Ack { ok: true, .. }));
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            if let Ok(HolderEvent::Status { buffered, .. }) = query_holder_status(&sock).await
                && buffered >= 1
            {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        // Re-attach: must replay "b" ONLY, never "a".
        let mut s2 = UnixStream::connect(&sock).await.unwrap();
        write_event(&mut s2, &serde_json::to_value(HolderRequest::Attach).unwrap())
            .await
            .unwrap();
        let mut lines2 = BufReader::new(s2).lines();
        let mut replayed = Vec::new();
        loop {
            let ev: HolderEvent = serde_json::from_str(
                &tokio::time::timeout(Duration::from_secs(5), lines2.next_line())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
            match ev {
                HolderEvent::Line { line } => replayed.push(line),
                HolderEvent::Live { alive: true, .. } => break,
                other => panic!("unexpected event during detached replay: {other:?}"),
            }
        }
        assert_eq!(replayed, vec!["b".to_string()]);

        kill_holder(&sock).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), holder_task)
            .await
            .unwrap()
            .unwrap();
        let _ = fs::remove_dir_all(&dir);
    }
}
