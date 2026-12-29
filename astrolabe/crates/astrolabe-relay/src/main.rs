use astrolabe_relay::http::{HttpState, build_router};
use astrolabe_relay::{relay, writer};
use std::fs::{self, File, OpenOptions};
use std::net::SocketAddr;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, UnixListener};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;

fn state_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("ASTROLABE_STATE_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".local/state/astrolabe")
}

/// Short approval TTLs for manual testing. Test and debug builds only; a release relay never
/// reads it.
#[cfg(any(test, debug_assertions))]
fn approval_ttl_override() -> Option<Duration> {
    let raw = std::env::var("ASTROLABE_APPROVAL_TTL_MS").ok()?;
    match raw.parse::<u64>() {
        Ok(ms) if ms > 0 => Some(Duration::from_millis(ms)),
        _ => {
            astrolabe_relay::relay_log!(
                "[astrolabe-relay] ignoring ASTROLABE_APPROVAL_TTL_MS={raw:?}: expected a positive integer"
            );
            None
        }
    }
}

#[cfg(not(any(test, debug_assertions)))]
fn approval_ttl_override() -> Option<Duration> {
    None
}

/// Takes the single-instance lock (`relay.lock`, mode 0600, `flock(LOCK_EX|LOCK_NB)`).
/// `Ok(None)` means another relay holds it. The returned file must live as long as the
/// process: closing it releases the lock.
fn acquire_single_instance_lock(dir: &Path) -> std::io::Result<Option<File>> {
    let path = dir.join("relay.lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)?;
    // SAFETY: the fd belongs to `file`, which is open for the duration of the call.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(Some(file));
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
        return Ok(None);
    }
    Err(err)
}

/// How long a stopping relay waits for its tasks to stop before it exits anyway. Well under
/// [`LOCK_WAIT`], so a new relay waiting for the lock still gets it.
const TASKS_WAIT: Duration = Duration::from_secs(3);

/// Stops the state file writers when dropped (bounded by [`WRITERS_WAIT`]).
struct CloseWritersOnDrop(Vec<writer::FileWriter>);

impl Drop for CloseWritersOnDrop {
    // Blocks this thread up to WRITERS_WAIT; it runs only on the way out.
    fn drop(&mut self) {
        if !writer::close_all(&self.0, WRITERS_WAIT) {
            // Keep `relay.lock` held: a writer still running could land over a new relay's
            // files once the lock goes.
            astrolabe_relay::relay_log!(
                "[astrolabe-relay] a state file writer did not stop within {} s; exiting with the lock held",
                WRITERS_WAIT.as_secs()
            );
            std::process::exit(1);
        }
    }
}

/// How long exit waits for the state file writer threads to stop before exiting with
/// `relay.lock` still held.
const WRITERS_WAIT: Duration = Duration::from_secs(2);

/// How long a new relay waits for a stopping one to let go of `relay.lock`. A stopping relay
/// waits up to 2.5 s for its children; 10 s leaves room for a busy machine.
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// Whether a relay answers on `operator.sock`.
fn serving(op_sock: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(op_sock).is_ok()
}

