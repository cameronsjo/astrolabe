//! Live approval write-back, end to end in-process: a fake harness child, the relay core,
//! and `operator.sock` requests sent from this test process. The approver policy accepts
//! this test binary's own executable (`ApproverPolicy::exact_for_tests`), except where a
//! test checks the production policy refuses it.
#![cfg(target_os = "macos")]

use astrolabe_protocol::{
    ClientCommand, EgressRequest, EgressResponse, HarnessKind, HookResponse, OperatorRequest,
    OperatorResponse, SessionMode, ShownText, tool_input_sha256,
};
use astrolabe_relay::approvals::{ApprovalBinding, approval_response_frame, deny_response_frame};
use astrolabe_relay::peer_auth::{ApproverPolicy, PeerIdentity};
use astrolabe_relay::relay::{self, PreSpawnBarrier, RelayConfig, SharedRelay};
use astrolabe_relay::runtime::{HarnessBins, QueuedLine, SpawnPath};
use astrolabe_relay::sessions::{HarnessIdentity, SessionState, TrackedSession};
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn fixture_json(name: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(fixtures().join(name)).unwrap()).unwrap()
}

fn fixture_lines(name: &str) -> Vec<Value> {
    fs::read_to_string(fixtures().join(name))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn self_policy() -> ApproverPolicy {
    let me = std::env::current_exe().unwrap().canonicalize().unwrap();
    ApproverPolicy::exact_for_tests(vec![me])
}

struct Case {
    frames: Vec<Value>,
    mode: &'static str,
    session_id: &'static str,
    policy: ApproverPolicy,
    ttl: Option<Duration>,
    ticker: bool,
    prompt: String,
    /// For mode `stall`: seconds the child waits before reading stdin at all.
    stall_secs: u32,
    /// Extra stdin lines the child reads before printing its frames, so a test can change
    /// relay state first and then release the child with a line of its own.
    read_extra: usize,
    /// Lists Claude's questions as forms, as a relay beside an app with the card does.
    questions: bool,
    /// Warm Pi pool case: the relay keeps a warm child, and the session has a session file.
    warm: Option<Warm>,
}

#[derive(Clone, Copy)]
struct Warm {
    /// The warm child answers `switch_session` with a refusal.
    fail_switch: bool,
    /// The fake child's mode once the handshake is over (`serve` or `exit`).
    after: &'static str,
}

impl Case {
    fn claude(mode: &'static str) -> Self {
        Self {
            frames: fixture_lines("claude-can-use-tool.jsonl"),
            mode,
            session_id: "cc-1",
            policy: self_policy(),
            ttl: None,
            ticker: true,
            prompt: "hi".into(),
            stall_secs: 0,
            read_extra: 0,
            questions: false,
            warm: None,
        }
    }

    fn pi(name: &str, index: usize, session_id: &'static str) -> Self {
        Self {
            frames: vec![fixture_lines(name)[index].clone()],
            mode: "serve",
            session_id,
            policy: self_policy(),
            ttl: None,
            ticker: true,
            prompt: "hi".into(),
            stall_secs: 0,
            read_extra: 0,
            questions: false,
            warm: None,
        }
    }

    fn pi_warm(name: &str, index: usize, session_id: &'static str, warm: Warm) -> Self {
        Self {
            mode: "warm",
            warm: Some(warm),
            ..Self::pi(name, index, session_id)
        }
    }
}

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

/// A short per-test directory under /tmp: the operator socket path must stay under the
/// 104-byte sun_path limit, which a deep `temp_dir()` can exceed.
fn case_dir(name: &str) -> PathBuf {
    let n = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = PathBuf::from(format!("/tmp/astro-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("case"), name).unwrap();
    dir
}

struct Live {
    dir: PathBuf,
    state: SharedRelay,
    sock: PathBuf,
    stdin_log: PathBuf,
}

impl Live {
    async fn start(name: &str, case: Case) -> Self {
        let dir = case_dir(name);
        let frames = dir.join("frames.jsonl");
        let body: String = case.frames.iter().map(|f| format!("{f}\n")).collect();
        fs::write(&frames, body).unwrap();
        let stdin_log = dir.join("stdin.log");
        fs::write(&stdin_log, "").unwrap();
        // Claude gets the initialize frame and the prompt; Pi gets the prompt.
        let read_before = if case.mode == "stall" {
            0
        } else if case.session_id.starts_with("cc-") {
            2
        } else {
            1
        } + case.read_extra;
        let wrapper = dir.join("harness.sh");
        fs::write(
            &wrapper,
            format!(
                "#!/bin/bash\nexport FAKE_FRAMES='{}' FAKE_STDIN_LOG='{}' FAKE_MODE='{}' FAKE_READ_BEFORE='{}' FAKE_STALL_SECS='{}' FAKE_SWITCH_FAIL='{}' FAKE_AFTER='{}'\nexec '{}' \"$@\"\n",
                frames.display(),
                stdin_log.display(),
                case.mode,
                read_before,
                case.stall_secs,
                u8::from(case.warm.is_some_and(|w| w.fail_switch)),
                case.warm.map_or("serve", |w| w.after),
                fixtures().join("fake-harness.sh").canonicalize().unwrap().display()
            ),
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();

        let cwd_dir = if case.warm.is_some() {
            // Warm-pool tests pre-register the session, so respawn re-checks `check_folder`
            // (a shared `/tmp` with mode 1777 fails its ancestor check).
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
            let p = base.join(format!("astro-cwd-{}-{}", std::process::id(), name));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            p.canonicalize().unwrap()
        } else {
            dir.clone()
        };
        let handles = relay::start(RelayConfig {
            state_dir: dir.clone(),
            port: 0,
            approver_policy: case.policy,
            approval_ttl_override: case.ttl,
            harness_bins: HarnessBins {
                pi: wrapper.clone(),
                claude: wrapper.clone(),
                claude_config_dir: None,
            },
            default_cwd: cwd_dir.clone(),
            allowed_roots: if case.warm.is_some() {
                vec![cwd_dir.clone()]
            } else {
                Vec::new()
            },
            spawn_approval_ticker: case.ticker,
            warm_pi_pool: case.warm.is_some(),
            bind_session_sock: false,
        })
        .unwrap();
        let state = handles.state;
        state.lock().unwrap().question_cards = case.questions;
        if case.warm.is_some() {
            // A Terminal -> Rich UI handoff of a Pi session: the relay knows its session file.
            let session_file = cwd_dir.join("session.jsonl");
            fs::write(&session_file, "{\"type\":\"session\",\"version\":3}\n").unwrap();
            {
                let mut st = state.lock().unwrap();
                st.sessions.register(TrackedSession {
                    session_file: Some(session_file),
                    ..TrackedSession::new(case.session_id, HarnessKind::Pi, cwd_dir)
                });
                // Registered after start, so turn the pool on as a Pi row at start would.
                relay::want_warm_pi_pool(&st);
            }
            let st = Arc::clone(&state);
            wait_until(move || pool_warm_pid(&st).is_some()).await;
        }

        let sock = dir.join("op.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let accept_state = Arc::clone(&state);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let st = Arc::clone(&accept_state);
                tokio::spawn(async move {
                    let _ = relay::handle_operator_conn(stream, st).await;
                });
            }
        });

        relay::handle_client_command(
            &state,
            ClientCommand::PromptSend {
                session_id: case.session_id.into(),
                text: case.prompt,
                behavior: None,
            },
        )
        .await;

        Self {
            dir,
            state,
            sock,
            stdin_log,
        }
    }

    fn spawn_path(&self, session_id: &str) -> Option<SpawnPath> {
        let rt = Arc::clone(&self.state.lock().unwrap().runtime);
        let guard = rt.lock().unwrap();
        guard.spawn_path(session_id)
    }

    /// Every stdin line the fake child logged, parsed (the switch frame, prompt, answers).
    fn stdin_types(&self) -> Vec<String> {
        self.stdin_lines()
            .iter()
            .map(|v| v["type"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    fn pending_ids(&self) -> Vec<String> {
        let st = self.state.lock().unwrap();
        st.approvals
            .snapshot(1, 0, Instant::now())
            .needs_you
            .into_iter()
            .map(|i| i.id)
            .collect()
    }

    async fn wait_for_pending(&self, n: usize) -> Vec<String> {
        wait_until(|| self.pending_ids().len() == n).await;
        self.pending_ids()
    }

    async fn op(&self, req: OperatorRequest) -> OperatorResponse {
        let mut stream = UnixStream::connect(&self.sock).await.unwrap();
        let line = serde_json::to_string(&req).unwrap() + "\n";
        stream.write_all(line.as_bytes()).await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut out = String::new();
        reader.read_line(&mut out).await.unwrap();
        serde_json::from_str(out.trim()).unwrap()
    }

    /// What the herdr-app GUI would display for `id`, read from state.json: the raw title,
    /// detail, label of `option`, sessionId, harness, and kind (empty when not listed).
    fn shown_for(&self, id: &str, option: &str) -> ShownText {
        let snap = self.state_json();
        let item = snap["needsYou"]
            .as_array()
            .and_then(|items| items.iter().find(|i| i["id"] == id))
            .cloned()
            .unwrap_or(Value::Null);
        let label = item["options"]
            .as_array()
            .and_then(|opts| opts.iter().find(|o| o["id"] == option))
            .and_then(|o| o["label"].as_str())
            .unwrap_or_default();
        let field = |key: &str| item[key].as_str().unwrap_or_default().to_string();
        // As the GUI sends it: v3 with the folder when the item has one, else v2.
        let cwd = item["cwd"].as_str().map(str::to_string);
        ShownText {
            v: cwd.as_ref().map(|_| 3),
            cwd,
            title: field("title"),
            detail: field("detail"),
            option_label: label.into(),
            session_id: field("sessionId"),
            harness: field("harness"),
            kind: field("kind"),
        }
    }

    /// Approve the way the GUI does: with the text it displayed from state.json.
    async fn approve(&self, id: &str, option: &str) -> OperatorResponse {
        let shown = self.shown_for(id, option);
        self.op(approve_request(id, option, Some(shown))).await
    }

    fn refused_events(&self) -> Vec<Value> {
        let Ok(raw) = fs::read_to_string(self.dir.join("events.jsonl")) else {
            return Vec::new();
        };
        raw.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .map(|v| v["event"].clone())
            .filter(|e| e["type"] == "approval.refused")
            .collect()
    }

    fn stdin_lines(&self) -> Vec<Value> {
        fs::read_to_string(&self.stdin_log)
            .unwrap()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// Answer frames the relay wrote to the child (not the initialize request or prompt).
    fn answers(&self) -> Vec<Value> {
        self.stdin_lines()
            .into_iter()
            .filter(|v| v["type"] == "control_response" || v["type"] == "extension_ui_response")
            .collect()
    }

    fn resolved_events(&self) -> Vec<Value> {
        let Ok(raw) = fs::read_to_string(self.dir.join("events.jsonl")) else {
            return Vec::new();
        };
        raw.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .map(|v| v["event"].clone())
            .filter(|e| e["type"] == "approval.resolved")
            .collect()
    }

    fn state_json(&self) -> Value {
        // The relay writes state.json on its own thread: wait for the last change to land.
        assert!(relay::flush_writes(&self.state, Duration::from_secs(5)));
        serde_json::from_str(&fs::read_to_string(self.dir.join("state.json")).unwrap()).unwrap()
    }

    async fn finish(self) {
        relay::shutdown(&self.state).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn pool_warm_pid(state: &SharedRelay) -> Option<u32> {
    let rt = Arc::clone(&state.lock().unwrap().runtime);
    let guard = rt.lock().unwrap();
    guard.pool().warm_pid()
}

async fn wait_until(mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(Instant::now() < deadline, "condition not met within 5 s");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn approve_request(id: &str, option: &str, shown: Option<ShownText>) -> OperatorRequest {
    OperatorRequest::Approve {
        id: id.into(),
        option_id: option.into(),
        scope: None,
        shown,
    }
}

#[tokio::test]
async fn operator_allow_writes_the_allow_frame_and_records_it() {
    let live = Live::start("allow", Case::claude("serve")).await;
    let ids = live.wait_for_pending(1).await;
    assert!(
        ids[0].starts_with("apr_"),
        "relay-minted id, got {}",
        ids[0]
    );

    let resp = live.approve(&ids[0], "allow").await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| live.answers().len() == 1).await;

    let req = &fixture_lines("claude-can-use-tool.jsonl")[0];
    let mut want = fixture_json("claude-control-response-allow.json");
    want["response"]["response"]["updatedInput"] = req["request"]["input"].clone();
    assert_eq!(live.answers()[0], want);

    let events = live.resolved_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["id"], ids[0].as_str());
    assert_eq!(events[0]["decision"], "allow");
    assert_eq!(events[0]["resolvedBy"], "operator");
    assert_eq!(events[0]["sessionId"], "cc-1");
    assert_eq!(events[0]["harness"], "claude-code");
    assert_eq!(events[0]["peerPid"], std::process::id());
    assert_eq!(live.state_json()["pendingCount"], 0);
    let order: Vec<String> = fs::read_to_string(live.dir.join("events.jsonl"))
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["event"]["id"] == ids[0].as_str())
        .map(|v| v["event"]["type"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(order, ["approval.request", "approval.resolved"]);

    let again = live.approve(&ids[0], "allow").await;
    assert!(!again.ok, "an item resolves once");
    assert_eq!(live.answers().len(), 1);
    live.finish().await;
}

/// state.json's `sessions` entry follows the session: blocked while its approval waits,
/// working once it is answered, with the topic from its first prompt (cameronsjo/astrolabe#39).
#[tokio::test]
async fn state_json_shows_a_waiting_session_as_blocked_and_an_answered_one_as_working() {
    let live = Live::start("session-state", Case::claude("serve")).await;
    let ids = live.wait_for_pending(1).await;
    let entry = |live: &Live| live.state_json()["sessions"]["cc-1"].clone();
    assert_eq!(entry(&live)["state"], "blocked", "{}", entry(&live));
    assert_eq!(entry(&live)["topic"], "hi");
    assert!(entry(&live)["createdAtMs"].as_u64().unwrap() > 0);
    let resp = live.approve(&ids[0], "allow").await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| live.answers().len() == 1).await;
    assert_eq!(entry(&live)["state"], "working", "{}", entry(&live));
    live.finish().await;
}

#[tokio::test]
async fn a_claude_approval_carries_its_folder_and_last_lines() {
    let text = |t: &str| serde_json::json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":t}}});
    // Claude's stream-json shape: message_start nested in a stream_event.
    let start = serde_json::json!({"type":"stream_event","event":{"type":"message_start","message":{"role":"assistant"}}});
    let mut sub = text("a subagent's text\n");
    sub["parent_tool_use_id"] = serde_json::json!("toolu_1");
    let mut frames = vec![
        start.clone(),
        text("an older message\n"),
        start,
        text("Checking the build.\nThis \u{1b}[1mremoves\u{1b}[0m dist,\n"),
        sub,
        text("then rebuilds."),
    ];
    frames.extend(fixture_lines("claude-can-use-tool.jsonl"));
    let live = Live::start(
        "context",
        Case {
            frames,
            ..Case::claude("serve")
        },
    )
    .await;
    let ids = live.wait_for_pending(1).await;
    let snap = live.state_json();
    let item = snap["needsYou"]
        .as_array()
        .and_then(|items| items.iter().find(|i| i["id"] == ids[0].as_str()))
        .cloned()
        .unwrap();
    let cwd = live.dir.canonicalize().unwrap();
    assert_eq!(
        Path::new(item["cwd"].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        cwd
    );
    assert_eq!(
        item["lastLines"],
        serde_json::json!([
            "Checking the build.",
            "This removes dist,",
            "then rebuilds."
        ])
    );
    // Neither is part of what an Approve must echo.
    let resp = live.approve(&ids[0], "allow").await;
    assert!(resp.ok, "{resp:?}");
    live.finish().await;
}

#[tokio::test]
async fn a_v3_approve_must_show_the_items_folder() {
    let live = Live::start("shown-v3", Case::claude("serve")).await;
    let ids = live.wait_for_pending(1).await;
    let snap = live.state_json();
    assert_eq!(snap["shownVersions"], serde_json::json!([2, 3]));
    let cwd = snap["needsYou"][0]["cwd"].as_str().unwrap().to_string();
    let v3 = |cwd: &str| ShownText {
        v: Some(3),
        cwd: Some(cwd.into()),
        ..live.shown_for(&ids[0], "allow")
    };
    let wrong = live
        .op(approve_request(&ids[0], "allow", Some(v3("/somewhere/else"))))
        .await;
    assert!(!wrong.ok, "{wrong:?}");
    assert!(wrong.error.unwrap_or_default().contains("cwd"));
    assert_eq!(live.pending_ids(), ids, "a refused v3 approve leaves the item pending");
    let v2 = ShownText {
        v: None,
        cwd: None,
        ..live.shown_for(&ids[0], "allow")
    };
    let old = live.op(approve_request(&ids[0], "allow", Some(v2))).await;
    assert!(!old.ok, "{old:?}");
    assert!(old.error.unwrap_or_default().contains("shown_version"));
    let last = live.refused_events().pop().unwrap();
    assert_eq!((last["reason"].as_str(), last["field"].as_str()), (Some("shown_version"), Some("v")));
    assert_eq!(live.pending_ids(), ids, "v2 for an item with a folder leaves it pending");
    let resp = live.op(approve_request(&ids[0], "allow", Some(v3(&cwd)))).await;
    assert!(resp.ok, "{resp:?}");
    live.finish().await;
}

#[tokio::test]
async fn operator_deny_writes_the_deny_frame() {
    let live = Live::start("deny", Case::claude("serve")).await;
    let ids = live.wait_for_pending(1).await;
    let resp = live
        .op(OperatorRequest::Deny {
            id: ids[0].clone(),
            reason: None,
        })
        .await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| live.answers().len() == 1).await;
    assert_eq!(
        live.answers()[0],
        fixture_json("claude-control-response-deny.json")
    );
    let events = live.resolved_events();
    assert_eq!(
        (
            events[0]["decision"].as_str(),
            events[0]["resolvedBy"].as_str()
        ),
        (Some("deny"), Some("operator"))
    );
    assert_eq!(live.state_json()["pendingCount"], 0);
    live.finish().await;
}

#[tokio::test]
async fn a_deny_reason_reaches_claude_and_a_bad_one_is_refused() {
    let live = Live::start("deny-reason", Case::claude("serve")).await;
    let ids = live.wait_for_pending(1).await;
    assert_eq!(live.state_json()["denyReason"], true);
    let deny = |reason: &str| OperatorRequest::Deny {
        id: ids[0].clone(),
        reason: Some(reason.into()),
    };
    let bad = live.op(deny("no\u{1b}[2J")).await;
    assert!(!bad.ok, "{bad:?}");
    assert!(bad.error.unwrap_or_default().contains("deny_reason"));
    let refused = live.refused_events();
    assert_eq!(
        (refused[0]["reason"].as_str(), refused[0]["field"].as_str()),
        (Some("deny_reason"), Some("reason"))
    );
    assert_eq!(
        live.pending_ids(),
        ids,
        "a refused reason leaves the item pending"
    );
    let resp = live.op(deny("  use the test db  ")).await;
    assert!(resp.ok, "{resp:?}");
    assert_eq!(resp.data.as_ref().unwrap()["reasonDelivered"], true);
    wait_until(|| live.answers().len() == 1).await;
    let answer = &live.answers()[0];
    assert_eq!(answer["response"]["response"]["behavior"], "deny");
    assert_eq!(
        answer["response"]["response"]["message"],
        "Denied by the operator via Astrolabe. The operator's reason: use the test db"
    );
    live.finish().await;
}

#[tokio::test]
async fn unknown_option_is_refused_and_stays_pending() {
    let live = Live::start("badopt", Case::claude("serve")).await;
    let ids = live.wait_for_pending(1).await;
    // "once" was astrolabe-ctl's old default option; Claude's item does not list it, so
    // there is no label the approver could have displayed.
    let resp = live.approve(&ids[0], "once").await;
    assert!(!resp.ok, "{resp:?}");
    assert!(
        resp.error.as_ref().unwrap().contains("option_label"),
        "{resp:?}"
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(live.answers().is_empty());
    assert!(live.resolved_events().is_empty());
    assert_eq!(live.pending_ids(), ids);
    live.finish().await;
}

#[tokio::test]
async fn forged_or_missing_shown_text_is_refused_and_a_correct_approve_still_resolves() {
    let live = Live::start("shown", Case::claude("serve")).await;
    let ids = live.wait_for_pending(1).await;
    let real = live.shown_for(&ids[0], "allow");
    assert!(
        !real.title.is_empty() && !real.detail.is_empty(),
        "{real:?}"
    );
    assert_eq!(
        (
            real.session_id.as_str(),
            real.harness.as_str(),
            real.kind.as_str()
        ),
        ("cc-1", "claude-code", "tool"),
        "state.json carries the fields the card binds"
    );

    // A forged card: harmless detail over the real pending id.
    let mut forged = real.clone();
    forged.detail = "ls".into();
    let resp = live
        .op(approve_request(&ids[0], "allow", Some(forged)))
        .await;
    assert!(!resp.ok, "{resp:?}");
    assert!(
        resp.error.as_ref().unwrap().contains("\"detail\""),
        "{resp:?}"
    );

    let mut wrong_label = real.clone();
    wrong_label.option_label = "Deny".into();
    let resp = live
        .op(approve_request(&ids[0], "allow", Some(wrong_label)))
        .await;
    assert!(!resp.ok, "{resp:?}");
    assert!(
        resp.error.as_ref().unwrap().contains("option_label"),
        "{resp:?}"
    );

    // A forged card: the real text, attributed to another session.
    let mut other_session = real.clone();
    other_session.session_id = "cc-2".into();
    let resp = live
        .op(approve_request(&ids[0], "allow", Some(other_session)))
        .await;
    assert!(!resp.ok, "{resp:?}");
    assert!(
        resp.error.as_ref().unwrap().contains("\"session_id\""),
        "{resp:?}"
    );

    let resp = live.op(approve_request(&ids[0], "allow", None)).await;
    assert!(!resp.ok, "{resp:?}");
    assert!(
        resp.error.as_ref().unwrap().contains("shown_missing"),
        "{resp:?}"
    );

    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        live.answers().is_empty(),
        "a refused approve must write nothing"
    );
    assert!(
        live.resolved_events().is_empty(),
        "a refused approve resolves nothing"
    );
    assert_eq!(live.pending_ids(), ids, "the item stays pending");
    assert_eq!(live.state_json()["pendingCount"], 1);
    let refused = live.refused_events();
    let summary: Vec<(String, String)> = refused
        .iter()
        .map(|e| {
            assert_eq!(e["id"], ids[0].as_str());
            assert_eq!(e["peerPid"], std::process::id());
            (
                e["reason"].as_str().unwrap().to_string(),
                e["field"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("shown_mismatch".to_string(), "detail".to_string()),
            ("shown_mismatch".to_string(), "option_label".to_string()),
            ("shown_mismatch".to_string(), "session_id".to_string()),
            ("shown_missing".to_string(), "shown".to_string()),
        ]
    );

    // The genuine card still resolves the same item.
    let resp = live.op(approve_request(&ids[0], "allow", Some(real))).await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| live.answers().len() == 1).await;
    assert_eq!(
        live.answers()[0]["response"]["response"]["behavior"],
        "allow"
    );
    assert_eq!(live.resolved_events().len(), 1);
    live.finish().await;
}

#[tokio::test]
async fn expiry_denies_without_operator_traffic_and_a_late_approve_writes_nothing() {
    let mut case = Case::claude("serve");
    case.ttl = Some(Duration::from_millis(200));
    let live = Live::start("expiry", case).await;
    let ids = live.wait_for_pending(1).await;

    wait_until(|| live.resolved_events().len() == 1).await;
    let events = live.resolved_events();
    assert_eq!(events[0]["resolvedBy"], "timeout");
    assert_eq!(events[0]["decision"], "deny");
    assert!(events[0].get("peerPid").is_none());
    wait_until(|| live.answers().len() == 1).await;
    assert_eq!(
        live.answers()[0],
        fixture_json("claude-control-response-deny.json")
    );
    assert_eq!(live.state_json()["pendingCount"], 0);

    let before = fs::read(&live.stdin_log).unwrap();
    let late = live.approve(&ids[0], "allow").await;
    assert!(!late.ok, "{late:?}");
    assert!(
        late.error
            .unwrap()
            .contains("not found or already resolved")
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        fs::read(&live.stdin_log).unwrap(),
        before,
        "late approve must write nothing"
    );
    assert_eq!(live.resolved_events().len(), 1);
    live.finish().await;
}

#[tokio::test]
async fn approve_on_an_expired_but_unswept_item_writes_nothing() {
    // No ticker: the item sits expired and unswept, so only claim()'s own expiry check
    // stands between a late approve and the child.
    let mut case = Case::claude("serve");
    case.ttl = Some(Duration::from_millis(50));
    case.ticker = false;
    let live = Live::start("unswept", case).await;
    let ids = live.wait_for_pending(1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    let resp = live.approve(&ids[0], "allow").await;
    assert!(!resp.ok, "{resp:?}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(live.answers().is_empty(), "late approve must write nothing");
    assert_eq!(
        live.pending_ids(),
        ids,
        "the sweep, not the approve, removes it"
    );

    relay::approval_tick(&live.state).await;
    let events = live.resolved_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["resolvedBy"], "timeout");
    wait_until(|| live.answers().len() == 1).await;
    assert_eq!(
        live.answers()[0]["response"]["response"]["behavior"],
        "deny"
    );
    live.finish().await;
}

#[tokio::test]
async fn child_exit_records_child_exit_and_writes_nothing() {
    let live = Live::start("exit", Case::claude("exit")).await;
    wait_until(|| live.resolved_events().len() == 1).await;
    let events = live.resolved_events();
    assert_eq!(events[0]["resolvedBy"], "child_exit");
    assert_eq!(events[0]["decision"], "deny");
    assert!(live.answers().is_empty());
    assert!(live.pending_ids().is_empty());
    assert_eq!(live.state_json()["pendingCount"], 0);
    live.finish().await;
}

fn question_case() -> Case {
    Case {
        frames: fixture_lines("claude-ask-user-question.jsonl"),
        questions: true,
        ..Case::claude("serve")
    }
}

fn answer(id: &str, answers: Value) -> OperatorRequest {
    OperatorRequest::AnswerForm {
        id: id.into(),
        value: serde_json::json!({ "answers": answers }),
    }
}

impl Live {
    async fn wait_for_form(&self) -> Value {
        wait_until(|| self.state_json()["forms"].as_array().is_some_and(|f| f.len() == 1)).await;
        self.state_json()["forms"][0].clone()
    }
}

#[tokio::test]
async fn a_question_is_listed_with_its_choices_and_the_answer_reaches_claude() {
    let live = Live::start("ask", question_case()).await;
    let form = live.wait_for_form().await;
    let snap = live.state_json();
    assert_eq!(snap["needsYou"], serde_json::json!([]), "not an approval too");
    assert_eq!(snap["sessions"]["cc-1"]["state"], "blocked");
    assert_eq!(form["inputKind"], "question");
    assert_eq!(form["title"], "Where should the notes live?");
    assert_eq!(form["questions"][0]["header"], "Storage");
    assert_eq!(form["questions"][0]["multiSelect"], false);
    assert_eq!(form["questions"][0]["options"][1]["label"], "In a database");
    assert!(form["remainingAwakeMs"].as_u64().is_some_and(|ms| ms > 3_000_000));
    assert!(form["cwd"].is_string());
    let id = form["id"].as_str().unwrap();

    // Refused, and still waiting: other words, an unlisted choice, or an Approve.
    for (bad, code) in [
        (serde_json::json!([{ "question": "Another?", "choices": ["In a database"] }]), "stale_card"),
        (serde_json::json!([{ "question": "Where should the notes live?", "choices": ["allow"] }]), "stale_card"),
        (serde_json::json!([{ "question": "Where should the notes live?", "text": "a\u{202e}b" }]), "bad_reason"),
    ] {
        let resp = live.op(answer(id, bad)).await;
        assert_eq!(resp.code.as_deref(), Some(code), "{resp:?}");
    }
    let shown = ShownText {
        v: Some(3),
        cwd: form["cwd"].as_str().map(str::to_string),
        title: form["title"].as_str().unwrap().into(),
        detail: String::new(),
        option_label: "Allow once".into(),
        session_id: "cc-1".into(),
        harness: "claude-code".into(),
        kind: "tool".into(),
    };
    let resp = live.op(approve_request(id, "allow", Some(shown))).await;
    assert_eq!(resp.code.as_deref(), Some("stale_card"), "{resp:?}");
    assert_eq!(live.refused_events()[3]["field"], "option_label");
    assert_eq!(live.refused_events().len(), 4);
    assert!(live.answers().is_empty());

    let picked = serde_json::json!([{ "question": "Where should the notes live?", "choices": ["In a database"] }]);
    let resp = live.op(answer(id, picked.clone())).await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| live.answers().len() == 1).await;
    // The fixture's agent filled in `answers` itself: that never goes back as the person's.
    let asked = &fixture_lines("claude-ask-user-question.jsonl")[0]["request"]["input"];
    assert_eq!(asked["answers"], serde_json::json!({ "Where should the notes live?": "In a file" }));
    let mut input = serde_json::json!({ "questions": asked["questions"] });
    input["answers"] = serde_json::json!({ "Where should the notes live?": "In a database" });
    let sent = &live.answers()[0]["response"];
    assert_eq!(sent["request_id"], fixture_lines("claude-ask-user-question.jsonl")[0]["request_id"]);
    assert_eq!(sent["response"], serde_json::json!({ "behavior": "allow", "updatedInput": input }));
    assert_eq!(live.resolved_events()[0]["decision"], "allow");
    assert_eq!(live.state_json()["forms"], serde_json::json!([]));

    // Once answered, a second click finds nothing.
    let resp = live.op(answer(id, picked)).await;
    assert_eq!(resp.code.as_deref(), Some("gone"));
    live.finish().await;
}

#[tokio::test]
async fn a_skipped_or_expired_question_tells_claude_to_use_its_judgment() {
    for (name, ttl) in [("ask-skip", None), ("ask-late", Some(Duration::from_millis(80)))] {
        let live = Live::start(name, Case { ttl, ..question_case() }).await;
        if ttl.is_none() {
            let form = live.wait_for_form().await;
            let id = form["id"].as_str().unwrap().to_string();
            let resp = live.op(OperatorRequest::Deny { id, reason: None }).await;
            assert!(resp.ok, "{resp:?}");
        }
        wait_until(|| live.answers().len() == 1).await;
        let sent = live.answers()[0]["response"]["response"].clone();
        assert_eq!(sent["behavior"], "deny", "{name}");
        assert_eq!(sent["message"], astrolabe_relay::questions::NO_ANSWER_MESSAGE);
        live.finish().await;
    }
}

#[tokio::test]
async fn an_answer_needs_the_app_and_a_question() {
    // Another program can't answer for the person.
    let case = Case { policy: ApproverPolicy::exact_for_tests(vec!["/usr/bin/true".into()]), ..question_case() };
    let live = Live::start("ask-peer", case).await;
    let form = live.wait_for_form().await;
    let picked = serde_json::json!([{ "question": "Where should the notes live?", "choices": ["In a database"] }]);
    let resp = live.op(answer(form["id"].as_str().unwrap(), picked)).await;
    assert_eq!(resp.code.as_deref(), Some("not_allowed"));
    assert!(live.answers().is_empty());
    live.finish().await;

    // An approval is not a question: an answer never allows it.
    let live = Live::start("ask-appr", Case::claude("serve")).await;
    let ids = live.wait_for_pending(1).await;
    for sent in [serde_json::json!([]), serde_json::json!([{ "question": "Allow ExitPlanMode?", "choices": ["Allow once"] }])] {
        let resp = live.op(answer(&ids[0], sent)).await;
        assert_eq!(resp.code.as_deref(), Some("stale_card"));
    }
    assert!(live.refused_events().iter().all(|e| e["field"] == "id"));
    assert_eq!(live.pending_ids(), ids);
    live.finish().await;

    // With no card in the app, a question is an approval that can be turned down.
    let live = Live::start("ask-off", Case { questions: false, ..question_case() }).await;
    let ids = live.wait_for_pending(1).await;
    assert_eq!(live.state_json()["needsYou"][0]["title"], "Allow AskUserQuestion?");
    let resp = live.approve(&ids[0], "allow").await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| live.answers().len() == 1).await;
    let sent = &live.answers()[0]["response"]["response"]["updatedInput"];
    assert!(sent["questions"].is_array() && sent["answers"].is_null(), "{sent}");
    live.finish().await;
}

#[tokio::test]
async fn a_question_ends_with_its_session_or_when_claude_withdraws_it() {
    let picked = serde_json::json!([{ "question": "Where should the notes live?", "choices": ["In a database"] }]);

    // Handed off to a terminal: no answer goes through.
    let live = Live::start("ask-term", question_case()).await;
    let form = live.wait_for_form().await;
    assert!(live.state.lock().unwrap().sessions.mark_terminal("cc-1"));
    let resp = live.op(answer(form["id"].as_str().unwrap(), picked.clone())).await;
    assert_eq!(resp.code.as_deref(), Some("in_terminal"), "{resp:?}");
    assert!(live.answers().is_empty());
    live.finish().await;

    // A reason sent with a skip leads, in place of "use your judgment".
    let live = Live::start("ask-why", question_case()).await;
    let form = live.wait_for_form().await;
    let id = form["id"].as_str().unwrap().to_string();
    assert!(live.op(OperatorRequest::Deny { id, reason: Some("stop here".into()) }).await.ok);
    wait_until(|| live.answers().len() == 1).await;
    let sent = live.answers()[0]["response"]["response"]["message"].clone();
    assert_eq!(sent, "The person did not answer. They said: stop here");
    live.finish().await;

    let mut case = question_case();
    let id = case.frames[0]["request_id"].clone();
    case.frames.push(serde_json::json!({ "type": "control_cancel_request", "request_id": id }));
    let live = Live::start("ask-cancel", case).await;
    wait_until(|| live.resolved_events().len() == 1).await;
    assert_eq!(live.resolved_events()[0]["resolvedBy"], "requester_gone");
    assert_eq!(live.state_json()["forms"], serde_json::json!([]));
    live.finish().await;

    let live = Live::start("ask-exit", Case { mode: "exit", ..question_case() }).await;
    wait_until(|| live.resolved_events().len() == 1).await;
    assert_eq!(live.resolved_events()[0]["resolvedBy"], "child_exit");
    live.finish().await;
}

#[tokio::test]
async fn a_request_claude_withdraws_leaves_the_list_unanswered() {
    let mut case = Case::claude("serve");
    let req = case.frames[0].clone();
    let mut other = req.clone();
    other["request_id"] = "req-other".into();
    let cancel = |id: &Value| serde_json::json!({ "type": "control_cancel_request", "request_id": id });
    case.frames = vec![
        req.clone(),
        other,
        cancel(&"req-unknown".into()),
        cancel(&req["request_id"]),
    ];
    let live = Live::start("withdrawn", case).await;
    wait_until(|| live.resolved_events().len() == 1).await;
    let events = live.resolved_events();
    assert_eq!(events[0]["resolvedBy"], "requester_gone");
    assert_eq!(events[0]["decision"], "none");
    let left = live.pending_ids();
    assert_eq!(left.len(), 1, "only the withdrawn one goes");
    assert_ne!(events[0]["id"], left[0]);
    assert!(live.answers().is_empty(), "nothing is written for it");
    // An answer sent after it was withdrawn finds nothing.
    let gone = events[0]["id"].as_str().unwrap();
    let late = live.op(OperatorRequest::Deny { id: gone.into(), reason: None }).await;
    assert_eq!(late.code.as_deref(), Some("gone"));
    live.finish().await;
}

#[tokio::test]
async fn write_failure_is_reported_and_recorded_as_deny() {
    let live = Live::start("wfail", Case::claude("close-stdin")).await;
    let ids = live.wait_for_pending(1).await;
    let resp = live.approve(&ids[0], "allow").await;
    assert!(!resp.ok, "{resp:?}");
    assert_eq!(resp.data.as_ref().unwrap()["resolvedBy"], "write_failed");
    let events = live.resolved_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["resolvedBy"], "write_failed");
    assert_eq!(events[0]["decision"], "deny");
    // The operator's choice is recorded, but a deny never records a scope.
    assert_eq!(events[0]["optionId"], "allow", "{}", events[0]);
    assert_eq!(events[0]["scope"], Value::Null, "{}", events[0]);
    assert_eq!(live.state_json()["pendingCount"], 0);
    live.finish().await;
}

#[tokio::test]
async fn allow_that_misses_its_ack_deadline_is_never_written() {
    // The child reads nothing for 3 s and the prompt is far larger than a pipe buffer, so
    // the writer blocks on it and the allow frame queued behind it misses the 2 s ack
    // deadline. It is recorded write_failed (deny) and must never reach the child later.
    let mut case = Case::claude("stall");
    case.stall_secs = 3;
    case.prompt = "x".repeat(512 * 1024);
    let live = Live::start("stall", case).await;
    let ids = live.wait_for_pending(1).await;

    let resp = live.approve(&ids[0], "allow").await;
    assert!(!resp.ok, "{resp:?}");
    assert_eq!(resp.data.as_ref().unwrap()["resolvedBy"], "write_failed");
    assert!(
        resp.error.as_ref().unwrap().contains("never written"),
        "{resp:?}"
    );
    let events = live.resolved_events();
    assert_eq!(events.len(), 1);
    assert_eq!(
        (
            events[0]["decision"].as_str(),
            events[0]["resolvedBy"].as_str()
        ),
        (Some("deny"), Some("write_failed"))
    );

    // Once the child starts reading it drains the prompt; the cancelled allow is skipped.
    wait_until(|| live.stdin_lines().iter().any(|v| v["type"] == "user")).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        live.answers().is_empty(),
        "a frame recorded as undelivered was written: {:?}",
        live.answers()
    );
    live.finish().await;
}

#[tokio::test]
async fn an_approve_cancelled_mid_ack_at_shutdown_is_recorded_once() {
    // The child reads nothing for 3 s behind a prompt larger than a pipe buffer, so the
    // allow frame waits on its ack. Shutdown aborts the operator's task mid-wait (as
    // `ConnTasks::finish` does): the claimed item must still get one resolution.
    let mut case = Case::claude("stall");
    case.stall_secs = 3;
    case.prompt = "x".repeat(512 * 1024);
    let live = Live::start("cancel", case).await;
    let ids = live.wait_for_pending(1).await;
    let req = approve_request(&ids[0], "allow", Some(live.shown_for(&ids[0], "allow")));
    let me = PeerIdentity {
        pid: std::process::id(),
        exe: std::env::current_exe().unwrap().canonicalize().unwrap(),
    };
    let state = Arc::clone(&live.state);
    let task = tokio::spawn(async move {
        relay::handle_operator_request(&state, me.pid, Ok(me), req).await
    });
    wait_until(|| live.pending_ids().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!task.is_finished(), "the ack wait should still be running");
    task.abort();
    let _ = task.await;
    relay::shutdown(&live.state).await;
    let events = live.resolved_events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["id"], ids[0].as_str());
    assert_eq!(
        (
            events[0]["decision"].as_str(),
            events[0]["resolvedBy"].as_str()
        ),
        (Some("deny"), Some("child_exit"))
    );
    live.finish().await;
}

#[tokio::test]
async fn shutdown_resolves_pending_approvals_as_child_exit() {
    let live = Live::start("shutdown", Case::claude("serve")).await;
    let ids = live.wait_for_pending(1).await;
    let killed = relay::shutdown(&live.state).await;
    assert_eq!(killed, 1);
    let events = live.resolved_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["id"], ids[0].as_str());
    assert_eq!(
        (
            events[0]["decision"].as_str(),
            events[0]["resolvedBy"].as_str()
        ),
        (Some("deny"), Some("child_exit"))
    );
    assert!(live.pending_ids().is_empty());
    assert_eq!(live.state_json()["pendingCount"], 0);
    live.finish().await;
}

const HID2: &str = "1c2d3e4f-5a6b-4c7d-8e9f-0a1b2c3d4e5f";

fn session_is_live(state: &SharedRelay, session_id: &str) -> bool {
    let rt = Arc::clone(&state.lock().unwrap().runtime);
    rt.lock().unwrap().is_live(session_id)
}

/// True when `events.jsonl` in `dir` records a refused command for `session_id`.
fn terminal_refusal_logged(dir: &Path, session_id: &str) -> bool {
    fs::read_to_string(dir.join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .any(|v| {
            v["event"]["type"] == "turn.delta"
                && v["event"]["messageId"] == "relay-session-in-terminal"
                && v["event"]["sessionId"] == session_id
        })
}

/// A prompt that passed the first terminal-mode check and is between planning and spawning
/// when an operator handoff runs: the barrier holds it in exactly that window.
#[tokio::test]
async fn a_prompt_racing_an_operator_handoff_spawns_nothing() {
    let live = Live::start("race", Case::claude("serve")).await;
    let barrier = PreSpawnBarrier::default();
    live.state.lock().unwrap().pre_spawn_barrier = Some(barrier.clone());

    let st = Arc::clone(&live.state);
    let prompt = tokio::spawn(async move {
        relay::handle_client_command(
            &st,
            ClientCommand::PromptSend {
                session_id: "cc-2".into(),
                text: "hi".into(),
                behavior: None,
            },
        )
        .await;
    });
    barrier.reached.notified().await;
    // The prompt has registered cc-2 and planned its spawn; hand it off now.
    live.state.lock().unwrap().sessions.set_identity(
        "cc-2",
        HarnessIdentity {
            harness_session_id: Some(HID2.into()),
            ..Default::default()
        },
    );
    relay::handoff_to_terminal(&live.state, "cc-2", None)
        .await
        .unwrap();
    barrier.release.notify_one();
    prompt.await.unwrap();

    assert!(
        !session_is_live(&live.state, "cc-2"),
        "a child was spawned for a session already handed off"
    );
    assert!(terminal_refusal_logged(&live.dir, "cc-2"));
    live.finish().await;
}

/// A child still running for a session in terminal mode is answered with a deny at once, not
/// left waiting on an approval nobody can give.
#[tokio::test]
async fn an_approval_request_from_a_terminal_session_is_denied_at_once() {
    let mut case = Case::claude("serve");
    case.read_extra = 1;
    let live = Live::start("term-deny", case).await;
    // The child has read the initialize frame and the prompt, and waits for one more line
    // before it asks for approval.
    wait_until(|| live.stdin_lines().len() == 2).await;
    assert!(live.state.lock().unwrap().sessions.mark_terminal("cc-1"));
    let writer = {
        let rt = Arc::clone(&live.state.lock().unwrap().runtime);
        let rt = rt.lock().unwrap();
        let generation = rt.generation_of("cc-1").unwrap();
        rt.writer_for("cc-1", generation).unwrap()
    };
    writer
        .send(QueuedLine::fire_and_forget("{\"type\":\"noop\"}".into()))
        .unwrap();

    wait_until(|| live.answers().len() == 1).await;
    assert_eq!(
        live.answers()[0],
        fixture_json("claude-control-response-deny.json")
    );
    assert!(live.pending_ids().is_empty(), "nothing was queued for the GUI");
    live.finish().await;
}

/// Once shutdown has begun, a child's approval request is denied at once and never queued,
/// so nothing lands after shutdown's drain and outlives the final `state.json` unresolved.
#[tokio::test]
async fn an_approval_request_during_shutdown_is_denied_at_once() {
    let mut case = Case::claude("serve");
    case.read_extra = 1;
    let live = Live::start("stop-deny", case).await;
    wait_until(|| live.stdin_lines().len() == 2).await;
    live.state.lock().unwrap().stopping = true;
    let writer = {
        let rt = Arc::clone(&live.state.lock().unwrap().runtime);
        let rt = rt.lock().unwrap();
        let generation = rt.generation_of("cc-1").unwrap();
        rt.writer_for("cc-1", generation).unwrap()
    };
    writer
        .send(QueuedLine::fire_and_forget("{\"type\":\"noop\"}".into()))
        .unwrap();

    wait_until(|| live.answers().len() == 1).await;
    assert_eq!(
        live.answers()[0],
        fixture_json("claude-control-response-deny.json")
    );
    assert!(live.pending_ids().is_empty(), "nothing was queued for the GUI");
    live.finish().await;
}

/// The handoff gap: the session is already marked terminal, but its pending item has not been
/// drained yet. An Approve there is refused and writes nothing.
#[tokio::test]
async fn approve_for_a_session_in_terminal_mode_is_refused() {
    let live = Live::start("term-approve", Case::claude("serve")).await;
    let ids = live.wait_for_pending(1).await;
    assert!(live.state.lock().unwrap().sessions.mark_terminal("cc-1"));

    let resp = live.approve(&ids[0], "allow").await;
    assert!(!resp.ok, "{resp:?}");
    assert!(
        resp.error.as_deref().unwrap_or_default().contains("session_in_terminal"),
        "{resp:?}"
    );
    // An Approve that went through awaits the child's ack before it answers, so an allow
    // would already be in the log here.
    assert!(live.answers().is_empty(), "an allow reached the child");
    assert!(live.resolved_events().is_empty());
    let refused = live.refused_events();
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0]["reason"], "session_in_terminal");
    live.finish().await;
}

/// The operator `handoff to-terminal` path (`operator.sock` refuses this test process as
/// the relay's own pid, so the handler's function is called directly).
#[tokio::test]
async fn operator_handoff_to_terminal_kills_the_child_and_refuses_later_prompts() {
    const HID: &str = "0b9e1c7a-4d2f-4e8a-9c3b-5f6a7d8e9f01";
    let live = Live::start("handoff", Case::claude("serve")).await;
    let ids = live.wait_for_pending(1).await;
    live.state.lock().unwrap().sessions.set_identity(
        "cc-1",
        HarnessIdentity {
            harness_session_id: Some(HID.into()),
            ..Default::default()
        },
    );
    let is_live = |state: &SharedRelay| {
        let rt = Arc::clone(&state.lock().unwrap().runtime);
        rt.lock().unwrap().is_live("cc-1")
    };
    assert!(is_live(&live.state));

    let spec = relay::handoff_to_terminal(&live.state, "cc-1", None)
        .await
        .unwrap();
    assert_eq!(spec.argv, vec!["claude", "--resume", HID]);
    assert!(!is_live(&live.state), "the relay's child is gone");
    let events = live.resolved_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["id"], ids[0].as_str());
    assert_eq!(
        (
            events[0]["decision"].as_str(),
            events[0]["resolvedBy"].as_str()
        ),
        (Some("deny"), Some("child_exit"))
    );
    assert!(live.pending_ids().is_empty());

    // A later prompt starts no child and says why.
    relay::handle_client_command(
        &live.state,
        ClientCommand::PromptSend {
            session_id: "cc-1".into(),
            text: "again".into(),
            behavior: None,
        },
    )
    .await;
    assert!(!is_live(&live.state), "a handed-off session was respawned");
    let raw = fs::read_to_string(live.dir.join("events.jsonl")).unwrap();
    assert!(
        raw.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .any(|v| v["event"]["type"] == "turn.delta"
                && v["event"]["messageId"] == "relay-session-in-terminal"),
        "no refusal event in events.jsonl"
    );
    {
        let st = live.state.lock().unwrap();
        let s = st.sessions.get("cc-1").unwrap();
        assert_eq!(s.mode, SessionMode::Terminal);
        assert_eq!(s.state, SessionState::Exited);
    }
    live.finish().await;
}

#[tokio::test]
async fn duplicate_harness_request_id_is_refused() {
    let mut case = Case::claude("serve");
    let req = case.frames[0].clone();
    let mut other = req.clone();
    other["request_id"] = "req-other".into();
    case.frames = vec![req.clone(), req, other];
    let live = Live::start("dup", case).await;
    // The third frame (a different request id) is queued only after the duplicate was
    // handled, so two pending items means the duplicate was refused, not still in flight.
    let ids = live.wait_for_pending(2).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(live.pending_ids(), ids);
    assert_eq!(live.state_json()["pendingCount"], 2);
    live.finish().await;
}

#[tokio::test]
async fn production_policy_refuses_a_non_gui_peer_and_writes_nothing() {
    let mut case = Case::claude("serve");
    case.policy = ApproverPolicy::herdr_gui();
    let live = Live::start("refuse", case).await;
    let ids = live.wait_for_pending(1).await;

    let resp = live.approve(&ids[0], "allow").await;
    assert!(!resp.ok, "{resp:?}");
    assert!(
        resp.error.as_ref().unwrap().contains("herdr-app GUI"),
        "{resp:?}"
    );
    let resp = live
        .op(OperatorRequest::Deny {
            id: ids[0].clone(),
            reason: None,
        })
        .await;
    assert!(!resp.ok, "{resp:?}");

    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        live.answers().is_empty(),
        "refused peer must not reach the child"
    );
    assert!(live.resolved_events().is_empty());
    assert_eq!(
        live.pending_ids(),
        ids,
        "item stays pending for the real approver"
    );
    live.finish().await;
}

