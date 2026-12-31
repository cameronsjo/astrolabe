//! FORK(arrange): runs `tab.arrange` (Linear CAM-2384), which puts a tab's
//! panes side by side or evens out its splits. The tree work is `crate::fork::arrange`; `src/window.rs`
//! carries only a `FORK(arrange)` call site.

use super::*;
use crate::fork::arrange;
use std::sync::Mutex;

/// The last joins, newest last, so one can be taken apart. They end with the app.
static JOINED: Mutex<Vec<arrange::Joined>> = Mutex::new(Vec::new());
const KEPT: usize = 40;

impl AppWindow {
    pub(super) fn fork_arrange(&mut self, a: &Value, active_ctx: Option<String>, cx: &mut Context<Self>) {
        let how = Self::arg(a, "how");
        let (apart, equal) = (how == Some("apart"), how == Some("equal"));
        if !apart && !equal && how != Some("side-by-side") {
            return self.fail("tab.arrange: how must be \"side-by-side\" or \"equal\"");
        }
        // Not a string: without this it would arrange the tab's own panes, which nothing undoes.
        if a.get("from").is_some_and(|v| !v.is_string()) {
            return self.fail("tab.arrange: from must be a tab's id");
        }
        let from = Self::owned(a, "from");
        if equal && from.is_some() {
            return self.fail("tab.arrange: equal takes no from");
        }
        if apart && from.is_none() {
            return self.fail("tab.arrange: apart needs from, the tab that joined");
        }
        let Some(id) = Self::owned(a, "id").or(active_ctx) else {
            return self.fail("no tab to arrange");
        };
        let Some(space) = self.model.space_of(&id).filter(|s| s.tab(&id).is_some()) else {
            return self.fail(format!("no tab {id:?}"));
        };
        if let Err(error) = self.require_document(space.machine.as_deref()) {
            return self.fail(error);
        }
        // A `terminal.keep` still in flight lands in its tab by the pane tree
        // this replaces: wait for it.
        if self
            .pending_terminals
            .values()
            .any(|p| matches!(&p.change, TerminalChange::Keep { tab, .. } if *tab == id))
        {
            return self.fail("a terminal is still being given a pane here; try again in a moment");
        }
        if let Some(from) = from {
            return self.fork_join(&from, &id, apart, cx);
        }
        let Some(tab) = self.model.tab_mut(&id) else {
            return self.fail(format!("no tab {id:?}"));
        };
        let arranged = if equal { arrange::equal(&tab.root) } else { arrange::side_by_side(&tab.root) };
        match arranged {
            Err(e) => self.fail(format!("tab.arrange: {e}")),
            Ok(None) => self.answer(Ok(json!({ "ok": true, "changed": false }))),
            Ok(Some(root)) => {
                tab.root = root;
                tab.zoomed = None;
                self.answer(Ok(json!({ "ok": true, "changed": true })));
            }
        }
    }
}

