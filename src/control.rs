//! `herdr-app do <command> [--arg value ... | json]`, `herdr-app ls`, `herdr-app commands`
//! and `herdr-app status`: drive a running window from a shell (agents, tests)
//! over `$HERDR_APP_HOME/herdr-app.sock`, one JSON line each way.

use crate::mods::{self, Request};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

fn reply_timeout(cmd: &Value) -> Duration {
    if cmd.get("shot").is_some() {
        return Duration::from_secs(30);
    }
    if cmd.get("pointer").is_some() { // FORK(test-pointer)
        return Duration::from_secs(15);
    }
    if let Some(name) = cmd.get("do").and_then(Value::as_str) {
        let name = crate::keys::current(name);
        let action = name.split_once(':').map_or(name.as_str(), |(action, _)| action);
        if matches!(action, "space.new" | "tab.new" | "pane.split" | "terminal.open") {
            // Two folders, each with a possible shell fallback, at up to 10s per call.
            return Duration::from_secs(45);
        }
        // FORK(browser): wait for browser.markdown's converter (MARKDOWN_WAIT = 30s) to finish and report its saved path.
        if action == "browser.markdown" {
            return Duration::from_secs(35);
        }
    }
    Duration::from_secs(5)
}

// FORK(caller): extract core id from an `hc connect` hello reply.
pub fn core_id_from_hello(hello: &Value) -> Option<String> {
    hello
        .pointer("/result/core/id")
        .or_else(|| hello.pointer("/core/id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn core_info_path() -> PathBuf {
    mods::app_dir().join("herdr-core.json")
}

/// FORK(caller): canonical path of the `herdr-core` socket selected by this window's environment.
pub fn selected_core_socket() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("HC_SOCKET").filter(|s| !s.is_empty()) {
        return std::fs::canonicalize(explicit).ok();
    }
    let session = match std::env::var("HC_SESSION").ok().filter(|s| !s.is_empty()) {
        Some(s) if s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) => s,
        Some(_) => return None,
        None => "default".to_owned(),
    };
    let name = format!("{session}.sock");
    let nested = PathBuf::from("herdr-core").join(&session).join(&name);
    let flat = PathBuf::from("herdr-core").join(&name);
    let mut candidates = Vec::new();
    for var in ["XDG_RUNTIME_DIR", "XDG_STATE_HOME"] {
        if let Some(dir) = std::env::var_os(var).filter(|s| !s.is_empty()).map(PathBuf::from) {
            candidates.push(dir.join(&nested));
            candidates.push(dir.join(&flat));
        }
    }
    if let Some(home) = std::env::home_dir() {
        candidates.push(home.join(".local/state").join(&nested));
        candidates.push(home.join(".local/state").join(&flat));
        candidates.push(home.join("Library/Application Support/herdr-core").join(&name));
        candidates.push(home.join("Library/Caches/herdr-core").join(&name));
    }
    candidates.into_iter().find_map(|p| std::fs::canonicalize(p).ok())
}

/// FORK(caller): records the window's active core id and canonical socket so `herdr-app do`
/// inside a terminal on the same core can skip spawning `hc connect`.
pub fn note_core(hello: &Value) {
    let (Some(core), Some(sock)) = (core_id_from_hello(hello), selected_core_socket()) else {
        let _ = std::fs::remove_file(core_info_path());
        return;
    };
    let payload = json!({ "core": core, "socket": sock.to_string_lossy() });
    let _ = crate::persist::write_atomic(&core_info_path(), format!("{payload}\n"));
}

fn fast_caller_info(terminal: &str) -> Option<Value> {
    let term_sock = std::env::var_os("HC_TERMINAL_SOCKET").filter(|s| !s.is_empty())?;
    let canonical_term = std::fs::canonicalize(term_sock).ok()?;
    if let Some(explicit) = std::env::var_os("HC_SOCKET").filter(|s| !s.is_empty())
        && std::fs::canonicalize(explicit).ok()? != canonical_term
    {
        return None;
    }
    let raw = std::fs::read_to_string(core_info_path()).ok()?;
    let info: Value = serde_json::from_str(&raw).ok()?;
    let win_sock = info.get("socket").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let core = info.get("core").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let canonical_win = std::fs::canonicalize(win_sock).ok()?;
    (canonical_term == canonical_win).then(|| json!({ "terminal": terminal, "core": core }))
}

