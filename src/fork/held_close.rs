//! FORK(held-close): undo for closing a space or a tab.
//!
//! A person's `space.close` (after the app's own "Close space?" dialog) or
//! `tab.close` (not pre-confirmed) puts the container in a **held** list
//! instead of ending its terminals: the space or tab leaves the window, its
//! terminals keep running (core keep stays on), and their `herdr.space` /
//! `herdr.tab` labels are cleared so the window does not adopt them back. A
//! `herdr.held=<id>` label marks them. `held.reopen` puts the container back
//! with its tab tree and the same terminal addresses; at the deadline
//! (settings.json `hold_close_s`, default 600, clamped to 0-1800; 0 = end at
//! once as before) the terminals are ended and the event is logged.
//!
//! The list is persisted (`held.json` in the app home), so an app quit, crash or
//! sleep never leaves terminals running unseen: on start, overdue holds are
//! ended and logged, the rest listed again. Deadlines are wall-clock times.
//!
//! This file is the pure part: the records, the deadline, the clamp, capture
//! and restore against the model, and the file. The window's part is
//! `src/window/fork_held.rs`.

use crate::layout::Node;
use crate::model::{Model, Space, Tab};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// settings.json's key for the hold, in seconds.
pub const SETTING: &str = "hold_close_s";
/// The hold when settings.json has none.
pub const DEFAULT_HOLD_S: u64 = 600;
/// The longest hold the setting can ask for.
pub const MAX_HOLD_S: u64 = 1800;
/// The label that marks a held terminal with its hold's id.
pub const LABEL: &str = "herdr.held";
/// The shared value the sidebar's "Held" chip and the list dialog read.
pub const SHARED_KEY: &str = "fork.held";
/// How long the app's own "Close space?" dialog counts as the person's: a
/// confirmed close of that space within this time is held.
pub const ASKED_MS: u64 = 120_000;

/// What was closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Space,
    Tab,
}

/// A tab as it was, enough to put it back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeldTab {
    pub id: String,
    pub name: String,
    pub root: Node,
    #[serde(default)]
    pub focused: Option<String>,
    #[serde(default)]
    pub zoomed: Option<String>,
    /// Its place in its space when it was closed (None: held by a build that didn't keep it).
    #[serde(default)]
    pub index: Option<usize>,
    #[serde(default)]
    pub rest: Map<String, Value>,
}

/// The space a held item belongs to: the whole space for a held space, the
/// space a held tab was in (to make it again if it is gone).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeldSpace {
    pub id: String,
    pub name: String,
    pub folder: String,
    /// Its place in the space list when it was closed.
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub active: Option<String>,
    #[serde(default)]
    pub rest: Map<String, Value>,
}

/// One held terminal and the labels it had, written back on undo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeldTerminal {
    pub address: String,
    #[serde(default)]
    pub space_label: Option<String>,
    #[serde(default)]
    pub tab_label: Option<String>,
    /// The program running when it was held (its process name), for the log.
    #[serde(default)]
    pub program: Option<String>,
}

/// A closed space or tab whose terminals still run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub id: String,
    pub kind: Kind,
    /// The name shown for it (the space's or the tab's).
    pub name: String,
    pub space: HeldSpace,
    pub tabs: Vec<HeldTab>,
    pub terminals: Vec<HeldTerminal>,
    pub closed_ms: u64,
    pub deadline_ms: u64,
}

impl Held {
    pub fn addresses(&self) -> Vec<String> {
        self.terminals.iter().map(|t| t.address.clone()).collect()
    }
}

/// The hold in seconds for settings.json's `hold_close_s` value: missing or
/// not a number is the default; out of range is clamped to 0-1800.
pub fn hold_seconds(raw: Option<&Value>) -> u64 {
    match raw.and_then(Value::as_f64) {
        None => DEFAULT_HOLD_S,
        Some(s) if s.is_nan() || s <= 0.0 => 0,
        Some(s) => (s.round() as u64).min(MAX_HOLD_S),
    }
}

