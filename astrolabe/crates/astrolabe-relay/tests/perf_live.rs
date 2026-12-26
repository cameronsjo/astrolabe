//! Load measurements for the relay, run by hand (`#[ignore]`): how start-up time and memory
//! grow with the size of the state folder, and how many `state.json` / `sessions.json`
//! rewrites and `events.jsonl` appends one turn costs. The app watches the state folder, so
//! each of those wakes it. Prints numbers; asserts nothing but that the relay worked.
//!
//! ```sh
//! PERF_EVENTS=300000 cargo test --release -p astrolabe-relay --test perf_live -- --ignored --nocapture --test-threads 1
//! ```
//!
//! Knobs: `PERF_SESSIONS` (registry rows, default 300), `PERF_EVENTS` (events already in
//! `events.jsonl`, default 200000), `PERF_STALE_PCT` (percent of those past the 30-day
//! window, default 0), `PERF_TURNS` (sessions that each run one turn, default
//! 20), `PERF_DELTAS` (text deltas per turn, default 200), `PERF_PACE_MS` (the fake model
//! prints one frame every this many ms, as a model streams; default 0, all at once).
//!
//! Linux only: it counts state-folder writes with inotify.
#![cfg(target_os = "linux")]

use astrolabe_protocol::{ClientCommand, HarnessKind, LoggedEvent, RelayEvent};
use astrolabe_relay::peer_auth::ApproverPolicy;
use astrolabe_relay::relay::{self, RelayConfig, SharedRelay};
use astrolabe_relay::runtime::HarnessBins;
use astrolabe_relay::sessions::{SessionState, TrackedSession};
use astrolabe_relay::start_policy::check_private_dir;
use std::collections::HashMap;
use std::ffi::CString;
use std::fs;
use std::io::{BufWriter, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn knob(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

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
    let dir = private_base().join(format!("astrolabe-perf-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// CPU seconds this process (not its children) has used.
fn cpu_secs() -> f64 {
    // SAFETY: getrusage writes into the struct we pass.
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    let t = |tv: libc::timeval| tv.tv_sec as f64 + tv.tv_usec as f64 / 1e6;
    t(ru.ru_utime) + t(ru.ru_stime)
}

/// Peak resident set of this process, in MiB.
fn max_rss_mib() -> f64 {
    // SAFETY: as above.
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    ru.ru_maxrss as f64 / 1024.0
}

/// Current resident set, in MiB (Linux `/proc/self/statm`).
fn rss_mib() -> f64 {
    let statm = fs::read_to_string("/proc/self/statm").unwrap_or_default();
    let pages: f64 = statm
        .split_whitespace()
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    pages * 4096.0 / (1024.0 * 1024.0)
}

/// Counts what the app's folder watch would see: `state.json` / `sessions.json` renamed into
/// place, and `events.jsonl` written. Linux inotify.
struct Watch {
    counts: Arc<Mutex<HashMap<String, u64>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watch {
    fn start(dir: &Path) -> Self {
        // SAFETY: plain syscalls on an fd we own.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK) };
        assert!(fd >= 0);
        let c = CString::new(dir.as_os_str().as_encoded_bytes()).unwrap();
        let wd = unsafe {
            libc::inotify_add_watch(fd, c.as_ptr(), libc::IN_MOVED_TO | libc::IN_MODIFY)
        };
        assert!(wd >= 0);
        let counts = Arc::new(Mutex::new(HashMap::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (c2, s2) = (Arc::clone(&counts), Arc::clone(&stop));
        let thread = std::thread::spawn(move || {
            let mut buf = vec![0u8; 1 << 16];
            loop {
                let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    if s2.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                }
                let mut off = 0usize;
                while off < n as usize {
                    // SAFETY: the kernel wrote whole inotify_event records.
                    let ev = unsafe { &*(buf.as_ptr().add(off) as *const libc::inotify_event) };
                    let name_start = off + std::mem::size_of::<libc::inotify_event>();
                    let name_bytes = &buf[name_start..name_start + ev.len as usize];
                    let name = String::from_utf8_lossy(name_bytes)
                        .trim_end_matches('\0')
                        .to_string();
                    let kind = if ev.mask & libc::IN_MOVED_TO != 0 { "renamed" } else { "modified" };
                    if !name.contains(".tmp") {
                        *c2.lock().unwrap().entry(format!("{name} {kind}")).or_default() += 1;
                    }
                    off = name_start + ev.len as usize;
                }
            }
            unsafe { libc::close(fd) };
        });
        Self {
            counts,
            stop,
            thread: Some(thread),
        }
    }

    fn take(&self) -> HashMap<String, u64> {
        std::mem::take(&mut *self.counts.lock().unwrap())
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn delta_event(sid: &str, i: usize) -> RelayEvent {
    RelayEvent::TurnDelta {
        session_id: sid.into(),
        message_id: format!("m-{}", i / 200),
        kind: "text".into(),
        delta: "the quick brown fox jumps over the lazy dog ".into(),
        block_index: Some(0),
        parent_tool_use_id: None,
    }
}

/// A registry of `sessions` exited rows and an event log of `events` text deltas spread
/// over them, all recent (inside the 30-day window).
fn seed(dir: &Path, sessions: usize, events: usize) -> Vec<String> {
    let ids: Vec<String> = (0..sessions).map(|i| format!("cc-{i:08x}")).collect();
    let rows: Vec<TrackedSession> = ids
        .iter()
        .map(|id| {
            let mut s = TrackedSession::new(id.clone(), HarnessKind::ClaudeCode, dir.to_path_buf());
            s.topic = Some(format!("a topic line for {id} that is about sixty characters"));
            s.state = SessionState::Exited;
            s
        })
        .collect();
    let registry = serde_json::json!({ "version": 1, "sessions": rows });
    fs::write(dir.join("sessions.json"), serde_json::to_vec_pretty(&registry).unwrap()).unwrap();
    fs::set_permissions(dir.join("sessions.json"), fs::Permissions::from_mode(0o600)).unwrap();

    // The first `PERF_STALE_PCT` percent of events are past the 30-day window, so opening
    // the log rewrites it without them.
    let stale = events * knob("PERF_STALE_PCT", 0) / 100;
    let start_ts = now_ms() - 60_000;
    let old_ts = now_ms() - 31 * 24 * 3600 * 1000;
    let f = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dir.join("events.jsonl"))
        .unwrap();
    fs::set_permissions(dir.join("events.jsonl"), fs::Permissions::from_mode(0o600)).unwrap();
    let mut w = BufWriter::new(f);
    for i in 0..events {
        let sid = &ids[i % ids.len().max(1)];
        let ev = LoggedEvent {
            seq: i as u64 + 1,
            ts_ms: if i < stale { old_ts } else { start_ts + (i as u64 / 1000) },
            session_id: sid.clone(),
            event: delta_event(sid, i),
        };
        writeln!(w, "{}", serde_json::to_string(&ev).unwrap()).unwrap();
    }
    w.flush().unwrap();
    ids
}

/// A fake Claude that reads its initialize frame and prompt, prints an init frame, `deltas`
/// text deltas and a result, then serves.
fn fake_claude(dir: &Path, deltas: usize) -> PathBuf {
    let frames = dir.join("frames.jsonl");
    let mut out = String::new();
    out.push_str(r#"{"type":"system","subtype":"init","session_id":"1c2d3e4f-5a6b-4c7d-8e9f-0a1b2c3d4e5f","model":"claude-opus-x"}"#);
    out.push('\n');
    out.push_str(r#"{"type":"stream_event","event":{"type":"message_start","message":{"role":"assistant"}}}"#);
    out.push('\n');
    for _ in 0..deltas {
        out.push_str(r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"the quick brown fox "}}}"#);
        out.push('\n');
    }
    out.push_str(r#"{"type":"result","subtype":"success","is_error":false,"result":"done"}"#);
    out.push('\n');
    fs::write(&frames, out).unwrap();
    let log = dir.join("stdin.log");
    fs::write(&log, "").unwrap();
    let wrapper = dir.join("harness.sh");
    let pace_ms = knob("PERF_PACE_MS", 0);
    let script = if pace_ms == 0 {
        format!(
            "#!/bin/bash\nexport FAKE_FRAMES='{}' FAKE_STDIN_LOG='{}' FAKE_MODE=serve FAKE_READ_BEFORE=2\nexec '{}' \"$@\"\n",
            frames.display(),
            log.display(),
            fixtures().join("fake-harness.sh").canonicalize().unwrap().display()
        )
    } else {
        // After the initialize frame and the prompt, one frame every `PERF_PACE_MS`, as a
        // model streams, then serve stdin.
        format!(
            "#!/bin/bash\nread -r _; read -r _\nwhile IFS= read -r l; do printf '%s\\n' \"$l\"; sleep {}; done < '{}'\nwhile IFS= read -r l; do :; done\n",
            pace_ms as f64 / 1000.0,
            frames.display()
        )
    };
    fs::write(&wrapper, script).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    wrapper
}

fn lines_in(p: &Path) -> usize {
    fs::read_to_string(p).map(|s| s.lines().count()).unwrap_or(0)
}

fn start(dir: &Path, harness: &Path) -> SharedRelay {
    relay::start(RelayConfig {
        state_dir: dir.to_path_buf(),
        port: 0,
        approver_policy: ApproverPolicy::herdr_gui(),
        approval_ttl_override: None,
        harness_bins: HarnessBins {
            pi: harness.to_path_buf(),
            claude: harness.to_path_buf(),
            claude_config_dir: None,
        },
        default_cwd: dir.to_path_buf(),
        allowed_roots: vec![dir.to_path_buf()],
        spawn_approval_ticker: false,
        warm_pi_pool: false,
        bind_session_sock: false,
    })
    .unwrap()
    .state
}

fn file_kib(p: &Path) -> f64 {
    fs::metadata(p).map(|m| m.len() as f64 / 1024.0).unwrap_or(0.0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "load measurement; run by hand"]
async fn perf_startup_with_a_large_state_folder() {
    let sessions = knob("PERF_SESSIONS", 300);
    let events = knob("PERF_EVENTS", 200_000);
    let dir = scratch("startup");
    let harness = fake_claude(&dir, 1);
    let t = Instant::now();
    seed(&dir, sessions, events);
    eprintln!(
        "seeded {sessions} sessions, {events} events in {:.2}s; events.jsonl {:.1} MiB, sessions.json {:.1} KiB",
        t.elapsed().as_secs_f64(),
        file_kib(&dir.join("events.jsonl")) / 1024.0,
        file_kib(&dir.join("sessions.json"))
    );
    let rss0 = rss_mib();
    let cpu0 = cpu_secs();
    let t = Instant::now();
    let state = start(&dir, &harness);
    let wall = t.elapsed();
    let cpu = cpu_secs() - cpu0;
    eprintln!(
        "PERF startup: wall {:.1} ms, cpu {:.1} ms, rss {:.1} -> {:.1} MiB (peak {:.1} MiB), in-memory events {}, state.json {:.1} KiB",
        wall.as_secs_f64() * 1e3,
        cpu * 1e3,
        rss0,
        rss_mib(),
        max_rss_mib(),
        state
            .lock()
            .unwrap()
            .event_log
            .as_ref()
            .map(|l| l.lock().unwrap().latest_seq())
            .unwrap_or(0),
        file_kib(&dir.join("state.json"))
    );
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "load measurement; run by hand"]
async fn perf_turns_on_a_large_account() {
    let sessions = knob("PERF_SESSIONS", 300);
    let turns = knob("PERF_TURNS", 20);
    let deltas = knob("PERF_DELTAS", 200);
    let dir = scratch("turns");
    let harness = fake_claude(&dir, deltas);
    let ids = seed(&dir, sessions, 0);
    let state = start(&dir, &harness);
    relay::flush_writes(&state, Duration::from_secs(5));
    let watch = Watch::start(&dir);
    std::thread::sleep(Duration::from_millis(50));
    watch.take();

    let lines0 = lines_in(&dir.join("events.jsonl"));
    let cpu0 = cpu_secs();
    let t = Instant::now();
    for sid in ids.iter().take(turns) {
        relay::handle_client_command(
            &state,
            ClientCommand::PromptSend {
                session_id: sid.clone(),
                text: "hello".into(),
                behavior: None,
            },
        )
        .await;
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let idle = {
            let st = state.lock().unwrap();
            ids.iter()
                .take(turns)
                .all(|s| st.sessions.get(s).is_some_and(|s| s.state == SessionState::Idle))
        };
        if idle {
            break;
        }
        if Instant::now() >= deadline {
            let st = state.lock().unwrap();
            let stuck: Vec<String> = ids
                .iter()
                .take(turns)
                .filter_map(|s| st.sessions.get(s))
                .filter(|s| s.state != SessionState::Idle)
                .map(|s| format!("{}={:?}", s.session_id, s.state))
                .collect();
            panic!("turns did not finish: {stuck:?}");
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let wall = t.elapsed();
    relay::flush_writes(&state, Duration::from_secs(5));
    std::thread::sleep(Duration::from_millis(100));
    let cpu = cpu_secs() - cpu0;
    let counts = watch.take();
    let mut keys: Vec<_> = counts.iter().collect();
    keys.sort();
    eprintln!(
        "PERF turns: {turns} turns x {deltas} deltas over {sessions} sessions: wall {:.0} ms, relay cpu {:.0} ms ({:.2} ms/turn); state.json {:.1} KiB, sessions.json {:.1} KiB",
        wall.as_secs_f64() * 1e3,
        cpu * 1e3,
        cpu * 1e3 / turns as f64,
        file_kib(&dir.join("state.json")),
        file_kib(&dir.join("sessions.json"))
    );
    let appended = lines_in(&dir.join("events.jsonl")) - lines0;
    eprintln!(
        "PERF   events.jsonl lines appended: {appended} ({:.1} per turn)",
        appended as f64 / turns as f64
    );
    for (k, v) in keys {
        eprintln!(
            "PERF   {k}: {v} ({:.1} per turn, {:.1}/s)",
            *v as f64 / turns as f64,
            *v as f64 / wall.as_secs_f64()
        );
    }
    relay::shutdown(&state).await;
    let _ = fs::remove_dir_all(&dir);
}
