//! FORK(ask-answer): what the Asks panel calls to answer a desk question in its
//! row (docs/fork/CHANGES.md, "Answer a question in its row").
//!
//! - `askAnswerReady()` resolves to whether the installed forgectl can take an
//!   answer from an app (`desk respond --via`).
//! - `askAnswer(id, kind, value)` runs `forgectl desk respond --via app` and
//!   resolves to `{ code, stdout, stderr }`, as `exec` does.
//!
//! forgectl records such an answer as the operator's, so it refuses (exit 4) an
//! environment that belongs to an agent session, a terminal pane or a desk item
//! (forgectl's ADR-0016). Astrolabe can inherit those variables from whatever
//! started it, so the call runs under `env -u` for each of them. That is why this
//! is not a plain `exec`, and only the `astrolabe-asks` mod may call it. It is no
//! guard against a process already running as the person.

use std::time::Duration;

use herdr_shell::{HostError, HostObject, HostValue};

/// The one mod that answers questions.
const MOD: &str = "astrolabe-asks";
const TIMEOUT: Duration = Duration::from_secs(15);
/// forgectl takes replies of at most 4000 characters.
const VALUE_CHARS: usize = 4000;

/// The variables forgectl refuses by exact name.
const REFUSED: &[&str] = &[
    "AI_AGENT",
    "CMUX_PANEL_ID",
    "CMUX_SURFACE_ID",
    "CMUX_TAB_ID",
    "CMUX_TERMINAL_LIFECYCLE_ID",
    "CMUX_WORKSPACE_ID",
    "FORGECTL_DESK_ITEM",
    "FORGECTL_DRAIN_WORKER",
    "FORGECTL_INBOX",
    "FORGECTL_LEDGER",
    "FORGECTL_WORKER",
    "HC_SCOPE",
    "HERDR_ACTIVE_PANE_CWD",
    "HERDR_ACTIVE_PANE_ID",
    "HERDR_ACTIVE_TAB_ID",
    "HERDR_ACTIVE_WORKSPACE_ID",
    "HERDR_PANE_ID",
    "HERDR_TAB_ID",
    "HERDR_WORKSPACE_ID",
    "PI_CODING_AGENT",
    "PI_SESSION_ID",
    "TMUX_PANE",
];

/// Whether forgectl refuses `key`. The prefixes are a little wider than its own
/// (it keeps a few `CLAUDE_CODE_USE_*` settings, which an answer never reads).
fn refused(key: &str) -> bool {
    REFUSED.contains(&key)
        || key == "CLAUDECODE"
        || key.starts_with("CLAUDE_")
        // Split, so scripts/fork/browser-dev-run.test.ts doesn't take the prefix for a variable's name.
        || key.strip_prefix("HC_").is_some_and(|k| k.starts_with("TERMINAL_"))
        || (key.starts_with("CODEX_") && key != "CODEX_HOME")
}

/// `env`'s arguments for `forgectl <args>`: every refused variable in `vars`
/// unset. `CLAUDE_DESK_DIR` is refused too but names the desk the panel's rows
/// came from, so it goes on as `DESK_DIR`, which forgectl reads first.
fn env_args(vars: impl IntoIterator<Item = (String, String)>, args: &[&str]) -> Vec<String> {
    let mut unset = Vec::new();
    let (mut desk, mut named) = (None, false);
    for (key, value) in vars {
        named |= key == "DESK_DIR" && !value.is_empty();
        if key == "CLAUDE_DESK_DIR" && !value.is_empty() {
            desk = Some(value.clone());
        }
        if refused(&key) {
            unset.push(key);
        }
    }
    unset.sort();
    let mut out: Vec<String> = unset
        .into_iter()
        .flat_map(|key| ["-u".to_owned(), key])
        .collect();
    if let Some(dir) = desk.filter(|_| !named) {
        out.push(format!("DESK_DIR={dir}"));
    }
    out.push("forgectl".to_owned());
    out.extend(args.iter().map(|a| (*a).to_owned()));
    out
}

