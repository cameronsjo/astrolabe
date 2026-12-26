//! FORK(callback-guard): a panic in a fork function that native code calls
//! (WebKit's delegate methods and blocks, ghostty's callbacks) stops that one
//! call, not the app.
//!
//! Such a function is entered straight from Objective-C or C. A panic can't
//! unwind through those frames, so without a guard it aborts the app. The guard
//! catches it, logs one line naming the callback and the panic's message, and
//! returns the callback's safe answer. The panic hook (`fork::crash`, when
//! present) also writes the backtrace to `crash.log`.
//!
//! Catching a panic can leave that callback's own state half-updated. That is
//! the trade: one feature may misbehave until the app restarts, instead of the
//! whole app stopping.

use std::panic::{AssertUnwindSafe, catch_unwind};

/// Runs `body`; if it panics, logs the callback's `name` and returns `fallback()`.
pub fn run<R>(name: &str, fallback: impl FnOnce() -> R, body: impl FnOnce() -> R) -> R {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            tracing::error!(
                target: "herdr_app::guard",
                "{name} panicked and was stopped there; the app goes on: {}",
                crate::browser::log_safe(&message)
            );
            fallback()
        }
    }
}

/// `run` for a callback that returns nothing.
pub fn quiet(name: &str, body: impl FnOnce()) {
    run(name, || (), body);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_that_returns_gives_its_value() {
        assert_eq!(run("ok", || 0, || 7), 7);
    }

    #[test]
    fn a_panic_gives_the_fallback_and_the_caller_goes_on() {
        assert_eq!(run("boom", || -1, || -> i32 { panic!("test panic in a guarded callback") }), -1);
        let mut after = false;
        quiet("boom", || panic!("test panic in a quiet callback"));
        after |= true;
        assert!(after);
    }

    /// Every method WebKit or AppKit calls on a fork class starts with a guard,
    /// except those whose whole body is a constant or one handler call.
    #[test]
    fn every_native_callback_in_the_browser_is_guarded() {
        const UNGUARDED: &[&str] = &[
            "accepts_first_responder",
            "window_type_for_context",
            "window_state_for_context",
            "is_private_for_context",
            "should_grant_on_gesture",
            "prompt_permissions",
            "prompt_urls",
            "prompt_patterns",
        ];
        let root = env!("CARGO_MANIFEST_DIR");
        let mut seen = 0;
        for file in ["src/browser/webkit.rs", "src/browser/webkit_cookies.rs", "src/browser/webkit_ext_idle.rs", "src/browser/webkit_extensions.rs", "src/browser/view.rs", "src/browser/offscreen.rs"] {
            // Windows checkouts have CRLF line endings.
            let text = std::fs::read_to_string(format!("{root}/{file}")).unwrap().replace("\r\n", "\n");
            for (at, _) in text.match_indices("#[unsafe(method") {
                let rest = &text[at..];
                let name_at = rest.find("fn ").unwrap() + 3;
                let name: String = rest[name_at..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                let body = &rest[rest.find(" {\n").unwrap() + 3..];
                let first = body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap();
                seen += 1;
                if UNGUARDED.contains(&name.as_str()) {
                    continue;
                }
                assert!(
                    first.starts_with("guard::") || first.starts_with("reply::"),
                    "{file}: `{name}` is called from native code but its body doesn't start with a guard (src/fork/guard.rs): {first}"
                );
            }
        }
        assert!(seen >= 69, "found only {seen} native callbacks; did the files move?");
    }

    /// Every block a fork file hands to native code starts with a guard, unless
    /// it is empty.
    #[test]
    fn every_block_handed_to_native_code_is_guarded() {
        let root = env!("CARGO_MANIFEST_DIR");
        let mut seen = 0;
        for file in ["src/browser/webkit.rs", "src/browser/webkit_cookies.rs", "src/browser/webkit_extensions.rs", "src/browser/view.rs", "src/browser/offscreen.rs", "src/fork/hardware.rs"] {
            // Windows checkouts have CRLF line endings.
            let text = std::fs::read_to_string(format!("{root}/{file}")).unwrap().replace("\r\n", "\n");
            for (at, _) in text.match_indices("RcBlock::new(") {
                let line = &text[at..text[at..].find('\n').map_or(text.len(), |n| at + n)];
                if line.ends_with("{});") {
                    continue;
                }
                let body = &text[at + line.len() + 1..];
                let first = body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap();
                seen += 1;
                assert!(first.starts_with("guard::"), "{file}: a block handed to native code doesn't start with a guard (src/fork/guard.rs): {line}");
            }
        }
        assert!(seen >= 17, "found only {seen} blocks; did the files move?");
    }

    /// A native view left in a thread-local at exit aborts the app, so both
    /// engines' quit hooks release them (`browser::view::remove_all`).
    #[test]
    fn both_browser_engines_release_their_views_at_quit() {
        let root = env!("CARGO_MANIFEST_DIR");
        for (file, from, to) in [
            ("src/browser/webkit.rs", "\nfn shutdown() {\n", "\n}\n"),
            ("src/browser/runtime.rs", "cx.on_app_quit(", ".detach();"),
        ] {
            // Windows checkouts have CRLF line endings.
            let text = std::fs::read_to_string(format!("{root}/{file}")).unwrap().replace("\r\n", "\n");
            let body = &text[text.find(from).unwrap() + from.len()..];
            let body = &body[..body.find(to).unwrap()];
            assert!(body.contains("view::remove_all();"), "{file}: quitting leaves the browser containers for exit() to drop");
        }
    }

    #[test]
    fn the_fallback_runs_only_on_a_panic() {
        assert_eq!(run("ok", || panic!("fallback ran without a panic"), || "body"), "body");
    }
}
