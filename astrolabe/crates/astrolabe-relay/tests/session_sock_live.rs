//! Live end-to-end tests for `<state_dir>/session.sock`: peer authentication, op allowlist,
//! subscribe seed/live/reseed, live send/interrupt/permission-mode enforcement, and Claude
//! `--resume` handoff to terminal and back to UI.
#![cfg(target_os = "macos")]

use astrolabe_protocol::{
    RelayEvent, SessionMode, SessionSocketFrame, SessionSocketRequest,
};
use astrolabe_relay::peer_auth::ApproverPolicy;
use astrolabe_relay::relay::{self, RelayConfig};
use astrolabe_relay::runtime::HarnessBins;
use serde_json::json;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn case_dir(tag: &str) -> PathBuf {
    let n = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = PathBuf::from(format!("/tmp/astro-ss-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

fn self_policy() -> ApproverPolicy {
    let me = std::env::current_exe().unwrap().canonicalize().unwrap();
    ApproverPolicy::exact_for_tests(vec![me])
}

fn fake_harness_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fake-harness.sh")
}

/// Writes a thin wrapper executable around `fake-harness.sh` that logs `$@` to `argv_log`
/// before execing `fake-harness.sh` with the test's `frames` and `stdin_log`.
fn write_fake_wrapper(dir: &Path, frames: &[serde_json::Value]) -> (PathBuf, PathBuf, PathBuf) {
    let frames_file = dir.join("frames.jsonl");
    let raw: String = frames
        .iter()
        .map(|v| format!("{}\n", serde_json::to_string(v).unwrap()))
        .collect();
    fs::write(&frames_file, raw).unwrap();

    let stdin_log = dir.join("stdin.log");
    let argv_log = dir.join("argv.log");
    let wrapper = dir.join("fake-claude.sh");
    let script = format!(
        "#!/usr/bin/env bash\nprintf '%s\\n' \"$*\" >> {:?}\nexport FAKE_FRAMES={:?}\nexport FAKE_STDIN_LOG={:?}\nexport FAKE_MODE=serve\nexec {:?} \"$@\"\n",
        argv_log,
        frames_file,
        stdin_log,
        fake_harness_path()
    );
    fs::write(&wrapper, script).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    (wrapper, stdin_log, argv_log)
}

/// Polls `path` until `ready` accepts its contents, for up to 10 s, and returns what it last
/// read. The fake harness writes its logs whenever the machine gets round to running it, so a
/// fixed sleep fails on a loaded runner.
async fn read_log_when(path: &Path, ready: impl Fn(&str) -> bool) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let contents = fs::read_to_string(path).unwrap_or_default();
        if ready(&contents) || tokio::time::Instant::now() >= deadline {
            return contents;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn send_line<W: AsyncWriteExt + Unpin>(writer: &mut W, line: &str) {
    writer
        .write_all(format!("{line}\n").as_bytes())
        .await
        .expect("write line");
    writer.flush().await.expect("flush");
}

async fn send_req<W: AsyncWriteExt + Unpin>(writer: &mut W, req: &SessionSocketRequest) {
    let line = serde_json::to_string(req).unwrap();
    send_line(writer, &line).await;
}

async fn read_frame<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R) -> SessionSocketFrame {
    let mut line = String::new();
    let n = tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line))
        .await
        .expect("timed out waiting for session.sock frame")
        .expect("read error");
    assert!(n > 0, "unexpected EOF on session.sock");
    serde_json::from_str(line.trim()).unwrap_or_else(|e| panic!("bad frame {line:?}: {e}"))
}

