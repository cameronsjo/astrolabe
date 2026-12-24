//! FORK(app-notify): what `app.notify` and `app.withdraw_notification` need
//! besides the window: the tag a CLI notification gets, the terminal its
//! click shows, and whether the system would show it at all. The commands run
//! in `src/window/fork_notify.rs`.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::{Duration, SystemTime};

use serde_json::Value;

/// CLI tags live under their own prefix, as a mod's do under `herdr-mod/`, so
/// neither replaces the other's notifications.
const PREFIX: &str = "herdr-cli/";

/// How long to wait for the system to say whether notifications are allowed:
/// under the control socket's 5 s, so the caller hears why nothing was posted.
pub const PERMISSION_WAIT: Duration = Duration::from_secs(3);

/// Click targets kept; past this the oldest click only brings the app forward.
const TARGETS_MAX: usize = 256;

/// The system tag for a caller's `tag` (`[A-Za-z0-9_-]{1,64}`).
pub fn system_tag(tag: &str) -> Result<String, String> {
    let ok = (1..=64).contains(&tag.len()) && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok { Ok(format!("{PREFIX}{tag}")) } else { Err("tag must be 1 to 64 letters, digits, - or _".into()) }
}

/// A tag for a notification posted without one. No caller can name it (it has
/// a dot), and none from an earlier run has it, so it never replaces another.
pub fn untagged() -> String {
    format!("{PREFIX}auto.{:x}", SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos())
}

/// The CLI reads a flag's value as JSON when it can, so `--body 1.10` would
/// arrive as 1.1. These commands take text only: puts each flag back as typed.
pub fn as_typed(command: &str, flags: &[String], args: &mut Value) {
    if !matches!(command, "app.notify" | "app.withdraw_notification") {
        return;
    }
    // One JSON object instead of flags pairs with nothing here.
    for pair in flags.chunks_exact(2) {
        if let Some(key) = pair[0].strip_prefix("--") {
            args[key] = Value::String(pair[1].clone());
        }
    }
}

