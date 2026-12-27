//! FORK(held-close): the window's part of undo for closing a space or tab
//! (`crate::fork::held_close` has the records, the deadline and the file).
//! `src/window.rs` carries one-line `FORK(held-close)` seams: the `mod` line,
//! the "Close space?" dialog's mark, the hold in `space.close` and `tab.close`,
//! `held.reopen` and `tab.end` in `dispatch`, the tick in `tend_terminals` and `held` in
//! `herdr-app ls`.

use super::*;
use crate::fork::held_close::{self, Held, HeldTerminal, Kind};

/// How long the "closed" toast with its Undo stays up.
const TOAST_MS: u64 = 20_000; // docs/fork/interactions.md

/// The name of the toast for several holds, by the first to go back. Not that hold's own toast:
/// reopening one of them from the list leaves the Undo for the rest.
fn batch_toast(first: &str) -> String {
    format!("all-{first}")
}

/// What became of a close the person asked for.
enum Hold {
    /// Not held: the caller ends the terminals.
    No,
    /// Refused, with the reply given: nothing closed.
    Refused,
    /// Held, with how many of its terminals run.
    Done(Box<Held>, usize),
}

/// Set once the first check of this launch ran: holds ended then were overdue at start.
static CHECKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl AppWindow {
    /// A person's `space.close` that answered the app's own dialog: holds the
    /// space. True when the close was handled here (held, or refused with a
    /// reply); false: end the terminals as before.
    pub(super) fn fork_hold_space(&mut self, id: &str, person: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !person || !held_close::take_asked(id, model::now_ms()) {
            return false;
        }
        let Some(space) = self.model.space(id) else { return false };
        let tabs: Vec<String> = space.tabs.iter().map(|t| t.id.clone()).collect();
        let machine = space.machine.clone();
        let extra = self.labeled_for(&tabs);
        self.fork_hold(Kind::Space, id, machine, extra, false, window, cx)
    }

    /// A person's `tab.close` that no caller pre-confirmed: holds the tab (a
    /// space's last tab goes through `space.close` and its dialog instead).
    pub(super) fn fork_hold_tab(&mut self, id: &str, a: &Value, person: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !person || a.get("confirmed").and_then(Value::as_bool) == Some(true) {
            return false;
        }
        let Some(space) = self.model.space_of(id) else { return false };
        let machine = space.machine.clone();
        let extra = self.labeled_for(&[id.to_owned()]);
        let quiet = a.get("quiet").and_then(Value::as_bool) == Some(true);
        self.fork_hold(Kind::Tab, id, machine, extra, quiet, window, cx)
    }

    fn held_terminal(&self, address: &str) -> HeldTerminal {
        let rec = self.live.get(address);
        let label = |k: &str| rec.and_then(|r| r.pointer(&format!("/labels/{k}"))).and_then(Value::as_str).map(str::to_owned);
        let program = rec
            .and_then(Value::as_object)
            .and_then(running_argv)
            .and_then(|a| a.get(0))
            .and_then(Value::as_str)
            .map(|p| p.rsplit('/').next().unwrap_or(p).to_owned());
        HeldTerminal { address: address.to_owned(), space_label: label("herdr.space"), tab_label: label("herdr.tab"), program }
    }

    /// Holds one space or tab and says so in a toast, unless `quiet`. False: the caller ends its terminals.
    #[allow(clippy::too_many_arguments)]
    fn fork_hold(&mut self, kind: Kind, id: &str, machine: Option<String>, extra: Vec<String>, quiet: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.fork_hold_quiet(kind, id, machine, extra, false, cx) {
            Hold::No => false,
            Hold::Refused => true,
            Hold::Done(held, running) => {
                if !quiet {
                    self.fork_held_toast(&held, held_close::hold_setting(), running, window, cx);
                }
                self.fork_held_publish();
                true
            }
        }
    }

    /// Closes tabs the person already said yes to, as one: `tab.end {ids}`. A space whose every
    /// tab is named goes whole, with no "Close space?" question. What can be held is held, and one
    /// toast's Undo brings all of it back, a tab with no terminal in it too; the rest (another
    /// machine's, or with no hold set) ends now, as `tab.close {confirmed: true}` does.
    pub(super) fn fork_end_tabs(&mut self, a: &Value, person: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !person {
            return self.fail("tab.end is for the person: close a tab with tab.close, confirmed: true once they said yes");
        }
        let Some(ids) = held_close::ids_arg(a).filter(|ids| !ids.is_empty()) else { return self.fail("tab.end needs ids, a list of tab ids") };
        let (whole, tabs) = held_close::end_plan(&self.model, &ids);
        if whole.is_empty() && tabs.is_empty() {
            return self.fail("those tabs have closed");
        }
        // As `dispatch` checks for `tab.close`, which reads one target: nothing closes while the
        // layout of a machine named here can't be saved.
        let machines: std::collections::BTreeSet<Option<String>> = whole.iter().map(|id| self.machine_of(id))
            .chain(tabs.iter().map(|id| self.model.space_of(id).and_then(|s| s.machine.clone()))).collect();
        if let Some(error) = machines.iter().find_map(|m| self.require_document(m.as_deref()).err()) {
            return self.fail(error);
        }
        let (mut held, mut running, mut refused) = (Vec::new(), 0, 0);
        let jobs = whole.into_iter().map(|id| (Kind::Space, id)).chain(tabs.into_iter().map(|id| (Kind::Tab, id)));
        for (kind, id) in jobs {
            let space = match kind { Kind::Space => self.model.space(&id), Kind::Tab => self.model.space_of(&id) };
            let Some(space) = space else { continue };
            let machine = space.machine.clone();
            let inside: Vec<String> = match kind { Kind::Space => space.tabs.iter().map(|t| t.id.clone()).collect(), Kind::Tab => vec![id.clone()] };
            let extra = self.labeled_for(&inside);
            match self.fork_hold_quiet(kind, &id, machine, extra, true, cx) {
                Hold::Refused => refused += inside.len(),
                Hold::Done(one, live) => {
                    running += live;
                    held.push(*one);
                }
                Hold::No => {
                    let doomed = match kind { Kind::Space => self.model.remove_space(&id), Kind::Tab => self.model.remove_tab(&id).0 };
                    self.close_terminals(doomed, cx);
                }
            }
        }
        // Each hold keeps its place as it stood when it closed, so the last one goes back first.
        held.reverse();
        match held.as_slice() {
            [] => {}
            [one] => self.fork_held_toast(one, held_close::hold_setting(), running, window, cx),
            many => self.fork_held_batch_toast(many, running, window, cx),
        }
        self.fork_held_publish();
        if refused > 0 {
            self.fail(format!("{refused} of {} tabs didn't close: a terminal there is still changing; try again in a moment", ids.len()));
        }
    }

    /// Holds one space or tab without a toast. `empty`: also one with no terminal running.
    fn fork_hold_quiet(&mut self, kind: Kind, id: &str, machine: Option<String>, extra: Vec<String>, empty: bool, cx: &mut Context<Self>) -> Hold {
        let hold_s = held_close::hold_setting();
        let mut all: Vec<String> = match kind {
            Kind::Space => self.model.space(id).map(|s| s.tabs.iter().flat_map(|t| model::addresses(&t.root)).collect()).unwrap_or_default(),
            Kind::Tab => self.model.tab(id).map(|t| model::addresses(&t.root)).unwrap_or_default(),
        };
        all.extend(extra.iter().cloned());
        let running = all.iter().filter(|a| self.live.contains_key(*a)).count();
        if !held_close::should_hold(true, hold_s, machine.as_deref(), if empty { running.max(1) } else { running }) {
            return Hold::No;
        }
        if all.iter().any(|a| self.changing_terminals.contains(a) || self.closing_terminals.contains_key(a)) {
            self.fail("a terminal here is still changing; try again in a moment");
            return Hold::Refused;
        }
        let now = model::now_ms();
        let hold_id = held_close::with_store(|s| (held_close::new_id(kind, now, &s.held), false));
        let describe = |a: &str| self.held_terminal(a);
        let held = match kind {
            Kind::Space => held_close::capture_space(&self.model, id, hold_id, extra, now, hold_s, describe),
            Kind::Tab => held_close::capture_tab(&self.model, id, hold_id, extra, now, hold_s, describe),
        };
        let Some(held) = held else { return Hold::No };
        // On disk before the window lets go: a crash right after still ends them at the deadline.
        held_close::with_store(|s| {
            s.held.push(held.clone());
            ((), true)
        });
        match kind {
            Kind::Space => {
                self.model.remove_space(id);
            }
            Kind::Tab => {
                self.model.remove_tab(id);
            }
        }
        tracing::info!("held-close: holding {:?} {:?} for {hold_s} s. hold={} terminals={:?}", kind, crate::browser::log_safe(&held.name), held.id, held.addresses());
        let labels: Vec<(String, Value)> = held.terminals.iter()
            .filter(|t| self.live.contains_key(&t.address))
            .map(|t| (t.address.clone(), held_close::holding_labels(&held.id)))
            .collect();
        self.fork_held_label(labels, cx);
        Hold::Done(Box::new(held), running)
    }

    /// Writes each terminal's labels off the UI thread. Until the reply, the
    /// terminal counts as changing, so the window doesn't adopt it into a
    /// space while its old labels still name one.
    fn fork_held_label(&mut self, labels: Vec<(String, Value)>, cx: &mut Context<Self>) {
        if labels.is_empty() {
            return;
        }
        for (address, _) in &labels {
            self.changing_terminals.insert(address.clone());
        }
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            for (address, labels) in labels {
                let core = core.clone();
                let addr = address.clone();
                let result = cx.background_executor().spawn(async move {
                    core.call("terminal.label", json!({ "terminal": addr, "labels": labels }))
                }).await;
                if let Err(e) = result {
                    tracing::error!("held-close: cannot label {address}: {e:#}");
                }
                let _ = this.update(cx, |this, _| { this.changing_terminals.remove(&address); });
            }
        }).detach();
    }

    fn fork_held_toast(&mut self, h: &Held, hold_s: u64, running: usize, window: &mut Window, cx: &mut Context<Self>) {
        let what = match h.kind { Kind::Space => "Space", Kind::Tab => "Tab" };
        let agents = h.terminals.iter().filter(|t| self.is_agent(&t.address)).count();
        let title = format!("{what} \u{201c}{}\u{201d} closed", h.name);
        self.fork_held_notice(&h.id, title, hold_s, running, agents, json!({ "id": h.id }), window, cx);
    }

    /// One toast for everything `tab.end` held; its Undo brings all of it back.
    fn fork_held_batch_toast(&mut self, held: &[Held], running: usize, window: &mut Window, cx: &mut Context<Self>) {
        let agents = held.iter().flat_map(|h| &h.terminals).filter(|t| self.is_agent(&t.address)).count();
        let tabs: usize = held.iter().map(|h| h.tabs.len()).sum();
        let ids: Vec<&str> = held.iter().map(|h| h.id.as_str()).collect();
        self.fork_held_notice(&batch_toast(ids[0]), format!("{tabs} tabs closed"), held_close::hold_setting(), running, agents, json!({ "ids": ids }), window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn fork_held_notice(&mut self, toast: &str, title: String, hold_s: u64, running: usize, agents: usize, undo: Value, window: &mut Window, cx: &mut Context<Self>) {
        let minutes = hold_s.div_ceil(60);
        let body = if running == 0 { format!("It can come back for {minutes} min. Click to undo.") } else { format!(
            "{running} terminal{}{} keep{} running for {minutes} min. Click to undo.",
            if running == 1 { "" } else { "s" },
            if agents > 0 { format!(" ({agents} agent{})", if agents == 1 { "" } else { "s" }) } else { String::new() },
            if running == 1 { "s" } else { "" },
        ) };
        let spec = json!({ "kind": "toast", "notification": {
            "title": title, "body": body, "level": "info", "timeout": TOAST_MS,
            "action": { "name": "held.reopen", "args": undo }, "verb": "Undo",
        } });
        self.open_overlay(format!("held-toast:{toast}"), spec, window, cx);
    }

    fn is_agent(&self, address: &str) -> bool {
        self.live.get(address).and_then(|r| r.pointer("/report/app")).and_then(Value::as_str).is_some_and(|a| !a.is_empty())
    }

    fn fork_held_summary(&self) -> Value {
        let mut all = held_close::with_store(|s| (held_close::summary(s, |a| self.live.contains_key(a), |a| self.is_agent(a)), false));
        // How long a close is held, for a dialog that says it can be undone.
        all["hold_s"] = json!(held_close::hold_setting_watched());
        all
    }

    /// Publishes the held list for the sidebar's chip and the list dialog
    /// (redraws its readers only when it changed).
    fn fork_held_publish(&self) {
        mods::set_shared(held_close::SHARED_KEY.to_owned(), self.fork_held_summary());
    }

    /// `herdr-app ls`: the held spaces and tabs under `held`.
    pub(super) fn fork_held_world(&self, mut world: Value) -> Value {
        world["held"] = self.fork_held_summary()["items"].clone();
        world
    }

    /// `held.reopen {id?, ids?}`: puts a held space or tab back, or all of `ids` in that order.
    /// Neither: the newest; a person with several held gets the list to choose from.
    pub(super) fn fork_held_reopen(&mut self, a: &Value, person: bool, window: &mut Window, cx: &mut Context<Self>) {
        let many = match a.get("ids") {
            None | Some(Value::Null) => None,
            Some(_) => match held_close::ids_arg(a) {
                Some(ids) => Some(ids),
                None => return self.fail("held.reopen's ids is a list of hold ids"),
            },
        };
        let wanted = Self::owned(a, "id");
        let (count, newest) = held_close::with_store(|s| ((s.held.len(), s.newest().map(|h| h.id.clone())), false));
        if count == 0 {
            return self.fail("nothing is held: no closed space or tab to reopen");
        }
        if let Some(ids) = many {
            return self.fork_held_reopen_all(&ids, window, cx);
        }
        if wanted.is_none() && person && count > 1 {
            let spec = json!({ "mod": "held", "kind": "dialog", "width": 520, "height": 360, "props": {} });
            self.open_overlay(mods::new_overlay_id(), spec, window, cx);
            return;
        }
        let Some(id) = wanted.or(newest) else { return };
        let result = self.fork_held_put_back(&id, window, cx);
        self.fork_held_publish();
        self.answer(result);
    }

    /// Puts back each hold of `ids` still held. One reopened on its own since, or past its
    /// deadline, is skipped; one that is refused stays held, and the reply says why.
    fn fork_held_reopen_all(&mut self, ids: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let still: Vec<&String> = held_close::with_store(|s| (ids.iter().filter(|id| s.held.iter().any(|h| h.id == **id)).collect(), false));
        if still.is_empty() {
            return self.fail("none of those are held any more");
        }
        let (mut reopened, mut errors) = (Vec::new(), Vec::new());
        // The person stays where they are: only what closed comes back.
        let shown = self.model.active.clone();
        let selected: Vec<(String, Option<String>)> = self.model.spaces.iter().map(|s| (s.id.clone(), s.active.clone())).collect();
        for id in still {
            match self.fork_held_put_back(id, window, cx) {
                Ok(_) => reopened.push(id.clone()),
                Err(e) => errors.push(e),
            }
        }
        if shown.is_some() {
            // Set, not selected: select_tab would also bring back a tab that is put away.
            for (space, tab) in selected {
                if let Some(space) = self.model.space_mut(&space) {
                    space.active = tab;
                }
            }
            self.model.active = shown;
        }
        self.remove_overlay(&format!("held-toast:{}", batch_toast(&ids[0])), window, cx);
        self.fork_held_publish();
        if errors.is_empty() {
            self.answer(Ok(json!({ "reopened": reopened })));
        } else {
            self.fail(errors.join("\n"));
        }
    }

    fn fork_held_put_back(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<Value, String> {
        self.require_document(None)?;
        let Some(held) = held_close::with_store(|s| { let h = s.take(id); let changed = h.is_some(); (h, changed) }) else {
            return Err(format!("nothing held with id {id:?}"));
        };
        let shown: Vec<&str> = held.terminals.iter().map(|t| t.address.as_str()).filter(|a| self.model.pane_of(a).is_some()).collect();
        let refusal = if shown.is_empty() { held_close::restore(&mut self.model, &held).err() } else {
            Some(format!("{} already has a pane again: close that pane, then reopen {:?}", shown.join(", "), held.name))
        };
        if let Some(error) = refusal {
            let error = error + &held_close::still_held(&held, model::now_ms());
            tracing::warn!("held-close: reopen refused. hold={} reason={}", held.id, crate::browser::log_safe(&error));
            held_close::with_store(|s| { s.held.push(held); ((), true) });
            return Err(error);
        }
        tracing::info!("held-close: reopened {:?} {:?}. hold={} terminals={:?}", held.kind, crate::browser::log_safe(&held.name), held.id, held.addresses());
        let labels: Vec<(String, Value)> = held.terminals.iter()
            .filter(|t| self.live.contains_key(&t.address))
            .map(|t| (t.address.clone(), held_close::restored_labels(t)))
            .collect();
        self.fork_held_label(labels, cx);
        self.remove_overlay(&format!("held-toast:{}", held.id), window, cx);
        Ok(json!({ "reopened": held.id, "kind": held.kind, "name": held.name }))
    }

    /// Every tick: ends the holds whose deadline passed (wall clock, so a sleep
    /// past it ends it on waking; the first check of a launch ends the ones that
    /// ran out while the app was closed), logging each. Only terminals still
    /// marked with that hold and given no pane since are ended.
    pub(super) fn fork_held_tick(&mut self, cx: &mut Context<Self>) {
        if !self.listed_once {
            return;
        }
        let at_start = !CHECKED.swap(true, std::sync::atomic::Ordering::Relaxed);
        let now = model::now_ms();
        let due = held_close::with_store(|s| {
            let (due, kept) = held_close::split_due(std::mem::take(&mut s.held), now);
            s.held = kept;
            let changed = !due.is_empty();
            (due, changed)
        });
        for h in due {
            tracing::warn!("{}", held_close::expiry_line(&h, at_start));
            let doomed: Vec<String> = h.addresses().into_iter()
                .filter(|a| self.model.pane_of(a).is_none()
                    && self.live.get(a).and_then(|r| r.pointer(&format!("/labels/{}", held_close::LABEL))).and_then(Value::as_str) == Some(h.id.as_str()))
                .collect();
            self.close_terminals(doomed, cx);
        }
        self.fork_held_publish();
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    #[test]
    fn closing_holds_for_a_person_and_ends_now_for_a_script() {
        crate::window::fork_mods::tests::in_own_process("window::fork_held::tests", "held_close_flow");
    }

    type Calls = Arc<Mutex<Vec<(String, Value)>>>;

    fn calls_of(calls: &Calls, method: &str) -> Vec<Value> {
        calls.lock().unwrap().iter().filter(|(m, _)| m == method).map(|(_, p)| p.clone()).collect()
    }

    fn live(space: &str, tab: &str) -> Value {
        json!({ "state": "live", "labels": { "herdr.space": space, "herdr.tab": tab }, "report": { "app": "claude-code" } })
    }

    #[gpui::test]
    fn held_close_flow(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("held_close_flow") {
            return;
        }
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "", json!({ "id": "context", "type": "block", "content": { "tab": "active" } }));
        let calls: Calls = Arc::default();
        let log = calls.clone();
        let core = crate::hc::scripted(move |method, params| {
            log.lock().unwrap().push((method.to_owned(), params.clone()));
            Ok(json!({}))
        });
        let kills = |c: &Calls| calls_of(c, "terminal.kill").iter().filter_map(|p| p["terminal"].as_str().map(str::to_owned)).collect::<Vec<_>>();
        view.update_in(cx, |this, window, cx| {
            this.core = core;
            this.model.add_space("s1", "one", "/", super::Tab::new("t1", "", "a", "term-a"));
            this.model.add_tab_unselected("s1", super::Tab::new("t2", "", "b", "term-b"));
            this.model.add_space("s2", "two", "/", super::Tab::new("t3", "", "c", "term-c"));
            this.model.add_space("s3", "three", "/", super::Tab::new("t4", "", "d", "term-d"));
            this.live.insert("term-a".into(), live("s1", "t1"));
            this.live.insert("term-b".into(), live("s1", "t2"));
            this.live.insert("term-c".into(), live("s2", "t3"));
            this.live.insert("term-d".into(), live("s3", "t4"));
            this.documents.entry(String::new()).or_default().available = true;
            this.sync(window, cx);

            // A script's confirmed close ends the terminals now, as before.
            let out = this.run_as("space.close", json!({ "id": "s2", "confirmed": true }), false, window, cx);
            assert!(out.get("error").is_none(), "{out}");
            assert!(this.model.space("s2").is_none());
            // So does a mod's pre-confirmed close (the worktree mod waits for the kill).
            this.run_as("space.close", json!({ "id": "s3", "confirmed": true }), true, window, cx);
            assert!(this.model.space("s3").is_none());
        });
        cx.run_until_parked();
        assert_eq!(kills(&calls), ["term-c", "term-d"]);
        assert_eq!(crate::fork::held_close::with_store(|s| (s.held.len(), false)), 0, "nothing held");

        // A person's close through the app's dialog: held, not ended.
        view.update_in(cx, |this, window, cx| {
            this.run_as("space.close", json!({ "id": "s1" }), true, window, cx);
            assert!(this.model.space("s1").is_some(), "the dialog asks first");
            this.run_as("space.close", json!({ "id": "s1", "confirmed": true }), true, window, cx);
            assert!(this.model.space("s1").is_none(), "the space leaves the window");
            assert!(this.overlays.iter().any(|o| o.id.starts_with("held-toast:")), "a toast offers undo");
        });
        cx.run_until_parked();
        assert_eq!(kills(&calls), ["term-c", "term-d"], "no terminal of a held space is ended");
        let labels = calls_of(&calls, "terminal.label");
        let hold = crate::fork::held_close::with_store(|s| (s.held[0].id.clone(), false));
        for t in ["term-a", "term-b"] {
            assert!(labels.iter().any(|p| p["terminal"] == t && p["labels"]["herdr.held"] == hold && p["labels"]["herdr.space"] == ""), "{t} is labeled held: {labels:?}");
        }
        assert_eq!(crate::mods::shared("fork.held").unwrap()["agents"], 2, "the chip counts the live agents");
        let world = view.update(cx, |this, _| this.world());
        assert_eq!(world["held"][0]["terminals"], json!(["term-a", "term-b"]), "herdr-app ls lists it under held");

        // Undo: the space is back with both tabs and the same addresses.
        view.update_in(cx, |this, window, cx| {
            let out = this.run_as("held.reopen", json!({}), true, window, cx);
            assert!(out.get("error").is_none(), "{out}");
            assert_eq!(this.model.space("s1").map(|s| s.tabs.len()), Some(2));
            assert_eq!(this.model.pane_of("term-a").as_deref(), Some("a"));
            assert_eq!(this.model.pane_of("term-b").as_deref(), Some("b"));
        });
        cx.run_until_parked();
        let labels = calls_of(&calls, "terminal.label");
        assert!(labels.iter().any(|p| p["terminal"] == "term-a" && p["labels"]["herdr.space"] == "s1" && p["labels"]["herdr.tab"] == "t1" && p["labels"]["herdr.held"] == ""), "{labels:?}");
        assert_eq!(crate::fork::held_close::with_store(|s| (s.held.len(), false)), 0);

        // A person's tab close is held too; at the deadline its terminal ends.
        view.update_in(cx, |this, window, cx| {
            this.run_as("tab.close", json!({ "id": "t2" }), true, window, cx);
            assert!(this.model.tab("t2").is_none());
        });
        cx.run_until_parked();
        assert_eq!(kills(&calls), ["term-c", "term-d"]);
        let hold = crate::fork::held_close::with_store(|s| {
            s.held[0].deadline_ms = 1; // long past: a sleep through the deadline
            (s.held[0].id.clone(), true)
        });
        view.update_in(cx, |this, _, cx| {
            this.live.get_mut("term-b").unwrap()["labels"] = json!({ "herdr.space": "", "herdr.tab": "", "herdr.held": hold });
            this.listed_once = true;
            this.fork_held_tick(cx);
        });
        cx.run_until_parked();
        assert_eq!(kills(&calls), ["term-c", "term-d", "term-b"], "the hold ran out: its terminal is ended");
        assert_eq!(crate::fork::held_close::with_store(|s| (s.held.len(), false)), 0);
        assert!(crate::fork::held_close::load(&crate::fork::held_close::path()).held.is_empty(), "and it is gone from the file");
        cx.run_until_parked();
        view.update_in(cx, |this, window, cx| {
            // A quiet close (a shell nobody used) is held as well, with no toast.
            // Beside another tab: a space's last one asks first.
            this.model.add_tab_unselected("s1", super::Tab::new("t6", "", "f", "term-f"));
            let toasts = this.overlays.iter().filter(|o| o.id.starts_with("held-toast:")).count();
            let out = this.run_as("tab.close", json!({ "id": "t1", "quiet": true }), true, window, cx);
            assert!(out.get("error").is_none(), "{out}");
            assert!(this.model.pane_of("term-a").is_none());
            assert_eq!(this.overlays.iter().filter(|o| o.id.starts_with("held-toast:")).count(), toasts);
            assert_eq!(crate::fork::held_close::with_store(|s| (s.held.len(), false)), 1);
            this.run_as("held.reopen", json!({}), true, window, cx);
            assert_eq!(this.model.pane_of("term-a").as_deref(), Some("a"));
        });
    }

    #[test]
    fn ending_several_tabs_holds_them_together_and_one_undo_brings_all_back() {
        crate::window::fork_mods::tests::in_own_process("window::fork_held::tests", "held_end_flow");
    }

    #[gpui::test]
    fn held_end_flow(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("held_end_flow") {
            return;
        }
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "", json!({ "id": "empty", "type": "row", "children": [] }));
        let calls: Calls = Arc::default();
        let log = calls.clone();
        let core = crate::hc::scripted(move |method, params| {
            log.lock().unwrap().push((method.to_owned(), params.clone()));
            Ok(json!({}))
        });
        let toasts = |this: &crate::window::AppWindow| this.overlays.iter().filter(|o| o.id.starts_with("held-toast:")).count();
        let order = |this: &crate::window::AppWindow| this.model.spaces.iter().map(|s| (s.id.clone(), s.tabs.iter().map(|t| t.id.clone()).collect::<Vec<_>>())).collect::<Vec<_>>();
        let ends = json!({ "ids": ["t2", "t1", "t3", "t4", "t5"] });
        let before = view.update_in(cx, |this, window, cx| {
            this.core = core;
            this.model.add_space("s1", "one", "/", super::Tab::new("t1", "", "a", "term-a"));
            this.model.add_tab_unselected("s1", super::Tab::new("t2", "", "b", "term-b"));
            this.model.add_space("s2", "two", "/", super::Tab::new("t3", "", "c", "term-c"));
            this.model.add_space("s3", "three", "/", super::Tab::new("t0", "", "z", "term-z"));
            // t4 holds no running terminal, and stands before the shown t0.
            this.model.add_tab_unselected("s3", super::Tab::new("t5", "", "e", "term-e"));
            let s3 = this.model.space_mut("s3").unwrap();
            s3.tabs.insert(0, super::Tab::new("t4", "", "d", "term-d"));
            assert_eq!(s3.active.as_deref(), Some("t0"));
            for (term, space, tab) in [("a", "s1", "t1"), ("b", "s1", "t2"), ("c", "s2", "t3"), ("z", "s3", "t0"), ("e", "s3", "t5")] {
                this.live.insert(format!("term-{term}"), live(space, tab));
            }
            // A project whose one tab is put away, which has no part in this.
            this.model.add_space("p1", "away", "/", super::Tab::new("t9", "", "y", "term-y"));
            this.model.tab_mut("t9").unwrap().settled = Some(1);
            this.model.active = Some("s3".into());
            this.documents.entry(String::new()).or_default().available = true;
            this.sync(window, cx);
            let before = order(this);

            let out = this.run_as("tab.end", ends.clone(), false, window, cx);
            assert!(out.get("error").is_some(), "a script can't: {out}");
            assert_eq!(order(this), before);

            // While the layout can't be saved nothing closes.
            this.documents.entry(String::new()).or_default().available = false;
            let out = this.run_as("tab.end", ends.clone(), true, window, cx);
            assert!(out.get("error").is_some(), "{out}");
            assert_eq!(order(this), before);
            this.documents.entry(String::new()).or_default().available = true;

            let out = this.run_as("tab.end", ends.clone(), true, window, cx);
            assert!(out.get("error").is_none(), "{out}");
            assert_eq!(this.model.spaces.iter().filter(|s| s.id.starts_with('s')).map(|s| s.id.as_str()).collect::<Vec<_>>(), ["s3"], "emptied spaces go, with no question");
            assert_eq!(toasts(this), 1, "one toast for all of it");
            before
        });
        cx.run_until_parked();
        assert!(calls_of(&calls, "terminal.kill").is_empty(), "nothing is ended");
        view.update_in(cx, |this, window, cx| {
            assert_eq!(crate::fork::held_close::with_store(|s| (s.held.len(), false)), 4, "two spaces and two tabs");
            let toast = this.overlays.iter().find(|o| o.id.starts_with("held-toast:")).map(|o| o.id.clone()).unwrap();
            let ids: Vec<String> = crate::fork::held_close::with_store(|s| {
                (s.held.iter().rev().map(|h| h.id.clone()).collect(), false)
            });
            assert_eq!(toast, format!("held-toast:{}", super::batch_toast(&ids[0])));
            // One comes back on its own from the list: the Undo for the rest stays.
            let out = this.run_as("held.reopen", json!({ "id": ids[0] }), true, window, cx);
            assert!(out.get("error").is_none(), "{out}");
            assert_eq!(toasts(this), 1);
            this.model.select_tab("t0");
            let out = this.run_as("held.reopen", json!({ "ids": ids }), true, window, cx);
            assert!(out.get("error").is_none(), "{out}");
            assert_eq!(order(this), before, "every space and tab is where it was");
            assert_eq!(toasts(this), 0);
            assert_eq!((this.model.active.as_deref(), this.model.space("s3").unwrap().active.as_deref()), (Some("s3"), Some("t0")), "the person stays where they were");
            assert_eq!(this.model.tab("t9").unwrap().settled, Some(1), "a tab put away stays put away");
            let out = this.run_as("held.reopen", json!({ "ids": ids }), true, window, cx);
            assert!(out.get("error").is_some(), "a second undo has nothing to do");
        });
        assert_eq!(crate::fork::held_close::with_store(|s| (s.held.len(), false)), 0);
    }
}
