//! Per-session network entries in `state.json`, end to end in-process: real child processes
//! spawned by the relay core ask for egress on a real `egress.sock` themselves (the fake Pi
//! child `tests/fixtures/fake-egress-child.pl`), and this test process answers through
//! `operator.sock` the way the herdr-app GUI does. Attribution is by the connecting pid, so
//! only an ask from the relay's own Pi child is tied to its session.
#![cfg(target_os = "macos")]

use astrolabe_protocol::{
    ClientCommand, EgressRequest, OperatorRequest, OperatorResponse, ShownText,
};
use astrolabe_relay::peer_auth::ApproverPolicy;
use astrolabe_relay::relay::egress_test_seam::{FakeConnector, attribute_egress};
use astrolabe_relay::relay::{self, RelayConfig, SharedRelay};
use astrolabe_relay::runtime::HarnessBins;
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

/// The relay's one reply line to a raw egress ask. An ask the relay should deny unqueued
/// must get its answer at once: bounded, so a regression that queues it fails here instead
/// of waiting out the item's awake TTL.
async fn reply_within_5s(read: tokio::net::unix::OwnedReadHalf) -> String {
    let mut out = String::new();
    tokio::time::timeout(
        Duration::from_secs(5),
        BufReader::new(read).read_line(&mut out),
    )
    .await
    .expect("no reply within 5 s: the ask was queued, not denied")
    .unwrap();
    out
}

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

/// A short per-test directory under /tmp: socket paths must stay under the 104-byte
/// sun_path limit, which a deep `temp_dir()` can exceed.
fn case_dir(name: &str) -> PathBuf {
    let n = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = PathBuf::from(format!("/tmp/astro-net-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("case"), name).unwrap();
    dir
}

/// How the fake Pi children behave in one test.
#[derive(Clone, Copy, Default)]
struct Child {
    claim: Option<&'static str>,
    hangup: bool,
    via_child: bool,
    exit_after: bool,
    close_stdout: bool,
    /// Ask nothing until the test writes `ask.N`.
    wait_to_ask: bool,
}

struct Net {
    dir: PathBuf,
    state: SharedRelay,
    op_sock: PathBuf,
}

/// Starts a relay core on `dir` with its operator and egress sockets, children run as the
/// fake egress child.
async fn start_relay(dir: &Path, child: Child) -> Net {
    let wrapper = dir.join("harness.sh");
    fs::write(dir.join("frames.jsonl"), "").unwrap();
    fs::write(dir.join("stdin.log"), "").unwrap();
    let egress_sock = dir.join("egress.sock");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/bash\nexport FAKE_MODE=egress FAKE_FRAMES='{}' FAKE_STDIN_LOG='{}' FAKE_DIR='{}' FAKE_EGRESS_SOCK='{}' FAKE_EGRESS_CLAIM='{}' FAKE_EGRESS_HANGUP='{}' FAKE_EGRESS_VIA_CHILD='{}' FAKE_EGRESS_WAIT='{}' FAKE_AFTER='{}'\nexec '{}' \"$@\"\n",
            dir.join("frames.jsonl").display(),
            dir.join("stdin.log").display(),
            dir.display(),
            egress_sock.display(),
            child.claim.unwrap_or("local"),
            u8::from(child.hangup),
            u8::from(child.via_child),
            u8::from(child.wait_to_ask),
            if child.exit_after {
                "exit"
            } else if child.close_stdout {
                "close-stdout"
            } else {
                "serve"
            },
            fixtures().join("fake-harness.sh").canonicalize().unwrap().display()
        ),
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();

    let me = std::env::current_exe().unwrap().canonicalize().unwrap();
    // Respawn re-checks `check_folder` (shared `/tmp` with mode 1777 fails its ancestor check),
    // so give the relay a private working folder under `CARGO_TARGET_TMPDIR` when needed.
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    let cwd_base = if astrolabe_relay::start_policy::check_private_dir(&std::env::temp_dir(), euid)
        .is_ok()
    {
        std::env::temp_dir()
    } else {
        let b = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        fs::set_permissions(&b, fs::Permissions::from_mode(0o700)).unwrap();
        b
    };
    let cwd_dir = cwd_base.join(format!(
        "astro-net-cwd-{}-{}",
        std::process::id(),
        dir.file_name().unwrap().to_string_lossy()
    ));
    let _ = fs::remove_dir_all(&cwd_dir);
    fs::create_dir_all(&cwd_dir).unwrap();
    let cwd_dir = cwd_dir.canonicalize().unwrap();
    let handles = relay::start(RelayConfig {
        state_dir: dir.to_path_buf(),
        port: 0,
        approver_policy: ApproverPolicy::exact_for_tests(vec![me]),
        approval_ttl_override: None,
        harness_bins: HarnessBins {
            pi: wrapper.clone(),
            claude: wrapper,
            claude_config_dir: None,
        },
        default_cwd: cwd_dir.clone(),
        allowed_roots: vec![cwd_dir],
        spawn_approval_ticker: true,
        warm_pi_pool: false,
        bind_session_sock: false,
    })
    .unwrap();
    let state = handles.state;

    let op_sock = dir.join("op.sock");
    let _ = fs::remove_file(&op_sock);
    let op = UnixListener::bind(&op_sock).unwrap();
    let st = Arc::clone(&state);
    tokio::spawn(async move {
        while let Ok((stream, _)) = op.accept().await {
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let _ = relay::handle_operator_conn(stream, st).await;
            });
        }
    });
    let _ = fs::remove_file(&egress_sock);
    let eg = UnixListener::bind(&egress_sock).unwrap();
    let st = Arc::clone(&state);
    tokio::spawn(async move {
        while let Ok((stream, _)) = eg.accept().await {
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let _ = relay::handle_egress_conn(stream, st).await;
            });
        }
    });
    Net {
        dir: dir.to_path_buf(),
        state,
        op_sock,
    }
}