/// An argument as text; a number in a JSON object is its digits.
pub fn text(args: &Value, key: &str) -> Option<String> {
    match args.get(key)? {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// The body as the system should get it. Linux notification servers may read
/// it as markup, where relayed text could make a link or lose its `a<b`; the
/// other systems, and every title, take plain text.
pub fn body(text: String) -> String {
    if cfg!(target_os = "linux") { escape_markup(&text) } else { text }
}

fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

thread_local! {
    /// The terminal a click on each notification shows: (system tag, terminal).
    static TARGETS: RefCell<VecDeque<(String, String)>> = const { RefCell::new(VecDeque::new()) };
}

/// Remembers what a click on `system_tag` shows, in place of what an earlier
/// notification with that tag did.
pub fn set_target(system_tag: &str, terminal: Option<String>) {
    take_target(system_tag);
    let Some(terminal) = terminal else { return };
    TARGETS.with_borrow_mut(|targets| {
        if targets.len() == TARGETS_MAX {
            targets.pop_front();
        }
        targets.push_back((system_tag.to_owned(), terminal));
    });
}

/// The terminal `system_tag` points at, forgotten.
pub fn take_target(system_tag: &str) -> Option<String> {
    TARGETS.with_borrow_mut(|targets| {
        let at = targets.iter().position(|(tag, _)| tag == system_tag)?;
        targets.remove(at).map(|(_, terminal)| terminal)
    })
}

thread_local! {
    /// The newest post per tag still waiting for the permission answer.
    static WAITING: RefCell<Vec<(String, u64)>> = const { RefCell::new(Vec::new()) };
    static NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Starts a post: an earlier one with this tag that still waits is out of date.
pub fn begin(system_tag: &str) -> u64 {
    cancel(system_tag);
    let id = NEXT.replace(NEXT.get() + 1);
    WAITING.with_borrow_mut(|waiting| waiting.push((system_tag.to_owned(), id)));
    id
}

/// Ends the wait of post `id`: whether it is still the one to show.
pub fn finish(id: u64) -> bool {
    WAITING.with_borrow_mut(|waiting| waiting.iter().position(|(_, i)| *i == id).map(|at| waiting.swap_remove(at)).is_some())
}

/// Drops the post with this tag that still waits, if any.
pub fn cancel(system_tag: &str) {
    WAITING.with_borrow_mut(|waiting| waiting.retain(|(tag, _)| tag != system_tag));
}

/// Whether the system shows this app's notifications.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))] // only macOS asks for permission
pub enum Permission {
    Allowed,
    Denied,
    NotAsked,
    /// Not running from an app bundle, so macOS has no app to credit.
    NoBundle,
    Unknown,
}

impl Permission {
    /// Why nothing is posted: the state's name first, for scripts, then what to do.
    pub fn refusal(self) -> Option<&'static str> {
        match self {
            Permission::Allowed => None,
            Permission::Denied => Some("notifications_denied: allow Herdr in System Settings > Notifications"),
            Permission::NotAsked => Some("notifications_not_asked: macOS has not asked yet; run `herdr-app do app.test_notification` while the person is there to answer"),
            Permission::NoBundle => Some("notifications_unavailable: this Herdr does not run from an app bundle"),
            Permission::Unknown => Some("notifications_unknown: the system did not say whether Herdr may show notifications"),
        }
    }

    /// From macOS's `UNAuthorizationStatus`; `None` outside an app bundle.
    #[cfg(any(test, target_os = "macos"))]
    pub fn from_macos(status: Option<isize>) -> Self {
        match status {
            None => Permission::NoBundle,
            Some(0) => Permission::NotAsked,
            Some(1) => Permission::Denied,
            // Provisional (3) goes to Notification Center without a banner.
            Some(2 | 3) => Permission::Allowed,
            Some(_) => Permission::Unknown,
        }
    }
}

/// Asks the system. The answer may never come: the caller sets a limit.
#[cfg(all(target_os = "macos", not(test)))]
pub async fn permission() -> Permission {
    let (tx, rx) = async_channel::bounded(1);
    // A thread of its own: the call itself can wait on the notification service.
    let asked = std::thread::Builder::new().name("notification-permission".into()).spawn(move || {
        gpui_macos::notification_authorization_status(move |status| {
            let _ = tx.try_send(status);
        });
    });
    if asked.is_err() {
        return Permission::Unknown;
    }
    rx.recv().await.map_or(Permission::Unknown, Permission::from_macos)
}

/// Linux and Windows have no permission to ask for, and gpui only logs a
/// failed post there, so this can't say more.
#[cfg(all(not(target_os = "macos"), not(test)))]
pub async fn permission() -> Permission {
    Permission::Allowed
}

#[cfg(test)]
thread_local! {
    /// What the system answers in a test; `None`: it never does.
    pub static ANSWER: std::cell::Cell<Option<Permission>> = const { std::cell::Cell::new(Some(Permission::Allowed)) };
}

#[cfg(test)]
pub fn permission() -> impl Future<Output = Permission> {
    let answer = ANSWER.get();
    async move {
        match answer {
            Some(answer) => answer,
            None => std::future::pending().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tags_are_scoped_and_checked() {
        assert_eq!(system_tag("desk_1-a").unwrap(), "herdr-cli/desk_1-a");
        assert!(system_tag(&"a".repeat(64)).is_ok());
        for bad in ["", "a/b", "a.b", "a b", "é", &"a".repeat(65)] {
            assert!(system_tag(bad).is_err(), "{bad:?}");
        }
        assert!(system_tag(untagged().strip_prefix(PREFIX).unwrap()).is_err(), "no caller can name an untagged one");
    }

    #[test]
    fn flags_reach_the_window_as_typed() {
        let flags = ["--title", "404", "--body", "1.10", "--tag", "1e5"].map(String::from);
        let mut args = json!({ "title": 404, "body": 1.1, "tag": 100000.0 });
        let read = args.clone();
        as_typed("tab.new", &flags, &mut args);
        assert_eq!(args, read, "other commands keep JSON values");
        as_typed("app.notify", &flags, &mut args);
        assert_eq!(args, json!({ "title": "404", "body": "1.10", "tag": "1e5" }));
        let mut object = json!({ "title": "t" });
        as_typed("app.notify", &[object.to_string()], &mut object);
        assert_eq!(object, json!({ "title": "t" }));
    }

    #[test]
    fn numbers_in_a_json_object_are_text() {
        let args = json!({ "title": 404, "body": true, "tag": null });
        assert_eq!(text(&args, "title").as_deref(), Some("404"));
        assert_eq!(text(&args, "body").as_deref(), Some("true"));
        assert_eq!(text(&args, "tag"), None);
        assert_eq!(text(&args, "terminal"), None);
    }

    #[test]
    fn a_body_is_never_markup() {
        assert_eq!(escape_markup("a<b && <a href=\"x\">y</a>"), "a&lt;b &amp;&amp; &lt;a href=\"x\"&gt;y&lt;/a&gt;");
        assert_eq!(body("a<b".into()), if cfg!(target_os = "linux") { "a&lt;b" } else { "a<b" });
    }

    #[test]
    fn a_later_post_replaces_the_click_target_and_old_ones_go() {
        set_target("a", Some("t1".into()));
        set_target("a", Some("t2".into()));
        assert_eq!(take_target("a").as_deref(), Some("t2"));
        assert_eq!(take_target("a"), None);
        set_target("a", Some("t1".into()));
        set_target("a", None);
        assert_eq!(take_target("a"), None);
        for i in 0..=TARGETS_MAX {
            set_target(&i.to_string(), Some("t".into()));
        }
        assert_eq!(take_target("0"), None);
        assert!(take_target("1").is_some());
    }

    #[test]
    fn only_a_granted_permission_posts() {
        for (status, name) in [
            (None, Some("notifications_unavailable")),
            (Some(0), Some("notifications_not_asked")),
            (Some(1), Some("notifications_denied")),
            (Some(2), None),
            (Some(3), None),
            (Some(9), Some("notifications_unknown")),
        ] {
            let refusal = Permission::from_macos(status).refusal();
            assert_eq!(refusal.map(|r| r.split(':').next().unwrap()), name, "{status:?}");
        }
    }
}
