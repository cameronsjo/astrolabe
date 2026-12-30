//! FORK(astrolabe-asks): the Asks panel and the sidebar's Asks row
//! (`defaults/mods/astrolabe-asks`, Linear CAM-2359), drawn by the shipped mod in
//! the real runtime. rows.js's rules are pinned in scripts/fork/astrolabe-asks.test.ts;
//! these check that the native runtime draws them.

use super::fork_needs_you::{astrolabe_layout, draw_with};
use super::*;

// forgectl's own rows, as the background copy publishes them; the panel derives its rows.
const ROWS: &str = "setShared('astrolabe.asks', { at: 1, failure: null, \
    sources: { desk: 'error', asks: 'ok', sweep: 'ok', sweepGeneratedAt: '' }, raw: [\
    { key: '00000000000000d4', kind: 'pr', tag: 'o/r#212', n: 212, worker: 'auth-fix', text: 'clean', at: new Date(Date.now() - 600000).toISOString() },\
    { key: '00000000000003f1', kind: 'desk', tag: '17-rotate-token.sh', worker: 'docs-pass', text: 'Rotate', at: new Date(Date.now() - 600000).toISOString() }] }); \
    setShared('astrolabe.state', { pendingCount: 0, unreadable: false, needsYou: [], forms: [] });";

// The relay's file read, with nothing waiting (CAM-2541): only then may Asks say all clear.
const NO_RELAY: &str = "setShared('astrolabe.state', { pendingCount: 0, unreadable: false, needsYou: [], forms: [] });";

/// The panel: the count in words, one list with no tabs, a row per ask with Open where
/// there is somewhere to go, and one quiet line per source that could not be read.
#[gpui::test]
fn the_tray_lists_the_asks_with_the_first_one_open(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let (tree, effects, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, ROWS, astrolabe_layout);
    for want in ["tray-needs", "tray-parked", "#212 review is clean", "o/r · from auth-fix", "Review diff", "rotate-token.sh", "Scripts are not listed: the desk could not be read."] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(!tree.contains("Approval 2") && !tree.contains("Hands 1") && !tree.contains("asks-later"), "nothing folded: {tree}");
    // One row is open, with its verb; each of the others opens to its own (CAM-2797): a staged script opens to Read and run.
    assert_eq!(tree.matches("asks-open-").count(), 1, "{tree}");
    let desk = format!("{ROWS} this.tray.open = '00000000000003f1';");
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &desk, astrolabe_layout);
    assert!(tree.contains("asks-open-00000000000003f1") && tree.contains("Read and run") && !tree.contains("Review diff"), "{tree}");
    // None, once the person closed it.
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &format!("{ROWS} this.tray.open = null;"), astrolabe_layout);
    assert!(!tree.contains("asks-open-"), "{tree}");
    assert!(!tree.contains("Nothing is waiting on you."), "{tree}");
    assert!(!effects.iter().any(|(name, _)| name == "exec"), "the panel only draws: {effects:?}");
}

/// Nothing waiting after a full read: the nothing-waiting line, and no Factory note.
#[gpui::test]
fn the_panel_shows_all_clear_with_nothing_waiting(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let empty = format!("setShared('astrolabe.asks', {{ at: 1, failure: null, sources: {{ desk: 'ok', asks: 'ok', sweep: 'ok', sweepGeneratedAt: '' }}, raw: [] }}); {NO_RELAY}");
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &empty, astrolabe_layout);
    for want in ["Needs you", "Nothing is waiting on you."] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(!tree.contains("Factory orders"), "{tree}");
    // forgectl not answering is not all clear.
    let failed = "setShared('astrolabe.asks', { at: 1, failure: 'forgectl is not installed or did not answer', sources: null, raw: [] });";
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, failed, astrolabe_layout);
    assert!(!tree.contains("Nothing is waiting on you.") && tree.contains("The asks could not be read.") && tree.contains("forgectl could not be read"), "{tree}");
}

