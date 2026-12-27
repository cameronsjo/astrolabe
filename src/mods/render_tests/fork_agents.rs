//! FORK(agents): the agents list's fork sorts, task line and name
//! (`defaults/mods/agents/fork.js`, cameronsjo/herdr-app#8), drawn by the
//! shipped mod against upstream's populated fixture; and its pairs, one-space
//! rows and prompt-cache timer, against `pair_scene`'s own fixture.

use super::*;

/// Draws the shipped agents mod with `agents.sort` set to `sort`, t1 named
/// `fix-login` with a task and both agents labeled `project=herdr`.
fn agents_with(cx: &mut TestAppContext, sort: &str, t1_status: &str) -> String {
    agents_with_outside(cx, sort, t1_status, "[]")
}

/// The same, with `outside` (JSON) as shared `fork.outside-agents`.
fn agents_with_outside(
    cx: &mut TestAppContext,
    sort: &str,
    t1_status: &str,
    outside: &str,
) -> String {
    let staged = Staged::new();
    std::fs::write(
        staged.0.join("main.js"),
        format!(
            "import Real from './mods/agents/main.js'; import {{ setShared }} from 'herdr';\n\
             export default class Scenario extends Real {{ init(props, cx) {{ setShared('agents.sort', '{sort}'); setShared('fork.outside-agents', {outside}); super.init(props, cx); }} }}"
        ),
    )
    .unwrap();
    let mut values = fixture(true, props(), updates("current", "current"));
    for (key, list) in values.iter_mut() {
        let Some(items) = list.as_array_mut() else {
            continue;
        };
        for item in items.iter_mut().filter(|i| i["address"] == "t1") {
            if key == "terminals" {
                item["name"] = json!("fix-login");
                item["labels"] = json!({"task":"fix the login test","project":"herdr"});
            }
            if key == "terminals" || key == "agents" {
                item["status"] = json!(t1_status);
            }
        }
        for item in items
            .iter_mut()
            .filter(|i| i["address"] == "t2" && key == "terminals")
        {
            item["labels"] = json!({"project":"herdr"});
        }
    }
    describe_with_values(cx, &staged, "", values, None).unwrap()
}

#[gpui::test]
fn grouped_by_project_shows_one_header_the_task_line_and_the_name(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let tree = agents_with(cx, "project", "working");
    for want in ["herdr", "fix the login test", "fix-login"] {
        assert!(tree.contains(want), "missing {want:?}: {tree}");
    }
    // Both agents sit under the one project header, not their spaces' headers,
    // and each row names its space, since the header no longer does.
    assert!(tree.contains("proj-"), "{tree}");
    assert!(!tree.contains("proj-s"), "{tree}");
    for space in ["\"Local\"", "\"Remote\""] {
        assert!(tree.contains(space), "missing {space}: {tree}");
    }
}

#[gpui::test]
fn needs_you_lists_only_blocked_agents(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let none = agents_with(cx, "needs", "working");
    assert!(none.contains("No agents need you."), "{none}");
    let one = agents_with(cx, "needs", "blocked");
    assert!(one.contains("ag-t1") && !one.contains("ag-t2"), "{one}");
}

/// A pair scene: tab `pair` holds a Claude agent `c1` and an Antigravity agent
/// `g1`; tab `solo` holds a lone Claude agent `c2`. With `two_spaces`, `c2`
/// sits in a second space. `statuses` sets c1, g1, c2 in that order. `setup`
/// runs in the Scenario's `init` before the mod's own (seed `localStorage`
/// there: the harness starts each run with a fresh store).
fn pair_scene(
    cx: &mut TestAppContext,
    sort: &str,
    statuses: [&str; 3],
    two_spaces: bool,
    setup: &str,
) -> String {
    pair_scene_in(cx, "agents", json!(props()), sort, statuses, two_spaces, setup, &json!({}))
}

/// The same scene drawn by the sheet layout's sidebar (`sheet-side`, its
/// agents part), which keeps its own agent list.
fn sheet_scene(cx: &mut TestAppContext, statuses: [&str; 3], two_spaces: bool, setup: &str) -> String {
    pair_scene_in(cx, "sheet-side", json!({"part":"agents"}), "priority", statuses, two_spaces, setup, &json!({}))
}

