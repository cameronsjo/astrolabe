//! FORK(text-menu): the rows of a pane built on `rowkeys.js` (Files, Diff, Queue…). `pane.menu`
//! opens the app's menu over one of them, and the keys that move over rows, open one, copy
//! it or open its menu go to the focused pane as `row-<key>:<ms>`, read by `rowkeys.js`.
//! The keys go there before any binding: with no terminal focused they had nothing to do.

use super::*;
use crate::fork::{row_menu, text_menu};

/// What a stroke asks of a pane's rows.
fn row_key(stroke: &gpui::Keystroke) -> Option<&'static str> {
    let held = stroke.modifiers;
    let edit = if cfg!(target_os = "macos") { gpui::Modifiers::command() } else { gpui::Modifiers::control() };
    let with_alt = gpui::Modifiers { alt: true, ..edit };
    match stroke.key.as_str() {
        "up" if !held.modified() => Some("up"),
        "down" if !held.modified() => Some("down"),
        "enter" if !held.modified() => Some("open"),
        "enter" if held == gpui::Modifiers::control() => Some("menu"),
        "c" if held == edit => Some("copy"),
        "c" if held == with_alt => Some("long"),
        _ => None,
    }
}

/// Goes to the pane `address` runs in, as a click on it in the sidebar does.
pub(crate) fn go_to_terminal(address: &str, window: &mut Window, cx: &mut App) {
    let Some(this) = window.root::<AppWindow>().flatten() else { return };
    let args = serde_json::json!({ "terminal": address });
    // Home stays up while the focus doesn't move, and the pane behind it may be this one.
    mods::send_command("astrolabe-projects", "main");
    this.update(cx, |this, cx| {
        this.run_as("pane.focus", args, true, window, cx);
    });
}

impl AppWindow {
    /// `pane.menu`: the menu for a mod's own row, at the pointer or, with `row`, on the row itself.
    pub(super) fn fork_pane_menu(&mut self, args: &Value, person: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !person {
            return self.fail("pane.menu: only a mod the person is using can open it");
        }
        let Some(copy) = args.get("copy").and_then(Value::as_u64).filter(|id| self.copies.values().any(|copy| copy.id == *id)) else {
            return self.fail("pane.menu: copy must be the mod's own copyId()");
        };
        row_menu::keep_spots(|id| self.copies.values().any(|copy| copy.id == id));
        let token = args.get("token").and_then(Value::as_u64).unwrap_or(0);
        let items = args.get("items").cloned().unwrap_or_default();
        // Named by the menu it was picked from, so a slow pane can't act on the row of a later one.
        let entries = row_menu::entries(&items, move |ix| {
            mods::send_command_to(copy, &format!("row-pick:{token}{ix:02}"));
        });
        let spot = args.get("row").and_then(Value::as_bool).unwrap_or(false).then(|| row_menu::spot(copy)).flatten();
        match spot {
            Some(row) => text_menu::open_at_first(entries, row.origin + point(px(24.), row.size.height), window, cx),
            None => text_menu::open(entries, window.mouse_position(), window, cx),
        }
    }

    /// `terminal.put_path`: what dropping the file on a pane's terminal types, into the one
    /// the pane shows now (a swapped-in one covers its own), which also gets the keyboard.
    pub(super) fn fork_put_path(&mut self, args: &Value, person: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !person {
            return self.fail("terminal.put_path: only a mod the person is using can run it");
        }
        let Some(path) = Self::owned(args, "path") else { return self.fail("terminal.put_path: path must be text") };
        let pane = Self::owned(args, "pane").unwrap_or_default();
        let shown = [format!("{pane}{SWAP}"), pane].into_iter().find_map(|slot| self.terms.get(&slot).map(|t| (slot, t.address.clone())));
        let Some((slot, address)) = shown else { return self.fail("terminal.put_path: pane must be one that shows a terminal") };
        if address.split_once('/').map(|(machine, _)| machine) != args.get("on").and_then(Value::as_str) {
            return self.fail("terminal.put_path: the path is on another machine than the terminal");
        }
        // A zoomed or stacked-away pane keeps its terminal: nothing is typed where no one sees it.
        let on_screen = self.terms.get(&slot).is_some_and(|t| t.view.read(cx).on_screen_this_frame());
        if !on_screen {
            return self.fail("terminal.put_path: the pane is not on screen");
        }
        self.fork.pressed_terminal = Some(slot);
        match self.fork_terminal_for("terminal.put_path", &serde_json::json!({ "terminal": address }), person, window, cx) {
            Ok(Some(view)) => view.read(cx).paste_paths([path]),
            Ok(None) => {}
            Err(error) => self.fail(error),
        }
    }

