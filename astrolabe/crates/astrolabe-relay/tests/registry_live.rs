//! The session registry, end to end in-process: the relay spawns a fake harness child for
//! a prompt, records it under the relay's id, picks up what the child says about itself, and
//! keeps the record across a relay restart. Runs on every platform.

use astrolabe_protocol::{ClientCommand, HarnessKind, RelayEvent, SessionMode, SessionStatus};
use astrolabe_relay::peer_auth::ApproverPolicy;
use astrolabe_relay::error::ErrorCode;
use astrolabe_relay::relay::{self, PreSpawnBarrier, RelayConfig, SharedRelay};
use astrolabe_relay::runtime::{HarnessBins, RuntimeNotice};
use astrolabe_relay::sessions::{HarnessIdentity, SessionState};
use astrolabe_relay::start_policy::check_private_dir;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

/// A base whose every component is private to this uid, so folder and config-dir checks
/// can pass: the temp dir when it is (macOS `$TMPDIR`), else cargo's per-target temp dir
/// (a shared `/tmp`, mode 1777, fails the ancestor check).
fn private_base() -> PathBuf {
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    if let Ok(tmp) = check_private_dir(&std::env::temp_dir(), euid) {
        return tmp;
    }
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    base.canonicalize().unwrap()
}

fn scratch(tag: &str) -> PathBuf {
    let dir = private_base().join(format!("astrolabe-registry-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A harness wrapper around `fake-harness.sh` that prints `frames` and then serves stdin.
fn fake_harness(dir: &Path, frames: &[&str]) -> PathBuf {
    let frames_path = dir.join("frames.jsonl");
    fs::write(
        &frames_path,
        frames.iter().map(|f| format!("{f}\n")).collect::<String>(),
    )
    .unwrap();
    let log = dir.join("stdin.log");
    fs::write(&log, "").unwrap();
    let wrapper = dir.join("harness.sh");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/bash\nexport FAKE_FRAMES='{}' FAKE_STDIN_LOG='{}' FAKE_MODE=serve\nexec '{}' \"$@\"\n",
            frames_path.display(),
            log.display(),
            fixtures().join("fake-harness.sh").canonicalize().unwrap().display()
        ),
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    wrapper
}

fn start(dir: &Path, harness: &Path) -> SharedRelay {
    start_with(dir, harness, None, false)
}

fn start_with(
    dir: &Path,
    harness: &Path,
    claude_config_dir: Option<PathBuf>,
    warm_pi_pool: bool,
) -> SharedRelay {
    relay::start(RelayConfig {
        state_dir: dir.to_path_buf(),
        port: 0,
        approver_policy: ApproverPolicy::herdr_gui(),
        approval_ttl_override: None,
        harness_bins: HarnessBins {
            pi: harness.to_path_buf(),
            claude: harness.to_path_buf(),
            claude_config_dir,
        },
        default_cwd: dir.to_path_buf(),
        allowed_roots: vec![dir.to_path_buf()],
        spawn_approval_ticker: false,
        warm_pi_pool,
        bind_session_sock: false,
    })
    .unwrap()
    .state
}

async fn wait_until(mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(Instant::now() < deadline, "condition not met within 5 s");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn prompt(session_id: &str) -> ClientCommand {
    ClientCommand::PromptSend {
        session_id: session_id.into(),
        text: "hello".into(),
        behavior: None,
    }
}

#[tokio::test]
async fn claude_session_is_registered_identified_and_survives_restart() {
    let dir = scratch("claude");
    let harness = fake_harness(
        &dir,
        &[
            r#"{"type":"system","subtype":"init","session_id":"1c2d3e4f-5a6b-4c7d-8e9f-0a1b2c3d4e5f","model":"claude-opus-x"}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"hi"}"#,
        ],
    );
    let state = start(&dir, &harness);
    relay::handle_client_command(&state, prompt("cc-1")).await;

    let st = state.clone();
    wait_until(move || {
        st.lock().unwrap().sessions.get("cc-1").is_some_and(|s| {
            s.harness_session_id.as_deref() == Some("1c2d3e4f-5a6b-4c7d-8e9f-0a1b2c3d4e5f")
                && s.state == SessionState::Idle
        })
    })
    .await;
    {
        let st = state.lock().unwrap();
        let s = st.sessions.get("cc-1").unwrap();
        assert_eq!(s.model.as_deref(), Some("claude-opus-x"));
        assert_eq!(s.cwd, dir);
    }

    // `ps` builds its reply here. (On macOS the operator socket refuses this test process:
    // it is the relay's own pid, which the agent-ancestry check blocks.)
    let data = relay::ps_data(&state.lock().unwrap());
    assert_eq!(data["registry"], "ok");
    let row = &data["sessions"][0];
    assert_eq!(data["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(row["sessionId"], "cc-1");
    assert_eq!(row["harness"], "claude-code");
    assert_eq!(
        row["harnessSessionId"],
        "1c2d3e4f-5a6b-4c7d-8e9f-0a1b2c3d4e5f"
    );
    assert_eq!(row["model"], "claude-opus-x");
    assert_eq!(row["state"], "idle");
    assert_eq!(row["live"], true);
    assert!(row["pid"].is_u64(), "a live row carries its pid: {row}");
    assert!(row.get("name").is_none(), "ps rows carry no name: {row}");

    relay::shutdown(&state).await;

    // A new relay on the same state directory knows the session, now exited.
    let state = start(&dir, &harness);
    {
        let st = state.lock().unwrap();
        let s = st.sessions.get("cc-1").expect("registry reloaded");
        assert_eq!(
            s.harness_session_id.as_deref(),
            Some("1c2d3e4f-5a6b-4c7d-8e9f-0a1b2c3d4e5f")
        );
        assert_eq!(s.state, SessionState::Exited);
    }
    let data = relay::ps_data(&state.lock().unwrap());
    assert_eq!(data["sessions"][0]["live"], false);
    assert_eq!(data["sessions"][0]["pid"], serde_json::Value::Null);
    assert_eq!(data["sessions"][0]["state"], "exited");
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn pi_session_records_its_session_file_from_get_state() {
    let dir = scratch("pi");
    let harness = fake_harness(
        &dir,
        &[
            r#"{"type":"response","id":"astrolabe_get_state","command":"get_state","success":true,"data":{"sessionFile":"/tmp/pi-session.jsonl","sessionId":"abc","model":{"id":"sonnet"}}}"#,
        ],
    );
    let state = start(&dir, &harness);
    relay::handle_client_command(&state, prompt("pi-1")).await;
    let st = state.clone();
    wait_until(move || {
        st.lock()
            .unwrap()
            .sessions
            .get("pi-1")
            .is_some_and(|s| s.session_file.is_some())
    })
    .await;
    let s = state.lock().unwrap().sessions.get("pi-1").unwrap().clone();
    assert_eq!(s.session_file, Some(PathBuf::from("/tmp/pi-session.jsonl")));
    assert_eq!(s.model.as_deref(), Some("sonnet"));
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

fn new_session(harness: HarnessKind, folder: &Path) -> relay::NewSession {
    relay::NewSession {
        harness,
        folder: Some(folder.display().to_string()),
        space: Some("demo".into()),
        model: None,
        permission_mode: None,
        preset: None,
        worktree: false,
        allow_folder: None,
    }
}

#[tokio::test]
async fn session_new_starts_a_session_and_takes_its_topic_from_the_first_prompt() {
    let dir = scratch("new");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);
    let folder = dir.join("project");
    fs::create_dir_all(&folder).unwrap();

    // Called directly: on macOS the operator socket refuses this test process (it is the
    // relay's own pid). The wire shape is pinned by astrolabe-ctl's tests.
    let data = relay::session_new(
        &state,
        relay::NewSession {
            model: Some("opus".into()),
            permission_mode: Some("acceptEdits".into()),
            ..new_session(HarnessKind::ClaudeCode, &folder)
        },
    )
    .await
    .unwrap();
    let sid = data["sessionId"].as_str().unwrap().to_string();
    assert!(sid.starts_with("cc-"), "{sid}");
    assert_eq!(data["harness"], "claude-code");
    assert_eq!(data["space"], "demo");
    assert_eq!(
        data["cwd"],
        folder.canonicalize().unwrap().display().to_string()
    );
    assert!(
        data.get("worktree").is_none(),
        "no worktree in the reply: {data}"
    );

    {
        let st = state.lock().unwrap();
        let s = st.sessions.get(&sid).unwrap();
        assert_eq!(s.state, SessionState::Idle);
        assert_eq!(s.model.as_deref(), Some("opus"));
        assert_eq!(s.permission_mode.as_deref(), Some("acceptEdits"));
        assert!(
            st.runtime.lock().unwrap().is_live(&sid),
            "harness spawned at once"
        );
    }

    // A second session gets its own id.
    let second = relay::session_new(&state, new_session(HarnessKind::Pi, &folder))
        .await
        .unwrap();
    let second_id = second["sessionId"].as_str().unwrap();
    assert!(second_id.starts_with("pi-"));
    assert_ne!(second_id, sid);

    // A blank folder means the relay's default folder, not a path to check.
    let blank = relay::session_new(
        &state,
        relay::NewSession {
            folder: Some("  ".into()),
            ..new_session(HarnessKind::Pi, &folder)
        },
    )
    .await
    .unwrap();
    assert_eq!(
        blank["cwd"],
        dir.canonicalize().unwrap().display().to_string()
    );
    assert!(
        second.get("name").is_none(),
        "no name in the reply: {second}"
    );

    // Topic: first line of the first prompt only.
    relay::handle_client_command(
        &state,
        ClientCommand::PromptSend {
            session_id: sid.clone(),
            text: "  fix the export button\nit does nothing".into(),
            behavior: None,
        },
    )
    .await;
    relay::handle_client_command(
        &state,
        ClientCommand::PromptSend {
            session_id: sid.clone(),
            text: "second ask".into(),
            behavior: None,
        },
    )
    .await;
    let topic = state
        .lock()
        .unwrap()
        .sessions
        .get(&sid)
        .unwrap()
        .topic
        .clone();
    assert_eq!(topic.as_deref(), Some("fix the export button"));

    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn session_new_refuses_bad_requests_without_registering() {
    let dir = scratch("new-refuse");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);

    let pi_mode = relay::session_new(
        &state,
        relay::NewSession {
            permission_mode: Some("acceptEdits".into()),
            ..new_session(HarnessKind::Pi, &dir)
        },
    )
    .await;
    assert!(pi_mode.unwrap_err().message.contains("Claude Code only"));

    // A start never reaches a permission-skipping mode, and no value becomes a flag.
    for (model, mode) in [
        (None, Some("bypassPermissions")),
        (None, Some("dontAsk")),
        (None, Some("--dangerously-skip-permissions")),
        (Some("--dangerously-skip-permissions"), None),
        (Some("-x"), None),
        (Some("opus model"), None),
        // Sent but empty or padded: refused, never read as "none".
        (Some(""), None),
        (Some(" opus"), None),
        (None, Some("")),
        (None, Some(" plan")),
    ] {
        let err = relay::session_new(
            &state,
            relay::NewSession {
                model: model.map(Into::into),
                permission_mode: mode.map(Into::into),
                ..new_session(HarnessKind::ClaudeCode, &dir)
            },
        )
        .await
        .unwrap_err();
        assert!(err.message.contains("is not allowed"), "{model:?} {mode:?}: {err}");
        assert_eq!(err.code, ErrorCode::StartRefused);
    }

    let file = dir.join("a-file");
    fs::write(&file, "").unwrap();
    let mut not_dir = new_session(HarnessKind::Pi, &dir);
    not_dir.folder = Some(file.display().to_string());
    assert!(
        relay::session_new(&state, not_dir)
            .await
            .unwrap_err()
            .message
            .contains("not a directory")
    );

    let mut relative = new_session(HarnessKind::Pi, &dir);
    relative.folder = Some("some/rel".into());
    assert!(
        relay::session_new(&state, relative)
            .await
            .unwrap_err()
            .message
            .contains("absolute")
    );

    let mut missing = new_session(HarnessKind::Pi, &dir);
    missing.folder = Some(dir.join("nope").display().to_string());
    assert!(
        relay::session_new(&state, missing)
            .await
            .unwrap_err()
            .message
            .contains("not a directory")
    );

    // The relay makes no git worktree; a caller that wants one creates it.
    let wt = relay::session_new(
        &state,
        relay::NewSession {
            worktree: true,
            ..new_session(HarnessKind::Pi, &dir)
        },
    )
    .await;
    let wt = wt.unwrap_err();
    assert!(wt.message.contains("makes no git worktree"));
    assert_eq!(wt.code, ErrorCode::StartRefused);

    // A folder outside the allowed roots, even an existing one owned by this user.
    let outside = scratch("new-refuse-outside");
    let err = relay::session_new(&state, new_session(HarnessKind::Pi, &outside))
        .await
        .unwrap_err();
    assert!(err.message.contains("not inside an allowed root"), "{err}");
    assert_eq!(err.code, ErrorCode::FolderNotAllowed);
    assert_eq!(err.data, Some(serde_json::json!({ "folder": outside })));
    // Allowing some other folder allows nothing.
    let mut elsewhere = new_session(HarnessKind::Pi, &outside);
    elsewhere.allow_folder = Some(dir.display().to_string());
    let err = relay::session_new(&state, elsewhere).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::FolderNotAllowed);
    assert!(!dir.join("allowed-folders.json").exists());
    let _ = fs::remove_dir_all(&outside);

    // A folder another user can write.
    let open = dir.join("open");
    fs::create_dir_all(&open).unwrap();
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
    let err = relay::session_new(&state, new_session(HarnessKind::Pi, &open))
        .await
        .unwrap_err();
    assert!(err.message.contains("writable by another user"), "{err}");

    assert!(state.lock().unwrap().sessions.list().is_empty());
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// `operator.sock` ops that name a session check the id as `session.sock` does: a bad id
/// is refused as `no_session` with the id escaped, never echoed raw into the reply.
#[tokio::test]
async fn operator_session_ops_refuse_an_invalid_session_id_escaped() {
    use astrolabe_protocol::OperatorRequest;
    let dir = scratch("op-bad-id");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);
    let bad = "pi-1\nforged";
    let reqs = [
        OperatorRequest::Kill {
            session_id: bad.into(),
        },
        OperatorRequest::HandoffToTerminal {
            session_id: bad.into(),
        },
        OperatorRequest::HandoffToUi {
            session_id: bad.into(),
        },
    ];
    for req in reqs {
        let shown = format!("{req:?}");
        // pid 1 descends from no relay or agent pid, so the ancestry check passes.
        let resp = relay::handle_operator_request(&state, 1, Err("no identity".into()), req).await;
        assert!(!resp.ok, "{shown}: {resp:?}");
        assert_eq!(
            resp.code.as_deref(),
            Some("no_session"),
            "{shown}: {resp:?}"
        );
        let err = resp.error.unwrap_or_default();
        assert_eq!(err, "invalid session_id: pi-1\\nforged", "{shown}");
    }
    // A valid id that is not running is still answered by name.
    let resp = relay::handle_operator_request(
        &state,
        1,
        Err("no identity".into()),
        OperatorRequest::Kill {
            session_id: "pi-9".into(),
        },
    )
    .await;
    assert_eq!(resp.code.as_deref(), Some("no_session"), "{resp:?}");
    assert_eq!(resp.error.as_deref(), Some("session pi-9 not running"));
    assert!(state.lock().unwrap().sessions.list().is_empty());
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// A folder outside the roots starts once the person allows it, and is asked about only once:
/// the next start, and a relay started later, take it without `allow_folder`.
#[tokio::test]
async fn a_folder_allowed_in_the_app_starts_and_stays_allowed() {
    let dir = scratch("new-allow");
    let outside = scratch("new-allow-outside");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);
    let refused = relay::session_new(&state, new_session(HarnessKind::Pi, &outside))
        .await
        .unwrap_err();
    let named = refused.data.unwrap()["folder"].as_str().unwrap().to_owned();
    let mut allowed = new_session(HarnessKind::Pi, &outside);
    allowed.allow_folder = Some(named);
    let data = relay::session_new(&state, allowed).await.unwrap();
    assert_eq!(data["cwd"], serde_json::json!(outside));
    relay::session_new(&state, new_session(HarnessKind::Pi, &outside)).await.unwrap();
    relay::shutdown(&state).await;
    drop(state);
    let state = start(&dir, &harness);
    relay::session_new(&state, new_session(HarnessKind::Pi, &outside)).await.unwrap();
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&outside);
}

/// `session_new` over `operator.sock` is gated like Approve: only the exact herdr-app GUI
/// executable may start a session. `astrolabe-ctl`, any other executable, and an
/// unidentified peer (always the case off macOS) are refused by name, with nothing registered.
#[tokio::test]
async fn session_new_on_the_operator_socket_is_gated_like_approve() {
    use astrolabe_protocol::OperatorRequest;
    use astrolabe_relay::peer_auth::PeerIdentity;
    let dir = scratch("new-gate");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);
    let gui = state.lock().unwrap().approver_policy.allowed_exes()[0].clone();
    let req = || OperatorRequest::SessionNew {
        harness: HarnessKind::Pi,
        folder: Some(dir.display().to_string()),
        space: None,
        model: None,
        permission_mode: None,
        preset: None,
        worktree: false,
        allow_folder: None,
    };
    let refused = [
        Ok(PeerIdentity {
            pid: 4242,
            exe: PathBuf::from("/Users/op/.local/bin/astrolabe-ctl"),
        }),
        Ok(PeerIdentity {
            pid: 4243,
            exe: PathBuf::from(format!("{}.copy", gui.display())),
        }),
        Err("peer identity needs a macOS audit token".to_string()),
    ];
    for identity in refused {
        let resp = relay::handle_operator_request(&state, 4242, identity.clone(), req()).await;
        assert!(!resp.ok, "{identity:?} started a session");
        let err = resp.error.unwrap_or_default();
        assert!(
            err.contains("session start refused") || err.contains("audit token"),
            "{identity:?}: {err}"
        );
    }
    assert!(state.lock().unwrap().sessions.list().is_empty());

    let resp = relay::handle_operator_request(
        &state,
        4244,
        Ok(PeerIdentity {
            pid: 4244,
            exe: gui,
        }),
        req(),
    )
    .await;
    assert!(resp.ok, "the GUI was refused: {:?}", resp.error);
    assert_eq!(state.lock().unwrap().sessions.list().len(), 1);
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// A child that exits on its own is not live any more: the next prompt starts a new child
/// and reaches it, and the dead one no longer counts against the idle exit. Before, its
/// writer stayed open, so the relay called it live, wrote the prompt to nothing, and never
/// idled out.
#[tokio::test]
async fn a_child_that_exits_on_its_own_is_respawned_by_the_next_prompt() {
    let dir = scratch("self-exit");
    let harness = fake_harness(&dir, &[]);
    // First launch exits at once; later launches serve.
    let first = dir.join("first-launch-done");
    let wrapper = fs::read_to_string(&harness).unwrap().replace(
        "FAKE_MODE=serve",
        &format!(
            "FAKE_MODE=$( [ -e '{0}' ] && echo serve || {{ touch '{0}'; echo exit; }} )",
            first.display()
        ),
    );
    fs::write(&harness, wrapper).unwrap();
    let state = start(&dir, &harness);
    let session_state =
        |state: &SharedRelay| state.lock().unwrap().sessions.get("pi-1").map(|s| s.state);
    let live = |state: &SharedRelay| {
        let rt = Arc::clone(&state.lock().unwrap().runtime);
        let rt = rt.lock().unwrap();
        (rt.is_live("pi-1"), rt.active_count())
    };

    relay::handle_client_command(&state, prompt("pi-1")).await;
    wait_until(|| session_state(&state) == Some(SessionState::Exited)).await;
    assert_eq!(live(&state), (false, 0), "a child that exited is not live");

    relay::handle_client_command(
        &state,
        ClientCommand::PromptSend {
            session_id: "pi-1".into(),
            text: "second prompt".into(),
            behavior: None,
        },
    )
    .await;
    assert_eq!(live(&state), (true, 1), "the prompt started a new child");
    let log = dir.join("stdin.log");
    wait_until(|| fs::read_to_string(&log).unwrap().contains("second prompt")).await;
    assert_ne!(session_state(&state), Some(SessionState::Exited));
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// A mode and an effort picked while no child runs are what the next child starts with.
#[tokio::test]
async fn settings_picked_between_children_reach_the_next_one() {
    let dir = scratch("settings");
    let harness = fake_harness(&dir, &[]);
    let args = dir.join("args.log");
    let recording = format!("#!/bin/bash\nprintf '%s\\n' \"$*\" >> '{}'", args.display());
    let wrapper = fs::read_to_string(&harness).unwrap().replace("#!/bin/bash", &recording);
    fs::write(&harness, wrapper).unwrap();
    let state = start(&dir, &harness);
    let started = || fs::read_to_string(&args).unwrap_or_default();

    relay::handle_client_command(&state, prompt("cc-1")).await;
    wait_until(|| !started().is_empty()).await;
    let runtime = Arc::clone(&state.lock().unwrap().runtime);
    let live = || runtime.lock().unwrap().is_live("cc-1");
    runtime.lock().unwrap().kill_session("cc-1");
    wait_until(|| !live()).await;
    let session_id = || "cc-1".to_string();
    relay::handle_client_command(&state, ClientCommand::SetPermissionMode { session_id: session_id(), mode: "acceptEdits".into() }).await;
    relay::handle_client_command(&state, ClientCommand::SetEffort { session_id: session_id(), effort: "high".into() }).await;
    assert!(!live(), "picking a setting starts nothing");
    let mut heard = state.lock().unwrap().events_tx.subscribe("cc-1");
    relay::handle_client_command(&state, ClientCommand::SetEffort { session_id: session_id(), effort: "turbo".into() }).await;
    let said = serde_json::to_string(&heard.try_recv().unwrap().event).unwrap();
    assert!(said.contains("\"high\"") && !said.contains("turbo"), "the effort that is kept, not the refused one: {said}");

    relay::handle_client_command(&state, prompt("cc-1")).await;
    wait_until(|| started().lines().count() == 2).await;
    let second = started().lines().last().unwrap().to_owned();
    assert!(second.contains("--permission-mode acceptEdits") && second.contains("--effort high"), "{second}");
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// The client's own `handoff.request` to a terminal marks the session the way the operator
/// path does: its child is killed and later prompts are refused.
#[tokio::test]
async fn client_handoff_to_terminal_marks_the_session_and_refuses_later_prompts() {
    let dir = scratch("ws-handoff");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);
    let is_live = |state: &SharedRelay| {
        let rt = Arc::clone(&state.lock().unwrap().runtime);
        rt.lock().unwrap().is_live("pi-1")
    };
    relay::handle_client_command(&state, prompt("pi-1")).await;
    assert!(is_live(&state));

    relay::handle_client_command(
        &state,
        ClientCommand::HandoffRequest {
            session_id: "pi-1".into(),
            target: "terminal".into(),
        },
    )
    .await;
    assert!(!is_live(&state));
    assert_eq!(
        state.lock().unwrap().sessions.get("pi-1").unwrap().mode,
        SessionMode::Terminal
    );

    relay::handle_client_command(&state, prompt("pi-1")).await;
    assert!(!is_live(&state), "a handed-off session was respawned");
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// Two approvals pending for one session: answering one (here by its short Pi timeout)
/// leaves the session blocked on the other; answering the last sets it working.
#[tokio::test]
async fn a_session_stays_blocked_while_another_approval_is_pending() {
    let dir = scratch("two-pending");
    let harness = fake_harness(
        &dir,
        &[
            r#"{"type":"extension_ui_request","id":"q1","method":"confirm","title":"first","message":"m","timeout":2300}"#,
            r#"{"type":"extension_ui_request","id":"q2","method":"confirm","title":"second","message":"m","timeout":4500}"#,
        ],
    );
    let state = start(&dir, &harness);
    relay::handle_client_command(&state, prompt("pi-1")).await;
    let pending = |state: &SharedRelay| state.lock().unwrap().approvals.pending_count();
    let session_state =
        |state: &SharedRelay| state.lock().unwrap().sessions.get("pi-1").map(|s| s.state);
    wait_until(|| pending(&state) == 2).await;
    assert_eq!(session_state(&state), Some(SessionState::Blocked));

    // A Pi timeout caps the TTL 2 s below it: q1 expires at 300 ms, q2 at 2.5 s, so a
    // runner pause of up to 2 s between the two checks does not flip the first one.
    tokio::time::sleep(Duration::from_millis(500)).await;
    relay::approval_tick(&state).await;
    assert_eq!(pending(&state), 1, "only the first approval expired");
    assert_eq!(
        session_state(&state),
        Some(SessionState::Blocked),
        "still blocked on the second approval"
    );

    tokio::time::sleep(Duration::from_millis(2200)).await;
    relay::approval_tick(&state).await;
    assert_eq!(pending(&state), 0, "the second approval expired too");
    assert_eq!(
        session_state(&state),
        Some(SessionState::Working),
        "nothing left pending: back to working"
    );
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// A State or Identity notice still queued from a child the relay already killed (here by a
/// terminal handoff) does not overwrite the session's record.
#[tokio::test]
async fn a_notice_from_a_killed_child_does_not_change_the_record() {
    let dir = scratch("stale-notice");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);
    relay::handle_client_command(&state, prompt("pi-1")).await;
    let (generation, notices) = {
        let rt = Arc::clone(&state.lock().unwrap().runtime);
        let rt = rt.lock().unwrap();
        (rt.generation_of("pi-1").unwrap(), rt.notice_sender())
    };
    relay::handle_client_command(
        &state,
        ClientCommand::HandoffRequest {
            session_id: "pi-1".into(),
            target: "terminal".into(),
        },
    )
    .await;
    let record = |state: &SharedRelay| state.lock().unwrap().sessions.get("pi-1").unwrap().clone();
    // The killed child's own `Ended` marks the record exited.
    wait_until(|| record(&state).state == SessionState::Exited).await;
    let before = record(&state);
    assert_eq!(before.mode, SessionMode::Terminal);

    notices
        .send(RuntimeNotice::State {
            session_id: "pi-1".into(),
            generation,
            state: SessionState::Working,
        })
        .unwrap();
    notices
        .send(RuntimeNotice::Identity {
            session_id: "pi-1".into(),
            generation,
            identity: HarnessIdentity {
                harness_session_id: None,
                session_file: Some("/stale/session.jsonl".into()),
                model: Some("stale-model".into()),
            },
        })
        .unwrap();
    // A sentinel notice for a second, live session goes through the same loop after the
    // stale ones; once it lands, the loop has already read (and dropped) both of them.
    relay::handle_client_command(&state, prompt("pi-2")).await;
    let pi2_generation = {
        let rt = Arc::clone(&state.lock().unwrap().runtime);
        rt.lock().unwrap().generation_of("pi-2").unwrap()
    };
    notices
        .send(RuntimeNotice::State {
            session_id: "pi-2".into(),
            generation: pi2_generation,
            state: SessionState::Blocked,
        })
        .unwrap();
    wait_until(|| {
        state.lock().unwrap().sessions.get("pi-2").map(|s| s.state) == Some(SessionState::Blocked)
    })
    .await;
    let after = record(&state);
    assert_eq!(
        after.state,
        SessionState::Exited,
        "stale State notice applied"
    );
    assert_eq!(after.mode, SessionMode::Terminal);
    assert_ne!(
        after.model.as_deref(),
        Some("stale-model"),
        "stale Identity notice applied"
    );
    assert_eq!(after.session_file, before.session_file);
    assert_eq!(after.model, before.model);
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// A registry row that asks for a permission-skipping mode, a flag-shaped model, or a Claude
/// mode on Pi is refused when a prompt respawns it: no child starts, and the client gets a
/// spawn error. The harness is the fake one, so a started child would show as live.
#[tokio::test]
async fn a_registry_row_with_a_refused_start_is_not_respawned() {
    let dir = scratch("bad-respawn");
    let harness = fake_harness(&dir, &[]);
    let cwd = dir.display().to_string();
    let rows = serde_json::json!({"version": 1, "sessions": [
        {"sessionId": "cc-bypass", "harness": "claude-code", "cwd": cwd, "state": "idle",
         "mode": "ui", "createdAtMs": 1, "permissionMode": "bypassPermissions"},
        {"sessionId": "cc-flag", "harness": "claude-code", "cwd": cwd, "state": "idle",
         "mode": "ui", "createdAtMs": 2, "model": "--dangerously-skip-permissions"},
        {"sessionId": "pi-mode", "harness": "pi", "cwd": cwd, "state": "idle",
         "mode": "ui", "createdAtMs": 3, "permissionMode": "plan"},
    ]});
    fs::write(dir.join("sessions.json"), rows.to_string()).unwrap();
    let state = start(&dir, &harness);

    for sid in ["cc-bypass", "cc-flag", "pi-mode"] {
        let mut events = state.lock().unwrap().events_tx.subscribe(sid);
        assert!(
            state.lock().unwrap().sessions.get(sid).is_some(),
            "{sid} loaded from the registry"
        );
        relay::handle_client_command(&state, prompt(sid)).await;
        let rt = Arc::clone(&state.lock().unwrap().runtime);
        assert!(!rt.lock().unwrap().is_live(sid), "{sid} was respawned");
        let mut saw_error = false;
        while let Ok(ev) = events.try_recv() {
            let v = serde_json::to_value(&ev.event).unwrap();
            if v["sessionId"] == sid && v["messageId"] == "relay-spawn-error" {
                saw_error = true;
            }
        }
        assert!(saw_error, "{sid}: no relay-spawn-error event");
    }
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// A wrapper that records the child's `CLAUDE_CONFIG_DIR` (or `<unset>`) to `env.out`,
/// then runs the fake harness as `mode`.
fn env_recording_harness(dir: &Path, mode: &str) -> PathBuf {
    let inner = fake_harness(dir, &[]);
    let body = fs::read_to_string(&inner)
        .unwrap()
        .replace("FAKE_MODE=serve", &format!("FAKE_MODE={mode}"));
    let wrapper = dir.join("env-harness.sh");
    fs::write(
        &wrapper,
        body.replacen(
            "#!/bin/bash\n",
            &format!(
                "#!/bin/bash\necho \"${{CLAUDE_CONFIG_DIR-<unset>}}\" >> '{}'\n",
                dir.join("env.out").display()
            ),
            1,
        ),
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    wrapper
}

/// A Claude child gets `CLAUDE_CONFIG_DIR` from relay config only: the relay's own value is
/// removed when none is configured, and replaced when one is.
#[tokio::test]
async fn a_claude_child_gets_claude_config_dir_from_relay_config_only() {
    // The relay's own environment carries a value a child must never inherit. Set once for
    // this test binary; no other test here reads it.
    // SAFETY: set before this test starts any relay; other tests in this binary spawn only
    // the fake harness, which ignores the variable.
    unsafe { std::env::set_var("CLAUDE_CONFIG_DIR", "/inherited/must-not-leak") };
    // The third case's dir passed at relay start and is opened to group writes before the
    // spawn: the spawn-time recheck removes the variable.
    for (tag, configured, loosen, want_set) in [
        ("ccd-none", false, false, false),
        ("ccd-set", true, false, true),
        ("ccd-loosened", true, true, false),
    ] {
        let dir = scratch(tag);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let cfg = dir.join("claude-cfg");
        fs::create_dir(&cfg).unwrap();
        fs::set_permissions(&cfg, fs::Permissions::from_mode(0o700)).unwrap();
        let cfg = cfg.canonicalize().unwrap();
        let harness = env_recording_harness(&dir, "serve");
        let state = start_with(&dir, &harness, configured.then(|| cfg.clone()), false);
        if loosen {
            fs::set_permissions(&cfg, fs::Permissions::from_mode(0o770)).unwrap();
        }
        let want = if want_set {
            cfg.display().to_string()
        } else {
            "<unset>".to_string()
        };
        relay::handle_client_command(&state, prompt("cc-1")).await;
        let out = dir.join("env.out");
        wait_until(|| fs::read_to_string(&out).is_ok_and(|s| !s.is_empty())).await;
        assert_eq!(fs::read_to_string(&out).unwrap().trim(), want, "{tag}");
        relay::shutdown(&state).await;
        let _ = fs::remove_dir_all(&dir);
    }
}

/// A harness wrapper that appends its arguments to `<dir>/launches` before running the fake
/// harness, so a test can count every process the relay starts.
fn counting_harness(dir: &Path) -> PathBuf {
    let inner = fake_harness(dir, &[]);
    let wrapper = dir.join("counting-harness.sh");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/bash\necho \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
            dir.join("launches").display(),
            inner.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    wrapper
}

fn launches(dir: &Path) -> usize {
    fs::read_to_string(dir.join("launches"))
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

/// A relay with no Pi session in its registry starts no warm `pi --mode rpc`: the pool turns
/// on at the first Pi spawn, and a relay whose registry has a Pi row warms one at start.
#[tokio::test]
async fn the_warm_pi_pool_waits_for_a_pi_session() {
    let dir = scratch("warm-lazy");
    let harness = counting_harness(&dir);
    let rows = serde_json::json!({"version": 1, "sessions": [
        {"sessionId": "cc-only", "harness": "claude-code", "cwd": dir, "state": "idle",
         "mode": "ui", "createdAtMs": 1},
    ]});
    fs::write(dir.join("sessions.json"), rows.to_string()).unwrap();
    let state = start_with(&dir, &harness, None, true);
    let warm_pid = |state: &SharedRelay| {
        let rt = Arc::clone(&state.lock().unwrap().runtime);
        rt.lock().unwrap().pool().warm_pid()
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        warm_pid(&state),
        None,
        "a warm Pi was kept with no Pi session"
    );
    assert_eq!(
        launches(&dir),
        0,
        "a process was started with no Pi session"
    );

    // The first Pi spawn runs cold and turns the pool on.
    relay::handle_client_command(&state, prompt("pi-lazy")).await;
    wait_until(|| warm_pid(&state).is_some()).await;
    assert_eq!(launches(&dir), 2, "one cold Pi child and one warm Pi");
    relay::shutdown(&state).await;

    // The registry now has a Pi row, so the next relay warms one at start.
    fs::remove_file(dir.join("launches")).unwrap();
    let state = start_with(&dir, &harness, None, true);
    wait_until(|| warm_pid(&state).is_some()).await;
    assert_eq!(launches(&dir), 1);
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// A Pi registry row with a stray permission mode is refused on the warm path too: the warm
/// pool is on and the row has a session file, so without the check the warm process would
/// take the session.
#[tokio::test]
async fn a_bad_registry_row_is_refused_on_the_warm_pi_path() {
    let dir = scratch("warm-refusal");
    let harness = env_recording_harness(&dir, "warm");
    let session_file = dir.join("session.jsonl");
    fs::write(&session_file, "{\"type\":\"session\",\"version\":3}\n").unwrap();
    let rows = serde_json::json!({"version": 1, "sessions": [
        {"sessionId": "pi-warm", "harness": "pi", "cwd": dir, "state": "idle", "mode": "ui",
         "createdAtMs": 1, "sessionFile": session_file, "permissionMode": "plan"},
    ]});
    fs::write(dir.join("sessions.json"), rows.to_string()).unwrap();
    let state = start_with(&dir, &harness, None, true);
    let warm_pid = |state: &SharedRelay| {
        let rt = Arc::clone(&state.lock().unwrap().runtime);
        rt.lock().unwrap().pool().warm_pid()
    };
    wait_until(|| warm_pid(&state).is_some()).await;
    let mut events = state.lock().unwrap().events_tx.subscribe("pi-warm");

    let warm_before = warm_pid(&state);
    relay::handle_client_command(&state, prompt("pi-warm")).await;
    let rt = Arc::clone(&state.lock().unwrap().runtime);
    assert!(
        !rt.lock().unwrap().is_live("pi-warm"),
        "the warm process took the session"
    );
    assert_eq!(
        warm_pid(&state),
        warm_before,
        "the refused row spent the warm process"
    );
    let mut saw_error = false;
    while let Ok(ev) = events.try_recv() {
        let v = serde_json::to_value(&ev.event).unwrap();
        if v["sessionId"] == "pi-warm" && v["messageId"] == "relay-spawn-error" {
            saw_error = true;
        }
    }
    assert!(saw_error, "no relay-spawn-error event");
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// CAM-2823: a start that reaches a stopping relay is refused and spawns nothing, so no
/// harness outlives the shutdown's `kill_all` while the app starts the session elsewhere.
#[tokio::test]
async fn session_new_is_refused_once_the_relay_is_stopping() {
    let dir = scratch("shutdown");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);
    let folder = dir.join("project");
    fs::create_dir_all(&folder).unwrap();

    relay::shutdown(&state).await;
    let err = relay::session_new(&state, new_session(HarnessKind::Pi, &folder))
        .await
        .unwrap_err();
    assert_eq!(
        err.message,
        "session_new: the relay is stopping; start the session again"
    );
    assert_eq!(err.code, ErrorCode::Stopping);
    {
        let st = state.lock().unwrap();
        assert!(st.sessions.list().is_empty(), "nothing registered");
        assert_eq!(
            st.runtime.lock().unwrap().active_count(),
            0,
            "nothing spawned"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// CAM-2823: a prompt between planning and spawning when shutdown runs spawns nothing, so
/// no child starts after shutdown's `kill_all`.
#[tokio::test]
async fn a_prompt_racing_shutdown_spawns_nothing() {
    let dir = scratch("race");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);
    let barrier = PreSpawnBarrier::default();
    state.lock().unwrap().pre_spawn_barrier = Some(barrier.clone());

    let st = Arc::clone(&state);
    let sending = tokio::spawn(async move { relay::handle_client_command(&st, prompt("cc-1")).await });
    barrier.reached.notified().await;
    relay::shutdown(&state).await;
    barrier.release.notify_one();
    sending.await.unwrap();

    let rt = Arc::clone(&state.lock().unwrap().runtime);
    assert!(
        !rt.lock().unwrap().is_live("cc-1"),
        "a child was spawned after shutdown"
    );
    assert_eq!(rt.lock().unwrap().active_count(), 0);
    // The row the prompt marked starting is set back, not left starting after shutdown.
    assert_eq!(
        state.lock().unwrap().sessions.get("cc-1").map(|s| s.state),
        Some(SessionState::Exited)
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `stop_if_idle` stops nothing while a session is live: the count is read under the state
/// lock, and the refusal names it. Once the relay is idle the same request stops it.
#[tokio::test]
async fn stop_if_idle_refuses_a_relay_with_a_live_session_and_stops_an_idle_one() {
    use astrolabe_protocol::OperatorRequest;
    use astrolabe_relay::peer_auth::PeerIdentity;
    let dir = scratch("stop-if-idle");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);
    // Not the test process: that pid is the in-process relay's own, which the peer check blocks.
    let peer = || {
        Ok(PeerIdentity {
            pid: 1,
            exe: PathBuf::from("/usr/bin/true"),
        })
    };
    let active = |state: &SharedRelay| {
        let rt = Arc::clone(&state.lock().unwrap().runtime);
        rt.lock().unwrap().active_count()
    };

    let status = relay::handle_operator_request(&state, 1, peer(), OperatorRequest::Status).await;
    let features = status.data.as_ref().unwrap()["features"].clone();
    assert!(
        features
            .as_array()
            .is_some_and(|f| f.iter().any(|v| v == "stop_if_idle")),
        "status does not advertise stop_if_idle: {features}"
    );

    relay::handle_client_command(&state, prompt("pi-1")).await;
    wait_until(|| active(&state) == 1).await;

    let resp = relay::handle_operator_request(&state, 1, peer(), OperatorRequest::StopIfIdle).await;
    assert!(!resp.ok, "a relay with a live session was stopped");
    assert_eq!(resp.code.as_deref(), Some("not_idle"), "{resp:?}");
    assert_eq!(resp.data.as_ref().unwrap()["liveSessions"], 1);
    {
        let st = state.lock().unwrap();
        assert!(!st.stopping, "stopping was set");
        assert!(st.shutdown_tx.is_some(), "shutdown was signalled");
    }
    assert_eq!(active(&state), 1, "the live session was killed");

    let mut events = state.lock().unwrap().events_tx.subscribe("pi-1");
    relay::stop_session(&state, "pi-1", None).await;
    wait_until(|| active(&state) == 0).await;
    // A chat replays the log: it must not end on the killed child's `working`.
    let mut last = None;
    while let Ok(ev) = events.try_recv() {
        if let RelayEvent::SessionState { status, .. } = ev.event {
            last = Some(status);
        }
    }
    assert_eq!(last, Some(SessionStatus::Idle), "a stopped session did not say it is idle");
    let resp = relay::handle_operator_request(&state, 1, peer(), OperatorRequest::StopIfIdle).await;
    assert!(resp.ok, "an idle relay was not stopped: {resp:?}");
    {
        let st = state.lock().unwrap();
        assert!(st.stopping);
        assert!(st.shutdown_tx.is_none(), "shutdown was not signalled");
    }
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// CAM-2561: a fast child's own report that lands before `session_new` marks the session
/// spawned stands; only a session still `Starting` becomes `Idle`. Pins that `session_new`
/// goes through `phase::next_state`'s `Starting` guard, not a plain `Idle`.
#[tokio::test]
async fn a_report_before_session_new_marks_spawned_stands() {
    let dir = scratch("fast-report");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);
    let barrier = PreSpawnBarrier::default();
    state.lock().unwrap().post_spawn_barrier = Some(barrier.clone());

    let st = Arc::clone(&state);
    let folder = dir.clone();
    let starting = tokio::spawn(async move {
        relay::session_new(&st, new_session(HarnessKind::Pi, &folder)).await
    });
    barrier.reached.notified().await;
    let sid = {
        let st = state.lock().unwrap();
        let rows = st.sessions.list();
        assert_eq!(rows.len(), 1, "one session registered");
        assert_eq!(rows[0].state, SessionState::Starting);
        rows[0].session_id.clone()
    };
    let (generation, notices) = {
        let rt = Arc::clone(&state.lock().unwrap().runtime);
        let rt = rt.lock().unwrap();
        assert!(rt.is_live(&sid), "child spawned before the barrier");
        (rt.generation_of(&sid).unwrap(), rt.notice_sender())
    };
    // The child reports work before `session_new` gets to mark it spawned.
    notices
        .send(RuntimeNotice::State {
            session_id: sid.clone(),
            generation,
            state: SessionState::Working,
        })
        .unwrap();
    wait_until(|| {
        state.lock().unwrap().sessions.get(&sid).map(|s| s.state) == Some(SessionState::Working)
    })
    .await;

    barrier.release.notify_one();
    starting.await.unwrap().unwrap();
    assert_eq!(
        state.lock().unwrap().sessions.get(&sid).map(|s| s.state),
        Some(SessionState::Working),
        "session_new's spawned mark overwrote the child's own report"
    );
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// A child's turn-end report that lands as soon as its prompt is written stands: the prompt
/// is recorded `Working` in the same state-lock hold as the write, so the report comes after
/// it. Before, `Working` was recorded after the lock was let go (and after the topic save),
/// and a fast turn's `Idle` landing in between left a finished session `Working`. Covers a
/// prompt that spawns the child and one sent to a live child.
#[tokio::test]
async fn a_turn_end_right_after_the_prompt_write_stands() {
    let dir = scratch("prompt-race");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);
    let barrier = PreSpawnBarrier::default();
    state.lock().unwrap().post_prompt_barrier = Some(barrier.clone());
    let state_of =
        |state: &SharedRelay| state.lock().unwrap().sessions.get("cc-1").map(|s| s.state);

    for round in ["spawns the child", "goes to the live child"] {
        let st = Arc::clone(&state);
        let sending =
            tokio::spawn(async move { relay::handle_client_command(&st, prompt("cc-1")).await });
        barrier.reached.notified().await;
        let (generation, notices) = {
            let rt = Arc::clone(&state.lock().unwrap().runtime);
            let rt = rt.lock().unwrap();
            assert!(rt.is_live("cc-1"), "{round}: no child");
            (rt.generation_of("cc-1").unwrap(), rt.notice_sender())
        };
        // The turn ends before the prompt's command returns.
        notices
            .send(RuntimeNotice::State {
                session_id: "cc-1".into(),
                generation,
                state: SessionState::Idle,
            })
            .unwrap();
        wait_until(|| state_of(&state) == Some(SessionState::Idle)).await;
        barrier.release.notify_one();
        sending.await.unwrap();
        assert_eq!(
            state_of(&state),
            Some(SessionState::Idle),
            "{round}: the prompt's Working overwrote the turn's end"
        );
    }
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

/// CAM-2561: the same guard on the second spawn site. A child respawned by a handoff back to
/// the UI may report before `handoff_to_ui` marks it spawned; that report stands. Pins that
/// the handoff respawn goes through `phase::next_state` (`Spawned { after_handoff: true }`
/// moves only `Exited` or `Starting` to `Idle`), not a plain `Idle`.
#[tokio::test]
async fn a_report_before_the_handoff_respawn_marks_spawned_stands() {
    let dir = scratch("handoff-fast-report");
    let harness = fake_harness(&dir, &[]);
    let state = start(&dir, &harness);
    relay::handle_client_command(&state, prompt("pi-1")).await;
    relay::handle_client_command(
        &state,
        ClientCommand::HandoffRequest {
            session_id: "pi-1".into(),
            target: "terminal".into(),
        },
    )
    .await;
    // The killed child leaves the session `Exited`, the state a handoff respawn starts from.
    wait_until(|| {
        state.lock().unwrap().sessions.get("pi-1").map(|s| s.state) == Some(SessionState::Exited)
    })
    .await;
    let barrier = PreSpawnBarrier::default();
    state.lock().unwrap().post_spawn_barrier = Some(barrier.clone());

    let st = Arc::clone(&state);
    let resuming = tokio::spawn(async move { relay::handoff_to_ui(&st, "pi-1", true).await });
    barrier.reached.notified().await;
    let (generation, notices) = {
        let rt = Arc::clone(&state.lock().unwrap().runtime);
        let rt = rt.lock().unwrap();
        assert!(rt.is_live("pi-1"), "child respawned before the barrier");
        (rt.generation_of("pi-1").unwrap(), rt.notice_sender())
    };
    // The new child reports work before `handoff_to_ui` gets to mark it spawned.
    notices
        .send(RuntimeNotice::State {
            session_id: "pi-1".into(),
            generation,
            state: SessionState::Working,
        })
        .unwrap();
    wait_until(|| {
        state.lock().unwrap().sessions.get("pi-1").map(|s| s.state) == Some(SessionState::Working)
    })
    .await;

    barrier.release.notify_one();
    resuming.await.unwrap().unwrap();
    assert_eq!(
        state.lock().unwrap().sessions.get("pi-1").map(|s| s.state),
        Some(SessionState::Working),
        "the handoff respawn's spawned mark overwrote the child's own report"
    );
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}