// FORK(caller): only placement commands without an explicit target read `cmd["caller"]`.
fn needs_caller_info(command: &str, args: &Value) -> bool {
    let current = crate::keys::current(command);
    let action = current.split_once(':').map_or(current.as_str(), |(action, _)| action);
    let has_str = |key: &str| args.get(key).and_then(Value::as_str).is_some();
    match action {
        "tab.new" => !has_str("space"),
        "pane.split" | "pane.atmosphere" => !has_str("pane"),
        "browser.open" => {
            !has_str("pane")
                || (args.get("place").and_then(Value::as_str) == Some("tab")
                    && args.get("focus").is_none_or(Value::is_null))
        }
        "terminal.open" | "terminal.keep" => !has_str("space") && !has_str("pane"),
        "browser.open_link" => true,
        "browser.page_to_tab" => args.get("focus").is_none_or(Value::is_null),
        _ => false,
    }
}

// FORK(caller): identify the calling Herdr terminal and its core for caller-scoped placement.
fn caller_info() -> Option<Value> {
    let terminal = std::env::var("HC_TERMINAL_ID").ok().filter(|s| !s.is_empty())?;
    if let Some(fast) = fast_caller_info(&terminal) {
        return Some(fast);
    }
    let mut child = crate::spawn::command(crate::core_bin::path())
        .arg("connect")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let result = (|| -> Option<Value> {
        let mut stdin = child.stdin.take()?;
        let stdout = child.stdout.take()?;
        let (tx, rx) = std::sync::mpsc::channel();
        // Detach the reader so a stalled grandchild holding stdout can never hang `herdr-app do`.
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = tx.send(line);
        });
        let write_ok = stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"hello\",\"params\":{}}\n").is_ok()
            && stdin.flush().is_ok();
        let line = if write_ok {
            rx.recv_timeout(Duration::from_millis(500)).ok()
        } else {
            None
        };
        drop(stdin);
        let hello: Value = serde_json::from_str(line.as_deref()?).ok()?;
        let core = core_id_from_hello(&hello)?;
        Some(json!({ "terminal": terminal, "core": core }))
    })();
    let _ = child.kill();
    let _ = child.wait();
    result
}

// FORK(feedback): handle --help/-h and refuse flag-like or blank feedback messages.
fn parse_feedback_args(rest: &[String]) -> Result<Option<&str>, &'static str> {
    match rest {
        [flag] if flag == "--help" || flag == "-h" => Ok(None),
        [msg] if msg.trim().is_empty() => Err("usage: herdr-app feedback \"<message>\""),
        [msg] if msg.starts_with('-') => Err("feedback message must not start with '-': pass a plain message string"),
        [msg] => Ok(Some(msg.as_str())),
        _ => Err("usage: herdr-app feedback \"<message>\""),
    }
}

fn socket() -> PathBuf {
    mods::app_dir().join("herdr-app.sock")
}

/// Serves the socket for this window. A live socket means another window owns this home.
pub fn listen(tx: async_channel::Sender<Request>) {
    let path = socket();
    if UnixStream::connect(&path).is_ok() {
        tracing::warn!("another Herdr is serving {}; `herdr-app do` goes there", path.display());
        return;
    }
    let _ = std::fs::remove_file(&path);
    let listener = match crate::browser::socket::bind_control(&path, |p| UnixListener::bind(p)) { // FORK(browser): owner-only socket
        Ok(l) => l,
        Err(e) => return tracing::warn!("cannot serve {}: {e}", path.display()),
    };
    let _ = std::thread::Builder::new().name("herdr-app-control".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || serve(stream, tx));
        }
    });
}