fn pair_scene_in(
    cx: &mut TestAppContext,
    mod_name: &str,
    mod_props: Value,
    sort: &str,
    statuses: [&str; 3],
    two_spaces: bool,
    setup: &str,
    labels: &Value,
) -> String {
    let staged = Staged::new();
    std::fs::write(
        staged.0.join("main.js"),
        format!(
            "import Real from './mods/{mod_name}/main.js'; import {{ setShared }} from 'herdr';\n\
             export default class Scenario extends Real {{ init(props, cx) {{ setShared('agents.sort', '{sort}'); {setup} super.init(props, cx); }} }}"
        ),
    )
    .unwrap();
    let claude = json!({"key":"claude","name":"Claude Code","icon":null,"tint":true,"agent":true,"shell":false});
    let agy = json!({"key":"antigravity","name":"Antigravity","icon":null,"tint":true,"agent":true,"shell":false});
    let [c1, g1, c2] = statuses;
    let solo_space = if two_spaces { "s2" } else { "s1" };
    let solo_space_name = if two_spaces { "Other" } else { "Work" };
    let tab = |id: &str, name: &str, named: bool| json!({"id":id,"index":1,"name":name,"named":named,"active":true,"status":"idle","panes":1,"zoomed":false,"settled":false,"settled_at":null,"changed_at":null,"working_since":null});
    // `labels`' `pair-tab`, if any, names the pair's tab; its `solo-tab` renames
    // the lone agent's, which otherwise reads like the agent's own title.
    let named_pair = labels.get("pair-tab").and_then(Value::as_str);
    let pair = tab("pair", named_pair.unwrap_or("1"), named_pair.is_some());
    let solo = tab("solo", labels.get("solo-tab").and_then(Value::as_str).unwrap_or("Lone task"), true);
    let spaces = if two_spaces {
        json!([
            {"id":"s1","index":1,"name":"Work","folder":"/fixture/project","machine":null,"branch":"main","active":true,"status":"idle","tabs":[pair]},
            {"id":"s2","index":2,"name":"Other","folder":"/fixture/other","machine":null,"branch":"main","active":false,"status":"idle","tabs":[solo]}
        ])
    } else {
        json!([{"id":"s1","index":1,"name":"Work","folder":"/fixture/project","machine":null,"branch":"main","active":true,"status":"idle","tabs":[pair, solo]}])
    };
    let pane = |p: &str, t: &str, tab: &str, title: &str, status: &str, prog: &Value| json!({"pane":p,"terminal":t,"tab":tab,"title":title,"cwd":"/fixture/project","branch":"main","status":status,"app":prog["key"],"program":prog,"focused":false,"zoomed":false});
    let term = |t: &str, title: &str, status: &str, prog: &Value| json!({"address":t,"name":null,"title":title,"argv":[prog["key"]],"parent":null,"labels":labels.get(t).cloned().unwrap_or(json!({})),"state":"running","status":status,"report":{"app":prog["key"]},"program":prog,"cwd":"/fixture/project"});
    let agent = |t: &str, p: &str, space: &str, space_name: &str, tab: &str, title: &str, status: &str, prog: &Value, seq: i64| json!({"address":t,"pane":p,"space":space,"space_name":space_name,"tab":tab,"tab_index":1,"tab_name":tab,"status":status,"app":prog["key"],"program":prog,"title":title,"seq":seq,"focused":false});
    let mut values = fixture(false, mod_props, updates("current", "current"));
    values.insert("spaces".into(), spaces);
    values.insert("panes".into(), json!([
        pane("p1", "c1", "pair", "Settle the bucket layout", c1, &claude),
        pane("p2", "g1", "pair", "agy", g1, &agy),
        pane("p3", "c2", "solo", "Lone task", c2, &claude),
    ]));
    values.insert("terminals".into(), json!([
        term("c1", "Settle the bucket layout", c1, &claude),
        term("g1", "agy", g1, &agy),
        term("c2", "Lone task", c2, &claude),
    ]));
    values.insert("agents".into(), json!([
        agent("c1", "p1", "s1", "Work", "pair", "Settle the bucket layout", c1, &claude, 1),
        agent("g1", "p2", "s1", "Work", "pair", "agy", g1, &agy, 2),
        agent("c2", "p3", solo_space, solo_space_name, "solo", "Lone task", c2, &claude, 3),
    ]));
    describe_with_values(cx, &staged, "", values, None).unwrap()
}

