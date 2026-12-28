//! FORK(astrolabe-actions): runs `pane.stop` (⌘. on macOS), which stops what the
//! focused pane is doing. A mod gets `stop:<ms>` from `nextCommand()`, and its
//! `actions.js` ends whatever shows a Stop button; a Chat presses its own Stop.
//! A terminal is left alone: Ctrl+C is its Stop.
//!
//! Also hands Tab and Shift-Tab to a pane built on `actions.js`, which moves a ring over its buttons.

use super::*;

impl AppWindow {
    pub(super) fn fork_stop(&mut self, person: bool, window: &mut Window, cx: &mut Context<Self>) {
        // It acts on what the person is looking at, and a Chat's Stop denies what its agent asked for.
        if !person {
            return self.fail("pane.stop: only the person can press it");
        }
        // The review modal is no overlay. It covers every Stop button.
        if crate::fork::astrolabe_modal::open_in(window.window_handle().window_id()) {
            return;
        }
        let Some(copy) = self.stop_target(window, cx).and_then(|slot| self.copies.get(&slot)) else { return };
        if copy.inst.name == "astrolabe-session" {
            if let Some(session) = copy.inst.props.get("session").and_then(Value::as_str).map(|s| s.trim().to_owned()) {
                crate::fork::astrolabe_session::press_stop(window.window_handle().window_id(), &session, window, cx);
            }
            return;
        }
        send_key(copy.id, "stop");
    }

    /// Tab goes to the pane before any key binding sees it: a pane's own root would move the keyboard
    /// to the next input anywhere in the window.
    pub(super) fn fork_tab_keys(&self, window: &Window, cx: &mut Context<Self>) {
        let (this, home) = (cx.weak_entity(), window.window_handle());
        cx.intercept_keystrokes(move |event, window, cx| {
            let key = &event.keystroke;
            let mut others = key.modifiers;
            others.shift = false;
            if key.key != "tab" || others.modified() || window.window_handle() != home || window.has_pending_keystrokes() {
                return;
            }
            let Some(this) = this.upgrade() else { return };
            if let Some(copy) = this.read(cx).keys_target(&event.context_stack, "actions.js", window, cx) {
                send_key(copy, if key.modifiers.shift { "back" } else { "tab" });
                cx.stop_propagation();
            }
        })
        .detach();
    }

    /// The copy that takes these keys: a tab's pane, or for the rows' keys Home and an open popup too. An input
    /// keeps its own, and so does a mod without `reader`, the shared file that reads them.
    pub(super) fn keys_target(&self, stack: &[gpui::KeyContext], reader: &str, window: &Window, cx: &App) -> Option<u64> {
        // The window, a mod's block and its root are the only contexts around a pane's own buttons, and the ring's own.
        let typing = stack.last().is_some_and(|c| !["Herdr", "Mod", "ShellRoot", "Ring"].iter().any(|own| c.contains(own)));
        if typing || crate::fork::astrolabe_modal::open_in(window.window_handle().window_id()) {
            return None;
        }
        let slot = self.stop_target(window, cx).filter(|slot| reader == "rowkeys.js" || self.model.tab_of(slot).is_some())?;
        let copy = self.copies.get(&slot)?;
        crate::fork::kit::has(self.view_mod(&copy.inst.name)?, reader).then_some(copy.id)
    }

    /// `stop_slot`, when it is drawn: a Chat behind Home is still the focused pane.
    pub(super) fn stop_target(&self, window: &Window, cx: &App) -> Option<String> {
        self.stop_slot(window, cx).filter(|slot| self.visible().1.iter().any(|(drawn, _)| drawn == slot))
    }

    /// The open dialog or popup, else the mod whose input or window has the keyboard, else, while the
    /// window itself holds it, the focused pane. None in a terminal or on a page.
    fn stop_slot(&self, window: &Window, cx: &App) -> Option<String> {
        if let Some(top) = self.overlays.iter().rev().find(|o| o.kind.modal_keys()) {
            return Some(top.slot.clone());
        }
        // As in `block_with_keyboard`: the stack describes the last drawn frame.
        if window.focused(cx).is_some_and(|f| f != self.focus && f.is_rendered(window)) {
            let stack = window.context_stack();
            let block = stack.iter().rev().find_map(|c| c.get("block")).filter(|b| self.copies.contains_key(b.as_ref()));
            return block.map(|b| b.to_string());
        }
        if self.on_layout_page() {
            return None;
        }
        self.focused_pane.clone().or_else(|| self.model.focused_pane())
    }
}

/// Whether a mod command reads as one of [`send_key`]'s, which a script must not send: the ring decides what Return presses.
pub(super) fn is_key(command: &str) -> bool {
    command.split_once(':').is_some_and(|(key, when)| {
        (["stop", "tab", "back", "find"].contains(&key) || key.starts_with("row-") || key.starts_with("filter-")) && !when.is_empty() && when.bytes().all(|b| b.is_ascii_digit())
    })
}