fn serve(stream: UnixStream, tx: async_channel::Sender<Request>) {
    if !crate::browser::socket::same_user(&stream) { return tracing::warn!("control socket: dropped a connection from another user"); } // FORK(browser)
    let mut line = String::new();
    if BufReader::new(&stream).read_line(&mut line).is_err() {
        return;
    }
    let reply = match serde_json::from_str::<Value>(&line) {
        Ok(cmd) => {
            let timeout = reply_timeout(&cmd);
            let (reply_tx, reply_rx) = std::sync::mpsc::channel();
            let _ = tx.send_blocking(Request::Control { cmd, reply: reply_tx });
            reply_rx.recv_timeout(timeout).unwrap_or_else(|_| json!({ "error": "the window did not answer" }))
        }
        Err(e) => json!({ "error": format!("bad request: {e}") }),
    };
    let _ = (&stream).write_all(format!("{reply}\n").as_bytes());
}

/// One Herdr per home: a second launch brings the running window to the
/// front and quits. True when one is running (even one too busy to answer:
/// a second window would ring every alert twice).
pub fn raise_running() -> bool {
    raise_running_at(&socket())
}

fn raise_running_at(path: &std::path::Path) -> bool {
    let Ok(mut stream) = UnixStream::connect(path) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    if stream.write_all(format!("{}\n", json!({ "raise": true })).as_bytes()).is_ok() {
        let _ = BufReader::new(&stream).read_line(&mut String::new());
    }
    true
}

/// The client side; returns the process exit code.
pub fn client(args: &[String]) -> i32 {
    client_inner(args, false)
}

/// FORK(cli-perf): in-process quiet client call for `open-url`, suppressing JSON stdout/stderr.
#[cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]
pub fn client_quiet(args: &[String]) -> i32 {
    client_inner(args, true)
}

fn client_inner(args: &[String], quiet: bool) -> i32 {
    let report_fail = |msg: &str| -> i32 {
        if quiet { 2 } else { fail(msg) }
    };
    if args == ["commands"] {
        if !quiet {
            println!("{}", serde_json::to_string_pretty(&crate::commands::listing()).unwrap());
        }
        return 0;
    }
    let cmd = match args {
        [verb, rest @ ..] if verb == "shot" && rest.len() <= 1 => {
            let path = PathBuf::from(rest.first().map(String::as_str).unwrap_or("herdr-shot.png"));
            let path = match std::path::absolute(path) {
                Ok(path) => path,
                Err(e) => return report_fail(&format!("cannot resolve screenshot path: {e}")),
            };
            if path.extension().is_none_or(|ext| !ext.eq_ignore_ascii_case("png")) {
                return report_fail("screenshot path must end in .png");
            }
            json!({ "shot": path })
        },
        [verb] if verb == "status" => json!({ "status": true }),
        [verb] if verb == "ls" => json!({ "ls": true }),
        [verb, rest @ ..] if verb == "pointer" => match crate::fork::test_pointer::parse_cli(rest) { // FORK(test-pointer)
            Ok(None) => {
                if !quiet {
                    println!("{}", crate::fork::test_pointer::USAGE);
                }
                return 0;
            }
            Ok(Some(payload)) => json!({ "pointer": payload }),
            Err(e) => return report_fail(&e),
        },
        [verb, rest @ ..] if verb == "feedback" => match parse_feedback_args(rest) { // FORK(feedback)
            Ok(None) => {
                if !quiet {
                    println!("usage: herdr-app feedback \"<message>\"");
                    println!("Draft feedback for the person to review and send in Herdr. Does not silently send feedback.");
                }
                return 0;
            }
            Ok(Some(message)) => json!({ "do": "app.feedback", "args": { "message": message, "from": "agent" } }),
            Err(e) => return report_fail(e),
        },
        [verb, command, rest @ ..] if verb == "do" => match parse_args(rest) {
            Ok(mut a) => {
                crate::fork::app_notify::as_typed(command, rest, &mut a); // FORK(app-notify): "1.10" stays text
                let mut cmd = json!({ "do": command, "args": a });
                if needs_caller_info(command, &a)
                    && let Some(info) = caller_info()
                { // FORK(caller)
                    cmd["caller"] = info;
                }
                cmd
            }
            Err(e) => return report_fail(&e),
        },
        _ => return report_fail("usage: herdr-app ls | herdr-app commands | herdr-app status | herdr-app shot [file.png] | herdr-app pointer <move|click|drag> ... | herdr-app do <command> [--arg value ... | json]"), // FORK(test-pointer)
    };
    let mut stream = match UnixStream::connect(socket()) {
        Ok(s) => s,
        Err(_) if args.first().is_some_and(|v| v == "feedback") => {
            if !quiet {
                let body = crate::feedback::draft(&args[1], "", 0, "agent", "other");
                println!("{}", serde_json::to_string_pretty(&body).unwrap_or_default());
                eprintln!("Herdr must be open to review and send this feedback. Nothing was sent; core version and layout will reflect the open window.");
            }
            return 1;
        }
        Err(e) => return report_fail(&format!("no Herdr window at {}: {e}", socket().display())),
    };
    let _ = stream.set_read_timeout(Some(reply_timeout(&cmd) + Duration::from_secs(5)));
    let mut line = String::new();
    if stream.write_all(format!("{cmd}\n").as_bytes()).is_err() || BufReader::new(&stream).read_line(&mut line).is_err() {
        return report_fail("the window hung up");
    }
    let reply: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
    if args.first().is_some_and(|v| v == "shot") {
        if let Some(error) = reply.get("error") {
            return report_fail(error.as_str().unwrap_or("screenshot failed"));
        }
        let Some(path) = reply.get("path").and_then(Value::as_str) else {
            return report_fail("the window returned no screenshot path");
        };
        if !quiet {
            println!("{path}");
        }
    } else if !quiet {
        println!("{}", serde_json::to_string_pretty(&reply).unwrap_or_default());
    }
    if reply.get("error").is_some() { 1 } else { 0 }
}