/// settings.json's `hold_close_s`, read when a close happens (settings.json
/// keeps keys the app's own settings don't name).
pub fn hold_setting() -> u64 {
    let raw = std::fs::read_to_string(crate::settings::path()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let value = raw.as_ref().and_then(|v| v.get(SETTING));
    if value.is_some_and(|v| !v.is_number()) {
        tracing::warn!("settings.json {SETTING} is not a number; holding closes for {DEFAULT_HOLD_S} s");
    }
    hold_seconds(value)
}

/// [`hold_setting`] for the window's tick, which asks often: the file is read again only once it
/// changed.
pub fn hold_setting_watched() -> u64 {
    static LAST: Mutex<Option<(Option<std::time::SystemTime>, u64)>> = Mutex::new(None);
    let changed = std::fs::metadata(crate::settings::path()).and_then(|m| m.modified()).ok();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    match *last {
        Some((at, hold)) if at == changed => hold,
        _ => {
            let hold = hold_setting();
            *last = Some((changed, hold));
            hold
        }
    }
}

/// Whether a close is held rather than ending its terminals now: a person's
/// close, with a hold set, of a space on this computer, with terminals running.
pub fn should_hold(person: bool, hold_s: u64, machine: Option<&str>, live_terminals: usize) -> bool {
    person && hold_s > 0 && machine.is_none() && live_terminals > 0
}

fn held_tab((index, t): (usize, &Tab)) -> HeldTab {
    HeldTab { index: Some(index), id: t.id.clone(), name: t.name.clone(), root: t.root.clone(), focused: t.focused.clone(), zoomed: t.zoomed.clone(), rest: t.rest.clone() }
}

fn held_space(model: &Model, s: &Space) -> HeldSpace {
    HeldSpace {
        id: s.id.clone(),
        name: s.name.clone(),
        folder: s.folder.clone(),
        index: model.spaces.iter().position(|p| p.id == s.id).unwrap_or(model.spaces.len()),
        active: s.active.clone(),
        rest: s.rest.clone(),
    }
}

fn tab_of(h: &HeldTab) -> Tab {
    Tab { id: h.id.clone(), name: h.name.clone(), root: h.root.clone(), focused: h.focused.clone(), before: Vec::new(), zoomed: h.zoomed.clone(), settled: None, rest: h.rest.clone() }
}

/// A new hold's id: unique among `taken`, readable in logs.
pub fn new_id(kind: Kind, now: u64, taken: &[Held]) -> String {
    let base = format!("{}-{now}", match kind { Kind::Space => "space", Kind::Tab => "tab" });
    let mut id = base.clone();
    let mut n = 1;
    while taken.iter().any(|h| h.id == id) {
        n += 1;
        id = format!("{base}-{n}");
    }
    id
}

/// The hold for space `id` as it is now, before it is removed. `extra`:
/// terminals labeled for its tabs that have no pane. `terminal` describes
/// one address (its labels and program).
pub fn capture_space(model: &Model, id: &str, hold_id: String, extra: Vec<String>, now: u64, hold_s: u64, terminal: impl Fn(&str) -> HeldTerminal) -> Option<Held> {
    let s = model.space(id)?;
    let tabs: Vec<HeldTab> = s.tabs.iter().enumerate().map(held_tab).collect();
    let name = model.space_name(s, &crate::mods::home().to_string_lossy());
    Some(build(hold_id, Kind::Space, name, held_space(model, s), tabs, extra, now, hold_s, terminal))
}

/// The hold for tab `id` as it is now, before it is removed.
pub fn capture_tab(model: &Model, id: &str, hold_id: String, extra: Vec<String>, now: u64, hold_s: u64, terminal: impl Fn(&str) -> HeldTerminal) -> Option<Held> {
    let s = model.space_of(id)?;
    let at = s.tabs.iter().position(|t| t.id == id)?;
    let t = &s.tabs[at];
    let name = Model::tab_name(s, t);
    Some(build(hold_id, Kind::Tab, name, held_space(model, s), vec![held_tab((at, t))], extra, now, hold_s, terminal))
}

#[allow(clippy::too_many_arguments)]
fn build(id: String, kind: Kind, name: String, space: HeldSpace, tabs: Vec<HeldTab>, extra: Vec<String>, now: u64, hold_s: u64, terminal: impl Fn(&str) -> HeldTerminal) -> Held {
    let mut addresses: Vec<String> = tabs.iter().flat_map(|t| crate::model::addresses(&t.root)).collect();
    for a in extra {
        if !addresses.contains(&a) {
            addresses.push(a);
        }
    }
    let terminals = addresses.iter().map(|a| terminal(a)).collect();
    Held { id, kind, name, space, tabs, terminals, closed_ms: now, deadline_ms: now.saturating_add(hold_s.saturating_mul(1000)) }
}

/// Puts a held space or tab back in the model, selected. A held space whose
/// id is in use again (a tab closed before it was reopened first, which made
/// the space again) gets its tabs back in front of the ones open there. A tab
/// whose id is open again is refused; the caller keeps the hold.
pub fn restore(model: &mut Model, h: &Held) -> Result<(), String> {
    if let Some(t) = h.tabs.iter().find(|t| model.tab(&t.id).is_some()) {
        return Err(format!("tab {:?} of {:?} is open again: close it, then reopen {:?}", t.name, h.name, h.name));
    }
    match h.kind {
        Kind::Space => {
            if let Some(open) = model.space_mut(&h.space.id) {
                let mut tabs: Vec<Tab> = h.tabs.iter().map(tab_of).collect();
                tabs.append(&mut open.tabs);
                open.tabs = tabs;
                let selected = h.space.active.clone().filter(|a| h.tabs.iter().any(|t| t.id == *a)).or_else(|| h.tabs.first().map(|t| t.id.clone()));
                if let Some(tab) = selected {
                    model.select_tab(&tab);
                }
                model.recent.retain(|r| !(r.name == h.space.name && r.folder == h.space.folder));
                model.active = Some(h.space.id.clone());
                return Ok(());
            }
            let s = Space {
                id: h.space.id.clone(),
                name: h.space.name.clone(),
                folder: h.space.folder.clone(),
                machine: None,
                tabs: h.tabs.iter().map(tab_of).collect(),
                active: h.space.active.clone().filter(|a| h.tabs.iter().any(|t| t.id == *a)).or_else(|| h.tabs.first().map(|t| t.id.clone())),
                rest: h.space.rest.clone(),
            };
            let at = h.space.index.min(model.spaces.len());
            model.spaces.insert(at, s);
            // Closing put it in `recent`; open again, it isn't recent.
            model.recent.retain(|r| !(r.name == h.space.name && r.folder == h.space.folder));
            model.active = Some(h.space.id.clone());
        }
        Kind::Tab => {
            let Some(tab) = h.tabs.first() else { return Err("a held tab with no tab".into()) };
            if let Some(space) = model.space_mut(&h.space.id) {
                let at = tab.index.unwrap_or(space.tabs.len()).min(space.tabs.len());
                space.tabs.insert(at, tab_of(tab));
            } else {
                // Its space went too (its last other tab closed): make the space again.
                let mut space = h.clone();
                space.kind = Kind::Space;
                space.space.active = Some(tab.id.clone());
                return restore(model, &space);
            }
            model.select_tab(&tab.id);
        }
    }
    Ok(())
}

/// What a refused reopen adds: the hold stays, and when its terminals end.
pub fn still_held(h: &Held, now: u64) -> String {
    let minutes = h.deadline_ms.saturating_sub(now).div_ceil(60_000);
    format!("; its {} terminal{} stay held and end in {minutes} min unless it is reopened (held.reopen {{\"id\": {:?}}})", h.terminals.len(), if h.terminals.len() == 1 { "" } else { "s" }, h.id)
}

/// The labels a held terminal gets back on undo: its own from before the hold.
pub fn restored_labels(t: &HeldTerminal) -> Value {
    json!({ "herdr.space": t.space_label.clone().unwrap_or_default(), "herdr.tab": t.tab_label.clone().unwrap_or_default(), LABEL: "" })
}

/// The labels a terminal gets while held: out of every space and tab, marked with the hold.
pub fn holding_labels(hold_id: &str) -> Value {
    json!({ "herdr.space": "", "herdr.tab": "", LABEL: hold_id })
}

/// The `ids` argument: a list of strings, else None.
pub fn ids_arg(a: &Value) -> Option<Vec<String>> {
    a.get("ids")?.as_array()?.iter().map(|v| v.as_str().map(str::to_owned)).collect()
}

/// How `tab.end` closes `ids`: the spaces that lose every tab, which go whole, then the other
/// tabs, both in the order they stand. An id that is no open tab is left out.
pub fn end_plan(model: &Model, ids: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut spaces, mut tabs) = (Vec::new(), Vec::new());
    for s in &model.spaces {
        let named: Vec<&Tab> = s.tabs.iter().filter(|t| ids.contains(&t.id)).collect();
        if !named.is_empty() && named.len() == s.tabs.len() {
            spaces.push(s.id.clone());
        } else {
            tabs.extend(named.iter().map(|t| t.id.clone()));
        }
    }
    (spaces, tabs)
}

