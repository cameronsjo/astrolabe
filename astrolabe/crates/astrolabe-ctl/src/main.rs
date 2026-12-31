mod asks;
mod desk;
mod install;
mod mcp;
mod phone;
mod stack;

use astrolabe_protocol::{HarnessKind, OperatorRequest, OperatorResponse};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

fn state_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ASTROLABE_STATE_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(mcp::passwd_home)
        .unwrap_or_else(|| PathBuf::from("/"));
    home.join(".local/state/astrolabe")
}

fn socket_path() -> PathBuf {
    state_dir().join("operator.sock")
}

fn relay_binary() -> PathBuf {
    if let Ok(bin) = std::env::var("ASTROLABE_RELAY_BIN") {
        return PathBuf::from(bin);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("astrolabe-relay");
        if sibling.exists() {
            return sibling;
        }
    }
    PathBuf::from("astrolabe-relay")
}

/// Mirror `hc connect` starting `herdr-core`: spawn `astrolabe-relay` detached on first use
/// (the relay needs no LaunchAgent, though `scripts/install.sh` installs one that keeps it up)
/// and wait briefly for `operator.sock` to accept connections.
fn connect_or_autostart(sock: &Path, allow_autostart: bool) -> std::io::Result<UnixStream> {
    if let Ok(stream) = UnixStream::connect(sock) {
        return Ok(stream);
    }
    if !allow_autostart {
        return UnixStream::connect(sock);
    }

    let dir = state_dir();
    let _ = fs::create_dir_all(&dir);
    let log_path = dir.join("relay.stderr.log");
    let stderr_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());

    Command::new(relay_binary())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr_file)
        .spawn()?;

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Ok(stream) = UnixStream::connect(sock) {
            return Ok(stream);
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    UnixStream::connect(sock)
}

/// Drops `--scope <v>` and `--scope=<v>` from `args`. The needs-you mod passes a scope,
/// but the relay grants only the scope of the option it listed, so the flag carries nothing.
fn strip_scope_flag(args: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::with_capacity(args.len());
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--scope" {
            iter.next().ok_or("--scope needs a value")?;
        } else if !arg.starts_with("--scope=") {
            out.push(arg.clone());
        }
    }
    Ok(out)
}

const NEW_USAGE: &str = "usage: astrolabe-ctl new --harness <claude|pi> [--folder <path>] [--space <name>] [--model <model>] [--mode <permission-mode>]\n(the relay refuses this: only the herdr-app GUI may start a session)";

/// `astrolabe-ctl new …` to a `session_new` request. A relative `--folder` is made absolute
/// against this process's working directory, since the relay runs elsewhere.
fn parse_new(args: &[String]) -> Result<OperatorRequest, String> {
    let mut harness = None;
    let (mut folder, mut space, mut model, mut mode) = (None, None, None, None);
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let slot = match flag {
            "--harness" => &mut harness,
            "--folder" => &mut folder,
            "--space" => &mut space,
            "--model" => &mut model,
            "--mode" => &mut mode,
            other => return Err(format!("unknown argument {other:?}\n{NEW_USAGE}")),
        };
        let value = match inline {
            Some(v) => v,
            None => iter
                .next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value\n{NEW_USAGE}"))?,
        };
        *slot = Some(value);
    }
    let harness = match harness.as_deref() {
        Some("claude") | Some("claude-code") => HarnessKind::ClaudeCode,
        Some("pi") => HarnessKind::Pi,
        Some("codex") => HarnessKind::Codex,
        Some("acp") => HarnessKind::Acp,
        Some(other) => {
            return Err(format!(
                "--harness must be claude, pi, codex, or acp, not {other:?}\n{NEW_USAGE}"
            ));
        }
        None => return Err(format!("--harness is required\n{NEW_USAGE}")),
    };
    let folder = match folder {
        Some(f) if Path::new(&f).is_relative() => Some(
            std::env::current_dir()
                .map_err(|e| format!("cannot resolve relative --folder {f:?}: {e}"))?
                .join(&f)
                .to_string_lossy()
                .into_owned(),
        ),
        other => other,
    };
    Ok(OperatorRequest::SessionNew {
        harness,
        folder,
        space,
        model,
        permission_mode: mode,
        preset: None,
        worktree: false,
        allow_folder: None,
    })
}