/// What can wait is one line under the rest, not in the count; with nothing else waiting the panel
/// shows that line, not the mascot.
#[gpui::test]
fn what_can_wait_folds_into_one_line(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let setup = format!(
        "setShared('astrolabe.asks', {{ at: 1, failure: null, sources: {{ desk: 'ok', asks: 'ok', sweep: 'ok', sweepGeneratedAt: '' }}, raw: [\
        {{ key: '00000000000000c1', kind: 'ask', tag: 'ask-000000c1', text: 'Pick a color', bucket: 'optional', at: new Date(Date.now() - 600000).toISOString() }},\
        {{ key: '00000000000000c2', kind: 'desk', tag: '18-old.sh', text: 'Old', at: new Date(Date.now() - 23 * 86400000).toISOString() }}] }}); {NO_RELAY}"
    );
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &setup, astrolabe_layout);
    for want in ["asks-later", "1 optional, 1 over 2 weeks old", "Show"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(!tree.contains("Pick a color") && !tree.contains("old.sh"), "folded: {tree}");
    let (row, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 268, &setup, astrolabe_layout);
    assert!(row.contains("· all clear"), "folded rows count nowhere: {row}");
    let shown = format!("{setup} this.later = true;");
    for props in [json!({ "overlay": "o1" }), json!({ "part": "home" })] {
        let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", props, 268, &shown, astrolabe_layout);
        for want in ["Pick a color", "old.sh", "23d", "Hide"] {
            assert!(tree.contains(want), "missing {want}: {tree}");
        }
    }
}

/// After an absence the tray lists what changed meanwhile, under what waits.
#[gpui::test]
fn the_panel_shows_since_you_left_after_an_absence(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let recap = format!(
        "{ROWS} {{ const b = Date.now(); setShared('astrolabe.recap', {{ leftAt: b - 2820000, backAt: b, spend: null, lines: [{{ address: 't1', pane: 'p1', name: 'auth-fix', status: 'blocked', text: 'Asked for you.', wait: 'Waiting 31 min.', go: 'Review' }}] }}); }}"
    );
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &recap, astrolabe_layout);
    for want in ["While you were away · 47m", "Clear", "auth-fix", "asked for you"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(tree.find("#212 review is clean") < tree.find("While you were away"), "{tree}");
}

// The astrolabe layout with Home in front of the terminal.
fn home_layout(values: &mut BTreeMap<String, Value>) {
    fn front(node: &mut Value) {
        if node["id"] == "work-main" {
            node["active"] = json!("first-open");
        }
        node["children"].as_array_mut().into_iter().flatten().for_each(front);
    }
    astrolabe_layout(values);
    front(values.get_mut("layout").unwrap());
}

// The astrolabe layout in the look's own colors.
fn astrolabe_look(values: &mut BTreeMap<String, Value>) {
    astrolabe_layout(values);
    let theme: Value = serde_json::from_str(include_str!("../../../defaults/themes/astrolabe-dark.json")).unwrap();
    for (name, color) in theme["colors"].as_object().unwrap() {
        values.get_mut("theme").unwrap()[name] = color.clone();
    }
}

