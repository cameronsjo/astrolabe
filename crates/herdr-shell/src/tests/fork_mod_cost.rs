//! FORK(mod-cost): what Astrolabe's real sidebar mod costs, by size, under a stand-in `herdr` module.
//!
//! The panel bench (`docs/fork/panel-bench.md`) measures the whole app; this splits one panel's
//! cost into its script render, its materialize (the native rebuild a wheel event pays) and a
//! whole test-platform frame, at 31 agents (the bench's fixture) and at bigger accounts.
//!
//! ```text
//! cargo test -p herdr-shell --release --features render-test-support fork_mod_cost_sidebar_by_size -- --ignored --nocapture --test-threads=1
//! ```
//!
//! `render-test-support` lifts the render budget from the app's 50 ms to 400 ms
//! (`engine/quickjs/sandbox.rs` FORK(render-test-budget)), so a size past the app's budget is
//! measured rather than interrupted; the table marks a render over 50 ms.
//!
//! `FORK_MOD_COST_SIZES=31,100,300,600` picks the sizes. `FORK_MOD_COST_MODS` loads the mod from
//! another `defaults/mods` folder (the commit before a change, say), so both sides run in one build.
//!
//! `fork_mod_cost_sidebar_tree` writes what the sidebar draws (its description as text) and what it
//! asks the app to do, for twelve fixtures, to `$FORK_MOD_COST_DUMP/<case>.txt`: a change made for
//! speed must leave those files the same (`diff -r` the folders of both sides).

use std::{cell::RefCell, ops::Deref, path::PathBuf, time::Instant};

