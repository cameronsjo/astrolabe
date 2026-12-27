//! FORK(filter): typing on a pane's list filters it. With the keyboard on the pane and in no text box, a letter
//! goes to the focused pane as `filter-<code point>:<ms>` when its mod ships `rowfilter.js`, the shared file that
//! draws the box. The box then takes the keyboard itself. ⌘F gets there as Find's does (`fork_find.rs`).
//! Return in the box can go to a row's terminal, so it is marked as used, as one on the row itself is.
//! The keys go there before any binding: with no terminal focused they had nothing to do.

use super::*;
use crate::fork::text_menu;

/// The letter a stroke types, for one that can start a word: no space, and no key held but Shift.
fn letter(stroke: &gpui::Keystroke) -> Option<char> {
    let held = stroke.modifiers;
    if (gpui::Modifiers { shift: false, ..held }).modified() || held.function {
        return None;
    }
    let mut typed = stroke.key_char.as_deref().unwrap_or(&stroke.key).chars();
    let one = typed.next().filter(|c| !c.is_whitespace() && !c.is_control())?;
    typed.next().is_none().then_some(one)
}

impl AppWindow {
    /// Whether the keyboard is in a pane whose mod filters a list.
    fn in_filter_mod(&self, window: &Window, cx: &App) -> bool {
        let copy = self.stop_target(window, cx).and_then(|slot| self.copies.get(&slot));
        copy.and_then(|copy| self.view_mod(&copy.inst.name)).is_some_and(|m| m.dir.join("rowfilter.js").is_file())
    }