/// `desk respond`'s arguments for one answer, or why it is not one. The value
/// goes after `--`, so an answer that starts with `-` stays an answer.
fn respond_args<'a>(
    id: &'a str,
    kind: &'a str,
    value: Option<&'a str>,
) -> Result<Vec<&'a str>, &'static str> {
    let tail = id.strip_prefix("ask-").unwrap_or("");
    if tail.is_empty()
        || id.len() > 32
        || !tail
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        return Err("that is not a question's id");
    }
    let mut args = vec!["desk", "respond", "--via", "app", "--json", "--", id, kind];
    match (kind, value) {
        ("done", None) => {}
        ("reply" | "link" | "snooze", Some(v)) if !v.trim().is_empty() => {
            if v.chars().count() > VALUE_CHARS {
                return Err("the answer is too long (4000 characters at most)");
            }
            if v.contains('\0') {
                return Err("the answer holds a character that can't be sent");
            }
            args.push(v);
        }
        _ => return Err("that is not an answer"),
    }
    Ok(args)
}

fn forgectl(args: &[&str]) -> Result<(i32, String, String), String> {
    // Variables that aren't UTF-8 can't be refused ones: every refused name is ASCII, and the
    // value matters only for CLAUDE_DESK_DIR.
    let vars = std::env::vars_os().map(|(k, v)| {
        (
            k.to_string_lossy().into_owned(),
            v.to_string_lossy().into_owned(),
        )
    });
    crate::mods::run_blocking("env", &env_args(vars, args), None, TIMEOUT)
}

fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> impl std::future::Future<Output = Result<T, HostError>> + Send {
    let (tx, rx) = async_channel::bounded(1);
    let run = move || {
        let _ = tx.send_blocking(work());
    };
    #[cfg(not(test))]
    std::thread::spawn(run);
    // GPUI tests cannot be woken from a foreign thread (as `exec_future` in `src/mods.rs`).
    #[cfg(test)]
    run();
    async move {
        rx.recv()
            .await
            .map_err(|_| HostError::new("the answer was lost"))?
            .map_err(HostError::new)
    }
}

/// `askAnswerReady()`.
pub fn ready_future(
    caller: String,
) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    let work = off_thread(move || {
        if caller != MOD {
            return Err(format!("only {MOD} answers questions"));
        }
        let (code, out, _) = forgectl(&["desk", "respond", "--help"])?;
        Ok(code == 0 && out.contains("--via"))
    });
    async move { Ok(HostValue::from(work.await?)) }
}

