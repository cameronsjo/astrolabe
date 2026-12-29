//! FORK(astrolabe-projects): the projects file's copies (`defaults/mods/astrolabe-projects/main.js`,
//! Linear CAM-2352), and the projects on Home (`astrolabe-asks/homeview.js`), which draws only what the background copy published in
//! shared `astrolabe.projects` and `astrolabe.lastSession` (CAM-2612); drawing reads no file,
//! runs no process and starts nothing.

use super::fork_needs_you::{astrolabe_layout, draw_with};
use super::*;

const LIST: &str = r#"setShared("astrolabe.projects", { path: "/fixture/app/astrolabe/projects.json", message: "projects.json, line 4, column 3: not valid JSON.", projects: [
  { position: 1, name: "app", folder: "~/app", shownFolder: "~/app", machine: null, openable: true, startable: true, exists: true, harness: "claude", harnessName: "Claude Code", model: "opus", mode: "plan", modeShown: "plan only", grant: "0123abcd", reason: null },
  { position: 2, name: "lib", folder: "~/lib", shownFolder: "~/lib", machine: null, openable: true, startable: false, exists: true, harness: "claude", harnessName: "Claude Code", model: null, mode: "bypassPermissions", modeShown: "bypassPermissions", grant: null, reason: "mode \"bypassPermissions\" is not allowed for claude (allowed: manual, plan, acceptEdits, default)" },
  { position: 3, name: "wt", folder: "~/wt", shownFolder: "~/wt", machine: null, openable: false, startable: false, exists: null, harness: "claude", harnessName: "Claude Code", model: null, mode: "manual", modeShown: "asks first", grant: null, reason: "unknown key \"worktree\". Allowed: name, folder, machine, harness, model, mode" },
  { position: 4, name: "gone", folder: "~/gone", shownFolder: "~/gone", machine: null, openable: false, startable: false, exists: false, harness: "claude", harnessName: "Claude Code", model: null, mode: "manual", modeShown: "asks first", grant: null, reason: "Folder not found" }
] });
setShared("astrolabe.lastSession", { name: "docs-pass", program: "Codex", key: "codex", folder: "/fixture/docs", at: 1765065600000 });"#;

#[gpui::test]
fn the_first_open_view_draws_each_project_from_shared_state(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let (tree, effects, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "home" }), 268, LIST, astrolabe_layout);
    // The home view (Linear CAM-2799; was screen 2, CAM-2612): the sky (mascot, no wordmark),
    // the projects heading, one card per project with its buttons, "Open another folder…",
    // and the last session with Reopen.
    for text in ["first-open-band", "sky-0", "first-open-mascot", "Projects", "app", "~/app", "Open another folder…", "New agent", "Diff", "Terminal", "line 4, column 3: not valid JSON", "docs-pass", "Codex · finished", "Reopen"] {
        assert!(tree.contains(text), "the view shows {text:?}: {tree}");
    }
    // The design's panes carry a name and a place only: no start line, no shell line.
    for gone in ["Opens a shell here", "Start: Claude Code", "from the palette", "Pick a folder and add it to projects.json", "Projects from"] {
        assert!(!tree.contains(gone), "the view no longer shows {gone:?}: {tree}");
    }
    assert!(tree.contains("unknown key"), "a refused entry shows its reason: {tree}");
    assert!(tree.contains("Folder not found"), "{tree}");
    assert!(tree.contains("home-card-1") && tree.contains("home-other") && tree.contains("first-open-reopen"), "{tree}");
    // Drawing starts nothing and moves nothing (the fixture also refuses any file read or exec).
    assert!(!effects.iter().any(|(name, args)| name == "run" && args.iter().any(|a| a.get("argv").is_some())), "{effects:?}");
}

#[gpui::test]
fn the_first_open_view_draws_with_no_published_list(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-asks", json!({ "part": "home" }), 268, "", astrolabe_layout);
    assert!(tree.contains("Open another folder…") && tree.contains("first-open-band") && !tree.contains("astrolabe."), "{tree}");
    // No session has finished here yet: no last-session line.
    assert!(!tree.contains("Reopen") && !tree.contains("first-open-last"), "{tree}");
}

#[gpui::test]
fn only_the_background_copy_waits_to_read_and_publishes_nothing_at_load(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    // At load the background copy only waits out its start: no read, exec, write or run yet.
    let (_, effects, shared) = draw_with(cx, "mods/astrolabe-projects", json!({ "background": true }), 268, "", astrolabe_layout);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(!shared.contains_key("astrolabe.projects"), "{shared:?}");
}

// FORK(astrolabe-palette): the hand-off dialog copy (`part: "handoff"`, Linear CAM-2384).
// With no terminal, or a terminal on another machine, it draws its title and says why
// it can't hand off, before any folder probe; it starts nothing and reads no commands.
// (The fixture refuses every exec, so a live local agent's probe is covered by the bun tests.)
#[gpui::test]
fn handoff_dialog_draws_with_no_props_and_no_match(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    for (props, why) in [(json!({ "part": "handoff" }), "it has closed"), (json!({ "part": "handoff", "terminal": "m5/t1" }), "it runs on another machine")] {
        let (tree, effects, _) = draw_with(cx, "mods/astrolabe-projects", props.clone(), 268, LIST, astrolabe_layout);
        assert!(tree.contains("to another agent"), "{props}: the dialog shows its title: {tree}");
        assert!(tree.contains(why), "{props}: {why}: {tree}");
        assert!(!effects.iter().any(|(name, args)| name == "run" && args.iter().any(|a| a.get("argv").is_some() || a.get("task").is_some())), "{props}: {effects:?}");
        assert!(!effects.iter().any(|(name, _)| name == "nextCommand"), "{props}: {effects:?}");
    }
}