/// Splits `list` into the holds whose deadline has passed at `now` and the
/// rest. Wall-clock: a machine that slept past a deadline ends that hold at
/// the first check after it wakes.
pub fn split_due(list: Vec<Held>, now: u64) -> (Vec<Held>, Vec<Held>) {
    list.into_iter().partition(|h| h.deadline_ms <= now)
}

/// The held list.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Store {
    #[serde(default)]
    pub held: Vec<Held>,
}

impl Store {
    /// The newest hold (last closed).
    pub fn newest(&self) -> Option<&Held> {
        self.held.iter().max_by_key(|h| h.closed_ms)
    }

    pub fn take(&mut self, id: &str) -> Option<Held> {
        let i = self.held.iter().position(|h| h.id == id)?;
        Some(self.held.remove(i))
    }
}

/// Where the list is kept.
pub fn path() -> PathBuf {
    crate::mods::app_dir().join("held.json")
}

/// Reads the list; a missing file is an empty list, an unreadable one is
/// reported and treated as empty (its terminals then keep running unseen
/// until the parked list shows them, which beats ending them on a guess).
pub fn load(path: &Path) -> Store {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
            tracing::error!("held-close: cannot read {}: {e}; no holds restored", path.display());
            Store::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Store::default(),
        Err(e) => {
            tracing::error!("held-close: cannot read {}: {e}; no holds restored", path.display());
            Store::default()
        }
    }
}