/// `changed` entries (status as `track()` stores it, done counted as idle)
/// stamped `mins` minutes ago, as JS for `pair_scene`'s setup.
fn seeded(entries: &[(&str, &str, i64)]) -> String {
    let body = entries
        .iter()
        .map(|(a, s, mins)| format!("{a}: {{ s: '{s}', at: Date.now() - {mins} * 60000 }}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("localStorage.setItem('changed', JSON.stringify({{ {body} }}));")
}

/// The same for sheet-side, which keeps its stamps under `agents.changed` as `{status, at}`.
fn seeded_sheet(entries: &[(&str, &str, i64)]) -> String {
    seeded(entries)
        .replace("'changed'", "'agents.changed'")
        .replace(" s: '", " status: '")
}

/// The sheet layout's sidebar gets the same pairs, one-space rows and cache timer.
#[gpui::test]
fn the_sheet_sidebar_shows_pairs_one_space_rows_and_the_cache_timer(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let seed = seeded_sheet(&[("c1", "idle", 18), ("g1", "idle", 18), ("c2", "idle", 75)]);
    let tree = sheet_scene(cx, ["done", "idle", "done"], false, &seed);
    let head = at(&tree, "pair-head-pair");
    assert!(tree[head..].contains("Settle the bucket layout"), "{tree}");
    assert!(head < at(&tree, "agent-c1") && head < at(&tree, "agent-g1"), "{tree}");
    assert!(tree.contains("\"Antigravity\"") && !tree.contains("\"agy\""), "{tree}");
    // One space: no row names it.
    assert!(!tree.contains("\"Work\""), "{tree}");
    // The pair lands whole in Done (c1's section), not split into Idle.
    assert!(at(&tree, "agent-section-status-done") < head, "{tree}");
    assert!(!tree.contains("agent-section-status-idle"), "{tree}");
    assert!(tree.contains("cached 42m") && !tree.contains("Prompt cache expired"), "{tree}");
    let two = sheet_scene(cx, ["done", "idle", "done"], true, &seed);
    assert!(two.contains("\"Other\""), "{two}");
}

/// A lone agent's row in a named tab reads the tab's name, even where the
/// terminal carries an `agent-title` label (Linear CAM-2382).
#[gpui::test]
fn the_astrolabe_agents_row_shows_a_named_tabs_name(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let labels = json!({"c2":{"agent-title":"Helper label"},"solo-tab":"Tab name"});
    let tree = pair_scene_in(
        cx,
        "astrolabe-agents",
        json!(props()),
        "priority",
        ["working", "idle", "idle"],
        false,
        "",
        &labels,
    );
    let row = node(&tree, "ag-c2");
    assert!(row.contains("\"Tab name\""), "{tree}");
    assert!(!tree.contains("Helper label"), "{tree}");
    // Two agents in a named tab (the sidebar tree, CAM-2380): the tab's group row reads the tab's
    // name, and each member row reads its own session, not its harness (CAM-2610).
    let shared = pair_scene_in(
        cx,
        "astrolabe-agents",
        json!(props()),
        "priority",
        ["working", "idle", "idle"],
        false,
        "",
        &json!({"pair-tab":"Shared tab"}),
    );
    assert!(node(&shared, "grp-pair").contains("\"Shared tab\""), "{shared}");
    assert!(node(&shared, "ag-c1").contains("\"Settle the bucket layout\""), "{shared}");
    assert!(!node(&shared, "ag-c1").contains("\"Claude Code\""), "{shared}");
    assert!(!node(&shared, "ag-g1").contains("\"Antigravity\""), "{shared}");
    assert!(!node(&shared, "ag-c1").contains("\"Shared tab\""), "{shared}");
}

/// The index of `needle` in `tree`, or a panic naming it.
fn at(tree: &str, needle: &str) -> usize {
    tree.find(needle).unwrap_or_else(|| panic!("missing {needle:?}: {tree}"))
}

/// The line of `tree` that first holds `needle`, with every line indented under it.
fn node<'a>(tree: &'a str, needle: &str) -> &'a str {
    let start = tree[..at(tree, needle)].rfind('\n').map_or(0, |end| end + 1);
    let indent = |line: &str| line.len() - line.trim_start().len();
    let mut lines = tree[start..].split_inclusive('\n');
    let first = lines.next().unwrap_or_default();
    let under: usize = lines.take_while(|line| indent(line) > indent(first)).map(str::len).sum();
    &tree[start..start + first.len() + under]
}

