//! FORK(astrolabe-tabs): the astrolabe layout's tab row (`defaults/mods/astrolabe-tabs`, Linear
//! CAM-2381): tabs show the group's agent squares and its name, the right end holds the pane
//! toggles that exist, then the cost chip (CAM-2386), Home stands first as a tab of its own,
//! a ✕ on each tab, and nothing else (no +, status dot, spinner or panel buttons; CAM-2613).

use super::fork_needs_you::{astrolabe_layout, draw_with};
use super::*;

/// The fixture on the astrolabe layout, as a macOS window (`platform`), wide enough for labels,
/// with tab1 blocked and holding a second agent (claude) and whatever `extra` panes.
fn tab_row(cx: &mut TestAppContext, platform: &str, extra: Value, change: impl FnOnce(&mut BTreeMap<String, Value>)) -> String {
    tab_row_with(cx, platform, extra, "", change)
}

/// The same, with `setup` run after the row's init (shared state, say).
fn tab_row_with(cx: &mut TestAppContext, platform: &str, extra: Value, setup: &str, change: impl FnOnce(&mut BTreeMap<String, Value>)) -> String {
    cx.update(herdr_shell::init);
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-tabs", json!({}), 268, &format!("this.rowWidth = 1400; {setup}"), |values| {
        astrolabe_layout(values);
        values.get_mut("window").unwrap()["platform"] = json!(platform);
        values.get_mut("spaces").unwrap()[0]["tabs"][0]["status"] = json!("blocked");
        let panes = values.get_mut("panes").unwrap().as_array_mut().unwrap();
        let claude = json!({"key":"claude", "name":"Claude Code", "icon":null, "tint":true, "tile":null, "color":null, "shell":false, "agent":true});
        panes.push(json!({"pane":"p3","terminal":"t3","tab":"tab1","title":"Review","cwd":"/fixture/project","branch":"main","status":"blocked","app":"claude","program":claude,"focused":false,"zoomed":false}));
        panes.extend(extra.as_array().unwrap().iter().cloned());
        change(values);
    });
    tree
}

/// The lines of the subtree that opens with element id `id`, up to the next sibling at its depth.
fn subtree<'a>(tree: &'a str, id: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = tree.lines().collect();
    let at = lines.iter().position(|l| l.contains(&format!("\"{id}\""))).unwrap_or_else(|| panic!("no element {id}: {tree}"));
    let indent = |l: &str| l.len() - l.trim_start().len();
    let depth = indent(lines[at]);
    let mut out = vec![lines[at]];
    out.extend(lines[at + 1..].iter().take_while(|l| indent(l) > depth));
    out
}

#[gpui::test]
fn astrolabe_tabs_show_agent_squares_and_the_name_and_nothing_else(cx: &mut TestAppContext) {
    let tree = tab_row(cx, "macos", json!([]), |_| {});
    let tab = subtree(&tree, "tab-tab1").join("\n");
    for want in ["tab-sq-tab1-0", "tab-sq-tab1-1", "\"Build\"", "tab-close-tab1", "Close Build"] {
        assert!(tab.contains(want), "missing {want}: {tab}");
    }
    assert!(!tab.contains("tab-sq-tab1-2"), "one square per agent pane: {tab}");
    // tab1 holds a blocked agent and still has no dot (CAM-2613). No program icon, spinner or
    // unzoom mark on the tab; no + after the tabs.
    assert!(!tab.contains("tab-blocked-"), "a blocked tab has no dot: {tab}");
    for gone in ["spinner.svg", "unzoom.svg", "close.svg"] {
        assert!(!tab.contains(gone), "{gone} is on the tab: {tab}");
    }
    // Every tab fits, so there is no all-tabs button.
    for gone in ["tab-new", "New tab", "plus.svg", "panel-files", "panel-changes", "panel-needs-you", "all-tabs"] {
        assert!(!tree.contains(gone), "{gone} is on the row: {tree}");
    }
}

#[gpui::test]
fn astrolabe_tabs_call_a_tab_with_only_a_mod_pane_after_the_pane(cx: &mut TestAppContext) {
    let only_queue = |named: bool| move |values: &mut BTreeMap<String, Value>| {
        let tab = &mut values.get_mut("spaces").unwrap()[0]["tabs"][0];
        tab["named"] = json!(named);
        tab["name"] = json!(if named { "Mine" } else { "1" });
        values.insert("panes".into(), json!([{"pane":"p1","terminal":null,"mod":"astrolabe-queue","tab":"tab1","title":"Work queue","name":null,"cwd":null,"branch":null,"status":null,"app":null,"focused":true,"zoomed":false}]));
    };
    let tab = subtree(&tab_row(cx, "macos", json!([]), only_queue(false)), "tab-tab1").join("\n");
    assert!(tab.contains("\"Work queue\"") && tab.contains("Close Work queue") && !tab.contains("Terminal"), "{tab}");
    let tab = subtree(&tab_row(cx, "macos", json!([]), only_queue(true)), "tab-tab1").join("\n");
    assert!(tab.contains("\"Mine\"") && !tab.contains("Work queue"), "a name the person gave stays: {tab}");
}

