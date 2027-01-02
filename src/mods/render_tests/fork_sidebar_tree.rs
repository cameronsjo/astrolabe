//! FORK(astrolabe): the astrolabe sidebar as one tree of project, tab group and
//! agents (`defaults/mods/astrolabe-agents`, Linear CAM-2380), drawn by the
//! shipped mod in the real runtime. tree.js's order and clicks are pinned in
//! scripts/fork-mods.test.ts; these check that the native runtime draws it.

use super::*;

/// The scene, with `outside` (JSON) as shared `fork.outside-agents` and the
/// sidebar `width` px wide (under 160: the rail).
///
/// Work (shown, s1): tab `two` holds two Claude agents (`c1`, `c3`), tab `mix`
/// a Claude and a Codex agent (`c4`, `x1`), tab `docs` one Claude agent (`d1`,
/// done, with a task label and a warm prompt cache), tab `empty` none.
/// Other (folded by hand, s2): tab `queue` holds a blocked agent (`o1`, asking
/// permission) and an idle one (`o2`), tab `kept` a pinned one (`p1`).
/// `d1` has a blocked helper `h1` and a working helper `h2`, neither with a
/// pane; `z1` is a live terminal no pane shows. All three are parked, which Home lists.
fn tree_scene(cx: &mut TestAppContext, outside: &str, width: u32) -> String {
    tree_scene_in(cx, outside, width, None)
}

/// [`tree_scene`], with `window` (JSON) in place of the fixture's Linux window.
fn tree_scene_in(cx: &mut TestAppContext, outside: &str, width: u32, window: Option<Value>) -> String {
    let (staged, values) = tree_fixture(outside, width, window);
    describe_with_values(cx, &staged, "", values, None).unwrap()
}

