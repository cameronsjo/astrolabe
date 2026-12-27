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
        "up" if held == gpui::Modifiers::shift() => Some("grow-up"),
        "down" if held == gpui::Modifiers::shift() => Some("grow-down"),
        "a" if held == edit => Some("all"),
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

    /// `terminal.put_path`: what dropping the files on a pane types: in its terminal, the one
    /// it shows now (a swapped-in one covers its own), or in its Chat's message. The pane also gets the keyboard.
    pub(super) fn fork_put_path(&mut self, args: &Value, person: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !person {
            return self.fail("terminal.put_path: only a mod the person is using can run it");
        }
        let paths: Option<Vec<String>> = match args.get("path") {
            Some(Value::String(path)) => Some(vec![path.clone()]),
            Some(Value::Array(all)) => all.iter().map(|path| path.as_str().map(str::to_owned)).collect(),
            _ => None,
        };
        let Some(paths) = paths.filter(|paths| !paths.is_empty()) else { return self.fail("terminal.put_path: path must be text, or a list of texts") };
        let pane = Self::owned(args, "pane").unwrap_or_default();
        if let Some(chat) = self.copies.get(&pane).filter(|copy| copy.inst.name == "astrolabe-session") {
            let session = chat.inst.props.get("session").and_then(Value::as_str).unwrap_or_default().trim().to_owned();
            if session.is_empty() {
                return self.fail("terminal.put_path: no agent is in that Chat yet");
            }
            // A terminal shown over it covers its message.
            if self.terms.contains_key(&format!("{pane}{SWAP}")) || !self.visible().1.iter().any(|(drawn, _)| *drawn == pane) {
                return self.fail("terminal.put_path: the pane is not on screen");
            }
            let files = herdr_shell::DraggedPaths { paths, on: Self::owned(args, "on") };
            if !crate::fork::astrolabe_session::mention(window.window_handle().window_id(), &session, &files, window, cx) {
                return self.fail("terminal.put_path: Chat can't mention that: a name in it has a quote mark or a hidden character or ends in \" (agent)\", or it is on another machine");
            }
            self.focused_block = None;
            return self.fork_to_pane(&pane, cx);
        }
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
            Ok(Some(view)) => view.read(cx).paste_paths(paths),
            Ok(None) => {}
            Err(error) => self.fail(error),
        }
    }

    fn in_chat(&self, window: &Window, cx: &App) -> bool {
        self.stop_target(window, cx).and_then(|slot| self.copies.get(&slot)).is_some_and(|copy| copy.inst.name == "astrolabe-session")
    }

    pub(super) fn fork_row_keys(&self, window: &Window, cx: &mut Context<Self>) {
        let (this, home) = (cx.weak_entity(), window.window_handle());
        cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != home || window.has_pending_keystrokes() || text_menu::open_in(home.window_id()) {
                return;
            }
            // The Return that brought the keyboard to Chat, still down or doubled, sends nothing there.
            if this.upgrade().is_some_and(|this| this.read(cx).in_chat(window, cx)) && text_menu::return_doubled(&event.keystroke) {
                return cx.stop_propagation();
            }
            let Some(key) = row_key(&event.keystroke) else { return };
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
        assert_eq!(["shift-up", "shift-down", if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" }].map(key), [Some("grow-up"), Some("grow-down"), Some("all")]);
        for other in ["left", "a", "alt-up", "ctrl-shift-down", "cmd-enter", "shift-enter", "c", "space", "escape", "ctrl-shift-c"] {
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
import { setShared, shared, theme } from "herdr";
import { commands, plain } from "./actions.js";
import { LINE, copy, item, open, rows } from "./rowkeys.js";
export default class Probe extends View {
  init(_, cx) {
    this.box = InputState.new({}); this.seen = "";
    const say = (word) => { this.seen += word; setShared("probe.seen", this.seen); };
    this.say = say;
    this.list = rows(cx, (id) => [open(() => say(`open ${id}. `)), LINE, copy("Copy path", `/r/${id}`), copy("Copy full", `/full/${id}`, { long: true }), LINE, item("End", () => say(`end ${id}. `), { ends: true })]);
    this.many = rows(cx, (id) => [open(() => say(`open ${id}. `))], { group: (ids) => [copy("Copy all", ids.join())] });
    commands(cx, (text, cx) => (this.more ? this.many : this.list).hear(text, cx));
  }
  render() {
    const t = theme();
    this.list.start();
    this.more = shared("probe.more") === true; // the same rows, several at a time
    if (this.more) {
      this.many.start();
      const list = this.many.area(div().id("many")).on_key_down((e, cx) => { if (e.key === "escape") this.say(`let go ${this.many.letGo(cx)}. `); });
      return div().size_full().child(list.children(["a", "b", "c"].map((id) => this.many.row(t, id, div().id(id).h(30).w(200).on_click(this.many.click(id, () => this.say(`go ${id}. `))).child(id)))));
    }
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
        // Several at a time, by click and by key; the keys then work for all of them.
        crate::mods::set_shared("probe.more".into(), json!(true));
        settle(cx);
        let (one, all) = if cfg!(target_os = "macos") { (gpui::Modifiers::command(), "cmd-a") } else { (gpui::Modifiers::control(), "ctrl-a") };
        let click = |cx: &mut gpui::VisualTestContext, row: f32, held: gpui::Modifiers| {
            cx.simulate_click(pane + gpui::point(gpui::px(20.), gpui::px(row * 30. + 10.)), held);
            settle(cx)
        };
        click(cx, 0., Default::default());
        let said = click(cx, 2., one);
        press(cx, copy);
        assert_eq!((copied(cx).as_str(), said.ends_with("go a. ")), ("a,c", true));
        click(cx, 1., gpui::Modifiers::shift());
        press(cx, copy);
        assert_eq!(copied(cx), "b,c");
        press(cx, "shift-up");
        press(cx, copy);
        assert_eq!(copied(cx), "a,b,c");
        assert!(press(cx, "escape").ends_with("go a. let go true. "));
        press(cx, all);
        press(cx, copy);
        assert_eq!(copied(cx), "a,b,c");
        assert!(click(cx, 1., Default::default()).ends_with("go b. "));
        // Files a menu puts in a Chat's message, never sent.
        view.update_in(cx, |this, window, cx| this.run("pane.split", json!({ "direction": "right", "mod": "astrolabe-session", "props": { "session": "s" } }), window, cx));
        settle(cx);
        view.update_in(cx, |this, window, cx| {
            let chat = this.model.focused_pane().unwrap();
            let mut put = |path: serde_json::Value, person: bool| this.run_as("terminal.put_path", json!({ "path": path, "pane": chat }), person, window, cx)["error"].is_string();
            assert!(!put(json!(["/r/a.rs", "/r/b.rs"]), true));
            assert!(put(json!(["/r/a.rs"]), false) && put(json!([]), true) && put(json!(["/r/a.rs", 1]), true) && put(json!("/r/a\"b"), true));
        });
        // The Return that picked the menu's item, still down, doesn't send them.
        settle(cx);
        crate::fork::text_menu::return_used();
        assert!(view.update_in(cx, |this, window, cx| this.in_chat(window, cx)));
        let draft = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| crate::fork::astrolabe_session::draft(window.window_handle().window_id(), "s", cx));
        press(cx, "enter");
        assert!(draft(cx).contains("a.rs"), "{}", draft(cx));
        press(cx, "x enter");
        let after = draft(cx); // where no relay can run (Windows) it is kept, with the Return in it
        assert!(after.is_empty() || after.ends_with('\n'), "one pressed after typing on does: {after}");
        // Not for a script.
        view.update_in(cx, |this, window, cx| {
            assert!(this.run_as("pane.menu", json!({ "copy": 1, "items": [{ "label": "x" }] }), false, window, cx)["error"].is_string());
            assert!(this.run_as("terminal.put_path", json!({ "path": "/x", "pane": "pt" }), false, window, cx)["error"].is_string());
            assert!(this.run_as("terminal.put_path", json!({ "path": "/x", "pane": "pt" }), true, window, cx)["error"].is_string(), "no terminal there");
            assert!(this.run_as("probe.row-open:1", json!({}), false, window, cx)["error"].is_string());
        });
    }
}