/// FORK(astrolabe-home): Home says how many things are stopped on you, lists them, what can wait and
/// what is parked (folded), then the projects; the same under any theme. Drawing it runs nothing.
#[gpui::test]
fn home_lists_what_needs_you_then_what_can_wait_then_parked(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let themes = [astrolabe_look as fn(&mut BTreeMap<String, Value>), astrolabe_layout];
    let setup = format!("{ROWS} {RELAY} setShared('astrolabe.projects', {{ projects: [{{ position: 1, name: 'app', folder: '~/app', shownFolder: '~/app', machine: null, openable: true, exists: true }}] }}); \
        setShared('parked-end.ended', [{{ session: 's-1', name: 'theme tokens', cwd: '/x/astrolabe', program: {{ name: 'Claude Code' }}, argv: [], terminal: 't60', pid: 1, at: Date.now() - 7200000 }}]);");
    for (theme, heading) in themes.into_iter().zip(["Three need you", "3 need you"]) {
        let (tree, effects, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "home" }), 268, &setup, theme);
        let order = [heading, "asks-apr-apr_1", "asks-form-frm_1", "\"Can wait\"", "#212 review is clean", "home-parked", "home-card-1"].map(|want| tree.find(want).unwrap_or_else(|| panic!("missing {want}: {tree}")));
        assert!(order.is_sorted(), "{order:?}: {tree}");
        for gone in ["asks-close", "tray-needs", "theme tokens"] {
            assert!(!tree.contains(gone), "no popup's parts, and Parked is folded: {gone}: {tree}");
        }
        assert!(effects.is_empty(), "Home only draws: {effects:?}");
    }
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "home" }), 268, &format!("{setup} setShared('astrolabe.asks.parked', 5);"), astrolabe_look);
    assert!(tree.contains("theme tokens"), "the Parked command shows the list: {tree}");
    // Only a full read says that nothing needs you.
    let empty = format!("setShared('astrolabe.asks', {{ at: 1, failure: null, sources: {{ desk: 'ok', asks: 'ok', sweep: 'ok', sweepGeneratedAt: '' }}, raw: [] }}); {NO_RELAY}");
    for (setup, heading) in [(empty.clone(), "Nothing needs you"), (empty.replace("desk: 'ok'", "desk: 'error'"), "Not everything could be read"), (empty.replace(NO_RELAY, ""), "Checking what needs you")] {
        for theme in themes {
            let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "home" }), 268, &setup, theme);
            assert!(tree.contains(heading), "missing {heading}: {tree}");
            assert_eq!(tree.contains("Nothing needs you"), heading == "Nothing needs you", "{tree}");
        }
    }
}

/// FORK(web-links): Home has the address and search field over what needs you, only where the app
/// has a browser pane (macOS). Drawing it opens nothing.
#[gpui::test]
fn home_has_the_address_field_on_a_mac(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    fn on_a_mac(values: &mut BTreeMap<String, Value>) {
        values.get_mut("window").unwrap()["platform"] = json!("macos");
    }
    let themes: [(fn(&mut BTreeMap<String, Value>), fn(&mut BTreeMap<String, Value>)); 2] = [
        (astrolabe_look, |v| { astrolabe_look(v); on_a_mac(v) }),
        (astrolabe_layout, |v| { astrolabe_layout(v); on_a_mac(v) }),
    ];
    for (linux, mac) in themes {
        let (tree, effects, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "home" }), 268, &format!("{ROWS} {RELAY}"), mac);
        let order = ["home-needs", "home-web", "asks-apr-apr_1"].map(|want| tree.find(want).unwrap_or_else(|| panic!("missing {want}: {tree}")));
        assert!(order.is_sorted(), "{order:?}: {tree}");
        assert!(effects.is_empty(), "{effects:?}");
        let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "home" }), 268, &format!("{ROWS} {RELAY}"), linux);
        assert!(!tree.contains("home-web"), "{tree}");
    }
}