#[tokio::test]
async fn pi_select_allow_answers_with_the_chosen_value() {
    let live = Live::start("pisel", Case::pi("pi-select.jsonl", 0, "pi-1")).await;
    let ids = live.wait_for_pending(1).await;
    // The relay mints opt-N ids for Pi's choices; opt-1 is the fixture's "beta".
    let resp = live.approve(&ids[0], "opt-1").await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| live.answers().len() == 1).await;
    assert_eq!(
        live.answers()[0],
        fixture_json("pi-response-select-value.json")
    );
    live.finish().await;
}

#[tokio::test]
async fn pi_confirm_cancel_option_denies() {
    let live = Live::start("picancel", Case::pi("pi-confirm.jsonl", 0, "pi-2")).await;
    let ids = live.wait_for_pending(1).await;
    // needs-you sends Pi's "cancel" button as an Approve.
    let resp = live.approve(&ids[0], "cancel").await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| live.answers().len() == 1).await;
    let mut want = fixture_json("pi-response-confirm-false.json");
    want["id"] = fixture_lines("pi-confirm.jsonl")[0]["id"].clone();
    assert_eq!(live.answers()[0], want);
    live.finish().await;
}

#[tokio::test]
async fn an_approve_after_pis_dialog_timeout_is_never_written() {
    // Pi gives up after 50 ms; the approval stays claimable for the 250 ms TTL floor. An
    // approve in that gap must queue nothing, or Pi could get an allow it already dropped.
    let mut case = Case::pi("pi-confirm.jsonl", 0, "pi-3");
    case.frames[0]["timeout"] = 50.into();
    let live = Live::start("pilate", case).await;
    let ids = live.wait_for_pending(1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    let resp = live.approve(&ids[0], "confirm").await;
    assert!(!resp.ok, "{resp:?}");
    assert_eq!(resp.data.as_ref().unwrap()["resolvedBy"], "write_failed");
    assert!(
        resp.error.as_ref().unwrap().contains("already timed out"),
        "{resp:?}"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        live.answers().is_empty(),
        "an answer past Pi's timeout was written: {:?}",
        live.answers()
    );
    live.finish().await;
}

async fn egress_round_trip(live: &Live, answer: Option<&str>) -> EgressResponse {
    let (client, server) = UnixStream::pair().unwrap();
    tokio::spawn(relay::handle_egress_conn(server, Arc::clone(&live.state)));
    let req = EgressRequest {
        req_id: "r-1".into(),
        session_id: "ses_e".into(),
        space_id: "s1".into(),
        hostname: "registry.npmjs.org".into(),
        port: 443,
        process: "npm".into(),
        thread_child: false,
    };
    let (read_half, mut write_half) = client.into_split();
    write_half
        .write_all((serde_json::to_string(&req).unwrap() + "\n").as_bytes())
        .await
        .unwrap();
    let ids = live.wait_for_pending(1).await;
    assert!(ids[0].starts_with("eg_"), "{ids:?}");
    if let Some(option) = answer {
        let resp = live.approve(&ids[0], option).await;
        assert!(resp.ok, "{resp:?}");
    }
    let mut out = String::new();
    BufReader::new(read_half).read_line(&mut out).await.unwrap();
    serde_json::from_str(out.trim()).unwrap()
}

#[tokio::test]
async fn egress_allow_uses_the_option_scope_and_expiry_denies() {
    let mut case = Case::claude("serve");
    case.frames = Vec::new();
    let live = Live::start("egress", case).await;
    // The requester is this test process, not a relay child: the ask is unattributed and
    // offers `once` and `deny` only (a session-scope allow is tested in network_live.rs).
    let resp = egress_round_trip(&live, Some("once")).await;
    assert_eq!(resp.decision, "allow");
    assert_eq!(resp.req_id, "r-1");
    assert_eq!(serde_json::to_value(resp.scope).unwrap(), "once");
    live.finish().await;

    let mut case = Case::claude("serve");
    case.frames = Vec::new();
    case.ttl = Some(Duration::from_millis(200));
    let live = Live::start("egressexp", case).await;
    let resp = egress_round_trip(&live, None).await;
    assert_eq!(resp.decision, "deny");
    wait_until(|| live.resolved_events().len() == 1).await;
    assert_eq!(live.resolved_events()[0]["resolvedBy"], "timeout");
    live.finish().await;
}

/// A hook request as `astrolabe-hook claude` sends it. Returns the connection's halves.
async fn hook_ask(
    live: &Live,
    tool: &str,
) -> (
    BufReader<tokio::net::unix::OwnedReadHalf>,
    tokio::net::unix::OwnedWriteHalf,
) {
    let (client, server) = UnixStream::pair().unwrap();
    tokio::spawn(relay::handle_hook_conn(server, Arc::clone(&live.state)));
    let req = serde_json::json!({
        "reqId": "h-1",
        "harness": "claude",
        "toolName": tool,
        "toolInput": {"command": "touch probe", "description": "make a file"},
        "cwd": "/w",
        "agentSessionId": "7c80",
        "terminalClaim": "t1",
        "transcriptTail": ["Making the file now."]
    });
    let (read_half, mut write_half) = client.into_split();
    write_half
        .write_all((req.to_string() + "\n").as_bytes())
        .await
        .unwrap();
    (BufReader::new(read_half), write_half)
}

async fn hook_answer(reader: &mut BufReader<tokio::net::unix::OwnedReadHalf>) -> HookResponse {
    let mut out = String::new();
    reader.read_line(&mut out).await.unwrap();
    serde_json::from_str(out.trim()).unwrap()
}

fn hook_case() -> Case {
    let mut case = Case::claude("serve");
    case.frames = Vec::new();
    case
}

#[tokio::test]
async fn a_hook_item_is_answered_only_from_the_app_with_its_folder_checked() {
    let live = Live::start("hookallow", hook_case()).await;
    let (mut reader, _w) = hook_ask(&live, "Bash").await;
    let ids = live.wait_for_pending(1).await;
    assert!(ids[0].starts_with("hk_"), "{ids:?}");
    let item = &live.state_json()["needsYou"][0];
    assert_eq!(item["sessionId"], "unattributed");
    assert_eq!(item["sessionAttributed"], false);
    assert_eq!(item["cwd"], "/w");
    assert_eq!(item["lastLines"][0], "Making the file now.");
    assert_eq!(item["hook"]["terminalClaim"], "t1");
    assert_eq!(item["hook"]["pid"], std::process::id());
    // A v2 Approve is refused: the item has a folder.
    let mut v2 = live.shown_for(&ids[0], "allow");
    v2.v = None;
    v2.cwd = None;
    let refused = live.op(approve_request(&ids[0], "allow", Some(v2))).await;
    assert!(!refused.ok, "{refused:?}");
    let resp = live.approve(&ids[0], "allow").await;
    assert!(resp.ok, "{resp:?}");
    let answer = hook_answer(&mut reader).await;
    assert_eq!(answer.decision, "allow");
    assert_eq!(answer.req_id, "h-1");
    assert_eq!(
        answer.input_sha256,
        tool_input_sha256(
            &serde_json::json!({"command": "touch probe", "description": "make a file"})
        )
    );
    assert_eq!(resp.data.as_ref().unwrap()["reasonDelivered"], false);
    wait_until(|| live.resolved_events().len() == 1).await;
    assert_eq!(live.resolved_events()[0]["decision"], "allow");
    live.finish().await;
}

#[tokio::test]
async fn a_hook_deny_carries_the_reason() {
    let live = Live::start("hookdeny", hook_case()).await;
    let (mut reader, _w) = hook_ask(&live, "Write").await;
    let ids = live.wait_for_pending(1).await;
    let resp = live
        .op(OperatorRequest::Deny {
            id: ids[0].clone(),
            reason: Some("use the test db".into()),
        })
        .await;
    assert!(resp.ok, "{resp:?}");
    assert_eq!(resp.data.as_ref().unwrap()["reasonDelivered"], true);
    let answer = hook_answer(&mut reader).await;
    assert_eq!(answer.decision, "deny");
    assert_eq!(answer.reason.as_deref(), Some("use the test db"));
    live.finish().await;
}

#[tokio::test]
async fn a_hook_item_expires_as_no_decision_and_a_hang_up_removes_it() {
    let mut case = hook_case();
    case.ttl = Some(Duration::from_millis(200));
    let live = Live::start("hookexp", case).await;
    let (mut reader, _w) = hook_ask(&live, "Bash").await;
    live.wait_for_pending(1).await;
    let answer = hook_answer(&mut reader).await;
    assert_eq!(
        answer.decision, "none",
        "expiry leaves the agent's own prompt"
    );
    wait_until(|| live.resolved_events().len() == 1).await;
    assert_eq!(live.resolved_events()[0]["resolvedBy"], "timeout");
    assert_eq!(live.resolved_events()[0]["decision"], "none");
    live.finish().await;

    let live = Live::start("hookstop", hook_case()).await;
    let (mut reader, _w) = hook_ask(&live, "Bash").await;
    live.wait_for_pending(1).await;
    relay::shutdown(&live.state).await;
    assert_eq!(hook_answer(&mut reader).await.decision, "none");
    assert_eq!(live.resolved_events()[0]["decision"], "none");
    live.finish().await;

    let live = Live::start("hookgone", hook_case()).await;
    let (reader, w) = hook_ask(&live, "Bash").await;
    live.wait_for_pending(1).await;
    // The pane prompt was answered: the agent kills the hook.
    drop((reader, w));
    wait_until(|| live.pending_ids().is_empty()).await;
    wait_until(|| live.resolved_events().len() == 1).await;
    assert_eq!(live.resolved_events()[0]["resolvedBy"], "requester_gone");
    assert_eq!(live.resolved_events()[0]["decision"], "none");
    live.finish().await;
}

#[tokio::test]
async fn a_hook_ask_for_an_ungated_tool_is_not_queued() {
    let live = Live::start("hookread", hook_case()).await;
    let (mut reader, _w) = hook_ask(&live, "Read").await;
    let answer = hook_answer(&mut reader).await;
    assert_eq!(answer.decision, "none");
    assert!(live.pending_ids().is_empty());
    live.finish().await;
}

#[tokio::test]
async fn a_hook_line_that_is_not_utf8_is_answered_no_decision() {
    let live = Live::start("hookutf8", hook_case()).await;
    let (client, server) = UnixStream::pair().unwrap();
    tokio::spawn(relay::handle_hook_conn(server, Arc::clone(&live.state)));
    let (read_half, mut write_half) = client.into_split();
    write_half.write_all(b"\xff\n").await.unwrap();
    let answer = hook_answer(&mut BufReader::new(read_half)).await;
    assert_eq!(answer.decision, "none");
    assert_eq!(answer.req_id, "");
    assert!(live.pending_ids().is_empty());
    live.finish().await;
}

/// The frame builder's output for the captured requests matches the captured answers.
#[test]
fn frame_builder_matches_captured_answers() {
    use astrolabe_protocol::{ApprovalKind, ApprovalOption, HarnessKind};
    let opt = |id: &str| ApprovalOption {
        allow: false,
        id: id.into(),
        label: id.into(),
        scope: None,
    };
    let labeled = |id: &str, label: &str| ApprovalOption {
        allow: false,
        id: id.into(),
        label: label.into(),
        scope: None,
    };

    let req = &fixture_lines("claude-can-use-tool.jsonl")[0];
    let b = ApprovalBinding::new(
        "cc-1",
        HarnessKind::ClaudeCode,
        1,
        req["request_id"].as_str().unwrap(),
        ApprovalKind::Tool,
        &[opt("allow"), opt("deny")],
        Some(req["request"]["input"].clone()),
    );
    let (allow, _) = approval_response_frame(&b, "allow");
    assert_eq!(
        serde_json::from_str::<Value>(&allow).unwrap(),
        fixture_json("claude-control-response-allow.json")
    );
    assert_eq!(
        serde_json::from_str::<Value>(&deny_response_frame(&b)).unwrap(),
        fixture_json("claude-control-response-deny.json")
    );

    let confirms = fixture_lines("pi-confirm.jsonl");
    let selects = fixture_lines("pi-select.jsonl");
    let pi = |frame: &Value, kind, options: &[ApprovalOption]| {
        ApprovalBinding::new(
            "pi-1",
            HarnessKind::Pi,
            1,
            frame["id"].as_str().unwrap(),
            kind,
            options,
            None,
        )
    };
    let c0 = pi(
        &confirms[0],
        ApprovalKind::PiConfirm,
        &[opt("confirm"), opt("cancel")],
    );
    let c1 = pi(
        &confirms[1],
        ApprovalKind::PiConfirm,
        &[opt("confirm"), opt("cancel")],
    );
    let s0 = pi(
        &selects[0],
        ApprovalKind::PiSelect,
        &[labeled("opt-0", "alpha"), labeled("opt-1", "beta")],
    );
    let s1 = pi(
        &selects[1],
        ApprovalKind::PiSelect,
        &[labeled("opt-0", "gamma"), labeled("opt-1", "delta")],
    );
    let as_value = |s: String| serde_json::from_str::<Value>(&s).unwrap();
    assert_eq!(
        as_value(approval_response_frame(&c0, "confirm").0),
        fixture_json("pi-response-confirm-true.json")
    );
    assert_eq!(
        as_value(approval_response_frame(&c1, "cancel").0),
        fixture_json("pi-response-confirm-false.json")
    );
    assert_eq!(
        as_value(approval_response_frame(&s0, "opt-1").0),
        fixture_json("pi-response-select-value.json")
    );
    assert_eq!(
        as_value(deny_response_frame(&s1)),
        fixture_json("pi-response-cancelled.json")
    );
}

const WARM_SERVE: Warm = Warm {
    fail_switch: false,
    after: "serve",
};

#[tokio::test]
async fn warm_pool_session_allow_writes_through_the_warm_process() {
    let live = Live::start("warm-allow", Case::pi_warm("pi-confirm.jsonl", 0, "pi-w1", WARM_SERVE)).await;
    assert_eq!(live.spawn_path("pi-w1"), Some(SpawnPath::Warm));
    let ids = live.wait_for_pending(1).await;
    let resp = live.approve(&ids[0], "confirm").await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| live.answers().len() == 1).await;
    let mut want = fixture_json("pi-response-confirm-true.json");
    want["id"] = fixture_lines("pi-confirm.jsonl")[0]["id"].clone();
    assert_eq!(live.answers()[0], want);
    // The one child both switched sessions and took the answer: switch, prompt, answer.
    assert_eq!(live.stdin_types(), ["switch_session", "prompt", "extension_ui_response"]);
    let switch = &live.stdin_lines()[0];
    assert!(
        switch["sessionPath"].as_str().unwrap().ends_with("session.jsonl"),
        "{switch}"
    );
    let events = live.resolved_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["decision"], "allow");
    assert_eq!(events[0]["sessionId"], "pi-w1");
    live.finish().await;
}

