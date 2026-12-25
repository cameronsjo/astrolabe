//! FORK(astrolabe-session): Background Unix-socket NDJSON client for
//! `<passwd_home>/.local/state/astrolabe/session.sock`.
//!
//! Resolves the socket path from the password database (`astrolabe::state_dir`),
//! never `$HOME`. Uses `async_channel` to bridge background I/O into the GPUI
//! foreground event loop.

#[cfg(unix)]
use std::collections::HashMap;
use std::sync::Arc;
#[cfg(unix)]
use std::sync::{Condvar, Mutex, atomic::{AtomicU64, Ordering}};
#[cfg(not(unix))]
use std::sync::atomic::{AtomicBool, Ordering};

use super::protocol::{SessionSocketFrame, SessionSocketRequest};

/// Inbound events delivered from the background socket thread to `SessionView`.
#[derive(Clone, Debug)]
pub enum ClientEvent {
    Frame(SessionSocketFrame),
    Reconnecting { attempt: u32, error: Option<String> },
    Error(String),
    Notice(String),
}

#[cfg(unix)]
struct StreamSlot {
    stream: Option<std::os::unix::net::UnixStream>,
    generation: u64,
    shutdown: bool,
    /// User messages of the current `offline_epoch` queued while
    /// disconnected and not yet handled.
    offline_sends: usize,
    /// Bumped by every Stop or cancel-queued Interrupt; a `Send` from an
    /// older epoch is dropped, not written.
    offline_epoch: u64,
    /// The current epoch's `Send`s the writer has not finished with, by
    /// `client_id`, so one can be withdrawn on its own.
    sends: HashMap<String, SendState>,
}

/// Where a tracked `Send` is on its way to the socket.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SendState {
    /// Not written. `offline`: it counts toward `MAX_OFFLINE_SENDS`.
    Waiting { offline: bool },
    /// Being written, so the relay may already have it.
    /// `withdraw`: the user asked for it back meanwhile, so a failed write is not retried.
    Writing { withdraw: bool },
    /// Withdrawn by the user: dropped, not written.
    Withdrawn,
}

#[cfg(unix)]
impl StreamSlot {
    fn is_withdrawn(&self, client_id: Option<&str>) -> bool {
        client_id.is_some_and(|id| self.sends.get(id) == Some(&SendState::Withdrawn))
    }
}

/// The `client_id` of a `Send`.
#[cfg(unix)]
fn send_id(req: &SessionSocketRequest) -> Option<&str> {
    match req {
        SessionSocketRequest::Send { client_id, .. } => client_id.as_deref(),
        _ => None,
    }
}

/// Most user messages kept while disconnected; later ones are dropped.
#[cfg(unix)]
const MAX_OFFLINE_SENDS: usize = 32;

/// A request plus the connection generation it was made on (`None`: a
/// `Send` queued while disconnected) and the offline epoch at that time.
#[cfg(unix)]
struct Outgoing {
    req: SessionSocketRequest,
    made_on: Option<u64>,
    epoch: u64,
}

/// Handle held by `SessionView` to send requests and receive streamed frames.
pub struct SessionClient {
    #[cfg(unix)]
    cmd_tx: async_channel::Sender<Outgoing>,
    #[cfg(not(unix))]
    cmd_tx: async_channel::Sender<SessionSocketRequest>,
    pub events: async_channel::Receiver<ClientEvent>,
    #[cfg(unix)]
    stream_state: Arc<(Mutex<StreamSlot>, Condvar)>,
    #[cfg(not(unix))]
    shutdown: Arc<AtomicBool>,
    #[cfg(all(test, unix))]
    handles: Vec<std::thread::JoinHandle<()>>,
}

impl SessionClient {
    /// Spawns background reader and dedicated writer threads that connect to
    /// `session.sock`, subscribe to `session_id`, and stream frames until dropped.
    pub fn connect(session_id: String) -> Self {
        #[cfg(unix)]
        {
            Self::connect_internal(session_id, session_socket_path(), true)
        }
        #[cfg(not(unix))]
        {
            let (cmd_tx, cmd_rx) = async_channel::bounded::<SessionSocketRequest>(128);
            let (ev_tx, ev_rx) = async_channel::bounded::<ClientEvent>(2048);
            let shutdown = Arc::new(AtomicBool::new(false));
            let stop = shutdown.clone();
            std::thread::Builder::new()
                .name("astrolabe-session".into())
                .spawn(move || run_loop(session_id, cmd_rx, ev_tx, stop))
                .ok();
            Self { cmd_tx, events: ev_rx, shutdown }
        }
    }

    #[cfg(unix)]
    fn connect_internal(
        session_id: String,
        sock_path: Result<std::path::PathBuf, String>,
        verify_peer: bool,
    ) -> Self {
        let (cmd_tx, cmd_rx) = async_channel::bounded::<Outgoing>(128);
        let (ev_tx, ev_rx) = async_channel::bounded::<ClientEvent>(2048);
        let stream_state = Arc::new((
            Mutex::new(StreamSlot { stream: None, generation: 0, shutdown: false, offline_sends: 0, offline_epoch: 0, sends: HashMap::new() }),
            Condvar::new(),
        ));

        let reader_state = stream_state.clone();
        let reader_ev_tx = ev_tx.clone();
        let reader_handle = std::thread::Builder::new()
            .name("astrolabe-session".into())
            .spawn(move || run_reader_loop(session_id, sock_path, verify_peer, reader_ev_tx, reader_state))
            .ok();

        let writer_state = stream_state.clone();
        let writer_handle = std::thread::Builder::new()
            .name("astrolabe-session-write".into())
            .spawn(move || run_writer_loop(cmd_rx, ev_tx, writer_state))
            .ok();

        #[cfg(test)]
        let handles = reader_handle.into_iter().chain(writer_handle).collect();
        #[cfg(not(test))]
        let _ = (reader_handle, writer_handle);

        Self {
            cmd_tx,
            events: ev_rx,
            stream_state,
            #[cfg(test)]
            handles,
        }
    }

    #[cfg(all(test, unix))]
    fn take_handles(&mut self) -> Vec<std::thread::JoinHandle<()>> {
        std::mem::take(&mut self.handles)
    }