/// The sidebar row: the count, the changes while away, all clear, and the rail's count.
#[gpui::test]
fn the_row_counts_the_asks(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let (row, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 268, ROWS, astrolabe_layout);
    // A ready PR and a staged script stop nothing: named in words, with no count.
    // The desk could not be read, so the row also says the list is partial.
    assert!(row.contains("asks-row") && row.contains("\"Needs you\"") && !row.contains("asks-count"), "{row}");
    assert!(row.contains("· 2 can wait, partly read"), "{row}");
    let empty = format!("setShared('astrolabe.asks', {{ at: 1, raw: [], sources: {{ desk: 'ok', asks: 'ok', sweep: 'ok', sweepGeneratedAt: '' }}, failure: null }}); {NO_RELAY}");
    let (row, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 268, &empty, astrolabe_layout);
    assert!(row.contains("· all clear"), "{row}");
    // Before the relay's file is first read: reading, never all clear.
    let unread = "setShared('astrolabe.asks', { at: 1, raw: [], sources: { desk: 'ok', asks: 'ok', sweep: 'ok', sweepGeneratedAt: '' }, failure: null });";
    let (row, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 268, unread, astrolabe_layout);
    assert!(row.contains("· reading…") && !row.contains("all clear"), "{row}");
    // forgectl not answering is not all clear.
    let failed = format!("setShared('astrolabe.asks', {{ at: 1, raw: [], sources: null, failure: 'x' }}); {NO_RELAY}");
    let (row, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 268, &failed, astrolabe_layout);
    assert!(row.contains("· could not read") && !row.contains("all clear"), "{row}");
    let away = format!("{ROWS} {{ const b = Date.now(); setShared('astrolabe.recap', {{ leftAt: b - 2820000, backAt: b, lines: [{{ address: 't1' }}, {{ address: 't2' }}, {{ address: 't3' }}] }}); }}");
    let (row, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 268, &away, astrolabe_layout);
    assert!(row.contains("· 2 can wait, 3 changes while away"), "the uncounted rows stay named: {row}");
    // A full read with only uncounted rows: named, no count, and never all clear. The rail says the same.
    let full = ROWS.replace("desk: 'error'", "desk: 'ok'");
    let (row, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 268, &full, astrolabe_layout);
    assert!(row.contains("\"· 2 can wait\"") && !row.contains("all clear") && !row.contains("asks-count"), "{row}");
    let (rail, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 44, &full, astrolabe_layout);
    assert!(rail.contains("asks-rail") && rail.contains("2 can wait") && !rail.contains("all clear"), "{rail}");
    let (rail, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 44, ROWS, astrolabe_layout);
    assert!(rail.contains("asks-rail") && !rail.contains("asks-row"), "{rail}");
}

/// On a theme with the look's colors the row has one number: filled only while something is stopped,
/// else how many rows can wait, and never "Nothing needs you" on part of a read.
#[gpui::test]
fn the_look_gives_the_row_one_number(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let mut row = |setup: &str| draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 268, setup, astrolabe_look).0;
    let full = ROWS.replace("desk: 'error'", "desk: 'ok'");
    let away = format!("{full} {{ const b = Date.now(); setShared('astrolabe.recap', {{ leftAt: b - 2820000, backAt: b, lines: [{{ address: 't1' }}, {{ address: 't2' }}] }}); }}");
    let tree = row(&away);
    assert!(tree.contains("\"2 can wait\"") && !tree.contains("asks-count") && !tree.contains("star.svg"), "{tree}");
    let tree = row(ROWS);
    assert!(tree.contains("\"2 can wait, partly read\""), "{tree}");
    let empty = format!("setShared('astrolabe.asks', {{ at: 1, raw: [], sources: {{ desk: 'ok', asks: 'ok', sweep: 'ok', sweepGeneratedAt: '' }}, failure: null }}); {NO_RELAY}");
    let tree = row(&empty);
    assert!(tree.contains("\"Nothing needs you\""), "{tree}");
    let unread = empty.replace(NO_RELAY, "");
    let tree = row(&unread);
    assert!(tree.contains("\"reading…\"") && !tree.contains("Nothing needs you"), "{tree}");
    let stopped = empty.replace("pendingCount: 0, unreadable: false", "pendingCount: 1, unreadable: true");
    let tree = row(&stopped);
    assert!(tree.contains("asks-count") && tree.contains("star.svg") && !tree.contains("can wait") && tree.contains("relay state unreadable"), "{tree}");
}