/// The scene's mod folder and what the app tells it.
fn tree_fixture(outside: &str, width: u32, window: Option<Value>) -> (Staged, BTreeMap<String, Value>) {
    let staged = Staged::new();
    std::fs::write(
        staged.0.join("main.js"),
        format!(
            "import Real from './mods/astrolabe-agents/main.js'; import {{ setShared }} from 'herdr';\n\
             export default class Scenario extends Real {{ init(props, cx) {{ setShared('fork.outside-agents', {outside}); localStorage.setItem('folded', '[\"s2\"]'); super.init(props, cx); }} }}"
        ),
    )
    .unwrap();
    let claude = json!({"key":"claude","name":"Claude Code","icon":null,"tint":true,"agent":true,"shell":false});
    let codex = json!({"key":"codex","name":"Codex","icon":null,"tint":true,"agent":true,"shell":false});
    let tab = |id: &str, name: &str, active: bool| json!({"id":id,"index":1,"name":name,"named":true,"active":active,"status":"idle","panes":1,"zoomed":false,"settled":false,"settled_at":null,"changed_at":null,"working_since":null});
    let spaces = json!([
        {"id":"s1","index":1,"name":"Work","folder":"/fixture/work","machine":null,"branch":"main","active":true,"status":"working",
         "tabs":[tab("two","Two Claudes",true), tab("mix","Mixed",false), tab("docs","Docs",false), tab("empty","Empty",false)]},
        {"id":"s2","index":2,"name":"Other","folder":"/fixture/other","machine":null,"branch":"main","active":false,"status":"blocked",
         "tabs":[tab("queue","Queue",true), tab("kept","Kept",false)]}
    ]);
    // (address, space, space name, tab, title, status, program, extra agent fields)
    let rows: [(&str, &str, &str, &str, &str, &str, &Value, Value); 8] = [
        ("c1", "s1", "Work", "two", "Settle the bucket layout", "working", &claude, json!({})),
        ("c3", "s1", "Work", "two", "Write the release notes", "idle", &claude, json!({})),
        ("c4", "s1", "Work", "mix", "Review the plan", "idle", &claude, json!({})),
        ("x1", "s1", "Work", "mix", "codex", "idle", &codex, json!({})),
        ("d1", "s1", "Work", "docs", "Docs pass", "done", &claude, json!({})),
        ("o1", "s2", "Other", "queue", "Deploy", "blocked", &claude, json!({"reason":"permission"})),
        ("o2", "s2", "Other", "queue", "Tidy", "idle", &codex, json!({})),
        ("p1", "s2", "Other", "kept", "Long run", "idle", &claude, json!({"pinned":true})),
    ];
    let warm = 4_102_444_800_000_i64; // 2100-01-01: a cache still warm whenever this runs
    let mut agents = Vec::new();
    let mut panes = Vec::new();
    let mut terminals = Vec::new();
    for (i, (address, space, space_name, tab, title, status, program, extra)) in rows.iter().enumerate() {
        let pane = format!("p-{address}");
        let mut agent = json!({"address":address,"pane":pane,"space":space,"space_name":space_name,"tab":tab,"tab_index":1,"tab_name":tab,"status":status,"app":program["key"],"program":program,"title":title,"seq":i,"focused":false});
        for (k, v) in extra.as_object().unwrap() {
            agent[k] = v.clone();
        }
        agents.push(agent);
        panes.push(json!({"pane":pane,"terminal":address,"tab":tab,"title":title,"cwd":"/fixture/work","branch":"main","status":status,"app":program["key"],"program":program,"focused":false,"zoomed":false}));
        let labels = if *address == "d1" {
            json!({"task":"fix the login test","cache_until":warm.to_string()})
        } else {
            json!({})
        };
        terminals.push(json!({"address":address,"name":null,"title":title,"argv":[program["key"]],"parent":null,"labels":labels,"state":"live","status":status,"report":{"app":program["key"]},"program":program,"cwd":"/fixture/work"}));
    }
    terminals.push(json!({"address":"h1","name":"helper-a","title":"helper","argv":["claude"],"parent":"d1","labels":{},"state":"live","status":"error","report":{},"program":claude,"cwd":"/fixture/work"}));
    terminals.push(json!({"address":"h2","name":"helper-b","title":"helper","argv":["claude"],"parent":"d1","labels":{},"state":"live","status":"working","report":{},"program":claude,"cwd":"/fixture/work"}));
    terminals.push(json!({"address":"z1","name":null,"title":"zsh","argv":["zsh"],"parent":null,"labels":{},"state":"live","status":null,"report":{},"program":null,"cwd":"/fixture"}));
    let mut values = fixture(false, json!(props()), updates("current", "current"));
    values.insert("spaces".into(), spaces);
    values.insert("agents".into(), Value::Array(agents));
    values.insert("panes".into(), Value::Array(panes));
    values.insert("terminals".into(), Value::Array(terminals));
    values.insert("layout".into(), json!({"id":"root","type":"row","children":[{"id":"sidebar","type":"block","size":{"px":width}}]}));
    if let Some(window) = window {
        values.insert("window".into(), window);
    }
    (staged, values)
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

#[gpui::test]
fn the_sidebar_tree_draws_projects_tab_groups_and_agents(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let tree = tree_scene(cx, "[]", 268);
    // Order: the open project, its tabs by state (done, working, idle, empty) and agents; then the
    // folded project, its pinned agent first (Cameron, 2026-12-09).
    let order = [
        "proj-s1", "ag-d1", "sub-h1", "grp-two", "ag-c1", "ag-c3", "grp-mix", "ag-c4", "ag-x1", "grp-empty", "proj-s2", "ag-p1", "ag-o1",
    ];
    for pair in order.windows(2) {
        assert!(at(&tree, pair[0]) < at(&tree, pair[1]), "{} before {}: {tree}", pair[0], pair[1]);
    }
    // A one-agent tab is that agent's row; a folded project draws only its blocked and pinned agents.
    assert!(!tree.contains("grp-docs"), "{tree}");
    assert!(!tree.contains("ag-o2") && !tree.contains("grp-queue"), "{tree}");
    // Every agent reads its session, also beside another harness (CAM-2610): the title, else the tab.
    assert!(node(&tree, "ag-c1").contains("\"Settle the bucket layout\""), "{tree}");
    assert!(node(&tree, "ag-c3").contains("\"Write the release notes\""), "{tree}");
    assert!(node(&tree, "ag-c4").contains("\"Review the plan\""), "{tree}");
    assert!(node(&tree, "ag-x1").contains("\"Mixed\""), "{tree}");
    assert!(!node(&tree, "ag-c4").contains("\"Claude Code\"") && !node(&tree, "ag-x1").contains("\"Codex\""), "{tree}");
    assert!(node(&tree, "grp-two").contains("\"Two Claudes\""), "{tree}");
    // A group row has no member count (CAM-2610).
    assert!(!node(&tree, "grp-two").contains("\"2\""), "{tree}");
    // The lone agent reads its tab's name, with its task line and warm cache timer.
    assert!(node(&tree, "with-task-d1").contains("\"Docs\""), "{tree}");
    assert!(tree.contains("fix the login test"), "{tree}");
    assert!(node(&tree, "with-task-d1").contains("cached "), "{tree}");
    // The blocked agent in the folded project: its reason in words, then the Needs you chip (CAM-2610).
    assert!(node(&tree, "ag-o1").contains("\"Approval\""), "{tree}");
    assert!(node(&tree, "needs-o1").contains("\"Needs you\""), "{tree}");
    // The working helper folds into a count; the blocked one keeps its own row.
    assert!(tree.contains("fold-d1") && !tree.contains("sub-h2"), "{tree}");
    // What is parked lists on Home, not here.
    assert!(!tree.contains("parked-row"), "{tree}");
    // A pinned row carries the pin mark (Cameron, 2026-12-09); no pin button (CAM-2610), no + button, no sort button.
    assert!(node(&tree, "ag-p1").contains("pin.svg") && !node(&tree, "ag-o1").contains("pin.svg"), "{tree}");
    for gone in ["pin-", "plus.svg", "ag-sort", "sec-"] {
        assert!(!tree.contains(gone), "{gone}: {tree}");
    }
    // The working agent spins, as in the Agents view (Cameron, 2026-12-08); each project has a chevron.
    assert!(node(&tree, "ag-c1").contains("spinner.svg"), "{tree}");
    assert!(tree.contains("fold-proj-s1") && tree.contains("fold-proj-s2"), "{tree}");
    // No outside agent: no Elsewhere.
    assert!(!tree.contains("outside-agents"), "{tree}");
}

/// FORK(pane-rows): a pane that is no agent's has one row, once its tab is opened: under its tab's agents, or,
/// in a tab with none, under the agent that opened it, else in Other tabs. Until then a count says how many.
#[gpui::test]
fn a_tabs_panes_stand_under_its_agents_or_in_other_tabs(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    // `outside` is spliced into the scene's script, so this opens every tab's panes after it.
    let (staged, mut values) = tree_fixture(r#"[]); localStorage.setItem('panes', '{"all":true}'"#, 268, None);
    let zsh = json!({"key":"shell","name":"zsh","icon":null,"tint":true,"agent":false,"shell":true});
    for terminal in values.get_mut("terminals").unwrap().as_array_mut().unwrap() {
        if terminal["address"] == "z1" {
            terminal["program"] = zsh.clone();
            terminal["parent"] = json!("c1"); // the agent that opened it
        }
    }
    values.get_mut("panes").unwrap().as_array_mut().unwrap().push(json!({"pane":"p-z1","terminal":"z1","tab":"empty","title":"zsh","cwd":"/fixture/work/api","branch":null,"status":null,"app":null,"program":zsh,"focused":false,"zoomed":false}));
    let mut beside = values["terminals"].as_array().unwrap().iter().find(|x| x["address"] == "z1").unwrap().clone();
    beside["address"] = json!("z2");
    beside["parent"] = json!(null);
    beside["argv"] = json!(["bun", "dev"]);
    beside["program"] = json!(null);
    values.get_mut("terminals").unwrap().as_array_mut().unwrap().push(beside);
    let c1_tab = values["agents"].as_array().unwrap().iter().find(|a| a["address"] == "c1").unwrap()["tab"].clone();
    values.get_mut("panes").unwrap().as_array_mut().unwrap().push(json!({"pane":"p-z2","terminal":"z2","tab":c1_tab.clone(),"title":"bun","cwd":"/fixture/work","branch":null,"status":null,"app":null,"program":null,"focused":false,"zoomed":false}));
    // A web page and a mod's pane beside the agent, as panes() gives them.
    for pane in [
        json!({"pane":"p-web","terminal":null,"browser":"b1","tab":"docs","title":"Search docs","url":"https://docs.test","name":null,"cwd":null,"branch":null,"status":null,"app":null,"program":null,"focused":false,"zoomed":false,
            "pages":[{"browser":"b1","title":"Search docs","url":"https://docs.test","profile_id":null,"loading":false,"failed":null,"asleep":false,"shown":true}]}),
        json!({"pane":"p-diff","terminal":null,"mod":"astrolabe-diff","tab":"docs","title":"Diff","name":null,"cwd":null,"branch":null,"status":null,"app":null,"program":null,"focused":false,"zoomed":false}),
    ] {
        values.get_mut("panes").unwrap().as_array_mut().unwrap().push(pane);
    }
    let nested = describe_with_values(cx, &staged, "", values.clone(), None).unwrap();
    for pair in ["grp-two", "ag-c1", "other-empty", "ag-c3", "pane-p-z2"].windows(2) {
        assert!(at(&nested, pair[0]) < at(&nested, pair[1]), "{} before {}: {nested}", pair[0], pair[1]);
    }
    assert!(node(&nested, "panes-c1").contains("\"1\"") && node(&nested, "panes-two").contains("\"1\"") && node(&nested, "panes-docs").contains("\"2\""), "{nested}");
    assert!(node(&nested, "pane-p-z2").contains("bun dev") && node(&nested, "pane-p-z2").lines().next().unwrap().contains(".pl[Number(32.0)]"), "{nested}");
    assert!(node(&nested, "pane-p-web").contains("Search docs") && node(&nested, "pane-p-diff").contains("\"Diff\""), "{nested}");
    assert!(node(&nested, "ag-list").contains("\"other-empty\"") && !nested.contains("run-others") && !nested.contains("sub-z"), "{nested}");

    // As it starts, folded: the counts, and no pane's row.
    let (closed, _) = tree_fixture("[]", 268, None);
    let folded = describe_with_values(cx, &closed, "", values.clone(), None).unwrap();
    assert!(folded.contains("panes-docs") && folded.contains("panes-two") && !folded.contains("pane-p-") && !folded.contains("other-empty"), "{folded}");

    // The tab's only agent, crashed, keeps its row and its terminals.
    let mut crashed = values.clone();
    crashed.get_mut("agents").unwrap().as_array_mut().unwrap().retain(|a| a["tab"] != c1_tab);
    // `outside` is spliced into the scene's script, so this sets the shared trouble after it.
    let trouble = json!({"crashed":{"c1":{"pane":"p-c1","terminal":"c1","space":"s1","tab":c1_tab,"name":"c1"}}});
    let (troubled, _) = tree_fixture(&format!(r#"[]); localStorage.setItem('panes', '{{"all":true}}'); setShared('astrolabe.trouble', {trouble}"#), 268, None);
    let kept = describe_with_values(cx, &troubled, "", crashed, None).unwrap();
    assert!(at(&kept, "ag-c1") < at(&kept, "pane-p-z2") && at(&kept, "pane-p-z2") < at(&kept, "other-empty"), "{kept}");

    // Its agent gone, the tab's row is at the sidebar's foot.
    for terminal in values.get_mut("terminals").unwrap().as_array_mut().unwrap() {
        if terminal["address"] == "z1" {
            terminal["parent"] = json!("gone");
        }
    }
    let tree = describe_with_values(cx, &staged, "", values, None).unwrap();
    assert!(at(&tree, "ag-o1") < at(&tree, "run-others") && at(&tree, "run-others") < at(&tree, "other-empty"), "{tree}");
    // Their list stands beside the scrolling tree, not in it, so a long one never hides it.
    assert!(node(&tree, "id[Str(\"other-tabs\")").contains("\"other-empty\"") && !node(&tree, "ag-list").contains("\"other-empty\""), "{tree}");
    let row = node(&tree, "other-empty");
    assert!(row.contains("\"Empty\"") && row.contains("Work · ~/work/api"), "{row}");
    // Not a name row under its project, nor a helper with no parent.
    assert!(!tree.contains("grp-empty") && !tree.contains("fold-c1") && !tree.contains("sub-z1") && !tree.contains("\"strays\""), "{tree}");
}

#[gpui::test]
fn the_sidebar_tree_marks_the_shown_tab_and_lists_elsewhere_last(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let tree = tree_scene(cx, r#"[{"id":"cm1","name":"cmux-agent","status":"working"}]"#, 268);
    // The shown tab's group row carries the fill and a faint gold outline; another tab's doesn't.
    let shown = node(&tree, "grp-two");
    let other = node(&tree, "grp-mix");
    assert!(shown.lines().next().unwrap().contains("border"), "{shown}");
    assert!(!other.lines().next().unwrap().contains("border"), "{other}");
    assert!(at(&tree, "ag-o1") < at(&tree, "outside-agents"), "{tree}");
    assert!(tree.contains("outside-row-cm1"), "{tree}");
}

#[gpui::test]
fn the_collapsed_sidebar_marks_the_agents_at_work_by_project(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let strip = tree_scene(cx, "[]", 52);
    // FORK(sidebar-strip): Home and Search, then each project's color, its marks and how many are idle.
    for pair in ["strip-home", "strip-search", "strip-proj-s1", "ag-d1", "strip-proj-s2", "ag-o1", "strip-idle-s2"].windows(2) {
        assert!(at(&strip, pair[0]) < at(&strip, pair[1]), "{} before {}: {strip}", pair[0], pair[1]);
    }
    // Two idle agents in Other: a count, no marks, and their names are on its card.
    assert!(!strip.contains("\"ag-o2\"") && !strip.contains("\"ag-p1\"") && node(&strip, "strip-idle-s2").contains("\"+2\""), "{strip}");
    assert!(strip.contains("Waits for your approval · Other"), "{strip}");
    // CAM-2592: d1's helper h1 has no pane and is blocked; the strip draws no helper rows, so d1 takes the mark.
    assert!(node(&strip, "ag-d1").contains("\"!\"") && strip.contains("A helper needs you · Work"), "{strip}");
    // On Linux the row above has room for the sidebar button; under a Mac's window buttons it has none.
    let mac = json!({"platform":"macos","titlebar":"none","buttons":true,"maximized":false,"fullscreen":false,"active":true,"visible":true});
    assert!(!strip.contains("strip-expand") && tree_scene_in(cx, "[]", 52, Some(mac)).contains("strip-expand"));
}

/// CAM-2608: on macOS outside full screen the window buttons take sheet-side's top row,
/// so the tree draws the search-or-run field in its own row above the projects.
#[gpui::test]
fn a_windowed_mac_sidebar_draws_the_search_field_atop_the_tree(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let mac = |fullscreen: bool| json!({"platform":"macos","titlebar":"none","buttons":true,"maximized":false,"fullscreen":fullscreen,"active":true,"visible":true});
    let tree = tree_scene_in(cx, "[]", 268, Some(mac(false)));
    assert!(at(&tree, "ag-search") < at(&tree, "proj-s1"), "the field leads the tree: {tree}");
    assert!(tree.contains("Search or run"), "{tree}");
    assert!(tree.contains("mods/workspace-chrome/search.svg"), "{tree}");
    // Full screen: sheet-side's top row has the field, so the tree draws none.
    assert!(!tree_scene_in(cx, "[]", 268, Some(mac(true))).contains("ag-search"));
    // The rail has no room for it.
    assert!(!tree_scene_in(cx, "[]", 76, Some(mac(false))).contains("ag-search"));
    // Linux and Windows: the top row has it.
    assert!(!tree_scene(cx, "[]", 268).contains("ag-search"));
}

/// FORK(tab-batch): the drag's handlers sit on rows, on the sidebar around them and on the window, so
/// only the real event order says whether a drop reaches its project before the sidebar ends the drag.
#[gpui::test]
fn a_row_dragged_onto_a_project_moves_its_tab(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, VisualTestContext, point, px};
    cx.update(herdr_shell::init);
    let (staged, values) = tree_fixture("[]", 268, None);
    // The sidebar also runs other mods' commands, which the fixture's own `run` refuses.
    let calls = Rc::new(RefCell::new(Vec::<(String, Value)>::new()));
    let log = calls.clone();
    let host = module(values, Rc::default()).function("run", move |a| {
        log.borrow_mut().push((a.string(0)?.to_owned(), a.get(1).map(from_host).unwrap_or(Value::Null)));
        Ok(HostValue::Null)
    });
    herdr_shell::policy::set_default(
        Policy::new()
            .with_storage_path(staged.0.join("store.json"))
            .with_capabilities(Capabilities::new().storage(true).read_roots([staged.0.clone()]))
            .with_host_module(host)
            .unwrap(),
    );
    let runtime = ShellRuntime::new_isolated_with_components(crate::browser::element::components()).unwrap();
    let window = cx.add_window(|window, cx| RootedView(runtime.try_load(&staged.0, window, cx).unwrap()));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(gpui::size(px(268.), px(800.)));
    let draw = |visual: &mut VisualTestContext| {
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.run_until_parked();
    };
    draw(&mut visual);
    let none = Modifiers::default();
    let ran = || std::mem::take(&mut *calls.borrow_mut()); // what was run since the last call
    let mut click = |visual: &mut VisualTestContext, y: f32| {
        visual.simulate_mouse_move(point(px(90.), px(y)), None, none);
        visual.simulate_click(point(px(90.), px(y)), none);
        draw(visual);
        ran()
    };
    // Where the Docs agent's row and the project Other are, by what a click on them does.
    let find = |visual: &mut VisualTestContext, click: &mut dyn FnMut(&mut VisualTestContext, f32) -> Vec<(String, Value)>, command: &str, args: Value| {
        (30..500).step_by(8).map(|y| y as f32).find(|&y| click(visual, y).contains(&(command.into(), args.clone()))).unwrap_or_else(|| panic!("no row runs {command}"))
    };
    let docs = find(&mut visual, &mut click, "pane.focus", json!({"pane":"p-d1"}));
    let other = find(&mut visual, &mut click, "space.select", json!({"id":"s2"}));
    let agent = find(&mut visual, &mut click, "pane.focus", json!({"pane":"p-o1"}));

    let mut drag = |visual: &mut VisualTestContext, path: &[f32]| {
        visual.simulate_mouse_move(point(px(90.), px(docs)), None, none);
        visual.simulate_mouse_down(point(px(90.), px(docs)), MouseButton::Left, none);
        for &y in path {
            visual.simulate_mouse_move(point(px(95.), px(y)), MouseButton::Left, none);
            draw(visual);
        }
        visual.simulate_mouse_up(point(px(95.), px(*path.last().unwrap())), MouseButton::Left, none);
        draw(visual);
        ran()
    };
    // Off the rows again, or back on the row it left: nothing moves, and nothing opens.
    assert_eq!(drag(&mut visual, &[docs + 20., other, other + 2., 760.]), []);
    assert_eq!(drag(&mut visual, &[docs + 20., docs]), []);
    let moved = drag(&mut visual, &[docs + 20., other, other + 2.]);
    assert_eq!(moved, [("tab.move_to_space".into(), json!({"space":"s2","id":"docs"}))]);
    // FORK(tab-join): on an agent's row, the tab joins that agent's instead.
    let joined = drag(&mut visual, &[docs + 20., agent, agent + 2.]);
    assert_eq!(joined, [("astrolabe-projects.main".into(), json!({})), ("tab.arrange".into(), json!({"id":"queue","from":"docs","how":"side-by-side"}))]);
}