#[tokio::test]
async fn peer_auth_refuses_non_gui_client_before_reading_bytes() {
    let dir = case_dir("auth");
    let handles = relay::start(RelayConfig {
        state_dir: dir.clone(),
        port: 0,
        approver_policy: ApproverPolicy::herdr_gui(),
        approval_ttl_override: None,
        harness_bins: HarnessBins::default(),
        default_cwd: dir.clone(),
        allowed_roots: vec![dir.clone()],
        spawn_approval_ticker: false,
        warm_pi_pool: false,
        bind_session_sock: true,
    })
    .unwrap();

    let sock = dir.join("session.sock");
    let stream = UnixStream::connect(&sock).await.expect("connect");
    let mut reader = BufReader::new(stream);
    let frame = read_frame(&mut reader).await;
    match frame {
        SessionSocketFrame::Error {
            op,
            error,
            code,
            hint,
        } => {
            assert_eq!(op, "auth");
            assert!(error.contains("herdr-app GUI"), "{error}");
            assert_eq!(code.as_deref(), Some("not_allowed"));
            assert_eq!(hint.as_deref(), Some("Use the button in the Herdr app."));
        }
        other => panic!("expected auth Error frame, got {other:?}"),
    }

    // Relay closes the connection right after the refusal frame.
    let mut extra = String::new();
    let n = tokio::time::timeout(Duration::from_secs(2), reader.read_line(&mut extra))
        .await
        .expect("eof timeout")
        .expect("read eof");
    assert_eq!(n, 0, "connection must close after auth refusal");

    relay::shutdown(&handles.state).await;
    for t in handles.tasks {
        t.abort();
    }
    let _ = fs::remove_dir_all(&dir);
}