// `forgectl desk asks ID --json` for the open question's fixtures: one that takes every answer, and
// one already answered. None for anything else.
pub(super) fn desk_ask(args: Option<Value>) -> Option<Value> {
    let args = args?;
    let args = args.as_array()?;
    if args.first() != Some(&json!("desk")) || args.get(1) != Some(&json!("asks")) || args.get(3) != Some(&json!("--json")) {
        return None;
    }
    let id = args.get(2)?.as_str()?;
    let state = if id == "ask-000000a2" { "answered" } else { "open" };
    let ask = json!({
        "id": id, "at": "2026-12-06T10:00:00Z", "title": "Name the release", "bucket": "soon", "from": "relay-fix",
        "steps": "1. Open the settings\n2. Pick a name", "links": [{ "label": "Settings", "url": "https://example.com/keys" }],
        "allow": ["done", "reply", "link", "snooze"],
    });
    Some(json!({ "code": 0, "stdout": json!({ "ask": ask, "state": state }).to_string(), "stderr": "" }))
}

const QUESTION: &str = "setShared('astrolabe.asks', { at: 1, failure: null, count: 1, \
    sources: { desk: 'ok', asks: 'ok', sweep: 'ok', sweepGeneratedAt: '' }, raw: [\
    { key: '00000000000000e1', kind: 'ask', tag: 'ask-000000a1', text: 'Name the release', bucket: 'soon', at: new Date(Date.now() - 600000).toISOString() }] }); \
    setShared('astrolabe.state', { pendingCount: 0, unreadable: false, needsYou: [], forms: [] });";

/// FORK(ask-answer): a desk question is a row; opened, it draws the asker's steps and links,
/// a box with Send, Done and Snooze a week, and answers nothing by itself. In the tray it is a row whose
/// body is all that.
#[gpui::test]
fn a_question_opens_in_its_row_with_a_box_and_its_answers(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let (tree, effects, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "home" }), 268, QUESTION, home_layout);
    assert!(tree.contains("Name the release") && tree.contains("when you have 10 minutes"), "{tree}");
    assert!(!tree.contains("ask-answer") && effects.is_empty(), "closed until the click: {tree} {effects:?}");
    let open = format!("{QUESTION} this.tray.open = '00000000000000e1'; this.ask({{ key: '00000000000000e1', open: {{ kind: 'ask', id: 'ask-000000a1' }} }}, cx);");
    for props in [json!({ "overlay": "o1" }), json!({ "part": "home" })] {
        let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", props, 268, &open, home_layout);
        for want in ["from relay-fix", "ask-steps", "Settings · example.com", "ask-answer", "ask-send", "Send", "ask-done", "Done", "Snooze a week"] {
            assert!(tree.contains(want), "missing {want}: {tree}");
        }
        assert!(!tree.contains("too old"), "{tree}");
    }
    // Answered meanwhile: it says so and offers nothing to send.
    let gone = format!("{QUESTION} this.tray.open = '00000000000000e1'; this.ask({{ key: '00000000000000e1', open: {{ kind: 'ask', id: 'ask-000000a2' }} }}, cx);");
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &gone, home_layout);
    assert!(tree.contains("It is answered now") && !tree.contains("ask-send"), "{tree}");
}