impl Net {
    async fn new(name: &str, child: Child) -> Self {
        let dir = case_dir(name);
        start_relay(&dir, child).await
    }

    /// Spawns `session_id`'s child (the next free slot), which asks for `hosts`.
    async fn spawn(&self, slot: usize, session_id: &str, hosts: &[&str]) {
        fs::write(self.dir.join(format!("plan.{slot}")), hosts.join(",")).unwrap();
        relay::handle_client_command(
            &self.state,
            ClientCommand::PromptSend {
                session_id: session_id.into(),
                text: "hi".into(),
                behavior: None,
            },
        )
        .await;
        let pid_file = self.dir.join(format!("pid.{slot}"));
        wait_until(|| pid_file.exists()).await;
    }

    fn state_json(&self) -> Value {
        // The relay writes state.json on its own thread: wait for the last change to land.
        assert!(relay::flush_writes(&self.state, Duration::from_secs(5)));
        serde_json::from_str(&fs::read_to_string(self.dir.join("state.json")).unwrap()).unwrap()
    }

    fn items(&self) -> Vec<Value> {
        self.state_json()["needsYou"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    fn item_for_host(&self, host: &str) -> Option<Value> {
        let title = format!("Blocked: {host}:443");
        self.items()
            .into_iter()
            .find(|i| i["title"] == title.as_str())
    }

    async fn wait_item(&self, host: &str) -> Value {
        wait_until(|| self.item_for_host(host).is_some()).await;
        self.item_for_host(host).unwrap()
    }

    fn entry(&self, session_id: &str) -> Value {
        self.state_json()["sessions"][session_id].clone()
    }

    /// Grants the relay's ledger holds for the session across every child life.
    fn held(&self, session_id: &str) -> usize {
        self.state.lock().unwrap().network.held_for(session_id)
    }

    fn grant_hosts(&self, session_id: &str) -> Vec<String> {
        self.entry(session_id)["network"]["sessionGrants"]
            .as_array()
            .map(|g| {
                g.iter()
                    .map(|x| x["host"].as_str().unwrap_or_default().to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn replies(&self, slot: usize) -> Vec<String> {
        fs::read_to_string(self.dir.join(format!("replies.{slot}")))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn resolved(&self) -> Vec<Value> {
        fs::read_to_string(self.dir.join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .map(|v| v["event"].clone())
            .filter(|e| e["type"] == "approval.resolved")
            .collect()
    }

    async fn op(&self, req: OperatorRequest) -> OperatorResponse {
        let mut stream = UnixStream::connect(&self.op_sock).await.unwrap();
        let line = serde_json::to_string(&req).unwrap() + "\n";
        stream.write_all(line.as_bytes()).await.unwrap();
        let mut out = String::new();
        BufReader::new(stream).read_line(&mut out).await.unwrap();
        serde_json::from_str(out.trim()).unwrap()
    }

    /// Approve the way the GUI does: with the text it displayed from `item`.
    async fn approve(&self, item: &Value, option: &str) -> OperatorResponse {
        let label = item["options"]
            .as_array()
            .and_then(|o| o.iter().find(|o| o["id"] == option))
            .and_then(|o| o["label"].as_str())
            .unwrap_or_default();
        let field = |k: &str| item[k].as_str().unwrap_or_default().to_string();
        self.op(OperatorRequest::Approve {
            id: field("id"),
            option_id: option.into(),
            scope: None,
            shown: Some(ShownText {
                v: None,
                cwd: None,
                title: field("title"),
                detail: field("detail"),
                option_label: label.into(),
                session_id: field("sessionId"),
                harness: field("harness"),
                kind: field("kind"),
            }),
        })
        .await
    }

    async fn finish(self) {
        relay::shutdown(&self.state).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn wait_until(mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(Instant::now() < deadline, "condition not met within 5 s");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn option_ids(item: &Value) -> Vec<String> {
    item["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_session_scope_allow_shows_in_that_sessions_entry() {
    let net = Net::new("grant", Child::default()).await;
    net.spawn(1, "pi-a", &["a.example.invalid"]).await;
    let item = net.wait_item("a.example.invalid").await;
    assert_eq!(item["sessionId"], "pi-a");
    assert_eq!(item["sessionAttributed"], true);
    assert_eq!(item["claimedSessionId"], "local");
    assert_eq!(option_ids(&item), ["once", "session", "deny"]);
    assert_eq!(net.entry("pi-a")["network"]["grantsKnown"], true);
    assert!(net.grant_hosts("pi-a").is_empty());

    let resp = net.approve(&item, "session").await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| net.replies(1).len() == 1).await;
    let reply: Value = serde_json::from_str(net.replies(1)[0].split_once(' ').unwrap().1).unwrap();
    assert_eq!(
        (reply["decision"].as_str(), reply["scope"].as_str()),
        (Some("allow"), Some("session"))
    );
    wait_until(|| net.grant_hosts("pi-a") == ["a.example.invalid"]).await;
    let entry = net.entry("pi-a");
    assert_eq!(entry["network"]["posture"], "unknown");
    assert_eq!(entry["network"]["grantsKnown"], true);
    assert_eq!(entry["network"]["unknownReason"], Value::Null);
    assert_eq!(
        entry["network"]["sessionGrants"][0]["approvalId"],
        item["id"]
    );
    assert_eq!(entry["live"], true);
    assert_eq!(entry["pane"]["path"], "/session/pi-a");
    // The durable record says which option and scope the operator chose.
    let resolved = net.resolved();
    let ev = resolved.iter().find(|e| e["id"] == item["id"]).unwrap();
    assert_eq!(
        (
            ev["decision"].as_str(),
            ev["optionId"].as_str(),
            ev["scope"].as_str()
        ),
        (Some("allow"), Some("session"), Some("session"))
    );
    net.finish().await;
}

#[tokio::test]
async fn once_scope_records_no_grant() {
    let net = Net::new("once", Child::default()).await;
    net.spawn(1, "pi-a", &["o.example.invalid"]).await;
    let item = net.wait_item("o.example.invalid").await;
    assert!(net.approve(&item, "once").await.ok);
    wait_until(|| net.replies(1).len() == 1).await;
    assert!(net.replies(1)[0].contains(r#""decision":"allow""#));
    let resolved = net.resolved();
    let ev = resolved.iter().find(|e| e["id"] == item["id"]).unwrap();
    assert_eq!(
        (ev["optionId"].as_str(), ev["scope"].as_str()),
        (Some("once"), Some("once"))
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(net.grant_hosts("pi-a").is_empty());
    net.finish().await;
}

#[tokio::test]
async fn two_sessions_show_different_grants() {
    let net = Net::new("two", Child::default()).await;
    net.spawn(1, "pi-a", &["a.example.invalid"]).await;
    let a = net.wait_item("a.example.invalid").await;
    net.spawn(2, "pi-b", &["b.example.invalid"]).await;
    let b = net.wait_item("b.example.invalid").await;
    assert_eq!(
        (a["sessionId"].as_str(), b["sessionId"].as_str()),
        (Some("pi-a"), Some("pi-b"))
    );
    assert!(net.approve(&a, "session").await.ok);
    assert!(net.approve(&b, "session").await.ok);
    wait_until(|| {
        net.grant_hosts("pi-a") == ["a.example.invalid"]
            && net.grant_hosts("pi-b") == ["b.example.invalid"]
    })
    .await;
    net.finish().await;
}

#[tokio::test]
async fn a_claimed_other_session_id_is_attributed_to_the_peer() {
    let net = Net::new(
        "claim",
        Child {
            claim: Some("pi-b"),
            ..Child::default()
        },
    )
    .await;
    net.spawn(1, "pi-a", &["c.example.invalid"]).await;
    let item = net.wait_item("c.example.invalid").await;
    assert_eq!(item["sessionId"], "pi-a");
    assert_eq!(item["claimedSessionId"], "pi-b");
    assert!(net.approve(&item, "session").await.ok);
    wait_until(|| net.grant_hosts("pi-a") == ["c.example.invalid"]).await;
    assert_eq!(net.entry("pi-b"), Value::Null, "no row for the claimed id");
    net.finish().await;
}

#[tokio::test]
async fn a_restart_says_it_does_not_know() {
    let dir = case_dir("restart");
    let net = start_relay(&dir, Child::default()).await;
    net.spawn(1, "pi-a", &["r.example.invalid"]).await;
    let item = net.wait_item("r.example.invalid").await;
    assert!(net.approve(&item, "session").await.ok);
    wait_until(|| net.grant_hosts("pi-a") == ["r.example.invalid"]).await;

    relay::shutdown(&net.state).await;
    // Let the stopped core finish its own exit notices before another core takes the dir.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let stopped = net.entry("pi-a");
    assert_eq!(stopped["live"], false);
    assert_eq!(stopped["network"]["sessionGrants"], serde_json::json!([]));
    assert_eq!(net.held("pi-a"), 0, "shutdown cleared the ledger");

    let again = start_relay(&dir, Child::default()).await;
    let entry = again.entry("pi-a");
    assert_eq!(entry["live"], false);
    assert_eq!(entry["network"]["grantsKnown"], false);
    assert_eq!(entry["network"]["unknownReason"], "relay_restarted");
    assert_eq!(entry["network"]["sessionGrants"], serde_json::json!([]));
    again.finish().await;
}

#[tokio::test]
async fn natural_exit_clears_grants_and_denies_pending_asks() {
    let net = Net::new(
        "exit",
        Child {
            exit_after: true,
            ..Child::default()
        },
    )
    .await;
    net.spawn(1, "pi-a", &["g.example.invalid", "x.example.invalid"])
        .await;
    // One session grant first, so the exit has a grant to clear.
    let granted = net.wait_item("g.example.invalid").await;
    assert!(net.approve(&granted, "session").await.ok);
    wait_until(|| net.grant_hosts("pi-a") == ["g.example.invalid"]).await;
    let item = net.wait_item("x.example.invalid").await;
    assert_eq!(item["sessionAttributed"], true);
    fs::write(net.dir.join("go.1"), "").unwrap();
    // The child exits with its ask still open (a holder process keeps the socket).
    wait_until(|| net.item_for_host("x.example.invalid").is_none()).await;
    let resolved = net.resolved();
    let mine: Vec<&Value> = resolved.iter().filter(|e| e["id"] == item["id"]).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0]["decision"], "deny");
    assert_eq!(mine[0]["resolvedBy"], "child_exit");
    let entry = net.entry("pi-a");
    assert_eq!(entry["live"], false);
    assert_eq!(entry["network"]["grantsKnown"], true);
    assert_eq!(entry["network"]["sessionGrants"], serde_json::json!([]));
    // Dropped from the ledger, not only hidden because the child is no longer live.
    wait_until(|| net.held("pi-a") == 0).await;
    let late = net.approve(&item, "session").await;
    assert!(
        !late.ok,
        "a late Approve of an ended child's ask is refused: {late:?}"
    );
    net.finish().await;
}

#[tokio::test]
async fn kill_clears_grants() {
    let net = Net::new("kill", Child::default()).await;
    net.spawn(1, "pi-a", &["k1.example.invalid", "k2.example.invalid"])
        .await;
    let first = net.wait_item("k1.example.invalid").await;
    let second = net.wait_item("k2.example.invalid").await;
    assert!(net.approve(&first, "session").await.ok);
    wait_until(|| net.grant_hosts("pi-a") == ["k1.example.invalid"]).await;

    // This test process is the relay process, which the ancestry check refuses; ask as an
    // outside peer (pid 1 descends from no relay or agent pid).
    let resp = relay::handle_operator_request(
        &net.state,
        1,
        Err("not an approval".into()),
        OperatorRequest::Kill {
            session_id: "pi-a".into(),
        },
    )
    .await;
    assert!(resp.ok, "{resp:?}");
    wait_until(|| net.item_for_host("k2.example.invalid").is_none()).await;
    wait_until(|| net.entry("pi-a")["live"] == false).await;
    assert!(net.grant_hosts("pi-a").is_empty());
    wait_until(|| net.held("pi-a") == 0).await;
    let resolved = net.resolved();
    let second_end = resolved.iter().find(|e| e["id"] == second["id"]).unwrap();
    assert_eq!(second_end["decision"], "deny");
    // A killed child closes its own socket too; either path records a deny.
    let by = second_end["resolvedBy"].as_str().unwrap();
    assert!(by == "child_exit" || by == "requester_gone", "{by}");
    net.finish().await;
}

#[tokio::test]
async fn a_requester_that_hung_up_gets_no_grant() {
    let net = Net::new(
        "hangup",
        Child {
            hangup: true,
            ..Child::default()
        },
    )
    .await;
    net.spawn(1, "pi-a", &["h.example.invalid"]).await;
    // The attributed ask is listed with a session option; then the requester hangs up.
    let item = net.wait_item("h.example.invalid").await;
    assert_eq!(item["sessionAttributed"], true);
    assert!(option_ids(&item).contains(&"session".to_string()));
    fs::write(net.dir.join("hangup.1"), "").unwrap();
    wait_until(|| {
        net.resolved()
            .iter()
            .any(|e| e["resolvedBy"] == "requester_gone")
    })
    .await;
    let gone = net.resolved();
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0]["decision"], "deny");
    assert_eq!(gone[0]["scope"], Value::Null, "{}", gone[0]);
    assert!(net.item_for_host("h.example.invalid").is_none());
    // An Approve of the card the operator was shown, arriving after the hang-up, is refused
    // and grants nothing.
    let resp = net.approve(&item, "session").await;
    assert!(!resp.ok, "{resp:?}");
    // It records nothing: the only resolution is still the scope-less deny.
    assert_eq!(net.resolved(), gone);
    assert!(net.grant_hosts("pi-a").is_empty());
    assert_eq!(net.entry("pi-a")["network"]["grantsKnown"], true);
    net.finish().await;
}

#[tokio::test]
async fn an_unattributed_ask_cannot_be_granted_for_the_session() {
    let net = Net::new(
        "unattr",
        Child {
            claim: Some("pi-a"),
            via_child: true,
            ..Child::default()
        },
    )
    .await;
    // Ask 1: from the relay child's own forked grandchild, claiming the live session.
    net.spawn(1, "pi-a", &["g.example.invalid"]).await;
    let from_grandchild = net.wait_item("g.example.invalid").await;

    // Ask 2: from this test process, also claiming the live session.
    let (client, server) = UnixStream::pair().unwrap();
    tokio::spawn(relay::handle_egress_conn(server, Arc::clone(&net.state)));
    let req = EgressRequest {
        req_id: "t-1".into(),
        session_id: "pi-a".into(),
        space_id: "default".into(),
        hostname: "t.example.invalid".into(),
        port: 443,
        process: "curl".into(),
        thread_child: false,
    };
    let (_read, mut write) = client.into_split();
    write
        .write_all((serde_json::to_string(&req).unwrap() + "\n").as_bytes())
        .await
        .unwrap();
    let from_test = net.wait_item("t.example.invalid").await;

    for item in [&from_grandchild, &from_test] {
        assert_eq!(item["sessionId"], "unattributed", "{item}");
        assert_eq!(item["sessionAttributed"], false, "{item}");
        assert_eq!(item["claimedSessionId"], "pi-a", "{item}");
        assert_eq!(option_ids(item), ["once", "deny"], "{item}");
        // An Approve naming "session" is refused by the shown check: the relay never listed it.
        let resp = net.approve(item, "session").await;
        assert!(!resp.ok, "{resp:?}");
        assert!(
            resp.error
                .as_deref()
                .unwrap_or_default()
                .contains("shown_mismatch"),
            "{resp:?}"
        );
    }
    // Neither ask came from pi-a's own child, so neither confirms its sandbox.
    let unconfirmed = |entry: &Value| {
        assert_eq!(entry["network"]["grantsKnown"], false, "{entry}");
        assert_eq!(
            entry["network"]["unknownReason"], "sandbox_unconfirmed",
            "{entry}"
        );
    };
    unconfirmed(&net.entry("pi-a"));
    // Both stay visible and answerable.
    assert_eq!(net.items().len(), 2);
    assert!(net.approve(&from_grandchild, "once").await.ok);
    assert!(net.grant_hosts("pi-a").is_empty());
    unconfirmed(&net.entry("pi-a"));
    net.finish().await;
}

#[tokio::test]
async fn a_claude_session_reads_not_sandboxed() {
    let net = Net::new("claude", Child::default()).await;
    net.spawn(1, "cc-1", &[]).await;
    wait_until(|| net.entry("cc-1")["live"] == true).await;
    let entry = net.entry("cc-1");
    assert_eq!(entry["harness"], "claude-code");
    assert_eq!(entry["network"]["grantsKnown"], false);
    assert_eq!(entry["network"]["unknownReason"], "not_sandboxed");
    assert_eq!(entry["network"]["posture"], "unknown");
    net.finish().await;
}

#[tokio::test]
async fn shutdown_denies_pending_egress_asks() {
    let net = Net::new("stop", Child::default()).await;
    net.spawn(1, "pi-a", &["s.example.invalid"]).await;
    let item = net.wait_item("s.example.invalid").await;
    relay::shutdown(&net.state).await;
    let state = net.state_json();
    assert_eq!(state["pendingCount"], 0);
    let resolved = net.resolved();
    let end = resolved
        .iter()
        .find(|e| e["id"] == item["id"])
        .expect("recorded");
    assert_eq!(end["decision"], "deny");
    assert_eq!(end["resolvedBy"], "child_exit");
    assert_eq!(end["scope"], Value::Null, "a deny records no scope");
    // The deny line is sent best-effort; shutdown then kills and reaps the child, so the
    // recorded deny above is the guarantee, not the child reading it.
    let _ = fs::remove_dir_all(&net.dir);
}

#[tokio::test]
async fn an_overlong_hostname_is_denied_unqueued() {
    let net = Net::new("longhost", Child::default()).await;
    let (client, server) = UnixStream::pair().unwrap();
    tokio::spawn(relay::handle_egress_conn(server, Arc::clone(&net.state)));
    let req = EgressRequest {
        req_id: "long-1".into(),
        session_id: "local".into(),
        space_id: "default".into(),
        hostname: "a".repeat(254),
        port: 443,
        process: "curl".into(),
        thread_child: false,
    };
    let (read, mut write) = client.into_split();
    write
        .write_all((serde_json::to_string(&req).unwrap() + "\n").as_bytes())
        .await
        .unwrap();
    let out = reply_within_5s(read).await;
    assert!(out.contains(r#""decision":"deny""#), "{out}");
    assert!(net.items().is_empty());
    net.finish().await;
}

/// An ask longer than the request line limit is denied `too_long` unread and never queued,
/// also when the limit falls inside a multi-byte character.
#[tokio::test]
async fn an_overlong_request_line_is_denied_too_long() {
    let net = Net::new("longline", Child::default()).await;
    for tail in ["", "é"] {
        let (client, server) = UnixStream::pair().unwrap();
        tokio::spawn(relay::handle_egress_conn(server, Arc::clone(&net.state)));
        let (read, mut write) = client.into_split();
        // The limit lands on the last 'x' or inside the 2-byte 'é'.
        let mut line = vec![b'x'; relay::REQUEST_LINE_MAX as usize - tail.len() + 1];
        line.extend_from_slice(tail.as_bytes());
        line.push(b'\n');
        // The relay stops reading at the limit, so the write may end in a broken pipe.
        tokio::spawn(async move {
            let _ = write.write_all(&line).await;
        });
        let out = reply_within_5s(read).await;
        assert!(out.contains(r#""decision":"deny""#), "{tail:?}: {out}");
        assert!(out.contains("too_long"), "{tail:?}: {out}");
        assert!(net.items().is_empty());
    }
    net.finish().await;
}

#[tokio::test]
async fn a_child_that_closes_stdout_is_killed_not_left_running() {
    let net = Net::new(
        "eof",
        Child {
            close_stdout: true,
            ..Child::default()
        },
    )
    .await;
    net.spawn(1, "pi-a", &[]).await;
    let pid_path = net.dir.join("pid.1");
    wait_until(|| {
        fs::read_to_string(&pid_path)
            .ok()
            .is_some_and(|s| s.trim().parse::<i32>().is_ok())
    })
    .await;
    let pid: i32 = fs::read_to_string(&pid_path)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    wait_until(|| net.entry("pi-a")["live"] == false).await;
    // SAFETY: kill with signal 0 only checks whether the pid exists; it sends nothing.
    wait_until(|| unsafe { libc::kill(pid, 0) } != 0).await;
    net.finish().await;
}

#[tokio::test]
async fn an_ask_after_shutdown_is_denied_unqueued() {
    let net = Net::new("late", Child::default()).await;
    relay::shutdown(&net.state).await;
    let (client, server) = UnixStream::pair().unwrap();
    tokio::spawn(relay::handle_egress_conn(server, Arc::clone(&net.state)));
    let req = EgressRequest {
        req_id: "late-1".into(),
        session_id: "local".into(),
        space_id: "default".into(),
        hostname: "l.example.invalid".into(),
        port: 443,
        process: "curl".into(),
        thread_child: false,
    };
    let (read, mut write) = client.into_split();
    write
        .write_all((serde_json::to_string(&req).unwrap() + "\n").as_bytes())
        .await
        .unwrap();
    let out = reply_within_5s(read).await;
    assert!(out.contains(r#""decision":"deny""#), "{out}");
    assert!(
        net.items().is_empty(),
        "nothing queued after the final write"
    );
    let _ = fs::remove_dir_all(&net.dir);
}

#[tokio::test]
async fn the_unattributed_id_is_never_a_session() {
    let net = Net::new("reserved", Child::default()).await;
    // The reserved id, and ids a URL parser would split or normalize onto another
    // session's `/session/<id>` pane path.
    for sid in ["unattributed", "pi-x?y", "a/../pi-real", "pi-a#b", ""] {
        relay::handle_client_command(
            &net.state,
            ClientCommand::PromptSend {
                session_id: sid.into(),
                text: "hi".into(),
                behavior: None,
            },
        )
        .await;
        assert!(
            net.state.lock().unwrap().sessions.get(sid).is_none(),
            "{sid:?} was registered"
        );
        assert_eq!(net.entry(sid), Value::Null, "{sid:?}");
    }
    net.finish().await;
}

/// Asks the relay to kill `session_id` as an outside operator peer (pid 1 descends from no
/// relay or agent pid; this test process is the relay process, which the ancestry check
/// refuses).
async fn kill(net: &Net, session_id: &str) {
    let resp = relay::handle_operator_request(
        &net.state,
        1,
        Err("not an approval".into()),
        OperatorRequest::Kill {
            session_id: session_id.into(),
        },
    )
    .await;
    assert!(resp.ok, "{resp:?}");
}

#[tokio::test]
async fn a_pi_sandbox_is_unconfirmed_until_that_child_asks() {
    let net = Net::new(
        "unconfirmed",
        Child {
            wait_to_ask: true,
            ..Child::default()
        },
    )
    .await;
    net.spawn(1, "pi-a", &["c1.example.invalid"]).await;
    wait_until(|| net.entry("pi-a")["live"] == true).await;
    let network = &net.entry("pi-a")["network"];
    assert_eq!(network["grantsKnown"], false);
    assert_eq!(network["unknownReason"], "sandbox_unconfirmed");

    // The child's first ask reaches the relay: its sandbox is confirmed and its list known.
    fs::write(net.dir.join("ask.1"), "").unwrap();
    let item = net.wait_item("c1.example.invalid").await;
    assert_eq!(item["sessionAttributed"], true);
    let network = &net.entry("pi-a")["network"];
    assert_eq!(network["grantsKnown"], true);
    assert_eq!(network["unknownReason"], Value::Null);

    // A new child for the session is a new life: unconfirmed again until it asks.
    kill(&net, "pi-a").await;
    wait_until(|| net.entry("pi-a")["live"] == false).await;
    net.spawn(2, "pi-a", &["c2.example.invalid"]).await;
    wait_until(|| net.entry("pi-a")["live"] == true).await;
    assert_eq!(
        net.entry("pi-a")["network"]["unknownReason"],
        "sandbox_unconfirmed"
    );
    fs::write(net.dir.join("ask.2"), "").unwrap();
    net.wait_item("c2.example.invalid").await;
    assert_eq!(net.entry("pi-a")["network"]["grantsKnown"], true);
    net.finish().await;
}

#[tokio::test]
async fn a_gone_connector_with_a_live_childs_pid_is_not_attributed() {
    let net = Net::new(
        "gone-peer",
        Child {
            wait_to_ask: true,
            ..Child::default()
        },
    )
    .await;
    net.spawn(1, "pi-a", &[]).await;
    wait_until(|| net.dir.join("pid.1").exists()).await;
    wait_until(|| net.entry("pi-a")["live"] == true).await;
    let pid: u32 = fs::read_to_string(net.dir.join("pid.1"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    {
        let st = net.state.lock().unwrap();
        // The pid matches the live Pi child, but the process that connected is gone.
        let gone = FakeConnector { pid, alive: false };
        assert_eq!(attribute_egress(&st, Some(gone)), None);
        // Positive control: the same pid from a live connector is that child.
        let live = FakeConnector { pid, alive: true };
        assert_eq!(
            attribute_egress(&st, Some(live)).map(|k| k.0),
            Some("pi-a".to_string())
        );
    }
    net.finish().await;
}

/// `operator.sock` closes a connection that sends no request line by its deadline, so an
/// idle same-user connection cannot be held open.
#[tokio::test]
async fn an_operator_connection_that_sends_nothing_is_closed_at_the_deadline() {
    let net = Net::new("opdeadline", Child::default()).await;
    net.state.lock().unwrap().operator_request_deadline = Duration::from_millis(200);
    let stream = UnixStream::connect(&net.op_sock).await.unwrap();
    let (read, _write) = stream.into_split();
    // Hold the write half open and send nothing: the relay closes the connection itself.
    let mut out = String::new();
    let n = tokio::time::timeout(
        Duration::from_secs(3),
        BufReader::new(read).read_line(&mut out),
    )
    .await
    .expect("the relay held a silent operator connection past its request deadline")
    .unwrap();
    assert_eq!(n, 0, "closed with no reply: {out}");
    net.finish().await;
}

/// A partial request line (bytes, no newline) does not reset the deadline: the whole
/// read is bounded, so a slow sender is closed like a silent one.
#[tokio::test]
async fn an_operator_connection_that_never_finishes_its_line_is_closed_at_the_deadline() {
    let net = Net::new("oppartial", Child::default()).await;
    net.state.lock().unwrap().operator_request_deadline = Duration::from_millis(200);
    let stream = UnixStream::connect(&net.op_sock).await.unwrap();
    let (read, mut write) = stream.into_split();
    write.write_all(br#"{"op":"deny","#).await.unwrap();
    let mut out = String::new();
    let n = tokio::time::timeout(
        Duration::from_secs(3),
        BufReader::new(read).read_line(&mut out),
    )
    .await
    .expect("the relay held a half-sent operator request past its deadline")
    .unwrap();
    assert_eq!(n, 0, "closed with no reply: {out}");
    drop(write);
    net.finish().await;
}

/// A request sent inside the deadline is answered as usual.
#[tokio::test]
async fn an_operator_request_sent_in_time_is_answered() {
    let net = Net::new("optimely", Child::default()).await;
    net.state.lock().unwrap().operator_request_deadline = Duration::from_millis(200);
    let resp = tokio::time::timeout(
        Duration::from_secs(3),
        net.op(OperatorRequest::Deny {
            id: "no-such-approval".into(),
            reason: None,
        }),
    )
    .await
    .expect("a timely operator request got no reply");
    // Any reply proves the request was read; there is no such approval to resolve.
    assert!(!resp.ok, "{resp:?}");
    assert!(resp.error.is_some(), "{resp:?}");
    net.finish().await;
}

#[tokio::test]
async fn a_connection_that_sends_nothing_is_closed_at_the_deadline() {
    let net = Net::new("deadline", Child::default()).await;
    net.state.lock().unwrap().egress_request_deadline = Duration::from_millis(200);
    let (client, server) = UnixStream::pair().unwrap();
    tokio::spawn(relay::handle_egress_conn(server, Arc::clone(&net.state)));
    let (read, _write) = client.into_split();
    // Hold the write half open and send nothing: the relay closes the connection itself.
    let mut out = String::new();
    let n = tokio::time::timeout(
        Duration::from_secs(3),
        BufReader::new(read).read_line(&mut out),
    )
    .await
    .expect("the relay held a silent connection past its request deadline")
    .unwrap();
    assert_eq!(n, 0, "closed with no reply: {out}");
    assert!(net.items().is_empty());
    net.finish().await;
}
