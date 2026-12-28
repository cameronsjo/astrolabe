//! FORK(find): Find in a pane that shows text. ⌘F (or Edit, Find…) goes to the focused
//! pane as `find:<ms>` when its mod ships `find.js`, the shared file that draws the bar and
//! looks for the words. A Chat has its own bar, drawn here in the app. A terminal keeps its own Find (`terminal.search`), a page its own.
//!
//! The key goes there before any binding, from the pane's text boxes too: with no terminal
//! focused it had nothing to do.

use super::*;
use crate::fork::text_menu::{self, Item};

fn is_find(stroke: &gpui::Keystroke) -> bool {
    let held = stroke.modifiers;
    // Off a Mac a terminal's is Ctrl+Shift+F: Ctrl+F is a program's own.
    let find = if cfg!(target_os = "macos") {
        held == gpui::Modifiers::command()
    } else {
        held == gpui::Modifiers::control() || held == gpui::Modifiers { shift: true, ..gpui::Modifiers::control() }
    };
    find && stroke.key == "f"
}

/// What looks for the words in a pane.
pub(super) enum Finder {
    /// A mod's copy, by its shared file.
    Mod(u64),
    /// The Chat of this session.
    Chat(String),
}

impl Finder {
    fn open(&self, window: &mut Window, cx: &mut App) {
        match self {
            Self::Mod(copy) => fork_stop::send_key(*copy, "find"),
            Self::Chat(session) => crate::fork::astrolabe_session::open_find(window.window_handle().window_id(), session, window, cx),
        }
    }
}

impl AppWindow {
    /// Opens Find in the focused pane; false when it has none.
    pub(super) fn fork_find(&self, window: &mut Window, cx: &mut App) -> bool {
        self.find_target(window, cx).inspect(|find| find.open(window, cx)).is_some()
    }

    fn find_target(&self, window: &Window, cx: &App) -> Option<Finder> {
        if crate::fork::astrolabe_modal::open_in(window.window_handle().window_id()) {
            return None;
        }
        self.finder(self.copies.get(&self.stop_target(window, cx)?)?)
    }

    /// What finds words in a pane: its mod has the shared file that does, or the one that filters its list, or it is a Chat.
    fn finder(&self, copy: &Copy) -> Option<Finder> {
        if copy.inst.name == "astrolabe-session" {
            return Some(Finder::Chat(copy.inst.props.get("session")?.as_str()?.trim().to_owned()));
        }
        let found = self.view_mod(&copy.inst.name)?;
        ["find.js", "rowfilter.js"].iter().any(|file| crate::fork::kit::has(found, file)).then_some(Finder::Mod(copy.id))
    }

    /// "Find…" for the text menu, when the mod copy pressed has Find.
    pub(super) fn find_item(&self, pressed: Option<u64>) -> Option<Item> {
        let find = self.finder(self.copies.values().find(|copy| Some(copy.id) == pressed)?)?;
        Some(Item::new("Find…", move |window, cx| find.open(window, cx)).keys("cmd-f", "ctrl-shift-f"))
    }