#[tokio::test]
async fn warm_pool_session_deny_writes_through_the_warm_process() {
    let live = Live::start("warm-deny", Case::pi_warm("pi-confirm.jsonl", 0, "pi-w2", WARM_SERVE)).await;
    assert_eq!(live.spawn_path("pi-w2"), Some(SpawnPath::Warm));
    let ids = live.wait_for_pending(1).await;
    // Pi's answer carries no text: the reason is dropped, the frame is the plain deny.
    let resp = live
        .op(OperatorRequest::Deny {
            id: ids[0].clone(),
            reason: Some("not now".into()),
        })
        .await;
    assert!(resp.ok, "{resp:?}");
    assert_eq!(resp.data.as_ref().unwrap()["reasonDelivered"], false);
    wait_until(|| live.answers().len() == 1).await;
    let mut want = fixture_json("pi-response-confirm-false.json");
    want["id"] = fixture_lines("pi-confirm.jsonl")[0]["id"].clone();
    assert_eq!(live.answers()[0], want);
    let events = live.resolved_events();
    assert_eq!(events[0]["decision"], "deny");
    assert_eq!(events[0]["resolvedBy"], "operator");
    live.finish().await;
}

#[tokio::test]
async fn warm_pool_child_exit_resolves_the_approval_as_child_exit() {
    let warm = Warm {
        fail_switch: false,
        after: "exit",
    };
    let live = Live::start("warm-exit", Case::pi_warm("pi-confirm.jsonl", 0, "pi-w3", warm)).await;
    assert_eq!(live.spawn_path("pi-w3"), Some(SpawnPath::Warm));
    wait_until(|| live.resolved_events().len() == 1).await;
    let events = live.resolved_events();
    assert_eq!(events[0]["resolvedBy"], "child_exit");
    assert_eq!(events[0]["decision"], "deny");
    assert!(live.answers().is_empty());
    assert!(live.pending_ids().is_empty());
    live.finish().await;
}