fn parse_args(args: &[String]) -> Result<OperatorRequest, String> {
    if args.first().map(String::as_str) == Some("new") {
        return parse_new(&args[1..]);
    }
    let args = strip_scope_flag(args)?;
    let args = args.as_slice();
    match args.first().map(String::as_str) {
        Some("status") => Ok(OperatorRequest::Status),
        Some("ps") => Ok(OperatorRequest::Ps),
        Some("stop") => Ok(OperatorRequest::Stop),
        Some("kill") => {
            let sid = args.get(1).ok_or("usage: astrolabe-ctl kill <sessionId>")?;
            Ok(OperatorRequest::Kill {
                session_id: sid.clone(),
            })
        }
        Some("approve") => {
            let id = args
                .get(1)
                .ok_or("usage: astrolabe-ctl approve <id> [option_id] [--scope <v>]")?;
            let option_id = args.get(2).cloned().unwrap_or_else(|| "allow".into());
            // No "shown" text: the relay refuses any Approve from astrolabe-ctl anyway
            // (only the herdr-app GUI may approve), and would refuse this one for it too.
            Ok(OperatorRequest::Approve {
                id: id.clone(),
                option_id,
                scope: None,
                shown: None,
            })
        }
        Some("deny") => {
            const USAGE: &str = "usage: astrolabe-ctl deny <id> [--reason <text>]";
            let id = args.get(1).ok_or(USAGE)?;
            let reason = match args.get(2).map(String::as_str) {
                None => None,
                Some("--reason") if args.len() == 4 => Some(args[3].clone()),
                Some(_) => return Err(USAGE.into()),
            };
            Ok(OperatorRequest::Deny {
                id: id.clone(),
                reason,
            })
        }
        Some("pane-url") => {
            let scope = args
                .get(1)
                .ok_or("usage: astrolabe-ctl pane-url <session|doc> <target>")?;
            let target = args
                .get(2)
                .ok_or("usage: astrolabe-ctl pane-url <session|doc> <target>")?;
            Ok(OperatorRequest::MintPaneNonce {
                scope: scope.clone(),
                target: target.clone(),
            })
        }
        Some("handoff") => match (args.get(1).map(String::as_str), args.get(2)) {
            (Some("to-terminal"), Some(sid)) => Ok(OperatorRequest::HandoffToTerminal {
                session_id: sid.clone(),
            }),
            (Some("to-ui"), Some(sid)) => Ok(OperatorRequest::HandoffToUi {
                session_id: sid.clone(),
            }),
            _ => Err("usage: astrolabe-ctl handoff <to-terminal|to-ui> <sessionId>".into()),
        },
        _ => Err(
            "usage: astrolabe-ctl <status|ps|kill <sessionId>|stop|stack <verb>|approve <id> [option] [--scope <v>]|deny <id> [--reason <text>]|pane-url <session|doc> <target>|handoff <to-terminal|to-ui> <sessionId>>"
                .into(),
        ),
    }
}

const STACK_USAGE: &str = "usage: astrolabe-ctl stack <status [--json]|upgrade [--dry-run] [--release-hold]|install-relay [--actor app|stack-upgrade|cli] [--force-dev] [--stop-idle]|rollback|release-hold>";

/// `astrolabe-ctl stack …` to the installer's options, or a usage error.
fn parse_install_flags(args: &[String]) -> Result<install::Mode, String> {
    let mut mode = install::Mode {
        actor: install::Actor::Cli,
        force_dev: false,
        stop_idle: false,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--force-dev" => mode.force_dev = true,
            "--stop-idle" => mode.stop_idle = true,
            "--actor" => {
                mode.actor = match iter.next().map(String::as_str) {
                    Some("app") => install::Actor::App,
                    Some("stack-upgrade") => install::Actor::StackUpgrade,
                    Some("cli") => install::Actor::Cli,
                    other => {
                        return Err(format!(
                            "--actor must be app, stack-upgrade or cli, not {other:?}\n{STACK_USAGE}"
                        ));
                    }
                }
            }
            other => return Err(format!("unknown argument {other:?}\n{STACK_USAGE}")),
        }
    }
    Ok(mode)
}