impl AppWindow {
    /// Puts tab `from`'s panes beside tab `into`'s, or (`apart`) back in a tab of their own.
    fn fork_join(&mut self, from: &str, into: &str, apart: bool, cx: &mut Context<Self>) {
        let mut kept = JOINED.lock().unwrap_or_else(|e| e.into_inner());
        let undo = kept.iter().rposition(|j| j.into == into && j.tab.id == from);
        // The terminals whose tab changes, and the ones labeled for it that have no pane yet.
        let mut terminals: Vec<String> = match (apart, undo) {
            (true, None) => return self.fail("nothing to take apart: that tab didn't join this one, or the app restarted since"),
            (true, Some(i)) => arrange::returning(&self.model, &kept[i]),
            (false, _) => match self.model.tab(from) {
                Some(tab) => model::addresses(&tab.root),
                None => return self.fail(format!("no tab {from:?}")),
            },
        };
        if !apart {
            terminals.extend(self.labeled_for(&[from.to_owned()]));
        }
        // As for a tab that moves to another space: one getting or losing its pane is labeled when that ends,
        // and one on its way to a space this empties would lose its place.
        let empties = self.model.space_of(from).filter(|s| s.tabs.len() == 1).map(|s| s.id.clone());
        let keeping = self.pending_terminals.values().any(|p| {
            matches!(&p.change, TerminalChange::Keep { space, tab, .. } if tab == from || empties.as_ref() == Some(space))
        });
        if keeping || terminals.iter().any(|t| self.changing_terminals.contains(t)) {
            return self.fail("a terminal here is still getting or losing its pane; try again in a moment");
        }
        let (tab, space, closed) = if let (true, Some(i)) = (apart, undo) {
            match arrange::apart(&mut self.model, &kept[i]) {
                Ok(space) => {
                    kept.remove(i);
                    (from, space, None)
                }
                Err(e) => return self.fail(e),
            }
        } else {
            let space = self.model.space_of(into).map(|s| s.id.clone()).unwrap_or_default();
            match arrange::join(&mut self.model, from, into) {
                Ok(j) => {
                    let closed = j.closed.then(|| j.space.clone());
                    kept.push(j);
                    let over = kept.len().saturating_sub(KEPT);
                    kept.drain(..over);
                    (into, space, closed)
                }
                Err(e) => return self.fail(e),
            }
        };
        drop(kept);
        self.relabel(terminals, &space, Some(tab), cx);
        self.answer(Ok(json!({ "ok": true, "changed": true, "space": space, "closed": closed })));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// Runs the window test `name` alone in a process of its own: the
    /// window's tests share one app home.
    fn alone(name: &str) {
        let home =
            crate::test_tmp().join(format!("herdr-fork-arrange-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("window::fork_arrange::tests::{name}"),
                "--nocapture",
                "--test-threads=1",
            ])
            .env("HERDR_APP_HOME", &home)
            .env("HERDR_TEST_WINDOW", format!("fork_{name}"))
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&home);
        let log = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.status.success() && log.contains("1 passed"), "{log}");
    }

    #[test]
    fn refuses_any_how_it_does_not_know() {
        alone("refuses_how");
    }

    #[test]
    fn clears_zoom_and_keeps_focus() {
        alone("zoom_focus");
    }

    #[test]
    fn equal_evens_the_splits_from_a_key() {
        alone("equal_splits");
    }

    #[test]
    fn refuses_while_a_keep_is_pending() {
        alone("keep_pending");
    }

    #[test]
    fn a_tab_joins_another_and_comes_apart() {
        alone("join_apart");
    }

    #[gpui::test]
    fn join_apart(cx: &mut gpui::TestAppContext) {
        if std::env::var("HERDR_TEST_WINDOW").as_deref() != Ok("fork_join_apart") {
            return;
        }
        let (view, cx) = three_panes(cx);
        view.update_in(cx, |this, window, cx| {
            this.model.add_tab_unselected("s1", super::Tab::new("t2", "two", "d", "term-d"));
            this.live.insert("term-d".into(), json!({ "state": "live" }));
            let join = json!({ "id": "t2", "from": "t1", "how": "side-by-side" });
            let apart = json!({ "id": "t2", "from": "t1", "how": "apart" });
            let out = this.run_as("tab.arrange", apart.clone(), false, window, cx);
            assert!(out.get("error").is_some(), "nothing joined yet: {out}");
            this.changing_terminals.insert("term-b".into());
            let out = this.run_as("tab.arrange", join.clone(), false, window, cx);
            assert!(out.get("error").is_some() && this.model.tab("t1").is_some(), "waits for a terminal on the move: {out}");
            this.changing_terminals.clear();
            let out = this.run_as("tab.arrange", json!({ "id": "t1", "from": null, "how": "side-by-side" }), false, window, cx);
            assert!(out.get("error").is_some(), "an unset from arranges nothing: {out}");
            let out = this.run_as("tab.arrange", join, false, window, cx);
            assert_eq!(out, json!({ "ok": true, "changed": true, "space": "s1", "closed": null }), "{out}");
            assert!(this.model.tab("t1").is_none());
            assert_eq!(this.model.active_tab().unwrap().id, "t2");
            assert_eq!(this.model.tab("t2").unwrap().root.panes().len(), 4);
            // Their labels name the tab they are in now, until that is written they count as changing.
            assert!(["term-a", "term-b", "term-c"].iter().all(|t| this.changing_terminals.contains(*t)));
            this.changing_terminals.clear();
            let out = this.run_as("tab.arrange", apart.clone(), false, window, cx);
            assert_eq!(out, json!({ "ok": true, "changed": true, "space": "s1", "closed": null }), "{out}");
            assert_eq!(pane_ids(this), ["a", "b", "c"]);
            this.changing_terminals.clear();
            let out = this.run_as("tab.arrange", apart, false, window, cx);
            assert!(out.get("error").is_some(), "once: {out}");
        });
    }

    /// A window with space s1, tab t1 shown: Row(a, Column(b, c)), a focused.
    fn three_panes(
        cx: &mut gpui::TestAppContext,
    ) -> (gpui::Entity<super::AppWindow>, &mut gpui::VisualTestContext) {
        let (view, cx) = crate::window::tests::open_window(
            cx,
            "unused",
            "",
            json!({
                "id": "context", "type": "block", "content": { "tab": "active" }
            }),
        );
        view.update_in(cx, |this, window, cx| {
            this.model
                .add_space("s1", "one", "/", super::Tab::new("t1", "", "a", "term-a"));
            assert!(this.model.split("a", super::Axis::Row, "b", "term-b"));
            assert!(this.model.split("b", super::Axis::Column, "c", "term-c"));
            for t in ["term-a", "term-b", "term-c"] {
                this.live.insert(t.into(), json!({ "state": "live" }));
            }
            this.model.select_tab("t1");
            this.documents.entry(String::new()).or_default().available = true;
            this.sync(window, cx);
        });
        (view, cx)
    }

    fn pane_ids(this: &super::AppWindow) -> Vec<String> {
        this.model
            .tab("t1")
            .unwrap()
            .root
            .panes()
            .iter()
            .map(|p| p.id.clone())
            .collect()
    }

    #[gpui::test]
    fn refuses_how(cx: &mut gpui::TestAppContext) {
        if std::env::var("HERDR_TEST_WINDOW").as_deref() != Ok("fork_refuses_how") {
            return;
        }
        let (view, cx) = three_panes(cx);
        view.update_in(cx, |this, window, cx| {
            let before = this.model.tab("t1").unwrap().root.clone();
            // A missing `how` is refused by the command table before this runs.
            for args in [json!({}), json!({ "id": "t1", "how": null }), json!({ "how": "" })] {
                let out = this.run_as("tab.arrange", args.clone(), false, window, cx);
                assert!(out.get("error").is_some(), "{args}: {out}");
            }
            for args in [
                json!({ "how": "stacked" }),
                json!({ "how": "side-by-side-ish" }),
                json!({ "id": "t1", "how": "Side-By-Side" }),
            ] {
                let out = this.run_as("tab.arrange", args.clone(), false, window, cx);
                assert_eq!(
                    out,
                    json!({ "error": "tab.arrange: how must be \"side-by-side\" or \"equal\"" }),
                    "{args}"
                );
            }
            assert_eq!(this.model.tab("t1").unwrap().root, before);
            // The positive control: the right word changes the tab.
            let out = this.run_as(
                "tab.arrange",
                json!({ "how": "side-by-side" }),
                false,
                window,
                cx,
            );
            assert_eq!(out, json!({ "ok": true, "changed": true }));
            assert_ne!(this.model.tab("t1").unwrap().root, before);
        });
    }

    #[gpui::test]
    fn zoom_focus(cx: &mut gpui::TestAppContext) {
        if std::env::var("HERDR_TEST_WINDOW").as_deref() != Ok("fork_zoom_focus") {
            return;
        }
        let (view, cx) = three_panes(cx);
        view.update_in(cx, |this, window, cx| {
            assert!(this.model.toggle_zoom("b"));
            assert_eq!(this.model.tab("t1").unwrap().focused.as_deref(), Some("b"));
            let out = this.run_as(
                "tab.arrange",
                json!({ "id": "t1", "how": "side-by-side" }),
                false,
                window,
                cx,
            );
            assert_eq!(out, json!({ "ok": true, "changed": true }), "{out}");
            let tab = this.model.tab("t1").unwrap();
            assert_eq!(tab.zoomed, None);
            assert_eq!(tab.focused.as_deref(), Some("b"));
            assert_eq!(pane_ids(this), ["a", "b", "c"]);
            assert_eq!(tab.root.children().len(), 3);
            // Arranged already: nothing changes.
            let out = this.run_as(
                "tab.arrange",
                json!({ "how": "side-by-side" }),
                false,
                window,
                cx,
            );
            assert_eq!(out, json!({ "ok": true, "changed": false }), "{out}");
        });
    }

    #[gpui::test]
    fn equal_splits(cx: &mut gpui::TestAppContext) {
        if std::env::var("HERDR_TEST_WINDOW").as_deref() != Ok("fork_equal_splits") {
            return;
        }
        let (view, cx) = three_panes(cx);
        view.update_in(cx, |this, window, cx| {
            // d right of a: a and d are a quarter each, b over c has half.
            assert!(this.model.split("a", super::Axis::Row, "d", "term-d"));
            this.live.insert("term-d".into(), json!({ "state": "live" }));
            assert!(this.model.toggle_zoom("d"));
            // What the key `tab.arrange:equal` sends.
            let args = crate::commands::shorthand(crate::commands::find("tab.arrange").unwrap(), "equal");
            let out = this.run_as("tab.arrange", args.clone(), true, window, cx);
            assert_eq!(out, json!({ "ok": true, "changed": true }), "{out}");
            let tab = this.model.tab("t1").unwrap();
            assert_eq!((tab.zoomed.as_deref(), tab.focused.as_deref()), (None, Some("d")));
            assert_eq!(pane_ids(this), ["a", "d", "b", "c"]);
            this.sync(window, cx);
            let out = this.run_as("tab.arrange", args, true, window, cx);
            assert_eq!(out, json!({ "ok": true, "changed": false }), "{out}");
            let out = this.run_as("tab.arrange", json!({ "how": "equal", "from": "t2" }), false, window, cx);
            assert_eq!(out, json!({ "error": "tab.arrange: equal takes no from" }));
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.update_in(cx, |this, _, _| {
            let bounds = this.bounds.borrow();
            let width = |id: &str| f32::from(bounds[id].size.width);
            for id in ["d", "b", "c"] {
                assert!((width(id) - width("a")).abs() <= 1.0, "{id}: {} beside {}", width(id), width("a"));
            }
        });
    }

    #[gpui::test]
    fn keep_pending(cx: &mut gpui::TestAppContext) {
        if std::env::var("HERDR_TEST_WINDOW").as_deref() != Ok("fork_keep_pending") {
            return;
        }
        let (view, cx) = three_panes(cx);
        view.update_in(cx, |this, window, cx| {
            let pending = |tab: &str| super::PendingTerminalChange {
                change: super::TerminalChange::Keep {
                    space: "s1".into(),
                    tab: tab.into(),
                    pane: "p9".into(),
                    name: "x".into(),
                    target: None,
                    axis: super::Axis::Row,
                },
                reply: std::sync::mpsc::channel().1,
            };
            let args = json!({ "id": "t1", "how": "side-by-side" });
            let before = this.model.tab("t1").unwrap().root.clone();
            this.pending_terminals.insert("term-k".into(), pending("t1"));
            let out = this.run_as("tab.arrange", args.clone(), false, window, cx);
            assert!(out.get("error").is_some(), "{out}");
            assert_eq!(this.model.tab("t1").unwrap().root, before);
            this.pending_terminals.clear();
            this.pending_terminals.insert("term-k".into(), pending("t2"));
            let out = this.run_as("tab.arrange", args, false, window, cx);
            assert_eq!(out, json!({ "ok": true, "changed": true }), "{out}");
        });
    }
}