/// `--name api --argv '["pi"]'` (values that parse as JSON are JSON), or one JSON object.
fn parse_args(rest: &[String]) -> Result<Value, String> {
    match rest {
        [] => Ok(Value::Null),
        [raw] if raw.trim_start().starts_with('{') => serde_json::from_str(raw).map_err(|e| format!("args are not JSON: {e}")),
        _ => {
            let mut out = serde_json::Map::new();
            let mut it = rest.iter();
            while let Some(flag) = it.next() {
                let key = flag.strip_prefix("--").ok_or_else(|| format!("expected --<arg>, got {flag:?}"))?;
                let value = it.next().ok_or_else(|| format!("--{key} needs a value"))?;
                let v = serde_json::from_str::<Value>(value).ok().filter(|v| !v.is_string()).unwrap_or_else(|| Value::String(value.clone()));
                out.insert(key.to_owned(), v);
            }
            Ok(Value::Object(out))
        }
    }
}

/// Encode before opening the destination: GPU errors must not truncate a good shot.
pub fn save_shot<C: gpui::AppContext>(
    window: gpui::AnyWindowHandle,
    cx: &mut C,
    path: &std::path::Path,
) -> anyhow::Result<()> {
    let image = window.render_current_to_image(cx)?;
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, image.width(), image.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder.write_header()?.write_image_data(image.as_raw())?;
    }
    // A sibling temporary file keeps publication on the same filesystem.
    let temporary = path.with_file_name(format!(".herdr-shot-{}.png", std::process::id()));
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temporary)?;
    let result = (|| -> anyhow::Result<()> {
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn fail(message: &str) -> i32 {
    eprintln!("herdr-app: {message}");
    2
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn flag_values_that_parse_as_json_are_json() {
        let args: Vec<String> = ["--name", "eng-123", "--focus", "false", "--argv", r#"["claude"]"#].map(String::from).into();
        assert_eq!(parse_args(&args).unwrap(), json!({ "name": "eng-123", "focus": false, "argv": ["claude"] }));
    }

    /// FORK(app-notify): what `client` puts on the socket, so losing its `as_typed` line fails
    /// here. In a process of its own: the socket's path comes from the app home.
    #[test]
    fn notification_text_is_sent_as_typed() {
        const CHILD: &str = "ASTROLABE_TEST_NOTIFY_CLIENT";
        if std::env::var_os(CHILD).is_none() {
            let home = crate::test_tmp().join(format!("herdr-notify-{}", std::process::id()));
            std::fs::create_dir_all(&home).unwrap();
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "control::tests::notification_text_is_sent_as_typed", "--nocapture"])
                .env("HERDR_APP_HOME", &home)
                .env(CHILD, "1")
                .env_remove("ASTROLABE_HOME") // it wins over HERDR_APP_HOME
                .env_remove("HC_TERMINAL_ID")
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&home);
            let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            assert!(out.status.success() && log.contains("1 passed"), "{log}");
            return;
        }
        let listener = UnixListener::bind(socket()).unwrap();
        let asked = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            (&stream).write_all(b"{\"ok\":true}\n").unwrap();
            serde_json::from_str::<Value>(&line).unwrap()
        });
        let args = ["do", "app.notify", "--title", "404", "--body", "1.10"].map(String::from);
        assert_eq!(client(&args), 0);
        assert_eq!(asked.join().unwrap(), json!({ "do": "app.notify", "args": { "title": "404", "body": "1.10" } }));
    }

    #[test]
    fn a_second_launch_raises_the_running_window() {
        let dir = std::env::temp_dir().join(format!("herdr-app-raise-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herdr-app.sock");
        // Nothing running: this launch opens its own window.
        assert!(!raise_running_at(&path));
        // One running: it gets asked to come to the front.
        let listener = UnixListener::bind(&path).unwrap();
        let asked = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            (&stream).write_all(b"{\"ok\":true}\n").unwrap();
            serde_json::from_str::<Value>(&line).unwrap()
        });
        assert!(raise_running_at(&path));
        assert_eq!(asked.join().unwrap(), json!({ "raise": true }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // FORK(feedback)
    #[test]
    fn feedback_args_handle_help_and_refuse_flags() {
        let s = |v: &[&str]| -> Vec<String> { v.iter().map(|x| (*x).to_owned()).collect() };
        assert_eq!(parse_feedback_args(&s(&["--help"])), Ok(None));
        assert_eq!(parse_feedback_args(&s(&["-h"])), Ok(None));
        assert!(parse_feedback_args(&s(&["-x"])).is_err());
        assert!(parse_feedback_args(&s(&["--flag"])).is_err());
        assert!(parse_feedback_args(&s(&[""])).is_err());
        assert!(parse_feedback_args(&s(&["   "])).is_err());
        assert!(parse_feedback_args(&s(&[])).is_err());
        assert!(parse_feedback_args(&s(&["one", "two"])).is_err());
        assert_eq!(parse_feedback_args(&s(&["something broke"])), Ok(Some("something broke")));
    }

    // FORK(caller)
    #[test]
    fn core_id_from_hello_reads_result_or_root() {
        assert_eq!(core_id_from_hello(&json!({ "result": { "core": { "id": "core-1" } } })).as_deref(), Some("core-1"));
        assert_eq!(core_id_from_hello(&json!({ "core": { "id": "core-2" } })).as_deref(), Some("core-2"));
        assert_eq!(core_id_from_hello(&json!({ "result": { "core": { "id": "" } } })), None);
        assert_eq!(core_id_from_hello(&json!({ "core": { "id": 42 } })), None);
        assert_eq!(core_id_from_hello(&json!({})), None);
    }

    // FORK(caller)
    #[test]
    fn needs_caller_info_runs_only_for_untargeted_placement_commands() {
        assert!(needs_caller_info("tab.new", &Value::Null));
        assert!(needs_caller_info("tab.new", &json!({ "name": "work" })));
        assert!(needs_caller_info("tab.new:work", &Value::Null));
        assert!(needs_caller_info("context.new", &json!({})));
        assert!(!needs_caller_info("tab.new", &json!({ "space": "s1" })));

        assert!(needs_caller_info("pane.split", &json!({ "direction": "right" })));
        assert!(needs_caller_info("pane.split:right", &Value::Null));
        assert!(!needs_caller_info("pane.split", &json!({ "direction": "right", "pane": "p1" })));

        assert!(needs_caller_info("terminal.open", &Value::Null));
        assert!(needs_caller_info("terminal.open", &json!({ "place": "right" })));
        assert!(needs_caller_info("terminal.keep", &json!({ "terminal": "t2", "place": "down" })));

        assert!(needs_caller_info("browser.open", &json!({ "url": "https://example.com" })));
        assert!(!needs_caller_info("browser.open", &json!({ "url": "https://example.com", "pane": "p1" })));
        assert!(needs_caller_info("browser.open", &json!({ "url": "https://example.com", "pane": "p1", "place": "tab" })));
        assert!(!needs_caller_info("browser.open", &json!({ "url": "https://example.com", "pane": "p1", "place": "tab", "focus": false })));
        assert!(needs_caller_info("browser.open_link", &json!({ "url": "https://example.com" })));

        assert!(needs_caller_info("pane.atmosphere", &json!({ "preset": "shimmer" })));
        assert!(needs_caller_info("pane.atmosphere", &json!({ "preset": "off" })));
        assert!(!needs_caller_info("pane.atmosphere", &json!({ "preset": "off", "pane": "p1" })));

        for non_placement in [
            "app.notify",
            "pane.focus",
            "pane.close",
            "pane.rename",
            "pane.resize",
            "tab.select",
            "tab.close",
            "space.new",
            "space.select",
            "browser.navigate",
            "browser.markdown",
            "astrolabe-asks.refresh",
        ] {
            assert!(!needs_caller_info(non_placement, &json!({})), "{non_placement}");
        }
    }

    // FORK(caller)
    #[test]
    fn client_spawns_hc_connect_only_when_placement_needs_caller() {
        use std::os::unix::fs::PermissionsExt;
        const CHILD: &str = "ASTROLABE_TEST_CALLER_GATE";
        if std::env::var_os(CHILD).is_none() {
            let home = crate::test_tmp().join(format!("herdr-caller-gate-{}", std::process::id()));
            let bin = home.join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            let log_file = home.join("hc.log");
            let fake_hc = bin.join("hc");
            std::fs::write(
                &fake_hc,
                format!(
                    "#!/bin/sh\nprintf 'connect\\n' >> '{}'\nread -r _line || true\nprintf '{{\"result\":{{\"core\":{{\"id\":\"core-gate\"}}}}}}\\n'\n",
                    log_file.display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&fake_hc, std::fs::Permissions::from_mode(0o755)).unwrap();
            let path = std::env::join_paths(
                std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())),
            )
            .unwrap();
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "control::tests::client_spawns_hc_connect_only_when_placement_needs_caller", "--nocapture"])
                .env("HERDR_APP_HOME", &home)
                .env("PATH", path)
                .env("HC_TERMINAL_ID", "t_caller")
                .env(CHILD, &log_file)
                .env_remove("ASTROLABE_HOME")
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&home);
            let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            assert!(out.status.success() && log.contains("1 passed"), "{log}");
            return;
        }
        let log_file = PathBuf::from(std::env::var_os(CHILD).unwrap());
        let listener = UnixListener::bind(socket()).unwrap();
        let recv_one = || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            (&stream).write_all(b"{\"ok\":true}\n").unwrap();
            serde_json::from_str::<Value>(&line).unwrap()
        };
        let run_do = |cli: &[&str]| -> Value {
            let args: Vec<String> = cli.iter().map(|s| (*s).to_owned()).collect();
            std::thread::scope(|s| {
                let server = s.spawn(recv_one);
                assert_eq!(client(&args), 0);
                server.join().unwrap()
            })
        };

        // Non-placement commands and placement commands with explicit --space / --pane never spawn `hc connect`.
        for skipped in [
            &["do", "pane.focus", "--pane", "p1"][..],
            &["do", "app.notify", "--title", "hi"][..],
            &["do", "tab.new", "--space", "s1", "--name", "work"][..],
            &["do", "pane.split", "--direction", "right", "--pane", "p1"][..],
            &["do", "browser.open", "--url", "about:blank", "--pane", "p1"][..],
            &["do", "browser.open", "--url", "about:blank", "--pane", "p1", "--place", "tab", "--focus", "false"][..],
            &["do", "pane.atmosphere", "--preset", "off", "--pane", "p1"][..],
        ] {
            let msg = run_do(skipped);
            assert!(msg.get("caller").is_none(), "expected no caller on {skipped:?}: {msg}");
        }
        assert!(!log_file.exists(), "hc connect must not spawn for skipped commands");

        // Untargeted placement commands attach caller info.
        let expected_caller = json!({ "terminal": "t_caller", "core": "core-gate" });
        for placed in [
            &["do", "tab.new", "--name", "work"][..],
            &["do", "pane.split", "--direction", "right"][..],
            &["do", "terminal.open"][..],
            &["do", "terminal.keep", "--terminal", "t2"][..],
            &["do", "browser.open", "--url", "about:blank"][..],
            &["do", "browser.open", "--url", "about:blank", "--pane", "p1", "--place", "tab"][..],
            &["do", "pane.atmosphere", "--preset", "off"][..],
        ] {
            let msg = run_do(placed);
            assert_eq!(msg.get("caller"), Some(&expected_caller), "expected caller on {placed:?}: {msg}");
        }
        assert_eq!(std::fs::read_to_string(&log_file).unwrap().lines().count(), 7);
    }

    // FORK(caller)
    #[test]
    fn caller_info_skips_hc_connect_when_terminal_socket_matches_window_core() {
        use std::os::unix::fs::PermissionsExt;
        const CHILD: &str = "ASTROLABE_TEST_FAST_CALLER";
        if std::env::var_os(CHILD).is_none() {
            let home = crate::test_tmp().join(format!("herdr-fast-caller-{}", std::process::id()));
            let bin = home.join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            let core_sock = home.join("core.sock");
            std::fs::write(&core_sock, "").unwrap();
            let link_sock = home.join("core-link.sock");
            std::os::unix::fs::symlink(&core_sock, &link_sock).unwrap();
            let log_file = home.join("hc.log");
            let fake_hc = bin.join("hc");
            std::fs::write(
                &fake_hc,
                format!(
                    "#!/bin/sh\nprintf 'connect\\n' >> '{}'\nread -r _line || true\nprintf '{{\"result\":{{\"core\":{{\"id\":\"from-hc\"}}}}}}\\n'\n",
                    log_file.display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&fake_hc, std::fs::Permissions::from_mode(0o755)).unwrap();
            let path = std::env::join_paths(
                std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())),
            )
            .unwrap();
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "control::tests::caller_info_skips_hc_connect_when_terminal_socket_matches_window_core", "--nocapture"])
                .env("HERDR_APP_HOME", &home)
                .env("PATH", path)
                .env("HC_TERMINAL_ID", "t_fast")
                .env("HC_TERMINAL_SOCKET", &link_sock)
                .env("HC_SOCKET", &core_sock)
                .env(CHILD, &log_file)
                .env_remove("ASTROLABE_HOME")
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&home);
            let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            assert!(out.status.success() && log.contains("1 passed"), "{log}");
            return;
        }
        let log_file = PathBuf::from(std::env::var_os(CHILD).unwrap());
        note_core(&json!({ "core": { "id": "core-fast" } }));
        let listener = UnixListener::bind(socket()).unwrap();
        let args: Vec<String> = ["do", "pane.split", "--direction", "right"].map(String::from).into();
        let msg = std::thread::scope(|s| {
            let server = s.spawn(|| {
                let (stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                (&stream).write_all(b"{\"ok\":true}\n").unwrap();
                serde_json::from_str::<Value>(&line).unwrap()
            });
            assert_eq!(client_quiet(&args), 0);
            server.join().unwrap()
        });
        assert_eq!(msg.get("caller"), Some(&json!({ "terminal": "t_fast", "core": "core-fast" })));
        assert!(!log_file.exists(), "hc connect must not spawn when canonical HC_TERMINAL_SOCKET matches window core socket");
    }
}