/// CAM-2821: `session.sock` answers a hello with what the relay speaks, and `operator.sock`
/// puts its protocol on every answer.
#[tokio::test]
async fn both_sockets_say_which_protocol_the_relay_speaks() {
    let dir = case_dir("hello");
    let handles = relay::start(RelayConfig {
        state_dir: dir.clone(),
        port: 0,
        approver_policy: self_policy(),
        approval_ttl_override: None,
        harness_bins: HarnessBins::default(),
        default_cwd: dir.clone(),
        allowed_roots: vec![dir.clone()],
        spawn_approval_ticker: false,
        warm_pi_pool: false,
        bind_session_sock: true,
    })
    .unwrap();

    let stream = UnixStream::connect(dir.join("session.sock")).await.expect("connect");
    let (r, mut w) = stream.into_split();
    let mut reader = BufReader::new(r);
    send_line(&mut w, r#"{"op":"hello","protocol":1}"#).await;
    match read_frame(&mut reader).await {
        SessionSocketFrame::Hello { protocol, min_client, features, .. } => {
            assert_eq!(protocol, astrolabe_protocol::PROTOCOL_VERSION);
            assert_eq!(min_client, astrolabe_protocol::MIN_CLIENT_PROTOCOL);
            assert!(features.iter().any(|f| f == "error_hints"), "{features:?}");
        }
        other => panic!("expected hello, got {other:?}"),
    }

    let op_sock = dir.join("op.sock");
    let op = tokio::net::UnixListener::bind(&op_sock).unwrap();
    let st = std::sync::Arc::clone(&handles.state);
    tokio::spawn(async move {
        while let Ok((stream, _)) = op.accept().await {
            let st = std::sync::Arc::clone(&st);
            tokio::spawn(async move {
                let _ = relay::handle_operator_conn(stream, st).await;
            });
        }
    });
    for line in [r#"{"op":"status","protocol":1}"#, r#"{"op":"status"}"#, r#"{"op":"nope"}"#] {
        let mut s = UnixStream::connect(&op_sock).await.unwrap();
        s.write_all(format!("{line}\n").as_bytes()).await.unwrap();
        let mut out = String::new();
        BufReader::new(s).read_line(&mut out).await.unwrap();
        let answer: astrolabe_protocol::OperatorResponse = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(answer.protocol, Some(astrolabe_protocol::PROTOCOL_VERSION), "{line}: {out}");
    }

    relay::shutdown(&handles.state).await;
    for t in handles.tasks {
        t.abort();
    }
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn rejects_approval_and_session_new_ops_over_session_sock() {
    let dir = case_dir("forbid");
    let handles = relay::start(RelayConfig {
        state_dir: dir.clone(),
        port: 0,
        approver_policy: self_policy(),
        approval_ttl_override: None,
        harness_bins: HarnessBins::default(),
        default_cwd: dir.clone(),
        allowed_roots: vec![dir.clone()],
        spawn_approval_ticker: false,
        warm_pi_pool: false,
        bind_session_sock: true,
    })
    .unwrap();

    let stream = UnixStream::connect(dir.join("session.sock"))
        .await
        .expect("connect");
    let (r, mut w) = stream.into_split();
    let mut reader = BufReader::new(r);

    for forbidden in [
        r#"{"op":"approve","id":"apr_1","option_id":"allow"}"#,
        r#"{"op":"deny","id":"apr_1"}"#,
        r#"{"op":"answer_form","id":"f_1","value":"ok"}"#,
        r#"{"op":"session_new","harness":"claude"}"#,
    ] {
        send_line(&mut w, forbidden).await;
        let frame = read_frame(&mut reader).await;
        assert!(
            matches!(frame, SessionSocketFrame::Error { ref op, .. } if op == "parse"),
            "expected parse Error for {forbidden}, got {frame:?}"
        );
    }

    relay::shutdown(&handles.state).await;
    for t in handles.tasks {
        t.abort();
    }
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn subscribe_seed_live_and_reseed_round_trip() {
    let dir = case_dir("replay");
    let handles = relay::start(RelayConfig {
        state_dir: dir.clone(),
        port: 0,
        approver_policy: self_policy(),
        approval_ttl_override: None,
        harness_bins: HarnessBins::default(),
        default_cwd: dir.clone(),
        allowed_roots: vec![dir.clone()],
        spawn_approval_ticker: false,
        warm_pi_pool: false,
        bind_session_sock: true,
    })
    .unwrap();

    let delta = |sid: &str, text: &str| RelayEvent::TurnDelta {
        session_id: sid.into(),
        message_id: "m1".into(),
        kind: "text".into(),
        delta: text.into(),
        block_index: Some(0),
        parent_tool_use_id: None,
    };

    relay::emit_event(&handles.state, "cc-1", delta("cc-1", "a"));
    relay::emit_event(&handles.state, "cc-2", delta("cc-2", "other"));
    relay::emit_event(&handles.state, "cc-1", delta("cc-1", "b"));
    relay::emit_event(&handles.state, "cc-1", delta("cc-1", "c"));

    let stream = UnixStream::connect(dir.join("session.sock"))
        .await
        .expect("connect");
    let (r, mut w) = stream.into_split();
    let mut reader = BufReader::new(r);

    send_req(
        &mut w,
        &SessionSocketRequest::Subscribe {
            session_id: "cc-1".into(),
            last_seq: 0,
        },
    )
    .await;

    let seed = read_frame(&mut reader).await;
    match seed {
        SessionSocketFrame::Seed {
            session_id,
            earliest_seq,
            latest_seq,
            events,
        } => {
            assert_eq!(session_id, "cc-1");
            assert_eq!(earliest_seq, 1);
            assert_eq!(latest_seq, 4);
            assert_eq!(events.len(), 3);
            assert_eq!(events.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![1, 3, 4]);
        }
        other => panic!("expected Seed, got {other:?}"),
    }

    let live = read_frame(&mut reader).await;
    assert_eq!(
        live,
        SessionSocketFrame::Live {
            session_id: "cc-1".into(),
            seq: 4,
        }
    );

    // Live event emitted after subscribe arrives with seq 5.
    relay::emit_event(&handles.state, "cc-1", delta("cc-1", "d"));
    let ev = read_frame(&mut reader).await;
    match ev {
        SessionSocketFrame::Event { event } => {
            assert_eq!(event.seq, 5);
            assert_eq!(event.session_id, "cc-1");
        }
        other => panic!("expected Event, got {other:?}"),
    }

    // Reconnect with last_seq ahead of head -> Reseed.
    let stream2 = UnixStream::connect(dir.join("session.sock"))
        .await
        .expect("connect 2");
    let (r2, mut w2) = stream2.into_split();
    let mut reader2 = BufReader::new(r2);
    send_req(
        &mut w2,
        &SessionSocketRequest::Subscribe {
            session_id: "cc-1".into(),
            last_seq: 999,
        },
    )
    .await;
    let reseed = read_frame(&mut reader2).await;
    match reseed {
        SessionSocketFrame::Reseed {
            session_id,
            reason,
            events,
            ..
        } => {
            assert_eq!(session_id, "cc-1");
            assert_eq!(reason, "seq_ahead_of_head");
            assert_eq!(events.len(), 4);
        }
        other => panic!("expected Reseed, got {other:?}"),
    }
    let live2 = read_frame(&mut reader2).await;
    assert_eq!(
        live2,
        SessionSocketFrame::Live {
            session_id: "cc-1".into(),
            seq: 5,
        }
    );

    relay::shutdown(&handles.state).await;
    for t in handles.tasks {
        t.abort();
    }
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn send_interrupt_permission_mode_and_claude_resume_handoff_work_end_to_end() {
    let dir = case_dir("handoff");
    let uuid = "11111111-2222-3333-4444-555555555555";
    let frames = vec![
        json!({
            "type": "system",
            "subtype": "init",
            "session_id": uuid,
            "model": "claude-opus-4-6"
        }),
        json!({
            "type": "stream_event",
            "uuid": "msg-1",
            "event": {
                "type": "content_block_delta",
                "index": 0,
                "delta": { "type": "text_delta", "text": "Hello from fake Claude" }
            }
        }),
        json!({
            "type": "result",
            "is_error": false,
            "duration_ms": 42,
            "total_cost_usd": 0.002,
            "usage": { "input_tokens": 10, "output_tokens": 5 }
        }),
    ];
    let (wrapper, stdin_log, argv_log) = write_fake_wrapper(&dir, &frames);

    let cwd_dir = {
        // SAFETY: geteuid has no preconditions and cannot fail.
        let euid = unsafe { libc::geteuid() };
        let base = if astrolabe_relay::start_policy::check_private_dir(
            &std::env::temp_dir(),
            euid,
        )
        .is_ok()
        {
            std::env::temp_dir()
        } else {
            let b = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
            fs::set_permissions(&b, fs::Permissions::from_mode(0o700)).unwrap();
            b
        };
        let p = base.join(format!("astro-ss-cwd-live-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p.canonicalize().unwrap()
    };
    let handles = relay::start(RelayConfig {
        state_dir: dir.clone(),
        port: 0,
        approver_policy: self_policy(),
        approval_ttl_override: None,
        harness_bins: HarnessBins {
            claude: wrapper,
            ..HarnessBins::default()
        },
        default_cwd: cwd_dir.clone(),
        allowed_roots: vec![cwd_dir],
        spawn_approval_ticker: false,
        warm_pi_pool: false,
        bind_session_sock: true,
    })
    .unwrap();

    let stream = UnixStream::connect(dir.join("session.sock"))
        .await
        .expect("connect");
    let (r, mut w) = stream.into_split();
    let mut reader = BufReader::new(r);

    send_req(
        &mut w,
        &SessionSocketRequest::Subscribe {
            session_id: "cc-live".into(),
            last_seq: 0,
        },
    )
    .await;
    assert!(matches!(read_frame(&mut reader).await, SessionSocketFrame::Seed { .. }));
    assert!(matches!(read_frame(&mut reader).await, SessionSocketFrame::Live { .. }));

    // Send a prompt with client_id.
    send_req(
        &mut w,
        &SessionSocketRequest::Send {
            session_id: "cc-live".into(),
            text: "say hi".into(),
            behavior: None,
            client_id: Some("cid-1".into()),
        },
    )
    .await;

    let mut saw_ack = false;
    let mut user_seq: Option<u64> = None;
    let mut delta_seq: Option<u64> = None;
    let mut saw_turn_end = false;
    for _ in 0..20 {
        if saw_ack && user_seq.is_some() && delta_seq.is_some() && saw_turn_end {
            break;
        }
        match read_frame(&mut reader).await {
            SessionSocketFrame::Ack { op, .. } if op == "send" => saw_ack = true,
            SessionSocketFrame::Event { event } => match event.event {
                RelayEvent::UserMessage { client_id, .. } if client_id.as_deref() == Some("cid-1") => {
                    user_seq = Some(event.seq);
                }
                RelayEvent::TurnDelta { delta, .. } if delta == "Hello from fake Claude" => {
                    delta_seq = Some(event.seq);
                }
                RelayEvent::TurnEnd { is_error: false, .. } => saw_turn_end = true,
                _ => {}
            },
            _ => {}
        }
    }
    assert!(saw_ack && user_seq.is_some() && delta_seq.is_some() && saw_turn_end);
    assert!(
        user_seq.unwrap() < delta_seq.unwrap(),
        "UserMessage seq ({user_seq:?}) must precede child TurnDelta seq ({delta_seq:?})"
    );

    // Unsafe permission mode is refused.
    send_req(
        &mut w,
        &SessionSocketRequest::SetPermissionMode {
            session_id: "cc-live".into(),
            mode: "bypassPermissions".into(),
        },
    )
    .await;
    let mut saw_perm_err = false;
    for _ in 0..10 {
        match read_frame(&mut reader).await {
            SessionSocketFrame::Error { op, .. } if op == "set_permission_mode" => {
                saw_perm_err = true;
                break;
            }
            SessionSocketFrame::Event { .. } => continue,
            other => panic!("unexpected frame: {other:?}"),
        }
    }
    assert!(saw_perm_err);

    // Interrupt is acked and reaches child stdin.
    send_req(
        &mut w,
        &SessionSocketRequest::Interrupt {
            session_id: "cc-live".into(),
            cancel_queued: false,
        },
    )
    .await;
    loop {
        match read_frame(&mut reader).await {
            SessionSocketFrame::Ack { op, .. } if op == "interrupt" => break,
            SessionSocketFrame::Event { .. } => continue,
            other => panic!("unexpected frame: {other:?}"),
        }
    }

    // Wait briefly for system/init identity notice to record UUID.
    tokio::time::sleep(Duration::from_millis(150)).await;
    let stdin_contents =
        read_log_when(&stdin_log, |s| s.contains(r#""subtype":"interrupt""#)).await;
    assert!(
        stdin_contents.contains(r#""subtype":"interrupt""#),
        "expected interrupt in stdin log: {stdin_contents}"
    );

    // Handoff to terminal returns --resume <uuid> and emits HandoffState + SessionState.
    send_req(
        &mut w,
        &SessionSocketRequest::Handoff {
            session_id: "cc-live".into(),
            target: "terminal".into(),
        },
    )
    .await;
    let mut saw_term_ack = false;
    let mut saw_term_state = false;
    for _ in 0..10 {
        if saw_term_ack && saw_term_state {
            break;
        }
        match read_frame(&mut reader).await {
            SessionSocketFrame::Ack { op, data } if op == "handoff" => {
                let argv = data.unwrap()["argv"].clone();
                assert_eq!(argv, json!(["claude", "--resume", uuid]));
                saw_term_ack = true;
            }
            SessionSocketFrame::Event { event } => {
                if matches!(
                    event.event,
                    RelayEvent::SessionState {
                        mode: SessionMode::Terminal,
                        ..
                    }
                ) {
                    saw_term_state = true;
                }
            }
            _ => {}
        }
    }
    assert!(saw_term_ack && saw_term_state);

    // Handoff back to UI eagerly resumes Claude WITH `--resume <uuid>`!
    send_req(
        &mut w,
        &SessionSocketRequest::Handoff {
            session_id: "cc-live".into(),
            target: "ui".into(),
        },
    )
    .await;
    let mut saw_ui_ack = false;
    for _ in 0..15 {
        match read_frame(&mut reader).await {
            SessionSocketFrame::Ack { op, .. } if op == "handoff" => {
                saw_ui_ack = true;
                break;
            }
            SessionSocketFrame::Event { .. } => continue,
            other => panic!("unexpected frame: {other:?}"),
        }
    }
    assert!(saw_ui_ack);

    let argvs = read_log_when(&argv_log, |s| s.lines().count() >= 2).await;
    let lines: Vec<&str> = argvs.lines().collect();
    assert!(lines.len() >= 2, "expected 2 spawns (initial + eager resume), got {lines:?}");
    assert!(
        !lines[0].contains("--resume"),
        "initial spawn should not have --resume: {}",
        lines[0]
    );
    assert!(
        lines[1].contains(&format!("--resume {uuid}")),
        "eager resume spawn MUST pass --resume {uuid}: {}",
        lines[1]
    );

    relay::shutdown(&handles.state).await;
    for t in handles.tasks {
        t.abort();
    }
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn pi_terminal_to_ui_handoff_backfills_new_jsonl_turns_over_session_sock() {
    use astrolabe_protocol::HarnessKind;
    use astrolabe_relay::sessions::TrackedSession;
    use std::io::Write;

    let dir = case_dir("pi-backfill");
    let session_file = dir.join("pi-session.jsonl");
    // Initial Pi session JSONL with header + an earlier turn (before terminal handoff).
    {
        let mut f = fs::File::create(&session_file).unwrap();
        writeln!(
            f,
            "{}",
            json!({ "type": "session", "version": 3, "id": "pi-s1", "cwd": dir })
        )
        .unwrap();
        writeln!(
            f,
            "{}",
            json!({
                "type": "message",
                "id": "m-before",
                "message": { "role": "user", "content": [{ "type": "text", "text": "before terminal" }] }
            })
        )
        .unwrap();
    }
    let initial_len = fs::metadata(&session_file).unwrap().len();

    let cwd_dir = {
        // SAFETY: geteuid has no preconditions and cannot fail.
        let euid = unsafe { libc::geteuid() };
        let base = if astrolabe_relay::start_policy::check_private_dir(
            &std::env::temp_dir(),
            euid,
        )
        .is_ok()
        {
            std::env::temp_dir()
        } else {
            let b = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
            fs::set_permissions(&b, fs::Permissions::from_mode(0o700)).unwrap();
            b
        };
        let p = base.join(format!("astro-ss-cwd-bf-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p.canonicalize().unwrap()
    };
    let (wrapper, _stdin_log, _argv_log) = write_fake_wrapper(&dir, &[]);
    let handles = relay::start(RelayConfig {
        state_dir: dir.clone(),
        port: 0,
        approver_policy: self_policy(),
        approval_ttl_override: None,
        harness_bins: HarnessBins {
            pi: wrapper,
            ..HarnessBins::default()
        },
        default_cwd: cwd_dir.clone(),
        allowed_roots: vec![cwd_dir.clone()],
        spawn_approval_ticker: false,
        warm_pi_pool: false,
        bind_session_sock: true,
    })
    .unwrap();

    // Register the Pi session with its session_file.
    {
        let mut st = handles.state.lock().unwrap();
        st.sessions.register(TrackedSession {
            session_file: Some(session_file.clone()),
            ..TrackedSession::new("pi-bf", HarnessKind::Pi, cwd_dir)
        });
    }

    let stream = UnixStream::connect(dir.join("session.sock"))
        .await
        .expect("connect");
    let (r, mut w) = stream.into_split();
    let mut reader = BufReader::new(r);

    send_req(
        &mut w,
        &SessionSocketRequest::Subscribe {
            session_id: "pi-bf".into(),
            last_seq: 0,
        },
    )
    .await;
    assert!(matches!(read_frame(&mut reader).await, SessionSocketFrame::Seed { .. }));
    assert!(matches!(read_frame(&mut reader).await, SessionSocketFrame::Live { .. }));

    // 1. Hand off to terminal: snapshots terminal_handoff_offset == initial_len.
    send_req(
        &mut w,
        &SessionSocketRequest::Handoff {
            session_id: "pi-bf".into(),
            target: "terminal".into(),
        },
    )
    .await;
    let mut saw_term_ack = false;
    let mut saw_term_state = false;
    for _ in 0..10 {
        if saw_term_ack && saw_term_state {
            break;
        }
        match read_frame(&mut reader).await {
            SessionSocketFrame::Ack { op, .. } if op == "handoff" => saw_term_ack = true,
            SessionSocketFrame::Event { event } => {
                if matches!(
                    event.event,
                    RelayEvent::SessionState {
                        mode: SessionMode::Terminal,
                        ..
                    }
                ) {
                    saw_term_state = true;
                }
            }
            _ => {}
        }
    }
    assert!(saw_term_ack && saw_term_state);
    assert_eq!(
        handles
            .state
            .lock()
            .unwrap()
            .sessions
            .get("pi-bf")
            .unwrap()
            .terminal_handoff_offset,
        Some(initial_len)
    );

    // 2. Append new turns to the Pi JSONL while in terminal mode.
    {
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&session_file)
            .unwrap();
        writeln!(
            f,
            "{}",
            json!({
                "type": "message",
                "id": "m-term-u",
                "message": { "role": "user", "content": [{ "type": "text", "text": "terminal prompt" }] }
            })
        )
        .unwrap();
        writeln!(
            f,
            "{}",
            json!({
                "type": "message",
                "id": "m-term-a",
                "message": {
                    "role": "assistant",
                    "content": [
                        { "type": "text", "text": "terminal reply" },
                        { "type": "toolCall", "id": "tc-term", "name": "bash", "arguments": { "command": "ls" } }
                    ]
                }
            })
        )
        .unwrap();
        writeln!(
            f,
            "{}",
            json!({
                "type": "message",
                "id": "m-term-tr",
                "message": {
                    "role": "toolResult",
                    "toolCallId": "tc-term",
                    "isError": false,
                    "content": [{ "type": "text", "text": "Cargo.toml" }]
                }
            })
        )
        .unwrap();
    }

    // 3. Hand back to UI: backfilled turns MUST arrive BEFORE HandoffState { target: "ui", phase: "ready" }.
    send_req(
        &mut w,
        &SessionSocketRequest::Handoff {
            session_id: "pi-bf".into(),
            target: "ui".into(),
        },
    )
    .await;

    let mut received_events: Vec<RelayEvent> = Vec::new();
    let mut saw_ui_ack = false;
    let mut saw_ready = false;
    for _ in 0..25 {
        if saw_ui_ack && saw_ready {
            break;
        }
        match read_frame(&mut reader).await {
            SessionSocketFrame::Ack { op, .. } if op == "handoff" => saw_ui_ack = true,
            SessionSocketFrame::Event { event } => {
                if matches!(
                    &event.event,
                    RelayEvent::HandoffState { target, phase, .. }
                    if target == "ui" && phase == "ready"
                ) {
                    saw_ready = true;
                }
                received_events.push(event.event);
            }
            other => panic!("unexpected frame: {other:?}"),
        }
    }
    assert!(saw_ui_ack && saw_ready, "events: {received_events:#?}");

    let ready_idx = received_events
        .iter()
        .position(|e| {
            matches!(
                e,
                RelayEvent::HandoffState { target, phase, .. }
                if target == "ui" && phase == "ready"
            )
        })
        .expect("HandoffState ready");
    let before_ready = &received_events[..ready_idx];

    // Old turn before handoff must NOT be duplicated.
    assert!(
        !before_ready.iter().any(|e| matches!(
            e,
            RelayEvent::UserMessage { text, .. } if text == "before terminal"
        )),
        "pre-handoff turn must not be backfilled: {before_ready:#?}"
    );
    // New terminal turns MUST all be present before ready.
    assert!(before_ready.iter().any(|e| matches!(
        e,
        RelayEvent::UserMessage { text, .. } if text == "terminal prompt"
    )));
    assert!(before_ready.iter().any(|e| matches!(
        e,
        RelayEvent::TurnDelta { kind, delta, .. } if kind == "text" && delta == "terminal reply"
    )));
    assert!(before_ready.iter().any(|e| matches!(
        e,
        RelayEvent::ToolCall { tool_use_id, name, .. } if tool_use_id == "tc-term" && name == "bash"
    )));
    assert!(before_ready.iter().any(|e| matches!(
        e,
        RelayEvent::ToolResult { tool_use_id, output, .. } if tool_use_id == "tc-term" && output == "Cargo.toml"
    )));

    // Watermark is cleared after handoff to UI.
    assert_eq!(
        handles
            .state
            .lock()
            .unwrap()
            .sessions
            .get("pi-bf")
            .unwrap()
            .terminal_handoff_offset,
        None
    );

    // 4. Repeat idempotent handoff to UI MUST NOT replay the transcript from byte 0.
    send_req(
        &mut w,
        &SessionSocketRequest::Handoff {
            session_id: "pi-bf".into(),
            target: "ui".into(),
        },
    )
    .await;
    let mut repeat_events: Vec<RelayEvent> = Vec::new();
    let mut saw_repeat_ack = false;
    let mut saw_repeat_ready = false;
    for _ in 0..15 {
        if saw_repeat_ack && saw_repeat_ready {
            break;
        }
        match read_frame(&mut reader).await {
            SessionSocketFrame::Ack { op, .. } if op == "handoff" => saw_repeat_ack = true,
            SessionSocketFrame::Event { event } => {
                if matches!(
                    &event.event,
                    RelayEvent::HandoffState { target, phase, .. }
                    if target == "ui" && phase == "ready"
                ) {
                    saw_repeat_ready = true;
                }
                repeat_events.push(event.event);
            }
            other => panic!("unexpected frame: {other:?}"),
        }
    }
    assert!(saw_repeat_ack && saw_repeat_ready);
    assert!(
        !repeat_events
            .iter()
            .any(|e| matches!(e, RelayEvent::UserMessage { .. })),
        "repeat handoff to UI must not duplicate transcript: {repeat_events:#?}"
    );

    relay::shutdown(&handles.state).await;
    for t in handles.tasks {
        t.abort();
    }
    let _ = fs::remove_dir_all(&dir);
}