/// A node ends where the next line is indented no further than its first.
#[test]
fn a_tree_node_stops_before_its_next_sibling() {
    let tree = "root\n  row \"a\"\n    \"in\"\n  row \"b\"\n    \"later\"\n";
    assert_eq!(node(tree, "\"a\""), "  row \"a\"\n    \"in\"\n");
    assert_eq!(node(tree, "\"b\""), "  row \"b\"\n    \"later\"\n");
}

#[gpui::test]
fn one_space_drops_the_space_name_and_two_spaces_keep_it(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let one = pair_scene(cx, "priority", ["done", "idle", "done"], false, "");
    assert!(!one.contains("\"Work\""), "{one}");
    assert!(one.contains("Lone task"), "{one}");
    let two = pair_scene(cx, "priority", ["done", "idle", "done"], true, "");
    assert!(two.contains("\"Other\""), "{two}");
    // The pair's header names its space when the list spans spaces.
    assert!(two.contains("Work \u{b7} Settle the bucket layout"), "{two}");
}

#[gpui::test]
fn a_pair_shows_under_one_header_with_each_member_named_by_its_harness(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let tree = pair_scene(cx, "priority", ["done", "idle", "done"], false, "");
    let head = at(&tree, "pair-head-pair");
    assert!(tree[head..].contains("Settle the bucket layout"), "{tree}");
    let (claude, agy) = (at(&tree, "ag-c1"), at(&tree, "ag-g1"));
    assert!(head < claude && head < agy, "{tree}");
    assert!(tree.contains("\"Claude Code\"") && tree.contains("\"Antigravity\""), "{tree}");
    // The Antigravity row no longer reads its own title.
    assert!(!tree.contains("\"agy\""), "{tree}");
    // The lone agent is no pair.
    assert!(!tree.contains("pair-head-solo"), "{tree}");
}

#[gpui::test]
fn a_working_and_idle_pair_lands_whole_in_working(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let tree = pair_scene(cx, "priority", ["working", "idle", "idle"], false, "");
    let (working, idle) = (at(&tree, "sec-2"), at(&tree, "sec-1"));
    let (c1, g1, c2) = (at(&tree, "ag-c1"), at(&tree, "ag-g1"), at(&tree, "ag-c2"));
    assert!(working < c1 && working < g1 && c1 < idle && g1 < idle, "pair split: {tree}");
    assert!(idle < c2, "{tree}");
}

#[gpui::test]
fn needs_you_keeps_a_blocked_agents_partner(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let tree = pair_scene(cx, "needs", ["idle", "blocked", "idle"], false, "");
    for want in ["pair-head-pair", "ag-c1", "ag-g1"] {
        assert!(tree.contains(want), "missing {want:?}: {tree}");
    }
    assert!(!tree.contains("ag-c2"), "{tree}");
}

#[gpui::test]
fn a_finished_claude_row_shows_its_cache_time_left(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let seed = seeded(&[("c1", "idle", 18), ("g1", "idle", 18), ("c2", "idle", 75)]);
    let tree = pair_scene(cx, "priority", ["done", "idle", "done"], false, &seed);
    assert!(tree.contains("cached 42m"), "{tree}");
    assert_eq!(tree.matches("Prompt cache warm").count(), 1, "{tree}");
    // Antigravity keeps its plain age.
    assert!(tree.contains("\"18m\""), "{tree}");
    // The lifetime is a setting.
    let short = format!("setShared('agents.cacheTtlMin', 30); {seed}");
    let tree = pair_scene(cx, "priority", ["done", "idle", "done"], false, &short);
    assert!(tree.contains("cached 12m"), "{tree}");
    // A lifetime that isn't a positive number falls back to 60.
    for bad in ["'x'", "0", "-5"] {
        let tree = pair_scene(cx, "priority", ["done", "idle", "done"], false, &format!("setShared('agents.cacheTtlMin', {bad}); {seed}"));
        assert!(tree.contains("cached 42m"), "{bad}: {tree}");
    }
    // A working Claude row keeps its plain age.
    let working = seeded(&[("c1", "working", 18), ("g1", "idle", 18), ("c2", "idle", 5)]);
    let tree = pair_scene(cx, "priority", ["working", "idle", "done"], false, &working);
    assert!(tree.contains("\"18m\"") && tree.contains("cached 55m"), "{tree}");
    // Warm is green (the theme's done); under ten minutes left, the text color.
    let theme = serde_json::to_value(&*crate::settings::theme()).unwrap();
    let (plain, green) = (theme["foreground"].as_str().unwrap(), theme["done"].as_str().unwrap());
    let color_before = |tree: &str, text: &str| {
        let i = at(tree, text);
        let open = ".text_color[Str(\"";
        let line = tree[..i].rfind(open).unwrap() + open.len();
        tree[line..line + tree[line..].find('"').unwrap()].to_string()
    };
    let late = seeded(&[("c1", "idle", 55), ("g1", "idle", 1), ("c2", "idle", 20)]);
    let tree = pair_scene(cx, "priority", ["done", "idle", "done"], false, &late);
    assert_eq!(color_before(&tree, "cached 5m"), plain, "{tree}");
    assert_eq!(color_before(&tree, "cached 40m"), green, "{tree}");
    // A tooltip says what the number is.
    assert!(tree.contains("Prompt cache warm: 5 min left"), "{tree}");
}