// `forgectl desk status NAME --json --script` for the script detail's fixtures: one whose hash
// matches, one changed after it was staged, one read by a forgectl with no --script (0.72.0's own
// refusal, then its answer without the flag), and one that is gone. None for anything else.
pub(super) fn desk_status(args: Option<Value>) -> Option<Value> {
    let args = args?;
    let args = args.as_array()?;
    if args.first() != Some(&json!("desk")) || args.get(1) != Some(&json!("status")) {
        return None;
    }
    let name = args.get(2)?.as_str()?.to_owned();
    let sha = "a".repeat(64);
    if name == "19-old.sh" {
        if args.contains(&json!("--script")) {
            return Some(json!({ "code": 2, "stdout": "", "stderr": "{\"error\":\"unknown flag: --script\",\"code\":\"usage_error\",\"path\":\"\"}" }));
        }
        let detail = json!({ "item": { "name": name, "state": "waiting", "sha256": sha, "what": "Rotate", "why": "The token expires today" } });
        return Some(json!({ "code": 0, "stdout": detail.to_string(), "stderr": "" }));
    }
    if name == "20-gone.sh" {
        return Some(json!({ "code": 1, "stdout": "", "stderr": "{\"error\":\"desk status: no item named 20-gone.sh; forgectl desk status lists every item\"}" }));
    }
    let (hash_matches, script_sha) = match name.as_str() {
        "17-rotate-token.sh" => (true, sha.clone()),
        "18-prune.sh" => (false, "b".repeat(64)),
        _ => return None,
    };
    let detail = json!({
        "item": { "name": name, "state": "waiting", "sha256": sha, "what": "Rotate", "why": "The token expires today" },
        "staged": { "folder": "/Users/c/src/relay", "terminal": "t9", "pane": "p9" },
        "hash_matches": hash_matches, "script_sha256": script_sha, "script_utf8": true, "script_hidden_runes": 0,
        "script": "#!/bin/sh\nset -e\nrotate-token\n", "output": null,
    });
    Some(json!({ "code": 0, "stdout": detail.to_string(), "stderr": "" }))
}