#[gpui::test]
fn astrolabe_tabs_show_the_built_toggles_and_light_the_open_ones_with_a_fill(cx: &mut TestAppContext) {
    let files = json!([{"pane":"p4","terminal":null,"mod":"files","tab":"tab1","title":"files","cwd":null,"branch":null,"status":null,"app":null,"program":{"key":"program","name":"files","icon":null,"tint":false,"tile":null,"color":null,"shell":false,"agent":false},"focused":false,"zoomed":false}]);
    let tree = tab_row(cx, "macos", files, |_| {});
    for want in ["toggle-web", "toggle-doc", "toggle-diff", "toggle-files", "toggle-queue"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    // Hidden, not dead: unbuilt panes have no toggle, and there is no Music toggle.
    for gone in ["toggle-factory", "toggle-music", "Music"] {
        assert!(!tree.contains(gone), "{gone}: {tree}");
    }
    let selected = crate::settings::theme().get("selected").cloned().expect("the theme names a selected color");
    let lit = subtree(&tree, "toggle-files");
    let unlit = subtree(&tree, "toggle-diff");
    let fill = |chip: &[&str]| chip.iter().any(|l| l.contains(".bg[") && l.to_lowercase().contains(&selected.to_lowercase()));
    assert!(fill(&lit), "a lit toggle is filled with the selected color ({selected}): {lit:#?}");
    assert!(!fill(&unlit), "an unlit toggle has no fill: {unlit:#?}");
    for chip in [&lit, &unlit] {
        assert!(!chip.iter().any(|l| l.contains("border")), "never an underline or border: {chip:#?}");
    }
}

/// A toggle whose pane is the tab's only pane can't close it (that would close the tab): it stays
/// lit but dimmed, and says so.
#[gpui::test]
fn astrolabe_tabs_show_a_lone_panes_toggle_as_not_closable(cx: &mut TestAppContext) {
    let tree = tab_row(cx, "macos", json!([]), |values| {
        let panes = values.get_mut("panes").unwrap().as_array_mut().unwrap();
        panes.retain(|p| p["tab"] != "tab1");
        panes.push(json!({"pane":"p4","terminal":null,"mod":"files","tab":"tab1","title":"files","cwd":null,"branch":null,"status":null,"app":null,"program":{"key":"program","name":"files","icon":null,"tint":false,"tile":null,"color":null,"shell":false,"agent":false},"focused":true,"zoomed":false}));
    });
    let lone = subtree(&tree, "toggle-files").join("\n");
    assert!(lone.contains("the last pane in this tab"), "says why it won't close: {lone}");
    assert!(lone.contains(".opacity[Number(0.55)]"), "drawn dimmed: {lone}");
    let diff = subtree(&tree, "toggle-diff").join("\n");
    assert!(!diff.contains("opacity") && !diff.contains("last pane"), "an unlit toggle still opens: {diff}");
}

#[gpui::test]
fn astrolabe_tabs_hide_web_where_there_is_no_browser_and_every_toggle_with_no_tab(cx: &mut TestAppContext) {
    let linux = tab_row(cx, "linux", json!([]), |_| {});
    assert!(linux.contains("toggle-files") && !linux.contains("toggle-web"), "{linux}");
    let empty = tab_row(cx, "macos", json!([]), |values| {
        values.get_mut("spaces").unwrap()[0]["tabs"] = json!([]);
    });
    assert!(!empty.contains("toggle-"), "no shown tab, no toggles: {empty}");
}

/// FORK(astrolabe-cost): the cost chip is always on the row (CAM-2386). With no harness reporting
/// pace or spend it reads as dashes, never a zero, and its pace bar is empty.
#[gpui::test]
fn astrolabe_tabs_show_the_cost_chip_with_dashes_when_nothing_reports(cx: &mut TestAppContext) {
    let tree = tab_row(cx, "macos", json!([]), |_| {});
    let chip = subtree(&tree, "cost-chip").join("\n");
    assert!(chip.contains("\"– · –\""), "dashes for what nobody reports: {chip}");
    for gone in ["0%", "$0"] {
        assert!(!chip.contains(gone), "{gone} is a claim nobody made: {chip}");
    }
    assert_eq!(subtree(&tree, "cost-pace").len(), 1, "an empty pace bar: {chip}");
}

/// Unix seconds an hour from now: a rate-limit window that has not reset.
fn in_an_hour() -> String {
    (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 3600).to_string()
}

/// The chip reads the fullest rate-limit window a status line reports and today's spend from the
/// ledger the background copy keeps; past 80% its bar takes the blocked color. It only warns.
#[gpui::test]
fn astrolabe_tabs_cost_chip_shows_pace_and_spend_today(cx: &mut TestAppContext) {
    let ledger = r#"const _d = new Date(); const _day = `${_d.getFullYear()}-${String(_d.getMonth() + 1).padStart(2, "0")}-${String(_d.getDate()).padStart(2, "0")}`; setShared("astrolabe.cost.ledger", {v:1, day:_day, closed:0, yesterday:null, seen:{t1:{base:0, last:12.4}}});"#;
    let pace = |pct: &'static str| {
        let reset = in_an_hour();
        move |values: &mut BTreeMap<String, Value>| values.get_mut("terminals").unwrap()[0]["labels"] = json!({"limit_pct": pct, "limit_reset": reset})
    };
    let blocked = crate::settings::theme().get("blocked").cloned().expect("the theme names a blocked color").to_lowercase();
    let tree = tab_row_with(cx, "macos", json!([]), ledger, pace("72"));
    let chip = subtree(&tree, "cost-chip").join("\n");
    assert!(chip.contains("\"72% · $12\""), "{chip}");
    assert!(!subtree(&tree, "cost-pace").join("\n").to_lowercase().contains(&blocked), "under 80% the bar is not a warning: {chip}");
    let tree = tab_row_with(cx, "macos", json!([]), ledger, pace("85"));
    let bar = subtree(&tree, "cost-pace").join("\n").to_lowercase();
    assert!(bar.contains(&blocked), "past 80% the bar warns ({blocked}): {bar}");
}