    pub(super) fn fork_find_key(&self, window: &Window, cx: &mut Context<Self>) {
        let (this, home) = (cx.weak_entity(), window.window_handle());
        cx.intercept_keystrokes(move |event, window, cx| {
            if !is_find(&event.keystroke) || window.window_handle() != home || window.has_pending_keystrokes() || text_menu::open_in(home.window_id()) {
                return;
            }
            if let Some(find) = this.upgrade().and_then(|this| this.read(cx).find_target(window, cx)) {
                find.open(window, cx);
                cx.stop_propagation();
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::is_find;

    #[test]
    fn only_finds_own_key_is_taken() {
        let key = |s: &'static str| is_find(&gpui::Keystroke::parse(s).unwrap());
        let mac = cfg!(target_os = "macos");
        assert_eq!(["cmd-f", "ctrl-f", "ctrl-shift-f"].map(key), [mac, !mac, !mac]);
        for other in ["f", "alt-f", "cmd-shift-f", "cmd-g", "ctrl-alt-f"] {
            assert!(!key(other), "{other}");
        }
    }

    #[test]
    fn a_pane_with_find_opens_its_bar() {
        crate::window::fork_mods::tests::in_own_process("window::fork_find::tests", "find_opens");
    }

    #[gpui::test]
    fn find_opens(cx: &mut gpui::TestAppContext) {
        use serde_json::json;
        if !crate::window::fork_mods::tests::running_alone("find_opens") {
            return;
        }
        // The shared file on a text: it says which place it is at and whether the bar is there.
        let probe = r##"import { View, div } from "gpui-kit";
import { Input, InputState, TextView } from "gpui-base";
import { props, setShared, theme } from "herdr";
import { commands } from "./actions.js";
import { Find } from "./find.js";
export default class Probe extends View {
  init(_, cx) {
    this.box = InputState.new({}); this.handle = cx.focus_handle();
    this.find = new Find({ can: () => true, back: () => this.handle.focus() });
    commands(cx, (text, cx) => this.find.hear(text, cx));
  }
  render(cx) {
    const t = theme();
    const text = this.find.mark(TextView.markdown("text", "# Cat\n\nA **cat** and a [dog](/cat).").scrollable(true).selectable(true).size_full(), t);
    setShared(`probe.${props().n}`, `${this.find.shown}:${this.find.words}:${this.find.says()}`);
    return this.find.area(div().size_full().track_focus(this.handle).child(div().h(100).child(text)).child(Input.new(this.box).h(30)), t, cx);
  }
}
"##;
        let folder = crate::mods::app_dir().join("mods/probe");
        std::fs::create_dir_all(&folder).unwrap();
        for (name, text) in [
            ("actions.js", include_str!("../../defaults/mods/astrolabe-guide/actions.js")),
            ("find.js", include_str!("../../defaults/mods/astrolabe-doc/find.js")),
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
            ["a", "b"].map(|n| crate::mods::shared(&format!("probe.{n}")).unwrap_or_default().as_str().unwrap_or_default().to_owned())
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
        let key = if cfg!(target_os = "macos") { "cmd-f" } else { "ctrl-f" };
        cx.simulate_keystrokes(key);
        assert_eq!(settle(cx), ["false::", "true::"], "the focused pane alone");
        // The bar has the keyboard. A link's address is not drawn, so it is not found.
        cx.simulate_input("cat");
        assert_eq!(settle(cx)[1], "true:cat:1 / 2");
        cx.simulate_keystrokes("enter");
        assert_eq!(settle(cx)[1], "true:cat:2 / 2");
        cx.simulate_keystrokes("shift-enter");
        assert_eq!(settle(cx)[1], "true:cat:1 / 2");
        // Again: the words are picked, so typing starts over.
        cx.simulate_keystrokes(key);
        settle(cx);
        cx.simulate_input("dog");
        assert_eq!(settle(cx)[1], "true:dog:1 / 1");
        cx.simulate_keystrokes("escape");
        assert_eq!(settle(cx)[1], "false:dog:1 / 1");
        // The menu's Find on a Mac runs the terminal's command; a script can't open it.
        view.update_in(cx, |this, window, cx| {
            assert!(this.run_as("terminal.search", json!({}), false, window, cx)["error"].is_string());
            this.run("terminal.search", json!({}), window, cx);
        });
        assert_eq!(settle(cx)[1], "true:dog:1 / 1");
        // A Chat looks for them itself.
        view.update_in(cx, |this, window, cx| this.run("pane.split", json!({ "direction": "right", "mod": "astrolabe-session", "props": { "session": "s" } }), window, cx));
        settle(cx);
        view.update_in(cx, |this, window, cx| assert!(matches!(this.find_target(window, cx), Some(super::Finder::Chat(session)) if session == "s")));
        // A pane without find.js keeps the key.
        view.update_in(cx, |this, window, cx| {
            this.run("pane.focus", json!({ "pane": "pt" }), window, cx);
            assert!(!this.fork_find(window, cx));
        });
    }
}
