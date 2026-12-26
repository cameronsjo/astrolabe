// FORK(toasts): window tests for the hung toast stack (`fork_toasts.rs`),
// included in `window::tests`.

#[test]
fn a_toast_at_the_top_center_takes_its_click() {
    in_own_process("top_toast_click");
}

#[gpui::test]
fn top_toast_click(cx: &mut gpui::TestAppContext) {
    use serde_json::json;
    if !running_alone("top_toast_click") {
        return;
    }
    let fixture = r#"import { View, div } from "gpui-kit";
import { closeOverlay, props } from "herdr";
export default class Fixture extends View {
  render() {
    return div().id("fixture").size_full().on_click(() => closeOverlay(props().overlay));
  }
}
"#;
    // No toast_position option: the default, top center. No panes: the strip is the window.
    let layout = json!({ "id": "root", "type": "row", "toast": "layer-fixture", "children": [] });
    let (view, cx) = open_window(cx, "layer-fixture", fixture, layout);
    let (top, corner) = cx.update(|window, _| {
        let viewport = window.viewport_size();
        (
            gpui::point(viewport.width / 2.0, crate::settings::z(16.0 + 30.0)),
            gpui::point(viewport.width - gpui::px(100.0), viewport.height - gpui::px(64.0)),
        )
    });
    view.update_in(cx, |this, window, cx| {
        this.open_overlay("toast".into(), json!({ "kind": "toast", "notification": { "title": "Saved" } }), window, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
    });
    let open = |view: &gpui::Entity<super::AppWindow>, cx: &mut gpui::VisualTestContext| view.read_with(cx, |this, _| this.overlays.iter().any(|o| o.id == "toast"));
    cx.simulate_click(corner, gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(open(&view, cx), "nothing in the corner now");
    // An open palette sits there too, and a toast that comes while it is open isn't drawn over it: both
    // are back once that closes.
    view.update_in(cx, |this, window, cx| {
        this.open_overlay("palette".into(), json!({ "mod": "layer-fixture", "kind": "popup", "at": "top", "width": 620, "height": 200 }), window, cx);
        this.open_overlay("late".into(), json!({ "kind": "toast", "notification": { "title": "Later" } }), window, cx);
    });
    cx.run_until_parked();
    // Its time runs out behind the palette: it stays, with time to be read.
    view.update_in(cx, |this, window, cx| {
        let now = std::time::Instant::now();
        this.overlays.iter_mut().filter(|o| o.id == "late").for_each(|o| o.expires = Some(now));
        this.poll(window, cx);
        assert!(this.overlays.iter().find(|o| o.id == "late").expect("still there").expires >= Some(now + std::time::Duration::from_secs(4)));
    });
    cx.simulate_mouse_move(top, None, gpui::Modifiers::default());
    cx.simulate_click(top, gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(open(&view, cx) && view.read_with(cx, |this, _| this.overlays.iter().any(|o| o.id == "late")), "the palette took the click");
    assert!(!view.read_with(cx, |this, _| this.overlays.iter().any(|o| o.id == "palette")), "and closed on it");
    // With the palette gone its time counts again.
    view.update_in(cx, |this, window, cx| {
        let now = std::time::Instant::now();
        this.overlays.iter_mut().filter(|o| o.id == "late").for_each(|o| o.expires = Some(now));
        this.poll(window, cx);
        assert!(!this.overlays.iter().any(|o| o.id == "late"), "timed out");
    });
    cx.run_until_parked();
    cx.simulate_mouse_move(top, None, gpui::Modifiers::default());
    cx.simulate_click(top, gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(!open(&view, cx), "the click at the top center reached the toast");
}

// FORK(agent-toasts): an agent's next alert replaces its toast (`fork_agent_toasts.rs`).
#[test]
fn an_agent_keeps_one_toast() {
    in_own_process("one_agent_toast");
}

#[gpui::test]
fn one_agent_toast(cx: &mut gpui::TestAppContext) {
    use serde_json::json;
    if !running_alone("one_agent_toast") {
        return;
    }
    let fixture = r#"import { View, div } from "gpui-kit";
export default class Fixture extends View {
  render() { return div().size_full(); }
}
"#;
    let layout = json!({ "id": "root", "type": "row", "toast": "layer-fixture", "children": [] });
    let (view, cx) = open_window(cx, "layer-fixture", fixture, layout);
    view.update_in(cx, |this, window, cx| {
        this.open_agent_toast("t1", crate::model::Alert::Blocked, json!({ "title": "claude needs you" }), window, cx);
        this.open_agent_toast("t1", crate::model::Alert::Done, json!({ "title": "claude finished" }), window, cx);
        this.open_agent_toast("t2", crate::model::Alert::Blocked, json!({ "title": "codex needs you" }), window, cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        let agent = |home: &str| this.overlays.iter().filter(|o| o.id == super::fork_agent_toasts::agent_toast_id(home)).count();
        assert_eq!(agent("t1"), 1, "the second alert replaced the first");
        assert_eq!(agent("t2"), 1, "another agent has its own toast");
        let slot = format!("overlay:{}", super::fork_agent_toasts::agent_toast_id("t1"));
        let props = &this.copies[&slot].inst.props;
        assert_eq!(props["title"], "An agent finished", "the newest alert shows, named by the window (no tab, no name here)");
        assert_eq!((props["kind"].as_str(), props["verb"].as_str()), (Some("finished"), Some("Go to")), "the card's kind and button");
        assert_eq!(props["timeout"], 3000, "a finished toast stays 3 s");
    });
}

// FORK(harness-alerts): a program's own notice folds into its agent's toast.
#[test]
fn a_program_notice_folds_into_the_agent_toast() {
    in_own_process("harness_notice_toast");
}

#[gpui::test]
fn harness_notice_toast(cx: &mut gpui::TestAppContext) {
    use serde_json::json;
    if !running_alone("harness_notice_toast") {
        return;
    }
    let fixture = r#"import { View, div } from "gpui-kit";
export default class Fixture extends View {
  render() { return div().size_full(); }
}
"#;
    let layout = json!({ "id": "root", "type": "row", "toast": "layer-fixture", "children": [] });
    let (view, cx) = open_window(cx, "layer-fixture", fixture, layout);
    let note = |body: &str| crate::vt::HarnessNote { title: String::new(), body: body.into() };
    let body = |view: &gpui::Entity<super::AppWindow>, cx: &mut gpui::VisualTestContext| {
        view.read_with(cx, |this, _| {
            let id = super::fork_agent_toasts::agent_toast_id("t1");
            assert_eq!(this.overlays.iter().filter(|o| o.id == id).count(), 1, "one toast for the agent");
            this.copies[&format!("overlay:{id}")].inst.props["body"].clone()
        })
    };
    view.update_in(cx, |this, window, cx| {
        this.listed_once = true;
        this.live.insert("t1".into(), json!({ "address": "t1", "report": { "app": "claude" } }));
        this.live.insert("shell".into(), json!({ "address": "shell", "report": {} }));
        crate::fork::harness_alerts::push("shell", vec![note("A plain shell's notice")]);
        crate::fork::harness_alerts::push("t1", vec![note("an older notice"), note("Claude needs your permission")]);
        this.fork_harness_tick(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(body(&view, cx), json!("Claude needs your permission"), "a notice alone opens the agent's toast, with the latest notice");
    view.read_with(cx, |this, _| {
        assert!(!this.overlays.iter().any(|o| o.id == super::fork_agent_toasts::agent_toast_id("shell")), "a terminal that isn't an agent gets no toast");
    });
    view.update_in(cx, |this, window, cx| {
        this.open_agent_toast("t1", crate::model::Alert::Blocked, json!({ "title": "claude needs you", "body": "alpha / build", "level": "error" }), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(body(&view, cx), json!("Claude needs your permission · alpha / build"), "the app's alert keeps the notice");
    view.update_in(cx, |this, window, cx| {
        crate::fork::harness_alerts::push("t1", vec![note("Allow Bash?")]);
        this.fork_harness_tick(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(body(&view, cx), json!("Allow Bash? · alpha / build"), "a newer notice takes the line; the place stays");
    view.read_with(cx, |this, _| {
        let props = &this.copies[&format!("overlay:{}", super::fork_agent_toasts::agent_toast_id("t1"))].inst.props;
        assert_eq!(props["title"], "An agent needs you", "the card stays the app's alert");
        assert_eq!(props["source"], "claude", "the program as a chip, from the live report");
        assert_eq!(props["timeout"], 8000, "a notice gets the needs-you time");
    });
    view.update_in(cx, |this, window, cx| {
        this.open_agent_toast("t1", crate::model::Alert::Done, json!({ "title": "claude finished", "body": "alpha / build" }), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(body(&view, cx), json!("alpha / build"), "finishing drops the old notice");
    view.update_in(cx, |this, window, cx| {
        crate::fork::harness_alerts::push("t1", vec![note("Waiting for your input")]);
        this.fork_harness_tick(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(body(&view, cx), json!("Waiting for your input · alpha / build"));
    view.read_with(cx, |this, _| {
        let props = &this.copies[&format!("overlay:{}", super::fork_agent_toasts::agent_toast_id("t1"))].inst.props;
        assert_eq!(props["timeout"], 8000, "a notice on a finished toast gets the needs-you time, not its 3 s");
        assert_eq!(props["title"], "An agent needs you", "and no longer says finished");
    });
}

// FORK(toast-max): the oldest toasts make room, and a crowded-out "needs you"
// is counted while something under that agent still needs you.
#[test]
fn the_stack_keeps_at_most_the_cap() {
    in_own_process("toast_cap");
}

#[gpui::test]
fn toast_cap(cx: &mut gpui::TestAppContext) {
    use serde_json::json;
    if !running_alone("toast_cap") {
        return;
    }
    let fixture = r#"import { View, div } from "gpui-kit";
export default class Fixture extends View {
  render() { return div().size_full(); }
}
"#;
    let mut layout = json!({ "id": "root", "type": "row", "toast": "layer-fixture", "children": [] });
    layout["options"] = super::fork_toasts::max_option("1");
    let (view, cx) = open_window(cx, "layer-fixture", fixture, layout);
    view.update_in(cx, |this, window, cx| {
        // t1 waits through its sub-agent t1a; the top agent itself works.
        this.live.insert("t1".into(), json!({ "address": "t1", "report": { "app": "claude" } }));
        this.live.insert("t1a".into(), json!({ "address": "t1a", "parent": "t1", "report": { "app": "claude" } }));
        this.model.set_word("t1", Some("working".into()), None, false);
        this.model.set_word("t1a", Some("blocked".into()), None, false);
        // FORK(astrolabe-actions): a notice with its own button stays up and takes no place.
        this.open_overlay("undo".into(), json!({ "kind": "toast", "notification": { "title": "Removed lab", "verb": "Undo" } }), window, cx);
        this.open_agent_toast("t1", crate::model::Alert::Blocked, json!({ "title": "claude needs you", "level": "error" }), window, cx);
        this.open_agent_toast("t2", crate::model::Alert::Done, json!({ "title": "codex finished" }), window, cx);
    });
    cx.run_until_parked();
    view.update_in(cx, |this, _, cx| {
        let ids: Vec<_> = this.overlays.iter().filter(|o| o.kind == super::OverlayKind::Toast).map(|o| o.id.clone()).collect();
        assert_eq!(ids, vec!["undo".to_owned(), super::fork_agent_toasts::agent_toast_id("t2")], "the newest stays, the oldest agent card made room, the one with a button stays");
        assert_eq!(this.crowded_count(cx), 1, "t1 still needs you through its sub-agent");
        this.model.set_word("t1a", Some("idle".into()), None, false);
        assert_eq!(this.crowded_count(cx), 0, "nothing under t1 needs you now");
    });
}

// FORK(toast-on-finish): with the switch off, a finish opens nothing and
// clears the agent's "needs you" card once nothing under it waits.
#[test]
fn a_finish_can_skip_its_toast() {
    in_own_process("finish_toast_off");
}

#[gpui::test]
fn finish_toast_off(cx: &mut gpui::TestAppContext) {
    use serde_json::json;
    if !running_alone("finish_toast_off") {
        return;
    }
    let fixture = r#"import { View, div } from "gpui-kit";
export default class Fixture extends View {
  render() { return div().size_full(); }
}
"#;
    let mut layout = json!({ "id": "root", "type": "row", "toast": "layer-fixture", "children": [] });
    layout["options"] = json!({ "toast_on_finish": { "kind": "switch", "label": "Toast when an agent finishes", "default": false } });
    let (view, cx) = open_window(cx, "layer-fixture", fixture, layout);
    let up = |view: &gpui::Entity<super::AppWindow>, cx: &mut gpui::VisualTestContext, home: &str| {
        view.read_with(cx, |this, _| this.overlays.iter().any(|o| o.id == super::fork_agent_toasts::agent_toast_id(home)))
    };
    view.update_in(cx, |this, window, cx| {
        this.open_agent_toast("t2", crate::model::Alert::Done, json!({ "title": "codex finished" }), window, cx);
    });
    cx.run_until_parked();
    assert!(!up(&view, cx, "t2"), "no card for a finish");
    view.update_in(cx, |this, window, cx| {
        // t1 waits; its sub-agent t1a finishes.
        this.live.insert("t1".into(), json!({ "address": "t1", "report": { "app": "claude" } }));
        this.live.insert("t1a".into(), json!({ "address": "t1a", "parent": "t1", "report": { "app": "claude" } }));
        this.model.set_word("t1", Some("blocked".into()), None, false);
        this.open_agent_toast("t1", crate::model::Alert::Blocked, json!({ "title": "claude needs you", "level": "error" }), window, cx);
        this.model.set_word("t1a", Some("done".into()), None, false);
        this.open_agent_toast("t1", crate::model::Alert::Done, json!({ "title": "claude finished" }), window, cx);
    });
    cx.run_until_parked();
    assert!(up(&view, cx, "t1"), "the top agent still needs you: its card stays");
    view.update_in(cx, |this, window, cx| {
        this.model.set_word("t1", Some("done".into()), None, false);
        this.open_agent_toast("t1", crate::model::Alert::Done, json!({ "title": "claude finished" }), window, cx);
    });
    cx.run_until_parked();
    assert!(!up(&view, cx, "t1"), "the top agent finished: its card goes, none opens");
}