    /// Enqueues a `SessionSocketRequest`; `false` when it was dropped.
    ///
    /// While disconnected, a `Send` (the user's message) waits for the next
    /// connection, up to `MAX_OFFLINE_SENDS`. Any other request is dropped
    /// here, so a mode change clicked offline never fires after a reconnect.
    /// A Stop or a cancel-queued Interrupt discards the messages not yet
    /// written, so they don't start a turn the user halted.
    #[cfg(unix)]
    pub fn send(&self, req: SessionSocketRequest) -> bool {
        let is_send = matches!(req, SessionSocketRequest::Send { .. });
        let mut guard = self.stream_state.0.lock().unwrap_or_else(|e| e.into_inner());
        // The reader has stopped for good (a version mismatch, or the client is closing):
        // nothing would write it.
        if guard.shutdown {
            return false;
        }
        // A Stop or cancel-queued Interrupt discards every message not yet written,
        // also when made online: the writer may be stuck on a dying socket.
        if matches!(
            req,
            SessionSocketRequest::Stop { .. } | SessionSocketRequest::Interrupt { cancel_queued: true, .. }
        ) {
            guard.offline_epoch = guard.offline_epoch.wrapping_add(1);
            guard.offline_sends = 0;
            guard.sends.clear();
            // Wake a writer parked on a now-discarded message so it drains it.
            self.stream_state.1.notify_all();
        }
        let made_on = if guard.stream.is_some() {
            Some(guard.generation)
        } else if is_send && guard.offline_sends < MAX_OFFLINE_SENDS {
            None
        } else {
            return false;
        };
        let epoch = guard.offline_epoch;
        let id = send_id(&req).map(str::to_owned);
        let queued = self.cmd_tx.try_send(Outgoing { req, made_on, epoch }).is_ok();
        if queued {
            let offline = made_on.is_none();
            if offline {
                guard.offline_sends += 1;
            }
            if let Some(id) = id {
                guard.sends.insert(id, SendState::Waiting { offline });
            }
        }
        queued
    }

    /// Withdraws one `Send` by `client_id`, leaving every other message and the
    /// running turn alone. `false` when it is too late: it was written, or is
    /// being written, so the relay may have it. One being written is still
    /// dropped if that write fails.
    #[cfg(unix)]
    pub fn withdraw(&self, client_id: &str) -> bool {
        let mut guard = self.stream_state.0.lock().unwrap_or_else(|e| e.into_inner());
        let offline = match guard.sends.get_mut(client_id) {
            Some(state @ SendState::Waiting { .. }) => {
                let was = std::mem::replace(state, SendState::Withdrawn);
                was == SendState::Waiting { offline: true }
            }
            Some(SendState::Writing { withdraw }) => {
                *withdraw = true;
                return false;
            }
            Some(SendState::Withdrawn) | None => return false,
        };
        if offline {
            guard.offline_sends = guard.offline_sends.saturating_sub(1);
        }
        // Wake a writer parked on this message so it drains it.
        self.stream_state.1.notify_all();
        true
    }

    /// Withdraws one `Send` (no transport off unix, so none was ever written).
    #[cfg(not(unix))]
    pub fn withdraw(&self, _client_id: &str) -> bool {
        true
    }

    /// Enqueues a `SessionSocketRequest` (no transport off unix).
    #[cfg(not(unix))]
    pub fn send(&self, req: SessionSocketRequest) -> bool {
        self.cmd_tx.try_send(req).is_ok()
    }
}

impl Drop for SessionClient {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            let stream = {
                let (lock, cvar) = &*self.stream_state;
                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                guard.shutdown = true;
                cvar.notify_all();
                guard.stream.take()
            };
            if let Some(s) = stream {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        }
        #[cfg(not(unix))]
        self.shutdown.store(true, Ordering::Relaxed);
        self.cmd_tx.close();
    }
}

/// Resolves `<passwd_home>/.local/state/astrolabe/session.sock` (never `$HOME`).
#[cfg(unix)]
pub fn session_socket_path() -> Result<std::path::PathBuf, String> {
    crate::fork::astrolabe::state_dir().map(|dir| dir.join("session.sock"))
}

/// Why `session.sock` can't be reached, in words that say what to do
/// (cameronsjo/herdr-app#234). `operator_up`: the relay's `operator.sock`
/// accepts, so a relay is running.
#[cfg(unix)]
fn unavailable_message(err: &std::io::Error, operator_up: bool) -> String {
    use std::io::ErrorKind::{ConnectionRefused, NotFound};
    match (err.kind(), operator_up) {
        (NotFound, true) => "the running Astrolabe relay has no session.sock: it is older than this app. \
            Update it (`just install` in the astrolabe repo), then start a new Chat"
            .into(),
        (NotFound | ConnectionRefused, false) => "the Astrolabe relay is not running (it stopped or was \
            restarted, which ends its sessions). Start a new Chat from the palette"
            .into(),
        _ => format!("session.sock unavailable: {err}"),
    }
}

#[cfg(unix)]
fn is_shutdown(stream_state: &Arc<(Mutex<StreamSlot>, Condvar)>) -> bool {
    stream_state.0.lock().unwrap_or_else(|e| e.into_inner()).shutdown
}

#[cfg(unix)]
fn wait_backoff(
    stream_state: &Arc<(Mutex<StreamSlot>, Condvar)>,
    delay: std::time::Duration,
) -> bool {
    let (lock, cvar) = &**stream_state;
    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let (guard, _) = cvar
        .wait_timeout_while(guard, delay, |s| !s.shutdown)
        .unwrap_or_else(|e| e.into_inner());
    guard.shutdown
}