/// Unix seconds `mins` minutes and `secs` seconds from now, as a `cache_until` label.
fn until(mins: u64, secs: u64) -> Value {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    json!({"cache_until": (now + mins * 60 + secs).to_string()})
}

/// A status line's `cache_until` label is the exact expiry, for any harness;
/// without one, only a harness with a lifetime gets an estimate.
#[gpui::test]
fn a_published_cache_expiry_wins_for_every_harness(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let seed = seeded(&[("c1", "idle", 18), ("g1", "idle", 18), ("c2", "idle", 75)]);
    let scene = |cx: &mut TestAppContext, setup: &str, labels: Value| {
        pair_scene_in(cx, "agents", json!(props()), "priority", ["done", "idle", "done"], false, setup, &labels)
    };
    // Antigravity with a label: its own countdown. c2's label beats its cold estimate.
    let tree = scene(cx, &seed, json!({"g1": until(24, 30), "c2": until(10, 30)}));
    assert!(tree.contains("cached 25m"), "{tree}");
    assert!(tree.contains("cached 11m"), "{tree}");
    assert!(tree.contains("from its status line"), "{tree}");
    // A lifetime by harness gives Antigravity an estimate; a label that is not a time is ignored.
    let set = format!("setShared('agents.cacheTtlMin', {{ claude: 60, antigravity: 30 }}); {seed}");
    let tree = scene(cx, &set, json!({"c2": {"cache_until": "soon"}}));
    assert!(tree.contains("cached 12m") && tree.contains("estimated: 30 min"), "{tree}");
    assert_eq!(tree.matches("Prompt cache warm").count(), 2, "{tree}");
    // A past expiry says nothing, not even the row's age.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let tree = scene(cx, &seed, json!({"g1": {"cache_until": (now - 60).to_string()}}));
    assert!(!tree.contains("Prompt cache expired") && !tree.contains("\"18m\""), "{tree}");
    assert_eq!(tree.matches("Prompt cache warm").count(), 1, "{tree}");
    // Cold is cold however long ago, and 0 says cold with no time: neither falls
    // back to the (warm-looking) estimate.
    for cold in [(now - 3 * 86400).to_string(), "0".to_string()] {
        let tree = scene(cx, &seed, json!({"c1": {"cache_until": cold}}));
        assert!(!tree.contains("cached 42m"), "{cold}: {tree}");
        assert!(!tree.contains("Prompt cache warm"), "{cold}: {tree}");
    }
}

/// FORK(outside-agents): agents outside Herdr's terminals come last, under "Elsewhere".
#[gpui::test]
fn outside_agents_show_under_elsewhere(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let outside = r#"[{"id":"cmux","name":"cmux claude","status":"blocked","title":"fixing login","task":"the login test"},{"id":"ci","name":"ci bot","status":"working","title":null,"task":null}]"#;
    let tree = agents_with_outside(cx, "priority", "working", outside);
    for want in [
        "Elsewhere",
        "cmux claude",
        "fixing login",
        "the login test",
        "ci bot",
    ] {
        assert!(tree.contains(want), "missing {want:?}: {tree}");
    }
    // Needs you keeps only the blocked one.
    let needs = agents_with_outside(cx, "needs", "working", outside);
    assert!(
        needs.contains("cmux claude") && !needs.contains("ci bot"),
        "{needs}"
    );
    assert!(!needs.contains("No agents need you."), "{needs}");
}
