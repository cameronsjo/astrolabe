//! FORK(astrolabe): start the Astrolabe relay when a Chat start finds it down.
//!
//! The relay exits by itself after 10 idle minutes with no live session, so
//! "not running" is its normal resting state, and the first Chat start of a
//! sitting used to fail with a bare connect error (cameronsjo/herdr-app#233).
//! `astrolabe-ctl` already starts it on first use; this does the same from the
//! app, with two differences that close cameronsjo/astrolabe#3 for this path:
//!
//! - The binary is the one fixed path the peer check trusts
//!   ([`super::astrolabe::relay_exe`]: `<passwd home>/.local/bin/astrolabe-relay`),
//!   never a path from the environment.
//! - The relay gets a cleared environment: `HOME` from the password database,
//!   a fixed `PATH` (so it finds `claude` and `pi` however the app was
//!   launched), and only `TMPDIR`, `USER`, `LOGNAME`, `LANG` and `SHELL` from
//!   the app. No `ASTROLABE_*` setting reaches it, so it runs on its defaults.
//!
//! The start request itself still goes through the normal peer check, so a
//! process that took the socket in the meantime is refused as before.
//!
//! Before it starts the relay, it runs the relay installer bundled in the app
//! (`<passwd home>/Applications/Astrolabe.app/Contents/Helpers/astrolabe-ctl
//! stack install-relay --actor app`), which copies a newer signed relay trio
//! into `~/.local/bin`. Whatever the installer does (installs, defers,
//! refuses, fails, hangs past [`INSTALL_TIMEOUT`], or is missing), the relay
//! at [`super::astrolabe::relay_exe`] is started afterwards as before.

// Only macOS starts the relay (`start_session`); elsewhere these are kept for the tests.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long to wait for a started relay's `operator.sock` to accept. A busy Mac
/// can take more than 5 s; herdr core's client waits 15 s for the same reason.
pub const READY_TIMEOUT: Duration = Duration::from_secs(15);

/// How long the app waits for the relay installer before killing it and
/// starting the installed relay anyway. A normal run takes well under a second.
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(20);

/// Variables passed from the app to the relay as they are. Everything else is cleared.
const PASSED: &[&str] = &["TMPDIR", "USER", "LOGNAME", "LANG", "SHELL"];

/// Whether nothing is listening on `sock`: the file is gone, or left behind
/// by a relay that exited. Any other error (a permission problem) is not
/// "down", and nothing is started for it. On macOS a full listen queue also
/// reads as refused; the extra relay that starts then finds `relay.lock` held
/// and exits before it touches the sockets.
pub fn is_down(sock: &Path) -> bool {
    match std::os::unix::net::UnixStream::connect(sock) {
        Ok(_) => false,
        Err(e) => matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused),
    }
}

/// The relay's `PATH`: the account's own tool folders, then Homebrew, then the system.
pub fn relay_path(home: &Path) -> String {
    let home = home.display();
    format!("{home}/.local/bin:{home}/.local/share/mise/shims:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin")
}

/// The relay's whole environment, from `home` and the app's own variables (`app_env`).
pub fn relay_env(home: &Path, app_env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Vec<(String, std::ffi::OsString)> {
    let mut env = vec![
        ("HOME".to_owned(), home.as_os_str().to_owned()),
        ("PATH".to_owned(), relay_path(home).into()),
    ];
    for key in PASSED {
        if let Some(value) = app_env(key) {
            env.push(((*key).to_owned(), value));
        }
    }
    env
}

/// Starts `relay` detached, with the environment above, its stderr appended to
/// `<state dir>/relay.stderr.log` (where `astrolabe-ctl` puts it), then waits
/// up to `ready` for `sock` to accept. A relay already running (another start
/// won the race) holds `relay.lock`, and the new one exits; the wait still
/// sees the running one.
pub fn start(relay: &Path, home: &Path, state_dir: &Path, sock: &Path, ready: Duration) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    if !relay.is_file() {
        return Err(format!(
            "the Astrolabe relay is not running and is not installed at {}; install it with `just install` in the astrolabe repo",
            relay.display()
        ));
    }
    let stderr = log_file(state_dir);
    let mut child = Command::new(relay)
        .env_clear()
        .envs(relay_env(home, |k| std::env::var_os(k)))
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        // Its own process group: a signal to the app's group never reaches it.
        .process_group(0)
        .spawn()
        .map_err(|e| format!("could not start the Astrolabe relay {}: {e}", relay.display()))?;
    // Reap it when it exits (idle exit, or a lost lock race), so no zombie is left.
    let _ = std::thread::Builder::new().name("astrolabe-relay-reap".into()).spawn(move || {
        let _ = child.wait();
    });
    wait_ready(sock, ready)
}