/// The script detail: the list beside the script, the note, the numbered lines, the full
/// hash, what finishing means, Open the desk, Skip, and no Run.
#[gpui::test]
fn the_script_detail_shows_the_script_and_its_hash_with_no_run(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let props = json!({ "overlay": "o2", "part": "script", "name": "17-rotate-token.sh" });
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", props, 268, ROWS, astrolabe_layout);
    let hash = format!("sha256 {}", "a".repeat(64));
    for want in ["Scripts · 1", "rotate-token.sh", "from docs-pass", "The token expires today", "set -e", "rotate-token", "Hash matches the one recorded when it was queued", hash.as_str(), "runs in your home folder", "script-skip", "To finish: read it, then run it in the desk, or skip it.", "script-desk", "Open the desk"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(!tree.contains("\"Run\""), "no Run control: {tree}");
}

/// A forgectl too old to send the script: the item is still drawn, with what to do instead.
#[gpui::test]
fn an_older_forgectl_still_draws_the_script_detail(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let props = json!({ "overlay": "o2", "part": "script", "name": "19-old.sh" });
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", props, 268, ROWS, astrolabe_layout);
    for want in ["old.sh", "The token expires today", "Your forgectl is too old to show the script here", "script-desk", "Open the desk", "script-skip"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(!tree.contains("script-lines") && !tree.contains("The hash could not be checked"), "{tree}");
}

/// A read that fails says what happened and what to press, never a bare exit code.
#[gpui::test]
fn a_failed_script_read_shows_the_error_and_a_next_step(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let props = json!({ "overlay": "o2", "part": "script", "name": "20-gone.sh" });
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", props, 268, ROWS, astrolabe_layout);
    for want in ["This script is no longer on the desk.", "no item named 20-gone.sh", "script-desk", "script-retry", "script-close"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(!tree.contains("exited"), "{tree}");
}

/// A script whose bytes changed after it was staged says so.
#[gpui::test]
fn a_changed_script_says_it_cant_be_run(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let props = json!({ "overlay": "o2", "part": "script", "name": "18-prune.sh" });
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", props, 268, ROWS, astrolabe_layout);
    assert!(tree.contains("This script changed after it was staged."), "{tree}");
    assert!(!tree.contains("Hash matches"), "{tree}");
}

/// FORK(parked-end): the tray's Parked tab: what runs, an idle shell's time left, the ended agents, and
/// End asking in the row's place.
#[gpui::test]
fn the_tray_lists_what_is_parked(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let parked = |values: &mut BTreeMap<String, Value>| {
        astrolabe_layout(values);
        values.insert("layoutOptions".into(), json!({ "parked_auto_end": "4", "parked_agent_end": "1" }));
        values.insert("terminals".into(), json!([
            { "address": "t51", "name": "env picker", "state": "live", "status": "working", "pid": 1, "cwd": "/x/forgectl", "program": { "name": "Claude Code", "agent": true } },
            { "address": "t52", "name": "scratch", "state": "live", "pid": 2, "cwd": "/x", "program": { "name": "zsh", "shell": true } }
        ]));
    };
    let open = "setShared('astrolabe.asks.open', { id: 'o1', tab: 'parked' }); setShared('parked-end.since', { t52: { at: Date.now() - 3600000 } });\
        setShared('parked-end.ended', [{ session: 's-1', name: 'theme tokens', cwd: '/x/astrolabe', program: { name: 'Claude Code' }, argv: [], terminal: 't60', pid: 1, at: Date.now() - 7200000 }]);";
    let (tree, effects, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, open, parked);
    for want in ["env picker", "Claude · forgectl", "\"working\"", "scratch", "ends in 3h", "Ended, can come back", "theme tokens", "ended 2h ago"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(!tree.contains("Bring back") && effects.is_empty(), "the buttons wait for the pointer: {tree} {effects:?}");
    let asked = format!("{open} this.tray.over = 't51'; this.tray.asking = 't52';");
    let (tree, effects, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &asked, parked);
    for want in ["pk-back-t51", "pk-end-t51", "End scratch?", "A shell can't be brought back.", "End it", "Keep it"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(effects.is_empty(), "nothing ends by drawing: {effects:?}");
}

// The relay's state as the background needs-you copy publishes it: an approval, an egress ask
// the relay could not place on a session, and a form (CAM-2541).
const RELAY: &str = "setShared('astrolabe.state', { pendingCount: 3, unreadable: false, \
    needsYou: [{ id: 'apr_1', kind: 'tool', sessionId: 'ses_1', title: 'Bash' }, \
    { id: 'apr_2', kind: 'egress', sessionId: 'unattributed', title: 'x.example' }], \
    forms: [{ id: 'frm_1', sessionId: 'ses_2', title: 'Confirm deploy' }] });";

/// The panel draws each relay approval as the app's own card, above every other row, and each
/// form with an Open; the count includes them, and a full forgectl read with approvals
/// waiting is not "all clear".
#[gpui::test]
fn the_panel_draws_relay_approvals_first_as_native_cards(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let setup = format!("{ROWS} {RELAY}");
    let (tree, effects, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &setup, astrolabe_layout);
    for want in ["Can wait", "asks-apr-apr_1", "asks-apr-apr_2", "AstrolabeApproval", "asks-form-frm_1", "Confirm deploy", "#212 review is clean"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(tree.find("asks-apr-apr_2") < tree.find("asks-form-frm_1") && tree.find("asks-form-frm_1") < tree.find("#212 review"), "approvals come first: {tree}");
    // The cards are open already, so no row is; the form opens to its verb.
    assert!(!tree.contains("asks-open-"), "{tree}");
    let form = format!("{setup} this.tray.open = 'form-frm_1';");
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &form, astrolabe_layout);
    assert!(tree.contains("asks-open-form-frm_1") && tree.contains("Fill in") && tree.contains("asks-apr-apr_2"), "{tree}");
    assert!(!effects.iter().any(|(name, _)| name == "exec"), "the panel only draws: {effects:?}");
    let empty = format!("setShared('astrolabe.asks', {{ at: 1, failure: null, sources: {{ desk: 'ok', asks: 'ok', sweep: 'ok', sweepGeneratedAt: '' }}, raw: [] }}); {RELAY}");
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &empty, astrolabe_layout);
    assert!(!tree.contains("Nothing is waiting on you.") && tree.contains("asks-apr-apr_1"), "{tree}");
}

/// An agent's question is a row titled with it, over the app's own card and the way to its chat.
#[gpui::test]
fn an_agents_question_opens_to_the_native_card(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let setup = format!("{ROWS} setShared('astrolabe.sessions', [{{ id: 'cc-1', harness: 'claude-code', topic: 'Retry fix' }}]); \
        setShared('astrolabe.state', {{ pendingCount: 0, unreadable: false, needsYou: [], forms: [{{ id: 'apr_9', sessionId: 'cc-1', title: 'Where?', inputKind: 'question', \
        questions: [{{ question: 'Where should the notes live?', options: [{{ label: 'In a file' }}] }}] }}] }});");
    let (tree, effects, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &setup, astrolabe_layout);
    for want in ["asks-form-apr_9", "Where should the notes live?", "Retry fix · Claude Code", "AstrolabeQuestion", "Open the chat"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(!tree.contains("Fill in") && !effects.iter().any(|(name, _)| name == "exec"), "{tree}");
}

/// FORK(astrolabe-inbox): an agent waiting on a prompt, as the needs-you copy counted it, is a
/// row with its question, who asked and where, and Answer (CAM-2797). The count includes it.
#[gpui::test]
fn the_panel_lists_waiting_agents_with_a_verb(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let setup = format!("{ROWS} setShared('astrolabe.state', {{ pendingCount: 4, unreadable: false, needsYou: [], forms: [], \
        waitingAgents: [{{ pane: 'p7', name: 'Release notes', reason: 'attention', attention: 'Which branch should the release cut from?', since: Date.now() - 600000 }}] }});");
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &setup, astrolabe_layout);
    for want in ["asks-agent-0-p7", "Which branch should the release cut from?", "Release notes", "10m", "asks-open-agent-0-p7", "Answer"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(tree.find("asks-agent-0-p7") < tree.find("#212 review"), "agents come before forgectl's rows: {tree}");
    let (row, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 268, &setup, astrolabe_layout);
    assert!(row.contains("asks-count") && row.contains("\"1\""), "the row counts the waiting agent alone: {row}");
    assert!(row.contains("2 can wait"), "the rest stay named beside a count: {row}");
    // A review item that stops nothing, alone: named, not counted, listed, and never all clear.
    let review = format!("setShared('astrolabe.asks', {{ at: 1, failure: null, sources: {{ desk: 'ok', asks: 'ok', sweep: 'ok', sweepGeneratedAt: '' }}, raw: [] }}); {NO_RELAY} \
        setShared('astrolabe.reviews', {{ rows: [{{ dir: '/r', id: 'a', terminal: 't1', waiting: true, state: 'open', kind: 'plan', urgency: 'fyi', title: 'Read the retry plan', file: '/r/a.md', raisedMs: 1 }}] }});");
    let (row, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 268, &review, astrolabe_layout);
    assert!(row.contains("· 1 can wait") && !row.contains("all clear") && !row.contains("asks-count"), "{row}");
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "overlay": "o1" }), 268, &review, astrolabe_layout);
    assert!(tree.contains("Read the retry plan") && !tree.contains("Nothing is waiting on you."), "{tree}");
}

/// The row counts relay approvals and forms, and a relay file that won't parse is never
/// "all clear".
#[gpui::test]
fn the_row_counts_relay_approvals_and_never_says_all_clear_over_an_unreadable_file(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let full = "setShared('astrolabe.asks', { at: 1, raw: [], sources: { desk: 'ok', asks: 'ok', sweep: 'ok', sweepGeneratedAt: '' }, failure: null });";
    let (row, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 268, &format!("{full} {RELAY}"), astrolabe_layout);
    assert!(row.contains("asks-count") && row.contains("\"3\"") && row.contains("· 2 approvals waiting") && !row.contains("all clear"), "{row}");
    let unreadable = format!("{full} setShared('astrolabe.state', {{ pendingCount: 1, unreadable: true }});");
    let (row, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 268, &unreadable, astrolabe_layout);
    assert!(row.contains("· relay state unreadable") && !row.contains("all clear"), "{row}");
    let (rail, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "row" }), 44, &format!("{full} {RELAY}"), astrolabe_layout);
    assert!(rail.contains("asks-rail") && rail.contains("\"3\""), "{rail}");
}