/// With when it was pressed, so a mod that reads it late doesn't act on something newer.
pub(super) fn send_key(copy: u64, key: &str) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
    mods::send_command_to(copy, &format!("{key}:{now}"));
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn stop_reaches_the_focused_pane_alone() {
        crate::window::fork_mods::tests::in_own_process("window::fork_stop::tests", "stop_slots");
    }

    #[gpui::test]
    fn stop_slots(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("stop_slots") {
            return;
        }
        // Every copy starts a run on the real actions.js as it opens, and says how it stands.
        let probe = r#"import { View, div } from "gpui-kit";
import { props, setShared, theme } from "herdr";
import { action } from "./actions.js";
export default class Probe extends View {
  init(_, cx) {
    const job = this.job = action({ id: "job", label: "Go", doing: "Going", limit: 600000, stopped: "Nothing changed.",
      run: async (go) => { for (;;) { await go.cx.sleep(20); go.check(); } } });
    job.start(cx);
    cx.spawn(async (cx) => { for (;;) { setShared(`probe.${props().n}`, job.state); cx.notify(); await cx.sleep(20); } });
  }
  render() { return div().when(this.job.canStop(), (el) => el.child(this.job.view(theme()))); }
}
"#;
        let folder = crate::mods::app_dir().join("mods/probe");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("actions.js"), include_str!("../../defaults/mods/astrolabe-guide/actions.js")).unwrap();
        std::fs::write(folder.join("tokens.js"), include_str!("../../defaults/mods/astrolabe-guide/tokens.js")).unwrap();
        let layout = json!({ "id": "work", "type": "stack", "active": "context", "children": [
            { "id": "context", "type": "block", "content": { "tab": "active" } },
            { "id": "home", "type": "block", "content": { "mod": "probe", "props": { "n": "home" } } }
        ] });
        let (view, cx) = crate::window::tests::open_window(cx, "probe", probe, layout);
        let settle = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..5 {
                // actions.js reads the real clock, so it has to pass too.
                std::thread::sleep(std::time::Duration::from_millis(110));
                cx.executor().advance_clock(std::time::Duration::from_millis(100));
                cx.run_until_parked();
                cx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                    window.draw(cx).clear(cx);
                });
            }
            ["a", "b", "c"].map(|n| crate::mods::shared(&format!("probe.{n}")).unwrap_or_default())
        };
        let stop = |cx: &mut gpui::VisualTestContext| {
            view.update_in(cx, |this, window, cx| this.run("pane.stop", json!({}), window, cx));
            settle(cx)
        };
        view.update_in(cx, |this, window, cx| {
            let mut tab = super::Tab::new("t1", "", "pt", "");
            tab.root = super::Node::block("pt", super::Content::Mod { name: "elsewhere".into(), props: json!({}) });
            this.model.add_space("s1", "one", "", tab);
            this.documents.entry(String::new()).or_default().available = true;
            this.sync(window, cx);
            for n in ["a", "b"] {
                this.run("pane.split", json!({ "direction": "right", "mod": "probe", "props": { "n": n } }), window, cx);
            }
        });
        let (going, stopped) = (json!("working"), json!("stopped"));
        assert_eq!(settle(cx), [going.clone(), going.clone(), json!(null)]);
        // Not for a script: it would act on whatever the person is looking at.
        view.update_in(cx, |this, window, cx| {
            assert!(this.run_as("pane.stop", json!({}), false, window, cx)["error"].is_string());
        });
        assert_eq!(settle(cx), [going.clone(), going.clone(), json!(null)]);

        // The review modal covers the panes, so nothing under it stops.
        use crate::fork::astrolabe_modal;
        view.update_in(cx, |this, window, cx| {
            // In one step: a drawn modal shuts when the relay doesn't list its ask.
            astrolabe_modal::open_sample(window, cx);
            this.run("pane.stop", json!({}), window, cx);
        });
        astrolabe_modal::close();
        assert_eq!(settle(cx), [going.clone(), going.clone(), json!(null)]);

        assert_eq!(stop(cx), [going.clone(), stopped.clone(), json!(null)]);

        // Home covers the tab, whose focused pane stays the focused one. (A Chat there has no other guard.)
        let target = |cx: &mut gpui::VisualTestContext, child: &str| {
            view.update_in(cx, |this, window, cx| this.run("layout.select", json!({ "stack": "work", "child": child }), window, cx));
            settle(cx);
            view.update_in(cx, |this, window, cx| (this.stop_slot(window, cx).is_some(), this.stop_target(window, cx).is_some()))
        };
        assert_eq!(target(cx, "home"), (true, false));
        assert_eq!(target(cx, "context"), (true, true));

        // A pane with nothing to tell, as a terminal is.
        view.update_in(cx, |this, window, cx| this.run("pane.focus", json!({ "pane": "pt" }), window, cx));
        assert_eq!(stop(cx), [going.clone(), stopped.clone(), json!(null)]);

        // An open dialog hears it, not the pane behind it.
        view.update_in(cx, |this, window, cx| {
            this.run("pane.go", json!({ "direction": "right" }), window, cx);
            this.open_overlay("o1".into(), json!({ "mod": "probe", "kind": "dialog", "props": { "n": "c" } }), window, cx);
        });
        assert_eq!(settle(cx), [going.clone(), stopped.clone(), going.clone()]);
        assert_eq!(stop(cx), [going, stopped.clone(), stopped]);
    }

    #[test]
    fn tab_walks_the_focused_panes_buttons_alone() {
        crate::window::fork_mods::tests::in_own_process("window::fork_stop::tests", "tab_buttons");
    }

    #[gpui::test]
    fn tab_buttons(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("tab_buttons") {
            return;
        }
        // Two buttons that say which was pressed, beside an input.
        let probe = r#"import { View, div } from "gpui-kit";
import { Input, InputState } from "gpui-base";
import { props, setShared, theme } from "herdr";
import { commands, plain } from "./actions.js";
export default class Probe extends View {
  init(_, cx) { this.box = InputState.new({}); this.seen = ""; commands(cx); }
  render() {
    const key = (id) => plain(theme(), id, id, () => { this.seen += id; setShared(`probe.${props().n}`, this.seen); });
    return div().size_full().child(key("x")).child(key("y")).child(key("y")).child(Input.new(this.box).h(30));
  }
}
"#;
        let folder = crate::mods::app_dir().join("mods/probe");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("actions.js"), include_str!("../../defaults/mods/astrolabe-guide/actions.js")).unwrap();
        std::fs::write(folder.join("tokens.js"), include_str!("../../defaults/mods/astrolabe-guide/tokens.js")).unwrap();
        let layout = json!({ "id": "context", "type": "block", "content": { "tab": "active" } });
        let (view, cx) = crate::window::tests::open_window(cx, "probe", probe, layout);
        let settle = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..3 {
                std::thread::sleep(std::time::Duration::from_millis(20));
                cx.executor().advance_clock(std::time::Duration::from_millis(100));
                cx.run_until_parked();
                cx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                    window.draw(cx).clear(cx);
                });
            }
            ["a", "b"].map(|n| crate::mods::shared(&format!("probe.{n}")).unwrap_or_default())
        };
        let keys = |cx: &mut gpui::VisualTestContext, keys: &'static str| {
            for key in keys.split(' ') {
                cx.simulate_keystrokes(key);
                let up = gpui::KeyUpEvent { keystroke: gpui::Keystroke::parse(key).unwrap() };
                cx.simulate_event(up);
                settle(cx);
            }
            settle(cx)
        };
        view.update_in(cx, |this, window, cx| {
            let mut tab = super::Tab::new("t1", "", "pt", "");
            tab.root = super::Node::block("pt", super::Content::Mod { name: "elsewhere".into(), props: json!({}) });
            this.model.add_space("s1", "one", "", tab);
            this.documents.entry(String::new()).or_default().available = true;
            this.sync(window, cx);
            for n in ["a", "b"] {
                this.run("pane.split", json!({ "direction": "right", "mod": "probe", "props": { "n": n } }), window, cx);
            }
        });
        settle(cx);
        let none = json!(null);
        assert_eq!(keys(cx, "enter"), [none.clone(), none.clone()], "Return presses nothing before Tab");
        assert_eq!(keys(cx, "tab enter"), [none.clone(), json!("x")]);
        assert_eq!(keys(cx, "tab enter tab enter"), [none.clone(), json!("xyx")], "round again, never into the other pane or the input");
        assert_eq!(keys(cx, "shift-tab enter"), [none.clone(), json!("xyxy")]);

        // A script can't move the ring: Return still presses the same button.
        view.update_in(cx, |this, window, cx| {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
            assert!(this.run_as(&format!("probe.tab:{now}"), json!({}), false, window, cx)["error"].is_string());
        });
        assert_eq!(keys(cx, "enter"), [none.clone(), json!("xyxyy")]);

        // A click presses a button without giving it the keyboard: here it goes back to the window.
        let slot = view.read_with(cx, |this, _| this.model.focused_pane().unwrap());
        let at = view.read_with(cx, |this, _| this.bounds.borrow()[&slot].origin) + gpui::point(gpui::px(8.), gpui::px(8.));
        cx.simulate_click(at, gpui::Modifiers::default());
        assert_eq!(settle(cx), [none.clone(), json!("xyxyyx")]);
        assert_eq!(keys(cx, "enter"), [none.clone(), json!("xyxyyx")]);

        // A pane with no such buttons, as a terminal is, is left alone.
        view.update_in(cx, |this, window, cx| this.run("pane.focus", json!({ "pane": "pt" }), window, cx));
        assert_eq!(keys(cx, "tab enter"), [none, json!("xyxyyx")]);
    }
}