use gpui::{Entity, IntoElement as _, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use crate::{HostModule, HostValue, ScriptView, ShellRuntime, materialize::materialize};

thread_local! {
    static FIXTURE: RefCell<Value> = RefCell::new(Value::Null);
    static SHARED: RefCell<serde_json::Map<String, Value>> = RefCell::new(serde_json::Map::new());
    static CALLS: RefCell<std::collections::BTreeMap<&'static str, u64>> = RefCell::new(Default::default());
    /// What the mod asked the app to do, in order: `name(args)` a line.
    static WRITES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn wrote(name: &str, a: &crate::HostArguments) {
    let args: Vec<Value> = (0..a.len())
        .filter_map(|i| a.value(i).ok().map(from_host))
        .collect();
    WRITES.with_borrow_mut(|w| w.push(format!("{name}{}", Value::Array(args))));
}

fn to_host(v: &Value) -> HostValue {
    match v {
        Value::Null => HostValue::Null,
        Value::Bool(b) => HostValue::Bool(*b),
        Value::Number(n) => HostValue::Number(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => HostValue::Str(s.clone()),
        Value::Array(a) => HostValue::Array(a.iter().map(to_host).collect()),
        Value::Object(o) => {
            HostValue::Object(o.iter().map(|(k, v)| (k.clone(), to_host(v))).collect())
        }
    }
}

fn from_host(v: &HostValue) -> Value {
    match v {
        HostValue::Null => Value::Null,
        HostValue::Bool(b) => Value::Bool(*b),
        HostValue::Number(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
        HostValue::Str(s) => Value::String(s.clone()),
        HostValue::Array(a) => Value::Array(a.iter().map(from_host).collect()),
        HostValue::Object(o) => {
            Value::Object(o.iter().map(|(k, v)| (k.clone(), from_host(v))).collect())
        }
    }
}

fn field(name: &'static str) -> impl Fn(&crate::HostArguments) -> crate::HostResult + 'static {
    move |_| {
        CALLS.with_borrow_mut(|c| *c.entry(name).or_default() += 1);
        Ok(FIXTURE.with_borrow(|f| to_host(&f[name])))
    }
}

/// A stand-in for the app's `herdr` module: the reads answer from [`FIXTURE`] and [`SHARED`], the
/// writes go in [`WRITES`] (and `setShared` into [`SHARED`]).
fn herdr() -> HostModule {
    let mut m = HostModule::new("herdr");
    for name in [
        "agents",
        "terminals",
        "focused",
        "spaces",
        "theme",
        "window",
        "layout",
        "panes",
        "layoutOptions",
        "machines",
        "keys",
        "settings",
        "props",
        "browsers",
    ] {
        m = m.function(name, field(name));
    }
    for name in [
        "run",
        "setAgentOrder",
        "openOverlay",
        "setBadge",
        "notify",
        "closeOverlay",
        "setPaneTitle",
        "setWindowTitle",
    ] {
        m = m.function(name, move |a| {
            wrote(name, a);
            Ok(HostValue::Null)
        });
    }
    m.function("home", |_| Ok(HostValue::from("/h")))
        .function("appHome", |_| Ok(HostValue::from("/h/.config/herdr-app")))
        .function("checking", |_| Ok(HostValue::Bool(false)))
        .function("shared", |a| {
            let k = a.string(0)?.to_owned();
            CALLS.with_borrow_mut(|c| *c.entry("shared").or_default() += 1);
            Ok(SHARED.with_borrow(|s| s.get(&k).map(to_host).unwrap_or(HostValue::Null)))
        })
        .function("setShared", |a| {
            wrote("setShared", a);
            let (k, v) = (a.string(0)?.to_owned(), from_host(a.value(1)?));
            SHARED.with_borrow_mut(|s| s.insert(k, v));
            Ok(HostValue::Null)
        })
        .async_function("nextCommand", |_| Ok(std::future::pending()))
        .async_function("exec", |_| {
            Ok(async { Ok(to_host(&json!({ "code": 1, "stdout": "", "stderr": "" }))) })
        })
        .async_function("readTextFile", |_| Ok(async { Ok(HostValue::Null) }))
}

/// The app's resolved dark theme (src/settings.rs `resolve`), with astrolabe-dark's own colors over it.
fn theme() -> Value {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../defaults/themes/astrolabe-dark.json");
    let file: Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("theme")).expect("theme json");
    let mut t = json!({
        "background": "#272838", "terminal_foreground": "#eceaf0", "foreground": "#eeeeef", "surface": "#272838",
        "canvas": "#1c1a2b", "chrome": "#1c1a2b", "popover": "#2f3042", "raised": "#2f3042", "hover": "#ffffff0e",
        "selected": "#ffffff17", "border": "#ffffff18", "input": "#ffffff24", "muted": "#a9a8b5", "dim": "#7c7b8a",
        "accent": "#8fb0d6", "accent_foreground": "#272838", "solid": "#eeeeef", "solid_foreground": "#1c1a2b",
        "ring": "#8f8ba8", "selection": "#5b4a78", "cursor": "#eceaf0", "working": "#e6c778", "blocked": "#d98a94",
        "done": "#8fb0d6", "idle": "#7c7b8a", "unknown": "#7c7b8a",
    });
    for (i, c) in file["ansi"].as_array().into_iter().flatten().enumerate() {
        t[format!("ansi{i}")] = c.clone();
    }
    for (k, v) in file["colors"].as_object().cloned().unwrap_or_default() {
        t[k] = v;
    }
    t["focus_outline"] = t["ring"].clone();
    t
}

/// `n` agents, one a tab, five tabs a project; `sessions` live relay chats.
pub(crate) fn fixture(n: usize) -> Value {
    let now = 1_766_700_000_000_i64;
    let status = ["working", "blocked", "done", "idle", "working", "idle"];
    let program = json!({ "key": "claude", "name": "Claude Code", "icon": null, "tint": false, "tile": null, "color": null, "shell": false, "agent": true });
    let spaces_n = n.div_ceil(5).max(1);
    let mut agents = vec![];
    let mut terminals = vec![];
    let mut panes = vec![];
    let mut spaces: Vec<Value> = (0..spaces_n)
        .map(|j| json!({ "id": format!("s{j}"), "index": j + 1, "name": format!("project-{j}"), "named": true, "folder": format!("/h/src/project-{j}"), "machine": null, "branch": "main", "active": j == 0, "status": "working", "tabs": [] }))
        .collect();
    for i in 0..n {
        let j = i / 5;
        let st = status[i % status.len()];
        let title = format!("✳ Fix the flaky test in module {i} and open a PR");
        spaces[j]["tabs"].as_array_mut().unwrap().push(json!({ "id": format!("t{i}"), "index": i % 5 + 1, "name": format!("task {i}"), "named": true, "active": i % 5 == 0, "status": st, "panes": 1, "zoomed": false, "settled": false, "settled_at": null, "changed_at": now - i as i64 * 60_000, "working_since": now - i as i64 * 60_000 }));
        agents.push(json!({ "address": format!("a{i}"), "pane": format!("p{i}"), "space": format!("s{j}"), "space_name": format!("project-{j}"), "tab": format!("t{i}"), "tab_index": i % 5 + 1, "tab_name": format!("task {i}"), "status": st, "since": now - i as i64 * 60_000, "app": "claude-code", "program": program, "title": title, "pane_name": null, "seq": i, "pinned": i % 11 == 0, "focused": i == 0, "reason": if st == "blocked" { json!("permission") } else { Value::Null }, "attention": null, "stalled": false, "dismissed": false }));
        terminals.push(json!({ "address": format!("a{i}"), "terminal": format!("a{i}"), "pane": format!("p{i}"), "tab": format!("t{i}"), "space": format!("s{j}"), "state": "live", "parent": null, "title": title, "cwd": format!("/h/src/project-{j}"), "app": "claude-code", "program": program, "status": st, "selection": null, "labels": {} }));
        panes.push(json!({ "pane": format!("p{i}"), "terminal": format!("a{i}"), "tab": format!("t{i}"), "title": title, "name": null, "cwd": format!("/h/src/project-{j}"), "branch": "main", "status": st, "app": "claude-code", "program": program, "focused": i == 0, "zoomed": false, "movable": false, "scroll": null, "program_background": null }));
    }
    json!({
        "agents": agents, "terminals": terminals, "panes": panes, "spaces": spaces,
        "focused": { "space": "s0", "tab": "t0", "pane": "p0", "terminal": "a0", "shown": null, "agent": "a0", "cwd": "/h/src/project-0", "selection": null },
        "theme": theme(),
        "window": { "platform": "linux", "titlebar": "none", "buttons": true, "maximized": false, "fullscreen": false, "active": true, "visible": true },
        "layout": { "id": "root", "children": [{ "id": "sidebar", "size": { "px": 268 } }] },
        "layoutOptions": {}, "machines": [{ "name": null, "layout": "ready" }], "keys": [], "settings": {}, "props": {}, "browsers": [],
    })
}

pub(crate) fn sessions(n: usize) -> Value {
    Value::Array((0..n).map(|i| json!({ "id": format!("sess_{i:04}"), "live": true, "state": if i % 2 == 0 { "working" } else { "idle" }, "topic": format!("Chat about the release plan {i}"), "harness": "claude", "mode": "chat", "space": "s0", "createdAtMs": 1_766_700_000_000_i64 + i as i64 })).collect())
}

/// A copy of a shipped mod in a scratch folder: loading writes type declarations beside it.
/// `FORK_MOD_COST_MODS`: another `defaults/mods` folder to load the mod from, such as a checkout of
/// the commit before a change, so both sides run in one build.
fn mod_copy(name: &str) -> PathBuf {
    let mods = std::env::var_os("FORK_MOD_COST_MODS").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../defaults/mods"),
        PathBuf::from,
    );
    let from = mods.join(name);
    let to = std::env::temp_dir().join(format!("fork-mod-cost-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(&to).unwrap();
    for entry in std::fs::read_dir(&from).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
    to
}

struct Empty;
impl gpui::Render for Empty {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui::div()
    }
}

fn draw(context: &mut VisualTestContext, view: &Entity<ScriptView>) {
    let view = view.clone();
    context.draw(
        gpui::Point::default(),
        gpui::size(gpui::px(268.), gpui::px(900.)),
        move |_, _| view.into_any_element(),
    );
}

pub(crate) struct Mounted {
    pub runtime: std::rc::Rc<ShellRuntime>,
    pub context: VisualTestContext,
    pub view: Entity<ScriptView>,
}

pub(crate) fn mount(cx: &mut TestAppContext, name: &str) -> Mounted {
    mount_with(cx, name, &json!({}))
}

/// `local`: the mod's `localStorage` to start from (key → string).
pub(crate) fn mount_with(cx: &mut TestAppContext, name: &str, local: &Value) -> Mounted {
    thread_local!(static STORES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
    let store_n = STORES.with(|c| c.replace(c.get() + 1));
    cx.update(crate::init);
    let store = std::env::temp_dir().join(format!(
        "fork-mod-cost-{}-{name}-{store_n}.json",
        std::process::id()
    ));
    std::fs::write(&store, serde_json::to_vec(local).unwrap()).unwrap();
    crate::policy::set_default(
        crate::policy::Policy::new()
            .with_capabilities(crate::Capabilities::new().storage(true))
            .with_shared_storage_path(store)
            .with_host_module(herdr())
            .expect("herdr stand-in")
            .with_host_module(
                HostModule::new("herdr-native")
                    .function("approvalCard", |_| Ok(HostValue::Null))
                    .function("questionCard", |_| Ok(HostValue::Null))
                    .function("nativeView", |_| Ok(HostValue::Null)),
            )
            .expect("herdr-native stand-in"),
    );
    let runtime = ShellRuntime::new_isolated().expect("runtime");
    cx.update(|cx| runtime.set_global(cx));
    let app = runtime
        .load_application(&mod_copy(name), "main.js")
        .expect("load mod");
    let window = cx.add_window(|_, _| Empty);
    let mut context = VisualTestContext::from_window(*window.deref(), cx);
    let view = context
        .update(|window, cx| runtime.mount_application(&app, window, cx))
        .expect("mount");
    draw(&mut context, &view);
    context.run_until_parked();
    if let Some(e) = context.update(|_, cx| view.read(cx).build_error().map(str::to_owned)) {
        panic!("{name} failed to build: {e}");
    }
    Mounted {
        runtime,
        context,
        view,
    }
}

/// Best per-call time of `rounds` batches of `iterations`.
fn best(rounds: usize, iterations: usize, mut f: impl FnMut()) -> f64 {
    let mut out = f64::MAX;
    for _ in 0..rounds {
        let t = Instant::now();
        for _ in 0..iterations {
            f();
        }
        out = out.min(t.elapsed().as_secs_f64() * 1000.0 / iterations as f64);
    }
    out
}

pub(crate) fn script_ms(m: &mut Mounted, iterations: usize) -> (f64, usize) {
    let (runtime, view) = (m.runtime.clone(), m.view.clone());
    m.context.update(|window, cx| {
        let object = view.read(cx).object().clone();
        let policy = view.read(cx).policy();
        let nodes = runtime
            .build_snapshot(&object, None, policy.clone(), window, cx)
            .expect("render")
            .len();
        (
            best(5, iterations, || {
                std::hint::black_box(
                    runtime
                        .build_snapshot(&object, None, policy.clone(), window, cx)
                        .expect("render"),
                );
            }),
            nodes,
        )
    })
}

pub(crate) fn materialize_ms(m: &mut Mounted, iterations: usize) -> f64 {
    let (runtime, view) = (m.runtime.clone(), m.view.clone());
    let mut out = 0.0;
    m.context.draw(
        gpui::Point::default(),
        gpui::size(gpui::px(268.), gpui::px(900.)),
        |window, cx| {
            let snapshot = view.read(cx).snapshot().expect("snapshot").clone();
            out = best(5, iterations, || {
                std::hint::black_box(materialize(&runtime, &snapshot, window, cx));
            });
            gpui::div().into_any_element()
        },
    );
    out
}

/// A frame of a view whose snapshot is still good: what each wheel event over a mod pays.
pub(crate) fn frame_ms(m: &mut Mounted, iterations: usize) -> f64 {
    let view = m.view.clone();
    let before = m.runtime.read_metrics().script_renders();
    let ms = best(5, iterations, || draw(&mut m.context, &view));
    assert_eq!(
        m.runtime.read_metrics().script_renders(),
        before,
        "a clean frame entered the VM"
    );
    ms
}

#[gpui::test]
#[ignore = "a measurement; run in release with --nocapture"]
fn fork_mod_cost_sidebar_by_size(cx: &mut TestAppContext) {
    println!(
        "\n{:>7} | {:>6} | {:>14} | {:>14} | {:>14}",
        "agents", "nodes", "script render", "materialize", "clean frame"
    );
    // FORK_MOD_COST_SIZES: other sizes, comma-separated.
    let sizes: Vec<usize> = std::env::var("FORK_MOD_COST_SIZES").ok().map_or_else(
        || vec![31, 100, 300],
        |v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect(),
    );
    for n in sizes {
        FIXTURE.with_borrow_mut(|f| *f = fixture(n));
        SHARED.with_borrow_mut(|s| {
            s.clear();
            s.insert("astrolabe.sessions".into(), sessions(8));
        });
        let mut m = mount(cx, "astrolabe-agents");
        let iterations = if n > 100 { 10 } else { 30 };
        let before = m.runtime.read_metrics();
        let (script, nodes) = script_ms(&mut m, iterations);
        let d = m.runtime.read_metrics().since(&before);
        println!(
            "        host calls {:.3} ms of {:.3} ms a render (mean)",
            d.mean_native().as_secs_f64() * 1e3,
            d.mean_script_render().as_secs_f64() * 1e3
        );
        let mat = materialize_ms(&mut m, iterations);
        let frame = frame_ms(&mut m, iterations);
        let over = if script > 50.0 {
            "  over the app's 50 ms render budget"
        } else {
            ""
        };
        println!(
            "{n:>7} | {nodes:>6} | {script:>11.3} ms | {mat:>11.3} ms | {frame:>11.3} ms{over}"
        );
    }
}

/// For a profiler: `FORK_MOD_COST_N` agents, a few script renders and materializes.
#[gpui::test]
#[ignore = "for valgrind --tool=callgrind"]
fn fork_mod_cost_profile(cx: &mut TestAppContext) {
    let n = std::env::var("FORK_MOD_COST_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(31);
    FIXTURE.with_borrow_mut(|f| *f = fixture(n));
    SHARED.with_borrow_mut(|s| {
        s.clear();
        s.insert("astrolabe.sessions".into(), sessions(8));
    });
    let mut m = mount(cx, "astrolabe-agents");
    let cpu = || {
        let stat = std::fs::read_to_string("/proc/thread-self/stat").unwrap_or_default();
        let f: Vec<&str> = stat
            .rsplit(')')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        (
            f.get(11).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0),
            f.get(12).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0),
        )
    };
    let iterations: usize = std::env::var("FORK_MOD_COST_ITER")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    let (u0, s0) = cpu();
    let t = Instant::now();
    let (ms, _) = script_ms(&mut m, iterations);
    let (u1, s1) = cpu();
    println!(
        "script best {ms:.3} ms; {} renders wall {:.0} ms, user {} ms, sys {} ms",
        5 * iterations + 1,
        t.elapsed().as_secs_f64() * 1e3,
        (u1 - u0) * 10,
        (s1 - s0) * 10
    );
    CALLS.with_borrow_mut(|c| c.clear());
    script_ms(&mut m, 1);
    println!(
        "host calls in 6 renders: {:?}",
        CALLS.with_borrow(|c| c.clone())
    );
    materialize_ms(&mut m, 10);
}

/// The theme without the look's colors: rows draw program icons, chips and their details.
fn plain(mut theme: Value) -> Value {
    for k in ["hue1", "hue2", "hue3", "needs", "needs_fill", "needs_ink"] {
        theme.as_object_mut().unwrap().remove(k);
    }
    theme
}

/// `n` agents (as [`fixture`]) with most of what a real account has: tabs two agents share,
/// helpers with and without a pane, strays and a loop, labels, reasons, a machine, twin project
/// names, a crashed row, chats, picks, held tabs, an update, outside agents and spaceless projects.
/// Shared values go into [`SHARED`]. Nothing reads the clock: a time is far past or far future.
fn rich(n: usize) -> Value {
    let mut f = fixture(n);
    let program = f["agents"][0]["program"].clone();
    let reasons = [
        json!("permission"),
        json!("question"),
        json!("auth"),
        json!("error"),
        json!("attention"),
        Value::Null,
    ];
    let spaces_n = f["spaces"].as_array().unwrap().len();
    // Two projects named alike (each row then names its folder), and one on another machine.
    f["spaces"][1]["name"] = json!("twin");
    f["spaces"][1]["folder"] = json!("/h/src/twin-a");
    f["spaces"][2]["name"] = json!("twin");
    f["spaces"][2]["folder"] = json!("/h/work/twin-b");
    f["spaces"][spaces_n - 1]["machine"] = json!("vps");
    for i in 0..n {
        let a = &mut f["agents"][i];
        if i % 6 == 1 {
            a["status"] = json!("blocked");
            a["reason"] = reasons[(i / 6) % reasons.len()].clone();
            if a["reason"] == json!("attention") {
                a["attention"] = json!("Wants to know \u{200b}which branch");
            }
        }
        if i % 10 == 9 {
            a["status"] = json!("working");
            a["stalled"] = json!(true);
        }
        if i % 12 == 8 {
            a["dismissed"] = json!(true);
        }
        if i == 3 {
            a["pane_name"] = json!("api pane");
        }
        if i == 7 {
            a["since"] = json!(4_000_000_000_000_i64); // breathes: its change is in the future
            a["status"] = json!("blocked");
            a["reason"] = json!("permission");
        }
        let st = a["status"].clone();
        f["terminals"][i]["status"] = st.clone();
        f["panes"][i]["status"] = st;
        let labels = &mut f["terminals"][i]["labels"];
        if i % 5 == 2 {
            labels["astrolabe.session"] = json!(format!("sess_{i:04}"));
        }
        if i % 6 == 3 {
            labels["agent-title"] = json!(format!("Title from label {i}"));
        }
        if i % 4 == 1 {
            labels["task"] = json!(format!("Do task {i}, then the next"));
        }
        if i % 10 == 7 {
            labels["project"] = json!("proj-label");
        }
        if i % 8 == 6 {
            f["terminals"][i]["name"] = json!(format!("named-{i}"));
        }
    }
    // A tab named like its program, kept so by name-sync.
    f["spaces"][1]["tabs"][1]["name"] = json!("Claude Code");
    // Tabs two or three agents share: of every nine agents, the fifth and sixth join the fourth's tab.
    for i in (0..n).filter(|i| i % 9 == 4 || i % 9 == 5) {
        let into = (i - (i % 9 - 3)) as usize; // 4 and 5 join 3
        if into / 5 != i / 5 {
            continue;
        }
        let tab = format!("t{into}");
        f["agents"][i]["tab"] = json!(tab);
        f["agents"][i]["tab_index"] = f["agents"][into]["tab_index"].clone();
        f["agents"][i]["tab_name"] = f["agents"][into]["tab_name"].clone();
        f["terminals"][i]["tab"] = json!(tab);
        f["panes"][i]["tab"] = json!(tab);
        let gone = format!("t{i}");
        f["spaces"][i / 5]["tabs"]
            .as_array_mut()
            .unwrap()
            .retain(|t| t["id"] != json!(gone));
    }
    // Kept sub-agents: listed agents whose terminal hangs under the agent before them.
    for i in (0..n.saturating_sub(1)).filter(|i| i % 13 == 1) {
        if (i + 1) / 5 == i / 5 {
            f["terminals"][i + 1]["parent"] = json!(format!("a{i}"));
        }
    }
    // A label moves one under another.
    if n > 17 {
        f["terminals"][17]["labels"]["under"] = json!("a15");
    }
    // Helpers with no pane, some with helpers of their own.
    let helper = |address: String, parent: &str, status: &str, name: &str| json!({ "address": address, "terminal": address, "pane": null, "tab": null, "space": null, "state": "live", "parent": parent, "title": name, "name": name, "cwd": "/h", "app": "claude-code", "program": program, "status": status, "selection": null, "labels": {} });
    let kid_status = ["blocked", "working", "idle", "error", "done"];
    let terminals = f["terminals"].as_array_mut().unwrap();
    for i in (0..n).filter(|i| i % 7 == 0) {
        terminals.push(helper(
            format!("h{i}"),
            &format!("a{i}"),
            kid_status[(i / 7) % kid_status.len()],
            &format!("helper {i}"),
        ));
        if i % 14 == 0 {
            terminals.push(helper(
                format!("h{i}x"),
                &format!("h{i}"),
                "blocked",
                &format!("helper of helper {i}"),
            ));
        }
    }
    // Strays whose parent is gone, and a loop.
    terminals.push(helper("orph1".into(), "gone", "blocked", "orphan"));
    terminals.push(helper(
        "orph2".into(),
        "orph1",
        "working",
        "orphan's helper",
    ));
    terminals.push(helper("loopA".into(), "loopB", "working", "loop a"));
    terminals.push(helper("loopB".into(), "loopA", "idle", "loop b"));
    // An agent on another machine.
    let last = n - 1;
    for list in ["agents", "terminals", "panes"] {
        let key = if list == "panes" {
            "terminal"
        } else {
            "address"
        };
        f[list][last][key] = json!(format!("vps/a{last}"));
        if list == "terminals" {
            f[list][last]["terminal"] = json!(format!("vps/a{last}"));
        }
    }
    // An agent in a space no machine lists yet, and one in a tab its space doesn't list.
    let mut ghost = f["agents"][1].clone();
    ghost["address"] = json!("ghost");
    ghost["pane"] = json!("pghost");
    ghost["space"] = json!("sX");
    ghost["tab"] = json!("tX");
    ghost["tab_name"] = json!("ghost tab");
    ghost["focused"] = json!(false);
    ghost["seq"] = json!(n);
    let mut lost = ghost.clone();
    lost["address"] = json!("lost");
    lost["pane"] = json!("plost");
    lost["space"] = json!("s3");
    lost["tab"] = json!("tY");
    lost["status"] = json!("done");
    f["agents"].as_array_mut().unwrap().extend([ghost, lost]);
    // A crashed agent's pane (astrolabe.trouble names it) and an open Chat pane.
    let panes = f["panes"].as_array_mut().unwrap();
    panes.push(json!({ "pane": "pc", "terminal": "ac", "tab": "t10", "title": "", "name": null, "cwd": "/h", "branch": null, "status": "idle", "app": "claude-code", "program": program, "focused": false, "zoomed": false, "movable": false, "scroll": null, "program_background": null }));
    panes.push(json!({ "pane": "pchat", "terminal": null, "tab": "t11", "mod": "astrolabe-session", "session": "sess_0001", "title": "Chat", "name": null, "cwd": null, "branch": null, "status": null, "app": null, "program": null, "focused": false, "zoomed": false, "movable": true, "scroll": null, "program_background": null }));
    f["keys"] = json!([{ "section": "global", "action": "app.palette", "keys": "cmd-shift-p" }]);
    f["layoutOptions"] = json!({ "update_line": true });
    let mut chats = sessions(8);
    chats[3]["mode"] = json!("terminal");
    chats[5]["state"] = json!("blocked");
    SHARED.with_borrow_mut(|s| {
        s.clear();
        s.insert("astrolabe.sessions".into(), chats);
        s.insert("astrolabe.trouble".into(), json!({ "crashed": { "ac": { "pane": "pc", "terminal": "ac", "space": "s2", "tab": "t10", "app": "claude-code", "program": "Claude Code", "name": "crashed one", "at": 1 } }, "offline": ["vps"] }));
        s.insert("astrolabe.picked".into(), json!(["t1", "t3", "t25"]));
        s.insert("astrolabe.steps".into(), json!({ "a1": [{ "name": "one", "state": "done" }, { "name": "two", "state": "now" }, { "name": "three", "state": "todo" }] }));
        s.insert("name-sync.kept".into(), json!(["t6"]));
        s.insert("fork.held".into(), json!({ "count": 2, "agents": 1 }));
        s.insert("fork.updated".into(), json!({ "version": "1.2.3" }));
        s.insert("fork.outside-agents".into(), json!([{ "id": "o1", "status": "blocked", "reason": "permission", "name": "Outside one", "app": "Codex", "since": 1 }, { "id": "o2", "status": "working", "name": "Outside two", "app": "Codex", "since": 1 }]));
        s.insert("astrolabe.projects".into(), json!({ "projects": [{ "name": "spaceless", "openable": true, "folder": "/h/src/spaceless" }, { "name": "project-1", "openable": true, "folder": "/h/src/project-1" }] }));
        s.insert("agents.cacheTtlMin".into(), json!(5));
    });
    f
}

/// One case of [`fork_mod_cost_sidebar_tree`]: its name, the fixture, and the mod's localStorage.
fn tree_cases() -> Vec<(String, Box<dyn Fn() -> Value>, Value)> {
    let base = |n: usize| {
        move || {
            SHARED.with_borrow_mut(|s| {
                s.clear();
                s.insert("astrolabe.sessions".into(), sessions(8));
            });
            fixture(n)
        }
    };
    let plain_of = |mut f: Value| {
        f["theme"] = plain(f["theme"].clone());
        f
    };
    let state = json!({ "view": "state" });
    let mut out: Vec<(String, Box<dyn Fn() -> Value>, Value)> = vec![];
    for n in [31, 100, 300] {
        out.push((format!("bench-{n}"), Box::new(base(n)), json!({})));
        out.push((
            format!("bench-{n}-plain-state"),
            Box::new(move || plain_of(base(n)())),
            state.clone(),
        ));
    }
    let folds = json!({ "folded": "[\"s4\"]", "tabsFolded": "[\"t21\"]" });
    out.push(("rich-look".into(), Box::new(|| rich(60)), folds.clone()));
    out.push((
        "rich-look-state".into(),
        Box::new(|| rich(60)),
        json!({ "view": "state", "tabsOpen": "[\"t12\"]", "runsFolded": "[\"stale\"]" }),
    ));
    out.push((
        "rich-plain".into(),
        Box::new(move || plain_of(rich(60))),
        folds,
    ));
    out.push((
        "rich-plain-state".into(),
        Box::new(move || plain_of(rich(60))),
        json!({ "view": "state", "tabsOpen": "[\"t30\"]" }),
    ));
    out.push((
        "rich-macos-letters".into(),
        Box::new(|| {
            let mut f = rich(60);
            f["window"]["platform"] = json!("macos");
            f["layoutOptions"]["space_marks"] = json!("letter");
            SHARED.with_borrow_mut(|s| s.insert("a11y.reduceMotion".into(), json!(true)));
            f
        }),
        json!({}),
    ));
    out.push((
        "rich-rail".into(),
        Box::new(|| {
            let mut f = rich(60);
            f["layout"]["children"][0]["size"]["px"] = json!(44);
            f
        }),
        json!({}),
    ));
    out
}

#[gpui::test]
#[ignore = "writes files; set FORK_MOD_COST_DUMP to a folder"]
fn fork_mod_cost_sidebar_tree(cx: &mut TestAppContext) {
    let dir = PathBuf::from(std::env::var("FORK_MOD_COST_DUMP").expect("FORK_MOD_COST_DUMP"));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, make, local) in tree_cases() {
        WRITES.with_borrow_mut(Vec::clear);
        let fixture = make();
        FIXTURE.with_borrow_mut(|f| *f = fixture);
        let mut m = mount_with(cx, "astrolabe-agents", &local);
        let (runtime, view) = (m.runtime.clone(), m.view.clone());
        let tree = m.context.update(|window, cx| {
            let object = view.read(cx).object().clone();
            let policy = view.read(cx).policy();
            runtime
                .build_snapshot(&object, None, policy, window, cx)
                .expect("render")
                .debug_tree()
        });
        let writes = WRITES.with_borrow(|w| w.join("\n"));
        std::fs::write(
            dir.join(format!("{name}.txt")),
            format!("{tree}\n--- writes\n{writes}\n"),
        )
        .unwrap();
        println!("{name}: {} lines", tree.lines().count());
    }
}