#[tokio::test]
async fn failed_warm_switch_falls_back_to_a_cold_spawn_that_serves_approvals() {
    let warm = Warm {
        fail_switch: true,
        after: "serve",
    };
    let live = Live::start("cold-fallback", Case::pi_warm("pi-confirm.jsonl", 0, "pi-c1", warm)).await;
    let path = live.spawn_path("pi-c1");
    let Some(SpawnPath::Cold { reason: Some(reason) }) = path else {
        panic!("expected a cold spawn with a fallback reason, got {path:?}");
    };
    assert!(reason.contains("switch_session refused"), "{reason}");
    let ids = live.wait_for_pending(1).await;
    let resp = live.approve(&ids[0], "confirm").await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| live.answers().len() == 1).await;
    // The refused warm child saw only the switch frame; the cold child took prompt and answer.
    let types = live.stdin_types();
    assert_eq!(types, ["switch_session", "prompt", "extension_ui_response"]);
    assert_eq!(live.resolved_events()[0]["decision"], "allow");
    // The failure backs the pool off instead of refilling at once.
    let rt = Arc::clone(&live.state.lock().unwrap().runtime);
    let failures = rt.lock().unwrap().pool().failures();
    assert!(failures >= 1);
    live.finish().await;
}

#[tokio::test]
async fn pool_refills_after_a_warm_process_is_consumed() {
    let live = Live::start("warm-refill", Case::pi_warm("pi-confirm.jsonl", 0, "pi-r1", WARM_SERVE)).await;
    assert_eq!(live.spawn_path("pi-r1"), Some(SpawnPath::Warm));
    let rt = Arc::clone(&live.state.lock().unwrap().runtime);
    let served_by = rt.lock().unwrap().list_sessions()[0].pid;
    assert!(served_by.is_some());
    // The consumed process serves the session; a second one fills the pool.
    let st = Arc::clone(&live.state);
    wait_until(move || {
        let refilled = pool_warm_pid(&st);
        refilled.is_some() && refilled != served_by
    })
    .await;
    live.finish().await;
}

