//! FORK(desktop-notices): an agent that needs the person, or a program's own
//! notice (`FORK(harness-alerts)`), also goes to the system's notifications
//! when the agent's Herdr window is not in front. The layout option `desktop_notices`
//! picks `background` (only then), `always` or `never`; a layout without it
//! gets `never`, so upstream's layouts never ask for notification rights.
//! A notice's tag is the agent's toast id, so the next one replaces it (on
//! macOS; Linux keeps each), and
//! clicking it brings the window up on that agent. Called from
//! `fork_agent_toasts.rs`; `src/window.rs` carries the `mod` line and one line
//! in `follow_notification_clicks` that hands agent notices to [`clicked`].

use super::*;

/// The option's key.
const OPTION: &str = "desktop_notices";

/// When notices go to the system.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum When {
    Background,
    Always,
    Never,
}

/// The option's value as a [`When`]: missing or unknown means never.
pub(super) fn when(value: Option<&str>) -> When {
    match value {
        Some("background") => When::Background,
        Some("always") => When::Always,
        _ => When::Never,
    }
}

/// Whether to post, given whether a Herdr window is in front.
pub(super) fn posts(when: When, app_in_front: bool) -> bool {
    match when {
        When::Always => true,
        When::Background => !app_in_front,
        When::Never => false,
    }
}

/// The agent a notice's tag names (see `agent_toast_id`).
pub(super) fn agent_of(tag: &str) -> Option<&str> {
    tag.strip_prefix("agent-toast:").filter(|a| !a.is_empty())
}

/// A click on one of these notices brings up the first window running its
/// agent and focuses it. Upstream's `follow_notification_clicks` holds the
/// app's one click handler (a second registration replaces the first) and
/// calls this first; `true` means the tag was an agent notice's.
pub(super) fn clicked(tag: &str, cx: &mut App) -> bool {
    let Some(agent) = agent_of(tag) else { return false };
    show_agent(agent, cx);
    true
}

/// Brings up the first window running `agent` (any running terminal) and
/// focuses it; `false` when no window does.
pub(super) fn show_agent(agent: &str, cx: &mut App) -> bool {
    for handle in cx.windows() {
        let Some(handle) = handle.downcast::<AppWindow>() else { continue };
        let done = handle.update(cx, |this, window, cx| {
            if !this.live.contains_key(agent) {
                return false;
            }
            window.activate_window();
            this.run_as("agent.focus", json!({ "terminal": agent }), true, window, cx);
            true
        });
        if done.unwrap_or(false) {
            return true;
        }
    }
    false
}

impl AppWindow {
    /// Posts `notification` (an agent toast's props) as the system notice of
    /// the agent at `home`, when the layout's option says so. "In front" is
    /// this window being active (`mainWindow` stays set when the app is not).
    pub(super) fn post_desktop_notice(&self, home: &str, notification: &Value, window: &Window, cx: &mut Context<Self>) {
        let options = self.chrome.resolve_options(self.person.layouts.get(&self.layout_name).unwrap_or(&Value::Null));
        if !posts(when(options.get(OPTION).and_then(Value::as_str)), window.is_window_active()) {
            return;
        }
        // With Settings > Alerts on System, upstream already posts the toast itself.
        if self.person.notifications == crate::settings::NotificationDelivery::System {
            return;
        }
        let text = |k: &str| notification.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
        cx.show_system_notification(gpui::SystemNotification {
            tag: super::fork_agent_toasts::agent_toast_id(home).into(),
            title: text("title").into(),
            body: text("body").into(),
            actions: Vec::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{When, agent_of, posts, when};

    #[test]
    fn a_layout_without_the_option_never_posts() {
        assert_eq!(when(None), When::Never);
        assert_eq!(when(Some("sometimes")), When::Never);
        assert!(!posts(when(None), false));
    }

    #[test]
    fn background_posts_only_when_no_window_is_in_front() {
        assert!(posts(When::Background, false));
        assert!(!posts(When::Background, true));
        assert!(posts(When::Always, true));
        assert!(!posts(When::Never, false));
    }

    #[test]
    fn a_tag_names_its_agent() {
        assert_eq!(agent_of(&super::super::fork_agent_toasts::agent_toast_id("t1")), Some("t1"));
        assert_eq!(agent_of("agent-toast:"), None);
        assert_eq!(agent_of("other"), None);
    }
}
