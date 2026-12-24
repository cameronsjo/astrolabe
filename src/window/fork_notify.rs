//! FORK(app-notify): runs `app.notify` and `app.withdraw_notification`
//! (cameronsjo/herdr-app#404): system notifications posted from the shell,
//! credited to the app, whose click shows a terminal. Tags, click targets and
//! the permission check are `crate::fork::app_notify`; `src/window.rs` carries
//! the `mod` line, the dispatch line and one line in
//! `follow_notification_clicks`.

use super::*;
use crate::fork::app_notify::{self, Permission};
use std::sync::mpsc::Sender;

/// A click on a CLI notification that names a running terminal shows it.
/// `false` leaves the click to upstream's handler, which brings the app forward.
pub(super) fn clicked(tag: &str, cx: &mut App) -> bool {
    app_notify::take_target(tag).is_some_and(|terminal| fork_desktop_notices::show_agent(&terminal, cx))
}

impl AppWindow {
    pub(super) fn fork_notify(&mut self, name: &str, a: &Value, reply: &mut Option<Sender<Value>>, window: &mut Window, cx: &mut Context<Self>) {
        let tag = match app_notify::text(a, "tag").map(|tag| app_notify::system_tag(&tag)) {
            Some(Err(error)) => return self.fail(format!("{name}: {error}")),
            Some(Ok(tag)) => tag,
            None => app_notify::untagged(),
        };
        if name == "app.withdraw_notification" {
            app_notify::cancel(&tag);
            app_notify::take_target(&tag);
            cx.dismiss_system_notification(&tag).detach();
            return;
        }
        // Empty is none, as `--terminal "$HC_TERMINAL_ID"` gives outside Herdr.
        let terminal = Self::owned(a, "terminal").filter(|t| !t.is_empty());
        if let Some(t) = terminal.as_ref().filter(|t| !self.live.contains_key(*t)) {
            return self.fail(format!("{name}: no running terminal {t:?}"));
        }
        let notification = gpui::SystemNotification {
            tag: tag.clone().into(),
            title: app_notify::text(a, "title").unwrap_or_default().into(),
            body: app_notify::body(app_notify::text(a, "body").unwrap_or_default()).into(),
            actions: Vec::new(),
        };
        // The system answers later, so the reply goes from the task: `ok` only once it is posted.
        // A withdraw or a newer post with this tag may come first: then this one stays unshown.
        let reply = reply.take();
        let post = app_notify::begin(&tag);
        let permission = app_notify::permission().with_timeout(app_notify::PERMISSION_WAIT, cx.background_executor());
        cx.spawn_in(window, async move |this, cx| {
            let refusal = permission.await.unwrap_or(Permission::Unknown).refusal();
            let _ = this.update_in(cx, |this, window, cx| {
                let current = app_notify::finish(post);
                if current && refusal.is_none() {
                    app_notify::set_target(&tag, terminal);
                    cx.show_system_notification(notification);
                }
                match (reply, refusal) {
                    // Not an error: a caller's fallback would show what was replaced or withdrawn.
                    (Some(reply), None) if !current => drop(reply.send(json!({ "ok": true, "superseded": true }))),
                    (Some(reply), None) => drop(reply.send(json!({ "ok": true }))),
                    (Some(reply), Some(error)) => drop(reply.send(json!({ "error": error }))),
                    // A key or a mod ran it: nobody reads a reply. With alerts on System the
                    // toast would itself be a system notification, and ask for permission.
                    (None, Some(error)) if this.person.notifications != settings::NotificationDelivery::System => this.command_error("app.notify", error, window, cx),
                    (None, Some(error)) => tracing::warn!("app.notify: {error}"),
                    (None, None) => {}
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use crate::fork::app_notify::{ANSWER, PERMISSION_WAIT, Permission};
    use crate::mods::Request;
    use serde_json::{Value, json};
    use std::time::Duration;

    #[test]
    fn the_cli_posts_replaces_withdraws_and_is_clicked() {
        crate::window::fork_mods::tests::in_own_process("window::fork_notify::tests", "cli_notifications");
    }

    /// Sends what `herdr-app do <name>` sends and returns the reply, if it came.
    fn ask(view: &gpui::Entity<super::AppWindow>, cx: &mut gpui::VisualTestContext, name: &str, args: Value) -> Option<Value> {
        let (reply, answer) = std::sync::mpsc::channel();
        let cmd = json!({ "do": name, "args": args });
        view.update_in(cx, |this, window, cx| this.handle(Request::Control { cmd, reply }, window, cx));
        cx.run_until_parked();
        answer.try_recv().ok()
    }

    #[gpui::test]
    fn cli_notifications(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("cli_notifications") {
            return;
        }
        cx.update(|cx| {
            cx.set_app_identity("dev.herdr.test", "Herdr");
            crate::window::follow_notification_clicks(cx);
        });
        let layout = json!({ "id": "context", "type": "block", "content": { "tab": "active" } });
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "", layout);
        view.update_in(cx, |this, window, cx| {
            this.model.add_space("s1", "one", "/", super::Tab::new("t1", "", "a", "term-a"));
            this.model.add_space("s2", "two", "/", super::Tab::new("t2", "", "b", "term-b"));
            for t in ["term-a", "term-b"] {
                this.live.insert(t.into(), json!({ "state": "live" }));
            }
            this.model.select_tab("t1");
            this.documents.entry(String::new()).or_default().available = true;
            this.sync(window, cx);
        });
        let ok = Some(json!({ "ok": true }));
        let delivered = |cx: &mut gpui::VisualTestContext| -> Vec<(String, String, String)> {
            cx.delivered_system_notifications().iter().map(|n| (n.tag.to_string(), n.title.to_string(), n.body.to_string())).collect()
        };
        let note = |tag: &str, title: &str, body: &str| (tag.to_owned(), title.to_owned(), body.to_owned());
        let shown = |view: &gpui::Entity<super::AppWindow>, cx: &mut gpui::VisualTestContext| view.update(cx, |this, _| this.model.active_tab().map(|t| t.id.clone()));
        let click = |cx: &mut gpui::VisualTestContext, tag: &str| {
            cx.simulate_system_notification_response(gpui::SystemNotificationResponse { tag: tag.to_owned().into(), action_id: None });
            cx.run_until_parked();
        };

        // The same tag replaces; a numeric title is still a title.
        assert_eq!(ask(&view, cx, "app.notify", json!({ "title": "old", "body": "b", "tag": "desk", "terminal": "term-a" })), ok);
        assert_eq!(ask(&view, cx, "app.notify", json!({ "title": 404, "body": "a<b", "tag": "desk", "terminal": "term-b" })), ok);
        assert_eq!(delivered(cx), [note("herdr-cli/desk", "404", &crate::fork::app_notify::body("a<b".into()))]);

        // A click shows the terminal the last post named.
        assert_eq!(shown(&view, cx).as_deref(), Some("t1"));
        click(cx, "herdr-cli/desk");
        assert_eq!(shown(&view, cx).as_deref(), Some("t2"));

        // Withdrawn. Without a tag, posts never replace each other, and a click changes no tab.
        assert_eq!(ask(&view, cx, "app.withdraw_notification", json!({ "tag": "desk" })), ok);
        assert_eq!(delivered(cx), []);
        for title in ["one", "two"] {
            assert_eq!(ask(&view, cx, "app.notify", json!({ "title": title, "body": "b", "terminal": "" })), ok);
        }
        let untagged = delivered(cx);
        assert_eq!(untagged.iter().map(|n| n.1.as_str()).collect::<Vec<_>>(), ["one", "two"]);
        click(cx, &untagged[0].0);
        assert_eq!(shown(&view, cx).as_deref(), Some("t2"));

        // Refused before anything is posted.
        let posted = cx.shown_system_notifications().len();
        for (args, says) in [
            (json!({ "title": "t", "body": "b", "tag": "a/b" }), "tag must be"),
            (json!({ "title": "t", "body": "b", "terminal": "gone" }), "no running terminal"),
            (json!({ "title": "t" }), "needs body"),
        ] {
            let reply = ask(&view, cx, "app.notify", args).unwrap();
            assert!(reply["error"].as_str().unwrap().contains(says), "{reply}");
        }
        for (state, name) in [(Permission::Denied, "notifications_denied"), (Permission::NotAsked, "notifications_not_asked")] {
            ANSWER.set(Some(state));
            let reply = ask(&view, cx, "app.notify", json!({ "title": "t", "body": "b" })).unwrap();
            assert!(reply["error"].as_str().unwrap().starts_with(name), "{reply}");
        }
        // The system never answers: an error in time for the CLI, and still nothing posted.
        ANSWER.set(None);
        let (reply, answer) = std::sync::mpsc::channel();
        let cmd = json!({ "do": "app.notify", "args": { "title": "t", "body": "b" } });
        view.update_in(cx, |this, window, cx| this.handle(Request::Control { cmd, reply }, window, cx));
        cx.run_until_parked();
        assert!(answer.try_recv().is_err());
        cx.executor().advance_clock(PERMISSION_WAIT + Duration::from_millis(100));
        cx.run_until_parked();
        assert!(answer.try_recv().unwrap()["error"].as_str().unwrap().starts_with("notifications_unknown"));
        assert_eq!(cx.shown_system_notifications().len(), posted);

        // Posts still waiting for the answer: a newer one with the tag wins, a withdrawn one never shows.
        ANSWER.set(Some(Permission::Allowed));
        let answers = view.update_in(cx, |this, window, cx| {
            let mut answers = Vec::new();
            for (name, args) in [
                ("app.notify", json!({ "title": "first", "body": "b", "tag": "race" })),
                ("app.notify", json!({ "title": "second", "body": "b", "tag": "race" })),
                ("app.notify", json!({ "title": "gone", "body": "b", "tag": "gone" })),
                ("app.withdraw_notification", json!({ "tag": "gone" })),
            ] {
                let (reply, answer) = std::sync::mpsc::channel();
                this.handle(Request::Control { cmd: json!({ "do": name, "args": args }), reply }, window, cx);
                answers.push(answer);
            }
            answers
        });
        cx.run_until_parked();
        let superseded: Vec<bool> = answers.iter().map(|a| a.try_recv().unwrap()["superseded"] == true).collect();
        assert_eq!(superseded, [true, false, true, false]);
        let titles: Vec<String> = cx.shown_system_notifications()[posted..].iter().map(|n| n.title.to_string()).collect();
        assert_eq!(titles, ["second"]);
    }
}