    pub(super) fn fork_row_keys(&self, window: &Window, cx: &mut Context<Self>) {
        let (this, home) = (cx.weak_entity(), window.window_handle());
        cx.intercept_keystrokes(move |event, window, cx| {
            let Some(key) = row_key(&event.keystroke) else { return };
            if window.window_handle() != home || window.has_pending_keystrokes() || text_menu::open_in(home.window_id()) {
                return;
            }
            // Return presses the button that has Tab's ring.
            if key == "open" && event.context_stack.last().is_some_and(|c| c.contains("Ring")) {
                return;
            }
            let Some(this) = this.upgrade() else { return };
            if let Some(copy) = this.read(cx).keys_target(&event.context_stack, "rowkeys.js", window, cx) {
                if key == "open" {
                    text_menu::return_used();
                }
                fork_stop::send_key(copy, &format!("row-{key}"));
                cx.stop_propagation();
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::row_key;

    #[test]
    fn only_the_rows_own_keys_are_taken() {
        let key = |s: &'static str| row_key(&gpui::Keystroke::parse(s).unwrap());
        let (copy, long) = if cfg!(target_os = "macos") { ("cmd-c", "alt-cmd-c") } else { ("ctrl-c", "ctrl-alt-c") };
        assert_eq!(["up", "down", "enter", "ctrl-enter", copy, long].map(key), [Some("up"), Some("down"), Some("open"), Some("menu"), Some("copy"), Some("long")]);
        for other in ["left", "shift-down", "alt-up", "cmd-enter", "shift-enter", "c", "space", "escape", "ctrl-shift-c"] {
            assert_eq!(key(other), None, "{other}");
        }
    }

    #[test]
    fn a_panes_rows_have_a_menu_and_keys() {
        crate::window::fork_mods::tests::in_own_process("window::fork_rows::tests", "rows_menu_keys");
    }

    #[gpui::test]
    fn rows_menu_keys(cx: &mut gpui::TestAppContext) {
        use serde_json::json;
        if !crate::window::fork_mods::tests::running_alone("rows_menu_keys") {
            return;
        }
        // Two rows, then a button with Tab's ring, then an input.
        let probe = r#"import { View, div } from "gpui-kit";
import { Input, InputState } from "gpui-base";
import { setShared, theme } from "herdr";
import { commands, plain } from "./actions.js";
import { LINE, copy, item, open, rows } from "./rowkeys.js";
export default class Probe extends View {
  init(_, cx) {
    this.box = InputState.new({}); this.seen = "";
    const say = (word) => { this.seen += word; setShared("probe.seen", this.seen); };
    this.say = say;
    this.list = rows(cx, (id) => [open(() => say(`open ${id}. `)), LINE, copy("Copy path", `/r/${id}`), copy("Copy full", `/full/${id}`, { long: true }), LINE, item("End", () => say(`end ${id}. `), { ends: true })]);
    commands(cx, (text, cx) => this.list.hear(text, cx));
  }
  render() {
    const t = theme();
    this.list.start();
    return div().size_full().child(this.list.area(div().id("list")).children(["a", "b"].map((id) => this.list.row(t, id, div().id(id).h(30).w(200).child(id)))))
      .child(plain(t, "x", "x", () => this.say("button. "))).child(Input.new(this.box).h(30));
  }
}
"#;
        let folder = crate::mods::app_dir().join("mods/probe");
        std::fs::create_dir_all(&folder).unwrap();
        for (name, text) in [
            ("actions.js", include_str!("../../defaults/mods/astrolabe-guide/actions.js")),
            ("rowkeys.js", include_str!("../../defaults/mods/astrolabe-guide/rowkeys.js")),
            ("tokens.js", include_str!("../../defaults/mods/astrolabe-guide/tokens.js")),
        ] {
            std::fs::write(folder.join(name), text).unwrap();
        }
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
            crate::mods::shared("probe.seen").and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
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
        let (copy, long) = if cfg!(target_os = "macos") { ("cmd-c", "alt-cmd-c") } else { ("ctrl-c", "ctrl-alt-c") };
        let press = |cx: &mut gpui::VisualTestContext, keys: &'static str| {
            for key in keys.split(' ') {
                cx.simulate_keystrokes(key);
                cx.simulate_event(gpui::KeyUpEvent { keystroke: gpui::Keystroke::parse(key).unwrap() });
                settle(cx);
            }
            settle(cx)
        };
        let copied = |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default());
        let menu = |cx: &mut gpui::VisualTestContext| cx.update(|window, _| crate::fork::text_menu::open_in(window.window_handle().window_id()));
        let slot = view.read_with(cx, |this, _| this.model.focused_pane().unwrap());
        let pane = view.read_with(cx, |this, _| this.bounds.borrow()[&slot].origin);

        // The pane is focused, with the keyboard nowhere in it.
        assert_eq!(press(cx, "down down enter"), "open b. ");
        press(cx, copy);
        assert_eq!(copied(cx), "/r/b");
        press(cx, long);
        assert_eq!(copied(cx), "/full/b");
        // The menu by its key opens on the row, with the first item picked; the keys are the menu's then.
        press(cx, "ctrl-enter");
        assert!(menu(cx));
        cx.simulate_event(gpui::KeyDownEvent { keystroke: gpui::Keystroke::parse("ctrl-enter").unwrap(), is_held: true, prefer_character_input: false });
        assert!(menu(cx), "the key that opened it, still down, picks nothing");
        let first = cx.debug_bounds("text-menu-Open").unwrap();
        assert!(first.top() >= pane.y + gpui::px(60.) && first.top() < pane.y + gpui::px(80.), "under row b, not at the pointer: {first:?}");
        assert_eq!(press(cx, "up enter"), "open b. end b. ");
        assert!(!menu(cx));
        // By the pointer, for the row under it. The press focuses the pane, so Return after Escape is not another's.
        view.update_in(cx, |this, window, cx| {
            this.model.focus_pane("pt");
            this.focused_pane = Some("pt".into());
            this.sync(window, cx);
        });
        let at = pane + gpui::point(gpui::px(20.), gpui::px(10.));
        cx.simulate_mouse_move(at, None, Default::default());
        cx.simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
        cx.simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
        settle(cx);
        assert_eq!(view.read_with(cx, |this, _| this.model.focused_pane()), Some(slot.clone()));
        press(cx, long);
        assert!(!menu(cx));
        assert_eq!(copied(cx), "/full/a");
        // Return is the ringed button's, and a text box keeps every key.
        assert_eq!(press(cx, "tab enter"), "open b. end b. button. ");
        cx.simulate_click(pane + gpui::point(gpui::px(20.), gpui::px(60. + 28. + 15.)), Default::default());
        settle(cx);
        assert_eq!(press(cx, "down enter"), "open b. end b. button. ");
        // Not for a script.
        view.update_in(cx, |this, window, cx| {
            assert!(this.run_as("pane.menu", json!({ "copy": 1, "items": [{ "label": "x" }] }), false, window, cx)["error"].is_string());
            assert!(this.run_as("terminal.put_path", json!({ "path": "/x", "pane": "pt" }), false, window, cx)["error"].is_string());
            assert!(this.run_as("terminal.put_path", json!({ "path": "/x", "pane": "pt" }), true, window, cx)["error"].is_string(), "no terminal there");
            assert!(this.run_as("probe.row-open:1", json!({}), false, window, cx)["error"].is_string());
        });
    }
}