    pub(super) fn fork_filter_keys(&self, window: &Window, cx: &mut Context<Self>) {
        let (this, home) = (cx.weak_entity(), window.window_handle());
        cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key == "enter" && window.window_handle() == home && this.upgrade().is_some_and(|this| this.read(cx).in_filter_mod(window, cx)) {
                return text_menu::return_used();
            }
            let Some(letter) = letter(&event.keystroke) else { return };
            if window.window_handle() != home || window.has_pending_keystrokes() || text_menu::open_in(home.window_id()) {
                return;
            }
            let Some(this) = this.upgrade() else { return };
            if let Some(copy) = this.read(cx).keys_target(&event.context_stack, "rowfilter.js", window, cx) {
                fork_stop::send_key(copy, &format!("filter-{:x}", letter as u32));
                cx.stop_propagation();
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::letter;

    #[test]
    fn only_a_letter_starts_a_filter() {
        let key = |s: &'static str| letter(&gpui::Keystroke::parse(s).unwrap());
        assert_eq!(["r", "7", "."].map(key), [Some('r'), Some('7'), Some('.')]);
        for other in ["space", "enter", "escape", "up", "tab", "backspace", "f1", "cmd-r", "ctrl-r", "alt-r"] {
            assert_eq!(key(other), None, "{other}");
        }
        let typed = |key: &'static str, char: &str| {
            // Its fields differ on a Mac.
            let mut stroke = gpui::Keystroke::parse(key).unwrap();
            stroke.modifiers.shift = true;
            stroke.key_char = Some(char.into());
            letter(&stroke)
        };
        assert_eq!([typed("r", "R"), typed("1", "é"), typed("enter", "\n"), typed("tab", "\t")], [Some('R'), Some('é'), None, None]);
    }

    #[test]
    fn typing_on_a_list_filters_it() {
        crate::window::fork_mods::tests::in_own_process("window::fork_filter::tests", "filter_keys");
    }

    #[gpui::test]
    fn filter_keys(cx: &mut gpui::TestAppContext) {
        use serde_json::json;
        if !crate::window::fork_mods::tests::running_alone("filter_keys") {
            return;
        }
        // Three rows under the shared files, then an input of the pane's own.
        let probe = r#"import { View, div } from "gpui-kit";
import { Input, InputState } from "gpui-base";
import { setShared, theme } from "herdr";
import { commands } from "./actions.js";
import { Filter } from "./rowfilter.js";
import { open, rows } from "./rowkeys.js";
export default class Probe extends View {
  init(_, cx) {
    this.box = InputState.new({}); this.opened = "";
    this.list = rows(cx, (id) => [open(() => { this.opened += id + " "; })]);
    this.filter = new Filter({ mod: "probe", list: this.list, can: () => true, top: () => {}, back: () => this.list.handle.focus() });
    commands(cx, (text, cx) => this.filter.hear(text, cx) || this.list.hear(text, cx));
  }
  render() {
    const t = theme(), all = ["retry", "relay", "queue"];
    this.list.start(); this.filter.keep("a");
    const ids = all.filter((id) => this.filter.has(id));
    this.filter.settle(ids);
    setShared("probe.seen", `${this.filter.shown}:${this.filter.words}:${ids.join(",")}:${this.list.at}:${this.opened}`);
    return this.filter.area(div()).size_full().children(this.filter.shown ? [this.filter.bar(t, ids.length, all.length)] : [])
      .child(this.list.area(div().id("list")).children(ids.map((id) => this.list.row(t, id, div().id(id).h(30).w(200).child(this.filter.text(t, id))))))
      .child(div().absolute().bottom(0).left(0).w(200).h(30).child(Input.new(this.box).h(30)));
  }
}
"#;
        let folder = crate::mods::app_dir().join("mods/probe");
        std::fs::create_dir_all(&folder).unwrap();
        for (name, text) in [
            ("actions.js", include_str!("../../defaults/mods/astrolabe-guide/actions.js")),
            ("rowkeys.js", include_str!("../../defaults/mods/astrolabe-guide/rowkeys.js")),
            ("rowfilter.js", include_str!("../../defaults/mods/files/rowfilter.js")),
            ("tokens.js", include_str!("../../defaults/mods/astrolabe-guide/tokens.js")),
        ] {
            std::fs::write(folder.join(name), text).unwrap();
        }
        let layout = json!({ "id": "context", "type": "block", "content": { "tab": "active" } });
        let (view, cx) = crate::window::tests::open_window(cx, "probe", probe, layout);
        let settle = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..4 {
                std::thread::sleep(std::time::Duration::from_millis(20));
                cx.executor().advance_clock(std::time::Duration::from_millis(100));
                cx.run_until_parked();
                cx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                    window.draw(cx).clear(cx);
                });
            }
            crate::mods::shared("probe.seen").and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
        };
        let press = |cx: &mut gpui::VisualTestContext, keys: &'static str| {
            for key in keys.split(' ') {
                cx.simulate_keystrokes(key);
                cx.simulate_event(gpui::KeyUpEvent { keystroke: gpui::Keystroke::parse(key).unwrap() });
                settle(cx);
            }
            settle(cx)
        };
        view.update_in(cx, |this, window, cx| {
            let mut tab = crate::window::Tab::new("t1", "", "pt", "");
            tab.root = crate::window::Node::block("pt", crate::window::Content::Mod { name: "elsewhere".into(), props: json!({}) });
            this.model.add_space("s1", "one", "", tab);
            this.documents.entry(String::new()).or_default().available = true;
            this.sync(window, cx);
            this.run("pane.split", json!({ "direction": "right", "mod": "probe", "props": {} }), window, cx);
        });
        settle(cx);

        // The first letter opens the box and the box takes the rest; the arrows and Return still work the rows.
        assert_eq!(press(cx, "r e"), "true:re:retry,relay:retry:");
        assert_eq!(press(cx, "down enter"), "true:re:retry,relay:relay:relay ");
        // A terminal it opened gets no second Return. Held, since a slow machine takes longer than a doubled one may.
        let again = gpui::KeyDownEvent { keystroke: gpui::Keystroke::parse("enter").unwrap(), is_held: true, prefer_character_input: false };
        press(cx, "enter");
        assert!(crate::fork::text_menu::return_spent(&again));
        // Two letters faster than the box gets the keyboard are both kept.
        assert_eq!(press(cx, "escape"), "false::retry,relay,queue:relay:relay ");
        cx.simulate_keystrokes("q u");
        assert_eq!(settle(cx), "true:qu:queue:queue:relay ");
        assert_eq!(press(cx, "x"), "true:qux::null:relay ");
        press(cx, "escape");
        // ⌘F on the list opens it empty, with every row there.
        assert_eq!(press(cx, if cfg!(target_os = "macos") { "cmd-f" } else { "ctrl-f" }), "true::retry,relay,queue:null:relay ");
        press(cx, "escape");
        // The pane's own text box keeps its letters.
        let slot = view.read_with(cx, |this, _| this.model.focused_pane().unwrap());
        let pane = view.read_with(cx, |this, _| this.bounds.borrow()[&slot]);
        cx.simulate_click(gpui::point(pane.left() + gpui::px(20.), pane.bottom() - gpui::px(12.)), Default::default());
        settle(cx);
        assert!(press(cx, "r").starts_with("false::"));
        // Not for a script.
        view.update_in(cx, |this, window, cx| assert!(this.run_as("probe.filter-72:1234", json!({}), false, window, cx)["error"].is_string()));
    }
}