/// `ASTROLABE_STATE_DIR` when it is set to a folder other than `default`. The stack verbs use
/// only the account's own folders, so they would not see a relay running from that one.
fn foreign_state_dir(set: Option<std::ffi::OsString>, default: &Path) -> Option<PathBuf> {
    set.filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|dir| dir != default)
}

/// What to say about `ASTROLABE_STATE_DIR` (`set`) before a stack verb: nothing when it is
/// unset or the account's own `state`, a refusal (`Err`) for a verb that changes something, and
/// a note (`Ok`) for one that only reads.
fn state_dir_note(
    set: Option<std::ffi::OsString>,
    state: &Path,
    read_only: bool,
) -> Result<Option<String>, String> {
    let Some(dir) = foreign_state_dir(set, state) else {
        return Ok(None);
    };
    let says = format!(
        "ASTROLABE_STATE_DIR is {}, but the stack verbs use only {}",
        dir.display(),
        state.display()
    );
    if read_only {
        Ok(Some(format!(
            "{says}: a relay running from it is not shown"
        )))
    } else {
        Err(format!(
            "{says}: nothing was changed; unset it and run this again"
        ))
    }
}

/// Prints [`state_dir_note`]; `false` when the verb must not run.
fn state_dir_ok(state: &Path, read_only: bool) -> bool {
    let note = state_dir_note(std::env::var_os("ASTROLABE_STATE_DIR"), state, read_only);
    if let Ok(Some(m)) | Err(m) = &note {
        eprintln!("[astrolabe-ctl] stack: {m}");
    }
    note.is_ok()
}