/// The relay installer inside the everyday app bundle. A fixed path under the
/// account's home, like [`super::astrolabe::relay_exe`]; never from the environment.
pub fn installer_path(home: &Path) -> PathBuf {
    home.join("Applications/Astrolabe.app/Contents/Helpers/astrolabe-ctl")
}

/// Runs the installer with the relay's cleared environment, its stderr
/// appended to `relay.stderr.log`, killed after `timeout`. Returns what
/// happened, for the log; every outcome is fine for the caller.
pub fn run_installer(ctl: &Path, home: &Path, state_dir: &Path, timeout: Duration) -> Result<String, String> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    if !ctl.is_file() {
        return Ok(format!("no relay installer at {}", ctl.display()));
    }
    let mut child = Command::new(ctl)
        .args(["stack", "install-relay", "--actor", "app"])
        .env_clear()
        .envs(relay_env(home, |k| std::env::var_os(k)))
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log_file(state_dir))
        .process_group(0)
        .spawn()
        .map_err(|e| format!("could not run the relay installer {}: {e}", ctl.display()))?;
    match exited_within(&child, timeout) {
        Ok(true) => {}
        Ok(false) => {
            kill_group(&mut child);
            return Err(format!("relay installer did not finish within {}s; killed", timeout.as_secs()));
        }
        Err(e) => {
            kill_group(&mut child);
            return Err(format!("waiting for the relay installer failed: {e}; killed"));
        }
    }
    let status = child.wait().map_err(|e| format!("waiting for the relay installer failed: {e}"))?;
    match status.code() {
        Some(0) => Ok("relay installer: installed or unchanged".into()),
        Some(3) => Ok("relay installer: deferred (see relay.stderr.log)".into()),
        Some(4) => Err("relay installer refused the bundled relay (see relay.stderr.log)".into()),
        _ => Err(format!("relay installer failed: {status} (see relay.stderr.log)")),
    }
}

/// Blocks until `child` exits (`true`) or `timeout` passes (`false`). The child is left for the
/// caller to reap, so [`kill_group`] still names the right group.
fn exited_within(child: &std::process::Child, timeout: Duration) -> std::io::Result<bool> {
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    // It ends with the child, so after a timeout with kill_group.
    std::thread::Builder::new().name("astrolabe-installer-wait".into()).spawn(move || {
        let ended = loop {
            // SAFETY: an all-zero siginfo_t is a valid out-parameter for waitid.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: info is valid for the call. WNOWAIT leaves the child unreaped.
            if unsafe { libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOWAIT) } == 0 {
                break Ok(());
            }
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::Interrupted {
                break Err(e);
            }
        };
        let _ = tx.send(ended);
    })?;
    rx.recv_timeout(timeout).map_or(Ok(false), |ended| ended.map(|()| true))
}

/// Kills the installer's whole process group (it was spawned with `process_group(0)`, so the
/// group id is its pid), so nothing it started keeps renaming files after the timeout, then
/// reaps it. The installer's `--version` probes run in groups of their own; they change nothing
/// and are not reached here.
fn kill_group(child: &mut std::process::Child) {
    match libc::pid_t::try_from(child.id()) {
        // SAFETY: killpg takes plain integers and touches no memory; the group is the
        // installer's own, created at spawn, and the child is not yet reaped, so its pid (the
        // group id) cannot have been reused.
        Ok(pgid) if pgid > 0 => unsafe {
            libc::killpg(pgid, libc::SIGKILL);
        },
        _ => {}
    }
    // Also the direct child, in case the group signal could not be sent.
    let _ = child.kill();
    let _ = child.wait();
}

/// Runs `install` unless `ran` says it did already, and sets `ran`.
fn once(ran: &Cell<bool>, install: impl FnOnce() -> Result<String, String>) -> Result<String, String> {
    if ran.replace(true) {
        return Ok("the relay installer already ran for this start".into());
    }
    install()
}

/// Runs `install`, logs its result, then runs `start` whatever the result was.
pub fn install_then_start(install: impl FnOnce() -> Result<String, String>, start: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    match install() {
        Ok(msg) => tracing::info!("astrolabe: {msg}"),
        Err(msg) => tracing::warn!("astrolabe: {msg}; starting the installed relay"),
    }
    start()
}

fn log_file(state_dir: &Path) -> std::process::Stdio {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(state_dir);
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(state_dir.join("relay.stderr.log"))
        .map(std::process::Stdio::from)
        .unwrap_or_else(|_| std::process::Stdio::null())
}

