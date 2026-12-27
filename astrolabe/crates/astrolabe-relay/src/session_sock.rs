//! Bidirectional NDJSON stream over `<state_dir>/session.sock` for native session panes.
//!
//! Security boundary:
//! - Every connection is authenticated via `peer_auth::peer_identity` + `decide_session_client`
//!   (`LOCAL_PEERTOKEN` + `proc_pidpath_audittoken`, matching the exact herdr-app GUI binary)
//!   **before** reading any request bytes.
//! - Allowed requests: subscribe, send, interrupt, stop, set model/thinking/effort/permission
//!   mode, and handoff. `Stop` and a handoff to the terminal deny any pending approvals as
//!   `child_exit`, like `operator.sock` `Kill`.
//! - `SessionSocketRequest` intentionally excludes `Approve`, `Deny`, `AnswerForm`, and
//!   `SessionNew`: those stay strictly on `operator.sock`.

use crate::event_log::{LoggedEvent, ReplayWindow};
use crate::peer_auth;
use crate::error::ErrorCode;
use crate::relay::{
    self, REQUEST_LINE_MAX, RequestLine, SharedRelay, is_valid_session_id, log_text,
    read_request_line,
};
use astrolabe_protocol::{ClientCommand, SessionSocketFrame, SessionSocketRequest};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::broadcast;

/// Binds `<state_dir>/session.sock` with mode `0600` and verifies ownership/permissions.
pub fn bind_session_socket(state_dir: &Path) -> std::io::Result<(PathBuf, UnixListener)> {
    let sock_path = state_dir.join("session.sock");
    if sock_path.exists() {
        let _ = fs::remove_file(&sock_path);
    }
    let listener = UnixListener::bind(&sock_path)?;
    fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600))?;
    peer_auth::verify_private_socket(&sock_path)?;
    Ok((sock_path, listener))
}

async fn write_frame<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    frame: &SessionSocketFrame,
) -> std::io::Result<()> {
    let mut line = serde_json::to_string(frame)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await
}