/// `astrolabe-ctl stack …`. Runs before anything touches `operator.sock`, so no stack verb
/// can start a relay. Exit 2 for an unknown verb or argument.
fn stack_main(args: &[String]) -> ExitCode {
    let verb = args.first().map(String::as_str);
    let rest = args.get(1..).unwrap_or_default();
    // Arguments are checked before any path is resolved or file touched.
    if matches!(verb, Some("status") | Some("upgrade")) {
        let flags: &[&str] = if verb == Some("status") {
            &["--json"]
        } else {
            &["--dry-run", "--release-hold"]
        };
        // Each flag at most once, in any order.
        let mut seen = [false; 2];
        for arg in rest {
            match flags.iter().position(|f| f == arg) {
                Some(i) if !seen[i] => seen[i] = true,
                _ => {
                    eprintln!("{STACK_USAGE}");
                    return ExitCode::from(2);
                }
            }
        }
        let [on, release_hold] = seen;
        let (installer, home) = match install::Installer::for_account()
            .and_then(|i| install::account_home().map(|h| (i, h)))
        {
            Ok(v) => v,
            Err(e) => {
                eprintln!("[astrolabe-ctl] stack: {e}");
                return ExitCode::from(1);
            }
        };
        if !state_dir_ok(&installer.paths.state, verb == Some("status") || on) {
            return ExitCode::from(1);
        }
        let system = stack::System::for_account(&home);
        let ctx = stack::Ctx {
            installer,
            runner: &system,
            search: system.search.clone(),
            now: &std::time::SystemTime::now,
        };
        if verb == Some("status") {
            let (text, code) = stack::status(&ctx, on);
            print!("{text}");
            return ExitCode::from(code);
        }
        let report = stack::upgrade(&ctx, on, release_hold);
        for line in &report.lines {
            println!("{line}");
        }
        return ExitCode::from(report.exit_code());
    }
    let outcome = match verb {
        Some("install-relay") => {
            let mode = match parse_install_flags(rest) {
                Ok(m) => m,
                Err(msg) => {
                    eprintln!("{msg}");
                    return ExitCode::from(2);
                }
            };
            install::Installer::for_account().map(|inst| {
                state_dir_ok(&inst.paths.state, false).then(|| install::install_relay(&inst, mode))
            })
        }
        Some("rollback") | Some("release-hold") if rest.is_empty() => install::Paths::for_account()
            .map(|paths| {
                state_dir_ok(&paths.state, false).then(|| {
                    if verb == Some("rollback") {
                        install::rollback(&paths, install::Actor::Cli)
                    } else {
                        install::release_hold(&paths, install::Actor::Cli)
                    }
                })
            }),
        _ => {
            eprintln!("{STACK_USAGE}");
            return ExitCode::from(2);
        }
    };
    match outcome {
        Ok(None) => ExitCode::from(1),
        Ok(Some(o)) => {
            if verb == Some("rollback") {
                println!("{}", install::rollback_line(&o));
            } else {
                println!("{}: {}", o.word(), o.reason());
            }
            ExitCode::from(o.exit_code())
        }
        Err(e) => {
            eprintln!("[astrolabe-ctl] stack: {e}");
            ExitCode::from(1)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The stack, mcp and phone verbs never reach socket_path() or connect_or_autostart below.
    if args.first().map(String::as_str) == Some("stack") {
        return stack_main(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("mcp") {
        return mcp::mcp_main(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("phone") {
        return phone::phone_main(&args[1..]);
    }
    let req = match parse_args(&args) {
        Ok(r) => r,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };

    let sock = socket_path();
    let is_stop = matches!(req, OperatorRequest::Stop);
    let mut stream = match connect_or_autostart(&sock, !is_stop) {
        Ok(s) => s,
        Err(e) => {
            if is_stop {
                println!("{{\"ok\":true,\"data\":{{\"stopping\":false,\"alreadyStopped\":true}}}}");
                return ExitCode::SUCCESS;
            }
            eprintln!("failed to connect to {}: {e}", sock.display());
            return ExitCode::from(1);
        }
    };

    let payload = serde_json::to_string(&req).expect("serialize request") + "\n";
    if let Err(e) = stream.write_all(payload.as_bytes()) {
        eprintln!("write failed: {e}");
        return ExitCode::from(1);
    }

    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    if let Err(e) = reader.read_line(&mut line) {
        eprintln!("read failed: {e}");
        return ExitCode::from(1);
    }

    print!("{line}");
    match serde_json::from_str::<OperatorResponse>(line.trim()) {
        Ok(r) if r.ok => ExitCode::SUCCESS,
        _ => ExitCode::from(3),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_subcommands() {
        assert_eq!(
            parse_args(&["status".into()]).unwrap(),
            OperatorRequest::Status
        );
        assert_eq!(parse_args(&["ps".into()]).unwrap(), OperatorRequest::Ps);
        assert_eq!(parse_args(&["stop".into()]).unwrap(), OperatorRequest::Stop);
        assert_eq!(
            parse_args(&["kill".into(), "pi-1".into()]).unwrap(),
            OperatorRequest::Kill {
                session_id: "pi-1".into(),
            }
        );
        assert_eq!(
            parse_args(&["approve".into(), "apr_1".into(), "session".into()]).unwrap(),
            OperatorRequest::Approve {
                id: "apr_1".into(),
                option_id: "session".into(),
                scope: None,
                shown: None,
            }
        );
        let deny =
            |args: &[&str]| parse_args(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert_eq!(
            deny(&["deny", "apr_1"]).unwrap(),
            OperatorRequest::Deny {
                id: "apr_1".into(),
                reason: None
            }
        );
        assert_eq!(
            deny(&["deny", "apr_1", "--reason", "use the test db"]).unwrap(),
            OperatorRequest::Deny {
                id: "apr_1".into(),
                reason: Some("use the test db".into())
            }
        );
        for bad in [
            &["deny", "apr_1", "--reason"][..],
            &["deny", "apr_1", "why"],
            &["deny", "apr_1", "--reason", "a", "b"],
        ] {
            assert!(deny(bad).is_err(), "{bad:?}");
        }
        assert!(parse_args(&[]).is_err());
    }

    #[test]
    fn only_another_state_dir_is_foreign_to_the_stack_verbs() {
        let default = Path::new("/h/.local/state/astrolabe");
        let foreign = |v: Option<&str>| foreign_state_dir(v.map(Into::into), default);
        for own in [
            None,
            Some(""),
            Some("/h/.local/state/astrolabe"),
            Some("/h/.local/state/astrolabe/"),
        ] {
            assert_eq!(foreign(own), None, "{own:?}");
        }
        assert_eq!(foreign(Some("/trial")), Some("/trial".into()));

        // The verbs themselves are not run here: on a Mac a broken check would let them reach
        // the account's real relay.
        let note =
            |v: Option<&str>, read_only| state_dir_note(v.map(Into::into), default, read_only);
        assert_eq!(note(None, false), Ok(None));
        let refused = note(Some("/trial"), false).unwrap_err();
        assert!(refused.contains("/trial") && refused.contains("nothing was changed"));
        assert!(
            note(Some("/trial"), true)
                .unwrap()
                .unwrap()
                .contains("not shown")
        );
    }

    #[test]
    fn approve_defaults_to_allow_and_ignores_scope_flag() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let want = |opt: &str| OperatorRequest::Approve {
            id: "apr_1".into(),
            option_id: opt.into(),
            scope: None,
            shown: None,
        };
        assert_eq!(
            parse_args(&s(&["approve", "apr_1"])).unwrap(),
            want("allow")
        );
        assert_eq!(
            parse_args(&s(&["approve", "apr_1", "confirm", "--scope", "session"])).unwrap(),
            want("confirm")
        );
        assert_eq!(
            parse_args(&s(&["approve", "--scope", "once", "apr_1", "beta"])).unwrap(),
            want("beta")
        );
        assert_eq!(
            parse_args(&s(&["approve", "apr_1", "--scope=space"])).unwrap(),
            want("allow")
        );
        assert!(parse_args(&s(&["approve", "apr_1", "--scope"])).is_err());
    }

    #[test]
    fn parses_new_session_flags() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            parse_args(&s(&[
                "new",
                "--space",
                "demo",
                "--harness",
                "claude",
                "--folder",
                "/w",
                "--model=opus",
                "--mode",
                "acceptEdits",
            ]))
            .unwrap(),
            OperatorRequest::SessionNew {
                harness: HarnessKind::ClaudeCode,
                folder: Some("/w".into()),
                space: Some("demo".into()),
                model: Some("opus".into()),
                permission_mode: Some("acceptEdits".into()),
                preset: None,
                worktree: false,
                allow_folder: None,
            }
        );
        assert_eq!(
            parse_args(&s(&["new", "--harness", "pi"])).unwrap(),
            OperatorRequest::SessionNew {
                harness: HarnessKind::Pi,
                folder: None,
                space: None,
                model: None,
                permission_mode: None,
                preset: None,
                worktree: false,
                allow_folder: None,
            }
        );
        assert!(parse_args(&s(&["new"])).is_err(), "harness is required");
        assert!(parse_args(&s(&["new", "--harness", "bogus"])).is_err());
        assert_eq!(
            parse_args(&s(&["new", "--harness", "codex"])).unwrap(),
            OperatorRequest::SessionNew {
                harness: HarnessKind::Codex,
                folder: None,
                space: None,
                model: None,
                permission_mode: None,
                preset: None,
                worktree: false,
                allow_folder: None,
            }
        );
        assert_eq!(
            parse_args(&s(&["new", "--harness", "acp"])).unwrap(),
            OperatorRequest::SessionNew {
                harness: HarnessKind::Acp,
                folder: None,
                space: None,
                model: None,
                permission_mode: None,
                preset: None,
                worktree: false,
                allow_folder: None,
            }
        );
        assert!(parse_args(&s(&["new", "--harness", "pi", "--model"])).is_err());
        assert!(parse_args(&s(&["new", "--harness", "pi", "--bogus", "x"])).is_err());
        assert!(
            parse_args(&s(&["new", "--harness", "pi", "--worktree"])).is_err(),
            "the relay makes no worktree"
        );
        match parse_args(&s(&["new", "--harness", "pi", "--folder", "rel"])).unwrap() {
            OperatorRequest::SessionNew {
                folder: Some(f), ..
            } => assert!(Path::new(&f).is_absolute()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn session_new_wire_shape_is_stable() {
        let req = OperatorRequest::SessionNew {
            harness: HarnessKind::ClaudeCode,
            folder: Some("/w".into()),
            space: None,
            model: None,
            permission_mode: None,
            preset: None,
            worktree: false,
            allow_folder: None,
        };
        assert_eq!(
            serde_json::to_string(&req).unwrap(),
            r#"{"op":"session_new","harness":"claude-code","folder":"/w"}"#
        );
        let parsed: OperatorRequest =
            serde_json::from_str(r#"{"op":"session_new","harness":"claude","worktree":true}"#)
                .unwrap();
        assert!(matches!(
            parsed,
            OperatorRequest::SessionNew {
                harness: HarnessKind::ClaudeCode,
                worktree: true,
                ..
            }
        ));
    }
}