/// Takes `relay.lock`, waiting while its holder is stopping. `Ok(None)` means another relay is
/// serving (or still holds the lock after `wait`), and this one should exit.
///
/// A relay that stops removes its sockets first and lets go of the lock last, at exit. A relay
/// started in that gap (the app starts one when `operator.sock` is gone) would find the lock
/// held and exit at once, and the start would fail. So while nobody answers on
/// `operator.sock`, it waits for the lock instead. Two relays starting together also land
/// here: the loser sees the winner's socket open and exits.
async fn wait_for_instance_lock(
    dir: &Path,
    op_sock: &Path,
    wait: Duration,
) -> std::io::Result<Option<File>> {
    let deadline = Instant::now() + wait;
    let mut waited = false;
    loop {
        if let Some(lock) = acquire_single_instance_lock(dir)? {
            if waited {
                astrolabe_relay::relay_log!("[astrolabe-relay] the stopping relay let go of relay.lock; starting");
            }
            return Ok(Some(lock));
        }
        if serving(op_sock) {
            astrolabe_relay::relay_log!(
                "[astrolabe-relay] relay already running (lock held on {}); exiting",
                dir.join("relay.lock").display()
            );
            return Ok(None);
        }
        if Instant::now() >= deadline {
            astrolabe_relay::relay_log!(
                "[astrolabe-relay] relay.lock is still held after {} s and nothing answers on {}; exiting. Find the holder with `lsof {}`",
                wait.as_secs(),
                op_sock.display(),
                dir.join("relay.lock").display()
            );
            return Ok(None);
        }
        if !waited {
            astrolabe_relay::relay_log!(
                "[astrolabe-relay] relay.lock is held but nothing answers on {}; waiting up to {} s for the stopping relay",
                op_sock.display(),
                wait.as_secs()
            );
            waited = true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Logs an `accept()` error and reports whether it is fatal. A transient one (aborted
/// connection, fd or memory pressure) backs off briefly and the relay keeps serving.
async fn accept_failed(socket: &str, err: &std::io::Error) -> bool {
    if relay::accept_error_is_fatal(err) {
        astrolabe_relay::relay_log!(
            "[astrolabe-relay] accept on {socket} failed fatally; shutting down. Error: {err}"
        );
        return true;
    }
    astrolabe_relay::relay_log!("[astrolabe-relay] accept on {socket} failed; retrying in 100 ms. Error: {err}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    false
}

/// Why the serve loop ended. Every reason runs the same clean shutdown; only the process exit
/// status differs (see `exit_status`).
#[derive(Debug, PartialEq, Eq)]
enum ExitReason {
    Signal,
    OperatorStop,
    Idle,
    /// An `accept()` on the named listener failed in a way that leaves it unusable.
    FatalAccept(&'static str),
}

/// The process result for a finished serve loop. A requested stop, a signal and an idle exit
/// are successful (exit 0), and the launchd agent (`KeepAlive` `SuccessfulExit=false`) leaves
/// the relay down. A listener the relay can no longer accept on is a failure (exit 1), so launchd
/// starts a fresh relay instead of leaving a daemon that serves nothing.
fn exit_status(reason: &ExitReason) -> Result<(), Box<dyn std::error::Error>> {
    match reason {
        ExitReason::Signal | ExitReason::OperatorStop | ExitReason::Idle => Ok(()),
        ExitReason::FatalAccept(socket) => Err(format!(
            "accept on {socket} failed fatally; exiting nonzero so a supervisor restarts the relay"
        )
        .into()),
    }
}

const USAGE: &str = "\
Usage: astrolabe-relay [--help | --version]

Runs the Astrolabe relay. It takes no arguments: settings come from the environment
(ASTROLABE_STATE_DIR, ASTROLABE_PORT) and from files in the state folder.

  -h, --help     print this help and exit
  --version      print the version, source commit and commit time and exit
";

/// What the command line asks for. Checked before any runtime, lock, or socket exists, so a
/// probe such as `--help` never starts a relay (cameronsjo/herdr-app#463).
#[derive(Debug, PartialEq, Eq)]
enum Cli {
    Run,
    Help,
    Version,
    Hold {
        session_id: String,
        state_dir: PathBuf,
    },
    Bad,
}

fn parse_hold_args(args: &[std::ffi::OsString]) -> Cli {
    let mut session_id: Option<String> = None;
    let mut state_dir: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let Some(arg) = args[i].to_str() else {
            return Cli::Bad;
        };
        if arg == "--session" {
            let Some(val) = args.get(i + 1).and_then(|v| v.to_str()) else {
                return Cli::Bad;
            };
            session_id = Some(val.to_string());
            i += 2;
        } else if let Some(val) = arg.strip_prefix("--session=") {
            session_id = Some(val.to_string());
            i += 1;
        } else if arg == "--state-dir" {
            let Some(val) = args.get(i + 1) else {
                return Cli::Bad;
            };
            state_dir = Some(PathBuf::from(val));
            i += 2;
        } else if let Some(val) = arg.strip_prefix("--state-dir=") {
            state_dir = Some(PathBuf::from(val));
            i += 1;
        } else {
            return Cli::Bad;
        }
    }
    match (session_id, state_dir) {
        (Some(sid), Some(dir))
            if relay::is_valid_session_id(&sid) && !dir.as_os_str().is_empty() =>
        {
            Cli::Hold {
                session_id: sid,
                state_dir: dir,
            }
        }
        _ => Cli::Bad,
    }
}

fn parse_cli<I: IntoIterator<Item = std::ffi::OsString>>(args: I) -> Cli {
    let args: Vec<_> = args.into_iter().collect();
    match args.as_slice() {
        [] => Cli::Run,
        [one] if one == "--help" || one == "-h" => Cli::Help,
        [one] if one == "--version" => Cli::Version,
        [first, rest @ ..] if first == "__hold" => parse_hold_args(rest),
        _ => Cli::Bad,
    }
}

#[tokio::main]
async fn run_hold(session_id: String, state_dir: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    astrolabe_relay::holder::run_holder_cli(&session_id, &state_dir).await?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    match parse_cli(std::env::args_os().skip(1)) {
        Cli::Run => run(),
        Cli::Hold {
            session_id,
            state_dir,
        } => run_hold(session_id, state_dir),
        Cli::Version => {
            println!(
                "astrolabe-relay {} ({}, {})",
                env!("CARGO_PKG_VERSION"),
                env!("ASTROLABE_RELAY_REV"),
                env!("ASTROLABE_BUILD_TIME")
            );
            Ok(())
        }
        Cli::Help => {
            print!("{USAGE}");
            std::process::exit(2);
        }
        Cli::Bad => {
            eprint!("{USAGE}");
            std::process::exit(2);
        }
    }
}

#[tokio::main]
async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let dir = state_dir();
    // Signal handlers go in before anything else: a signal that lands while the relay is still
    // starting (after its sockets exist, before the serve loop) is queued for the loop instead
    // of killing the process with the default action and leaving stale sockets behind.
    // A hangup (the terminal that started the relay closed) shuts down cleanly too.
    let mut sigint = signal(SignalKind::interrupt())?;
    let mut sigterm = signal(SignalKind::terminate())?;
    let mut sighup = signal(SignalKind::hangup())?;
    // First line of every run, before the lock: says which process and build wrote what follows.
    astrolabe_relay::relay_log!(
        "[astrolabe-relay] starting. Pid: {}, Version: {} ({}), StateDir: {}",
        std::process::id(),
        env!("CARGO_PKG_VERSION"),
        env!("ASTROLABE_RELAY_REV"),
        dir.display()
    );
    fs::create_dir_all(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;

    let op_sock = dir.join("operator.sock");
    // Before touching the sockets: a second relay must not unlink the live relay's sockets.
    let Some(_instance_lock) = wait_for_instance_lock(&dir, &op_sock, LOCK_WAIT).await? else {
        return Ok(());
    };

    if op_sock.exists() {
        let _ = fs::remove_file(&op_sock);
    }
    let egress_sock = dir.join("egress.sock");
    if egress_sock.exists() {
        let _ = fs::remove_file(&egress_sock);
    }

    // `hook.sock` (CAM-2611) is off unless ASTROLABE_HOOK_SOCK=1: until the app attributes
    // hook items to a terminal (H2), it would draw them with an Approve and claimed names.
    // A stale socket from a run that had it on is removed either way.
    let hook_sock = dir.join("hook.sock");
    if hook_sock.exists() {
        let _ = fs::remove_file(&hook_sock);
    }
    let hook_on = std::env::var("ASTROLABE_HOOK_SOCK").is_ok_and(|v| v == "1");

    let op_listener = UnixListener::bind(&op_sock)?;
    fs::set_permissions(&op_sock, fs::Permissions::from_mode(0o600))?;
    let egress_listener = UnixListener::bind(&egress_sock)?;
    fs::set_permissions(&egress_sock, fs::Permissions::from_mode(0o600))?;
    // The file mode is the only control on who may send operator requests off macOS, and the
    // first one on macOS: refuse to serve if it did not take.
    astrolabe_relay::peer_auth::verify_private_socket(&op_sock)?;
    astrolabe_relay::peer_auth::verify_private_socket(&egress_sock)?;
    let hook_listener = if hook_on {
        let l = UnixListener::bind(&hook_sock)?;
        fs::set_permissions(&hook_sock, fs::Permissions::from_mode(0o600))?;
        astrolabe_relay::peer_auth::verify_private_socket(&hook_sock)?;
        astrolabe_relay::relay_log!("[astrolabe-relay] hook.sock on: {}", hook_sock.display());
        Some(l)
    } else {
        astrolabe_relay::relay_log!("[astrolabe-relay] hook.sock off (set ASTROLABE_HOOK_SOCK=1 to serve it)");
        None
    };

    let port: u16 = std::env::var("ASTROLABE_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(48110);
    let idle_exit_secs: u64 = std::env::var("ASTROLABE_IDLE_EXIT_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(600);
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());

    // The operator's files in the 0700 state dir (allowed roots, CLAUDE_CONFIG_DIR) are read
    // by `binary_config`, never taken from the environment.
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    let handles = relay::start(relay::binary_config(
        &dir,
        Path::new(&home),
        port,
        approval_ttl_override(),
        euid,
    ))?;
    let state = handles.state;
    // Declared after `_instance_lock`, so it drops first: an early return below stops the
    // state file writers before the lock goes.
    let writers = relay::state_writers(&state);
    let _close_writers = CloseWritersOnDrop(writers.clone());
    let mut shutdown_rx = handles.shutdown_rx;
    let conns = handles.conns;
    {
        let st = state.lock().unwrap();
        astrolabe_relay::relay_log!(
            "[astrolabe-relay] approver policy: approve/deny only from {:?}",
            st.approver_policy.allowed_exes()
        );
    }

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let tcp_listener = TcpListener::bind(addr).await?;
    let allowed_roots = vec![
        PathBuf::from(&home).join("Projects"),
        PathBuf::from(&home).join("Documents"),
    ];
    let web_dist_dir = std::env::var("ASTROLABE_WEB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            // The web bundle sits beside the source this relay was built from.
            PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/dist"))
        });
    let textfold_addr =
        std::env::var("ASTROLABE_TEXTFOLD_ADDR").unwrap_or_else(|_| "127.0.0.1:8765".into());
    let (command_tx, mut command_rx) = mpsc::unbounded_channel();
    let router = {
        let st = state.lock().unwrap();
        build_router(HttpState {
            port,
            auth: Arc::clone(&st.auth),
            events_tx: st.events_tx.clone(),
            command_tx: Some(command_tx),
            event_log: st.event_log.clone(),
            allowed_roots,
            web_dist_dir,
            textfold_addr,
        })
    };
    let http_task = tokio::spawn(async move {
        if let Err(e) = axum::serve(tcp_listener, router).await {
            astrolabe_relay::relay_log!("[astrolabe-relay] http server error: {e}");
        }
    });

    let state_for_commands = Arc::clone(&state);
    let command_task = tokio::spawn(async move {
        while let Some(cmd) = command_rx.recv().await {
            relay::handle_client_command(&state_for_commands, cmd).await;
        }
    });

    astrolabe_relay::relay_log!(
        "[astrolabe-relay] listening on http://{addr}, {}, {}, and {} (idle_exit={}s)",
        op_sock.display(),
        egress_sock.display(),
        dir.join("session.sock").display(),
        idle_exit_secs
    );

    let mut idle_tick = tokio::time::interval(Duration::from_secs(30));
    idle_tick.tick().await;

    // Every way out of this loop falls through to relay::shutdown below, so pending
    // approvals are always resolved (child_exit, deny) and recorded before exit.
    let reason = loop {
        tokio::select! {
            _ = sigint.recv() => {
                astrolabe_relay::relay_log!("[astrolabe-relay] shutting down (SIGINT)");
                break ExitReason::Signal;
            }
            _ = sigterm.recv() => {
                astrolabe_relay::relay_log!("[astrolabe-relay] shutting down (SIGTERM)");
                break ExitReason::Signal;
            }
            _ = sighup.recv() => {
                astrolabe_relay::relay_log!("[astrolabe-relay] shutting down (SIGHUP)");
                break ExitReason::Signal;
            }
            _ = &mut shutdown_rx => {
                astrolabe_relay::relay_log!("[astrolabe-relay] shutting down (operator stop)");
                break ExitReason::OperatorStop;
            }
            _ = idle_tick.tick(), if idle_exit_secs > 0 => {
                let should_exit = {
                    let st = state.lock().unwrap();
                    let live = st.runtime.lock().unwrap().active_count();
                    let pending = st.approvals.pending_count();
                    live == 0 && pending == 0 && st.last_activity.elapsed().as_secs() >= idle_exit_secs
                };
                if should_exit {
                    astrolabe_relay::relay_log!("[astrolabe-relay] idle for {idle_exit_secs}s with 0 live sessions; exiting cleanly");
                    break ExitReason::Idle;
                }
            }
            res = op_listener.accept() => {
                let stream = match res {
                    Ok((stream, _)) => stream,
                    Err(e) => {
                        if accept_failed("operator.sock", &e).await {
                            break ExitReason::FatalAccept("operator.sock");
                        }
                        continue;
                    }
                };
                let st = Arc::clone(&state);
                conns.spawn(async move {
                    if let Err(e) = relay::handle_operator_conn(stream, st).await {
                        astrolabe_relay::relay_log!("[astrolabe-relay] operator conn error: {e}");
                    }
                });
            }
            res = async {
                match &hook_listener {
                    Some(l) => l.accept().await,
                    None => std::future::pending().await,
                }
            } => {
                let stream = match res {
                    Ok((stream, _)) => stream,
                    Err(e) => {
                        if accept_failed("hook.sock", &e).await {
                            break ExitReason::FatalAccept("hook.sock");
                        }
                        continue;
                    }
                };
                let st = Arc::clone(&state);
                conns.spawn(async move {
                    if let Err(e) = relay::handle_hook_conn(stream, st).await {
                        astrolabe_relay::relay_log!("[astrolabe-relay] hook conn error: {e}");
                    }
                });
            }
            res = egress_listener.accept() => {
                let stream = match res {
                    Ok((stream, _)) => stream,
                    Err(e) => {
                        if accept_failed("egress.sock", &e).await {
                            break ExitReason::FatalAccept("egress.sock");
                        }
                        continue;
                    }
                };
                let st = Arc::clone(&state);
                conns.spawn(async move {
                    if let Err(e) = relay::handle_egress_conn(stream, st).await {
                        astrolabe_relay::relay_log!("[astrolabe-relay] egress conn error: {e}");
                    }
                });
            }
        }
    };

    // Stop taking requests before the slow part of shutdown. A request accepted now would get
    // no answer, and a client that still finds a socket here thinks the relay is up and starts
    // no other. With the files gone, the app starts a new relay, which waits for `relay.lock`.
    // `session.sock`'s listener lives in its task until the tasks are aborted below; only
    // connections already queued there can still arrive, and they get the usual checks.
    let _ = fs::remove_file(&op_sock);
    let _ = fs::remove_file(&egress_sock);
    if hook_listener.is_some() {
        let _ = fs::remove_file(&hook_sock);
    }
    let _ = fs::remove_file(dir.join("session.sock"));
    drop(op_listener);
    drop(egress_listener);
    drop(hook_listener);

    let started = Instant::now();
    let killed = relay::shutdown(&state).await;
    if killed > 0 {
        astrolabe_relay::relay_log!(
            "[astrolabe-relay] terminated {killed} leaf session(s) in {} ms",
            started.elapsed().as_millis()
        );
    }
    http_task.abort();
    // Wait for the abort so the port is free before `relay.lock` is let go: a relay waiting
    // for the lock binds the same port next.
    let _ = http_task.await;
    command_task.abort();
    // Background tasks first (the session.sock listener among them, so it starts no more
    // connection tasks), then every connection task. Each is awaited, so nothing the relay
    // runs writes after this point, and `relay.lock` goes only after (CAM-2823).
    for task in &handles.tasks {
        task.abort();
    }
    // A task stops at its next await; one stuck in blocking code would hold `relay.lock`
    // forever, so the wait is bounded (a new relay waits only `LOCK_WAIT` for the lock).
    let finished = tokio::time::timeout(TASKS_WAIT, async {
        for task in handles.tasks {
            let _ = task.await;
        }
        let _ = command_task.await;
        conns.finish().await;
    })
    .await;
    // Nothing the relay awaits appends from here, so the event log's clean-stop marker goes
    // down again (an aborted approval task may have recorded its end past shutdown's). Not
    // past a stuck task, which may hold the state lock: the next start then skips ahead.
    if finished.is_ok() {
        relay::mark_event_log_clean(&state.lock().unwrap_or_else(|p| p.into_inner()));
    }
    // The state file writers run on their own threads: stop them too, so no write lands
    // over a new relay's files once the lock is gone (CAM-2820).
    let closing = writers.clone();
    let writers_closed = finished.is_ok()
        && tokio::task::spawn_blocking(move || writer::close_all(&closing, WRITERS_WAIT))
            .await
            .unwrap_or(false);
    if finished.is_ok() && !writers_closed {
        astrolabe_relay::relay_log!(
            "[astrolabe-relay] a state file writer did not stop within {} s; exiting anyway",
            WRITERS_WAIT.as_secs()
        );
    }
    if finished.is_err() || !writers_closed {
        if finished.is_err() {
            astrolabe_relay::relay_log!(
                "[astrolabe-relay] a task did not stop within {} s; exiting anyway",
                TASKS_WAIT.as_secs()
            );
        }
        // Exit the process here, with the lock still held: returning would let go of
        // `relay.lock` while the stuck task's thread lives on, and dropping the runtime
        // waits for that thread.
        if let Err(e) = exit_status(&reason) {
            astrolabe_relay::relay_log!("[astrolabe-relay] {e}");
            std::process::exit(1);
        }
        std::process::exit(0);
    }
    exit_status(&reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A short scratch dir: a Unix socket path must fit in 104 bytes, and macOS `$TMPDIR` is
    /// already about 50.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("am-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_an_empty_command_line_runs_the_relay() {
        let cli = |args: &[&str]| parse_cli(args.iter().map(std::ffi::OsString::from));
        assert_eq!(cli(&[]), Cli::Run);
        assert_eq!(cli(&["--help"]), Cli::Help);
        assert_eq!(cli(&["-h"]), Cli::Help);
        assert_eq!(cli(&["--version"]), Cli::Version);
        for bad in [
            &["help"][..],
            &["-v"],
            &["--help", "--version"],
            &["--version", "x"],
            &[""],
            &["__hold"],
            &["__hold", "--session", "bad id", "--state-dir", "/tmp"],
            &["__hold", "--session", "cc-1"],
        ] {
            assert_eq!(cli(bad), Cli::Bad, "{bad:?}");
        }
        assert_eq!(
            cli(&["__hold", "--session", "cc-1", "--state-dir", "/tmp/st"]),
            Cli::Hold {
                session_id: "cc-1".into(),
                state_dir: PathBuf::from("/tmp/st"),
            }
        );
        assert_eq!(
            cli(&["__hold", "--session=cc-2", "--state-dir=/tmp/st"]),
            Cli::Hold {
                session_id: "cc-2".into(),
                state_dir: PathBuf::from("/tmp/st"),
            }
        );
    }

    #[tokio::test]
    async fn a_new_relay_waits_for_a_stopping_relay_to_let_go_of_the_lock() {
        let dir = scratch("handover");
        let held = acquire_single_instance_lock(&dir)
            .unwrap()
            .expect("first lock");
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            drop(held);
        });
        let started = Instant::now();
        let lock = wait_for_instance_lock(&dir, &dir.join("operator.sock"), Duration::from_secs(5))
            .await
            .unwrap();
        assert!(
            lock.is_some(),
            "the lock was let go, so the new relay must get it"
        );
        assert!(
            started.elapsed() >= Duration::from_millis(150),
            "it must have waited"
        );
        release.await.unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_new_relay_exits_at_once_when_another_one_serves() {
        let dir = scratch("serving");
        let _held = acquire_single_instance_lock(&dir)
            .unwrap()
            .expect("first lock");
        let op_sock = dir.join("operator.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&op_sock).unwrap();
        let started = Instant::now();
        let lock = wait_for_instance_lock(&dir, &op_sock, Duration::from_secs(5))
            .await
            .unwrap();
        assert!(lock.is_none());
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "a serving relay needs no wait"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_new_relay_gives_up_when_the_lock_is_never_let_go() {
        let dir = scratch("stuck");
        let _held = acquire_single_instance_lock(&dir)
            .unwrap()
            .expect("first lock");
        let lock =
            wait_for_instance_lock(&dir, &dir.join("operator.sock"), Duration::from_millis(200))
                .await
                .unwrap();
        assert!(lock.is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_fatal_accept_error_exits_nonzero() {
        for socket in ["operator.sock", "hook.sock", "egress.sock"] {
            let err = exit_status(&ExitReason::FatalAccept(socket))
                .expect_err("a fatal accept error must not read as a clean exit");
            assert!(err.to_string().contains(socket), "{err}");
        }
    }

    #[test]
    fn a_requested_stop_a_signal_and_an_idle_exit_are_clean() {
        for reason in [
            ExitReason::Signal,
            ExitReason::OperatorStop,
            ExitReason::Idle,
        ] {
            assert!(exit_status(&reason).is_ok(), "{reason:?}");
        }
    }
}