/// No tab carries a status mark (CAM-2613): a background tab holding a blocked agent looks like any
/// other, as the design draws the row. The sidebar and the pane headers say who needs you.
#[gpui::test]
fn astrolabe_tabs_draw_no_blocked_dot(cx: &mut TestAppContext) {
    let tree = tab_row(cx, "macos", json!([]), |values| {
        values.get_mut("spaces").unwrap()[0]["tabs"] = json!([
            {"id":"tab1","index":1,"name":"Build","active":true,"status":"working","panes":1,"zoomed":false,"settled":false,"settled_at":null,"changed_at":null,"working_since":null},
            {"id":"tabB","index":2,"name":"Waiting","active":false,"status":"blocked","panes":1,"zoomed":false,"settled":false,"settled_at":null,"changed_at":null,"working_since":null},
            {"id":"tabD","index":3,"name":"Finished","active":false,"status":"done","panes":1,"zoomed":false,"settled":false,"settled_at":null,"changed_at":null,"working_since":null}
        ]);
        let panes = values.get_mut("panes").unwrap().as_array_mut().unwrap();
        for p in panes.iter_mut().filter(|p| p["pane"] == "p3") {
            p["tab"] = json!("tabB");
        }
    });
    // `subtree` panics on a missing id, so these can't pass on a tab that isn't drawn.
    for tab in ["tab-tab1", "tab-tabB", "tab-tabD"] {
        let tab = subtree(&tree, tab).join("\n");
        assert!(!tab.contains("tab-blocked-"), "a tab has a blocked dot: {tab}");
        // CAM-2591: no 6 px dot under any other id either (a done dot would be one).
        assert!(!tab.contains(".size[Number(6.0)]"), "a tab has a dot: {tab}");
    }
}

/// Home stands first in the row with its name and a ✕. In front, it is the one filled tab: the tab it
/// covers draws unselected.
#[gpui::test]
fn astrolabe_tabs_put_home_first_and_fill_it_when_it_is_in_front(cx: &mut TestAppContext) {
    let at = |tree: &str, id: &str| tree.find(&format!("\"{id}\"")).unwrap_or_else(|| panic!("no {id}: {tree}"));
    let filled = |tree: &str, id: &str| subtree(tree, id).iter().take(12).any(|l| l.contains(".font_medium"));
    let behind = tab_row(cx, "macos", json!([]), |_| {});
    assert!(at(&behind, "screen-home") < at(&behind, "tab-tab1"), "{behind}");
    let home = subtree(&behind, "screen-home").join("\n");
    for want in ["house.svg", "\"Home\"", "Close Home"] {
        assert!(home.contains(want), "missing {want}: {home}");
    }
    assert_eq!((filled(&behind, "screen-home"), filled(&behind, "tab-tab1")), (false, true), "{behind}");
    let front = tab_row(cx, "macos", json!([]), |values| {
        let mut tree: crate::layout::Node = serde_json::from_value(values["layout"].clone()).unwrap();
        assert!(tree.select("work-main", "first-open"));
        values.insert("layout".into(), serde_json::to_value(&tree).unwrap());
    });
    assert_eq!((filled(&front, "screen-home"), filled(&front, "tab-tab1")), (true, false), "{front}");
}