/// `askAnswer(id, kind, value)`.
pub fn answer_future(
    caller: String,
    id: String,
    kind: String,
    value: Option<String>,
) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    let work = off_thread(move || {
        if caller != MOD {
            return Err(format!("only {MOD} answers questions"));
        }
        forgectl(&respond_args(&id, &kind, value.as_deref())?)
    });
    async move {
        let (code, stdout, stderr) = work.await?;
        Ok(HostObject::new()
            .field("code", code as f64)
            .field("stdout", stdout)
            .field("stderr", stderr)
            .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    /// forgectl's whole refusal set (its TestDeskRunRefusedKeys_WholeSet), so an answer from an
    /// Astrolabe started inside an agent's pane isn't refused as the agent's.
    #[test]
    fn every_variable_forgectl_refuses_is_dropped() {
        for key in [
            "AI_AGENT",
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_DESK_DIR",
            "CMUX_PANEL_ID",
            "CMUX_SURFACE_ID",
            "CMUX_TAB_ID",
            "CMUX_TERMINAL_LIFECYCLE_ID",
            "CMUX_WORKSPACE_ID",
            "CODEX_APPLY_PATCH_PRESERVE_LINE_ENDINGS",
            "CODEX_CI",
            "CODEX_MANAGED_BY_BUN",
            "CODEX_MANAGED_BY_NPM",
            "CODEX_MANAGED_BY_PNPM",
            "CODEX_MANAGED_BY_VITE_PLUS",
            "CODEX_MANAGED_PACKAGE_ROOT",
            "CODEX_PERMISSION_PROFILE",
            "CODEX_SANDBOX",
            "CODEX_SANDBOX_NETWORK_DISABLED",
            "CODEX_SESSION_ID",
            "CODEX_THREAD_ID",
            "CODEX_TOOL_CALL_ID",
            "CODEX_VERSION",
            "FORGECTL_DESK_ITEM",
            "FORGECTL_DRAIN_WORKER",
            "FORGECTL_INBOX",
            "FORGECTL_LEDGER",
            "FORGECTL_WORKER",
            "HC_SCOPE",
            "HC_TERMINAL_ID",
            "HC_TERMINAL_SOCKET",
            "HERDR_ACTIVE_PANE_CWD",
            "HERDR_ACTIVE_PANE_ID",
            "HERDR_ACTIVE_TAB_ID",
            "HERDR_ACTIVE_WORKSPACE_ID",
            "HERDR_PANE_ID",
            "HERDR_TAB_ID",
            "HERDR_WORKSPACE_ID",
            "PI_CODING_AGENT",
            "PI_SESSION_ID",
            "TMUX_PANE",
        ] {
            assert!(refused(key), "{key}");
        }
        for key in [
            "PATH",
            "HOME",
            "DESK_DIR",
            "SSH_AUTH_SOCK",
            "HC_SESSION",
            "HERDR_ENV",
            "TMUX",
            "CODEX_HOME",
            "FORGECTL_DESK_ASKS_HOST",
            "FORGECTL_DESK_ASKS_REMOTE_BIN",
        ] {
            assert!(!refused(key), "{key}");
        }
    }

    #[test]
    fn the_desk_the_rows_came_from_is_the_one_answered() {
        let args = env_args(
            pairs(&[
                ("TMUX_PANE", "%1"),
                ("PATH", "/bin"),
                ("CLAUDE_DESK_DIR", "/d x"),
            ]),
            &["desk", "respond"],
        );
        assert_eq!(
            args,
            [
                "-u",
                "CLAUDE_DESK_DIR",
                "-u",
                "TMUX_PANE",
                "DESK_DIR=/d x",
                "forgectl",
                "desk",
                "respond"
            ]
        );
        // forgectl reads DESK_DIR first, so a set one stands.
        let args = env_args(
            pairs(&[("CLAUDE_DESK_DIR", "/a"), ("DESK_DIR", "/b")]),
            &["desk"],
        );
        assert_eq!(args, ["-u", "CLAUDE_DESK_DIR", "forgectl", "desk"]);
    }

    #[test]
    fn an_answer_is_one_of_four_and_stays_an_argument() {
        let ok = respond_args("ask-3bf31260", "reply", Some("--force; $(x)")).unwrap();
        assert_eq!(
            ok,
            [
                "desk",
                "respond",
                "--via",
                "app",
                "--json",
                "--",
                "ask-3bf31260",
                "reply",
                "--force; $(x)"
            ]
        );
        assert!(respond_args("ask-3bf31260", "done", None).is_ok());
        assert!(respond_args("ask-3bf31260", "snooze", Some("7d")).is_ok());
        let long = "x".repeat(VALUE_CHARS + 1);
        for (id, kind, value) in [
            ("--dir", "done", None),
            ("ask-", "done", None),
            ("ask-3BF", "done", None),
            ("ask-1/../2", "done", None),
            ("ask-3bf31260", "withdrawn", Some("x")),
            ("ask-3bf31260", "done", Some("x")),
            ("ask-3bf31260", "reply", None),
            ("ask-3bf31260", "reply", Some("  ")),
            ("ask-3bf31260", "reply", Some("a\0b")),
            ("ask-3bf31260", "reply", Some(long.as_str())),
        ] {
            assert!(
                respond_args(id, kind, value).is_err(),
                "{id} {kind} {value:?}"
            );
        }
    }
}
