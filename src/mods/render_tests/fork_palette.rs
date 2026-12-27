//! FORK(palette): the palette's direction families and the `pick-direction`
//! chooser (`defaults/frame/palette/fork.js`, cameronsjo/herdr-app#12), drawn
//! by the shipped mods against upstream's populated fixture.

use super::*;

#[gpui::test]
fn an_empty_palette_shows_one_row_per_direction_family(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let staged = Staged::new();
    let tree = describe(
        cx,
        &staged,
        "frame/palette",
        true,
        props(),
        updates("current", "current"),
        None,
    )
    .unwrap();
    assert!(tree.contains("Split pane…"), "{tree}");
    assert!(!tree.contains("Split right"), "{tree}");
    let typed = describe(
        cx,
        &staged,
        "frame/palette",
        true,
        props(),
        updates("current", "current"),
        Some("this.query = \"split right\";"),
    )
    .unwrap();
    // Typed, each direction is its own row again (its title split by the match highlight).
    assert!(
        typed.contains("\"Split\"") && !typed.contains("Split pane"),
        "{typed}"
    );
}

#[gpui::test]
fn the_chooser_draws_a_tile_per_direction_with_its_key(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let staged = Staged::new();
    let mut p = props();
    p.as_object_mut().unwrap().extend(
        json!({"command":"pane.split","title":"Split pane","dirs":["right","down"]})
            .as_object()
            .unwrap()
            .clone(),
    );
    let tree = describe(
        cx,
        &staged,
        "mods/pick-direction",
        true,
        p,
        updates("current", "current"),
        None,
    )
    .unwrap();
    for want in ["Split pane", "dir-right", "dir-down", "ctrl-shift-o"] {
        assert!(tree.contains(want), "missing {want:?}: {tree}");
    }
    assert!(!tree.contains("dir-left"), "{tree}");
}

/// FORK(palette-tidy): on the astrolabe layout the palette opens on short groups, and a
/// category draws its own commands. The real engine runs tidy.js's drawing here.
#[gpui::test]
fn the_astrolabe_palette_opens_on_short_groups(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let draw = |cx: &mut TestAppContext, setup: &str| {
        let setup = format!("setShared('layout', 'astrolabe'); {setup}");
        super::fork_needs_you::draw_with(cx, "frame/palette", props(), 268, &setup, |_| {}).0
    };
    let home = draw(cx, "");
    for want in ["\"Browse\"", "Tabs, panes and spaces", "Browser and terminal", "Layouts and themes"] {
        assert!(home.contains(want), "missing {want:?}: {home}");
    }
    assert!(!home.contains("Split pane…"), "{home}");
    let look = draw(cx, "this.cat = 'look';");
    assert!(look.contains("\"Theme\"") && look.contains("Duplicate layout"), "{look}");
    let typed = draw(cx, "this.query = 'build';");
    assert!(typed.contains("\"Go to\""), "{typed}");
}

/// FORK(palette-chats): Tab reaches the palette while its search field has the keyboard. Unbound, the
/// field lets it go and the window moves the keyboard to the next input, so only a real key proves it.
#[gpui::test]
fn tab_in_the_palette_lists_a_projects_chats_and_return_starts_one(cx: &mut TestAppContext) {
    use gpui::VisualTestContext;

    cx.update(herdr_shell::init);
    let staged = Staged::new();
    let calls = Rc::new(RefCell::new(Calls::default()));
    let project = json!({"startable":true,"name":"app","harness":"claude","mode":"manual","model":null,"folder":"/fixture/app","machine":null,"grant":"480b29dd"});
    calls.borrow_mut().shared.extend([
        ("layout".to_owned(), json!("astrolabe")),
        ("astrolabe.projects".to_owned(), json!({ "projects": [project] })),
        ("astrolabe.acp_presets".to_owned(), json!({ "installed": ["agy", "gemini"] })),
    ]);
    let policy = Policy::new()
        .with_storage_path(staged.0.join("store.json"))
        .with_capabilities(Capabilities::new().storage(true).read_roots([staged.0.clone()]))
        .with_host_module(module(fixture(true, props(), updates("current", "current")), calls.clone()))
        .unwrap();
    std::fs::write(staged.0.join("main.js"), "export { default } from './frame/palette/main.js';").unwrap();
    let runtime = ShellRuntime::new_isolated_with_components(crate::browser::element::components()).unwrap();
    herdr_shell::policy::set_default(policy);
    let window = cx.add_window(|window, cx| RootedView(runtime.try_load(&staged.0, window, cx).unwrap()));
    let view = window
        .read_with(cx, |root, cx| root.0.read(cx).content().clone().downcast::<herdr_shell::ScriptView>().ok().unwrap())
        .unwrap();
    let mut context = VisualTestContext::from_window(window.into(), cx);
    let settle = |context: &mut VisualTestContext| {
        for _ in 0..3 {
            context.executor().advance_clock(std::time::Duration::from_millis(400));
            context.run_until_parked();
            context.update(|window, cx| window.draw(cx).clear(cx));
        }
        view.read_with(context, |view, _| view.snapshot().map(herdr_shell::RenderSnapshot::debug_tree).unwrap_or_default())
    };
    settle(&mut context);
    context.simulate_input("app");
    let tree = settle(&mut context);
    assert!(tree.contains("chat with…"), "{tree}");
    context.simulate_keystrokes("tab");
    let tree = settle(&mut context);
    for want in ["Chat in app", "Antigravity", "Gemini", "Not installed: Claude for Study, Pi for Study, OpenCode, Codex for Study"] {
        assert!(tree.contains(want), "missing {want:?}: {tree}");
    }
    // Backspace goes back to what was typed.
    context.simulate_keystrokes("backspace");
    let tree = settle(&mut context);
    assert!(tree.contains("chat with…") && !tree.contains("Antigravity"), "{tree}");
    // The field still has the keyboard.
    context.simulate_keystrokes("tab");
    settle(&mut context);
    context.simulate_input("gem");
    settle(&mut context);
    context.simulate_keystrokes("enter");
    settle(&mut context);
    let start = json!(["session.start", { "harness": "acp", "folder": "/fixture/app", "preset": "gemini" }]);
    assert!(calls.borrow().effects.iter().any(|(name, args)| name == "run" && json!(args) == start), "{:?}", calls.borrow().effects);
}

/// FORK(palette-chats): opened with a folder the relay doesn't allow yet, the palette asks about
/// it and draws no field (`src/window/fork_session.rs` opens it so).
#[gpui::test]
fn the_palette_asks_before_the_first_chat_in_a_folder(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let staged = Staged::new();
    let mut p = props();
    p["allow"] = json!({ "folder": "/Users/x/notes", "args": { "harness": "claude-code", "folder": "/Users/x/notes" } });
    let tree = describe(cx, &staged, "frame/palette", true, p, updates("current", "current"), None).unwrap();
    for shown in ["Allow chats in notes?", "~/notes. Agents you start here", "Allow and start", "Cancel"] {
        assert!(tree.contains(shown), "{shown}: {tree}");
    }
    assert!(!tree.contains("Search or run") && !tree.contains("Split pane"), "{tree}");
}