#[cfg(unix)]
fn signal_shutdown(stream_state: &Arc<(Mutex<StreamSlot>, Condvar)>) {
    let stream = {
        let (lock, cvar) = &**stream_state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.shutdown = true;
        cvar.notify_all();
        guard.stream.take()
    };
    if let Some(s) = stream {
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
}

/// Single dedicated writer thread owning `cmd_rx` exclusively so reconnects
/// never leak zombie writer threads that could steal prompts. A `Send` waits
/// for the next connection. Any other request is written only on the
/// connection it was made on: one queued behind a waiting `Send`, or made just
/// before the socket died, is dropped so a stale click never fires later. A
/// `Send` from before a later Stop or cancel-queued Interrupt is dropped too, and
/// so is one the user withdrew.
#[cfg(unix)]
fn run_writer_loop(
    cmd_rx: async_channel::Receiver<Outgoing>,
    ev_tx: async_channel::Sender<ClientEvent>,
    stream_state: Arc<(Mutex<StreamSlot>, Condvar)>,
) {
    while let Ok(Outgoing { req, made_on, epoch }) = cmd_rx.recv_blocking() {
        let running = write_one(&req, made_on, epoch, &ev_tx, &stream_state);
        if !running {
            // Shut down: what is left was never sent, so it can still be withdrawn.
            return;
        }
        if matches!(req, SessionSocketRequest::Send { .. }) {
            let mut guard = stream_state.0.lock().unwrap_or_else(|e| e.into_inner());
            if guard.offline_epoch == epoch {
                let ended = send_id(&req).and_then(|id| guard.sends.remove(id));
                // `withdraw` already took a withdrawn message off the count.
                if made_on.is_none() && ended != Some(SendState::Withdrawn) {
                    guard.offline_sends = guard.offline_sends.saturating_sub(1);
                }
            }
        }
    }
}

/// Writes one request, or drops it when stale. Returns `false` once the
/// client is shutting down.
#[cfg(unix)]
fn write_one(
    req: &SessionSocketRequest,
    made_on: Option<u64>,
    epoch: u64,
    ev_tx: &async_channel::Sender<ClientEvent>,
    stream_state: &Arc<(Mutex<StreamSlot>, Condvar)>,
) -> bool {
    use std::io::Write;

    let wait_for_reconnect = matches!(req, SessionSocketRequest::Send { .. });
    let client_id = send_id(req);
    let is_stop = matches!(req, SessionSocketRequest::Stop { .. });
    let notify_stop_dropped = || {
        if is_stop {
            let _ = ev_tx.try_send(ClientEvent::Notice(
                "Stop was not delivered because the connection dropped; try Stop again once reconnected.".into(),
            ));
        }
    };
    let Ok(line) = serde_json::to_string(req) else {
        return true;
    };
    let payload = format!("{line}\n");

    loop {
        let (mut wstream, generation) = {
            let (lock, cvar) = &**stream_state;
            let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut guard = if wait_for_reconnect {
                cvar.wait_while(guard, |s| {
                    s.stream.is_none() && !s.shutdown && s.offline_epoch == epoch && !s.is_withdrawn(client_id)
                })
                    .unwrap_or_else(|e| e.into_inner())
            } else {
                guard
            };
            if guard.shutdown {
                return false;
            }
            // A non-Send request only goes out on the connection it was made on.
            if !wait_for_reconnect && made_on != Some(guard.generation) {
                notify_stop_dropped();
                return true;
            }
            // A message the user stopped or cancelled while offline is dropped.
            if wait_for_reconnect && epoch != guard.offline_epoch {
                return true;
            }
            if guard.is_withdrawn(client_id) {
                return true;
            }
            match guard.stream.as_ref().and_then(|s| s.try_clone().ok()) {
                Some(s) => {
                    // From here a withdrawal comes too late.
                    if let Some(state) = client_id.and_then(|id| guard.sends.get_mut(id)) {
                        *state = SendState::Writing { withdraw: false };
                    }
                    (s, guard.generation)
                }
                None => {
                    notify_stop_dropped();
                    return true; // disconnected non-Send request: drop it
                }
            }
        };

        if wstream.write_all(payload.as_bytes()).is_ok() {
            return true;
        }

        // Write failed on a dying socket; clear this generation and, for
        // `Send`, wait for the reader thread to reconnect before retrying.
        let (lock, cvar) = &**stream_state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        // It never arrived: it waits again, or is dropped if it was withdrawn meanwhile.
        let offline = made_on.is_none();
        if let Some(state) = client_id.and_then(|id| guard.sends.get_mut(id)) {
            let withdrawn = *state == SendState::Writing { withdraw: true };
            *state = if withdrawn { SendState::Withdrawn } else { SendState::Waiting { offline } };
            if withdrawn && offline {
                guard.offline_sends = guard.offline_sends.saturating_sub(1);
            }
        }
        if guard.shutdown {
            return false;
        }
        if guard.generation == generation {
            if let Some(old) = guard.stream.take() {
                let _ = old.shutdown(std::net::Shutdown::Both);
            }
            cvar.notify_all();
        }
        if !wait_for_reconnect {
            notify_stop_dropped();
            return true;
        }
    }
}

/// How long the relay has to answer the hello.
#[cfg(unix)]
const HELLO_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// What the relay answered to the hello.
#[cfg(unix)]
#[derive(Debug)]
enum Greeting {
    /// A relay this app works with.
    Matched,
    /// The app and the relay don't match: the error to show. Retrying won't help.
    Mismatched(String),
    /// The connection went away first; the frame that came instead, if any (an auth refusal).
    Lost(Option<SessionSocketFrame>),
}

/// Sends the hello (CAM-2821) and reads the relay's answer, at most [`HELLO_WAIT`].
#[cfg(unix)]
fn greet(
    stream: &std::os::unix::net::UnixStream,
    reader: &mut std::io::BufReader<&std::os::unix::net::UnixStream>,
) -> Greeting {
    use crate::fork::astrolabe::{MIN_RELAY_PROTOCOL, RELAY_PROTOCOL, relay_too_old, with_hint};
    use std::io::{BufRead, Write};

    let hello = SessionSocketRequest::Hello { protocol: RELAY_PROTOCOL };
    let sent = serde_json::to_string(&hello)
        .is_ok_and(|line| (&*stream).write_all(format!("{line}\n").as_bytes()).is_ok());
    if !sent || stream.set_read_timeout(Some(HELLO_WAIT)).is_err() {
        return Greeting::Lost(None);
    }
    let mut line = String::new();
    let read = reader.read_line(&mut line);
    if stream.set_read_timeout(None).is_err() || !matches!(read, Ok(n) if n > 0) {
        return Greeting::Lost(None);
    }
    match serde_json::from_str::<SessionSocketFrame>(line.trim()) {
        Ok(SessionSocketFrame::Hello { protocol, .. }) if protocol < MIN_RELAY_PROTOCOL => {
            Greeting::Mismatched(relay_too_old(Some(protocol)))
        }
        Ok(SessionSocketFrame::Hello { .. }) => Greeting::Matched,
        // This relay refuses this app: its own words and next step.
        Ok(SessionSocketFrame::Error { op, error, hint, .. }) if op == "hello" => {
            Greeting::Mismatched(with_hint(error, hint.as_deref()))
        }
        // A relay from before the hello can't read it.
        Ok(SessionSocketFrame::Error { op, .. }) if op == "parse" => Greeting::Mismatched(relay_too_old(None)),
        Ok(other) => Greeting::Lost(Some(other)),
        Err(_) => Greeting::Lost(None),
    }
}

/// Computes exponential reconnect backoff (200 ms .. 5 s) with deterministic jitter
/// up to ±25% so multiple session panes never thunder-herd a restarting relay.
#[cfg(unix)]
fn jittered_backoff(attempt: u32, seed: u64) -> std::time::Duration {
    let base_ms = (200u64 << attempt.min(5)).min(5000);
    let span = (base_ms / 2).max(1);
    let mixed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(u64::from(attempt).wrapping_mul(1442695040888963407));
    let offset = mixed % span;
    let ms = base_ms.saturating_sub(span / 2).saturating_add(offset).max(50).min(5000);
    std::time::Duration::from_millis(ms)
}

#[cfg(unix)]
fn run_reader_loop(
    session_id: String,
    sock_path: Result<std::path::PathBuf, String>,
    verify_peer: bool,
    ev_tx: async_channel::Sender<ClientEvent>,
    stream_state: Arc<(Mutex<StreamSlot>, Condvar)>,
) {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let sock = match sock_path {
        Ok(p) => p,
        Err(e) => {
            let _ = ev_tx.send_blocking(ClientEvent::Error(e));
            signal_shutdown(&stream_state);
            return;
        }
    };

    let last_seq = AtomicU64::new(0);
    let mut attempt: u32 = 0;
    let jitter_seed = {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos() as u64)
            .unwrap_or(0);
        nanos ^ (std::process::id() as u64)
    };
    let backoff = |attempt: u32| jittered_backoff(attempt, jitter_seed);

    while !is_shutdown(&stream_state) {
        match UnixStream::connect(&sock) {
            Ok(stream) => {
                // On macOS, verify the listener is the account's astrolabe-relay.
                #[cfg(target_os = "macos")]
                if verify_peer {
                    if let Err(e) = crate::fork::astrolabe::relay_exe().and_then(|want| {
                        crate::fork::astrolabe::peer_exe(&stream)
                            .and_then(|got| crate::fork::astrolabe::peer_allowed(&got, &want))
                    }) {
                        attempt = attempt.saturating_add(1);
                        let _ = ev_tx.send_blocking(ClientEvent::Reconnecting {
                            attempt,
                            error: Some(e),
                        });
                        if wait_backoff(&stream_state, backoff(attempt)) {
                            break;
                        }
                        continue;
                    }
                }
                #[cfg(not(target_os = "macos"))]
                let _ = verify_peer;

                let mut reader = BufReader::new(&stream);
                let greeted = match greet(&stream, &mut reader) {
                    Greeting::Matched => true,
                    Greeting::Mismatched(error) => {
                        // Reconnecting can't fix a version mismatch: say so once and stop.
                        let _ = stream.shutdown(std::net::Shutdown::Both);
                        let _ = ev_tx.send_blocking(ClientEvent::Error(error));
                        break;
                    }
                    Greeting::Lost(frame) => {
                        if let Some(frame) = frame {
                            let _ = ev_tx.send_blocking(ClientEvent::Frame(frame));
                        }
                        false
                    }
                };

                let sub = SessionSocketRequest::Subscribe {
                    session_id: session_id.clone(),
                    last_seq: last_seq.load(Ordering::Relaxed),
                };
                let subscribed = greeted
                    && serde_json::to_string(&sub)
                        .map(|line| (&stream).write_all(format!("{line}\n").as_bytes()).is_ok())
                        .unwrap_or(false);

                let mut my_gen = None;
                if subscribed {
                    // Publish the cloned stream to the dedicated writer thread and
                    // to `SessionClient::drop` so drop can `shutdown(Shutdown::Both)`.
                    let conn_gen = {
                        let (lock, cvar) = &*stream_state;
                        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.shutdown {
                            let _ = stream.shutdown(std::net::Shutdown::Both);
                            break;
                        }
                        guard.generation = guard.generation.wrapping_add(1);
                        guard.stream = stream.try_clone().ok();
                        cvar.notify_all();
                        guard.generation
                    };
                    my_gen = Some(conn_gen);

                    const MAX_RETAINED_BUF_CAP: usize = 64 * 1024;
                    let mut buf = String::new();
                    loop {
                        if buf.capacity() > MAX_RETAINED_BUF_CAP {
                            buf = String::new();
                        } else {
                            buf.clear();
                        }
                        match reader.read_line(&mut buf) {
                            Ok(0) => break, // EOF
                            Ok(_) => {
                                let trimmed = buf.trim();
                                if trimmed.is_empty() {
                                    continue;
                                }
                                let frame = match serde_json::from_str::<SessionSocketFrame>(trimmed) {
                                    Ok(frame) => frame,
                                    Err(e) => {
                                        tracing::warn!(
                                            "astrolabe session: unreadable session.sock frame ({e})"
                                        );
                                        continue;
                                    }
                                };
                                match &frame {
                                    SessionSocketFrame::Seed { latest_seq, .. }
                                    | SessionSocketFrame::Reseed { latest_seq, .. } => {
                                        last_seq.store(*latest_seq, Ordering::Relaxed);
                                    }
                                    SessionSocketFrame::Live { seq, .. } => {
                                        // A subscription that reached live counts as a success.
                                        attempt = 0;
                                        last_seq.fetch_max(*seq, Ordering::Relaxed);
                                    }
                                    SessionSocketFrame::Event { event } => {
                                        last_seq.fetch_max(event.seq, Ordering::Relaxed);
                                    }
                                    _ => {}
                                }
                                if ev_tx.send_blocking(ClientEvent::Frame(frame)).is_err() {
                                    signal_shutdown(&stream_state);
                                    break;
                                }
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                            Err(_) => break,
                        }
                    }
                }

                // Clear the disconnected stream slot before reconnecting.
                if let Some(conn_gen) = my_gen {
                    let (lock, _) = &*stream_state;
                    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.generation == conn_gen {
                        guard.stream = None;
                    }
                }
                let _ = stream.shutdown(std::net::Shutdown::Both);
                if is_shutdown(&stream_state) {
                    break;
                }
                // Back off after every lost connection too: a relay that refuses the peer or
                // the request closes right away, and an instant retry would spin.
                attempt = attempt.saturating_add(1);
                let _ = ev_tx.send_blocking(ClientEvent::Reconnecting {
                    attempt,
                    error: Some("session.sock connection closed".into()),
                });
                if wait_backoff(&stream_state, backoff(attempt)) {
                    break;
                }
            }
            Err(e) => {
                attempt = attempt.saturating_add(1);
                let operator_up = sock.parent().is_some_and(|dir| {
                    UnixStream::connect(dir.join("operator.sock")).is_ok()
                });
                let _ = ev_tx.send_blocking(ClientEvent::Reconnecting {
                    attempt,
                    error: Some(unavailable_message(&e, operator_up)),
                });
                if wait_backoff(&stream_state, backoff(attempt)) {
                    break;
                }
            }
        }
    }

    signal_shutdown(&stream_state);
}

#[cfg(not(unix))]
fn run_loop(
    _session_id: String,
    _cmd_rx: async_channel::Receiver<SessionSocketRequest>,
    ev_tx: async_channel::Sender<ClientEvent>,
    _shutdown: Arc<AtomicBool>,
) {
    let _ = ev_tx.send_blocking(ClientEvent::Error("Astrolabe sessions require macOS or Linux".into()));
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};

    use super::*;

    /// Answers the client's hello the way a current relay does.
    fn answer_hello(conn: &std::os::unix::net::UnixStream, reader: &mut BufReader<std::os::unix::net::UnixStream>) {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.contains("\"op\":\"hello\""), "expected hello first, got {line}");
        let hello = SessionSocketFrame::Hello {
            protocol: crate::fork::astrolabe::RELAY_PROTOCOL,
            min_client: 0,
            relay_version: "test".into(),
            features: vec![],
        };
        writeln!(&*conn, "{}", serde_json::to_string(&hello).unwrap()).unwrap();
    }

    /// The error a client reports when a relay answers its hello with `answer`, and how
    /// many more times it connected after that (none: a mismatch is not retried).
    fn mismatch_after(tag: &str, answer: &'static str) -> (String, usize) {
        let sock = temp_sock_path(tag);
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (conn, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(conn.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.contains("\"op\":\"hello\""), "got {line}");
            writeln!(&conn, "{answer}").unwrap();
            listener.set_nonblocking(true).unwrap();
            let until = Instant::now() + Duration::from_millis(800);
            let mut again = 0;
            while Instant::now() < until {
                if listener.accept().is_ok() {
                    again += 1;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            again
        });
        let mut client = SessionClient::connect_internal("s-v".into(), Ok(sock.clone()), false);
        let handles = client.take_handles();
        let error = loop {
            match client.events.recv_blocking().unwrap() {
                ClientEvent::Error(e) => break e,
                other => panic!("expected the mismatch error, got {other:?}"),
            }
        };
        let again = server.join().unwrap();
        let typed = SessionSocketRequest::Send { session_id: "s-v".into(), text: "hi".into(), behavior: None, client_id: None };
        assert!(!client.send(typed), "a message typed after a mismatch is refused, not queued");
        drop(client);
        for h in handles {
            h.join().unwrap();
        }
        let _ = std::fs::remove_file(&sock);
        (error, again)
    }

    /// CAM-2821: a relay from before the hello can't read it and says "parse"; the Chat says
    /// the relay is too old and what to do, once, instead of reconnecting forever.
    #[test]
    fn a_relay_older_than_the_hello_gets_a_plain_error_and_no_retry() {
        let (error, again) = mismatch_after(
            "old",
            r#"{"frame":"error","op":"parse","error":"invalid request: unknown variant `hello`"}"#,
        );
        let (what, next) = crate::fork::astrolabe::split_hint(&error);
        assert!(what.contains("older than this app"), "{error}");
        assert!(next.is_some_and(|n| n.contains("same release")), "{error}");
        assert_eq!(again, 0, "a mismatch is not retried");
    }

    #[test]
    fn a_relay_below_the_floor_or_refusing_the_app_is_a_mismatch() {
        let (error, again) = mismatch_after("zero", r#"{"frame":"hello","protocol":0}"#);
        assert!(error.contains("speaks protocol 0"), "{error}");
        assert_eq!(again, 0);
        let (error, _) = mismatch_after(
            "refuse",
            r#"{"frame":"error","op":"hello","error":"this app speaks protocol 1; the relay needs 2 or newer","code":"version_mismatch","hint":"Update both."}"#,
        );
        assert_eq!(crate::fork::astrolabe::split_hint(&error), ("this app speaks protocol 1; the relay needs 2 or newer", Some("Update both.")));
    }

    #[test]
    fn an_unreachable_session_sock_says_what_to_do() {
        use std::io::{Error, ErrorKind};
        let old = unavailable_message(&Error::from(ErrorKind::NotFound), true);
        assert!(old.contains("older than this app") && old.contains("just install"), "{old}");
        for kind in [ErrorKind::NotFound, ErrorKind::ConnectionRefused] {
            let down = unavailable_message(&Error::from(kind), false);
            assert!(down.contains("not running") && down.contains("new Chat"), "{down}");
        }
        let other = unavailable_message(&Error::from(ErrorKind::PermissionDenied), true);
        assert!(other.starts_with("session.sock unavailable: "), "{other}");
    }

    fn temp_sock_path(tag: &str) -> std::path::PathBuf {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::path::PathBuf::from(format!(
            "/tmp/h-as-{tag}-{}-{n}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn jittered_backoff_stays_bounded_and_varies_with_seed() {
        for attempt in 0..10 {
            let d = jittered_backoff(attempt, 42);
            assert!(d >= Duration::from_millis(50) && d <= Duration::from_millis(5000));
        }
        let samples: std::collections::HashSet<_> = (0..16)
            .map(|seed| jittered_backoff(2, seed))
            .collect();
        assert!(samples.len() > 1, "expected jitter variation across seeds");
    }

    #[test]
    fn session_socket_is_under_accounts_passwd_home() {
        let sock = session_socket_path().unwrap();
        assert!(sock.is_absolute());
        assert!(sock.ends_with(".local/state/astrolabe/session.sock"), "{}", sock.display());
    }

    #[test]
    fn drop_unblocks_reader_and_exits_promptly_against_live_listener() {
        let sock = temp_sock_path("drop");
        let listener = UnixListener::bind(&sock).unwrap();

        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(conn.try_clone().unwrap());
            answer_hello(&conn, &mut reader);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.contains("\"op\":\"subscribe\""), "expected subscribe, got {line}");
            // Send a live frame, then hold the socket open until the client drops.
            let live = serde_json::to_string(&SessionSocketFrame::Live {
                session_id: "s-drop".into(),
                seq: 1,
            })
            .unwrap();
            writeln!(conn, "{live}").unwrap();
            conn.flush().unwrap();
            // Block until client shuts down the socket.
            line.clear();
            let n = reader.read_line(&mut line).unwrap_or(0);
            assert_eq!(n, 0, "expected EOF when client drops");
        });

        let mut client = SessionClient::connect_internal("s-drop".into(), Ok(sock.clone()), false);
        let handles = client.take_handles();

        // Wait until we receive the Live frame so the reader is parked in `read_line`.
        let ev = client.events.recv_blocking().unwrap();
        assert!(matches!(ev, ClientEvent::Frame(SessionSocketFrame::Live { seq: 1, .. })));

        let t0 = Instant::now();
        drop(client);
        for h in handles {
            h.join().expect("client thread panicked");
        }
        server.join().expect("server thread panicked");
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "SessionClient::drop took too long to exit: {:?}",
            t0.elapsed()
        );

        let _ = std::fs::remove_file(&sock);
    }

    #[test]
    fn reconnect_delivers_commands_without_zombie_writer_stealing_them() {
        let sock = temp_sock_path("reconnect");
        let listener = UnixListener::bind(&sock).unwrap();

        let server = std::thread::spawn(move || {
            // Connection 1: accept subscribe, send Live, then close to force reconnect.
            {
                let (mut conn1, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(conn1.try_clone().unwrap());
                answer_hello(&conn1, &mut reader);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.contains("\"op\":\"subscribe\""));
                let live1 = serde_json::to_string(&SessionSocketFrame::Live {
                    session_id: "s-rec".into(),
                    seq: 1,
                })
                .unwrap();
                writeln!(conn1, "{live1}").unwrap();
                conn1.flush().unwrap();
                // Drop conn1 to trigger EOF + reconnect.
            }

            // Connection 2: accept re-subscribe, send Live, then read 3 commands.
            let (mut conn2, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(conn2.try_clone().unwrap());
            answer_hello(&conn2, &mut reader);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.contains("\"op\":\"subscribe\""));
            assert!(line.contains("\"last_seq\":1"), "expected last_seq=1 on reconnect: {line}");
            let live2 = serde_json::to_string(&SessionSocketFrame::Live {
                session_id: "s-rec".into(),
                seq: 2,
            })
            .unwrap();
            writeln!(conn2, "{live2}").unwrap();
            conn2.flush().unwrap();

            let mut received = Vec::new();
            for _ in 0..3 {
                line.clear();
                let n = reader.read_line(&mut line).unwrap();
                assert!(n > 0, "unexpected EOF before receiving all 3 commands");
                received.push(line.trim().to_owned());
            }
            received
        });

        let mut client = SessionClient::connect_internal("s-rec".into(), Ok(sock.clone()), false);
        let handles = client.take_handles();

        // Receive Live(1) from connection 1, then Reconnecting, then Live(2) from connection 2.
        let ev1 = client.events.recv_blocking().unwrap();
        assert!(matches!(ev1, ClientEvent::Frame(SessionSocketFrame::Live { seq: 1, .. })));
        loop {
            match client.events.recv_blocking().unwrap() {
                ClientEvent::Reconnecting { .. } => continue,
                ClientEvent::Frame(SessionSocketFrame::Live { seq: 2, .. }) => break,
                other => panic!("unexpected event before Live(2): {other:?}"),
            }
        }

        // Send 3 prompts after reconnect; all 3 must arrive in order on connection 2.
        for i in 1..=3 {
            client.send(SessionSocketRequest::Send {
                session_id: "s-rec".into(),
                text: format!("msg-{i}"),
                behavior: None,
                client_id: Some(format!("c-{i}")),
            });
        }

        let received = server.join().expect("server thread panicked");
        assert_eq!(received.len(), 3);
        assert!(received[0].contains("msg-1"), "got {:?}", received);
        assert!(received[1].contains("msg-2"), "got {:?}", received);
        assert!(received[2].contains("msg-3"), "got {:?}", received);

        drop(client);
        for h in handles {
            h.join().expect("client thread panicked");
        }
        let _ = std::fs::remove_file(&sock);
    }

    fn offline_send(client: &SessionClient, text: String) -> bool {
        client.send(SessionSocketRequest::Send {
            session_id: "s-off".into(),
            text,
            behavior: None,
            client_id: None,
        })
    }

    /// Connects, takes the relay away, runs `offline` while disconnected, brings
    /// the relay back and returns the request lines it receives after the
    /// re-subscribe.
    fn lines_after_offline(tag: &str, offline: impl FnOnce(&SessionClient)) -> Vec<String> {
        let sock = temp_sock_path(tag);
        let listener = UnixListener::bind(&sock).unwrap();
        let (offline_tx, offline_rx) = std::sync::mpsc::channel::<()>();
        let (resume_tx, resume_rx) = std::sync::mpsc::channel::<()>();

        let server_sock = sock.clone();
        let server = std::thread::spawn(move || {
            {
                let (mut conn1, _) = listener.accept().unwrap();
                // Go away entirely before closing conn1, so the client stays
                // disconnected until `resume`.
                drop(listener);
                let _ = std::fs::remove_file(&server_sock);
                let mut reader = BufReader::new(conn1.try_clone().unwrap());
                answer_hello(&conn1, &mut reader);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let live = serde_json::to_string(&SessionSocketFrame::Live {
                    session_id: "s-off".into(),
                    seq: 1,
                })
                .unwrap();
                writeln!(conn1, "{live}").unwrap();
                conn1.flush().unwrap();
            }
            offline_tx.send(()).unwrap();
            resume_rx.recv().unwrap();

            let listener = UnixListener::bind(&server_sock).unwrap();
            let (conn2, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(conn2.try_clone().unwrap());
            answer_hello(&conn2, &mut reader);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.contains("\"op\":\"subscribe\""), "got {line}");
            conn2.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
            let mut received = Vec::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => received.push(line.trim().to_owned()),
                }
            }
            received
        });

        let mut client = SessionClient::connect_internal("s-off".into(), Ok(sock.clone()), false);
        let handles = client.take_handles();
        let ev = client.events.recv_blocking().unwrap();
        assert!(matches!(ev, ClientEvent::Frame(SessionSocketFrame::Live { seq: 1, .. })));
        offline_rx.recv().unwrap();
        // The reader clears the stream before it reports Reconnecting.
        loop {
            if let ClientEvent::Reconnecting { .. } = client.events.recv_blocking().unwrap() {
                break;
            }
        }

        offline(&client);
        resume_tx.send(()).unwrap();

        let received = server.join().expect("server thread panicked");
        drop(client);
        for h in handles {
            h.join().expect("client thread panicked");
        }
        let _ = std::fs::remove_file(&sock);
        received
    }

    #[test]
    fn offline_keeps_capped_messages_and_drops_other_requests() {
        let received = lines_after_offline("offline", |client| {
            assert!(!client.send(SessionSocketRequest::Stop { session_id: "s-off".into() }));
            for i in 0..(MAX_OFFLINE_SENDS + 8) {
                assert_eq!(offline_send(client, format!("msg-{i}")), i < MAX_OFFLINE_SENDS);
            }
            assert!(!client.send(SessionSocketRequest::Interrupt {
                session_id: "s-off".into(),
                cancel_queued: false,
            }));
        });
        assert_eq!(received.len(), MAX_OFFLINE_SENDS, "got {received:?}");
        for (i, line) in received.iter().enumerate() {
            assert!(line.contains("\"op\":\"send\""), "non-send request leaked: {line}");
            assert!(line.contains(&format!("\"msg-{i}\"")), "out of order: {line}");
        }
    }

    #[test]
    fn offline_stop_discards_waiting_messages() {
        let received = lines_after_offline("offstop", |client| {
            assert!(offline_send(client, "before-stop".into()));
            assert!(!client.send(SessionSocketRequest::Interrupt {
                session_id: "s-off".into(),
                cancel_queued: true,
            }));
            assert!(offline_send(client, "after-cancel".into()));
            assert!(!client.send(SessionSocketRequest::Stop { session_id: "s-off".into() }));
            // The cap counts only messages still waiting.
            for i in 0..MAX_OFFLINE_SENDS {
                assert!(offline_send(client, format!("msg-{i}")), "cap counted discarded messages");
            }
        });
        assert_eq!(received.len(), MAX_OFFLINE_SENDS, "got {received:?}");
        assert!(received.iter().all(|l| !l.contains("before-stop") && !l.contains("after-cancel")), "got {received:?}");
    }

    fn send_with_id(id: &str, text: &str) -> SessionSocketRequest {
        SessionSocketRequest::Send {
            session_id: "s-off".into(),
            text: text.into(),
            behavior: Some("steer".into()),
            client_id: Some(id.into()),
        }
    }

    #[test]
    fn withdraw_drops_only_the_selected_waiting_message() {
        let received = lines_after_offline("withdraw", |client| {
            for id in ["c1", "c2", "c3"] {
                assert!(client.send(send_with_id(id, &format!("text-{id}"))));
            }
            // The middle one, then the one the writer is parked on.
            assert!(client.withdraw("c2"));
            assert!(client.withdraw("c1"));
            assert!(!client.withdraw("c2"), "a message is withdrawn once");
            assert!(!client.withdraw("unknown"));
        });
        assert_eq!(received.len(), 1, "got {received:?}");
        assert!(received[0].contains("text-c3"), "got {received:?}");
    }

    /// The tray's ✕ (herdr-app#219): the row and the message go, the others stay queued
    /// and are still delivered, and the agent is not interrupted.
    #[test]
    fn withdrawing_a_tray_row_keeps_the_other_rows_and_messages() {
        let mut store = super::super::store::ThreadStore::new("s-off");
        let received = lines_after_offline("withdrawrow", |client| {
            for id in ["c1", "c2", "c3"] {
                assert!(client.send(send_with_id(id, &format!("text-{id}"))));
                store.record_local_send(id.into(), format!("text-{id}"), Some("steer".into()));
            }
            super::super::view::withdraw_one(client, &mut store, "c2");
        });
        let rows: Vec<_> = store.queued_messages.iter().map(|q| q.client_id.as_str()).collect();
        assert_eq!(rows, ["c1", "c3"]);
        assert!(store.blocks.is_empty(), "an unsent message leaves no notice");
        assert_eq!(received.len(), 2, "got {received:?}");
        assert!(received[0].contains("text-c1") && received[1].contains("text-c3"), "got {received:?}");
    }

    /// A Stop pressed offline: nothing waiting starts the agent later, and its text comes back.
    #[test]
    fn an_offline_stop_gives_the_waiting_text_back() {
        let mut store = super::super::store::ThreadStore::new("s-off");
        let received = lines_after_offline("stopback", |client| {
            for id in ["c1", "c2"] {
                assert!(client.send(send_with_id(id, &format!("text-{id}"))));
                store.record_local_send(id.into(), format!("text-{id}"), Some("steer".into()));
            }
            assert_eq!(super::super::view::stop_run(client, &mut store), ["text-c1", "text-c2"]);
        });
        assert!(received.is_empty(), "got {received:?}");
        assert!(store.queued_messages.is_empty() && store.stopping().is_none());
        let said = store.blocks.iter().any(|b| matches!(&b.kind, super::super::store::BlockKind::SystemNotice { message, .. } if message.contains("back in the box")));
        assert!(said, "the failed Stop did not say where the text went");
    }

    #[test]
    fn a_withdrawn_message_frees_its_offline_place_once() {
        let received = lines_after_offline("withdrawcap", |client| {
            for i in 0..MAX_OFFLINE_SENDS {
                assert!(client.send(send_with_id(&format!("c{i}"), &format!("msg-{i}"))));
            }
            assert!(!client.send(send_with_id("over", "over")), "the cap is reached");
            assert!(client.withdraw("c0"));
            // The writer drains the withdrawn message; that must not free a second place.
            let drained = |client: &SessionClient| {
                !client.stream_state.0.lock().unwrap().sends.contains_key("c0")
            };
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !drained(client) {
                assert!(std::time::Instant::now() < deadline, "the parked writer never drained c0");
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(client.send(send_with_id("again", "again")));
            assert!(!client.send(send_with_id("over", "over")), "one withdrawal freed two places");
        });
        assert_eq!(received.len(), MAX_OFFLINE_SENDS, "got {received:?}");
        assert!(!received[0].contains("\"msg-0\"") && received.last().unwrap().contains("\"again\""), "got {received:?}");
    }

    /// Online: a message the writer has not reached can be withdrawn; one it wrote can't,
    /// and nothing else goes to the relay (no interrupt).
    #[test]
    fn online_withdraw_is_refused_once_the_message_was_written() {
        let (state, mut peer) = online_state(1, 0);
        let (cmd_tx, cmd_rx) = async_channel::unbounded();
        let (ev_tx, events) = async_channel::unbounded();
        let client = SessionClient { cmd_tx, events, stream_state: state.clone(), handles: Vec::new() };
        assert!(client.send(send_with_id("c1", "written")));
        assert!(client.send(send_with_id("c2", "held")));

        let first = cmd_rx.try_recv().unwrap();
        assert!(write_one(&first.req, first.made_on, first.epoch, &ev_tx, &state));
        assert!(!client.withdraw("c1"), "the relay already has it");
        assert!(client.withdraw("c2"));
        let second = cmd_rx.try_recv().unwrap();
        assert!(write_one(&second.req, second.made_on, second.epoch, &ev_tx, &state));

        let out = written(&mut peer);
        assert!(out.contains("written") && !out.contains("held"), "got {out}");
        assert!(cmd_rx.try_recv().is_err(), "a withdrawal sends the relay nothing");
        assert_eq!(state.0.lock().unwrap().offline_sends, 0);
    }

    /// A write that fails puts the message back to waiting, so it can still be withdrawn.
    #[test]
    fn a_message_whose_write_failed_can_be_withdrawn() {
        let (state, peer) = online_state(1, 0);
        let (cmd_tx, cmd_rx) = async_channel::unbounded();
        let (ev_tx, events) = async_channel::unbounded();
        let client = SessionClient { cmd_tx, events, stream_state: state.clone(), handles: Vec::new() };
        assert!(client.send(send_with_id("c1", "lost")));
        drop(peer);
        let writer_state = state.clone();
        let writer = std::thread::spawn(move || run_writer_loop(cmd_rx, ev_tx, writer_state));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while state.0.lock().unwrap().stream.is_some() {
            assert!(std::time::Instant::now() < deadline, "the failed write never cleared the stream");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(client.withdraw("c1"));
        while !state.0.lock().unwrap().sends.is_empty() {
            assert!(std::time::Instant::now() < deadline, "the parked writer never dropped it");
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(client);
        writer.join().unwrap();
    }

    /// The relay stalls mid-write and the user withdraws: too late to promise, but when
    /// that write fails the message is not sent again.
    #[test]
    fn a_message_withdrawn_during_a_failing_write_is_not_retried() {
        let (state, peer) = online_state(1, 0);
        let (cmd_tx, cmd_rx) = async_channel::unbounded();
        let (ev_tx, events) = async_channel::unbounded();
        let client = SessionClient { cmd_tx, events, stream_state: state.clone(), handles: Vec::new() };
        // Larger than the socket buffers, so the write blocks until the peer goes.
        assert!(client.send(send_with_id("c1", &"x".repeat(16 << 20))));
        let writer_state = state.clone();
        let writer = std::thread::spawn(move || run_writer_loop(cmd_rx, ev_tx, writer_state));
        let wait_for = |what: &str, done: &dyn Fn(&StreamSlot) -> bool| {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !done(&state.0.lock().unwrap()) {
                assert!(std::time::Instant::now() < deadline, "{what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for("the write never started", &|s| matches!(s.sends.get("c1"), Some(SendState::Writing { .. })));
        assert!(!client.withdraw("c1"), "the relay may already have it");
        drop(peer);
        // Drained while still offline: it does not wait for the next connection.
        wait_for("the withdrawn message still waits to be sent", &|s| s.sends.is_empty());
        drop(client);
        writer.join().unwrap();
    }

    /// The reader stops for good (a version mismatch) with a message still parked.
    #[test]
    fn a_message_left_by_a_shutdown_was_not_sent() {
        let (state, _peer) = online_state(1, 0);
        state.0.lock().unwrap().stream = None;
        let (cmd_tx, cmd_rx) = async_channel::unbounded();
        let (ev_tx, events) = async_channel::unbounded();
        let client = SessionClient { cmd_tx, events, stream_state: state.clone(), handles: Vec::new() };
        assert!(client.send(send_with_id("c1", "parked")));
        signal_shutdown(&state);
        run_writer_loop(cmd_rx, ev_tx, state);
        assert!(client.withdraw("c1"), "a message never written reads as already sent");
    }

    /// A stream slot that is online on `generation`, with the peer end returned
    /// non-blocking so a test can tell whether anything was written.
    fn online_state(generation: u64, offline_epoch: u64) -> (Arc<(Mutex<StreamSlot>, Condvar)>, std::os::unix::net::UnixStream) {
        let (ours, peer) = std::os::unix::net::UnixStream::pair().unwrap();
        peer.set_nonblocking(true).unwrap();
        let state = Arc::new((
            Mutex::new(StreamSlot {
                stream: Some(ours),
                generation,
                shutdown: false,
                offline_sends: 0,
                offline_epoch,
                sends: HashMap::new(),
            }),
            Condvar::new(),
        ));
        (state, peer)
    }

    /// What the peer end has received so far, without waiting.
    fn written(peer: &mut std::os::unix::net::UnixStream) -> String {
        use std::io::Read;
        let mut buf = [0u8; 4096];
        match peer.read(&mut buf) {
            Ok(n) => String::from_utf8_lossy(&buf[..n]).into_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => String::new(),
            Err(e) => panic!("peer read failed: {e}"),
        }
    }

    #[test]
    fn online_stop_discards_a_message_queued_before_it() {
        // Made online in epoch 0; a Stop since then moved the slot to epoch 1.
        let (ev_tx, ev_rx) = async_channel::unbounded();
        let (state, mut peer) = online_state(1, 1);
        let send = SessionSocketRequest::Send {
            session_id: "s-on".into(),
            text: "queued-before-stop".into(),
            behavior: None,
            client_id: None,
        };
        assert!(write_one(&send, Some(1), 0, &ev_tx, &state));
        assert_eq!(written(&mut peer), "", "a message from before the Stop was written");
        assert!(ev_rx.try_recv().is_err(), "a dropped message is not a notice");

        // A message from the current epoch still goes out on the live stream.
        let after = SessionSocketRequest::Send {
            session_id: "s-on".into(),
            text: "after-stop".into(),
            behavior: None,
            client_id: None,
        };
        assert!(write_one(&after, Some(1), 1, &ev_tx, &state));
        assert!(written(&mut peer).contains("after-stop"));
    }

    #[test]
    fn online_send_through_the_client_counts_as_online_and_stop_bumps_the_epoch() {
        // SessionClient::send on a live stream: a Stop discards what is waiting
        // (bumps the epoch) and a Send made online is not counted against the
        // offline cap.
        let (state, _peer) = online_state(3, 0);
        let (cmd_tx, cmd_rx) = async_channel::unbounded();
        let (_ev_tx, events) = async_channel::unbounded();
        let client = SessionClient { cmd_tx, events, stream_state: state.clone(), handles: Vec::new() };
        assert!(client.send(SessionSocketRequest::Send {
            session_id: "s-on".into(),
            text: "online".into(),
            behavior: None,
            client_id: None,
        }));
        assert!(client.send(SessionSocketRequest::Stop { session_id: "s-on".into() }));
        let guard = state.0.lock().unwrap();
        assert_eq!(guard.offline_epoch, 1, "a Stop made online must discard waiting messages too");
        assert_eq!(guard.offline_sends, 0);
        drop(guard);
        let first = cmd_rx.try_recv().unwrap();
        assert_eq!(first.made_on, Some(3));
        assert_eq!(first.epoch, 0);
        let stop = cmd_rx.try_recv().unwrap();
        assert_eq!(stop.made_on, Some(3));
        assert_eq!(stop.epoch, 1);
    }

    #[test]
    fn online_interrupt_from_an_old_connection_is_dropped_without_a_notice() {
        let (ev_tx, ev_rx) = async_channel::unbounded();
        let (state, mut peer) = online_state(2, 0);
        let interrupt = SessionSocketRequest::Interrupt { session_id: "s-on".into(), cancel_queued: false };
        assert!(write_one(&interrupt, Some(1), 0, &ev_tx, &state));
        assert_eq!(written(&mut peer), "", "a request from generation 1 went out on generation 2");
        assert!(ev_rx.try_recv().is_err(), "only a dropped Stop gets a notice");
    }

    #[test]
    fn stop_dropped_on_stale_generation_emits_notice() {
        let (ev_tx, ev_rx) = async_channel::unbounded();
        let state = Arc::new((
            Mutex::new(StreamSlot {
                stream: None,
                generation: 2,
                shutdown: false,
                offline_sends: 0,
                offline_epoch: 0,
                sends: HashMap::new(),
            }),
            Condvar::new(),
        ));
        let stop = SessionSocketRequest::Stop { session_id: "s-stale".into() };
        assert!(write_one(&stop, Some(1), 0, &ev_tx, &state));
        match ev_rx.try_recv().expect("expected notice for dropped Stop") {
            ClientEvent::Notice(msg) => assert!(msg.contains("Stop was not delivered"), "got {msg}"),
            other => panic!("expected ClientEvent::Notice, got {other:?}"),
        }
    }
}