/// Aborts the connection's reader task on every way out of `handle_session_conn`.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Handles one connected `session.sock` client.
pub async fn handle_session_conn(mut stream: UnixStream, state: SharedRelay) -> std::io::Result<()> {
    // Peer check BEFORE reading any bytes from the socket.
    let identity = peer_auth::peer_identity(&stream);
    let policy = relay::approver_policy(&state);
    let peer = match identity.and_then(|p| peer_auth::decide_session_client(&p, &policy).map(|()| p))
    {
        Ok(p) => p,
        Err(reason) => {
            crate::relay_log!("[astrolabe-relay] session.sock connection refused. Reason: {reason}");
            let _ = write_frame(
                &mut stream,
                &SessionSocketFrame::error("auth", ErrorCode::NotAllowed, reason),
            )
            .await;
            return Ok(());
        }
    };
    #[cfg(target_os = "linux")]
    if let Err(reason) = relay::check_not_agent_descendant(&state, peer.pid) {
        crate::relay_log!("[astrolabe-relay] session.sock connection refused. Reason: {reason}");
        let _ = write_frame(
            &mut stream,
            &SessionSocketFrame::error("auth", ErrorCode::NotAllowed, reason),
        )
        .await;
        return Ok(());
    }

    let (read_half, mut write_half) = stream.into_split();
    // `read_request_line` is not cancel-safe: dropping it mid-line (when an event wins the
    // select below) loses the bytes already read. A reader task owns the half and hands
    // whole lines over a channel, which is cancel-safe to receive from.
    let (line_tx, mut line_rx) = tokio::sync::mpsc::channel::<std::io::Result<RequestLine>>(16);
    let _reader_task = AbortOnDrop(tokio::spawn(async move {
        let mut reader = BufReader::new(read_half);
        loop {
            let res = read_request_line(&mut reader, REQUEST_LINE_MAX).await;
            let stop = !matches!(res, Ok(RequestLine::Line(_)));
            if line_tx.send(res).await.is_err() || stop {
                break;
            }
        }
    }));

    let mut subscribed_session: Option<String> = None;
    let mut rx: Option<broadcast::Receiver<Arc<LoggedEvent>>> = None;
    let mut last_sent_seq: u64 = 0;

    loop {
        tokio::select! {
            line_res = line_rx.recv() => {
                let Some(line_res) = line_res else { break };
                match line_res? {
                    RequestLine::Closed => break,
                    RequestLine::TooLong => {
                        let _ = write_frame(
                            &mut write_half,
                            &SessionSocketFrame::error("parse", ErrorCode::VersionMismatch, format!("request line exceeds {REQUEST_LINE_MAX} bytes")),
                        ).await;
                        break;
                    }
                    RequestLine::Line(raw) => {
                        let trimmed = raw.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let req = match serde_json::from_str::<SessionSocketRequest>(trimmed) {
                            Ok(r) => r,
                            Err(e) => {
                                if write_frame(
                                    &mut write_half,
                                    &SessionSocketFrame::error("parse", ErrorCode::VersionMismatch, format!("invalid request: {e}")),
                                ).await.is_err() {
                                    break;
                                }
                                continue;
                            }
                        };
                        match req {
                            SessionSocketRequest::Hello { protocol } => {
                                let too_old = astrolabe_protocol::client_too_old(protocol);
                                let reply = if too_old {
                                    SessionSocketFrame::error("hello", ErrorCode::VersionMismatch, format!(
                                        "this app speaks protocol {protocol}; the relay needs {} or newer",
                                        astrolabe_protocol::MIN_CLIENT_PROTOCOL
                                    ))
                                } else {
                                    SessionSocketFrame::hello()
                                };
                                if write_frame(&mut write_half, &reply).await.is_err() || too_old {
                                    break;
                                }
                            }
                            SessionSocketRequest::Subscribe { session_id, last_seq } => {
                                if !is_valid_session_id(&session_id) {
                                    if write_frame(
                                        &mut write_half,
                                        &SessionSocketFrame::error("subscribe", ErrorCode::NoSession, format!("invalid session_id: {}", log_text(&session_id))),
                                    ).await.is_err() {
                                        break;
                                    }
                                    continue;
                                }
                                // Subscribe to broadcast BEFORE snapshotting EventLog so no event
                                // emitted concurrently can fall into a gap between seed and live.
                                let (new_rx, window) =
                                    relay::subscribe_and_replay(&state, &session_id, last_seq);
                                let seeded_seq = if log_disabled(&window) {
                                    last_seq.min(window.latest_seq)
                                } else if window.needs_reseed.is_some() {
                                    window
                                        .events
                                        .last()
                                        .map(|e| e.seq)
                                        .unwrap_or(window.latest_seq)
                                } else {
                                    window
                                        .events
                                        .last()
                                        .map(|e| e.seq)
                                        .unwrap_or_else(|| last_seq.min(window.latest_seq))
                                };
                                let seed_frame = match window.needs_reseed {
                                    Some(reason) => SessionSocketFrame::Reseed {
                                        session_id: session_id.clone(),
                                        reason: reason.into(),
                                        earliest_seq: window.earliest_seq,
                                        latest_seq: if log_disabled(&window) { seeded_seq } else { window.latest_seq },
                                        events: window.events,
                                    },
                                    None => SessionSocketFrame::Seed {
                                        session_id: session_id.clone(),
                                        earliest_seq: window.earliest_seq,
                                        latest_seq: window.latest_seq,
                                        events: window.events,
                                    },
                                };
                                if write_frame(&mut write_half, &seed_frame).await.is_err() {
                                    break;
                                }
                                if write_frame(
                                    &mut write_half,
                                    &SessionSocketFrame::Live {
                                        session_id: session_id.clone(),
                                        seq: seeded_seq,
                                    },
                                ).await.is_err() {
                                    break;
                                }
                                subscribed_session = Some(session_id);
                                rx = Some(new_rx);
                                last_sent_seq = seeded_seq;
                            }
                            other => {
                                let reply = dispatch_command(&state, peer.pid, other).await;
                                if write_frame(&mut write_half, &reply).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            ev_res = async {
                match rx.as_mut() {
                    Some(receiver) => receiver.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(sid) = subscribed_session.as_deref() else {
                    continue;
                };
                match ev_res {
                    Ok(ev) => {
                        if ev.session_id == sid && ev.seq > last_sent_seq {
                            last_sent_seq = ev.seq;
                            if write_frame(
                                &mut write_half,
                                &SessionSocketFrame::Event {
                                    event: (*ev).clone(),
                                },
                            ).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        crate::relay_log!(
                            "[astrolabe-relay] session.sock subscriber lagged by {skipped} events; catching up. SessionId: {sid}, LastSeq: {last_sent_seq}"
                        );
                        let window = relay::replay_window(&state, sid, last_sent_seq);
                        if !deliver_catchup(&mut write_half, sid, window, &mut last_sent_seq).await {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
    Ok(())
}

/// The event log is off: a reseed carries no events and only marks a possible gap.
fn log_disabled(window: &ReplayWindow) -> bool {
    window.needs_reseed == Some("event_log_disabled")
}

async fn deliver_catchup<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    session_id: &str,
    window: ReplayWindow,
    last_sent_seq: &mut u64,
) -> bool {
    let disabled = log_disabled(&window);
    if let Some(reason) = window.needs_reseed {
        // With no log there is nothing to replay. Keep the seq where it was, so the events
        // still in the broadcast channel after a lag are delivered, not filtered as sent.
        let seeded_seq = if disabled {
            *last_sent_seq
        } else {
            window.events.last().map(|e| e.seq).unwrap_or(window.latest_seq)
        };
        let reseed = SessionSocketFrame::Reseed {
            session_id: session_id.to_string(),
            reason: reason.into(),
            earliest_seq: window.earliest_seq,
            latest_seq: if disabled { seeded_seq } else { window.latest_seq },
            events: window.events,
        };
        if write_frame(writer, &reseed).await.is_err() {
            return false;
        }
        let live = SessionSocketFrame::Live {
            session_id: session_id.to_string(),
            seq: seeded_seq,
        };
        if write_frame(writer, &live).await.is_err() {
            return false;
        }
        *last_sent_seq = seeded_seq;
        return true;
    }
    for ev in window.events {
        if ev.seq > *last_sent_seq {
            *last_sent_seq = ev.seq;
            if write_frame(writer, &SessionSocketFrame::Event { event: ev })
                .await
                .is_err()
            {
                return false;
            }
        }
    }
    true
}

async fn dispatch_command(
    state: &SharedRelay,
    peer_pid: u32,
    req: SessionSocketRequest,
) -> SessionSocketFrame {
    match req {
        SessionSocketRequest::Subscribe { .. } => SessionSocketFrame::error("subscribe", ErrorCode::Internal, "internal: subscribe handled directly"),
        SessionSocketRequest::Hello { .. } => SessionSocketFrame::error("hello", ErrorCode::Internal, "internal: hello handled directly"),
        SessionSocketRequest::Send {
            session_id,
            text,
            behavior,
            client_id,
        } => match relay::handle_session_send(state, &session_id, text, behavior, client_id).await {
            Ok(data) => SessionSocketFrame::Ack {
                op: "send".into(),
                data: Some(data),
            },
            Err(error) => SessionSocketFrame::error("send", error.code, error.message),
        },
        SessionSocketRequest::Interrupt {
            session_id,
            cancel_queued,
        } => {
            if !is_valid_session_id(&session_id) {
                return SessionSocketFrame::error("interrupt", ErrorCode::NoSession, format!("invalid session_id: {}", log_text(&session_id)));
            }
            relay::handle_client_command(
                state,
                ClientCommand::TurnAbort {
                    session_id,
                    cancel_queued,
                },
            )
            .await;
            SessionSocketFrame::Ack {
                op: "interrupt".into(),
                data: None,
            }
        }
        SessionSocketRequest::Stop { session_id } => {
            if !is_valid_session_id(&session_id) {
                return SessionSocketFrame::error("stop", ErrorCode::NoSession, format!("invalid session_id: {}", log_text(&session_id)));
            }
            let killed = relay::stop_session(state, &session_id, Some(peer_pid)).await;
            SessionSocketFrame::Ack {
                op: "stop".into(),
                data: Some(serde_json::json!({ "sessionId": session_id, "killed": killed })),
            }
        }
        SessionSocketRequest::SetModel {
            session_id,
            provider,
            model,
        } => {
            if !is_valid_session_id(&session_id) {
                return SessionSocketFrame::error("set_model", ErrorCode::NoSession, format!("invalid session_id: {}", log_text(&session_id)));
            }
            if let Err(error) = crate::start_policy::check_model(Some(&model)) {
                return SessionSocketFrame::error("set_model", ErrorCode::StartRefused, error);
            }
            relay::handle_client_command(
                state,
                ClientCommand::SetModel {
                    session_id,
                    provider,
                    model,
                },
            )
            .await;
            SessionSocketFrame::Ack {
                op: "set_model".into(),
                data: None,
            }
        }
        SessionSocketRequest::SetThinking { session_id, level } => {
            if !is_valid_session_id(&session_id) {
                return SessionSocketFrame::error("set_thinking", ErrorCode::NoSession, format!("invalid session_id: {}", log_text(&session_id)));
            }
            relay::handle_client_command(state, ClientCommand::SetThinking { session_id, level })
                .await;
            SessionSocketFrame::Ack {
                op: "set_thinking".into(),
                data: None,
            }
        }
        SessionSocketRequest::SetEffort { session_id, effort } => {
            if !is_valid_session_id(&session_id) {
                return SessionSocketFrame::error("set_effort", ErrorCode::NoSession, format!("invalid session_id: {}", log_text(&session_id)));
            }
            relay::handle_client_command(state, ClientCommand::SetEffort { session_id, effort })
                .await;
            SessionSocketFrame::Ack {
                op: "set_effort".into(),
                data: None,
            }
        }
        SessionSocketRequest::SetPermissionMode { session_id, mode } => {
            if !is_valid_session_id(&session_id) {
                return SessionSocketFrame::error("set_permission_mode", ErrorCode::NoSession, format!("invalid session_id: {}", log_text(&session_id)));
            }
            let harness = crate::runtime::SessionRuntime::infer_harness(&session_id);
            if let Err(error) = crate::start_policy::check_permission_mode(harness, Some(&mode)) {
                return SessionSocketFrame::error("set_permission_mode", ErrorCode::StartRefused, error);
            }
            relay::handle_client_command(
                state,
                ClientCommand::SetPermissionMode { session_id, mode },
            )
            .await;
            SessionSocketFrame::Ack {
                op: "set_permission_mode".into(),
                data: None,
            }
        }
        SessionSocketRequest::Handoff { session_id, target } => {
            if !is_valid_session_id(&session_id) {
                return SessionSocketFrame::error("handoff", ErrorCode::NoSession, format!("invalid session_id: {}", log_text(&session_id)));
            }
            match target.as_str() {
                "terminal" => match relay::handoff_to_terminal(state, &session_id, Some(peer_pid)).await {
                    Ok(spec) => SessionSocketFrame::Ack {
                        op: "handoff".into(),
                        data: Some(serde_json::json!({ "argv": spec.argv, "cwd": spec.cwd })),
                    },
                    Err(error) => SessionSocketFrame::error("handoff", error.code, error.message),
                },
                "ui" => match relay::handoff_to_ui(state, &session_id, true).await {
                    Ok(sess) => SessionSocketFrame::Ack {
                        op: "handoff".into(),
                        data: Some(serde_json::json!({
                            "sessionId": sess.session_id,
                            "mode": sess.mode,
                        })),
                    },
                    Err(error) => SessionSocketFrame::error("handoff", error.code, error.message),
                },
                _ => SessionSocketFrame::error("handoff", ErrorCode::VersionMismatch, format!("invalid handoff target: {} (expected terminal|ui)", log_text(&target))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peer_auth::ApproverPolicy;
    use crate::relay::{RelayConfig, start};
    use crate::runtime::HarnessBins;

    /// CAM-2594: every `session.sock` op that names a session answers an id no client may
    /// name with an `error` frame (`no_session`) instead of dropping it with a log line. The
    /// relay is never reached, so the missing harness binaries are never run.
    #[tokio::test]
    async fn an_invalid_session_id_is_answered_with_a_no_session_error() {
        let dir = std::env::temp_dir().join(format!("astro-sock-badid-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let handles = start(RelayConfig {
            state_dir: dir.clone(),
            port: 0,
            approver_policy: ApproverPolicy::exact_for_tests(Vec::new()),
            approval_ttl_override: None,
            harness_bins: HarnessBins {
                claude: PathBuf::from("/nonexistent/claude"),
                pi: PathBuf::from("/nonexistent/pi"),
                claude_config_dir: None,
            },
            default_cwd: dir.clone(),
            allowed_roots: Vec::new(),
            spawn_approval_ticker: false,
            warm_pi_pool: false,
            bind_session_sock: false,
        })
        .unwrap();
        for bad in ["", "../x", "bad id\n", "unattributed", &"a".repeat(65)] {
            let sid = || bad.to_string();
            let requests = [
                ("send", SessionSocketRequest::Send { session_id: sid(), text: "hi".into(), behavior: None, client_id: None }),
                ("interrupt", SessionSocketRequest::Interrupt { session_id: sid(), cancel_queued: false }),
                ("stop", SessionSocketRequest::Stop { session_id: sid() }),
                ("set_model", SessionSocketRequest::SetModel { session_id: sid(), provider: None, model: "m".into() }),
                ("set_thinking", SessionSocketRequest::SetThinking { session_id: sid(), level: "low".into() }),
                ("set_effort", SessionSocketRequest::SetEffort { session_id: sid(), effort: "low".into() }),
                ("set_permission_mode", SessionSocketRequest::SetPermissionMode { session_id: sid(), mode: "default".into() }),
                ("handoff", SessionSocketRequest::Handoff { session_id: sid(), target: "terminal".into() }),
            ];
            for (op, req) in requests {
                match dispatch_command(&handles.state, 1, req).await {
                    SessionSocketFrame::Error { op: got, code, error, .. } => {
                        assert_eq!(got, op);
                        assert_eq!(code.as_deref(), Some("no_session"), "{op} {bad:?}");
                        assert!(!error.contains('\n'), "requester text is escaped: {error:?}");
                    }
                    other => panic!("{op} {bad:?}: {other:?}"),
                }
            }
        }
        assert!(
            lock_sessions_empty(&handles.state),
            "no refused id reached the registry"
        );
        relay::shutdown(&handles.state).await;
        for t in handles.tasks {
            t.abort();
        }
        let _ = fs::remove_dir_all(&dir);
    }

    fn lock_sessions_empty(state: &SharedRelay) -> bool {
        state.lock().unwrap().sessions.list().is_empty()
    }
}