/// Polls `sock` until it accepts or `ready` passes.
pub fn wait_ready(sock: &Path, ready: Duration) -> Result<(), String> {
    let deadline = Instant::now() + ready;
    loop {
        if std::os::unix::net::UnixStream::connect(sock).is_ok() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "started the Astrolabe relay, but {} did not open within {}s; see relay.stderr.log in that folder (if it could be opened)",
                sock.display(),
                ready.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Starts the account's relay when `sock` has no listener. Blocking: call it off the UI thread.
/// The installer runs at most once per `installer_ran`: a session start that has to start the
/// relay a second time does not wait for it again.
pub fn ensure_running(sock: &Path, installer_ran: &Cell<bool>) -> Result<(), String> {
    if !is_down(sock) {
        return Ok(());
    }
    let home: PathBuf = super::astrolabe::account_home()?;
    let state_dir = super::astrolabe::state_dir()?;
    let relay = super::astrolabe::relay_exe()?;
    tracing::info!("astrolabe: relay is not running; installing the bundled relay if newer, then starting {}", relay.display());
    // FORK(astrolabe): the bundled relay installer runs first; any outcome still starts the installed relay.
    install_then_start(
        || once(installer_ran, || run_installer(&installer_path(&home), &home, &state_dir, INSTALL_TIMEOUT)),
        || start(&relay, &home, &state_dir, sock, READY_TIMEOUT),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    fn scratch(tag: &str) -> PathBuf {
        let dir = crate::test_tmp().join(format!("astrolabe-autostart-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_missing_or_stale_socket_is_down_and_a_listener_is_not() {
        let dir = scratch("down");
        let sock = dir.join("operator.sock");
        assert!(is_down(&sock), "no file");
        let listener = UnixListener::bind(&sock).unwrap();
        assert!(!is_down(&sock), "listening");
        drop(listener);
        assert!(sock.exists(), "the file stays after the listener goes");
        assert!(is_down(&sock), "stale file");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_relay_gets_a_fixed_path_and_no_astrolabe_settings() {
        let home = Path::new("/Users/op");
        let env = relay_env(home, |k| match k {
            "TMPDIR" => Some("/var/folders/x/T/".into()),
            "ASTROLABE_RELAY_BIN" | "ASTROLABE_STATE_DIR" | "PATH" => Some("/evil".into()),
            _ => None,
        });
        let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["HOME", "PATH", "TMPDIR"]);
        assert_eq!(env[0].1, "/Users/op");
        assert!(env[1].1.to_str().unwrap().starts_with("/Users/op/.local/bin:"));
        assert!(env[1].1.to_str().unwrap().contains(":/opt/homebrew/bin:"));
        assert!(!env.iter().any(|(_, v)| v == "/evil"));
    }

    #[test]
    fn a_relay_that_is_not_installed_says_how_to_install_it() {
        let dir = scratch("missing");
        let err = start(&dir.join("astrolabe-relay"), &dir, &dir, &dir.join("operator.sock"), Duration::from_millis(10)).unwrap_err();
        assert!(err.contains("not installed"), "{err}");
        assert!(err.contains("just install"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    // macOS only: Linux can fail an exec of a just-written file with ETXTBSY while
    // other test threads fork, and the app starts no relay there anyway.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_started_relay_is_waited_for_and_gets_the_cleared_environment() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("start");
        let sock = dir.join("operator.sock");
        let out = dir.join("env.txt");
        // A stand-in relay: records its environment, then opens the socket.
        let relay = dir.join("astrolabe-relay");
        std::fs::write(
            &relay,
            format!(
                "#!/usr/bin/env python3\nimport os, socket, time\nopen({out:?}, 'w').write('\\n'.join(sorted(os.environ)))\ns = socket.socket(socket.AF_UNIX)\ns.bind({sock:?})\ns.listen(1)\ntime.sleep(5)\n",
                out = out.display().to_string(),
                sock = sock.display().to_string(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&relay, std::fs::Permissions::from_mode(0o755)).unwrap();
        // The stand-in runs under the relay's fixed PATH, so look for python3 there.
        if std::process::Command::new("python3").arg("--version").env("PATH", relay_path(&dir)).output().is_err() {
            return;
        }
        start(&relay, &dir, &dir, &sock, Duration::from_secs(5)).unwrap();
        let names = std::fs::read_to_string(&out).unwrap();
        let names: Vec<&str> = names.lines().collect();
        assert!(names.contains(&"HOME") && names.contains(&"PATH"), "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with("ASTROLABE_")), "{names:?}");
        assert!(names.iter().all(|n| ["HOME", "PATH", "TMPDIR", "USER", "LOGNAME", "LANG", "SHELL", "__CF_USER_TEXT_ENCODING", "PWD", "LC_CTYPE"].contains(n)), "{names:?}");
        assert!(dir.join("relay.stderr.log").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_installer_error_still_starts_the_relay() {
        for result in [
            Err("relay installer refused the bundled relay's signature".to_owned()),
            Err("relay installer did not finish within 20s; killed".to_owned()),
            Err("could not run the relay installer".to_owned()),
            Ok("relay installer: deferred".to_owned()),
            Ok("no relay installer at /x".to_owned()),
        ] {
            let mut started = false;
            let got = install_then_start(|| result.clone(), || {
                started = true;
                Ok(())
            });
            assert!(got.is_ok(), "{result:?}");
            assert!(started, "the relay was not started after {result:?}");
        }
        // The start's own failure is what the caller sees.
        let got = install_then_start(|| Err("x".into()), || Err("start failed".into()));
        assert_eq!(got.unwrap_err(), "start failed");
    }

    #[test]
    fn the_installer_is_the_bundled_ctl_and_a_missing_one_is_skipped() {
        let home = Path::new("/Users/op");
        assert_eq!(installer_path(home), Path::new("/Users/op/Applications/Astrolabe.app/Contents/Helpers/astrolabe-ctl"));
        let dir = scratch("noinstaller");
        let msg = run_installer(&dir.join("astrolabe-ctl"), &dir, &dir, Duration::from_millis(10)).unwrap();
        assert!(msg.contains("no relay installer"), "{msg}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_installer_runs_once_per_session_start_whatever_it_did() {
        for result in [Ok("installed".to_owned()), Err("killed".to_owned())] {
            let (ran, runs, starts) = (Cell::new(false), Cell::new(0), Cell::new(0));
            for _ in 0..2 {
                install_then_start(
                    || {
                        once(&ran, || {
                            runs.set(runs.get() + 1);
                            result.clone()
                        })
                    },
                    || {
                        starts.set(starts.get() + 1);
                        Ok(())
                    },
                )
                .unwrap();
            }
            assert_eq!((runs.get(), starts.get()), (1, 2), "{result:?}");
        }
    }

    /// `/bin/sh` stands in for the installer: its first argument, `stack`, is then a script in
    /// the folder it runs in, so nothing just written is executed (ETXTBSY on Linux).
    #[test]
    fn the_installer_wait_ends_with_the_child_or_at_the_timeout() {
        let dir = scratch("installer-wait");
        let run = |body: &str, timeout| {
            std::fs::write(dir.join("stack"), body).unwrap();
            run_installer(Path::new("/bin/sh"), &dir, &dir, timeout)
        };
        let long = Duration::from_secs(30);
        assert!(run("[ \"$*\" = 'install-relay --actor app' ]", long).unwrap().contains("installed or unchanged"));
        assert!(run("exit 3", long).unwrap().contains("deferred"));
        assert!(run("exit 4", long).unwrap_err().contains("refused"));
        assert!(run("exit 1", long).unwrap_err().contains("failed"));
        let t = Instant::now();
        assert!(run("sleep 20", Duration::from_millis(200)).unwrap_err().contains("killed"));
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
        std::fs::remove_dir_all(dir).unwrap();
    }

    // macOS only, for the same ETXTBSY reason as the start test below.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_hung_installer_is_killed_at_the_timeout_and_exit_codes_map() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("installer");
        let ctl = dir.join("astrolabe-ctl");
        let write = |body: &str| {
            std::fs::write(&ctl, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&ctl, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        write("sleep 30");
        let t = Instant::now();
        let err = run_installer(&ctl, &dir, &dir, Duration::from_millis(300)).unwrap_err();
        assert!(err.contains("killed"), "{err}");
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        write("exit 3");
        assert!(run_installer(&ctl, &dir, &dir, Duration::from_secs(5)).unwrap().contains("deferred"));
        // A child the installer started (its rename loop, say) dies with it at the timeout.
        let ticks = dir.join("ticks");
        write(&format!("(i=0; while [ $i -lt 200 ]; do echo t >> '{}'; i=$((i+1)); sleep 0.05; done) &\nwait", ticks.display()));
        let err = run_installer(&ctl, &dir, &dir, Duration::from_millis(300)).unwrap_err();
        assert!(err.contains("killed"), "{err}");
        let count = || std::fs::read_to_string(&ticks).unwrap_or_default().lines().count();
        let at_kill = count();
        assert!(at_kill > 0, "the installer's child never ran");
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(count(), at_kill, "the installer's child kept running after the timeout");
        write("exit 4");
        assert!(run_installer(&ctl, &dir, &dir, Duration::from_secs(5)).unwrap_err().contains("refused"));
        write("[ \"$*\" = 'stack install-relay --actor app' ] || exit 9");
        assert!(run_installer(&ctl, &dir, &dir, Duration::from_secs(5)).is_ok(), "the installer got other arguments");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_relay_that_never_opens_its_socket_times_out_with_where_to_look() {
        let dir = scratch("never");
        let err = wait_ready(&dir.join("operator.sock"), Duration::from_millis(100)).unwrap_err();
        assert!(err.contains("relay.stderr.log"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