pub fn save(path: &Path, store: &Store) {
    let text = serde_json::to_string_pretty(store).unwrap_or_else(|_| "{}".into()) + "\n";
    if let Err(e) = crate::persist::write_atomic(path, text) {
        tracing::error!("held-close: cannot write {}: {e}", path.display());
    }
}

/// The app's list, loaded from [`path`] on first use.
static STORE: Mutex<Option<Store>> = Mutex::new(None);

/// Runs `f` on the app's list, loading it first; saves it when `f` says it changed it.
pub fn with_store<T>(f: impl FnOnce(&mut Store) -> (T, bool)) -> T {
    let mut guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    let store = guard.get_or_insert_with(|| load(&path()));
    let (out, changed) = f(store);
    if changed {
        save(&path(), store);
    }
    out
}

/// Spaces the app's own "Close space?" dialog asked about, and when.
static ASKED: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());

/// The app asked the person whether to close space `id`.
pub fn asked(id: &str, now: u64) {
    let mut a = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    a.retain(|(s, at)| s != id && now.saturating_sub(*at) < ASKED_MS);
    a.push((id.to_owned(), now));
}

/// Whether a confirmed close of `id` answers the app's own dialog (asked in
/// the last [`ASKED_MS`]); the mark is used up.
pub fn take_asked(id: &str, now: u64) -> bool {
    let mut a = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    let found = a.iter().any(|(s, at)| s == id && now.saturating_sub(*at) < ASKED_MS);
    a.retain(|(s, _)| s != id);
    found
}

/// One line for the log when a hold ends at its deadline.
pub fn expiry_line(h: &Held, overdue_at_start: bool) -> String {
    let programs: Vec<&str> = h.terminals.iter().filter_map(|t| t.program.as_deref()).collect();
    format!(
        "held-close: hold ended{}; ending terminals. kind={:?} name={:?} hold={} terminals={:?} programs={:?} closed_ms={} deadline_ms={}",
        if overdue_at_start { " while the app was closed" } else { "" },
        h.kind,
        crate::browser::log_safe(&h.name),
        h.id,
        h.addresses(),
        programs,
        h.closed_ms,
        h.deadline_ms,
    )
}