/// A Write whose input is ~60 KiB (bigger than any shown limit the GUI once had) is approved
/// with its full detail, and a request line past the relay's limit is refused unread with the
/// item left pending.
#[tokio::test]
async fn a_large_detail_approves_and_an_oversized_line_is_refused() {
    let mut frame = fixture_lines("claude-can-use-tool.jsonl")[0].clone();
    frame["request"]["tool_name"] = "Write".into();
    frame["request"]["input"] = serde_json::json!({
        "file_path": "/tmp/big.txt",
        "content": "line of text\n".repeat(60 << 10 >> 4),
    });
    let mut case = Case::claude("serve");
    case.frames = vec![frame];
    let live = Live::start("big", case).await;
    let ids = live.wait_for_pending(1).await;
    let shown = live.shown_for(&ids[0], "allow");
    assert!(shown.detail.len() > 50 << 10, "{}", shown.detail.len());

    let mut stream = UnixStream::connect(&live.sock).await.unwrap();
    let huge = vec![b'x'; (relay::REQUEST_LINE_MAX + 10) as usize];
    stream.write_all(&huge).await.unwrap();
    let mut out = String::new();
    // Bounded: with no line limit the relay would wait for a newline and this would hang.
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        BufReader::new(stream).read_line(&mut out),
    )
    .await
    .expect("no reply to an oversized line within 10 s")
    .unwrap();
    let resp: OperatorResponse = serde_json::from_str(out.trim()).unwrap();
    assert!(!resp.ok && resp.error.as_deref().unwrap_or_default().contains("over"), "{resp:?}");
    assert_eq!(live.pending_ids(), ids, "an oversized line resolves nothing");

    let resp = live.approve(&ids[0], "allow").await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| live.answers().len() == 1).await;
    assert_eq!(live.answers()[0]["response"]["response"]["behavior"], "allow");
    live.finish().await;
}
