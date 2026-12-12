//! FORK(callback-guard): a panic in a fork function that native code calls
//! (WebKit's delegate methods and blocks, ghostty's callbacks) stops that one
//! call, not the app.
//!
//! Such a function is entered straight from Objective-C or C. A panic can't
//! unwind through those frames, so without a guard it aborts the app. The guard
//! catches it, logs one line naming the callback, and returns the callback's
//! safe answer. The panic hook (`fork::crash`) has already written the message
//! and backtrace to `crash.log`, so nothing about the bug is hidden.
//!
//! Catching a panic can leave that callback's own state half-updated. That is
//! the trade: one feature may misbehave until the app restarts, instead of the
//! whole app stopping.

use std::panic::{AssertUnwindSafe, catch_unwind};

/// Runs `body`; if it panics, logs the callback's `name` and returns `fallback()`.
pub fn run<R>(name: &str, fallback: impl FnOnce() -> R, body: impl FnOnce() -> R) -> R {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => {
            tracing::error!(
                target: "herdr_app::guard",
                "{name} panicked and was stopped there; the app goes on. crash.log has the panic and its backtrace."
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
        for file in ["src/browser/webkit.rs", "src/browser/webkit_extensions.rs", "src/browser/view.rs"] {
            let text = std::fs::read_to_string(format!("{root}/{file}")).unwrap();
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
        assert!(seen >= 67, "found only {seen} native callbacks; did the files move?");
    }

    #[test]
    fn the_fallback_runs_only_on_a_panic() {
        assert_eq!(run("ok", || panic!("fallback ran without a panic"), || "body"), "body");
    }
}