/// The shared value (and `herdr-app ls`'s `held`): each hold newest first,
/// with how many of its terminals still run and how many of those are agents.
pub fn summary(store: &Store, live: impl Fn(&str) -> bool, agent: impl Fn(&str) -> bool) -> Value {
    let mut items: Vec<&Held> = store.held.iter().collect();
    items.sort_by_key(|h| std::cmp::Reverse(h.closed_ms));
    let items: Vec<Value> = items
        .iter()
        .map(|h| {
            let running: Vec<&str> = h.terminals.iter().map(|t| t.address.as_str()).filter(|a| live(a)).collect();
            let agents = running.iter().filter(|a| agent(a)).count();
            json!({
                "id": h.id, "kind": h.kind, "name": h.name, "space": h.space.name, "folder": h.space.folder,
                "terminals": h.addresses(), "running": running.len(), "agents": agents,
                "closed_ms": h.closed_ms, "deadline_ms": h.deadline_ms,
            })
        })
        .collect();
    let agents: u64 = items.iter().filter_map(|i| i["agents"].as_u64()).sum();
    json!({ "count": items.len(), "agents": agents, "items": items })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Model, Tab};

    fn term(a: &str) -> HeldTerminal {
        HeldTerminal { address: a.into(), space_label: Some("s1".into()), tab_label: Some("t1".into()), program: Some("claude".into()) }
    }

    /// s1 with tabs t1 (two panes: a, b) and t2 (c); s2 with t3 (d).
    fn model() -> Model {
        let mut m = Model::default();
        m.add_space("s1", "one", "/src/one", Tab::new("t1", "", "pa", "a"));
        m.split("pa", crate::layout::Axis::Row, "pb", "b");
        m.add_tab_unselected("s1", Tab::new("t2", "", "pc", "c"));
        m.add_space("s2", "two", "/src/two", Tab::new("t3", "", "pd", "d"));
        m
    }

    #[test]
    fn the_hold_setting_defaults_and_clamps() {
        assert_eq!(hold_seconds(None), 600);
        assert_eq!(hold_seconds(Some(&json!("ten"))), 600, "not a number: the default");
        assert_eq!(hold_seconds(Some(&json!(0))), 0, "0: end at once, as before");
        assert_eq!(hold_seconds(Some(&json!(-5))), 0);
        assert_eq!(hold_seconds(Some(&json!(90))), 90);
        assert_eq!(hold_seconds(Some(&json!(1800))), 1800);
        assert_eq!(hold_seconds(Some(&json!(99999))), 1800, "past the top: clamped");
        assert_eq!(hold_seconds(Some(&json!(12.6))), 13);
    }

    #[test]
    fn only_a_persons_close_with_a_hold_is_held() {
        assert!(should_hold(true, 600, None, 1));
        assert!(!should_hold(false, 600, None, 1), "a script or agent: ends now");
        assert!(!should_hold(true, 0, None, 1), "hold_close_s 0: ends now");
        assert!(!should_hold(true, 600, Some("m5"), 1), "another machine's space: ends now");
        assert!(!should_hold(true, 600, None, 0), "nothing running: nothing to hold");
    }

    #[test]
    fn a_held_space_comes_back_with_its_tabs_panes_and_addresses() {
        let mut m = model();
        let before: Vec<String> = m.space("s1").unwrap().tabs.iter().flat_map(|t| crate::model::addresses(&t.root)).collect();
        let h = capture_space(&m, "s1", "space-1".into(), vec!["e".into()], 1_000, 600, term).unwrap();
        assert_eq!(h.deadline_ms, 601_000);
        assert_eq!(h.addresses(), ["a", "b", "c", "e"], "pane terminals, then the ones labeled for it with no pane");
        let removed = m.remove_space("s1");
        assert_eq!(removed, before);
        assert!(m.space("s1").is_none());
        restore(&mut m, &h).unwrap();
        let s = m.space("s1").unwrap();
        assert_eq!(m.spaces[0].id, "s1", "back in its place in the list");
        assert_eq!(m.active.as_deref(), Some("s1"));
        assert_eq!((s.name.as_str(), s.folder.as_str()), ("one", "/src/one"));
        let after: Vec<String> = s.tabs.iter().flat_map(|t| crate::model::addresses(&t.root)).collect();
        assert_eq!(after, before, "same terminal addresses in the same tree");
        assert_eq!(m.tab("t1").unwrap().root.panes().len(), 2, "the split comes back");
        assert!(restore(&mut m, &h).is_err(), "a second undo is refused");
    }

    #[test]
    fn a_held_tab_comes_back_to_its_space_or_makes_it_again() {
        let mut m = model();
        let h = capture_tab(&m, "t2", "tab-1".into(), vec![], 5, 600, term).unwrap();
        assert_eq!(h.kind, Kind::Tab);
        m.remove_tab("t2");
        restore(&mut m, &h).unwrap();
        assert_eq!(m.space("s1").unwrap().active.as_deref(), Some("t2"), "it is shown");
        assert_eq!(m.tab("t2").map(|t| crate::model::addresses(&t.root)), Some(vec!["c".to_owned()]));
        assert_eq!(m.space_of("t2").map(|s| s.id.as_str()), Some("s1"));
        // Its space is gone by undo time: it comes back as that space.
        m.remove_tab("t2");
        m.remove_space("s1");
        restore(&mut m, &h).unwrap();
        let s = m.space("s1").expect("the space is made again");
        assert_eq!(s.tabs.len(), 1);
        assert_eq!(s.active.as_deref(), Some("t2"));
    }

    #[test]
    fn ending_tabs_takes_a_space_whole_when_every_tab_of_it_is_named() {
        let m = model();
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(end_plan(&m, &ids(&["t2", "t1", "t3"])), (ids(&["s1", "s2"]), vec![]));
        assert_eq!(end_plan(&m, &ids(&["t3", "t2", "gone"])), (ids(&["s2"]), ids(&["t2"])));
        assert_eq!(end_plan(&m, &ids(&["gone"])), (vec![], vec![]));
        assert_eq!(ids_arg(&json!({ "ids": ["a", "b"] })), Some(ids(&["a", "b"])));
        assert_eq!(ids_arg(&json!({ "ids": ["a", 1] })), None, "one that isn't an id refuses the whole list");
        assert_eq!(ids_arg(&json!({ "ids": "a" })), None);
    }

    #[test]
    fn a_held_tab_comes_back_to_its_place() {
        let mut m = model();
        m.add_tab_unselected("s1", Tab::new("t4", "", "pe", "e"));
        m.select_tab("t4");
        let tabs = |m: &Model| m.space("s1").unwrap().tabs.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        let h = capture_tab(&m, "t1", "tab-1".into(), vec![], 5, 600, term).unwrap();
        m.remove_tab("t1");
        restore(&mut m, &h).unwrap();
        assert_eq!(tabs(&m), ["t1", "t2", "t4"], "not after the shown tab");
        // A hold saved before places were kept goes to the end; one past the end too.
        m.remove_tab("t1");
        let mut old = h.clone();
        old.tabs[0].index = None;
        restore(&mut m, &old).unwrap();
        assert_eq!(tabs(&m), ["t2", "t4", "t1"]);
    }

    #[test]
    fn a_held_space_reopens_after_its_held_tab_made_it_again() {
        // Close t2 (hold A), then s1 (hold B), then undo A first: A makes s1 again.
        let mut m = model();
        let a = capture_tab(&m, "t2", "tab-1".into(), vec![], 5, 600, term).unwrap();
        m.remove_tab("t2");
        let b = capture_space(&m, "s1", "space-1".into(), vec![], 6, 600, term).unwrap();
        m.remove_space("s1");
        restore(&mut m, &a).unwrap();
        assert_eq!(m.space("s1").map(|s| s.tabs.len()), Some(1));
        restore(&mut m, &b).expect("the rest of the space comes back");
        let s = m.space("s1").unwrap();
        assert_eq!(s.tabs.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t1", "t2"], "one space, its own tabs first");
        let addresses: Vec<String> = s.tabs.iter().flat_map(|t| crate::model::addresses(&t.root)).collect();
        assert_eq!(addresses, ["a", "b", "c"]);
        assert_eq!(m.spaces.iter().filter(|p| p.id == "s1").count(), 1, "not a second s1");
        assert_eq!((m.active.as_deref(), s.active.as_deref()), (Some("s1"), Some("t1")));
        // A tab of the hold open again: refused, saying what to do.
        let err = restore(&mut m, &b).unwrap_err();
        assert!(err.contains("close it, then reopen"), "{err}");
        let note = still_held(&b, 6 + 90_000);
        assert!(note.contains("2 terminals stay held and end in 9 min") && note.contains("space-1"), "{note}");
    }

    #[test]
    fn a_hold_ends_at_its_wall_clock_deadline_even_after_a_sleep() {
        let m = model();
        let a = capture_space(&m, "s1", "space-1".into(), vec![], 1_000, 600, term).unwrap();
        let b = capture_space(&m, "s2", "space-2".into(), vec![], 2_000, 600, term).unwrap();
        let (due, kept) = split_due(vec![a.clone(), b.clone()], 600_999);
        assert!(due.is_empty() && kept.len() == 2, "before the deadline nothing ends");
        let (due, kept) = split_due(vec![a.clone(), b.clone()], 601_000);
        assert_eq!((due, kept), (vec![a.clone()], vec![b.clone()]));
        // A machine that slept for hours: both end at the first check after waking.
        let (due, kept) = split_due(vec![a, b], 601_000 + 8 * 3_600_000);
        assert_eq!((due.len(), kept.len()), (2, 0));
    }

    #[test]
    fn the_list_survives_an_app_restart() {
        let dir = crate::test_tmp().join(format!("held-close-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("held.json");
        assert_eq!(load(&file), Store::default(), "no file: nothing held");
        let m = model();
        let h = capture_space(&m, "s1", "space-1".into(), vec![], 1_000, 600, term).unwrap();
        save(&file, &Store { held: vec![h.clone()] });
        let back = load(&file);
        assert_eq!(back.held, vec![h.clone()], "a restarted app lists the same hold");
        // After the restart: still within the hold, it stays; past it, it ends.
        assert_eq!(split_due(back.held.clone(), 300_000).1, vec![h.clone()]);
        assert_eq!(split_due(back.held, 700_000).0, vec![h]);
        std::fs::write(&file, "not json").unwrap();
        assert_eq!(load(&file), Store::default(), "an unreadable file holds nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_apps_own_dialog_marks_a_confirmed_close_as_the_persons() {
        asked("s9", 1_000);
        assert!(take_asked("s9", 2_000));
        assert!(!take_asked("s9", 2_000), "used up");
        asked("s9", 1_000);
        assert!(!take_asked("s9", 1_000 + ASKED_MS), "too old");
        assert!(!take_asked("never-asked", 1_000), "a pre-confirmed close (a mod, a script) is not held");
    }

    #[test]
    fn the_summary_counts_running_terminals_and_agents() {
        let m = model();
        let old = capture_space(&m, "s2", "space-1".into(), vec![], 1_000, 600, term).unwrap();
        let new = capture_space(&m, "s1", "space-2".into(), vec![], 2_000, 600, term).unwrap();
        let store = Store { held: vec![old, new] };
        assert_eq!(store.newest().map(|h| h.id.as_str()), Some("space-2"));
        let v = summary(&store, |a| a != "b", |a| a == "a");
        assert_eq!(v["count"], 2);
        assert_eq!(v["agents"], 1);
        assert_eq!(v["items"][0]["id"], "space-2", "newest first");
        assert_eq!(v["items"][0]["running"], 2);
        assert_eq!(v["items"][0]["terminals"], json!(["a", "b", "c"]));
    }

    #[test]
    fn hold_ids_are_unique() {
        let m = model();
        let h = capture_space(&m, "s1", new_id(Kind::Space, 7, &[]), vec![], 7, 600, term).unwrap();
        assert_eq!(h.id, "space-7");
        assert_eq!(new_id(Kind::Space, 7, &[h]), "space-7-2");
    }
}
